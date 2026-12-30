//! A hearing follows a reply through thinking, typing and the voice queue.
//! Only the sums go to disk. A bot can reconsider or drop a line at any stage.

use super::{Book, Day, HOUR};
use crate::brain::{reactions::ReactionDef, talk::Answer};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

const WINDOW: u64 = 15;
/// An answer still planned after this many seconds is not waited for any more. The longest
/// a bot puts one off is a minute and a half.
const LONGEST_WAIT: u64 = 600;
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
    (Outcome::AskedBack, "asked back, or only a word"),
    (Outcome::Enough, "talked enough"),
    (Outcome::Late, "answer planned but not said"),
    (Outcome::Silent, "chose not to answer"),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Address {
    Unclear,
    Bot,
    // A reply to a hello or words at an NPC's counter. Another bot
    // overhearing the same line cannot turn it into a new question.
    NoReply,
}

#[derive(Clone, Debug)]
pub(crate) struct Line {
    player: String,
    public: Option<u64>,
    address: Address,
    topic: Option<String>,
    reply: Reply,
}

impl Line {
    pub(crate) fn new(player: &str, public: Option<u64>, direct: bool, now: f64) -> Self {
        Self {
            player: super::player(player, false),
            public,
            address: if direct { Address::Bot } else { Address::Unclear },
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
        self.topic = answer.hear.first().cloned();
    }

    pub(crate) fn request(&mut self, topic: &'static str) {
        self.topic = Some(topic.into());
        self.reason(Outcome::Order);
    }

    pub(crate) fn no_reply_expected(&mut self) {
        self.address = Address::NoReply;
    }

    pub(crate) fn in_conversation(&mut self) {
        if self.address == Address::Unclear {
            self.address = Address::Bot;
        }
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
        let elapsed = now.saturating_sub(self.at);
        let mut on_time = false;
        let mut answered = false;
        for listener in &self.listeners {
            let line = &listener.line;
            let result = line.reply.result.get();
            if let Some(delay) = result.after {
                answered = true;
                let lag = listener.at.saturating_sub(self.at) as f64;
                on_time |= lag + delay <= WINDOW as f64;
            }
            // Do not report a bot still typing at the time of a write as late.
            if elapsed >= WINDOW || !line.waiting() {
                add(&mut talks.outcomes, result.outcome, 1);
            }
        }

        let heard = |address| self.listeners.iter().any(|l| l.line.address == address);
        // A bot that answered took the line as meant for it.
        let direct = (heard(Address::Bot) || answered) && !heard(Address::NoReply);
        let lines = &mut talks.lines;
        if direct && !on_time && elapsed >= WINDOW {
            lines.unanswered = lines.unanswered.saturating_add(1);
        }
        // Listeners can know different topics. Prefer the one addressed,
        // then the one that spoke, and count just one topic for the line.
        let topic = self
            .listeners
            .iter()
            .map(|l| &l.line)
            .filter(|l| l.topic.is_some())
            .max_by_key(|l| (l.address == Address::Bot, l.reply.result.get().after.is_some()))
            .and_then(|l| l.topic.as_ref());
        if let Some(topic) = topic.filter(|_| direct) {
            add(&mut lines.topics, topic.clone(), 1);
        }
        lines.note(&self.listeners[0].line.player, direct, answered);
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
            if age <= WINDOW || (age < LONGEST_WAIT && exchange.listeners.iter().any(|l| l.line.waiting())) {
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
    lines: u64,
    directed: u64,
    answered: u64,
}

impl Player {
    fn add(&mut self, other: &Self) {
        self.lines = self.lines.saturating_add(other.lines);
        self.directed = self.directed.saturating_add(other.directed);
        self.answered = self.answered.saturating_add(other.answered);
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Talks {
    outcomes: BTreeMap<Outcome, u64>,
    // Once per line, however many bots heard it. The outcomes are per bot.
    lines: Lines,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Lines {
    directed: u64,
    unanswered: u64,
    topics: BTreeMap<String, u64>,
    players: BTreeMap<String, Player>,
    others: u64,
}

fn add<K: Ord>(counts: &mut BTreeMap<K, u64>, key: K, n: u64) {
    let count = counts.entry(key).or_default();
    *count = count.saturating_add(n);
}

impl Lines {
    fn note(&mut self, player: &str, direct: bool, answered: bool) {
        let counts = Player { lines: 1, directed: u64::from(direct), answered: u64::from(answered) };
        self.directed = self.directed.saturating_add(counts.directed);
        if self.players.len() < PLAYERS || self.players.contains_key(player) {
            self.players.entry(player.into()).or_default().add(&counts);
        } else {
            self.others = self.others.saturating_add(1);
        }
    }
}

impl Talks {
    pub(super) fn valid(&self) -> bool {
        self.lines.players.len() <= PLAYERS
    }

    pub(super) fn add(&mut self, part: &Self) {
        for (&outcome, &n) in &part.outcomes {
            add(&mut self.outcomes, outcome, n);
        }
        let (sum, part) = (&mut self.lines, &part.lines);
        sum.directed = sum.directed.saturating_add(part.directed);
        sum.unanswered = sum.unanswered.saturating_add(part.unanswered);
        sum.others = sum.others.saturating_add(part.others);
        for (topic, &n) in &part.topics {
            add(&mut sum.topics, topic.clone(), n);
        }
        for (name, counts) in &part.players {
            sum.players.entry(name.clone()).or_default().add(counts);
        }
    }

    pub(super) fn write(&self, line: &mut impl FnMut(String) -> bool) {
        let count = |outcome| self.outcomes.get(&outcome).copied().unwrap_or_default();
        let heard = self.outcomes.values().copied().fold(0u64, u64::saturating_add);
        let answered = count(Outcome::Answered).saturating_add(count(Outcome::AskedBack));
        line("TALKS WITH PLAYERS".into());
        line(format!(
            "Lines meant for a bot {}  no bot answered within {WINDOW} seconds {}",
            self.lines.directed, self.lines.unanswered
        ));
        line(format!(
            "Outcomes per bot  heard {heard}  answered {answered}  no reply {}",
            heard.saturating_sub(answered)
        ));
        for (reason, label) in REASONS {
            line(format!("{label} {}", count(reason)));
        }
        let mut topics: Vec<_> = self.lines.topics.iter().collect();
        topics.sort_by_key(|(_, &n)| std::cmp::Reverse(n));
        for (topic, n) in topics.into_iter().take(10) {
            line(format!("topic {} {n}", super::plain(topic, 60)));
        }
        let mut players: Vec<_> = self.lines.players.iter().collect();
        players.sort_by_key(|(_, counts)| std::cmp::Reverse((counts.directed, counts.lines)));
        for (player, counts) in players.iter().take(10) {
            line(format!(
                "player {player}  lines {}  meant for a bot {}  answered {}",
                counts.lines, counts.directed, counts.answered
            ));
        }
        let others = players.iter().skip(10).fold(self.lines.others, |n, (_, counts)| n.saturating_add(counts.lines));
        if others != 0 {
            line(format!("Other lines {others}"));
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
                crate::brain::talk::listen(&[event], &world, &Default::default(), &bots, 5, 0.0).remove(&0).unwrap()
            };
            let one = heard("One", "Two");
            let two = heard("Two", "One");
            assert_eq!((one.address, two.address), (Address::Bot, Address::Unclear));
            let reply = two.expecting(false);
            day.record(at, "One", None, Fact::Talk(one));
            day.record(at + 1, "Two", None, Fact::Talk(two));
            assert_eq!(day.exchanges.len(), 1);
            let early = day.snapshot(at + 14);
            assert_eq!(early.hours[&0][0].talks.lines.unanswered, 0);
            if let Some(after) = delay {
                reply.sent(after - 1.0);
            }
            drop(reply);
            day.count(at + 16, &[]);
            day.count(at + 30, &[]);
            assert!(day.exchanges.is_empty());
            let talks = &day.book.hours[&0][0].talks.lines;
            assert_eq!(talks.players["\"Ana\""].lines, 1);
            assert_eq!(talks.players["\"Ana\""].answered, u64::from(delay.is_some()));
            assert_eq!(talks.unanswered, u64::from(delay != Some(15.0)));
            let report = day.book.text(&RUN, at + 30, None);
            assert!(!report.contains("unprint") && !serde_json::to_string(&day.book).unwrap().contains("unprint"));
            let (_, after) = report.split_once("TALKS WITH PLAYERS\n").unwrap();
            assert!(after.starts_with(&format!(
                "Lines meant for a bot 1  no bot answered within 15 seconds {}\n",
                talks.unanswered
            )));
            assert!(after.contains("BY HOUR UTC"));
            assert!(day.book.text(&RUN, at + super::super::DAY + 1, None).contains("heard 0  answered 0"));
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
        let talks = &day.book.hours[&0][0].talks.lines;
        assert_eq!(talks.unanswered, 4);
        assert_eq!(talks.players["\"Ana\""].lines, 5);
    }

    #[test]
    fn directed_lines_rank_before_more_overheard_lines() {
        let mut day = Day::default();
        for player in ["Ana", "Ana", "Bo"] {
            day.record(100, "Bot", None, Fact::Talk(Line::new(player, Some(1), player == "Bo", 0.0)));
        }
        let text = day.snapshot(120).text(&RUN, 120, None);
        let first = text.lines().find(|line| line.starts_with("player ")).unwrap();
        assert_eq!(first, "player \"Bo\"  lines 1  meant for a bot 1  answered 0");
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
            let lines = crate::brain::talk::listen(&[event], &world, &Default::default(), &Default::default(), 5, 0.0);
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
        let first = &book.hours[&0][0].talks.lines;
        let last = super::super::player(&visitor(44), false);
        assert_eq!(first.players.len(), 40);
        assert_eq!(first.others, 5);
        assert!(!first.players.contains_key(&last));
        assert_eq!(book.hours[&HOUR][0].talks.lines.players[&last].lines, 1);
        assert!(report.contains("heard 46  answered 0"));
        assert_eq!(report.lines().filter(|l| l.starts_with("player ")).count(), 10);
        assert!(report.contains("Other lines 36"));
    }
}
