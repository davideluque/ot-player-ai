//! A game's map: every tile with its items, the towns and the waypoints. Only what
//! a bot's knowledge needs is kept: item ids, the action and unique ids that mark
//! scripted tiles, teleport destinations, depots and doors.

use std::collections::HashMap;

pub mod tile_flag {
    pub const PROTECTION_ZONE: u32 = 1 << 0;
    pub const NO_PVP_ZONE: u32 = 1 << 2;
    pub const NO_LOGOUT: u32 = 1 << 3;
    pub const PVP_ZONE: u32 = 1 << 4;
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
    pub tiles: HashMap<Xyz, MapTile>,
    pub towns: Vec<Town>,
    pub waypoints: Vec<(String, Xyz)>,
}
