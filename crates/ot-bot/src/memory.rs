//! What the bots remember of people, journeys and hunting grounds across restarts.
//!
//! The bots think with what is in RAM ([`People`]); every change is handed to a
//! thread of its own, which writes it to one SQLite file beside the program's
//! other running state. No bot ever waits for the disk. Every row belongs to a
//! world: the same names on another server are other people.
//!
//! It is the bots' own file. It has nothing to do with the game server's
//! database, and holds no passwords and nothing anybody said.
//!
//! [`People`]: crate::brain::temperament::People

use crate::log;
use anyhow::{bail, Context, Result};
use ot_game::Position;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;
/// Feelings fade: after this many days half is left.
const HALF_LIFE_DAYS: f64 = 60.0;
/// Weaker than this, nothing is left of it.
const FORGOTTEN: f64 = 0.05;
/// Nobody is liked better than this: the kindest friend who turns on a bot is a
/// friend no longer.
const BEST: f64 = 10.0;
/// What somebody did is remembered in detail this long; how one stands with
/// them, until it has faded.
const DETAILS_DAYS: u64 = 180;
/// How a bot was doing is kept by the hour this long, and after that by the day.
const HOURS_DAYS: u64 = 14;
/// A copy of the file is made every day, and this many are kept.
const BACKUPS: usize = 7;

/// How the tables have changed over time, oldest first. Never change one that
/// is there: add the next.
const MIGRATIONS: [&str; 9] = [
    "
    CREATE TABLE bonds (
        world TEXT NOT NULL, bot TEXT NOT NULL, who TEXT NOT NULL, name TEXT NOT NULL,
        score REAL NOT NULL, scored_at INTEGER NOT NULL,
        helped INTEGER NOT NULL, hurt INTEGER NOT NULL, stole INTEGER NOT NULL, killed INTEGER NOT NULL,
        PRIMARY KEY (world, bot, who)
    ) WITHOUT ROWID;
    CREATE TABLE moments (
        id INTEGER PRIMARY KEY,
        world TEXT NOT NULL, bot TEXT NOT NULL, who TEXT NOT NULL, name TEXT NOT NULL,
        what TEXT NOT NULL, at INTEGER NOT NULL, x INTEGER, y INTEGER, z INTEGER
    );
    CREATE INDEX moments_of ON moments (world, bot, at);
",
    "
    CREATE TABLE diary (
        id INTEGER PRIMARY KEY,
        world TEXT NOT NULL, bot TEXT NOT NULL, name TEXT NOT NULL,
        at INTEGER NOT NULL, what TEXT NOT NULL, area TEXT
    );
    CREATE INDEX diary_of ON diary (world, at);
    CREATE TABLE lives (
        world TEXT NOT NULL, bot TEXT NOT NULL, name TEXT NOT NULL,
        hour INTEGER NOT NULL, level INTEGER NOT NULL, experience INTEGER NOT NULL,
        gold INTEGER NOT NULL, bank INTEGER,
        PRIMARY KEY (world, bot, hour)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE voyages (
        id INTEGER PRIMARY KEY,
        world TEXT NOT NULL, bot TEXT NOT NULL, at INTEGER NOT NULL,
        from_city TEXT NOT NULL, to_city TEXT NOT NULL, why TEXT NOT NULL
    );
    CREATE INDEX voyages_of ON voyages (world, bot, at);
",
    "
    ALTER TABLE lives ADD COLUMN deaths INTEGER NOT NULL DEFAULT 0;

    -- Keep the count in the last hour. Before the first standing, use hour -1.
    -- The diary says 'died' once, even when several attackers are named.
    INSERT INTO lives (world, bot, name, hour, level, experience, gold, deaths)
    SELECT d.world, d.bot, d.name,
           COALESCE((SELECT MAX(hour) FROM lives WHERE world = d.world AND bot = d.bot), -1),
           0, 0, 0, COUNT(*)
    FROM diary AS d WHERE d.what = 'died' GROUP BY d.world, d.bot
    ON CONFLICT (world, bot, hour) DO UPDATE SET deaths = excluded.deaths;

    CREATE TRIGGER count_death AFTER INSERT ON diary WHEN NEW.what = 'died'
    BEGIN
        INSERT INTO lives (world, bot, name, hour, level, experience, gold, deaths)
        VALUES (NEW.world, NEW.bot, NEW.name,
                COALESCE((SELECT MAX(hour) FROM lives WHERE world = NEW.world AND bot = NEW.bot), -1),
                0, 0, 0, 1)
        ON CONFLICT (world, bot, hour) DO UPDATE SET deaths = deaths + 1;
    END;
",
    "
    CREATE TABLE hunts (
        world TEXT NOT NULL, bot TEXT NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, z INTEGER NOT NULL,
        died_level INTEGER NOT NULL, died_at INTEGER NOT NULL, ran_level INTEGER NOT NULL, ran_at INTEGER NOT NULL,
        experience REAL NOT NULL, gold REAL NOT NULL, earned_at INTEGER NOT NULL,
        PRIMARY KEY (world, bot, x, y, z)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE promotions (
        world TEXT NOT NULL, bot TEXT NOT NULL, promoted INTEGER NOT NULL, retry_at INTEGER NOT NULL,
        needs_banker INTEGER NOT NULL,
        PRIMARY KEY (world, bot)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE depot (
        world TEXT NOT NULL, bot TEXT NOT NULL, seen INTEGER NOT NULL, items TEXT NOT NULL,
        PRIMARY KEY (world, bot)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE peace (
        world TEXT NOT NULL, who TEXT NOT NULL,
        began INTEGER NOT NULL, until INTEGER NOT NULL, died INTEGER NOT NULL,
        PRIMARY KEY (world, who)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE grudge_start (since INTEGER NOT NULL);
    -- Moments have whole seconds. Leave out even the last second of old notes.
    INSERT INTO grudge_start SELECT max(unixepoch(), coalesce(max(at) + 1, 0)) FROM moments;
    -- Old promises cannot be told apart. Keep their six seconds, as for a killer's mood.
    ALTER TABLE peace ADD COLUMN mood INTEGER NOT NULL DEFAULT 1;
",
];

/// Something somebody did to the bot, or the bot to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Helped,
    Attacked,
    /// Took loot, but the bot cannot be sure it was theft.
    TookLoot,
    /// The bot saw this one take from its own fresh kill.
    Stole,
    /// Was at the bot when it died.
    Killed,
    /// Fell soon after the bot struck them.
    Avenged,
    /// The other way round: the bot went for them of its own accord.
    PickedOn,
    /// They fought side by side on a hunt.
    Hunted,
    /// Gave the bot a potion or cast a healing spell on it.
    Healed,
    /// Gave it something to keep.
    Gave,
}

impl What {
    const ALL: [What; 10] = [
        What::Helped,
        What::Attacked,
        What::Stole,
        What::TookLoot,
        What::Killed,
        What::Avenged,
        What::PickedOn,
        What::Hunted,
        What::Healed,
        What::Gave,
    ];

    pub fn name(self) -> &'static str {
        match self {
            What::Helped => "helped",
            What::Attacked => "attacked",
            What::Stole | What::TookLoot => "stole",
            What::Killed => "killed",
            What::Avenged => "avenged",
            What::PickedOn => "picked_on",
            What::Hunted => "hunted",
            What::Healed => "healed",
            What::Gave => "gave",
        }
    }

    // Older "stole" notes include guesses. Keep their meaning for standing, talk
    // and the dashboard, but only a new, distinct entry can supply a grudge.
    fn stored_as(self) -> &'static str {
        if self == What::Stole {
            "stole_from_kill"
        } else {
            self.name()
        }
    }

    fn from_storage(name: &str) -> Option<Self> {
        // One that a later version wrote is left out, not stumbled over.
        Self::ALL.into_iter().find(|what| what.stored_as() == name)
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|what| what.name() == name)
    }

    /// What it does to how the bot stands with them.
    pub fn weight(self) -> f64 {
        match self {
            What::Helped | What::Healed | What::Gave => 1.0,
            What::Hunted => 0.5,
            What::Attacked => -3.0,
            What::Stole | What::TookLoot => -2.0,
            What::Killed => -6.0,
            What::Avenged => 5.0,
            What::PickedOn => 0.0,
        }
    }
}

/// One thing that happened, and with whom. `at` is in seconds since 1970.
#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    pub what: What,
    pub name: String,
    pub at: u64,
    pub place: Option<Position>,
}

/// A crossing the bot made by boat. `at` is in seconds since 1970; `why` is one word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voyage {
    pub from: String,
    pub to: String,
    pub why: String,
    pub at: u64,
}

/// How the bot stands with somebody.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bond {
    /// Above zero: a friend. Below: somebody to be wary of. As it was at
    /// `scored_at`; see [`Bond::score`] for what is left of it.
    raw: f64,
    scored_at: u64,
    pub helped: u32,
    pub hurt: u32,
    pub stole: u32,
    pub killed: u32,
}

impl Bond {
    /// What is left of it at this moment. It fades by the hour, not by the
    /// second, so that two looks at it one after the other say the same.
    pub fn score(&self, now: u64) -> f64 {
        left_of(self.raw, self.scored_at, now)
    }

    pub fn note(&mut self, what: What, now: u64) {
        let score = self.score(now);
        if what == What::Avenged && score >= 0.0 {
            return;
        }
        let ceiling = if what == What::Avenged { 0.0 } else { BEST };
        (self.raw, self.scored_at) = ((score + what.weight()).min(ceiling), now);
        match what {
            // A potion and a present are help as well.
            What::Helped | What::Healed | What::Gave => self.helped += 1,
            What::Attacked => self.hurt += 1,
            What::Stole | What::TookLoot => self.stole += 1,
            What::Killed => self.killed += 1,
            What::PickedOn | What::Hunted | What::Avenged => {}
        }
    }

    pub fn faded(&self, now: u64) -> bool {
        self.score(now).abs() < FORGOTTEN
    }
}

/// What is left at `now` of a score as it was at `scored_at`.
pub fn left_of(score: f64, scored_at: u64, now: u64) -> f64 {
    let days = (now.saturating_sub(scored_at) / HOUR) as f64 / 24.0;
    score * 0.5_f64.powf(days / HALF_LIFE_DAYS)
}

/// One bot's hunts at one ground. Dates are seconds since 1970, zero for never.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hunts {
    pub died_level: u16,
    pub died_at: u64,
    pub ran_level: u16,
    pub ran_at: u64,
    /// What it gained per minute.
    pub experience: f64,
    pub gold: f64,
    pub earned_at: u64,
}

impl Hunts {
    pub fn fresh(at: u64, now: u64) -> f64 {
        let left = left_of(1.0, at, now);
        if at == 0 || left < FORGOTTEN {
            0.0
        } else {
            left
        }
    }

    pub fn earned(&mut self, experience: f64, gold: f64, weight: f64, now: u64) {
        let old = (1.0 - weight) * Self::fresh(self.earned_at, now);
        self.experience = old * self.experience + (1.0 - old) * experience;
        self.gold = old * self.gold + (1.0 - old) * gold;
        self.earned_at = now;
    }
}

/// Only the NPC can tell the bot it has been promoted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Promotion {
    pub promoted: bool,
    pub retry_at: u64,
    /// The ruler may have taken payment without answering.
    pub needs_banker: bool,
}

/// One pair per visible entry, so two stacks still use two places.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Depot {
    pub seen: u64,
    pub items: Vec<(u16, u32)>,
}

impl Depot {
    pub fn count(&self, id: u16) -> u32 {
        self.items.iter().filter(|(item, _)| *item == id).map(|(_, n)| n).sum()
    }
}

/// What one bot takes along from the last run of the program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remembered {
    /// Names as they are written, and how the bot stands with them.
    pub bonds: Vec<(String, Bond)>,
    /// Oldest first.
    pub moments: Vec<Moment>,
    /// Only wrongs recorded under the new rules can justify a hunt.
    pub grudges_since: Option<u64>,
    /// Where it has sailed, oldest first.
    pub voyages: Vec<Voyage>,
    pub promotion: Promotion,
    pub depot: Option<Depot>,
    /// By the centre of the ground, which stays the same when the map is read again.
    pub grounds: HashMap<Position, Hunts>,
    /// What it had in the bank when it last knew.
    pub bank: Option<u32>,
}

/// How a bot is doing: one line of its life for every hour it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub level: u16,
    pub experience: u64,
    pub gold: u32,
    /// `None`: it has not asked at the bank yet.
    pub bank: Option<u32>,
}

enum Note {
    Mood {
        who: String,
        pause: Pause,
        restart: u64,
    },
    Peace {
        who: String,
        pause: Option<Pause>,
    },
    /// Something worth telling later, and in which part of the world it was.
    Diary {
        name: String,
        at: u64,
        what: String,
        area: Option<String>,
    },
    Life {
        name: String,
        at: u64,
        standing: Standing,
    },
    Bond {
        bot: String,
        name: String,
        bond: Bond,
    },
    Moment {
        bot: String,
        moment: Moment,
    },
    Voyage {
        bot: String,
        voyage: Voyage,
    },
    Depot {
        bot: String,
        contents: Depot,
    },
    Promotion {
        bot: String,
        state: Promotion,
    },
    Hunts {
        bot: String,
        center: Position,
        hunts: Hunts,
    },
    /// Everything before this is written; then the thread ends.
    Close,
}

/// One bot's way of having something written down.
#[derive(Clone, Debug)]
pub struct Pen {
    bot: String,
    notes: Sender<Note>,
}

impl Pen {
    pub fn hunted(&self, center: Position, hunts: Hunts) {
        let _ = self.notes.send(Note::Hunts { bot: self.bot.clone(), center, hunts });
    }

    pub fn depot(&self, contents: &Depot) {
        let _ = self.notes.send(Note::Depot { bot: self.bot.clone(), contents: contents.clone() });
    }

    pub fn promotion(&self, state: Promotion) {
        let _ = self.notes.send(Note::Promotion { bot: self.bot.clone(), state });
    }

    pub fn sailed(&self, voyage: &Voyage) {
        let _ = self.notes.send(Note::Voyage { bot: self.bot.clone(), voyage: voyage.clone() });
    }

    pub fn write(&self, moment: &Moment, bond: Option<Bond>) {
        // A writer that is gone has said why in the log.
        if let Some(bond) = bond {
            let _ = self.notes.send(Note::Bond { bot: self.bot.clone(), name: moment.name.clone(), bond });
        }
        let _ = self.notes.send(Note::Moment { bot: self.bot.clone(), moment: moment.clone() });
    }
}

/// How a bot's diary and life are written down.
#[derive(Clone, Debug)]
pub struct Diary {
    name: String,
    notes: Option<Sender<Note>>,
}

impl Diary {
    pub fn note(&self, what: &str, area: Option<&str>) {
        let (name, what, area) = (self.name.clone(), what.to_string(), area.map(str::to_string));
        self.send(Note::Diary { name, at: crate::wardrobe::today(), what, area });
    }

    pub fn standing(&self, standing: Standing) {
        self.send(Note::Life { name: self.name.clone(), at: crate::wardrobe::today(), standing });
    }

    fn send(&self, note: Note) {
        if let Some(notes) = &self.notes {
            let _ = notes.send(note);
        }
    }
}

pub(crate) const TRUCE_SECONDS: u64 = 6;
pub(crate) const HUNT_REPLY_SECONDS: u64 = 60;
const MOOD: &str = "*mood*";

#[derive(Clone, Copy, Debug)]
struct Pause {
    began: u64,
    until: u64,
    died: bool,
    mood: bool,
}

/// One list for the whole world, on the same queue as the bots' pens.
#[derive(Debug, Default)]
pub(crate) struct Peace {
    players: HashMap<String, Pause>,
    notes: Option<Sender<Note>>,
    // Only the fight that made this promise may continue. Never restored from disk.
    fighting: Option<String>,
}

impl Peace {
    pub fn tried_today(&self, now: u64) -> bool {
        self.holds(MOOD, now)
    }

    pub fn fighting(&self, key: &str) -> bool {
        self.fighting.as_deref() == Some(key)
    }

    /// Written when the fight begins, so that a crash in the middle forgets neither.
    pub fn start_mood(&mut self, name: &str, now: u64, restart: u64, seconds: u64) {
        let who = name.to_lowercase();
        let pause = Pause { began: now, until: now + seconds, died: false, mood: true };
        self.players.insert(MOOD.to_string(), Pause { until: restart, ..pause });
        self.players.insert(who.clone(), pause);
        if let Some(notes) = &self.notes {
            let _ = notes.send(Note::Mood { who: who.clone(), pause, restart });
        }
        self.fighting = Some(who);
    }

    pub fn finish_mood(&mut self, name: &str, now: u64, seconds: u64) {
        let who = name.to_lowercase();
        self.fighting = None;
        if self.players.get(&who).is_some_and(|p| p.died || p.until > now + seconds) {
            return;
        }
        let pause = Pause { began: now, until: now + seconds, died: false, mood: true };
        self.players.insert(who.clone(), pause);
        self.write(who, Some(pause));
    }

    pub fn holds(&self, name: &str, now: u64) -> bool {
        !self.players.is_empty() && self.players.get(&name.to_lowercase()).is_some_and(|p| now < p.until)
    }

    pub fn after_death(&self, name: &str) -> bool {
        self.players.get(&name.to_lowercase()).is_some_and(|p| p.died)
    }

    /// Several bots can see the same death. Only the first announces it.
    pub fn begin(&mut self, name: &str, now: u64, seconds: u64, died: bool) -> bool {
        self.players.retain(|_, p| now < p.until);
        let who = name.to_lowercase();
        // An independent peace ends even the fight already in progress.
        self.fighting.take_if(|target| *target == who);
        let old = self.players.get(&who);
        if old.is_some() && !died {
            return false;
        }
        let announce = old.is_none_or(|p| !p.died);
        let pause = Pause { began: now, until: now + seconds, died, mood: false };
        if old.is_none_or(|p| p.until < pause.until || !p.died) {
            self.players.insert(who.clone(), pause);
            self.write(who, Some(pause));
        }
        announce
    }

    /// They struck a bot. In the first seconds that still belongs to the fight before.
    pub fn end(&mut self, name: &str, now: u64) {
        let who = name.to_lowercase();
        let Some(p) = self.players.get(&who) else { return };
        let seconds = if p.died || p.mood { TRUCE_SECONDS } else { HUNT_REPLY_SECONDS };
        if now >= p.began + seconds {
            self.players.remove(&who);
            self.write(who, None);
        }
    }

    /// A reload can shorten an existing promise, never renew it.
    pub fn limit(&mut self, seconds: impl Fn(bool) -> u64) {
        for (who, pause) in &mut self.players {
            if who == MOOD {
                continue;
            }
            let until = pause.began + seconds(pause.died);
            if until < pause.until {
                pause.until = until;
                if let Some(notes) = &self.notes {
                    let _ = notes.send(Note::Peace { who: who.clone(), pause: Some(*pause) });
                }
            }
        }
    }

    fn write(&self, who: String, pause: Option<Pause>) {
        if let Some(notes) = &self.notes {
            let _ = notes.send(Note::Peace { who, pause });
        }
    }
}

/// The memory of all bots in one world. Without a file nothing is kept.
pub struct Memory {
    all: HashMap<String, Remembered>,
    grudges_since: u64,
    pub(crate) peace: Peace,
    writer: Option<(Sender<Note>, JoinHandle<()>)>,
}

impl Default for Memory {
    fn default() -> Self {
        Self { all: HashMap::new(), grudges_since: crate::wardrobe::today(), peace: Peace::default(), writer: None }
    }
}

impl Memory {
    /// Opens the file, makes it if there is none, and reads what the bots know
    /// of this world.
    pub fn open(path: &Path, world: &str) -> Result<Self> {
        let now = crate::wardrobe::today();
        let mut db = Connection::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        for_nobody_else(path)?;
        migrate(&mut db).with_context(|| format!("cannot use {}", path.display()))?;
        let grudges_since = db.query_row("SELECT since FROM grudge_start", [], |row| row.get(0))?;
        tidy(&db, now)?;
        let all = read(&db, world, now).with_context(|| format!("cannot read {}", path.display()))?;
        let (notes, inbox) = channel();
        let players = read_peace(&db, world, now)?;
        let peace = Peace { players, notes: Some(notes.clone()), fighting: None };
        let (path, world) = (path.to_path_buf(), world.to_string());
        let thread =
            std::thread::Builder::new().name("memory".into()).spawn(move || write_down(&db, &path, &world, &inbox))?;
        Ok(Self { all, grudges_since, peace, writer: Some((notes, thread)) })
    }

    /// What this bot remembers, and the pen it writes with.
    pub fn of(&self, bot: &str) -> (Remembered, Option<Pen>) {
        let bot = bot.to_lowercase();
        let mut remembered = self.all.get(&bot).cloned().unwrap_or_default();
        remembered.grudges_since = Some(self.grudges_since);
        (remembered, self.writer.as_ref().map(|(notes, _)| Pen { bot, notes: notes.clone() }))
    }

    /// What this bot writes its own life down with.
    pub fn diary(&self, bot: &str) -> Diary {
        Diary { name: bot.to_string(), notes: self.writer.as_ref().map(|(notes, _)| notes.clone()) }
    }

    /// How many bots remember somebody.
    pub fn len(&self) -> usize {
        self.all.values().filter(|r| !r.bonds.is_empty()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Drop for Memory {
    /// The program ends when everything is written down.
    fn drop(&mut self) {
        if let Some((notes, thread)) = self.writer.take() {
            let _ = notes.send(Note::Close);
            let _ = thread.join();
        }
    }
}

/// Moves everything known by and of characters that were renamed, `(old, new)`,
/// to their new names, in one go: what they remember, what others remember of
/// them, and their diaries. Before the first change a copy of the file is made.
/// Says who was moved; nothing is left to move the next time.
pub fn rename(path: &Path, world: &str, names: &[(String, String)]) -> Result<Vec<String>> {
    if names.is_empty() || !path.exists() {
        return Ok(Vec::new());
    }
    let mut db = Connection::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    migrate(&mut db).with_context(|| format!("cannot use {}", path.display()))?;
    let known = "SELECT 1 FROM bonds WHERE world = ?1 AND (bot = ?2 OR name = ?3)
        UNION ALL SELECT 1 FROM moments WHERE world = ?1 AND (bot = ?2 OR name = ?3)
        UNION ALL SELECT 1 FROM diary WHERE world = ?1 AND name = ?3
        UNION ALL SELECT 1 FROM depot WHERE world = ?1 AND bot = ?2
        UNION ALL SELECT 1 FROM promotions WHERE world = ?1 AND bot = ?2
        UNION ALL SELECT 1 FROM hunts WHERE world = ?1 AND bot = ?2
        UNION ALL SELECT 1 FROM lives WHERE world = ?1 AND name = ?3 LIMIT 1";
    let mut moving = Vec::new();
    for (old, new) in names.iter().filter(|(old, new)| old != new) {
        let itself = db.query_row(known, params![world, old.to_lowercase(), old], |_| Ok(())).optional()?.is_some();
        if itself || !told_of(&db, world, old, new)?.is_empty() {
            moving.push((old, new));
        }
    }
    if moving.is_empty() {
        return Ok(Vec::new());
    }
    let copy = path.with_file_name(format!("memory-before-rename-{}.sqlite", crate::wardrobe::today()));
    db.execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
    for_nobody_else(&copy)?;
    let change = db.transaction()?;
    for (old, new) in &moving {
        let (was, is) = (old.to_lowercase(), new.to_lowercase());
        for table in ["bonds", "moments"] {
            // As it remembers, and as it is remembered.
            let own = format!("UPDATE OR REPLACE {table} SET bot = ?3 WHERE world = ?1 AND bot = ?2");
            change.execute(&own, params![world, was, is])?;
            let others = format!("UPDATE OR REPLACE {table} SET who = ?3, name = ?4 WHERE world = ?1 AND who = ?2");
            change.execute(&others, params![world, was, is, new])?;
        }
        change.execute("UPDATE voyages SET bot = ?3 WHERE world = ?1 AND bot = ?2", params![world, was, is])?;
        for table in ["hunts", "promotions", "depot"] {
            let own = format!("UPDATE OR REPLACE {table} SET bot = ?3 WHERE world = ?1 AND bot = ?2");
            change.execute(&own, params![world, was, is])?;
        }
        for table in ["diary", "lives"] {
            let own = format!("UPDATE OR REPLACE {table} SET bot = ?3, name = ?4 WHERE world = ?1 AND bot = ?2");
            change.execute(&own, params![world, was, is, new])?;
        }
        for (id, what) in told_of(&change, world, old, new)? {
            change.execute("UPDATE diary SET what = ?2 WHERE id = ?1", params![id, what])?;
        }
    }
    change.commit()?;
    Ok(moving.into_iter().map(|(_, new)| new.clone()).collect())
}

/// The lines of all diaries that speak of the old name, as they read with the new one.
fn told_of(db: &Connection, world: &str, old: &str, new: &str) -> rusqlite::Result<Vec<(i64, String)>> {
    let mut lines = db.prepare("SELECT id, what FROM diary WHERE world = ?1 AND instr(what, ?2) > 0")?;
    let lines = lines.query_map(params![world, old], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
    let mut told = lines.collect::<rusqlite::Result<Vec<_>>>()?;
    told.retain_mut(|(_, what)| {
        let now = called(what, old, new);
        std::mem::replace(what, now) != *what
    });
    Ok(told)
}

/// The text with `new` for `old`, where that is a name and not a piece of a longer one.
fn called(text: &str, old: &str, new: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(old) {
        let after = &rest[at + old.len()..];
        let part = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        // What was copied so far may have ended in the middle of a word.
        let before = rest[..at].chars().next_back().or_else(|| out.chars().next_back());
        out += &rest[..at];
        out += if part(before) || part(after.chars().next()) { old } else { new };
        rest = after;
    }
    out + rest
}

/// Names of real players are in it.
fn for_nobody_else(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn migrate(db: &mut Connection) -> Result<()> {
    let version: usize = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > MIGRATIONS.len() {
        bail!("it was written by a newer version of this program");
    }
    for (i, step) in MIGRATIONS.iter().enumerate().skip(version) {
        let change = db.transaction()?;
        change.execute_batch(step)?;
        change.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
        change.commit()?;
    }
    Ok(())
}

/// Lets go of what is long past.
fn tidy(db: &Connection, now: u64) -> rusqlite::Result<()> {
    db.execute("DELETE FROM peace WHERE until <= ?1", [now])?;
    let old = now.saturating_sub(DETAILS_DAYS * DAY) as i64;
    db.execute("DELETE FROM moments WHERE at < ?1", [old])?;
    db.execute("DELETE FROM diary WHERE at < ?1", [old])?;
    // Of an older day only its last hour stays: that is how the day ended.
    let by_the_hour = now.saturating_sub(HOURS_DAYS * DAY) / HOUR;
    db.execute(
        "DELETE FROM lives WHERE hour < ?1 AND EXISTS (
             SELECT 1 FROM lives AS later WHERE later.world = lives.world AND later.bot = lives.bot
             AND later.hour > lives.hour AND later.hour / 24 = lives.hour / 24)",
        [by_the_hour as i64],
    )
    .map(|_| ())
}

fn read_peace(db: &Connection, world: &str, now: u64) -> rusqlite::Result<HashMap<String, Pause>> {
    let mut query = db.prepare("SELECT who, began, until, died, mood FROM peace WHERE world = ?1 AND until > ?2")?;
    let rows = query.query_map(params![world, now], |row| {
        Ok((row.get(0)?, Pause { began: row.get(1)?, until: row.get(2)?, died: row.get(3)?, mood: row.get(4)? }))
    })?;
    rows.collect()
}

fn read(db: &Connection, world: &str, now: u64) -> Result<HashMap<String, Remembered>> {
    let mut all: HashMap<String, Remembered> = HashMap::new();
    let mut bonds =
        db.prepare("SELECT bot, name, score, scored_at, helped, hurt, stole, killed FROM bonds WHERE world = ?1")?;
    let rows = bonds.query_map([world], |row| {
        let bond = Bond {
            raw: row.get(2)?,
            scored_at: row.get::<_, i64>(3)? as u64,
            helped: row.get(4)?,
            hurt: row.get(5)?,
            stole: row.get(6)?,
            killed: row.get(7)?,
        };
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, bond))
    })?;
    for row in rows {
        let (bot, name, bond) = row?;
        if !bond.faded(now) {
            all.entry(bot).or_default().bonds.push((name, bond));
        }
    }
    let mut moments =
        db.prepare("SELECT bot, name, what, at, x, y, z FROM moments WHERE world = ?1 ORDER BY at, id")?;
    let rows = moments.query_map([world], |row| {
        let place = match (row.get(4)?, row.get(5)?, row.get(6)?) {
            (Some(x), Some(y), Some(z)) => Some(Position::new(x, y, z)),
            _ => None,
        };
        let (what, at): (String, i64) = (row.get(2)?, row.get(3)?);
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, What::from_storage(&what), at as u64, place))
    })?;
    for row in rows {
        let (bot, name, what, at, place) = row?;
        if let Some(what) = what {
            all.entry(bot).or_default().moments.push(Moment { what, name, at, place });
        }
    }
    let mut depot = db.prepare("SELECT bot, seen, items FROM depot WHERE world = ?1")?;
    let mut rows = depot.query([world])?;
    while let Some(row) = rows.next()? {
        let items = serde_json::from_str(&row.get::<_, String>(2)?)?;
        let contents = Depot { seen: row.get(1)?, items };
        all.entry(row.get::<_, String>(0)?).or_default().depot = Some(contents);
    }
    let mut promotions = db.prepare("SELECT bot, promoted, retry_at, needs_banker FROM promotions WHERE world = ?1")?;
    let rows = promotions.query_map([world], |row| {
        let retry_at = row.get::<_, i64>(2)? as u64;
        let state = Promotion { promoted: row.get(1)?, retry_at, needs_banker: row.get(3)? };
        Ok((row.get::<_, String>(0)?, state))
    })?;
    for row in rows {
        let (bot, state) = row?;
        all.entry(bot).or_default().promotion = state;
    }
    let mut voyages =
        db.prepare("SELECT bot, from_city, to_city, why, at FROM voyages WHERE world = ?1 ORDER BY at, id")?;
    let rows = voyages.query_map([world], |row| {
        let voyage = Voyage { from: row.get(1)?, to: row.get(2)?, why: row.get(3)?, at: row.get::<_, i64>(4)? as u64 };
        Ok((row.get::<_, String>(0)?, voyage))
    })?;
    for row in rows {
        let (bot, voyage) = row?;
        all.entry(bot).or_default().voyages.push(voyage);
    }
    let mut hunts = db.prepare(
        "SELECT bot, x, y, z, died_level, died_at, ran_level, ran_at, experience, gold, earned_at
         FROM hunts WHERE world = ?1",
    )?;
    let rows = hunts.query_map([world], |row| {
        let center = Position::new(row.get(1)?, row.get(2)?, row.get(3)?);
        let hunts = Hunts {
            died_level: row.get(4)?,
            died_at: row.get::<_, i64>(5)? as u64,
            ran_level: row.get(6)?,
            ran_at: row.get::<_, i64>(7)? as u64,
            experience: row.get(8)?,
            gold: row.get(9)?,
            earned_at: row.get::<_, i64>(10)? as u64,
        };
        Ok((row.get::<_, String>(0)?, center, hunts))
    })?;
    for row in rows {
        let (bot, center, hunts) = row?;
        if Hunts::fresh(hunts.died_at.max(hunts.ran_at).max(hunts.earned_at), now) > 0.0 {
            all.entry(bot).or_default().grounds.insert(center, hunts);
        }
    }
    let mut banks = db.prepare("SELECT bot, bank FROM lives WHERE world = ?1 AND bank IS NOT NULL ORDER BY hour")?;
    for row in banks.query_map([world], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))? {
        let (bot, bank) = row?;
        all.entry(bot).or_default().bank = Some(bank);
    }
    Ok(all)
}

/// The thread's whole life: writes what it is handed, and once a day makes a
/// copy of the file.
fn write_down(db: &Connection, path: &Path, world: &str, inbox: &Receiver<Note>) {
    let mut trouble = false;
    let mut backed_up = None;
    loop {
        let now = crate::wardrobe::today();
        if backed_up != Some(now / DAY) {
            backed_up = Some(now / DAY);
            if let Err(error) = tidy(db, now).map_err(anyhow::Error::from).and_then(|()| back_up(db, path, now)) {
                log::line("otbot", format!("no copy of the bots' memory was made: {error:#}"));
            }
        }
        let note = match inbox.recv_timeout(Duration::from_secs(HOUR)) {
            Ok(Note::Close) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => continue,
            Ok(note) => note,
        };
        let written = write(db, world, note);
        // Once is enough: a full disk would say it with every note.
        if let (Err(error), false) = (&written, trouble) {
            log::line("otbot", format!("the bots' memory cannot be written: {error}"));
        }
        trouble = written.is_err();
    }
}

fn write(db: &Connection, world: &str, note: Note) -> rusqlite::Result<()> {
    match note {
        Note::Mood { who, pause, restart } => db.execute(
            "INSERT OR REPLACE INTO peace (world, who, began, until, died, mood)
             VALUES (?1, ?2, ?3, ?4, 0, 1), (?1, ?5, ?3, ?6, 0, 1)",
            params![world, MOOD, pause.began, restart, who, pause.until],
        ),
        Note::Peace { who, pause: Some(p) } => db.execute(
            "INSERT OR REPLACE INTO peace (world, who, began, until, died, mood) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![world, who, p.began, p.until, p.died, p.mood],
        ),
        Note::Peace { who, pause: None } => {
            let remove = "DELETE FROM peace WHERE world = ?1 AND who = ?2";
            db.execute(remove, params![world, who])
        }
        Note::Bond { bot, name, bond } => db.execute(
            "INSERT OR REPLACE INTO bonds (world, bot, who, name, score, scored_at, helped, hurt, stole, killed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                world,
                bot,
                name.to_lowercase(),
                name,
                bond.raw,
                bond.scored_at as i64,
                bond.helped,
                bond.hurt,
                bond.stole,
                bond.killed
            ],
        ),
        Note::Moment { bot, moment: Moment { what, name, at, place } } => db.execute(
            "INSERT INTO moments (world, bot, who, name, what, at, x, y, z)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                world,
                bot,
                name.to_lowercase(),
                name,
                what.stored_as(),
                at as i64,
                place.map(|p| p.x),
                place.map(|p| p.y),
                place.map(|p| p.z)
            ],
        ),
        Note::Diary { name, at, what, area } => db.execute(
            "INSERT INTO diary (world, bot, name, at, what, area) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![world, name.to_lowercase(), name, at as i64, what, area],
        ),
        Note::Life { name, at, standing: Standing { level, experience, gold, bank } } => db.execute(
            "INSERT OR REPLACE INTO lives (world, bot, name, hour, level, experience, gold, bank, deaths)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                     COALESCE((SELECT deaths FROM lives WHERE world = ?1 AND bot = ?2 ORDER BY hour DESC LIMIT 1), 0))",
            params![world, name.to_lowercase(), name, (at / HOUR) as i64, level, experience as i64, gold, bank],
        ),
        Note::Depot { bot, contents } => db.execute(
            "INSERT OR REPLACE INTO depot (world, bot, seen, items) VALUES (?1, ?2, ?3, ?4)",
            params![world, bot, contents.seen, serde_json::to_string(&contents.items).expect("pairs of numbers")],
        ),
        Note::Promotion { bot, state } => db.execute(
            "INSERT OR REPLACE INTO promotions (world, bot, promoted, retry_at, needs_banker)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![world, bot, state.promoted, state.retry_at as i64, state.needs_banker],
        ),
        Note::Voyage { bot, voyage: Voyage { from, to, why, at } } => db.execute(
            "INSERT INTO voyages (world, bot, at, from_city, to_city, why) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![world, bot, at as i64, from, to, why],
        ),
        Note::Hunts { bot, center, hunts } => db.execute(
            "INSERT OR REPLACE INTO hunts
             (world, bot, x, y, z, died_level, died_at, ran_level, ran_at, experience, gold, earned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                world,
                bot,
                center.x,
                center.y,
                center.z,
                hunts.died_level,
                hunts.died_at as i64,
                hunts.ran_level,
                hunts.ran_at as i64,
                hunts.experience,
                hunts.gold,
                hunts.earned_at as i64
            ],
        ),
        Note::Close => Ok(0),
    }
    .map(|_| ())
}

/// Writes a whole and settled copy of the memory file, also while the bots run.
/// A file that is there already is not written over.
pub fn copy(path: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        bail!("{} is there already", to.display());
    }
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("cannot open {}", path.display()))?;
    db.execute("VACUUM INTO ?1", [to.to_string_lossy()]).with_context(|| format!("cannot write {}", to.display()))?;
    for_nobody_else(to)?;
    Ok(())
}

/// Whether this is a whole memory file; an error says what is wrong with it.
pub fn check(path: &Path) -> Result<()> {
    let what = || format!("{} is no memory of the bots", path.display());
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).with_context(what)?;
    let answer: String = db.query_row("PRAGMA integrity_check", [], |row| row.get(0)).with_context(what)?;
    if answer != "ok" {
        bail!("{} is damaged: {answer}", path.display());
    }
    db.query_row("SELECT count(*) FROM diary", [], |_| Ok(())).with_context(what)
}

/// `memory-20812.sqlite` in the folder `backups` beside the file: the number is
/// the day, counted from 1970, so that the names sort by age.
fn back_up(db: &Connection, path: &Path, now: u64) -> Result<()> {
    let anything = "SELECT 1 FROM moments UNION ALL SELECT 1 FROM diary UNION ALL SELECT 1 FROM lives
        UNION ALL SELECT 1 FROM hunts UNION ALL SELECT 1 FROM depot UNION ALL SELECT 1 FROM peace LIMIT 1";
    let empty = db.query_row(anything, [], |_| Ok(())).optional()?.is_none();
    if empty {
        return Ok(());
    }
    let folder = path.with_file_name("backups");
    std::fs::create_dir_all(&folder)?;
    let copy = folder.join(format!("memory-{:06}.sqlite", now / DAY));
    if !copy.exists() {
        db.execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
        for_nobody_else(&copy)?;
    }
    let mut copies: Vec<PathBuf> = std::fs::read_dir(&folder)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| {
            let name = p.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            name.starts_with("memory-") && name.ends_with(".sqlite")
        })
        .collect();
    copies.sort();
    for old in copies.iter().rev().skip(BACKUPS) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("otbot-memory-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("memory.sqlite")
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn moment(what: What, name: &str, at: u64) -> Moment {
        Moment { what, name: name.into(), at, place: Some(Position::new(100, 200, 7)) }
    }

    #[test]
    fn the_attempt_and_the_victims_peace_are_one_note_and_one_write() {
        let (notes, inbox) = channel();
        let mut peace = Peace { notes: Some(notes), ..Peace::default() };
        peace.start_mood("Ember", 10, 100, 30);
        let note = inbox.try_recv().unwrap();
        assert!(inbox.try_recv().is_err());

        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db).unwrap();
        db.execute_batch(
            "CREATE TRIGGER refuse_second BEFORE INSERT ON peace WHEN EXISTS (SELECT 1 FROM peace)
             BEGIN SELECT RAISE(ABORT, 'second row refused'); END;",
        )
        .unwrap();
        assert!(write(&db, "here", note).is_err());
        assert!(read_peace(&db, "here", 10).unwrap().is_empty());
    }

    #[test]
    fn a_crash_in_the_middle_forgets_neither_the_attempt_nor_the_peace() {
        let folder = Folder::new("mood");
        let now = crate::wardrobe::today();
        let mut memory = Memory::open(&folder.file(), "here").unwrap();
        memory.peace.start_mood("Ember", now, now + 2 * HOUR, HOUR);
        // The fight never ends properly.
        drop(memory);
        let mut back = Memory::open(&folder.file(), "here").unwrap();
        back.peace.limit(|_| HOUR);
        assert!(back.peace.holds("Ember", now + HOUR - 1) && !back.peace.holds("Ember", now + HOUR));
        assert!(back.peace.tried_today(now + 2 * HOUR - 1) && !back.peace.tried_today(now + 2 * HOUR));
        assert!(!back.peace.fighting("ember"));
        back.peace.end("Ember", now + 6);
        assert!(!back.peace.holds("Ember", now + 6));
    }

    #[test]
    fn what_was_written_is_there_after_a_restart_and_only_in_its_own_world() {
        let folder = Folder::new("restart");
        let now = crate::wardrobe::today();
        let mut bond = Bond::default();
        bond.note(What::Attacked, now);
        let empty = {
            let memory = Memory::open(&folder.file(), "here").unwrap();
            let (nothing, pen) = memory.of("Mira");
            assert_eq!(nothing, Remembered { grudges_since: Some(memory.grudges_since), ..Remembered::default() });
            pen.unwrap().write(&moment(What::Attacked, "Bruno", now), Some(bond));
            nothing
        };
        let expected = Remembered {
            grudges_since: empty.grudges_since,
            bonds: vec![("Bruno".into(), bond)],
            moments: vec![moment(What::Attacked, "Bruno", now)],
            ..Remembered::default()
        };
        assert_eq!(Memory::open(&folder.file(), "here").unwrap().of("mira").0, expected);
        assert_eq!(Memory::open(&folder.file(), "there").unwrap().of("mira").0, empty);
    }

    #[test]
    fn version_eight_keeps_old_wrongs_but_only_new_ones_can_start_a_hunt() {
        let folder = Folder::new("grudges");
        let file = folder.file();
        let now = crate::wardrobe::today();
        {
            let db = Connection::open(&file).unwrap();
            db.execute_batch(&MIGRATIONS[..8].concat()).unwrap();
            db.execute_batch("PRAGMA user_version = 8").unwrap();
            db.execute("INSERT INTO bonds VALUES ('here', 'bot', 'foe', 'Foe', -9, ?1, 0, 1, 0, 1)", [now]).unwrap();
            for what in ["attacked", "killed"] {
                db.execute(
                    "INSERT INTO moments (world, bot, who, name, what, at) VALUES ('here', 'bot', 'foe', 'Foe', ?1, ?2)",
                    params![what, now - 60],
                ).unwrap();
            }
        }
        let since = {
            let memory = Memory::open(&file, "here").unwrap();
            let (before, pen) = memory.of("Bot");
            assert_eq!(before.moments.len(), 2);
            assert_eq!((before.bonds[0].1.hurt, before.bonds[0].1.killed), (1, 1));
            let since = before.grudges_since.unwrap();
            assert!((now..=crate::wardrobe::today()).contains(&since));
            pen.unwrap().write(&moment(What::Attacked, "Foe", since), None);
            since
        };
        let memory = Memory::open(&file, "here").unwrap();
        let after = memory.of("Bot").0;
        assert_eq!(after.grudges_since, Some(since));
        assert_eq!(after.moments.len(), 3);
        assert_eq!(after.moments[2], moment(What::Attacked, "Foe", since));
        let db = Connection::open(&file).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM grudge_start", [], |row| row.get::<_, u64>(0)).unwrap(), 1);
    }

    #[test]
    fn version_eight_promises_including_a_killers_victim_keep_the_six_second_truce() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(&MIGRATIONS[..8].concat()).unwrap();
        db.execute_batch("PRAGMA user_version = 8").unwrap();
        for who in [MOOD, "ember", "ana"] {
            db.execute("INSERT INTO peace VALUES ('here', ?1, 100, 3700, 0)", [who]).unwrap();
        }
        migrate(&mut db).unwrap();
        let mut peace = Peace { players: read_peace(&db, "here", 100).unwrap(), ..Peace::default() };
        assert!(peace.tried_today(106));
        for name in ["Ember", "Ana"] {
            peace.end(name, 105);
            assert!(peace.holds(name, 105));
            peace.end(name, 106);
            assert!(!peace.holds(name, 106));
        }
    }

    #[test]
    fn a_failed_ninth_migration_leaves_version_eight_without_a_cutoff() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(&MIGRATIONS[..8].concat()).unwrap();
        db.execute_batch("PRAGMA user_version = 8; ALTER TABLE peace ADD COLUMN mood INTEGER").unwrap();
        assert!(migrate(&mut db).is_err());
        assert_eq!(db.query_row("PRAGMA user_version", [], |row| row.get::<_, u64>(0)).unwrap(), 8);
        assert!(db.prepare("SELECT since FROM grudge_start").is_err());
    }

    #[test]
    fn version_seven_keeps_the_bots_and_adds_one_peace_per_world() {
        let folder = Folder::new("peace");
        let file = folder.file();
        let now = crate::wardrobe::today();
        {
            let db = Connection::open(&file).unwrap();
            db.execute_batch(&MIGRATIONS[..7].concat()).unwrap();
            db.execute_batch(
                "PRAGMA user_version = 7;
                 INSERT INTO depot VALUES ('here', 'mira', 102, '[[3,5]]');
                 INSERT INTO lives VALUES ('here', 'mira', 'Mira', 1, 9, 5000, 12, 42, 3);",
            )
            .unwrap();
            let bond = "INSERT INTO bonds VALUES ('here', 'mira', 'ana', 'Ana', -9, ?1, 0, 1, 0, 1)";
            db.execute(bond, [now]).unwrap();
        }
        {
            let mut memory = Memory::open(&file, "here").unwrap();
            let (before, pen) = memory.of("Mira");
            assert_eq!(before.depot, Some(Depot { seen: 102, items: vec![(3, 5)] }));
            assert_eq!(before.bank, Some(42));
            let mut bond = before.bonds[0].1;
            assert_eq!(bond.score(now), -9.0);
            bond.note(What::Avenged, now);
            pen.unwrap().write(&moment(What::Avenged, "Ana", now), Some(bond));
            assert!(memory.peace.begin("Ana", now, 3 * DAY, true));
            assert!(!memory.peace.begin("ANA", now, HOUR, false));
            assert!(memory.peace.begin("Ben", now, HOUR, false));
            assert!(memory.peace.begin("Cam", now - HOUR, HOUR, false));
        }
        assert!(Memory::open(&file, "there").unwrap().peace.players.is_empty());
        {
            let mut memory = Memory::open(&file, "here").unwrap();
            let after = memory.of("Mira").0;
            assert_eq!(after.bonds[0].1.score(now), -4.0);
            assert_eq!(after.moments, [moment(What::Avenged, "Ana", now)]);
            assert_eq!(memory.peace.players.len(), 2);
            assert!(memory.peace.holds("ana", now + 3 * DAY - 1));
            assert!(!memory.peace.holds("Ana", now + 3 * DAY));
            assert!(memory.peace.holds("Ben", now + HOUR - 1));
            assert!(!memory.peace.holds("Ben", now + HOUR));
            memory.peace.end("BeN", now + 59);
            assert!(memory.peace.holds("Ben", now + 59));
            memory.peace.end("BeN", now + 60);
            memory.peace.limit(|died| if died { DAY } else { HOUR });
        }
        let db = Connection::open(&file).unwrap();
        let count: usize = db.query_row("SELECT COUNT(*) FROM peace", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 1);
        let memory = Memory::open(&file, "here").unwrap();
        assert!(!memory.peace.holds("Ben", now));
        assert!(memory.peace.holds("Ana", now + DAY - 1));
        assert!(!memory.peace.holds("Ana", now + DAY));
    }

    #[test]
    fn each_kill_eases_a_grudge_but_never_makes_a_friend() {
        for (raw, expected) in [(-9.0, -4.0), (-3.0, 0.0), (0.0, 0.0), (2.0, 2.0)] {
            let mut bond = Bond { raw, ..Default::default() };
            bond.note(What::Avenged, 0);
            assert_eq!(bond.score(0), expected);
            assert_eq!(bond.helped, 0);
        }
        let mut bond = Bond { raw: -12.0, ..Default::default() };
        bond.note(What::Avenged, 60 * DAY);
        assert_eq!(bond.score(60 * DAY), -1.0);
    }

    #[test]
    fn adding_hunts_keeps_the_rows_from_version_four() {
        let folder = Folder::new("version-four");
        let file = folder.file();
        {
            let db = Connection::open(&file).unwrap();
            db.execute_batch(&MIGRATIONS[..4].concat()).unwrap();
            db.execute_batch(
                "PRAGMA user_version = 4;
                 INSERT INTO lives VALUES ('here', 'mira', 'Mira', 1, 9, 5000, 12, 42, 3);
                 INSERT INTO voyages VALUES (1, 'here', 'mira', 100, 'Westhaven', 'Eastport', 'hunt');",
            )
            .unwrap();
        }
        let remembered = Memory::open(&file, "here").unwrap().of("Mira").0;
        assert_eq!(remembered.bank, Some(42));
        let voyage = Voyage { from: "Westhaven".into(), to: "Eastport".into(), why: "hunt".into(), at: 100 };
        assert_eq!(remembered.voyages, [voyage]);
        assert!(remembered.grounds.is_empty());
        let db = Connection::open(&file).unwrap();
        let version: usize = db.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, MIGRATIONS.len());
    }

    #[test]
    fn version_six_gains_a_box_that_follows_its_owner() {
        let folder = Folder::new("depot");
        let file = folder.file();
        {
            let db = Connection::open(&file).unwrap();
            db.execute_batch(&MIGRATIONS[..6].concat()).unwrap();
            db.execute_batch("PRAGMA user_version = 6; INSERT INTO promotions VALUES ('here', 'other', 1, 0, 0);")
                .unwrap();
        }
        let last = Depot { seen: 102, items: vec![(3, 5), (3, 2)] };
        {
            let memory = Memory::open(&file, "here").unwrap();
            assert!(memory.of("Other").0.promotion.promoted);
            let (before, pen) = memory.of("One");
            assert!(before.depot.is_none());
            let pen = pen.unwrap();
            pen.depot(&Depot { seen: 101, items: vec![(4, 9)] });
            pen.depot(&last);
        }
        rename(&file, "here", &[("One".into(), "Two".into())]).unwrap();
        let memory = Memory::open(&file, "here").unwrap();
        assert_eq!(memory.of("Two").0.depot, Some(last));
        assert!(memory.of("One").0.depot.is_none());
        assert!(Memory::open(&file, "elsewhere").unwrap().of("Two").0.depot.is_none());
    }

    #[test]
    fn a_promotion_and_a_wait_survive_a_restart() {
        let folder = Folder::new("promotion");
        let done = Promotion { promoted: true, ..Promotion::default() };
        let wait = Promotion { promoted: false, retry_at: crate::wardrobe::today() + 10800, needs_banker: true };
        {
            let memory = Memory::open(&folder.file(), "here").unwrap();
            memory.of("Mira").1.unwrap().promotion(done);
            memory.of("Sam").1.unwrap().promotion(wait);
        }
        let memory = Memory::open(&folder.file(), "here").unwrap();
        assert_eq!(memory.of("mira").0.promotion, done);
        assert_eq!(memory.of("Sam").0.promotion, wait);
        drop(memory);
        assert_eq!(Memory::open(&folder.file(), "there").unwrap().of("Mira").0.promotion, Promotion::default());
    }

    #[test]
    fn one_bots_hunts_survive_a_restart_and_fade_separately() {
        let folder = Folder::new("hunts");
        let center = Position::new(100, 200, 7);
        let now = crate::wardrobe::today();
        let mut hunts = Hunts { died_level: 12, died_at: now - 60 * DAY, ..Hunts::default() };
        {
            let memory = Memory::open(&folder.file(), "here").unwrap();
            let pen = memory.of("Mira").1.unwrap();
            hunts.earned(100.0, 40.0, 0.25, now);
            pen.hunted(center, hunts);
            hunts.earned(200.0, 20.0, 0.25, now);
            (hunts.ran_level, hunts.ran_at) = (14, now);
            pen.hunted(center, hunts);
        }
        let memory = Memory::open(&folder.file(), "here").unwrap();
        let grounds = memory.of("mira").0.grounds;
        assert_eq!(grounds, HashMap::from([(center, hunts)]));
        assert_eq!((hunts.experience, hunts.gold), (125.0, 35.0));
        assert_eq!(Hunts::fresh(hunts.died_at, now), 0.5);
        assert_eq!(Hunts::fresh(hunts.earned_at, now), 1.0);
        assert!(memory.of("Bo").0.grounds.is_empty());
        drop(memory);
        assert!(Memory::open(&folder.file(), "there").unwrap().of("Mira").0.grounds.is_empty());
    }

    #[test]
    fn a_renamed_bot_keeps_its_life_and_its_friends() {
        let folder = Folder::new("rename");
        let now = crate::wardrobe::today();
        let mut bond = Bond::default();
        bond.note(What::Helped, now);
        let standing = Standing { level: 9, experience: 5000, gold: 12, bank: Some(3) };
        let voyage = Voyage { from: "Thais".into(), to: "Carlin".into(), why: "friend".into(), at: now };
        {
            let memory = Memory::open(&folder.file(), "w").unwrap();
            for (bot, friend) in [("Bot One", "Bot Two"), ("Bot Two", "Bot One"), ("Bot Two", "Ana")] {
                memory.of(bot).1.unwrap().write(&moment(What::Helped, friend, now), Some(bond));
            }
            memory.diary("Bot One").note("hunted with Bot Two and Bot Twofold", Some("Thais"));
            memory.diary("Bot One").standing(standing);
            memory.of("Bot One").1.unwrap().sailed(&voyage);
        }
        let names = [("Bot One".to_string(), "Edda Rook".to_string()), ("Bot Two".into(), "Tam Hollis".into())];
        assert_eq!(rename(&folder.file(), "elsewhere", &names).unwrap(), Vec::<String>::new());
        assert_eq!(rename(&folder.file(), "w", &names).unwrap(), ["Edda Rook", "Tam Hollis"]);
        assert_eq!(rename(&folder.file(), "w", &names).unwrap(), Vec::<String>::new(), "only once");

        let memory = Memory::open(&folder.file(), "w").unwrap();
        let friends = |bot: &str| memory.of(bot).0.bonds.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(friends("Edda Rook"), ["Tam Hollis"]);
        assert_eq!(memory.of("Edda Rook").0.bank, Some(3), "it knows what it has in the bank");
        assert_eq!(friends("Tam Hollis"), ["Ana", "Edda Rook"]);
        assert_eq!(memory.of("Edda Rook").0.moments, [moment(What::Helped, "Tam Hollis", now)]);
        assert_eq!(memory.of("Edda Rook").0.voyages, [voyage]);
        assert_eq!(
            memory.of("Bot One").0,
            Remembered { grudges_since: Some(memory.grudges_since), ..Remembered::default() }
        );
        let db = Connection::open(folder.file()).unwrap();
        let text = |sql: &str| db.query_row(sql, [], |row| row.get::<_, String>(0)).unwrap();
        assert_eq!(text("SELECT what FROM diary WHERE bot = 'edda rook'"), "hunted with Tam Hollis and Bot Twofold");
        assert_eq!(text("SELECT name FROM lives WHERE bot = 'edda rook' AND level = 9"), "Edda Rook");
        let copies = std::fs::read_dir(&folder.0).unwrap().flatten();
        let copies = copies.filter(|f| f.file_name().to_string_lossy().starts_with("memory-before-rename-"));
        assert_eq!(copies.count(), 1, "a copy from before");
    }

    #[test]
    fn it_fades_slowly_and_is_forgotten_in_the_end() {
        let mut bond = Bond::default();
        bond.note(What::Attacked, 0);
        assert_eq!(bond.score(HOUR - 1), -3.0);
        assert!((bond.score(60 * DAY) + 1.5).abs() < 1e-9);
        assert!(!bond.faded(300 * DAY) && bond.faded(400 * DAY));
        // Something new adds to what is left.
        bond.note(What::Attacked, 60 * DAY);
        assert!((bond.score(60 * DAY) + 4.5).abs() < 1e-9);
        assert_eq!(bond.hurt, 2);
    }

    #[test]
    fn hunts_and_gifts_count_and_even_the_best_friend_can_lose_it_all() {
        let mut bond = Bond::default();
        bond.note(What::Hunted, 0);
        assert_eq!((bond.score(0), bond.helped), (0.5, 0));
        bond.note(What::Healed, 0);
        bond.note(What::Gave, 0);
        assert_eq!((bond.score(0), bond.helped), (2.5, 2));
        (0..100).for_each(|_| bond.note(What::Hunted, 0));
        assert_eq!(bond.score(0), BEST);
        bond.note(What::Attacked, 0);
        bond.note(What::Killed, 0);
        assert_eq!(bond.score(0), 1.0);
        assert!(What::ALL
            .iter()
            .filter(|&&what| what != What::TookLoot)
            .all(|what| What::parse(what.name()) == Some(*what)));
    }

    #[test]
    fn older_theft_notes_keep_their_public_name_but_supply_no_proof() {
        assert!(What::ALL.iter().all(|what| What::from_storage(what.stored_as()) == Some(*what)));
        assert_eq!(What::from_storage("stole"), Some(What::TookLoot));
        assert_eq!(What::parse("stole"), Some(What::Stole));
        assert_eq!(What::TookLoot.name(), What::Stole.name());
    }

    #[test]
    fn the_story_counts_a_death_after_the_diary_has_forgotten_it() {
        let folder = Folder::new("deaths");
        let file = folder.file();
        {
            let memory = Memory::open(&file, "here").unwrap();
            let diary = memory.diary("Bot One");
            let standing = Standing { level: 9, experience: 5000, gold: 12, bank: None };
            diary.standing(standing);
            diary.note("died", None);
            diary.standing(standing);
        }
        let db = Connection::open(&file).unwrap();
        tidy(&db, crate::wardrobe::today() + 200 * DAY).unwrap();
        let story = crate::story::tell(&file, "here", Some("Bot One"), &Default::default()).unwrap();
        assert!(!story.contains("Bot One died"), "{story}");
        assert!(story.contains("died once"), "{story}");
    }

    #[test]
    fn details_go_after_half_a_year_and_a_copy_is_made_every_day() {
        let folder = Folder::new("tidy");
        let now = crate::wardrobe::today();
        let write = |at| {
            Memory::open(&folder.file(), "w").unwrap().of("Bo").1.unwrap().write(&moment(What::Stole, "Ana", at), None)
        };
        write(now - 200 * DAY);
        write(now);
        let memory = Memory::open(&folder.file(), "w").unwrap();
        assert_eq!(memory.of("bo").0.moments, [moment(What::Stole, "Ana", now)]);
        drop(memory);
        let db = Connection::open(folder.file()).unwrap();
        for day in 1..=9 {
            back_up(&db, &folder.file(), now + day * DAY).unwrap();
        }
        assert_eq!(std::fs::read_dir(folder.0.join("backups")).unwrap().count(), BACKUPS);
        // And one more whenever somebody asks, also while the file is in use.
        let whole = folder.0.join("copy.sqlite");
        copy(&folder.file(), &whole).unwrap();
        assert!(copy(&folder.file(), &whole).is_err(), "never over another");
        drop(db);
        assert_eq!(Memory::open(&whole, "w").unwrap().of("bo").0.moments.len(), 1);
    }

    #[test]
    fn a_file_from_the_future_is_left_alone() {
        let folder = Folder::new("future");
        Connection::open(folder.file()).unwrap().execute_batch("PRAGMA user_version = 99").unwrap();
        let error = Memory::open(&folder.file(), "w").err().expect("refused");
        assert!(format!("{error:#}").contains("newer version"), "{error:#}");
    }
}
