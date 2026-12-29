//! What the API says about the bots and what they see, in the neutral words of
//! the game. Field names are a promise: new ones may be added, those that are
//! here keep their name and their meaning for as long as the address says `/v1`.

use ot_game::{Direction, Outfit, Position};
use serde::Serialize;

/// How somebody looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Look {
    #[serde(rename = "type")]
    pub kind: u16,
    /// Head, body, legs, feet.
    pub colours: [u8; 4],
    pub addons: u8,
}

impl From<Outfit> for Look {
    fn from(o: Outfit) -> Self {
        Self { kind: o.look_type, colours: [o.head, o.body, o.legs, o.feet], addons: o.addons }
    }
}

/// A creature as a bot sees it right now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Seen {
    pub id: u32,
    pub name: String,
    /// "monster", "npc" or "player".
    pub kind: &'static str,
    pub place: Position,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    /// From 0 to 1.
    pub health: f64,
    pub outfit: Look,
}

/// One step of a bot or of a creature it sees; or a jump, which takes no time.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    pub id: u32,
    /// When it began, in milliseconds since 1970.
    pub at: u64,
    /// How long it takes, in milliseconds.
    pub ms: u32,
    pub from: Position,
    pub to: Position,
}

/// Something with a name for programs and one for people.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Named {
    pub id: String,
    pub label: String,
}

impl Named {
    /// "hang_out" is "hang out" to a reader.
    pub fn of(id: &str) -> Self {
        Self { id: id.to_string(), label: id.replace(['_', '.'], " ") }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Thing {
    pub name: String,
    pub count: u32,
    /// Where it is worn; left out for what is in the backpack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<ot_game::Slot>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SkillView {
    pub name: ot_game::report::Skill,
    pub level: u8,
    /// Towards the next level, 0 to 100.
    pub percent: u8,
}

/// Somebody the bot remembers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Acquaintance {
    pub name: String,
    /// "bot" or "player".
    pub kind: &'static str,
    /// Above zero a friend, below zero somebody to be wary of.
    pub score: f64,
    /// "friend", "partner", "rival" or "enemy"; left out for anybody else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing: Option<&'static str>,
    pub helped: u32,
    pub hurt: u32,
    pub stole: u32,
    pub killed: u32,
    /// How often the two hunted side by side.
    pub hunted: u32,
    /// The last things there were between the two, the latest first.
    pub memories: Vec<Recollection>,
}

/// Something the bot remembers of somebody.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Recollection {
    /// "helped", "healed", "gave", "attacked", "stole" or "killed": what they did
    /// to the bot; "hunted": they hunted side by side; or "picked_on": the bot
    /// went for them.
    pub what: &'static str,
    /// In milliseconds since 1970.
    pub at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Position>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Doing {
    /// The goal the bot is after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<Named>,
    /// "hunting", "idle", "shopping" or "walking".
    pub kind: String,
    /// The step of the plan it is at, from the whole to the part.
    pub steps: Vec<String>,
    /// The same as a sentence: "Hunting: Cyclops".
    pub text: String,
    /// What the hunting ground it is out for is known for, most numerous first.
    pub monsters: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Score {
    pub goal: Named,
    /// "casual", "important" or "urgent": a goal of a higher band goes first,
    /// whatever the scores.
    pub band: String,
    pub score: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Need {
    #[serde(flatten)]
    pub name: Named,
    /// From 0 to 1: how strongly the bot feels it.
    pub value: f64,
}

/// Plain counts since the program started.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    pub logins: u32,
    pub deaths: u32,
    pub steps: u64,
    pub meals: u64,
    pub deals: u64,
    pub taken: u64,
    pub remedies: u64,
}

/// Minutes spent on each kind of thing since the program started.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Day {
    pub hunting: u64,
    pub idle: u64,
    pub shopping: u64,
    pub walking: u64,
    pub offline: u64,
}

/// Where a bot lives, where it is and where it is going. Empty where the bots
/// do not live in cities.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Whereabouts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    /// The trip it has made up its mind to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journey: Option<JourneyView>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct JourneyView {
    pub from: String,
    pub to: String,
    /// "grown up", "home", "hunting", "shopping", "friend" or "curiosity".
    pub why: &'static str,
    /// The same in words: "to see Ana Lind".
    pub text: String,
}

/// One bot.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Bot {
    pub name: String,
    /// The id it has as a creature; left out until it has been in the game.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u32>,
    /// "waiting", "connecting", "online", "leaving", "offline" or "failed".
    pub state: String,
    /// Why it is in this state, when there is something to say.
    pub detail: String,
    pub vocation: String,
    /// "female" or "male", from its profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sex: Option<&'static str>,
    /// The town whose surroundings it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    #[serde(flatten)]
    pub whereabouts: Whereabouts,
    pub temperament: Named,
    pub level: u16,
    /// Towards the next level, 0 to 100.
    pub level_percent: u8,
    pub experience: u32,
    pub health: u32,
    pub max_health: u32,
    pub mana: u32,
    pub max_mana: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outfit: Option<Look>,
    /// Since when it has been in the game, in milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub online_since: Option<u64>,
    pub doing: Doing,
    /// Why, as a sentence that follows on the one of `doing`.
    pub why: String,
    pub scores: Vec<Score>,
    pub needs: Vec<Need>,
    /// Gold on it, and in the bank as far as it knows.
    pub gold: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<u32>,
    pub wears: Vec<Thing>,
    pub carries: Vec<Thing>,
    /// What it should not be without and is.
    pub lacks: Vec<String>,
    pub skills: Vec<SkillView>,
    pub people: Vec<Acquaintance>,
    pub counts: Counts,
    pub minutes: Day,
}

/// Something that happened to a bot, or that it did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Happening {
    /// "login", "logout", "death", "level", "trade", "loot", "meal", "remedy",
    /// "gear", "plan" or "story".
    pub kind: &'static str,
    /// In words, without the bot's name: "buys 7 spear".
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<Named>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Position>,
}

impl Happening {
    pub fn new(kind: &'static str, text: impl Into<String>, place: Option<Position>) -> Self {
        Self { kind, text: text.into(), place, ..Self::default() }
    }

    pub fn with(mut self, item: &str, count: u32) -> Self {
        (self.item, self.count) = (Some(item.to_string()), Some(count));
        self
    }
}

/// A place of the map that has a name.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlaceView {
    pub name: String,
    /// "temple", "depot", "shop", "bank" or "npc".
    pub kind: &'static str,
    pub place: Position,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Floor {
    pub z: u8,
    pub name: String,
    pub ground: bool,
}

/// What stays the same while the program runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct WorldView {
    /// Changes when the map does.
    pub map: String,
    /// An id of the map file alone.
    pub map_file: String,
    /// From the highest to the deepest.
    pub floors: Vec<Floor>,
    pub places: Vec<PlaceView>,
}
