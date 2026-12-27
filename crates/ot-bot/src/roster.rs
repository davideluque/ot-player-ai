//! How many bots may be in the game at once, and whose turn it is.
//!
//! A bot holds a place from the moment it starts to log in until it is out of
//! the game again. When every place is taken the others wait their turn, in
//! the order in which they came to wait. A bot that takes a break gives its
//! place up, so with more bots than places the names in the game change over
//! the hours. When fewer may be online than are, the program asks one bot
//! after another to make room; each finishes what it is doing first.
//!
//! Two things keep more bots out than the number asked for: a limit, set when
//! the machine or the server is slow, and a rest, when the server is about to
//! restart or the program is stopping.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::watch;

pub struct Roster {
    wanted: Cell<usize>,
    limit: Cell<usize>,
    /// Nobody plays before this moment.
    rest: Cell<Option<Instant>>,
    holders: RefCell<Vec<String>>,
    queue: RefCell<VecDeque<String>>,
    leaving: RefCell<Vec<String>>,
    /// Counts every change, so that those who wait look again.
    changes: watch::Sender<u64>,
}

impl Roster {
    pub fn new(wanted: usize) -> Self {
        Self {
            wanted: Cell::new(wanted),
            limit: Cell::new(usize::MAX),
            rest: Cell::new(None),
            holders: RefCell::default(),
            queue: RefCell::default(),
            leaving: RefCell::default(),
            changes: watch::channel(0).0,
        }
    }

    /// How many may be in the game at once.
    pub fn wanted(&self) -> usize {
        self.wanted.get()
    }

    /// How many may be in the game at most just now, however many are wanted.
    pub fn limit(&self) -> usize {
        self.limit.get()
    }

    pub fn set_limit(&self, limit: usize) {
        self.limit.set(limit);
        self.number_changed();
    }

    /// Everybody leaves now, all at once, and nobody comes back before this
    /// much time has gone by.
    pub fn rest(&self, time: Duration) {
        self.rest.set(Some(Instant::now() + time));
        for name in self.holders() {
            self.ask_to_leave(&name);
        }
    }

    pub fn is_resting(&self) -> bool {
        self.rest.get().is_some()
    }

    /// Looks whether the rest is over; to be called now and then. True when it
    /// has just ended.
    pub fn wake(&self) -> bool {
        let over = self.rest.get().is_some_and(|until| Instant::now() >= until);
        if over {
            self.rest.set(None);
            self.number_changed();
        }
        over
    }

    /// How many may hold a place right now, all things counted.
    fn room(&self) -> usize {
        if self.is_resting() {
            return 0;
        }
        self.wanted.get().min(self.limit.get())
    }

    pub fn set_wanted(&self, wanted: usize) {
        self.wanted.set(wanted);
        self.number_changed();
    }

    fn number_changed(&self) {
        let wanted = self.room();
        // Those asked to leave for a smaller number may stay for a bigger one.
        let room = wanted.saturating_sub(self.holders.borrow().len() - self.leaving.borrow().len());
        let mut leaving = self.leaving.borrow_mut();
        let keep = leaving.len().saturating_sub(room);
        leaving.truncate(keep);
        drop(leaving);
        self.changed();
    }

    /// Who holds a place: logging in, or in the game.
    pub fn holders(&self) -> Vec<String> {
        self.holders.borrow().clone()
    }

    /// How many wait for a place.
    pub fn waiting(&self) -> usize {
        self.queue.borrow().len()
    }

    /// Whether nobody could take over from a bot that leaves of its own accord:
    /// nobody waits for a place, and there is not one bot too many. Then nobody
    /// goes to bed.
    pub fn needs_everybody(&self) -> bool {
        self.waiting() == 0 && self.holders.borrow().len() <= self.room()
    }

    /// Whether there is a place that nobody is about to take: somebody on a break
    /// may as well come back.
    pub fn is_short(&self) -> bool {
        self.holders.borrow().len() + self.waiting() < self.room()
    }

    /// Waits until it is this bot's turn and there is a place for it, and takes
    /// it. Returns false when `stop` came first.
    pub async fn take_place(&self, name: &str, stop: &mut watch::Receiver<bool>) -> bool {
        self.queue.borrow_mut().push_back(name.to_string());
        let mut changes = self.changes.subscribe();
        loop {
            let next = self.queue.borrow().front().is_some_and(|first| first == name);
            if next && self.holders.borrow().len() < self.room() {
                self.queue.borrow_mut().pop_front();
                self.holders.borrow_mut().push(name.to_string());
                self.changed();
                return true;
            }
            let stopped = async {
                let _ = stop.wait_for(|stop| *stop).await;
            };
            tokio::select! {
                _ = changes.changed() => {}
                _ = stopped => {
                    self.queue.borrow_mut().retain(|waiting| waiting != name);
                    self.changed();
                    return false;
                }
            }
        }
    }

    /// The bot is out of the game, or never got in: its place is free.
    pub fn give_up_place(&self, name: &str) {
        self.holders.borrow_mut().retain(|holder| holder != name);
        self.leaving.borrow_mut().retain(|asked| asked != name);
        self.changed();
    }

    /// How many more hold a place than may, not counting those already asked to go.
    pub fn too_many(&self) -> usize {
        (self.holders.borrow().len() - self.leaving.borrow().len()).saturating_sub(self.room())
    }

    pub fn ask_to_leave(&self, name: &str) {
        let holds = self.holders.borrow().iter().any(|holder| holder == name);
        if holds && !self.asked_to_leave(name) {
            self.leaving.borrow_mut().push(name.to_string());
            self.changed();
        }
    }

    /// Whether a bot that holds a place, but is not in the game yet, may still go in.
    pub fn has_room_for(&self, name: &str) -> bool {
        !self.asked_to_leave(name) && self.too_many() == 0
    }

    /// Waits until there is no room any more for this bot, which holds a place.
    pub async fn no_room_for(&self, name: &str) {
        let mut changes = self.changes.subscribe();
        while self.has_room_for(name) {
            let _ = changes.changed().await;
        }
    }

    /// Whether this bot has been asked to make room.
    pub fn asked_to_leave(&self, name: &str) -> bool {
        self.leaving.borrow().iter().any(|asked| asked == name)
    }

    fn changed(&self) {
        self.changes.send_modify(|count| *count += 1);
    }
}

/// Where the number is kept from one run of the program to the next.
pub fn file(runtime: &Path) -> PathBuf {
    runtime.join("online.txt")
}

/// The number last asked for, if any; otherwise `play`, the one in the settings.
/// Whoever changes the settings after asking for a number means the new one.
pub fn remembered(runtime: &Path, play: usize) -> usize {
    let text = std::fs::read_to_string(file(runtime)).unwrap_or_default();
    let mut numbers = text.split_whitespace().map(|word| word.parse::<usize>().ok());
    match (numbers.next().flatten(), numbers.next().flatten()) {
        (Some(wanted), Some(of)) if of == play => wanted,
        _ => play,
    }
}

/// Keeps the number asked for, and beside it what the settings said then.
pub fn remember(runtime: &Path, wanted: usize, play: usize) -> std::io::Result<()> {
    std::fs::create_dir_all(runtime)?;
    std::fs::write(file(runtime), format!("{wanted} {play}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use std::time::Duration;

    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn places_go_round_in_turn_and_the_number_can_change() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let roster = Rc::new(Roster::new(2));
                let (stop_tx, stop) = watch::channel(false);
                for name in ["Ana", "Ben", "Cyd", "Dee"] {
                    let (roster, mut stop) = (Rc::clone(&roster), stop.clone());
                    tokio::task::spawn_local(async move { roster.take_place(name, &mut stop).await });
                    settle().await;
                }
                assert_eq!((roster.holders(), roster.waiting()), (vec!["Ana".to_string(), "Ben".into()], 2));
                assert!(!roster.needs_everybody() && !roster.is_short(), "somebody waits to take over");
                // One takes a break: the one who waited longest comes in, and no other.
                roster.give_up_place("Ana");
                settle().await;
                assert_eq!((roster.holders(), roster.waiting()), (vec!["Ben".to_string(), "Cyd".into()], 1));
                // More may be online: the last one gets in too.
                roster.set_wanted(3);
                settle().await;
                assert_eq!(roster.holders().len(), 3);
                // Ana is on her break, and nobody else is there: with one more
                // asked for, she is called.
                assert!(roster.needs_everybody() && !roster.is_short());
                roster.set_wanted(4);
                assert!(roster.is_short());
                // Fewer may: nobody is thrown out, but two are too many until asked to go.
                roster.set_wanted(1);
                assert_eq!(roster.too_many(), 2);
                roster.ask_to_leave("Ben");
                roster.ask_to_leave("Ben");
                assert!(roster.asked_to_leave("Ben") && !roster.asked_to_leave("Cyd"));
                assert_eq!(roster.too_many(), 1);
                // The number goes up again before Ben has left: he may stay.
                roster.set_wanted(3);
                assert!(!roster.asked_to_leave("Ben"));
                assert_eq!(roster.too_many(), 0);
                // Whoever still waits when the program stops, stops waiting.
                roster.set_wanted(0);
                let (waiter, mut stop) = (Rc::clone(&roster), stop.clone());
                let waited = tokio::task::spawn_local(async move { waiter.take_place("Eve", &mut stop).await });
                settle().await;
                assert_eq!(roster.waiting(), 1);
                stop_tx.send_replace(true);
                let got_in = tokio::time::timeout(Duration::from_secs(2), waited).await.unwrap().unwrap();
                assert!(!got_in && roster.waiting() == 0);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_limit_and_a_rest_keep_bots_out_without_forgetting_the_number() {
        let roster = Roster::new(2);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await && roster.take_place("Ben", &mut stop).await);
        roster.set_limit(1);
        assert_eq!((roster.wanted(), roster.too_many()), (2, 1));
        roster.ask_to_leave("Ana");
        roster.set_limit(usize::MAX);
        assert!(!roster.asked_to_leave("Ana"), "all is well again before she left");
        roster.rest(Duration::ZERO);
        assert!(roster.asked_to_leave("Ana") && roster.asked_to_leave("Ben"), "all at once");
        roster.give_up_place("Ana");
        let kept_out = tokio::time::timeout(Duration::from_millis(20), roster.take_place("Ana", &mut stop)).await;
        assert!(kept_out.is_err() && roster.is_resting());
        assert!(roster.wake() && !roster.wake());
        assert!(!roster.asked_to_leave("Ben"), "who has not left yet may stay");
        roster.queue.borrow_mut().clear();
        assert!(roster.take_place("Ana", &mut stop).await);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn whoever_is_not_in_yet_hears_at_once_that_there_is_no_room() {
        let roster = Roster::new(2);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await && roster.take_place("Ben", &mut stop).await);
        let soon = Duration::from_secs(5);
        assert!(tokio::time::timeout(Duration::from_millis(20), roster.no_room_for("Ana")).await.is_err());
        let fewer = async { roster.set_wanted(1) };
        let (heard, ()) = tokio::join!(tokio::time::timeout(soon, roster.no_room_for("Ana")), fewer);
        assert!(heard.is_ok() && !roster.has_room_for("Ana"));
        // One place too many was held, and it is free now: the other may go in.
        roster.give_up_place("Ana");
        assert!(roster.has_room_for("Ben"));
        let rest = async { roster.rest(soon) };
        let (heard, ()) = tokio::join!(tokio::time::timeout(soon, roster.no_room_for("Ben")), rest);
        assert!(heard.is_ok(), "nor while everybody rests");
    }

    #[test]
    fn the_number_is_remembered_until_the_settings_say_another() {
        let dir = std::env::temp_dir().join(format!("otbot-roster-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(remembered(&dir, 5), 5, "nothing kept: as many as the config allows");
        remember(&dir, 3, 5).unwrap();
        assert_eq!(remembered(&dir, 5), 3);
        assert_eq!(remembered(&dir, 8), 8, "somebody changed the settings since");
        std::fs::write(file(&dir), "many").unwrap();
        assert_eq!(remembered(&dir, 5), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
