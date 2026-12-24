//! The catalog: every piece of logic a data file can name. Data files combine these;
//! they never contain logic of their own. A new kind of input or place is a new entry
//! here (and this is where a scripting language would plug in, should one be wanted).

use super::needs::{Need, Needs};
use crate::config::Personality;
use crate::knowledge::{Claims, Knowledge, PlaceKind};
use crate::rng::Rng;
use crate::world::World;
use ot_protocol::{Direction, Position};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

/// A spot is kept for its bot this long without being renewed.
pub const CLAIM_HOLD: Duration = Duration::from_secs(600);
/// Places further away than this are not walked to on a whim.
const FAR: u32 = 150;

/// A bot whose health will not mend still goes about its day above this share
/// of it: the hunt itself sends home whoever is below half.
const FIT_TO_GO: f64 = 0.5;

/// What the bot's mind can be asked about.
pub struct Mind<'a> {
    pub world: &'a World,
    pub personality: &'a Personality,
    pub needs: &'a Needs,
    pub now: f64,
    /// There is a hunting ground that suits the bot, within walking distance.
    pub can_hunt: bool,
    /// It lacks something it should not be without, and a shop it can pay would
    /// put that right.
    pub needy: bool,
    /// Hurt, nothing to eat and no money for food: waiting will not mend it.
    pub wont_mend: bool,
}

/// A number between 0 and 1 that a goal's score can use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Always,
    Brave,
    Greedy,
    Social,
    Lazy,
    Patient,
    Need(Need),
    /// The bot's health as a share of its maximum.
    Health,
    /// 1 when there is somewhere suitable to hunt, else 0.
    CanHunt,
    /// 1 when the bot lacks something vital that a shop would sell it, else 0.
    Needy,
}

impl Input {
    pub const NAMES: &'static str =
        "always, health, can_hunt, needy, personality.brave, personality.greedy, personality.social, personality.lazy, personality.patient, need.restless, need.errands, need.hunt";

    pub fn parse(name: &str) -> Option<Input> {
        Some(match name {
            "always" => Input::Always,
            "health" => Input::Health,
            "can_hunt" => Input::CanHunt,
            "needy" => Input::Needy,
            "personality.brave" => Input::Brave,
            "personality.greedy" => Input::Greedy,
            "personality.social" => Input::Social,
            "personality.lazy" => Input::Lazy,
            "personality.patient" => Input::Patient,
            other => Input::Need(Need::parse(other.strip_prefix("need.")?)?),
        })
    }

    pub fn value(self, mind: &Mind) -> f64 {
        let value = match self {
            Input::Always => 1.0,
            Input::Brave => mind.personality.brave,
            Input::Greedy => mind.personality.greedy,
            Input::Social => mind.personality.social,
            Input::Lazy => mind.personality.lazy,
            Input::Patient => mind.personality.patient,
            Input::Need(need) => mind.needs.get(need),
            Input::CanHunt => f64::from(u8::from(mind.can_hunt)),
            Input::Needy => f64::from(u8::from(mind.needy)),
            Input::Health => {
                let stats = &mind.world.stats;
                let share = f64::from(stats.health) / f64::from(stats.max_health.max(1));
                // Health that will not come back by waiting is no reason to wait,
                // as long as there is enough of it to go anywhere at all.
                if stats.max_health == 0 || (mind.wont_mend && share >= FIT_TO_GO) {
                    1.0
                } else {
                    share
                }
            }
        };
        if value.is_nan() {
            0.0
        } else {
            value.clamp(0.0, 1.0)
        }
    }
}

/// How an input turns into a factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// More input, more desire.
    Linear,
    /// More input, less desire.
    Inverse,
    /// Matters little until the input is high.
    Square,
    /// Matters quickly, then levels off.
    Root,
}

impl Curve {
    pub const NAMES: &'static str = "linear, inverse, square, root";

    pub fn parse(name: &str) -> Option<Curve> {
        Some(match name {
            "linear" => Curve::Linear,
            "inverse" => Curve::Inverse,
            "square" => Curve::Square,
            "root" => Curve::Root,
            _ => return None,
        })
    }

    pub fn apply(self, x: f64) -> f64 {
        match self {
            Curve::Linear => x,
            Curve::Inverse => 1.0 - x,
            Curve::Square => x * x,
            Curve::Root => x.sqrt(),
        }
    }
}

/// What a step may look at when it works out where to go.
pub struct Surroundings<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    pub claims: &'a RefCell<Claims>,
    /// This bot, to the other bots of the program.
    pub owner: u32,
}

/// Where to go, and which way to look once there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub pos: Position,
    pub face: Option<Direction>,
}

/// Somewhere to go, worked out when the step starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// A free tile the bot can reach within `radius` steps of where it stands.
    RandomSpot { radius: u32 },
    /// A free spot at a place of this kind: a depot booth, a shop's counter.
    Spot { kind: PlaceKind },
    /// Somewhere in the streets, between `min` and `max` tiles away.
    Street { min: u32, max: u32 },
}

impl Place {
    pub const NAMES: &'static str = "random_spot, street, temple, depot, shop, bank, npc";

    pub fn label(self) -> String {
        match self {
            Place::RandomSpot { .. } => "walk".into(),
            Place::Spot { kind } => format!("walk to {}", kind.name()),
            Place::Street { .. } => "walk down the street".into(),
        }
    }

    pub fn find(self, around: &Surroundings, rng: &mut Rng) -> Option<Found> {
        let here = around.world.pos?;
        // Nobody on it, as far as the bot can see from here.
        let looks_free = |pos: Position| !around.world.sees(pos) || pos == here || around.world.standable(pos);
        let unclaimed = |pos: Position| around.claims.borrow().is_free(pos, around.owner);
        match self {
            Place::RandomSpot { radius } => random_spot(around, rng, radius).map(|pos| Found { pos, face: None }),
            Place::Street { min, max } => (0..8)
                .filter_map(|_| around.knowledge.random_standable(here, min, max, rng))
                .find(|pos| looks_free(*pos) && unclaimed(*pos))
                .map(|pos| Found { pos, face: None }),
            Place::Spot { kind } => {
                let mut places = around.knowledge.places_of(kind, here);
                places.retain(|p| p.center.distance(here) <= FAR);
                // Mostly the nearest, sometimes another: people have their favourites.
                if places.len() > 1 && rng.chance(0.4) {
                    let other = 1 + rng.index(places.len() - 1);
                    places.swap(0, other);
                }
                for place in places {
                    let mut spots = place.spots.clone();
                    for i in (1..spots.len()).rev() {
                        spots.swap(i, rng.index(i + 1));
                    }
                    for spot in spots {
                        let free = around.claims.borrow().is_free(spot.pos, around.owner) && looks_free(spot.pos);
                        if free && around.claims.borrow_mut().claim(spot.pos, around.owner, CLAIM_HOLD) {
                            return Some(Found { pos: spot.pos, face: spot.face });
                        }
                    }
                }
                None
            }
        }
    }
}

/// Picks among the tiles the bot can actually walk to in at most `radius` steps,
/// so a spot behind a wall is never chosen and a bot in a small room still moves.
pub fn random_spot(around: &Surroundings, rng: &mut Rng, radius: u32) -> Option<Position> {
    let (world, knowledge) = (around.world, around.knowledge);
    let here = world.pos?;
    let mut steps_to: HashMap<Position, u32> = HashMap::from([(here, 0)]);
    let mut queue = VecDeque::from([here]);
    let mut reachable = Vec::new();
    while let Some(pos) = queue.pop_front() {
        let steps = steps_to[&pos];
        if steps >= radius {
            continue;
        }
        for dir in Direction::CARDINAL {
            let Some(next) = pos.step(dir) else { continue };
            if !steps_to.contains_key(&next) && world.walkable(next) && knowledge.allows(next) {
                steps_to.insert(next, steps + 1);
                queue.push_back(next);
                reachable.push(next);
            }
        }
    }
    // Somewhere to stop, so not where someone else already stands, or is about to.
    let claims = around.claims.borrow();
    reachable.retain(|pos| world.standable(*pos) && claims.is_free(*pos, around.owner));
    // Nor right next to somebody, when there is room elsewhere.
    let crowded = |pos: &Position| {
        world.visible_creatures().any(|c| c.id != world.player_id && c.pos.z == pos.z && c.pos.distance(*pos) <= 1)
    };
    if reachable.iter().any(|pos| !crowded(pos)) {
        reachable.retain(|pos| !crowded(pos));
    }
    // Not where monsters would notice, when there is somewhere else to go.
    if reachable.iter().any(|pos| !knowledge.is_wild(*pos)) {
        reachable.retain(|pos| !knowledge.is_wild(*pos));
    }
    // And preferably not in a doorway or a narrow passage.
    if reachable.iter().any(|pos| knowledge.standable(*pos)) {
        reachable.retain(|pos| knowledge.standable(*pos));
    }
    // Sorted, so the same dice give the same spot whatever the map's hashing order.
    reachable.sort();
    // Prefer going somewhere over shuffling one tile: two draws, keep the farther.
    let a = *rng.pick(&reachable)?;
    let b = *rng.pick(&reachable)?;
    Some(if steps_to[&a] >= steps_to[&b] { a } else { b })
}
