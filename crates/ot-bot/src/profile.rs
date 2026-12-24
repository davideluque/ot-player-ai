//! A profile says which game the bots play: which version of the wire the
//! server speaks. `profile` under `[server]` in config.toml names one. This is
//! the only part of the program that knows the versions by name; everything
//! else speaks of creatures, items and what happens to them.

use anyhow::{bail, Result};
use ot_game::Wire;

/// The profile of a config.toml that names none: the server the bots grew up on.
pub const DEFAULT: &str = "tfs-860";

#[derive(Clone, Copy, Debug)]
pub struct Profile {
    pub name: &'static str,
    /// The version of the wire, as its module names it.
    pub wire: &'static str,
    new_wire: fn() -> Box<dyn Wire>,
    knows_key: fn(&str) -> bool,
}

/// Every profile there is.
pub const PROFILES: &[Profile] = &[Profile {
    name: "tfs-860",
    wire: ot_protocol::v860::VERSION,
    new_wire: || Box::new(ot_protocol::v860::V860::new()),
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
