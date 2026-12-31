//! What a bot learns from a server's own data files before it logs in: items, map,
//! spawns, monsters, NPCs, spells.
//!
//! The top of this crate is the picture itself, in words that belong to no one
//! server, and the interface through which a reader of one server's files hands it
//! over. Each reader is a module of its own, and the only place that knows its
//! file formats and folders. The files themselves are never part of this repository.

pub mod canary;
pub mod chat_filter;
pub mod foods;
pub mod items;
pub mod map;
pub mod monsters;
pub mod npcs;
pub mod passages;
pub mod spawns;
pub mod spells;
pub mod tfs;

pub use foods::Food;
pub use items::{Arms, Gear, ItemGroup, ItemKind, ItemType, ItemTypes, WeaponKind, WornOn};
pub use map::Map;
pub use monsters::{Monster, Monsters};
pub use npcs::{Npc, Npcs, Ware};
pub use passages::Passages;
pub use spawns::Spawn;
pub use spells::{Spell, Spells};

use std::collections::HashMap;
use std::path::Path;

/// What a character is; it decides which looks they can wear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sex {
    Female,
    Male,
}

impl Sex {
    pub fn name(self) -> &'static str {
        match self {
            Sex::Female => "female",
            Sex::Male => "male",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Sex::Female, Sex::Male].into_iter().find(|sex| sex.name() == name)
    }
}

/// Everything a bot learns from a server's own files before it logs in.
#[derive(Clone, Debug, Default)]
pub struct GameData {
    pub items: ItemTypes,
    pub map: Map,
    /// An id of the map file: the same for as long as the file is the same.
    pub map_id: String,
    /// Where monsters and NPCs appear on the map.
    pub spawns: Vec<Spawn>,
    /// What the files say of the NPCs that `spawns` names.
    pub npcs: Npcs,
    pub monsters: Monsters,
    pub ingredients: std::collections::HashSet<u16>,
    /// The ladders, grates and doors one gets through by using them.
    pub passages: Passages,
    pub spells: Spells,
    pub foods: Vec<Food>,
    /// The looks a character can wear, and whether they are a woman's or a man's.
    pub looks: HashMap<u16, Sex>,
    /// Fragments the server's chat filter rejects, in lower case.
    pub blocked_words: Vec<String>,
}

/// Where a server keeps its files: the data folder, and the map if the folder
/// does not say which.
#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    pub dir: &'a Path,
    /// The map file, absolute or inside `dir`. Empty when the folder holds one map only.
    pub map_file: &'a Path,
}

/// Reads the data files of one kind of server. Reads only: nothing in the
/// server's folder is ever written.
pub trait Reader: Send + Sync {
    /// What this reader is called, for people.
    fn name(&self) -> &'static str;

    fn read(&self, source: &Source) -> Result<GameData, DataError>;
}

#[derive(Debug, thiserror::Error)]
pub enum DataError {
    #[error("{0}")]
    Format(String),
    #[error("{path}: {source}")]
    Io { path: String, source: std::io::Error },
}

impl DataError {
    pub(crate) fn format(msg: impl Into<String>) -> Self {
        DataError::Format(msg.into())
    }
}

pub(crate) fn read_file(path: &std::path::Path) -> Result<Vec<u8>, DataError> {
    std::fs::read(path).map_err(|source| DataError::Io { path: path.display().to_string(), source })
}
