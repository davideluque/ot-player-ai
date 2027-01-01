//! The behavior data files: goals, plans and the numbers behind them, in TOML.
//! Everything is checked when it is loaded, so a mistake stops the start (or a reload)
//! with a message that says where it is, instead of surprising a bot later.

use super::gifts::GiftDefs;
use super::goals::Band;
use super::needs::{Need, NeedRates};
use super::pack::{Eat, Loot, PackDefs, Supplies};
use super::pieces::{Curve, Input, Place};
use super::reactions::{ReactionDef, Trigger};
use super::reflexes::{FightBack, Flee, Heal, Potion, ReflexDefs, Rune, RuneKind, Strike};
use super::relations::{RelationDefs, Tie};
use super::shopping::Errand;
use super::temperament::{RealPlayers, Temperament, Temperaments};
use crate::knowledge::PlaceKind;
use anyhow::{anyhow, bail, Context, Result};
use ot_game::{Direction, Rules};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use toml::{Table, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Consideration {
    pub name: String,
    pub input: Input,
    pub curve: Curve,
    /// The factor never goes below this, so the input can lower a score without vetoing it.
    pub floor: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GoalDef {
    pub name: String,
    pub band: Band,
    pub weight: f64,
    /// Once chosen, it runs at least this long unless a higher band calls.
    pub min_seconds: f64,
    /// After its plan succeeds, the goal is not chosen again for this long.
    pub cooldown_seconds: f64,
    pub score: Vec<Consideration>,
    pub plan: String,
    /// When its plan succeeds, these needs ease by this much.
    pub satisfies: Vec<(Need, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanKind {
    /// Every step in order; stops when one fails.
    Sequence,
    /// Tries the steps in order; stops when one succeeds.
    FirstOf,
    /// One step, picked at random.
    OneOf,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Wait {
        min: f64,
        max: f64,
    },
    Say {
        lines: Vec<String>,
    },
    WalkTo {
        place: Place,
        near: u32,
    },
    /// To the hunting ground the bot picks for this trip.
    WalkToGround,
    /// Asks others to hunt together and waits for them, so many minutes at most.
    Gather {
        minutes: f64,
    },
    /// Home with those it hunted with, and goodbye.
    Part,
    /// Fight what lives on the ground of this trip, for so many minutes.
    Hunt {
        min: f64,
        max: f64,
    },
    Depot,
    /// Errands at shop NPCs, in this order.
    Shop {
        errands: Vec<Errand>,
    },
    /// A visit to the bank; `ask`: also just to hear what the account holds.
    Bank {
        ask: bool,
    },
    /// By boat to the city it has a reason to go to.
    Sail,
    /// Stands where it is for this long, in seconds, as someone sorting a
    /// backpack or away from the keyboard does: a turn now and then.
    Idle {
        min: f64,
        max: f64,
    },
    /// Logs out and stays away for this long, in minutes.
    Offline {
        min: f64,
        max: f64,
    },
    /// Logs out and stays away until its own night is over.
    Sleep,
    /// `None` picks a direction at random.
    Turn {
        dir: Option<Direction>,
    },
    Plan {
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StepDef {
    pub action: Action,
    /// The step is skipped this share of the time (1 = always done).
    pub chance: Option<f64>,
    /// Once done, the step is skipped for this many seconds.
    pub cooldown: Option<f64>,
    /// A side of the bot's personality that makes the step's time longer: from
    /// six tenths of it for a bot with none of that side to fourteen for one
    /// that is all of it.
    pub longer_for: Option<Input>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanDef {
    pub kind: PlanKind,
    pub steps: Vec<StepDef>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkullWeights {
    pub stranger: f64,
    pub rival: f64,
    pub enemy: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hunts {
    pub skulls: bool,
    pub grudges: bool,
    pub tracks: f64,
    pub unmarked: SkullWeights,
    pub red: SkullWeights,
    pub white: SkullWeights,
    pub joins: f64,
    pub joins_from: f64,
    pub far_from_safety: u32,
    pub weakest: f64,
    pub peace_days: u32,
    pub peace_minutes: u32,
}

impl Default for Hunts {
    fn default() -> Self {
        Self {
            skulls: false,
            grudges: false,
            tracks: 0.0,
            unmarked: SkullWeights { stranger: 0.0, rival: 0.15, enemy: 0.4 },
            red: SkullWeights { stranger: 0.6, rival: 0.75, enemy: 0.9 },
            white: SkullWeights::default(),
            joins: 0.7,
            joins_from: 0.8,
            far_from_safety: 15,
            weakest: 0.5,
            peace_days: 3,
            peace_minutes: 60,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MoodDef {
    pub players: bool,
    pub days: u32,
    pub hours: (f64, f64),
    pub now: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Behavior {
    pub mood: Option<MoodDef>,
    pub hunts: Hunts,
    /// Maximum number of ties to watch, or None when switched off.
    pub watchlist: Option<usize>,
    pub temperaments: Temperaments,
    pub goals: Vec<GoalDef>,
    pub plans: BTreeMap<String, PlanDef>,
    pub needs: NeedRates,
    pub reactions: Vec<ReactionDef>,
    pub reflexes: ReflexDefs,
    pub pack: PackDefs,
    pub outfit: crate::wardrobe::OutfitDefs,
    pub home: Option<HomeDef>,
    /// How long the bots sleep. `None`: they have no hours of their own.
    pub sleep: Option<super::hours::HoursDef>,
    pub company: super::company::CompanyDefs,
    pub relations: RelationDefs,
    pub talk: Option<super::talk::TalkDefs>,
    /// How hard the places are that they go to. `None`: only where hardly anything can
    /// happen to them.
    pub courage: Option<super::hunting::Courage>,
    pub hunt_memory: Option<super::hunting::MemoryDef>,
    /// Midpoint of the hunting step, in minutes on the ground.
    pub hunt_minutes: Option<f64>,
}

/// The parts of the world the bots live in, where the map has more than that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeDef {
    /// The names of its towns, as the map has them.
    pub towns: Vec<String>,
    /// How many tiles from a town's temple the bots there have business.
    pub reach: u32,
    /// How many floors above or below the temple's they go hunting, and how many
    /// tiles from the temple.
    pub hunt_floors: u8,
    pub hunt_reach: u32,
}

/// Reads one table and complains about keys nobody asked for.
struct Fields<'a> {
    table: &'a Table,
    seen: HashSet<&'static str>,
    at: String,
}

impl<'a> Fields<'a> {
    fn new(value: &'a Value, at: String) -> Result<Self> {
        let table = value.as_table().ok_or_else(|| anyhow!("{at}: expected a table"))?;
        Ok(Self { table, seen: HashSet::new(), at })
    }

    fn get(&mut self, key: &'static str) -> Option<&'a Value> {
        self.seen.insert(key);
        self.table.get(key)
    }

    fn has(&self, key: &str) -> bool {
        self.table.contains_key(key)
    }

    fn number(&mut self, key: &'static str) -> Result<Option<f64>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => as_number(v).map(Some).ok_or_else(|| anyhow!("{}: `{key}` must be a number", self.at)),
        }
    }

    fn number_in(&mut self, key: &'static str, low: f64, high: f64) -> Result<Option<f64>> {
        match self.number(key)? {
            Some(n) if n < low || n > high => bail!("{}: `{key}` must be between {low} and {high}", self.at),
            other => Ok(other),
        }
    }

    /// A range `[least, most]`.
    fn range_in(&mut self, key: &'static str, low: f64, high: f64) -> Result<Option<(f64, f64)>> {
        let Some(value) = self.get(key) else { return Ok(None) };
        let ends = value.as_array().filter(|a| a.len() == 2).and_then(|a| as_number(&a[0]).zip(as_number(&a[1])));
        match ends {
            Some((least, most)) if least >= low && most >= least && most <= high => Ok(Some((least, most))),
            _ => bail!("{}: `{key}` is [least, most], between {low} and {high}", self.at),
        }
    }

    /// A count of tiles: a whole number.
    fn tiles_in(&mut self, key: &'static str, low: u32, high: u32) -> Result<Option<u32>> {
        match self.number(key)? {
            Some(n) if n.fract() != 0.0 || n < f64::from(low) || n > f64::from(high) => {
                bail!("{}: `{key}` must be a whole number between {low} and {high}", self.at)
            }
            other => Ok(other.map(|n| n as u32)),
        }
    }

    fn text(&mut self, key: &'static str) -> Result<Option<&'a str>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v.as_str().map(Some).ok_or_else(|| anyhow!("{}: `{key}` must be text", self.at)),
        }
    }

    fn required_text(&mut self, key: &'static str) -> Result<&'a str> {
        let at = self.at.clone();
        self.text(key)?.ok_or_else(|| anyhow!("{at}: `{key}` is missing"))
    }

    fn list(&mut self, key: &'static str) -> Result<&'a [Value]> {
        match self.get(key) {
            None => bail!("{}: `{key}` is missing", self.at),
            Some(v) => v.as_array().map(Vec::as_slice).ok_or_else(|| anyhow!("{}: `{key}` must be a list", self.at)),
        }
    }

    fn names(&mut self, key: &'static str) -> Result<Vec<String>> {
        self.list(key)?
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_lowercase)
                    .ok_or_else(|| anyhow!("{}: `{key}` must be a list of names", self.at))
            })
            .collect()
    }

    fn vocations(&mut self, rules: &Rules) -> Result<Vec<String>> {
        let vocations = self.names("vocations")?;
        for vocation in &vocations {
            if !rules.characters.vocations.iter().any(|&(v, _)| v == vocation.as_str()) {
                bail!("{}: unknown vocation `{vocation}`", self.at);
            }
        }
        Ok(vocations)
    }

    fn runes(&mut self, rules: &Rules) -> Result<Vec<Rune>> {
        let mut runes = Vec::new();
        for entry in self.list("runes")? {
            let at = format!("{}.runes", self.at);
            let mut fields = Fields::new(entry, at.clone())?;
            let name = fields.required_text("name")?.trim().to_lowercase();
            let vocations = fields.vocations(rules)?;
            if vocations.iter().any(|v| rules.characters.fights_with(v) == Some(ot_game::rules::FightsWith::Melee)) {
                bail!("{at}: melee vocations do not carry attack runes");
            }
            if name.is_empty() || vocations.is_empty() {
                bail!("{at}: a rune needs a name and vocations");
            }
            let count =
                fields.tiles_in("count", 1, rules.things.deal)?.ok_or_else(|| anyhow!("{at}: missing count"))?;
            let health = fields.tiles_in("health", 1, u32::MAX)?.ok_or_else(|| anyhow!("{at}: missing health"))?;
            let kind = match fields.required_text("kind")? {
                "ordinary" => RuneKind::Ordinary,
                "strong" => RuneKind::Strong,
                "spare" => RuneKind::Spare,
                other => bail!("{at}: unknown rune kind `{other}`"),
            };
            fields.finish()?;
            runes.push(Rune { name, vocations, count, health, kind });
        }
        Ok(runes)
    }

    fn potions(&mut self, key: &'static str, rules: &Rules) -> Result<Vec<Potion>> {
        if !self.has(key) {
            return Ok(Vec::new());
        }
        let mut potions = Vec::new();
        for entry in self.list(key)? {
            let at = format!("{}.{key}", self.at);
            let mut fields = Fields::new(entry, at.clone())?;
            let name = fields.required_text("name")?.trim().to_lowercase();
            if name.is_empty() {
                bail!("{at}: a potion needs a name");
            }
            let level = fields.tiles_in("level", 0, u16::MAX.into())?.ok_or_else(|| anyhow!("{at}: missing level"))?;
            let vocations = fields.vocations(rules)?;
            fields.finish()?;
            potions.push(Potion { name, level: level as u16, vocations });
        }
        Ok(potions)
    }

    fn finish(self) -> Result<()> {
        let mut unknown: Vec<&str> = self.table.keys().map(String::as_str).filter(|k| !self.seen.contains(k)).collect();
        unknown.sort_unstable();
        match unknown.first() {
            Some(key) => bail!("{}: unknown key `{key}`", self.at),
            None => Ok(()),
        }
    }
}

fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(i) => Some(*i as f64),
        Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

fn parse_hunts(entry: &Value, at: String) -> Result<Hunts> {
    let mut f = Fields::new(entry, at.clone())?;
    let missing = |key: &str| anyhow!("{at}: needs `{key}`");
    let skulls =
        f.get("skulls").and_then(Value::as_bool).ok_or_else(|| anyhow!("{at}: `skulls` must be true or false"))?;
    let grudges = match f.get("grudges") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| anyhow!("{at}: `grudges` must be true or false"))?,
    };
    let weights = |key: &str, value: &Value| -> Result<SkullWeights> {
        let mut table = Fields::new(value, format!("{at}.{key}"))?;
        let mut chance = |tie: &'static str| table.number_in(tie, 0.0, 1.0)?.ok_or_else(|| missing(tie));
        let stranger = if key == "unmarked" { 0.0 } else { chance("stranger")? };
        let weights = SkullWeights { stranger, rival: chance("rival")?, enemy: chance("enemy")? };
        table.finish()?;
        Ok(weights)
    };
    let red = weights("red", f.get("red").ok_or_else(|| missing("red"))?)?;
    let white = f.get("white").map(|v| weights("white", v)).transpose()?.unwrap_or_default();
    let far_from_safety = f.tiles_in("far_from_safety", 1, 100)?.ok_or_else(|| missing("far_from_safety"))?;
    let weakest = f.number_in("weakest", 0.0, 1.0)?.ok_or_else(|| missing("weakest"))?;
    if weakest == 0.0 {
        bail!("{at}: `weakest` must be greater than zero");
    }
    let mut hunts = Hunts { skulls, grudges, red, white, far_from_safety, weakest, ..Hunts::default() };
    if let Some(value) = f.get("unmarked") {
        hunts.unmarked = weights("unmarked", value)?;
    }
    hunts.tracks = f.number_in("tracks", 0.0, 1.0)?.unwrap_or(hunts.tracks);
    hunts.joins = f.number_in("joins", 0.0, 1.0)?.unwrap_or(hunts.joins);
    hunts.joins_from = f.number_in("joins_from", 0.0, 1.0)?.unwrap_or(hunts.joins_from);
    if hunts.joins_from == 0.0 {
        bail!("{at}: `joins_from` must be greater than zero");
    }
    hunts.peace_days = f.tiles_in("peace_days", 1, u32::MAX)?.unwrap_or(hunts.peace_days);
    hunts.peace_minutes = f.tiles_in("peace_minutes", 1, u32::MAX)?.unwrap_or(hunts.peace_minutes);
    if u64::from(hunts.peace_minutes) > u64::from(hunts.peace_days) * 24 * 60 {
        bail!("{at}: peace after an escape cannot last longer than after a death");
    }
    f.finish()?;
    Ok(hunts)
}

fn parse_goal(name: &str, value: &Value, at: String) -> Result<GoalDef> {
    let mut f = Fields::new(value, at.clone())?;
    let band = match f.text("band")? {
        None => Band::Casual,
        Some(b) => Band::parse(b).ok_or_else(|| anyhow!("{at}: unknown band \"{b}\" (casual, important or urgent)"))?,
    };
    let weight = f.number_in("weight", 0.001, 1000.0)?.unwrap_or(1.0);
    let min_seconds = f.number_in("min_seconds", 0.0, 86400.0)?.unwrap_or(0.0);
    let cooldown_seconds = f.number_in("cooldown_seconds", 0.0, 86400.0 * 7.0)?.unwrap_or(0.0);
    let plan = f.required_text("plan")?.to_string();
    let mut score = Vec::new();
    for (i, item) in f.list("score")?.iter().enumerate() {
        let at = format!("{at}, score {}", i + 1);
        let mut c = Fields::new(item, at.clone())?;
        let input_name = c.required_text("input")?;
        let input = Input::parse(input_name)
            .ok_or_else(|| anyhow!("{at}: unknown input \"{input_name}\" (known: {})", Input::NAMES))?;
        let curve = match c.text("curve")? {
            None => Curve::Linear,
            Some(n) => {
                Curve::parse(n).ok_or_else(|| anyhow!("{at}: unknown curve \"{n}\" (known: {})", Curve::NAMES))?
            }
        };
        let floor = c.number_in("floor", 0.0, 1.0)?.unwrap_or(0.0);
        c.finish()?;
        score.push(Consideration { name: input_name.to_string(), input, curve, floor });
    }
    if score.is_empty() {
        bail!("{at}: `score` needs at least one input (use {{ input = \"always\" }} for a constant)");
    }
    let mut satisfies = Vec::new();
    if let Some(value) = f.get("satisfies") {
        let table =
            value.as_table().ok_or_else(|| anyhow!("{at}: `satisfies` is a table, like {{ errands = 0.8 }}"))?;
        for (need_name, amount) in table {
            let need = Need::parse(need_name)
                .ok_or_else(|| anyhow!("{at}: unknown need \"{need_name}\" (known: {})", Need::NAMES))?;
            let amount = as_number(amount)
                .filter(|a| (0.0..=1.0).contains(a))
                .ok_or_else(|| anyhow!("{at}: `satisfies.{need_name}` must be between 0 and 1"))?;
            satisfies.push((need, amount));
        }
    }
    f.finish()?;
    Ok(GoalDef { name: name.to_string(), band, weight, min_seconds, cooldown_seconds, score, plan, satisfies })
}

fn parse_reaction(
    name: &str,
    value: &Value,
    at: String,
    check_line: &dyn Fn(&str) -> Result<()>,
) -> Result<ReactionDef> {
    let mut f = Fields::new(value, at.clone())?;
    let on_name = f.required_text("on")?;
    let on = Trigger::parse(on_name)
        .ok_or_else(|| anyhow!("{at}: unknown trigger \"{on_name}\" (known: {})", Trigger::NAMES))?;
    let texts = |value: Option<&Value>| -> Option<Vec<String>> {
        match value? {
            Value::String(s) => Some(vec![s.clone()]),
            Value::Array(a) => a.iter().map(|v| v.as_str().map(str::to_string)).collect(),
            _ => None,
        }
    };
    let lines = texts(f.get("say"))
        .filter(|l| !l.is_empty())
        .ok_or_else(|| anyhow!("{at}: `say` is a line, or a list of lines to pick from"))?;
    for line in &lines {
        // `{name}` becomes a name when the line is said; it is checked again then.
        check_line(&line.replace("{name}", "x")).with_context(|| at.clone())?;
    }
    let words = match f.get("words") {
        None => Vec::new(),
        value => texts(value).ok_or_else(|| anyhow!("{at}: `words` is a list of words"))?,
    };
    if on == Trigger::Greeted && words.is_empty() {
        bail!("{at}: a `greeted` reaction needs `words`: what counts as a hello");
    }
    if let Some(word) = words.iter().find(|w| !w.chars().any(char::is_alphanumeric)) {
        bail!("{at}: \"{word}\" in `words` has no letters: nobody could say it");
    }
    let mut whom = Vec::new();
    if f.has("whom") {
        for tie in f.list("whom")? {
            let tie = tie.as_str().and_then(Tie::parse);
            whom.push(tie.ok_or_else(|| anyhow!("{at}: `whom` is a list of: {}", Tie::NAMES))?);
        }
    }
    let delay = match f.get("delay") {
        None => (1.0, 4.0),
        Some(Value::Array(a)) if a.len() == 2 => as_number(&a[0])
            .zip(as_number(&a[1]))
            .filter(|(min, max)| *min >= 0.0 && min <= max && *max <= MAX_REACTION_DELAY)
            .ok_or_else(|| anyhow!("{at}: `delay` is [shortest, longest] in seconds, at most {MAX_REACTION_DELAY}"))?,
        Some(_) => bail!("{at}: `delay` is [shortest, longest] in seconds, at most {MAX_REACTION_DELAY}"),
    };
    let chance = f.number_in("chance", 0.0, 1.0)?.unwrap_or(0.5);
    let def = ReactionDef {
        name: name.to_string(),
        on,
        whom,
        within: f.tiles_in("within", 1, 7)?.unwrap_or(4),
        chance,
        chance_for_bots: f.number_in("chance_for_bots", 0.0, 1.0)?.unwrap_or(chance),
        cooldown_seconds: f.number_in("cooldown_seconds", 5.0, 86400.0)?.unwrap_or(30.0),
        again_after_seconds: f.number_in("again_after_minutes", 1.0, 100_000.0)?.unwrap_or(240.0) * 60.0,
        delay,
        lines,
        words: words.iter().map(|w| w.to_lowercase()).collect(),
    };
    f.finish()?;
    Ok(def)
}

/// One of the sections under `[relations]`.
fn parse_relations(
    defs: &mut RelationDefs,
    name: &str,
    value: &Value,
    at: String,
    check_line: &dyn Fn(&str) -> Result<()>,
) -> Result<()> {
    let mut f = Fields::new(value, at.clone())?;
    match name {
        "standing" => {
            let usual = RelationDefs::default();
            defs.friend = f.number_in("friend", 0.1, 10.0)?.unwrap_or(usual.friend);
            defs.rival = f.number_in("rival", -100.0, -0.1)?.unwrap_or(usual.rival);
            defs.enemy = f.number_in("enemy", -100.0, -0.1)?.unwrap_or(usual.enemy);
            defs.partner_hunts = f.tiles_in("partner_hunts", 1, 1000)?.unwrap_or(usual.partner_hunts);
            defs.partner_days = f.number_in("partner_days", 0.01, 180.0)?.unwrap_or(usual.partner_days);
            if defs.enemy > defs.rival {
                bail!("{at}: `enemy` must not be above `rival`");
            }
        }
        "help" => {
            let missing = || anyhow!("{at}: needs `friends`, how likely a friend is helped");
            defs.help_friends = f.number_in("friends", 0.0, 1.0)?.ok_or_else(missing)?;
        }
        "town" => {
            let missing = || anyhow!("{at}: needs `stand_with_friends`, how likely it goes and stands with one");
            defs.stand_with_friends = f.number_in("stand_with_friends", 0.0, 1.0)?.ok_or_else(missing)?;
        }
        "gifts" => {
            let mut lines = |key: &'static str| -> Result<Vec<String>> {
                let lines: Option<Vec<String>> = f.list(key)?.iter().map(|v| v.as_str().map(str::to_string)).collect();
                let lines = lines.ok_or_else(|| anyhow!("{at}: `{key}` is a list of lines"))?;
                for line in &lines {
                    check_line(&line.replace("{name}", "x")).with_context(|| at.clone())?;
                }
                Ok(lines)
            };
            let (say, thanks) = (lines("say")?, lines("thanks")?);
            defs.gifts = Some(GiftDefs {
                chance: f.number_in("chance", 0.0, 1.0)?.unwrap_or(0.5),
                again_seconds: f.number_in("again_hours", 0.01, 1000.0)?.unwrap_or(6.0) * 3600.0,
                keep_potions: f.tiles_in("keep_potions", 0, 100)?.unwrap_or(3),
                keep_food: f.tiles_in("keep_food", 0, 100)?.unwrap_or(6),
                most: f.tiles_in("most", 1, 20)?.unwrap_or(5),
                say,
                thanks,
            });
        }
        _ => bail!("{at}: unknown (known: standing, help, gifts)"),
    }
    f.finish()
}

/// The most steps one goal's plan may have once the plans it uses are unfolded.
pub const MAX_PLAN_STEPS: usize = 500;
/// The longest a reaction may be thought over. It must stay well inside the time a
/// bot remembers whom it just greeted, or two bots could answer each other for ever.
const MAX_REACTION_DELAY: f64 = 30.0;

const ACTIONS: [&str; 14] = [
    "wait", "idle", "offline", "say", "walk_to", "gather", "hunt", "part", "depot", "shop", "bank", "sail", "turn",
    "plan",
];

fn parse_step(value: &Value, at: String, check_line: &dyn Fn(&str) -> Result<()>) -> Result<StepDef> {
    let mut f = Fields::new(value, at.clone())?;
    let named: Vec<&str> = ACTIONS.into_iter().filter(|a| f.has(a)).collect();
    let [action] = named[..] else {
        bail!("{at}: a step does exactly one of: {}", ACTIONS.join(", "));
    };
    let action = match action {
        "wait" => {
            let (min, max) = match f.get("wait").unwrap() {
                Value::Array(a) if a.len() == 2 => (as_number(&a[0]), as_number(&a[1])),
                v => (as_number(v), as_number(v)),
            };
            match (min, max) {
                (Some(min), Some(max)) if min >= 0.0 && max >= min && max <= 86400.0 => Action::Wait { min, max },
                _ => bail!("{at}: `wait` is a number of seconds, or [shortest, longest]"),
            }
        }
        "offline" if f.table.get("offline").and_then(Value::as_str) == Some("night") => {
            f.get("offline");
            Action::Sleep
        }
        word @ ("idle" | "offline") => {
            let idle = word == "idle";
            let (min, max) = match f.table.get(word) {
                Some(Value::Array(a)) if a.len() == 2 => (as_number(&a[0]), as_number(&a[1])),
                _ => (None, None),
            };
            if idle {
                f.get("idle");
            } else {
                f.get("offline");
            }
            match (min, max) {
                (Some(min), Some(max)) if idle && min > 0.0 && max >= min && max <= 86400.0 => {
                    Action::Idle { min, max }
                }
                (Some(min), Some(max)) if !idle && min > 0.0 && max >= min && max <= 1440.0 => {
                    Action::Offline { min, max }
                }
                _ if idle => bail!("{at}: `idle` is [shortest, longest] in seconds"),
                _ => bail!("{at}: `offline` is [shortest, longest] in minutes, up to a day, or \"night\""),
            }
        }
        "say" => {
            let lines: Option<Vec<String>> = match f.get("say").unwrap() {
                Value::String(s) => Some(vec![s.clone()]),
                Value::Array(a) => a.iter().map(|v| v.as_str().map(str::to_string)).collect(),
                _ => None,
            };
            let lines = lines
                .filter(|l| !l.is_empty())
                .ok_or_else(|| anyhow!("{at}: `say` is a line, or a list of lines to pick from"))?;
            for line in &lines {
                check_line(line).with_context(|| at.clone())?;
            }
            Action::Say { lines }
        }
        "depot" => match f.required_text("depot")? {
            "store" => Action::Depot,
            _ => bail!("{at}: expected depot = \"store\""),
        },
        "shop" => {
            let wrong = || anyhow!("{at}: `shop` is a list of errands ({})", Errand::NAMES);
            let named = match f.get("shop") {
                Some(Value::Array(names)) if !names.is_empty() => names.iter().map(Value::as_str).collect(),
                Some(Value::String(name)) => vec![Some(name.as_str())],
                _ => return Err(wrong()),
            };
            let errands: Option<Vec<Errand>> = named.into_iter().map(|name| Errand::parse(name?)).collect();
            Action::Shop { errands: errands.ok_or_else(wrong)? }
        }
        "bank" => match f.required_text("bank")? {
            "deposit" => Action::Bank { ask: false },
            "ask" => Action::Bank { ask: true },
            _ => bail!(
                "{at}: `bank` is \"deposit\" (go when there is gold to put away) or \"ask\" (also to hear the balance)"
            ),
        },
        "sail" => match f.required_text("sail")? {
            "where_it_wants" => Action::Sail,
            _ => bail!("{at}: `sail` is \"where_it_wants\""),
        },
        "hunt" => match f.get("hunt") {
            Some(Value::Array(a)) if a.len() == 2 => match (as_number(&a[0]), as_number(&a[1])) {
                (Some(min), Some(max)) if min > 0.0 && max >= min && max <= 600.0 => Action::Hunt { min, max },
                _ => bail!("{at}: `hunt` is [shortest, longest] in minutes, up to 600"),
            },
            _ => bail!("{at}: `hunt` is [shortest, longest] in minutes, up to 600"),
        },
        "gather" => {
            let minutes = f.number_in("gather", 0.1, 30.0)?;
            Action::Gather { minutes: minutes.ok_or_else(|| anyhow!("{at}: `gather` is a number of minutes"))? }
        }
        "part" => match f.required_text("part")? {
            "at_the_depot" => Action::Part,
            _ => bail!("{at}: `part` is \"at_the_depot\""),
        },
        "walk_to" if f.table.get("walk_to").and_then(Value::as_str) == Some("hunting_ground") => {
            f.required_text("walk_to")?;
            Action::WalkToGround
        }
        "walk_to" => {
            let place = match f.required_text("walk_to")? {
                "random_spot" => Place::RandomSpot { radius: f.tiles_in("radius", 1, 7)?.unwrap_or(5) },
                "hangout" => Place::Hangout,
                "street" => {
                    let range = match f.get("distance") {
                        None => Some((8.0, 30.0)),
                        Some(Value::Array(a)) if a.len() == 2 => as_number(&a[0]).zip(as_number(&a[1])),
                        Some(_) => None,
                    };
                    let whole = |n: f64| n.fract() == 0.0;
                    match range {
                        Some((min, max))
                            if (1.0..=200.0).contains(&min)
                                && min <= max
                                && max <= 200.0
                                && whole(min)
                                && whole(max) =>
                        {
                            Place::Street { min: min as u32, max: max as u32 }
                        }
                        _ => bail!("{at}: `distance` is [nearest, farthest] in whole tiles, between 1 and 200"),
                    }
                }
                other => match PlaceKind::parse(other) {
                    Some(kind) => Place::Spot { kind },
                    None => bail!("{at}: unknown place \"{other}\" (known: {})", Place::NAMES),
                },
            };
            Action::WalkTo { place, near: f.tiles_in("near", 0, 10)?.unwrap_or(0) }
        }
        "turn" => match f.required_text("turn")? {
            "random" => Action::Turn { dir: None },
            name => match Direction::from_name(name).filter(|d| !d.is_diagonal()) {
                Some(dir) => Action::Turn { dir: Some(dir) },
                None => bail!("{at}: `turn` is north, east, south, west or random"),
            },
        },
        _ => Action::Plan { name: f.required_text("plan")?.to_string() },
    };
    let chance = f.number_in("chance", 0.0, 1.0)?;
    let cooldown = f.number_in("cooldown", 0.0, 86400.0 * 7.0)?;
    let longer_for = match f.text("longer_for")? {
        None => None,
        Some(side) => match Input::parse(side) {
            Some(input @ (Input::Brave | Input::Greedy | Input::Social | Input::Lazy | Input::Patient)) => Some(input),
            _ => bail!("{at}: `longer_for` is a side of the personality, such as \"personality.lazy\""),
        },
    };
    let timed =
        matches!(action, Action::Wait { .. } | Action::Idle { .. } | Action::Offline { .. } | Action::Hunt { .. });
    if longer_for.is_some() && !timed {
        bail!("{at}: `longer_for` goes with a step that takes its time: wait, idle, hunt or offline");
    }
    f.finish()?;
    Ok(StepDef { action, chance, cooldown, longer_for })
}

fn parse_plan(value: &Value, at: String, check_line: &dyn Fn(&str) -> Result<()>) -> Result<PlanDef> {
    let mut f = Fields::new(value, at.clone())?;
    let kind = match f.text("kind")? {
        None | Some("sequence") => PlanKind::Sequence,
        Some("first_of") => PlanKind::FirstOf,
        Some("one_of") => PlanKind::OneOf,
        Some(other) => bail!("{at}: unknown kind \"{other}\" (sequence, first_of or one_of)"),
    };
    let mut steps = Vec::new();
    for (i, step) in f.list("steps")?.iter().enumerate() {
        steps.push(parse_step(step, format!("{at}, step {}", i + 1), check_line)?);
    }
    if steps.is_empty() {
        bail!("{at}: a plan needs at least one step");
    }
    // A bot that comes back from a break starts afresh: nothing after it is done.
    let early = steps.iter().rev().skip(1).any(|step| matches!(step.action, Action::Offline { .. } | Action::Sleep));
    if early && kind == PlanKind::Sequence {
        bail!("{at}: `offline` is the last step of its plan: the bot comes back with a fresh mind");
    }
    f.finish()?;
    Ok(PlanDef { kind, steps })
}

/// Every `.toml` file in `dir`, by name, and what is in it.
fn files_in(dir: &Path) -> Result<Vec<(String, String)>> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("cannot read the behavior folder {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    let read = |file: std::path::PathBuf| {
        let text = std::fs::read_to_string(&file).with_context(|| format!("cannot read {}", file.display()))?;
        Ok((file.display().to_string(), text))
    };
    files.into_iter().map(read).collect()
}

impl Behavior {
    /// Only where the lines between friend, rival and the rest are drawn, out of
    /// the files in `dir`: for looking back at what the bots remember.
    pub fn relations(dir: &Path) -> Result<RelationDefs> {
        let mut defs = RelationDefs::default();
        for (file, text) in files_in(dir)? {
            let root: Table = toml::from_str(&text).map_err(|e| anyhow!("{file}: {e}"))?;
            for (name, entry) in root.get("relations").and_then(Value::as_table).into_iter().flatten() {
                parse_relations(&mut defs, name, entry, format!("{file}: relations \"{name}\""), &|_| Ok(()))?;
            }
        }
        Ok(defs)
    }

    /// Reads every `.toml` file in `dir`. `blocked_words` are the fragments the server's
    /// chat filter rejects: a line containing one is an error here, not a public
    /// "message blocked" notice in the game. `rules` say how long a line may be and
    /// which vocations there are.
    pub fn load(dir: &Path, blocked_words: &[String], rules: &Rules) -> Result<Behavior> {
        Behavior::from_sources(&files_in(dir)?, blocked_words, rules)
    }

    /// `sources` are (file name, contents) pairs.
    pub fn from_sources(sources: &[(String, String)], blocked_words: &[String], rules: &Rules) -> Result<Behavior> {
        let longest = rules.talk.longest_line;
        let check_line = |line: &str| -> Result<()> {
            let seen = ot_data::chat_filter::normalize(line);
            if line.trim().is_empty() || line.chars().count() > longest {
                bail!("a line must have between 1 and {longest} characters");
            }
            match blocked_words.iter().find(|w| seen.contains(w.as_str())) {
                Some(word) => bail!("the line \"{line}\" contains \"{word}\", which the server's chat filter blocks"),
                None => Ok(()),
            }
        };
        let mut goals: Vec<GoalDef> = Vec::new();
        let mut plans: BTreeMap<String, PlanDef> = BTreeMap::new();
        let mut reactions: Vec<ReactionDef> = Vec::new();
        let mut reflexes = ReflexDefs::default();
        let mut pack = PackDefs::default();
        let mut outfit = crate::wardrobe::OutfitDefs::default();
        let mut home: Option<HomeDef> = None;
        let mut courage = None;
        let mut hunt_memory = None;
        let mut sleep = None;
        let mut temperaments = Temperaments::default();
        let mut hunts = None;
        let mut mood = None;
        let mut watchlist = None;
        let mut company = super::company::CompanyDefs::default();
        let mut talk: Option<super::talk::TalkDefs> = None;
        let mut relations = RelationDefs::default();
        let mut switch_set = false;
        let mut needs = NeedRates::default();
        let mut rise = [None; Need::ALL.len()];
        let mut fall = [None; Need::ALL.len()];
        for (file, text) in sources {
            let root: Table = toml::from_str(text).map_err(|e| anyhow!("{file}: {e}"))?;
            for (section, value) in &root {
                let entries = value.as_table().ok_or_else(|| anyhow!("{file}: `{section}` must be a table"))?;
                for (name, entry) in entries {
                    let at = format!("{file}: {section} \"{name}\"");
                    match section.as_str() {
                        "goal" => {
                            if goals.iter().any(|g| g.name == *name) {
                                bail!("{at}: there is already a goal with this name");
                            }
                            goals.push(parse_goal(name, entry, at)?);
                        }
                        "plan" => {
                            let plan = parse_plan(entry, at.clone(), &check_line)?;
                            if plans.insert(name.clone(), plan).is_some() {
                                bail!("{at}: there is already a plan with this name");
                            }
                        }
                        "need" => {
                            let need = Need::parse(name).ok_or_else(|| anyhow!("{at}: unknown need"))?;
                            if rise[need as usize].is_some() {
                                bail!("{at}: this need already has its rates");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let missing = || anyhow!("{at}: needs `rise_per_minute`");
                            rise[need as usize] = Some(f.number_in("rise_per_minute", 0.0, 60.0)?.ok_or_else(missing)?);
                            if need == Need::Hunt {
                                needs.island_until_level = f.tiles_in("island_until_level", 2, u32::from(u16::MAX))?;
                                needs.island_hunt_floor = f.number_in("island_hunt_floor", 0.0, 1.0)?.unwrap_or(0.0);
                            }
                            if need != Need::Restless && f.has("fall_per_minute") {
                                bail!("{at}: this need only rises; goals ease it with `satisfies`");
                            }
                            fall[need as usize] = Some(f.number_in("fall_per_minute", 0.0, 60.0)?.unwrap_or(0.0));
                            f.finish()?;
                        }
                        "reflex" => {
                            let mut f = Fields::new(entry, at.clone())?;
                            match name.as_str() {
                                "fight_back" if reflexes.fight_back.is_some() => {
                                    bail!("{at}: there is already a reflex with this name")
                                }
                                "heal" if reflexes.heal.is_some() => {
                                    bail!("{at}: there is already a reflex with this name")
                                }
                                "strike" if reflexes.strike.is_some() => {
                                    bail!("{at}: there is already a reflex with this name")
                                }
                                "flee" if reflexes.flee.is_some() => {
                                    bail!("{at}: there is already a reflex with this name")
                                }
                                "fight_back" => {
                                    let calm = f.number_in("calm_after_seconds", 2.0, 120.0)?.unwrap_or(8.0);
                                    reflexes.fight_back = Some(FightBack { calm_after_seconds: calm });
                                }
                                "heal" => {
                                    let missing = || anyhow!("{at}: needs `below`, a share of full health");
                                    let below = f.number_in("below", 0.05, 0.95)?.ok_or_else(missing)?;
                                    let potions = f.potions("potions", rules)?;
                                    let mana_potions = f.potions("mana_potions", rules)?;
                                    reflexes.heal = Some(Heal { below, potions, mana_potions });
                                }
                                "strike" => {
                                    let missing = || anyhow!("{at}: needs `keep_mana`, a share of full mana");
                                    let keep_mana = f.number_in("keep_mana", 0.0, 1.0)?.ok_or_else(missing)?;
                                    let crowd = f.tiles_in("crowd", 3, 8)?.unwrap_or(3) as usize;
                                    reflexes.strike = Some(Strike { keep_mana, crowd, runes: f.runes(rules)? });
                                }
                                "flee" => {
                                    let missing = || anyhow!("{at}: needs `below`, a share of full health");
                                    let below = f.number_in("below", 0.05, 0.9)?.ok_or_else(missing)?;
                                    let careful_minutes = f.number_in("careful_minutes", 0.0, 600.0)?.unwrap_or(30.0);
                                    reflexes.flee = Some(Flee { below, careful_minutes });
                                }
                                _ => bail!("{at}: unknown reflex (known: fight_back, heal, strike, flee)"),
                            }
                            f.finish()?;
                        }
                        "reaction" => {
                            if reactions.iter().any(|r| r.name == *name) {
                                bail!("{at}: there is already a reaction with this name");
                            }
                            reactions.push(parse_reaction(name, entry, at, &check_line)?);
                        }
                        "temperament" => {
                            if temperaments.kinds.iter().any(|k| k.name == *name) {
                                bail!("{at}: there is already a temperament with this name");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let mut flag = |key: &'static str| match f.get(key) {
                                None => Ok(false),
                                Some(Value::Boolean(yes)) => Ok(*yes),
                                Some(_) => Err(anyhow!("{at}: `{key}` must be true or false")),
                            };
                            let (takes_monsters, steals, attacks) =
                                (flag("takes_monsters")?, flag("steals")?, flag("attacks")?);
                            let missing = || anyhow!("{at}: needs `chance`, how many bots are like this");
                            let chance = f.number_in("chance", 0.0, 1000.0)?.ok_or_else(missing)?;
                            let helps = f.number_in("helps", 0.0, 1.0)?.unwrap_or(0.0);
                            let fights_back = f.number_in("fights_back", 0.0, 1.0)?.unwrap_or(0.0);
                            let quarrels = f.number_in("quarrels", 0.0, 1.0)?.unwrap_or(0.0);
                            let follows = f.number_in("follows", 0.0, 60.0)?.unwrap_or(0.0);
                            let hunts_marked = f.number_in("hunts_marked", 0.0, 1.0)?.unwrap_or(0.0);
                            let late = f.number_in("late", 0.0, 1.0)?.unwrap_or(0.0);
                            f.finish()?;
                            let name = name.clone();
                            temperaments.kinds.push(Temperament {
                                name,
                                chance,
                                helps,
                                takes_monsters,
                                steals,
                                fights_back,
                                attacks,
                                quarrels,
                                follows,
                                hunts_marked,
                                late,
                            });
                        }
                        "players" if name == "watchlist" => {
                            if watchlist.is_some() {
                                bail!("{at}: the watchlist is already set in another place");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let on = f
                                .get("on")
                                .and_then(Value::as_bool)
                                .ok_or_else(|| anyhow!("{at}: `on` must be true or false"))?;
                            let most = f
                                .get("most")
                                .and_then(Value::as_integer)
                                .filter(|n| (1..=20).contains(n))
                                .ok_or_else(|| anyhow!("{at}: `most` must be an integer from 1 to 20"))?;
                            f.finish()?;
                            watchlist = Some(on.then_some(most as usize));
                        }
                        "players" if name == "mood" => {
                            if mood.is_some() {
                                bail!("{at}: the mood is already set in another place");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let on = f
                                .get("on")
                                .and_then(Value::as_bool)
                                .ok_or_else(|| anyhow!("{at}: `on` must be true or false"))?;
                            let players = match f.get("players") {
                                None => false,
                                Some(v) => {
                                    v.as_bool().ok_or_else(|| anyhow!("{at}: `players` must be true or false"))?
                                }
                            };
                            let days = f.tiles_in("days", 1, u32::MAX)?.unwrap_or(7);
                            let hours = f.range_in("hours", 0.01, 24.0)?.unwrap_or((1.0, 2.0));
                            let now = f.text("now")?.unwrap_or("").trim().to_string();
                            f.finish()?;
                            mood = Some(on.then_some(MoodDef { players, days, hours, now }));
                        }
                        "players" if name == "hunts" => {
                            if hunts.is_some() {
                                bail!("{at}: the hunts are already set in another place");
                            }
                            hunts = Some(parse_hunts(entry, at)?);
                        }
                        "players" => {
                            if name == "says" {
                                let mut f = Fields::new(entry, at.clone())?;
                                let mut lines = |key: &'static str| -> Result<Vec<String>> {
                                    let line = |v: &Value| v.as_str().map(str::to_string);
                                    let lines: Option<Vec<String>> = f.list(key)?.iter().map(line).collect();
                                    let lines = lines.ok_or_else(|| anyhow!("{at}: `{key}` is a list of lines"))?;
                                    for line in &lines {
                                        let plain = line.replace("{name}", "x").replace("{place}", "x");
                                        check_line(&plain).with_context(|| at.clone())?;
                                    }
                                    Ok(lines)
                                };
                                let (warn, help, why) = (lines("warn")?, lines("help")?, lines("why")?);
                                // Files from before there were quarrels do without.
                                let mut if_any =
                                    |key| if entry.get(key).is_some() { lines(key) } else { Ok(Vec::new()) };
                                let (mine, thief, enough) = (if_any("mine")?, if_any("thief")?, if_any("enough")?);
                                let complaints = if_any("complaints")?;
                                let (sorry, cheeky) = (if_any("sorry")?, if_any("cheeky")?);
                                let (coming, seen) = (if_any("coming")?, if_any("seen")?);
                                let lets_get = if_any("lets_get")?;
                                temperaments.lines = super::duel::Lines { warn, help, coming, seen, lets_get, why };
                                temperaments.quarrel_lines = super::quarrel::Lines { mine, thief, enough };
                                temperaments.thief_lines = super::caught::Lines { complaints, sorry, cheeky };
                                f.finish()?;
                                continue;
                            }
                            if name != "attacks" {
                                bail!("{at}: unknown (known: attacks, hunts, mood, says, watchlist)");
                            }
                            // One switch, in one place: a second file must not
                            // quietly turn it the other way.
                            if std::mem::replace(&mut switch_set, true) {
                                bail!("{at}: the switch is already set in another place");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let wanted = f.get("on_real_players").and_then(Value::as_str);
                            temperaments.real_players = wanted
                                .and_then(RealPlayers::parse)
                                .ok_or_else(|| anyhow!("{at}: needs `on_real_players`: {}", RealPlayers::NAMES))?;
                            f.finish()?;
                        }
                        "relations" => parse_relations(&mut relations, name, entry, at, &check_line)?,
                        "talk" => {
                            if name != "small" || talk.is_some() {
                                bail!("{at}: there is one section [talk.small]");
                            }
                            let defs: super::talk::TalkDefs = entry.clone().try_into().with_context(|| at.clone())?;
                            defs.check(longest).with_context(|| at.clone())?;
                            talk = Some(defs);
                        }
                        "company" if name == "manners" => {
                            let mut f = Fields::new(entry, at.clone())?;
                            let mut pair = |key: &'static str, high: f64| -> Result<(f64, f64)> {
                                let numbers: Option<Vec<f64>> = f.list(key)?.iter().map(as_number).collect();
                                match numbers.as_deref() {
                                    Some([low, top]) if *low >= 0.0 && top >= low && *top <= high => Ok((*low, *top)),
                                    _ => bail!("{at}: `{key}` is [least, most], 0 to {high}"),
                                }
                            };
                            (company.sociable, company.stay_minutes) =
                                (pair("sociable", 1.0)?, pair("stay_minutes", 1440.0)?);
                            company.thinks_seconds = pair("thinks_seconds", 60.0)?;
                            company.skull_seconds = pair("skull_seconds", 60.0)?;
                            let missing = |key: &str| anyhow!("{at}: `{key}` is missing");
                            company.stays = f.number_in("stays", 0.0, 1.0)?.ok_or_else(|| missing("stays"))?;
                            company.wait_for_seconds = f
                                .number_in("wait_for_seconds", 10.0, 3600.0)?
                                .ok_or_else(|| missing("wait_for_seconds"))?;
                            company.heal_below =
                                f.number_in("heal_below", 0.0, 1.0)?.ok_or_else(|| missing("heal_below"))?;
                            if let Some(most) = f.number_in("hunt_together", 1.0, 4.0)? {
                                company.band_most = most as usize;
                            }
                            if let Some(minutes) = f.number_in("stay_away_minutes", 1.0, 1440.0)? {
                                company.stay_away_minutes = minutes;
                            }
                            f.finish()?;
                        }
                        // Everything else in there is a language.
                        "company" => {
                            let mut f = Fields::new(entry, at.clone())?;
                            let mut phrases = |key: &'static str, said: bool| -> Result<Vec<String>> {
                                let list: Option<Vec<String>> =
                                    f.list(key)?.iter().map(|v| v.as_str().map(str::to_string)).collect();
                                let list = list.filter(|list| !list.is_empty());
                                let list = list.ok_or_else(|| anyhow!("{at}: `{key}` is a list of lines"))?;
                                for line in list.iter().filter(|_| said) {
                                    check_line(&line.replace("{name}", "x")).with_context(|| at.clone())?;
                                }
                                Ok(list)
                            };
                            company.tongues.push(super::company::Tongue {
                                come: phrases("come", false)?,
                                wait: phrases("wait", false)?,
                                follow: phrases("follow", false)?,
                                help: phrases("help", false)?,
                                leave: phrases("leave", false)?,
                                not: phrases("not", false)?,
                                friendly: phrases("friendly", false)?,
                                yes: phrases("yes", true)?,
                                no: phrases("no", true)?,
                                later: phrases("later", true)?,
                                taken: phrases("taken", true)?,
                                ok: phrases("ok", true)?,
                                lost: phrases("lost", true)?,
                                no_way: phrases("no_way", true)?,
                                bye: phrases("bye", true)?,
                                must_go: phrases("must_go", true)?,
                                ask: phrases("ask", true)?,
                                never: if entry.get("never").is_some() { phrases("never", true)? } else { Vec::new() },
                                // Without these a bot stays, whatever it is asked.
                                go_away: if entry.get("go_away").is_some() {
                                    phrases("go_away", false)?
                                } else {
                                    Vec::new()
                                },
                                not_you: if entry.get("not_you").is_some() {
                                    phrases("not_you", false)?
                                } else {
                                    Vec::new()
                                },
                                polite: if entry.get("polite").is_some() {
                                    phrases("polite", false)?
                                } else {
                                    Vec::new()
                                },
                                angry: if entry.get("angry").is_some() { phrases("angry", false)? } else { Vec::new() },
                                goes: if entry.get("goes").is_some() { phrases("goes", true)? } else { Vec::new() },
                                stays: phrases("stays", true)?,
                            });
                            f.finish()?;
                        }
                        "looks" => {
                            if name != "outfit" {
                                bail!("{at}: unknown (known: outfit)");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let wrong = || anyhow!("{at}: `keep_days` is [shortest, longest], 1 to 3650");
                            if let Some(days) = f.get("keep_days") {
                                outfit.keep_days =
                                    match days.as_array().map(|a| a.iter().map(as_number).collect::<Vec<_>>()) {
                                        Some(a) => match a.as_slice() {
                                            [Some(min), Some(max)] if *min >= 1.0 && max >= min && *max <= 3650.0 => {
                                                (*min, *max)
                                            }
                                            _ => return Err(wrong()),
                                        },
                                        None => return Err(wrong()),
                                    };
                            }
                            if let Some(chance) = f.number_in("new_colours_chance", 0.0, 1.0)? {
                                outfit.new_colours = chance;
                            }
                            f.finish()?;
                        }
                        "travel" => {
                            if name != "boats" || pack.travel.is_some() {
                                bail!("{at}: there is one section [travel.boats]");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            pack.travel = Some(super::travel::TravelDefs {
                                keep_gold: f.number_in("keep_gold", 0.0, 1e6)?.unwrap_or(100.0) as u32,
                                stay_hours: f.range_in("stay_hours", 0.01, 1000.0)?.unwrap_or((3.0, 8.0)),
                                home_hours: f.range_in("home_hours", 0.01, 1000.0)?.unwrap_or((4.0, 12.0)),
                                gear_gain: f.number_in("gear_gain", 0.0, 10.0)?.unwrap_or(0.2),
                                gear_points: f.tiles_in("gear_points", 1, 1000)?.unwrap_or(3),
                                think_minutes: f.range_in("think_minutes", 0.01, 1440.0)?.unwrap_or((5.0, 20.0)),
                                friend_score: f.number_in("friend_score", 0.05, 1000.0)?.unwrap_or(1.0),
                            });
                            f.finish()?;
                        }
                        "hunt" if name == "memory" => {
                            if hunt_memory.is_some() {
                                bail!("{at}: there is one section [hunt.memory]");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let missing = |key: &str| anyhow!("{at}: needs `{key}`");
                            let after_death =
                                f.tiles_in("after_death", 2, 100)?.ok_or_else(|| missing("after_death"))?;
                            hunt_memory = Some(super::hunting::MemoryDef {
                                after_death,
                                after_flight: f
                                    .tiles_in("after_flight", 1, after_death - 1)?
                                    .ok_or_else(|| missing("after_flight"))?,
                                min_minutes: f
                                    .number_in("min_minutes", 1.0, 1440.0)?
                                    .ok_or_else(|| missing("min_minutes"))?,
                                latest: f.number_in("latest", 0.01, 0.99)?.ok_or_else(|| missing("latest"))?,
                                weight: f.number_in("weight", 0.0, 0.15)?.ok_or_else(|| missing("weight"))?,
                                recent_hunts: f.tiles_in("recent_hunts", 1, 32)?.unwrap_or(4) as usize,
                                boredom: f.number_in("boredom", 0.0, 0.5)?.unwrap_or(0.5),
                            });
                            f.finish()?;
                        }
                        "hunt" => {
                            let mut f = Fields::new(entry, at.clone())?;
                            if name != "courage" || courage.is_some() {
                                bail!("{at}: there is one section [hunt.courage]");
                            }
                            let mut share = |key| {
                                let missing = || anyhow!("{at}: needs `{key}`, a share of the bot's own level");
                                f.number_in(key, 0.1, 5.0)?.ok_or_else(missing)
                            };
                            let (timid, usual, brave) = (share("timid")?, share("usual")?, share("brave")?);
                            if timid > usual || usual > brave {
                                bail!("{at}: the timid dare no more than the usual, and those no more than the brave");
                            }
                            let crazy = if f.has("crazy") {
                                let missing = |key: &str| anyhow!("{at}: `crazy` needs `{key}`, from 0 to 1");
                                Some(super::hunting::Crazy {
                                    dares: f.number_in("crazy", 1.0, 5.0)?.unwrap_or(1.0),
                                    from: f.number_in("crazy_from", 0.0, 1.0)?.ok_or_else(|| missing("crazy_from"))?,
                                    chance: f
                                        .number_in("crazy_chance", 0.0, 1.0)?
                                        .ok_or_else(|| missing("crazy_chance"))?,
                                })
                            } else {
                                None
                            };
                            courage = Some(super::hunting::Courage { timid, usual, brave, crazy });
                            f.finish()?;
                        }
                        "home" => {
                            if name != "town" && name != "cities" {
                                bail!("{at}: unknown (known: town, or cities for more than one)");
                            }
                            if home.is_some() {
                                bail!("{at}: this is already set");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let wide = f.tiles_in("reach", 20, 5000)?.unwrap_or(150);
                            let deep = f.tiles_in("hunt_floors", 0, 15)?.unwrap_or(0) as u8;
                            let trip = f.tiles_in("hunt_reach", 20, 5000)?.unwrap_or(wide.min(120));
                            if name == "cities" && !f.has("names") && rules.cities.is_empty() {
                                // A world of one town: they live wherever that is.
                                f.finish()?;
                                continue;
                            }
                            let towns: Option<Vec<String>> = if name == "town" {
                                f.text("name")?.map(|town| vec![town.trim().to_string()])
                            } else if f.has("names") {
                                let names = f.list("names")?.iter();
                                names.map(|name| name.as_str().map(|name| name.trim().to_string())).collect()
                            } else {
                                // Those the profile knows to be fit to live in.
                                Some(rules.cities.iter().map(|city| city.to_string()).collect())
                            };
                            let fine = |towns: &Vec<String>| !towns.is_empty() && !towns.iter().any(String::is_empty);
                            let Some(towns) = towns.filter(fine) else {
                                bail!("{at}: needs `name`, the name of a town on the map (or `names`, a list of them)");
                            };
                            home = Some(HomeDef { towns, reach: wide, hunt_floors: deep, hunt_reach: trip });
                            f.finish()?;
                        }
                        "sleep" => {
                            if name != "night" {
                                bail!("{at}: unknown (known: night)");
                            }
                            if sleep.is_some() {
                                bail!("{at}: this is already set");
                            }
                            let mut f = Fields::new(entry, at.clone())?;
                            let hours = match f.get("hours") {
                                Some(Value::Array(a)) if a.len() == 2 => as_number(&a[0]).zip(as_number(&a[1])),
                                _ => None,
                            };
                            sleep = match hours {
                                Some((shortest, longest))
                                    if shortest > 0.0 && longest >= shortest && longest <= 16.0 =>
                                {
                                    Some(super::hours::HoursDef { shortest, longest })
                                }
                                _ => bail!("{at}: `hours` is [shortest, longest], up to 16"),
                            };
                            f.finish()?;
                        }
                        "pack" => {
                            let mut f = Fields::new(entry, at.clone())?;
                            match name.as_str() {
                                "loot" if pack.loot.is_some() => bail!("{at}: this is already set"),
                                "eat" if pack.eat.is_some() => bail!("{at}: this is already set"),
                                "supplies" if pack.supplies.is_some() => bail!("{at}: this is already set"),
                                "weapons" => {
                                    let names = rules.characters.vocations.iter().map(|&(name, _)| name);
                                    for vocation in names.chain([ot_game::rules::NO_VOCATION]) {
                                        if !f.has(vocation) {
                                            continue;
                                        }
                                        let wrong = || anyhow!("{at}.{vocation}: must be a list of item names");
                                        let mut list = Vec::new();
                                        for item in f.list(vocation)? {
                                            let name = item.as_str().map(str::trim).filter(|name| !name.is_empty());
                                            list.push(name.ok_or_else(wrong)?.to_lowercase());
                                        }
                                        pack.weapons.insert(vocation.to_string(), list);
                                    }
                                }
                                "savings" if pack.savings.is_some() => bail!("{at}: this is already set"),
                                "savings" => {
                                    let pocket = f.tiles_in("pocket", 0, 1_000_000)?.unwrap_or(100);
                                    let above = f.tiles_in("above", 0, 1_000_000)?.unwrap_or(pocket * 2);
                                    if above < pocket {
                                        bail!("{at}: `above` must not be less than `pocket`");
                                    }
                                    pack.savings = Some(super::banking::Savings { pocket, above });
                                }
                                "supplies" => {
                                    let food = f.tiles_in("food", 0, 100)?.unwrap_or(0);
                                    let potions = f.tiles_in("potions", 0, 100)?.unwrap_or(0);
                                    let mana_potions = f.tiles_in("mana_potions", 0, 100)?.unwrap_or(0);
                                    let ammo = f.tiles_in("ammo", 0, 1000)?.unwrap_or(0);
                                    let ammo_least = f.tiles_in("ammo_least", 0, 1000)?.unwrap_or(ammo / 2);
                                    if ammo_least > ammo {
                                        bail!("{at}: `ammo_least` must not be more than `ammo`");
                                    }
                                    let spend = f.number_in("spend", 0.0, 1.0)?.unwrap_or(0.5);
                                    let ammo_price = f.tiles_in("ammo_price", 1, 1000)?.unwrap_or(12);
                                    let ammo_upgrade_level = f.tiles_in("ammo_upgrade_level", 0, 65535)?.unwrap_or(25);
                                    let area_ammo = if f.has("area_ammo") { f.names("area_ammo")? } else { Vec::new() };
                                    let bag = if f.has("bag") { f.names("bag")? } else { Vec::new() };
                                    pack.supplies = Some(Supplies {
                                        food,
                                        potions,
                                        mana_potions,
                                        ammo,
                                        ammo_least,
                                        ammo_price,
                                        ammo_upgrade_level,
                                        area_ammo: area_ammo.into(),
                                        spend,
                                        bag,
                                    });
                                }
                                "loot" => {
                                    let mut take = Vec::new();
                                    if f.has("take") {
                                        for item in f.list("take")? {
                                            let name = item.as_str().map(str::trim).filter(|name| !name.is_empty());
                                            let wrong = || anyhow!("{at}: `take` must be a list of item names");
                                            take.push(name.ok_or_else(wrong)?.to_lowercase());
                                        }
                                    }
                                    let free_ounces = f.tiles_in("free_ounces", 0, u32::MAX / 100)?.unwrap_or(0);
                                    let food = f.tiles_in("food", 0, 100)?.unwrap_or(0);
                                    let worth = f.tiles_in("worth", 1, 1_000_000)?;
                                    let share = f.number_in("sell_share", 0.0, 1.0)?.unwrap_or(0.02);
                                    pack.collect = f
                                        .number_in("effort", 0.0, 1e12)?
                                        .map(|effort| super::collect::Limits { effort, share });
                                    let mut keep = Vec::new();
                                    if f.has("keep") {
                                        for item in f.list("keep")? {
                                            let name = item.as_str().map(str::trim).filter(|name| !name.is_empty());
                                            let wrong = || anyhow!("{at}: `keep` must be a list of item names");
                                            keep.push(name.ok_or_else(wrong)?.to_lowercase());
                                        }
                                    }
                                    pack.loot = Some(Loot { take, free_ounces, food, worth, keep });
                                }
                                "eat" => {
                                    let wrong =
                                        || anyhow!("{at}: needs `every_seconds = [shortest, longest]`, 5 to 3600");
                                    let every = match f.get("every_seconds") {
                                        Some(Value::Array(a)) if a.len() == 2 => (as_number(&a[0]), as_number(&a[1])),
                                        _ => return Err(wrong()),
                                    };
                                    match every {
                                        (Some(min), Some(max)) if min >= 5.0 && max >= min && max <= 3600.0 => {
                                            pack.eat = Some(Eat { every: (min, max) });
                                        }
                                        _ => return Err(wrong()),
                                    }
                                }
                                _ => bail!("{at}: unknown (known: loot, eat, supplies, savings, weapons)"),
                            }
                            f.finish()?;
                        }
                        other => {
                            bail!(
                                "{file}: unknown section `{other}` (goal, plan, need, reflex, pack, home, travel, sleep, relations, talk or reaction)"
                            )
                        }
                    }
                }
            }
        }
        if goals.is_empty() {
            bail!("no goals found: the bots would have nothing to do");
        }
        // Keep both kinds of potion, even where a shop would buy them.
        if let (Some(loot), Some(heal)) = (&mut pack.loot, &reflexes.heal) {
            loot.keep.extend(heal.potions.iter().chain(&heal.mana_potions).map(|p| p.name.clone()));
        }
        if let (Some(loot), Some(strike)) = (&mut pack.loot, &reflexes.strike) {
            loot.keep.extend(strike.runes.iter().map(|r| r.name.clone()));
        }
        goals.sort_by(|a, b| a.name.cmp(&b.name));
        for need in Need::ALL {
            let i = need as usize;
            // A need no goal looks at may go without rates.
            let used = goals.iter().any(|g| {
                g.score.iter().any(|c| c.input == Input::Need(need)) || g.satisfies.iter().any(|(n, _)| *n == need)
            });
            match (rise[i], fall[i]) {
                (Some(r), Some(f)) => (needs.rise_per_minute[i], needs.fall_per_minute[i]) = (r, f),
                _ if used => bail!("the need \"{}\" has no rates: add a [need.{}] section", need.name(), need.name()),
                _ => {}
            }
        }
        reactions.sort_by(|a, b| a.name.cmp(&b.name));
        let hunt_minutes = plans.values().flat_map(|plan| &plan.steps).find_map(|step| match step.action {
            Action::Hunt { min, max } => Some((min + max) / 2.0),
            _ => None,
        });
        let answers = talk.iter().flat_map(|talk| &talk.tongues).flat_map(|tongue| &tongue.answers);
        company.about_bots = answers.flat_map(|answer| answer.decides.clone()).collect();
        let behavior = Behavior {
            mood: mood.flatten(),
            hunts: hunts.unwrap_or_default(),
            watchlist: watchlist.flatten(),
            temperaments,
            goals,
            plans,
            needs,
            reactions,
            reflexes,
            pack,
            outfit,
            home,
            sleep,
            company,
            relations,
            talk,
            courage,
            hunt_memory,
            hunt_minutes,
        };
        behavior.check_references()?;
        Ok(behavior)
    }

    fn check_references(&self) -> Result<()> {
        for goal in &self.goals {
            if !self.plans.contains_key(&goal.plan) {
                bail!("goal \"{}\": there is no plan named \"{}\"", goal.name, goal.plan);
            }
        }
        // A plan may use other plans, but never itself, however indirectly.
        fn visit<'a>(
            plans: &'a BTreeMap<String, PlanDef>,
            name: &'a str,
            path: &mut Vec<&'a str>,
            done: &mut HashSet<&'a str>,
        ) -> Result<()> {
            if path.contains(&name) {
                bail!("plan \"{name}\" ends up using itself ({} > {name})", path.join(" > "));
            }
            if done.contains(name) {
                return Ok(());
            }
            path.push(name);
            for step in &plans[name].steps {
                if let Action::Plan { name: inner } = &step.action {
                    if !plans.contains_key(inner) {
                        bail!("plan \"{name}\": there is no plan named \"{inner}\"");
                    }
                    visit(plans, inner, path, done)?;
                }
            }
            path.pop();
            done.insert(name);
            Ok(())
        }
        let mut done = HashSet::new();
        for name in self.plans.keys() {
            visit(&self.plans, name, &mut Vec::new(), &mut done)?;
        }
        // A plan that uses plans that use plans can grow without anyone noticing.
        fn size(plans: &BTreeMap<String, PlanDef>, name: &str, sizes: &mut BTreeMap<String, usize>) -> usize {
            if let Some(known) = sizes.get(name) {
                return *known;
            }
            let mut total = 1usize;
            for step in &plans[name].steps {
                total = total.saturating_add(match &step.action {
                    Action::Plan { name: inner } => size(plans, inner, sizes),
                    _ => 1,
                });
            }
            sizes.insert(name.to_string(), total);
            total
        }
        let mut sizes = BTreeMap::new();
        for goal in &self.goals {
            let steps = size(&self.plans, &goal.plan, &mut sizes);
            if steps > MAX_PLAN_STEPS {
                bail!("goal \"{}\": its plan unfolds to {steps} steps; the limit is {MAX_PLAN_STEPS}", goal.name);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
[need.restless]
rise_per_minute = 0.5
fall_per_minute = 2

[goal.wander]
plan = "stroll"
min_seconds = 10
score = [{ input = "need.restless" }, { input = "personality.lazy", curve = "inverse", floor = 0.3 }]

[plan.stroll]
steps = [{ walk_to = "random_spot", radius = 4 }, { plan = "pause" }, { say = ["hi", "hello"], chance = 0.2, cooldown = 60 }]

[plan.pause]
kind = "one_of"
steps = [{ wait = [1, 3] }, { turn = "random" }, { turn = "north" }, { wait = 2 }]
"#;

    fn load(text: &str) -> Result<Behavior> {
        let rules = crate::profile::rules();
        Behavior::from_sources(&[("test.toml".to_string(), text.to_string())], &["com".to_string()], rules)
    }

    fn error(text: &str) -> String {
        format!("{:#}", load(text).unwrap_err())
    }

    #[test]
    fn a_home_is_a_town_and_its_surroundings() {
        assert_eq!(load(GOOD).unwrap().home, None);
        let home = load(&format!("{GOOD}\n[home.town]\nname = \"Thais\"")).unwrap().home.unwrap();
        assert_eq!(
            (home.towns, home.reach, home.hunt_floors, home.hunt_reach),
            (vec!["Thais".to_string()], 150, 0, 120)
        );
        let home = load(&format!("{GOOD}\n[home.cities]\nnames = [\"Thais\", \"Carlin\"]")).unwrap().home.unwrap();
        assert_eq!(home.towns, ["Thais", "Carlin"]);
        assert!(load(&format!("{GOOD}\n[home.cities]\nnames = []")).is_err());
        assert!(error("[home.town]\nreach = 100").contains("needs `name`"));
        assert!(load("[home.village]\nname = \"Thais\"").is_err());
    }

    #[test]
    fn the_weapon_list_for_beginners_is_read_even_on_a_server_without_an_island() {
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        assert_eq!(behavior.pack.weapons["none"], ["sabre", "short sword", "axe", "rapier", "hand axe", "dagger"]);
        assert!(load(&format!("{GOOD}\n[pack.weapons]\nunknown = [\"sword\"]")).is_err());
    }

    #[test]
    fn a_crowd_is_a_count_of_monsters_beside_the_bot() {
        let with = |n: &str| format!("{GOOD}\n[reflex.strike]\nkeep_mana = 0.5\nrunes = []\ncrowd = {n}");
        assert_eq!(load(&with("4")).unwrap().reflexes.strike.unwrap().crowd, 4);
        for n in ["2", "3.5", "9"] {
            assert!(load(&with(n)).is_err());
        }
    }

    #[test]
    fn loot_food_is_a_count_of_pieces() {
        let with = |value: &str| format!("{GOOD}\n[pack.loot]\nfood = {value}");
        assert_eq!(load(&with("12")).unwrap().pack.loot.unwrap().food, 12);
        assert!(load(&with("true")).is_err());
    }

    #[test]
    fn room_for_loot_is_in_whole_ounces() {
        let with = |value: &str| format!("{GOOD}\n[pack.loot]\nfree_ounces = {value}");
        assert_eq!(load(&with("17")).unwrap().pack.loot.unwrap().free_ounces, 17);
        assert!(load(&with("-1")).is_err());
        assert!(load(&with("0.5")).is_err());
    }

    #[test]
    fn courage_rises_from_the_timid_to_the_brave() {
        assert_eq!(load(GOOD).unwrap().courage, None);
        let with = |line: &str| format!("{GOOD}\n[hunt.courage]\n{line}");
        let courage = load(&with("timid = 0.7\nusual = 1\nbrave = 1.3")).unwrap().courage.unwrap();
        assert_eq!((courage.timid, courage.usual, courage.brave), (0.7, 1.0, 1.3));
        assert_eq!(courage.crazy, None);
        let some = "timid = 0.7\nusual = 1\nbrave = 1.3\ncrazy = 2";
        let crazy =
            load(&with(&format!("{some}\ncrazy_from = 0.9\ncrazy_chance = 0.1"))).unwrap().courage.unwrap().crazy;
        assert_eq!(crazy.map(|c| (c.from, c.chance, c.dares)), Some((0.9, 0.1, 2.0)));
        assert!(error(&with(some)).contains("needs `crazy_from`"));
        assert!(error(&with("timid = 0.7\nusual = 1")).contains("needs `brave`"));
        assert!(error(&with("timid = 1.2\nusual = 1\nbrave = 1.3")).contains("the timid dare no more"));
    }

    #[test]
    fn the_usual_hunt_lasts_halfway_between_the_two_limits() {
        let data = format!("{GOOD}\n[plan.out]\nsteps = [{{ hunt = [2, 8] }}]");
        assert_eq!(load(&data).unwrap().hunt_minutes, Some(5.0));
    }

    #[test]
    fn boredom_can_never_rule_a_hunt_out() {
        let memory = "[hunt.memory]\nafter_death = 4\nafter_flight = 2\nmin_minutes = 5\nlatest = 0.25\nweight = 0.12";
        let with = |line: &str| format!("{GOOD}\n{memory}\n{line}");
        let def = load(&with("recent_hunts = 3\nboredom = 0.4")).unwrap().hunt_memory.unwrap();
        assert_eq!((def.recent_hunts, def.boredom), (3, 0.4));
        assert!(error(&with("recent_hunts = 0")).contains("recent_hunts"));
        assert!(error(&with("boredom = 1")).contains("boredom"));
    }

    #[test]
    fn numbers_that_would_quietly_mean_something_else_are_refused() {
        let with = |extra: &str| format!("{GOOD}\n{extra}");
        let reaction =
            |fields: &str| with(&format!("[reaction.greet]\non = \"player_near\"\nsay = [\"hi\"]\n{fields}\n"));
        assert!(load(&reaction("within = 3")).is_ok());
        assert!(error(&reaction("within = 2.5")).contains("whole number"));
        assert!(error(&reaction("delay = [100, 100]")).contains("at most 30"));
        let greeted = with("[reaction.back]\non = \"greeted\"\nsay = [\"hi\"]\nwords = [\"hi\", \"!\"]\n");
        assert!(error(&greeted).contains("no letters"));
        let errands = with("[need.errands]\nrise_per_minute = 1\nfall_per_minute = 1\n");
        assert!(error(&errands).contains("only rises"), "{}", error(&errands));
        let street = |distance: &str| {
            let plan = format!("[plan.far]\nsteps = [{{ walk_to = \"street\", distance = {distance} }}]\n");
            with(&format!("[goal.far]\nplan = \"far\"\nscore = [{{ input = \"always\" }}]\n{plan}"))
        };
        assert!(load(&street("[2, 9]")).is_ok(), "{}", error(&street("[2, 9]")));
        assert!(error(&street("[1.9, 9]")).contains("whole tiles"));
    }

    #[test]
    fn reads_goals_plans_and_needs() {
        let b = load(GOOD).unwrap();
        assert_eq!(b.goals.len(), 1);
        let goal = &b.goals[0];
        assert_eq!((goal.name.as_str(), goal.band, goal.weight, goal.min_seconds), ("wander", Band::Casual, 1.0, 10.0));
        assert_eq!(
            goal.score[1],
            Consideration { name: "personality.lazy".into(), input: Input::Lazy, curve: Curve::Inverse, floor: 0.3 }
        );
        assert_eq!(
            b.plans["stroll"].steps[0].action,
            Action::WalkTo { place: Place::RandomSpot { radius: 4 }, near: 0 }
        );
        assert_eq!(b.plans["stroll"].steps[2].chance, Some(0.2));
        assert_eq!(b.plans["pause"].kind, PlanKind::OneOf);
        assert_eq!(b.plans["pause"].steps[3].action, Action::Wait { min: 2.0, max: 2.0 });
        assert_eq!(b.needs.fall_per_minute, [2.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn the_switch_for_real_players_is_set_in_one_place_only() {
        let off = ("a.toml".to_string(), "[players.attacks]\non_real_players = \"off\"\n".to_string());
        let on = ("b.toml".to_string(), "[players.attacks]\non_real_players = \"full\"\n".to_string());
        let error = Behavior::from_sources(&[off.clone(), on], &[], crate::profile::rules()).unwrap_err().to_string();
        assert!(error.contains("already set"), "{error}");
        let typo = ("a.toml".to_string(), "[players.attacks]\non_real_player = \"full\"\n".to_string());
        let error = Behavior::from_sources(&[typo], &[], crate::profile::rules()).unwrap_err().to_string();
        assert!(error.contains("on_real_players"), "a misspelt switch is not a switch left off: {error}");
        let kinds = "[temperament.thief]\nchance = 0.1\nsteals = true\n[temperament.kind]\nchance = 0.9\nhelps = 0.5\n";
        let behavior = Behavior::from_sources(
            &[off, ("c.toml".to_string(), format!("{GOOD}{kinds}"))],
            &[],
            crate::profile::rules(),
        )
        .unwrap();
        assert_eq!(behavior.temperaments.real_players, RealPlayers::Off);
        let names: Vec<_> = behavior.temperaments.kinds.iter().map(|k| (k.name.as_str(), k.steals, k.helps)).collect();
        assert_eq!(names, [("kind", false, 0.5), ("thief", true, 0.0)]);
    }

    #[test]
    fn the_mood_is_optional_and_checked_even_when_off() {
        let read = |s: &str| load(&format!("{GOOD}[players.mood]\n{s}"));
        assert_eq!(load(GOOD).unwrap(), read("on = false\nnow = 'Wisp'").unwrap());
        let defaults = MoodDef { players: false, days: 7, hours: (1.0, 2.0), now: String::new() };
        assert_eq!(read("on = true").unwrap().mood, Some(defaults));
        assert!(read("on = true\nplayers = true").unwrap().mood.unwrap().players);
        for bad in
            ["players = 1", "days = 0", "days = 1.5", "hours = [2, 1]", "hours = [0, 2]", "now = 1", "typo = true"]
        {
            assert!(read(&format!("on = false\n{bad}")).is_err());
        }
    }

    #[test]
    fn the_watchlist_is_optional_and_bounded_even_when_off() {
        let table = "[players.watchlist]\non = true\nmost = 20\n";
        assert_eq!(load(GOOD).unwrap().watchlist, None);
        assert_eq!(load(&format!("{GOOD}{table}")).unwrap().watchlist, Some(20));
        for bad in ["0", "-1", "21", "1.5", "true", "\"5\""] {
            assert!(load(&format!("{GOOD}[players.watchlist]\non = false\nmost = {bad}")).is_err());
        }
        for bad in ["on = 1\nmost = 5", "on = true", "most = 2", "on = false\nmost = 2\ntypo = 1"] {
            assert!(load(&format!("{GOOD}[players.watchlist]\n{bad}")).is_err());
        }
        let sources = [("a".into(), format!("{GOOD}{table}")), ("b".into(), table.into())];
        assert!(Behavior::from_sources(&sources, &[], crate::profile::rules()).is_err());
    }

    #[test]
    fn hunts_need_one_complete_table_with_chances_and_distances_that_make_sense() {
        let hunts = r#"
[players.hunts]
skulls = true
red = { stranger = 0.6, rival = 0.75, enemy = 0.9 }
far_from_safety = 15
weakest = 0.5
"#;
        let settings = format!("{GOOD}{hunts}");
        let expected = Hunts { skulls: true, ..Hunts::default() };
        assert_eq!(load(&settings).unwrap().hunts, expected);
        assert!(!expected.grudges);
        assert_eq!(expected.tracks, 0.0);
        assert_eq!(load(&format!("{settings}tracks = 0.7")).unwrap().hunts.tracks, 0.7);
        let old = settings.replace("skulls = true", "skulls = false\ngrudges = true");
        let parsed = load(&format!("{old}unmarked = {{ rival = 0.1, enemy = 0.3 }}")).unwrap().hunts;
        assert!(parsed.grudges && !parsed.skulls);
        assert_eq!(parsed.unmarked, SkullWeights { stranger: 0.0, rival: 0.1, enemy: 0.3 });
        for bad in [
            "grudges = 1",
            "tracks = nan",
            "tracks = 1.01",
            "tracks = -0.01",
            "unmarked = { rival = 1 }",
            "unmarked = { rival = 1, enemy = nan }",
            "unmarked = { rival = 1, enemy = 1, stranger = 1 }",
        ] {
            assert!(load(&format!("{settings}{bad}")).is_err());
        }
        let white = "white = { stranger = 0.05, rival = 0.25, enemy = 0.5 }";
        assert_eq!(
            load(&format!("{settings}{white}")).unwrap().hunts.white,
            SkullWeights { stranger: 0.05, rival: 0.25, enemy: 0.5 }
        );
        for bad in ["nan", "-0.1", "1.1", "0.5, friend = 1"] {
            assert!(load(&format!("{settings}{}", white.replace("0.25", bad))).is_err());
        }
        assert!(load(&format!("{settings}{}", white.replace(", enemy = 0.5", ""))).is_err());
        let solo = load(&format!("{settings}joins = 0\njoins_from = 1")).unwrap();
        assert_eq!(solo.hunts, Hunts { joins: 0.0, joins_from: 1.0, ..expected });
        for bad in ["joins = -1", "joins = 1.1", "joins_from = 0", "joins_from = 1.1"] {
            assert!(load(&format!("{settings}{bad}")).is_err());
        }
        let custom = load(&format!("{settings}peace_days = 2\npeace_minutes = 15")).unwrap();
        assert_eq!(custom.hunts, Hunts { peace_days: 2, peace_minutes: 15, ..expected });
        for bad in ["peace_days = 0", "peace_days = 1.5", "peace_minutes = -1", "peace_minutes = 4321"] {
            assert!(load(&format!("{settings}{bad}")).is_err());
        }
        for (from, to) in [
            ("skulls = true", "skulls = 1"),
            ("skulls = true", "skulls = true\nwhite = true"),
            ("skulls = true", "skulls = true\nnever = []"),
            ("0.6", "nan"),
            ("0.75", "-0.1"),
            ("0.9", "1.1"),
            ("enemy = 0.9", "enemy = 0.9, friend = 0.1"),
            ("enemy = 0.9", "other = 0.9"),
            ("15", "0"),
            ("15", "1.5"),
            ("weakest = 0.5", "weakest = 0"),
            ("weakest = 0.5", "weakest = 1.1"),
            ("weakest = 0.5", ""),
        ] {
            assert!(load(&settings.replace(from, to)).is_err(), "{from} became {to}");
        }
        let files = [("a.toml".into(), settings), ("b.toml".into(), hunts.into())];
        assert!(Behavior::from_sources(&files, &[], crate::profile::rules()).is_err());
    }

    #[test]
    fn mistakes_are_reported_with_their_place() {
        let cases = [
            (GOOD.replace("min_seconds", "min_secnds"), "goal \"wander\": unknown key `min_secnds`"),
            (GOOD.replace("need.restless\" }", "need.hungry\" }"), "score 1: unknown input \"need.hungry\""),
            (GOOD.replace("\"inverse\"", "\"upside_down\""), "unknown curve"),
            (GOOD.replace("plan = \"stroll\"", "plan = \"march\""), "there is no plan named \"march\""),
            (GOOD.replace("{ plan = \"pause\" }", "{ plan = \"stroll\" }"), "ends up using itself"),
            (GOOD.replace("\"hello\"]", "\"welcome\"]"), "contains \"com\", which the server's chat filter blocks"),
            (GOOD.replace("{ wait = 2 }", "{ wait = 2, turn = \"north\" }"), "step 4: a step does exactly one of"),
            (GOOD.replace("{ wait = 2 }", "{ dance = 2 }"), "a step does exactly one of"),
            (GOOD.replace("chance = 0.2", "chance = 2"), "`chance` must be between 0 and 1"),
            (GOOD.replace("[need.restless]", "[need.sleepy]"), "unknown need"),
            (GOOD.replace("rise_per_minute = 0.5", ""), "needs `rise_per_minute`"),
            (GOOD.replace("\"north\"", "\"northeast\""), "`turn` is north, east, south, west or random"),
            (GOOD.replace("[goal.wander]", "[gaol.wander]"), "unknown section `gaol`"),
            ("[need.restless]\nrise_per_minute = 1\nfall_per_minute = 1\n".to_string(), "no goals found"),
            ("[goal.x".to_string(), "test.toml:"),
            (format!("{GOOD}\n[need.restless]\nrise_per_minute = 1\nfall_per_minute = 1\n"), "test.toml:"),
            (
                (0..12).fold(GOOD.replace("plan = \"stroll\"", "plan = \"p0\""), |text, i| {
                    let next = if i == 11 { "pause".to_string() } else { format!("p{}", i + 1) };
                    format!("{text}\n[plan.p{i}]\nsteps = [{{ plan = \"{next}\" }}, {{ plan = \"{next}\" }}]\n")
                }),
                "the limit is 500",
            ),
        ];
        for (text, expected) in cases {
            let message = error(&text);
            assert!(message.contains(expected), "expected \"{expected}\" in \"{message}\"");
        }
    }
}
