//! One version of the game's wire, as a player's program speaks it: getting into
//! the game, reading what the server reports, telling it what the player does.
//!
//! A [`Wire`] never touches a socket. It is fed the bytes that came and hands
//! back the bytes to send, so whoever holds the connection decides about time.

use crate::deed::Deed;
use crate::report::Report;
use crate::things::ItemLayout;

/// Who wants into the game.
pub struct Login<'a> {
    pub account: &'a str,
    pub character: &'a str,
    pub password: &'a str,
    /// The server's public key as its operators publish it; empty for the one
    /// the version's servers usually have.
    pub server_key: &'a str,
    /// Fresh random bytes, for whatever secret the version agrees on with the server.
    pub random: [u8; 32],
}

/// How far getting into the game has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// Nothing to do until the server sends more.
    Waiting,
    /// These bytes go to the server.
    Send(Vec<u8>),
    /// The character is in the game: from here on the server reports.
    In,
    /// The server would not have the character. The words are its own.
    Refused(String),
    /// The server is full and keeps a place in its queue for a while.
    Queue { message: String, retry_seconds: u8 },
}

/// Something on the wire was not what the version expects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault(pub String);

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Fault {}

/// What one message from the server held.
#[derive(Debug, Default)]
pub struct Reports {
    /// In the order the server wrote them.
    pub reports: Vec<Report>,
    /// What could not be read. The reports before it are still good; the rest
    /// of that message is lost.
    pub fault: Option<Fault>,
}

/// One version of the wire.
pub trait Wire: Send {
    /// The version, as a profile names it.
    fn version(&self) -> &'static str;

    /// Takes bytes that came from the server, as they came.
    fn received(&mut self, bytes: &[u8]);

    /// The next step of getting into the game, as far as the bytes that came
    /// allow. Called again after every `received` until it says `In`.
    fn enter(&mut self, login: &Login) -> Result<Entry, Fault>;

    /// What the next whole message from the server reported; `None` until more
    /// bytes have come. `items` says which items travel with a count.
    fn reports(&mut self, items: &dyn ItemLayout) -> Result<Option<Reports>, Fault>;

    /// The bytes that tell the server of what the player does.
    fn deed(&mut self, deed: &Deed) -> Result<Vec<u8>, Fault>;
}
