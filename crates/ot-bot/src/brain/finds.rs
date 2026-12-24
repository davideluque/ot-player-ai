//! Things lying on the floor. A bot that sees something worth having picks it
//! up when that fits what it is doing: between two fights out hunting, or when
//! it lies a few steps from where the bot stands about in town.
//!
//! What it leaves alone: whatever the map itself put there (the wares on a
//! shop's table are not for taking), whatever lies where a bot may not walk,
//! and, for a good while, whatever it first saw with a real player in view:
//! that player may have dropped it, or be about to pick it up.

use super::pack::{Loot, BACK};
use crate::knowledge::Knowledge;
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::world::{Entry, World};
use ot_data::items::flag;
use ot_protocol::game::ClientMsg;
use ot_protocol::{CreatureKind, Item, Position};
use std::collections::HashMap;

/// Seen with a real player in view: theirs, for this long.
const REAL_PLAYERS_SECONDS: f64 = 600.0;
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
    asked: Option<f64>,
    walked: bool,
    /// Where it stood, when it means to go back there.
    home: Option<Position>,
}

/// What the bot has seen lying about, and the one thing it is going for.
#[derive(Default)]
pub struct Finds {
    seen: HashMap<(Position, u16), Seen>,
    job: Option<Job>,
    next_look: f64,
    hands_free_at: f64,
}

/// What the bot goes by when it looks at the floor.
pub struct Eyes<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    pub loot: &'a Loot,
    /// Whether a player of this name is one of the program's own bots.
    pub is_bot: &'a dyn Fn(&str) -> bool,
}

impl Eyes<'_> {
    /// The thing on top of what lies on a tile: the only one a hand can take.
    fn top(&self, at: Position) -> Option<(u8, Item)> {
        let lying = |item: &Item| self.world.items().get(item.id).is_some_and(|t| t.top_order == 0 && !t.is_ground());
        self.world.tiles.get(&at)?.iter().enumerate().find_map(|(i, entry)| match entry {
            Entry::Item(item) if lying(item) => Some((u8::try_from(i).ok()?, *item)),
            _ => None,
        })
    }

    fn wanted(&self, item: &Item, here: Position) -> bool {
        let Some(kind) = self.world.items().get(item.id) else { return false };
        if !kind.has(flag::PICKUPABLE) {
            return false;
        }
        let name = self.world.items().name(item.id).to_lowercase();
        self.loot.take.contains(&name)
            || (self.loot.food && self.knowledge.food(item.id).is_some())
            || self.loot.worth.is_some_and(|worth| self.knowledge.worth(item.id, here) >= worth.max(1))
    }

    /// The other players in view: where, and whether they are real ones.
    fn players(&self) -> Vec<(Position, bool)> {
        let others =
            self.world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.id != self.world.player_id);
        others.map(|c| (c.pos, !(self.is_bot)(&c.name))).collect()
    }

    fn somebody_on(&self, at: Position) -> bool {
        self.world.creature_at(at).is_some_and(|c| c.id != self.world.player_id)
    }
}

impl Finds {
    /// Looks about, and sees to one thing at a time: walks up and takes it.
    /// Returns whether it is busy with one. Only what lies within `reach` tiles
    /// is gone for; with `come_back` the bot returns to where it stood.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        eyes: &Eyes,
        reach: u32,
        come_back: bool,
        mover: &mut Mover,
        rng: &mut Rng,
        now: f64,
        out: &mut Vec<ClientMsg>,
    ) -> bool {
        let Some(here) = eyes.world.pos else { return false };
        // Nowhere to put it.
        if eyes.world.inventory[usize::from(BACK)].is_none() {
            self.job = None;
            return false;
        }
        if now >= self.next_look {
            self.next_look = now + LOOK_SECONDS;
            self.look(eyes, here, rng, now);
        }
        if self.job.is_none() {
            let players = eyes.players();
            let free = |at: Position| {
                let real_near =
                    |(p, real): &(Position, bool)| *real && p.z == at.z && p.distance(at) <= REAL_PLAYER_TILES;
                !players.iter().any(real_near) && !eyes.somebody_on(at)
            };
            let ripe = self.seen.iter().filter(|((at, _), seen)| {
                seen.not_before <= now && seen.last_seen >= now - 1.0 && at.z == here.z && at.distance(here) <= reach
            });
            let ripe = ripe.filter(|((at, _), _)| free(*at));
            let Some(((at, _), _)) = ripe.min_by_key(|((at, _), _)| at.distance(here)) else { return false };
            let Some((_, item)) = eyes.top(*at) else { return false };
            let home = come_back.then_some(here);
            self.job = Some(Job { at: *at, item, since: now, asked: None, walked: false, home });
            self.hands_free_at = now + rng.range(0.4, 1.2);
        }
        let Some(job) = self.job.as_mut() else { return false };
        let top = eyes.top(job.at);
        let still_there = top.is_some_and(|(_, item)| item == job.item);
        // Taken (by this bot or by another), or the moment has passed.
        if !still_there || now - job.since > JOB_SECONDS || eyes.somebody_on(job.at) {
            let key = (job.at, job.item.id);
            let home = job.home;
            if still_there {
                self.leave(key, now);
            } else {
                self.seen.remove(&key);
            }
            self.job = None;
            if let Some(home) = home.filter(|home| *home != here) {
                mover.go(home, 0, now);
            }
            return false;
        }
        if here.z != job.at.z || here.distance(job.at) > 1 {
            let under_way = mover.goal() == Some(job.at) && *mover.state() == MoveState::Moving;
            if !under_way && job.walked {
                // No way to it.
                let key = (job.at, job.item.id);
                self.leave(key, now);
                self.job = None;
                return false;
            }
            if !under_way {
                mover.go(job.at, 1, now);
                job.walked = true;
            }
            return true;
        }
        if now < self.hands_free_at {
            return true;
        }
        match job.asked {
            None => {
                let (stack_pos, item) = top.expect("it is still there");
                let to = Position { x: 0xFFFF, y: BACK, z: 0 };
                let count = item.count().min(100) as u8;
                out.push(ClientMsg::MoveThing { from: job.at, item_id: item.id, stack_pos, to, count });
                job.asked = Some(now);
            }
            // Too heavy, no room: whatever the reason, not this one.
            Some(asked) if now - asked > ANSWER_SECONDS => {
                let key = (job.at, job.item.id);
                let home = job.home;
                self.leave(key, now);
                self.job = None;
                if let Some(home) = home.filter(|home| *home != here) {
                    mover.go(home, 0, now);
                }
                return false;
            }
            Some(_) => {}
        }
        true
    }

    /// Whatever it was going for stays where it is.
    pub fn forget_the_job(&mut self) {
        self.job = None;
    }

    fn leave(&mut self, key: (Position, u16), now: f64) {
        if let Some(seen) = self.seen.get_mut(&key) {
            seen.not_before = now + LEFT_SECONDS;
        }
    }

    /// Notes what lies about, and from when on each thing may be taken.
    fn look(&mut self, eyes: &Eyes, here: Position, rng: &mut Rng, now: f64) {
        let players = eyes.players();
        let real_about = players.iter().any(|(_, real)| *real);
        for at in eyes.world.tiles.keys().filter(|at| at.z == here.z) {
            let Some((_, item)) = eyes.top(*at) else { continue };
            // Not what the map put there, and not from where a bot may not walk.
            if !eyes.wanted(&item, here) || eyes.knowledge.is_placed(*at, item.id) || !eyes.knowledge.walkable(*at) {
                continue;
            }
            let bot_near = players.iter().any(|(p, real)| !real && p.z == at.z && p.distance(*at) <= NEAR_TILES);
            let seen = self.seen.entry((*at, item.id)).or_insert_with(|| {
                let wait = if real_about {
                    REAL_PLAYERS_SECONDS
                } else if bot_near {
                    OTHERS_SECONDS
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
            if in_view && !there {
                return false;
            }
            now - seen.last_seen < FORGET_SECONDS
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::tests::knowledge;
    use crate::world::tests::{creature, world, NUGGET, OLD_SHOE};
    use ot_protocol::game::server::ServerMsg;
    use ot_protocol::Thing;

    const ROW: [&str; 1] = ["......."];

    /// A bot at 100,100 with a backpack on, and a nugget lying three steps east.
    fn scene() -> (World, Position) {
        let mut world = world();
        world.inventory[usize::from(BACK)] = Some(Item::new(1));
        let at = Position::new(103, 100, 7);
        let nugget = Thing::Item(Item::new(NUGGET));
        world.apply(ServerMsg::TileAdd { pos: at, stack_pos: 1, thing: nugget }, 0.0, &mut Vec::new());
        (world, at)
    }

    fn arrives(world: &mut World, id: u32, name: &str, x: u16) {
        let pos = Position::new(x, 100, 7);
        world.apply(
            ServerMsg::TileAdd { pos, stack_pos: 1, thing: creature(id, name, false, 0) },
            0.0,
            &mut Vec::new(),
        );
    }

    fn run(finds: &mut Finds, world: &World, knowledge: &Knowledge, from: f64, seconds: f64) -> Vec<ClientMsg> {
        let loot = Loot { take: vec!["gold nugget".into()], food: false, worth: None, keep: Vec::new() };
        let is_bot = |name: &str| name.starts_with("Bot");
        let eyes = Eyes { world, knowledge, loot: &loot, is_bot: &is_bot };
        let (mut mover, mut rng, mut out) = (Mover::default(), Rng::seeded(3), Vec::new());
        for tick in 0..(seconds * 10.0) as u32 {
            finds.tick(&eyes, 6, false, &mut mover, &mut rng, from + f64::from(tick) * 0.1, &mut out);
        }
        out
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
        let to = Position { x: 0xFFFF, y: BACK, z: 0 };
        assert_eq!(out, [ClientMsg::MoveThing { from: at, item_id: NUGGET, stack_pos: 1, to, count: 1 }]);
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
        world.apply(ServerMsg::TileAdd { pos: at, stack_pos: 1, thing: shoe }, 0.0, &mut Vec::new());
        let mut finds = Finds::default();
        assert!(run(&mut finds, &world, &knowledge, 0.0, 60.0).is_empty());
        // And without a backpack there is nowhere to put anything.
        let (mut world, _) = scene();
        world.pos = Some(Position::new(102, 100, 7));
        world.inventory[usize::from(BACK)] = None;
        assert!(run(&mut Finds::default(), &world, &knowledge, 0.0, 60.0).is_empty());
    }
}
