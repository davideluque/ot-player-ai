//! Where monsters and NPCs appear on the map.

use crate::map::Xyz;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spawn {
    pub name: String,
    pub is_npc: bool,
    pub pos: Xyz,
    /// How far from `pos` the creature roams.
    pub radius: u16,
}
