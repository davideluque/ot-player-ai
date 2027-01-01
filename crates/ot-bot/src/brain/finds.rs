//! Things lying on the floor. A bot that sees something worth having picks it
//! up when that fits what it is doing: between two fights out hunting, or when
//! it lies a few steps from where the bot stands about in town.
//!
//! What it leaves alone: whatever the map itself put there (the wares on a
//! shop's table are not for taking), whatever lies where a bot may not walk,
//! and, for a good while, whatever it first saw with a real player in view:
//! that player may have dropped it, or be about to pick it up.

use super::pack::{Loot, Pack, BACK};
use super::{bodies, Brain};
use crate::knowledge::Knowledge;
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::world::{Entry, World};
use ot_data::items::flag;
use ot_game::Deed;
use ot_game::{CreatureKind, Item, Place, Position};
use std::collections::HashMap;

/// Seen with a real player in view: theirs, for this long.
const REAL_PLAYERS_SECONDS: f64 = 600.0;
/// And up to this much longer: nobody watches the clock for it.
const REAL_PLAYERS_SLACK: f64 = 240.0;
/// Seen with another bot near it: that one gets the first chance.
const OTHERS_SECONDS: f64 = 60.0;
/// Nobody about: still a moment before a bot notices and makes up its mind.
const NOTICE_SECONDS: (f64, f64) = (4.0, 20.0);
/// Nothing is taken from under a real player's feet, or near them.
const REAL_PLAYER_TILES: u32 = 3;
/// A bot this near a thing is taken to have a claim on it.
const NEAR_TILES: u32 = 5;
/// The server's answer to a hand on the thing comes within this long, or not at all.
const ANSWER_SECONDS: f64 = 2.0;
/// Too heavy, no room, no way to it: not tried again for this long.
const LEFT_SECONDS: f64 = 600.0;
/// One thing takes no longer than this, the walk included.
const JOB_SECONDS: f64 = 25.0;
/// What it has not seen for this long is forgotten.
const FORGET_SECONDS: f64 = 900.0;
/// Back at its place within this long, or it stays where it is.
const HOME_SECONDS: f64 = 20.0;
/// It looks about this often.
const LOOK_SECONDS: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    not_before: f64,
    last_seen: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Job {
    at: Position,
    item: Item,
    since: f64,
    ready_at: f64,
    asked: Option<f64>,
    walked: bool,
}

/// What the bot has seen lying about, and the one thing it is going for.
#[derive(Default)]
pub struct Finds {
    seen: HashMap<(Position, u16), Seen>,
    job: Option<Job>,
    /// Where it stood when it left its place for something, and since when it
    /// has been on its way back there.
    home: Option<(Position, Option<f64>)>,
    next_look: f64,
    /// What it took since this was last asked: the item, and how many of it only
    /// because a shop pays for them.
    taken: Vec<(u16, u32)>,
}

/// What the bot goes by when it looks at the floor.
pub struct Eyes<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    pub loot: &'a Loot,
    /// Whether a player of this name is one of the program's own bots.
    pub is_bot: &'a dyn Fn(&str) -> bool,
}

/// The thing on top of what lies on a tile, and its place there: the only one a
/// hand can take.
pub fn top_of(world: &World, at: Position) -> Option<(u8, Item)> {
    let lying = |item: &Item| world.items().get(item.id).is_some_and(|t| t.top_order == 0 && !t.is_ground());
    world.tiles.get(&at)?.iter().enumerate().find_map(|(i, entry)| match entry {
        Entry::Item(item) if lying(item) => Some((u8::try_from(i).ok()?, *item)),
        _ => None,
    })
}

impl Eyes<'_> {
    fn top(&self, at: Position) -> Option<(u8, Item)> {
        top_of(self.world, at)
    }

    /// Kept for itself. The food limit applies only to bodies.
    fn kept(&self, item: &Item) -> bool {
        let name = self.world.items().name(item.id).to_lowercase();
        self.loot.take.contains(&name) || (self.loot.food > 0 && self.knowledge.food(item.id).is_some())
    }

    fn wanted(&self, item: &Item, here: Position, pack: &Pack) -> bool {
        let pickupable = self.world.items().get(item.id).is_some_and(|kind| kind.has(flag::PICKUPABLE));
        pickupable
            && (self.kept(item)
                || pack.is_better(self.world, item.id)
                || (!pack.collectible(self.loot, self.world, self.knowledge, item.id)
                    && pack.to_sell(self.loot, self.world, self.knowledge, here, item.id)))
    }

    /// Not what the map put there, not from where a bot may not walk or cannot
    /// just now, and not from under somebody's feet.
    fn free_to_take(&self, at: Position, item: &Item, here: Position, pack: &Pack) -> bool {
        !pack.dropped.contains_key(&(at, item.id))
            && self.wanted(item, here, pack)
            && !self.knowledge.is_placed(at, item.id)
            && self.knowledge.walkable(at)
            && (self.world.walkable(at) || self.world.pos == Some(at))
            && !self.world.creature_at(at).is_some_and(|c| c.id != self.world.player_id)
    }

    /// The other players in view: where, and whether they are real ones.
    fn players(&self) -> Vec<(Position, bool)> {
        let others =
            self.world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.id != self.world.player_id);
        others.map(|c| (c.pos, !(self.is_bot)(&c.name))).collect()
    }

    fn real_player_near(&self, at: Position) -> bool {
        self.players().iter().any(|(p, real)| *real && p.z == at.z && p.distance(at) <= REAL_PLAYER_TILES)
    }
}

impl Finds {
    /// Notes what lies about, whatever the bot is doing: a thing dropped while
    /// it was busy is still known to have been dropped by somebody.
    pub fn watch(&mut self, eyes: &Eyes, pack: &Pack, rng: &mut Rng, now: f64) {
        let Some(here) = eyes.world.pos else { return };
        if now >= self.next_look {
            self.next_look = now + LOOK_SECONDS;
            self.look(eyes, pack, here, rng, now);
        }
    }

    /// Sees to one thing at a time: walks up and takes it. Returns whether it is
    /// busy. Only what lies within `reach` tiles is gone for; with `come_back`
    /// the bot returns to where it stood. With `hold` it keeps its hands still:
    /// something else is waiting for the server's answer.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        eyes: &Eyes,
        reach: u32,
        come_back: bool,
        hold: bool,
        pack: &mut Pack,
        mover: &mut Mover,
        rng: &mut Rng,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> bool {
        let Some(here) = eyes.world.pos else { return false };
        self.watch(eyes, pack, rng, now);
        if !come_back {
            self.home = None;
        }
        // Nowhere to put it.
        if eyes.world.inventory[BACK].is_none() {
            self.job = None;
        } else if self.job.is_none() {
            self.job = self.choose(eyes, pack, here, reach, now, rng);
            if self.job.is_some() && come_back && self.home.is_none() {
                self.home = Some((here, None));
            }
        }
        let Some(job) = self.job.as_mut() else { return self.go_home(here, mover, now) };
        let key = (job.at, job.item.id);
        let top = eyes.top(job.at);
        let lies_there = top.is_some_and(|(_, item)| item == job.item);
        if !lies_there {
            // Gone, or fewer of it: after the bot put its hand on it, that was the bot.
            if job.asked.is_some() {
                let left = top.filter(|(_, item)| item.id == job.item.id).map_or(0, |(_, item)| item.count());
                let got = job.item.count().saturating_sub(left);
                let sells = pack.to_sell(eyes.loot, eyes.world, eyes.knowledge, here, job.item.id);
                let for_a_shop = if sells { got } else { 0 };
                self.taken.push((job.item.id, for_a_shop));
            }
            self.seen.remove(&key);
            self.job = None;
            return self.go_home(here, mover, now);
        }
        // The moment has passed: somebody came near, stands on it, or it took too long.
        let ripe = self.seen.get(&key).is_some_and(|seen| seen.not_before <= now);
        let may = ripe && eyes.free_to_take(job.at, &job.item, here, pack) && !eyes.real_player_near(job.at);
        let unanswered = job.asked.is_some_and(|asked| now - asked > ANSWER_SECONDS);
        if !may || unanswered || now - job.since > JOB_SECONDS {
            // Too heavy, no room, no way: not tried again for a while.
            if may {
                self.leave(key, now);
            }
            self.job = None;
            return self.go_home(here, mover, now);
        }
        let things = &eyes.world.rules.things;
        if here.z != job.at.z || here.distance(job.at) > things.reach {
            let under_way = mover.goal() == Some(job.at) && *mover.state() == MoveState::Moving;
            if !under_way && job.walked {
                // No way to it.
                self.leave(key, now);
                self.job = None;
                return self.go_home(here, mover, now);
            }
            if !under_way {
                mover.go(job.at, things.reach, now);
                job.walked = true;
            }
            return true;
        }
        if now < job.ready_at || hold || job.asked.is_some() || !pack.hands_free(now) {
            return true;
        }
        let (stack, item) = top.expect("it lies there");
        let (from, to) = (Place::Ground { pos: job.at, stack }, Place::Worn(BACK));
        let count = item.count().min(things.pile) as u8;
        out.push(Deed::MoveThing { from, item_id: item.id, to, count });
        pack.asks(now, rng);
        job.asked = Some(now);
        true
    }

    /// Whatever it was going for stays where it is, and it goes nowhere for it.
    pub fn forget_the_job(&mut self) {
        (self.job, self.home) = (None, None);
    }

    /// The place it left for something and means to come back to.
    pub fn home(&self) -> Option<Position> {
        self.home.map(|(home, _)| home)
    }

    /// What it took since this was last asked: each item, and how many of it only
    /// because a shop pays for them.
    pub fn taken(&mut self) -> Vec<(u16, u32)> {
        std::mem::take(&mut self.taken)
    }

    /// The nearest thing within reach that may be taken now.
    fn choose(&self, eyes: &Eyes, pack: &Pack, here: Position, reach: u32, now: f64, rng: &mut Rng) -> Option<Job> {
        let near = |at: &Position| at.z == here.z && at.distance(here) <= reach;
        let ripe = self.seen.iter().filter(|((at, _), seen)| seen.not_before <= now && near(at));
        // Only what is still on top there: what lay under it is another matter.
        let lying = ripe.filter_map(|((at, id), _)| {
            let (_, item) = eyes.top(*at).filter(|(_, item)| item.id == *id)?;
            (eyes.free_to_take(*at, &item, here, pack) && !eyes.real_player_near(*at)).then_some((*at, item))
        });
        let (at, item) = lying.min_by_key(|(at, item)| (at.distance(here), at.x, at.y, item.id))?;
        let ready_at = now + rng.range(0.4, 1.2);
        Some(Job { at, item, since: now, ready_at, asked: None, walked: false })
    }

    /// Back to where it stood, if it left its place. Returns whether it is on its way.
    fn go_home(&mut self, here: Position, mover: &mut Mover, now: f64) -> bool {
        let Some((home, since)) = self.home.as_mut() else { return false };
        let since = *since.get_or_insert(now);
        if here == *home || now - since > HOME_SECONDS {
            self.home = None;
            return false;
        }
        if mover.goal() != Some(*home) || *mover.state() != MoveState::Moving {
            mover.go(*home, 0, now);
        }
        true
    }

    fn leave(&mut self, key: (Position, u16), now: f64) {
        if let Some(seen) = self.seen.get_mut(&key) {
            seen.not_before = now + LEFT_SECONDS;
        }
    }

    /// Notes what lies about, and from when on each thing may be taken.
    fn look(&mut self, eyes: &Eyes, pack: &Pack, here: Position, rng: &mut Rng, now: f64) {
        let players = eyes.players();
        let real_about = players.iter().any(|(_, real)| *real);
        for at in eyes.world.tiles.keys().filter(|at| at.z == here.z) {
            let Some((_, item)) = eyes.top(*at) else { continue };
            if !eyes.wanted(&item, here, pack)
                || eyes.knowledge.is_placed(*at, item.id)
                || !eyes.knowledge.walkable(*at)
            {
                continue;
            }
            let bot_near = players.iter().any(|(p, real)| !real && p.z == at.z && p.distance(*at) <= NEAR_TILES);
            let seen = self.seen.entry((*at, item.id)).or_insert_with(|| {
                // Never on the dot: a while after the time is up.
                let wait = if real_about {
                    REAL_PLAYERS_SECONDS + rng.range(0.0, REAL_PLAYERS_SLACK)
                } else if bot_near {
                    OTHERS_SECONDS + rng.range(NOTICE_SECONDS.0, NOTICE_SECONDS.1)
                } else {
                    rng.range(NOTICE_SECONDS.0, NOTICE_SECONDS.1)
                };
                Seen { not_before: now + wait, last_seen: now }
            });
            seen.last_seen = now;
            // A real player comes by while it lies there: theirs to take first.
            if real_about {
                seen.not_before = seen.not_before.max(now + OTHERS_SECONDS);
            }
        }
        // Gone from where the bot can see it lie: taken; long out of sight: forgotten.
        let world = eyes.world;
        self.seen.retain(|(at, id), seen| {
            let in_view = world.tiles.contains_key(at) && world.sees(*at);
            let there = eyes.top(*at).is_some_and(|(_, item)| item.id == *id);
            (!in_view || there) && now - seen.last_seen < FORGET_SECONDS
        });
    }
}

impl Brain {
    pub(super) fn watch_loot(
        &mut self,
        world: &World,
        gives_way: bool,
        is_bot: &dyn Fn(&str) -> bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> bool {
        let mood = self.behavior.mood.is_some() && (self.bored() || self.mood_over());
        if !self.hunts_players() && !mood {
            // The owner may have switched it off just now.
            self.pack.leave_prey(out);
        }
        // What lies about is noted whatever the bot is doing: a thing dropped
        // while it fought is still known to have been dropped by somebody.
        let steals_from_real = self.behavior.temperaments.steal_from_real_players && !gives_way;
        if let Some(loot) = &self.behavior.pack.loot {
            let eyes = Eyes { world, knowledge: &self.shared.knowledge, loot, is_bot };
            self.finds.watch(&eyes, &self.pack, &mut self.rng, now);
            let players_too = steals_from_real;
            let (knowledge, is_bot) = (&*self.shared.knowledge, is_bot);
            let curious = bodies::curiosity(self.personality.greedy);
            let eyes = bodies::Eyes { world, knowledge, is_bot, curious, players_too };
            let given_up = self.pack.minds_whose_it_is(&eyes, &mut self.rng, now, out);
            if given_up.is_some_and(|at| self.mover.goal() == Some(at)) {
                self.mover.stop();
            }
        }
        steals_from_real
    }

    /// With `calm` nothing is at the bot.
    pub(super) fn loot_after_fight(
        &mut self,
        world: &World,
        own_plans: bool,
        calm: bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> bool {
        // What a hunted player dropped comes before any plan, and is worth a few steps.
        if let (Some(loot), true) = (&self.behavior.pack.loot, calm && self.pack.has_prey()) {
            // It takes the walk away from the plan, which sets out afresh afterwards.
            if let (Some(cur), false) = (self.chooser.current, self.pack.at_prey()) {
                self.plans[cur].reset(&mut self.mover, &mut self.voice);
            }
            let (knowledge, hold) = (&self.shared.knowledge, self.reflexes.remedy_pending(now));
            if self.pack.loot_with(
                loot,
                Some(&self.behavior.reflexes),
                world,
                knowledge,
                &mut self.mover,
                &mut self.rng,
                hold,
                now,
                out,
            ) {
                self.mover.tick(world, now, &mut self.rng, out);
                self.status.activity = "looting".into();
                self.status.doing = "hunting".into();
                self.voice.tick(now, out);
                return true;
            }
        }
        // The fight is over: what fell right here is seen to before going on. A plan
        // that hunts does so by itself, and goes further for it.
        if let (Some(loot), false) = (&self.behavior.pack.loot, self.plan_fights || !own_plans) {
            let (knowledge, hold) = (&self.shared.knowledge, self.reflexes.remedy_pending(now));
            // What it was fighting has just fallen, and nothing else is at it.
            self.pack.watch_on_the_way(world, knowledge, None, now);
            if self.pack.loot_in_reach(loot, world, knowledge, &mut self.mover, &mut self.rng, hold, now, out) {
                self.status.activity = "looting".into();
                self.status.doing = "hunting".into();
                self.voice.tick(now, out);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::tests::knowledge;
    use crate::world::tests::{creature, world, NUGGET, OLD_SHOE};
    use ot_game::Report;
    use ot_game::Thing;

    const ROW: [&str; 1] = ["......."];

    /// A bot at 100,100 with a backpack on, and a nugget lying three steps east.
    fn scene() -> (World, Position) {
        let mut world = world();
        world.inventory[BACK] = Some(Item::new(1));
        let at = Position::new(103, 100, 7);
        let nugget = Thing::Item(Item::new(NUGGET));
        world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing: nugget }, 0.0, &mut Vec::new());
        (world, at)
    }

    fn arrives(world: &mut World, id: u32, name: &str, x: u16) {
        let pos = Position::new(x, 100, 7);
        world.apply(Report::TileAdd { pos, stack_pos: 1, thing: creature(id, name, false, 0) }, 0.0, &mut Vec::new());
    }

    fn run(finds: &mut Finds, world: &World, knowledge: &Knowledge, from: f64, seconds: f64) -> Vec<Deed> {
        run_wanting(&["gold nugget"], finds, world, knowledge, from, seconds)
    }

    fn run_wanting(
        take: &[&str],
        finds: &mut Finds,
        world: &World,
        knowledge: &Knowledge,
        from: f64,
        seconds: f64,
    ) -> Vec<Deed> {
        let take = take.iter().map(|name| name.to_string()).collect();
        let loot = Loot { take, free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
        let is_bot = |name: &str| name.starts_with("Bot");
        let eyes = Eyes { world, knowledge, loot: &loot, is_bot: &is_bot };
        let (mut mover, mut rng, mut out) = (Mover::default(), Rng::seeded(3), Vec::new());
        let mut pack = Pack::default();
        for tick in 0..(seconds * 10.0) as u32 {
            let now = from + f64::from(tick) * 0.1;
            finds.tick(&eyes, 6, false, false, &mut pack, &mut mover, &mut rng, now, &mut out);
        }
        out
    }

    #[test]
    fn a_find_waits_for_free_hands_and_keeps_them_busy_only_when_asked_for() {
        let (mut world, at) = scene();
        world.pos = Some(Position::new(102, 100, 7));
        let knowledge = knowledge(&ROW);
        let loot = Loot { take: vec!["gold nugget".into()], free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
        let eyes = Eyes { world: &world, knowledge: &knowledge, loot: &loot, is_bot: &|_| false };
        let (mut finds, mut pack) = (Finds::default(), Pack::default());
        let (mut mover, mut rng, mut out) = (Mover::default(), Rng::seeded(3), Vec::new());
        finds.watch(&eyes, &pack, &mut rng, 0.0);
        finds.tick(&eyes, 6, false, false, &mut pack, &mut mover, &mut rng, 21.0, &mut out);
        pack.asks(23.0, &mut rng);
        assert!(finds.tick(&eyes, 6, false, false, &mut pack, &mut mover, &mut rng, 23.1, &mut out));
        assert!(out.is_empty());
        assert_eq!(pack.last_request(), 23.0);
        assert!(finds.tick(&eyes, 6, false, false, &mut pack, &mut mover, &mut rng, 26.0, &mut out));
        let (from, to) = (Place::Ground { pos: at, stack: 1 }, Place::Worn(BACK));
        assert_eq!(out, [Deed::MoveThing { from, item_id: NUGGET, to, count: 1 }]);
        assert_eq!(pack.last_request(), 26.0);
        assert!(!pack.hands_free(26.1));
    }

    #[test]
    fn what_it_dropped_is_left_alone_even_after_the_usual_wait() {
        let (mut world, at) = scene();
        world.pos = Some(Position::new(102, 100, 7));
        let knowledge = knowledge(&ROW);
        let loot = Loot { take: vec!["gold nugget".into()], free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
        let eyes = Eyes { world: &world, knowledge: &knowledge, loot: &loot, is_bot: &|_| false };
        let (mut finds, mut pack, mut rng) = (Finds::default(), Pack::default(), Rng::seeded(3));
        pack.dropped.insert((at, NUGGET), 0.0);
        finds.watch(&eyes, &pack, &mut rng, 1.0);
        assert!(finds.choose(&eyes, &pack, world.pos.unwrap(), 6, 60.0, &mut rng).is_none());
        pack.dropped.clear();
        assert!(finds.choose(&eyes, &pack, world.pos.unwrap(), 6, 60.0, &mut rng).is_some());
    }

    #[test]
    fn something_worth_having_is_picked_up_after_a_moment() {
        let (mut world, at) = scene();
        let knowledge = knowledge(&ROW);
        let mut finds = Finds::default();
        assert!(run(&mut finds, &world, &knowledge, 0.0, 3.0).is_empty(), "not at once");
        // Beside it (the walk there is the mover's business), it takes it: once.
        world.pos = Some(Position::new(102, 100, 7));
        let out = run(&mut finds, &world, &knowledge, 3.0, 23.0);
        let (from, to) = (Place::Ground { pos: at, stack: 1 }, Place::Worn(BACK));
        assert_eq!(out, [Deed::MoveThing { from, item_id: NUGGET, to, count: 1 }]);
        // The server never moved it (too heavy, say): it is left where it lies.
        assert!(run(&mut finds, &world, &knowledge, 26.0, 120.0).is_empty());
    }

    #[test]
    fn what_a_real_player_may_have_dropped_is_left_alone() {
        let (mut world, _) = scene();
        let knowledge = knowledge(&ROW);
        world.pos = Some(Position::new(102, 100, 7));
        arrives(&mut world, 0x1000_0010, "Ana", 97);
        let mut finds = Finds::default();
        assert!(run(&mut finds, &world, &knowledge, 0.0, 300.0).is_empty(), "a real player is in view");
        // Another bot near it gets the first chance, but only for a minute.
        let (mut world, _) = scene();
        world.pos = Some(Position::new(102, 100, 7));
        arrives(&mut world, 0x1000_0011, "Bot 2", 105);
        let mut finds = Finds::default();
        assert!(run(&mut finds, &world, &knowledge, 0.0, 50.0).is_empty());
        assert_eq!(run(&mut finds, &world, &knowledge, 50.0, 30.0).len(), 1);
    }

    #[test]
    fn a_thing_seen_while_busy_is_remembered_and_a_player_who_comes_near_stops_the_hand() {
        // The bot is busy (nobody asks it to pick anything up) while a real
        // player stands by the nugget; then the player leaves.
        let (mut world, _) = scene();
        let knowledge = knowledge(&ROW);
        world.pos = Some(Position::new(102, 100, 7));
        arrives(&mut world, 0x1000_0010, "Ana", 104);
        let loot = Loot { take: vec!["gold nugget".into()], free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
        let is_bot = |name: &str| name.starts_with("Bot");
        let mut finds = Finds::default();
        finds.watch(
            &Eyes { world: &world, knowledge: &knowledge, loot: &loot, is_bot: &is_bot },
            &Pack::default(),
            &mut Rng::seeded(1),
            0.0,
        );
        let gone = Report::TileRemove { pos: Position::new(104, 100, 7), stack_pos: 1 };
        world.apply(gone, 1.0, &mut Vec::new());
        assert!(run(&mut finds, &world, &knowledge, 1.0, 300.0).is_empty(), "she was there when it was first seen");
        // Ten minutes on it is anybody's; but she walks up just as the bot reaches for it.
        let mut fresh = Finds::default();
        let (mut world, _) = scene();
        world.pos = Some(Position::new(100, 100, 7));
        assert!(run(&mut fresh, &world, &knowledge, 0.0, 25.0).is_empty(), "too far to take: it only walks");
        arrives(&mut world, 0x1000_0010, "Ana", 105);
        world.pos = Some(Position::new(102, 100, 7));
        assert!(run(&mut fresh, &world, &knowledge, 25.0, 30.0).is_empty(), "she is two steps from it now");
    }

    #[test]
    fn what_comes_to_light_under_a_thing_is_not_taken_for_it() {
        // The nugget is the map's own, and somebody dropped a shoe on it. This
        // bot would take either, were they anybody's.
        let (mut world, at) = scene();
        world.pos = Some(Position::new(102, 100, 7));
        let mut knowledge = knowledge(&ROW);
        knowledge.place(at, NUGGET);
        let shoe = Thing::Item(Item::new(OLD_SHOE));
        world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing: shoe }, 0.0, &mut Vec::new());
        let both = ["gold nugget", "old shoe"];
        let mut finds = Finds::default();
        let (mut out, mut now) = (Vec::new(), 0.0);
        while out.is_empty() && now < 30.0 {
            out = run_wanting(&both, &mut finds, &world, &knowledge, now, 0.1);
            now += 0.1;
        }
        let (from, to) = (Place::Ground { pos: at, stack: 1 }, Place::Worn(BACK));
        assert_eq!(out, [Deed::MoveThing { from, item_id: OLD_SHOE, to, count: 1 }]);
        // The server gives it the shoe; the nugget under it stays where the map put it.
        world.apply(Report::TileRemove { pos: at, stack_pos: 1 }, now, &mut Vec::new());
        assert!(run_wanting(&both, &mut finds, &world, &knowledge, now, 60.0).is_empty());
        assert_eq!(finds.taken(), [(OLD_SHOE, 0)], "kept, not for a shop");
    }

    #[test]
    fn what_the_map_put_there_and_what_is_worth_nothing_stays() {
        let (mut world, at) = scene();
        world.pos = Some(Position::new(102, 100, 7));
        let mut placed = knowledge(&ROW);
        placed.place(at, NUGGET);
        let mut finds = Finds::default();
        assert!(run(&mut finds, &world, &placed, 0.0, 60.0).is_empty(), "the map's own things are not for taking");
        // An old shoe lies on top of the nugget: neither is taken.
        let knowledge = knowledge(&ROW);
        let shoe = Thing::Item(Item::new(OLD_SHOE));
        world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing: shoe }, 0.0, &mut Vec::new());
        let mut finds = Finds::default();
        assert!(run(&mut finds, &world, &knowledge, 0.0, 60.0).is_empty());
        // And without a backpack there is nowhere to put anything.
        let (mut world, _) = scene();
        world.pos = Some(Position::new(102, 100, 7));
        world.inventory[BACK] = None;
        assert!(run(&mut Finds::default(), &world, &knowledge, 0.0, 60.0).is_empty());
    }
}
