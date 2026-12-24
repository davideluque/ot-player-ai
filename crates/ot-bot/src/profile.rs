//! A profile says which game the bots play: which version of the wire the
//! server speaks, and which reader understands the server's data files.
//! `profile` under `[server]` in config.toml names one. This is the only part
//! of the program that knows the versions and the servers by name; everything
//! else speaks of creatures, items and what happens to them.

use anyhow::{bail, Result};
use ot_data::Reader;
use ot_game::Wire;

/// The profile of a config.toml that names none: the server the bots grew up on.
pub const DEFAULT: &str = "tfs-860";

#[derive(Clone, Copy, Debug)]
pub struct Profile {
    pub name: &'static str,
    /// The version of the wire, as its module names it.
    pub wire: &'static str,
    /// The reader of the server's data files, as its module names it.
    pub data: &'static str,
    new_wire: fn() -> Box<dyn Wire>,
    new_reader: fn() -> Box<dyn Reader>,
    knows_key: fn(&str) -> bool,
}

/// Every profile there is.
pub const PROFILES: &[Profile] = &[Profile {
    name: "tfs-860",
    wire: ot_protocol::v860::VERSION,
    data: ot_data::tfs::NAME,
    new_wire: || Box::new(ot_protocol::v860::V860::new()),
    new_reader: || Box::new(ot_data::tfs::Tfs),
    knows_key: ot_protocol::v860::V860::knows_key,
}];

impl Profile {
    pub fn named(name: &str) -> Result<Profile> {
        match PROFILES.iter().find(|profile| profile.name == name) {
            Some(profile) => Ok(*profile),
            None => {
                let known: Vec<&str> = PROFILES.iter().map(|profile| profile.name).collect();
                bail!("no profile named \"{name}\"; there is: {}", known.join(", "))
            }
        }
    }

    /// A fresh wire for one connection.
    pub fn wire(&self) -> Box<dyn Wire> {
        (self.new_wire)()
    }

    /// The reader for the server's data files.
    pub fn reader(&self) -> Box<dyn Reader> {
        (self.new_reader)()
    }

    /// Whether the server's public key from the config is one this version can use.
    pub fn knows_key(&self, server_key: &str) -> bool {
        (self.knows_key)(server_key)
    }
}

impl Default for Profile {
    fn default() -> Self {
        PROFILES[0]
    }
}
