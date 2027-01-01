//! Reactions: a line said because something happened, not because a plan asked for
//! it. Someone comes close, someone says hello. Each reaction has its chance, its
//! pause before answering, and a memory of whom it was already used on, so a bot
//! greets a person once and a crowd of bots does not greet in chorus.
//!
//! What can trigger a reaction is decided here; the lines and numbers are data.

use super::company::{self, first_name};
use super::relations::Tie;
use super::talk::Hearings;
use crate::config::Personality;
use crate::day::talks::{Outcome, Reply};
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Creature, Event, World};
use ot_game::deed::Speech;
use ot_game::Deed;
use ot_game::{CreatureKind, Direction, Position};
use std::collections::{HashMap, HashSet, VecDeque};

/// A hello to someone the bot itself just greeted is their answer, not a new hello.
const ANSWER_WINDOW_SECONDS: f64 = 90.0;
const LOOK_EVERY_SECONDS: f64 = 0.5;
const REMEMBER_HEARD_SECONDS: f64 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// A player the bot has not met lately comes within reach.
    PlayerNear,
    /// A player close by says hello.
    Greeted,
}

impl Trigger {
    pub const NAMES: &'static str = "player_near, greeted";

    pub fn parse(name: &str) -> Option<Trigger> {
        match name {
            "player_near" => Some(Trigger::PlayerNear),
            "greeted" => Some(Trigger::Greeted),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReactionDef {
    pub name: String,
    pub on: Trigger,
    /// Whom it is for. Empty: everybody the bot holds nothing against, but for
    /// those another reaction to the same thing names.
    pub whom: Vec<Tie>,
    /// How close the other player must be, in tiles.
    pub within: u32,
    /// The chance to react at all, for a bot of average sociability.
    pub chance: f64,
    /// The same, when the other player is one of this program's bots.
    pub chance_for_bots: f64,
    /// The pause between two uses of this reaction, whoever it is for.
    pub cooldown_seconds: f64,
    /// Not used on the same person again for this long.
    pub again_after_seconds: f64,
    /// How long the bot takes to react, before it starts typing.
    pub delay: (f64, f64),
    /// Lines to pick from. `{name}` stands for the other player's first name.
    pub lines: Vec<String>,
    /// For `greeted`: what counts as a hello.
    pub words: Vec<String>,
}

struct Pending {
    replies: Vec<Reply>,
    reaction: usize,
    person: String,
    person_id: u32,
    created: f64,
    due: f64,
    /// They said hello, possibly while the bot was already typing.
    answering: bool,
    /// The other player said the bot's name: it would be rude not to answer.
    named: bool,
    /// The line being typed, once the bot has made up its mind to speak.
    line: Option<String>,
}

#[derive(Default)]
pub struct Reactions {
    /// (reaction, person) to when the reaction last considered that person.
    met: HashMap<(String, String), f64>,
    /// Whom the bot greeted itself, and when.
    greeted: HashMap<String, f64>,
    last_used: HashMap<String, f64>,
    pending: Vec<Pending>,
    /// A moment more on the spot after speaking, before walking on.
    linger_until: f64,
    /// Hellos heard lately: when and from whom.
    hellos: VecDeque<(f64, String)>,
    next_look: f64,
}

/// What a reaction may read.
pub struct Scene<'a> {
    pub world: &'a World,
    pub personality: &'a Personality,
    /// Lower-case names of this program's own bots.
    pub bots: &'a HashSet<String>,
    /// What somebody of this name is to the bot.
    pub tie: &'a dyn Fn(&str) -> Tie,
    /// Told with whom the bot has exchanged hellos, and whether theirs had its name in it.
    pub met: &'a dyn Fn(&str, bool),
    pub now: f64,
}

/// Whether this reaction is meant for somebody who is that to the bot. A rival is
/// met with silence, unless a reaction names them outright.
fn is_for(def: &ReactionDef, tie: Tie, defs: &[ReactionDef]) -> bool {
    if !def.whom.is_empty() {
        return def.whom.contains(&tie);
    }
    !tie.grudge() && !defs.iter().any(|other| other.on == def.on && other.whom.contains(&tie))
}

/// Lower case, letters and digits only, as words.
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// "hi", "hi all", "hey Ana", "good day everyone": short, and starting with a hello.
fn is_hello(text: &str, words: &[String]) -> bool {
    let said = words_of(text);
    words.iter().any(|hello| {
        let hello = words_of(hello);
        !hello.is_empty() && said.len() <= hello.len() + 3 && said.starts_with(&hello)
    })
}

/// A hello by name in a channel, without the name.
pub(super) fn greeting<'a>(defs: &'a [ReactionDef], said: &[String], tie: Tie) -> Option<&'a ReactionDef> {
    defs.iter().find(|def| {
        def.on == Trigger::Greeted && is_for(def, tie, defs) && def.words.iter().any(|word| words_of(word) == said)
    })
}

/// Whether the reactions see to this line: a hello.
pub(super) fn greets(defs: &[ReactionDef], text: &str) -> bool {
    defs.iter().any(|def| def.on == Trigger::Greeted && is_hello(text, &def.words))
}

impl Reactions {
    fn chance(def: &ReactionDef, person: &str, person_at: Position, scene: &Scene) -> f64 {
        let base = if scene.bots.contains(&person.to_lowercase()) { def.chance_for_bots } else { def.chance };
        // The more people stand around, the less it is up to this one to say something.
        let others = scene
            .world
            .visible_creatures()
            .filter(|c| c.kind == CreatureKind::Player && c.id != scene.world.player_id)
            .filter(|c| c.pos != person_at && c.pos.z == person_at.z && c.pos.distance(person_at) <= def.within)
            .count();
        // A shy bot reacts to few, an outgoing one to most.
        (base * (0.4 + 1.2 * scene.personality.social) / (1.0 + others as f64).powf(0.7)).clamp(0.0, 1.0)
    }

    /// Reactions thought about but not yet said are dropped: after a reload of the
    /// behavior files they may no longer mean what they meant.
    pub fn forget_pending(&mut self) {
        self.pending.clear();
    }

    /// Keeps the memory from growing with every passer-by.
    fn forget_the_old(&mut self, defs: &[ReactionDef], now: f64) {
        let window = |name: &str| defs.iter().find(|d| d.name == name).map(|d| d.again_after_seconds);
        self.met.retain(|(reaction, _), at| window(reaction).is_some_and(|w| now - *at < w));
        self.greeted.retain(|_, at| now - *at < ANSWER_WINDOW_SECONDS);
        self.last_used.retain(|reaction, _| defs.iter().any(|d| d.name == *reaction));
    }

    fn recently(&self, def: &ReactionDef, person: &str, now: f64) -> bool {
        self.met.get(&(def.name.clone(), person.to_lowercase())).is_some_and(|t| now - t < def.again_after_seconds)
    }

    pub fn on_events(&mut self, defs: &[ReactionDef], events: &[Event], scene: &Scene, rng: &mut Rng) {
        self.listening(defs, events.iter().enumerate(), scene, rng, &mut Hearings::new());
    }

    pub(super) fn listening<'a>(
        &mut self,
        defs: &[ReactionDef],
        events: impl Iterator<Item = (usize, &'a Event)>,
        scene: &Scene,
        rng: &mut Rng,
        hearings: &mut Hearings,
    ) {
        let (Some(me), Some(here)) = (scene.world.me(), scene.world.pos) else { return };
        let now = scene.now;
        for (i, event) in events {
            let Event::Heard { speaker, class, text, pos: Some(pos), .. } = event else { continue };
            if *class != ot_game::Voice::Say || speaker.eq_ignore_ascii_case(&me.name) {
                continue;
            }
            let Some(other) = scene
                .world
                .visible_creatures()
                .find(|c| c.kind == CreatureKind::Player && c.name.eq_ignore_ascii_case(speaker))
            else {
                continue;
            };
            let (other_id, other_pos) = (other.id, other.pos);
            // One hello is one hello, however many reactions listen for it.
            let mut counted = false;
            let mut hearing = hearings.get_mut(&i);
            for (index, def) in defs.iter().enumerate().filter(|(_, d)| d.on == Trigger::Greeted) {
                if !is_hello(text, &def.words) || !is_for(def, (scene.tie)(speaker), defs) {
                    continue;
                }
                if !std::mem::replace(&mut counted, true) {
                    self.hellos.push_back((now, speaker.to_lowercase()));
                }
                if pos.z != here.z || pos.distance(here) > def.within {
                    continue;
                }
                if let Some(line) = hearing.as_deref_mut() {
                    line.greeting(def);
                }
                let key = speaker.to_lowercase();
                let named = words_of(text).contains(&first_name(&me.name).to_lowercase());
                // Their hello answers the bot's own.
                if self.greeted.get(&key).is_some_and(|t| now - t < ANSWER_WINDOW_SECONDS) {
                    (scene.met)(speaker, named);
                    // "hi, what level?" asks for more than that.
                    let said = company::without_name(&words_of(text), &me.name, &[]).0;
                    let bare = def.words.iter().any(|hello| words_of(hello) == said);
                    if let Some(line) = hearing.as_deref_mut().filter(|_| bare) {
                        line.no_reply_expected();
                    }
                    continue;
                }
                if self.recently(def, speaker, now) && !named {
                    continue;
                }
                self.met.insert((def.name.clone(), key), now);
                // Already about to say something to them: that will do for an answer.
                if let Some(pending) = self.pending.iter_mut().find(|p| p.person_id == other_id) {
                    pending.answering = true;
                    pending.named |= named;
                    if let Some(line) = hearing.take() {
                        pending.replies.push(line.expecting(false));
                    }
                    continue;
                }
                if named || rng.chance(Self::chance(def, speaker, other_pos, scene)) {
                    let due = now + rng.range(def.delay.0, def.delay.1);
                    self.pending.push(Pending {
                        replies: hearing.take().map(|line| line.expecting(false)).into_iter().collect(),
                        reaction: index,
                        person: speaker.clone(),
                        person_id: other_id,
                        created: now,
                        due,
                        answering: true,
                        named,
                        line: None,
                    });
                }
            }
        }
        while self.hellos.front().is_some_and(|(t, _)| now - t > REMEMBER_HEARD_SECONDS) {
            self.hellos.pop_front();
        }
    }

    /// Looks around for people to react to, and says what is due. Returns until when
    /// the bot should stand still: one stops to answer when called by name, and
    /// while typing a line to someone.
    pub fn tick(
        &mut self,
        defs: &[ReactionDef],
        scene: &Scene,
        voice: &mut Voice,
        rng: &mut Rng,
        out: &mut Vec<Deed>,
    ) -> Option<f64> {
        self.tick_avoiding(defs, scene, &|_| false, voice, rng, out)
    }

    pub(super) fn tick_avoiding(
        &mut self,
        defs: &[ReactionDef],
        scene: &Scene,
        avoids: &dyn Fn(&Creature) -> bool,
        voice: &mut Voice,
        rng: &mut Rng,
        out: &mut Vec<Deed>,
    ) -> Option<f64> {
        let (Some(me), Some(here)) = (scene.world.me(), scene.world.pos) else { return None };
        let now = scene.now;
        let can_greet = |other: &Creature| {
            other.health_percent > 0 && !super::hunting::is_badly_hurt(other, scene.personality.social)
        };
        let can_start = |other: &Creature, tie| !avoids(other) && company::can_approach(other, tie);
        // A skull can appear between choosing a greeting and saying it.
        let met = &mut self.met;
        self.pending.retain(|p| {
            let person = scene.world.creatures.get(&p.person_id).filter(|_| !p.answering);
            let Some(c) = person.filter(|c| !can_start(c, (scene.tie)(&c.name))) else { return true };
            // Not greeted after all: another time, without the skull, they may be.
            met.remove(&(defs[p.reaction].name.clone(), c.name.to_lowercase()));
            false
        });
        if now >= self.next_look {
            self.next_look = now + LOOK_EVERY_SECONDS;
            self.forget_the_old(defs, now);
            for (index, def) in defs.iter().enumerate().filter(|(_, d)| d.on == Trigger::PlayerNear) {
                let near: Vec<(u32, String, Position)> = scene
                    .world
                    .visible_creatures()
                    .filter(|c| c.kind == CreatureKind::Player && c.id != me.id)
                    .filter(|c| c.pos.z == here.z && c.pos.distance(here) <= def.within)
                    .filter(|c| can_greet(c) && !self.recently(def, &c.name, now))
                    .filter(|c| {
                        let tie = (scene.tie)(&c.name);
                        can_start(c, tie) && is_for(def, tie, defs)
                    })
                    .map(|c| (c.id, c.name.clone(), c.pos))
                    .collect();
                for (id, name, at) in near {
                    // Considered once per meeting, whatever the dice say.
                    self.met.insert((def.name.clone(), name.to_lowercase()), now);
                    if self.pending.iter().any(|p| p.person_id == id) {
                        continue;
                    }
                    if rng.chance(Self::chance(def, &name, at, scene)) {
                        let due = now + rng.range(def.delay.0, def.delay.1);
                        self.pending.push(Pending {
                            replies: Vec::new(),
                            reaction: index,
                            person: name,
                            person_id: id,
                            created: now,
                            due,
                            answering: false,
                            named: false,
                            line: None,
                        });
                    }
                }
            }
        }
        let mut due: Vec<Pending> = Vec::new();
        let mut waiting = Vec::new();
        for pending in self.pending.drain(..) {
            if pending.due <= now {
                due.push(pending);
            } else {
                waiting.push(pending);
            }
        }
        self.pending = waiting;
        for mut pending in due {
            let Some(def) = defs.get(pending.reaction) else { continue };
            // The other one walked off in the meantime. Once the bot is typing, or was
            // called by name, being in sight is enough.
            let Some(other) = scene.world.creatures.get(&pending.person_id).filter(|c| c.visible) else { continue };
            let committed = pending.named || pending.line.is_some();
            if other.pos.z != here.z || (!committed && other.pos.distance(here) > def.within + 3) {
                continue;
            }
            // Keep the greeting here until it can be said, so we can still check their health.
            if !can_greet(other) || (pending.line.is_some() && !voice.can_say_now(now)) {
                self.pending.push(pending);
                continue;
            }
            let silent = || {
                for reply in &pending.replies {
                    reply.missed(Outcome::Silent);
                }
            };
            // Too soon after the last one: say nothing rather than chatter.
            if self.last_used.get(&def.name).is_some_and(|t| now - t < def.cooldown_seconds) {
                silent();
                continue;
            }
            let person = pending.person.to_lowercase();
            // One hello per person is enough, whatever set it off.
            if self.greeted.get(&person).is_some_and(|t| now - t < ANSWER_WINDOW_SECONDS) {
                silent();
                continue;
            }
            // Others said hello first: mostly leave it at that. This is asked twice,
            // before typing and before sending, because others type at the same time.
            let others = self.hellos.iter().filter(|(t, who)| *t >= pending.created && *who != person).count();
            if !pending.named && (others >= 2 || (others == 1 && rng.chance(0.7))) {
                silent();
                continue;
            }
            let Some(line) = pending.line.take() else {
                let name = first_name(&pending.person);
                let mut lines: Vec<String> = def.lines.iter().map(|l| l.replace("{name}", name)).collect();
                // A name can hold something the server's filter rejects.
                lines.retain(|l| voice.allowed(l));
                let Some(line) = rng.pick(&lines).cloned() else { continue };
                pending.due = now + Voice::typing_seconds(&line, rng);
                pending.line = Some(line);
                self.pending.push(pending);
                continue;
            };
            if !voice.answering(pending.replies, |v| v.say_typed(Speech::Say(line), now)) {
                continue;
            }
            self.last_used.insert(def.name.clone(), now);
            if def.on == Trigger::Greeted {
                (scene.met)(&person, pending.named);
            }
            self.greeted.insert(person, now);
            // One looks at whom one talks to.
            if let Some(dir) = toward(here, other.pos).filter(|dir| me.facing != Some(*dir)) {
                out.push(Deed::Turn(dir));
            }
            self.linger_until = now + rng.range(0.6, 1.6);
        }
        let busy = self
            .pending
            .iter()
            .filter(|p| p.named || p.line.is_some())
            .filter(|p| scene.world.creatures.get(&p.person_id).is_some_and(can_greet))
            .map(|p| p.due + 0.3);
        busy.chain((self.linger_until > now).then_some(self.linger_until)).reduce(f64::max)
    }
}

fn toward(from: Position, to: Position) -> Option<Direction> {
    let (dx, dy) = (i32::from(to.x) - i32::from(from.x), i32::from(to.y) - i32::from(from.y));
    if dx == 0 && dy == 0 {
        None
    } else if dx.abs() > dy.abs() {
        Direction::from_delta(dx.signum(), 0)
    } else {
        Direction::from_delta(0, dy.signum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::data::Behavior;
    use crate::world::tests::{creature, world};
    use ot_game::{Report, Skull};

    const DATA: &str = r#"
[goal.idle]
plan = "idle"
score = [{ input = "always" }]
[plan.idle]
steps = [{ wait = 1 }]

[reaction.greet]
on = "player_near"
within = 4
chance = 1
chance_for_bots = 0
cooldown_seconds = 10
again_after_minutes = 60
delay = [1, 2]
say = ["hi {name}"]

[reaction.greet_back]
on = "greeted"
within = 5
words = ["hi", "hello", "good day"]
chance = 1
cooldown_seconds = 5
again_after_minutes = 10
delay = [1, 2]
say = ["hey"]
"#;

    struct Setup {
        world: World,
        defs: Vec<ReactionDef>,
        reactions: Reactions,
        voice: Voice,
        rng: Rng,
        bots: HashSet<String>,
        /// Those who are somebody to it.
        ties: Vec<(&'static str, Tie)>,
        /// A very sociable bot, so that `chance = 1` means always.
        personality: Personality,
        said: Vec<String>,
        /// With whom it has exchanged hellos.
        met: std::cell::RefCell<Vec<(String, bool)>>,
        /// Until when the bot wants to stand still, as of the last tick.
        standing: Option<f64>,
    }

    impl Setup {
        fn new() -> Setup {
            let rules = crate::profile::rules();
            let behavior =
                Behavior::from_sources(&[("test.toml".into(), DATA.into())], &["tyr".into()], rules).unwrap();
            Setup {
                world: world(),
                defs: behavior.reactions,
                reactions: Reactions::default(),
                voice: Voice::new(vec!["tyr".into()], &rules.talk),
                rng: Rng::seeded(11),
                bots: HashSet::from(["botty mcbot".to_string()]),
                ties: Vec::new(),
                personality: Personality { social: 0.5, ..Personality::default() },
                said: Vec::new(),
                met: Default::default(),
                standing: None,
            }
        }

        fn arrives(&mut self, id: u32, name: &str, x: u16, y: u16) {
            let pos = Position::new(x, y, 7);
            let add = Report::TileAdd { pos, stack_pos: 1, thing: creature(id, name, true, 0) };
            self.world.apply(add, 0.0, &mut Vec::new());
        }

        fn hears(&mut self, speaker: &str, text: &str, now: f64) -> Hearings {
            let pos = self.world.visible_creatures().find(|c| c.name == speaker).map(|c| c.pos);
            let event = Event::Heard {
                speaker: speaker.into(),
                class: ot_game::Voice::Say,
                text: text.into(),
                pos,
                channel: None,
            };
            let tie =
                |name: &str| self.ties.iter().find(|(who, _)| *who == name).map_or(Tie::Stranger, |(_, tie)| *tie);
            let met = |name: &str, named| self.met.borrow_mut().push((name.to_lowercase(), named));
            let (world, personality, bots) = (&self.world, &self.personality, &self.bots);
            let scene = Scene { world, personality, bots, tie: &tie, met: &met, now };
            let events = [event];
            let mut heard = crate::brain::talk::listen(&events, world, &Default::default(), bots, 5, now);
            self.reactions.listening(&self.defs, events.iter().enumerate(), &scene, &mut self.rng, &mut heard);
            heard
        }

        /// Runs from `from` to `to` in tenths of a second and collects what was said.
        fn run(&mut self, from: f64, to: f64) {
            let mut now = from;
            let tie =
                |name: &str| self.ties.iter().find(|(who, _)| *who == name).map_or(Tie::Stranger, |(_, tie)| *tie);
            let met = |name: &str, named| self.met.borrow_mut().push((name.to_lowercase(), named));
            let (world, personality, bots) = (&self.world, &self.personality, &self.bots);
            while now < to {
                let mut out = Vec::new();
                let scene = Scene { world, personality, bots, tie: &tie, met: &met, now };
                self.standing = self.reactions.tick(&self.defs, &scene, &mut self.voice, &mut self.rng, &mut out);
                self.voice.tick(now, &mut out);
                for msg in out {
                    if let Deed::Say(Speech::Say(text)) = msg {
                        self.said.push(text);
                    }
                }
                now += 0.1;
            }
        }
    }

    #[test]
    fn a_newcomer_is_greeted_once_and_not_at_once() {
        let mut s = Setup::new();
        s.personality.social = 1.0;
        s.arrives(7, "Ana Lind", 102, 100);
        s.run(0.0, 0.9);
        assert!(s.said.is_empty(), "nobody types that fast");
        s.run(0.9, 30.0);
        assert_eq!(s.said, ["hi Ana"]);
        // Still there a while later, or back again: no second hello.
        s.run(30.0, 600.0);
        assert_eq!(s.said.len(), 1);
    }

    #[test]
    fn a_hello_counts_once_both_have_said_it() {
        let mut s = Setup::new();
        s.personality.social = 1.0;
        s.arrives(7, "Ana Lind", 102, 100);
        s.run(0.0, 30.0);
        assert_eq!(s.said, ["hi Ana"]);
        assert!(s.met.borrow().is_empty(), "she has not said a word");
        s.hears("Ana Lind", "hi", 30.0);
        s.hears("Ana Lind", "hi me", 31.0);
        assert_eq!(s.met.take(), [("ana lind".to_string(), false), ("ana lind".to_string(), true)]);
    }

    #[test]
    fn a_badly_hurt_newcomer_is_greeted_once_when_better() {
        let mut s = Setup::new();
        s.arrives(7, "Ana Lind", 102, 100);
        s.world.apply(Report::CreatureHealth { id: 7, percent: 45 }, 0.0, &mut Vec::new());
        s.run(0.0, 10.0);
        assert!(s.said.is_empty(), "{:?}", s.said);
        s.world.apply(Report::CreatureHealth { id: 7, percent: 80 }, 10.0, &mut Vec::new());
        s.run(10.0, 120.0);
        assert_eq!(s.said, ["hi Ana"]);
    }

    #[test]
    fn even_a_hello_by_name_waits_until_the_other_bot_is_better() {
        let mut s = Setup::new();
        s.arrives(7, "Botty McBot", 102, 100);
        s.world.apply(Report::CreatureHealth { id: 7, percent: 5 }, 0.0, &mut Vec::new());
        s.hears("Botty McBot", "hi me", 0.0);
        s.run(0.0, 10.0);
        assert!(s.said.is_empty(), "{:?}", s.said);
        assert_eq!(s.standing, None);
        s.world.apply(Report::CreatureHealth { id: 7, percent: 80 }, 10.0, &mut Vec::new());
        s.run(10.0, 30.0);
        assert_eq!(s.said, ["hey"]);
    }

    #[test]
    fn a_hello_waits_if_someone_gets_hurt_while_the_bot_types() {
        let mut s = Setup::new();
        s.arrives(7, "Ana Lind", 102, 100);
        s.run(0.0, 2.1);
        assert!(s.reactions.pending[0].line.is_some());
        s.world.apply(Report::CreatureHealth { id: 7, percent: 5 }, 2.1, &mut Vec::new());
        s.run(2.1, 10.0);
        assert!(s.said.is_empty(), "{:?}", s.said);
        s.world.apply(Report::CreatureHealth { id: 7, percent: 80 }, 10.0, &mut Vec::new());
        s.run(10.0, 30.0);
        assert_eq!(s.said, ["hi Ana"]);
    }

    #[test]
    fn someone_far_away_or_one_of_the_programs_own_bots_is_not_greeted() {
        let mut s = Setup::new();
        s.personality.social = 1.0;
        s.arrives(7, "Ana Lind", 105, 105);
        s.arrives(8, "Botty McBot", 101, 100);
        s.run(0.0, 30.0);
        assert!(s.said.is_empty(), "{:?}", s.said);
    }

    #[test]
    fn a_hello_is_answered_but_the_answer_to_ones_own_hello_is_not() {
        let mut s = Setup::new();
        s.personality.social = 1.0;
        s.arrives(7, "Ana Lind", 102, 100);
        s.run(0.0, 10.0);
        assert_eq!(s.said, ["hi Ana"]);
        // Ana answers. That is the end of it, not the start of a ping-pong.
        let heard = s.hears("Ana Lind", "hi", 11.0);
        let report = crate::day::from_facts(heard.into_values().map(crate::day::Fact::Talk).collect());
        assert!(report.contains("Lines meant for a bot 0 ") && report.contains("heard 1 "));
        // A question after the hello still wants an answer, and so does a hello to somebody else.
        let mut two = Setup::new();
        two.world.creatures.get_mut(&two.world.player_id).unwrap().name = "Two Toes".into();
        two.arrives(7, "Ana Lind", 102, 100);
        for text in ["hi, what level?", "hi Two"] {
            let facts = |heard: Hearings| heard.into_values().map(crate::day::Fact::Talk).collect();
            let both =
                [("One", facts(s.hears("Ana Lind", text, 11.5))), ("Two", facts(two.hears("Ana Lind", text, 11.5)))];
            assert!(crate::day::from_bots(both).contains("Lines meant for a bot 1 "), "{text}");
        }
        s.run(11.0, 40.0);
        assert_eq!(s.said.len(), 1);
        // Much later she says hello again, and gets an answer.
        s.hears("Ana Lind", "hello!", 200.0);
        s.run(200.0, 230.0);
        assert_eq!(s.said, ["hi Ana", "hey"]);
        // Small talk that merely starts like a hello is left alone.
        s.hears("Ana Lind", "hi does anyone know where the depot is", 900.0);
        s.run(900.0, 930.0);
        assert_eq!(s.said.len(), 2);
    }

    #[test]
    fn when_others_already_said_hello_the_bot_mostly_stays_quiet() {
        let mut quiet = 0;
        for seed in 0..40 {
            let mut s = Setup::new();
            s.personality.social = 1.0;
            s.rng = Rng::seeded(seed);
            s.arrives(7, "Ana Lind", 102, 100);
            s.arrives(8, "Bo", 101, 101);
            s.arrives(9, "Cy", 101, 99);
            s.run(0.0, 0.6);
            // Two others greet her before the bot has finished thinking about it.
            s.hears("Bo", "hi", 0.7);
            s.hears("Cy", "hello Ana", 0.8);
            s.run(0.8, 30.0);
            quiet += usize::from(!s.said.iter().any(|line| line.contains("Ana")));
        }
        assert_eq!(quiet, 40, "two hellos are enough");
    }

    /// The usual two reactions, and a warmer hello for friends.
    fn with_friends() -> Setup {
        let friends = r#"
[reaction.greet_friend]
on = "player_near"
whom = ["friend", "partner"]
within = 4
chance = 1
cooldown_seconds = 10
again_after_minutes = 60
delay = [1, 2]
say = ["{name}! my friend"]
"#;
        let mut s = Setup::new();
        s.personality.social = 1.0;
        let sources = [("test.toml".to_string(), format!("{DATA}{friends}"))];
        s.defs = Behavior::from_sources(&sources, &[], crate::profile::rules()).unwrap().reactions;
        s.ties = vec![("Ana Lind", Tie::Friend), ("Bruno", Tie::Rival)];
        s
    }

    #[test]
    fn only_friends_and_partners_get_a_first_hello_with_a_public_skull() {
        for (skull, tie, expected) in [
            (Skull::Red, Tie::Stranger, None),
            (Skull::White, Tie::Stranger, None),
            (Skull::Black, Tie::Stranger, None),
            (Skull::Red, Tie::Friend, Some("Ana! my friend")),
            (Skull::Red, Tie::Partner, Some("Ana! my friend")),
            (Skull::None, Tie::Stranger, Some("hi Ana")),
            (Skull::Yellow, Tie::Stranger, Some("hi Ana")),
        ] {
            let mut s = with_friends();
            s.ties = vec![("Ana Lind", tie)];
            s.arrives(7, "Ana Lind", 102, 100);
            s.world.creatures.get_mut(&7).unwrap().skull = skull;
            s.run(0.0, 30.0);
            assert_eq!(s.said, expected.as_slice(), "{skull:?} {tie:?}");
        }
    }

    #[test]
    fn a_red_skull_still_gets_an_answer() {
        let mut s = Setup::new();
        s.arrives(7, "Ana Lind", 102, 100);
        s.world.creatures.get_mut(&7).unwrap().skull = Skull::Red;
        s.hears("Ana Lind", "hello", 0.0);
        s.run(0.0, 30.0);
        assert_eq!(s.said, ["hey"]);
    }

    #[test]
    fn a_skull_appearing_while_typing_stops_the_hello() {
        let mut s = Setup::new();
        s.arrives(7, "Ana Lind", 102, 100);
        s.run(0.0, 2.1);
        assert!(s.reactions.pending[0].line.is_some());
        s.world.creatures.get_mut(&7).unwrap().skull = Skull::Red;
        s.run(2.1, 10.0);
        assert!(s.said.is_empty());
        s.world.creatures.get_mut(&7).unwrap().skull = Skull::None;
        s.run(10.0, 40.0);
        assert_eq!(s.said, ["hi Ana"]);
    }

    #[test]
    fn a_friend_hears_another_hello_than_a_stranger() {
        let mut s = with_friends();
        s.arrives(7, "Ana Lind", 102, 100);
        s.run(0.0, 30.0);
        assert_eq!(s.said, ["Ana! my friend"]);
        s.arrives(8, "Carla", 101, 100);
        s.run(30.0, 60.0);
        assert_eq!(s.said, ["Ana! my friend", "hi Carla"]);
    }

    #[test]
    fn a_rival_hears_nothing_not_even_an_answer() {
        let mut s = with_friends();
        s.arrives(8, "Bruno", 102, 100);
        s.hears("Bruno", "hello me", 1.0);
        s.run(1.0, 60.0);
        assert!(s.said.is_empty(), "{:?}", s.said);
        assert_eq!(s.standing, None);
        // Unless a reaction is there for just that.
        s.defs.iter_mut().filter(|def| def.name == "greet_back").for_each(|def| def.whom = vec![Tie::Rival]);
        s.hears("Bruno", "hello me", 100.0);
        s.run(100.0, 130.0);
        assert_eq!(s.said, ["hey"]);
    }

    #[test]
    fn a_name_the_servers_filter_would_block_is_left_out() {
        let mut s = Setup::new();
        s.personality.social = 1.0;
        s.arrives(7, "Tyrion", 102, 100);
        s.run(0.0, 30.0);
        assert!(s.said.is_empty(), "the only line has the name in it: {:?}", s.said);
    }

    #[test]
    fn stops_to_answer_when_called_by_name_and_then_walks_on() {
        let mut s = Setup::new();
        // A bot that answers nobody of its own accord.
        s.personality.social = 0.0;
        (s.defs[0].chance, s.defs[1].chance) = (0.0, 0.0);
        s.arrives(7, "Ana Lind", 102, 100);
        s.run(0.0, 1.0);
        assert_eq!(s.standing, None, "nothing to stop for");
        s.hears("Ana Lind", "hello me", 1.0);
        s.run(1.0, 1.2);
        assert!(s.standing.is_some_and(|until| until > 1.5), "{:?}", s.standing);
        s.run(1.2, 30.0);
        assert_eq!(s.said, ["hey"]);
        assert_eq!(s.standing, None, "and on it goes");
    }

    #[test]
    fn calling_its_name_again_and_again_gets_one_answer_and_one_short_stop() {
        let mut s = Setup::new();
        s.personality.social = 0.0;
        (s.defs[0].chance, s.defs[1].chance) = (0.0, 0.0);
        s.arrives(7, "Ana Lind", 102, 100);
        for n in 0..5 {
            s.hears("Ana Lind", "hi me", 1.0 + f64::from(n) * 0.1);
        }
        assert_eq!(s.reactions.pending.len(), 1);
        s.run(1.5, 60.0);
        assert_eq!(s.said, ["hey"]);
        assert_eq!(s.standing, None);
    }

    #[test]
    fn what_counts_as_a_hello() {
        let words: Vec<String> = ["hi", "good day", "Hey!"].iter().map(|w| w.to_string()).collect();
        for hello in ["hi", "Hi!", "hi all", "hey Ana", "good day", "Good day, Ana Lind", "hi there you two"] {
            assert!(is_hello(hello, &words), "{hello}");
        }
        for other in ["", "good", "day", "high", "oh hi", "hi does anyone know the way", "good grief"] {
            assert!(!is_hello(other, &words), "{other}");
        }
    }

    #[test]
    fn passers_by_are_forgotten_in_time() {
        let mut s = Setup::new();
        s.personality.social = 1.0;
        for n in 0..50u32 {
            s.arrives(100 + n, &format!("Walker {n}"), 102, 100);
            s.run(f64::from(n), f64::from(n) + 0.6);
            let leave = Report::TileRemove { pos: Position::new(102, 100, 7), stack_pos: 1 };
            s.world.apply(leave, 0.0, &mut Vec::new());
        }
        assert!(s.reactions.met.len() >= 50);
        // Two hours on, past the 60 minutes of the test's `again_after_minutes`.
        s.run(7200.0, 7201.0);
        assert!(s.reactions.met.is_empty() && s.reactions.greeted.is_empty(), "{}", s.reactions.met.len());
    }

    #[test]
    fn a_shy_bot_greets_few() {
        let mut greeted = 0;
        for seed in 0..200 {
            let mut s = Setup::new();
            s.personality.social = 0.0;
            s.rng = Rng::seeded(seed);
            s.defs[0].chance = 0.5;
            s.arrives(7, "Ana Lind", 102, 100);
            s.run(0.0, 10.0);
            greeted += s.said.len();
        }
        // 0.5 × (0.4 + 1.2 × 0) = 0.2
        assert!((20..=60).contains(&greeted), "{greeted} of 200");
    }
}
