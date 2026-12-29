//! The read-only HTTP API: what the bots do and see, for a dashboard on this
//! machine. `docs/api.md` describes it.
//!
//! It must never slow a bot down. So it has a thread of its own, and the bots
//! drop their notes into a queue that never makes them wait: when it is full,
//! the note is lost and the bot tells everything afresh a moment later. What a
//! slow reader costs is paid in that other thread only. Nothing goes the other
//! way: there is no way to tell a bot anything from here.

pub mod fake;
pub mod http;
pub mod model;
pub mod stories;
pub mod view;
pub mod watch;

use anyhow::{Context, Result};
use model::{Model, Note, Told};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

/// The version in the address.
pub const VERSION: &str = "v1";
/// Notes that may wait for the API's thread.
const QUEUE: usize = 4096;
/// Messages a reader of the stream may be behind.
const BEHIND: usize = 1024;
/// Steps and creatures are gathered for this long.
const GATHER: Duration = Duration::from_millis(100);
/// The file of events is cut down to those that are kept after so many new ones.
const LINES_BEFORE_TIDYING: usize = 10_000;

/// Milliseconds since 1970.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Where the bots drop their notes. Without an API it takes them and forgets them.
#[derive(Clone, Default)]
pub struct Feed(Option<mpsc::Sender<Note>>);

impl Feed {
    pub fn is_on(&self) -> bool {
        self.0.is_some()
    }

    /// Never waits. False when the note was lost.
    pub fn send(&self, note: Note) -> bool {
        self.0.as_ref().is_none_or(|queue| queue.try_send(note).is_ok())
    }
}

/// Opens the API on this machine's own address, and nowhere else. `events` is
/// the file that carries what happened from one run of the program to the next.
pub fn open(port: u16, events: Option<PathBuf>) -> Result<(Feed, std::net::SocketAddr)> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .with_context(|| format!("cannot open the API on 127.0.0.1:{port}"))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let (queue, notes) = mpsc::channel(QUEUE);
    std::thread::Builder::new().name("api".into()).spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        match runtime {
            Ok(runtime) => tokio::task::LocalSet::new().block_on(&runtime, run(listener, notes, events)),
            Err(error) => crate::log::line("api", format!("cannot start: {error}")),
        }
    })?;
    Ok((Feed(Some(queue)), address))
}

async fn run(listener: std::net::TcpListener, mut notes: mpsc::Receiver<Note>, file: Option<PathBuf>) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
    let mut diary = Diary::open(file);
    let mut model = Model::default();
    model.remember(diary.read());
    diary.tidy(&model);
    let shared = Rc::new(http::Shared {
        model: RefCell::new(model),
        stream: broadcast::channel(BEHIND).0,
        readers: Cell::new(0),
    });
    let mut gather = tokio::time::interval(GATHER);
    gather.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            note = notes.recv() => {
                // The program is over.
                let Some(note) = note else { return };
                let message = shared.model.borrow_mut().take(note);
                if let Some(message) = message {
                    if message.id.is_some() {
                        diary.write(&message.data);
                        if diary.lines > LINES_BEFORE_TIDYING {
                            diary.tidy(&shared.model.borrow());
                        }
                    }
                    let _ = shared.stream.send(message);
                }
            }
            _ = gather.tick() => {
                let messages = shared.model.borrow_mut().gathered(now_ms());
                for message in messages {
                    let _ = shared.stream.send(message);
                }
            }
            Ok((stream, _)) = listener.accept() => {
                tokio::task::spawn_local(http::serve(stream, Rc::clone(&shared)));
            }
        }
    }
}

/// The file with what happened, a line each. A disk that is full or gone costs
/// the memory of it, not the API.
struct Diary {
    path: Option<PathBuf>,
    file: Option<std::fs::File>,
    lines: usize,
}

impl Diary {
    fn open(path: Option<PathBuf>) -> Self {
        Self { path, file: None, lines: 0 }
    }

    fn read(&self) -> Vec<Told> {
        let text = self.path.as_deref().and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
        // A line that was cut off by a crash is left out.
        let told = |line: &str| {
            let line: serde_json::Value = serde_json::from_str(line).ok()?;
            Some(Told { id: line["id"].as_u64()?, line })
        };
        text.lines().filter_map(told).collect()
    }

    /// Writes the file anew with the events that are kept.
    fn tidy(&mut self, model: &Model) {
        let Some(path) = self.path.as_deref() else { return };
        let text: String = model.events(Some(0), model::EVENTS_KEPT).iter().map(|line| format!("{line}\n")).collect();
        self.lines = 0;
        self.file = match Self::replace(path, &text) {
            Ok(file) => Some(file),
            Err(error) => {
                crate::log::line("api", format!("cannot write {}: {error}", path.display()));
                None
            }
        };
    }

    fn replace(path: &Path, text: &str) -> std::io::Result<std::fs::File> {
        let fresh = path.with_extension("new");
        std::fs::write(&fresh, text)?;
        std::fs::rename(&fresh, path)?;
        std::fs::OpenOptions::new().append(true).open(path)
    }

    fn write(&mut self, line: &str) {
        self.lines += 1;
        if let Some(file) = &mut self.file {
            let _ = writeln!(file, "{line}");
        }
    }
}
