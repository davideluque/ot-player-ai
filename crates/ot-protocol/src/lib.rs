//! Tibia 8.60 wire protocol as TFS speaks it to a plain client: framing, crypto, login
//! and game packets. No I/O and no game logic, so clients and servers can both use it.

pub mod adler;
pub mod frame;
pub mod game;
pub mod login;
pub mod rsa;
pub mod v860;
pub mod wire;
pub mod xtea;

pub use ot_game::{
    CreatureBlock, CreatureIntro, CreatureKind, Direction, Item, ItemLayout, Outfit, PartyMark, Place, Position, Skull,
    Slot, Thing,
};
