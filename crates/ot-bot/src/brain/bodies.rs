//! Bodies that just lie there. Most people who pass one out hunting have a look what is
//! left in it, the greedy nearly always, the modest now and then.
//!
//! What it leaves alone: what it killed or looked into itself, what the map put there,
//! and whatever somebody still looks after. With a real player in view it is theirs: for
//! good, or, where bots may take from them, for a good while. With another bot near it is
//! theirs until some time after they have gone.

use super::pack::bodies_on;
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
/// Whoever stands this near to a body is at it.
const AT_IT_TILES: u32 = 2;
/// A body that turns up this soon after a real player was in view may well be theirs.
const JUST_GONE_SECONDS: f64 = 30.0;
/// Seen with a real player in view, where bots may take from them: theirs for this long and
/// up to half as much again.
const REAL_PLAYERS_SECONDS: f64 = 600.0;
/// What it has not seen for this long is forgotten.
const FORGET_SECONDS: f64 = 900.0;
/// And what it has no business with after this long: no body lies about for longer.
const KEEPS_OFF_SECONDS: f64 = 3600.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lying {
    /// Whether it is what is left of a player; `None` before it was seen lying there.
    players: Option<bool>,
    /// How many bodies lay there: another one on top is another matter.
    there: usize,
    /// When the bot was done with it. Its own may still be about to fall then.
    done: f64,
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
    /// When a real player was last in view.
    real_seen: Option<f64>,
}

impl Bodies {
    /// It has seen to this one, or has no business with it.
    pub fn is_done_with(&mut self, at: Position, now: f64) {
        let (players, there, tempts, not_before, waits) = (None, 0, false, 0.0, 0.0);
        self.seen.insert(at, Lying { players, there, done: now, tempts, not_before, waits, last_seen: now });
    }

    /// Notes what lies about. To be called on every step, whatever it is doing.
    pub fn watch(&mut self, eyes: &Eyes, rng: &mut Rng, now: f64) {
        // Somebody may be gone again before the next look at the bodies.
        if others(eyes).any(|(_, real)| real) {
            self.real_seen = Some(now);
        }
        let Some(here) = eyes.world.pos.filter(|_| now >= self.next_look) else { return };
        self.next_look = now + LOOK_SECONDS;
        let others: Vec<(Position, bool)> = others(eyes).collect();
        let real_about = others.iter().any(|(_, real)| *real);
        let real_just_gone = self.real_seen.is_some_and(|at| now - at <= JUST_GONE_SECONDS);
        for at in eyes.world.tiles.keys().filter(|at| at.z == here.z) {
            let Some(item) = body(eyes, *at) else { continue };
            if eyes.knowledge.is_placed(*at, item) {
                continue;
            }
            let players = is_a_players(eyes, item);
            let there = bodies_on(eyes.world, *at).len();
            // One more than there were, or a player where a monster lay: that is another body,
            // unless it is the one the bot was just done with.
            let another = |lying: &Lying| {
                there > lying.there || (there == lying.there && players && lying.players == Some(false))
            };
            if self.seen.get(at).is_some_and(|lying| another(lying) && now - lying.done >= 2.0 * LOOK_SECONDS) {
                self.seen.remove(at);
            }
            let theirs = real_about || real_just_gone;
            let lying = self.seen.entry(*at).or_insert_with(|| {
                let tempts = rng.chance(eyes.curious) && (eyes.players_too || !players);
                let waits = rng.range(LEFT_BEHIND_SECONDS.0, LEFT_BEHIND_SECONDS.1);
                // For a moment the server keeps it for whoever killed it.
                let not_before = now + waits.max(eyes.world.rules.things.body_owner_seconds);
                let done = f64::NEG_INFINITY;
                Lying { players: Some(players), there, done, tempts, not_before, waits, last_seen: now }
            });
            // One of several is gone: nobody can say whose it is that lies on top now.
            lying.tempts &= there >= lying.there;
            (lying.last_seen, lying.players, lying.there) = (now, Some(players), there);
            let near = others.iter().any(|(p, _)| p.z == at.z && p.distance(*at) <= NEAR_TILES);
            if theirs {
                let seconds = REAL_PLAYERS_SECONDS * (1.0 + 0.5 * lying.waits / LEFT_BEHIND_SECONDS.1);
                lying.not_before = lying.not_before.max(now + seconds);
                lying.tempts &= eyes.players_too;
            } else if near {
                lying.not_before = lying.not_before.max(now + lying.waits);
            }
        }
        // Rotted away where the bot can see it, or long out of sight.
        let world = eyes.world;
        self.seen.retain(|at, lying| {
            let gone = world.tiles.contains_key(at) && world.sees(*at) && body(eyes, *at).is_none();
            // What has just fallen may not lie there yet.
            let gone = gone && now - lying.last_seen >= LOOK_SECONDS;
            !gone && now - lying.last_seen < if lying.tempts { FORGET_SECONDS } else { KEEPS_OFF_SECONDS }
        });
    }

    /// The nearest body that nobody looks after and that it cares to look into.
    pub fn left_behind(&self, eyes: &Eyes, now: f64) -> Option<Position> {
        let here = eyes.world.pos?;
        // What has come or gone since the last look it has not judged yet.
        let same = |at: &Position, lying: &Lying| bodies_on(eyes.world, *at).len() == lying.there;
        let ripe = self.seen.iter().filter(|(at, l)| l.tempts && l.not_before <= now && same(at, l));
        let near = ripe.map(|(at, _)| *at).filter(|at| at.z == here.z && at.distance(here) <= REACH_TILES);
        let open = near.filter(|at| {
            let there = body(eyes, *at).map(|item| is_a_players(eyes, item));
            there.is_some_and(|players| eyes.players_too || !players) && eyes.knowledge.walkable(*at)
        });
        open.min_by_key(|at| (at.distance(here), at.x, at.y))
    }
}

/// The other players in view: where, and whether they are real.
fn others<'a>(eyes: &'a Eyes) -> impl Iterator<Item = (Position, bool)> + 'a {
    let players = eyes.world.visible_creatures().filter(|c| c.kind == CreatureKind::Player);
    players.filter(|c| c.id != eyes.world.player_id).map(|c| (c.pos, !(eyes.is_bot)(&c.name)))
}

/// Whether a body the bot is on its way to, or has its hands in, is none of its business
/// any more: somebody is at it, a real player has come into view, or it is a player's now.
pub fn is_looked_after(eyes: &Eyes, at: Position) -> bool {
    let players = body(eyes, at).is_some_and(|item| is_a_players(eyes, item));
    let at_it = |p: Position| p.z == at.z && p.distance(at) <= AT_IT_TILES;
    (players && !eyes.players_too) || others(eyes).any(|(p, real)| real || at_it(p))
}

fn is_a_players(eyes: &Eyes, item: u16) -> bool {
    eyes.world.rules.things.is_a_players_body(&eyes.world.items().name(item).to_lowercase())
}

/// What lies there, if that is a body by its name: a chest is none.
fn body(eyes: &Eyes, at: Position) -> Option<u16> {
    let (_, item) = *bodies_on(eyes.world, at).first()?;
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
        // For good, or for long where bots may take from them.
        for players_too in [false, true] {
            let mut bodies = Bodies::default();
            assert_eq!(goes_at(&mut bodies, &with("Ana"), &map, players_too, 0.0, 30), f64::INFINITY);
            let after = goes_at(&mut bodies, &alone, &map, players_too, 30.0, 2000);
            assert!(after >= REAL_PLAYERS_SECONDS - 1.0 && after.is_finite() == players_too, "{after}");
        }
    }

    #[test]
    fn what_falls_where_a_real_player_has_just_been_is_taken_for_theirs() {
        let map = knowledge(&["......."]);
        let mut with_ana = world();
        adds(&mut with_ana, Position::new(104, 101, 7), creature(0x1000_0010, "Ana", true, 0));
        let mut alone = world();
        adds(&mut alone, AT, Thing::Item(Item::new(DEAD_RAT)));
        let mut bodies = Bodies::default();
        goes_at(&mut bodies, &with_ana, &map, false, 0.0, 3);
        assert_eq!(goes_at(&mut bodies, &alone, &map, false, 3.0, 2000), f64::INFINITY);
    }

    #[test]
    fn another_body_on_the_same_spot_is_judged_anew() {
        let map = knowledge(&["......."]);
        let (mut rat, mut human) = (world(), world());
        adds(&mut rat, AT, Thing::Item(Item::new(DEAD_RAT)));
        adds(&mut human, AT, Thing::Item(Item::new(DEAD_HUMAN)));
        let mut bodies = Bodies::default();
        assert!(goes_at(&mut bodies, &rat, &map, false, 0.0, 100) < 60.0);
        assert_eq!(goes_at(&mut bodies, &human, &map, false, 100.0, 200), f64::INFINITY);
        let is_bot = |name: &str| name.starts_with("Bot");
        let mut eyes = Eyes { world: &human, knowledge: &map, is_bot: &is_bot, curious: 1.0, players_too: false };
        assert!(is_looked_after(&eyes, AT));
        eyes.players_too = true;
        assert!(!is_looked_after(&eyes, AT));
    }

    #[test]
    fn one_more_body_on_a_tile_is_judged_anew_and_one_less_is_left_alone() {
        let map = knowledge(&["......."]);
        let lie = |number: usize| {
            let mut world = world();
            (0..number).for_each(|_| adds(&mut world, AT, Thing::Item(Item::new(DEAD_RAT))));
            world
        };
        // Its own had not fallen yet when it was done with it, on top of an older one.
        let mut bodies = Bodies::default();
        bodies.is_done_with(AT, 0.0);
        goes_at(&mut bodies, &lie(1), &map, false, 0.0, 1);
        assert_eq!(goes_at(&mut bodies, &lie(2), &map, false, 1.0, 100), f64::INFINITY);
        // Then somebody else's falls there.
        let after = goes_at(&mut bodies, &lie(3), &map, false, 101.0, 100);
        assert!((LEFT_BEHIND_SECONDS.0..60.0).contains(&after), "{after}");
        // That one is gone, and what lies there now is its own, or who knows whose.
        assert_eq!(goes_at(&mut bodies, &lie(2), &map, false, 201.0, 100), f64::INFINITY);
    }

    #[test]
    fn it_lets_go_of_a_body_when_somebody_comes_back_to_it() {
        let map = knowledge(&["......."]);
        let is_bot = |name: &str| name.starts_with("Bot");
        for (name, x, theirs) in [("Ana", 107, true), ("Bot 2", 107, false), ("Bot 2", 104, true)] {
            let mut world = world();
            adds(&mut world, AT, Thing::Item(Item::new(DEAD_RAT)));
            adds(&mut world, Position::new(x, 101, 7), creature(0x1000_0010, name, true, 0));
            let eyes = Eyes { world: &world, knowledge: &map, is_bot: &is_bot, curious: 1.0, players_too: false };
            assert_eq!(is_looked_after(&eyes, AT), theirs, "{name} at {x}");
        }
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
