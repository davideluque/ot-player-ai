//! The item types of a game: what each item id stands for.
//!
//! Everything (map, loot, shops) is keyed by the id the client sees, so that is
//! the only id kept here.

use std::collections::HashMap;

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

/// Which way a floor-changing item takes whoever steps on it: down a floor, or up
/// a floor and one step (two for the `ALT`s) that way.
pub mod floor {
    pub const DOWN: u8 = 1;
    pub const NORTH: u8 = 2;
    pub const SOUTH: u8 = 4;
    pub const EAST: u8 = 8;
    pub const WEST: u8 = 16;
    pub const SOUTH_ALT: u8 = 32;
    pub const EAST_ALT: u8 = 64;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemType {
    pub id: u16,
    pub group: ItemGroup,
    pub flags: u32,
    /// Ground speed; lower is faster. 0 for anything that is not ground.
    pub speed: u16,
    /// Hundredths of an ounce, as in a shop offer. Zero if unknown.
    pub weight: u32,
    /// 1 to 3 for things drawn above creatures' feet (borders, walls, doors); 0 otherwise.
    pub top_order: u8,
    /// What the item is to the rules of the game.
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

/// What an item is to the rules of the game, as the server's files name it.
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
    /// A kind nobody here has a use for.
    Other,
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

/// What kind of weapon an item is.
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
    /// Worn in the other hand: in worlds that have them, bows shoot what is in it.
    Quiver,
}

/// An item to fight with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arms {
    pub kind: WeaponKind,
    /// How many tiles it reaches; 0 when the server's files do not say.
    pub range: u8,
    /// What it shoots ("arrow", "bolt"), or for ammunition, what it is.
    pub ammo: Option<String>,
    pub two_handed: bool,
    /// Minimum level given by the weapon script, or zero.
    pub level: u32,
    /// Physical attack and the extra damage of the weapon's element.
    pub attack: u32,
    pub elemental: u32,
}

/// Where a piece of equipment is worn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WornOn {
    Head,
    Body,
    Legs,
    Feet,
    /// Beside a weapon that leaves a hand free.
    Shield,
    WeaponHand,
}

/// How good a piece of equipment is, and who may wear it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gear {
    pub on: WornOn,
    /// Armour, defence, or how hard it strikes: to be held only against another
    /// piece of the same `line` for the same place.
    pub worth: u32,
    /// For weapons, the skill they go by ("sword", "wand"); "" for the rest.
    pub line: String,
    pub level: u32,
    /// Lower-case vocation names. Empty: anyone.
    pub vocations: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ItemTypes {
    types: Vec<Option<ItemType>>,
    names: HashMap<u16, String>,
    /// The ids that go by a name, in lower case: bots ask for that all the time.
    ids: HashMap<String, Vec<u16>>,
    arms: HashMap<u16, Arms>,
    gear: HashMap<u16, Gear>,
    has_quivers: bool,
}

impl ItemTypes {
    /// The item with this name, whatever the case; the lowest id when several
    /// share it.
    pub fn id_of(&self, name: &str) -> Option<u16> {
        self.ids.get(&name.to_ascii_lowercase())?.iter().min().copied()
    }

    /// How one fights with this item; `None` for what is no weapon, shield or
    /// ammunition.
    pub fn arms(&self, id: u16) -> Option<&Arms> {
        self.arms.get(&id)
    }

    /// For the readers of servers where bows shoot out of a quiver only. That a
    /// server's items include quivers says nothing: some have them and never use them.
    pub fn shoot_out_of_quivers(&mut self) {
        self.has_quivers = true;
    }

    /// Whether archers of this world shoot out of a quiver.
    pub fn has_quivers(&self) -> bool {
        self.has_quivers
    }

    /// The item's name, or "" when it has none.
    pub fn name(&self, id: u16) -> &str {
        self.names.get(&id).map_or("", String::as_str)
    }

    /// A table built from explicit types.
    pub fn from_types(types: impl IntoIterator<Item = ItemType>) -> Self {
        let mut out = ItemTypes::default();
        for item in types {
            out.add(item);
        }
        out
    }

    /// Puts a type into the table, in place of any that had its id.
    pub fn add(&mut self, item: ItemType) {
        let index = usize::from(item.id);
        if index >= self.types.len() {
            self.types.resize(index + 1, None);
        }
        self.types[index] = Some(item);
    }

    /// Gives an item its name.
    pub fn set_name(&mut self, id: u16, name: &str) {
        if let Some(old) = self.names.insert(id, name.to_string()) {
            self.ids.entry(old.to_ascii_lowercase()).or_default().retain(|one| *one != id);
        }
        self.ids.entry(name.to_ascii_lowercase()).or_default().push(id);
    }

    /// What the item is worth as equipment; `None` for anything else.
    pub fn gear(&self, id: u16) -> Option<&Gear> {
        self.gear.get(&id)
    }

    /// Says what an item is worth as equipment.
    pub fn set_gear(&mut self, id: u16, gear: Gear) {
        self.gear.insert(id, gear);
    }

    /// Says how one fights with an item.
    pub fn set_arms(&mut self, id: u16, arms: Arms) {
        self.arms.insert(id, arms);
    }

    pub fn get(&self, id: u16) -> Option<&ItemType> {
        self.types.get(usize::from(id)).and_then(Option::as_ref)
    }

    pub fn get_mut(&mut self, id: u16) -> Option<&mut ItemType> {
        self.types.get_mut(usize::from(id)).and_then(Option::as_mut)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_subtype_and_stack_class() {
        let types = ItemTypes::from_types([
            ItemType { id: 106, group: ItemGroup::Ground, speed: 150, ..ItemType::default() },
            ItemType { id: 1025, flags: flag::BLOCK_SOLID | flag::ALWAYS_ON_TOP, top_order: 3, ..ItemType::default() },
            ItemType { id: 3031, flags: flag::STACKABLE | flag::PICKUPABLE | flag::MOVEABLE, ..ItemType::default() },
            ItemType { id: 2016, group: ItemGroup::Splash, ..ItemType::default() },
            ItemType { id: 2006, group: ItemGroup::Fluid, flags: flag::PICKUPABLE, ..ItemType::default() },
        ]);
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
    fn names_and_arms_are_found_by_id_and_ids_by_name() {
        let mut types = ItemTypes::from_types([7, 8, 9].map(|id| ItemType { id, ..ItemType::default() }));
        types.set_name(8, "Bow");
        types.set_name(9, "bow");
        let bow = Arms {
            kind: WeaponKind::Distance,
            range: 6,
            ammo: Some("arrow".into()),
            two_handed: true,
            level: 0,
            attack: 0,
            elemental: 0,
        };
        types.set_arms(8, bow.clone());
        assert_eq!(types.id_of("BOW"), Some(8), "the lowest id of those that share the name");
        assert_eq!((types.name(8), types.name(7)), ("Bow", ""));
        assert_eq!((types.arms(8), types.arms(9)), (Some(&bow), None));
        types.set_name(8, "Long Bow");
        assert_eq!((types.id_of("bow"), types.id_of("long bow"), types.id_of("spear")), (Some(9), Some(8), None));
        types.get_mut(7).unwrap().floor = floor::DOWN;
        assert_eq!(types.get(7).unwrap().floor, floor::DOWN);
        assert_eq!(types.len(), 3);
    }
}
