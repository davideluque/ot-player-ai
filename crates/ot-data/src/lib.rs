//! Readers for an Open Tibia server's own data files (items, map, spawns, monsters, NPCs).
//! The files themselves are never part of this repository.

pub mod chat_filter;
pub mod foods;
pub mod items;
pub mod lua_table;
pub mod map;
pub mod monsters;
pub mod npcs;
pub mod passages;
pub mod spawns;
pub mod spells;
pub mod tree;

pub use items::{Arms, ItemGroup, ItemKind, ItemType, ItemTypes, WeaponKind};
pub use map::Map;
pub use monsters::{Monster, Monsters};
pub use spells::{Spell, Spells};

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
