//! Knowledge: what a bot knows about the world beyond its screen, worked out once
//! from the server's own files when the program starts. Where one can walk, which
//! tiles are bad places to stop (doorways, narrow passages, stairs), and the places
//! of a town with spots to stand on: temple, depot, shops, bank. And where the
//! monsters live, with how dangerous they are.
//!
//! It is the same for every bot and never changes while the program runs. What a bot
//! sees on its screen (`World`) always wins over what it knows from here.

use crate::pathfind::find_path_with;
use crate::rng::Rng;
use anyhow::{anyhow, bail, Context, Result};
use ot_data::items::flag;
use ot_data::npcs::Ware;
use ot_data::spawns::{self, Spawn};
use ot_data::{ItemGroup, ItemKind, ItemTypes, Map, Monsters, Spell, Spells};
use ot_protocol::{Direction, Position};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

const CHUNK: usize = 256;
/// A route may look at this many tiles before giving up.
const ROUTE_SEARCH_NODES: usize = 300_000;
/// A shop or bank is talked to from at most this far.
const NPC_REACH: u32 = 3;
const NPC_SPOTS: usize = 5;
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
}

struct Chunk {
    flags: Box<[u8]>,
    region: Box<[u16]>,
}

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

/// A stretch of land where monsters live.
#[derive(Clone, Debug, PartialEq)]
pub struct Ground {
    /// A tile to walk to: where one of its monsters starts out, near the middle.
    pub center: Position,
    pub region: u16,
    /// How far from the center its monsters start out, at most.
    pub radius: u32,
    /// What lives there and how many, most numerous first.
    pub monsters: Vec<(String, u32)>,
    /// The worst to expect there. `None` when one of the monsters is not in the
    /// server's files: nobody knows what it does, so nobody should go.
    pub threat: Option<Threat>,
    /// Experience for a kill, on average over the monsters there.
    pub experience: u32,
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

    /// "12 snake, 3 spider".
    pub fn describe(&self) -> String {
        let parts: Vec<String> = self.monsters.iter().map(|(name, n)| format!("{n} {}", name.to_lowercase())).collect();
        parts.join(", ")
    }
}

#[derive(Default)]
pub struct Knowledge {
    chunks: HashMap<(u8, u8, u8), Chunk>,
    pub places: Vec<Place>,
    pub grounds: Vec<Ground>,
    region_sizes: Vec<u32>,
    /// The spells a player can heal itself with.
    pub healing: Vec<Spell>,
    /// What players say to cast a spell, in lower case: not talk.
    spell_words: HashSet<String>,
    /// Monsters by lower-case name.
    beasts: HashMap<String, Beast>,
    /// What can be eaten, and how filling each thing is.
    foods: HashMap<u16, u32>,
    /// What each shop NPC deals in, by lower-case name.
    wares: HashMap<String, Vec<Ware>>,
}

/// What a player knows about a kind of monster.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beast {
    pub health: u32,
    /// The most one of its blows can take.
    pub worst_hit: u32,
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

impl Knowledge {
    /// Reads the map named in `map_file`, or the only map in the data folder's
    /// `world` folder, and the spawn and NPC files that go with it. Reads only.
    pub fn load(data_dir: &Path, map_file: &Path, items: &ItemTypes) -> Result<Knowledge> {
        let map_path = if map_file.as_os_str().is_empty() {
            let world = data_dir.join("world");
            let mut maps: Vec<_> = std::fs::read_dir(&world)
                .with_context(|| format!("cannot read {}", world.display()))?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "otbm"))
                .collect();
            maps.sort();
            match maps.len() {
                1 => maps.remove(0),
                0 => bail!("no .otbm map in {}: set server.map_file", world.display()),
                _ => bail!("several maps in {}: say which one with server.map_file", world.display()),
            }
        } else if map_file.is_absolute() {
            map_file.to_path_buf()
        } else {
            data_dir.join(map_file)
        };
        let map = Map::load(&map_path, items).map_err(|e| anyhow!("cannot load {}: {e}", map_path.display()))?;
        let spawn_path = map_path.with_file_name(&map.spawn_file);
        // A map without a spawn file has no NPCs to visit; it still has its streets.
        let spawns = if map.spawn_file.is_empty() || !spawn_path.exists() {
            Vec::new()
        } else {
            spawns::load(&spawn_path).map_err(|e| anyhow!("cannot load {}: {e}", spawn_path.display()))?
        };
        let npc_dir = data_dir.join("npc");
        // Without monster files every hunting ground counts as unknown, so as off limits.
        let monster_dir = data_dir.join("monsters");
        let monsters = if monster_dir.is_dir() {
            Monsters::load(&monster_dir).map_err(|e| anyhow!("cannot read the monster files: {e}"))?
        } else {
            Monsters::default()
        };
        let mut know = Knowledge::build(&map, items, &spawns, &monsters, |name| spawns::npc_kind(&npc_dir, name));
        // A server without spell scripts has no spells that the bots know of.
        let spell_dir = data_dir.join("scripts").join("spells");
        if spell_dir.is_dir() {
            let spells = Spells::load(&spell_dir).map_err(|e| anyhow!("cannot read the spell files: {e}"))?;
            know.learn_spells(&spells);
        }
        let shops: Vec<String> =
            know.places.iter().filter(|p| p.kind == PlaceKind::Shop).map(|p| p.name.clone()).collect();
        let scripts = ot_data::npcs::Scripts::index(&npc_dir);
        for name in shops {
            know.learn_wares(&name, scripts.wares_of(&name));
        }
        let foods = ot_data::foods::load(data_dir).map_err(|e| anyhow!("cannot read the food script: {e}"))?;
        know.learn_foods(&foods);
        Ok(know)
    }

    pub fn build(
        map: &Map,
        items: &ItemTypes,
        spawns: &[Spawn],
        monsters: &Monsters,
        npc_kind: impl Fn(&str) -> Option<String>,
    ) -> Knowledge {
        let mut know = Knowledge::default();
        // Tiles that must stay clear around them: doors, stairs, holes, teleports.
        let mut keep_clear: Vec<Position> = Vec::new();
        for (xyz, tile) in &map.tiles {
            let pos = to_position(*xyz);
            let (mut ground, mut blocked, mut clear) = (false, false, false);
            for item in &tile.items {
                let Some(t) = items.get(item.id) else {
                    blocked = true;
                    continue;
                };
                ground |= t.is_ground();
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
            if flags != 0 {
                know.set_flags(pos, flags);
            }
        }
        know.mark_bad_places_to_stand(&keep_clear);
        know.find_regions();
        know.find_places(map, spawns, npc_kind);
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
            region: vec![0; CHUNK * CHUNK].into_boxed_slice(),
        });
        chunk.flags[index] |= flags;
    }

    /// False only when the map is known and says one cannot walk there.
    pub fn allows(&self, pos: Position) -> bool {
        self.chunks.is_empty() || self.walkable(pos)
    }

    /// Whether the map lets a creature walk here. Says nothing about who or what is
    /// there right now.
    pub fn walkable(&self, pos: Position) -> bool {
        self.flags(pos) & bit::WALK != 0
    }

    /// Whether this is a fair place to stop: walkable and in nobody's way.
    pub fn standable(&self, pos: Position) -> bool {
        self.flags(pos) & (bit::WALK | bit::NO_STAND) == bit::WALK
    }

    pub fn learn_spells(&mut self, spells: &Spells) {
        let said = spells.iter().filter(|s| !s.rune && !s.words.is_empty() && !s.words.starts_with('#'));
        self.spell_words = said.map(|s| s.words.to_lowercase()).collect();
        self.healing = spells.iter().filter(|s| s.heals_the_caster() && !s.need_learn).cloned().collect();
    }

    pub fn learn_foods(&mut self, foods: &[ot_data::foods::Food]) {
        self.foods = foods.iter().map(|food| (food.item, food.filling)).collect();
    }

    pub fn learn_wares(&mut self, npc: &str, wares: Vec<Ware>) {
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

    /// The shops on foot from here whose wares answer to `wanted`, nearest first.
    pub fn shops_with(&self, from: Position, wanted: impl Fn(&Ware) -> bool) -> Vec<&Place> {
        let shops = self.places_of(PlaceKind::Shop, from).into_iter();
        shops.filter(|place| self.wares(&place.name).iter().any(&wanted)).collect()
    }

    /// How filling this item is; `None` for what nobody eats.
    pub fn food(&self, item: u16) -> Option<u32> {
        self.foods.get(&item).copied()
    }

    /// Whether these are a spell's words rather than something said to people.
    pub fn is_spell(&self, text: &str) -> bool {
        self.spell_words.contains(&text.trim().to_lowercase())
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

    pub fn is_safe(&self, pos: Position) -> bool {
        self.flags(pos) & bit::SAFE != 0
    }

    /// The connected part of the map `pos` belongs to; 0 for a tile nobody can walk on.
    pub fn region(&self, pos: Position) -> u16 {
        let (key, index) = Self::chunk_key(pos);
        self.chunks.get(&key).map_or(0, |c| c.region[index])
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

    fn find_regions(&mut self) {
        self.region_sizes = vec![0];
        for start in self.walk_positions() {
            if self.region(start) != 0 {
                continue;
            }
            // Region numbers run out long after any real map does; what is left
            // over then shares the last one and is simply "somewhere else".
            let id = u16::try_from(self.region_sizes.len()).unwrap_or(u16::MAX);
            let mut size = 0u32;
            let mut queue = VecDeque::from([start]);
            self.set_region(start, id);
            while let Some(pos) = queue.pop_front() {
                size += 1;
                for next in Direction::ALL.into_iter().filter_map(|dir| pos.step(dir)) {
                    if self.walkable(next) && self.region(next) == 0 {
                        self.set_region(next, id);
                        queue.push_back(next);
                    }
                }
            }
            if usize::from(id) == self.region_sizes.len() {
                self.region_sizes.push(size);
            }
        }
    }

    fn set_region(&mut self, pos: Position, id: u16) {
        let (key, index) = Self::chunk_key(pos);
        if let Some(chunk) = self.chunks.get_mut(&key) {
            chunk.region[index] = id;
        }
    }

    fn region_size(&self, region: u16) -> u32 {
        self.region_sizes.get(usize::from(region)).copied().unwrap_or(0)
    }

    fn find_places(&mut self, map: &Map, spawns: &[Spawn], npc_kind: impl Fn(&str) -> Option<String>) {
        let mut places = Vec::new();
        for town in &map.towns {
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
        let mut lockers: Vec<(Position, u16)> = map
            .tiles
            .iter()
            .flat_map(|(xyz, tile)| tile.items.iter().filter_map(|i| i.depot_id.map(|d| (to_position(*xyz), d))))
            .collect();
        lockers.sort();
        for (locker, depot_id) in lockers {
            for dir in Direction::CARDINAL {
                let Some(pos) = locker.step(dir) else { continue };
                if self.walkable(pos) {
                    let spot = Spot { pos, face: Some(dir.opposite()) };
                    depots.entry((depot_id, pos.z, self.region(pos))).or_default().push(spot);
                }
            }
        }
        for ((depot_id, _, region), spots) in depots {
            let name = map
                .towns
                .iter()
                .find(|t| t.id == u32::from(depot_id))
                .map_or_else(|| format!("depot {depot_id}"), |t| t.name.clone());
            places.push(Place { kind: PlaceKind::Depot, name, center: middle(&spots), region, spots });
        }

        for spawn in spawns.iter().filter(|s| s.is_npc) {
            let npc = to_position(spawn.pos);
            let reach = NPC_REACH as i32;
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
                damage_per_second: monster.damage_per_second(),
                experience: monster.experience,
                drops: !monster.loot.is_empty(),
            };
            self.add_beast(&monster.name, beast);
        }
        // Where each monster starts, moved onto the nearest walkable tile.
        let mut members: Vec<(Position, &str)> = Vec::new();
        for spawn in spawns.iter().filter(|s| !s.is_npc) {
            let at = to_position(spawn.pos);
            let near = (0..=2u32).find_map(|ring| {
                let mut tiles = around(at, ring).filter(|p| p.distance(at) == ring && self.walkable(*p));
                tiles.next()
            });
            if let Some(pos) = near.filter(|p| !self.is_safe(*p)) {
                members.push((pos, spawn.name.as_str()));
            }
        }
        // The land around them is theirs. Protection zones stay what they are.
        for (home, _) in &members {
            for pos in around(*home, WILD_MARGIN) {
                if self.walkable(pos) && !self.is_safe(pos) {
                    self.set_flags(pos, bit::WILD);
                }
            }
        }
        members.sort_by_key(|(pos, name)| (self.region(*pos), *pos, *name));
        // Single-link clustering: a monster joins the ground of any neighbour.
        let mut group: Vec<usize> = (0..members.len()).collect();
        fn root(group: &mut [usize], mut i: usize) -> usize {
            while group[i] != i {
                group[i] = group[group[i]];
                i = group[i];
            }
            i
        }
        for a in 0..members.len() {
            for b in a + 1..members.len() {
                let (pa, pb) = (members[a].0, members[b].0);
                if self.region(pa) != self.region(pb) {
                    break;
                }
                if pa.z == pb.z && pa.distance(pb) <= GROUND_LINK {
                    let (ra, rb) = (root(&mut group, a), root(&mut group, b));
                    group[ra.max(rb)] = ra.min(rb);
                }
            }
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
            let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
            for i in indexes {
                *counts.entry(members[*i].1).or_default() += 1;
            }
            let mut threat = Some(Threat::default());
            let mut experience = 0;
            let mut fiercest: Vec<(u32, f64)> = Vec::new();
            for (name, count) in &counts {
                match (monsters.get(name), &mut threat) {
                    (Some(m), Some(t)) => {
                        let of_this_kind = (*count as usize).min(AT_ONCE);
                        fiercest.extend(std::iter::repeat_n((m.health, m.damage_per_second()), of_this_kind));
                        t.health = t.health.max(m.health);
                        t.worst_hit = t.worst_hit.max(m.worst_hit());
                        t.damage_per_second = t.damage_per_second.max(m.damage_per_second());
                        t.ranged |= m.has_ranged_attack();
                        t.lingering |= m.attacks.iter().any(|a| a.condition.is_some());
                        experience += m.experience * count;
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
            let mut kinds: Vec<(String, u32)> = counts.into_iter().map(|(name, n)| (name.to_string(), n)).collect();
            kinds.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            self.grounds.push(Ground {
                center,
                region: self.region(center),
                radius: positions.iter().map(|p| p.distance(center)).max().unwrap_or(0),
                monsters: kinds,
                threat,
                experience: experience / n,
            });
        }
    }

    /// The hunting grounds one can walk to from `from`, nearest first.
    pub fn grounds_from(&self, from: Position) -> Vec<&Ground> {
        let region = self.region(from);
        let mut found: Vec<&Ground> = self.grounds.iter().filter(|g| region != 0 && g.region == region).collect();
        found.sort_by_key(|g| (g.center.z != from.z, g.center.distance(from)));
        found
    }

    /// The tiles to walk over from `from` to within `near` of `to`, `from` not
    /// included. `None` when the map has no way. Different values of `whim` give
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
        if near == 0 && (self.region(from) == 0 || self.region(from) != self.region(to)) {
            return None;
        }
        // Less than half a step per tile, so a whim never makes a real detour. Wild
        // land is passed through only when the way round is much longer, or when
        // the walk starts or ends there.
        let through_the_wild = self.is_wild(from) || self.is_wild(to);
        let dislike = |p: Position| {
            let mixed = (u64::from(p.x) << 32 | u64::from(p.y) << 8 | u64::from(p.z)) ^ whim;
            let whim = (mixed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 61) as u32 % 5;
            let feared = fears.iter().any(|(center, reach)| center.z == p.z && center.distance(p) <= *reach);
            let wild = !through_the_wild && self.is_wild(p);
            whim + if wild { WILD_COST * 10 } else { 0 } + if feared { FEAR_COST * 10 } else { 0 }
        };
        let steps = find_path_with(from, to, near, ROUTE_SEARCH_NODES, |p| self.walkable(p), dislike)?;
        let mut at = from;
        Some(steps.into_iter().filter_map(|dir| at.step(dir).inspect(|next| at = *next)).collect())
    }

    /// The places of one kind that can be walked to from `from`, nearest first.
    pub fn places_of(&self, kind: PlaceKind, from: Position) -> Vec<&Place> {
        let region = self.region(from);
        let mut found: Vec<&Place> =
            self.places.iter().filter(|p| p.kind == kind && p.region == region && region != 0).collect();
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

    /// What `otbot knowledge` prints.
    pub fn summary(&self) -> String {
        let positions = self.walk_positions();
        let walkable = positions.len();
        let wild = positions.iter().filter(|p| self.is_wild(**p)).count();
        let mut out = format!(
            "{walkable} walkable tiles in {} connected areas ({wild} of them near monsters), {} places\n",
            self.region_sizes.len().saturating_sub(1),
            self.places.len()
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
        let mut healing: Vec<&Spell> = self.healing.iter().collect();
        healing.sort_by_key(|s| (s.level, s.mana));
        out += &format!(
            "{} kinds of monster, {} spells, {} of them to heal oneself:\n",
            self.beasts.len(),
            self.spell_words.len(),
            healing.len()
        );
        for spell in healing {
            let who = if spell.vocations.is_empty() { "anyone".to_string() } else { spell.vocations.join(", ") };
            out += &format!("  {:22} level {:<4} {:>4} mana  {who}\n", spell.words, spell.level, spell.mana);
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
                    "    {:4} tiles away at {},{},{}: {} ({threat}; {} exp each)\n",
                    c.distance(temple.center),
                    c.x,
                    c.y,
                    c.z,
                    ground.describe(),
                    ground.experience
                );
            }
        }
        out
    }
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

fn middle(spots: &[Spot]) -> Position {
    let n = spots.len().max(1) as u32;
    let (x, y) = spots.iter().fold((0u32, 0u32), |(x, y), s| (x + u32::from(s.pos.x), y + u32::from(s.pos.y)));
    Position::new((x / n) as u16, (y / n) as u16, spots.first().map_or(7, |s| s.pos.z))
}

/// How long a spot stays taken after its holder chose another one.
const LEAVING_GRACE: Duration = Duration::from_secs(15);

/// Who stands where: bots of one program do not pick the same spot. A claim ends
/// when its owner lets go, and by itself after a while, so that a bot that crashed
/// or wandered off never keeps a spot for ever.
#[derive(Default)]
pub struct Claims {
    taken: HashMap<Position, (u32, Instant)>,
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
    use ot_data::map::{tile_flag, MapItem, MapTile, Town};
    use ot_data::ItemType;

    const GROUND: u16 = 100;
    const WALL: u16 = 200;
    const LOCKER: u16 = 300;
    const DOOR: u16 = 400;
    const STAIRS: u16 = 500;

    pub(crate) fn item_types() -> ItemTypes {
        let solid = flag::BLOCK_SOLID | flag::BLOCK_PATHFIND;
        ItemTypes::from_types([
            ItemType { id: GROUND, group: ItemGroup::Ground, speed: 150, ..ItemType::default() },
            ItemType { id: WALL, flags: solid, ..ItemType::default() },
            ItemType { id: LOCKER, flags: solid, kind: ItemKind::Depot, ..ItemType::default() },
            ItemType { id: DOOR, kind: ItemKind::Door, ..ItemType::default() },
            ItemType { id: STAIRS, group: ItemGroup::Ground, floor_change: true, ..ItemType::default() },
        ])
    }

    /// Draws a map: `#` wall, `.` street, `:` protection zone, `T` temple, `L` depot
    /// locker, `d` open door, `>` stairs, `N` an NPC standing on its own tile.
    /// The top left corner is 100,100 on floor 7.
    pub(crate) fn town(rows: &[&str]) -> (Map, Vec<Spawn>) {
        let mut map = Map::default();
        let mut spawns = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                let xyz = (100 + x as u16, 100 + y as u16, 7);
                let mut tile = MapTile { items: vec![MapItem::new(GROUND)], ..MapTile::default() };
                match c {
                    '#' => tile.items.push(MapItem::new(WALL)),
                    'L' => tile.items.push(MapItem { id: LOCKER, depot_id: Some(1), ..MapItem::default() }),
                    'd' => tile.items.push(MapItem::new(DOOR)),
                    '>' => tile.items = vec![MapItem::new(STAIRS)],
                    ':' => tile.flags = tile_flag::PROTECTION_ZONE,
                    'T' => {
                        tile.flags = tile_flag::PROTECTION_ZONE;
                        map.towns.push(Town { id: 1, name: "Testville".into(), temple: xyz });
                    }
                    'N' => spawns.push(Spawn { name: "Rashid".into(), is_npc: true, pos: xyz, radius: 1 }),
                    's' | 'r' | 'x' => {
                        let name = match c {
                            's' => "Snake",
                            'r' => "Rat",
                            _ => "Mystery Beast",
                        };
                        spawns.push(Spawn { name: name.into(), is_npc: false, pos: xyz, radius: 3 });
                    }
                    _ => {}
                }
                map.tiles.insert(xyz, tile);
            }
        }
        (map, spawns)
    }

    pub(crate) fn knowledge(rows: &[&str]) -> Knowledge {
        knowledge_with(rows, &Monsters::default())
    }

    /// `s` in a row is a snake, `r` a rat, `x` something the files do not describe.
    pub(crate) fn knowledge_with(rows: &[&str], monsters: &Monsters) -> Knowledge {
        let (map, spawns) = town(rows);
        Knowledge::build(&map, &item_types(), &spawns, monsters, |_| Some("sell".into()))
    }

    fn at(x: u16, y: u16) -> Position {
        Position::new(100 + x, 100 + y, 7)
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
    fn groups_monsters_into_hunting_grounds_and_rates_them() {
        use ot_data::monsters::{Attack, Monster};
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
        let k = Knowledge::build(&map, &item_types(), &spawns, &monsters, |_| None);
        assert_eq!(k.grounds.len(), 2, "{:?}", k.grounds);
        let temple = at(3, 2);
        let grounds = k.grounds_from(temple);
        assert_eq!(grounds.len(), 2, "both lie on ground one can walk to from the temple");
        let snakes = grounds[0];
        assert_eq!(snakes.monsters, [("Snake".to_string(), 3)]);
        assert_eq!((snakes.center, snakes.radius, snakes.experience), (at(9, 2), 2, 10));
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
}
