//! How far a player sees: what a server keeps a player informed about.

use crate::things::Position;

/// How far a player sees in one game. A version of the wire has its own, because
/// it reads map descriptions by it; a profile hands the same one to the bots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sight {
    /// The server describes this many tiles west of the player, and one more east.
    pub view_x: i32,
    /// And this many tiles north of the player, and one more south.
    pub view_y: i32,
    /// The floor at ground level. From it and above, a player sees every floor down
    /// to it; below it, only the two floors above and the two below.
    pub surface_floor: u8,
    /// The deepest floor there is.
    pub deepest_floor: u8,
    /// A tile description never holds more things than this.
    pub tile_things: usize,
}

impl Sight {
    /// How many tiles wide the described part of a floor is.
    pub const fn view_width(&self) -> i32 {
        self.view_x * 2 + 2
    }

    /// How many tiles high the described part of a floor is.
    pub const fn view_height(&self) -> i32 {
        self.view_y * 2 + 2
    }

    /// Floors a client standing on `z` is told about, in the order the server sends them.
    pub fn visible_floors(&self, z: u8) -> Vec<u8> {
        if z > self.surface_floor {
            (z - 2..=z.saturating_add(2).min(self.deepest_floor)).collect()
        } else {
            (0..=self.surface_floor).rev().collect()
        }
    }

    /// Whether the server keeps a client at `center` informed about `pos`.
    pub fn can_see(&self, center: Position, pos: Position) -> bool {
        if center.z > self.surface_floor {
            if (i32::from(center.z) - i32::from(pos.z)).abs() > 2 {
                return false;
            }
        } else if pos.z > self.surface_floor {
            return false;
        }
        let offset = i32::from(center.z) - i32::from(pos.z);
        let dx = i32::from(pos.x) - i32::from(center.x) - offset;
        let dy = i32::from(pos.y) - i32::from(center.y) - offset;
        (-self.view_x..=self.view_x + 1).contains(&dx) && (-self.view_y..=self.view_y + 1).contains(&dy)
    }
}
