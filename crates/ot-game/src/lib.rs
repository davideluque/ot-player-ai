//! The game as every version of it has it: the things in it, what a server
//! reports to a player and what a player does. No wire format and no file format
//! live here; a version of the wire is a module of its own behind [`Wire`].

pub mod deed;
pub mod report;
pub mod rules;
pub mod sight;
pub mod things;
pub mod wire;

pub use deed::{Deed, Speech, Stance};
pub use report::{Condition, Conditions, Notice, Report, Skill, SkillLevel, Square, Voice};
pub use rules::Rules;
pub use sight::Sight;
pub use things::{
    CreatureBlock, CreatureIntro, CreatureKind, Direction, Item, ItemLayout, Outfit, PartyMark, Place, Position, Skull,
    Slot, Thing,
};
pub use wire::{Entry, Fault, Login, Reports, Wire};
