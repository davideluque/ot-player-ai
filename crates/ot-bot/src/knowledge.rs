//! Knowledge: what a bot knows about the world beyond its screen, worked out once
//! from the server's own files when the program starts. Where one can walk, which
//! tiles are bad places to stop (doorways, narrow passages, stairs), and the places
//! of a town with spots to stand on: temple, depot, shops, bank. And where the
//! monsters live, with how dangerous they are.
//!
//! It is the same for every bot and never changes while the program runs. What a bot
//! sees on its screen (`World`) always wins over what it knows from here.

use crate::danger::{self, Fits};
use crate::pathfind::{find_path_by, MapSet, MapTable, STRAIGHT_COST};
use crate::rng::Rng;
use ot_data::items::{flag, floor};
use ot_data::map::{tile_flag, Town};
use ot_data::npcs::{Promotion, Sail, Ware};
use ot_data::passages::Passages;
use ot_data::spawns::Spawn;
use ot_data::{GameData, ItemGroup, ItemKind, ItemTypes, Map, Monsters, Spell, Spells};
use ot_game::{Direction, Position, Rules, Sight};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

/// Further from every temple than this, a place is nowhere in particular.
const AREA_TILES: u32 = 250;

const CHUNK: usize = 256;
/// A route may look at this many tiles before giving up.
const ROUTE_SEARCH_NODES: usize = 300_000;
const NPC_SPOTS: usize = 5;
/// Going up or down one floor counts as this many tiles on foot.
const FLOOR_TILES: u32 = 15;
const TEMPLE_RADIUS: i32 = 5;
/// Monsters that start out at most this far from one another share a hunting ground.
const GROUND_LINK: u32 = 9;
/// How far around a monster's home the land counts as wild: as far as it roams,
/// plus as far as it sees, and a little more.
pub const WILD_MARGIN: u32 = 14;
/// What a tile near something feared costs on a route, in steps: as good as a wall
/// while there is any other way.
const FEAR_COST: u32 = 60;
/// What a wild tile costs on a route, in steps: a way round is taken when it is
/// not much longer.
const WILD_COST: u32 = 6;

mod bit {
    pub const WALK: u8 = 1;
    /// A protection zone: nobody can be attacked here.
    pub const SAFE: u8 = 2;
    /// Fine to walk over, rude to stop on: it would be in somebody's way.
    pub const NO_STAND: u8 = 4;
    /// Close enough to where a monster lives for it to notice whoever passes.
    pub const WILD: u8 = 8;
    /// A door stands here that anyone can open, and that may be found closed.
    pub const DOOR: u8 = 16;
    /// Where stairs or a ladder come out.
    pub const TOP: u8 = 32;
    /// What the server's scripts call walkable: ground, and nothing solid that
    /// cannot be moved. Says where a ladder puts whoever climbs it.
    pub const OPEN: u8 = 64;
}

struct Chunk {
    flags: Box<[u8]>,
    /// Which stretch of its floor a tile is part of: what one can walk to from it
    /// without stairs.
    patch: Box<[u16]>,
}

/// How one gets from one floor to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passage {
    /// By stepping on it: stairs, a ramp, an open hole.
    Step,
    /// By using this item from next to it: a ladder, a sewer grate.
    Use(u16),
}

/// A way to another floor: what stands at `at` takes one to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub at: Position,
    pub to: Position,
    pub how: Passage,
}

/// What lies between a walker and where it wants to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Nothing but a walk on this floor.
    Here,
    /// Other floors: this is the first passage to take.
    Through(Link),
    None,
}

/// What a change of floor counts for when choosing between ways, in tiles.
const FLOOR_COST: u32 = 4;
/// No route climbs more often than this.
const MAX_FLOORS_ON_A_ROUTE: usize = 12;
/// How far around a destination its patch is looked for.
const GOAL_REACH: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlaceKind {
    Temple,
    Depot,
    Shop,
    Bank,
    /// Any other NPC.
    Npc,
}

impl PlaceKind {
    pub const NAMES: &'static str = "temple, depot, shop, bank, npc";

    pub fn name(self) -> &'static str {
        match self {
            PlaceKind::Temple => "temple",
            PlaceKind::Depot => "depot",
            PlaceKind::Shop => "shop",
            PlaceKind::Bank => "bank",
            PlaceKind::Npc => "npc",
        }
    }

    pub fn parse(name: &str) -> Option<PlaceKind> {
        [PlaceKind::Temple, PlaceKind::Depot, PlaceKind::Shop, PlaceKind::Bank, PlaceKind::Npc]
            .into_iter()
            .find(|k| k.name() == name)
    }
}

/// A tile to stand on at a place, and where to look from there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub pos: Position,
    pub face: Option<Direction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub kind: PlaceKind,
    /// The town's name for a temple or depot, the NPC's name otherwise.
    pub name: String,
    pub center: Position,
    /// Which connected part of the map the spots are in.
    pub region: u16,
    pub spots: Vec<Spot>,
}

/// Another floor is a detour, however near it looks on the map.
pub(crate) fn walking_distance(from: Position, to: Position) -> u32 {
    from.distance(to) + FLOOR_TILES * u32::from(from.z.abs_diff(to.z))
}

/// Whether this place is within reach of something feared.
pub fn feared(fears: &[(Position, u32)], at: Position) -> bool {
    fears.iter().any(|(center, reach)| center.z == at.z && center.distance(at) <= *reach)
}

/// A wide ground can have hundreds of starting tiles. For a search on one
/// floor, look only at the strip close enough to contain a threat.
pub(crate) fn fears_on_floor(fears: &[(Position, u32)], z: u8) -> impl Fn(Position) -> bool {
    let mut fears: Vec<_> = fears.iter().filter(|(center, _)| center.z == z).copied().collect();
    fears.sort_unstable_by_key(|(center, _)| center.x);
    let widest = fears.iter().map(|(_, reach)| *reach).max().unwrap_or(0);
    move |p: Position| {
        debug_assert_eq!(p.z, z);
        let x = u32::from(p.x);
        let first = fears.partition_point(|(center, _)| u32::from(center.x) < x.saturating_sub(widest));
        fears[first..]
            .iter()
            .take_while(|(center, _)| u32::from(center.x) <= x.saturating_add(widest))
            .any(|(center, reach)| center.distance(p) <= *reach)
    }
}

/// A stretch of land where monsters live.
#[derive(Clone, Debug, PartialEq)]
pub struct Ground {
    /// A tile to walk to: where one of its monsters starts out, near the middle.
    pub center: Position,
    pub region: u16,
    /// How far from the center its monsters start out, at most.
    pub radius: u32,
    /// On a sprawling ground the center and radius cover too much empty land.
    /// Keep the individual starting tiles there for planning safe walks.
    pub starts: Vec<Position>,
    /// What lives there and how many, most numerous first.
    pub monsters: Vec<(String, u32)>,
    /// The worst to expect there. `None` when one of the monsters is not in the
    /// server's files: nobody knows what it does, so nobody should go.
    pub threat: Option<Threat>,
    /// What a hunter can earn from each kind, in the order of `monsters`.
    pub(crate) by_kind: Vec<Prey>,
    /// How strong one must be for it.
    pub fits: Fits,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Prey {
    /// Monsters already there at the start of a trip.
    pub count: u32,
    pub average_health: f64,
    /// Returns per minute, discounted for time in sight of the hunter.
    pub returns_per_minute: f64,
    /// Experience for a kill, on average over the monsters there.
    pub experience: u32,
    /// What a kill brings in gold, likewise: coins, and what a shop pays for the rest.
    pub pay: f64,
}

/// The worst of every measure over the monsters of a ground.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Threat {
    pub health: u32,
    /// The most one monster can take off in a single turn.
    pub worst_hit: u32,
    pub damage_per_second: f64,
    /// Something there hits from a distance or over an area.
    pub ranged: bool,
    /// Something there poisons, burns or the like.
    pub lingering: bool,
    /// The monsters that would come at once, the most harmful of the ground:
    /// the health and the damage a second of each. Unused places hold zeros.
    pub pack: [(u32, f64); AT_ONCE],
}

/// How many monsters of a ground a hunter must reckon with at one time.
pub const AT_ONCE: usize = 3;

impl Ground {
    pub fn count(&self) -> u32 {
        self.monsters.iter().map(|(_, n)| n).sum()
    }

    /// What people go there for. Sheep beside cyclops are not it, however many there are.
    pub fn main_prey(&self) -> Option<&str> {
        let mut best = self.monsters.first().map(|(name, _)| (name, 0));
        for ((name, n), kind) in self.monsters.iter().zip(&self.by_kind) {
            let worth = u64::from(kind.experience) * u64::from(*n);
            if best.is_none_or(|(_, most)| worth > most) {
                best = Some((name, worth));
            }
        }
        best.map(|(name, _)| name.as_str())
    }

    pub fn prey(&self) -> Prey {
        match self.by_kind.as_slice() {
            [only] => *only,
            _ => self.prey_where(|_| true),
        }
    }

    /// Only the kinds the weapon can hurt contribute kills. All still count for danger.
    pub(crate) fn prey_where(&self, hurts: impl Fn(&str) -> bool) -> Prey {
        let mut prey = Prey::default();
        for ((name, n), kind) in self.monsters.iter().zip(&self.by_kind) {
            if hurts(name) {
                prey.count += n;
                prey.returns_per_minute += kind.returns_per_minute;
                prey.average_health += kind.average_health * f64::from(*n);
                prey.experience += kind.experience * n;
                prey.pay += kind.pay * f64::from(*n);
            }
        }
        if prey.count > 0 {
            prey.average_health /= f64::from(prey.count);
            prey.experience /= prey.count;
            prey.pay /= f64::from(prey.count);
        }
        prey
    }

    /// "12 snake, 3 spider".
    pub fn describe(&self) -> String {
        let parts: Vec<String> = self.monsters.iter().map(|(name, n)| format!("{n} {}", name.to_lowercase())).collect();
        parts.join(", ")
    }
}

pub struct Knowledge {
    /// The rules the game goes by on this map.
    pub rules: &'static Rules,
    pub(crate) values: HashMap<u16, crate::value::Value>,
    /// What some shop on the map sells: nobody has to hunt for it.
    pub(crate) on_sale: HashSet<u16>,
    chunks: MapTable<(u8, u8, u8), Chunk>,
    pub places: Vec<Place>,
    pub promotions: Vec<Promoter>,
    /// Where the characters of each town wake up after a death.
    pub temples: Vec<Position>,
    pub grounds: Vec<Ground>,
    /// The towns the bots live in; none when they live wherever they are.
    cities: Vec<City>,
    /// The beginners' town, always the last of them.
    beginners: Option<usize>,
    /// Boats that also lead back, and the one-way passages for beginners.
    crossings: Vec<Crossing>,
    /// Where each captain takes people, by lower-case name.
    sails: HashMap<String, Vec<Sail>>,
    /// Which land each patch belongs to: the patches that stairs and ladders join,
    /// there and back.
    lands: Vec<u16>,
    region_sizes: Vec<u32>,
    /// The stairs, ramps, holes and ladders that lead back as well as there.
    links: Vec<Link>,
    /// Which links can be taken from each patch.
    links_from: MapTable<u16, Vec<u32>>,
    /// The closed doors that open for whoever uses them.
    doors: HashSet<u16>,
    /// The spells a player can heal itself with.
    pub healing: Vec<Spell>,
    pub healing_others: Vec<Spell>,
    /// What strikes the creature one is fighting, or whoever stands around one.
    pub strikes: Vec<Spell>,
    pub runes: Vec<Spell>,
    pub(crate) elements: HashMap<String, HashMap<String, i32>>,
    /// What players say to cast a spell, in lower case: not talk.
    spell_words: HashSet<String>,
    /// Monsters by lower-case name.
    beasts: HashMap<String, Beast>,
    /// The kinds of monster that live on the map: the lower-case name, and how strong
    /// one must be to meet one of them, if the server's files say what it does.
    kinds: Vec<(String, Option<(danger::Foe, Fits)>)>,
    /// Where each monster starts out, and its place in `kinds`, by squares of the map.
    lairs: HashMap<(u16, u16, u8), Vec<(Position, u16)>>,
    /// What can be eaten, and how filling each thing is.
    foods: HashMap<u16, u32>,
    /// What each shop NPC deals in, by lower-case name.
    wares: HashMap<String, Vec<Ware>>,
    /// The things one could pick up that the map itself put where they lie.
    placed: HashSet<(Position, u16)>,
}

/// A town the bots live in, with its surroundings. In a large world a bot has
/// business only around the one it is in, until it takes a boat to another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct City {
    pub name: String,
    pub temple: Position,
    reach: u32,
    hunt_floors: u8,
    hunt_reach: u32,
}

pub struct Promoter {
    pub name: String,
    pub stand: Position,
    pub offer: Promotion,
}

/// What a passenger says after the greeting, one answer at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Word(String),
    Vocation,
}

/// A passage from one city to another, as places in `Knowledge::cities`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crossing {
    pub from: usize,
    pub to: usize,
    pub captain: String,
    /// Where the captain has its place, and where passengers stand.
    pub at: Position,
    pub stand: Position,
    pub replies: Vec<Reply>,
    pub price: u32,
    pub ashore: Position,
}

/// Without a home town, a hunt leads at most this far.
const HUNT_TILES: u32 = 120;

/// Danger is known this far beyond the land the bots live in.
const BEYOND_HOME_TILES: u32 = 100;

/// What a player knows about a kind of monster.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beast {
    pub health: u32,
    /// The most it can take at once, with everything it has, and with its hardest
    /// blow alone.
    pub worst_hit: u32,
    pub hardest: u32,
    pub damage_per_second: f64,
    pub experience: u32,
    /// Whether its body ever holds anything.
    pub drops: bool,
}

fn to_position(xyz: (u16, u16, u8)) -> Position {
    Position::new(xyz.0, xyz.1, xyz.2)
}

/// The cardinal direction that looks most nearly from `from` to `to`.
fn facing(from: Position, to: Position) -> Option<Direction> {
    let (dx, dy) = (i32::from(to.x) - i32::from(from.x), i32::from(to.y) - i32::from(from.y));
    if dx == 0 && dy == 0 {
        None
    } else if dx.abs() > dy.abs() {
        Direction::from_delta(dx.signum(), 0)
    } else {
        Direction::from_delta(0, dy.signum())
    }
}

/// For tests: nothing known of any map, under the rules of the default profile.
#[cfg(test)]
impl Default for Knowledge {
    fn default() -> Self {
        Knowledge::new(crate::profile::rules())
    }
}

impl Knowledge {
    /// The rules of the game, and nothing of its map yet.
    pub fn new(rules: &'static Rules) -> Knowledge {
        Knowledge {
            rules,
            chunks: MapTable::default(),
            places: Vec::new(),
            temples: Vec::new(),
            grounds: Vec::new(),
            cities: Vec::new(),
            beginners: None,
            crossings: Vec::new(),
            sails: HashMap::new(),
            promotions: Vec::new(),
            lands: Vec::new(),
            region_sizes: Vec::new(),
            links: Vec::new(),
            links_from: MapTable::default(),
            doors: HashSet::new(),
            healing: Vec::new(),
            healing_others: Vec::new(),
            strikes: Vec::new(),
            runes: Vec::new(),
            elements: HashMap::new(),
            spell_words: HashSet::new(),
            beasts: HashMap::new(),
            kinds: Vec::new(),
            lairs: HashMap::new(),
            values: HashMap::new(),
            on_sale: HashSet::new(),
            foods: HashMap::new(),
            wares: HashMap::new(),
            placed: HashSet::new(),
        }
    }

    /// Works out what the bots know from what a reader found in the server's files.
    /// Takes the map out of it: a large one is not kept a moment longer than needed.
    pub fn from_data(data: &mut GameData, rules: &'static Rules) -> Knowledge {
        let map = std::mem::take(&mut data.map);
        let npc_kind = |name: &str| data.npcs.kind(name).map(str::to_string);
        let (items, spawns) = (&data.items, &data.spawns);
        let mut know = Knowledge::build(map, items, spawns, &data.monsters, &data.passages, rules, npc_kind);
        know.values = crate::value::learn(data);
        know.learn_spells(&data.spells);
        let shops: Vec<String> =
            know.places.iter().filter(|p| p.kind == PlaceKind::Shop).map(|p| p.name.clone()).collect();
        for name in shops {
            know.learn_wares(&name, data.npcs.wares(&name).to_vec());
        }
        know.learn_foods(&data.foods);
        for place in know.places.iter().filter(|p| p.kind != PlaceKind::Temple && p.kind != PlaceKind::Depot) {
            let offer = data.npcs.get(&place.name).and_then(|npc| npc.promotion.as_ref());
            if let (Some(offer), Some(spot)) = (offer, place.spots.first()) {
                know.promotions.push(Promoter { name: place.name.clone(), stand: spot.pos, offer: offer.clone() });
            }
            let sails = data.npcs.sails(&place.name);
            if !sails.is_empty() {
                know.sails.insert(place.name.to_lowercase(), sails.to_vec());
            }
        }
        know
    }

    pub fn build(
        map: Map,
        items: &ItemTypes,
        spawns: &[Spawn],
        monsters: &Monsters,
        passages: &Passages,
        rules: &'static Rules,
        npc_kind: impl Fn(&str) -> Option<String>,
    ) -> Knowledge {
        let mut know = Knowledge { doors: passages.doors.iter().copied().collect(), ..Knowledge::new(rules) };
        // Tiles that must stay clear around them: doors, stairs, holes, teleports.
        let mut keep_clear: Vec<Position> = Vec::new();
        // Which way each tile with stairs takes whoever steps on it, and which of
        // them one can step on at all.
        let mut stairs: HashMap<Position, u8> = HashMap::new();
        let mut enterable: HashSet<Position> = HashSet::new();
        // Ladders and grates: where, which item, and whether it leads up.
        let mut climbs: Vec<(Position, u16, bool)> = Vec::new();
        // Which items are bodies by their name: looked up once for each kind.
        let mut bodies: HashMap<u16, bool> = HashMap::new();
        let Map { tiles, towns, .. } = map;
        tiles.each(|xyz, tile| {
            let pos = to_position(xyz);
            // Nobody walks into a house without being asked in, nor to where a script
            // of the server does who knows what.
            let scripted = tile.flags & tile_flag::SCRIPTED != 0;
            let (mut ground, mut blocked, mut clear) = (false, tile.house_id != 0 || scripted, scripted);
            let (mut door_here, mut solid) = (false, false);
            for item in &tile.items {
                // What can be picked up, and bodies that are part of the scenery: neither
                // was left there by anybody.
                let scenery = *bodies
                    .entry(item.id)
                    .or_insert_with(|| rules.things.names_a_body(&items.name(item.id).to_lowercase()));
                if scenery || items.get(item.id).is_some_and(|t| t.has(flag::PICKUPABLE)) {
                    know.placed.insert((pos, item.id));
                }
                let (up, down) = (passages.up.contains(&item.id), passages.down.contains(&item.id));
                if (up || down) && tile.house_id == 0 {
                    climbs.push((pos, item.id, up));
                    clear = true;
                }
                // Closed on the map, but a hand opens it; or open, and a hand may
                // have closed it by the time the bot comes by.
                let shut = know.doors.contains(&item.id);
                if (shut || passages.open_doors.contains(&item.id)) && item.house_door_id.is_none() {
                    ground |= items.get(item.id).is_some_and(|t| t.is_ground());
                    solid |= shut;
                    door_here = true;
                    clear = true;
                    continue;
                }
                let Some(t) = items.get(item.id) else {
                    (blocked, solid) = (true, true);
                    continue;
                };
                ground |= t.is_ground();
                let field = t.kind == ItemKind::MagicField || t.group == ItemGroup::MagicField;
                solid |= t.has(flag::BLOCK_SOLID) && !t.has(flag::MOVEABLE) && !field;
                // As on the server, the first such thing on a tile decides.
                if t.floor != 0 {
                    stairs.entry(pos).or_insert(t.floor);
                }
                let door = t.kind == ItemKind::Door || t.group == ItemGroup::Door;
                let moves_you = t.kind == ItemKind::Teleport
                    || t.group == ItemGroup::Teleport
                    || t.floor_change
                    || item.teleport_to.is_some();
                clear |= door || moves_you;
                blocked |= t.has(flag::BLOCK_SOLID)
                    || t.has(flag::BLOCK_PATHFIND)
                    || moves_you
                    || t.kind == ItemKind::MagicField
                    || t.group == ItemGroup::MagicField;
            }
            if clear {
                keep_clear.push(pos);
            }
            let mut flags = 0;
            if ground && !blocked {
                flags |= bit::WALK;
            }
            if tile.is_protection_zone() {
                flags |= bit::SAFE;
            }
            // An open door can be walked through but is nowhere to stand.
            if clear {
                flags |= bit::NO_STAND;
            }
            if door_here && flags & bit::WALK != 0 {
                flags |= bit::DOOR;
            }
            if ground && !solid {
                flags |= bit::OPEN;
                // Stairs under a wall or in somebody's house are no way for a bot.
                if tile.house_id == 0 && !scripted && stairs.contains_key(&pos) {
                    enterable.insert(pos);
                }
            }
            if flags != 0 {
                know.set_flags(pos, flags);
            }
        });
        let mut lockers: Vec<(Position, u16)> =
            tiles.special().filter_map(|(xyz, item)| Some((to_position(xyz), item.depot_id?))).collect();
        lockers.sort();
        // All that follows needs memory of its own.
        drop(tiles);
        know.mark_bad_places_to_stand(&keep_clear);
        let patch_sizes = know.find_patches();
        know.find_links(&stairs, &enterable, climbs);
        know.find_lands(&patch_sizes);
        know.temples = towns.iter().map(|town| to_position(town.temple)).collect();
        know.find_places(&towns, lockers, spawns, npc_kind);
        know.find_grounds(spawns, monsters);
        know
    }

    fn chunk_key(pos: Position) -> ((u8, u8, u8), usize) {
        (((pos.x >> 8) as u8, (pos.y >> 8) as u8, pos.z), usize::from(pos.y & 0xFF) * CHUNK + usize::from(pos.x & 0xFF))
    }

    fn flags(&self, pos: Position) -> u8 {
        let (key, index) = Self::chunk_key(pos);
        self.chunks.get(&key).map_or(0, |c| c.flags[index])
    }

    fn set_flags(&mut self, pos: Position, flags: u8) {
        let (key, index) = Self::chunk_key(pos);
        let chunk = self.chunks.entry(key).or_insert_with(|| Chunk {
            flags: vec![0; CHUNK * CHUNK].into_boxed_slice(),
            patch: vec![0; CHUNK * CHUNK].into_boxed_slice(),
        });
        chunk.flags[index] |= flags;
    }

    /// False only when the map is known and says one cannot walk there.
    pub fn allows(&self, pos: Position) -> bool {
        self.chunks.is_empty() || self.walkable(pos)
    }

    /// Whether the map lets a creature walk here. Says nothing about who or what is
    /// there right now.
    /// Whether the map itself put a thing of this kind here: a ware on a shop's
    /// table, a decoration. Such things are not for taking.
    pub fn is_placed(&self, pos: Position, item: u16) -> bool {
        self.placed.contains(&(pos, item))
    }

    #[cfg(test)]
    pub(crate) fn place(&mut self, pos: Position, item: u16) {
        self.placed.insert((pos, item));
    }

    pub fn walkable(&self, pos: Position) -> bool {
        self.flags(pos) & bit::WALK != 0
    }

    /// Whether a door stands here that may be closed and that anyone can open.
    pub fn is_door(&self, pos: Position) -> bool {
        self.flags(pos) & bit::DOOR != 0
    }

    /// Others need this tile to come through a door or onto this floor.
    pub fn is_door_or_landing(&self, pos: Position) -> bool {
        self.flags(pos) & (bit::DOOR | bit::TOP) != 0
    }

    /// Whether this item is a closed door that opens for whoever uses it.
    pub fn opens(&self, item: u16) -> bool {
        self.doors.contains(&item)
    }

    /// Whether this is a fair place to stop: walkable and in nobody's way.
    pub fn standable(&self, pos: Position) -> bool {
        self.flags(pos) & (bit::WALK | bit::NO_STAND) == bit::WALK
    }

    pub fn learn_spells(&mut self, spells: &Spells) {
        let said = || spells.iter().filter(|s| !s.words.is_empty() && !s.words.starts_with('#'));
        self.spell_words = said().map(|s| s.words.to_lowercase()).collect();
        self.healing = spells.iter().filter(|s| s.heals_the_caster() && !s.need_learn).cloned().collect();
        self.healing_others = said().filter(|s| s.heals_a_friend() && !s.need_learn).cloned().collect();
        let strikes = |s: &&Spell| (s.strikes_one() || s.strikes_around()) && !s.need_learn;
        self.strikes = spells.iter().filter(strikes).cloned().collect();
        self.runes = spells
            .runes
            .iter()
            .filter(|s| s.strikes_one() && s.need_target && s.rune_id != 0 && !s.damage.is_empty() && !s.need_learn)
            .cloned()
            .collect();
    }

    pub fn learn_foods(&mut self, foods: &[ot_data::foods::Food]) {
        self.foods = foods.iter().map(|food| (food.item, food.filling)).collect();
    }

    pub fn learn_wares(&mut self, npc: &str, wares: Vec<Ware>) {
        self.on_sale.extend(wares.iter().filter(|w| w.charges > 0).map(|w| w.item));
        if !wares.is_empty() {
            self.wares.insert(npc.to_lowercase(), wares);
        }
    }

    /// What the NPC of this name sells and buys, as far as its script says.
    pub fn wares(&self, npc: &str) -> &[Ware] {
        self.wares.get(&npc.to_lowercase()).map_or(&[], Vec::as_slice)
    }

    /// The most a shop that can be walked to from here pays for this item; 0
    /// when none buys it. A buyer up a staircase or in another town is no buyer:
    /// what nobody near buys is left where it lies.
    pub fn worth(&self, item: u16, from: Position) -> u32 {
        let buyers = self.shops_with(from, |ware| ware.item == item && ware.pays > 0);
        let pays = buyers.iter().flat_map(|shop| self.wares(&shop.name)).filter(|ware| ware.item == item);
        pays.map(|ware| ware.pays).max().unwrap_or(0)
    }

    pub(crate) fn is_bought_anywhere(&self, item: u16) -> bool {
        self.wares.values().flatten().any(|ware| ware.item == item && ware.pays > 0)
    }

    /// The shops on foot from here whose wares answer to `wanted`, nearest first.
    pub fn shops_with(&self, from: Position, wanted: impl Fn(&Ware) -> bool) -> Vec<&Place> {
        let shops = self.places_of(PlaceKind::Shop, from).into_iter();
        shops.filter(|place| self.wares(&place.name).iter().any(&wanted)).collect()
    }

    /// How filling this item is; `None` for what nobody eats.
    pub fn food(&self, item: u16) -> Option<u32> {
        self.foods.get(&item).copied()
    }

    /// Whether these are the words of an attack spell.
    pub fn is_strike(&self, text: &str) -> bool {
        self.strikes.iter().any(|spell| spell.words.eq_ignore_ascii_case(text.trim()))
    }

    /// Whether these are a spell's words rather than something said to people.
    pub fn is_spell(&self, text: &str) -> bool {
        self.cast_words(text).is_some()
    }

    /// Only the spell itself belongs in the log and recording, never the friend's name.
    pub(crate) fn cast_words<'a>(&self, text: &'a str) -> Option<&'a str> {
        let text = text.trim();
        if let Some((words, target)) = text.split_once(" \"") {
            let heal = self.healing_others.iter().any(|s| s.words.eq_ignore_ascii_case(words));
            return (heal && !target.is_empty()).then_some(words);
        }
        self.spell_words.contains(&text.to_lowercase()).then_some(text)
    }

    pub fn add_beast(&mut self, name: &str, beast: Beast) {
        self.beasts.insert(name.to_lowercase(), beast);
    }

    pub fn beast(&self, name: &str) -> Option<&Beast> {
        self.beasts.get(&name.to_lowercase())
    }

    /// Whether monsters live close enough to notice someone standing here.
    pub fn is_wild(&self, pos: Position) -> bool {
        self.flags(pos) & bit::WILD != 0
    }

    pub(crate) fn near_safety(&self, at: Position, tiles: u32) -> bool {
        let near = |p: Position| p.z.abs_diff(at.z) <= 1 && p.distance(at) < tiles;
        self.temples.iter().copied().any(near)
            || self.places.iter().any(|p| {
                matches!(p.kind, PlaceKind::Temple | PlaceKind::Depot)
                    && (near(p.center) || p.spots.iter().any(|spot| near(spot.pos)))
            })
            || (at.z.saturating_sub(1)..=at.z.saturating_add(1))
                .any(|z| around(Position { z, ..at }, tiles.saturating_sub(1)).any(|p| self.is_safe(p)))
    }

    pub fn is_safe(&self, pos: Position) -> bool {
        self.flags(pos) & bit::SAFE != 0
    }

    /// The connected part of the map `pos` belongs to; 0 for a tile nobody can walk on.
    /// Which land a tile is part of: all that can be walked to from it, stairs and
    /// ladders included, and walked back from. 0 for where nobody can walk.
    pub fn region(&self, pos: Position) -> u16 {
        self.lands.get(usize::from(self.patch(pos))).copied().unwrap_or(0)
    }

    /// Whether one can walk from one to the other without changing floors.
    pub(crate) fn same_floor_way(&self, from: Position, to: Position) -> bool {
        from.z == to.z && self.patch(from) != 0 && self.patch(from) == self.patch(to)
    }

    /// Which stretch of its own floor a tile is part of.
    fn patch(&self, pos: Position) -> u16 {
        let (key, index) = Self::chunk_key(pos);
        self.chunks.get(&key).map_or(0, |c| c.patch[index])
    }

    fn walk_positions(&self) -> Vec<Position> {
        let mut all = Vec::new();
        for (&(cx, cy, z), chunk) in &self.chunks {
            for (index, flags) in chunk.flags.iter().enumerate() {
                if flags & bit::WALK != 0 {
                    let x = (u16::from(cx) << 8) | (index % CHUNK) as u16;
                    let y = (u16::from(cy) << 8) | (index / CHUNK) as u16;
                    all.push(Position::new(x, y, z));
                }
            }
        }
        // The map's own order is random; everything derived here must not be.
        all.sort();
        all
    }

    fn mark_bad_places_to_stand(&mut self, keep_clear: &[Position]) {
        let mut marked: Vec<Position> = Vec::new();
        for pos in self.walk_positions() {
            let open = |dir: Direction| pos.step(dir).is_some_and(|p| self.walkable(p));
            let (n, e, s, w) =
                (open(Direction::North), open(Direction::East), open(Direction::South), open(Direction::West));
            let ways = [n, e, s, w].into_iter().filter(|o| *o).count();
            // One tile wide with a way on through: whoever stops here blocks it. A
            // dead end, like a depot booth, blocks nobody.
            if ways >= 2 && ((!n && !s) || (!e && !w)) {
                marked.push(pos);
            }
        }
        // Nobody waits right in front of a door or at the foot of the stairs.
        for pos in keep_clear {
            marked.extend(Direction::CARDINAL.into_iter().filter_map(|dir| pos.step(dir)));
        }
        for pos in marked {
            if self.walkable(pos) {
                self.set_flags(pos, bit::NO_STAND);
            }
        }
    }

    /// Numbers the stretches of each floor that can be walked without stairs, and
    /// says how many tiles each has.
    fn find_patches(&mut self) -> Vec<u32> {
        let mut sizes = vec![0];
        for start in self.walk_positions() {
            if self.patch(start) != 0 {
                continue;
            }
            // The numbers run out long after any real map does; what is left over
            // then is nowhere a bot goes.
            let Ok(id) = u16::try_from(sizes.len()) else { break };
            let mut size = 0u32;
            let mut queue = VecDeque::from([start]);
            self.set_patch(start, id);
            while let Some(pos) = queue.pop_front() {
                size += 1;
                for next in Direction::ALL.into_iter().filter_map(|dir| pos.step(dir)) {
                    if self.walkable(next) && self.patch(next) == 0 {
                        self.set_patch(next, id);
                        queue.push_back(next);
                    }
                }
            }
            sizes.push(size);
        }
        sizes
    }

    fn set_patch(&mut self, pos: Position, id: u16) {
        let (key, index) = Self::chunk_key(pos);
        if let Some(chunk) = self.chunks.get_mut(&key) {
            chunk.patch[index] = id;
        }
    }

    /// Works out where every staircase, ramp, hole and ladder of the map leads, by
    /// the server's own rules, and keeps those that come out where one can walk.
    fn find_links(
        &mut self,
        stairs: &HashMap<Position, u8>,
        enterable: &HashSet<Position>,
        mut climbs: Vec<(Position, u16, bool)>,
    ) {
        let way = |pos: Option<Position>| pos.and_then(|p| stairs.get(&p)).copied().unwrap_or(0);
        let deepest = self.rules.sight.deepest_floor;
        let level = |pos: Position, z: Option<u8>| z.filter(|z| *z <= deepest).map(|z| Position::new(pos.x, pos.y, z));
        let mut links = Vec::new();
        let mut steps: Vec<(Position, u8)> =
            stairs.iter().filter(|(pos, _)| enterable.contains(pos)).map(|(pos, bits)| (*pos, *bits)).collect();
        steps.sort();
        for (at, bits) in steps {
            let has = |bits: u8, bit: u8| bits & bit != 0;
            let to = if has(bits, floor::DOWN) {
                let Some(below) = level(at, at.z.checked_add(1)) else { continue };
                if has(way(below.offset(0, -1)), floor::SOUTH_ALT) {
                    below.offset(0, -2)
                } else if has(way(below.offset(-1, 0)), floor::EAST_ALT) {
                    below.offset(-2, 0)
                } else {
                    // What stands below says where one comes out: at the foot of it.
                    let under = way(Some(below));
                    let dx = i32::from(has(under, floor::WEST))
                        - i32::from(has(under, floor::EAST))
                        - 2 * i32::from(has(under, floor::EAST_ALT));
                    let dy = i32::from(has(under, floor::NORTH))
                        - i32::from(has(under, floor::SOUTH))
                        - 2 * i32::from(has(under, floor::SOUTH_ALT));
                    below.offset(dx, dy)
                }
            } else {
                let Some(above) = level(at, at.z.checked_sub(1)) else { continue };
                let dx = i32::from(has(bits, floor::EAST)) - i32::from(has(bits, floor::WEST))
                    + 2 * i32::from(has(bits, floor::EAST_ALT));
                let dy = i32::from(has(bits, floor::SOUTH)) - i32::from(has(bits, floor::NORTH))
                    + 2 * i32::from(has(bits, floor::SOUTH_ALT));
                above.offset(dx, dy)
            };
            if let Some(to) = to.filter(|to| self.walkable(*to)) {
                links.push(Link { at, to, how: Passage::Step });
            }
        }
        climbs.sort();
        for (at, item, up) in climbs {
            let to = if up {
                let Some(above) = level(at, at.z.checked_sub(1)) else { continue };
                // South of the ladder's top if the server finds it free, else the
                // first free tile around it in the order the server tries them,
                // else south all the same. Whether a bot can stand there is another
                // question.
                let around = [(0, 1), (0, -1), (1, 0), (-1, 0), (-1, 1), (1, 1), (-1, -1), (1, -1)];
                let free = |p: &Position| self.flags(*p) & bit::OPEN != 0;
                let mut tiles = around.into_iter().filter_map(|(dx, dy)| above.offset(dx, dy));
                tiles.find(free).or_else(|| above.offset(0, 1)).filter(|p| self.walkable(*p))
            } else {
                level(at, at.z.checked_add(1)).filter(|p| self.walkable(*p))
            };
            if let Some(to) = to {
                links.push(Link { at, to, how: Passage::Use(item) });
            }
        }
        self.links = links;
    }

    /// The patches a passage can be taken from: those of the tiles around it, and
    /// its own where one can stand on it.
    fn patches_at(&self, at: Position) -> Vec<u16> {
        let tiles = std::iter::once(at).chain(Direction::ALL.into_iter().filter_map(|dir| at.step(dir)));
        let mut patches: Vec<u16> = tiles.map(|p| self.patch(p)).filter(|patch| *patch != 0).collect();
        patches.sort_unstable();
        patches.dedup();
        patches
    }

    /// Joins the patches that passages lead between, there and back, into lands. A
    /// hole one cannot climb out of joins nothing: nobody is sent down it.
    fn find_lands(&mut self, patch_sizes: &[u32]) {
        let n = patch_sizes.len();
        let (mut out, mut back) = (vec![Vec::new(); n], vec![Vec::new(); n]);
        let mut all: Vec<(u16, u16, usize)> = Vec::new();
        for (index, link) in self.links.iter().enumerate() {
            // Where the numbers ran out there is no patch, and no land either.
            let to = self.patch(link.to);
            if to == 0 {
                continue;
            }
            for from in self.patches_at(link.at) {
                out[usize::from(from)].push(to);
                back[usize::from(to)].push(from);
                all.push((from, to, index));
            }
        }
        // Patches that can be reached from one another: first the order in which a
        // walk through the passages is done with each patch, then, latest first,
        // everything that leads back to it.
        let (mut seen, mut order) = (vec![false; n], Vec::with_capacity(n));
        for start in 1..n {
            if seen[start] {
                continue;
            }
            seen[start] = true;
            let mut stack = vec![(start, 0usize)];
            while let Some((node, next)) = stack.last_mut() {
                match out[*node].get(*next) {
                    Some(to) => {
                        *next += 1;
                        let to = usize::from(*to);
                        if !seen[to] {
                            seen[to] = true;
                            stack.push((to, 0));
                        }
                    }
                    None => {
                        order.push(*node);
                        stack.pop();
                    }
                }
            }
        }
        let mut land = vec![0u16; n];
        self.region_sizes = vec![0];
        for start in order.into_iter().rev() {
            if land[start] != 0 {
                continue;
            }
            let id = u16::try_from(self.region_sizes.len()).unwrap_or(u16::MAX);
            let (mut size, mut stack) = (0u32, vec![start]);
            land[start] = id;
            while let Some(node) = stack.pop() {
                size += patch_sizes[node];
                for from in back[node].iter().map(|from| usize::from(*from)) {
                    if land[from] == 0 {
                        land[from] = id;
                        stack.push(from);
                    }
                }
            }
            match self.region_sizes.get_mut(usize::from(id)) {
                Some(shared) => *shared += size,
                None => self.region_sizes.push(size),
            }
        }
        // Only what stays within a land is ever taken.
        let mut kept = vec![false; self.links.len()];
        for (from, to, index) in all {
            if land[usize::from(from)] == land[usize::from(to)] {
                self.links_from.entry(from).or_default().push(index as u32);
                kept[index] = true;
            }
        }
        // Nobody waits where others come up the stairs.
        let tops: Vec<Position> =
            self.links.iter().zip(&kept).filter(|(_, kept)| **kept).map(|(link, _)| link.to).collect();
        for top in tops {
            self.set_flags(top, bit::NO_STAND | bit::TOP);
        }
        self.lands = land;
    }

    /// Whether getting from `from` to within `near` of `to` takes a change of floor,
    /// and if so which passage to make for first. Passages at `avoid` are left out:
    /// they would not let the walker through.
    pub fn way(&self, from: Position, to: Position, near: u32, avoid: &[Position]) -> Way {
        if self.links_from.is_empty() {
            return Way::Here;
        }
        let reach = near.min(GOAL_REACH) as i32;
        let around = (-reach..=reach).flat_map(|dy| (-reach..=reach).map(move |dx| (dx, dy)));
        let mut goals: Vec<u16> =
            around.filter_map(|(dx, dy)| to.offset(dx, dy)).map(|p| self.patch(p)).filter(|p| *p != 0).collect();
        goals.sort_unstable();
        goals.dedup();
        // Standing where the map knows of no floor, as right on a ladder: what is
        // around counts.
        let start = self.patch(from);
        let starts = if start != 0 { vec![start] } else { self.patches_at(from) };
        if goals.is_empty() || starts.is_empty() || starts.iter().any(|patch| goals.contains(patch)) {
            return Way::Here;
        }
        // The shortest way by what the walks between passages come to, roughly.
        let mut done = MapSet::default();
        let mut open = BinaryHeap::new();
        for patch in starts {
            open.push(Reverse((0u32, from, patch, u32::MAX)));
        }
        while let Some(Reverse((cost, at, patch, first))) = open.pop() {
            if !done.insert(patch) {
                continue;
            }
            if goals.contains(&patch) {
                return self.links.get(first as usize).map_or(Way::Here, |link| Way::Through(*link));
            }
            for index in self.links_from.get(&patch).into_iter().flatten() {
                let link = self.links[*index as usize];
                let next = self.patch(link.to);
                if done.contains(&next) || avoid.contains(&link.at) {
                    continue;
                }
                let last = if goals.contains(&next) { link.to.distance(to) } else { 0 };
                let cost = cost + at.distance(link.at) + FLOOR_COST + last;
                open.push(Reverse((cost, link.to, next, if first == u32::MAX { *index } else { first })));
            }
        }
        Way::None
    }

    /// How many stretches of floor and how many lands the map has.
    pub fn sizes(&self) -> (usize, usize) {
        let last = self.chunks.values().flat_map(|chunk| chunk.patch.iter()).max();
        (last.map_or(0, |last| usize::from(*last)), self.region_sizes.len().saturating_sub(1))
    }

    /// The passages that lead somewhere and back.
    pub fn links(&self) -> impl Iterator<Item = &Link> {
        let used: HashSet<u32> = self.links_from.values().flatten().copied().collect();
        self.links.iter().enumerate().filter(move |(i, _)| used.contains(&(*i as u32))).map(|(_, link)| link)
    }

    fn region_size(&self, region: u16) -> u32 {
        self.region_sizes.get(usize::from(region)).copied().unwrap_or(0)
    }

    fn find_places(
        &mut self,
        towns: &[Town],
        lockers: Vec<(Position, u16)>,
        spawns: &[Spawn],
        npc_kind: impl Fn(&str) -> Option<String>,
    ) {
        let mut places = Vec::new();
        for town in towns {
            let temple = to_position(town.temple);
            let region = self.region(temple);
            let mut spots = Vec::new();
            for dy in -TEMPLE_RADIUS..=TEMPLE_RADIUS {
                for dx in -TEMPLE_RADIUS..=TEMPLE_RADIUS {
                    let Some(pos) = temple.offset(dx, dy) else { continue };
                    // Not on the temple tile or right beside it: that is where
                    // people appear when they log in or come back from the dead.
                    let apart = pos.distance(temple) >= 2;
                    // A temple is a safe room; the street outside its door is not it.
                    let inside = self.is_safe(pos) == self.is_safe(temple);
                    if apart && inside && region != 0 && self.region(pos) == region && self.standable(pos) {
                        spots.push(Spot { pos, face: None });
                    }
                }
            }
            if !spots.is_empty() {
                places.push(Place { kind: PlaceKind::Temple, name: town.name.clone(), center: temple, region, spots });
            }
        }

        // Depot lockers: one place per depot, floor and connected area.
        let mut depots: BTreeMap<(u16, u8, u16), Vec<Spot>> = BTreeMap::new();
        for (locker, depot_id) in lockers {
            for dir in Direction::CARDINAL {
                let Some(pos) = locker.step(dir) else { continue };
                // Not in a doorway, nor where others come up the stairs.
                if self.walkable(pos) && !self.is_door_or_landing(pos) {
                    let spot = Spot { pos, face: Some(dir.opposite()) };
                    depots.entry((depot_id, pos.z, self.region(pos))).or_default().push(spot);
                }
            }
        }
        for ((depot_id, _, region), spots) in depots {
            let name = towns
                .iter()
                .find(|t| t.id == u32::from(depot_id))
                .map_or_else(|| format!("depot {depot_id}"), |t| t.name.clone());
            let center = middle(&spots, &self.rules.sight);
            places.push(Place { kind: PlaceKind::Depot, name, center, region, spots });
        }

        for spawn in spawns.iter().filter(|s| s.is_npc) {
            let npc = to_position(spawn.pos);
            // A shop or bank is talked to from where its NPC hears.
            let reach = self.rules.talk.npc_hears as i32;
            let mut near: Vec<Position> = Vec::new();
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    if let Some(pos) = npc.offset(dx, dy).filter(|p| *p != npc && self.walkable(*p)) {
                        near.push(pos);
                    }
                }
            }
            // The NPC often stands behind a counter in a nook of its own: customers
            // come from the biggest connected area around it.
            let Some(region) = near.iter().map(|p| self.region(*p)).max_by_key(|r| (self.region_size(*r), *r)) else {
                continue;
            };
            near.retain(|p| self.region(*p) == region);
            if near.iter().any(|p| self.standable(*p)) {
                near.retain(|p| self.standable(*p));
            }
            near.sort_by_key(|p| (p.distance(npc), *p));
            near.truncate(NPC_SPOTS);
            let spots: Vec<Spot> = near.into_iter().map(|pos| Spot { pos, face: facing(pos, npc) }).collect();
            let kind = match npc_kind(&spawn.name).as_deref() {
                Some("bank") => PlaceKind::Bank,
                Some("shops" | "shop" | "buy" | "sell" | "mixed") => PlaceKind::Shop,
                _ => PlaceKind::Npc,
            };
            places.push(Place { kind, name: spawn.name.clone(), center: npc, region, spots });
        }
        self.places = places;
    }

    /// Groups the monsters of the spawn file into hunting grounds: those that start
    /// out close to one another, on ground connected on foot.
    fn find_grounds(&mut self, spawns: &[Spawn], monsters: &Monsters) {
        for monster in monsters.iter() {
            let beast = Beast {
                health: monster.health,
                worst_hit: monster.worst_hit(),
                hardest: monster.hardest_blow(),
                damage_per_second: monster.damage_per_second(),
                experience: monster.experience,
                drops: !monster.loot.is_empty(),
            };
            self.add_beast(&monster.name, beast);
            self.elements.insert(monster.name.to_lowercase(), monster.elements.clone());
        }
        // Where each monster starts, moved onto the nearest walkable tile.
        let mut members = Vec::new();
        for spawn in spawns.iter().filter(|s| !s.is_npc) {
            let at = to_position(spawn.pos);
            let near = (0..=2u32).find_map(|ring| {
                let mut tiles = around(at, ring).filter(|p| p.distance(at) == ring && self.walkable(*p));
                tiles.next()
            });
            if let Some(pos) = near.filter(|p| !self.is_safe(*p)) {
                members.push((pos, spawn));
            }
        }
        let mut kinds: HashMap<&str, u16> = HashMap::new();
        for (home, spawn) in &members {
            let name = spawn.name.as_str();
            let kind = *kinds.entry(name).or_insert_with(|| {
                let alone = |monster| {
                    let foe = danger::Foe::of(monster);
                    (foe, Fits::of(&[(foe, 1)], self.rules.fighters))
                };
                self.kinds.push((name.to_lowercase(), monsters.get(name).map(alone)));
                (self.kinds.len() - 1) as u16
            });
            self.lairs.entry(lair_square(*home)).or_default().push((*home, kind));
        }
        // The land around them is theirs. Protection zones stay what they are.
        for (home, _) in &members {
            for pos in around(*home, WILD_MARGIN) {
                if self.walkable(pos) && !self.is_safe(pos) {
                    self.set_flags(pos, bit::WILD);
                }
            }
        }
        members.sort_by_key(|&(pos, spawn)| (self.region(pos), pos, spawn.name.as_str()));
        // Single-link clustering: a monster joins the ground of any neighbour.
        let mut group: Vec<usize> = (0..members.len()).collect();
        fn root(group: &mut [usize], mut i: usize) -> usize {
            while group[i] != i {
                group[i] = group[group[i]];
                i = group[i];
            }
            i
        }
        // Only those in the same or a neighbouring square of a grid can be neighbours:
        // a large world has tens of thousands of monsters, too many to try them all.
        let square = |pos: Position| (pos.x / GROUND_LINK as u16, pos.y / GROUND_LINK as u16);
        let mut grid: HashMap<(u16, u8, u16, u16), Vec<usize>> = HashMap::new();
        // The view fits within GROUND_LINK, so we already visit every pair in sight.
        // Each spot also sees itself.
        let sight = self.rules.sight;
        let mut seen_from = vec![1u32; members.len()];
        for (b, (pos, _)) in members.iter().enumerate() {
            let ((x, y), region) = (square(*pos), self.region(*pos));
            for (nx, ny) in (0..9).map(|i| ((x + i % 3).wrapping_sub(1), (y + i / 3).wrapping_sub(1))) {
                for &a in grid.get(&(region, pos.z, nx, ny)).into_iter().flatten() {
                    if members[a].0.distance(*pos) <= GROUND_LINK {
                        seen_from[a] += u32::from(sight.can_see(*pos, members[a].0));
                        seen_from[b] += u32::from(sight.can_see(members[a].0, *pos));
                        let (ra, rb) = (root(&mut group, a), root(&mut group, b));
                        group[ra.max(rb)] = ra.min(rb);
                    }
                }
            }
            grid.entry((region, pos.z, x, y)).or_default().push(b);
        }
        let mut clusters: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..members.len() {
            clusters.entry(root(&mut group, i)).or_default().push(i);
        }
        for indexes in clusters.values() {
            let positions: Vec<Position> = indexes.iter().map(|i| members[*i].0).collect();
            let n = positions.len() as u32;
            let (sx, sy) = positions.iter().fold((0u32, 0u32), |(x, y), p| (x + u32::from(p.x), y + u32::from(p.y)));
            let middle = Position::new((sx / n) as u16, (sy / n) as u16, positions[0].z);
            let center = *positions.iter().min_by_key(|p| (p.distance(middle), **p)).expect("a cluster has members");
            let mut counts: BTreeMap<&str, (u32, f64)> = BTreeMap::new();
            for i in indexes {
                let spawn = members[*i].1;
                let (count, returns) = counts.entry(&spawn.name).or_default();
                *count += 1;
                // A monster cannot return while the hunter sees its spot. Assume
                // the hunter spends equal time at each spot on the ground.
                let unseen = f64::from(n - seen_from[*i]) / f64::from(n);
                // With no time on the map, assume a minute before adjusting for the server.
                let seconds = f64::from(spawn.respawn_seconds.unwrap_or(60));
                *returns += unseen * 60.0 * self.rules.fights.respawn_rate / seconds;
            }
            let mut threat = Some(Threat::default());
            let mut fiercest: Vec<(u32, f64)> = Vec::new();
            let mut kinds = Vec::new();
            for (&name, &(count, returns_per_minute)) in &counts {
                let monster = monsters.get(name);
                let prey = Prey {
                    count,
                    average_health: monster.map_or(0.0, |m| f64::from(m.health)),
                    experience: monster.map_or(0, |m| m.experience),
                    returns_per_minute,
                    pay: 0.0,
                };
                kinds.push(((name.to_string(), count), prey));
                match (monster, &mut threat) {
                    (Some(m), Some(t)) => {
                        let of_this_kind = (count as usize).min(AT_ONCE);
                        fiercest.extend(std::iter::repeat_n((m.health, m.damage_per_second()), of_this_kind));
                        t.health = t.health.max(m.health);
                        t.worst_hit = t.worst_hit.max(m.worst_hit());
                        t.damage_per_second = t.damage_per_second.max(m.damage_per_second());
                        t.ranged |= m.has_ranged_attack();
                        t.lingering |= m.attacks.iter().any(|a| a.condition.is_some());
                    }
                    _ => threat = None,
                }
            }
            fiercest.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
            if let Some(threat) = &mut threat {
                for (place, monster) in threat.pack.iter_mut().zip(fiercest) {
                    *place = monster;
                }
            }
            let foes: Option<Vec<(danger::Foe, u32)>> =
                counts.iter().map(|(name, (n, _))| Some((danger::Foe::of(monsters.get(name)?), *n))).collect();
            let fits = foes.map_or(Fits::default(), |foes| Fits::of(&foes, self.rules.fighters));
            // Equal counts keep the alphabetical order of the map.
            kinds.sort_by_key(|((_, count), _)| Reverse(*count));
            let (monsters, by_kind) = kinds.into_iter().unzip();
            let radius = positions.iter().map(|p| p.distance(center)).max().unwrap_or(0);
            self.grounds.push(Ground {
                center,
                region: self.region(center),
                radius,
                starts: if radius > GROUND_LINK { positions } else { Vec::new() },
                monsters,
                threat,
                by_kind,
                fits,
            });
        }
    }

    /// Works out what a kill on each ground brings. `least` is what a shop must
    /// pay for a thing before a bot picks it up to sell; `None`: only coins count.
    pub fn price_grounds(&mut self, monsters: &Monsters, items: &ItemTypes, least: Option<u32>) {
        // Several things may share a name: the one with the lowest id is meant.
        let mut ids: HashMap<String, u16> = HashMap::new();
        for id in items.iter().map(|kind| kind.id) {
            let lowest = ids.entry(items.name(id).to_lowercase()).or_insert(id);
            *lowest = id.min(*lowest);
        }
        // Loot is sold where the bot lives: shops in another city are no buyers.
        let markets: Vec<Vec<Position>> = if self.cities.is_empty() {
            vec![self.places.iter().filter(|p| p.kind == PlaceKind::Temple).map(|p| p.center).collect()]
        } else {
            self.cities.iter().map(|city| vec![city.temple]).collect()
        };
        let pays: Vec<HashMap<String, f64>> =
            markets.iter().map(|from| self.kills_pay(monsters, items, &ids, least, from)).collect();
        let near: Vec<usize> = self.grounds.iter().map(|g| self.city_index(g.center).unwrap_or(0)).collect();
        for (ground, market) in self.grounds.iter_mut().zip(near) {
            let pays = &pays[market];
            for ((name, _), prey) in ground.monsters.iter().zip(&mut ground.by_kind) {
                prey.pay = pays.get(&name.to_lowercase()).copied().unwrap_or(0.0);
            }
        }
    }

    /// What the body of each kind of monster is worth to somebody who sells
    /// around one of these places.
    fn kills_pay(
        &self,
        monsters: &Monsters,
        items: &ItemTypes,
        ids: &HashMap<String, u16>,
        least: Option<u32>,
        from: &[Position],
    ) -> HashMap<String, f64> {
        let mut prices: HashMap<u16, u32> = HashMap::new();
        let mut pays: HashMap<String, f64> = HashMap::new();
        for monster in monsters.iter() {
            let each = monster.loot.iter().filter_map(|loot| {
                let id = match &loot.item {
                    ot_data::monsters::LootItem::Id(id) => *id,
                    ot_data::monsters::LootItem::Name(name) => *ids.get(name)?,
                };
                let price =
                    *prices.entry(id).or_insert_with(|| match self.rules.things.coin(&items.name(id).to_lowercase()) {
                        0 => {
                            let best = from.iter().map(|at| self.worth(id, *at)).max().unwrap_or(0);
                            if least.is_some_and(|least| best >= least.max(1)) {
                                best
                            } else {
                                0
                            }
                        }
                        coin => coin,
                    });
                let count = (1.0 + f64::from(loot.max_count.max(1))) / 2.0;
                Some(f64::from(price) * count * f64::from(loot.chance.min(100_000)) / 100_000.0)
            });
            pays.insert(monster.name.to_lowercase(), each.sum());
        }
        pays
    }

    /// From now on the bots live in these towns and at most `reach` tiles around
    /// each. Boats between them are used only where others lead back.
    pub fn live_in(&mut self, towns: &[String], reach: u32, hunt_floors: u8, hunt_reach: u32) -> Result<(), String> {
        let temples = || self.places.iter().filter(|p| p.kind == PlaceKind::Temple);
        let start = self.rules.beginners.and_then(|b| temples().find(|p| p.name.eq_ignore_ascii_case(b.town)));
        let city = |p: &Place| City { name: p.name.clone(), temple: p.center, reach, hunt_floors, hunt_reach };
        let mut cities = Vec::new();
        for town in towns {
            let Some(temple) = temples().find(|p| p.name.eq_ignore_ascii_case(town)) else {
                let known: Vec<&str> = temples().map(|p| p.name.as_str()).collect();
                return Err(format!("the map has no town \"{town}\" with a temple (it has {})", known.join(", ")));
            };
            if start.is_none_or(|p| p.name != temple.name) {
                cities.push(city(temple));
            }
        }
        self.beginners = start.map(|_| cities.len());
        cities.extend(start.map(city));
        self.cities = cities;
        self.crossings = self.find_crossings();
        Ok(())
    }

    /// Boats with a way back, followed by the passages for beginners.
    fn find_crossings(&self) -> Vec<Crossing> {
        // One comes ashore on a deck, and may be put on the tile beside it.
        let land = |at: Position| around(at, 1).map(|p| self.region(p)).find(|region| *region != 0).unwrap_or(0);
        let city_of = |at: Position, region: u16| {
            let index = self.city_index(at).filter(|i| Some(*i) != self.beginners)?;
            let city = &self.cities[index];
            let near = city.temple.distance(at) <= city.reach && region != 0 && self.region(city.temple) == region;
            near.then_some(index)
        };
        let mut found: Vec<Crossing> = Vec::new();
        for place in &self.places {
            let Some(sails) = self.sails.get(&place.name.to_lowercase()) else { continue };
            let (Some(from), Some(spot)) = (city_of(place.center, place.region), place.spots.first()) else { continue };
            for sail in sails {
                let ashore = to_position(sail.to);
                let Some(to) = city_of(ashore, land(ashore)).filter(|to| *to != from) else { continue };
                found.push(Crossing {
                    from,
                    to,
                    captain: place.name.clone(),
                    at: place.center,
                    stand: spot.pos,
                    replies: vec![Reply::Word(sail.word.clone()), Reply::Word(self.rules.words.yes.into())],
                    price: sail.price,
                    ashore,
                });
            }
        }
        // Leaving one out may cut another off: until nothing more changes.
        loop {
            let returns = |c: &Crossing| self.fare(&found, c.to, c.from).is_some();
            let kept: Vec<Crossing> = found.iter().filter(|c| returns(c)).cloned().collect();
            if kept.len() == found.len() {
                break;
            }
            found = kept;
        }
        // Only beginners leave for good. They choose their vocation on the way.
        let (Some(from), Some(start)) = (self.beginners, self.rules.beginners) else { return found };
        let Some(npc) = self.places.iter().find(|p| p.name.eq_ignore_ascii_case(start.npc)) else { return found };
        let Some(spot) = npc.spots.first() else { return found };
        // One that nobody gets to on foot sends nobody anywhere.
        if self.region(spot.pos) != self.region(self.cities[from].temple) {
            return found;
        }
        let yes = Reply::Word(self.rules.words.yes.into());
        let mainland = &self.cities[..from];
        for (town, _) in start.towns {
            let Some(to) = mainland.iter().position(|c| c.name.eq_ignore_ascii_case(town)) else { continue };
            found.push(Crossing {
                from,
                to,
                captain: npc.name.clone(),
                at: npc.center,
                stand: spot.pos,
                replies: vec![yes.clone(), Reply::Word(town.to_lowercase()), Reply::Vocation, yes.clone()],
                price: 0,
                ashore: self.cities[to].temple,
            });
        }
        found
    }

    /// What it costs at least to get from one city to another by these boats.
    fn fare(&self, boats: &[Crossing], from: usize, to: usize) -> Option<u32> {
        let mut costs: Vec<Option<u32>> = vec![None; self.cities.len()];
        *costs.get_mut(from)? = Some(0);
        for _ in 0..self.cities.len() {
            for boat in boats {
                let through = costs[boat.from].map(|cost| cost + boat.price);
                if through.is_some_and(|cost| costs[boat.to].is_none_or(|known| cost < known)) {
                    costs[boat.to] = through;
                }
            }
        }
        costs.get(to).copied().flatten()
    }

    pub fn cities(&self) -> &[City] {
        &self.cities
    }

    pub fn beginners(&self) -> Option<usize> {
        self.beginners
    }

    pub fn crossings(&self) -> &[Crossing] {
        &self.crossings
    }

    /// The cheapest boat to take now to get from one city to another, and what
    /// the whole way costs: there may be another boat to take after it.
    pub fn boat(&self, from: usize, to: usize) -> Option<(&Crossing, u32)> {
        let boats = self.crossings.iter().filter(|boat| boat.from == from);
        let whole = |boat: &Crossing| Some(boat.price + self.fare(&self.crossings, boat.to, to)?);
        boats.filter_map(|boat| Some((boat, whole(boat)?))).min_by_key(|(_, cost)| *cost)
    }

    /// The city whose land this is: of those one can walk to from here the
    /// nearest, or simply the nearest.
    pub fn city_index(&self, at: Position) -> Option<usize> {
        let region = self.region(at);
        let elsewhere = |city: &City| region != 0 && self.region(city.temple) != region;
        // Beyond the island the nearest temple may still be its own, across the sea.
        let cities = self.cities.iter().enumerate();
        let cities = cities.filter(|(i, city)| Some(*i) != self.beginners || city.temple.distance(at) <= city.reach);
        cities.min_by_key(|(_, city)| (elsewhere(city), city.temple.distance(at))).map(|(index, _)| index)
    }

    /// Says of a place whether a bot at `from` has business there, or at most so
    /// many tiles outside: whether it lies around the city the bot is in.
    fn around_here(&self, from: Position) -> impl Fn(Position, u32) -> bool {
        let city = self.city_index(from).map(|index| (self.cities[index].temple, self.cities[index].reach));
        move |pos, more| city.is_none_or(|(temple, reach)| temple.distance(pos) <= reach + more)
    }

    /// How many floors from its town's a hunt from here may lead.
    pub fn hunt_floors(&self, from: Position) -> u8 {
        self.city_index(from).map_or(0, |index| self.cities[index].hunt_floors)
    }

    /// How many tiles from here a hunt may lead, and from the town's temple.
    pub fn hunt_reach(&self, from: Position) -> u32 {
        self.city_index(from).map_or(HUNT_TILES, |index| self.cities[index].hunt_reach)
    }

    /// Hunts lead further than other business in town: how much further.
    fn beyond_town(&self, from: Position) -> u32 {
        let further = |city: &City| city.hunt_reach.saturating_sub(city.reach);
        self.city_index(from).map_or(0, |index| further(&self.cities[index]))
    }

    /// The hunting grounds one can walk to from `from`, nearest first, and a little
    /// beyond the land the bots live in: what lives there may be a danger.
    pub fn grounds_from(&self, from: Position) -> Vec<&Ground> {
        let region = self.region(from);
        let around_here = self.around_here(from);
        let beyond = self.beyond_town(from) + BEYOND_HOME_TILES;
        let mut found: Vec<&Ground> = self
            .grounds
            .iter()
            .filter(|g| region != 0 && g.region == region)
            .filter(|g| around_here(g.center, beyond))
            .collect();
        found.sort_by_key(|g| (g.center.z != from.z, g.center.distance(from)));
        found
    }

    /// The kinds of monster (in small letters) that start out so close to this way
    /// that they notice who walks it, and how strong one must be to meet one of
    /// each: `None` when the server's files do not say what it does.
    pub fn met_on(&self, way: &[Position], sees: u32) -> BTreeMap<&str, Option<&Fits>> {
        let mut met = BTreeMap::new();
        for at in way {
            let (x, y, z) = lair_square(*at);
            for (x, y) in (0..9).map(|i| ((x + i % 3).wrapping_sub(1), (y + i / 3).wrapping_sub(1))) {
                let near = self.lairs.get(&(x, y, z)).into_iter().flatten();
                for (_, kind) in near.filter(|(home, _)| home.distance(*at) <= sees.min(LAIR_SQUARE.into())) {
                    let (name, fits) = &self.kinds[usize::from(*kind)];
                    met.insert(name.as_str(), fits.as_ref().map(|(_, fits)| fits));
                }
            }
        }
        met
    }

    /// How strong one must be to meet a monster of this kind, if it lives on the map and
    /// the server's files say what it does.
    pub fn kind_fits(&self, name: &str) -> Option<&Fits> {
        self.kind(name).map(|(_, fits)| fits)
    }

    /// The same for all of these at once, equal names side by side.
    pub fn all_fit(&self, names: &[&str]) -> Option<Fits> {
        let kinds = names.chunk_by(|a, b| a == b);
        let foes: Option<Vec<_>> = kinds.map(|same| Some((self.kind(same[0])?.0, same.len() as u32))).collect();
        Some(Fits::of(&foes?, self.rules.fighters))
    }

    fn kind(&self, name: &str) -> Option<&(danger::Foe, Fits)> {
        self.kinds.iter().find(|(kind, _)| kind.eq_ignore_ascii_case(name))?.1.as_ref()
    }

    /// The hunting grounds in the land the bots live in, nearest first.
    pub fn grounds_at_home(&self, from: Position) -> Vec<&Ground> {
        let mut grounds = self.grounds_from(from);
        let (around_here, beyond) = (self.around_here(from), self.beyond_town(from));
        grounds.retain(|ground| around_here(ground.center, beyond));
        grounds
    }

    /// The tiles to walk over from `from` to within `near` of `to`, `from` not
    /// included. Where the way changes floors, the tile next to the passage is
    /// followed by the one where it comes out. `None` when the map has no way. Different values of `whim` give
    /// slightly different ways of about the same length: which side of the street,
    /// which of two alleys.
    pub fn route(&self, from: Position, to: Position, near: u32, whim: u64) -> Option<Vec<Position>> {
        self.route_fearing(from, to, near, whim, &[])
    }

    /// A route that keeps out of reach of `fears` (a tile and how far from it)
    /// wherever there is another way.
    pub fn route_fearing(
        &self,
        from: Position,
        to: Position,
        near: u32,
        whim: u64,
        fears: &[(Position, u32)],
    ) -> Option<Vec<Position>> {
        let mut points = Vec::new();
        self.follow(from, to, near, |at, end, reach, landing| {
            points.extend(self.stretch(at, end, reach, whim, &fears_on_floor(fears, at.z))?);
            points.extend(landing);
            Some(())
        })?;
        Some(points)
    }

    /// Walk up to each passage, on from its landing, then to the destination.
    fn follow(
        &self,
        from: Position,
        to: Position,
        near: u32,
        mut walk: impl FnMut(Position, Position, u32, Option<Position>) -> Option<()>,
    ) -> Option<()> {
        if near == 0 {
            let region = self.region(from);
            if region == 0 || region != self.region(to) {
                return None;
            }
        }
        let mut at = from;
        for _ in 0..MAX_FLOORS_ON_A_ROUTE {
            match self.way(at, to, near, &[]) {
                Way::Here => return walk(at, to, near, None),
                Way::Through(link) => {
                    walk(at, link.at, 1, Some(link.to))?;
                    at = link.to;
                }
                Way::None => return None,
            }
        }
        None
    }

    /// A route that stays on one floor.
    fn stretch(
        &self,
        from: Position,
        to: Position,
        near: u32,
        whim: u64,
        feared: &impl Fn(Position) -> bool,
    ) -> Option<Vec<Position>> {
        let wild = self.through_the_wild(from, to);
        let extra = |p| self.dislike(p, wild, whim, feared).map(|(cost, _)| cost);
        let diagonal = self.rules.walking.diagonal_steps;
        let steps = find_path_by(from, to, near, ROUTE_SEARCH_NODES, diagonal, extra)?;
        let mut at = from;
        Some(steps.into_iter().filter_map(|dir| at.step(dir).inspect(|next| at = *next)).collect())
    }

    /// There is no penalty for wild land when the walk starts or ends there.
    fn through_the_wild(&self, from: Position, to: Position) -> bool {
        self.is_wild(from) || self.is_wild(to)
    }

    /// Extra cost of stepping on a walkable tile, and whether it is feared.
    fn dislike(
        &self,
        p: Position,
        through_the_wild: bool,
        whim: u64,
        feared: &impl Fn(Position) -> bool,
    ) -> Option<(u32, bool)> {
        let flags = self.flags(p);
        if flags & bit::WALK == 0 {
            return None;
        }
        // Less than half a step per tile, so a whim never makes a real detour.
        let mixed = (u64::from(p.x) << 32 | u64::from(p.y) << 8 | u64::from(p.z)) ^ whim;
        let whim = (mixed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 61) as u32 % 5;
        let wild = !through_the_wild && flags & bit::WILD != 0;
        let extra = if wild { WILD_COST * STRAIGHT_COST } else { 0 };
        let feared = feared(p);
        Some((whim + extra + if feared { FEAR_COST * STRAIGHT_COST } else { 0 }, feared))
    }

    /// Ask about several grounds in turn. Walks from the same landing can share
    /// a search when they count wild tiles the same way.
    pub(crate) fn clear_ways<'a>(
        &'a self,
        from: Position,
        fears: &'a [(Position, u32)],
    ) -> impl FnMut(&Ground) -> bool + 'a {
        let mut searches = MapTable::default();
        // The start itself is never part of the walk.
        let can_end =
            move |at, end, reach| around(end, reach).any(|p| p == at || (self.walkable(p) && !feared(fears, p)));
        move |ground| {
            let (to, near) = (ground.center, ground.radius.min(3));
            if !can_end(from, to, near) {
                return false;
            }
            self.follow(from, to, near, |at, end, reach, landing| {
                if at.z != end.z || landing.is_some_and(|p| feared(fears, p) || !can_end(at, end, reach)) {
                    return None;
                }
                let wild = self.through_the_wild(at, end);
                let search = searches.entry((at, wild)).or_insert_with(|| self.clear_stretches(at, wild, fears));
                search(end, reach).then_some(())
            })
            .is_some()
        }
    }

    /// Dijkstra on one floor, resumed as each destination is asked for.
    fn clear_stretches<'a>(
        &'a self,
        from: Position,
        wild: bool,
        fears: &'a [(Position, u32)],
    ) -> impl FnMut(Position, u32) -> bool + 'a {
        struct Tile {
            extra: u32,
            feared: bool,
            cost: u32,
            // None when equally cheap ways here disagree about safety.
            clear: Option<bool>,
            settled: bool,
        }
        let start = Tile { extra: 0, feared: false, cost: 0, clear: Some(true), settled: false };
        let mut best = MapTable::default();
        best.insert(from, Some(start));
        let mut open = BinaryHeap::from([Reverse((0u32, from))]);
        let mut visited = 0;
        let mut clear_until = 0;
        let mut checked = MapTable::default();
        let feared = fears_on_floor(fears, from.z);
        let diagonal = self.rules.walking.diagonal_steps * STRAIGHT_COST;
        move |to, near| {
            // Only the search aimed at this destination can break a tie between
            // safe and unsafe paths, or say whether it fits its own tile budget.
            let mut check = || {
                *checked.entry((to, near)).or_insert_with(|| {
                    self.stretch(from, to, near, 0, &feared).is_some_and(|way| way.iter().all(|p| !feared(*p)))
                })
            };
            // Within reach, both searches take the cheapest tile, then the first in position order.
            let reached = around(to, near).filter_map(|p| {
                let tile = best.get(&p)?.as_ref()?;
                tile.settled.then_some((tile.cost, p, tile.clear))
            });
            if let Some((_, _, clear)) = reached.min() {
                return clear.unwrap_or_else(check);
            }
            while let Some(&Reverse((cost, pos))) = open.peek() {
                // Every cheapest clear way continues from a clear way in the queue.
                if cost > clear_until {
                    return false;
                }
                if visited > ROUTE_SEARCH_NODES {
                    return check();
                }
                open.pop();
                let tile = best.get_mut(&pos).and_then(Option::as_mut).expect("a queued tile is walkable");
                if tile.cost < cost {
                    continue;
                }
                tile.settled = true;
                let clear = tile.clear;
                visited += 1;
                for dir in Direction::ALL {
                    let Some(next) = pos.step(dir) else { continue };
                    let tile = best.entry(next).or_insert_with(|| {
                        let (extra, feared) = self.dislike(next, wild, 0, &feared)?;
                        Some(Tile { extra, feared, cost: u32::MAX, clear: None, settled: false })
                    });
                    let Some(tile) = tile else { continue };
                    let cost = cost + if dir.is_diagonal() { diagonal } else { STRAIGHT_COST } + tile.extra;
                    let safe = if tile.feared { Some(false) } else { clear };
                    if cost < tile.cost {
                        tile.cost = cost;
                        tile.clear = safe;
                        open.push(Reverse((cost, next)));
                    } else if cost == tile.cost && tile.clear != safe {
                        tile.clear = None;
                    }
                    if cost == tile.cost && safe != Some(false) {
                        clear_until = clear_until.max(cost);
                    }
                }
                if pos.distance(to) <= near {
                    return clear.unwrap_or_else(check);
                }
            }
            false
        }
    }

    pub fn in_town(&self, at: Position) -> bool {
        self.city_index(at).is_some_and(|i| {
            let city = &self.cities[i];
            city.temple.distance(at) <= city.reach && self.region(city.temple) == self.region(at)
        })
    }

    /// The places of one kind that can be walked to from `from`, nearest first.
    pub fn places_of(&self, kind: PlaceKind, from: Position) -> Vec<&Place> {
        let region = self.region(from);
        let around_here = self.around_here(from);
        let mut found: Vec<&Place> = self
            .places
            .iter()
            .filter(|p| p.kind == kind && p.region == region && region != 0)
            .filter(|p| around_here(p.center, 0))
            .collect();
        found.sort_by_key(|p| (p.center.distance(from), p.center));
        found
    }

    /// A fair place to stop between `min` and `max` tiles from `around`, reachable
    /// on foot from it.
    pub fn random_standable(&self, around: Position, min: u32, max: u32, rng: &mut Rng) -> Option<Position> {
        let region = self.region(around);
        let reach = i64::from(max.min(200));
        (0..60).find_map(|_| {
            let pos = around.offset(rng.int(-reach, reach) as i32, rng.int(-reach, reach) as i32)?;
            let far_enough = pos.distance(around) >= min;
            let good = region != 0 && self.region(pos) == region && self.standable(pos) && !self.is_wild(pos);
            (far_enough && good).then_some(pos)
        })
    }

    /// Somewhere to walk to within `reach` of `center`, on the same land.
    pub fn roam_point(&self, center: Position, reach: u32, rng: &mut Rng) -> Option<Position> {
        let (region, reach) = (self.region(center), i64::from(reach.clamp(1, 30)));
        (0..40).find_map(|_| {
            let pos = center.offset(rng.int(-reach, reach) as i32, rng.int(-reach, reach) as i32)?;
            (region != 0 && self.region(pos) == region && !self.is_safe(pos)).then_some(pos)
        })
    }

    /// The nearest place of a town from `from`: a temple one can walk to.
    pub fn home(&self, from: Position) -> Option<Position> {
        self.places_of(PlaceKind::Temple, from).first().map(|temple| temple.center)
    }

    /// The nearest place to stand in a protection zone, in a depot or a temple, that
    /// is not `taken`.
    pub fn shelter(&self, from: Position, taken: impl Fn(Position) -> bool) -> Option<Position> {
        let places = [PlaceKind::Depot, PlaceKind::Temple].into_iter().flat_map(|kind| self.places_of(kind, from));
        let spots = places.flat_map(|place| place.spots.iter().map(|spot| spot.pos));
        let free = spots.filter(|pos| self.is_safe(*pos) && !taken(*pos));
        free.min_by_key(|pos| (walking_distance(from, *pos), *pos))
    }

    /// The town whose surroundings this is, whatever the floor: the one with the
    /// nearest temple, if that is not too far to be said.
    pub fn area(&self, at: Position) -> Option<&str> {
        let temples = self.places.iter().filter(|p| p.kind == PlaceKind::Temple);
        let near = temples.filter(|p| p.center.distance(at) <= AREA_TILES);
        near.min_by_key(|p| p.center.distance(at)).map(|p| p.name.as_str())
    }

    /// The floors one can walk on somewhere, from the highest to the deepest.
    pub fn floors(&self) -> std::collections::BTreeSet<u8> {
        self.chunks.keys().map(|(_, _, z)| *z).collect()
    }

    /// The same for the same map, and another one when its places, its land or
    /// its hunting grounds change.
    pub fn fingerprint(&self) -> String {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        self.region_sizes.hash(&mut hasher);
        for place in &self.places {
            (&place.name, place.kind, place.center).hash(&mut hasher);
        }
        for ground in &self.grounds {
            ground.center.hash(&mut hasher);
        }
        format!("{:016x}", hasher.finish())
    }

    /// What `otbot knowledge` prints.
    pub fn summary(&self) -> String {
        let positions = self.walk_positions();
        let walkable = positions.len();
        let wild = positions.iter().filter(|p| self.is_wild(**p)).count();
        let mut out = format!(
            "{walkable} walkable tiles in {} connected areas ({wild} of them near monsters), {} places, \
             {} ways between floors\n",
            self.region_sizes.len().saturating_sub(1),
            self.places.len(),
            self.links().count()
        );
        for place in &self.places {
            let c = place.center;
            let wild = place.spots.iter().filter(|s| self.is_wild(s.pos)).count();
            out += &format!(
                "  {:6} {:24} at {},{},{}  {} spot(s){}, area of {} tiles\n",
                place.kind.name(),
                place.name,
                c.x,
                c.y,
                c.z,
                place.spots.len(),
                if wild > 0 { format!(" ({wild} near monsters)") } else { String::new() },
                self.region_size(place.region)
            );
        }
        let unknown = self.grounds.iter().filter(|g| g.threat.is_none()).count();
        let by_level = |spells: &[Spell]| {
            let mut spells: Vec<Spell> = spells.to_vec();
            spells.sort_by_key(|s| (s.level, s.mana));
            spells
        };
        let line = |spell: &Spell| {
            let who = if spell.vocations.is_empty() { "anyone".to_string() } else { spell.vocations.join(", ") };
            format!("  {:22} level {:<4} {:>4} mana  {who}", spell.words, spell.level, spell.mana)
        };
        let (healing, strikes) = (by_level(&self.healing), by_level(&self.strikes));
        out += &format!(
            "{} kinds of monster, {} spells, {} of them to heal oneself:\n",
            self.beasts.len(),
            self.spell_words.len(),
            healing.len()
        );
        for spell in &healing {
            out += &format!("{}\n", line(spell));
        }
        out += &format!("{} spells to fight with:\n", strikes.len());
        for spell in &strikes {
            let how =
                if spell.strikes_around() { "all around".into() } else { format!("within {}", spell.range.max(1)) };
            out += &format!("{}  ({how})\n", line(spell));
        }
        out += &format!("{} things to eat\n", self.foods.len());
        let mut shops: Vec<(&String, &Vec<Ware>)> = self.wares.iter().collect();
        shops.sort_by_key(|(npc, _)| npc.as_str());
        for (npc, wares) in shops {
            let (sells, buys) =
                (wares.iter().filter(|w| w.charges > 0).count(), wares.iter().filter(|w| w.pays > 0).count());
            out += &format!("  shop {npc}: sells {sells} things, buys {buys}\n");
        }
        out += &format!(
            "{} hunting grounds ({unknown} with monsters the server's files do not describe)\n",
            self.grounds.len()
        );
        for temple in self.places.iter().filter(|p| p.kind == PlaceKind::Temple) {
            let grounds = self.grounds_from(temple.center);
            out += &format!("  on foot from the temple of {}: {}\n", temple.name, grounds.len());
            for ground in grounds {
                let c = ground.center;
                let prey = ground.prey();
                let threat = match &ground.threat {
                    Some(t) => format!(
                        "up to {} hp, hits up to {}, {:.1} damage a second{}{}",
                        t.health,
                        t.worst_hit,
                        t.damage_per_second,
                        if t.ranged { ", from afar" } else { "" },
                        if t.lingering { ", lingering" } else { "" }
                    ),
                    None => "unknown monsters".to_string(),
                };
                out += &format!(
                    "    {:4} tiles away at {},{},{}: {} ({threat}; {} exp and {:.0} gold each)\n",
                    c.distance(temple.center),
                    c.x,
                    c.y,
                    c.z,
                    ground.describe(),
                    prey.experience,
                    prey.pay
                );
            }
        }
        out
    }
}

/// The squares by which the monsters' homes are looked up are this wide.
const LAIR_SQUARE: u16 = 8;

fn lair_square(at: Position) -> (u16, u16, u8) {
    (at.x / LAIR_SQUARE, at.y / LAIR_SQUARE, at.z)
}

/// Every tile at most `radius` from `center` on its floor.
fn around(center: Position, radius: u32) -> impl Iterator<Item = Position> {
    let r = radius.min(100) as i32;
    (-r..=r).flat_map(move |dy| (-r..=r).map(move |dx| (dx, dy))).filter_map(move |(dx, dy)| {
        let x = u16::try_from(i32::from(center.x) + dx).ok()?;
        let y = u16::try_from(i32::from(center.y) + dy).ok()?;
        Some(Position::new(x, y, center.z))
    })
}

fn middle(spots: &[Spot], sight: &Sight) -> Position {
    let n = spots.len().max(1) as u32;
    let (x, y) = spots.iter().fold((0u32, 0u32), |(x, y), s| (x + u32::from(s.pos.x), y + u32::from(s.pos.y)));
    Position::new((x / n) as u16, (y / n) as u16, spots.first().map_or(sight.surface_floor, |s| s.pos.z))
}

/// How long a spot stays taken after its holder chose another one.
const LEAVING_GRACE: Duration = Duration::from_secs(15);

/// Who stands where: bots of one program do not pick the same spot. A claim ends
/// when its owner lets go, and by itself after a while, so that a bot that crashed
/// or wandered off never keeps a spot for ever.
#[derive(Default)]
pub struct Claims {
    taken: HashMap<Position, (u32, Instant)>,
    /// Who hunts where, or is on the way there: the one, or the leader, how many they are,
    /// and until when that holds. Any number can hunt on the same ground.
    hunting: HashMap<u32, (Position, usize, Instant)>,
    /// Who keeps away from where, and until when: a real player asked them to.
    kept_away_from: Vec<(Position, u32, Instant)>,
    /// Who found no way to where, and until when they do not try again.
    no_way: Vec<(Position, u32, Instant)>,
}

impl Claims {
    pub fn is_free(&self, pos: Position, owner: u32) -> bool {
        self.taken.get(&pos).is_none_or(|(by, until)| *by == owner || *until <= Instant::now())
    }

    /// Takes the spot for `owner`. What it held before stays its own for a moment
    /// longer: it is still standing there while it turns to go.
    pub fn claim(&mut self, pos: Position, owner: u32, hold: Duration) -> bool {
        if !self.is_free(pos, owner) {
            return false;
        }
        let now = Instant::now();
        self.taken.retain(|_, (_, until)| *until > now);
        for (by, until) in self.taken.values_mut() {
            if *by == owner {
                *until = (*until).min(now + LEAVING_GRACE);
            }
        }
        self.taken.insert(pos, (owner, now + hold));
        true
    }

    /// How many others hold a spot within `tiles` of this place.
    pub fn others_near(&self, center: Position, tiles: u32, owner: u32) -> usize {
        let now = Instant::now();
        let near = |pos: &Position| pos.z == center.z && pos.distance(center) <= tiles;
        let mut owners: Vec<u32> = self
            .taken
            .iter()
            .filter(|(pos, (by, until))| *by != owner && *until > now && near(pos))
            .map(|(_, v)| v.0)
            .collect();
        owners.sort_unstable();
        owners.dedup();
        owners.len()
    }

    /// `owner` hunts here, or is on its way, with so many all told. It hunts nowhere else.
    pub fn hunts_at(&mut self, center: Position, owner: u32, heads: usize, hold: Duration) {
        self.hunting.insert(owner, (center, heads, Instant::now() + hold));
    }

    pub fn hunts_no_more(&mut self, owner: u32) {
        self.hunting.remove(&owner);
    }

    /// Where `owner` hunts.
    pub fn hunts_where(&self, owner: u32) -> Option<Position> {
        self.hunting.get(&owner).filter(|(.., until)| *until > Instant::now()).map(|(center, ..)| *center)
    }

    /// How many others hunt within `tiles` of this place.
    pub fn hunters_near(&self, center: Position, tiles: u32, owner: u32) -> usize {
        let now = Instant::now();
        let near = |pos: &Position| pos.z == center.z && pos.distance(center) <= tiles;
        let others = self.hunting.iter().filter(|(by, (at, _, until))| **by != owner && *until > now && near(at));
        others.map(|(_, (_, heads, _))| heads).sum()
    }

    /// `owner` found no way here just now: it does not try again for that long.
    pub fn found_no_way_to(&mut self, here: Position, owner: u32, hold: Duration) {
        let now = Instant::now();
        self.no_way.retain(|(pos, by, until)| *until > now && (*pos, *by) != (here, owner));
        self.no_way.push((here, owner, now + hold));
    }

    pub fn has_no_way_to(&self, here: Position, owner: u32) -> bool {
        self.no_way.iter().any(|(pos, by, until)| (*pos, *by) == (here, owner) && *until > Instant::now())
    }

    /// A real player asked `owner` to leave this place: it does not come here for that long.
    pub fn keep_away_from(&mut self, here: Position, owner: u32, hold: Duration) {
        let now = Instant::now();
        self.kept_away_from.retain(|(pos, by, until)| *until > now && (*pos, *by) != (here, owner));
        self.kept_away_from.push((here, owner, now + hold));
    }

    pub fn keeps_away_from(&self, center: Position, tiles: u32, owner: u32) -> bool {
        self.keeps_away_but_for(None, center, tiles, owner)
    }

    /// The same, with one place that does not count.
    pub fn keeps_away_but_for(&self, one: Option<Position>, center: Position, tiles: u32, owner: u32) -> bool {
        let near = |pos: Position| Some(pos) != one && pos.z == center.z && pos.distance(center) <= tiles;
        self.kept_away_from.iter().any(|(pos, by, until)| *by == owner && *until > Instant::now() && near(*pos))
    }

    /// Lets go of its spot. Where it hunts is another matter.
    pub fn release(&mut self, owner: u32) {
        self.taken.retain(|_, (by, until)| *by != owner && *until > Instant::now());
    }

    /// The spot `owner` holds: the one it is going to, when it is leaving another.
    pub fn held_by(&self, owner: u32) -> Option<Position> {
        let now = Instant::now();
        let own = self.taken.iter().filter(|(_, (by, until))| *by == owner && *until > now);
        own.max_by_key(|(_, (_, until))| *until).map(|(pos, _)| *pos)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ot_data::map::{MapItem, MapTile};
    use ot_data::ItemType;

    const GROUND: u16 = 100;
    const WALL: u16 = 200;
    const LOCKER: u16 = 300;
    const DOOR: u16 = 400;
    const STAIRS: u16 = 500;
    const STAIRS_UP: u16 = 501;
    const HOLE: u16 = 502;
    pub(crate) const LADDER: u16 = 503;
    const GRATE: u16 = 504;

    pub(crate) const SHUT_DOOR: u16 = 505;
    const LOCKED_DOOR: u16 = 506;
    const OPEN_DOOR: u16 = 507;
    const OLD_BONES: u16 = 508;

    pub(crate) fn passages() -> Passages {
        Passages { up: vec![LADDER], down: vec![GRATE], doors: vec![SHUT_DOOR], open_doors: vec![OPEN_DOOR] }
    }

    pub(crate) fn item_types() -> ItemTypes {
        let solid = flag::BLOCK_SOLID | flag::BLOCK_PATHFIND;
        ItemTypes::from_types([
            ItemType { id: GROUND, group: ItemGroup::Ground, speed: 150, ..ItemType::default() },
            ItemType { id: WALL, flags: solid, ..ItemType::default() },
            ItemType { id: LOCKER, flags: solid, kind: ItemKind::Depot, ..ItemType::default() },
            ItemType { id: DOOR, kind: ItemKind::Door, ..ItemType::default() },
            ItemType { id: STAIRS, group: ItemGroup::Ground, floor_change: true, ..ItemType::default() },
            ItemType {
                id: STAIRS_UP,
                group: ItemGroup::Ground,
                floor_change: true,
                floor: floor::NORTH,
                ..ItemType::default()
            },
            ItemType {
                id: HOLE,
                group: ItemGroup::Ground,
                floor_change: true,
                floor: floor::DOWN,
                ..ItemType::default()
            },
            ItemType { id: LADDER, ..ItemType::default() },
            ItemType { id: GRATE, ..ItemType::default() },
            ItemType { id: OLD_BONES, group: ItemGroup::Container, ..ItemType::default() },
            ItemType { id: SHUT_DOOR, flags: solid, kind: ItemKind::Door, ..ItemType::default() },
            ItemType { id: LOCKED_DOOR, flags: solid, kind: ItemKind::Door, ..ItemType::default() },
            ItemType { id: OPEN_DOOR, kind: ItemKind::Door, ..ItemType::default() },
        ])
    }

    /// Draws a map: `#` wall, `.` street, `:` protection zone, `T` temple, `L` depot
    /// locker, `d` open door, `>` stairs that lead nowhere, `N` an NPC standing on its
    /// own tile, `^` stairs up to the north, `v` a hole or the top of stairs, `H` a
    /// ladder, `G` a grate, `D` a closed door that anyone can open, `K` a locked one,
    /// `o` such a door standing open, `h` the floor of somebody's house, `W` stairs up
    /// with a wall built over them. The top left corner is 100,100 on floor 7.
    pub(crate) fn town(rows: &[&str]) -> (Map, Vec<Spawn>) {
        let mut map = Map::default();
        let mut spawns = Vec::new();
        draw(&mut map, &mut spawns, 7, rows);
        (map, spawns)
    }

    /// The same for a house of several floors.
    pub(crate) fn storeys(floors: &[(u8, &[&str])]) -> Knowledge {
        let mut map = Map::default();
        let mut spawns = Vec::new();
        for (z, rows) in floors {
            draw(&mut map, &mut spawns, *z, rows);
        }
        let rules = crate::profile::rules();
        Knowledge::build(map, &item_types(), &spawns, &Monsters::default(), &passages(), rules, |_| Some("sell".into()))
    }

    fn spawn(name: &str, pos: ot_data::map::Xyz, is_npc: bool, radius: u16) -> Spawn {
        Spawn { name: name.into(), is_npc, pos, radius, respawn_seconds: None }
    }

    fn draw(map: &mut Map, spawns: &mut Vec<Spawn>, z: u8, rows: &[&str]) {
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                let xyz = (100 + x as u16, 100 + y as u16, z);
                let mut tile = MapTile { items: vec![MapItem::new(GROUND)], ..MapTile::default() };
                match c {
                    '#' => tile.items.push(MapItem::new(WALL)),
                    'L' => tile.items.push(MapItem { id: LOCKER, depot_id: Some(1), ..MapItem::default() }),
                    'd' => tile.items.push(MapItem::new(DOOR)),
                    '>' => tile.items = vec![MapItem::new(STAIRS)],
                    '^' => tile.items = vec![MapItem::new(STAIRS_UP)],
                    'v' => tile.items = vec![MapItem::new(HOLE)],
                    'H' => tile.items.push(MapItem::new(LADDER)),
                    'G' => tile.items.push(MapItem::new(GRATE)),
                    'D' => tile.items.push(MapItem::new(SHUT_DOOR)),
                    'K' => tile.items.push(MapItem::new(LOCKED_DOOR)),
                    'o' => tile.items.push(MapItem::new(OPEN_DOOR)),
                    'W' => tile.items = vec![MapItem::new(STAIRS_UP), MapItem::new(WALL)],
                    'h' => tile.house_id = 5,
                    ':' => tile.flags = tile_flag::PROTECTION_ZONE,
                    'T' => {
                        tile.flags = tile_flag::PROTECTION_ZONE;
                        map.towns.push(Town { id: 1, name: "Testville".into(), temple: xyz });
                    }
                    'N' => spawns.push(spawn("Rashid", xyz, true, 1)),
                    'B' => spawns.push(spawn("Banker", xyz, true, 0)),
                    'g' => spawns.push(spawn("Guild Banker", xyz, true, 0)),
                    's' | 'r' | 'x' => {
                        let name = match c {
                            's' => "Snake",
                            'r' => "Rat",
                            _ => "Mystery Beast",
                        };
                        spawns.push(spawn(name, xyz, false, 3));
                    }
                    _ => {}
                }
                map.tiles.insert(xyz, tile);
            }
        }
    }

    #[test]
    fn a_body_that_is_part_of_the_scenery_is_known_as_such() {
        let (mut map, spawns) = town(&["...."]);
        let mut items = item_types();
        items.set_name(OLD_BONES, "dead human");
        let mut tile = MapTile { items: vec![MapItem::new(GROUND)], ..MapTile::default() };
        tile.items.push(MapItem::new(OLD_BONES));
        map.tiles.insert((102, 100, 7), tile);
        let (rules, none) = (crate::profile::rules(), Monsters::default());
        let know = Knowledge::build(map, &items, &spawns, &none, &passages(), rules, |_| None);
        assert!(know.is_placed(Position::new(102, 100, 7), OLD_BONES));
        assert!(!know.is_placed(Position::new(101, 100, 7), OLD_BONES));
        assert!(!know.is_placed(Position::new(102, 100, 7), GROUND));
    }

    pub(crate) fn knowledge(rows: &[&str]) -> Knowledge {
        knowledge_with(rows, &Monsters::default())
    }

    /// `s` in a row is a snake, `r` a rat, `x` something the files do not describe.
    pub(crate) fn knowledge_with(rows: &[&str], monsters: &Monsters) -> Knowledge {
        let (map, spawns) = town(rows);
        // Both bankers come from the folder of bank NPCs, as on a real server.
        let kind = |name: &str| Some(if name.ends_with("Banker") { "bank" } else { "sell" }.to_string());
        Knowledge::build(map, &item_types(), &spawns, monsters, &passages(), crate::profile::rules(), kind)
    }

    fn at(x: u16, y: u16) -> Position {
        Position::new(100 + x, 100 + y, 7)
    }

    /// A house: stairs from the ground floor to the north room upstairs, a ladder to
    /// the south room with a grate back down, and a pit nobody climbs out of.
    pub(crate) const HOUSE: [(u8, &[&str]); 3] = [
        (7, &["#########", "#.......#", "#...^...#", "#.......#", "#.H...v.#", "#.......#", "#########"]),
        (6, &["#########", "#.......#", "#...v...#", "#########", "#.G.....#", "#.......#", "#########"]),
        (8, &["#########", "#########", "#########", "#####...#", "#####...#", "#####...#", "#########"]),
    ];

    pub(crate) fn on(x: u16, y: u16, z: u8) -> Position {
        Position::new(100 + x, 100 + y, z)
    }

    #[test]
    fn a_clear_detour_counts_only_when_the_walker_takes_it() {
        let mut k = knowledge(&["...............", ".#############.", "..............."]);
        for x in 0..=14 {
            k.set_flags(at(x, 2), bit::WILD);
        }
        let from = at(0, 0);
        let fears = [(from, 0), (at(7, 0), 0)];
        let mut ground = knowledge(&["s"]).grounds.pop().unwrap();
        let mut clear = k.clear_ways(from, &fears);
        ground.center = at(14, 0);
        assert!(!clear(&ground), "the long wild road costs more than passing one danger");
        ground.center = at(14, 2);
        assert!(clear(&ground), "going into the wild anyway, it takes the safe road");
    }

    #[test]
    fn clear_ways_agree_with_walking_each_route() {
        let mut rng = Rng::seeded(71);
        let mut ground = knowledge(&["s"]).grounds.pop().unwrap();
        let point = |rng: &mut Rng| on(rng.index(12) as u16, rng.index(12) as u16, rng.int(6, 8) as u8);
        for map in 0..64 {
            let mut k = Knowledge::default();
            for z in 6..=8 {
                for y in 0..12 {
                    for x in 0..12 {
                        if rng.chance(0.7) {
                            let wild = if rng.chance(0.3) { bit::WILD } else { 0 };
                            k.set_flags(on(x, y, z), bit::WALK | bit::OPEN | wild);
                        }
                    }
                }
            }
            let mut climbs = Vec::new();
            for (x, z) in [(1, 6), (9, 6), (3, 7), (7, 7)] {
                let y = rng.int(1, 9) as u16;
                let (top, foot) = (on(x, y, z), on(x, y, z + 1));
                for p in [top, on(x, y + 1, z), foot] {
                    k.set_flags(p, bit::WALK | bit::OPEN);
                }
                climbs.extend([(top, GRATE, false), (foot, LADDER, true)]);
            }
            let from = point(&mut rng);
            k.set_flags(from, bit::WALK);
            let sizes = k.find_patches();
            k.find_links(&HashMap::new(), &HashSet::new(), climbs);
            k.find_lands(&sizes);
            let mut fears: Vec<_> = (0..8).map(|_| (point(&mut rng), rng.index(3) as u32)).collect();
            if map % 2 == 0 {
                fears.push((from, 0));
            }
            let mut clear = k.clear_ways(from, &fears);
            for i in 0..40 {
                ground.center = if i == 0 { from } else { point(&mut rng) };
                ground.radius = rng.index(6) as u32;
                let route = k.route_fearing(from, ground.center, ground.radius.min(3), 0, &fears);
                let expected = route.is_some_and(|way| way.iter().all(|p| !feared(&fears, *p)));
                assert_eq!(clear(&ground), expected, "map {map}, from {from} to {ground:?}");
            }
        }
    }

    #[test]
    fn stairs_and_ladders_join_floors_into_one_land_and_a_pit_does_not() {
        let k = storeys(&HOUSE);
        let ground = k.region(on(1, 1, 7));
        assert!(ground != 0);
        assert_eq!(k.region(on(1, 1, 6)), ground, "the stairs lead up and the hole next to them back down");
        assert_eq!(k.region(on(1, 5, 6)), ground, "the ladder leads up and the grate back down");
        assert!(k.region(on(6, 4, 8)) != 0 && k.region(on(6, 4, 8)) != ground, "nobody is sent down a pit");
        let mut links: Vec<Link> = k.links().copied().collect();
        links.sort_by_key(|link| link.at);
        assert_eq!(
            links,
            vec![
                Link { at: on(2, 4, 6), to: on(2, 4, 7), how: Passage::Use(GRATE) },
                Link { at: on(2, 4, 7), to: on(2, 5, 6), how: Passage::Use(LADDER) },
                Link { at: on(4, 2, 6), to: on(4, 3, 7), how: Passage::Step },
                Link { at: on(4, 2, 7), to: on(4, 1, 6), how: Passage::Step },
            ]
        );
        assert!(
            !k.walkable(on(4, 2, 7)) && !k.walkable(on(6, 4, 7)),
            "stairs and pits are not walked over by accident"
        );
        assert!(!k.standable(on(4, 1, 6)) && !k.standable(on(2, 5, 6)), "nobody waits where others come up");
        assert!(k.walkable(on(2, 4, 7)) && !k.standable(on(2, 4, 7)), "nor on a ladder");
    }

    #[test]
    fn the_way_to_another_floor_starts_with_the_right_passage() {
        let k = storeys(&HOUSE);
        let passage = |from, to| match k.way(from, to, 0, &[]) {
            Way::Through(link) => Some(link.at),
            _ => None,
        };
        assert_eq!(k.way(on(1, 1, 7), on(7, 5, 7), 0, &[]), Way::Here);
        assert_eq!(k.way(on(1, 1, 7), on(6, 1, 6), 0, &[on(4, 2, 7)]), Way::None, "the only stairs are closed");
        assert_eq!(passage(on(1, 1, 7), on(6, 1, 6)), Some(on(4, 2, 7)), "the stairs to the north room");
        assert_eq!(passage(on(1, 1, 7), on(6, 5, 6)), Some(on(2, 4, 7)), "the ladder to the south room");
        assert_eq!(passage(on(1, 1, 6), on(6, 5, 6)), Some(on(4, 2, 6)), "down first to get next door");
        assert_eq!(k.way(on(1, 1, 7), on(6, 4, 8), 0, &[]), Way::None);
        assert_eq!(k.route(on(1, 1, 7), on(6, 4, 8), 0, 1), None);

        let route = k.route(on(1, 1, 6), on(6, 5, 6), 0, 1).expect("a way down, across and up again");
        assert_eq!(route.last(), Some(&on(6, 5, 6)));
        let floors: Vec<u8> = route.iter().map(|p| p.z).collect::<Vec<u8>>();
        let mut changes = floors.clone();
        changes.dedup();
        assert_eq!(changes, vec![6, 7, 6]);
        assert!(route.contains(&on(4, 3, 7)) && route.contains(&on(2, 5, 6)), "it comes out where the passages do");
        assert!(route.iter().all(|p| k.walkable(*p)));
    }

    #[test]
    fn a_closed_door_is_a_way_through_unless_locked_or_somebody_elses() {
        let rows = ["#########", "#...#...#", "#...D...#", "#...#...#", "##K###D##", "#...#hhh#", "#########"];
        let k = knowledge(&rows);
        assert!(k.walkable(at(4, 2)) && k.is_door(at(4, 2)) && !k.standable(at(4, 2)));
        assert_eq!(k.region(at(1, 1)), k.region(at(6, 1)), "through the door");
        assert!(!k.walkable(at(2, 4)) && k.region(at(1, 5)) != k.region(at(1, 1)), "a locked door stays a wall");
        assert!(k.is_door(at(6, 4)) && !k.walkable(at(6, 5)), "the door opens, but the house behind is not ours");
        assert!(k.opens(SHUT_DOOR) && !k.opens(LOCKED_DOOR) && !k.opens(OPEN_DOOR));
        let open = knowledge(&["#####", "#.o.#", "#####"]);
        assert!(open.is_door(at(2, 1)), "an open door may be found closed: it is still a door");
        let route = k.route(at(1, 1), at(7, 3), 0, 1).expect("a way through the door");
        assert!(route.contains(&at(4, 2)));
    }

    #[test]
    fn a_way_down_counts_only_if_the_way_back_can_be_entered() {
        // The stairs back up from the cellar have a wall built over them.
        let ground: &[&str] = &["#####", "#...#", "#.v.#", "#...#", "#####"];
        let cellar: &[&str] = &["#####", "#...#", "#...#", "#.W.#", "#####"];
        let k = storeys(&[(7, ground), (8, cellar)]);
        assert!(k.region(on(1, 1, 8)) != 0 && k.region(on(1, 1, 8)) != k.region(on(1, 1, 7)));
        assert_eq!(k.links().count(), 0);
    }

    const TOWN: [&str; 9] = [
        "#####################",
        "#:::::#......#L#L#..#",
        "#:::::#......#.#.#..#",
        "#::T::d.............#",
        "#:::::#......####...#",
        "#:::::#......#N##.>.#",
        "#######......####...#",
        "#...................#",
        "#####################",
    ];

    #[test]
    fn knows_where_one_can_walk_and_where_not_to_stop() {
        let k = knowledge(&TOWN);
        assert!(k.walkable(at(8, 3)) && k.standable(at(8, 4)));
        assert!(!k.walkable(at(0, 0)) && !k.walkable(at(14, 1)), "walls and lockers");
        assert!(!k.walkable(at(18, 5)), "stairs are not walked over by accident");
        assert!(!k.standable(at(18, 4)) && !k.standable(at(17, 5)), "the foot of the stairs stays free");
        assert!(k.walkable(at(6, 3)) && !k.standable(at(6, 3)), "an open door is walked through, not stood in");
        assert!(!k.standable(at(5, 3)) && !k.standable(at(7, 3)), "nor does anyone wait right at a door");
        assert!(k.walkable(at(3, 7)) && !k.standable(at(3, 7)), "a passage one tile wide with a way on");
        assert!(k.standable(at(14, 2)), "a depot booth is a dead end: standing there blocks nobody");
        assert!(k.is_safe(at(2, 2)) && !k.is_safe(at(8, 2)));
        assert_eq!(k.region(at(1, 1)), k.region(at(19, 7)));
        assert_eq!(k.region(at(0, 0)), 0);
    }

    #[test]
    fn a_place_belongs_to_the_town_with_the_nearest_temple_unless_that_is_far() {
        let rows = ["#########", "#:::::..#", "#::T::..#", "#########"];
        let knowledge = knowledge(&rows);
        let temple = knowledge.places.iter().find(|p| p.kind == PlaceKind::Temple).unwrap().center;
        let below = Position::new(temple.x + 40, temple.y, temple.z + 2);
        assert_eq!(knowledge.area(below), Some("Testville"));
        assert_eq!(knowledge.area(Position::new(temple.x + 251, temple.y, temple.z)), None);
    }

    #[test]
    fn finds_the_places_of_a_town_and_spots_to_stand_on() {
        let k = knowledge(&TOWN);
        let from = at(10, 7);
        let temple = k.places_of(PlaceKind::Temple, from)[0];
        assert_eq!((temple.name.as_str(), temple.center), ("Testville", at(3, 3)));
        assert!(temple.spots.iter().all(|s| s.pos.distance(at(3, 3)) >= 2 && k.is_safe(s.pos)));
        assert!(!temple.spots.is_empty());
        let depot = k.places_of(PlaceKind::Depot, from)[0];
        let booths: Vec<_> = depot.spots.iter().map(|s| (s.pos, s.face)).collect();
        assert_eq!(booths, vec![(at(14, 2), Some(Direction::North)), (at(16, 2), Some(Direction::North))]);
        assert_eq!(depot.name, "Testville");
        let shop = k.places_of(PlaceKind::Shop, from)[0];
        assert_eq!(shop.name, "Rashid");
        // Customers stand in the street, not in the nook the NPC lives in.
        assert!(shop.spots.iter().all(|s| k.region(s.pos) == k.region(from)));
        assert!(shop.spots.len() <= NPC_SPOTS && !shop.spots.is_empty());
        assert!(k.places_of(PlaceKind::Bank, from).is_empty());
        assert!(k.summary().contains("depot  Testville"));
    }

    #[test]
    fn finds_routes_and_random_places_to_stop() {
        let k = knowledge(&TOWN);
        let route = k.route(at(3, 4), at(14, 2), 0, 1).unwrap();
        assert_eq!(route.last(), Some(&at(14, 2)));
        assert!(route.contains(&at(6, 3)), "the only way out of the temple is its door");
        assert!(route.windows(2).all(|w| w[0].distance(w[1]) == 1));
        assert_eq!(k.route(at(3, 4), at(0, 0), 0, 1), None);
        assert_eq!(k.route(at(3, 4), at(14, 5), 0, 1), None, "the NPC's nook is closed off");
        // Another whim, another way of about the same length.
        let ways: std::collections::HashSet<Vec<Position>> =
            (0..20).map(|whim| k.route(at(8, 1), at(19, 7), 0, whim).unwrap()).collect();
        assert!(ways.len() > 1, "routes vary");
        let lengths: Vec<usize> = ways.iter().map(Vec::len).collect();
        assert!(lengths.iter().max().unwrap() - lengths.iter().min().unwrap() <= 2, "{lengths:?}");
        let mut rng = Rng::seeded(5);
        for _ in 0..50 {
            let pos = k.random_standable(at(10, 4), 3, 8, &mut rng).unwrap();
            assert!(k.standable(pos) && (3..=8).contains(&pos.distance(at(10, 4))), "{pos:?}");
        }
    }

    #[test]
    fn in_a_long_cave_only_the_far_end_is_out_of_sight() {
        use ot_data::monsters::Monster;
        let (map, mut spawns) = town(&["T...s.......s.......r"]);
        spawns[0].respawn_seconds = Some(30);
        spawns[1].respawn_seconds = Some(120);
        let mut monsters = Monsters::default();
        for (name, health, experience) in [("Snake", 15, 5), ("Rat", 90, 100)] {
            monsters.add(Monster { name: name.into(), health, experience, ..Monster::default() });
        }
        let rules = crate::profile::rules();
        let mut k = Knowledge::build(map, &item_types(), &spawns, &monsters, &passages(), rules, |_| None);
        let g = &mut k.grounds[0];
        g.by_kind[1].pay = 50.0;
        assert_eq!(g.prey().average_health, 40.0);
        // Each end is hidden from one of the three spots. The middle snake is always in sight.
        assert_eq!(g.prey().returns_per_minute, (2.0 + 1.0) / 3.0, "one minute when the map says nothing");
        let snakes = g.prey_where(|name| name != "Rat");
        assert_eq!(
            snakes,
            Prey { count: 2, average_health: 15.0, returns_per_minute: 2.0 / 3.0, experience: 5, pay: 0.0 }
        );
    }

    #[test]
    fn the_servers_pace_applies_once_to_each_return() {
        let (map, mut spawns) = town(&["T...s.......r.......s"]);
        spawns[0].respawn_seconds = Some(30);
        spawns[2].respawn_seconds = Some(120);
        let rules = crate::profile::Profile::named("canary-860").unwrap().rules();
        let k = Knowledge::build(map, &item_types(), &spawns, &Monsters::default(), &passages(), rules, |_| None);
        let ground = &k.grounds[0];
        assert_eq!(ground.prey_where(|name| name == "Snake").returns_per_minute, 7.5 / 3.0);
        assert_eq!(ground.prey().returns_per_minute, 7.5 / 3.0);
    }

    #[test]
    fn a_ground_is_known_for_what_earns_most_there() {
        let kind = |experience| Prey { experience, ..Prey::default() };
        let known_for = |by_kind: Vec<Prey>| {
            let monsters = vec![("Sheep".into(), 17), ("Cyclops".into(), 6), ("Dragon".into(), 1)];
            let ground = Ground { monsters, by_kind, ..crate::brain::hunting::tests::ground(100, 5, 1.0, 1) };
            ground.main_prey().unwrap().to_string()
        };
        assert_eq!(known_for(vec![kind(0), kind(150), kind(700)]), "Cyclops");
        assert_eq!(known_for(vec![kind(0), kind(100), kind(700)]), "Dragon");
        assert_eq!(known_for(vec![kind(0), kind(0), kind(0)]), "Sheep", "the most numerous");
    }

    #[test]
    fn groups_monsters_into_hunting_grounds_and_rates_them() {
        use ot_data::monsters::{Attack, Loot, LootItem, Monster};
        let rows = [
            "########################################",
            "#:::::#................................#",
            "#::T::d..s.s...................r.x.....#",
            "#:::::#...s............................#",
            "########################################",
        ];
        let (map, spawns) = town(&rows);
        let bite = |max_damage, poison: u32| Attack {
            name: "melee".into(),
            interval_ms: 2000,
            chance: 100,
            max_damage,
            condition: (poison > 0).then(|| "poison".to_string()),
            condition_damage: poison,
            ..Attack::default()
        };
        let mut monsters = Monsters::default();
        monsters.add(Monster {
            name: "Snake".into(),
            health: 15,
            experience: 10,
            attacks: vec![bite(8, 15)],
            ..Monster::default()
        });
        monsters.add(Monster {
            name: "Rat".into(),
            health: 20,
            experience: 5,
            attacks: vec![bite(8, 0)],
            ..Monster::default()
        });
        let mut k =
            Knowledge::build(map, &item_types(), &spawns, &monsters, &passages(), crate::profile::rules(), |_| None);
        assert_eq!(k.grounds.len(), 2, "{:?}", k.grounds);
        let temple = at(3, 2);
        let grounds = k.grounds_from(temple);
        assert_eq!(grounds.len(), 2, "both lie on ground one can walk to from the temple");
        let snakes = grounds[0];
        assert_eq!(snakes.monsters, [("Snake".to_string(), 3)]);
        assert_eq!((snakes.center, snakes.radius, snakes.prey().experience), (at(9, 2), 2, 10));
        let threat = snakes.threat.expect("snakes are known");
        assert_eq!((threat.health, threat.worst_hit, threat.ranged, threat.lingering), (15, 8, false, true));
        assert!((threat.damage_per_second - 3.875).abs() < 1e-9, "4 / 2 s + 15 / 8 s: {}", threat.damage_per_second);
        // A ground with something nobody can look up is marked as such.
        let other = grounds[1];
        assert_eq!(other.describe(), "1 mystery beast, 1 rat");
        assert_eq!(other.threat, None);
        assert!(k.summary().contains("3 snake"), "{}", k.summary());
        // The land around the monsters is wild; the temple never is, and the far
        // end of the street is out of their sight.
        assert!(k.is_wild(at(10, 2)) && k.is_wild(at(20, 1)) && k.is_wild(at(7, 3)));
        assert!(!k.is_wild(at(3, 2)) && !k.is_wild(at(5, 1)), "a protection zone is not wild");
        assert!(!k.is_wild(at(38, 1)) || at(38, 1).distance(at(33, 2)) <= WILD_MARGIN);
        let mut rng = Rng::seeded(5);
        for _ in 0..50 {
            if let Some(pos) = k.random_standable(at(8, 1), 1, 30, &mut rng) {
                assert!(!k.is_wild(pos), "{pos:?}");
            }
        }
        assert_eq!(k.home(at(20, 2)), Some(temple));
        // From behind the walls there is no way to any of them.
        assert!(k.grounds_from(at(0, 0)).is_empty());

        // Bots that live in one town have no business further away than it says,
        // but still know what is dangerous there.
        assert!(k.live_in(&["Nowhere".into()], 50, 0, 50).unwrap_err().contains("Testville"));
        assert_eq!((k.cities().len(), k.hunt_floors(temple)), (0, 0));
        let far = k.grounds_from(temple).last().unwrap().center;
        k.live_in(&["testville".into()], far.distance(temple) - 1, 2, 20).unwrap();
        assert_eq!((k.cities()[0].temple, k.hunt_floors(temple)), (temple, 2));
        assert_eq!((k.grounds_from(temple).len(), k.grounds_at_home(temple).len()), (2, 1));
        // What a kill pays: coins always, other things when a shop gives enough for them.
        let mut items = item_types();
        for (id, name) in [(9001, "gold coin"), (9002, "snake skin")] {
            items.add(ItemType { id, ..ItemType::default() });
            items.set_name(id, name);
        }
        let mut rich = Monsters::default();
        let loot = |name: &str, chance, max_count| Loot { item: LootItem::Name(name.into()), chance, max_count };
        rich.add(Monster {
            name: "Snake".into(),
            loot: vec![loot("gold coin", 50_000, 9), loot("snake skin", 100_000, 1)],
            ..Monster::default()
        });
        k.price_grounds(&rich, &items, Some(20));
        assert_eq!(k.grounds_from(temple)[0].prey().pay, 2.5, "half the bodies hold five coins, and nobody buys skins");
        assert_eq!(k.grounds_from(temple)[1].prey().pay, 0.0);
        let mut market = knowledge_with(&["::T:::..N..........s"], &rich);
        market.learn_wares("Rashid", vec![Ware { item: 9002, charges: 0, pays: 20 }]);
        market.price_grounds(&rich, &items, Some(20));
        assert_eq!(market.grounds[0].prey().pay, 22.5, "the skin at the local shop plus the coins");
        market.price_grounds(&rich, &items, Some(21));
        assert_eq!(market.grounds[0].prey().pay, 2.5, "the skin is left behind");
    }

    #[test]
    fn learns_from_what_a_reader_found_and_takes_only_shops_for_shops() {
        use ot_data::{Food, Npc};
        let (map, spawns) = town(&["#########", "#:::::..#", "#::T::.N#", "#:::::.B#", "#########"]);
        let map_again = map.clone();
        let mut data = GameData { items: item_types(), map, spawns, passages: passages(), ..GameData::default() };
        let wares = vec![Ware { item: 7, charges: 20, pays: 0 }];
        let offer = Promotion {
            greeting: None,
            word: "rise".into(),
            question: "Ready?".into(),
            confirm: "yes".into(),
            level: 23,
            price: 4800,
            done: None,
        };
        let shop =
            Npc { kind: Some("shops".into()), wares: wares.clone(), promotion: Some(offer.clone()), ..Npc::default() };
        data.npcs.add("Rashid", shop);
        // A banker's script may list wares too; nobody goes shopping at a bank.
        data.npcs.add("Banker", Npc { kind: Some("bank".into()), wares: wares.clone(), ..Npc::default() });
        data.spells.add(Spell { words: "Exura".into(), ..Spell::default() });
        data.foods.push(Food { item: 7, filling: 30 });
        let k = Knowledge::from_data(&mut data, crate::profile::rules());
        let kinds: Vec<(PlaceKind, &str)> = k.places.iter().map(|place| (place.kind, place.name.as_str())).collect();
        assert_eq!(kinds, [(PlaceKind::Temple, "Testville"), (PlaceKind::Shop, "Rashid"), (PlaceKind::Bank, "Banker")]);
        assert_eq!(k.promotions.len(), 1);
        assert_eq!((&k.promotions[0].name, k.promotions[0].stand), (&k.places[1].name, k.places[1].spots[0].pos));
        assert_eq!(k.promotions[0].offer, offer);
        assert_eq!((k.wares("rashid"), k.wares("Banker").len()), (&wares[..], 0));
        assert_eq!((k.food(7), k.food(8)), (Some(30), None));
        assert!(k.is_spell("exura") && !k.is_spell("hello"));
        // An NPC the files say nothing about is still a place to go to.
        data.npcs = ot_data::Npcs::default();
        data.map = map_again;
        let k = Knowledge::from_data(&mut data, crate::profile::rules());
        assert!(k.places.iter().all(|place| place.kind == PlaceKind::Temple || place.kind == PlaceKind::Npc));
        assert_eq!(k.places.len(), 3);
        assert!(k.promotions.is_empty());
    }

    /// Three islands, each a town with snakes to hunt: Westhaven and Eastport,
    /// with a boat both ways, and Farholm, where a boat goes and none leaves.
    pub(crate) fn islands() -> Knowledge {
        islands_with(crate::profile::rules())
    }

    pub(crate) fn with_beginners() -> Knowledge {
        let beginners = ot_game::rules::Beginners {
            town: "Littleport",
            npc: "The Guide",
            level: 8,
            towns: &[("Westhaven", 75), ("Eastport", 25)],
        };
        islands_with(Box::leak(Box::new(Rules { beginners: Some(beginners), ..*crate::profile::rules() })))
    }

    fn islands_with(rules: &'static Rules) -> Knowledge {
        use ot_data::monsters::{Attack, Monster};
        let n = if rules.beginners.is_some() { 4 } else { 3 };
        let coast = "#".repeat(26 * n);
        let shore = "#......................s.#".repeat(n);
        let middle = "#:T:::.................s.#".repeat(n);
        let (mut map, mut spawns) = town(&[&coast, &shore, &middle, &shore, &coast]);
        for (town, name) in map.towns.iter_mut().zip(["Westhaven", "Eastport", "Farholm", "Littleport"]) {
            town.name = name.into();
        }
        if rules.beginners.is_some() {
            spawns.push(spawn("The Guide", (184, 101, 7), true, 0));
            spawns.push(spawn("Banker", (197, 101, 7), true, 0));
        }
        for (name, x) in [("Captain West", 6), ("Captain East", 32)] {
            spawns.push(spawn(name, (100 + x, 101, 7), true, 0));
        }
        let mut data = GameData { items: item_types(), map, spawns, passages: passages(), ..GameData::default() };
        let sail = |word: &str, price, x: u16| Sail { word: word.into(), price, to: (100 + x, 103, 7) };
        let mut captain = |name: &str, sails| data.npcs.add(name, ot_data::Npc { sails, ..Default::default() });
        captain("Captain West", vec![sail("eastport", 30, 33), sail("farholm", 5, 60), sail("the moon", 1, 900)]);
        captain("Captain East", vec![sail("westhaven", 40, 7)]);
        data.npcs.add("Banker", ot_data::Npc { kind: Some("bank".into()), ..Default::default() });
        let bite = Attack { name: "melee".into(), interval_ms: 2000, chance: 100, max_damage: 8, ..Attack::default() };
        data.monsters.add(Monster {
            name: "Snake".into(),
            health: 15,
            experience: 10,
            attacks: vec![bite],
            ..Monster::default()
        });
        let mut k = Knowledge::from_data(&mut data, rules);
        k.live_in(&["Westhaven".into(), "Eastport".into(), "Farholm".into()], 30, 0, 30).unwrap();
        k
    }

    #[test]
    fn the_beginners_town_is_added_once_and_only_has_passages_out() {
        let mut k = with_beginners();
        assert_eq!(k.beginners(), Some(3));
        assert_eq!(k.city_index(at(80, 2)), Some(3));
        assert_eq!(k.city_index(at(76, 2)), Some(2), "the other shore is nearer the island but on foot from Farholm");
        assert_eq!(k.city_index(at(111, 2)), Some(2), "off the map, beyond the island's reach");
        let (passage, fare) = k.boat(3, 1).unwrap();
        assert_eq!((passage.captain.as_str(), passage.ashore, fare), ("The Guide", at(28, 2), 0));
        assert!(k.boat(1, 3).is_none());
        k.live_in(&["Littleport".into(), "Eastport".into()], 30, 0, 30).unwrap();
        assert_eq!(k.cities().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Eastport", "Littleport"]);
        assert_eq!(k.crossings().len(), 1);
        k.live_in(&["Farholm".into()], 30, 0, 30).unwrap();
        assert_eq!(k.beginners(), Some(1));
        assert!(k.crossings().is_empty());
        k.places.retain(|p| p.name != "Littleport");
        k.live_in(&["Eastport".into()], 30, 0, 30).unwrap();
        assert_eq!((k.beginners(), k.cities().len()), (None, 1));
        assert!(k.crossings().is_empty());
    }

    #[test]
    fn boats_are_known_only_where_others_lead_back() {
        let k = islands();
        let boats: Vec<_> = k.crossings().iter().map(|c| (c.from, c.to, &c.replies, c.price)).collect();
        let asks = |town: &str| vec![Reply::Word(town.into()), Reply::Word("yes".into())];
        assert_eq!(boats, [(0, 1, &asks("eastport"), 30), (1, 0, &asks("westhaven"), 40)]);
        assert_eq!(k.boat(0, 1).map(|(boat, fare)| (boat.captain.as_str(), fare)), Some(("Captain West", 30)));
        assert!(k.boat(0, 2).is_none());
        // Whose land it is goes by what one can walk to, and what there is to
        // do goes by where one is.
        assert_eq!((k.city_index(at(23, 2)), k.city_index(at(28, 2))), (Some(0), Some(1)));
        assert_eq!(k.grounds_at_home(at(5, 2)).len(), 1);
        assert!(k.grounds_at_home(at(5, 2))[0].center.x < 126 && k.grounds_at_home(at(30, 2))[0].center.x > 126);
    }

    #[test]
    fn a_spot_is_claimed_by_one_bot_at_a_time() {
        let mut claims = Claims::default();
        let (a, b) = (at(1, 1), at(2, 2));
        assert!(claims.claim(a, 1, Duration::from_secs(60)));
        assert!(!claims.claim(a, 2, Duration::from_secs(60)) && !claims.is_free(a, 2));
        // Taking another spot lets go of the first, though not at once: its holder
        // still stands there.
        assert!(claims.claim(b, 1, Duration::from_secs(60)));
        assert!(!claims.is_free(a, 2) && claims.held_by(1) == Some(b));
        assert!(claims.taken[&a].1 <= Instant::now() + LEAVING_GRACE);
        claims.release(1);
        assert!(claims.is_free(a, 2) && claims.is_free(b, 2));
        assert!(claims.claim(b, 2, Duration::ZERO));
        assert!(claims.is_free(b, 1), "a claim ends by itself");
    }

    #[test]
    fn everybody_who_hunts_on_a_ground_counts() {
        let (mut claims, minute) = (Claims::default(), Duration::from_secs(60));
        for owner in 1..=5 {
            claims.hunts_at(at(1, 1), owner, 1, minute);
        }
        claims.hunts_at(at(5, 1), 6, 4, minute);
        assert_eq!(claims.hunters_near(at(1, 1), 10, 1), 8, "four more by themselves, and a party of four");
        assert_eq!(claims.hunters_near(at(1, 1), 2, 9), 5);
        // On to another ground, home, or gone from the game.
        claims.hunts_at(at(50, 1), 2, 1, minute);
        claims.hunts_no_more(3);
        claims.hunts_at(at(1, 1), 4, 1, Duration::ZERO);
        assert_eq!(claims.hunters_near(at(1, 1), 2, 9), 2);
        assert_eq!((claims.hunts_where(2), claims.hunts_where(3)), (Some(at(50, 1)), None));
    }
}
