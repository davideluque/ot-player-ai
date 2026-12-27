//! Bodies that just lie there. Most people who pass one out hunting have a look what is
//! left in it, the greedy nearly always, the modest now and then.
//!
//! What it leaves alone: what it killed or looked into itself, what the map put there,
//! and whatever somebody still looks after. With a real player in view it is theirs for a
//! good while; with another bot near, theirs until some time after they have gone.

use super::pack::body_on;
use crate::knowledge::Knowledge;
use crate::rng::Rng;
use crate::world::World;
use ot_game::{CreatureKind, Position};
use std::collections::HashMap;

/// It looks about this often.
const LOOK_SECONDS: f64 = 1.0;
/// A body further off than this is not worth the way.
const REACH_TILES: u32 = 6;
/// Whoever is this near to a body looks after it.
const NEAR_TILES: u32 = 5;
/// Nobody there any more: how long before a bot takes it for left behind, least and most.
const LEFT_BEHIND_SECONDS: (f64, f64) = (6.0, 40.0);
/// Seen with a real player in view: theirs, for this long and up to half as much again.
const REAL_PLAYERS_SECONDS: f64 = 600.0;
/// What it has not seen for this long is forgotten.
const FORGET_SECONDS: f64 = 900.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lying {
    /// Whether it cares to look: made up once for each body.
    tempts: bool,
    not_before: f64,
    /// How long after the last one has left it.
    waits: f64,
    last_seen: f64,
}

/// What the bot goes by.
pub struct Eyes<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    /// Whether a player of this name is one of the program's own bots.
    pub is_bot: &'a dyn Fn(&str) -> bool,
    /// How likely it looks into a body that lies there, 0 to 1.
    pub curious: f64,
    /// Whether it also looks into what a fallen player has left. Whose that was nobody
    /// can see from the body.
    pub players_too: bool,
}

/// How likely a bot of this greed looks into a body it passes.
pub fn curiosity(greedy: f64) -> f64 {
    0.25 + 0.65 * greedy.clamp(0.0, 1.0)
}

#[derive(Debug, Default)]
pub struct Bodies {
    seen: HashMap<Position, Lying>,
    next_look: f64,
}

impl Bodies {
    /// It has seen to this one, or has no business with it.
    pub fn is_done_with(&mut self, at: Position, now: f64) {
        self.seen.insert(at, Lying { tempts: false, not_before: 0.0, waits: 0.0, last_seen: now });
    }

    /// Notes what lies about. To be called on every step of a hunt, whatever it is doing.
    pub fn watch(&mut self, eyes: &Eyes, rng: &mut Rng, now: f64) {
        let Some(here) = eyes.world.pos.filter(|_| now >= self.next_look) else { return };
        self.next_look = now + LOOK_SECONDS;
        let others = eyes.world.visible_creatures();
        let others = others.filter(|c| c.kind == CreatureKind::Player && c.id != eyes.world.player_id);
        let others: Vec<(Position, bool)> = others.map(|c| (c.pos, !(eyes.is_bot)(&c.name))).collect();
        let real_about = others.iter().any(|(_, real)| *real);
        for at in eyes.world.tiles.keys().filter(|at| at.z == here.z) {
            let Some(item) = body(eyes, *at) else { continue };
            if eyes.knowledge.is_placed(*at, item) {
                continue;
            }
            let lying = self.seen.entry(*at).or_insert_with(|| {
                let players = eyes.world.rules.things.is_a_players_body(&eyes.world.items().name(item).to_lowercase());
                let tempts = rng.chance(eyes.curious) && (eyes.players_too || !players);
                let waits = rng.range(LEFT_BEHIND_SECONDS.0, LEFT_BEHIND_SECONDS.1);
                // For a moment the server keeps it for whoever killed it.
                let not_before = now + waits.max(eyes.world.rules.things.body_owner_seconds);
                Lying { tempts, not_before, waits, last_seen: now }
            });
            lying.last_seen = now;
            let near = others.iter().any(|(p, _)| p.z == at.z && p.distance(*at) <= NEAR_TILES);
            if real_about {
                let theirs = REAL_PLAYERS_SECONDS * (1.0 + 0.5 * lying.waits / LEFT_BEHIND_SECONDS.1);
                lying.not_before = lying.not_before.max(now + theirs);
            } else if near {
                lying.not_before = lying.not_before.max(now + lying.waits);
            }
        }
        // Rotted away where the bot can see it, or long out of sight.
        let world = eyes.world;
        self.seen.retain(|at, lying| {
            let gone = world.tiles.contains_key(at) && world.sees(*at) && body(eyes, *at).is_none();
            !gone && now - lying.last_seen < FORGET_SECONDS
        });
    }

    /// The nearest body that nobody looks after and that it cares to look into.
    pub fn left_behind(&self, eyes: &Eyes, now: f64) -> Option<Position> {
        let here = eyes.world.pos?;
        let ripe = self.seen.iter().filter(|(_, lying)| lying.tempts && lying.not_before <= now);
        let near = ripe.map(|(at, _)| *at).filter(|at| at.z == here.z && at.distance(here) <= REACH_TILES);
        let open = near.filter(|at| body(eyes, *at).is_some() && eyes.knowledge.walkable(*at));
        open.min_by_key(|at| (at.distance(here), at.x, at.y))
    }
}

/// What lies there, if that is a body by its name: a chest is none.
fn body(eyes: &Eyes, at: Position) -> Option<u16> {
    let (_, item) = body_on(eyes.world, at)?;
    eyes.world.rules.things.names_a_body(&eyes.world.items().name(item).to_lowercase()).then_some(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::tests::knowledge;
    use crate::world::tests::{creature, world, DEAD_HUMAN, DEAD_RAT};
    use ot_game::{Item, Report, Thing};

    const AT: Position = Position { x: 103, y: 100, z: 7 };

    fn adds(world: &mut World, pos: Position, thing: Thing) {
        world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
    }

    /// When the bot takes the body for left behind, looking on for `seconds`.
    fn goes_at(bodies: &mut Bodies, world: &World, map: &Knowledge, players_too: bool, from: f64, seconds: u32) -> f64 {
        let is_bot = |name: &str| name.starts_with("Bot");
        let eyes = Eyes { world, knowledge: map, is_bot: &is_bot, curious: 1.0, players_too };
        let mut rng = Rng::seeded(4);
        for step in 0..seconds {
            let now = from + f64::from(step);
            bodies.watch(&eyes, &mut rng, now);
            if bodies.left_behind(&eyes, now) == Some(AT) {
                return now - from;
            }
        }
        f64::INFINITY
    }

    #[test]
    fn a_body_nobody_looks_after_is_looked_into_after_a_while() {
        let (mut world, map) = (world(), knowledge(&["......."]));
        adds(&mut world, AT, Thing::Item(Item::new(DEAD_RAT)));
        let after = goes_at(&mut Bodies::default(), &world, &map, false, 0.0, 60);
        assert!((LEFT_BEHIND_SECONDS.0..=LEFT_BEHIND_SECONDS.1 + 1.0).contains(&after), "{after}");
        // Its own kill, or one it has been at, is nothing new.
        let mut own = Bodies::default();
        own.is_done_with(AT, 0.0);
        assert_eq!(goes_at(&mut own, &world, &map, false, 0.0, 120), f64::INFINITY);
        // What the map put there is part of the place.
        let mut old = knowledge(&["......."]);
        old.place(AT, DEAD_RAT);
        assert_eq!(goes_at(&mut Bodies::default(), &world, &old, false, 0.0, 120), f64::INFINITY);
    }

    #[test]
    fn somebody_near_looks_after_it_and_a_real_players_is_left_alone_for_long() {
        let map = knowledge(&["......."]);
        let with = |name: &str| {
            let mut world = world();
            adds(&mut world, AT, Thing::Item(Item::new(DEAD_RAT)));
            adds(&mut world, Position::new(104, 101, 7), creature(0x1000_0010, name, true, 0));
            world
        };
        let mut alone = world();
        adds(&mut alone, AT, Thing::Item(Item::new(DEAD_RAT)));
        let mut bodies = Bodies::default();
        assert_eq!(goes_at(&mut bodies, &with("Bot 2"), &map, false, 0.0, 200), f64::INFINITY);
        let after = goes_at(&mut bodies, &alone, &map, false, 200.0, 100);
        assert!(after >= LEFT_BEHIND_SECONDS.0 - 1.0 && after < 60.0, "{after}");
        let mut bodies = Bodies::default();
        assert_eq!(goes_at(&mut bodies, &with("Ana"), &map, false, 0.0, 30), f64::INFINITY);
        assert!(goes_at(&mut bodies, &alone, &map, false, 30.0, 2000) >= REAL_PLAYERS_SECONDS - 1.0);
    }

    #[test]
    fn what_a_fallen_player_left_is_for_those_who_may_and_not_everybody_looks() {
        let (mut world, map) = (world(), knowledge(&["......."]));
        adds(&mut world, AT, Thing::Item(Item::new(DEAD_HUMAN)));
        assert_eq!(goes_at(&mut Bodies::default(), &world, &map, false, 0.0, 120), f64::INFINITY);
        assert!(goes_at(&mut Bodies::default(), &world, &map, true, 0.0, 120) < 60.0);
        assert!(curiosity(0.0) > 0.0 && curiosity(1.0) < 1.0 && curiosity(1.0) > 2.0 * curiosity(0.0));
    }
}
