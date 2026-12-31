//! The catalog: every piece of logic a data file can name. Data files combine these;
//! they never contain logic of their own. A new kind of input or place is a new entry
//! here (and this is where a scripting language would plug in, should one be wanted).

use super::needs::{Need, Needs};
use crate::config::Personality;
use crate::knowledge::{Claims, Knowledge, PlaceKind};
use crate::rng::Rng;
use crate::world::World;
use ot_game::{Direction, Position};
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
    /// A shop would do something for it right now.
    pub errand: bool,
    /// It has more gold on it than it likes to carry.
    pub savings: bool,
    /// It has a reason to take a boat to another city, and the money for it.
    pub journey: bool,
    /// By this bot's own hours it is time to sleep.
    pub night: bool,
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
    /// 1 when a shop would do something for the bot right now: buy what it
    /// carries to sell, or sell it what it is short of.
    Errand,
    /// 1 when the bot has more gold on it than it likes to carry.
    Savings,
    /// 1 when it has a reason to take a boat to another city, else 0.
    Journey,
    /// 1 when it is night by the bot's own hours, else 0.
    Night,
}

impl Input {
    pub const NAMES: &'static str =
        "always, health, can_hunt, needy, errand, savings, journey, night, personality.brave, personality.greedy, personality.social, personality.lazy, personality.patient, need.restless, need.errands, need.hunt, need.tired";

    pub fn parse(name: &str) -> Option<Input> {
        Some(match name {
            "always" => Input::Always,
            "health" => Input::Health,
            "can_hunt" => Input::CanHunt,
            "needy" => Input::Needy,
            "errand" => Input::Errand,
            "savings" => Input::Savings,
            "journey" => Input::Journey,
            "night" => Input::Night,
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
            Input::Errand => f64::from(u8::from(mind.errand)),
            Input::Savings => f64::from(u8::from(mind.savings)),
            Input::Journey => f64::from(u8::from(mind.journey)),
            Input::Night => f64::from(u8::from(mind.night)),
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
#[derive(Clone, Copy)]
pub struct Surroundings<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    pub claims: &'a RefCell<Claims>,
    /// This bot, to the other bots of the program.
    pub owner: u32,
}

impl Surroundings<'_> {
    /// Somebody took the spot on the way there. Can the bot stay here instead?
    pub(super) fn claim_here(&self, here: Position) -> bool {
        self.knowledge.standable(here)
            && self.world.standable(here)
            && (!self.unwell() || !self.knowledge.is_safe(here))
            && self.claims.borrow_mut().claim(here, self.owner, CLAIM_HOLD)
    }

    /// Whether the bot has to get well, and does not where it is safe.
    fn unwell(&self) -> bool {
        let stats = &self.world.stats;
        let spent = stats.max_mana > 0 && f64::from(stats.mana) < f64::from(stats.max_mana) * super::MANA_BACK;
        let hurt = super::reflexes::health_share(self.world) < WELL_SHARE || spent;
        hurt && !self.world.rules.mending.in_safe_places
    }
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
    /// One of the places people stand around at in town, for a good while:
    /// mostly a depot, also the temple, the bank, the front of a shop. Each
    /// bot has its favourites, goes where few of the others are, and not to
    /// the place it has just been.
    Hangout,
}

impl Place {
    pub const NAMES: &'static str = "random_spot, street, hangout, temple, depot, shop, bank, npc";

    pub fn label(self) -> String {
        match self {
            Place::RandomSpot { .. } => "walk".into(),
            Place::Spot { kind } => format!("walk to {}", kind.name()),
            Place::Street { .. } => "walk down the street".into(),
            Place::Hangout => "find a place to stand".into(),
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
            Place::Hangout => {
                let mut places: Vec<(f64, &crate::knowledge::Place)> = Vec::new();
                // Nobody gets well in a protection zone (where the rules have it
                // so): the hurt and the spent stand where food and rest do them good.
                let unwell = around.unwell();
                for (kind, liked) in HANGOUTS {
                    for place in around.knowledge.places_of(kind, here) {
                        if place.center.distance(here) > FAR || place.spots.is_empty() {
                            continue;
                        }
                        let crowd = around.claims.borrow().others_near(place.center, CROWD_TILES, around.owner);
                        let been = place.center.z == here.z && place.center.distance(here) <= CROWD_TILES;
                        let weight = liked * taste(around.owner, place.center) / (1.0 + 1.5 * crowd as f64)
                            * if been { 0.1 } else { 1.0 };
                        places.push((weight, place));
                    }
                }
                // By the dice, the likelier the better liked: tried in that order.
                while !places.is_empty() {
                    let total: f64 = places.iter().map(|(weight, _)| weight).sum();
                    let mut roll = rng.unit() * total;
                    let chosen = places.iter().position(|(weight, _)| {
                        roll -= weight;
                        roll <= 0.0
                    });
                    let (_, place) = places.swap_remove(chosen.unwrap_or(0));
                    let mut spots = place.spots.clone();
                    for i in (1..spots.len()).rev() {
                        spots.swap(i, rng.index(i + 1));
                    }
                    let does_good = |pos: Position| !unwell || !around.knowledge.is_safe(pos);
                    for spot in spots.into_iter().filter(|spot| does_good(spot.pos)) {
                        let free = around.claims.borrow().is_free(spot.pos, around.owner) && looks_free(spot.pos);
                        if free && around.claims.borrow_mut().claim(spot.pos, around.owner, CLAIM_HOLD) {
                            return Some(Found { pos: spot.pos, face: spot.face });
                        }
                    }
                    // Depots, temples and shops are mostly protection zones: the
                    // hurt stand in the street outside the one they chose.
                    let outside = (0..OUTSIDE_TRIES).filter(|_| unwell).find_map(|_| {
                        let pos = around.knowledge.random_standable(place.center, 2, OUTSIDE_TILES, rng)?;
                        let free = does_good(pos) && looks_free(pos) && unclaimed(pos);
                        (free && around.claims.borrow_mut().claim(pos, around.owner, CLAIM_HOLD)).then_some(pos)
                    });
                    if let Some(pos) = outside {
                        return Some(Found { pos, face: None });
                    }
                }
                None
            }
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

/// Where people stand around in town, and how well liked each kind of place is.
/// How far from a place the hurt look for somewhere outside it to stand, and
/// how often they look.
const OUTSIDE_TILES: u32 = 12;
const OUTSIDE_TRIES: u32 = 12;
const HANGOUTS: [(PlaceKind, f64); 4] =
    [(PlaceKind::Depot, 3.0), (PlaceKind::Temple, 1.6), (PlaceKind::Bank, 0.8), (PlaceKind::Shop, 0.35)];
/// Below this share of its health a bot looks for a place where it gets well.
const WELL_SHARE: f64 = 0.9;
/// Bots standing within this many tiles of a place's middle make it crowded.
const CROWD_TILES: u32 = 7;

/// People who stand together stand this near each other.
const TOGETHER_TILES: (u32, u32) = (1, 3);

/// A place to stand beside somebody who stands there, turned towards them.
pub fn beside(around: &Surroundings, them: Position, rng: &mut Rng) -> Option<Found> {
    let here = around.world.pos.filter(|here| them.distance(*here) <= FAR)?;
    let (least, most) = TOGETHER_TILES;
    let unwell = around.unwell();
    let pos = (0..OUTSIDE_TRIES).find_map(|_| {
        let pos = around.knowledge.random_standable(them, least, most, rng)?;
        // The hurt do not rest where nobody gets well, friend or no friend.
        if unwell && around.knowledge.is_safe(pos) {
            return None;
        }
        let free = !around.world.sees(pos) || pos == here || around.world.standable(pos);
        (free && around.claims.borrow_mut().claim(pos, around.owner, CLAIM_HOLD)).then_some(pos)
    })?;
    let (dx, dy) = (i32::from(them.x) - i32::from(pos.x), i32::from(them.y) - i32::from(pos.y));
    let face =
        if dx.abs() > dy.abs() { Direction::from_delta(dx.signum(), 0) } else { Direction::from_delta(0, dy.signum()) };
    Some(Found { pos, face })
}

/// How much this bot likes this place, 0.4 to 1.6: the same every day.
fn taste(owner: u32, place: Position) -> f64 {
    let mut h = owner ^ 0x9E37_79B9;
    for part in [u32::from(place.x), u32::from(place.y), u32::from(place.z)] {
        h = (h ^ part).wrapping_mul(16777619);
        h ^= h >> 13;
    }
    0.4 + 1.2 * f64::from(h % 1000) / 999.0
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::tests::knowledge;
    use crate::knowledge::Claims;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Where `owner`, standing at `from`, goes to stand a hundred times over:
    /// how often at the lockers (the top rows) and how often elsewhere.
    fn stands(owner: u32, from: (u16, u16), crowd: &[u32]) -> (u32, u32) {
        let (depot, temple, shop) = stands_at(owner, from, crowd, 100);
        (depot, temple + shop)
    }

    /// The same, with the bot at this many hundredths of its health: at the
    /// lockers, in the temple (a protection zone), in front of the shop.
    fn stands_at(owner: u32, from: (u16, u16), crowd: &[u32], health: u32) -> (u32, u32, u32) {
        stands_under(crate::profile::rules(), owner, from, crowd, health)
    }

    /// The same, in a game that goes by these rules.
    #[test]
    fn friends_stand_together_and_face_each_other() {
        let town = knowledge(&["#########", "#.......#", "#.......#", "#.......#", "#...T...#", "#########"]);
        let mut world = World::new(Rc::new(ot_data::ItemTypes::default()), crate::profile::rules());
        world.pos = Some(Position::new(107, 104, 7));
        let claims = RefCell::new(Claims::default());
        let around = Surroundings { world: &world, knowledge: &town, claims: &claims, owner: 1 };
        let friend = Position::new(102, 102, 7);
        let mut rng = Rng::seeded(5);
        for _ in 0..20 {
            let found = beside(&around, friend, &mut rng).unwrap();
            assert!((1..=3).contains(&found.pos.distance(friend)), "{found:?}");
            let nearer = found.pos.step(found.face.unwrap()).unwrap();
            let gap = |at: Position| at.x.abs_diff(friend.x) + at.y.abs_diff(friend.y);
            assert!(gap(nearer) < gap(found.pos), "{found:?}");
        }
        assert_eq!(beside(&around, Position::new(900, 100, 7), &mut rng), None, "too far for that");
        // One with no mana left gets none back in the temple.
        let in_the_temple = Position::new(104, 104, 7);
        assert!(town.is_safe(in_the_temple));
        let mut tired = World::new(Rc::new(ot_data::ItemTypes::default()), crate::profile::rules());
        tired.pos = world.pos;
        (tired.stats.health, tired.stats.max_health, tired.stats.max_mana) = (100, 100, 100);
        let around = Surroundings { world: &tired, ..around };
        for _ in 0..20 {
            assert!(beside(&around, in_the_temple, &mut rng).is_none_or(|found| !town.is_safe(found.pos)));
        }
    }

    fn stands_under(
        rules: &'static ot_game::Rules,
        owner: u32,
        from: (u16, u16),
        crowd: &[u32],
        health: u32,
    ) -> (u32, u32, u32) {
        let town = knowledge(&[
            "#################",
            "#L.L.L.L........#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#...............#",
            "#....:::::......#",
            "#....:::::......#",
            "#....::T::....N.#",
            "#################",
        ]);
        let mut world = World::new(Rc::new(ot_data::ItemTypes::default()), rules);
        world.pos = Some(Position::new(100 + from.0, 100 + from.1, 7));
        (world.stats.health, world.stats.max_health) = (health, 100);
        let depot = town.places_of(PlaceKind::Depot, world.pos.unwrap())[0].clone();
        let (mut at_the_depot, mut in_the_temple, mut at_the_shop) = (0, 0, 0);
        let mut rng = Rng::seeded(u64::from(owner));
        for _ in 0..100 {
            let claims = RefCell::new(Claims::default());
            for (other, spot) in crowd.iter().zip(&depot.spots) {
                assert!(claims.borrow_mut().claim(spot.pos, *other, CLAIM_HOLD));
            }
            let around = Surroundings { world: &world, knowledge: &town, claims: &claims, owner };
            let found = Place::Hangout.find(&around, &mut rng).expect("somewhere to stand");
            if found.pos.y <= 103 {
                at_the_depot += 1;
            } else if town.is_safe(found.pos) {
                in_the_temple += 1;
            } else {
                at_the_shop += 1;
            }
        }
        (at_the_depot, in_the_temple, at_the_shop)
    }

    #[test]
    fn bots_stand_mostly_at_the_depot_but_not_all_of_them_and_not_for_ever() {
        // From the middle of town, the depot is the likeliest place, not the only one.
        let (mut depot, mut elsewhere) = (0, 0);
        for owner in 1..=8 {
            let (d, e) = stands(owner, (8, 8), &[]);
            (depot, elsewhere) = (depot + d, elsewhere + e);
        }
        assert!(depot > elsewhere && elsewhere > 80, "{depot} at the depot, {elsewhere} elsewhere");
        // With three others there already, fewer go.
        let crowded: u32 = (1..=8).map(|owner| stands(owner, (8, 8), &[91, 92, 93]).0).sum();
        assert!(crowded * 2 < depot, "{crowded} of {depot} still go where three stand already");
        // Hurt, a bot keeps out of the temple, and stands outside it instead:
        // nobody gets well in a protection zone.
        let well: u32 = (1..=8).map(|owner| stands_at(owner, (8, 8), &[], 100).1).sum();
        let hurt: u32 = (1..=8).map(|owner| stands_at(owner, (8, 8), &[], 60).1).sum();
        assert!(well > 100 && hurt == 0, "{well} stands in the temple when well, {hurt} when hurt");
        // One who has just stood at the depot goes somewhere else next.
        let again: u32 = (1..=8).map(|owner| stands(owner, (3, 2), &[]).0).sum();
        assert!(again * 3 < depot, "{again} of {depot} stay at the depot they are at");
    }

    #[test]
    fn where_one_gets_well_in_a_protection_zone_the_hurt_stand_where_the_well_do() {
        use ot_game::rules::{Mending, Rules};
        let usual = crate::profile::rules();
        let mending = Mending { in_safe_places: true, ..usual.mending };
        let kind: &'static Rules = Box::leak(Box::new(Rules { mending, ..*usual }));
        for owner in 1..=8 {
            assert_eq!(stands_under(kind, owner, (8, 8), &[], 60), stands_at(owner, (8, 8), &[], 100));
        }
    }
}
