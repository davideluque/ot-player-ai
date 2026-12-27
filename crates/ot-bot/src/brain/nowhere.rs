//! A bot that is after something and gets nowhere with it for minutes gives it up and does
//! something else, whatever the reason is. Most reasons have a rule of their own, which is
//! quicker: a weapon that does nothing, a way that does not exist, a counter that does not
//! answer. This is for the next one, which nobody has thought of. It writes a line about it, so that
//! the reason can be found.

use super::{nature, Brain};
use crate::config::Personality;
use crate::rng::Rng;
use crate::world::World;
use ot_game::{CreatureKind, Position};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

/// Somebody who is after nothing for this long stands about on purpose.
const AT_EASE_SECONDS: f64 = 30.0;
/// Looks further apart than this had something else in between: it was out of the game.
const ONE_LOOK_SECONDS: f64 = 5.0;
/// Coming to another square of this many tiles is getting somewhere. There and back again is
/// too, but not to and fro for ever: so often in so many seconds, unless something came of it.
const SQUARE: u16 = 8;
const VISITS: usize = 2;
const VISITS_SECONDS: f64 = 600.0;
/// What it gave up rests for about so long: the least and the most.
const RESTS_SECONDS: (f64, f64) = (600.0, 1200.0);
/// After so many things in a row that led to nothing there is not much left to try.
const TRIES: u32 = 3;
/// As near as this to a place it could not get to is the same place.
pub const SAME_PLACE_TILES: u32 = 5;
/// With so many of them it forgets those that are out of sight.
const MANY_FOES: usize = 64;

/// What the watcher looks at.
struct Look<'a> {
    world: &'a World,
    /// Whom the bot is fighting.
    target: Option<u32>,
    /// It is after something. Standing about, resting and waiting are not.
    busy: bool,
    /// It deals with somebody: what it gets rid of there is something done, too.
    deals: bool,
}

/// What it was after for so long in vain.
#[derive(Debug, PartialEq)]
struct Stuck {
    seconds: f64,
    /// Whom it was fighting in that time.
    foes: Vec<u32>,
    /// For the how many-th time in a row.
    tries: u32,
}

/// What a bot has: more of it than ever before is something achieved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Has {
    level: u16,
    experience: u32,
    skills: u32,
    /// What it can still carry.
    room: u32,
}

impl Has {
    fn of(world: &World) -> Self {
        let stats = &world.stats;
        let skills = world.skills.iter().map(|skill| u32::from(skill.level)).sum::<u32>();
        Self {
            level: stats.level,
            experience: stats.experience,
            skills: skills + u32::from(stats.magic_level),
            room: stats.free_capacity,
        }
    }
}

pub struct Nowhere {
    rng: Rng,
    patient: f64,
    /// How long it goes on this time.
    patience: f64,
    /// When it last got somewhere, and when it was last after something.
    since: f64,
    busy_at: f64,
    looked_at: f64,
    /// When something last came of what it did, this is what it had.
    had: Has,
    /// How badly each of those it fought was hurt at the worst.
    wounds: HashMap<u32, u8>,
    /// Where it has been, and when it came there.
    squares: VecDeque<((u16, u16, u8), f64)>,
    foes: Vec<u32>,
    tries: u32,
}

impl Nowhere {
    pub fn of(personality: &Personality, seed: u64) -> Self {
        let mut nowhere = Self {
            rng: Rng::seeded(seed),
            patient: personality.patient,
            patience: 0.0,
            since: 0.0,
            busy_at: 0.0,
            looked_at: f64::NEG_INFINITY,
            had: Has::default(),
            wounds: HashMap::new(),
            squares: VecDeque::new(),
            foes: Vec::new(),
            tries: 0,
        };
        nowhere.takes_heart();
        nowhere
    }

    /// Nobody can set a watch by it.
    fn takes_heart(&mut self) {
        self.patience = nature::gives_up_seconds(self.patient) * self.rng.range(0.8, 1.2);
    }

    /// It begins anew, with whatever it is after now.
    fn begins(&mut self, now: f64) {
        (self.since, self.busy_at) = (now, now);
        self.foes.clear();
    }

    /// Whether something came of what it does since the last look.
    fn achieves(&mut self, look: &Look) -> bool {
        let has = Has::of(look.world);
        let grown = has.level > self.had.level || has.experience > self.had.experience || has.skills > self.had.skills;
        // Arrows shot make room, and those picked up again are no gain.
        let traded = has.room < self.had.room || (look.deals && has.room > self.had.room);
        let foe = look.target.and_then(|id| look.world.creatures.get(&id));
        if self.wounds.len() > MANY_FOES {
            self.wounds.retain(|id, _| look.world.creatures.get(id).is_some_and(|foe| foe.visible));
        }
        let wounded = foe.is_some_and(|foe| {
            let worst = self.wounds.entry(foe.id).or_insert(foe.health_percent);
            std::mem::replace(worst, foe.health_percent.min(*worst)) > foe.health_percent
        });
        if !(grown || traded || wounded) {
            // Whoever died has less than before.
            self.had.experience = self.had.experience.min(has.experience);
            self.had.level = self.had.level.min(has.level);
            return false;
        }
        self.had = has;
        true
    }

    /// Whether it has come to a place it has not just come from.
    fn arrives(&mut self, here: Position, now: f64) -> bool {
        let square = (here.x / SQUARE, here.y / SQUARE, here.z);
        if self.squares.back().is_some_and(|(last, _)| *last == square) {
            return false;
        }
        while self.squares.front().is_some_and(|(_, at)| now - at > VISITS_SECONDS) {
            self.squares.pop_front();
        }
        self.squares.push_back((square, now));
        self.squares.iter().filter(|(been, _)| *been == square).count() <= VISITS
    }

    /// What it has been after in vain for too long, if so.
    fn look(&mut self, look: &Look, now: f64) -> Option<Stuck> {
        let here = look.world.pos?;
        if now - std::mem::replace(&mut self.looked_at, now) > ONE_LOOK_SECONDS {
            self.had = Has::of(look.world);
            self.begins(now);
        }
        let (achieves, arrives) = (self.achieves(look), self.arrives(here, now));
        if achieves {
            self.tries = 0;
            self.squares.clear();
            self.squares.push_back(((here.x / SQUARE, here.y / SQUARE, here.z), now));
        }
        if look.busy {
            self.busy_at = now;
        }
        if achieves || arrives || now - self.busy_at >= AT_EASE_SECONDS {
            self.begins(now);
        }
        if let Some(id) = look.target.filter(|id| !self.foes.contains(id)) {
            self.foes.push(id);
        }
        let seconds = now - self.since;
        if !look.busy || seconds < self.patience {
            return None;
        }
        self.tries += 1;
        let stuck = Stuck { seconds, foes: std::mem::take(&mut self.foes), tries: self.tries };
        self.takes_heart();
        self.begins(now);
        Some(stuck)
    }
}

/// The words without the names of the players in sight or seen before, and of these.
fn without_players<'a>(world: &'a World, others: impl Iterator<Item = &'a str>, words: &str) -> String {
    let players = world.creatures.values().filter(|c| c.kind == CreatureKind::Player);
    let names = players.map(|c| c.name.as_str()).chain(others);
    let mut names: Vec<&str> = names.filter(|name| !name.is_empty()).collect();
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    names.into_iter().fold(words.to_string(), |words, name| words.replace(name, "somebody"))
}

impl Brain {
    /// Looks once every tick whether the bot gets anywhere with what it is after, and gives
    /// that up when it does not.
    pub(super) fn sees_whether_it_gets_anywhere(&mut self, world: &World, now: f64, out: &mut Vec<ot_game::Deed>) {
        let at_its_plan =
            std::mem::take(&mut self.at_its_plan) && !self.mover.pauses(now) && !self.prowl.lies_in_wait();
        let after = |cur: usize| self.plans[cur].is_after_something();
        let look = Look {
            world,
            target: self.reflexes.target(),
            busy: self.fleeing
                || self.walks_out
                || self.reflexes.target().is_some()
                || (at_its_plan && self.chooser.current.is_some_and(after)),
            deals: self.at_a_counter,
        };
        let stuck = self.nowhere.look(&look, now);
        if self.nowhere.tries == 0 {
            self.status.stuck.clear();
        }
        if let (Some(stuck), Some(here)) = (stuck, world.pos) {
            self.does_something_else(world, &stuck, here, now, out);
        }
    }

    fn does_something_else(
        &mut self,
        world: &World,
        stuck: &Stuck,
        here: Position,
        now: f64,
        out: &mut Vec<ot_game::Deed>,
    ) {
        let rests = self.nowhere.rng.range(RESTS_SECONDS.0, RESTS_SECONDS.1);
        let (until, hold) = (now + rests, Duration::from_secs_f64(rests));
        let minutes = stuck.seconds / 60.0;
        let foe = self.reflexes.target().and_then(|id| world.creatures.get(&id));
        let with = self.company.with().into_iter().chain(self.rescuer.whom());
        let doing = without_players(world, with, &self.status.activity);
        let place = format!("{}, {}, {}", here.x, here.y, here.z);
        self.notes.push(format!("gets nowhere for {minutes:.1} minutes at {place} and gives up: {doing}"));
        if stuck.tries >= TRIES {
            let told = format!("is stuck at {place}: {} things in a row have led to nothing", stuck.tries);
            self.notes.push(told.clone());
            self.status.stuck = told;
        }

        // Neither those, ...
        if let Some(player) = foe.filter(|foe| foe.kind == CreatureKind::Player) {
            self.quarrels.runs_from(&player.name, now);
        }
        self.reflexes.lets_be(&stuck.foes, until, now);
        // ... nor there, ...
        let bound_for = self.mover.goal().filter(|_| foe.is_none());
        let ground = self.trip.and_then(|i| self.shared.knowledge.grounds.get(i)).map(|ground| ground.center);
        self.ran_from.extend([Some(here), ground].into_iter().flatten().map(|place| (place, until)));
        if let Some(to) = bound_for {
            self.shared.claims.borrow_mut().found_no_way_to(to, self.shared.owner, hold);
        }
        if let Some(to) = bound_for.or(self.at_a_counter.then_some(here)) {
            let near = |place: &&crate::knowledge::Place| {
                place.center.z == to.z && place.center.distance(to) <= SAME_PLACE_TILES
            };
            for place in self.shared.knowledge.places.iter().filter(near) {
                self.pack.shops.shuns(place.center, until);
            }
        }
        if self.fleeing {
            self.reflexes.runs_another_way(stuck.foes.is_empty(), now);
        }
        if std::mem::take(&mut self.walks_out) {
            self.gets_out = None;
        }
        self.reflexes.stand_down(&mut self.mover, out);
        // ... nor that again.
        if let Some(cur) = self.chooser.current {
            self.finds.forget_the_job();
            self.pack.leave_the_bodies(out);
            self.plans[cur].reset(&mut self.mover, &mut self.voice);
            self.chooser.finished(&self.behavior.goals, true, now);
            self.chooser.rests(cur, until);
            (self.trip, self.trip_over, self.plan_fights) = (None, false, false);
            (self.keeps_its_plan, self.at_a_counter) = (false, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{brain, has, in_the_street, out_hunting, RAT};
    use super::*;
    use crate::world::tests::{creature, stand_at, world};
    use crate::world::Event;
    use ot_game::Report;

    const HOUR: u32 = 3600;

    /// A watcher, looking once a second at a world with a rat in it.
    struct Setup {
        nowhere: Nowhere,
        world: World,
        now: f64,
    }

    impl Setup {
        fn of(patient: f64, seed: u64) -> Self {
            let mut world = world();
            let thing = creature(RAT, "Rat", true, 0);
            let pos = Position::new(101, 100, 7);
            world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
            world.stats.free_capacity = 400;
            let personality = Personality { patient, ..Personality::default() };
            Self { nowhere: Nowhere::of(&personality, seed), world, now: 1.0 }
        }

        fn new() -> Self {
            Self::of(0.5, 7)
        }

        fn look(&mut self, target: Option<u32>, busy: bool, deals: bool) -> Option<Stuck> {
            self.now += 1.0;
            self.nowhere.look(&Look { world: &self.world, target, busy, deals }, self.now)
        }

        /// After something for so many seconds, while `happens` sees to the world.
        fn busy(
            &mut self,
            target: Option<u32>,
            seconds: u32,
            mut happens: impl FnMut(&mut World, u32),
        ) -> Option<Stuck> {
            (0..seconds).find_map(|second| {
                happens(&mut self.world, second);
                self.look(target, true, false)
            })
        }
    }

    fn rat_has(world: &mut World, percent: u8) {
        world.creatures.get_mut(&RAT).unwrap().health_percent = percent;
    }

    #[test]
    fn a_fight_that_goes_on_is_fine_however_long_and_one_that_does_not_is_given_up() {
        let slowly = |world: &mut World, second: u32| rat_has(world, 100 - (second / 60) as u8);
        assert_eq!(Setup::new().busy(Some(RAT), HOUR, slowly), None);
        // It heals as fast as it is hurt.
        let in_vain = |world: &mut World, second: u32| rat_has(world, if second % 4 < 2 { 100 } else { 90 });
        let stuck = Setup::new().busy(Some(RAT), HOUR, in_vain).expect("nothing comes of that");
        assert_eq!((stuck.foes, stuck.tries), (vec![RAT], 1));
        assert!((120.0..=370.0).contains(&stuck.seconds), "{}", stuck.seconds);
        // One after the other falls, though none is hurt before its eyes.
        let kills = |world: &mut World, second: u32| world.stats.experience = second / 100;
        assert_eq!(Setup::new().busy(Some(RAT), HOUR, kills), None);
    }

    #[test]
    fn a_long_walk_gets_somewhere_and_so_does_the_way_back_but_to_and_fro_does_not() {
        let at = |world: &mut World, x: u32| world.pos = Some(Position::new(1000 + x as u16, 100, 7));
        assert_eq!(Setup::new().busy(None, HOUR, |world, second| at(world, second)), None);
        let back = |world: &mut World, second: u32| at(world, if second < 600 { second } else { 1200 - second });
        assert_eq!(Setup::new().busy(None, 1200, back), None);
        let to_and_fro = |world: &mut World, second: u32| at(world, second / 5 % 2 * 8);
        assert!(Setup::new().busy(None, HOUR, to_and_fro).is_some());
        assert!(Setup::new().busy(None, HOUR, |_, _| ()).is_some(), "nor does standing before a door");
    }

    #[test]
    fn what_it_takes_buys_sells_or_learns_is_something_and_its_own_arrows_are_not() {
        let takes = |world: &mut World, second: u32| world.stats.free_capacity = 400 - second / 100;
        assert_eq!(Setup::new().busy(None, HOUR, takes), None);
        let arrows = |world: &mut World, second: u32| world.stats.free_capacity = 400 + second / 5 % 4;
        assert!(Setup::new().busy(None, HOUR, arrows).is_some());
        let learns = |world: &mut World, second: u32| world.stats.magic_level = (second / 100) as _;
        assert_eq!(Setup::new().busy(None, HOUR, learns), None);
        let sells = |deals: bool| {
            let mut s = Setup::new();
            (0..1000).find_map(|second| {
                s.world.stats.free_capacity = 400 + second / 100;
                s.look(None, true, deals)
            })
        };
        assert!(sells(true).is_none() && sells(false).is_some());
    }

    #[test]
    fn time_in_which_it_is_after_nothing_or_out_of_the_game_does_not_count() {
        let mut s = Setup::new();
        assert!((0..HOUR).all(|_| s.look(None, false, false).is_none()));
        assert_eq!(s.busy(None, 120, |_, _| ()), None);
        assert!((0..40).all(|_| s.look(None, false, false).is_none()));
        assert_eq!(s.busy(None, 120, |_, _| ()), None, "it has rested in between");
        s.now += 60.0;
        assert_eq!(s.busy(None, 120, |_, _| ()), None, "it was away");
        // A moment's rest changes nothing.
        let mut seconds = 0..HOUR;
        assert!(seconds.any(|second| s.look(None, second % 20 > 5, false).is_some()));
    }

    #[test]
    fn nobody_can_set_a_watch_by_it() {
        let lasts = |patient: f64, seed: u64| {
            let mut s = Setup::of(patient, seed);
            let mut once = || s.busy(None, HOUR, |_, _| ()).unwrap().seconds;
            [once(), once(), once()]
        };
        let [first, second, third] = lasts(0.5, 7);
        assert!(first != second && second != third, "{first}, {second}, {third}");
        assert_ne!(lasts(0.5, 8)[0], first);
        assert!(lasts(1.0, 7)[0] > lasts(0.0, 7)[0] + 60.0, "the patient go on for longer");
    }

    #[test]
    fn no_player_is_named_in_the_log() {
        let mut world = world();
        for (id, name) in [(0x1000_0010, "Ana"), (0x1000_0011, "Ana Bell"), (RAT, "Rat")] {
            let pos = Position::new(101, 100, 7);
            world.apply(
                Report::TileAdd { pos, stack_pos: 1, thing: creature(id, name, true, 0) },
                0.0,
                &mut Vec::new(),
            );
        }
        let doing = "attacking Ana Bell beside Ana and Rat, with Bruno";
        let told = without_players(&world, ["Bruno"].into_iter(), doing);
        assert_eq!(told, "attacking somebody beside somebody and Rat, with somebody");
    }

    /// Two things to do in the street, and a rat that bites and heals as fast as it is hurt: no
    /// other rule knows of such a thing.
    const TWO_THINGS: &str = "[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n\
        [goal.other]\nplan = \"stand\"\nweight = 0.2\nscore = [{ input = \"always\" }]\n\
        [plan.stand]\nsteps = [{ idle = [9000, 9000] }]\n";

    const NIGHT: &str = "[sleep.night]\nhours = [7, 7]\n";

    /// Bitten for so many seconds; when it gave up what it was doing, and what it said then.
    fn bitten(brain: &mut Brain, world: &mut World, from: u32, to: u32) -> Option<(u32, String)> {
        (from * 2..to * 2).find_map(|half| {
            let now = f64::from(half) / 2.0;
            let mut events = vec![Event::AttackedBy { id: RAT }];
            let percent = if half % 8 < 4 { 100 } else { 90 };
            world.apply(Report::CreatureHealth { id: RAT, percent }, now, &mut events);
            brain.on_events(world, &events, now);
            brain.tick(world, now, &mut Vec::new());
            let said = brain.notes.drain(..).find(|note| note.starts_with("gets nowhere"));
            said.map(|said| (half / 2, said))
        })
    }

    #[test]
    fn what_no_other_rule_knows_ends_too_and_the_next_thing_is_another_one() {
        let (mut brain, mut world) = in_the_street(TWO_THINGS, 8);
        let (at, said) = bitten(&mut brain, &mut world, 2, 600).expect("it gives up");
        assert!((120..=375).contains(&at), "after {at} seconds");
        assert!(said.contains(" minutes at 101, 101, 7 ") && said.contains("fighting back: Rat"), "{said}");
        assert_eq!((brain.reflexes.target(), brain.chooser.current), (None, None));
        assert!(brain.status.stuck.is_empty(), "there is more to try");
        // Not that rat again, and not that walk, for a good while.
        let mut out = Vec::new();
        for second in at + 1..at + 500 {
            brain.tick(&world, f64::from(second), &mut out);
            assert_ne!(brain.chooser.current, Some(0), "at {second}");
        }
        assert_eq!(brain.chooser.current, Some(1));
        assert!(!out.contains(&ot_game::Deed::Attack(RAT)));
    }

    #[test]
    fn with_nothing_left_to_try_it_says_so_until_something_comes_of_it() {
        let (mut brain, mut world) = in_the_street(TWO_THINGS, 8);
        let mut at = 2;
        for tries in 1..=TRIES {
            assert!(brain.status.stuck.is_empty(), "after {} tries", tries - 1);
            at = bitten(&mut brain, &mut world, at, at + 1200).expect("it gives up").0 + 1;
        }
        assert!(brain.status.stuck.starts_with("is stuck at 101, 101, 7"), "{}", brain.status.stuck);
        world.stats.experience += 5;
        brain.tick(&world, f64::from(at), &mut Vec::new());
        assert!(brain.status.stuck.is_empty());
    }

    #[test]
    fn standing_about_waiting_and_sleeping_are_no_failure() {
        for step in ["idle = [9000, 9000]", "wait = [9000, 9000]", "offline = [60, 60]"] {
            let (mut brain, world) = in_the_street(&format!("[plan.main]\nsteps = [{{ {step} }}]\n"), 8);
            for second in 2..HOUR {
                brain.tick(&world, f64::from(second), &mut Vec::new());
                assert!(!brain.plans[0].is_after_something(), "{step}");
            }
            assert!(!brain.notes.iter().any(|note| note.starts_with("gets nowhere")), "{step}: {:?}", brain.notes);
        }
        // Nor are waiting for friends and being in bed; and a boat that does not come has a
        // rule of its own.
        for step in ["gather = 30", "offline = \"night\"", "sail = \"where_it_wants\""] {
            let brain = brain(&format!("[plan.main]\nsteps = [{{ {step} }}]\n{NIGHT}"));
            assert!(!brain.plans[0].is_after_something(), "{step}");
        }
    }

    #[test]
    fn on_a_hunt_it_may_look_about_and_catch_its_breath() {
        let (mut brain, mut world, now) = out_hunting();
        let hunt = brain.chooser.current.unwrap();
        assert!(!brain.plans[hunt].is_after_something(), "{}", brain.status.activity);
        has(&mut world, 90, 100);
        brain.tick(&world, now, &mut Vec::new());
        assert!(brain.status.activity.contains("catching its breath"), "{}", brain.status.activity);
        assert!(!brain.plans[hunt].is_after_something());
        // A monster comes along when it is well again: now it is after something.
        has(&mut world, 200, 100);
        let here = world.pos.unwrap();
        stand_at(&mut world, here);
        let pos = Position::new(here.x + 2, here.y, here.z);
        let thing = creature(RAT, "Snake", true, 0);
        world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, now, &mut Vec::new());
        for second in 1..10 {
            brain.tick(&world, now + f64::from(second), &mut Vec::new());
        }
        assert!(brain.plans[hunt].is_after_something(), "{}", brain.status.activity);
    }
}
