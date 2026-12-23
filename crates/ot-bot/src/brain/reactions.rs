//! Reactions: a line said because something happened, not because a plan asked for
//! it. Someone comes close, someone says hello. Each reaction has its chance, its
//! pause before answering, and a memory of whom it was already used on, so a bot
//! greets a person once and a crowd of bots does not greet in chorus.
//!
//! What can trigger a reaction is decided here; the lines and numbers are data.

use crate::config::Personality;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Event, World};
use ot_protocol::game::client::{speak, Speech};
use ot_protocol::game::ClientMsg;
use ot_protocol::{CreatureKind, Direction, Position};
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
    reaction: usize,
    person: String,
    person_id: u32,
    created: f64,
    due: f64,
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
    pub now: f64,
}

/// Lower case, letters and digits only, as words.
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

fn is_hello(text: &str, words: &[String]) -> bool {
    let said = words_of(text);
    // "hi", "hi all", "hey Ana": short, and starting with a hello.
    let whole = said.join(" ");
    said.len() <= 4 && (words.contains(&whole) || said.first().is_some_and(|first| words.contains(first)))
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

    fn recently(&self, def: &ReactionDef, person: &str, now: f64) -> bool {
        self.met.get(&(def.name.clone(), person.to_lowercase())).is_some_and(|t| now - t < def.again_after_seconds)
    }

    pub fn on_events(&mut self, defs: &[ReactionDef], events: &[Event], scene: &Scene, rng: &mut Rng) {
        let (Some(me), Some(here)) = (scene.world.me(), scene.world.pos) else { return };
        let now = scene.now;
        for event in events {
            let Event::Heard { speaker, class, text, pos: Some(pos), .. } = event else { continue };
            if *class != speak::SAY || speaker.eq_ignore_ascii_case(&me.name) {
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
            for (index, def) in defs.iter().enumerate().filter(|(_, d)| d.on == Trigger::Greeted) {
                if !is_hello(text, &def.words) {
                    continue;
                }
                self.hellos.push_back((now, speaker.to_lowercase()));
                if pos.z != here.z || pos.distance(here) > def.within {
                    continue;
                }
                let key = speaker.to_lowercase();
                // Their hello answers the bot's own.
                if self.greeted.get(&key).is_some_and(|t| now - t < ANSWER_WINDOW_SECONDS) {
                    continue;
                }
                let named = words_of(text).contains(&first_name(&me.name).to_lowercase());
                if self.recently(def, speaker, now) && !named {
                    continue;
                }
                self.met.insert((def.name.clone(), key), now);
                if named || rng.chance(Self::chance(def, speaker, other_pos, scene)) {
                    let due = now + rng.range(def.delay.0, def.delay.1);
                    self.pending.push(Pending {
                        reaction: index,
                        person: speaker.clone(),
                        person_id: other_id,
                        created: now,
                        due,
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
        out: &mut Vec<ClientMsg>,
    ) -> Option<f64> {
        let (Some(me), Some(here)) = (scene.world.me(), scene.world.pos) else { return None };
        let now = scene.now;
        if now >= self.next_look {
            self.next_look = now + LOOK_EVERY_SECONDS;
            for (index, def) in defs.iter().enumerate().filter(|(_, d)| d.on == Trigger::PlayerNear) {
                let near: Vec<(u32, String, Position)> = scene
                    .world
                    .visible_creatures()
                    .filter(|c| c.kind == CreatureKind::Player && c.id != me.id)
                    .filter(|c| c.pos.z == here.z && c.pos.distance(here) <= def.within)
                    .map(|c| (c.id, c.name.clone(), c.pos))
                    .collect();
                for (id, name, at) in near {
                    if self.recently(def, &name, now) {
                        continue;
                    }
                    // Considered once per meeting, whatever the dice say.
                    self.met.insert((def.name.clone(), name.to_lowercase()), now);
                    if rng.chance(Self::chance(def, &name, at, scene)) {
                        let due = now + rng.range(def.delay.0, def.delay.1);
                        self.pending.push(Pending {
                            reaction: index,
                            person: name,
                            person_id: id,
                            created: now,
                            due,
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
            // Too soon after the last one: say nothing rather than chatter.
            if self.last_used.get(&def.name).is_some_and(|t| now - t < def.cooldown_seconds) {
                continue;
            }
            // The other one walked off in the meantime. Once the bot is typing, or was
            // called by name, being in sight is enough.
            let Some(other) = scene.world.visible_creatures().find(|c| c.id == pending.person_id) else { continue };
            let committed = pending.named || pending.line.is_some();
            if other.pos.z != here.z || (!committed && other.pos.distance(here) > def.within + 3) {
                continue;
            }
            let person = pending.person.to_lowercase();
            // One hello per person is enough, whatever set it off.
            if self.greeted.get(&person).is_some_and(|t| now - t < ANSWER_WINDOW_SECONDS) {
                continue;
            }
            // Others said hello first: mostly leave it at that. This is asked twice,
            // before typing and before sending, because others type at the same time.
            let others = self.hellos.iter().filter(|(t, who)| *t >= pending.created && *who != person).count();
            if !pending.named && (others >= 2 || (others == 1 && rng.chance(0.7))) {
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
            if !voice.say_typed(Speech::Say(line), now) {
                continue;
            }
            self.last_used.insert(def.name.clone(), now);
            self.greeted.insert(person, now);
            // One looks at whom one talks to.
            if let Some(dir) = toward(here, other.pos).filter(|dir| me.facing != Some(*dir)) {
                out.push(ClientMsg::Turn(dir));
            }
            self.linger_until = now + rng.range(0.6, 1.6);
        }
        let busy = self.pending.iter().filter(|p| p.named || p.line.is_some()).map(|p| p.due + 0.3);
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
    use ot_protocol::game::server::ServerMsg;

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
        /// A very sociable bot, so that `chance = 1` means always.
        personality: Personality,
        said: Vec<String>,
        /// Until when the bot wants to stand still, as of the last tick.
        standing: Option<f64>,
    }

    impl Setup {
        fn new() -> Setup {
            let behavior = Behavior::from_sources(&[("test.toml".into(), DATA.into())], &["tyr".into()]).unwrap();
            Setup {
                world: world(),
                defs: behavior.reactions,
                reactions: Reactions::default(),
                voice: Voice::new(vec!["tyr".into()]),
                rng: Rng::seeded(11),
                bots: HashSet::from(["botty mcbot".to_string()]),
                personality: Personality { social: 0.5, ..Personality::default() },
                said: Vec::new(),
                standing: None,
            }
        }

        fn arrives(&mut self, id: u32, name: &str, x: u16, y: u16) {
            let pos = Position::new(x, y, 7);
            let add = ServerMsg::TileAdd { pos, stack_pos: 1, thing: creature(id, name, true, 0) };
            self.world.apply(add, 0.0, &mut Vec::new());
        }

        fn hears(&mut self, speaker: &str, text: &str, now: f64) {
            let pos = self.world.visible_creatures().find(|c| c.name == speaker).map(|c| c.pos);
            let event =
                Event::Heard { speaker: speaker.into(), class: speak::SAY, text: text.into(), pos, channel: None };
            let scene = Scene { world: &self.world, personality: &self.personality, bots: &self.bots, now };
            self.reactions.on_events(&self.defs, &[event], &scene, &mut self.rng);
        }

        /// Runs from `from` to `to` in tenths of a second and collects what was said.
        fn run(&mut self, from: f64, to: f64) {
            let mut now = from;
            while now < to {
                let mut out = Vec::new();
                let scene = Scene { world: &self.world, personality: &self.personality, bots: &self.bots, now };
                self.standing = self.reactions.tick(&self.defs, &scene, &mut self.voice, &mut self.rng, &mut out);
                self.voice.tick(now, &mut out);
                for msg in out {
                    if let ClientMsg::Say(Speech::Say(text)) = msg {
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
        s.hears("Ana Lind", "hi", 11.0);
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
