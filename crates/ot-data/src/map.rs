//! A game's map: every tile with its items, the towns and the waypoints. Only what
//! a bot's knowledge needs is kept: item ids, the action and unique ids that mark
//! scripted tiles, teleport destinations, depots and doors.

use std::collections::HashMap;

pub mod tile_flag {
    pub const PROTECTION_ZONE: u32 = 1 << 0;
    pub const NO_PVP_ZONE: u32 = 1 << 2;
    pub const NO_LOGOUT: u32 = 1 << 3;
    pub const PVP_ZONE: u32 = 1 << 4;
    /// A script of the server acts on whoever steps here, in a way nobody knows from
    /// outside. No format has this bit; a reader sets it.
    pub const SCRIPTED: u32 = 1 << 7;
}

pub type Xyz = (u16, u16, u8);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MapItem {
    pub id: u16,
    /// Non-zero when a server script is attached to this item by action id.
    pub action_id: u16,
    pub unique_id: u16,
    pub teleport_to: Option<Xyz>,
    /// Set on depot lockers: which town's depot this is.
    pub depot_id: Option<u16>,
    pub house_door_id: Option<u8>,
    pub text: String,
}

impl MapItem {
    pub fn new(id: u16) -> Self {
        Self { id, ..Self::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MapTile {
    /// Bits of [`tile_flag`]; no others are kept.
    pub flags: u32,
    /// Non-zero for a tile inside a house.
    pub house_id: u32,
    /// Bottom first: the ground, then what lies on it.
    pub items: Vec<MapItem>,
}

impl MapTile {
    pub fn is_protection_zone(&self) -> bool {
        self.flags & tile_flag::PROTECTION_ZONE != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Town {
    pub id: u32,
    pub name: String,
    pub temple: Xyz,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Map {
    pub width: u16,
    pub height: u16,
    pub description: String,
    /// File names next to the map, as the map names them.
    pub spawn_file: String,
    pub house_file: String,
    pub tiles: Tiles,
    pub towns: Vec<Town>,
    pub waypoints: Vec<(String, Xyz)>,
}

/// Every tile of a map, packed: a large world has tens of millions of things on
/// millions of tiles, and nearly all of them are nothing but an item id.
#[derive(Clone, Default)]
pub struct Tiles {
    /// In the order of `place`, but for what `push` has added since `settle`.
    list: Vec<Packed>,
    /// The items of all tiles, one tile after the other.
    ids: Vec<u16>,
    /// The items of `ids` that are more than an id, by their index there.
    special: HashMap<u32, MapItem>,
    /// The tiles inside houses.
    houses: HashMap<Xyz, u32>,
}

#[derive(Clone, Copy)]
struct Packed {
    x: u16,
    y: u16,
    z: u8,
    flags: u8,
    count: u8,
    /// Where its items begin in `ids`.
    start: u32,
}

impl Packed {
    fn xyz(&self) -> Xyz {
        (self.x, self.y, self.z)
    }

    fn place(&self) -> (u8, u16, u16) {
        (self.z, self.y, self.x)
    }
}

impl Tiles {
    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Adds a tile without looking whether it is there already. After the last one
    /// comes [`Self::settle`]; until then only `push` may be used.
    pub fn push(&mut self, at: Xyz, tile: &MapTile) {
        let packed = self.pack(at, tile);
        self.list.push(packed);
    }

    /// Puts what was pushed in order. Of two tiles at one place the later one counts.
    pub fn settle(&mut self) {
        self.list.sort_unstable_by_key(|tile| (tile.place(), std::cmp::Reverse(tile.start)));
        self.list.dedup_by_key(|tile| tile.place());
        self.list.shrink_to_fit();
        self.ids.shrink_to_fit();
    }

    /// Puts a tile on the map, in place of any that was there.
    pub fn insert(&mut self, at: Xyz, tile: MapTile) {
        let packed = self.pack(at, &tile);
        match self.list.binary_search_by_key(&packed.place(), Packed::place) {
            Ok(index) => self.list[index] = packed,
            Err(index) => self.list.insert(index, packed),
        }
    }

    fn pack(&mut self, at: Xyz, tile: &MapTile) -> Packed {
        let start = self.ids.len() as u32;
        let items = &tile.items[..tile.items.len().min(usize::from(u8::MAX))];
        for (index, item) in items.iter().enumerate() {
            self.ids.push(item.id);
            if *item != MapItem::new(item.id) {
                self.special.insert(start + index as u32, item.clone());
            }
        }
        if tile.house_id == 0 {
            self.houses.remove(&at);
        } else {
            self.houses.insert(at, tile.house_id);
        }
        Packed { x: at.0, y: at.1, z: at.2, flags: tile.flags as u8, count: items.len() as u8, start }
    }

    /// Fills `tile` with what is there, with no more memory than it has.
    fn unpack(&self, packed: &Packed, tile: &mut MapTile) {
        tile.flags = u32::from(packed.flags);
        tile.house_id = self.houses.get(&packed.xyz()).copied().unwrap_or(0);
        tile.items.clear();
        for index in packed.start..packed.start + u32::from(packed.count) {
            let plain = || MapItem::new(self.ids[index as usize]);
            tile.items.push(self.special.get(&index).cloned().unwrap_or_else(plain));
        }
    }

    pub fn get(&self, at: &Xyz) -> Option<MapTile> {
        let index = self.list.binary_search_by_key(&(at.2, at.1, at.0), Packed::place).ok()?;
        let mut tile = MapTile::default();
        self.unpack(&self.list[index], &mut tile);
        Some(tile)
    }

    /// Changes a tile that is there; `false` when there is none.
    pub fn mark(&mut self, at: &Xyz, flags: u32) -> bool {
        let found = self.list.binary_search_by_key(&(at.2, at.1, at.0), Packed::place);
        found.map(|index| self.list[index].flags |= flags as u8).is_ok()
    }

    /// Marks every tile bearing one of these items without unpacking the map.
    pub(crate) fn mark_items(&mut self, items: &[u16], flags: u32) {
        if items.is_empty() {
            return;
        }
        for tile in &mut self.list {
            let start = tile.start as usize;
            let ids = &self.ids[start..start + usize::from(tile.count)];
            if ids.iter().any(|id| items.contains(id)) {
                tile.flags |= flags as u8;
            }
        }
    }

    /// Shows every tile, floor by floor, row by row. The quick way through a large map.
    pub fn each(&self, mut see: impl FnMut(Xyz, &MapTile)) {
        let mut tile = MapTile::default();
        for packed in &self.list {
            self.unpack(packed, &mut tile);
            see(packed.xyz(), &tile);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (Xyz, MapTile)> + '_ {
        self.list.iter().map(|packed| {
            let mut tile = MapTile::default();
            self.unpack(packed, &mut tile);
            (packed.xyz(), tile)
        })
    }

    /// The items that are more than an id, with where they lie.
    pub fn special(&self) -> impl Iterator<Item = (Xyz, &MapItem)> {
        self.list.iter().flat_map(move |tile| {
            (tile.start..tile.start + u32::from(tile.count))
                .filter_map(move |index| Some((tile.xyz(), self.special.get(&index)?)))
        })
    }
}

impl PartialEq for Tiles {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Eq for Tiles {}

impl std::fmt::Debug for Tiles {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.len() > 100 {
            return write!(f, "{} tiles", self.len());
        }
        f.debug_map().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor(id: u16) -> MapTile {
        MapTile { items: vec![MapItem::new(id)], ..MapTile::default() }
    }

    #[test]
    fn tiles_come_out_as_they_went_in() {
        let chest = MapItem { id: 7, unique_id: 9, ..MapItem::default() };
        let room = MapTile { flags: tile_flag::PROTECTION_ZONE, house_id: 70_000, items: vec![MapItem::new(1), chest] };
        let mut tiles = Tiles::default();
        for (at, tile) in [((5, 5, 7), room.clone()), ((4, 5, 7), floor(2)), ((9, 9, 6), MapTile::default())] {
            tiles.insert(at, tile);
        }
        assert_eq!(tiles.get(&(5, 5, 7)), Some(room.clone()));
        assert_eq!(tiles.get(&(9, 9, 6)), Some(MapTile::default()));
        assert_eq!(tiles.get(&(5, 5, 6)), None);
        assert_eq!(tiles.iter().map(|(at, _)| at).collect::<Vec<_>>(), [(9, 9, 6), (4, 5, 7), (5, 5, 7)]);
        assert_eq!(tiles.special().map(|(at, item)| (at, item.unique_id)).collect::<Vec<_>>(), [((5, 5, 7), 9)]);
        assert!(tiles.mark(&(4, 5, 7), tile_flag::SCRIPTED) && !tiles.mark(&(0, 0, 0), tile_flag::SCRIPTED));
        assert_eq!(tiles.get(&(4, 5, 7)).unwrap().flags, tile_flag::SCRIPTED);
        // A new tile takes the place of the old one, house and all.
        tiles.insert((5, 5, 7), floor(3));
        assert_eq!((tiles.len(), tiles.get(&(5, 5, 7))), (3, Some(floor(3))));
    }

    #[test]
    fn pushed_in_any_order_the_later_tile_of_a_place_counts() {
        let (mut pushed, mut inserted) = (Tiles::default(), Tiles::default());
        for (at, tile) in [((5, 5, 7), floor(1)), ((4, 5, 7), floor(2)), ((5, 5, 7), floor(3))] {
            pushed.push(at, &tile);
            inserted.insert(at, tile);
        }
        pushed.settle();
        assert_eq!(pushed, inserted);
        let mut seen = Vec::new();
        pushed.each(|at, tile| seen.push((at, tile.items[0].id)));
        assert_eq!(seen, [((4, 5, 7), 2), ((5, 5, 7), 3)]);
    }
}
