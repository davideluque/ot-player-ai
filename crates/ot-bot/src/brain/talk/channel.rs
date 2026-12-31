//! One public channel. The bots share a clock here, even across logins.

use super::{Pending, Scene, Talker};
use crate::brain::pack::{Pack, PackDefs, BACK};
use crate::brain::temperament::People;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::World;
use ot_game::{Deed, Place, Speech};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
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
    Hit,
    Found,
    Bought,
    Cheers,
    Ouch,
}

impl Kind {
    pub(in crate::brain) fn replaces(self, old: Self) -> bool {
        self.topic() != Self::Found || !matches!(old.topic(), Self::Died | Self::Hit)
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

fn name_ok(name: &str) -> bool {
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
    answer_at: u64,
    /// Who spoke last, and to whom. A new story has no addressee.
    last: Option<(String, Option<String>, u64)>,
    /// Only a story we actually sent can get a short answer from another bot.
    echo: Option<(String, Kind)>,
    told: HashMap<String, (Kind, u64)>,
    subjects: HashMap<String, u64>,
    pub(super) claimed: u64,
}

impl Room {
    pub(super) fn heard(&mut self, player: &str, clock: u64, quiet: u64) {
        if clock < self.quiet_at && self.player != player {
            // Two people talking. Leave them to it unless asked by name.
            self.claimed = self.claimed.max(clock + quiet);
            self.last = None;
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

    fn may_begin(&self, scene: &Scene, me: &str, kind: Kind, subject: &str) -> bool {
        let clock = scene.clock;
        let next = if kind.topic() == Kind::Cheers { self.answer_at } else { self.next };
        if clock < self.quiet_at.max(next) {
            return false;
        }
        !self.told.get(me).is_some_and(|(last, until)| *last == kind.topic() || clock < *until)
            && self.subjects.get(subject).is_none_or(|until| clock >= *until)
    }
}

struct Typing {
    kind: Kind,
    what: String,
    text: String,
    due: f64,
    expires: f64,
}

#[derive(Default)]
pub(super) struct Channel {
    pub(super) joined: bool,
    find: Option<(u16, f64)>,
    pub(super) answer: Option<Pending>,
    typing: Option<Typing>,
}

impl Channel {
    pub(super) fn forget_pending(&mut self) {
        self.answer = None;
        self.typing = None;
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
                    Place::Held { container, .. } if pack.is_taking() => {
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
                self.type_news(scene, kind, String::new(), scene.now + super::STILL_TALKING_SECONDS, rng);
            }
        }
    }

    fn type_news(&mut self, scene: &Scene, kind: Kind, what: String, expires: f64, rng: &mut Rng) {
        let known = match kind {
            Kind::Level => what.parse::<u16>().is_ok(),
            Kind::Died | Kind::Cheers | Kind::Ouch => true,
            _ => name_ok(&what),
        };
        if !known || self.channel.typing.as_ref().is_some_and(|line| !kind.replaces(line.kind)) {
            return;
        }
        let Some(lines) = scene.defs.tongues.first().and_then(|t| t.news.get(&kind)) else { return };
        let Some(line) = rng.pick(lines) else { return };
        if what.is_empty() && line.contains("{what}") {
            return;
        }
        let text = line.replace("{what}", &what.to_lowercase());
        let (low, high) = scene.defs.delay;
        let due = scene.now + rng.range(low, high) + Voice::typing_seconds(&text, rng);
        self.channel.typing = Some(Typing { kind, what, text, due, expires });
    }

    /// Called only on a quiet turn, just before Voice sends the line.
    pub(in crate::brain) fn speak(
        &mut self,
        scene: &Scene,
        news: Option<(Kind, String, f64)>,
        voice: &mut Voice,
        rng: &mut Rng,
    ) {
        let Some((id, _)) = scene.world.rules.talk.public else { return };
        let Some(me) = scene.world.me().map(|c| c.name.as_str()) else { return };
        let (now, clock, limits) = (scene.now, scene.clock, &scene.defs.channel);
        let mut partners = scene.partners.borrow_mut();
        let room = &mut partners.room;
        if let Some((kind, what, age)) = news {
            let expires = now + limits.fresh_seconds as f64 - age;
            if expires > now && room.may_begin(scene, me, kind, &what.to_lowercase()) {
                self.type_news(scene, kind, what, expires, rng);
            }
        }
        if !voice.can_say_now(now) || self.channel.answer.as_ref().is_some_and(|answer| now < answer.due) {
            return;
        }
        if let Some(answer) = self.channel.answer.take() {
            if now > answer.expires || clock < room.answer_at || (answer.public_help && clock < room.next) {
                return;
            }
            let speech = Speech::Channel { channel: id, text: answer.text };
            if voice.answering(answer.reply, |v| v.say_typed(speech, now)) {
                let to = answer.to.to_lowercase();
                if let Some(talk) = self.talks.get_mut(&(to.clone(), ot_game::Voice::Channel)) {
                    talk.answers += 1;
                }
                room.last = Some((me.into(), Some(to), clock));
                room.echo = None;
                room.answer_at = clock + limits.answer_seconds;
                room.next = room.next.max(clock + limits.gap_seconds);
            }
            return;
        }
        let Some(line) = self.channel.typing.take_if(|line| now >= line.due) else { return };
        let kind = line.kind;
        let subject = line.what.to_lowercase();
        if now > line.expires || now - line.due > super::TOO_LATE_SECONDS || !room.may_begin(scene, me, kind, &subject)
        {
            return;
        }
        let speech = Speech::Channel { channel: id, text: line.text.clone() };
        if !voice.say_typed(speech, now) {
            return;
        }
        let pause = limits.between_minutes as f64 * 60.0 / (0.5 + scene.social);
        room.told.insert(me.into(), (kind.topic(), clock + pause.ceil() as u64));
        room.subjects.retain(|_, until| clock < *until);
        if !subject.is_empty() {
            room.subjects.insert(subject, clock + limits.fresh_seconds.max(limits.gap_seconds));
        }
        let reaction = match kind.topic() {
            Kind::Died => Some(Kind::Ouch),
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

    fn bot(name: &str) -> (Brain, World) {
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

    fn heard(world: &World, speaker: &str, text: &str) -> Event {
        Event::Heard {
            speaker: speaker.into(),
            text: text.into(),
            class: ot_game::Voice::Channel,
            pos: None,
            channel: Some(world.rules.talk.public.unwrap().0),
        }
    }

    fn play(brain: &mut Brain, world: &World, seconds: std::ops::Range<u32>) -> Vec<String> {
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
    fn a_fight_or_a_player_speaking_while_it_types_stops_the_news() {
        for fight in [false, true] {
            let (mut brain, mut world) = bot("Ben");
            play(&mut brain, &world, 2..10);
            world.stats.level = 10;
            brain.on_events(&world, &[Event::LevelChanged { old: 9, new: 10 }], 10.0);
            brain.tick(&world, 10.0, &mut Vec::new());
            assert!(brain.talker.channel.typing.is_some());
            if fight {
                world.conditions = world.conditions.with(Condition::InAFight);
            } else {
                brain.on_events(&world, &[heard(&world, "Visitor", "hi everyone")], 10.1);
            }
            assert!(play(&mut brain, &world, 11..40).is_empty());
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
    fn three_names_in_one_question_never_get_a_chorus() {
        let names = ["Ben Moss", "Cat Lake", "Dan Hill"];
        let mut bots = names.map(bot);
        let partners = Rc::clone(&bots[0].0.shared.partners);
        for (brain, world) in &mut bots {
            brain.shared.partners = Rc::clone(&partners);
            *brain.shared.bots.borrow_mut() = names.iter().map(|name| name.to_lowercase()).collect();
            play(brain, world, 2..10);
            brain.on_events(world, &[heard(world, "Visitor", "ben cat dan what do you think?")], 10.0);
        }
        assert!(bots.iter().filter(|(b, _)| b.talker.channel.answer.is_some()).count() <= 1);
        let replies: usize = bots.iter_mut().map(|(b, w)| play(b, w, 11..35).len()).sum();
        assert!(replies <= 1);
    }

    #[test]
    fn even_named_answers_share_a_pause_and_do_not_queue() {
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
        assert!(play(&mut cat, &there, 21..30).is_empty());
        cat.on_events(&there, &[heard(&there, "Visitor", "cat lvl?")], 30.0);
        assert_eq!(play(&mut cat, &there, 31..45).len(), 1);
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
            brain.on_events(&world, &[heard(&world, "Visitor", "ben lvl?")], 11.0);
            assert!(play(&mut brain, &world, 12..end).is_empty());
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
        assert_eq!(back.shared.people.borrow_mut().take_news(1.0).unwrap().0, Kind::Died);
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
            people.borrow_mut().happened(bad, "Ana".into(), 2.0);
            people.borrow_mut().happened(Kind::Bought, "plate".into(), 3.0);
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
    fn only_a_blow_from_a_seen_player_who_began_it_gets_a_warning() {
        for (attacker, began, warns) in [("Ana", false, true), ("Ana", true, false), ("Absent", false, false)] {
            let (mut brain, world) = bot("Ben");
            if began {
                brain.shared.people.borrow_mut().picks_on(attacker, 1.0);
            }
            let text = format!("You lose 12 hitpoints due to an attack by {attacker}.");
            brain.on_events(&world, &[Event::Message { class: Notice::Event, text }, Event::Died], 2.0);
            let (kind, who, _) = brain.shared.people.borrow_mut().take_news(3.0).unwrap();
            assert_eq!(kind, if warns { Kind::Fell } else { Kind::Died });
            assert_eq!(who, if warns { attacker } else { "" });
        }
    }

    #[test]
    fn old_news_and_repeated_news_are_left_unsaid() {
        let (mut brain, world) = bot("Ben");
        let level = Event::LevelChanged { old: 9, new: 10 };
        brain.on_events(&world, &[level], 2.0);
        assert!(play(&mut brain, &world, 300..320).is_empty());
        brain.on_events(&world, &[Event::Died], 320.0);
        assert_eq!(play(&mut brain, &world, 321..340).len(), 1);
        // Long past the shared pause, but still too soon for this bot.
        brain.clock = || 1_800_000_600.0;
        brain.on_events(&world, &[Event::LevelChanged { old: 19, new: 20 }], 340.0);
        assert!(play(&mut brain, &world, 341..360).is_empty());
        brain.clock = || 1_800_010_000.0;
        brain.on_events(&world, &[Event::Died], 360.0);
        assert!(play(&mut brain, &world, 361..380).is_empty());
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
