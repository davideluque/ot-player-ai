//! One public channel. The bots share a clock here, even across logins.

mod killer;

use super::{Pending, Scene, Talker};
use crate::brain::pack::{Pack, PackDefs, BACK};
use crate::brain::temperament::People;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::World;
use ot_game::{Deed, Place, Speech};
use serde::Deserialize;
use std::collections::HashMap;

pub(in crate::brain) const WARNING_SECONDS: f64 = 300.0;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default)]
    pub killers: bool,
    pub join_seconds: u64,
    pub fresh_seconds: u64,
    pub between_minutes: u64,
    pub gap_seconds: u64,
    pub answer_seconds: u64,
    pub quiet_seconds: u64,
    pub react: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Level,
    Died,
    Lost,
    Fell,
    Killer,
    Hit,
    Found,
    Bought,
    Hunted,
    Cheers,
    Ouch,
}

impl Kind {
    pub(super) fn valid_line(self, line: &str) -> bool {
        let mut rest = line;
        let mut what = false;
        let mut area = false;
        while let Some(i) = rest.find(['{', '}']) {
            let Some(open) = rest[i..].strip_prefix('{') else { return false };
            let Some((key, tail)) = open.split_once('}') else { return false };
            match key {
                "what" => what = true,
                "area" if self == Self::Killer => area = true,
                "level" if self == Self::Killer => {}
                _ => return false,
            }
            rest = tail;
        }
        self != Self::Killer || (what && area && !line.chars().any(char::is_numeric))
    }

    pub(in crate::brain) fn replaces(self, old: Self) -> bool {
        match self.topic() {
            Self::Cheers => old.topic() == Self::Cheers,
            Self::Hunted => matches!(old.topic(), Self::Cheers | Self::Hunted),
            Self::Found => !matches!(old.topic(), Self::Died | Self::Hit | Self::Killer),
            _ => true,
        }
    }

    fn topic(self) -> Self {
        match self {
            Self::Lost | Self::Fell => Self::Died,
            Self::Bought => Self::Found,
            Self::Ouch => Self::Cheers,
            other => other,
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::brain) enum Story {
    Plain(Kind, String),
    Killer { name: String, area: String, level: Option<u16> },
}

impl Story {
    pub(in crate::brain) fn kind(&self) -> Kind {
        match self {
            Self::Plain(kind, _) => *kind,
            Self::Killer { .. } => Kind::Killer,
        }
    }
}

pub(in crate::brain) fn name_ok(name: &str) -> bool {
    name.len() <= 64
        && name.trim() == name
        && name.chars().any(char::is_alphabetic)
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\''))
}

pub(super) fn hears(world: &World, id: Option<u16>, speaker: &str, text: &str) -> bool {
    world.rules.talk.public.is_some_and(|(channel, _)| id == Some(channel))
        && name_ok(speaker)
        && !text.trim().is_empty()
        && text.chars().count() <= world.rules.talk.longest_line
        && !text.chars().any(char::is_control)
}

#[derive(Default)]
pub(super) struct Room {
    quiet_at: u64,
    player: String,
    pub(super) next: u64,
    pub answer_at: u64,
    /// Who spoke last, and to whom. A new story has no addressee.
    last: Option<(String, Option<String>, u64)>,
    /// Only a story we actually sent can get a short answer from another bot.
    echo: Option<(String, Kind)>,
    told: HashMap<String, (Kind, u64)>,
    subjects: HashMap<String, u64>,
    killer_at: u64,
    /// Name and area of the last warning, for a quick question.
    warning: Option<(String, String)>,
    pub(super) claimed: u64,
    /// A named group can be asked even while two players are talking.
    pub(super) group_until: u64,
}

impl Room {
    pub(super) fn heard(&mut self, player: &str, clock: u64, quiet: u64) {
        if clock < self.quiet_at && self.player != player {
            // Two people talking. Leave them to it unless asked by name.
            self.claimed = self.claimed.max(clock + quiet);
            self.last = None;
            self.warning = None;
        }
        self.quiet_at = clock + quiet;
        player.clone_into(&mut self.player);
        self.echo = None;
    }

    pub(super) fn talking(&self, me: &str, player: &str, clock: u64, answers_news: bool) -> bool {
        self.last.as_ref().is_some_and(|(bot, to, at)| {
            me == bot
                && clock < at + super::STILL_TALKING_SECONDS as u64
                && to.as_deref().map_or(answers_news, |p| p == player)
        })
    }

    pub(super) fn detail(&self, me: &str, said: &[String], clock: u64) -> Option<Vec<String>> {
        let (name, area) = self.warning.as_ref()?;
        let [word] = said else { return None };
        if !self.talking(me, "", clock, true) {
            return None;
        }
        match word.as_str() {
            "where" => Some(vec![area.clone()]),
            "who" if killer::label(name) => {
                Some(["a player", "someone", "one"].map(|a| format!("{a} called {name}")).into())
            }
            _ => None,
        }
    }

    fn earliest(&self, me: &str, kind: Kind, subject: &str) -> Option<u64> {
        let topic = kind.topic();
        let mut at = if topic == Kind::Cheers { self.answer_at } else { self.next };
        if kind == Kind::Killer {
            at = at.max(self.killer_at);
        }
        if let Some((last, until)) = self.told.get(me) {
            if *last == topic {
                return None;
            }
            at = at.max(*until);
        }
        Some(at.max(self.quiet_at).max(self.subjects.get(subject).copied().unwrap_or_default()))
    }
}

struct Typing {
    kind: Kind,
    what: String,
    area: Option<String>,
    text: String,
    due: f64,
    expires: f64,
}

#[derive(Default)]
pub(super) struct Channel {
    pub(super) joined: bool,
    find: Option<(u16, f64)>,
    pub(super) answer: Option<Pending<super::ChannelLines>>,
    typing: Option<Typing>,
    blows: Vec<killer::Blow>,
}

impl Channel {
    pub(super) fn forget_pending(&mut self) {
        self.answer = None;
        self.typing = None;
        self.blows.clear();
    }
}

impl Talker {
    pub(in crate::brain) fn joined(&self, world: &World) -> bool {
        self.channel.joined && world.rules.talk.public.is_some_and(|(_, level)| world.stats.level >= level)
    }

    pub(in crate::brain) fn join(&mut self, world: &World, now: f64, delay: u64, out: &mut Vec<Deed>) {
        let Some((id, _)) = world.rules.talk.public else { return };
        if !self.channel.joined && now >= delay as f64 && world.me().is_some() && !world.dead {
            out.push(Deed::OpenChannel(id));
            self.channel.joined = true;
        }
    }

    /// An upgrade is a find only once it turns up in the backpack.
    pub(in crate::brain) fn finds(
        &mut self,
        world: &World,
        pack: &Pack,
        defs: &PackDefs,
        people: &mut People,
        now: f64,
        out: &[Deed],
    ) {
        if let Some((id, at)) = self.channel.find.take().filter(|(_, at)| now - at < 3.0) {
            if pack.carried(world).iter().any(|item| item.id == id) {
                people.happened(Kind::Found, world.items().name(id).into(), now);
            } else {
                self.channel.find = Some((id, at));
            }
        }
        for deed in out {
            if let Deed::MoveThing { from, item_id, to: Place::Worn(BACK), .. } = deed {
                // A player's body may be the bot's own. It cannot tell whose it was.
                let found = match from {
                    Place::Ground { .. } => true,
                    Place::Held { container, .. } if pack.is_taking() && !pack.at_prey() => {
                        world.containers.get(container).and_then(|c| c.item).is_some_and(|body| {
                            !world.rules.things.is_a_players_body(&world.items().name(body.id).to_lowercase())
                        })
                    }
                    _ => false,
                };
                if found
                    && pack.knows_its_bag(world)
                    && pack.is_better(world, *item_id)
                    && pack.worth_telling(world, defs, *item_id)
                {
                    self.channel.find = Some((*item_id, now));
                }
            }
        }
    }

    pub(super) fn heard_bot(&mut self, scene: &Scene, speaker: &str, text: &str, rng: &mut Rng) {
        let mut partners = scene.partners.borrow_mut();
        let room = &mut partners.room;
        if room.talking(speaker, "", scene.clock, true) {
            if let Some((_, kind)) = room.echo.take_if(|(line, _)| line.as_str() == text) {
                self.type_news(scene, Story::Plain(kind, String::new()), 0.0, rng);
            }
        }
    }

    fn type_news(&mut self, scene: &Scene, story: Story, age: f64, rng: &mut Rng) {
        let kind = story.kind();
        let fresh = match kind.topic() {
            Kind::Cheers => super::STILL_TALKING_SECONDS,
            Kind::Killer => WARNING_SECONDS,
            _ => scene.defs.channel.fresh_seconds as f64,
        };
        if age >= fresh
            || self.channel.typing.as_ref().is_some_and(|line| scene.now < line.expires && !kind.replaces(line.kind))
        {
            return;
        }
        let Some(lines) = scene.defs.tongues.first().and_then(|t| t.news.get(&kind)) else { return };
        // The fight may already have taken longer than thinking and typing.
        let began = scene.now - age;
        let (what, area, text, due) = match story {
            Story::Plain(_, what) => {
                let known = match kind {
                    Kind::Level => what.parse::<u16>().is_ok(),
                    Kind::Died | Kind::Cheers | Kind::Ouch => true,
                    Kind::Hit | Kind::Fell if scene.defs.channel.killers => killer::label(&what),
                    _ => name_ok(&what),
                };
                if !known {
                    return;
                }
                let Some(line) = rng.pick(lines) else { return };
                if what.is_empty() && line.contains("{what}") {
                    return;
                }
                let what = what.to_lowercase();
                let text = line.replace("{what}", &what);
                let (low, high) = scene.defs.delay;
                let due = began + rng.range(low, high) + Voice::typing_seconds(&text, rng);
                (what, None, text, due)
            }
            Story::Killer { name, area, level } => {
                if !scene.defs.channel.killers || scene.facts.on_island || !killer::label(&name) {
                    return;
                }
                let mut fits = lines.iter().filter(|s| s.contains("{level}") == level.is_some());
                let Some(line) = fits.nth(rng.index(fits.clone().count())) else { return };
                let what = name.to_lowercase();
                let mut text = line.replace("{what}", &what).replace("{area}", &area);
                if let Some(level) = level {
                    text = text.replace("{level}", &level.to_string());
                }
                (what, Some(area), text, began + rng.range(20.0, 90.0))
            }
        };
        let expires = began + fresh;
        self.channel.typing = Some(Typing { kind, what, area, text, due, expires });
    }

    /// Called only on a quiet turn, just before Voice sends the line.
    pub(in crate::brain) fn speak(
        &mut self,
        scene: &Scene,
        news: Option<(Story, f64)>,
        voice: &mut Voice,
        rng: &mut Rng,
    ) {
        let Some((id, _)) = scene.world.rules.talk.public else { return };
        let Some(me) = scene.world.me().map(|c| c.name.as_str()) else { return };
        let (now, clock, limits) = (scene.now, scene.clock, &scene.defs.channel);
        let mut partners = scene.partners.borrow_mut();
        let room = &mut partners.room;
        if let Some((story, age)) = news {
            self.type_news(scene, story, age, rng);
        }
        self.channel.typing.take_if(|line| now >= line.expires);
        self.channel.answer.take_if(|answer| now > answer.expires);
        if !voice.can_say_now(now) || self.channel.answer.as_ref().is_some_and(|answer| now < answer.due) {
            return;
        }
        // Between two monsters only who calls it by its name gets an answer.
        if let Some(answer) = self.channel.answer.take_if(|answer| scene.can_chat || answer.named) {
            if clock < room.answer_at {
                // The pause may be its own, after its last answer to the same person.
                if answer.named || room.talking(me, &answer.to.to_lowercase(), clock, false) {
                    self.channel.answer = Some(answer);
                }
                return;
            }
            // Somebody else has spoken since: the talk is over.
            if !(answer.named || answer.public_help || room.talking(me, &answer.to.to_lowercase(), clock, true)) {
                return;
            }
            let Some(text) = answer.words.choose(scene, &answer.to, rng) else { return };
            let speech = Speech::Channel { channel: id, text };
            if voice.answering(answer.reply, |v| v.say_typed(speech, now)) {
                let to = answer.to.to_lowercase();
                if let Some(talk) = self.talks.get_mut(&(to.clone(), ot_game::Voice::Channel)) {
                    talk.answers += 1;
                }
                room.last = Some((me.into(), Some(to), clock));
                room.warning = None;
                room.echo = None;
                room.answer_at = clock + limits.answer_seconds;
            }
            return;
        }
        if !scene.can_chat {
            return;
        }
        let Some(line) = self.channel.typing.take_if(|line| now >= line.due) else { return };
        let kind = line.kind;
        // A quick "gz" loses its moment. A story waits its turn until it goes stale.
        if kind.topic() == Kind::Cheers && now - line.due > super::TOO_LATE_SECONDS {
            return;
        }
        let recovering = kind == Kind::Killer
            && crate::brain::reflexes::health_share(scene.world) < crate::brain::HEALTH_TO_GO_ALONG;
        if recovering || room.earliest(me, kind, &line.what).is_none_or(|at| clock < at) {
            if kind.topic() != Kind::Cheers {
                self.channel.typing = Some(line);
            }
            return;
        }
        let subject = line.what;
        let speech = Speech::Channel { channel: id, text: line.text.clone() };
        if !voice.say_typed(speech, now) {
            return;
        }
        let pause = limits.between_minutes as f64 * 60.0 / (0.5 + scene.social);
        room.told.insert(me.into(), (kind.topic(), clock + pause.ceil() as u64));
        room.subjects.retain(|_, until| clock < *until);
        // A quick reaction belongs to the warning. Leave the floor to its author.
        if kind == Kind::Ouch && room.warning.is_some() {
            return;
        }
        room.warning = line.area.map(|area| (subject.clone(), area));
        if kind == Kind::Killer {
            room.killer_at = clock + 20 * 60;
        }
        if !subject.is_empty() {
            let hold = if kind == Kind::Killer { 60 * 60 } else { limits.fresh_seconds.max(limits.gap_seconds) };
            room.subjects.insert(subject, clock + hold);
        }
        let reaction = match kind.topic() {
            Kind::Died | Kind::Killer => Some(Kind::Ouch),
            Kind::Level | Kind::Found => Some(Kind::Cheers),
            Kind::Cheers => {
                room.answer_at = clock + limits.answer_seconds;
                None
            }
            _ => None,
        };
        // Only after an extra quiet interval. The answer spends the next turn too.
        room.echo = reaction
            .filter(|_| clock >= room.next + limits.gap_seconds && rng.chance(limits.react))
            .map(|kind| (line.text, kind));
        room.last = (kind.topic() != Kind::Cheers).then(|| (me.into(), None, clock));
        room.next = clock.max(room.next) + limits.gap_seconds;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::{data::Behavior, tests::in_the_street, Brain};
    use crate::world::Event;
    use ot_game::{Condition, Notice, Report};
    use std::rc::Rc;

    pub(super) fn bot(name: &str) -> (Brain, World) {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", 1);
        world.rules = crate::profile::PROFILES.iter().map(|p| p.rules()).find(|r| r.talk.public.is_some()).unwrap();
        world.creatures.get_mut(&world.player_id).unwrap().name = name.into();
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let defs = Behavior::load(&files, &[], world.rules).unwrap();
        let behavior = Rc::make_mut(&mut brain.behavior);
        behavior.talk = defs.talk;
        behavior.pack.travel = defs.pack.travel;
        behavior.company = defs.company;
        behavior.company.sociable = (1.0, 1.0);
        brain.shared.name = name.into();
        brain.shared.bots.borrow_mut().extend(["ben", "cat", "dan"].map(String::from));
        brain.clock = || 1_800_000_000.0;
        (brain, world)
    }

    pub(super) fn heard(world: &World, speaker: &str, text: &str) -> Event {
        Event::Heard {
            speaker: speaker.into(),
            text: text.into(),
            class: ot_game::Voice::Channel,
            pos: None,
            channel: Some(world.rules.talk.public.unwrap().0),
        }
    }

    pub(super) fn play(brain: &mut Brain, world: &World, seconds: std::ops::Range<u32>) -> Vec<String> {
        let mut lines = Vec::new();
        for second in seconds {
            let mut out = Vec::new();
            brain.tick(world, f64::from(second), &mut out);
            for deed in out {
                if let Deed::Say(Speech::Channel { channel, text }) = deed {
                    assert_eq!(channel, world.rules.talk.public.unwrap().0);
                    lines.push(text);
                }
            }
        }
        lines
    }

    #[test]
    fn joins_once_and_only_where_there_is_a_channel() {
        for enabled in [false, true] {
            let (mut brain, mut world) = bot("Ben");
            let id = world.rules.talk.public.unwrap().0;
            if !enabled {
                world.rules = crate::profile::rules();
            }
            world.stats.level = 1;
            let mut out = Vec::new();
            brain.tick(&world, 2.0, &mut out);
            assert!(!out.contains(&Deed::OpenChannel(id)));
            for second in 3..20 {
                brain.tick(&world, f64::from(second), &mut out);
            }
            assert_eq!(out.iter().filter(|d| **d == Deed::OpenChannel(id)).count(), usize::from(enabled));
            let question = Event::Heard {
                speaker: "Visitor".into(),
                class: ot_game::Voice::Channel,
                text: "ben lvl?".into(),
                pos: None,
                channel: Some(id),
            };
            brain.on_events(&world, &[question], 20.0);
            assert!(play(&mut brain, &world, 21..40).is_empty());
        }
    }

    #[test]
    fn a_death_waits_for_login_and_leaves_no_room_for_another_story() {
        let (mut first, world) = bot("Ben");
        let blow =
            Event::Message { class: Notice::Event, text: "You lose 12 hitpoints due to an attack by a rat.".into() };
        first.on_events(&world, &[blow, Event::Died], 2.0);
        let (mut back, world) = bot("Ben");
        back.shared.people = Rc::clone(&first.shared.people);
        back.shared.people.borrow_mut().begin_session();
        back.shared.partners = Rc::clone(&first.shared.partners);
        let lines = play(&mut back, &world, 2..40);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("rat"));
        let (mut second, world) = bot("Cat");
        second.shared.partners = Rc::clone(&back.shared.partners);
        second.on_events(&world, &[Event::Died], 2.0);
        assert!(play(&mut second, &world, 3..40).is_empty());
    }

    #[test]
    fn a_story_waits_for_both_the_fight_and_the_quiet_after_a_player_then_goes_out_once() {
        for already_quiet in [false, true] {
            let (mut brain, mut world) = bot("Ben");
            play(&mut brain, &world, 2..10);
            let player = heard(&world, "Visitor", "hi everyone");
            if already_quiet {
                brain.on_events(&world, std::slice::from_ref(&player), 9.5);
            }
            world.stats.level = 10;
            brain.on_events(&world, &[Event::LevelChanged { old: 9, new: 10 }], 10.0);
            brain.tick(&world, 10.0, &mut Vec::new());
            if !already_quiet {
                brain.on_events(&world, &[player], 10.1);
            }
            let calm = world.conditions;
            world.conditions = calm.with(Condition::InAFight);
            assert!(play(&mut brain, &world, 11..40).is_empty());
            world.conditions = calm;
            brain.clock = || 1_800_000_059.0;
            assert!(play(&mut brain, &world, 40..70).is_empty());
            brain.clock = || 1_800_000_060.0;
            let lines = play(&mut brain, &world, 70..71);
            assert_eq!(lines.len(), 1);
            assert!(lines[0].contains("10"));
            assert!(brain.talker.channel.typing.is_none());
            assert!(play(&mut brain, &world, 71..100).is_empty());
        }
    }

    #[test]
    fn between_two_monsters_a_hunter_answers_to_its_name_only() {
        for (question, at_once) in [("Ben what level are you?", 1), ("where can i hunt?", 0)] {
            let (mut brain, mut world) = bot("Ben");
            play(&mut brain, &world, 2..10);
            brain.on_events(&world, &[heard(&world, "Visitor", question)], 10.0);
            let calm = world.conditions;
            world.conditions = calm.with(Condition::InAFight);
            assert_eq!(play(&mut brain, &world, 11..50).len(), at_once, "{question}");
            world.conditions = calm;
            assert!(play(&mut brain, &world, 50..60).is_empty(), "too late for {question}");
        }
        let (mut brain, mut world) = bot("Ben");
        play(&mut brain, &world, 2..10);
        world.stats.level = 10;
        brain.on_events(&world, &[Event::LevelChanged { old: 9, new: 10 }], 10.0);
        brain.tick(&world, 10.0, &mut Vec::new());
        let calm = world.conditions;
        world.conditions = calm.with(Condition::InAFight);
        assert!(brain.talker.channel.typing.is_some());
        assert!(play(&mut brain, &world, 11..40).is_empty(), "a story of its own is for a quiet moment");
        world.conditions = calm;
        assert_eq!(play(&mut brain, &world, 40..45).len(), 1);
    }

    #[test]
    fn a_level_gained_in_a_long_fight_can_go_out_on_the_first_calm_turn() {
        let (mut brain, mut world) = bot("Ben");
        play(&mut brain, &world, 2..10);
        let calm = world.conditions;
        world.conditions = calm.with(Condition::InAFight);
        world.stats.level = 10;
        brain.on_events(&world, &[Event::LevelChanged { old: 9, new: 10 }], 10.0);
        assert!(play(&mut brain, &world, 11..25).is_empty());
        world.conditions = calm;
        let lines = play(&mut brain, &world, 590..591);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("10"));
    }

    #[test]
    fn waiting_for_the_gap_does_not_restart_the_age_of_a_story() {
        for opens in [609, 611] {
            let (mut brain, mut world) = bot("Ben");
            play(&mut brain, &world, 2..10);
            brain.shared.partners.borrow_mut().room.next = 1_800_000_600;
            world.stats.level = 10;
            brain.on_events(&world, &[Event::LevelChanged { old: 9, new: 10 }], 10.0);
            assert!(play(&mut brain, &world, 10..40).is_empty());
            brain.clock = || 1_800_000_600.0;
            assert_eq!(play(&mut brain, &world, opens..opens + 2).len(), usize::from(opens == 609));
        }
    }

    #[test]
    fn a_distant_player_can_ask_by_name_and_go_on_but_only_for_a_while() {
        let (mut brain, world) = bot("Ben");
        Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().answers = 2;
        play(&mut brain, &world, 2..10);
        for (start, question) in [(10, "ben what level?"), (25, "lvl?"), (40, "ben lvl?")] {
            brain.clock = match start {
                10 => || 1_800_000_010.0,
                25 => || 1_800_000_025.0,
                _ => || 1_800_000_040.0,
            };
            brain.on_events(&world, &[heard(&world, "Visitor", question)], f64::from(start));
            let lines = play(&mut brain, &world, start..start + 15);
            assert_eq!(lines.len(), usize::from(start != 40));
            assert!(lines.iter().all(|text| text.contains('8')));
        }
        let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
        assert!(crate::day::from_facts(facts).contains("heard 3  answered 2"));
    }

    #[test]
    fn one_of_three_has_directions_and_none_invents_an_offer() {
        let mut bots = ["Ben", "Cat", "Dan"].map(bot);
        let partners = Rc::clone(&bots[0].0.shared.partners);
        for (brain, world) in &mut bots {
            brain.shared.partners = Rc::clone(&partners);
            play(brain, world, 2..10);
            brain.on_events(world, &[heard(world, "Visitor", "anyone selling shoes?")], 10.0);
            assert!(play(brain, world, 11..20).is_empty());
            brain.on_events(world, &[heard(world, "Visitor", "where can i hunt?")], 20.0);
        }
        let replies: usize = bots.iter_mut().map(|(b, w)| play(b, w, 21..50).len()).sum();
        assert_eq!(replies, 1);
    }

    #[test]
    fn a_delayed_answer_uses_the_facts_at_the_end_of_the_fight_or_falls_back() {
        for (question, expected) in
            [("ben what level?", Some("9")), ("ben where are you hunting?", Some("not")), ("ben what vocation?", None)]
        {
            let (mut brain, mut world) = bot("Ben");
            play(&mut brain, &world, 2..10);
            let (here, calm) = (world.pos, world.conditions);
            brain.shared.knowledge = Rc::new(crate::knowledge::tests::islands());
            brain.shared.vocation = "knight".into();
            brain.trip = Some(0);
            world.pos = Some(brain.shared.knowledge.grounds[0].center);
            world.conditions = calm.with(Condition::InAFight);
            brain.on_events(&world, &[heard(&world, "Visitor", question)], 10.0);
            assert!(brain.talker.channel.answer.is_some());
            brain.trip = None;
            brain.shared.vocation.clear();
            world.stats.level = 9;
            (world.pos, world.conditions) = (here, calm);
            let lines = play(&mut brain, &world, 60..70);
            assert_eq!(lines.len(), usize::from(expected.is_some()), "{question}");
            if let Some(word) = expected {
                assert!(lines[0].contains(word), "{lines:?}");
            }
        }
    }

    #[test]
    fn an_unnamed_ground_is_still_a_hunt() {
        let (mut brain, mut world) = bot("Ben");
        play(&mut brain, &world, 2..10);
        let mut map = crate::knowledge::tests::islands();
        map.grounds[0].monsters[0].0 = "{unknown}".into();
        world.pos = Some(map.grounds[0].center);
        brain.shared.knowledge = Rc::new(map);
        brain.trip = Some(0);
        brain.on_events(&world, &[heard(&world, "Visitor", "ben where are you hunting?")], 10.0);
        let lines = play(&mut brain, &world, 11..35);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("hunting") && !lines[0].starts_with("no") && !lines[0].contains('{'), "{lines:?}");
    }

    #[test]
    fn personal_questions_do_not_start_a_talk_in_the_channel() {
        let (mut brain, world) = bot("Ben");
        play(&mut brain, &world, 2..10);
        for question in [
            "bob how was your hunt?",
            "where are you hunting?",
            "any luck?",
            "bob whats new?",
            "are you up for a hunt?",
        ] {
            brain.on_events(&world, &[heard(&world, "Visitor", question)], 10.0);
            assert!(brain.talker.channel.answer.is_none(), "{question}");
        }
    }

    #[test]
    fn a_hunt_answer_uses_the_ground_and_what_happened_there() {
        for (question, earned, ran, died, tells) in [
            ("Ben where are you hunting?", 0, 0, 0, "snake"),
            ("Ben what are you hunting?", 0, 0, 0, "snake"),
            ("anybody up for a hunt?", 0, 0, 0, "snake"),
            ("Ben how was your hunt today", 30, 20, 10, "snake"),
            ("Ben any luck?", 30, 30, 10, "run"),
            ("Ben how did the hunt go?", 30, 20, 30, "died"),
        ] {
            let (mut brain, mut world) = bot("Ben");
            play(&mut brain, &world, 2..10);
            brain.shared.knowledge = Rc::new(crate::knowledge::tests::islands());
            let ground = &brain.shared.knowledge.grounds[0];
            let town = brain.shared.knowledge.area(ground.center).unwrap().to_lowercase();
            if earned == 0 {
                world.pos = Some(ground.center);
                brain.trip = Some(0);
            } else {
                brain.shared.people.borrow_mut().hunted_at(ground.center, |h| {
                    h.earned(20.0, 0.0, 1.0, earned);
                    h.ran_at = ran;
                    h.died_at = died;
                });
            }
            brain.on_events(&world, &[heard(&world, "Visitor", question)], 10.0);
            let lines = play(&mut brain, &world, 11..35);
            assert_eq!(lines.len(), 1, "{question}");
            assert!(lines[0].contains(&format!("snake near {town}")) && lines[0].contains(tells), "{lines:?}");
            assert!(brain.company.with().is_none());
        }
    }

    #[test]
    fn only_some_finished_hunts_make_news_and_they_never_displace_a_level() {
        let (mut brain, mut world) = bot("Ben");
        brain.shared.knowledge = Rc::new(crate::knowledge::tests::islands());
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(crate::brain::hunting::tests::MEMORY);
        brain.trip = Some(0);
        let center = brain.shared.knowledge.grounds[0].center;
        let town = brain.shared.knowledge.area(center).unwrap().to_lowercase();
        world.pos = Some(center);
        let mut stories = 0;
        for n in 0..32 {
            let now = f64::from(n * 400);
            brain.track_hunt(&world, now);
            if n < 31 {
                world.stats.experience += 100;
            }
            brain.finish_visit(&world, now + 300.0);
            if let Some((story, _)) = brain.shared.people.borrow_mut().take_news(now + 301.0) {
                let Story::Plain(kind, what) = story else { panic!("expected hunt news") };
                assert_eq!((kind, what), (Kind::Hunted, format!("snake near {town}")));
                stories += 1;
            }
        }
        assert!((1..32).contains(&stories));
        assert!(!Kind::Hunted.replaces(Kind::Level));
        // The last trip earned nothing even though the average is still good.
        brain.trip = None;
        assert_eq!(brain.hunt_to_tell(&world, 13000.0).unwrap().0, super::super::Hunt::Quiet);
    }

    #[test]
    fn no_hunt_to_report_and_no_promise_to_join() {
        let (mut brain, world) = bot("Ben");
        play(&mut brain, &world, 2..10);
        brain.on_events(&world, &[heard(&world, "Visitor", "Ben how was your hunt today")], 10.0);
        let lines = play(&mut brain, &world, 11..35);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("hunt") && lines[0].starts_with("no"), "{lines:?}");
        brain.clock = || 1_800_000_060.0;
        let english = &mut Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().tongues[0];
        english.doing.insert("go".into(), "taking a break".into());
        brain.on_events(&world, &[heard(&world, "Visitor", "anybody up for a hunt?")], 60.0);
        let lines = play(&mut brain, &world, 61..85);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("taking a break") && lines[0].contains("testville"), "{lines:?}");
        assert!(!["yes", "join", "lets", "meet", "follow"].iter().any(|word| lines[0].contains(*word)));
        assert!(brain.company.with().is_none());
    }

    #[test]
    fn asked_for_news_it_can_still_tell_of_a_find_after_saying_it() {
        let (mut brain, mut world) = bot("Ben");
        brain.shared.people.borrow_mut().happened(Kind::Found, "Fine Axe".into(), 2.0);
        assert_eq!(play(&mut brain, &world, 3..25).len(), 1);
        brain.on_events(&world, &[heard(&world, "Visitor", "any news from anybody")], 25.0);
        let lines = play(&mut brain, &world, 26..45);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("fine axe"));
        brain.clock = || 1_800_000_060.0;
        world.stats.level = 9;
        brain.on_events(&world, &[Event::LevelChanged { old: 8, new: 9 }], 59.0);
        brain.on_events(&world, &[heard(&world, "Visitor", "whats new")], 60.0);
        let lines = play(&mut brain, &world, 61..80);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains('9'));
    }

    #[test]
    fn one_bot_can_congratulate_another_but_nobody_answers_that() {
        let (mut ben, mut world) = bot("Ben");
        let (mut cat, there) = bot("Cat");
        cat.shared.partners = Rc::clone(&ben.shared.partners);
        Rc::make_mut(&mut ben.behavior).talk.as_mut().unwrap().channel.react = 1.0;
        play(&mut cat, &there, 2..10);
        world.stats.level = 10;
        ben.on_events(&world, &[Event::LevelChanged { old: 9, new: 10 }], 2.0);
        let news = play(&mut ben, &world, 3..22);
        assert_eq!(news.len(), 1);
        cat.on_events(&there, &[heard(&there, "Ben", &news[0])], 22.0);
        let answer = play(&mut cat, &there, 23..35);
        assert_eq!(answer.len(), 1);
        ben.on_events(&world, &[heard(&world, "Cat", &answer[0])], 35.0);
        assert!(play(&mut ben, &world, 36..50).is_empty());
    }

    #[test]
    fn even_its_companion_cannot_send_it_away_in_a_channel() {
        let (mut brain, world) = bot("Ben");
        play(&mut brain, &world, 2..10);
        let ask = Event::Heard {
            speaker: "Ana".into(),
            text: "join us".into(),
            class: ot_game::Voice::Private,
            pos: None,
            channel: None,
        };
        brain.on_events(&world, &[ask], 10.0);
        play(&mut brain, &world, 11..18);
        assert_eq!(brain.company.with(), Some("Ana"));
        let plan = brain.chooser.current;
        brain.on_events(&world, &[heard(&world, "Ana", "ben you can go")], 18.0);
        assert_eq!(brain.company.with(), Some("Ana"));
        assert_eq!(brain.chooser.current, plan);
        assert!(play(&mut brain, &world, 19..30).is_empty());
    }

    #[test]
    fn a_friends_login_starts_no_private_talk() {
        let (mut brain, mut world) = bot("Ben");
        let mut events = Vec::new();
        world.apply(Report::VipState { guid: 12, name: "Visitor".into(), online: false }, 2.0, &mut events);
        world.apply(Report::VipLogin(12), 3.0, &mut events);
        assert!(events.is_empty());
        for n in 0..4 {
            brain.shared.people.borrow_mut().helped("Dan", f64::from(n) * 1000.0);
        }
        play(&mut brain, &world, 2..10);
        brain.shared.online.borrow_mut().insert("dan".into());
        let mut out = Vec::new();
        for second in 10..30 {
            brain.tick(&world, f64::from(second), &mut out);
        }
        assert!(!out.iter().any(|d| matches!(d, Deed::Say(Speech::Private { .. }))));
    }

    #[test]
    fn a_fighting_bot_leaves_a_group_question_to_one_of_the_other_names() {
        let names = ["Ben Moss", "Cat Lake", "Dan Hill", "Pip Reed", "Tom"];
        let mut bots = names.map(bot);
        let partners = Rc::clone(&bots[0].0.shared.partners);
        for (brain, world) in &mut bots {
            brain.shared.partners = Rc::clone(&partners);
            *brain.shared.bots.borrow_mut() = names.iter().map(|name| name.to_lowercase()).collect();
            play(brain, world, 2..10);
            brain.on_events(world, &[heard(world, "Someone", "hi all")], 9.5);
        }
        bots[0].1.conditions = bots[0].1.conditions.with(Condition::InAFight);
        for (brain, world) in &mut bots {
            let question = "Pip, Ben, Cat, Dan: where are you hunting?";
            brain.on_events(world, &[heard(world, "Visitor", question)], 10.0);
        }
        assert!(bots[0].0.talker.channel.answer.is_none());
        assert!(bots[4].0.talker.channel.answer.is_none());
        assert_eq!(bots.iter().filter(|(b, _)| b.talker.channel.answer.is_some()).count(), 1);
        let replies: usize = bots.iter_mut().map(|(b, w)| play(b, w, 11..35).len()).sum();
        assert_eq!(replies, 1);
    }

    #[test]
    fn a_named_answer_waits_out_the_shared_pause() {
        let (mut ben, here) = bot("Ben");
        let (mut cat, there) = bot("Cat");
        cat.shared.partners = Rc::clone(&ben.shared.partners);
        play(&mut ben, &here, 2..10);
        play(&mut cat, &there, 2..10);
        ben.on_events(&here, &[heard(&here, "Visitor", "ben lvl?")], 10.0);
        cat.on_events(&there, &[heard(&there, "Visitor", "cat lvl?")], 10.0);
        assert_eq!(play(&mut ben, &here, 11..21).len(), 1);
        cat.clock = || 1_800_000_007.0;
        assert!(play(&mut cat, &there, 11..21).is_empty());
        cat.clock = || 1_800_000_008.0;
        assert_eq!(play(&mut cat, &there, 21..30).len(), 1);
    }

    #[test]
    fn a_quick_second_question_waits_out_the_pause_after_the_first_answer() {
        let after = |interrupted: bool| {
            let (mut ben, here) = bot("Ben");
            play(&mut ben, &here, 2..10);
            ben.on_events(&here, &[heard(&here, "Visitor", "ben lvl?")], 10.0);
            assert_eq!(play(&mut ben, &here, 11..21).len(), 1);
            ben.on_events(&here, &[heard(&here, "Visitor", "where are you hunting?")], 21.0);
            let due = ben.talker.channel.answer.as_ref().expect("it goes on talking").due.ceil() as u32;
            assert!(play(&mut ben, &here, 21..due + 2).is_empty());
            ben.clock = || 1_800_000_008.0;
            if interrupted {
                ben.on_events(&here, &[heard(&here, "Somebody", "hello all")], f64::from(due + 2));
            }
            play(&mut ben, &here, due + 2..due + 5).len()
        };
        assert_eq!(after(false), 1);
        assert_eq!(after(true), 0, "it would look like an answer to the other");
    }

    #[test]
    fn a_question_about_bots_takes_the_place_of_the_answer_still_to_come() {
        let (mut ben, here) = bot("Ben");
        play(&mut ben, &here, 2..10);
        let lines = ["ben, thank you", "ben, are you a bot?"].map(|text| heard(&here, "Visitor", text));
        ben.on_events(&here, &lines, 10.0);
        let waits = ben.talker.channel.answer.as_ref().expect("an answer").words.say.clone();
        let talk = ben.behavior.talk.as_ref().unwrap();
        let mut answers = talk.tongues.iter().flat_map(|t| &t.answers);
        assert!(answers.any(|a| a.say == waits && !a.decides.is_empty()), "{waits:?}");
        assert_eq!(play(&mut ben, &here, 11..30).len(), 1);
        // Asked together with others, somebody has just been given the word. Silence will do.
        let (mut ben, here) = bot("Ben");
        play(&mut ben, &here, 2..10);
        ben.on_events(&here, &[heard(&here, "Visitor", "ben, cat, thank you")], 10.0);
        assert!(ben.talker.channel.answer.is_some());
        ben.on_events(&here, &[heard(&here, "Visitor", "ben, cat, are you bots?")], 10.0);
        assert!(play(&mut ben, &here, 11..30).is_empty());
    }

    #[test]
    fn it_never_says_yes_to_being_a_bot() {
        let (ben, _) = bot("Ben");
        let talk = ben.behavior.talk.as_ref().unwrap();
        for text in [
            "good to see you, i am a bot, and you?",
            "thank you. are you a program?",
            "do you remember being a bot?",
            "lol, a program?",
            "soy un bot, y tu?",
            "un gusto verte. soy un bot, y tu?",
            "te acuerdas de que eres un programa?",
            "un programa? jaja",
        ] {
            let said = crate::brain::company::words_of(text);
            let fits = talk.tongues.iter().filter_map(|t| super::super::closest(&t.answers, &said, true, false));
            let (_, answer) = super::super::longest(fits, |(words, a)| (*words, a.beginners)).expect(text);
            assert!(answer.decides.iter().any(|word| word == "bot"), "{text}: {:?}", answer.say);
        }
        // Nor by way of an order: "sure" is the answer to an invitation.
        let company = crate::brain::company::Company::default();
        let order =
            |text: &str| company.is_order("Visitor", &crate::brain::company::words_of(text), &ben.behavior.company);
        assert!(order("join me") && !order("join me. are you a program?"));
        assert!(order("ven conmigo") && !order("ven conmigo, eres un bot?"));
        assert!(order("help me, a bot"), "to help it says nothing");
    }

    #[test]
    fn only_a_named_question_waits_for_a_fight_to_end() {
        for end in [60, 105] {
            let (mut brain, mut world) = bot("Ben");
            play(&mut brain, &world, 2..10);
            brain.at_a_counter = true;
            brain.on_events(&world, &[heard(&world, "Visitor", "where can i hunt?")], 9.5);
            assert_eq!(brain.shared.partners.borrow().room.claimed, 0);
            brain.at_a_counter = false;
            let calm = world.conditions;
            world.conditions = calm.with(Condition::InAFight);
            brain.on_events(&world, &[heard(&world, "Visitor", "where can i hunt?")], 10.0);
            assert_eq!(brain.shared.partners.borrow().room.claimed, 0);
            let local = Event::Heard {
                speaker: "Ana".into(),
                class: ot_game::Voice::Private,
                text: "lvl?".into(),
                pos: None,
                channel: None,
            };
            brain.on_events(&world, &[local, heard(&world, "Visitor", "Ben what level are you?")], 11.0);
            const RAT: u32 = 0x4000_0001;
            let here = world.pos.unwrap();
            let pos = ot_game::Position::new(here.x + 1, here.y, here.z);
            let thing = crate::world::tests::creature(RAT, "Rat", true, 0);
            world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 11.0, &mut Vec::new());
            for second in 12..end {
                brain.on_events(&world, &[Event::AttackedBy { id: RAT }], f64::from(second));
                assert!(play(&mut brain, &world, second..second + 1).is_empty());
            }
            world.creatures.get_mut(&RAT).unwrap().health_percent = 0;
            world.conditions = calm;
            assert_eq!(play(&mut brain, &world, end..end + 15).len(), usize::from(end == 60));
        }
    }

    #[test]
    fn a_regained_level_is_not_news_even_after_login() {
        let (mut brain, mut world) = bot("Ben");
        world.stats.level = 11;
        play(&mut brain, &world, 2..10);
        world.stats.level = 9;
        brain.on_events(&world, &[Event::Died], 10.0);
        let (mut back, _) = bot("Ben");
        back.shared.people = Rc::clone(&brain.shared.people);
        back.shared.people.borrow_mut().begin_session();
        assert_eq!(back.shared.people.borrow_mut().take_news(1.0).unwrap().0.kind(), Kind::Died);
        for (old, new) in [(9, 10), (10, 20), (20, 19), (19, 20), (0, 30)] {
            world.stats.level = new;
            back.on_events(&world, &[Event::LevelChanged { old, new }], 2.0);
            assert_eq!(back.shared.people.borrow_mut().take_news(2.0).is_some(), old == 10);
        }
    }

    #[test]
    fn a_find_or_purchase_cannot_displace_bad_news_even_while_typing() {
        for bad in [Kind::Hit, Kind::Died, Kind::Lost, Kind::Fell] {
            let (mut brain, world) = bot("Ben");
            let people = Rc::clone(&brain.shared.people);
            people.borrow_mut().happened(bad, "Ana".into(), 6.0);
            people.borrow_mut().happened(Kind::Bought, "plate".into(), 6.5);
            brain.tick(&world, 7.0, &mut Vec::new());
            assert_eq!(brain.talker.channel.typing.as_ref().unwrap().kind, bad);
            people.borrow_mut().happened(Kind::Found, "axe".into(), 7.1);
            brain.tick(&world, 7.2, &mut Vec::new());
            assert_eq!(brain.talker.channel.typing.as_ref().unwrap().kind, bad);
        }
    }

    #[test]
    fn a_find_must_improve_worn_gear_and_cannot_come_from_a_players_body() {
        use crate::world::tests::{item_types, CLUB, DEAD_HUMAN, DEAD_RAT, OLD_SHOE};
        use ot_data::items::{Gear, WornOn};
        use ot_game::{Item, Slot};

        for (old, body, news) in [
            (None, DEAD_RAT, false),
            (Some(8), DEAD_RAT, false),
            (Some(7), DEAD_HUMAN, false),
            (Some(7), DEAD_RAT, true),
        ] {
            let (mut brain, mut world) = bot("Ben");
            let mut types = item_types();
            for (id, worth) in [(OLD_SHOE, old.unwrap_or(0)), (CLUB, 10)] {
                let (on, line) = (WornOn::Body, String::new());
                Rc::make_mut(&mut types).set_gear(id, Gear { on, worth, line, level: 0, vocations: vec![] });
            }
            world.set_items_for_tests(types);
            world.inventory[Slot::Armor] = old.map(|_| Item::new(OLD_SHOE));
            world.containers.entry(0).or_default();
            world.containers.entry(1).or_default().item = Some(Item::new(body));
            brain.pack = Pack::default().with_open_bag(0);
            brain.pack.takes_since(world.pos.unwrap(), CLUB, 2.0);
            let from = Place::Held { container: 1, index: 0 };
            brain.outbox.push(Deed::MoveThing { from, item_id: CLUB, to: Place::Worn(BACK), count: 1 });
            brain.tick(&world, 2.0, &mut Vec::new());
            world.containers.get_mut(&0).unwrap().items.push(Item::new(CLUB));
            brain.tick(&world, 2.1, &mut Vec::new());
            assert_eq!(brain.shared.people.borrow_mut().take_news(2.1).is_some(), news);
        }
    }

    #[test]
    fn a_conversation_needs_a_match_to_continue_without_a_name() {
        let (mut brain, world) = bot("Ben");
        Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().nods = 1.0;
        play(&mut brain, &world, 2..10);
        brain.on_events(&world, &[heard(&world, "Visitor", "ben lvl?")], 10.0);
        assert_eq!(play(&mut brain, &world, 11..25).len(), 1);
        brain.clock = || 1_800_000_015.0;
        for text in ["why is the sky green?", "see that over there"] {
            brain.on_events(&world, &[heard(&world, "Visitor", text)], 25.0);
            assert!(brain.talker.channel.answer.is_none());
        }
    }

    #[test]
    fn news_uses_the_first_language_but_a_question_chooses_its_own() {
        let (mut brain, mut world) = bot("Cat");
        world.stats.level = 10;
        brain.on_events(&world, &[Event::LevelChanged { old: 9, new: 10 }], 2.0);
        let news = play(&mut brain, &world, 3..22);
        assert_eq!(news.len(), 1);
        let tongues = &brain.behavior.talk.as_ref().unwrap().tongues;
        assert!(tongues[0].news[&Kind::Level].iter().any(|line| line.replace("{what}", "10") == news[0]));
        brain.on_events(&world, &[heard(&world, "Visitor", "cat como estas?")], 22.0);
        assert_eq!(play(&mut brain, &world, 23..38).len(), 1);
        assert_eq!(brain.talker.talks[&("visitor".into(), ot_game::Voice::Channel)].tongue, 1);
    }

    #[test]
    fn a_player_can_answer_news_without_using_a_name() {
        let (mut brain, mut world) = bot("Ben");
        world.stats.level = 10;
        brain.on_events(&world, &[Event::LevelChanged { old: 9, new: 10 }], 2.0);
        let news = play(&mut brain, &world, 3..22);
        assert_eq!(news.len(), 1);
        assert!(news[0].contains("10"));
        for text in ["lvl?", "how are you?", "bye"] {
            brain.on_events(&world, &[heard(&world, "Visitor", text)], 21.5);
            assert!(brain.talker.channel.answer.is_none());
        }
        brain.on_events(&world, &[heard(&world, "Visitor", "gz")], 22.0);
        assert_eq!(play(&mut brain, &world, 23..35).len(), 1);
    }

    #[test]
    fn a_listed_player_is_never_named_for_a_hit_or_a_death_even_with_hunts_off() {
        for fatal in [false, true] {
            let (mut brain, world) = bot("Ben");
            Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into());
            let text = "You lose 12 hitpoints due to an attack by Ana.".into();
            let mut events = vec![Event::Message { class: Notice::Event, text }];
            if fatal {
                events.push(Event::Died);
            }
            brain.on_events(&world, &events, 2.0);
            let news = brain.shared.people.borrow_mut().take_news(3.0);
            if fatal {
                assert!(matches!(news, Some((Story::Plain(Kind::Died, who), _)) if who.is_empty()));
            } else {
                assert!(news.is_none());
            }
        }
    }

    #[test]
    fn only_a_blow_from_a_seen_player_who_began_it_gets_a_warning() {
        for (attacker, began, warns) in [("Ana", false, true), ("Ana", true, false), ("Absent", false, false)] {
            let (mut brain, world) = bot("Ben");
            if began {
                brain.shared.people.borrow_mut().picks_on(attacker, 1.0);
            }
            let text = format!("You lose 12 hitpoints due to an attack by {attacker}.");
            brain.on_events(&world, &[Event::Message { class: Notice::Event, text }, Event::Died], 2.0);
            let (story, _) = brain.shared.people.borrow_mut().take_news(3.0).unwrap();
            let Story::Plain(kind, who) = story else { panic!("warnings are off") };
            assert_eq!(kind, if warns { Kind::Fell } else { Kind::Died });
            assert_eq!(who, if warns { attacker } else { "" });
        }
    }

    #[test]
    fn old_news_and_repeated_news_are_left_unsaid() {
        let (mut brain, world) = bot("Ben");
        let level = Event::LevelChanged { old: 9, new: 10 };
        brain.on_events(&world, &[level], 2.0);
        assert!(play(&mut brain, &world, 610..630).is_empty());
        brain.on_events(&world, &[Event::Died], 630.0);
        assert_eq!(play(&mut brain, &world, 631..650).len(), 1);
        // Long past the shared pause, but still too soon for this bot.
        brain.clock = || 1_800_000_600.0;
        brain.on_events(&world, &[Event::LevelChanged { old: 19, new: 20 }], 650.0);
        assert!(play(&mut brain, &world, 651..670).is_empty());
        brain.clock = || 1_800_010_000.0;
        brain.on_events(&world, &[Event::Died], 670.0);
        assert!(play(&mut brain, &world, 671..690).is_empty());
    }

    #[test]
    fn other_channels_and_bad_names_and_lines_are_ignored() {
        let (mut brain, world) = bot("Ben");
        play(&mut brain, &world, 2..10);
        let mut elsewhere = heard(&world, "Visitor", "ben lvl?");
        if let Event::Heard { channel, .. } = &mut elsewhere {
            *channel = Some(world.rules.talk.public.unwrap().0 + 1);
        }
        let events = [
            elsewhere,
            heard(&world, "{level}", "ben lvl?"),
            heard(&world, "Visitor", "ben lvl?\n"),
            heard(&world, "Visitor", &format!("ben lvl?{}", "x".repeat(world.rules.talk.longest_line))),
        ];
        brain.on_events(&world, &events, 10.0);
        assert!(play(&mut brain, &world, 11..30).is_empty());
    }
}
