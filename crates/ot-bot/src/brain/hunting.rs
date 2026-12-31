//! Hunting: which ground suits a bot, and which it picks.
//!
//! A bot weighs what it can earn against the walk to each ground it dares
//! to hunt. As it grows, stronger grounds come within its means and the weak
//! ones stop being worth the trip. The danger map (`danger`) says how strong
//! one must be for a place. A bot's courage says how far it will go beyond that.
//! On the mainland it also remembers its own hunts there.

use super::talk::channel::Kind as News;
use super::{talk, tree, Brain, Visit, CAN_HUNT_HOLDS_SECONDS, CROWDED_REACH};
use crate::danger::Fits;
pub use crate::knowledge::feared;
use crate::knowledge::{walking_distance, Claims, ClearWays, Ground, Knowledge, Pending, PlaceKind, Prey, WILD_MARGIN};
use crate::memory::Hunts;
use crate::rng::Rng;
use crate::world::World;
use ot_game::rules::{FightsWith, Walking};
use ot_game::{CreatureKind, Position};
use std::collections::{HashMap, HashSet};

/// A ground is safe when its hardest blow takes at most this share of the bot's
/// full health, for a bot of middling courage.
const BLOW_SHARE: f64 = 0.2;
/// ... and when the few of its monsters that come at once, cut down one after
/// the other while the rest keep biting, take less than its health. What a
/// fighter takes off a monster each second is guessed from its own health: a
/// beginner little, and never less than `LEAST_CUT`.
const HEALTH_PER_CUT: f64 = 20.0;
const LEAST_CUT: f64 = 5.0;
/// What fists take off a monster each second.
const BARE_CUT: f64 = 2.0;
/// A fighter and a healer let the party try a little above its level.
const HEALER_FACTOR: f64 = 1.10;
/// Those who help see a player in trouble this far off, and count as badly hurt
/// whoever is at this share of their health or below; for the sociable it is more.
const HELP_TILES: u32 = 6;
const HURT_SHARE: f64 = 0.45;
/// A bot that died lately keeps this far from where it happened.
const BAD_MEMORY_TILES: u32 = 25;
/// Of the grounds worth going to, so many are looked into for a way there that leads
/// past nothing too strong: within `NEAR_TILES`, and further away. Thinking of ways,
/// and of long ones above all, takes long.
const NEAR_WAYS: usize = 40;
const FAR_WAYS: usize = 15;
const NEAR_TILES: u32 = 120;
/// Grounds as near as this to one that is taken, left to a real player or run from, share
/// its monsters and the way there.
pub const NEXT_TO_TILES: u32 = 20;
/// Time to loot and reach the next monster, even when one blow is enough.
const BETWEEN_KILLS: f64 = 3.0;
/// Allow half as many steps again for bends in the road and slower diagonals.
const DETOUR: f64 = 1.5;
/// Whoever died lately dares only this share of the level it dared before.
const SHAKEN: f64 = 0.75;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemoryDef {
    pub after_death: u32,
    pub after_flight: u32,
    pub min_minutes: f64,
    pub latest: f64,
    pub weight: f64,
    pub recent_hunts: usize,
    pub boredom: f64,
}

/// What a bot's own hunts say about each ground today.
#[derive(Default)]
pub struct Past {
    ratings: HashMap<Position, Rating>,
    pub recent: Recent,
}

/// The kinds fought on each of the last few trips, newest first. Forgotten on restart.
#[derive(Clone, Debug, Default)]
pub struct Recent {
    trips: Vec<HashSet<String>>,
    less: f64,
}

impl Recent {
    pub fn hunted(&mut self, prey: HashSet<String>, def: MemoryDef) {
        self.trips.insert(0, prey);
        self.trips.truncate(def.recent_hunts);
        self.less = def.boredom / def.recent_hunts as f64;
    }

    fn familiarity(&self, name: &str, count: u32) -> usize {
        let name = name.to_lowercase();
        let hunts = self.trips.iter().filter(|trip| trip.contains(&name)).count();
        count as usize * hunts
    }

    pub(super) fn pull(&self, ground: &Ground) -> f64 {
        // On mixed grounds only the share taken up by familiar monsters loses its pull.
        if self.trips.is_empty() {
            return 1.0;
        }
        let familiar = ground.monsters.iter().map(|(name, count)| self.familiarity(name, *count));
        1.0 - self.less * familiar.sum::<usize>() as f64 / f64::from(ground.count().max(1))
    }
}

#[derive(Clone, Copy, Default)]
struct Rating {
    /// The last mishap it has yet to outgrow.
    avoid: Option<u64>,
    bonus: f64,
    /// What is left when the weapon in hand cannot hurt some of the monsters.
    prey: Option<Prey>,
}

/// Since when a bot of this level and courage has kept away from a ground, if it still does.
pub(super) fn still_avoids(h: &Hunts, def: MemoryDef, level: u32, brave: f64, now: u64) -> Option<u64> {
    let avoid = |then: u16, at: u64, levels: u32| {
        let wait = f64::from(levels) * (1.0 - brave * 0.5) * Hunts::fresh(at, now);
        let more = wait.round() as u32;
        (more > 0 && level < u32::from(then) + more).then_some(at)
    };
    avoid(h.died_level, h.died_at, def.after_death).max(avoid(h.ran_level, h.ran_at, def.after_flight))
}

impl Past {
    pub fn of(grounds: &HashMap<Position, Hunts>, def: MemoryDef, hunter: &Hunter, now: u64) -> Self {
        let (mut count, mut experience, mut gold) = (0.0, 0.0, 0.0);
        for h in grounds.values() {
            let fresh = Hunts::fresh(h.earned_at, now);
            count += fresh;
            experience += fresh * h.experience;
            gold += fresh * h.gold;
        }
        // Compare each with this bot's average. Twice the average earns the full bonus.
        let better = |rate: f64, sum: f64| {
            if sum == 0.0 {
                return 0.0;
            }
            (rate * count / sum - 1.0).clamp(-1.0, 1.0)
        };
        let mut ratings = HashMap::new();
        for (&center, h) in grounds {
            let xp = better(h.experience, experience);
            let gain = (1.0 - hunter.wants_gold) * xp + hunter.wants_gold * better(h.gold, gold);
            // A party shares the benefit of a good hunt.
            let bonus = def.weight * Hunts::fresh(h.earned_at, now) * gain / hunter.party.max(1) as f64;
            let avoid = still_avoids(h, def, hunter.level, hunter.brave, now);
            if avoid.is_some() || bonus != 0.0 {
                ratings.insert(center, Rating { avoid, bonus, prey: None });
            }
        }
        Self { ratings, recent: Recent::default() }
    }

    fn rating(&self, center: Position) -> Rating {
        self.ratings.get(&center).copied().unwrap_or_default()
    }

    /// Somebody who comes along would rather not go there.
    pub(super) fn avoid(&mut self, center: Position, since: u64) {
        let rating = self.ratings.entry(center).or_default();
        rating.avoid = rating.avoid.max(Some(since));
    }

    pub(super) fn limit_prey(&mut self, center: Position, prey: Prey) {
        self.ratings.entry(center).or_default().prey = Some(prey);
    }
}

/// How hard the places are that bots go to, as a share of their own level: the most
/// timid, those of middling courage, and the bravest. From the behavior files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Courage {
    pub timid: f64,
    pub usual: f64,
    pub brave: f64,
    pub crazy: Option<Crazy>,
}

/// The very bravest now and then go where they have no business at all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crazy {
    /// Who does: those at least this brave, 0 to 1.
    pub from: f64,
    /// How likely each time they go hunting.
    pub chance: f64,
    /// The share of their own level they dare then.
    pub dares: f64,
}

impl Courage {
    /// For a bot this brave, 0 to 1.
    fn dares(&self, brave: f64) -> f64 {
        let brave = brave.clamp(0.0, 1.0);
        let between = |low: f64, high: f64, share: f64| low + (high - low) * share;
        if brave < 0.5 {
            between(self.timid, self.usual, brave * 2.0)
        } else {
            between(self.usual, self.brave, brave * 2.0 - 1.0)
        }
    }
}

/// The bot as far as hunting goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hunter {
    pub max_health: u32,
    /// 0 for one whose level says nothing about it now: it is hurt and does not mend.
    pub level: u32,
    /// What it fights with by choice, and how many of them go, itself included.
    pub with: FightsWith,
    pub party: usize,
    pub supported: bool,
    /// Without it a bot goes only where the monsters can hardly do anything to it.
    pub courage: Option<Courage>,
    /// This trip is a crazy one.
    pub daring: bool,
    /// 0 to 1.
    pub brave: f64,
    /// It died not long ago, here.
    pub died_at: Option<Position>,
    /// It does not care who was there first.
    pub pushy: bool,
    /// It has nothing to fight with but its fists, or is down to its last spear,
    /// which may break with the next throw.
    pub bare_handed: bool,
    /// It fights with a wand and has next to no mana left.
    pub spent: bool,
    /// How long one exchange of blows takes in the game it plays: no monster
    /// falls faster.
    pub turn_seconds: f64,
    /// How many times harder than in the plain game it is on monsters there.
    pub hits_harder: f64,
    /// Party help in the health-based estimate of danger, before `hits_harder`.
    pub helped_by: f64,
    /// Damage per second for estimating earnings, including everyone in the party.
    pub hunt_cut: f64,
    /// Usual time on the ground, when the plan includes a hunt.
    pub hunt_minutes: Option<f64>,
    /// Round trip per tile as a fraction of the time spent hunting.
    pub walk_cost: f64,
    /// How much gold counts for it beside experience: 0 not at all, 1 alone.
    pub wants_gold: f64,
}

/// What a kill there is worth to this bot. Experience and gold are measured in
/// different things, so they are multiplied, each with its weight: twice the gold
/// counts the same whether a ground pays little or much.
fn gain(prey: Prey, hunter: &Hunter) -> f64 {
    let gold = hunter.wants_gold.clamp(0.0, 1.0);
    f64::from(prey.experience.max(1)).powf(1.0 - gold) * (1.0 + prey.pay.max(0.0)).powf(gold)
}

/// How much gold counts for a bot that owns this much, in its pocket and at the
/// bank. The poor hunt for their next spears and their next meal.
pub fn wants_gold(owns: u32, greedy: f64, level: u32) -> f64 {
    // From 2,000 for a beginner to 6,000 at 80, when the best potions are in reach.
    // That lets a single shopping trip buy 300 shots at 12 gold on a 60% budget.
    let comfortable = 2000.0 + 50.0 * f64::from(level);
    let short = 1.0 - (f64::from(owns) / comfortable).min(1.0);
    0.1 + 0.6 * short + 0.2 * greedy.clamp(0.0, 1.0)
}

impl Hunter {
    pub(super) fn supported_level(&self) -> u32 {
        if self.supported && self.party > 1 && self.courage.is_some() && !self.bare_handed {
            (f64::from(self.level) * HEALER_FACTOR) as u32
        } else {
            self.level
        }
    }

    // Keep the health estimate for judging danger.
    fn damage_per_second(&self) -> f64 {
        let alone = if self.bare_handed { BARE_CUT } else { cut(self.max_health) };
        (alone + self.helped_by) * self.hits_harder
    }

    pub(super) fn hunt_damage(&self) -> f64 {
        if self.bare_handed {
            self.damage_per_second()
        } else {
            self.hunt_cut
        }
    }
}

/// The profile's damage already includes the server's pace.
pub(super) fn armed_cut(rules: &ot_game::Rules, with: FightsWith, level: u32, health: u32) -> f64 {
    let fighter = rules.fighters.iter().find(|f| f.with == with);
    fighter.map_or_else(|| cut(health) * rules.fights.hits_harder, |f| f.cut_at(level))
}

/// A party strikes together and shares its kills. Everyone shares the monsters
/// already there and those that come back during the trip.
fn kills_per_minute(prey: Prey, hunter: &Hunter, others: usize) -> f64 {
    let party = hunter.party.max(1);
    let fight = (prey.average_health / hunter.hunt_damage()).max(hunter.turn_seconds);
    let kills = 60.0 / (fight + BETWEEN_KILLS) / party as f64;
    let available = prey.returns_per_minute + f64::from(prey.count) / hunter.hunt_minutes.unwrap_or(1.0);
    kills.min(available / (party + others) as f64)
}

pub(super) fn walk_cost(walking: Walking, level: u32, minutes: Option<f64>) -> f64 {
    let Some(minutes) = minutes else { return 0.0 };
    let step = walking.step_seconds(walking.usual_ground, walking.speed_at(level), false);
    2.0 * DETOUR * step / (60.0 * minutes)
}

fn worth(prey: Prey, hunter: &Hunter, others: usize, distance: u32) -> f64 {
    let per_minute = gain(prey, hunter) * kills_per_minute(prey, hunter, others);
    // The bot earns only on the ground, but spends the walk there and back too.
    per_minute / (1.0 + f64::from(distance) * hunter.walk_cost)
}

/// What an armed fighter of this health is guessed to take off a monster each
/// second in the plain game.
pub fn cut(max_health: u32) -> f64 {
    (f64::from(max_health) / HEALTH_PER_CUT).max(LEAST_CUT)
}

/// Whether the bot goes hunting on this ground: it can do so without much risk, or
/// is up to it by its level and dares to.
pub fn suits(ground: &Ground, hunter: &Hunter) -> bool {
    is_safe(ground, hunter) || is_up_to(ground, hunter)
}

fn is_up_to(ground: &Ground, hunter: &Hunter) -> bool {
    // No healer saves somebody who falls in a blow or two.
    let survives = ground.threat.as_ref().is_some_and(|t| t.worst_hit < hunter.max_health.div_ceil(2));
    let level = if survives { hunter.supported_level() } else { hunter.level };
    dares(&ground.fits, &Hunter { level, ..*hunter })
}

/// Whether the bot stands its ground against one of these wherever it meets it, though
/// it did not come for it. By itself: those it hunts with may be anywhere just then.
pub fn takes_on(knowledge: &Knowledge, name: &str, hunter: &Hunter) -> bool {
    knowledge.kind_fits(name).is_some_and(|fits| dares(fits, &Hunter { party: 1, ..*hunter }))
}

/// The same for all of these at once, equal names side by side.
pub fn takes_on_all(knowledge: &Knowledge, names: &[&str], hunter: &Hunter) -> bool {
    knowledge.all_fit(names).is_some_and(|fits| dares(&fits, &Hunter { party: 1, ..*hunter }))
}

fn dares(fits: &Fits, hunter: &Hunter) -> bool {
    let (Some(courage), false) = (hunter.courage, hunter.bare_handed) else { return false };
    let shaken = if hunter.died_at.is_some() { SHAKEN } else { 1.0 };
    let usual = courage.dares(hunter.brave);
    let share = courage.crazy.filter(|_| hunter.daring).map_or(usual, |crazy| crazy.dares.max(usual));
    let dares = f64::from(hunter.level) * share * shaken;
    fits.level(hunter.with, hunter.party).is_some_and(|needs| f64::from(needs) <= dares)
}

/// Whether the bot sets out for something far too strong this time: alone, and not
/// soon after a death.
pub fn goes_crazy(hunter: &Hunter, rng: &mut Rng) -> bool {
    let Some(crazy) = hunter.courage.and_then(|courage| courage.crazy) else { return false };
    let sound = hunter.party == 1 && hunter.died_at.is_none() && hunter.level > 0 && !hunter.bare_handed;
    sound && hunter.brave >= crazy.from && rng.chance(crazy.chance)
}

/// Whether the monsters there can hardly do anything to the bot.
fn is_safe(ground: &Ground, hunter: &Hunter) -> bool {
    let Some(threat) = &ground.threat else { return false };
    if hunter.max_health == 0 || ground.count() == 0 {
        return false;
    }
    // The brave take on more, those who died lately less.
    let nerve = (0.6 + 0.8 * hunter.brave.clamp(0.0, 1.0)) * if hunter.died_at.is_some() { 0.6 } else { 1.0 };
    let health = f64::from(hunter.max_health) * nerve;
    if f64::from(threat.worst_hit) > health * BLOW_SHARE {
        return false;
    }
    // The ones that hurt most for what it takes to kill them go first.
    let cut = hunter.damage_per_second();
    let mut pack: Vec<(f64, f64)> = threat.pack.iter().filter(|m| m.0 > 0).map(|m| (f64::from(m.0), m.1)).collect();
    pack.sort_by(|a, b| (b.1 / b.0).total_cmp(&(a.1 / a.0)));
    let (mut seconds, mut taken) = (0.0, 0.0);
    for (monster_health, damage_per_second) in pack {
        seconds += (monster_health / cut).max(hunter.turn_seconds);
        taken += damage_per_second * seconds;
    }
    taken <= health
}

/// The land to keep out of on any walk: around every ground that does not suit.
/// Where that covers the town it lives in, it would hardly find a way out: there
/// it passes through a wide ground, out of reach of each single monster on it.
pub fn fears(knowledge: &Knowledge, from: Position, hunter: &Hunter) -> Vec<(Position, u32)> {
    let grounds: Vec<_> = knowledge.grounds_from(from).into_iter().filter(|g| !suits(g, hunter)).collect();
    danger_zones(knowledge, from, grounds)
}

fn danger_zones(knowledge: &Knowledge, from: Position, grounds: Vec<&Ground>) -> Vec<(Position, u32)> {
    let around = |g: &Ground| (g.center, g.radius + WILD_MARGIN);
    let wide: Vec<_> = grounds.iter().map(|g| around(g)).collect();
    if !knowledge.home(from).is_some_and(|home| feared(&wide, home)) {
        return wide;
    }
    let mut fears = Vec::new();
    for ground in grounds {
        if ground.starts.is_empty() {
            fears.push(around(ground));
        } else {
            fears.extend(ground.starts.iter().map(|&at| (at, WILD_MARGIN)));
        }
    }
    fears
}

fn near_death(g: &Ground, hunter: &Hunter) -> bool {
    hunter.died_at.is_some_and(|at| at.z == g.center.z && at.distance(g.center) <= g.radius + BAD_MEMORY_TILES)
}

fn candidates<'a>(knowledge: &'a Knowledge, from: Position, hunter: &'a Hunter) -> impl Iterator<Item = &'a Ground> {
    let within = in_reach(knowledge, from, hunter);
    knowledge.grounds_at_home(from).into_iter().filter(move |g| within(g) && suits(g, hunter))
}

fn in_reach<'a>(knowledge: &'a Knowledge, from: Position, hunter: &'a Hunter) -> impl Fn(&Ground) -> bool + 'a {
    // Not further than a bot finds its way home from, and on the floor of its
    // town, wherever in a house it stands right now, unless it is at home in the
    // caves as well.
    let floor = knowledge.home(from).map_or(from.z, |home| home.z);
    let (floors, reach) = (knowledge.hunt_floors(from), knowledge.hunt_reach(from));
    let near = move |g: &Ground| g.center.z.abs_diff(floor) <= floors && g.center.distance(from) <= reach;
    // Far out and nearer to another city, it would go home to the wrong one.
    let city = knowledge.city_index(from);
    let ours = move |g: &Ground| g.center.distance(from) <= NEAR_TILES || knowledge.city_index(g.center) == city;
    // On the mainland a place near a recent death is still a last resort.
    let island = city.is_some() && city == knowledge.beginners();
    move |g| near(g) && !(island && near_death(g, hunter)) && ours(g)
}

/// Whether there is anywhere to hunt from here at all. This walks the ways there
/// in thought, so it is not something to ask every moment.
pub fn any(knowledge: &Knowledge, from: Position, hunter: &Hunter, hurts: impl Fn(&str) -> bool) -> bool {
    Scouting::unlimited().any(knowledge, from, hunter, hurts).expect("unlimited search")
}

/// All the walks considered in one thought share this allowance, including
/// retries, other floors and the second ranking for the log.
pub(super) const TILES_PER_TURN: usize = 8_000;

struct Survey {
    from: Position,
    hunter: Hunter,
    candidates: Vec<usize>,
    ways: ClearWays,
}

/// Private to one bot. Only map work and dice survive a pause. Claims, company,
/// memories and exclusions are read again before acting on the result.
#[derive(Default)]
pub(super) struct Scouting {
    pub(super) left: usize,
    pub(super) pending: bool,
    start: Option<(Position, Hunter)>,
    members: Vec<u32>,
    pub(super) travel: Option<super::travel::Rolls>,
    surveys: Vec<Survey>,
    crazy: Option<bool>,
    // A retry can begin several turns later. Its dice must follow the first
    // ranking even if the bot has rolled for unrelated things in between.
    dice: Option<Rng>,
    rolls: Vec<f64>,
    rolled: usize,
}

impl Scouting {
    pub(super) fn cancel(&mut self) {
        // A new plan in this same thought gets only the unused tiles.
        self.surveys.clear();
        self.dice = None;
        self.rolls.clear();
        self.rolled = 0;
        self.crazy = None;
        self.travel = None;
        self.pending = false;
    }

    pub(super) fn new() -> Self {
        Self { left: TILES_PER_TURN, ..Self::default() }
    }

    pub(super) fn unlimited() -> Self {
        Self { left: usize::MAX, ..Self::default() }
    }

    pub(super) fn begin(&mut self, here: Position, hunter: Hunter, members: &[u32]) {
        if self.start != Some((here, hunter)) || self.members != members {
            self.cancel();
            self.start = Some((here, hunter));
            members.clone_into(&mut self.members);
        }
        self.left = TILES_PER_TURN;
        self.rolled = 0;
    }

    pub(super) fn crazy(&mut self, hunter: &Hunter, rng: &mut Rng) -> bool {
        *self.crazy.get_or_insert_with(|| goes_crazy(hunter, rng))
    }

    fn survey(&mut self, knowledge: &Knowledge, from: Position, hunter: &Hunter) -> usize {
        if let Some(i) = self.surveys.iter().position(|s| s.from == from && s.hunter == *hunter) {
            return i;
        }
        // One sort and one judgement per ground give both the possible
        // destinations and the dangers on the way.
        let within = in_reach(knowledge, from, hunter);
        let (mut candidates, mut dangers) = (Vec::new(), Vec::new());
        for (index, ground, home) in knowledge.nearby_grounds(from) {
            if !suits(ground, hunter) {
                dangers.push(ground);
            } else if home && within(ground) {
                candidates.push(index);
            }
        }
        let ways = ClearWays::new(from, danger_zones(knowledge, from, dangers));
        self.surveys.push(Survey { from, hunter: *hunter, candidates, ways });
        self.surveys.len() - 1
    }

    pub(super) fn any(
        &mut self,
        knowledge: &Knowledge,
        from: Position,
        hunter: &Hunter,
        hurts: impl Fn(&str) -> bool,
    ) -> Result<bool, Pending> {
        let i = self.survey(knowledge, from, hunter);
        let survey = &mut self.surveys[i];
        let mut try_way = within_limits(from);
        for &index in &survey.candidates {
            let g = &knowledge.grounds[index];
            if g.monsters.iter().any(|(name, _)| hurts(name))
                && try_way(g)
                && survey.ways.reaches(knowledge, g, &mut self.left)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The grounds with a good way to them, in the order the hunter considers them.
fn open<'a>(
    from: Position,
    grounds: impl Iterator<Item = &'a Ground> + 'a,
    mut reachable: impl FnMut(&Ground) -> bool + 'a,
) -> impl Iterator<Item = &'a Ground> + 'a {
    let mut try_way = within_limits(from);
    grounds.filter(move |ground| try_way(ground) && reachable(ground))
}

fn within_limits(from: Position) -> impl FnMut(&Ground) -> bool {
    let (mut near, mut far) = (0, 0);
    move |ground| {
        let is_near = ground.center.distance(from) <= NEAR_TILES;
        let (tried, most) = if is_near { (&mut near, NEAR_WAYS) } else { (&mut far, FAR_WAYS) };
        *tried += 1;
        *tried <= most
    }
}

fn best_first<T>(mut grounds: Vec<(f64, T)>) -> impl Iterator<Item = T> {
    grounds.sort_by(|a, b| b.0.total_cmp(&a.0));
    grounds.into_iter().map(|(_, ground)| ground)
}

/// What the best kill around here is worth to this hunter; 0 with nothing to
/// hunt. Whether there is a way to it is not looked into.
pub fn promise(knowledge: &Knowledge, from: Position, hunter: &Hunter) -> f64 {
    let grounds = candidates(knowledge, from, hunter).filter(|g| !near_death(g, hunter));
    grounds.map(|ground| gain(ground.prey(), hunter)).fold(0.0, f64::max)
}

/// The way to the places of each town, and the boats: what `otbot knowledge` prints for bots that live in cities.
pub fn prospects(knowledge: &Knowledge) -> String {
    let cities = knowledge.cities();
    let mut out = String::new();
    for (index, city) in cities.iter().enumerate() {
        let temple = city.temple;
        out += &format!("{}, around the temple at {},{},{}:\n", city.name, temple.x, temple.y, temple.z);
        for kind in [PlaceKind::Depot, PlaceKind::Shop, PlaceKind::Bank] {
            for place in knowledge.places_of(kind, temple) {
                let steps = knowledge.route(temple, place.center, 2, 0).map(|route| route.len());
                let way = steps.map_or("no way".to_string(), |steps| format!("{steps} steps"));
                out += &format!("  {:6} {:24} {way}\n", kind.name(), place.name);
            }
        }
        for boat in knowledge.crossings().iter().filter(|boat| boat.from == index) {
            let steps = |from, to| knowledge.route(from, to, 2, 0).map_or(0, |route| route.len());
            let (there, on) = (steps(temple, boat.stand), steps(boat.ashore, cities[boat.to].temple));
            let (to, price) = (&cities[boat.to].name, boat.price);
            let kind = if knowledge.beginners() == Some(index) { "guide" } else { "boat" };
            out += &format!("  {kind:6} to {to:21} {price} gold, {} ({there} steps, then {on})\n", boat.captain);
        }
    }
    out
}

/// What `otbot hunts` prints. Rank as on a first trip, with the same purse at
/// every level so the growing cost of supplies shows up in the choice.
pub fn hunts(knowledge: &Knowledge, courage: Option<Courage>, hunt_minutes: Option<f64>) -> String {
    let rules = knowledge.rules;
    let mut out = String::from("Alone with 2000 gold, usual courage and greed, no past hunts or dice.\n");
    for (city, from) in crate::danger::temples(knowledge) {
        out += &format!("{city}, from the temple at {},{},{}\n", from.x, from.y, from.z);
        for &(name, with) in rules.characters.vocations {
            let Some(fighter) = rules.fighters.iter().find(|f| f.with == with) else { continue };
            for level in [20, 40, 60, 80, 100, 150] {
                let hunter = Hunter {
                    level,
                    max_health: fighter.health_at(level) as u32,
                    with,
                    party: 1,
                    supported: false,
                    courage,
                    daring: false,
                    brave: 0.5,
                    died_at: None,
                    pushy: false,
                    bare_handed: false,
                    spent: false,
                    turn_seconds: rules.fights.turn_seconds,
                    hits_harder: rules.fights.hits_harder,
                    helped_by: 0.0,
                    hunt_cut: fighter.cut_at(level),
                    hunt_minutes,
                    walk_cost: walk_cost(rules.walking, level, hunt_minutes),
                    wants_gold: wants_gold(2000, 0.5, level),
                };
                let fears = fears(knowledge, from, &hunter);
                let score = |g: &Ground| worth(g.prey(), &hunter, 0, walking_distance(from, g.center));
                let grounds = candidates(knowledge, from, &hunter).map(|g| (score(g), g));
                let best = best_first(grounds.collect());
                out += &format!("  {name} level {level}\n");
                let mut choices = open(from, best, knowledge.clear_ways(from, &fears)).take(5).peekable();
                if choices.peek().is_none() {
                    out += "    nowhere to hunt\n";
                }
                for ground in choices {
                    let prey = ground.prey();
                    let kills = kills_per_minute(prey, &hunter, 0);
                    let xp = f64::from(prey.experience) * kills;
                    let gold = prey.pay * kills;
                    let c = ground.center;
                    out += &format!(
                        "    {} tiles, worth {:.2}  {xp:.1} exp/min, {gold:.1} gold/min  {} at {},{},{}\n",
                        c.distance(from),
                        score(ground),
                        ground.describe(),
                        c.x,
                        c.y,
                        c.z,
                    );
                }
            }
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub struct Choice {
    pub index: usize,
    why: String,
}

const LAST_RESORT: &str = ", with nowhere else to go";

impl Choice {
    pub fn reason(&self, last_resort: bool) -> &str {
        if last_resort {
            LAST_RESORT
        } else {
            &self.why
        }
    }
}

struct Score {
    index: usize,
    without_boredom: f64,
    score: f64,
}

/// The ground to go to and why. Where other bots of the program
/// are already, only what is left for each counts, and one that a real player has asked it
/// to leave is left in any case. On a crazy trip only what the bot
/// would keep away from on any other day will do.
#[allow(clippy::too_many_arguments)]
pub fn pick(
    knowledge: &Knowledge,
    claims: &Claims,
    owner: u32,
    from: Position,
    hunter: &Hunter,
    past: &Past,
    rng: &mut Rng,
    not: &[usize],
) -> Option<Choice> {
    Scouting::unlimited().pick(knowledge, claims, owner, from, hunter, past, rng, not).expect("unlimited search")
}

impl Scouting {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pick(
        &mut self,
        knowledge: &Knowledge,
        claims: &Claims,
        owner: u32,
        from: Position,
        hunter: &Hunter,
        past: &Past,
        rng: &mut Rng,
        not: &[usize],
    ) -> Result<Option<Choice>, Pending> {
        let i = self.survey(knowledge, from, hunter);
        let survey = &mut self.surveys[i];
        let mut scores = Vec::new();
        let mut avoided = Vec::new();
        for &index in &survey.candidates {
            if not.contains(&index) {
                continue;
            }
            let ground = &knowledge.grounds[index];
            let tame = hunter.daring && suits(ground, &Hunter { daring: false, ..*hunter });
            let shut = claims.has_no_way_to(ground.center, owner);
            if tame || shut || claims.keeps_away_from(ground.center, ground.radius + NEXT_TO_TILES, owner) {
                continue;
            }
            let rating = past.rating(ground.center);
            let prey = rating.prey.unwrap_or_else(|| ground.prey());
            if prey.count == 0 {
                continue;
            }
            if rating.avoid.is_some() || near_death(ground, hunter) {
                // Try an ordinary trip and the grounds set aside for now before going back.
                if !hunter.daring && not.is_empty() {
                    avoided.push((rating.avoid, index));
                }
                continue;
            }
            // More to gain is better, a long walk is worse, and no two days are the same.
            let others = if hunter.pushy { 0 } else { claims.hunters_near(ground.center, NEXT_TO_TILES, owner) };
            let distance = walking_distance(from, ground.center);
            let worth = worth(prey, hunter, others, distance);
            if self.rolled == self.rolls.len() {
                let dice = self.dice.get_or_insert_with(|| rng.clone());
                self.rolls.push(dice.range(0.6, 1.4));
                rng.next_u64();
            }
            let without_boredom = worth * self.rolls[self.rolled] * (1.0 + rating.bonus);
            self.rolled += 1;
            let score = without_boredom * past.recent.pull(ground);
            scores.push(Score { index, without_boredom, score });
        }
        // Stable sort in dice order. Keep the limits separate for each ranking,
        // but use the same walks even when trying again with fewer exclusions.
        let mut first = |order: &mut dyn Iterator<Item = usize>| -> Result<Option<usize>, Pending> {
            let mut try_way = within_limits(from);
            for index in order {
                let g = &knowledge.grounds[index];
                if try_way(g) && survey.ways.reaches(knowledge, g, &mut self.left)? {
                    return Ok(Some(index));
                }
            }
            Ok(None)
        };
        let ranked = |by: fn(&Score) -> f64| best_first(scores.iter().map(|s| (by(s), s.index)).collect());
        let Some(index) = first(&mut ranked(|s| s.score))? else {
            avoided.sort_by_key(|&(at, _)| at);
            let open = first(&mut avoided.into_iter().map(|(_, index)| index))?;
            return Ok(open.map(|index| Choice { index, why: LAST_RESORT.into() }));
        };
        let tired_of = if scores.iter().any(|s| s.score < s.without_boredom) {
            first(&mut ranked(|s| s.without_boredom))?
                .filter(|&i| i != index && scores.iter().any(|s| s.index == i && s.score < s.without_boredom))
                .and_then(|i| {
                    let prey = &knowledge.grounds[i].monsters;
                    prey.iter().max_by_key(|(name, count)| past.recent.familiarity(name, *count))
                })
        } else {
            None
        };
        let why = if let Some((name, _)) = tired_of {
            format!(", tired of {}", name.to_lowercase())
        } else if past.rating(knowledge.grounds[index].center).bonus > 0.0 {
            ", went well there last time".into()
        } else {
            String::new()
        };
        Ok(Some(Choice { index, why }))
    }
}

pub(super) fn is_badly_hurt(them: &crate::world::Creature, social: f64) -> bool {
    let below = super::nature::sees_need_below(HURT_SHARE, social) * 100.0;
    them.health_percent > 0 && f64::from(them.health_percent) <= below
}

/// Whether anybody in sight is as badly hurt as that, or in need of a potion, which is
/// given below `heal_below`: worth a closer look.
pub fn somebody_is_hurt(world: &World, social: f64, heal_below: f64) -> bool {
    let potion_below = super::nature::sees_need_below(heal_below, social) * 100.0;
    let hurt = |c: &crate::world::Creature| {
        is_badly_hurt(c, social) || (c.health_percent > 0 && f64::from(c.health_percent) < potion_below)
    };
    world.visible_creatures().any(|c| c.kind == CreatureKind::Player && c.id != world.player_id && hurt(c))
}

/// The badly hurt players nearby with a monster at them, the nearest first: that
/// monster, and the player's name. For those who help. Only what the hunter could take on itself, and never on land
/// it fears.
pub fn in_trouble(
    world: &World,
    knowledge: &Knowledge,
    here: Position,
    hunter: &Hunter,
    (given_up, by_spell): (&[u32], &[u32]),
    fears: &[(Position, u32)],
    social: f64,
) -> Vec<(u32, String)> {
    let nerve = 0.6 + 0.8 * hunter.brave.clamp(0.0, 1.0);
    let bearable = |name: &str| {
        let most = f64::from(hunter.max_health) * nerve * BLOW_SHARE;
        knowledge.beast(name).is_some_and(|beast| f64::from(beast.worst_hit) <= most)
    };
    let hurt = world.visible_creatures().filter(|c| {
        let near = c.pos.z == here.z && c.pos.distance(here) <= HELP_TILES;
        let player = c.kind == CreatureKind::Player && c.id != world.player_id;
        player && near && is_badly_hurt(c, social)
    });
    let monsters = || world.visible_creatures().filter(|c| c.kind == CreatureKind::Monster && c.health_percent > 0);
    let found = hurt.filter_map(|player| {
        let at_them = |m: &&crate::world::Creature| m.pos.z == player.pos.z && m.pos.distance(player.pos) <= 1;
        let open = |m: &&crate::world::Creature| !given_up.contains(&m.id) && !feared(fears, m.pos);
        let foes = monsters().filter(at_them).filter(open).filter(|m| bearable(&m.name));
        let monster = foes.min_by_key(|m| by_spell.contains(&m.id))?;
        Some((player.pos.distance(here), monster.id, player.name.clone()))
    });
    let mut found: Vec<(u32, u32, String)> = found.collect();
    found.sort();
    found.into_iter().map(|(_, id, name)| (id, name)).collect()
}

/// The player of this name, where they can be fought.
pub fn opponent(world: &World, knowledge: &Knowledge, here: Position, name: &str) -> Option<u32> {
    let one = super::company::by_name(world, name)?;
    let open = !knowledge.is_safe(one.pos) && !knowledge.is_safe(here);
    (open && one.pos.z == here.z && one.health_percent > 0).then_some(one.id)
}

/// The player a hunter attacks, if it `begins` a fight with anybody just now: the one it
/// has had `enough_of`, or the one it `strikes` for the sake of it. A `killer` looks for
/// an `easy` win in a quarrel too.
pub fn goes_for(begins: bool, killer: bool, easy: &[u32], enough_of: Option<u32>, strikes: Option<u32>) -> Option<u32> {
    let enough_of = enough_of.filter(|id| !killer || easy.contains(id));
    enough_of.or(strikes).filter(|_| begins)
}

/// Which fights are the bots' own, with real players about.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnFights(Vec<u32>);

impl OwnFights {
    /// The bot goes for this one.
    pub fn begin(&mut self, id: u32) {
        if !self.0.contains(&id) {
            self.0.push(id);
        }
    }

    /// The monsters that the `real` players in sight are fighting: those right beside
    /// one of them, and, since they may shoot, those that are hurt. But not what was hurt
    /// before they came, or what the bot itself began with. One of theirs that attacks
    /// the bot stays theirs, though it is the bot's `target` then.
    pub fn theirs(&mut self, world: &World, real: &[Position], target: Option<u32>) -> Vec<u32> {
        let monsters = || world.visible_creatures().filter(|c| c.kind == CreatureKind::Monster);
        if real.is_empty() {
            self.0 = monsters().filter(|c| c.health_percent < 100).map(|c| c.id).collect();
        }
        let theirs = |c: &&crate::world::Creature| {
            let beside = real.iter().any(|p| p.z == c.pos.z && p.distance(c.pos) <= 1);
            beside || (c.health_percent < 100 && real.iter().any(|p| p.z == c.pos.z))
        };
        let theirs: Vec<u32> = monsters().filter(|c| !self.0.contains(&c.id)).filter(theirs).map(|c| c.id).collect();
        if let Some(id) = target.filter(|id| !theirs.contains(id)) {
            self.begin(id);
        }
        theirs
    }
}

/// Where a blow or shot can land from here, even if the hunter would rather come closer.
pub fn can_hit(world: &World, here: Position) -> impl Fn(Position) -> bool + '_ {
    let reach = super::reflexes::fighting_reach(world);
    move |at| at.z == here.z && here.distance(at) <= reach && (reach == 1 || world.clear_shot(here, at))
}

/// Prefer what the weapon hurts, then a clear shot and the nearest monster of this ground.
/// None of `given_up`, none on feared land and none somebody else is at (unless the
/// hunter does not care). What is among `theirs` belongs to a real player, whoever the hunter is.
pub fn prey(
    world: &World,
    ground: &Ground,
    here: Position,
    (given_up, by_spell): (&[u32], &[u32]),
    fears: &[(Position, u32)],
    pushy: bool,
    theirs: &[u32],
) -> Option<u32> {
    let hits = can_hit(world, here);
    let players: Vec<Position> = world
        .visible_creatures()
        .filter(|c| c.kind == CreatureKind::Player && c.id != world.player_id)
        .map(|c| c.pos)
        .collect();
    world
        .visible_creatures()
        .filter(|c| c.kind == CreatureKind::Monster && c.pos.z == here.z && c.health_percent > 0)
        .filter(|c| !given_up.contains(&c.id) && !theirs.contains(&c.id))
        .filter(|c| ground.monsters.iter().any(|(name, _)| name.eq_ignore_ascii_case(&c.name)))
        .filter(|c| c.pos.distance(ground.center) <= ground.radius + WILD_MARGIN)
        .filter(|c| !feared(fears, c.pos))
        // Somebody is standing next to it: that one is taken.
        .filter(|c| pushy || !players.iter().any(|p| p.z == c.pos.z && p.distance(c.pos) <= 1))
        .min_by_key(|c| (by_spell.contains(&c.id), !hits(c.pos), c.pos.distance(here), c.id))
        .map(|c| c.id)
}

impl Brain {
    /// The share of the wish that counts in the draw, then the share of the usual
    /// hunting time and of the rate at which the wish returns.
    pub(super) fn hunt_share(&self, world: &World) -> (f64, f64) {
        let rates = &self.behavior.needs;
        let Some(until) = rates.island_until_level else { return (1.0, 1.0) };
        let level = u32::from(world.stats.level);
        if level <= 1 || !self.shared.on_island(world) || self.home_city() != self.shared.knowledge.beginners() {
            return (1.0, 1.0);
        }
        // A full wish still gets nearly half the draws against hanging out. At three tenths
        // of the usual pace a middling villager hunts for about 13 minutes and rests for 50.
        if level >= until {
            return (rates.island_hunt_floor, 0.3);
        }
        let share = f64::from(until - level) / f64::from(until);
        (share.max(rates.island_hunt_floor), 1.0)
    }

    /// The hunting ground the bot is out for, by itself or with other bots.
    pub(super) fn hunting_ground(&self) -> Option<&crate::knowledge::Ground> {
        let along = || self.shared.bands.borrow().goes_with(self.shared.owner).and_then(|(ground, _)| ground);
        let ground = self.trip.filter(|_| !self.trip_over).or_else(along)?;
        self.shared.knowledge.grounds.get(ground)
    }

    pub(super) fn ground_here(&self, here: Position, now: f64) -> Option<&crate::knowledge::Ground> {
        match self.hunting_ground() {
            Some(g) => tree::is_on(g, here).then_some(g),
            // Following a player it has picked no ground of its own.
            None if self.company.with().is_some() || self.company.begins(now) => {
                self.shared.knowledge.grounds.iter().find(|g| tree::is_on(g, here))
            }
            None => None,
        }
    }

    /// The ground it is actually on. It may have dropped the plan to run for its life.
    pub(super) fn ground_at(&self, here: Position) -> Option<Position> {
        let knowledge = &self.shared.knowledge;
        if self.behavior.hunt_memory.is_none() || self.shared.island_at(here) || knowledge.is_safe(here) {
            return None;
        }
        let chosen = self.hunting_ground().filter(|g| tree::is_on(g, here));
        let nearest = || {
            let region = knowledge.region(here);
            knowledge
                .grounds
                .iter()
                .filter(|g| g.region == region && tree::is_on(g, here))
                .min_by_key(|g| g.center.distance(here))
        };
        chosen.or_else(nearest).map(|g| g.center)
    }

    // Only death costs experience. Keep the last standing before the loss,
    // even if the server takes several turns to tell us about the death.
    pub(super) fn update_visit(&mut self, world: &World) {
        self.level_alive = self.level_alive.max(world.stats.level);
        let Some(mut visit) = self.visit.take() else { return };
        if u64::from(world.stats.experience) >= visit.last.experience {
            visit.last = self.standing(world);
        }
        self.visit = Some(visit);
    }

    pub(super) fn track_hunt(&mut self, world: &World, now: f64) {
        let ground = self.hunting_ground().filter(|_| !self.fleeing && self.behavior.hunt_memory.is_some());
        let Some(ground) = ground else {
            self.finish_visit(world, now);
            return;
        };
        let center = ground.center;
        if self.visit.as_ref().is_some_and(|v| v.center == center) {
            self.update_visit(world);
            return;
        }
        let arrived = world.pos.is_some_and(|here| tree::is_on(ground, here)) && !self.shared.on_island(world);
        let main = ground.main_prey().filter(|_| arrived).map(str::to_lowercase);
        self.record_visit(world, now);
        if let Some(kind) = main {
            let before = self.standing(world);
            self.visit = Some(Visit { center, began: now, before, last: before, fallback: Some(kind) });
        }
    }

    /// The last visit ends the trip. It may already be over if the bot was between grounds.
    pub(crate) fn finish_visit(&mut self, world: &World, now: f64) {
        self.record_visit(world, now);
        if !self.trip_prey.is_empty() {
            let prey = std::mem::take(&mut self.trip_prey);
            if let Some(def) = self.behavior.hunt_memory {
                self.shared.people.borrow_mut().recent_prey.hunted(prey, def);
            }
        }
    }

    fn record_visit(&mut self, world: &World, now: f64) {
        self.update_visit(world);
        let (Some(visit), Some(def)) = (self.visit.take(), self.behavior.hunt_memory) else { return };
        if visit.last.experience > visit.before.experience {
            self.trip_prey.extend(visit.fallback);
        }
        let minutes = (now - visit.began) / 60.0;
        if minutes < def.min_minutes {
            return;
        }
        let experience = visit.last.experience.saturating_sub(visit.before.experience) as f64 / minutes;
        let gold = f64::from(visit.last.gold.saturating_sub(visit.before.gold)) / minutes;
        let mut people = self.shared.people.borrow_mut();
        people.last_gain = Some((visit.center, experience > 0.0 || gold > 0.0));
        people.hunted_at(visit.center, |h| {
            h.earned(experience, gold, def.latest, crate::wardrobe::today());
        });
        if world.rules.talk.public.is_some() && self.behavior.talk.is_some() && self.channel_rng.chance(0.2) {
            if let Some(place) = self.name_of_hunt(visit.center) {
                people.happened(News::Hunted, place, now);
            }
        }
    }

    fn name_of_hunt(&self, center: Position) -> Option<String> {
        let knowledge = &self.shared.knowledge;
        let ground = knowledge.grounds.iter().find(|g| g.center == center)?;
        let monster = ground.main_prey()?;
        let town = knowledge.area(center)?;
        let place = format!("{monster} near {town}");
        talk::channel::name_ok(&place).then(|| place.to_lowercase())
    }

    pub(super) fn hunt_to_tell(&self, world: &World, now: f64) -> Option<(talk::Hunt, String)> {
        use talk::Hunt;
        if let Some(ground) = world.pos.and_then(|here| self.ground_here(here, now)).filter(|_| !self.fleeing) {
            return Some((Hunt::Hunting, self.name_of_hunt(ground.center).unwrap_or_default()));
        }
        let people = self.shared.people.borrow();
        if let Some(center) = people.fatal_visit {
            return Some((Hunt::Died, self.name_of_hunt(center)?));
        }
        let latest = |h: &crate::memory::Hunts| h.earned_at.max(h.ran_at).max(h.died_at);
        let (center, h) = people.grounds().iter().max_by_key(|(_, h)| latest(h))?;
        let gained = people
            .last_gain
            .filter(|(at, _)| at == center)
            .map_or(h.experience > 0.0 || h.gold > 0.0, |(_, gain)| gain);
        let at = latest(h);
        // Earnings can be recorded on the same turn as a death or a flight.
        let result = if at == 0 {
            return None;
        } else if at == h.died_at {
            Hunt::Died
        } else if at == h.ran_at {
            Hunt::Ran
        } else if gained {
            Hunt::Earned
        } else {
            Hunt::Quiet
        };
        Some((result, self.name_of_hunt(*center)?))
    }

    pub(super) fn check_hunting_grounds(&mut self, world: &World, hunter: Hunter, now: f64) {
        // Where it could hunt is judged from home, and what it fears, from here.
        // Finding out means walking the ways there in thought: now and then is enough.
        // A follower uses support only when judging the leader's ground below.
        let bonus = hunter.supported_level() > hunter.level;
        let strength = (hunter.max_health, hunter.bare_handed, hunter.level, hunter.party, hunter.daring, bonus);
        let grown = strength != self.can_hunt_at_health;
        if let Some(here) = world.pos.filter(|_| now >= self.can_hunt_known_until || grown) {
            self.can_hunt_at_health = strength;
            // Standing somewhere the map does not know as land (pushed onto
            // something odd, or just arrived), there is no telling: ask again soon.
            let home = self.shared.knowledge.home(here);
            let hurts = |name: &str| !self.reflexes.dull.does_nothing_to(world, name, now);
            let answer = home.map(|home| self.scouting.any(&self.shared.knowledge, home, &hunter, hurts));
            match answer {
                Some(Err(Pending)) => self.scouting.pending = true,
                ready => self.can_hunt = ready == Some(Ok(true)),
            }
            let mut fears = if home == Some(here) {
                let i = self.scouting.survey(&self.shared.knowledge, here, &hunter);
                self.scouting.surveys[i].ways.fears().to_vec()
            } else {
                fears(&self.shared.knowledge, here, &hunter)
            };
            self.crowded.retain(|(_, until)| now < *until);
            self.can_hunt_known_until = now + if home.is_some() { CAN_HUNT_HOLDS_SECONDS } else { 3.0 };
            for &(place, until) in &self.crowded {
                fears.push((place, CROWDED_REACH));
                self.can_hunt_known_until = self.can_hunt_known_until.min(until);
            }
            if self.scouting.pending {
                self.can_hunt_known_until = now;
            }
            self.mover.fear(fears);
        }
        // With bare hands a bot holds its own only where it would go hunting
        // that way; anywhere wilder it is as good as unarmed.
        self.out_of_its_depth = hunter.bare_handed
            && world.pos.is_some_and(|here| feared(&fears(&self.shared.knowledge, here, &hunter), here));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::knowledge::Threat;

    /// A beginner of middling courage, in a game that goes by the default profile's rules.
    pub(crate) fn novice() -> Hunter {
        let rules = crate::profile::rules();
        Hunter {
            max_health: 185,
            brave: 0.5,
            died_at: None,
            pushy: false,
            bare_handed: false,
            spent: false,
            turn_seconds: rules.fights.turn_seconds,
            hits_harder: 1.0,
            helped_by: 0.0,
            hunt_cut: armed_cut(rules, FightsWith::Melee, 8, 185),
            hunt_minutes: Some(42.5),
            walk_cost: walk_cost(rules.walking, 8, Some(42.5)),
            wants_gold: 0.0,
            level: 8,
            with: FightsWith::Melee,
            party: 1,
            supported: false,
            courage: None,
            daring: false,
        }
    }

    pub(crate) fn ground(x: u16, worst_hit: u32, dps: f64, experience: u32) -> Ground {
        Ground {
            center: Position::new(x, 100, 7),
            region: 1,
            radius: 3,
            starts: Vec::new(),
            monsters: vec![("Thing".into(), 3)],
            threat: Some(Threat {
                health: 50,
                worst_hit,
                damage_per_second: dps,
                ranged: false,
                lingering: false,
                pack: [(50, dps); 3],
            }),
            by_kind: vec![Prey { count: 3, average_health: 50.0, returns_per_minute: 3.0, experience, pay: 0.0 }],
            fits: Default::default(),
        }
    }

    #[test]
    fn the_way_off_the_island_is_listed_apart_from_the_boats() {
        let ways = prospects(&crate::knowledge::tests::with_beginners());
        assert!(ways.contains("boat   to Eastport"));
        assert!(ways.contains("guide  to Eastport"));
    }

    #[test]
    fn a_ground_suits_when_its_monsters_cannot_do_much() {
        let novice = novice();
        assert!(suits(&ground(0, 8, 1.5, 10), &novice), "snakes");
        assert!(suits(&ground(0, 30, 3.0, 20), &novice), "trolls");
        assert!(!suits(&ground(0, 105, 26.0, 150), &novice), "cyclopes");
        assert!(!suits(&ground(0, 20, 9.0, 30), &novice), "weak blows, but too many of them");
        // The same cyclopes are fine for someone who has grown.
        assert!(suits(&ground(0, 105, 26.0, 150), &Hunter { max_health: 1500, ..novice }));
        // Courage and a fresh death move the line.
        let wasps = ground(0, 45, 3.0, 25);
        assert!(!suits(&wasps, &novice));
        assert!(suits(&wasps, &Hunter { brave: 1.0, ..novice }));
        let trolls = ground(0, 30, 3.0, 20);
        assert!(!suits(&trolls, &Hunter { died_at: Some(Position::new(500, 500, 7)), ..novice }));
        // Where it hits harder, it is done with them before they can do much.
        let many = ground(0, 15, 12.0, 25);
        assert!(!suits(&many, &novice));
        assert!(suits(&many, &Hunter { hits_harder: 2.5, ..novice }));
        // What dies quickly bites for a short while only: even the timid go for
        // snakes with a troll among them, but not for something as biting that lasts.
        let timid = Hunter { brave: 0.2, ..novice };
        let snakes = ground(0, 15, 3.9, 12);
        assert!(suits(&snakes, &timid));
        let tough = Threat { health: 200, pack: [(200, 3.9); 3], ..snakes.threat.unwrap() };
        assert!(!suits(&Ground { threat: Some(tough), ..snakes }, &timid));
        // With nothing but fists, only what dies easily and bites little.
        let fists = Hunter { bare_handed: true, ..novice };
        assert!(suits(&ground(0, 5, 1.0, 5), &fists), "bugs");
        assert!(!suits(&ground(0, 8, 1.5, 10), &fists), "snakes take too long");
        assert!(!suits(&ground(0, 30, 3.0, 20), &fists), "trolls");
        assert!(!suits(&ground(0, 30, 3.0, 20), &Hunter { max_health: 400, ..fists }), "trolls, for one grown");
        // Nobody goes where the monsters are not known.
        assert!(!suits(&Ground { threat: None, ..trolls }, &Hunter { max_health: 100_000, ..novice }));
    }

    #[test]
    fn courage_says_how_hard_a_place_a_bot_goes_to() {
        use crate::danger::{Fits, Foe};
        let courage = Courage { timid: 0.5, usual: 1.0, brave: 1.5, crazy: None };
        let cyclopes = [(Foe { health: 260.0, blows: 26.0, other: 0.0, hardest: 105.0 }, 3)];
        let fits = Fits::of(&cyclopes, crate::profile::rules().fighters);
        let needs = |party| fits.level(FightsWith::Melee, party).unwrap();
        let ground = Ground { fits: fits.clone(), ..ground(0, 105, 26.0, 150) };
        let hunter = |brave, level| Hunter { level, brave, courage: Some(courage), ..novice() };
        let lowest = |brave: f64| (1..400).find(|level| suits(&ground, &hunter(brave, *level))).unwrap();
        assert_eq!(lowest(0.5), needs(1), "at its level");
        assert_eq!(lowest(0.0), needs(1) * 2, "below its strength");
        assert_eq!(lowest(1.0), (f64::from(needs(1)) / 1.5).ceil() as u32, "above it");
        let grown = hunter(0.5, needs(1));
        assert!(!suits(&ground, &Hunter { courage: None, ..grown }), "without courage only what is safe");
        assert!(!suits(&ground, &Hunter { bare_handed: true, ..grown }));
        assert!(!suits(&ground, &Hunter { died_at: Some(Position::new(500, 500, 7)), ..grown }), "shaken");
        assert!(!suits(&ground, &Hunter { level: 0, ..grown }), "hurt for good");
        // Together they are up to it sooner.
        assert!(needs(3) < needs(1));
        assert!(suits(&ground, &Hunter { party: 3, ..hunter(0.5, needs(3)) }));
        assert!(!suits(&ground, &hunter(0.5, needs(3))));
        // What is safe stays so for the most timid beginner.
        let snakes = Ground { fits: Fits::default(), ..self::ground(0, 8, 1.5, 10) };
        assert!(suits(&snakes, &hunter(0.0, 8)));
    }

    #[test]
    fn on_the_way_it_takes_on_one_of_those_it_would_not_hunt_in_numbers() {
        let rows = ["###############", "#:::::........#", "#::T::...r.r..#", "#:::::........#", "###############"];
        let k = crate::knowledge::tests::knowledge_with(&rows, &bestiary());
        let alone = k.kind_fits("rat").and_then(|fits| fits.level(FightsWith::Melee, 1)).unwrap();
        let courage = Courage { timid: 0.7, usual: 1.0, brave: 1.3, crazy: None };
        let hunter = Hunter { level: alone, courage: Some(courage), ..novice() };
        assert!(takes_on(&k, "Rat", &hunter) && !is_up_to(&k.grounds[0], &hunter), "{alone}: {:?}", k.grounds);
        assert!(!takes_on(&k, "Rat", &Hunter { brave: 0.0, ..hunter }), "not the timid");
        assert!(takes_on_all(&k, &["Rat"], &hunter) && !takes_on_all(&k, &["Rat"; 8], &hunter), "nor a whole pack");
        assert!(!takes_on(&k, "Dragon", &hunter), "nobody knows what that does");
    }

    #[test]
    fn a_crazy_trip_leads_to_what_is_far_too_strong_and_to_nothing_else() {
        let rows = [
            "###########################################################",
            "#:::::#...................................................#",
            "#::T::d..............s.s........................r.r.......#",
            "#:::::#...................................................#",
            "###########################################################",
        ];
        let k = crate::knowledge::tests::knowledge_with(&rows, &bestiary());
        let temple = Position::new(103, 102, 7);
        let rats = k.grounds.iter().position(|g| g.monsters[0].0 == "Rat").unwrap();
        let needs = k.grounds[rats].fits.level(FightsWith::Melee, 1).unwrap();
        let crazy = Crazy { from: 0.9, chance: 0.5, dares: 2.0 };
        let courage = Courage { timid: 0.7, usual: 1.0, brave: 1.3, crazy: Some(crazy) };
        let level = needs.div_ceil(2);
        let hero = Hunter { level, max_health: 300, brave: 1.0, courage: Some(courage), ..novice() };
        let mut rng = Rng::seeded(4);
        let past = Past::default();
        let mut goes =
            |hunter: Hunter| pick(&k, &Claims::default(), 1, temple, &hunter, &past, &mut rng, &[]).map(|c| c.index);
        assert!((0..10).all(|_| goes(hero).is_some_and(|ground| ground != rats)), "on any other day");
        assert!((0..10).all(|_| goes(Hunter { daring: true, ..hero }) == Some(rats)));
        let weak = Hunter { level: level / 2, daring: true, ..hero };
        assert_eq!(goes(weak), None, "there is a limit to it");
        // Who goes: the very brave, sometimes, alone, and not soon after a death.
        let mut times = |hunter: Hunter| (0..100).filter(|_| goes_crazy(&hunter, &mut rng)).count();
        assert!((25..75).contains(&times(hero)));
        assert_eq!(times(Hunter { brave: 0.8, ..hero }), 0);
        assert_eq!(times(Hunter { party: 2, ..hero }), 0);
        assert_eq!(times(Hunter { died_at: Some(temple), ..hero }), 0);
    }

    fn bestiary() -> ot_data::Monsters {
        use ot_data::monsters::{Attack, Monster};
        let bite = |max_damage| Attack {
            name: "melee".into(),
            interval_ms: 2000,
            chance: 100,
            max_damage,
            ..Attack::default()
        };
        let mut monsters = ot_data::Monsters::default();
        let snake =
            Monster { name: "Snake".into(), health: 15, experience: 10, attacks: vec![bite(8)], ..Monster::default() };
        let rat = Monster {
            name: "Rat".into(),
            health: 900,
            experience: 400,
            attacks: vec![bite(150)],
            ..Monster::default()
        };
        monsters.add(snake);
        monsters.add(rat);
        monsters
    }

    pub(crate) const MEMORY: MemoryDef = MemoryDef {
        after_death: 4,
        after_flight: 2,
        min_minutes: 5.0,
        latest: 0.25,
        weight: 0.12,
        recent_hunts: 4,
        boredom: 0.5,
    };

    fn two_equal_grounds() -> (Knowledge, Position) {
        let rows = [
            "####################::::::###################",
            "#s..................::T:::.................s#",
            "#############################################",
        ];
        let k = crate::knowledge::tests::knowledge_with(&rows, &bestiary());
        assert_eq!(k.grounds.len(), 2);
        (k, Position::new(122, 101, 7))
    }

    #[test]
    fn a_lone_monster_and_a_cave_always_in_sight_pay_only_once_per_trip() {
        let hunter = Hunter { hunt_minutes: Some(10.0), ..novice() };
        for (row, count) in [("s", 1.0), ("s...s...s", 3.0)] {
            let k = crate::knowledge::tests::knowledge_with(&[row], &bestiary());
            let prey = k.grounds[0].prey();
            assert_eq!(prey.returns_per_minute, 0.0);
            assert_eq!(kills_per_minute(prey, &hunter, 0), count / 10.0);
        }
    }

    #[test]
    fn twice_the_yield_pays_for_a_walk_of_120_tiles() {
        assert!(score(120, 20) > score(10, 10));
    }

    #[test]
    fn for_the_same_yield_the_shorter_walk_wins() {
        assert!(score(10, 10) > score(120, 10));
    }

    #[test]
    fn a_very_long_walk_can_cost_more_than_the_extra_yield() {
        assert!(score(1500, 20) < score(10, 10));
    }

    fn score(tiles: u32, experience: u32) -> f64 {
        let prey = ground(100, 8, 1.5, experience).prey();
        worth(prey, &novice(), 0, tiles)
    }

    #[test]
    fn it_earns_nothing_on_either_leg_of_the_walk() {
        let walking = crate::profile::rules().walking;
        let hunter = Hunter { walk_cost: walk_cost(walking, 41, Some(5.0)), ..novice() };
        let prey = ground(100, 8, 1.5, 10).prey();
        // At level 41 a step takes half a second. With bends, 200 tiles each way take five minutes.
        assert_eq!(worth(prey, &hunter, 0, 200), worth(prey, &hunter, 0, 0) / 2.0);
    }

    #[test]
    fn the_report_orders_five_reachable_hunts_for_each_level_and_vocation() {
        let row = format!("::T:::{}", "..........s".repeat(6));
        let mut k = crate::knowledge::tests::knowledge_with(&[&row], &bestiary());
        assert_eq!(k.grounds.len(), 6);
        for g in &mut k.grounds {
            g.by_kind[0].pay = 3.0;
        }
        // Only the last place gets more monsters during the trip.
        k.grounds[5].by_kind[0].returns_per_minute = 3.0;
        let report = hunts(&k, None, Some(42.5));
        assert_eq!(report, hunts(&k, None, Some(42.5)));
        assert!(report.contains("Testville"));
        for &(name, _) in k.rules.characters.vocations {
            for level in [20, 40, 60, 80, 100, 150] {
                let heading = format!("  {name} level {level}\n");
                let (_, rows) = report.split_once(&heading).unwrap();
                let top: Vec<_> = rows.lines().take_while(|line| line.starts_with("    ")).collect();
                assert_eq!(top.len(), 5);
                assert!(top[0].contains("69 tiles") && top[0].contains("worth"));
                assert!(top[0].contains("30.2 exp/min, 9.1 gold/min  1 snake at 171,100,7"));
                assert!(top[1].contains("0.2 exp/min, 0.1 gold/min  1 snake at 116,100,7"));
            }
        }
    }

    #[test]
    fn a_mage_and_a_knight_outgrow_the_easy_ground_as_their_fights_get_shorter() {
        let (mut k, _) = two_equal_grounds();
        k.rules = crate::profile::Profile::named("canary-860").unwrap().rules();
        // The small cave runs out of prey. The other pays a little more per kill but takes longer.
        k.grounds[0].by_kind[0] =
            Prey { count: 1, average_health: 50.0, returns_per_minute: 6.0, experience: 100, pay: 99.0 };
        k.grounds[1].by_kind[0] =
            Prey { count: 1, average_health: 800.0, returns_per_minute: 12.0, experience: 110, pay: 109.0 };
        let report = hunts(&k, None, Some(42.5));
        assert!(report.contains("Testville, from the temple at 122,101,7"));
        for vocation in ["sorcerer", "knight"] {
            let first = |level| {
                let heading = format!("  {vocation} level {level}\n");
                report.split_once(&heading).unwrap().1.lines().next().unwrap()
            };
            assert!(first(20).contains("602.4 exp/min"), "{}", first(20));
            assert!(first(60).contains("at 143,101,7"), "{}", first(60));
        }
    }

    #[test]
    fn it_grows_out_of_a_death_and_sooner_out_of_a_fright() {
        let (k, home) = two_equal_grounds();
        let first = k.grounds[0].center;
        let died = Hunts { died_level: 8, died_at: 100, ..Hunts::default() };
        let ran = Hunts { ran_level: 8, ran_at: 100, ..Hunts::default() };
        let returns = |what, level, brave| {
            let hunter = Hunter { level, brave, ..novice() };
            let past = Past::of(&HashMap::from([(first, what)]), MEMORY, &hunter, 100);
            let mut rng = Rng::seeded(10);
            let claims = Claims::default();
            (0..40).any(|_| pick(&k, &claims, 1, home, &hunter, &past, &mut rng, &[]).unwrap().index == 0)
        };
        assert!(!returns(died, 11, 0.0) && returns(died, 12, 0.0));
        assert!(!returns(died, 9, 1.0) && returns(died, 10, 1.0));
        assert!(!returns(ran, 9, 0.0) && returns(ran, 10, 0.0));
        assert!(!returns(ran, 8, 1.0) && returns(ran, 9, 1.0));
    }

    #[test]
    fn having_died_everywhere_it_tries_the_oldest_first() {
        let (k, home) = two_equal_grounds();
        let died = |died_at| Hunts { died_level: 8, died_at, ..Hunts::default() };
        let grounds = HashMap::from([(k.grounds[0].center, died(100)), (k.grounds[1].center, died(50))]);
        let hunter = Hunter { died_at: Some(k.grounds[0].center), ..novice() };
        let past = Past::of(&grounds, MEMORY, &hunter, 100);
        let mut claims = Claims::default();
        let mut rng = Rng::seeded(5);
        let choice = pick(&k, &claims, 1, home, &hunter, &past, &mut rng, &[]).unwrap();
        assert_eq!(choice.index, 1);
        assert_eq!(choice.reason(false), ", with nowhere else to go");
        claims.keep_away_from(k.grounds[1].center, 1, std::time::Duration::from_secs(600));
        assert_eq!(pick(&k, &claims, 1, home, &hunter, &past, &mut rng, &[]).unwrap().index, 0);
        let faded = Past::of(&grounds, MEMORY, &hunter, 100 + 365 * 86400);
        assert!(faded.rating(k.grounds[0].center).avoid.is_none());
    }

    #[test]
    fn it_favours_a_good_ground_but_still_tries_a_new_one_and_minds_the_crowd() {
        let (k, home) = two_equal_grounds();
        let first = k.grounds[0].center;
        let good = Hunts { experience: 120.0, gold: 40.0, earned_at: 100, ..Hunts::default() };
        let poor = Hunts { earned_at: 100, ..Hunts::default() };
        let grounds = HashMap::from([(first, good), (Position::new(30, 30, 7), poor)]);
        let hunter = Hunter { wants_gold: 0.5, ..novice() };
        let past = Past::of(&grounds, MEMORY, &hunter, 100);
        let visits = |past: &Past, claims: &Claims| {
            let mut rng = Rng::seeded(3);
            (0..256).filter(|_| pick(&k, claims, 1, home, &hunter, past, &mut rng, &[]).unwrap().index == 0).count()
        };
        let mut claims = Claims::default();
        let usual = visits(&Past::default(), &claims);
        let again = visits(&past, &claims);
        assert!(again > usual && (129..240).contains(&again), "{again} after {usual}");
        claims.hunts_at(first, 2, 1, std::time::Duration::from_secs(600));
        assert!(visits(&past, &claims) < usual);
    }

    #[test]
    fn it_takes_nobody_where_they_had_a_bad_time_unless_there_is_nowhere_else() {
        let (k, home) = two_equal_grounds();
        let good = Hunts { experience: 120.0, gold: 40.0, earned_at: 100, ..Hunts::default() };
        let poor = Hunts { earned_at: 100, ..Hunts::default() };
        let grounds = HashMap::from([(k.grounds[0].center, good), (Position::new(30, 30, 7), poor)]);
        let mut past = Past::of(&grounds, MEMORY, &novice(), 100);
        past.avoid(k.grounds[0].center, 90);
        let (claims, mut rng) = (Claims::default(), Rng::seeded(3));
        let mut goes = |past: &Past, not: &[usize]| pick(&k, &claims, 1, home, &novice(), past, &mut rng, not);
        assert!((0..64).all(|_| goes(&past, &[]).unwrap().index == 1), "however well it went for the leader");
        past.avoid(k.grounds[1].center, 95);
        let last = goes(&past, &[]).unwrap();
        assert_eq!((last.index, last.reason(false)), (0, ", with nowhere else to go"), "where it is longest ago");
    }

    #[test]
    fn picks_a_ground_that_suits_and_leaves_one_another_bot_is_on() {
        // Snakes close by and further on; giant rats far to the south, off the road.
        let rows = [
            "####################################################################",
            "#:::::#............................................................#",
            "#::T::d...s.s......................................s.s.............#",
            "#:::::#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#...............r.r..........................................#",
            "####################################################################",
        ];
        let k = crate::knowledge::tests::knowledge_with(&rows, &bestiary());
        let temple = Position::new(103, 102, 7);
        let novice = novice();
        let mut rng = Rng::seeded(1);
        let (near, far) = (Position::new(110, 102, 7), Position::new(151, 102, 7));
        let center = |choice: Choice| k.grounds[choice.index].center;
        let past = Past::default();
        assert!(any(&k, temple, &novice, |_| true));
        assert_eq!(fears(&k, temple, &novice).len(), 1, "the rats");
        // Free to choose, it takes the near snakes mostly: same pay, less of a walk.
        let mut claims = Claims::default();
        let picks: Vec<Position> =
            (0..20).filter_map(|_| pick(&k, &claims, 1, temple, &novice, &past, &mut rng, &[])).map(center).collect();
        assert_eq!(picks.len(), 20);
        assert!(picks.iter().all(|p| p.distance(near) <= 2 || p.distance(far) <= 2), "never the rats: {picks:?}");
        assert!(picks.iter().filter(|p| p.distance(near) <= 2).count() >= 12, "{picks:?}");
        // Another bot is on the near ones: the far ones, mostly.
        let taken = picks.iter().copied().find(|p| p.distance(near) <= 2).unwrap();
        claims.hunts_at(taken, 2, 1, std::time::Duration::from_secs(600));
        let picks: Vec<Position> =
            (0..20).filter_map(|_| pick(&k, &claims, 1, temple, &novice, &past, &mut rng, &[])).map(center).collect();
        assert!(picks.iter().filter(|p| p.distance(far) <= 2).count() >= 14, "{picks:?}");
        // Nor does it help the bot to go right beside the other: that is the same place.
        let mut beside = Claims::default();
        beside.hunts_at(taken.offset(3, 0).unwrap(), 2, 1, std::time::Duration::from_secs(600));
        let picks: Vec<Position> =
            (0..20).filter_map(|_| pick(&k, &beside, 1, temple, &novice, &past, &mut rng, &[])).map(center).collect();
        assert!(picks.iter().filter(|p| p.distance(far) <= 2).count() >= 14, "{picks:?}");
        // Where a real player has asked it to leave it does not go for a while, however pushy.
        let mut players = Claims::default();
        players.keep_away_from(taken, 1, std::time::Duration::from_secs(600));
        assert!(!players.keeps_away_from(taken, 5, 2), "nobody has asked the others");
        let pushy = Hunter { pushy: true, ..novice };
        for _ in 0..10 {
            let there = pick(&k, &players, 1, temple, &pushy, &past, &mut rng, &[]).map(center).unwrap();
            assert!(there.distance(far) <= 2, "{there:?}");
        }
        players.keep_away_from(taken, 1, std::time::Duration::ZERO);
        assert!(!players.keeps_away_from(taken, 5, 1), "not for ever");
        // Where it has found no way to it does not go either; to the one beside it, it may.
        players.found_no_way_to(taken, 1, std::time::Duration::from_secs(300));
        assert!(players.has_no_way_to(taken, 1) && !players.has_no_way_to(taken, 2));
        assert!(!players.keeps_away_from(taken, 5, 1), "nobody has asked it to leave");
        // A ground it has just left empty is not gone back to: the other one, or none.
        let near_one = k.grounds.iter().position(|g| g.center.distance(near) <= 2).unwrap();
        let far_one = k.grounds.iter().position(|g| g.center.distance(far) <= 2).unwrap();
        let free = Claims::default();
        for _ in 0..10 {
            assert_eq!(pick(&k, &free, 1, near, &novice, &past, &mut rng, &[near_one]).unwrap().index, far_one);
        }
        assert_eq!(pick(&k, &free, 1, near, &novice, &past, &mut rng, &[near_one, far_one]), None);
        // Having died by the near ones lately, it keeps away from them.
        let shaken = Hunter { died_at: Some(near), brave: 1.0, ..novice };
        let pick = pick(&k, &Claims::default(), 1, temple, &shaken, &past, &mut rng, &[]).map(center).unwrap();
        assert!(pick.distance(far) <= 2, "{pick:?}");
        // Someone much stronger has nothing to fear from the rats.
        let veteran = Hunter { max_health: 4000, ..novice };
        assert!(fears(&k, temple, &veteran).is_empty());
    }

    #[test]
    fn growing_stronger_changes_which_hunt_pays_for_the_walk() {
        let (mut k, home) = two_equal_grounds();
        // Both places are safe and equally far. Hold the dice still.
        let choose = |k: &Knowledge, hunter: Hunter| {
            pick(k, &Claims::default(), 1, home, &hunter, &Past::default(), &mut Rng::seeded(3), &[]).map(|c| c.index)
        };
        let stock = |g: &mut Ground, count, health, experience| {
            g.monsters[0].1 = count;
            g.by_kind[0].count = count;
            g.by_kind[0].returns_per_minute = f64::from(count);
            g.by_kind[0].average_health = health;
            g.by_kind[0].experience = experience;
        };
        stock(&mut k.grounds[0], 3, 100.0, 50);
        stock(&mut k.grounds[1], 12, 800.0, 100);
        let hunt_cut = armed_cut(k.rules, FightsWith::Melee, 100, 1600);
        let strong = Hunter { level: 100, max_health: 1600, hunt_cut, ..novice() };
        assert_eq!(choose(&k, novice()), Some(0), "the long fights cost too much time");
        assert_eq!(choose(&k, strong), Some(1), "three easy kills a minute are too few");
        stock(&mut k.grounds[0], 30, 100.0, 50);
        assert_eq!(choose(&k, strong), Some(0), "enough easy kills still pay better");
    }

    #[test]
    fn the_profile_sets_the_kill_rate_but_does_not_change_what_looks_safe() {
        let rules = crate::profile::Profile::named("canary-860").unwrap().rules();
        let cases = [(FightsWith::Wand, 60, 445, 127.0, 87.0), (FightsWith::Melee, 20, 365, 80.0, 65.0)];
        for (with, level, max_health, expected, bite) in cases {
            let hunter = Hunter {
                with,
                level,
                max_health,
                hunt_cut: armed_cut(rules, with, level, max_health),
                hits_harder: rules.fights.hits_harder,
                turn_seconds: rules.fights.turn_seconds,
                ..novice()
            };
            assert_eq!(hunter.hunt_damage().round(), expected);
            assert!(!suits(&ground(0, 10, bite, 10), &hunter), "the faster kill would make it look safe");
            assert_eq!(Hunter { bare_handed: true, ..hunter }.hunt_damage(), 5.0);
        }
    }

    #[test]
    fn the_hunter_and_the_ground_each_set_a_limit() {
        let hunter = Hunter { hunt_cut: 50.0, hunt_minutes: Some(3.0), ..novice() };
        let mut g = ground(0, 8, 1.5, 10).prey();
        let rate = |g: Prey, others| kills_per_minute(g, &hunter, others);
        assert_eq!(rate(g, 0), 4.0, "three at the start and three more each minute");
        assert_eq!(rate(g, 1), 2.0, "two share all the prey");
        g.returns_per_minute = 60.0;
        assert_eq!(rate(g, 0), 12.0, "one turn and three seconds to the next");
        assert_eq!(rate(g, 1), 12.0, "enough for both");
        g.average_health = 600.0;
        assert_eq!(rate(g, 0), 4.0);
        let pair = Hunter { party: 2, hunt_cut: 200.0, ..hunter };
        assert_eq!(kills_per_minute(g, &pair, 0), 5.0, "three seconds fighting, three walking, split two ways");
        assert!(kills_per_minute(g, &Hunter { bare_handed: true, ..hunter }, 0) < 1.0);
    }

    #[test]
    fn it_tires_of_the_monster_even_in_another_cave_then_wants_it_again() {
        let (mut k, home) = two_equal_grounds();
        k.grounds[0].by_kind[0].experience = 14;
        k.grounds[1].monsters[0].0 = "Worm".into();
        let choose = |past: &Past, skip: &[usize]| {
            pick(&k, &Claims::default(), 1, home, &novice(), past, &mut Rng::seeded(3), skip).unwrap()
        };
        let mut past = Past::default();
        for n in 0..4 {
            let choice = choose(&past, &[]);
            assert_eq!(choice.index, if n < 3 { 0 } else { 1 });
            assert_eq!(choice.reason(false), if n < 3 { "" } else { ", tired of snake" });
            past.recent.hunted(HashSet::from(["snake".into()]), MEMORY);
        }
        assert_eq!(past.recent.pull(&k.grounds[0]), 0.5);
        let mut mixed = k.grounds[0].clone();
        mixed.monsters.push(("Worm".into(), 1));
        assert_eq!(past.recent.pull(&mixed), 0.75);
        assert_eq!(choose(&past, &[1]).index, 0, "even a familiar hunt beats staying home");
        for _ in 0..4 {
            past.recent.hunted(HashSet::from(["worm".into()]), MEMORY);
        }
        assert_eq!(past.recent.pull(&k.grounds[0]), 1.0);
        assert_eq!(choose(&past, &[]).index, 0);
    }

    #[test]
    fn it_names_the_kind_that_cost_the_mixed_ground_most_of_its_pull() {
        let (mut k, home) = two_equal_grounds();
        k.grounds[0].monsters = vec![("Rat".into(), 5), ("Snake".into(), 4), ("Bat".into(), 1)];
        let prey = Prey { experience: 11, ..k.grounds[0].prey() };
        k.grounds[0].by_kind = vec![prey; 3];
        k.grounds[1].monsters[0] = ("Worm".into(), 10);
        k.grounds[1].by_kind[0].count = 10;
        let mut past = Past::default();
        // Rats are most numerous and bats most familiar, but snakes cost 4 × 2 against 5 × 1 and 1 × 4.
        for kinds in [&["rat", "snake", "bat"][..], &["snake", "bat"], &["bat"], &["bat"]] {
            past.recent.hunted(kinds.iter().map(|s| s.to_string()).collect(), MEMORY);
        }
        let choice = pick(&k, &Claims::default(), 1, home, &novice(), &past, &mut Rng::seeded(3), &[]).unwrap();
        assert_eq!(choice.index, 1);
        assert_eq!(choice.reason(false), ", tired of snake");
    }

    #[test]
    fn it_blames_boredom_only_when_the_same_rolls_and_bonus_would_have_sent_it_elsewhere() {
        let (mut k, home) = two_equal_grounds();
        k.grounds[0].by_kind[0].experience = 12;
        k.grounds[1].monsters[0].0 = "Worm".into();
        let mut past = Past::default();
        for _ in 0..2 {
            past.recent.hunted(HashSet::from(["snake".into()]), MEMORY);
        }
        let choose = |past: &Past, seed| {
            let choice = pick(&k, &Claims::default(), 1, home, &novice(), past, &mut Rng::seeded(seed), &[]).unwrap();
            assert_eq!(choice.index, 1);
            choice
        };
        assert_eq!(choose(&past, 2).reason(false), "", "the dice alone favour worms");
        past.ratings.entry(k.grounds[1].center).or_default().bonus = MEMORY.weight;
        assert_eq!(choose(&past, 0).reason(false), ", went well there last time", "the bonus is enough");
        let choice = choose(&past, 3);
        assert_eq!(choice.reason(false), ", tired of snake");
        assert_eq!(choice.reason(true), ", with nowhere else to go");
    }

    #[test]
    fn an_attack_drops_a_half_chosen_walk() {
        use crate::brain::tests::{brain_with, has, RAT};
        use crate::world::{tests::CLUB, Event};
        use ot_game::{Item, Slot};

        let mut world = crate::world::tests::world();
        has(&mut world, 200, 100);
        world.inventory[Slot::LeftHand] = Some(Item::new(CLUB));
        let row = ".".repeat(121);
        let mut map = crate::knowledge::tests::knowledge(&[row.as_str(); 121]);
        let mut far = ground(220, 4, 0.1, 10);
        far.center.y = 220;
        far.region = map.region(far.center);
        map.grounds.push(far);
        let shared = crate::brain::Shared { knowledge: std::rc::Rc::new(map), ..Default::default() };
        let mut brain = brain_with("[plan.main]\nsteps = [{ walk_to = \"hunting_ground\" }]\n", shared);
        brain.tick(&world, 1.0, &mut Vec::new());
        assert!(brain.scouting.pending && !brain.scouting.surveys.is_empty());
        assert_eq!(brain.scouting.left, 0);
        assert!(brain.trip.is_none() && brain.mover.errand().is_none());
        assert_eq!(brain.shared.claims.borrow().hunts_where(brain.shared.owner), None);

        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 1.05);
        assert!(!brain.scouting.pending && brain.scouting.surveys.is_empty());
        assert!(brain.trip.is_none());
    }

    #[test]
    fn pausing_keeps_the_choice_the_reason_and_the_next_roll() {
        let (mut k, home) = two_equal_grounds();
        k.grounds[1].monsters[0].0 = "Worm".into();
        let mut past = Past::default();
        past.recent.hunted(HashSet::from(["snake".into()]), MEMORY);
        let claims = Claims::default();
        for hunter in [novice(), Hunter { party: 2, ..novice() }] {
            for seed in 0..16 {
                let mut rng = Rng::seeded(seed);
                let mut once = rng.clone();
                let expected = pick(&k, &claims, 1, home, &hunter, &past, &mut once, &[]);
                let mut scouting = Scouting::default();
                for turn in 1..100 {
                    scouting.begin(home, hunter, &[]);
                    scouting.left = 3;
                    match scouting.pick(&k, &claims, 1, home, &hunter, &past, &mut rng, &[]) {
                        Err(Pending) => assert_eq!(scouting.left, 0),
                        Ok(choice) => {
                            assert!(turn > 1);
                            assert_eq!(choice, expected);
                            assert_eq!(rng.next_u64(), once.next_u64());
                            break;
                        }
                    }
                    assert!(turn < 99, "did not resume");
                }
            }
        }
    }

    #[test]
    fn checking_from_home_then_retrying_the_choice_shares_one_allowance() {
        let (k, home) = two_equal_grounds();
        let (hunter, past, claims) = (novice(), Past::default(), Claims::default());
        let mut scouting = Scouting::new();
        let mut rng = Rng::seeded(11);
        scouting.begin(home, hunter, &[]);
        let mut once = rng.clone();
        let expected = pick(&k, &claims, 1, home, &hunter, &past, &mut once, &[1]);
        // The first pass finds the first ground. A retry can use that answer
        // even with no tiles left. Starting elsewhere must wait.
        assert_eq!(scouting.any(&k, home, &hunter, |_| true), Ok(true));
        scouting.left = 0;
        assert_eq!(scouting.pick(&k, &claims, 1, home, &hunter, &past, &mut rng, &[1]), Ok(expected));
        assert_eq!(rng.next_u64(), once.next_u64());
        assert_eq!(scouting.any(&k, k.grounds[1].center, &hunter, |_| true), Err(Pending));
    }

    #[test]
    fn two_hunters_resume_independently_and_heed_a_new_request_to_leave() {
        let (k, home) = two_equal_grounds();
        let mut claims = Claims::default();
        let (mut first, mut second) = (Scouting::default(), Scouting::default());
        let (mut a, mut b) = (Rng::seeded(3), Rng::seeded(3));
        let (hunter, past) = (novice(), Past::default());
        let start = |search: &mut Scouting, owner, rng: &mut Rng| {
            search.begin(home, hunter, &[3]);
            search.left = 1;
            assert_eq!(search.pick(&k, &claims, owner, home, &hunter, &past, rng, &[1]), Err(Pending));
        };
        start(&mut first, 1, &mut a);
        start(&mut second, 2, &mut b);
        claims.keep_away_from(k.grounds[0].center, 1, std::time::Duration::from_secs(60));
        first.begin(home, hunter, &[3]);
        second.begin(home, hunter, &[3]);
        assert_eq!(first.pick(&k, &claims, 1, home, &hunter, &past, &mut a, &[1]), Ok(None));
        let chosen = second.pick(&k, &claims, 2, home, &hunter, &past, &mut b, &[1]).unwrap().unwrap();
        assert_eq!(chosen.index, 0);
        first.begin(home, hunter, &[]);
        assert!(first.surveys.is_empty(), "a companion left");
        second.begin(k.grounds[0].center, hunter, &[3]);
        assert!(second.surveys.is_empty(), "the hunter moved");
    }

    #[test]
    fn telling_why_changes_neither_the_choice_nor_the_next_roll() {
        let (mut k, home) = two_equal_grounds();
        k.grounds[1].monsters[0].0 = "Worm".into();
        let mut past = Past::default();
        past.recent.hunted(HashSet::from(["snake".into()]), MEMORY);
        past.ratings.entry(k.grounds[0].center).or_default().bonus = MEMORY.weight;
        let mut rng = Rng::seeded(7);
        let mut before = rng.clone();
        // Same worth and both ways open. The old picker rolled for snakes first.
        for _ in 0..64 {
            let snakes = before.range(0.6, 1.4) * (1.0 + MEMORY.weight) * past.recent.pull(&k.grounds[0]);
            let worms = before.range(0.6, 1.4);
            let choice = pick(&k, &Claims::default(), 1, home, &novice(), &past, &mut rng, &[]).unwrap();
            assert_eq!(choice.index, usize::from(worms > snakes));
        }
        assert_eq!(rng.next_u64(), before.next_u64());
    }

    #[test]
    fn the_same_purse_buys_less_of_what_a_grown_hunter_wants() {
        let gold = |level| wants_gold(3000, 0.5, level);
        assert!(gold(20) < gold(80) && gold(80) < gold(150));
        assert_eq!(gold(20), wants_gold(6000, 0.5, 80));
        assert_eq!(wants_gold(0, 0.5, 20), wants_gold(0, 0.5, 150));
    }

    #[test]
    fn the_poor_hunt_for_gold_and_the_rich_for_experience() {
        let trolls = Prey { pay: 12.0, experience: 20, ..Prey::default() };
        let snakes = Prey { experience: 40, ..Prey::default() };
        let better = |owns| {
            let hunter = Hunter { wants_gold: wants_gold(owns, 0.5, 8), ..novice() };
            gain(trolls, &hunter) > gain(snakes, &hunter)
        };
        assert!(better(0) && better(300));
        assert!(!better(5000));
    }

    /// One easy snake east of town. A long line of giant rats runs parallel
    /// to the road, twenty tiles south of it.
    pub(crate) fn road_to_a_snake() -> Knowledge {
        road_past("........r.......r.......r.......r.......r.......")
    }

    fn road_past(rats: &str) -> Knowledge {
        let mut rows = vec!["................................................"; 23];
        rows[1] = ".:::::..........................................";
        rows[2] = ".:T:::..N..................................s....";
        rows[3] = ".:::::..........................................";
        rows[22] = rats;
        crate::knowledge::tests::knowledge_with(&rows, &bestiary())
    }

    #[test]
    fn a_long_ground_does_not_shut_in_who_lives_next_to_it() {
        let k = road_to_a_snake();
        let home = k.home(Position::new(102, 102, 7)).unwrap();
        let snake = k.grounds.iter().position(|g| g.center.y == home.y).unwrap();
        let hunter = Hunter {
            level: 16,
            max_health: 225,
            with: FightsWith::Wand,
            brave: 0.3,
            courage: Some(Courage { timid: 0.7, usual: 1.0, brave: 1.3, crazy: None }),
            wants_gold: wants_gold(22, 0.3, 16),
            ..novice()
        };
        assert!(suits(&k.grounds[snake], &hunter));
        assert!(k.route(home, k.grounds[snake].center, 0, 0).is_some());
        assert!(any(&k, home, &hunter, |_| true));
        let danger = fears(&k, home, &hunter);
        for x in [108, 140] {
            let edge = Position::new(x, 122 - WILD_MARGIN as u16, 7);
            assert!(feared(&danger, edge), "keep clear of the rats at both ends");
        }
        let chosen = pick(&k, &Claims::default(), 1, home, &hunter, &Past::default(), &mut Rng::seeded(1), &[]);
        assert_eq!(chosen.map(|c| c.index), Some(snake));
        // From a town further away it keeps clear of all of it.
        let k = road_past("........................r.......r.......r......r");
        assert!(!any(&k, home, &hunter, |_| true));
        assert!(feared(&fears(&k, home, &hunter), Position::new(135, home.y, 7)));
    }

    #[test]
    fn does_not_go_where_the_only_way_leads_past_something_too_strong() {
        let rows = [
            "###########################################################",
            "#:::::#...................................................#",
            "#::T::d..............r.r........................s.s.......#",
            "#:::::#...................................................#",
            "###########################################################",
        ];
        let k = crate::knowledge::tests::knowledge_with(&rows, &bestiary());
        let temple = Position::new(103, 102, 7);
        let novice = novice();
        assert!(!any(&k, temple, &novice, |_| true));
        assert_eq!(pick(&k, &Claims::default(), 1, temple, &novice, &Past::default(), &mut Rng::seeded(1), &[]), None);
        let veteran = Hunter { max_health: 4000, ..novice };
        assert!(any(&k, temple, &veteran, |_| true));
    }

    /// The bot at 100,100 on open ground, with whoever is named: (id, name, x, y, health).
    pub(crate) fn scene(who: &[(u32, &str, u16, u16, u8)]) -> (World, Knowledge) {
        use crate::knowledge::Beast;
        use crate::world::tests::{creature, world};
        use ot_game::Report;
        let mut world = world();
        for (id, name, x, y, percent) in who {
            let pos = Position::new(*x, *y, 7);
            let add = Report::TileAdd { pos, stack_pos: 1, thing: creature(*id, name, true, 0) };
            world.apply(add, 0.0, &mut Vec::new());
            world.apply(Report::CreatureHealth { id: *id, percent: *percent }, 0.0, &mut Vec::new());
        }
        let mut knowledge = Knowledge::default();
        let beast = |worst_hit| Beast {
            health: 20,
            worst_hit,
            hardest: worst_hit,
            damage_per_second: 2.0,
            experience: 5,
            drops: true,
        };
        knowledge.add_beast("Rat", beast(8));
        knowledge.add_beast("Bear", beast(110));
        (world, knowledge)
    }

    const RAT: u32 = 0x4000_0001;
    const BEAR: u32 = 0x4000_0002;
    pub(crate) const ANA: u32 = 0x1000_0010;
    pub(crate) const BRUNO: u32 = 0x1000_0011;

    #[test]
    fn those_who_help_see_a_badly_hurt_player_with_a_monster_at_them() {
        let here = Position::new(100, 100, 7);
        let novice = novice();
        let trouble = |who: &[(u32, &str, u16, u16, u8)]| {
            let (world, knowledge) = scene(who);
            in_trouble(&world, &knowledge, here, &novice, (&[], &[]), &[], 0.5).into_iter().next()
        };
        let hurt_ana = (ANA, "Ana", 103, 100, 30);
        assert_eq!(trouble(&[hurt_ana, (RAT, "Rat", 104, 100, 100)]), Some((RAT, "Ana".to_string())));
        assert_eq!(trouble(&[(ANA, "Ana", 103, 100, 90), (RAT, "Rat", 104, 100, 100)]), None, "she is doing fine");
        assert_eq!(trouble(&[hurt_ana, (RAT, "Rat", 98, 100, 100)]), None, "that rat is not at her");
        assert_eq!(trouble(&[hurt_ana, (BEAR, "Bear", 104, 100, 100)]), None, "nobody dies for a stranger");
        assert_eq!(trouble(&[hurt_ana]), None);
        // On land the hunter fears, it does not go in either.
        let (world, knowledge) = scene(&[hurt_ana, (RAT, "Rat", 104, 100, 100)]);
        let fears = [(Position::new(104, 100, 7), 2)];
        assert_eq!(in_trouble(&world, &knowledge, here, &novice, (&[], &[]), &fears, 0.5), []);
        // Nor for a monster it could not get to a moment ago.
        assert_eq!(in_trouble(&world, &knowledge, here, &novice, (&[RAT], &[]), &[], 0.5), []);
        // The sociable have an eye on others; who keeps to itself sees it late.
        let (world, knowledge) = scene(&[(ANA, "Ana", 103, 100, 50), (RAT, "Rat", 104, 100, 100)]);
        let seen_by = |social| !in_trouble(&world, &knowledge, here, &novice, (&[], &[]), &[], social).is_empty();
        assert_eq!([0.0, 0.5, 1.0].map(seen_by), [false, false, true]);
    }

    #[test]
    fn nobody_begins_a_fight_when_it_should_not_and_a_killer_wants_an_easy_one() {
        let (ana, bruno) = (Some(ANA), Some(BRUNO));
        assert_eq!(goes_for(true, false, &[], ana, None), ana, "it has had enough of her");
        assert_eq!(goes_for(false, false, &[], ana, None), None, "shortly before the restart, say");
        assert_eq!(goes_for(true, true, &[], ana, None), None, "a killer would lose this one");
        assert_eq!(goes_for(true, true, &[ANA], ana, None), ana);
        assert_eq!(goes_for(true, true, &[BRUNO], None, bruno), bruno);
        assert_eq!(goes_for(false, true, &[BRUNO], None, bruno), None);
        assert_eq!(goes_for(true, true, &[BRUNO], ana, bruno), bruno, "the one it can beat");
        assert_eq!(goes_for(true, false, &[], None, None), None);
    }

    #[test]
    fn a_clear_shot_before_a_nearer_monster_behind_a_wall() {
        use crate::world::tests::{ROD, WALL};
        use ot_game::{Item, Report, Slot, Thing};
        let (mut world, _) = scene(&[(RAT, "Rat", 102, 100, 100), (RAT + 1, "Rat", 100, 103, 100)]);
        let ground = Ground { monsters: vec![("Rat".into(), 2)], ..ground(100, 8, 1.5, 5) };
        let here = world.pos.unwrap();
        world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        let pos = Position::new(101, 100, 7);
        world.apply(Report::TileAdd { pos, stack_pos: 1, thing: Thing::Item(Item::new(WALL)) }, 0.0, &mut Vec::new());
        assert_eq!(prey(&world, &ground, here, (&[], &[]), &[], false, &[]), Some(RAT + 1));
        assert_eq!(prey(&world, &ground, here, (&[], &[RAT + 1]), &[], false, &[]), Some(RAT));
        assert_eq!(prey(&world, &ground, here, (&[], &[]), &[], false, &[RAT + 1]), Some(RAT), "it can walk round");
    }

    #[test]
    fn only_the_pushy_go_for_a_monster_somebody_is_at() {
        let here = Position::new(100, 100, 7);
        let ground = Ground { monsters: vec![("Rat".into(), 3)], ..ground(100, 8, 1.5, 5) };
        let (world, _) = scene(&[(ANA, "Ana", 103, 100, 100), (RAT, "Rat", 104, 100, 100)]);
        assert_eq!(prey(&world, &ground, here, (&[], &[]), &[], false, &[]), None);
        assert_eq!(prey(&world, &ground, here, (&[], &[]), &[], true, &[]), Some(RAT));
        // What a real player is at is theirs, even for one that does not care.
        assert_eq!(prey(&world, &ground, here, (&[], &[]), &[], true, &[RAT]), None);
    }

    #[test]
    fn what_a_real_player_fights_is_theirs_unless_the_bots_were_at_it_before() {
        const NOBODYS: [u32; 0] = [];
        let with_rat = |x: u16, health: u8| scene(&[(ANA, "Ana", 103, 100, 100), (RAT, "Rat", x, 100, health)]).0;
        let ana = [Position::new(103, 100, 7)];
        let fresh = |x, health, real: &[Position]| OwnFights::default().theirs(&with_rat(x, health), real, None);
        assert_eq!(fresh(104, 100, &ana), [RAT], "right beside her");
        assert_eq!(fresh(106, 60, &ana), [RAT], "she may be shooting at it");
        assert_eq!(fresh(105, 100, &ana), NOBODYS, "any other is anybody's, however near");
        assert_eq!(fresh(104, 60, &[]), NOBODYS, "between bots it is nobody's");
        assert_eq!(fresh(104, 60, &[Position::new(103, 100, 8)]), NOBODYS, "she is on another floor");
        // It was hurt when she came, or the bot had gone for it.
        let mut own = OwnFights::default();
        own.theirs(&with_rat(106, 60), &[], None);
        assert_eq!(own.theirs(&with_rat(104, 50), &ana, None), NOBODYS);
        let mut own = OwnFights::default();
        own.begin(RAT);
        assert_eq!(own.theirs(&with_rat(104, 50), &ana, Some(RAT)), NOBODYS);
        // One of hers bites the bot: it strikes back, and it is still hers.
        let mut own = OwnFights::default();
        assert_eq!(own.theirs(&with_rat(104, 50), &ana, Some(RAT)), [RAT]);
        assert_eq!(own.theirs(&with_rat(105, 30), &ana, Some(RAT)), [RAT]);
    }
}
