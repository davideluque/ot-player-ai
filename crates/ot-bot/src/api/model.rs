//! What the API knows, put together from what the bots tell it. It lives in the
//! API's own thread; no bot ever waits for it or looks at it.
//!
//! Several bots may see the same creature. One of them is its witness: only
//! what the witness says about it counts, so every step is told once, and two
//! bots that saw a thing a moment apart do not make it jump back and forth. A
//! bot is always the witness of itself.

use super::view::{Bot, Happening, Seen, Step, WorldView};
use ot_game::Position;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// So many events are kept for whoever opens the page later.
pub const EVENTS_KEPT: usize = 1000;

/// What the bots tell the API.
#[derive(Clone, Debug)]
pub enum Note {
    World(Box<WorldView>),
    /// How this bot is now, whole.
    Bot(Box<Bot>),
    /// Creatures a bot sees for the first time or that changed, and the ids of
    /// those it no longer sees. `whole`: these are all it sees, forget the rest.
    Sees {
        bot: String,
        whole: bool,
        changed: Vec<Seen>,
        gone: Vec<u32>,
    },
    Step {
        bot: String,
        step: Step,
    },
    Happened {
        bot: String,
        at: u64,
        what: Happening,
    },
}

/// One message of the live stream.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub event: &'static str,
    /// Only what happened has a number: a reader can ask for what came after it.
    pub id: Option<u64>,
    pub data: String,
}

#[derive(Clone, Debug)]
pub struct Told {
    pub id: u64,
    pub line: Value,
}

#[derive(Default)]
struct Creature {
    /// Whose word counts.
    witness: String,
    seen: Option<Seen>,
}

#[derive(Default)]
pub struct Model {
    pub world: WorldView,
    bots: BTreeMap<String, Value>,
    ids: HashMap<String, u32>,
    /// What each bot sees, as it last said.
    views: BTreeMap<String, HashMap<u32, Seen>>,
    creatures: BTreeMap<u32, Creature>,
    events: VecDeque<Told>,
    last_event: u64,
    // Gathered since the last time the stream was fed.
    steps: Vec<Step>,
    changed: BTreeMap<u32, Map<String, Value>>,
    gone: Vec<u32>,
    more: BTreeMap<String, (Vec<u32>, Vec<u32>)>,
}

/// What of `new` is not in `old`: the fields that changed. A field that is no
/// longer there is told as null.
fn changes(old: &Value, new: &Value) -> Map<String, Value> {
    let empty = Map::new();
    let (old, new) = (old.as_object().unwrap_or(&empty), new.as_object().unwrap_or(&empty));
    let mut changed: Map<String, Value> =
        new.iter().filter(|(key, value)| old.get(*key) != Some(value)).map(|(k, v)| (k.clone(), v.clone())).collect();
    changed.extend(old.keys().filter(|key| !new.contains_key(*key)).map(|key| (key.clone(), Value::Null)));
    changed
}

/// What the stream tells by its steps and creatures, and not once more with the bot.
const TOLD_BY_STEPS: [&str; 2] = ["place", "direction"];

impl Model {
    /// Goes on from the events of an earlier run.
    pub fn remember(&mut self, events: Vec<Told>) {
        self.last_event = events.last().map_or(0, |told| told.id);
        self.events = events.into();
        self.trim();
    }

    fn trim(&mut self) {
        while self.events.len() > EVENTS_KEPT {
            self.events.pop_front();
        }
    }

    /// Takes a note in. Returns what the stream has to say at once; steps and
    /// creatures are gathered for [`Model::gathered`].
    pub fn take(&mut self, note: Note) -> Option<Message> {
        match note {
            Note::World(world) => {
                self.world = *world;
                None
            }
            Note::Bot(bot) => self.bot(&bot),
            Note::Sees { bot, whole, changed, gone } => {
                self.sees(&bot, whole, changed, gone);
                None
            }
            Note::Step { bot, step } => {
                self.step(&bot, step);
                None
            }
            Note::Happened { bot, at, what } => {
                self.last_event += 1;
                let mut line = json!({ "id": self.last_event, "at": at, "bot": bot });
                if let (Some(line), Ok(Value::Object(what))) = (line.as_object_mut(), serde_json::to_value(&what)) {
                    line.extend(what);
                }
                let told = Told { id: self.last_event, line };
                let message = Message { event: "event", id: Some(told.id), data: told.line.to_string() };
                self.events.push_back(told);
                self.trim();
                Some(message)
            }
        }
    }

    fn bot(&mut self, bot: &Bot) -> Option<Message> {
        let new = serde_json::to_value(bot).ok()?;
        if let Some(id) = bot.id {
            self.ids.insert(bot.name.clone(), id);
        }
        // Whoever is out of the game sees nothing.
        if !matches!(bot.state.as_str(), "online" | "leaving") {
            self.sees(&bot.name, true, Vec::new(), Vec::new());
        }
        let old = self.bots.insert(bot.name.clone(), new.clone()).unwrap_or(Value::Null);
        let known = old.is_object();
        let mut changed = changes(&old, &new);
        if known {
            changed.retain(|key, _| !TOLD_BY_STEPS.contains(&key.as_str()));
        }
        if changed.is_empty() {
            return None;
        }
        changed.insert("name".into(), json!(bot.name));
        Some(Message { event: "bot", id: None, data: Value::Object(changed).to_string() })
    }

    fn is_itself(&self, bot: &str, id: u32) -> bool {
        self.ids.get(bot) == Some(&id)
    }

    fn sees(&mut self, bot: &str, whole: bool, changed: Vec<Seen>, mut gone: Vec<u32>) {
        let view = self.views.entry(bot.to_string()).or_default();
        if whole {
            let now: HashSet<u32> = changed.iter().map(|c| c.id).collect();
            gone = view.keys().copied().filter(|id| !now.contains(id)).collect();
        }
        let gone: Vec<u32> = gone.into_iter().filter(|id| view.remove(id).is_some()).collect();
        let itself = self.ids.get(bot).copied();
        let fresh: Vec<u32> =
            changed.iter().map(|c| c.id).filter(|id| !view.contains_key(id) && Some(*id) != itself).collect();
        view.extend(changed.iter().map(|c| (c.id, c.clone())));
        if !fresh.is_empty() || !gone.is_empty() {
            let (more, less) = self.more.entry(bot.to_string()).or_default();
            // Gone and back, or come and gone, between two messages.
            for id in fresh {
                match less.iter().position(|other| *other == id) {
                    Some(i) => drop(less.remove(i)),
                    None => more.push(id),
                }
            }
            for id in gone.iter().filter(|id| Some(**id) != itself) {
                match more.iter().position(|other| other == id) {
                    Some(i) => drop(more.remove(i)),
                    None => less.push(*id),
                }
            }
        }
        for seen in changed {
            let itself = self.is_itself(bot, seen.id);
            let creature = self.creatures.entry(seen.id).or_default();
            if creature.seen.is_none() || itself {
                creature.witness = bot.to_string();
            }
            if creature.witness == bot {
                self.now(seen);
            }
        }
        for id in gone {
            if self.creatures.get(&id).is_none_or(|c| c.witness != bot) {
                continue;
            }
            // Somebody else may still see it, and speaks for it from now on.
            let next = self.views.iter().find_map(|(other, view)| Some((other.clone(), view.get(&id)?.clone())));
            match next {
                Some((witness, seen)) => {
                    self.creatures.entry(id).or_default().witness = witness;
                    self.now(seen);
                }
                None => {
                    self.creatures.remove(&id);
                    self.changed.remove(&id);
                    // Nobody can draw the last step of somebody who is not there.
                    self.steps.retain(|step| step.id != id);
                    self.gone.push(id);
                }
            }
        }
    }

    /// The creature is like this now: what changed is gathered for the stream.
    fn now(&mut self, seen: Seen) {
        let id = seen.id;
        let creature = self.creatures.entry(id).or_default();
        let old = creature.seen.replace(seen);
        let (Some(new), old) = (creature.seen.as_ref(), old) else { return };
        let new = serde_json::to_value(new).unwrap_or_default();
        let old = old.and_then(|old| serde_json::to_value(old).ok()).unwrap_or(Value::Null);
        let changed = changes(&old, &new);
        if !changed.is_empty() {
            self.gone.retain(|other| *other != id);
            self.changed.entry(id).or_default().extend(changed);
        }
    }

    fn step(&mut self, bot: &str, step: Step) {
        let place = |seen: &mut Seen, to: Position| seen.place = to;
        if let Some(seen) = self.views.get_mut(bot).and_then(|view| view.get_mut(&step.id)) {
            place(seen, step.to);
        }
        let Some(creature) = self.creatures.get_mut(&step.id).filter(|c| c.witness == bot) else { return };
        if let Some(seen) = creature.seen.as_mut() {
            place(seen, step.to);
        }
        // One that is new in the same breath is told where it is now.
        if let Some(told) = self.changed.get_mut(&step.id).filter(|told| told.contains_key("place")) {
            told.insert("place".into(), serde_json::to_value(step.to).unwrap_or_default());
        }
        self.steps.push(step);
    }

    /// The steps and creatures since the last time, for the stream.
    pub fn gathered(&mut self, at: u64) -> Vec<Message> {
        let mut messages = Vec::new();
        if !self.changed.is_empty() || !self.gone.is_empty() || !self.more.is_empty() {
            let changed: Vec<Value> = std::mem::take(&mut self.changed)
                .into_iter()
                .map(|(id, mut fields)| {
                    fields.insert("id".into(), json!(id));
                    Value::Object(fields)
                })
                .collect();
            let sees: Vec<Value> = std::mem::take(&mut self.more)
                .into_iter()
                .filter(|(_, (more, less))| !more.is_empty() || !less.is_empty())
                .map(|(bot, (more, less))| json!({ "bot": bot, "more": more, "less": less }))
                .collect();
            let gone = std::mem::take(&mut self.gone);
            if !changed.is_empty() || !gone.is_empty() || !sees.is_empty() {
                let data = json!({ "at": at, "changed": changed, "gone": gone, "sees": sees });
                messages.push(Message { event: "creatures", id: None, data: data.to_string() });
            }
        }
        if !self.steps.is_empty() {
            let steps = std::mem::take(&mut self.steps);
            messages.push(Message { event: "steps", id: None, data: json!({ "steps": steps }).to_string() });
        }
        messages
    }

    /// A bot as the API shows it, with the ids of what it sees and its place of this moment.
    fn shown(&self, name: &str) -> Option<Value> {
        let mut bot = self.bots.get(name)?.clone();
        let fields = bot.as_object_mut()?;
        let view = self.views.get(name);
        let itself = self.ids.get(name).copied();
        let mut sees: Vec<u32> =
            view.map(|view| view.keys().copied().filter(|id| Some(*id) != itself).collect()).unwrap_or_default();
        sees.sort_unstable();
        fields.insert("sees".into(), json!(sees));
        if let Some(itself) = self.ids.get(name).and_then(|id| view?.get(id)) {
            fields.insert("place".into(), json!(itself.place));
            if let Some(direction) = itself.direction {
                fields.insert("direction".into(), json!(direction));
            }
        }
        Some(bot)
    }

    pub fn bots(&self) -> Vec<Value> {
        self.bots.keys().filter_map(|name| self.shown(name)).collect()
    }

    /// By name, however it is written, or by id.
    pub fn one_bot(&self, wanted: &str) -> Option<Value> {
        let id: Option<u32> = wanted.parse().ok();
        let is =
            |name: &&String| name.eq_ignore_ascii_case(wanted) || (id.is_some() && self.ids.get(*name).copied() == id);
        self.shown(self.bots.keys().find(is)?)
    }

    pub fn creatures(&self) -> Vec<&Seen> {
        self.creatures.values().filter_map(|c| c.seen.as_ref()).collect()
    }

    pub fn last_event(&self) -> u64 {
        self.last_event
    }

    /// The events after this one, or the latest, oldest first.
    pub fn events(&self, after: Option<u64>, limit: usize) -> Vec<&Value> {
        match after {
            Some(after) => self.events.iter().filter(|e| e.id > after).take(limit).map(|e| &e.line).collect(),
            None => self.events.iter().skip(self.events.len().saturating_sub(limit)).map(|e| &e.line).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::view::Look;
    use ot_game::Direction;

    fn at(x: u16) -> Position {
        Position::new(x, 50, 7)
    }

    fn seen(id: u32, x: u16) -> Seen {
        let direction = Some(Direction::South);
        Seen {
            id,
            name: format!("n{id}"),
            kind: "monster",
            place: at(x),
            direction,
            health: 1.0,
            outfit: Look::default(),
        }
    }

    fn bot(name: &str, id: u32) -> Note {
        Note::Bot(Box::new(Bot { name: name.into(), id: Some(id), state: "online".into(), ..Bot::default() }))
    }

    fn sees(bot: &str, changed: Vec<Seen>, gone: Vec<u32>) -> Note {
        Note::Sees { bot: bot.into(), whole: false, changed, gone }
    }

    fn step(bot: &str, id: u32, from: u16, to: u16) -> Note {
        Note::Step { bot: bot.into(), step: Step { id, at: 1, ms: 400, from: at(from), to: at(to) } }
    }

    fn told(model: &mut Model, event: &str) -> Value {
        let messages = model.gathered(5);
        messages.iter().find(|m| m.event == event).map_or(Value::Null, |m| serde_json::from_str(&m.data).unwrap())
    }

    /// Two bots, 1 and 2, that see each other and the monster 9.
    fn two() -> Model {
        let mut model = Model::default();
        model.take(bot("Ana", 1));
        model.take(bot("Bruno", 2));
        model.take(sees("Ana", vec![seen(1, 10), seen(2, 12), seen(9, 14)], vec![]));
        model.take(sees("Bruno", vec![seen(1, 10), seen(2, 12), seen(9, 14)], vec![]));
        model
    }

    #[test]
    fn a_creature_two_bots_see_is_there_once_and_its_step_is_told_once() {
        let mut model = two();
        assert_eq!(model.creatures().len(), 3);
        let first = told(&mut model, "creatures");
        assert_eq!(first["changed"].as_array().unwrap().len(), 3);
        assert_eq!(
            first["sees"],
            json!([
                { "bot": "Ana", "more": [2, 9], "less": [] },
                { "bot": "Bruno", "more": [1, 9], "less": [] },
            ])
        );
        model.take(step("Ana", 9, 14, 15));
        model.take(step("Bruno", 9, 14, 15));
        let messages = model.gathered(6);
        assert_eq!(messages.len(), 1, "a step is no change of the creature besides: {messages:?}");
        let steps: Value = serde_json::from_str(&messages[0].data).unwrap();
        assert_eq!(steps["steps"].as_array().unwrap().len(), 1);
        assert_eq!(model.creatures()[2].place, at(15));
        assert!(model.gathered(7).is_empty(), "nothing is told twice");
    }

    #[test]
    fn a_bot_is_the_witness_of_itself() {
        let mut model = two();
        model.gathered(5);
        // What Ana says of Bruno does not count, now that Bruno has spoken.
        model.take(step("Ana", 2, 12, 13));
        assert!(model.gathered(6).is_empty());
        model.take(step("Bruno", 2, 12, 13));
        assert_eq!(told(&mut model, "steps")["steps"][0]["id"], 2);
        assert_eq!(model.one_bot("bruno").unwrap()["place"], json!(at(13)));
    }

    #[test]
    fn when_the_witness_looks_away_another_one_speaks_and_it_goes_with_the_last() {
        let mut model = two();
        model.gathered(5);
        model.take(sees("Ana", vec![], vec![9]));
        assert_eq!(told(&mut model, "creatures")["gone"], json!([]));
        model.take(step("Bruno", 9, 14, 13));
        assert_eq!(told(&mut model, "steps")["steps"][0]["to"], json!(at(13)));
        model.take(sees("Bruno", vec![], vec![9]));
        assert_eq!(told(&mut model, "creatures")["gone"], json!([9]));
        assert_eq!(model.one_bot("2").unwrap()["sees"], json!([1]));
    }

    #[test]
    fn a_bot_that_leaves_the_game_sees_nothing_and_only_what_changed_is_told() {
        let mut model = two();
        assert!(model.take(bot("Ana", 1)).is_none(), "nothing new, nothing said");
        let away = Bot { name: "Ana".into(), id: Some(1), state: "offline".into(), ..Bot::default() };
        let message = model.take(Note::Bot(Box::new(away))).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&message.data).unwrap(), json!({ "name": "Ana", "state": "offline" }));
        assert_eq!(model.one_bot("Ana").unwrap()["sees"], json!([]));
    }

    #[test]
    fn events_are_numbered_kept_and_given_out_from_where_the_reader_was() {
        let mut model = Model::default();
        model.remember(vec![Told { id: 41, line: json!({ "id": 41, "text": "earlier" }) }]);
        for i in 0..EVENTS_KEPT + 5 {
            let what = Happening::new("meal", format!("meal {i}"), None);
            assert_eq!(model.take(Note::Happened { bot: "Ana".into(), at: 1, what }).unwrap().id, Some(42 + i as u64));
        }
        assert_eq!(model.events(Some(0), usize::MAX).len(), EVENTS_KEPT);
        let last = model.last_event();
        let after: Vec<u64> = model.events(Some(last - 2), 10).iter().map(|e| e["id"].as_u64().unwrap()).collect();
        assert_eq!(after, [last - 1, last]);
        assert_eq!(model.events(None, 1)[0]["id"], last);
    }
}
