//! Writes down how the bots play. Off unless the config says otherwise, and then
//! it costs a bot one look at an empty place.
//!
//! A bot only compares, puts a line together and drops it into a queue that never
//! makes it wait; a thread of its own does the writing. When the queue is full the
//! line is lost, and the recording says that something is missing there. Names of
//! players and what is said end here, on the bot's side: neither is ever handed on.

use super::{Did, From, Header, Line, Saw, What, VERSION};
use crate::api::now_ms;
use crate::config::Learning;
use crate::knowledge::Knowledge;
use crate::log;
use crate::world::{Event, World};
use anyhow::{Context, Result};
use ot_game::deed::Speech;
use ot_game::report::Voice;
use ot_game::{CreatureKind, Deed, Place, Slot};
use std::cell::Cell;
use std::collections::HashMap;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Lines that may wait for the thread that writes.
const QUEUE: usize = 4096;
/// What was written reaches the disk after so long without anything new.
const FLUSH: Duration = Duration::from_secs(2);
const ENDING: &str = ".jsonl";

enum Note {
    /// A new file of this name; the number stands for it in the notes that follow.
    Begin {
        file: u64,
        name: String,
    },
    Line {
        file: u64,
        text: String,
    },
    End {
        file: u64,
    },
    /// Everything before this is written; then the thread ends.
    Close,
}

/// Where the recordings of all bots come from. The default one records nothing.
#[derive(Default)]
pub struct Recorder {
    thread: Option<(SyncSender<Note>, JoinHandle<()>)>,
    /// How many bytes a file may have before the next one is begun.
    most_bytes: usize,
    files: Rc<Cell<u64>>,
}

impl Recorder {
    /// `runtime` is the runtime folder; nothing is made in it unless recording is on.
    pub fn open(config: &Learning, runtime: &Path) -> Result<Self> {
        if !config.record {
            return Ok(Self::default());
        }
        let dir = runtime.join("recordings");
        private_folder(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
        let (notes, inbox) = sync_channel(QUEUE);
        let keep = config.keep_files;
        let thread =
            std::thread::Builder::new().name("recorder".into()).spawn(move || write_down(&dir, keep, &inbox))?;
        Ok(Self { thread: Some((notes, thread)), most_bytes: config.file_mb * 1_000_000, files: Rc::default() })
    }

    /// The recording of one session of this bot.
    pub fn of(&self, bot: &str) -> Recording {
        Recording(self.thread.as_ref().map(|(notes, _)| {
            Box::new(Session {
                bot: bot.to_string(),
                notes: notes.clone(),
                most_bytes: self.most_bytes,
                files: Rc::clone(&self.files),
                began: now_ms(),
                file: None,
            })
        }))
    }
}

impl Drop for Recorder {
    /// The program ends when everything is written down.
    fn drop(&mut self) {
        if let Some((notes, thread)) = self.thread.take() {
            let _ = notes.send(Note::Close);
            let _ = thread.join();
        }
    }
}

/// One session as it is recorded, or nothing at all.
pub struct Recording(Option<Box<Session>>);

impl Recording {
    /// What the last packets showed.
    pub fn saw(&mut self, world: &World, events: &[Event]) {
        if let Some(session) = &mut self.0 {
            session.saw(world, events);
        }
    }

    /// What the bot is about to do.
    pub fn did(&mut self, deed: &Deed, world: &World, knowledge: &Knowledge) {
        if let Some(session) = &mut self.0 {
            session.did(deed, world, knowledge);
        }
    }
}

struct Session {
    bot: String,
    notes: SyncSender<Note>,
    most_bytes: usize,
    files: Rc<Cell<u64>>,
    /// In milliseconds since 1970.
    began: u64,
    file: Option<Open>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.end();
    }
}

/// The file a session is writing, and what has been told in it.
struct Open {
    file: u64,
    bot: String,
    notes: SyncSender<Note>,
    since: Instant,
    bytes: usize,
    /// A line was lost, and nothing has said so yet.
    lost: bool,
    /// Health and mana in hundredths, and the level.
    me: (Option<u32>, Option<u32>, u16),
    /// The last number given out.
    numbered: u32,
    /// The numbers of this file: monsters and NPCs by the id the server gave
    /// them, players by name.
    creatures: HashMap<u32, u32>,
    players: HashMap<String, u32>,
}

impl Session {
    /// The open file; a new one when there is none yet or the last one is full.
    /// `None` before the bot stands anywhere, and when a new one cannot be had now.
    fn open(&mut self, world: &World) -> Option<&mut Open> {
        world.pos?;
        if self.file.as_ref().is_some_and(|file| file.bytes >= self.most_bytes) {
            self.end();
        }
        if self.file.is_none() {
            self.begin(world);
        }
        self.file.as_mut()
    }

    fn begin(&mut self, world: &World) {
        let (file, now) = (self.files.get(), now_ms());
        let name = format!("{now:013}-{}{ENDING}", for_a_file_name(&self.bot));
        if self.notes.try_send(Note::Begin { file, name }).is_err() {
            return;
        }
        self.files.set(file + 1);
        let mut open = Open::new(file, &self.bot, self.notes.clone());
        let header = Header { learning: VERSION, began: now, session: Some(self.began), by: Some("bot".into()) };
        // Without its first line a file is worth nothing.
        if !open.send(serde_json::to_string(&header).unwrap_or_default()) {
            return self.end_of(file);
        }
        open.me(world, true);
        let mut around: Vec<u32> = world.visible_creatures().map(|c| c.id).collect();
        around.sort_unstable();
        for id in around {
            open.creature(world, id);
        }
        self.file = Some(open);
    }

    fn end(&mut self) {
        if let Some(open) = self.file.take() {
            self.end_of(open.file);
        }
    }

    fn end_of(&self, file: u64) {
        // Lost in a full queue it does no harm: the file is closed with the others.
        let _ = self.notes.try_send(Note::End { file });
    }

    fn saw(&mut self, world: &World, events: &[Event]) {
        let before = self.file.as_ref().map(|open| open.file);
        let Some(open) = self.open(world) else { return };
        // A new file has just told of everybody in view.
        let fresh = before != Some(open.file);
        for event in events {
            match event {
                Event::SelfMoved { to, .. } => open.line(What::Saw(Saw::Step { to: *to })),
                Event::CreatureAppeared { id } if !fresh => open.creature(world, *id),
                Event::CreatureGone { id } => {
                    if let Some(id) = open.met(world, *id) {
                        open.line(What::Saw(Saw::Gone { id }));
                    }
                }
                Event::CreatureHealth { id, new, .. } if *id != world.player_id => {
                    let known = open.creatures.contains_key(id);
                    match open.number(world, *id) {
                        Some(id) if known => {
                            let health = Some(f64::from(*new) / 100.0);
                            let what = Saw::Creature { id, kind: None, name: None, place: None, health };
                            open.line(What::Saw(what));
                        }
                        _ => open.creature(world, *id),
                    }
                }
                // That somebody spoke, and nothing of what was said or by whom.
                Event::Heard { speaker, class, .. }
                    if !matches!(class, Voice::MonsterSay | Voice::MonsterYell)
                        && !speaker.eq_ignore_ascii_case(&open.bot) =>
                {
                    let id = open.speaker(world, speaker);
                    open.line(What::Saw(Saw::Spoke { id }));
                }
                Event::Died => open.line(What::Saw(Saw::Died)),
                _ => {}
            }
        }
        open.me(world, false);
    }

    fn did(&mut self, deed: &Deed, world: &World, knowledge: &Knowledge) {
        let Some(open) = self.open(world) else { return };
        if let Some(did) = open.in_words(deed, world, knowledge) {
            open.line(What::Did(did));
        }
    }
}

impl Open {
    fn new(file: u64, bot: &str, notes: SyncSender<Note>) -> Self {
        Self {
            file,
            bot: bot.to_string(),
            notes,
            since: Instant::now(),
            bytes: 0,
            lost: false,
            me: (None, None, 0),
            numbered: super::ONESELF,
            creatures: HashMap::new(),
            players: HashMap::new(),
        }
    }

    /// Never waits. False when the line was lost.
    fn send(&mut self, text: String) -> bool {
        let bytes = text.len() + 1;
        let sent = self.notes.try_send(Note::Line { file: self.file, text }).is_ok();
        self.bytes += if sent { bytes } else { 0 };
        sent
    }

    fn line(&mut self, what: What) {
        let t = u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX);
        let text = |what| serde_json::to_string(&Line { t, what }).unwrap_or_default();
        if self.lost {
            if !self.send(text(What::Saw(Saw::Gap))) {
                return;
            }
            // Nobody knows what got lost: how the bot is and whom it sees is told anew.
            self.me = (None, None, 0);
            self.creatures.clear();
        }
        self.lost = !self.send(text(what));
    }

    /// How the bot itself is: everything the first time, then what has changed.
    fn me(&mut self, world: &World, whole: bool) {
        let stats = &world.stats;
        let hundredths = |now: u32, most: u32| (most > 0).then(|| (f64::from(now) * 100.0 / f64::from(most)) as u32);
        let new = (hundredths(stats.health, stats.max_health), hundredths(stats.mana, stats.max_mana), stats.level);
        let old = std::mem::replace(&mut self.me, new);
        if !whole && old == new {
            return;
        }
        let share = |old: Option<u32>, new: Option<u32>| new.filter(|_| old != new).map(|new| f64::from(new) / 100.0);
        let what = Saw::Me {
            place: world.pos.filter(|_| whole),
            health: share(old.0, new.0),
            mana: share(old.1, new.1),
            level: Some(new.2).filter(|level| *level != old.2),
        };
        self.line(What::Saw(what));
    }

    /// All there is to tell of a creature in view.
    fn creature(&mut self, world: &World, id: u32) {
        let Some(c) = world.creatures.get(&id).filter(|_| id != world.player_id) else { return };
        let Some(number) = self.number(world, id) else { return };
        let what = Saw::Creature {
            id: number,
            kind: Some(c.kind),
            name: (c.kind != CreatureKind::Player).then(|| c.name.clone()),
            place: Some(c.pos),
            health: Some(f64::from(c.health_percent) / 100.0),
        };
        self.line(What::Saw(what));
    }

    /// The number of a creature that a line is about to name, which is told of
    /// first if the file does not know it yet.
    fn met(&mut self, world: &World, id: u32) -> Option<u32> {
        if id != world.player_id && !self.creatures.contains_key(&id) {
            self.creature(world, id);
        }
        self.number(world, id)
    }

    /// The number this file has for a creature: 0 for the bot itself.
    fn number(&mut self, world: &World, id: u32) -> Option<u32> {
        if id == world.player_id {
            return Some(super::ONESELF);
        }
        if let Some(number) = self.creatures.get(&id) {
            return Some(*number);
        }
        let creature = world.creatures.get(&id)?;
        let number = match creature.kind {
            CreatureKind::Player => self.player(&creature.name),
            CreatureKind::Monster | CreatureKind::Npc => self.next(),
        };
        self.creatures.insert(id, number);
        Some(number)
    }

    /// The same number for the same name, seen or only heard.
    fn player(&mut self, name: &str) -> u32 {
        let name = name.to_lowercase();
        if let Some(number) = self.players.get(&name) {
            return *number;
        }
        let number = self.next();
        self.players.insert(name, number);
        number
    }

    /// The next free number.
    fn next(&mut self) -> u32 {
        self.numbered += 1;
        self.numbered
    }

    /// Whoever of this name is in sight; otherwise it is a player somewhere else.
    fn speaker(&mut self, world: &World, name: &str) -> Option<u32> {
        let seen = world.visible_creatures().find(|c| c.name.eq_ignore_ascii_case(name)).map(|c| c.id);
        match seen {
            Some(id) => self.met(world, id),
            None if name.is_empty() => None,
            None => Some(self.player(name)),
        }
    }

    /// A deed in the words of the format; `None` for what is not recorded.
    fn in_words(&mut self, deed: &Deed, world: &World, knowledge: &Knowledge) -> Option<Did> {
        let named = |id: u16| Some(world.items().name(id).to_string()).filter(|name| !name.is_empty());
        let on_map = |place: &Place| match place {
            Place::Ground { pos, .. } => Some(*pos),
            _ => None,
        };
        Some(match deed {
            Deed::Walk(way) => Did::Walk { way: Some(*way), to: None },
            Deed::AutoWalk(ways) => {
                let to = ways.iter().try_fold(world.pos?, |at, way| at.step(*way))?;
                Did::Walk { way: None, to: Some(to) }
            }
            Deed::Turn(way) => Did::Turn { way: *way },
            Deed::Attack(0) => Did::StopAttack,
            Deed::Attack(id) => Did::Attack { id: self.met(world, *id)? },
            // The words of a spell, and only those: everything else is talk.
            Deed::Say(Speech::Say(text)) => {
                let Some(words) = knowledge.cast_words(text) else { return Some(Did::Say) };
                let heals = knowledge.healing.iter().any(|spell| spell.words.eq_ignore_ascii_case(words));
                Did::Cast { spell: words.to_string(), heals }
            }
            Deed::Say(_) => Did::Say,
            Deed::UseItem { at, item_id, .. } => {
                Did::Use { item: named(*item_id)?, place: on_map(at), on: None, heals: false }
            }
            Deed::UseItemWith { from_item_id, to, .. } => {
                Did::Use { item: named(*from_item_id)?, place: on_map(to), on: None, heals: false }
            }
            // The only thing a bot uses on itself is a potion against its wounds.
            Deed::UseOnCreature { item_id, creature_id, .. } => Did::Use {
                item: named(*item_id)?,
                place: None,
                on: self.met(world, *creature_id),
                heals: *creature_id == world.player_id,
            },
            Deed::MoveThing { from, to, item_id, count } => {
                let from = match (from, to) {
                    (Place::Ground { .. }, to) if !to.on_the_ground() => From::Ground,
                    (Place::Held { .. }, Place::Worn(Slot::Back)) => From::Container,
                    _ => return None,
                };
                Did::Take { item: named(*item_id)?, count: u32::from(*count), from }
            }
            Deed::ShopBuy { item_id, amount, .. } => Did::Buy { item: named(*item_id)?, count: u32::from(*amount) },
            Deed::ShopSell { item_id, amount, .. } => Did::Sell { item: named(*item_id)?, count: u32::from(*amount) },
            Deed::Logout => Did::Leave,
            _ => return None,
        })
    }
}

/// "Ana Lind" is "ana-lind".
fn for_a_file_name(name: &str) -> String {
    name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

fn private_folder(dir: &Path) -> std::io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn private_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// The thread that writes. A disk that is full or gone costs the recording, not
/// the bots.
fn write_down(dir: &Path, keep: usize, inbox: &Receiver<Note>) {
    let mut open: HashMap<u64, (PathBuf, BufWriter<File>)> = HashMap::new();
    let complain = |path: &Path, error: std::io::Error| {
        log::line("recorder", format!("cannot write {}: {error}", path.display()));
    };
    loop {
        match inbox.recv_timeout(FLUSH) {
            Ok(Note::Begin { file, name }) => {
                let path = dir.join(name);
                match private_file(&path) {
                    Ok(new) => {
                        open.insert(file, (path, BufWriter::new(new)));
                        let in_use: Vec<&Path> = open.values().map(|(path, _)| path.as_path()).collect();
                        if let Err(error) = tidy(dir, keep, &in_use) {
                            log::line("recorder", format!("cannot tidy {}: {error}", dir.display()));
                        }
                    }
                    Err(error) => complain(&path, error),
                }
            }
            Ok(Note::Line { file, text }) => {
                let Some((path, out)) = open.get_mut(&file) else { continue };
                if let Err(error) = writeln!(out, "{text}") {
                    complain(path, error);
                    open.remove(&file);
                }
            }
            // Dropping the writer writes what it still holds.
            Ok(Note::End { file }) => drop(open.remove(&file)),
            Err(RecvTimeoutError::Timeout) => {
                open.values_mut().for_each(|(_, out)| drop(out.flush()));
            }
            Ok(Note::Close) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Removes the oldest recordings beyond `keep`, never one that is being written.
/// The names begin with the time, so the oldest come first; whatever does not
/// look like a recording is somebody else's and stays.
fn tidy(dir: &Path, keep: usize, in_use: &[&Path]) -> std::io::Result<()> {
    let ours = |path: &Path| {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let time = name.split('-').next().unwrap_or_default();
        name.ends_with(ENDING) && time.len() == 13 && time.bytes().all(|b| b.is_ascii_digit())
    };
    let mut all: Vec<PathBuf> =
        std::fs::read_dir(dir)?.filter_map(|entry| Some(entry.ok()?.path())).filter(|path| ours(path)).collect();
    all.sort_unstable();
    let too_many = all.len().saturating_sub(keep);
    for path in all.iter().filter(|path| !in_use.contains(&path.as_path())).take(too_many) {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ot_game::report::{PlayerStats, Report, Speak, TileData};
    use ot_game::{Direction, Position, Thing};

    const SPELL: &str = "exura ico";

    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("otbot-record-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn files(&self) -> Vec<PathBuf> {
            let entries = std::fs::read_dir(self.0.join("recordings"));
            let mut files: Vec<PathBuf> =
                entries.map(|all| all.map(|entry| entry.unwrap().path()).collect()).unwrap_or_default();
            files.sort();
            files
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The bot "Me" on a tile, with "Ana Lind" next to it.
    fn world() -> World {
        use crate::world::tests::{creature, item_types, ME};
        let mut world = World::new(item_types(), crate::profile::rules());
        let mut events = Vec::new();
        world.apply(Report::SelfAppear { player_id: ME, can_report_bugs: false }, 0.0, &mut events);
        let tile = |x: u16, who: Thing| TileData { pos: Position::new(x, 100, 7), things: vec![who] };
        let tiles = vec![tile(100, creature(ME, "Me", true, 0)), tile(101, creature(ME + 1, "Ana Lind", true, 0))];
        world.apply(Report::MapDescription { center: Position::new(100, 100, 7), tiles }, 0.0, &mut events);
        let stats = PlayerStats { health: 50, max_health: 200, level: 8, ..PlayerStats::default() };
        world.apply(Report::Stats(stats), 0.0, &mut events);
        world
    }

    fn heard(speaker: &str, class: Voice, text: &str) -> Event {
        let mut events = Vec::new();
        let speak = Speak {
            statement_id: 1,
            speaker: speaker.into(),
            level: 1,
            class,
            pos: None,
            channel: None,
            text: text.into(),
        };
        world().apply(Report::Speak(speak), 0.0, &mut events);
        events.remove(0)
    }

    fn on(file_mb: usize, keep_files: usize) -> Learning {
        Learning { record: true, file_mb, keep_files }
    }

    #[test]
    fn switched_off_it_leaves_no_trace() {
        let folder = Folder::new("off");
        let recorder = Recorder::open(&Learning::default(), &folder.0).unwrap();
        recorder.of("Me").saw(&world(), &[]);
        drop(recorder);
        assert!(!folder.0.exists());
    }

    #[test]
    fn neither_what_is_said_nor_who_players_are_gets_into_the_file() {
        let folder = Folder::new("private");
        let recorder = Recorder::open(&on(1, 5), &folder.0).unwrap();
        let mut know = Knowledge::default();
        let spell = ot_data::Spell { words: SPELL.into(), ..Default::default() };
        let mut spells = ot_data::Spells::default();
        spells.add(spell);
        know.learn_spells(&spells);
        let world = world();
        let mut recording = recorder.of("Me");
        let step = Event::SelfMoved { from: Position::new(99, 100, 7), to: Position::new(100, 100, 7) };
        let events = [
            heard("Ana Lind", Voice::Say, "my secret plan"),
            heard("Bruno", Voice::Private, "psst"),
            heard("ana lind", Voice::Say, "again"),
            heard("Me", Voice::Say, "own words"),
            step,
        ];
        recording.saw(&world, &events);
        for speech in [Speech::Say("hey Ana Lind".into()), Speech::Private { to: "Bruno".into(), text: SPELL.into() }] {
            recording.did(&Deed::Say(speech), &world, &know);
        }
        recording.did(&Deed::Say(Speech::Say(SPELL.into())), &world, &know);
        recording.did(&Deed::Walk(Direction::East), &world, &know);
        drop((recording, recorder));

        let files = folder.files();
        assert_eq!(files.len(), 1);
        let text = std::fs::read_to_string(&files[0]).unwrap();
        for private in ["Ana", "ana", "Bruno", "Me\"", "secret", "psst", "again", "own words", "hey"] {
            assert!(!text.contains(private), "{private} is in {text}");
        }
        let lines: Vec<serde_json::Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines[1]["health"], 0.25);
        assert_eq!((&lines[2]["kind"], &lines[2]["id"]), (&"player".into(), &1.into()));
        let spoke: Vec<_> = lines.iter().filter(|line| line["saw"] == "spoke").map(|line| &line["id"]).collect();
        assert_eq!(spoke, [1, 2, 1], "the same somebody has the same number");
        let did: Vec<_> = lines.iter().filter_map(|line| line["did"].as_str()).collect();
        assert_eq!(did, ["say", "say", "cast", "walk"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&files[0]).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn a_full_file_is_followed_by_the_next_and_the_oldest_go() {
        let folder = Folder::new("full");
        let recordings = folder.0.join("recordings");
        std::fs::create_dir_all(&recordings).unwrap();
        for name in ["1000000000000-old.jsonl", "1000000000001-older.jsonl", "notes.jsonl"] {
            std::fs::write(recordings.join(name), "").unwrap();
        }
        let mut recorder = Recorder::open(&on(1, 3), &folder.0).unwrap();
        recorder.most_bytes = 2000;
        let (world, know) = (world(), Knowledge::default());
        let mut recording = recorder.of("Me");
        while recorder.files.get() < 3 {
            recording.did(&Deed::Walk(Direction::East), &world, &know);
            // Two files begun in the same millisecond would have one name.
            std::thread::sleep(Duration::from_millis(1));
        }
        drop((recording, recorder));
        let files = folder.files();
        let names: Vec<_> = files.iter().map(|path| path.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(names.len(), 4, "three recordings and what is not one: {names:?}");
        assert!(names.contains(&"notes.jsonl") && !names.iter().any(|name| name.contains("old")), "{names:?}");
        let headers = files.iter().filter(|path| !path.ends_with("notes.jsonl")).map(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            assert!(text.len() < 2200, "{}", text.len());
            serde_json::from_str::<Header>(text.lines().next().unwrap()).unwrap()
        });
        let sessions: std::collections::HashSet<_> = headers.map(|header| header.session.unwrap()).collect();
        assert_eq!(sessions.len(), 1, "all of one session");
    }

    #[test]
    fn a_queue_that_is_full_costs_lines_and_the_recording_says_so() {
        let (notes, inbox) = sync_channel(3);
        let mut open = Open::new(0, "Me", notes);
        for _ in 0..5 {
            open.line(What::Did(Did::Say));
        }
        let texts = || -> Vec<String> {
            inbox.try_iter().map(|note| if let Note::Line { text, .. } = note { text } else { String::new() }).collect()
        };
        assert_eq!(texts().len(), 3);
        open.line(What::Did(Did::Say));
        let after = texts();
        assert!(after.len() == 2 && after[0].contains("gap") && after[1].contains("say"), "{after:?}");
        // How the bot is was told before the gap, and is told again after it.
        let world = world();
        open.me(&world, false);
        assert_eq!(texts().len(), 1);
        open.me(&world, false);
        assert_eq!(texts().len(), 0, "nothing new");
        open.lost = true;
        open.line(What::Did(Did::Say));
        texts();
        open.me(&world, false);
        assert!(texts()[0].contains("\"health\":0.25"));
    }
}
