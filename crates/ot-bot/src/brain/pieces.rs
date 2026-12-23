//! The catalog: every piece of logic a data file can name. Data files combine these;
//! they never contain logic of their own. A new kind of input or place is a new entry
//! here (and this is where a scripting language would plug in, should one be wanted).

use super::needs::{Need, Needs};
use crate::config::Personality;
use crate::rng::Rng;
use crate::world::World;
use ot_protocol::{Direction, Position};
use std::collections::{HashMap, VecDeque};

/// What the bot's mind can be asked about.
pub struct Mind<'a> {
    pub world: &'a World,
    pub personality: &'a Personality,
    pub needs: &'a Needs,
    pub now: f64,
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
}

impl Input {
    pub const NAMES: &'static str =
        "always, health, personality.brave, personality.greedy, personality.social, personality.lazy, personality.patient, need.restless";

    pub fn parse(name: &str) -> Option<Input> {
        Some(match name {
            "always" => Input::Always,
            "health" => Input::Health,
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
            Input::Health => {
                let stats = &mind.world.stats;
                if stats.max_health == 0 {
                    1.0
                } else {
                    f64::from(stats.health) / f64::from(stats.max_health)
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

/// Somewhere to go, worked out when the step starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// A free tile the bot can reach within `radius` steps of where it stands.
    RandomSpot { radius: u32 },
}

impl Place {
    pub const NAMES: &'static str = "random_spot";

    pub fn find(self, world: &World, rng: &mut Rng) -> Option<Position> {
        match self {
            Place::RandomSpot { radius } => random_spot(world, rng, radius),
        }
    }
}

/// Picks among the tiles the bot can actually walk to in at most `radius` steps,
/// so a spot behind a wall is never chosen and a bot in a small room still moves.
fn random_spot(world: &World, rng: &mut Rng, radius: u32) -> Option<Position> {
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
            if !steps_to.contains_key(&next) && world.walkable(next) {
                steps_to.insert(next, steps + 1);
                queue.push_back(next);
                reachable.push(next);
            }
        }
    }
    // Somewhere to stop, so not where someone else already stands.
    reachable.retain(|pos| world.standable(*pos));
    // Sorted, so the same dice give the same spot whatever the map's hashing order.
    reachable.sort();
    // Prefer going somewhere over shuffling one tile: two draws, keep the farther.
    let a = *rng.pick(&reachable)?;
    let b = *rng.pick(&reachable)?;
    Some(if steps_to[&a] >= steps_to[&b] { a } else { b })
}
