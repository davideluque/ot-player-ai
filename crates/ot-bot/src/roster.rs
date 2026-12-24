//! How many bots may be in the game at once, and whose turn it is.
//!
//! A bot holds a place from the moment it starts to log in until it is out of
//! the game again. When every place is taken the others wait their turn, in
//! the order in which they came to wait. A bot that takes a break gives its
//! place up, so with more bots than places the names in the game change over
//! the hours. When fewer may be online than are, the program asks one bot
//! after another to make room; each finishes what it is doing first.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use tokio::sync::watch;

pub struct Roster {
    wanted: Cell<usize>,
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

    pub fn set_wanted(&self, wanted: usize) {
        self.wanted.set(wanted);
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

    /// Waits until it is this bot's turn and there is a place for it, and takes
    /// it. Returns false when `stop` came first.
    pub async fn take_place(&self, name: &str, stop: &mut watch::Receiver<bool>) -> bool {
        self.queue.borrow_mut().push_back(name.to_string());
        let mut changes = self.changes.subscribe();
        loop {
            let next = self.queue.borrow().front().is_some_and(|first| first == name);
            if next && self.holders.borrow().len() < self.wanted.get() {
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
        (self.holders.borrow().len() - self.leaving.borrow().len()).saturating_sub(self.wanted.get())
    }

    pub fn ask_to_leave(&self, name: &str) {
        let holds = self.holders.borrow().iter().any(|holder| holder == name);
        if holds && !self.asked_to_leave(name) {
            self.leaving.borrow_mut().push(name.to_string());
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

/// The number last asked for, if any, and never more than `most`.
pub fn remembered(runtime: &Path, most: usize) -> usize {
    let kept = std::fs::read_to_string(file(runtime)).ok().and_then(|text| text.trim().parse::<usize>().ok());
    kept.map_or(most, |wanted| wanted.min(most))
}

pub fn remember(runtime: &Path, wanted: usize) -> std::io::Result<()> {
    std::fs::create_dir_all(runtime)?;
    std::fs::write(file(runtime), format!("{wanted}\n"))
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
                // One takes a break: the one who waited longest comes in, and no other.
                roster.give_up_place("Ana");
                settle().await;
                assert_eq!((roster.holders(), roster.waiting()), (vec!["Ben".to_string(), "Cyd".into()], 1));
                // More may be online: the last one gets in too.
                roster.set_wanted(3);
                settle().await;
                assert_eq!(roster.holders().len(), 3);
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

    #[test]
    fn the_number_is_remembered_and_never_above_what_the_config_allows() {
        let dir = std::env::temp_dir().join(format!("otbot-roster-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(remembered(&dir, 5), 5, "nothing kept: as many as the config allows");
        remember(&dir, 3).unwrap();
        assert_eq!(remembered(&dir, 5), 3);
        assert_eq!(remembered(&dir, 2), 2);
        std::fs::write(file(&dir), "many").unwrap();
        assert_eq!(remembered(&dir, 5), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
