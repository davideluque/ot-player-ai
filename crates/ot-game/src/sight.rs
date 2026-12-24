//! How far a player sees: what a server keeps a player informed about.

use crate::things::Position;

/// The server describes this many tiles west/north of the player, and one more east/south.
pub const VIEW_X: i32 = 8;
pub const VIEW_Y: i32 = 6;
pub const VIEW_WIDTH: i32 = VIEW_X * 2 + 2;
pub const VIEW_HEIGHT: i32 = VIEW_Y * 2 + 2;
pub const SURFACE_FLOOR: u8 = 7;
pub const MAX_FLOOR: u8 = 15;
/// A tile description never holds more things than this.
pub const MAX_TILE_THINGS: usize = 10;

/// Floors a client standing on `z` is told about, in the order the server sends them.
pub fn visible_floors(z: u8) -> Vec<u8> {
    if z > SURFACE_FLOOR {
        (z - 2..=z.saturating_add(2).min(MAX_FLOOR)).collect()
    } else {
        (0..=SURFACE_FLOOR).rev().collect()
    }
}

/// Whether the server keeps a client at `center` informed about `pos`.
pub fn can_see(center: Position, pos: Position) -> bool {
    if center.z > SURFACE_FLOOR {
        if (i32::from(center.z) - i32::from(pos.z)).abs() > 2 {
            return false;
        }
    } else if pos.z > SURFACE_FLOOR {
        return false;
    }
    let offset = i32::from(center.z) - i32::from(pos.z);
    let dx = i32::from(pos.x) - i32::from(center.x) - offset;
    let dy = i32::from(pos.y) - i32::from(center.y) - offset;
    (-VIEW_X..=VIEW_X + 1).contains(&dx) && (-VIEW_Y..=VIEW_Y + 1).contains(&dy)
}
