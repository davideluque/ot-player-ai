//! Item types from `items.otb`.
//!
//! This server family keys everything (map, loot, shops) by the client id, so that is
//! the only id kept here.

use crate::tree::{self, Node, Props};
use crate::DataError;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ItemGroup {
    #[default]
    None,
    Ground,
    Container,
    Weapon,
    Ammunition,
    Armor,
    Charges,
    Teleport,
    MagicField,
    Writeable,
    Key,
    Splash,
    Fluid,
    Door,
    Deprecated,
}

impl ItemGroup {
    fn from_byte(byte: u8) -> Option<Self> {
        use ItemGroup::*;
        const ALL: [ItemGroup; 15] = [
            None, Ground, Container, Weapon, Ammunition, Armor, Charges, Teleport, MagicField, Writeable, Key, Splash,
            Fluid, Door, Deprecated,
        ];
        ALL.get(usize::from(byte)).copied()
    }
}

pub mod flag {
    pub const BLOCK_SOLID: u32 = 1 << 0;
    pub const BLOCK_PROJECTILE: u32 = 1 << 1;
    pub const BLOCK_PATHFIND: u32 = 1 << 2;
    pub const HAS_HEIGHT: u32 = 1 << 3;
    pub const USEABLE: u32 = 1 << 4;
    pub const PICKUPABLE: u32 = 1 << 5;
    pub const MOVEABLE: u32 = 1 << 6;
    pub const STACKABLE: u32 = 1 << 7;
    pub const ALWAYS_ON_TOP: u32 = 1 << 13;
    pub const READABLE: u32 = 1 << 14;
    pub const ROTATABLE: u32 = 1 << 15;
    pub const HANGABLE: u32 = 1 << 16;
    pub const FORCE_USE: u32 = 1 << 26;
}

/// Which way a floor-changing item takes whoever steps on it, as `items.xml`
/// says it: down a floor, or up a floor and one step (two for the `ALT`s) that way.
pub mod floor {
    pub const DOWN: u8 = 1;
    pub const NORTH: u8 = 2;
    pub const SOUTH: u8 = 4;
    pub const EAST: u8 = 8;
    pub const WEST: u8 = 16;
    pub const SOUTH_ALT: u8 = 32;
    pub const EAST_ALT: u8 = 64;

    pub fn parse(word: &str) -> u8 {
        match word.trim().to_ascii_lowercase().as_str() {
            "down" => DOWN,
            "north" => NORTH,
            "south" => SOUTH,
            "east" => EAST,
            "west" => WEST,
            "southalt" => SOUTH_ALT,
            "eastalt" => EAST_ALT,
            _ => 0,
        }
    }
}

const ATTR_SERVER_ID: u8 = 0x10;
const ATTR_CLIENT_ID: u8 = 0x11;
const ATTR_SPEED: u8 = 0x14;
const ATTR_TOP_ORDER: u8 = 0x2B;
const ROOT_ATTR_VERSION: u8 = 0x01;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemType {
    pub id: u16,
    pub group: ItemGroup,
    pub flags: u32,
    /// Ground speed; lower is faster. 0 for anything that is not ground.
    pub speed: u16,
    /// 1 to 3 for things drawn above creatures' feet (borders, walls, doors); 0 otherwise.
    pub top_order: u8,
    /// What `items.xml` says the item is. `items.otb` alone does not tell.
    pub kind: ItemKind,
    /// Stepping on it takes a creature to another floor: a hole, a ramp, stairs.
    pub floor_change: bool,
    /// Which way it takes one: bits of [`floor`]. Zero for an item that changes
    /// floors in a way only a script knows (a ladder).
    pub floor: u8,
    /// Ground on which a player cannot walk through another player, even where the
    /// server otherwise allows that.
    pub no_walk_stack: bool,
}

/// The `type` an item has in `items.xml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ItemKind {
    #[default]
    Plain,
    Teleport,
    MagicField,
    Door,
    Depot,
    Mailbox,
    TrashHolder,
    Bed,
    Container,
    Key,
    Rune,
    /// A type this reader has no use for.
    Other,
}

impl ItemKind {
    fn parse(word: &str) -> ItemKind {
        match word.to_ascii_lowercase().as_str() {
            "teleport" => ItemKind::Teleport,
            "magicfield" => ItemKind::MagicField,
            "door" => ItemKind::Door,
            "depot" => ItemKind::Depot,
            "mailbox" => ItemKind::Mailbox,
            "trashholder" => ItemKind::TrashHolder,
            "bed" => ItemKind::Bed,
            "container" => ItemKind::Container,
            "key" => ItemKind::Key,
            "rune" => ItemKind::Rune,
            _ => ItemKind::Other,
        }
    }
}

impl ItemType {
    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    pub fn is_ground(&self) -> bool {
        self.group == ItemGroup::Ground
    }

    pub fn is_stackable(&self) -> bool {
        self.has(flag::STACKABLE)
    }

    /// Whether the item travels with a count or fluid byte after its id.
    pub fn has_wire_subtype(&self) -> bool {
        self.is_stackable() || matches!(self.group, ItemGroup::Splash | ItemGroup::Fluid)
    }

    /// Where a new thing of this type lands in a tile's stack: ground first, then
    /// top-order items, then creatures, then everything else.
    pub fn stack_class(&self) -> StackClass {
        if self.is_ground() {
            StackClass::Ground
        } else if self.has(flag::ALWAYS_ON_TOP) {
            StackClass::Top(self.top_order)
        } else {
            StackClass::Down
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StackClass {
    Ground,
    Top(u8),
    Down,
}

/// What kind of weapon an item is, in the words of `items.xml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeaponKind {
    /// Sword, axe, club or fist: for fighting next to the foe.
    Melee,
    /// Bows, crossbows, and what is thrown.
    Distance,
    /// Wands and rods.
    Wand,
    Shield,
    /// Arrows, bolts: what a distance weapon shoots.
    Ammunition,
}

/// An item to fight with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arms {
    pub kind: WeaponKind,
    /// How many tiles it reaches; 0 when the file does not say.
    pub range: u8,
    /// What it shoots ("arrow", "bolt"), or for ammunition, what it is.
    pub ammo: Option<String>,
    pub two_handed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ItemTypes {
    types: Vec<Option<ItemType>>,
    names: HashMap<u16, String>,
    arms: HashMap<u16, Arms>,
    pub otb_major: u32,
    pub otb_minor: u32,
}

impl ItemTypes {
    /// Reads `items.otb` and, when it lies next to it, `items.xml`.
    pub fn load(otb_path: &Path) -> Result<Self, DataError> {
        let mut types = Self::from_otb(&crate::read_file(otb_path)?)?;
        let xml_path = otb_path.with_extension("xml");
        if xml_path.exists() {
            types.apply_xml(&String::from_utf8_lossy(&crate::read_file(&xml_path)?))?;
        }
        Ok(types)
    }

    /// Adds what `items.xml` knows and `items.otb` does not: names, and which items
    /// are teleports, magic fields, doors or ways to another floor. Returns how many
    /// item types it described.
    pub fn apply_xml(&mut self, xml: &str) -> Result<usize, DataError> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| DataError::format(format!("items.xml: {e}")))?;
        let mut described = 0;
        for node in doc.root_element().children().filter(|n| n.has_tag_name("item")) {
            let number = |name: &str| node.attribute(name).and_then(|v| v.trim().parse::<u16>().ok());
            let (from, to) = match (number("id"), number("fromid"), number("toid")) {
                (Some(id), _, _) => (id, id),
                (None, Some(from), Some(to)) if from <= to => (from, to),
                _ => continue,
            };
            let (mut kind, mut floor_change, mut no_walk_stack) = (None, false, false);
            let mut floor_way = 0;
            let (mut weapon, mut range, mut ammo, mut two_handed) = (None, 0, None, false);
            for attribute in node.children().filter(|n| n.has_tag_name("attribute")) {
                let value = attribute.attribute("value").unwrap_or("");
                // The server reads these keys without regard to case.
                match attribute.attribute("key").unwrap_or("").to_ascii_lowercase().as_str() {
                    "type" => kind = Some(ItemKind::parse(value)),
                    "floorchange" => {
                        floor_change = true;
                        floor_way |= floor::parse(value);
                    }
                    "walkstack" => no_walk_stack = value.trim() == "0",
                    "weapontype" => {
                        weapon = match value.trim().to_ascii_lowercase().as_str() {
                            "sword" | "axe" | "club" | "fist" => Some(WeaponKind::Melee),
                            "distance" => Some(WeaponKind::Distance),
                            "wand" => Some(WeaponKind::Wand),
                            "shield" => Some(WeaponKind::Shield),
                            "ammunition" | "ammo" => Some(WeaponKind::Ammunition),
                            _ => None,
                        }
                    }
                    "range" => range = value.trim().parse().unwrap_or(0),
                    "ammotype" => ammo = Some(value.trim().to_ascii_lowercase()),
                    "slottype" => two_handed = value.trim().eq_ignore_ascii_case("two-handed"),
                    _ => {}
                }
            }
            let name = node.attribute("name").unwrap_or("");
            for id in from..=to {
                let Some(Some(item)) = self.types.get_mut(usize::from(id)) else { continue };
                item.kind = kind.unwrap_or(item.kind);
                item.floor_change |= floor_change;
                item.floor |= floor_way;
                item.no_walk_stack |= no_walk_stack;
                if !name.is_empty() {
                    self.names.insert(id, name.to_string());
                }
                if let Some(kind) = weapon {
                    self.arms.insert(id, Arms { kind, range, ammo: ammo.clone(), two_handed });
                }
                described += 1;
            }
        }
        Ok(described)
    }

    /// The item with this name in `items.xml`, whatever the case; the lowest id
    /// when several share it.
    pub fn id_of(&self, name: &str) -> Option<u16> {
        self.names.iter().filter(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(id, _)| *id).min()
    }

    /// What `items.xml` says about fighting with this item; `None` for what is
    /// no weapon, shield or ammunition.
    pub fn arms(&self, id: u16) -> Option<&Arms> {
        self.arms.get(&id)
    }

    /// The item's name from `items.xml`, or "" when it has none.
    pub fn name(&self, id: u16) -> &str {
        self.names.get(&id).map_or("", String::as_str)
    }

    pub fn from_otb(bytes: &[u8]) -> Result<Self, DataError> {
        let root = tree::parse(bytes)?;
        let mut out = ItemTypes::default();
        let mut props = Props::new(&root.props);
        if !props.is_empty() {
            props.u32()?; // flags
            if !props.is_empty() && props.u8()? == ROOT_ATTR_VERSION {
                let len = usize::from(props.u16()?);
                let mut version = Props::new(props.bytes(len)?);
                out.otb_major = version.u32()?;
                out.otb_minor = version.u32()?;
            }
        }
        for node in &root.children {
            let item = parse_item(node)?;
            let index = usize::from(item.id);
            if index >= out.types.len() {
                out.types.resize(index + 1, None);
            }
            out.types[index] = Some(item);
        }
        Ok(out)
    }

    /// For tests and tools: a table built from explicit types.
    pub fn from_types(types: impl IntoIterator<Item = ItemType>) -> Self {
        let mut out = ItemTypes::default();
        for item in types {
            let index = usize::from(item.id);
            if index >= out.types.len() {
                out.types.resize(index + 1, None);
            }
            out.types[index] = Some(item);
        }
        out
    }

    pub fn get(&self, id: u16) -> Option<&ItemType> {
        self.types.get(usize::from(id)).and_then(Option::as_ref)
    }

    pub fn len(&self) -> usize {
        self.types.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = &ItemType> {
        self.types.iter().flatten()
    }

    pub fn has_wire_subtype(&self, id: u16) -> bool {
        self.get(id).is_some_and(ItemType::has_wire_subtype)
    }
}

fn parse_item(node: &Node) -> Result<ItemType, DataError> {
    let group = ItemGroup::from_byte(node.kind)
        .ok_or_else(|| DataError::format(format!("unknown item group {}", node.kind)))?;
    let mut props = Props::new(&node.props);
    let mut item = ItemType { group, flags: props.u32()?, ..ItemType::default() };
    while !props.is_empty() {
        let attr = props.u8()?;
        let len = usize::from(props.u16()?);
        let mut data = Props::new(props.bytes(len)?);
        match attr {
            ATTR_CLIENT_ID => item.id = data.u16()?,
            ATTR_SPEED => item.speed = data.u16()?,
            ATTR_TOP_ORDER => item.top_order = data.u8()?,
            // The old server id is ignored: this server family uses client ids only.
            ATTR_SERVER_ID => {}
            _ => {}
        }
    }
    Ok(item)
}

/// Writes an `items.otb` holding `types`. For tests and tools.
pub fn write_otb(types: &[ItemType]) -> Vec<u8> {
    let mut root_props = vec![0, 0, 0, 0, ROOT_ATTR_VERSION, 140, 0];
    root_props.extend_from_slice(&3u32.to_le_bytes());
    root_props.extend_from_slice(&860u32.to_le_bytes());
    root_props.resize(7 + 140, 0);
    let children = types
        .iter()
        .map(|t| {
            let mut props = t.flags.to_le_bytes().to_vec();
            props.extend_from_slice(&[ATTR_SERVER_ID, 2, 0]);
            props.extend_from_slice(&t.id.to_le_bytes());
            props.extend_from_slice(&[ATTR_CLIENT_ID, 2, 0]);
            props.extend_from_slice(&t.id.to_le_bytes());
            if t.speed != 0 {
                props.extend_from_slice(&[ATTR_SPEED, 2, 0]);
                props.extend_from_slice(&t.speed.to_le_bytes());
            }
            if t.top_order != 0 {
                props.extend_from_slice(&[ATTR_TOP_ORDER, 1, 0, t.top_order]);
            }
            Node { kind: t.group as u8, props, children: Vec::new() }
        })
        .collect();
    tree::write([0; 4], &Node { kind: 0, props: root_props, children })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<ItemType> {
        vec![
            ItemType { id: 106, group: ItemGroup::Ground, flags: 0, speed: 150, top_order: 0, ..ItemType::default() },
            ItemType {
                id: 1025,
                group: ItemGroup::None,
                flags: flag::BLOCK_SOLID | flag::ALWAYS_ON_TOP,
                speed: 0,
                top_order: 3,
                ..ItemType::default()
            },
            ItemType {
                id: 3031,
                group: ItemGroup::None,
                flags: flag::STACKABLE | flag::PICKUPABLE | flag::MOVEABLE,
                speed: 0,
                top_order: 0,
                ..ItemType::default()
            },
            ItemType { id: 2016, group: ItemGroup::Splash, flags: 0, speed: 0, top_order: 0, ..ItemType::default() },
            ItemType {
                id: 2006,
                group: ItemGroup::Fluid,
                flags: flag::PICKUPABLE,
                speed: 0,
                top_order: 0,
                ..ItemType::default()
            },
            // An id that contains the node markers, to exercise escaping.
            ItemType {
                id: 0xFEFF,
                group: ItemGroup::Container,
                flags: 0xFD,
                speed: 0,
                top_order: 0,
                ..ItemType::default()
            },
        ]
    }

    #[test]
    fn otb_round_trip() {
        let types = ItemTypes::from_otb(&write_otb(&sample())).unwrap();
        assert_eq!((types.otb_major, types.otb_minor), (3, 860));
        assert_eq!(types.len(), 6);
        for item in sample() {
            assert_eq!(types.get(item.id), Some(&item));
        }
        assert_eq!(types.get(5), None);
        assert_eq!(types.get(0xFFFF), None);
    }

    #[test]
    fn wire_subtype_and_stack_class() {
        let types = ItemTypes::from_types(sample());
        assert!(!types.has_wire_subtype(106));
        assert!(types.has_wire_subtype(3031));
        assert!(types.has_wire_subtype(2016));
        assert!(types.has_wire_subtype(2006));
        assert!(!types.has_wire_subtype(9999));
        assert_eq!(types.get(106).unwrap().stack_class(), StackClass::Ground);
        assert_eq!(types.get(1025).unwrap().stack_class(), StackClass::Top(3));
        assert_eq!(types.get(3031).unwrap().stack_class(), StackClass::Down);
        assert!(StackClass::Ground < StackClass::Top(1) && StackClass::Top(3) < StackClass::Down);
    }

    #[test]
    fn unknown_group_is_an_error() {
        let bytes = tree::write(
            [0; 4],
            &Node { kind: 0, props: vec![], children: vec![Node { kind: 99, props: vec![0; 4], children: vec![] }] },
        );
        assert!(ItemTypes::from_otb(&bytes).is_err());
    }

    #[test]
    fn the_xml_file_adds_what_the_binary_file_lacks() {
        let ground = |id| ItemType { id, group: ItemGroup::Ground, speed: 150, ..ItemType::default() };
        let mut types = ItemTypes::from_types([
            ground(293),
            ground(419),
            ground(516),
            ground(517),
            ItemType { id: 2120, ..ItemType::default() },
        ]);
        let described = types
            .apply_xml(
                r#"<?xml version='1.0' encoding='utf-8'?>
<items>
	<item id="293" name="grass"><attribute key="floorchange" value="down" /></item>
	<item id="419" name="floor"><attribute key="walkStack" value="0" /></item>
	<item fromid="516" toid="518" article="a" name="carved stone tile"><attribute key="Type" value="teleport" /></item>
	<item id="2120" article="a" name="fire field"><attribute key="type" value="magicfield" /></item>
	<item id="9999" name="not in the binary file" />
	<item name="no id at all" />
	<item id="516" name="bow">
		<attribute key="weaponType" value="distance" />
		<attribute key="slotType" value="two-handed" />
		<attribute key="ammotype" value="arrow" />
		<attribute key="range" value="6" />
		<attribute key="script" value="moveevent;weapon">
			<attribute key="weaponType" value="sword" />
		</attribute>
	</item>
	<item id="517" name="arrow">
		<attribute key="weaponType" value="ammunition" />
		<attribute key="ammotype" value="arrow" />
	</item>
</items>"#,
            )
            .unwrap();
        assert_eq!(described, 7);
        let bow = Arms { kind: WeaponKind::Distance, range: 6, ammo: Some("arrow".into()), two_handed: true };
        assert_eq!(types.arms(516), Some(&bow), "what a script says inside does not count");
        assert_eq!(types.arms(517).map(|arms| arms.kind), Some(WeaponKind::Ammunition));
        assert_eq!(types.arms(293), None);
        assert!(types.get(293).unwrap().floor_change);
        assert_eq!(types.get(293).unwrap().floor, floor::DOWN);
        assert!(types.get(419).unwrap().no_walk_stack);
        assert_eq!(types.get(516).unwrap().kind, ItemKind::Teleport);
        assert_eq!(types.get(517).unwrap().kind, ItemKind::Teleport);
        assert_eq!(types.get(2120).unwrap().kind, ItemKind::MagicField);
        assert_eq!(types.name(517), "arrow");
        assert_eq!(types.name(9999), "");
        assert!(types.apply_xml("<items><item").is_err());
    }
}
