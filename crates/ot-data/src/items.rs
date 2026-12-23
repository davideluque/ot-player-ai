//! Item types from `items.otb`.
//!
//! This server family keys everything (map, loot, shops) by the client id, so that is
//! the only id kept here.

use crate::tree::{self, Node, Props};
use crate::DataError;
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

#[derive(Clone, Debug, Default)]
pub struct ItemTypes {
    types: Vec<Option<ItemType>>,
    pub otb_major: u32,
    pub otb_minor: u32,
}

impl ItemTypes {
    pub fn load(otb_path: &Path) -> Result<Self, DataError> {
        Self::from_otb(&crate::read_file(otb_path)?)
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
            ItemType { id: 106, group: ItemGroup::Ground, flags: 0, speed: 150, top_order: 0 },
            ItemType {
                id: 1025,
                group: ItemGroup::None,
                flags: flag::BLOCK_SOLID | flag::ALWAYS_ON_TOP,
                speed: 0,
                top_order: 3,
            },
            ItemType {
                id: 3031,
                group: ItemGroup::None,
                flags: flag::STACKABLE | flag::PICKUPABLE | flag::MOVEABLE,
                speed: 0,
                top_order: 0,
            },
            ItemType { id: 2016, group: ItemGroup::Splash, flags: 0, speed: 0, top_order: 0 },
            ItemType { id: 2006, group: ItemGroup::Fluid, flags: flag::PICKUPABLE, speed: 0, top_order: 0 },
            // An id that contains the node markers, to exercise escaping.
            ItemType { id: 0xFEFF, group: ItemGroup::Container, flags: 0xFD, speed: 0, top_order: 0 },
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
}
