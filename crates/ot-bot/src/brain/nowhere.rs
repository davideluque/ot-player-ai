//! A bot that is after something and gets nowhere with it for minutes gives it up and does
//! something else, whatever the reason is. Most reasons have a rule of their own, which is
//! quicker: a weapon that does nothing, a way that does not exist, a counter that does not
//! answer. This is for the next one, which nobody has thought of. It writes a line about it, so that
//! the reason can be found.

use super::tree::Reason;
use super::{nature, shopping, Brain};
use crate::api::stories::Story;
use crate::config::Personality;
use crate::day::{Fact, Fault};
use crate::rng::Rng;
use crate::world::World;
use ot_game::{CreatureKind, Position};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

/// Somebody who is after nothing for this long stands about on purpose. A walk or a flight
/// that comes after that is another one.
const AT_EASE_SECONDS: f64 = 30.0;
/// Looks further apart than this had something else in between: it was out of the game.
const ONE_LOOK_SECONDS: f64 = 5.0;
/// Coming to another square of this many tiles is getting somewhere. There and back again is
/// too, but not to and fro for ever: so often in so many seconds, unless something came of it.
/// That is far longer than the most patient goes on.
const SQUARE: u16 = 8;
const VISITS: usize = 2;
const VISITS_SECONDS: f64 = 1800.0;
/// A monster that has been out of sight for so long, or let go of, is a new fight when it
/// comes back. Taking turns is none: with one on every side of it, and the 45 seconds a hunt
/// gives each, it comes back to the first within this time.
const OUT_OF_SIGHT_SECONDS: f64 = 30.0;
const LET_GO_SECONDS: f64 = 360.0;
/// What was shot in a fight may be missed only so long after it.
const ECHO_SECONDS: f64 = 3.0;
/// What it gave up rests for about so long: the least and the most.
const RESTS_SECONDS: (f64, f64) = (600.0, 1200.0);
/// After so many things in a row that led to nothing there is not much left to try.
const TRIES: u32 = 3;

/// What the watcher looks at.
#[derive(Clone, Copy)]
struct Look<'a> {
    world: &'a World,
    /// Whom the bot is fighting.
    target: Option<u32>,
    /// That is a player who is hitting it. Defending itself is never called off here, and not
    /// counted: it ends when the player does, or as the duel has it.
    defends: bool,
    flees: bool,
    /// Its plan is after something. Standing about, resting and waiting are not.
    busy: bool,
    /// It deals with somebody: what it gets rid of there is something done, too.
    deals: bool,
}

/// What it was after for so long in vain.
#[derive(Debug, PartialEq)]
struct Stuck {
    seconds: f64,
    what: What,
    /// For the how many-th time in a row.
    tries: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    /// This one, since then.
    Fight { id: u32, began: f64 },
    /// It ran, and whether it has fought on the way.
    Flight { fought: bool },
    /// Whatever its plan is.
    Errand,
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

/// For how long the bot has been at a thing without getting anywhere, and when it last was.
#[derive(Clone, Copy, Debug, Default)]
struct Clock {
    seconds: f64,
    at: f64,
}

struct Fight {
    clock: Clock,
    began: f64,
    seen_at: f64,
    /// How badly it was hurt at the worst.
    worst: u8,
}

/// A fight, a flight and an errand each have a clock of their own: one that has just begun is
/// not given up for what came before it.
pub struct Nowhere {
    rng: Rng,
    patient: f64,
    /// How long it goes on this time.
    patience: f64,
    looked_at: f64,
    fights: HashMap<u32, Fight>,
    flight: Clock,
    /// In that flight it has fought, too.
    fought: bool,
    errand: Clock,
    /// Whom it fought at the last look, and when it last fought anybody.
    target: Option<u32>,
    fought_at: f64,
    /// When something last came of what it did, this is what it had.
    had: Has,
    /// What it could carry at the last look.
    room: u32,
    /// Where it has been, and when it came there.
    squares: VecDeque<((u16, u16, u8), f64)>,
    tries: u32,
}

impl Nowhere {
    pub fn of(personality: &Personality, seed: u64) -> Self {
        let mut nowhere = Self {
            rng: Rng::seeded(seed),
            patient: personality.patient,
            patience: 0.0,
            looked_at: f64::NEG_INFINITY,
            fights: HashMap::new(),
            flight: Clock::default(),
            fought: false,
            errand: Clock::default(),
            target: None,
            fought_at: f64::NEG_INFINITY,
            had: Has::default(),
            room: 0,
            squares: VecDeque::new(),
            tries: 0,
        };
        nowhere.takes_heart();
        nowhere
    }

    /// Nobody can set a watch by it.
    fn takes_heart(&mut self) {
        self.patience = nature::gives_up_seconds(self.patient) * self.rng.range(0.8, 1.2);
    }

    /// Whether the one it fights, or did at the last look, has a new wound, and whether it fell.
    fn wounds(&mut self, look: &Look, now: f64) -> (bool, bool) {
        let before = std::mem::replace(&mut self.target, look.target);
        let creatures = &look.world.creatures;
        for (id, fight) in &mut self.fights {
            if creatures.get(id).is_some_and(|foe| foe.visible) {
                fight.seen_at = now;
            }
        }
        self.fights
            .retain(|_, fight| now - fight.seen_at < OUT_OF_SIGHT_SECONDS && now - fight.clock.at < LET_GO_SECONDS);
        let (mut wounded, mut fell) = (false, false);
        for foe in [before, look.target].into_iter().flatten().filter_map(|id| creatures.get(&id)) {
            let Some(fight) = self.fights.get_mut(&foe.id) else { continue };
            if foe.health_percent < fight.worst {
                (fight.worst, fight.clock.seconds) = (foe.health_percent, 0.0);
                (wounded, fell) = (true, fell || foe.health_percent == 0);
            }
        }
        (wounded, fell)
    }

    /// Whether something came of what it does since the last look. While it fights or runs that
    /// is only the fall of the one it fights: what friends share with it, or a coin on the way,
    /// is not.
    fn achieves(&mut self, look: &Look, fell: bool, now: f64) -> bool {
        let has = Has::of(look.world);
        let room = std::mem::replace(&mut self.room, has.room);
        let in_peace = look.target.is_none() && !look.flees;
        if !in_peace {
            self.had = Has { room: self.had.room, ..has };
        }
        let grown = has.level > self.had.level || has.experience > self.had.experience || has.skills > self.had.skills;
        // Arrows shot make room, and those picked up again are no gain.
        let sells = in_peace && look.deals && has.room > room && now - self.fought_at > ECHO_SECONDS;
        let takes = in_peace && has.room < self.had.room;
        if fell || grown || takes || sells {
            self.had = has;
            return true;
        }
        // Whoever died has less than before.
        self.had.experience = self.had.experience.min(has.experience);
        self.had.level = self.had.level.min(has.level);
        false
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
        let mut passed = now - std::mem::replace(&mut self.looked_at, now);
        if passed > ONE_LOOK_SECONDS {
            passed = 0.0;
            (self.had, self.room) = (Has::of(look.world), look.world.stats.free_capacity);
            self.fights.clear();
            (self.flight, self.errand) = (Clock::default(), Clock::default());
        }
        let (wounded, fell) = self.wounds(look, now);
        let (achieves, arrives) = (self.achieves(look, fell, now), self.arrives(here, now));
        if achieves {
            self.tries = 0;
            self.squares.clear();
            self.squares.push_back(((here.x / SQUARE, here.y / SQUARE, here.z), now));
        }
        if achieves || arrives || now - self.errand.at >= AT_EASE_SECONDS {
            self.errand.seconds = 0.0;
        }
        if achieves || arrives || wounded || now - self.flight.at >= AT_EASE_SECONDS {
            (self.flight.seconds, self.fought) = (0.0, false);
        }
        if look.busy || look.flees || look.target.is_some() {
            self.errand.at = now;
        }
        if look.flees {
            self.flight.at = now;
        }
        if look.target.is_some() {
            self.fought_at = now;
            self.fought |= look.flees;
        }
        if let Some(id) = look.target.filter(|_| look.defends) {
            self.fights.remove(&id);
            return None;
        }

        // Only what it is at just now can take too long.
        let mut stuck = None;
        if let Some(id) = look.target {
            let health = look.world.creatures.get(&id).map_or(100, |foe| foe.health_percent);
            let new = || Fight { clock: Clock::default(), began: now, seen_at: now, worst: health };
            let fight = self.fights.entry(id).or_insert_with(new);
            fight.clock = Clock { seconds: fight.clock.seconds + passed, at: now };
            stuck = Some((fight.clock.seconds, What::Fight { id, began: fight.began }));
        } else if look.busy && !look.flees {
            self.errand.seconds += passed;
            stuck = Some((self.errand.seconds, What::Errand));
        }
        if look.flees {
            self.flight.seconds += passed;
            let flight = (self.flight.seconds, What::Flight { fought: self.fought });
            stuck = stuck.filter(|(seconds, _)| *seconds >= self.patience).or(Some(flight));
        }
        let (seconds, what) = stuck.filter(|(seconds, _)| *seconds >= self.patience)?;
        if let What::Fight { id, .. } = what {
            self.fights.remove(&id);
        }
        (self.flight.seconds, self.fought, self.errand.seconds) = (0.0, false, 0.0);
        self.tries += 1;
        self.takes_heart();
        Some(Stuck { seconds, what, tries: self.tries })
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
        let at_its_plan = std::mem::take(&mut self.at_its_plan);
        if self.hiding || (self.fleeing && super::duel::shut_out(world)) {
            return;
        }
        let in_earnest = at_its_plan && !self.mover.pauses(now) && !self.prowl.lies_in_wait();
        let after = |cur: usize| self.plans[cur].is_after_something();
        let look = Look {
            world,
            target: self.reflexes.target(),
            defends: self.reflexes.defends_itself_against_a_player(&self.behavior.reflexes, world, now),
            flees: self.fleeing,
            busy: self.walks_out || (in_earnest && self.chooser.current.is_some_and(after)),
            deals: at_its_plan && self.at_a_counter,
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
        let log = format!("gets nowhere for {minutes:.1} minutes at {place} and gives up: {doing}");
        let town = self.shared.knowledge.area(here);
        // A plan begun during a fight, or set aside to run, did nothing wrong.
        let blameless = match stuck.what {
            What::Fight { began, .. } => self.chooser.since() > began,
            What::Flight { .. } => true,
            What::Errand => false,
        };
        let plan = self.chooser.current.filter(|_| !blameless);
        let goal = plan.map(|i| self.behavior.goals[i].name.as_str());
        let (story, reason) = match stuck.what {
            What::Fight { .. } => (Story::stuck_in_fight(false, town, log), Reason::FightStalled),
            What::Flight { .. } => (Story::stuck_in_fight(true, town, log), Reason::EscapeStalled),
            What::Errand => (Story::stuck_on(goal, town, log), Reason::ErrandStalled),
        };
        self.notes.push(story);
        let mut people = self.shared.people.borrow_mut();
        people.facts.push(Fact::GaveUp(goal.unwrap_or("no goal").into(), reason));
        if stuck.tries >= TRIES {
            people.facts.push(Fact::Fault(Fault::Stuck));
            let told = format!("is stuck at {place}: {} things in a row have led to nothing", stuck.tries);
            self.notes.push(Story::stuck(stuck.tries, town, told.clone()));
            self.status.stuck = told;
        }
        drop(people);

        // Neither that one, ...
        if let What::Fight { id, .. } = stuck.what {
            if let Some(player) = foe.filter(|foe| foe.kind == CreatureKind::Player) {
                self.quarrels.runs_from(&player.name, now);
            }
            self.reflexes.lets_be(id, until, now);
        }
        // ... nor there, ...
        self.ran_from.retain(|(_, until)| now < *until);
        self.ran_from.push((here, until));
        if stuck.what == What::Errand {
            if let Some(to) = self.mover.goal() {
                self.shared.claims.borrow_mut().found_no_way_to(to, self.shared.owner, hold);
            }
            if let Some(visit) = self.chooser.current.and_then(|cur| self.plans[cur].visits()) {
                let (knowledge, defs) = (&self.shared.knowledge, &self.behavior);
                let defs = (&defs.pack, &defs.reflexes);
                shopping::shuns(world, knowledge, &mut self.pack, defs, visit, until, now);
            }
            if std::mem::take(&mut self.walks_out) {
                self.gets_out = None;
            }
        }
        if let What::Flight { fought } = stuck.what {
            self.reflexes.runs_another_way(!fought, now);
        }
        // (whoever else it has just taken on while it ran, it fights on)
        if foe.is_none() || matches!(stuck.what, What::Fight { .. }) {
            self.reflexes.stand_down(&mut self.mover, out);
        }
        // ... nor that plan again.
        if let Some(cur) = plan {
            let ground = self.trip.and_then(|i| self.shared.knowledge.grounds.get(i));
            self.ran_from.extend(ground.map(|ground| (ground.center, until)));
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
            self.sees(|look| Look { target, busy, deals, ..look })
        }

        fn sees<'a>(&'a mut self, how: impl Fn(Look<'a>) -> Look<'a>) -> Option<Stuck> {
            self.now += 1.0;
            let world = &self.world;
            let look = Look { world, target: None, defends: false, flees: false, busy: false, deals: false };
            self.nowhere.look(&how(look), self.now)
        }

        fn comes(&mut self, id: u32) {
            let pos = Position::new(100, 101, 7);
            let thing = creature(id, "Rat", true, 0);
            self.world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, self.now, &mut Vec::new());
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

    fn has_left(world: &mut World, id: u32, percent: u8) {
        world.creatures.get_mut(&id).unwrap().health_percent = percent;
    }

    fn rat_has(world: &mut World, percent: u8) {
        has_left(world, RAT, percent);
    }

    /// It heals as fast as it is hurt.
    fn heals(world: &mut World, id: u32, second: u32) {
        has_left(world, id, if second % 4 < 2 { 100 } else { 90 });
    }

    #[test]
    fn a_fight_that_goes_on_is_fine_however_long_and_one_that_does_not_is_given_up() {
        let slowly = |world: &mut World, second: u32| rat_has(world, 100 - (second / 60) as u8);
        assert_eq!(Setup::new().busy(Some(RAT), HOUR, slowly), None);
        let stuck = Setup::new().busy(Some(RAT), HOUR, |world, second| heals(world, RAT, second));
        let stuck = stuck.expect("nothing comes of that");
        assert!(matches!(stuck.what, What::Fight { id: RAT, .. }) && stuck.tries == 1, "{stuck:?}");
        assert!((120.0..=370.0).contains(&stuck.seconds), "{}", stuck.seconds);
    }

    #[test]
    fn what_friends_share_and_what_lies_about_keeps_no_fight_alive() {
        let shared = |world: &mut World, second: u32| {
            heals(world, RAT, second);
            world.stats.experience = second / 60 * 50;
            world.stats.free_capacity = 400 - second / 60;
        };
        assert!(Setup::new().busy(Some(RAT), HOUR, shared).is_some());
    }

    #[test]
    fn arrows_shot_are_no_trade_also_on_the_way_to_a_shop() {
        // To the shop it does not get, and every so often it shoots at the rat instead.
        let stuck = |fights: u32| {
            let mut s = Setup::new();
            (0..HOUR).find_map(|second| {
                let shoots = second % 30 < fights;
                // The server tells of it a moment later.
                s.world.stats.free_capacity += u32::from((1..=fights).contains(&(second % 30)));
                heals(&mut s.world, RAT, second);
                s.look(shoots.then_some(RAT), !shoots, true)
            })
        };
        assert!(matches!(stuck(30), Some(Stuck { what: What::Fight { .. }, .. })));
        assert!(matches!(stuck(5), Some(Stuck { what: What::Errand, .. })));
    }

    #[test]
    fn one_that_has_just_come_is_not_given_up_for_what_was_before() {
        // Nobody knows when its patience ends: whenever the rat comes, it gets its time.
        for before in (100..300).step_by(10) {
            let mut s = Setup::new();
            if s.busy(None, before, |_, _| ()).is_some() {
                break;
            }
            let stuck = s.busy(Some(RAT), HOUR, |_, _| ()).unwrap();
            assert!(matches!(stuck.what, What::Fight { id: RAT, .. }), "{stuck:?}");
            assert!(stuck.seconds > 120.0 && s.now >= f64::from(before) + 120.0, "at {} after {before}", s.now);
        }
    }

    #[test]
    fn a_flight_that_has_just_begun_is_not_changed_for_what_was_before() {
        for before in (100..300).step_by(10) {
            let mut s = Setup::new();
            if s.busy(None, before, |_, _| ()).is_some() {
                break;
            }
            let stuck = (0..HOUR).find_map(|_| s.sees(|look| Look { flees: true, ..look })).unwrap();
            assert_eq!(stuck.what, What::Flight { fought: false });
            assert!(stuck.seconds > 120.0 && s.now >= f64::from(before) + 120.0, "at {} after {before}", s.now);
        }
        // It gets on, or fells one after the other that stands in its way: no reason to change.
        let mut s = Setup::new();
        assert!((0..HOUR).all(|second| {
            s.world.pos = Some(Position::new(1000 + second as u16, 100, 7));
            s.sees(|look| Look { flees: true, ..look }).is_none()
        }));
        let mut s = Setup::new();
        assert!((0..HOUR).all(|second| {
            rat_has(&mut s.world, 100 - (second / 60) as u8);
            s.sees(|look| Look { flees: true, target: Some(RAT), ..look }).is_none()
        }));
    }

    #[test]
    fn a_monster_met_again_is_a_new_fight_but_taking_turns_with_another_is_not() {
        let mut s = Setup::new();
        rat_has(&mut s.world, 100);
        assert_eq!(s.look(Some(RAT), false, false), None);
        rat_has(&mut s.world, 10);
        assert_eq!(s.look(Some(RAT), false, false), None);
        // It gets away, and comes back as good as new.
        s.world.creatures.get_mut(&RAT).unwrap().visible = false;
        assert_eq!(s.busy(None, 40, |_, _| ()), None);
        s.world.creatures.get_mut(&RAT).unwrap().visible = true;
        assert_eq!(s.busy(Some(RAT), 1200, |world, second| rat_has(world, 100 - (second / 20) as u8)), None);

        // Several that all heal, one after the other: quickly, and as a hunt does it. With one on
        // every side it takes long, but it ends.
        for (foes, turn, pause) in [(2, 5, 0), (2, 20, 0), (2, 45, 15), (8, 16, 0), (8, 45, 0)] {
            let mut s = Setup::new();
            (1..foes).for_each(|nth| s.comes(RAT + nth));
            let stuck = (0..HOUR).find_map(|second| {
                (0..foes).for_each(|nth| heals(&mut s.world, RAT + nth, second));
                let (nth, into) = (second / (turn + pause), second % (turn + pause));
                s.look((into < turn).then_some(RAT + nth % foes), false, false)
            });
            let stuck = stuck.unwrap_or_else(|| panic!("{foes}, each for {turn} seconds"));
            assert!(matches!(stuck.what, What::Fight { .. }), "{stuck:?}");
            assert!(s.now < 500.0 * f64::from(foes), "{foes}, each for {turn} seconds: at {}", s.now);
        }
    }

    #[test]
    fn to_and_fro_in_slow_motion_is_no_way_either() {
        let mut s = Setup::of(1.0, 7);
        let slowly = |world: &mut World, second: u32| {
            world.pos = Some(Position::new(1000 + (second / 160 % 2 * 8) as u16, 100, 7));
        };
        assert!(s.busy(None, HOUR, slowly).is_some());
    }

    #[test]
    fn defending_itself_against_a_player_is_not_called_off() {
        let mut s = Setup::new();
        fn hit(look: Look) -> Look {
            Look { target: Some(RAT), defends: true, ..look }
        }
        assert!((0..HOUR).all(|_| s.sees(hit).is_none()));
        assert!((0..HOUR).all(|_| s.sees(|look| Look { flees: true, ..hit(look) }).is_none()));
        // One that only stands there and heals is another matter.
        assert!((0..HOUR).any(|_| s.look(Some(RAT), false, false).is_some()));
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
            let said = brain.notes.drain(..).map(|note| note.log).find(|note| note.starts_with("gets nowhere"));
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
    fn what_it_has_begun_only_since_is_not_to_blame_for_an_old_fight() {
        let (mut brain, mut world) = in_the_street(TWO_THINGS, 8);
        assert_eq!(bitten(&mut brain, &mut world, 2, 60), None);
        brain.chooser.turned_for_tests(0, 60.0);
        bitten(&mut brain, &mut world, 60, 600).expect("it gives up");
        assert_eq!((brain.reflexes.target(), brain.chooser.current), (None, Some(0)));
        assert_eq!(brain.reflexes.all_in_vain(&world, 600.0), [RAT], "but the rat is let be");
    }

    #[test]
    fn what_it_wanted_to_do_is_not_to_blame_for_a_long_flight() {
        let gives_up = |what: What| {
            let (mut brain, world) = in_the_street(TWO_THINGS, 8);
            brain.chooser.turned_for_tests(0, 1.0);
            let stuck = Stuck { seconds: 200.0, what, tries: 1 };
            brain.status.activity = "private words in the activity".into();
            brain.does_something_else(&world, &stuck, world.pos.unwrap(), 300.0, &mut Vec::new());
            let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
            let report = crate::day::from_facts(facts);
            let expected = match what {
                What::Errand => "gave up go (errand stalled) 1",
                What::Flight { .. } => "gave up no goal (escape stalled) 1",
                What::Fight { .. } => "gave up go (fight stalled) 1",
            };
            assert!(report.contains(expected), "{report}");
            assert!(!report.contains("private words"));
            brain.chooser.current.is_none()
        };
        assert!(gives_up(What::Errand));
        assert!(gives_up(What::Fight { id: RAT, began: 2.0 }));
        assert!(!gives_up(What::Flight { fought: false }) && !gives_up(What::Flight { fought: true }));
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
        // The rat goes away, and what comes next is worth something.
        world.creatures.get_mut(&RAT).unwrap().visible = false;
        for second in at..at + 10 {
            brain.tick(&world, f64::from(second), &mut Vec::new());
            assert!(!brain.status.stuck.is_empty());
        }
        world.stats.experience += 5;
        brain.tick(&world, f64::from(at + 10), &mut Vec::new());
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
            assert!(!brain.notes.iter().any(|note| note.log.starts_with("gets nowhere")), "{step}: {:?}", brain.notes);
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
        // The way to another ground counts for as long as it takes, unless it has to rest.
        let (mut walking, far) = (out_hunting(), Position::new(105, 102, 7));
        stand_at(&mut walking.1, far);
        walking.0.plans[hunt].moves_on_for_tests();
        for second in 1..8 {
            walking.0.tick(&walking.1, walking.2 + f64::from(second), &mut Vec::new());
            assert!(walking.0.plans[hunt].is_after_something(), "{second}: {}", walking.0.status.activity);
        }
        has(&mut walking.1, 90, 100);
        walking.0.tick(&walking.1, walking.2 + 8.0, &mut Vec::new());
        assert!(!walking.0.plans[hunt].is_after_something(), "{}", walking.0.status.activity);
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
