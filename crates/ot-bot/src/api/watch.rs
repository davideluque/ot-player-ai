//! The bots' side of the API: notices what is new about a bot and what it sees,
//! and drops a note about it. It runs with the bot, so it only compares and
//! hands over; it never waits.

use super::view::{Acquaintance, Bot, Counts, Day, Doing, Floor, Happening, Look, Named, Need, PlaceView, Score};
use super::view::{Recollection, Seen, SkillView, Step, Thing, WorldView};
use super::{model::Note, now_ms, Feed};
use crate::brain::Brain;
use crate::knowledge::Knowledge;
use crate::status::BotStatus;
use crate::world::{Creature, Event, World};
use ot_data::Sex;
use ot_game::{CreatureKind, Position};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How the bot itself is doing is looked at this often; what it sees, always.
const BOT_EVERY: Duration = Duration::from_millis(500);
/// A creature faster than this is not to be believed; a step takes at least so long.
const SHORTEST_STEP_MS: u32 = 50;
/// So many of the things there were with somebody are told.
const MEMORIES: usize = 5;

/// One [`Watch`] for each bot, for as long as the program runs.
#[derive(Default)]
pub struct Watches {
    feed: Feed,
    watches: RefCell<HashMap<String, Watch>>,
}

impl Watches {
    pub fn new(feed: Feed) -> Self {
        Self { feed, watches: RefCell::default() }
    }

    /// Does nothing when the API is switched off.
    pub fn of(&self, name: &str, tell: impl FnOnce(&mut Watch)) {
        if self.feed.is_on() {
            let mut watches = self.watches.borrow_mut();
            tell(watches.entry(name.to_string()).or_insert_with(|| Watch::new(name, self.feed.clone())));
        }
    }

    pub fn world(&self, knowledge: &Knowledge, map_file: &str) {
        if self.feed.is_on() {
            self.feed.send(Note::World(Box::new(world_view(knowledge, map_file))));
        }
    }
}

pub struct Watch {
    feed: Feed,
    bot: Bot,
    seen: HashMap<u32, Seen>,
    /// A note was lost, or none was sent yet: everything has to be told.
    afresh: bool,
    looked: Option<Instant>,
}

impl Watch {
    fn new(name: &str, feed: Feed) -> Self {
        let bot = Bot { name: name.to_string(), ..Bot::default() };
        Self { feed, bot, seen: HashMap::new(), afresh: true, looked: None }
    }

    fn send(&mut self, note: Note) {
        if !self.feed.send(note) {
            self.afresh = true;
        }
    }

    /// Who the bot is, from the bots file.
    pub fn is(&mut self, sex: Sex, vocation: &str) {
        self.bot.sex = Some(sex.name());
        self.bot.vocation = vocation.to_string();
    }

    pub fn happened(&mut self, what: Happening) {
        let note = Note::Happened { bot: self.bot.name.clone(), at: now_ms(), what };
        self.send(note);
    }

    /// What the last packets showed: steps first, then whatever else changed.
    pub fn saw(&mut self, world: &World, events: &[Event]) {
        if self.afresh {
            // The next look at the bot tells all of it.
            return;
        }
        let at = now_ms();
        for event in events {
            let (id, from, to) = match *event {
                Event::SelfMoved { from, to } => (world.player_id, from, to),
                Event::CreatureMoved { id, from, to } => (id, from, to),
                _ => continue,
            };
            // One seen for the first time is told whole, with the place it is at.
            let Some(seen) = self.seen.get_mut(&id) else { continue };
            seen.place = to;
            let step = Step { id, at, ms: step_ms(world, id, from, to), from, to };
            self.send(Note::Step { bot: self.bot.name.clone(), step });
        }
        let mut changed = Vec::new();
        for creature in world.visible_creatures() {
            if !self.seen.get(&creature.id).is_some_and(|seen| same(seen, creature)) {
                let seen = seen(creature);
                self.seen.insert(creature.id, seen.clone());
                changed.push(seen);
            }
        }
        let still: HashSet<u32> = world.visible_creatures().map(|c| c.id).collect();
        let gone: Vec<u32> = self.seen.keys().copied().filter(|id| !still.contains(id)).collect();
        for id in &gone {
            self.seen.remove(id);
        }
        if !changed.is_empty() || !gone.is_empty() {
            self.send(Note::Sees { bot: self.bot.name.clone(), whole: false, changed, gone });
        }
    }

    /// How the bot itself is doing, now and then while it is in the game.
    pub fn looks(&mut self, world: &World, brain: &Brain, status: &BotStatus) {
        if !self.afresh && self.looked.is_some_and(|at| at.elapsed() < BOT_EVERY) {
            return;
        }
        self.looked = Some(Instant::now());
        let mut bot = self.bot.clone();
        self.state(&mut bot, status);
        bot.vocation = brain.vocation(world).to_string();
        let me = world.me();
        bot.id = Some(world.player_id).filter(|id| *id != 0).or(bot.id);
        bot.place = world.pos.or(bot.place);
        bot.area = bot.place.and_then(|at| brain.area(at));
        bot.whereabouts = brain.whereabouts(bot.place);
        bot.direction = me.and_then(|me| me.facing).or(bot.direction);
        bot.outfit = me.map(|me| me.outfit.into()).or(bot.outfit);
        let since = now_ms().saturating_sub(status.online_seconds * 1000);
        // Seconds are rounded down: the same moment, give or take one.
        bot.online_since = bot.online_since.or(Some(since));
        let stats = &world.stats;
        (bot.level_percent, bot.experience) = (stats.level_percent, stats.experience);
        let name = |item: &ot_game::Item| world.items().name(item.id).to_string();
        let carried = brain.carried(world);
        bot.gold = crate::brain::shopping::gold(world, carried);
        bot.bank = brain.savings();
        bot.wears = world
            .inventory
            .slots()
            .filter_map(|(slot, item)| item.map(|i| Thing { name: name(&i), count: i.count(), slot: Some(slot) }))
            .collect();
        bot.carries = carried.iter().map(|i| Thing { name: name(i), count: i.count(), slot: None }).collect();
        bot.skills =
            world.skills.iter().map(|s| SkillView { name: s.skill, level: s.level, percent: s.percent }).collect();
        bot.people = brain.acquaintances();
        if !self.afresh {
            self.tell(bot);
        } else {
            self.bot = bot;
            self.afresh = false;
            self.seen = world.visible_creatures().map(|c| (c.id, seen(c))).collect();
            let changed = self.seen.values().cloned().collect();
            // Known before what it sees, so that it is the witness of itself.
            let bot = self.bot.clone();
            self.send(Note::Bot(Box::new(bot)));
            self.send(Note::Sees { bot: self.bot.name.clone(), whole: true, changed, gone: Vec::new() });
        }
    }

    /// How a bot is that is not in the game.
    pub fn away(&mut self, status: &BotStatus) {
        let mut bot = self.bot.clone();
        self.state(&mut bot, status);
        if bot.online_since.take().is_some() {
            self.seen.clear();
            self.happened(Happening::new("logout", "logged out", bot.place));
        }
        (bot.doing, bot.why, bot.scores) = (Doing::default(), String::new(), Vec::new());
        self.tell(bot);
        // Whatever it sees when it comes back is new.
        self.afresh = true;
    }

    /// What the status knows, in the game or out of it.
    fn state(&self, bot: &mut Bot, status: &BotStatus) {
        let mind = &status.mind;
        bot.state = status.state.clone();
        bot.detail = status.detail.clone();
        bot.temperament = Named::of(&mind.temperament);
        if status.level > 0 {
            (bot.level, bot.health, bot.max_health) = (status.level, status.hp, status.max_hp);
            (bot.mana, bot.max_mana) = (status.mana, status.max_mana);
        }
        bot.doing = Doing { monsters: mind.ground.clone(), ..doing(mind.goal.as_deref(), &mind.doing, &mind.activity) };
        bot.why = why(mind);
        bot.scores = mind
            .scores
            .iter()
            .map(|s| Score { goal: Named::of(&s.goal), band: s.band.clone(), score: hundredths(s.score) })
            .collect();
        bot.needs = mind.needs.iter().map(|(n, v)| Need { name: Named::of(n), value: hundredths(*v) }).collect();
        bot.lacks = mind.kit.split(", ").filter(|what| !what.is_empty()).map(str::to_string).collect();
        bot.counts = Counts {
            logins: status.logins,
            deaths: status.deaths,
            steps: status.steps,
            meals: status.meals,
            deals: status.deals,
            taken: status.taken,
            remedies: status.remedies,
        };
        let minutes = |seconds: f64| (seconds / 60.0) as u64;
        bot.minutes = Day {
            hunting: minutes(status.day.hunting),
            idle: minutes(status.day.idle),
            shopping: minutes(status.day.shopping),
            walking: minutes(status.day.walking),
            offline: minutes(status.day.offline),
        };
    }

    fn tell(&mut self, bot: Bot) {
        // What was lost still differs, and is sent again next time.
        if bot != self.bot && self.feed.send(Note::Bot(Box::new(bot.clone()))) {
            self.bot = bot;
        }
    }
}

fn hundredths(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// A step from one square to the next takes its time; stairs, ladders and
/// spells take none.
fn step_ms(world: &World, id: u32, from: Position, to: Position) -> u32 {
    if from.z != to.z || from.distance(to) != 1 {
        return 0;
    }
    let speed = world.creatures.get(&id).map_or(0, |c| c.speed);
    let Some(ground) = world.ground_speed(to).filter(|ground| *ground > 0 && speed > 0) else {
        return SHORTEST_STEP_MS;
    };
    let diagonal = from.x != to.x && from.y != to.y;
    let seconds = world.rules.walking.step_seconds(ground, speed, diagonal);
    ((seconds * 1000.0) as u32).max(SHORTEST_STEP_MS)
}

fn seen(c: &Creature) -> Seen {
    Seen {
        id: c.id,
        name: c.name.clone(),
        kind: match c.kind {
            CreatureKind::Player => "player",
            CreatureKind::Monster => "monster",
            CreatureKind::Npc => "npc",
        },
        place: c.pos,
        direction: c.facing,
        health: f64::from(c.health_percent) / 100.0,
        outfit: c.outfit.into(),
    }
}

fn same(seen: &Seen, c: &Creature) -> bool {
    seen.place == c.pos
        && seen.direction == c.facing
        && seen.health == f64::from(c.health_percent) / 100.0
        && seen.outfit == Look::from(c.outfit)
        && seen.name == c.name
}

fn doing(goal: Option<&str>, kind: &str, activity: &str) -> Doing {
    let steps: Vec<String> = activity.split(" > ").filter(|s| !s.is_empty()).map(|s| s.replace('_', " ")).collect();
    let goal = goal.map(Named::of);
    let text = match (&goal, steps.last()) {
        (Some(goal), Some(step)) if *step != goal.label => sentence(&format!("{}: {step}", goal.label)),
        (Some(goal), _) => sentence(&goal.label),
        (None, Some(step)) => sentence(step),
        (None, None) => String::new(),
    };
    Doing { goal, kind: kind.to_string(), steps, text, monsters: Vec::new() }
}

/// "Chosen for need hunt 1; next best was bank at 0.75."
fn why(mind: &crate::brain::MindStatus) -> String {
    let Some(goal) = mind.goal.as_deref() else { return String::new() };
    let label = |name: &str| name.replace(['_', '.'], " ");
    let Some(chosen) = mind.scores.iter().find(|s| s.goal == goal && s.score > 0.0) else { return String::new() };
    let factors: Vec<String> =
        chosen.factors.iter().map(|(name, value)| format!("{} {}", label(name), hundredths(*value))).collect();
    let next =
        mind.scores.iter().filter(|s| s.goal != goal && s.score > 0.0).max_by(|a, b| a.score.total_cmp(&b.score));
    let next =
        next.map(|s| format!("; next best was {} at {}", label(&s.goal), hundredths(s.score))).unwrap_or_default();
    match factors.is_empty() {
        true => format!("Chosen with a score of {}{next}.", hundredths(chosen.score)),
        false => format!("Chosen for {}{next}.", factors.join(", ")),
    }
}

fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

/// Friends first, as the bot remembers them.
pub fn acquaintances(people: &crate::brain::temperament::People, bots: &HashSet<String>) -> Vec<Acquaintance> {
    let known = people.known();
    let one = |(name, s): (&str, crate::brain::temperament::Standing)| Acquaintance {
        kind: if bots.contains(&name.to_lowercase()) { "bot" } else { "player" },
        name: name.to_string(),
        score: hundredths(s.score),
        standing: s.tie.known(),
        helped: s.helped,
        hurt: s.hurt,
        stole: s.stole,
        killed: s.killed,
        hunted: s.hunted,
        memories: people
            .moments_with(name)
            .take(MEMORIES)
            .map(|m| Recollection { what: m.what.name(), at: m.at * 1000, place: m.place })
            .collect(),
    };
    known.into_iter().map(one).collect()
}

pub fn world_view(knowledge: &Knowledge, map_file: &str) -> WorldView {
    let place = |p: &crate::knowledge::Place| PlaceView { name: p.name.clone(), kind: p.kind.name(), place: p.center };
    WorldView {
        map: knowledge.fingerprint(),
        map_file: map_file.to_string(),
        floors: floors(knowledge.floors()),
        places: knowledge.places.iter().map(place).collect(),
    }
}

/// The floor the streets are on.
const STREET: u8 = 7;

/// From the highest to the deepest, with a name for people.
pub fn floors(levels: impl IntoIterator<Item = u8>) -> Vec<Floor> {
    let name = |z: u8| match z.cmp(&STREET) {
        std::cmp::Ordering::Equal => "ground floor".to_string(),
        std::cmp::Ordering::Less => format!("{} up", STREET - z),
        std::cmp::Ordering::Greater => format!("{} down", z - STREET),
    };
    levels.into_iter().map(|z| Floor { z, name: name(z), ground: z == STREET }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::temperament::People;

    #[test]
    fn a_vocation_is_shown_only_after_leaving_the_island() {
        use crate::brain::{data::Behavior, Shared};
        use crate::rng::Rng;
        use std::rc::Rc;

        let knowledge = Rc::new(crate::knowledge::tests::with_beginners());
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], knowledge.rules).unwrap();
        let shared = Shared { knowledge: Rc::clone(&knowledge), vocation: "druid".into(), ..Shared::default() };
        let brain = Brain::new(Rc::new(behavior), Default::default(), Vec::new(), Rng::seeded(7), shared);
        let mut world = crate::world::tests::world();
        let mut watch = Watch::new("Me", Feed::default());
        let status = BotStatus::default();
        watch.is(Sex::Female, "druid");
        world.pos = Some(knowledge.cities()[3].temple);
        watch.looks(&world, &brain, &status);
        assert_eq!(watch.bot.vocation, "");
        watch.away(&status);
        assert_eq!(watch.bot.vocation, "");
        world.pos = Some(knowledge.cities()[0].temple);
        watch.looks(&world, &brain, &status);
        assert_eq!(watch.bot.vocation, "druid");
    }

    #[test]
    fn a_standing_is_told_only_when_there_is_one() {
        let mut people = People::default();
        people.healed("Ana", 0.0);
        people.given("Ana", "4 ham", 0.0);
        people.hunts_with("Bruno", 0.0);
        let told = serde_json::to_value(acquaintances(&people, &HashSet::from(["ana".to_string()]))).unwrap();
        assert_eq!(
            (&told[0]["name"], &told[0]["kind"], &told[0]["standing"]),
            (&"Ana".into(), &"bot".into(), &"friend".into())
        );
        assert_eq!(told[0]["memories"][0]["what"], "gave");
        assert_eq!((&told[1]["hunted"], told[1].get("standing")), (&1.into(), None));
    }
}
