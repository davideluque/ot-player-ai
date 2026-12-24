//! Packets exchanged once a character is in the game.

pub mod client;
pub mod dialect;
pub mod numbers;
pub mod server;

pub use client::{ClientMsg, ClientWire};
pub use dialect::Dialect;
pub use server::{GameParser, ServerMsg, ServerWire};
