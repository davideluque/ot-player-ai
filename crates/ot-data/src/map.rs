//! The server's map file (`.otbm`): every tile with its items, the towns and the
//! waypoints. Only what a bot's knowledge needs is kept: item ids, the action and
//! unique ids that mark scripted tiles, teleport destinations, depots and doors.

use crate::tree::{self, Node, Props};
use crate::{DataError, ItemTypes};
use std::collections::HashMap;
use std::path::Path;

const NODE_MAP_DATA: u8 = 2;
const NODE_TILE_AREA: u8 = 4;
const NODE_TILE: u8 = 5;
const NODE_ITEM: u8 = 6;
const NODE_TOWNS: u8 = 12;
const NODE_TOWN: u8 = 13;
const NODE_HOUSE_TILE: u8 = 14;
const NODE_WAYPOINTS: u8 = 15;
const NODE_WAYPOINT: u8 = 16;

const ATTR_DESCRIPTION: u8 = 1;
const ATTR_TILE_FLAGS: u8 = 3;
const ATTR_ACTION_ID: u8 = 4;
const ATTR_UNIQUE_ID: u8 = 5;
const ATTR_TEXT: u8 = 6;
const ATTR_DESC: u8 = 7;
const ATTR_TELE_DEST: u8 = 8;
const ATTR_ITEM: u8 = 9;
const ATTR_DEPOT_ID: u8 = 10;
const ATTR_SPAWN_FILE: u8 = 11;
const ATTR_RUNE_CHARGES: u8 = 12;
const ATTR_HOUSE_FILE: u8 = 13;
const ATTR_HOUSE_DOOR_ID: u8 = 14;
const ATTR_COUNT: u8 = 15;
const ATTR_DURATION: u8 = 16;
const ATTR_DECAYING_STATE: u8 = 17;
const ATTR_WRITTEN_DATE: u8 = 18;
const ATTR_WRITTEN_BY: u8 = 19;
const ATTR_SLEEPER_GUID: u8 = 20;
const ATTR_SLEEP_START: u8 = 21;
const ATTR_CHARGES: u8 = 22;

pub mod tile_flag {
    pub const PROTECTION_ZONE: u32 = 1 << 0;
    pub const NO_PVP_ZONE: u32 = 1 << 2;
    pub const NO_LOGOUT: u32 = 1 << 3;
    pub const PVP_ZONE: u32 = 1 << 4;
    pub(super) const ZONE_IDS: u32 = 1 << 6;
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

fn xyz(p: &mut Props) -> Result<Xyz, DataError> {
    Ok((p.u16()?, p.u16()?, p.u8()?))
}

/// Reads an item's attributes. An attribute this reader does not know ends the
/// reading of that item; what was read so far is kept.
fn read_item_attributes(p: &mut Props, item: &mut MapItem) -> Result<(), DataError> {
    while !p.is_empty() {
        match p.u8()? {
            ATTR_COUNT | ATTR_RUNE_CHARGES | ATTR_DECAYING_STATE => {
                p.u8()?;
            }
            ATTR_ACTION_ID => item.action_id = p.u16()?,
            ATTR_UNIQUE_ID => item.unique_id = p.u16()?,
            ATTR_TEXT => item.text = p.string()?,
            ATTR_DESC | ATTR_WRITTEN_BY => {
                p.string()?;
            }
            ATTR_TELE_DEST => item.teleport_to = Some(xyz(p)?),
            ATTR_DEPOT_ID => item.depot_id = Some(p.u16()?),
            ATTR_HOUSE_DOOR_ID => item.house_door_id = Some(p.u8()?),
            ATTR_CHARGES => {
                p.u16()?;
            }
            ATTR_DURATION | ATTR_WRITTEN_DATE | ATTR_SLEEPER_GUID | ATTR_SLEEP_START => {
                p.u32()?;
            }
            _ => break,
        }
    }
    Ok(())
}

fn read_item(node: &Node, inline_count: &dyn Fn(u16) -> bool) -> Result<MapItem, DataError> {
    let mut p = Props::new(&node.props);
    let mut item = MapItem::new(p.u16()?);
    if inline_count(item.id) {
        p.u8()?;
    }
    read_item_attributes(&mut p, &mut item)?;
    Ok(item)
}

fn read_tile(node: &Node, base: Xyz, inline_count: &dyn Fn(u16) -> bool) -> Result<(Xyz, MapTile), DataError> {
    let mut p = Props::new(&node.props);
    let pos = (base.0.wrapping_add(u16::from(p.u8()?)), base.1.wrapping_add(u16::from(p.u8()?)), base.2);
    let mut tile = MapTile::default();
    if node.kind == NODE_HOUSE_TILE {
        tile.house_id = p.u32()?;
    }
    while !p.is_empty() {
        match p.u8()? {
            ATTR_TILE_FLAGS => {
                tile.flags = p.u32()?;
                if tile.flags & tile_flag::ZONE_IDS != 0 {
                    // A list of zone ids, ended by a zero.
                    while p.u16()? != 0 {}
                }
            }
            ATTR_ITEM => tile.items.push(MapItem::new(p.u16()?)),
            _ => return Err(DataError::format(format!("unknown tile attribute at {pos:?}"))),
        }
    }
    for child in &node.children {
        if child.kind == NODE_ITEM {
            // Things inside a container on the map are of no interest here.
            tile.items.push(read_item(child, inline_count)?);
        }
    }
    Ok((pos, tile))
}

impl Map {
    pub fn load(path: &Path, items: &ItemTypes) -> Result<Map, DataError> {
        Map::from_otbm(&crate::read_file(path)?, items)
    }

    pub fn from_otbm(bytes: &[u8], items: &ItemTypes) -> Result<Map, DataError> {
        let root = tree::parse(bytes)?;
        let mut header = Props::new(&root.props);
        let version = header.u32()?;
        let mut map = Map { width: header.u16()?, height: header.u16()?, ..Map::default() };
        // The first version of the format wrote the count of a stackable or fluid item
        // right after its id.
        let inline_count = move |id: u16| version == 0 && items.has_wire_subtype(id);
        let data = root
            .children
            .iter()
            .find(|n| n.kind == NODE_MAP_DATA)
            .ok_or_else(|| DataError::format("the map has no data node"))?;
        let mut p = Props::new(&data.props);
        while !p.is_empty() {
            match p.u8()? {
                ATTR_DESCRIPTION => map.description = p.string()?,
                ATTR_SPAWN_FILE => map.spawn_file = p.string()?,
                ATTR_HOUSE_FILE => map.house_file = p.string()?,
                _ => return Err(DataError::format("unknown map header attribute")),
            }
        }
        for node in &data.children {
            match node.kind {
                NODE_TILE_AREA => {
                    let base = xyz(&mut Props::new(&node.props))?;
                    for tile_node in &node.children {
                        if matches!(tile_node.kind, NODE_TILE | NODE_HOUSE_TILE) {
                            let (pos, tile) = read_tile(tile_node, base, &inline_count)?;
                            map.tiles.insert(pos, tile);
                        }
                    }
                }
                NODE_TOWNS => {
                    for town in node.children.iter().filter(|n| n.kind == NODE_TOWN) {
                        let mut p = Props::new(&town.props);
                        map.towns.push(Town { id: p.u32()?, name: p.string()?, temple: xyz(&mut p)? });
                    }
                }
                NODE_WAYPOINTS => {
                    for waypoint in node.children.iter().filter(|n| n.kind == NODE_WAYPOINT) {
                        let mut p = Props::new(&waypoint.props);
                        map.waypoints.push((p.string()?, xyz(&mut p)?));
                    }
                }
                _ => {}
            }
        }
        Ok(map)
    }

    /// Writes a map file. For tests and tools: servers ship their own.
    pub fn to_otbm(&self) -> Vec<u8> {
        // Latin-1, as the game's files are.
        fn text(out: &mut Vec<u8>, s: &str) {
            let bytes: Vec<u8> = s.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect();
            out.extend((bytes.len() as u16).to_le_bytes());
            out.extend(bytes);
        }
        fn pos(out: &mut Vec<u8>, p: Xyz) {
            out.extend(p.0.to_le_bytes());
            out.extend(p.1.to_le_bytes());
            out.push(p.2);
        }
        let mut header = Vec::new();
        header.extend(2u32.to_le_bytes());
        header.extend(self.width.to_le_bytes());
        header.extend(self.height.to_le_bytes());
        header.extend([0u8; 8]);
        let mut data = Node { kind: NODE_MAP_DATA, props: Vec::new(), children: Vec::new() };
        data.props.push(ATTR_DESCRIPTION);
        text(&mut data.props, &self.description);
        data.props.push(ATTR_SPAWN_FILE);
        text(&mut data.props, &self.spawn_file);
        data.props.push(ATTR_HOUSE_FILE);
        text(&mut data.props, &self.house_file);
        let mut positions: Vec<&Xyz> = self.tiles.keys().collect();
        positions.sort_by_key(|p| (p.2, p.0 & 0xFF00, p.1 & 0xFF00, p.0, p.1));
        let mut areas: Vec<(Xyz, Node)> = Vec::new();
        for p in positions {
            let base = (p.0 & 0xFF00, p.1 & 0xFF00, p.2);
            if areas.last().is_none_or(|(b, _)| *b != base) {
                let mut props = Vec::new();
                pos(&mut props, base);
                areas.push((base, Node { kind: NODE_TILE_AREA, props, children: Vec::new() }));
            }
            let tile = &self.tiles[p];
            let mut node = Node {
                kind: if tile.house_id != 0 { NODE_HOUSE_TILE } else { NODE_TILE },
                props: vec![(p.0 & 0xFF) as u8, (p.1 & 0xFF) as u8],
                children: Vec::new(),
            };
            if tile.house_id != 0 {
                node.props.extend(tile.house_id.to_le_bytes());
            }
            if tile.flags != 0 {
                node.props.push(ATTR_TILE_FLAGS);
                node.props.extend((tile.flags & !tile_flag::ZONE_IDS).to_le_bytes());
            }
            for item in &tile.items {
                let mut props = item.id.to_le_bytes().to_vec();
                if item.action_id != 0 {
                    props.push(ATTR_ACTION_ID);
                    props.extend(item.action_id.to_le_bytes());
                }
                if item.unique_id != 0 {
                    props.push(ATTR_UNIQUE_ID);
                    props.extend(item.unique_id.to_le_bytes());
                }
                if !item.text.is_empty() {
                    props.push(ATTR_TEXT);
                    text(&mut props, &item.text);
                }
                if let Some(dest) = item.teleport_to {
                    props.push(ATTR_TELE_DEST);
                    pos(&mut props, dest);
                }
                if let Some(depot) = item.depot_id {
                    props.push(ATTR_DEPOT_ID);
                    props.extend(depot.to_le_bytes());
                }
                if let Some(door) = item.house_door_id {
                    props.push(ATTR_HOUSE_DOOR_ID);
                    props.push(door);
                }
                node.children.push(Node { kind: NODE_ITEM, props, children: Vec::new() });
            }
            areas.last_mut().unwrap().1.children.push(node);
        }
        data.children.extend(areas.into_iter().map(|(_, node)| node));
        let mut towns = Node { kind: NODE_TOWNS, props: Vec::new(), children: Vec::new() };
        for town in &self.towns {
            let mut props = town.id.to_le_bytes().to_vec();
            text(&mut props, &town.name);
            pos(&mut props, town.temple);
            towns.children.push(Node { kind: NODE_TOWN, props, children: Vec::new() });
        }
        data.children.push(towns);
        let mut waypoints = Node { kind: NODE_WAYPOINTS, props: Vec::new(), children: Vec::new() };
        for (name, at) in &self.waypoints {
            let mut props = Vec::new();
            text(&mut props, name);
            pos(&mut props, *at);
            waypoints.children.push(Node { kind: NODE_WAYPOINT, props, children: Vec::new() });
        }
        data.children.push(waypoints);
        tree::write(*b"OTBM", &Node { kind: 0, props: header, children: vec![data] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_survives_writing_and_reading() {
        let mut map = Map {
            width: 2048,
            height: 2048,
            description: "test".into(),
            spawn_file: "w-spawn.xml".into(),
            house_file: "w-house.xml".into(),
            ..Map::default()
        };
        map.towns.push(Town { id: 1, name: "Classic City".into(), temple: (1000, 1000, 7) });
        map.waypoints.push(("depot".into(), (1010, 1002, 7)));
        map.tiles.insert(
            (1000, 1000, 7),
            MapTile { flags: tile_flag::PROTECTION_ZONE, house_id: 0, items: vec![MapItem::new(410)] },
        );
        let teleport = MapItem { id: 1387, action_id: 1957, teleport_to: Some((1053, 1324, 6)), ..MapItem::default() };
        map.tiles.insert((1003, 1001, 7), MapTile { flags: 0, house_id: 0, items: vec![MapItem::new(499), teleport] });
        let locker =
            MapItem { id: 2591, depot_id: Some(1), unique_id: 0xFEFF, text: "x\u{fd}y".into(), ..MapItem::default() };
        map.tiles.insert(
            (255, 256, 6),
            MapTile {
                flags: 0,
                house_id: 77,
                items: vec![
                    MapItem::new(500),
                    locker,
                    MapItem { id: 1210, house_door_id: Some(3), ..MapItem::default() },
                ],
            },
        );
        let bytes = map.to_otbm();
        assert_eq!(Map::from_otbm(&bytes, &ItemTypes::default()).unwrap(), map);
        assert!(map.tiles[&(1000, 1000, 7)].is_protection_zone());
        // Truncated files are errors, not panics.
        for cut in [3, 10, bytes.len() / 2, bytes.len() - 1] {
            assert!(Map::from_otbm(&bytes[..cut], &ItemTypes::default()).is_err());
        }
    }
}
