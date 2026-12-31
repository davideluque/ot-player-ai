//! Item types from `items.otb`, and what `items.xml` adds to them.
//!
//! This server family keys everything (map, loot, shops) by the client id, so that is
//! the only id kept here.

use super::tree::{self, Node, Props};
use crate::items::{floor, Arms, Gear, ItemGroup, ItemKind, ItemType, ItemTypes, WeaponKind, WornOn};
use crate::DataError;
use std::path::Path;

/// The group `items.otb` means by this number.
fn group_from_byte(byte: u8) -> Option<ItemGroup> {
    use ItemGroup::*;
    const ALL: [ItemGroup; 15] = [
        None, Ground, Container, Weapon, Ammunition, Armor, Charges, Teleport, MagicField, Writeable, Key, Splash,
        Fluid, Door, Deprecated,
    ];
    ALL.get(usize::from(byte)).copied()
}

/// Which way a floor-changing item leads, from the word `items.xml` has for it.
fn floor_way(word: &str) -> u8 {
    match word.trim().to_ascii_lowercase().as_str() {
        "down" => floor::DOWN,
        "north" => floor::NORTH,
        "south" => floor::SOUTH,
        "east" => floor::EAST,
        "west" => floor::WEST,
        "southalt" => floor::SOUTH_ALT,
        "eastalt" => floor::EAST_ALT,
        _ => 0,
    }
}

/// The `type` an item has in `items.xml`.
fn item_kind(word: &str) -> ItemKind {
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

const ATTR_SERVER_ID: u8 = 0x10;
const ATTR_CLIENT_ID: u8 = 0x11;
const ATTR_SPEED: u8 = 0x14;
const ATTR_TOP_ORDER: u8 = 0x2B;
const ROOT_ATTR_VERSION: u8 = 0x01;

/// Reads `items.otb` and, when it lies next to it, `items.xml`.
pub fn load(otb_path: &Path) -> Result<ItemTypes, DataError> {
    let mut types = from_otb(&crate::read_file(otb_path)?)?;
    let xml_path = otb_path.with_extension("xml");
    if xml_path.exists() {
        apply_xml(&mut types, &String::from_utf8_lossy(&crate::read_file(&xml_path)?))?;
    }
    Ok(types)
}

/// Adds what `items.xml` knows and `items.otb` does not: names, and which items
/// are teleports, magic fields, doors or ways to another floor. Returns how many
/// item types it described.
pub fn apply_xml(types: &mut ItemTypes, xml: &str) -> Result<usize, DataError> {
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
        let mut way = 0;
        let mut weight = None;
        let (mut weapon, mut range, mut ammo, mut two_handed) = (None, 0, None, false);
        for attribute in node.children().filter(|n| n.has_tag_name("attribute")) {
            let value = attribute.attribute("value").unwrap_or("");
            // The server reads these keys without regard to case.
            match attribute.attribute("key").unwrap_or("").to_ascii_lowercase().as_str() {
                "type" => kind = Some(item_kind(value)),
                "floorchange" => {
                    floor_change = true;
                    way |= floor_way(value);
                }
                "walkstack" => no_walk_stack = value.trim() == "0",
                "weight" => weight = value.trim().parse().ok(),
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
                "primarytype" if value.trim().eq_ignore_ascii_case("quivers") => weapon = Some(WeaponKind::Quiver),
                "range" => range = value.trim().parse().unwrap_or(0),
                "ammotype" => ammo = Some(value.trim().to_ascii_lowercase()),
                "slottype" => two_handed = value.trim().eq_ignore_ascii_case("two-handed"),
                _ => {}
            }
        }
        let mut arms = weapon.map(|kind| Arms { kind, range, ammo, two_handed, level: 0, attack: 0, elemental: 0 });
        let gear = equipment(&node, arms.as_mut());
        let name = node.attribute("name").unwrap_or("");
        for id in from..=to {
            let Some(item) = types.get_mut(id) else { continue };
            item.kind = kind.unwrap_or(item.kind);
            item.floor_change |= floor_change;
            item.floor |= way;
            item.no_walk_stack |= no_walk_stack;
            item.weight = weight.unwrap_or(item.weight);
            if !name.is_empty() {
                types.set_name(id, name);
            }
            if let Some(gear) = &gear {
                types.set_gear(id, gear.clone());
            }
            if let Some(arms) = &arms {
                types.set_arms(id, arms.clone());
            }
            described += 1;
        }
    }
    Ok(described)
}

/// What the item is worth as equipment, from its own values and from what its
/// `script` says about who may wear it.
fn equipment(item: &roxmltree::Node, arms: Option<&mut Arms>) -> Option<Gear> {
    let values = |of: &roxmltree::Node| -> Vec<(String, String)> {
        let attributes = of.children().filter(|n| n.has_tag_name("attribute"));
        let pair = |n: roxmltree::Node| {
            Some((n.attribute("key")?.to_ascii_lowercase(), n.attribute("value").unwrap_or("").trim().to_lowercase()))
        };
        attributes.filter_map(pair).collect()
    };
    let is_script = |n: &roxmltree::Node| n.attribute("key").is_some_and(|key| key.eq_ignore_ascii_case("script"));
    let own = values(item);
    let script = item.children().find(is_script).map(|n| values(&n)).unwrap_or_default();
    let find = |list: &[(String, String)], key: &str| list.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let number =
        |list: &[(String, String)], key: &str| find(list, key).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let weapon = find(&own, "weapontype").unwrap_or_default();
    let level = number(&script, "level");
    let mut attack = 0;
    if let Some(arms) = arms {
        let element = ["elementfire", "elementice", "elementearth", "elementenergy", "elementdeath", "elementholy"];
        arms.level = level;
        arms.attack = number(&own, "attack");
        arms.elemental = element.iter().map(|key| number(&own, key)).sum();
        attack = arms.attack + arms.elemental;
    }
    let (on, worth, line) = match weapon.as_str() {
        "sword" | "axe" | "club" => (WornOn::WeaponHand, attack, weapon),
        "wand" => (WornOn::WeaponHand, number(&script, "fromdamage") + number(&script, "todamage"), weapon),
        "shield" => (WornOn::Shield, number(&own, "defense"), String::new()),
        "" => {
            let on = match find(&script, "slot")?.as_str() {
                "head" => WornOn::Head,
                "armor" | "body" => WornOn::Body,
                "legs" => WornOn::Legs,
                "feet" => WornOn::Feet,
                _ => return None,
            };
            (on, number(&own, "armor"), String::new())
        }
        _ => return None,
    };
    // "Druid;true, Elder Druid": what follows the semicolon is for the description.
    let vocations = find(&script, "vocation").unwrap_or_default();
    let vocations = vocations.split(',').filter_map(|v| v.split(';').next()).map(|v| v.trim().to_string());
    let vocations = vocations.filter(|v| !v.is_empty()).collect();
    (worth > 0).then_some(Gear { on, worth, line, level, vocations })
}

pub fn from_otb(bytes: &[u8]) -> Result<ItemTypes, DataError> {
    let root = tree::parse(bytes)?;
    // Nothing is done with the version, but a file whose head is cut short is no item list.
    version(&root)?;
    let mut out = ItemTypes::default();
    for node in &root.children {
        out.add(parse_item(node)?);
    }
    Ok(out)
}

/// The version an `items.otb` says it has: major and minor, zeros when it does not say.
pub fn otb_version(bytes: &[u8]) -> Result<(u32, u32), DataError> {
    version(&tree::parse(bytes)?)
}

fn version(root: &Node) -> Result<(u32, u32), DataError> {
    let mut props = Props::new(&root.props);
    if !props.is_empty() {
        props.u32()?; // flags
        if !props.is_empty() && props.u8()? == ROOT_ATTR_VERSION {
            let len = usize::from(props.u16()?);
            let mut version = Props::new(props.bytes(len)?);
            return Ok((version.u32()?, version.u32()?));
        }
    }
    Ok((0, 0))
}

fn parse_item(node: &Node) -> Result<ItemType, DataError> {
    let group =
        group_from_byte(node.kind).ok_or_else(|| DataError::format(format!("unknown item group {}", node.kind)))?;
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
    use crate::items::flag;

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
        let bytes = write_otb(&sample());
        let types = from_otb(&bytes).unwrap();
        assert_eq!(otb_version(&bytes).unwrap(), (3, 860));
        assert_eq!(types.len(), 6);
        for item in sample() {
            assert_eq!(types.get(item.id), Some(&item));
        }
        assert_eq!(types.get(5), None);
        assert_eq!(types.get(0xFFFF), None);
    }

    #[test]
    fn unknown_group_is_an_error() {
        let bytes = tree::write(
            [0; 4],
            &Node { kind: 0, props: vec![], children: vec![Node { kind: 99, props: vec![0; 4], children: vec![] }] },
        );
        assert!(from_otb(&bytes).is_err());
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
        let described = apply_xml(
            &mut types,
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
	<item id="2120" name="quiver"><attribute key="primarytype" value="quivers" /></item>
	<item id="419" name="wand of ice">
		<attribute key="weaponType" value="wand" />
		<attribute key="script" value="moveevent;weapon">
			<attribute key="level" value="13" />
			<attribute key="fromDamage" value="13" />
			<attribute key="toDamage" value="25" />
			<attribute key="vocation" value="Druid;true, Elder Druid" />
		</attribute>
	</item>
	<item id="293" name="plate armor">
		<attribute key="weight" value="12000" />
		<attribute key="armor" value="10" />
		<attribute key="imbuementslot" value="2"><attribute key="armor" value="99" /></attribute>
		<attribute key="script" value="moveevent"><attribute key="slot" value="armor" /></attribute>
	</item>
	<item id="517" name="arrow">
		<attribute key="weaponType" value="ammunition" />
		<attribute key="ammotype" value="arrow" />
		<attribute key="attack" value="27" />
		<attribute key="elementEarth" value="21" />
		<attribute key="script" value="weapon"><attribute key="level" value="70" /></attribute>
	</item>
</items>"#,
        )
        .unwrap();
        assert_eq!(described, 10);
        let plate = Gear { on: WornOn::Body, worth: 10, line: String::new(), level: 0, vocations: vec![] };
        assert_eq!(types.gear(293), Some(&plate));
        assert_eq!(types.get(293).unwrap().weight, 12_000);
        let vocations = vec!["druid".to_string(), "elder druid".to_string()];
        let wand = Gear { on: WornOn::WeaponHand, worth: 38, line: "wand".into(), level: 13, vocations };
        assert_eq!((types.gear(419), types.gear(516), types.gear(2120)), (Some(&wand), None, None));
        // That there are quivers does not mean that bows need them.
        assert_eq!(types.arms(2120).map(|arms| arms.kind), Some(WeaponKind::Quiver));
        assert!(!types.has_quivers());
        let bow = Arms {
            kind: WeaponKind::Distance,
            range: 6,
            ammo: Some("arrow".into()),
            two_handed: true,
            level: 0,
            attack: 0,
            elemental: 0,
        };
        assert_eq!(types.arms(516), Some(&bow), "what a script says inside does not count");
        assert_eq!(types.arms(517).map(|arms| arms.kind), Some(WeaponKind::Ammunition));
        let arrow = types.arms(517).unwrap();
        assert_eq!((arrow.level, arrow.attack, arrow.elemental), (70, 27, 21));
        assert_eq!(types.arms(293), None);
        assert!(types.get(293).unwrap().floor_change);
        assert_eq!(types.get(293).unwrap().floor, floor::DOWN);
        assert!(types.get(419).unwrap().no_walk_stack);
        assert_eq!(types.get(516).unwrap().kind, ItemKind::Teleport);
        assert_eq!(types.get(517).unwrap().kind, ItemKind::Teleport);
        assert_eq!(types.get(2120).unwrap().kind, ItemKind::MagicField);
        assert_eq!(types.name(517), "arrow");
        assert_eq!(types.name(9999), "");
        assert!(apply_xml(&mut types, "<items><item").is_err());
    }
}
