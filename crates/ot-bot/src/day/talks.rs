//! A hearing follows a reply through thinking, typing and the voice queue.
//! Only the sums go to disk. A bot can reconsider or drop a line at any stage.

use super::{Book, Day, DAY, HOUR};
use crate::brain::{reactions::ReactionDef, talk::Answer};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

const WINDOW: u64 = 15;
const PLAYERS: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Outcome {
    Answered,
    Grudge,
    Busy,
    Elsewhere,
    Unknown,
    AskedBack,
    Enough,
    Late,
    Silent,
    Order,
}

const REASONS: [(Outcome, &str); 9] = [
    (Outcome::Grudge, "grudge"),
    (Outcome::Busy, "busy answering something else"),
    (Outcome::Elsewhere, "meant for somebody else"),
    (Outcome::Unknown, "not understood"),
    (Outcome::AskedBack, "asked back"),
    (Outcome::Enough, "talked enough"),
    (Outcome::Late, "too late"),
    (Outcome::Silent, "silent by character"),
    (Outcome::Order, "order or request without a reply"),
];

#[derive(Clone, Copy, Debug)]
struct ResultOfLine {
    outcome: Outcome,
    after: Option<f64>,
}

/// A copy stays with each possible answer. Only Voice can confirm it went out.
#[derive(Clone, Debug)]
pub(crate) struct Reply {
    heard: f64,
    asked_back: bool,
    result: Rc<Cell<ResultOfLine>>,
}

impl Reply {
    pub(crate) fn missed(&self, reason: Outcome) {
        if self.result.get().after.is_none() {
            self.result.set(ResultOfLine { outcome: reason, after: None });
        }
    }

    pub(crate) fn sent(&self, now: f64) {
        if self.result.get().after.is_none() {
            let outcome = if self.asked_back { Outcome::AskedBack } else { Outcome::Answered };
            self.result.set(ResultOfLine { outcome, after: Some(now - self.heard) });
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Line {
    player: String,
    public: Option<u64>,
    direct: bool,
    topic: Option<String>,
    reply: Reply,
}

impl Line {
    pub(crate) fn new(player: &str, public: Option<u64>, direct: bool, now: f64) -> Self {
        Self {
            player: super::player(player, false),
            public,
            direct,
            topic: None,
            reply: Reply {
                heard: now,
                asked_back: false,
                result: Rc::new(Cell::new(ResultOfLine { outcome: Outcome::Unknown, after: None })),
            },
        }
    }

    pub(crate) fn greeting(&mut self, def: &ReactionDef) {
        self.topic.get_or_insert_with(|| def.name.clone());
        self.reason(Outcome::Silent);
    }

    pub(crate) fn matched(&mut self, answer: &Answer) {
        self.topic = answer.name.as_ref().or_else(|| answer.hear.first()).cloned();
    }

    pub(crate) fn reason(&self, reason: Outcome) {
        self.reply.missed(reason);
    }

    pub(crate) fn link(&self) -> Reply {
        self.reply.clone()
    }

    pub(crate) fn expecting(&self, asked_back: bool) -> Reply {
        self.reason(Outcome::Late);
        Reply { asked_back, ..self.reply.clone() }
    }

    fn waiting(&self) -> bool {
        // Once the last handler or queued answer drops its copy, the
        // hearing alone owns this result. No more replies can follow.
        self.reply.result.get().after.is_none() && Rc::strong_count(&self.reply.result) > 1
    }
}

struct Listener {
    bot: String,
    at: u64,
    line: Line,
}

/// Several listeners may have heard one public line. Two deliveries to
/// the same bot are always two lines, even in the same second.
pub(super) struct Exchange {
    at: u64,
    listeners: Vec<Listener>,
}

impl Exchange {
    fn accepts(&self, now: u64, bot: &str, line: &Line) -> bool {
        let first = &self.listeners[0].line;
        now.abs_diff(self.at) <= crate::brain::talk::SAME_QUESTION_SECONDS
            && first.player == line.player
            && first.public == line.public
            && self.listeners.iter().all(|other| other.bot != bot)
    }

    fn count(&self, book: &mut Book, now: u64) {
        // Charge the part in which the speaker was heard, even across a
        // write or an hour boundary. It may already have aged out.
        let Some(parts) = book.hours.get_mut(&(self.at - self.at % HOUR)) else { return };
        let Some(part) = parts.iter_mut().find(|p| p.through >= self.at) else { return };
        let talks = &mut part.talks;
        let mut direct = false;
        let mut answered = false;
        let elapsed = now.saturating_sub(self.at);
        for listener in &self.listeners {
            let line = &listener.line;
            direct |= line.direct;
            let lag = listener.at.saturating_sub(self.at) as f64;
            answered |= line.reply.result.get().after.is_some_and(|delay| lag + delay <= WINDOW as f64);
            // Do not report a bot still typing at the time of a write as late.
            if elapsed >= WINDOW || !line.waiting() {
                talks.note(line);
            }
        }
        if direct && !answered && elapsed >= WINDOW {
            talks.unanswered = talks.unanswered.saturating_add(1);
        }
    }
}

impl Day {
    pub(super) fn heard(&mut self, now: u64, bot: &str, line: Line) {
        let listener = Listener { bot: bot.into(), at: now, line };
        if listener.line.public.is_some() {
            if let Some(same) = self.exchanges.iter_mut().find(|e| e.accepts(now, bot, &listener.line)) {
                same.listeners.push(listener);
                return;
            }
        }
        self.sums(now);
        self.exchanges.push(Exchange { at: now, listeners: vec![listener] });
    }

    pub(super) fn settle(&mut self, now: u64) {
        self.exchanges.retain(|exchange| {
            let age = now.saturating_sub(exchange.at);
            if age <= WINDOW || (age < DAY && exchange.listeners.iter().any(|l| l.line.waiting())) {
                return true;
            }
            exchange.count(&mut self.book, now);
            false
        });
    }

    // Include recent hearings in the snapshot without closing their windows
    // in the running process or saving any individual exchange.
    pub(super) fn snapshot(&self, now: u64) -> Book {
        let mut book = self.book.clone();
        for exchange in &self.exchanges {
            exchange.count(&mut book, now);
        }
        book
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Player {
    heard: u64,
    answered: u64,
}

impl Player {
    fn add(&mut self, other: &Self) {
        self.heard = self.heard.saturating_add(other.heard);
        self.answered = self.answered.saturating_add(other.answered);
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Talks {
    unanswered: u64,
    outcomes: BTreeMap<Outcome, u64>,
    topics: BTreeMap<String, u64>,
    players: BTreeMap<String, Player>,
    others: u64,
}

fn add<K: Ord>(counts: &mut BTreeMap<K, u64>, key: K, n: u64) {
    let count = counts.entry(key).or_default();
    *count = count.saturating_add(n);
}

impl Talks {
    pub(super) fn valid(&self) -> bool {
        self.players.len() <= PLAYERS
    }

    fn note(&mut self, line: &Line) {
        let outcome = line.reply.result.get().outcome;
        add(&mut self.outcomes, outcome, 1);
        if let Some(topic) = &line.topic {
            add(&mut self.topics, topic.clone(), 1);
        }
        if self.players.len() < PLAYERS || self.players.contains_key(&line.player) {
            let answered = u64::from(matches!(outcome, Outcome::Answered | Outcome::AskedBack));
            self.players.entry(line.player.clone()).or_default().add(&Player { heard: 1, answered });
        } else {
            self.others = self.others.saturating_add(1);
        }
    }

    pub(super) fn add(&mut self, part: &Self) {
        self.unanswered = self.unanswered.saturating_add(part.unanswered);
        self.others = self.others.saturating_add(part.others);
        for (&outcome, &n) in &part.outcomes {
            add(&mut self.outcomes, outcome, n);
        }
        for (topic, &n) in &part.topics {
            add(&mut self.topics, topic.clone(), n);
        }
        for (name, counts) in &part.players {
            self.players.entry(name.clone()).or_default().add(counts);
        }
    }

    pub(super) fn write(&self, line: &mut impl FnMut(String) -> bool) {
        let count = |outcome| self.outcomes.get(&outcome).copied().unwrap_or_default();
        let heard = self.outcomes.values().copied().fold(0u64, u64::saturating_add);
        let answered = count(Outcome::Answered).saturating_add(count(Outcome::AskedBack));
        line("TALKS WITH PLAYERS".into());
        line(format!("Directed lines no bot answered within {WINDOW} seconds  {}", self.unanswered));
        line(format!("Per bot  heard {heard}  answered {answered}  no reply {}", heard.saturating_sub(answered)));
        for (reason, label) in REASONS {
            line(format!("{label} {}", count(reason)));
        }
        let mut topics: Vec<_> = self.topics.iter().collect();
        topics.sort_by_key(|(_, &n)| std::cmp::Reverse(n));
        for (topic, n) in topics.into_iter().take(10) {
            line(format!("topic {} {n}", super::plain(topic, 60)));
        }
        let mut players: Vec<_> = self.players.iter().collect();
        players.sort_by_key(|(_, counts)| std::cmp::Reverse(counts.heard));
        for (player, counts) in players.iter().take(10) {
            line(format!("player {player}  heard {}  answered {}", counts.heard, counts.answered));
        }
        let others = players.iter().skip(10).fold(self.others, |n, (_, counts)| n.saturating_add(counts.heard));
        if others != 0 {
            line(format!("Other hearings {others}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::day::{Fact, Run};
    use crate::world::{
        tests::{creature, world},
        Event,
    };
    use ot_game::{Position, Report, Voice};

    const RUN: Run = Run { version: "test", started: 0, health_page: false };

    #[test]
    fn one_directed_line_two_listeners_one_window_even_over_an_hour_boundary() {
        for delay in [Some(15.0), Some(15.1), None] {
            let mut day = Day::default();
            let at = HOUR - 1;
            let heard = |me: &str, other: &str| {
                let mut world = world();
                world.creatures.get_mut(&world.player_id).unwrap().name = me.into();
                let pos = Position::new(101, 100, 7);
                for (id, player, pos) in [(20, "Ana", pos), (21, other, Position::new(102, 100, 7))] {
                    let thing = creature(id, player, true, 0);
                    world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
                }
                let event = Event::Heard {
                    speaker: "Ana".into(),
                    class: Voice::Say,
                    text: "One, unprintablesentinel?".into(),
                    pos: Some(pos),
                    channel: None,
                };
                let bots = ["one".into(), "two".into()].into();
                crate::brain::talk::listen(&[event], &world, &bots, 5, 0.0).remove(&0).unwrap()
            };
            let one = heard("One", "Two");
            let two = heard("Two", "One");
            assert!(one.direct && !two.direct);
            let reply = two.expecting(false);
            day.record(at, "One", None, Fact::Talk(one));
            day.record(at + 1, "Two", None, Fact::Talk(two));
            assert_eq!(day.exchanges.len(), 1);
            let early = day.snapshot(at + 14);
            assert_eq!(early.hours[&0][0].talks.unanswered, 0);
            if let Some(after) = delay {
                reply.sent(after - 1.0);
            }
            drop(reply);
            day.count(at + 16, &[]);
            day.count(at + 30, &[]);
            assert!(day.exchanges.is_empty());
            let talks = &day.book.hours[&0][0].talks;
            assert_eq!(talks.players["\"Ana\""].heard, 2);
            assert_eq!(talks.players["\"Ana\""].answered, u64::from(delay.is_some()));
            assert_eq!(talks.unanswered, u64::from(delay != Some(15.0)));
            let report = day.book.text(&RUN, at + 30, None);
            assert!(!report.contains("unprint") && !serde_json::to_string(&day.book).unwrap().contains("unprint"));
            let (_, after) = report.split_once("TALKS WITH PLAYERS\n").unwrap();
            assert!(
                after.starts_with(&format!("Directed lines no bot answered within 15 seconds  {}\n", talks.unanswered))
            );
            assert!(after.contains("BY HOUR UTC"));
            assert!(day.book.text(&RUN, at + DAY + 1, None).contains("heard 0  answered 0"));
        }
    }

    #[test]
    fn repeats_are_distinct_and_a_crowd_alone_is_not_an_address() {
        let mut day = Day::default();
        for bot in ["One", "One", "Two", "Two"] {
            day.record(100, bot, None, Fact::Talk(Line::new("Ana", Some(1), true, 0.0)));
        }
        for bot in ["One", "Two"] {
            day.record(100, bot, None, Fact::Talk(Line::new("Ana", Some(2), false, 0.0)));
            day.record(100, bot, None, Fact::Talk(Line::new("Ana", None, true, 0.0)));
        }
        day.count(116, &[]);
        let talks = &day.book.hours[&0][0].talks;
        assert_eq!(talks.unanswered, 4);
        assert_eq!(talks.players["\"Ana\""].heard, 8);
    }

    fn visitor(n: u8) -> String {
        format!("Player {}{}", char::from(b'A' + n / 26), char::from(b'A' + n % 26))
    }

    #[test]
    fn only_counts_and_names_survive_a_write_and_the_player_limit_is_per_part() {
        let mut day = Day::default();
        let world = world();
        for i in 0..45 {
            let event = Event::Heard {
                speaker: visitor(i),
                class: Voice::Private,
                text: "unprintablesentinel more private words".into(),
                pos: None,
                channel: None,
            };
            let lines = crate::brain::talk::listen(&[event], &world, &Default::default(), 5, 0.0);
            day.record(100, "One", None, Fact::Talk(lines.into_values().next().unwrap()));
        }
        day.count(116, &[]);
        day.record(HOUR, "One", None, Fact::Talk(Line::new(&visitor(44), None, true, 0.0)));
        let book = day.snapshot(HOUR + 16);
        let saved = serde_json::to_string(&book).unwrap();
        let book: Book = serde_json::from_str(&saved).unwrap();
        let report = book.text(&RUN, HOUR + 16, None);
        for output in [&report, &saved] {
            assert!(!output.contains("unprint") && !output.contains("private words"));
        }
        let first = &book.hours[&0][0].talks;
        let last = super::super::player(&visitor(44), false);
        assert_eq!(first.players.len(), 40);
        assert_eq!(first.others, 5);
        assert!(!first.players.contains_key(&last));
        assert_eq!(book.hours[&HOUR][0].talks.players[&last].heard, 1);
        assert!(report.contains("heard 46  answered 0"));
        assert_eq!(report.lines().filter(|l| l.starts_with("player ")).count(), 10);
        assert!(report.contains("Other hearings 36"));
    }
}
