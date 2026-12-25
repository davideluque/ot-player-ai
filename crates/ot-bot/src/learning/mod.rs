//! Recordings of how somebody plays, and what can be learned from them: habits
//! and routes. `docs/learning-format.md` describes the format.
//!
//! A recording is a file with one JSON object a line: a header, and then what
//! the player saw and did, each with its moment. It speaks the neutral words of
//! the game, never the numbers of one version of it: a thing has its name, a
//! creature a number of this file's own. What people say is not in it, nor what
//! other players are called.
//!
//! Nothing here changes how a bot behaves.

pub mod habits;
pub mod read;
pub mod record;
pub mod routes;

use ot_game::{CreatureKind, Direction, Position};
use serde::{Deserialize, Serialize};

/// The version in the first line. A new kind of line or a new field does not
/// change it; a new meaning for something that is there does.
pub const VERSION: u32 = 1;
/// The number a file has for the one who plays.
pub const ONESELF: u32 = 0;

/// The first line of a file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header {
    /// The version of the format.
    pub learning: u32,
    /// When this file begins, in milliseconds since 1970.
    pub began: u64,
    /// When the time in the game began: the same in all the files of one session.
    /// Without it, the file is a session of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<u64>,
    /// "bot" or "player".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// Any other line: a moment, in milliseconds since the file began, and what
/// there was to see or what the player did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub t: u64,
    #[serde(flatten)]
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum What {
    Saw(Saw),
    Did(Did),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "saw", rename_all = "snake_case")]
pub enum Saw {
    /// How the player is: told at the beginning, and then what has changed.
    Me {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Position>,
        /// From 0 to 1, as is `mana`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        health: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mana: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<u16>,
    },
    /// The player is on another tile: the next one, or wherever it was taken.
    Step { to: Position },
    /// A creature came into view, or what is named of it has changed. One whose
    /// health is 0 has died.
    Creature {
        id: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<CreatureKind>,
        /// Never there for a player.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Position>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        health: Option<f64>,
    },
    /// A creature is out of view.
    Gone { id: u32 },
    /// Somebody said something; what, is nobody's business here.
    Spoke {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// The player died.
    Died,
    /// Lines are missing here.
    Gap,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "did", rename_all = "snake_case")]
pub enum Did {
    /// One step this way, or a walk to a place.
    Walk {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        way: Option<Direction>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<Position>,
    },
    Turn {
        way: Direction,
    },
    /// Chose a creature to fight.
    Attack {
        id: u32,
    },
    StopAttack,
    /// Said a spell's words.
    Cast {
        spell: String,
        /// The spell gives the player health.
        #[serde(default, skip_serializing_if = "is_false")]
        heals: bool,
    },
    /// Said something else; what, is not told.
    Say,
    /// Used a thing: one it carries, unless `place` says where it stands. `on` is
    /// the creature it was used on, 0 for the player itself.
    Use {
        item: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Position>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<u32>,
        #[serde(default, skip_serializing_if = "is_false")]
        heals: bool,
    },
    /// Took a thing to have it.
    Take {
        item: String,
        #[serde(default = "one")]
        count: u32,
        from: From,
    },
    Buy {
        item: String,
        #[serde(default = "one")]
        count: u32,
    },
    Sell {
        item: String,
        #[serde(default = "one")]
        count: u32,
    },
    /// Asked to leave the game.
    Leave,
}

/// Where a thing was that the player took.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum From {
    Ground,
    /// Out of something open: a body, a box, a bag.
    Container,
}

fn one() -> u32 {
    1
}

fn is_false(value: &bool) -> bool {
    !value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_look_the_way_the_document_says() {
        let line = |t, what| serde_json::to_string(&Line { t, what }).unwrap();
        let place = Position::new(1000, 1001, 7);
        let header = Header { learning: VERSION, began: 5, session: None, by: Some("bot".into()) };
        assert_eq!(serde_json::to_string(&header).unwrap(), r#"{"learning":1,"began":5,"by":"bot"}"#);
        assert_eq!(
            line(20, What::Saw(Saw::Step { to: place })),
            r#"{"t":20,"saw":"step","to":{"x":1000,"y":1001,"z":7}}"#
        );
        assert_eq!(line(30, What::Saw(Saw::Died)), r#"{"t":30,"saw":"died"}"#);
        let heal = Did::Cast { spell: "exura".into(), heals: true };
        assert_eq!(line(40, What::Did(heal)), r#"{"t":40,"did":"cast","spell":"exura","heals":true}"#);
        let walk = Did::Walk { way: Some(Direction::NorthEast), to: None };
        assert_eq!(line(50, What::Did(walk)), r#"{"t":50,"did":"walk","way":"northeast"}"#);
    }

    /// Every line of the examples in the document is one this program understands.
    #[test]
    fn the_examples_of_the_document_are_read() {
        let document = include_str!("../../../../docs/learning-format.md");
        let lines: Vec<&str> = document.lines().filter(|line| line.starts_with("{\"")).collect();
        let (first, others) = lines.split_first().expect("the document has an example");
        assert_eq!(serde_json::from_str::<Header>(first).unwrap().learning, VERSION);
        assert!(others.len() > 10);
        for line in others {
            serde_json::from_str::<Line>(line).unwrap_or_else(|error| panic!("{line}: {error}"));
        }
    }
}
