//! Value types shared by both directions of the protocol.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

    /// The facing byte in creature blocks and turn packets (server `Direction` enum).
    pub fn from_facing(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => Direction::North,
            1 => Direction::East,
            2 => Direction::South,
            3 => Direction::West,
            4 => Direction::SouthWest,
            5 => Direction::SouthEast,
            6 => Direction::NorthWest,
            7 => Direction::NorthEast,
            _ => return None,
        })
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// Sent only the first time a client learns about a creature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatureIntro {
    /// A creature id the client should forget to make room; 0 for none.
    pub forget_id: u32,
    pub name: String,
    pub guild_emblem: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatureBlock {
    pub id: u32,
    pub intro: Option<CreatureIntro>,
    pub health_percent: u8,
    pub facing: u8,
    pub outfit: Outfit,
    pub light_level: u8,
    pub light_color: u8,
    pub speed: u16,
    pub skull: u8,
    pub party_shield: u8,
    /// False when the viewer may walk through this creature.
    pub blocks_path: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Thing {
    Item(Item),
    Creature(CreatureBlock),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CreatureKind {
    Player,
    Monster,
    Npc,
}

impl CreatureKind {
    /// The server hands out ids by kind: players from 0x10000000, monsters from
    /// 0x40000000, NPCs from 0x80000000.
    pub fn of(id: u32) -> Self {
        match id >> 28 {
            0..=3 => CreatureKind::Player,
            4..=7 => CreatureKind::Monster,
            _ => CreatureKind::Npc,
        }
    }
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
    fn creature_kinds() {
        assert_eq!(CreatureKind::of(0x1000_0001), CreatureKind::Player);
        assert_eq!(CreatureKind::of(0x4000_0001), CreatureKind::Monster);
        assert_eq!(CreatureKind::of(0x8000_0001), CreatureKind::Npc);
    }
}
