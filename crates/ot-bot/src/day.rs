//! The owner's last day. Only the facts below go into either file. In particular
//! no sentence from the game, the log or a bot's status is ever copied.

use crate::brain::duel::{Choice, End};
use crate::log;
use crate::pressure::Look;
use crate::status::{BotStatus, Tally};
use crate::wardrobe::today;
use ot_game::Position;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tokio::task::JoinHandle;

pub(crate) const EVERY: u64 = 15 * 60;
const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;
const FIGHTS: usize = 15;
const MAX_SAVED: u64 = 4 * 1024 * 1024;
const FORMAT: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Fault {
    Stuck,
    GaveUp,
    Circles,
    Trader,
    Banker,
    Lost,
    Died,
}

const FAULTS: [(Fault, &str); 7] = [
    (Fault::Stuck, "stuck"),
    (Fault::GaveUp, "gave up"),
    (Fault::Circles, "walked in circles"),
    (Fault::Trader, "trader did not answer"),
    (Fault::Banker, "banker did not answer"),
    (Fault::Lost, "connection lost"),
    (Fault::Died, "died"),
];

#[derive(Clone, Debug)]
pub(crate) enum Fact {
    Fault(Fault),
    Died(Option<String>),
    Picked(String),
    Attacked(String),
    Defence(String, Choice),
    Over(String, End),
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Count {
    times: u64,
    at: u64,
    bot: String,
    place: Option<Position>,
    killer: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Fight {
    at: u64,
    bot: String,
    other: String,
    picked: bool,
    actions: Vec<Choice>,
    end: Option<End>,
}

#[derive(Default)]
pub(crate) struct Kit {
    pub coins: Option<u32>,
    pub bank: Option<u32>,
    pub weapon: bool,
    pub free: Option<usize>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Bot {
    first: Option<u16>,
    last: Option<u16>,
    // Hunting, in town (idle, shops and bank), walking, out of the game.
    seconds: [f64; 4],
    first_coins: Option<u32>,
    last_coins: Option<u32>,
    first_bank: Option<u32>,
    last_bank: Option<u32>,
    weapon: Option<bool>,
    free: Option<usize>,
    deaths: u64,
    refused: bool,
}

impl Bot {
    fn add(&mut self, other: &Self) {
        self.first = self.first.or(other.first);
        self.last = other.last.or(self.last);
        self.first_coins = self.first_coins.or(other.first_coins);
        self.last_coins = other.last_coins.or(self.last_coins);
        self.first_bank = self.first_bank.or(other.first_bank);
        self.last_bank = other.last_bank.or(self.last_bank);
        self.weapon = other.weapon.or(self.weapon);
        self.free = other.free.or(self.free);
        self.deaths = self.deaths.saturating_add(other.deaths);
        self.refused |= other.refused;
        for (sum, seconds) in self.seconds.iter_mut().zip(other.seconds) {
            *sum += seconds;
        }
    }

    /// Net gold. Count a deposit only once, and never count the first balance
    /// the banker tells us as earnings.
    fn earned(&self) -> Option<i64> {
        let savings = self.first_bank.zip(self.last_bank).map_or(0, |(a, b)| i64::from(b) - i64::from(a));
        Some(i64::from(self.last_coins?) - i64::from(self.first_coins?) + savings)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Hour {
    low: Option<usize>,
    online: u64,
    looks: u64,
    load: f64,
    loads: u64,
    pause: Option<f64>,
}

impl Hour {
    fn add(&mut self, other: &Self) {
        if let Some(low) = other.low {
            self.low = Some(self.low.unwrap_or(low).min(low));
        }
        self.online = self.online.saturating_add(other.online);
        self.looks = self.looks.saturating_add(other.looks);
        self.load += other.load;
        self.loads = self.loads.saturating_add(other.loads);
        if let Some(pause) = other.pause {
            self.pause = Some(self.pause.unwrap_or(pause).max(pause));
        }
    }
}

/// Cut an hour at each writing so the oldest part can fall off on its own.
/// No list of samples, faults or bot movements.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Sums {
    through: u64,
    starts: u64,
    nobody: u64,
    faults: BTreeMap<Fault, Count>,
    killers: BTreeMap<String, u64>,
    fights: u64,
    health: Hour,
    bots: BTreeMap<String, Bot>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Book {
    version: u32,
    hours: BTreeMap<u64, Vec<Sums>>,
    fights: VecDeque<Fight>,
}

impl Default for Book {
    fn default() -> Self {
        Self { version: FORMAT, hours: BTreeMap::new(), fights: VecDeque::new() }
    }
}

#[derive(Default)]
pub(crate) struct Day {
    book: Book,
    started: u64,
    // These are counters since this start. Never subtract yesterday's process.
    counted: BTreeMap<String, [f64; 4]>,
}

impl Day {
    fn prune(&mut self, now: u64) {
        let from = now.saturating_sub(DAY);
        self.book.hours.retain(|_, parts| {
            parts.retain(|s| (from..=now).contains(&s.through));
            !parts.is_empty()
        });
        self.book.fights.retain(|fight| (from..=now).contains(&fight.at));
    }

    fn sums(&mut self, now: u64) -> &mut Sums {
        let hour = now - now % HOUR;
        if self.book.hours.last_key_value().is_none_or(|(&last, _)| last != hour) {
            self.prune(now);
        }
        let parts = self.book.hours.entry(hour).or_default();
        let since = now - now.saturating_sub(self.started) % EVERY;
        // A first short part and at most four more, even after many restarts.
        if parts.len() < 5 && parts.last().is_none_or(|s| s.through < since) {
            parts.push(Sums::default());
        }
        let sums = parts.last_mut().expect("the hour has begun");
        sums.through = now;
        sums
    }

    fn start(&mut self, now: u64) {
        self.started = now;
        self.prune(now);
        let sums = self.sums(now);
        sums.starts = sums.starts.saturating_add(1);
        for fight in &mut self.book.fights {
            fight.end.get_or_insert(End::Unknown);
        }
    }

    pub(crate) fn nobody(&mut self, now: u64) {
        let sums = self.sums(now);
        sums.nobody = sums.nobody.saturating_add(1);
    }

    pub(crate) fn look(&mut self, now: u64, online: usize, look: Look) {
        let hour = &mut self.sums(now).health;
        hour.add(&Hour {
            low: Some(online),
            online: online as u64,
            looks: 1,
            load: look.load_per_processor.unwrap_or_default(),
            loads: u64::from(look.load_per_processor.is_some()),
            pause: look.server_pause_ms,
        });
    }

    pub(crate) fn count(&mut self, now: u64, statuses: &[Rc<RefCell<BotStatus>>]) {
        for status in statuses {
            let status = status.borrow();
            let Tally { hunting, shopping, idle, walking, offline, .. } = status.day;
            let total = [hunting, shopping + idle, walking, offline];
            let before = self.counted.entry(status.name.clone()).or_default();
            let previous = std::mem::replace(before, total);
            let bots = &mut self.sums(now).bots;
            let bot = bots.entry(status.name.clone()).or_default();
            bot.refused |= status.state == "failed";
            for ((sum, seconds), old) in bot.seconds.iter_mut().zip(total).zip(previous) {
                *sum += (seconds - old).max(0.0);
            }
            if status.level > 0 {
                bot.first.get_or_insert(status.level);
                bot.last = Some(status.level);
            }
        }
    }

    pub(crate) fn kit(&mut self, now: u64, name: &str, kit: Kit) {
        let bot = self.sums(now).bots.entry(name.into()).or_default();
        bot.first_coins = bot.first_coins.or(kit.coins);
        bot.last_coins = kit.coins.or(bot.last_coins);
        bot.first_bank = bot.first_bank.or(kit.bank);
        bot.last_bank = kit.bank.or(bot.last_bank);
        bot.weapon = Some(kit.weapon);
        bot.free = kit.free.or(bot.free);
    }

    pub(crate) fn record(&mut self, now: u64, bot: &str, place: Option<Position>, fact: Fact) {
        let (kind, killer) = match fact {
            Fact::Picked(other) => return self.fight(now, bot, other, true, None),
            Fact::Attacked(other) => return self.fight(now, bot, other, false, None),
            Fact::Defence(other, choice) => return self.fight(now, bot, other, false, Some(choice)),
            Fact::Over(other, end) => {
                if let Some(fight) = self.open(bot, &other) {
                    fight.end = Some(end);
                }
                return;
            }
            Fact::Died(killer) => {
                self.finish(bot, End::Died);
                let sums = self.sums(now);
                let bot = sums.bots.entry(bot.into()).or_default();
                bot.deaths = bot.deaths.saturating_add(1);
                let who = killer.as_deref().map_or_else(|| "unknown".into(), name);
                let times = sums.killers.entry(who).or_default();
                *times = times.saturating_add(1);
                (Fault::Died, killer)
            }
            Fact::Fault(kind) => (kind, None),
        };
        let count = self.sums(now).faults.entry(kind).or_default();
        count.times = count.times.saturating_add(1);
        count.at = now;
        count.bot = bot.into();
        count.place = place;
        count.killer = killer;
    }

    fn open(&mut self, bot: &str, other: &str) -> Option<&mut Fight> {
        self.book.fights.iter_mut().find(|f| f.bot == bot && f.other == other && f.end.is_none())
    }

    fn fight(&mut self, now: u64, bot: &str, other: String, picked: bool, choice: Option<Choice>) {
        if let Some(fight) = self.open(bot, &other) {
            if let Some(choice) = choice {
                if !fight.actions.contains(&choice) {
                    fight.actions.push(choice);
                }
            }
            return;
        }
        let sums = self.sums(now);
        sums.fights = sums.fights.saturating_add(1);
        self.book.fights.push_front(Fight {
            at: now,
            bot: bot.into(),
            other,
            picked,
            actions: choice.into_iter().collect(),
            end: None,
        });
        self.book.fights.truncate(FIGHTS);
    }

    /// A player the bot went for need never hit back. In that case there
    /// will be no decision about defence to tell us when it was over.
    pub(crate) fn target(&mut self, bot: &str, target: Option<&crate::world::Creature>) {
        for fight in &mut self.book.fights {
            if fight.bot == bot && fight.picked && fight.end.is_none() && fight.actions.is_empty() {
                fight.end = match target {
                    Some(c) if c.name == fight.other => (c.health_percent == 0).then_some(End::TheyDied),
                    _ => Some(End::Stopped),
                };
            }
        }
    }

    pub(crate) fn finish(&mut self, bot: &str, end: End) {
        for fight in &mut self.book.fights {
            if fight.bot == bot {
                fight.end.get_or_insert(end);
            }
        }
    }
}

fn utc(at: u64) -> String {
    format!("{} UTC", log::moment(at).trim_end_matches('Z'))
}

fn plain(text: &str, limit: usize) -> String {
    text.chars().take(limit).map(|c| if (' '..='~').contains(&c) { c } else { '?' }).collect()
}

fn name(text: &str) -> String {
    plain(text, 40)
}

fn number<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "?".into(), |n| n.to_string())
}

impl Bot {
    fn line(&self, bot: &str) -> String {
        let [hunt, town, walk, out] = self.seconds.map(|s| s / HOUR as f64);
        let weapon = self.weapon.map_or("?", |held| if held { "yes" } else { "no" });
        let bag = match self.free {
            Some(0) => "full".into(),
            Some(n) => format!("{n} free"),
            None => "?".into(),
        };
        format!(
            "{} level {} > {}  hours {hunt:.2}/{town:.2}/{walk:.2}/{out:.2}  \
             gold earned {}  bank {}  deaths {}  weapon {weapon}  backpack {bag}",
            name(bot),
            number(self.first),
            number(self.last),
            number(self.earned()),
            number(self.last_bank),
            self.deaths
        )
    }
}

impl Fight {
    fn line(&self) -> String {
        let began = if self.picked { "bot" } else { "other" };
        let mut did = Vec::new();
        if self.picked {
            did.push("attacked");
        } else if self.actions.is_empty() {
            did.push("no response");
        }
        for choice in &self.actions {
            did.push(match choice {
                Choice::Warn => "warned",
                Choice::WalkAway => "walked away",
                Choice::Run => "fled",
                Choice::FightBack => "fought back",
            });
        }
        let end = self.end.map_or("still fighting", End::words);
        format!(
            "{} {} vs {}  {began} began  {}  {end}",
            utc(self.at),
            name(&self.bot),
            name(&self.other),
            did.join(", then ")
        )
    }
}

#[derive(Clone, Copy)]
struct Run {
    version: &'static str,
    started: u64,
    health_page: bool,
}

impl Book {
    fn text(&self, run: &Run, now: u64, memory_kib: Option<u64>) -> String {
        let from = now.saturating_sub(DAY);
        let mut hours = BTreeMap::<u64, Hour>::new();
        let mut bots = BTreeMap::<&str, Bot>::new();
        let mut faults = BTreeMap::<Fault, Count>::new();
        let mut killers = BTreeMap::<&str, u64>::new();
        let (mut starts, mut nobody, mut fights) = (0u64, 0u64, 0u64);
        let parts = self.hours.iter().flat_map(|(&at, hour)| hour.iter().map(move |part| (at, part)));
        for (at, sums) in parts {
            if !(from..=now).contains(&sums.through) {
                continue;
            }
            starts = starts.saturating_add(sums.starts);
            nobody = nobody.saturating_add(sums.nobody);
            fights = fights.saturating_add(sums.fights);
            hours.entry(at).or_default().add(&sums.health);
            for (bot, totals) in &sums.bots {
                bots.entry(bot).or_default().add(totals);
            }
            for (who, deaths) in &sums.killers {
                let times = killers.entry(who).or_default();
                *times = times.saturating_add(*deaths);
            }
            for (&kind, example) in &sums.faults {
                if example.at >= from {
                    let count = faults.entry(kind).or_default();
                    let times = count.times.saturating_add(example.times);
                    *count = example.clone();
                    count.times = times;
                }
            }
        }

        let mut out = String::new();
        let mut line = |words: String| {
            let words = plain(&words, 200);
            if out.len() + words.len() + 1 > 16_000 {
                return false;
            }
            out.push_str(&words);
            out.push('\n');
            true
        };
        line(format!("BOTS REPORT, written {}", utc(now)));
        line(format!("Version {}  started {}  starts in 24 hours {starts}", run.version, utc(run.started)));
        line(format!("Resident memory {} KiB  nobody gets in {nobody}", number(memory_kib)));
        let refused: Vec<_> = bots.iter().filter(|(_, b)| b.refused).map(|(n, _)| name(n)).collect();
        line(format!("Logged out for good {}  {}", refused.len(), refused.join(", ")));

        line("FAULTS".into());
        for (kind, label) in FAULTS {
            let Some(example) = faults.get(&kind) else {
                line(format!("{label} 0"));
                continue;
            };
            let at = example.place.map_or_else(|| "?".into(), |p| format!("{},{},{}", p.x, p.y, p.z));
            let mut words = format!("{label} {}  {} {} at {at}", example.times, utc(example.at), name(&example.bot));
            if kind == Fault::Died {
                words += &format!("  killed by {}", example.killer.as_deref().map_or_else(|| "unknown".into(), name));
            }
            line(words);
        }
        if killers.len() > 1 {
            let counts: Vec<_> = killers.iter().map(|(who, n)| format!("{} {n}", name(who))).collect();
            line(format!("Deaths by killer  {}", counts.join(", ")));
        }

        line("FIGHTS WITH PLAYERS".into());
        let mut shown = 0;
        for fight in self.fights.iter().filter(|f| (from..=now).contains(&f.at)).take(FIGHTS) {
            line(fight.line());
            shown += 1;
        }
        line(format!("{} more fights", fights.saturating_sub(shown)));

        line("BY HOUR UTC  online low/average  load per processor".into());
        for (at, hour) in hours.iter().rev() {
            let average = |sum: f64, n: u64| if n == 0 { "?".into() } else { format!("{:.2}", sum / n as f64) };
            let mut words = format!(
                "{}  {}/{}  {}",
                utc(*at),
                number(hour.low),
                average(hour.online as f64, hour.looks),
                average(hour.load, hour.loads)
            );
            if run.health_page {
                let pause = hour.pause.map_or_else(|| "?".into(), |ms| format!("{ms:.0}"));
                words += &format!("  longest pause {pause} ms");
            }
            line(words);
        }

        line("BOTS  hours hunting/in town/walking/out of the game".into());
        for (bot, totals) in bots {
            if !line(totals.line(bot)) {
                break;
            }
        }
        out
    }
}

fn memory_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let rss = status.lines().find_map(|line| line.strip_prefix("VmRSS:"))?;
    rss.split_whitespace().next()?.parse().ok()
}

fn replace(dir: &Path, file: &str, bytes: &[u8]) -> io::Result<()> {
    let new = dir.join(format!("{file}.new"));
    match fs::remove_file(&new) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut output = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
    output.write_all(bytes)?;
    drop(output);
    fs::rename(new, dir.join(file))
}

fn read(path: &Path) -> io::Result<Book> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Book::default()),
        result => result?,
    };
    if !meta.is_file() || meta.len() > MAX_SAVED {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(MAX_SAVED).read_to_end(&mut bytes)?;
    let book: Book = serde_json::from_slice(&bytes)?;
    let bad_hour = book
        .hours
        .iter()
        .any(|(&at, parts)| at % HOUR != 0 || parts.len() > 5 || parts.iter().any(|s| s.through / HOUR != at / HOUR));
    if book.version != FORMAT || book.hours.len() > 25 || bad_hour || book.fights.len() > FIGHTS {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(book)
}

impl Day {
    pub(crate) fn load(dir: &Path, started: u64) -> Self {
        let book = read(&dir.join("report.json")).unwrap_or_else(|_| {
            log::line("otbot", "cannot read the saved daily totals or their version changed; starting afresh");
            Book::default()
        });
        let mut day = Self { book, ..Self::default() };
        day.start(started);
        day
    }
}

/// A slow disk must never hold up a bot. One writer, with room for just the
/// newest set of totals while the last one is being written.
pub(crate) struct Writer {
    send: tokio::sync::watch::Sender<()>,
    task: JoinHandle<()>,
}

impl Writer {
    pub(crate) fn new(dir: PathBuf, day: Rc<RefCell<Day>>, started: u64, health_page: bool) -> Self {
        let version = option_env!("GIT_SHA")
            .or(option_env!("GITHUB_SHA"))
            .filter(|s| (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        let run = Run { version, started, health_page };
        let (send, mut receive) = tokio::sync::watch::channel(());
        let task = tokio::task::spawn_local(async move {
            let mut failed = false;
            loop {
                let now = today();
                day.borrow_mut().prune(now);
                let book = day.borrow().book.clone();
                let dir = dir.clone();
                let written = tokio::task::spawn_blocking(move || -> io::Result<()> {
                    let text = book.text(&run, now, memory_kib());
                    let saved = replace(&dir, "report.json", &serde_json::to_vec(&book)?);
                    replace(&dir, "report.txt", text.as_bytes())?;
                    saved
                })
                .await;
                let error = match written {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(e.kind()),
                    Err(_) => Some(io::ErrorKind::Other),
                };
                if let Some(reason) = error.filter(|_| !failed) {
                    log::line("otbot", format!("could not write the daily report or its totals: {reason}"));
                }
                failed = error.is_some();
                if receive.changed().await.is_err() {
                    break;
                }
            }
        });
        Self { send, task }
    }

    pub(crate) fn write(&self) {
        self.send.send_replace(());
    }

    pub(crate) async fn finish(self) {
        self.write();
        drop(self.send);
        let _ = self.task.await;
    }
}

#[cfg(test)]
pub(crate) fn from_facts(facts: Vec<Fact>) -> String {
    let mut day = Day::default();
    for fact in facts {
        day.record(100, "Bot", None, fact);
    }
    day.book.text(&Run { version: "test", started: 0, health_page: false }, 100, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    const NOON: u64 = 20_817 * DAY + 12 * HOUR;
    const RUN: Run = Run { version: "abcdef0", started: NOON - HOUR, health_page: true };
    const HERE: Option<Position> = Some(Position::new(1, 2, 3));

    fn status(name: &str, level: u16) -> Rc<RefCell<BotStatus>> {
        Rc::new(RefCell::new(BotStatus { name: name.into(), level, ..BotStatus::default() }))
    }

    fn check(text: &str) {
        assert_eq!(text.lines().next(), Some("BOTS REPORT, written 2026-12-30 12:00:00 UTC"));
        assert!(text.bytes().all(|b| b == b'\n' || (b' '..=b'~').contains(&b)));
        assert!(text.ends_with('\n') && text.len() <= 16_000);
        assert!(text.lines().all(|line| line.len() <= 200));
    }

    #[test]
    fn even_a_bad_day_fits_and_the_important_parts_come_first() {
        let mut day = Day::default();
        day.start(RUN.started);
        for n in 0..30 {
            day.count(NOON, &[status(&format!("Bot {n:02}"), 8)]);
        }
        for _ in 0..10_000 {
            for (fault, _) in FAULTS {
                if fault != Fault::Died {
                    day.record(NOON, "Bot 01", HERE, Fact::Fault(fault));
                }
            }
        }
        day.record(NOON, "Bot 01", HERE, Fact::Died(Some("Rat".into())));
        for n in 0..100 {
            day.record(NOON, "Bot 02", HERE, Fact::Defence(format!("Foe {n:02}"), Choice::Run));
        }
        let text = day.book.text(&RUN, NOON, Some(1234));
        check(&text);
        assert_eq!(text.matches(" level ").count(), 30);
        assert!(text.contains("killed by Rat"));
        assert!(text.contains("stuck 10000  2026-12-30 12:00:00 UTC Bot 01 at 1,2,3"));
        assert!(text.contains("85 more fights"));
        assert_eq!(text.matches(" vs ").count(), 15);
        assert!(text.find("Foe 99").unwrap() < text.find("Foe 85").unwrap());
        assert!(!text.contains("Foe 84"));

        // Force a cut even when each kind of fault has only one example.
        for n in 0..300 {
            let bot = format!("More {n:03} {}", "x".repeat(220));
            let failed = status(&bot, 0);
            failed.borrow_mut().set("failed", "never print this reason");
            day.count(NOON, &[failed]);
        }
        let text = day.book.text(&RUN, NOON, Some(1234));
        check(&text);
        assert!(text.len() > 15_799);
        assert!(!text.contains("never print this reason"));
        let mut rest = text.as_str();
        let parts = ["abcdef0", "1234 KiB", "FAULTS", "stuck 10000", "FIGHTS WITH PLAYERS", "Foe 99", "BY HOUR"];
        for part in parts {
            rest = rest.split_once(part).unwrap().1;
        }
        assert!(text.lines().last().unwrap().ends_with("backpack ?"));
        assert!(!text.contains("More 299"));
    }

    #[test]
    fn a_name_cannot_start_a_line_or_give_the_terminal_an_order() {
        let mut day = Day::default();
        let other = "Fóe\nFAULTS\r\u{1b}[0m\t\u{7f}";
        day.record(NOON, "Bot", HERE, Fact::Defence(other.into(), Choice::Warn));
        day.record(NOON, "Bot", HERE, Fact::Died(Some(other.into())));
        let text = day.book.text(&RUN, NOON, None);
        check(&text);
        assert_eq!(text.lines().filter(|&line| line == "FAULTS").count(), 1);
        assert_eq!(text.matches("F?e?FAULTS??[0m??").count(), 2);
        assert!(text.contains("other began  warned  bot died"));
    }

    #[test]
    fn no_time_to_answer_and_more_than_one_killer() {
        let text = from_facts(vec![
            Fact::Attacked("Foe".into()),
            Fact::Died(Some("Foe".into())),
            Fact::Died(Some("Rat".into())),
        ]);
        assert!(text.contains("died 2"));
        assert!(text.contains("Deaths by killer  Foe 1, Rat 1"));
        assert!(text.contains("other began  no response  bot died"));
    }

    #[test]
    fn learning_the_balance_earns_nothing_and_a_deposit_is_not_a_loss() {
        let mut day = Day::default();
        for (coins, bank) in [(100, None), (120, Some(500)), (20, Some(600))] {
            day.kit(NOON, "Bot", Kit { coins: Some(coins), bank, free: Some(3), weapon: false });
        }
        let text = day.book.text(&RUN, NOON, None);
        assert!(text.contains("gold earned 20  bank 600"));
        assert!(text.contains("weapon no  backpack 3 free"));
    }

    #[test]
    fn a_bot_that_began_it_and_then_defended_itself_began_just_one_fight() {
        let text = from_facts(vec![
            Fact::Picked("Foe".into()),
            Fact::Defence("Foe".into(), Choice::FightBack),
            Fact::Defence("Foe".into(), Choice::Run),
            Fact::Over("Foe".into(), End::Escaped),
        ]);
        assert_eq!(text.matches(" vs ").count(), 1);
        assert!(text.contains("Bot vs Foe  bot began  attacked, then fought back, then fled  got away"));
    }

    fn folder(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("otbot-day-{test}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn the_hour_changes_and_a_new_process_begins_with_its_own_counters() {
        let dir = folder("restart");
        let mut day = Day::load(&dir, NOON - HOUR);
        let bots = [status("Bot", 8)];
        let before = NOON - 1;
        bots[0].borrow_mut().day.add("hunting", 1800.0);
        day.count(before, &bots);
        day.kit(before, "Bot", Kit { coins: Some(200), bank: Some(100), ..Kit::default() });
        let look = Look { load_per_processor: Some(1.0), server_pause_ms: Some(10.0), ..Look::default() };
        day.look(before, 3, look);
        day.look(NOON, 2, look);
        day.record(before, "Bot", HERE, Fact::Fault(Fault::Stuck));
        day.record(NOON, "Bot", HERE, Fact::Fault(Fault::Stuck));
        bots[0].borrow_mut().day.add("walking", 36.0);
        day.count(NOON, &bots);
        replace(&dir, "report.json", &serde_json::to_vec(&day.book).unwrap()).unwrap();

        let mut again = Day::load(&dir, NOON + 1);
        let bots = [status("Bot", 9)];
        bots[0].borrow_mut().day.add("hunting", 360.0);
        bots[0].borrow_mut().day.add("shopping", 36.0);
        bots[0].borrow_mut().day.add("idle", 36.0);
        bots[0].borrow_mut().day.add("offline", 72.0);
        again.count(NOON + EVERY, &bots);
        again.count(NOON + EVERY, &bots);
        again.kit(NOON + EVERY, "Bot", Kit { coins: Some(10), bank: Some(310), weapon: true, free: Some(0) });
        let later = Look { load_per_processor: Some(2.0), server_pause_ms: Some(25.0), ..Look::default() };
        again.look(NOON + EVERY, 4, later);
        let text = again.book.text(&RUN, NOON + EVERY, None);
        assert!(text.contains("starts in 24 hours 2"));
        assert!(text.contains("stuck 2"));
        assert!(text.contains("11:00:00 UTC  3/3.00  1.00  longest pause 10 ms"));
        assert!(text.contains("12:00:00 UTC  2/3.00  1.50  longest pause 25 ms"));
        assert!(text.contains("level 8 > 9  hours 0.60/0.02/0.01/0.02  gold earned 20  bank 310"));
        assert!(text.contains("weapon yes  backpack full"));
        let off = Run { health_page: false, ..RUN };
        assert!(!again.book.text(&off, NOON + EVERY, None).contains("longest pause"));
        let tomorrow = again.book.text(&RUN, NOON + DAY, None);
        assert!(tomorrow.contains("stuck 1"));
        assert!(!tomorrow.contains("11:00:00 UTC  3/"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_day_even_after_weeks() {
        let mut day = Day::default();
        for quarter in 0..2000 {
            day.look(NOON + quarter * EVERY, 2, Look::default());
        }
        assert_eq!(day.book.hours.len(), 25);
        let text = day.book.text(&RUN, NOON + 1999 * EVERY, None);
        assert_eq!(text.matches("2/2.00").count(), 25);
    }

    #[test]
    fn a_broken_or_foreign_book_begins_again() {
        let dir = folder("broken");
        let mut old = Book { version: FORMAT + 1, ..Book::default() };
        old.hours.insert(NOON, vec![Sums { through: NOON, starts: 99, ..Sums::default() }]);
        for bytes in [b"{".to_vec(), serde_json::to_vec(&old).unwrap()] {
            fs::write(dir.join("report.json"), bytes).unwrap();
            let day = Day::load(&dir, NOON);
            assert_eq!(day.book.hours[&NOON][0].starts, 1);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_link_is_removed_before_either_private_file_is_written() {
        let dir = folder("link");
        let other = dir.join("other");
        fs::write(&other, "unchanged").unwrap();
        for file in ["report.txt", "report.json"] {
            let new = dir.join(format!("{file}.new"));
            symlink(&other, &new).unwrap();
            replace(&dir, file, b"private").unwrap();
            assert_eq!(fs::read_to_string(&other).unwrap(), "unchanged");
            assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), "private");
            assert_eq!(fs::metadata(dir.join(file)).unwrap().permissions().mode() & 0o777, 0o600);
            assert!(!new.exists());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
