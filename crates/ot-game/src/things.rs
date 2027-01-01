//! Value types shared by both directions of the protocol.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Position {
    pub x: u16,
    pub y: u16,
    pub z: u8,
}

impl Position {
    pub const fn new(x: u16, y: u16, z: u8) -> Self {
        Self { x, y, z }
    }

    /// The neighbour in `dir`, on the same floor. `None` at the edge of the map.
    pub fn step(self, dir: Direction) -> Option<Self> {
        let (dx, dy) = dir.delta();
        self.offset(dx, dy)
    }

    pub fn offset(self, dx: i32, dy: i32) -> Option<Self> {
        let x = u16::try_from(i32::from(self.x) + dx).ok()?;
        let y = u16::try_from(i32::from(self.y) + dy).ok()?;
        Some(Self { x, y, z: self.z })
    }

    /// Steps needed with diagonal moves allowed, ignoring floors.
    pub fn distance(self, other: Self) -> u32 {
        let dx = (i32::from(self.x) - i32::from(other.x)).unsigned_abs();
        let dy = (i32::from(self.y) - i32::from(other.y)).unsigned_abs();
        dx.max(dy)
    }

    pub fn is_adjacent(self, other: Self) -> bool {
        self.z == other.z && self != other && self.distance(other) == 1
    }

    /// The direction of the single step from `self` to `other`, if they touch.
    pub fn direction_to(self, other: Self) -> Option<Direction> {
        let dx = (i32::from(other.x) - i32::from(self.x)).signum();
        let dy = (i32::from(other.y) - i32::from(self.y)).signum();
        Direction::from_delta(dx, dy)
    }
}

impl std::fmt::Display for Position {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{},{},{}", self.x, self.y, self.z)
    }
}

// Written the way `name` says them: "northeast", as the behavior files do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    North,
    East,
    South,
    West,
    NorthEast,
    SouthEast,
    SouthWest,
    NorthWest,
}

impl Direction {
    pub const ALL: [Direction; 8] = [
        Direction::North,
        Direction::East,
        Direction::South,
        Direction::West,
        Direction::NorthEast,
        Direction::SouthEast,
        Direction::SouthWest,
        Direction::NorthWest,
    ];
    pub const CARDINAL: [Direction; 4] = [Direction::North, Direction::East, Direction::South, Direction::West];

    pub const fn delta(self) -> (i32, i32) {
        match self {
            Direction::North => (0, -1),
            Direction::East => (1, 0),
            Direction::South => (0, 1),
            Direction::West => (-1, 0),
            Direction::NorthEast => (1, -1),
            Direction::SouthEast => (1, 1),
            Direction::SouthWest => (-1, 1),
            Direction::NorthWest => (-1, -1),
        }
    }

    pub fn from_delta(dx: i32, dy: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.delta() == (dx, dy))
    }

    pub const fn is_diagonal(self) -> bool {
        !matches!(self, Direction::North | Direction::East | Direction::South | Direction::West)
    }

    pub const fn opposite(self) -> Self {
        match self {
            Direction::North => Direction::South,
            Direction::East => Direction::West,
            Direction::South => Direction::North,
            Direction::West => Direction::East,
            Direction::NorthEast => Direction::SouthWest,
            Direction::SouthEast => Direction::NorthWest,
            Direction::SouthWest => Direction::NorthEast,
            Direction::NorthWest => Direction::SouthEast,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Direction::North => "north",
            Direction::East => "east",
            Direction::South => "south",
            Direction::West => "west",
            Direction::NorthEast => "northeast",
            Direction::SouthEast => "southeast",
            Direction::SouthWest => "southwest",
            Direction::NorthWest => "northwest",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.name() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outfit {
    pub look_type: u16,
    pub head: u8,
    pub body: u8,
    pub legs: u8,
    pub feet: u8,
    pub addons: u8,
    /// Item client id when `look_type` is 0 (the creature looks like an item).
    pub look_item: u16,
    pub mount: u16,
}

/// An item as it travels: client id plus the count/fluid byte some item types carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: u16,
    pub subtype: Option<u8>,
}

impl Item {
    pub const fn new(id: u16) -> Self {
        Self { id, subtype: None }
    }

    /// How many units this stack holds (1 for items without a count).
    pub fn count(&self) -> u32 {
        self.subtype.map_or(1, u32::from)
    }
}

/// Which item ids carry the extra count/fluid byte. It depends on the server's item
/// definitions (stackable, splash, fluid container), so the caller supplies it.
pub trait ItemLayout {
    fn has_subtype(&self, client_id: u16) -> bool;
}

impl<F: Fn(u16) -> bool> ItemLayout for F {
    fn has_subtype(&self, client_id: u16) -> bool {
        self(client_id)
    }
}

/// A place on a character's body where one thing can be worn or held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Head,
    Necklace,
    /// Where the backpack hangs.
    Back,
    Armor,
    RightHand,
    LeftHand,
    Legs,
    Feet,
    Ring,
    /// Where arrows and bolts go.
    Belt,
}

impl Slot {
    /// Every slot, from the head down.
    pub const ALL: [Slot; 10] = [
        Slot::Head,
        Slot::Necklace,
        Slot::Back,
        Slot::Armor,
        Slot::RightHand,
        Slot::LeftHand,
        Slot::Legs,
        Slot::Feet,
        Slot::Ring,
        Slot::Belt,
    ];
}

/// Where a thing is, when a player points at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// On a tile of the map. `stack` counts the things on the tile from the
    /// bottom, the ground being 0.
    Ground { pos: Position, stack: u8 },
    /// Worn or held, in this slot of the body.
    Worn(Slot),
    /// In a container the player has open: `container` is the number the
    /// container was opened under, `index` counts its things from the front.
    Held { container: u8, index: u8 },
    /// Wherever the player has one, as a hotkey does: the server looks for it.
    Anywhere,
}

impl Place {
    /// A tile as a whole, for where the stack does not matter: the tile
    /// something is put down on.
    pub const fn tile(pos: Position) -> Self {
        Place::Ground { pos, stack: 0 }
    }

    /// Whether this is a place on the map, not one on the player.
    pub const fn on_the_ground(self) -> bool {
        matches!(self, Place::Ground { .. })
    }
}

/// The mark over a player's head that says what it did to other players.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skull {
    #[default]
    None,
    /// It attacked the one who sees it; striking back is not punished.
    Yellow,
    /// A member of the viewer's party.
    Green,
    /// It attacked or killed someone who had done nothing.
    White,
    /// It killed too many.
    Red,
    /// It went on killing with a red skull.
    Black,
    /// An unavenged wrongful kill, shown to the victim and to the killer itself.
    Orange,
    /// A mark this crate has no word for; the number is the wire's own.
    Other(u8),
}

/// The mark next to a player's name that says how it stands to a party.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartyMark {
    #[default]
    None,
    /// The leader of a party that invited the one who sees it.
    Inviting,
    /// Someone the viewer invited into its party.
    Invited,
    Member,
    Leader,
    /// A member, in a party that shares its experience.
    MemberSharing,
    /// The leader of a party that shares its experience.
    LeaderSharing,
    /// A member; sharing is switched on but does not work right now.
    MemberSharingBlocked,
    /// The leader; sharing is switched on but does not work right now.
    LeaderSharingBlocked,
    /// A member, in a party that cannot share its experience.
    MemberNotSharing,
    /// The leader of a party that cannot share its experience.
    LeaderNotSharing,
    /// A mark this crate has no word for; the number is the wire's own.
    Other(u8),
}

/// Sent only the first time a client learns about a creature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatureIntro {
    /// A creature id the client should forget to make room; 0 for none.
    pub forget_id: u32,
    pub name: String,
    pub guild_emblem: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatureBlock {
    pub id: u32,
    /// What the wire says it is. Sending it, a wire may have no place for
    /// this and leave it to the id.
    pub kind: CreatureKind,
    pub intro: Option<CreatureIntro>,
    pub health_percent: u8,
    /// `None` when the server named no direction the game has.
    pub facing: Option<Direction>,
    pub outfit: Outfit,
    pub light_level: u8,
    pub light_color: u8,
    pub speed: u16,
    pub skull: Skull,
    pub party_shield: PartyMark,
    /// False when the viewer may walk through this creature.
    pub blocks_path: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Thing {
    Item(Item),
    Creature(CreatureBlock),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreatureKind {
    Player,
    Monster,
    Npc,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_and_directions() {
        let p = Position::new(100, 100, 7);
        for dir in Direction::ALL {
            let next = p.step(dir).unwrap();
            assert!(p.is_adjacent(next));
            assert_eq!(p.direction_to(next), Some(dir));
            assert_eq!(next.step(dir.opposite()), Some(p));
            assert_eq!(Direction::from_name(dir.name()), Some(dir));
        }
        assert_eq!(Position::new(0, 0, 7).step(Direction::North), None);
        assert_eq!(p.distance(Position::new(103, 98, 7)), 3);
        assert_eq!(p.direction_to(p), None);
    }

    #[test]
    fn every_slot_is_listed_once_in_the_order_it_is_named() {
        // Whoever keeps one thing per slot counts on this.
        for (place, slot) in Slot::ALL.into_iter().enumerate() {
            assert_eq!(slot as usize, place, "{slot:?}");
        }
        assert_eq!((Slot::ALL[0], Slot::ALL[9]), (Slot::Head, Slot::Belt));
    }

    #[test]
    fn a_tile_is_a_place_on_the_ground_and_nothing_on_the_player_is() {
        let tile = Place::tile(Position::new(100, 100, 7));
        assert_eq!(tile, Place::Ground { pos: Position::new(100, 100, 7), stack: 0 });
        assert!(tile.on_the_ground());
        for place in [Place::Worn(Slot::Back), Place::Held { container: 0, index: 0 }, Place::Anywhere] {
            assert!(!place.on_the_ground(), "{place:?}");
        }
    }
}
