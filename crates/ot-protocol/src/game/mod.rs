//! Packets exchanged once a character is in the game.

pub mod client;
pub mod server;

pub use client::ClientMsg;
pub use server::{GameParser, ServerMsg};
