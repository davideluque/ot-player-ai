//! A month of the bots' lives on a server's own map, to see how many of them move to
//! another city, how often and why. No server is needed, and nothing is written.
//!
//! ```text
//! month PROFILE DATA_DIR MAP_FILE BEHAVIOR_DIR [BOTS] [MONTHS]
//! ```
//!
//! `MAP_FILE` may be "" where the folder holds one map only.
//!
//! What they decide is decided by the bots' own code: where to hunt, where to sail, how
//! they feel about a city and whether they stay for good. How a hunt goes is drawn from
//! what fifteen bots did in ten hours on a real server (see `Hunt::drawn`). The rest is
//! made up: that a quarter of their flights happen on a hunt, how much luck there is on
//! each ground (the same for all of them), what a hunt pays, how often two go together,
//! and that they neither gain levels, nor shop, nor help or rob each other.

use anyhow::{anyhow, bail, Result};
use ot_bot::brain::data::Behavior;
use ot_bot::brain::hunting::{self, Courage, Hunter};
use ot_bot::brain::relations::RelationDefs;
use ot_bot::brain::settling::{hunt_was, Of};
use ot_bot::brain::temperament::People;
use ot_bot::brain::travel::{self, Eye, TravelDefs};
use ot_bot::config::Personality;
use ot_bot::knowledge::{Claims, Knowledge};
use ot_bot::memory::Voyage;
use ot_bot::profile::Profile;
use ot_bot::rng::Rng;
use ot_data::Source;
use ot_game::rules::{FightsWith, Rules};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const DAYS: u64 = 30;
const START: u64 = 1_800_000_000;
/// Of fifteen bots eleven were in the game at a time.
const HOURS_AWAKE: f64 = 17.5;
/// Made up: how often one goes hunting with another who is free, what a whole hunt
/// leaves in the purse, and what they begin with.
const TOGETHER: f64 = 0.2;
const GOLD_A_HUNT: f64 = 150.0;
const FIRST_GOLD: u32 = 1000;
/// How long a city wants to be known, as `settle_days` in the behavior files has it.
const SETTLE_DAYS: f64 = 4.0;

thread_local! {
    static NOW: Cell<u64> = const { Cell::new(START) };
}

fn clock() -> u64 {
    NOW.get()
}

/// What is the same for all of them.
struct Land<'a> {
    knowledge: &'a Knowledge,
    rules: &'static Rules,
    travel: TravelDefs,
    relations: &'a RelationDefs,
    courage: Option<Courage>,
}

#[derive(Clone, Copy)]
enum End {
    /// So much of its time was hunted.
    Over(f64),
    CalledAway,
    Died,
}

#[derive(Clone, Copy)]
struct Hunt {
    ground: usize,
    minutes: f64,
    end: End,
}

impl Hunt {
    /// 148 hunts that ended in order: 60 were hunted to the end, 66 ended early for want of
    /// mana, arrows, potions or monsters, 22 bots were called away; and there were seven
    /// deaths. The flights were 4.9 an hour for each bot, 3.6 to a hunt.
    fn drawn(ground: usize, luck: f64, rng: &mut Rng) -> Self {
        let planned = rng.range(25.0, 60.0);
        let (whole, called, died, early) = (60.0 * luck, 22.0, 7.0, 66.0 + 148.0 * 3.6 / 4.0);
        let roll = rng.unit() * (whole + called + died + early);
        if roll < whole {
            return Self { ground, minutes: planned, end: End::Over(1.0) };
        }
        // Of those that ended early, so many lasted under 10, 20 and 30 minutes.
        let length = rng.unit() * (55.0 + 19.0 + 14.0);
        let from = if length < 55.0 {
            0.0
        } else if length < 74.0 {
            10.0
        } else {
            20.0
        };
        let minutes = (from + rng.range(1.0, 10.0)).min(planned);
        let end = if roll < whole + called {
            End::CalledAway
        } else if roll < whole + called + died {
            End::Died
        } else {
            End::Over(minutes / planned)
        };
        Self { ground, minutes, end }
    }
}

struct Move {
    at: u64,
    from: usize,
    to: usize,
    why: String,
}

struct Bot {
    owner: u32,
    name: String,
    personality: Personality,
    hunter: Hunter,
    people: People,
    rng: Rng,
    /// How far its day is ahead of the others'.
    ahead: u64,
    city: usize,
    first_home: usize,
    money: u32,
    hunt: Option<Hunt>,
    free_at: u64,
    thinks_at: u64,
    could_hunt: BTreeMap<usize, bool>,
    hunts: usize,
    moves: Vec<Move>,
}

impl Bot {
    fn new(number: usize, seed: u64, land: &Land) -> Self {
        let mut rng = Rng::seeded(seed.wrapping_mul(1_000_003).wrapping_add(number as u64));
        let owner = rng.next_u32();
        let mut some = || rng.unit();
        let personality = Personality { brave: some(), greedy: some(), social: some(), lazy: some(), patient: some() };
        let vocations = land.rules.characters.vocations;
        let with = rng.pick(vocations).map_or(FightsWith::Melee, |(_, with)| *with);
        let level = rng.int(8, 40) as u32;
        let fighter = land.rules.fighters.iter().find(|fighter| fighter.with == with);
        let hunter = Hunter {
            max_health: fighter.map_or(185, |fighter| fighter.health_at(level) as u32),
            level,
            with,
            party: 1,
            courage: land.courage,
            daring: false,
            brave: personality.brave,
            died_at: None,
            pushy: false,
            bare_handed: false,
            spent: false,
            turn_seconds: land.rules.fights.turn_seconds,
            hits_harder: land.rules.fights.hits_harder,
            helped_by: 0.0,
            wants_gold: 0.0,
        };
        let home = travel::home_of(land.knowledge, None, None, owner).unwrap_or(0);
        let mut people = People::default();
        people.set_clock(clock);
        people.draw_the_lines(land.relations);
        people.in_city = Some(land.knowledge.cities()[home].name.clone());
        Self {
            owner,
            name: format!("bot {number}"),
            personality,
            hunter,
            people,
            ahead: rng.int(0, 23) as u64 * HOUR,
            rng,
            city: home,
            first_home: home,
            money: FIRST_GOLD,
            hunt: None,
            free_at: START,
            thinks_at: START,
            could_hunt: BTreeMap::new(),
            hunts: 0,
            moves: Vec::new(),
        }
    }

    fn is_awake(&self) -> bool {
        ((clock() + self.ahead) % DAY) as f64 / (HOUR as f64) < HOURS_AWAKE
    }

    fn is_free(&self) -> bool {
        self.is_awake() && self.hunt.is_none() && clock() >= self.free_at
    }

    fn home(&self, land: &Land) -> usize {
        let moved = self.people.cities().home().map(|(city, _)| city);
        travel::home_of(land.knowledge, moved, None, self.owner).unwrap_or(self.first_home)
    }

    fn is_in(&mut self, city: usize, land: &Land) {
        self.city = city;
        self.people.in_city = Some(land.knowledge.cities()[city].name.clone());
    }

    fn goes_out(&mut self, hunt: Hunt) {
        self.free_at = clock() + (hunt.minutes * MINUTE as f64) as u64;
        self.hunt = Some(hunt);
    }

    /// The hunt is over: what it makes of it, and a while in town.
    fn comes_back(&mut self, hunt: Hunt, land: &Land) {
        self.hunts += 1;
        match hunt.end {
            End::Over(share) => {
                let city = land.knowledge.city_index(land.knowledge.grounds[hunt.ground].center);
                let name = &land.knowledge.cities()[city.unwrap_or(self.city)].name;
                self.people.lived_through_in(name, Of::Hunts, hunt_was(share), 1.0);
                self.money += (GOLD_A_HUNT * share) as u32;
            }
            End::CalledAway => {}
            End::Died => {
                self.people.died(seconds());
                self.is_in(self.first_home, land);
            }
        }
        self.free_at = clock() + self.rng.int(2, 13) as u64 * MINUTE;
    }

    /// Now and then, with nothing under way: does it stay here, or go elsewhere?
    fn thinks(&mut self, land: &Land, friends: &[(String, f64, usize)]) {
        let (least, most) = land.travel.think_minutes;
        self.thinks_at = clock() + (self.rng.range(least, most) * MINUTE as f64) as u64;
        let (cities, hunter, home) = (land.knowledge.cities(), self.hunter, self.home(land));
        let anywhere = || hunting::any(land.knowledge, cities[self.city].temple, &hunter);
        let can_hunt = *self.could_hunt.entry(self.city).or_insert_with(anywhere);
        let eye = Eye {
            knowledge: land.knowledge,
            defs: &land.travel,
            owner: self.owner,
            city: self.city,
            home,
            first_home: self.first_home,
            money: self.money,
            hunter: &hunter,
            personality: &self.personality,
            voyages: self.people.voyages(),
            friends,
            cities: self.people.cities(),
            can_hunt,
            wares: &|_| None,
            today: clock(),
        };
        if let Some(why) = eye.settles(&mut self.rng) {
            self.people.moves_to(&cities[self.city].name, &why, seconds());
            self.moves.push(Move { at: clock(), from: home, to: self.city, why });
            return;
        }
        let Some(journey) = travel::think(&eye, &mut self.rng) else { return };
        let Some((_, fare)) = land.knowledge.boat(self.city, journey.to) else { return };
        self.money = self.money.saturating_sub(fare);
        let (from, to) = (cities[self.city].name.clone(), cities[journey.to].name.clone());
        self.people.sailed(Voyage { from, to, why: journey.why.name().into(), at: clock() });
        self.is_in(journey.to, land);
        self.free_at = clock() + 15 * MINUTE;
    }
}

/// Since the month began.
fn seconds() -> f64 {
    (clock() - START) as f64
}

/// The month, with so many bots. `luck` is that of each ground, 1 being the usual.
fn month(land: &Land, count: usize, seed: u64, luck: &[f64]) -> Vec<Bot> {
    NOW.set(START);
    let mut bots: Vec<Bot> = (0..count).map(|number| Bot::new(number, seed, land)).collect();
    let mut claims = Claims::default();
    while clock() < START + DAYS * DAY {
        for i in 0..bots.len() {
            if clock() >= bots[i].free_at {
                if let Some(hunt) = bots[i].hunt.take() {
                    claims.release(bots[i].owner);
                    bots[i].comes_back(hunt, land);
                }
            }
            if bots[i].is_free() && clock() >= bots[i].thinks_at {
                let others = bots.iter().enumerate().filter(|(j, other)| *j != i && other.is_awake());
                let liked = |other: &Bot| {
                    let score = bots[i].people.standing(&other.name).score;
                    (score >= land.travel.friend_score).then(|| (other.name.clone(), score, other.city))
                };
                let friends: Vec<(String, f64, usize)> = others.filter_map(|(_, other)| liked(other)).collect();
                bots[i].thinks(land, &friends);
            }
            if bots[i].is_free() {
                goes_hunting(&mut bots, i, land, &mut claims, luck);
            }
        }
        NOW.set(clock() + MINUTE);
    }
    bots
}

fn goes_hunting(bots: &mut [Bot], i: usize, land: &Land, claims: &mut Claims, luck: &[f64]) {
    let mate = if bots[i].rng.chance(TOGETHER) {
        (0..bots.len()).find(|j| *j != i && bots[*j].is_free() && bots[*j].city == bots[i].city)
    } else {
        None
    };
    let bot = &mut bots[i];
    let from = land.knowledge.cities()[bot.city].temple;
    let wants_gold = hunting::wants_gold(bot.money, bot.personality.greedy);
    let hunter = Hunter { party: if mate.is_some() { 2 } else { 1 }, wants_gold, ..bot.hunter };
    let Some(ground) = hunting::pick(land.knowledge, claims, bot.owner, from, &hunter, &mut bot.rng, &[]) else {
        bot.free_at = clock() + 10 * MINUTE;
        return;
    };
    claims.claim(land.knowledge.grounds[ground].center, bot.owner, Duration::from_secs(DAY));
    let hunt = Hunt::drawn(ground, luck[ground], &mut bot.rng);
    bot.goes_out(hunt);
    if let Some(j) = mate {
        let (name, other) = (bots[i].name.clone(), bots[j].name.clone());
        bots[i].people.hunts_with(&other, seconds());
        bots[j].people.hunts_with(&name, seconds());
        bots[j].goes_out(hunt);
    }
}

/// The luck there is on each ground: up to twice as often a whole hunt or half as often as
/// usual, and three times as often around `better`.
fn luck(knowledge: &Knowledge, seed: u64, better: Option<usize>) -> Vec<f64> {
    let mut rng = Rng::seeded(seed);
    let more = |at| if better.is_some() && knowledge.city_index(at) == better { 3.0 } else { 1.0 };
    knowledge.grounds.iter().map(|ground| 2f64.powf(rng.range(-1.0, 1.0)) * more(ground.center)).collect()
}

/// Whether it went back to live where it had moved away from.
fn went_back(bot: &Bot) -> bool {
    bot.moves.iter().enumerate().any(|(n, last)| bot.moves[..=n].iter().any(|before| before.from == last.to))
}

fn report(bots: &[Bot], land: &Land, better: usize, took: Duration, tells_all: bool) {
    let cities = land.knowledge.cities();
    let mut live: BTreeMap<&str, usize> = cities.iter().map(|city| (city.name.as_str(), 0)).collect();
    for bot in bots {
        *live.entry(&cities[bot.home(land)].name).or_default() += 1;
    }
    let sum = |of: fn(&Bot) -> usize| bots.iter().map(of).sum::<usize>();
    println!(
        "  moved: {} of {}, {} times in all, one at most {}, back again {}; {} voyages, {} hunts; {:.1} s",
        bots.iter().filter(|bot| !bot.moves.is_empty()).count(),
        bots.len(),
        sum(|bot| bot.moves.len()),
        bots.iter().map(|bot| bot.moves.len()).max().unwrap_or(0),
        bots.iter().filter(|bot| went_back(bot)).count(),
        sum(|bot| bot.people.voyages().len()),
        sum(|bot| bot.hunts),
        took.as_secs_f64(),
    );
    println!("  live in: {live:?} ({} at first)", {
        let there = bots.iter().filter(|bot| bot.first_home == better).count();
        format!("{}: {there}", cities[better].name)
    });
    for bot in bots.iter().filter(|_| tells_all) {
        for Move { at, from, to, why } in &bot.moves {
            let day = (at - START) / DAY + 1;
            println!("    day {day}, {}: from {} to {}: {why}", bot.name, cities[*from].name, cities[*to].name);
        }
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [profile, data, map_file, behavior, rest @ ..] = args.as_slice() else {
        bail!("usage: month PROFILE DATA_DIR MAP_FILE BEHAVIOR_DIR [BOTS] [MONTHS]");
    };
    let count: usize = rest.first().map_or(Ok(100), |n| n.parse())?;
    let months: u64 = rest.get(1).map_or(Ok(3), |n| n.parse())?;
    let profile = Profile::named(profile)?;
    let mut data = profile.reader().read(&Source { dir: Path::new(data), map_file: Path::new(map_file) })?;
    let behavior = Behavior::load(Path::new(behavior), &data.blocked_words, profile.rules())?;
    let mut knowledge = Knowledge::from_data(&mut data, profile.rules());
    let home = behavior.home.as_ref().ok_or_else(|| anyhow!("the behavior files name no cities"))?;
    knowledge
        .live_in(&home.towns, home.reach, home.hunt_floors, home.hunt_reach)
        .map_err(|error| anyhow!("home: {error}"))?;
    knowledge.price_grounds(&data.monsters, &data.items, behavior.pack.loot.as_ref().and_then(|loot| loot.worth));
    let travel = behavior.travel.ok_or_else(|| anyhow!("the behavior files know of no boats"))?;
    let moving = Some(travel.settle_days.unwrap_or(SETTLE_DAYS));
    for seed in 0..months {
        let better = seed as usize % knowledge.cities().len();
        let ways = [
            ("the cities as they are", moving, None),
            ("one city with better hunting", moving, Some(better)),
            ("without `settle_days`", None, None),
        ];
        for (what, settle_days, favoured) in ways {
            let travel = TravelDefs { settle_days, ..travel };
            let (relations, courage) = (&behavior.relations, behavior.courage);
            let land = Land { knowledge: &knowledge, rules: profile.rules(), travel, relations, courage };
            let began = Instant::now();
            let bots = month(&land, count, seed, &luck(&knowledge, seed, favoured));
            println!("month {}, {what}:", seed + 1);
            report(&bots, &land, better, began.elapsed(), seed == 0);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ot_data::items::flag::{BLOCK_PATHFIND, BLOCK_SOLID};
    use ot_data::map::{tile_flag, MapItem, MapTile, Town};
    use ot_data::monsters::{Attack, Monster};
    use ot_data::npcs::Sail;
    use ot_data::{GameData, ItemGroup, ItemType, ItemTypes, Npc, Spawn};

    const GRASS: u16 = 100;
    const WALL: u16 = 200;
    const TOWNS: [&str; 3] = ["Westhaven", "Midway", "Eastport"];
    /// How wide an island is.
    const WIDE: u16 = 26;

    /// Three islands beside each other, each a town with snakes to hunt and a captain who
    /// sails to the other two.
    fn islands(rules: &'static Rules) -> Knowledge {
        let mut data = GameData {
            items: ItemTypes::from_types([
                ItemType { id: GRASS, group: ItemGroup::Ground, speed: 150, ..ItemType::default() },
                ItemType { id: WALL, flags: BLOCK_SOLID | BLOCK_PATHFIND, ..ItemType::default() },
            ]),
            ..GameData::default()
        };
        for (island, town) in TOWNS.into_iter().enumerate() {
            let left = 100 + WIDE * island as u16;
            for (x, y) in (0..WIDE).flat_map(|x| (0..5).map(move |y| (x, y))) {
                let mut tile = MapTile { items: vec![MapItem::new(GRASS)], ..MapTile::default() };
                if x == 0 || x == WIDE - 1 || y == 0 || y == 4 {
                    tile.items.push(MapItem::new(WALL));
                } else if x < 6 && y == 2 {
                    tile.flags = tile_flag::PROTECTION_ZONE;
                }
                data.map.tiles.insert((left + x, 100 + y, 7), tile);
            }
            data.map.towns.push(Town { id: island as u32 + 1, name: town.into(), temple: (left + 2, 102, 7) });
            let captain = format!("Captain of {town}");
            let others = TOWNS.into_iter().enumerate().filter(|(other, _)| *other != island);
            let sail = |(other, name): (usize, &str)| Sail {
                word: name.to_lowercase(),
                price: 30,
                to: (100 + WIDE * other as u16 + 7, 103, 7),
            };
            data.npcs.add(&captain, Npc { sails: others.map(sail).collect(), ..Npc::default() });
            data.spawns.push(Spawn { name: captain, is_npc: true, pos: (left + 6, 101, 7), radius: 0 });
            for y in 101..104 {
                data.spawns.push(Spawn { name: "Snake".into(), is_npc: false, pos: (left + 23, y, 7), radius: 3 });
            }
        }
        let bite = Attack { name: "melee".into(), interval_ms: 2000, chance: 100, max_damage: 8, ..Attack::default() };
        data.monsters.add(Monster {
            name: "Snake".into(),
            health: 15,
            experience: 10,
            attacks: vec![bite],
            ..Monster::default()
        });
        let mut knowledge = Knowledge::from_data(&mut data, rules);
        knowledge.live_in(&TOWNS.map(String::from), 30, 0, 30).unwrap();
        knowledge
    }

    #[test]
    fn in_a_month_on_three_islands_a_bot_moves_for_a_reason_and_not_at_all_where_that_is_off() {
        let rules = Profile::default().rules();
        let (knowledge, relations) = (islands(rules), RelationDefs::default());
        for (seed, settle_days) in [(1, None), (1, Some(SETTLE_DAYS)), (2, Some(SETTLE_DAYS))] {
            let travel = TravelDefs {
                keep_gold: 10,
                stay_hours: (2.0, 7.0),
                home_hours: (3.0, 12.0),
                think_minutes: (5.0, 20.0),
                friend_score: 1.0,
                settle_days,
            };
            let land = Land { knowledge: &knowledge, rules, travel, relations: &relations, courage: None };
            let bots = month(&land, 6, seed, &luck(&knowledge, seed, None));
            assert!(bots.iter().any(|bot| bot.hunts > 0), "nobody hunted");
            assert!(bots.iter().any(|bot| !bot.people.voyages().is_empty()), "nobody sailed");
            for bot in &bots {
                assert!(settle_days.is_some() || bot.moves.is_empty(), "{} moved", bot.name);
                let mut last = START;
                for Move { at, from, to, why } in &bot.moves {
                    assert!(from != to && !why.is_empty());
                    let days = (at - last) as f64 / DAY as f64;
                    assert!(days >= SETTLE_DAYS, "{} moved again after {days} days", bot.name);
                    last = *at;
                }
                assert_eq!(bot.home(&land), bot.moves.last().map_or(bot.first_home, |last| last.to));
            }
        }
    }
}
