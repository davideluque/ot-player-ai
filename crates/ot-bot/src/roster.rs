//! How many bots may be in the game at once, and whose turn it is.
//!
//! A bot holds a place from the moment it starts to log in until it is out of
//! the game again. Those awake go first, in the order they came to wait.
//! A bot that takes a break gives its place up, so with more bots than places
//! the names in the game change over the hours. When fewer may be online than
//! are, the program asks one bot after another to make room; each finishes
//! what it is doing first.
//!
//! A few places can stay empty during breaks. A slow machine or server can
//! lower the limit further. Everybody rests before a restart or a stop.

use crate::brain::hours::Night;
use crate::rng::Rng;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

pub struct Roster {
    wanted: Cell<usize>,
    limit: Cell<usize>,
    /// Nobody plays before this moment.
    rest: Cell<Option<Instant>>,
    holders: RefCell<Vec<String>>,
    queue: RefCell<VecDeque<String>>,
    nights: RefCell<HashMap<String, Night>>,
    clock: fn() -> f64,
    leaving: RefCell<Vec<String>>,
    /// Never more than this many, whoever is called.
    most: Cell<usize>,
    /// Those called into the game beside the number asked for, from the call until they
    /// are out of it again. Each has a place of its own.
    called: RefCell<Vec<String>>,
    /// Those on a break, longest away first.
    on_break: RefCell<Vec<String>>,
    /// Somebody asked for a number, and it has yet to be met.
    asked_at: Cell<Option<Instant>>,
    /// When the next break may end early if too few are still playing.
    next_return: Cell<Option<Instant>>,
    /// Characters whose connection is gone and that may stand in the game until then. Kept
    /// only where bots are called.
    standing: RefCell<Vec<(String, Instant)>>,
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
            nights: RefCell::default(),
            clock: || crate::wardrobe::today() as f64,
            leaving: RefCell::default(),
            most: Cell::new(usize::MAX),
            called: RefCell::default(),
            on_break: RefCell::default(),
            asked_at: Cell::new(None),
            next_return: Cell::new(None),
            standing: RefCell::default(),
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
        self.next_return.set(None);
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
        self.asked_for().min(self.limit.get())
    }

    /// How many are to play, those who have been called among them. None means none.
    pub fn asked_for(&self) -> usize {
        match self.wanted.get() {
            0 => 0,
            wanted => (wanted + self.called()).min(self.most.get()),
        }
    }

    /// Never more than this many bots, called ones and all. Before this is said nobody is
    /// called, and everything goes by the number asked for alone.
    pub fn set_most(&self, most: usize) {
        self.most.set(most);
    }

    /// Whether bots are called into the game at all.
    fn calls(&self) -> bool {
        self.most.get() < usize::MAX
    }

    /// How many could come to play: whoever may yet be called counts, where any are.
    pub fn could_play(&self) -> usize {
        if self.calls() {
            self.most.get()
        } else {
            self.wanted.get()
        }
    }

    /// How many others are in the game or about to go in. Whoever holds a place counts, also
    /// when asked to leave, and so does a character that stands there without a connection.
    /// By this it is decided who goes in.
    fn others_in(&self, name: &str) -> usize {
        let (holders, standing) = (self.holders.borrow(), self.standing.borrow());
        let alone = standing.iter().map(|(other, _)| other).filter(|other| !holders.contains(other));
        holders.iter().chain(alone).filter(|other| *other != name).count()
    }

    fn stands(&self, name: &str) -> bool {
        self.standing.borrow().iter().any(|(other, _)| other == name)
    }

    /// A bot's session has ended: its character is out of the game, or may stand there for
    /// this long. A call lasts until the character is out.
    pub fn left_the_game(&self, name: &str, stands: Option<Duration>) {
        if self.calls() {
            self.standing.borrow_mut().retain(|(other, _)| other != name);
            self.standing.borrow_mut().extend(stands.map(|time| (name.to_string(), Instant::now() + time)));
        }
    }

    /// Characters without a connection that must be gone by now count no longer; to be
    /// called now and then.
    pub fn forget_the_gone(&self) {
        let now = Instant::now();
        let gone: Vec<String> =
            self.standing.borrow().iter().filter(|(_, until)| *until <= now).map(|(name, _)| name.clone()).collect();
        if gone.is_empty() {
            return;
        }
        self.standing.borrow_mut().retain(|(name, _)| !gone.contains(name));
        let holders = self.holders.borrow().clone();
        self.called.borrow_mut().retain(|name| !gone.contains(name) || holders.contains(name));
        self.changed();
    }

    /// Whether this one has been called and has yet to take its place. One whose character
    /// still stands in the game from before is no such bot.
    pub fn is_on_its_way(&self, name: &str) -> bool {
        self.is_called(name) && !self.stands(name) && !self.holders.borrow().iter().any(|holder| holder == name)
    }

    /// Takes back the call of a bot that has not logged in yet. One whose character still
    /// stands in the game has been in: its call lasts.
    pub fn call_off(&self, name: &str) {
        if self.stands(name) {
            return;
        }
        self.called.borrow_mut().retain(|called| called != name);
        self.ask_to_leave(name);
        self.changed();
    }

    /// Whether this one may take a place now: one kept for somebody called is not free.
    fn is_free_for(&self, name: &str) -> bool {
        // Only beside the number asked for: with fewer allowed, a call keeps nobody out.
        let beside = self.room().saturating_sub(self.wanted.get());
        let coming = self.called.borrow().iter().filter(|other| self.is_on_its_way(other)).count();
        let kept = if self.is_called(name) { 0 } else { coming.min(beside) };
        self.others_in(name) + kept < self.room()
    }

    /// Calls a bot that waits or is on a break into the game, beside the number asked
    /// for. Nothing happens when there is no room for one more at all.
    pub fn call(&self, name: &str) -> bool {
        let nobody = self.is_resting() || self.wanted.get() == 0;
        let there = self.room() < self.limit.get().min(self.most.get()) && !nobody;
        if !there || self.is_called(name) || !self.may_be_called().iter().any(|other| other == name) {
            return false;
        }
        self.called.borrow_mut().push(name.to_string());
        let mut queue = self.queue.borrow_mut();
        if let Some(at) = queue.iter().position(|waiting| waiting == name) {
            queue.remove(at);
            queue.push_front(name.to_string());
        }
        drop(queue);
        self.changed();
        true
    }

    pub fn is_called(&self, name: &str) -> bool {
        self.called.borrow().iter().any(|called| called == name)
    }

    /// How many have been called and are not out of the game again.
    pub fn called(&self) -> usize {
        self.called.borrow().len()
    }

    /// Who is out of the game and could come: those who wait, and those on a break.
    pub fn may_be_called(&self) -> Vec<String> {
        self.queue.borrow().iter().chain(self.on_break.borrow().iter()).cloned().collect()
    }

    pub fn takes_a_break(&self, name: &str) {
        self.on_break.borrow_mut().push(name.to_string());
    }

    pub fn break_is_over(&self, name: &str) {
        self.on_break.borrow_mut().retain(|other| other != name);
        // Even if this one came back on its own, give the next one time.
        self.next_return.set(None);
    }

    pub fn set_wanted(&self, wanted: usize) {
        self.wanted.set(wanted);
        self.asked_at.set(Some(Instant::now()));
        if wanted == 0 {
            // Nor does anybody come later that was called before.
            let mut called = self.called.borrow().clone();
            called.retain(|name| !self.is_on_its_way(name));
            self.called.replace(called);
        }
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

    pub(crate) fn set_nights(&self, nights: HashMap<String, Night>) {
        self.nights.replace(nights);
        self.changed();
    }

    /// A night may begin or end while the bot waits for a place.
    pub(crate) fn asleep(&self, name: &str) -> bool {
        self.nights.borrow().get(name).is_some_and(|night| night.left((self.clock)()).is_some())
    }

    /// Nobody awake waits to take over, and there is not one bot too many.
    pub fn needs_everybody(&self) -> bool {
        self.queue.borrow().iter().all(|name| self.asleep(name)) && self.holders.borrow().len() <= self.room()
    }

    /// How many are in the game or about to go in.
    fn expected(&self) -> usize {
        // Who has been called from a break counts as good as there.
        let waiting = self.queue.borrow().iter().filter(|name| !self.stands(name)).count();
        let coming = self.called.borrow().iter().filter(|name| self.on_break.borrow().contains(name)).count();
        self.others_in("") + waiting + coming
    }

    /// Whether there is a place that nobody is about to take.
    pub fn is_short(&self) -> bool {
        self.expected() < self.room()
    }

    fn too_few(&self) -> bool {
        self.expected() < least(self.wanted().min(self.room()))
    }

    /// Asked every few seconds after the first five minutes of a break.
    pub(crate) fn come_back(&self, name: &str, since: Instant, rng: &mut Rng) -> bool {
        if self.is_on_its_way(name) {
            return true;
        }
        if self.asleep(name) {
            return false;
        }
        if self.asked_at.get().is_some_and(|at| at >= since) && self.is_short() {
            return true;
        }
        if !self.too_few() {
            return false;
        }
        let away = self.on_break.borrow();
        let first = away.iter().find(|other| !self.is_called(other) && !self.asleep(other));
        if first.is_none_or(|first| first != name) {
            return false;
        }
        let now = Instant::now();
        if let Some(at) = self.next_return.get() {
            return now >= at;
        }
        self.next_return.set(Some(now + Duration::from_secs_f64(rng.range(150.0, 270.0))));
        false
    }

    /// At the start all the bots join the queue before any takes a place.
    pub(crate) fn join(&self, name: &str) {
        let mut queue = self.queue.borrow_mut();
        if queue.iter().any(|waiting| waiting == name) {
            return;
        }
        if self.is_called(name) {
            queue.push_front(name.to_string());
        } else {
            queue.push_back(name.to_string());
        }
    }

    /// A call puts a bot at the front. Otherwise the first awake goes in,
    /// or the first at all when it is night for everybody who could go in.
    fn is_next(&self, name: &str) -> bool {
        let queue = self.queue.borrow();
        let mut first = None;
        for waiting in queue.iter().filter(|waiting| self.is_free_for(waiting)) {
            if self.is_called(waiting) || !self.asleep(waiting) {
                return waiting == name;
            }
            first.get_or_insert(waiting);
        }
        first.is_some_and(|waiting| waiting == name)
    }

    /// Waits until it is this bot's turn and there is a place for it, and takes
    /// it. Returns false when `stop` came first.
    pub async fn take_place(&self, name: &str, stop: &mut watch::Receiver<bool>) -> bool {
        self.join(name);
        let mut changes = self.changes.subscribe();
        loop {
            if self.is_next(name) {
                self.queue.borrow_mut().retain(|waiting| waiting != name);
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

    /// The bot is out of the game, or never got in: its place is free, unless its character
    /// still stands there.
    pub fn give_up_place(&self, name: &str) {
        self.holders.borrow_mut().retain(|holder| holder != name);
        self.leaving.borrow_mut().retain(|asked| asked != name);
        if !self.stands(name) {
            self.called.borrow_mut().retain(|called| called != name);
        }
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
        self.others_in(name) < self.room() && !self.asked_to_leave(name)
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
        // Fewer may play while the machine is slow: the number still holds after that.
        if self.asked_at.get().is_some() && self.expected() >= self.asked_for() {
            self.asked_at.set(None);
        }
        if self.next_return.get().is_some() && !self.too_few() {
            self.next_return.set(None);
        }
        self.changes.send_modify(|count| *count += 1);
    }
}

/// With fewer than this of the usual number, somebody comes back sooner than it said.
fn least(usual: usize) -> usize {
    usual * 3 / 4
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
    async fn those_awake_come_first_in_the_order_they_waited() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let mut roster = Roster::new(1);
                roster.clock = || 3.0 * 3600.0;
                let night = Night::outside("08:00-22:00", 0.0).unwrap();
                roster.set_nights(HashMap::from([("Ana".into(), night)]));
                let roster = Rc::new(roster);
                let (_stop, stop) = watch::channel(false);
                // At the start everybody is in line before the first bot takes a place.
                for name in ["Ana", "Cyd", "Ben"] {
                    roster.join(name);
                    let (roster, mut stop) = (Rc::clone(&roster), stop.clone());
                    tokio::task::spawn_local(async move { roster.take_place(name, &mut stop).await });
                }
                settle().await;
                assert_eq!(roster.holders(), ["Cyd"]);
                assert!(!roster.needs_everybody(), "Ben is awake too");
                roster.give_up_place("Cyd");
                settle().await;
                assert_eq!(roster.holders(), ["Ben"]);
                assert!(roster.needs_everybody(), "only Ana waits");
                // A call still comes first, even if the limit falls to one before Ana comes.
                roster.join("Dee");
                assert!(roster.call("Ana"));
                roster.set_limit(1);
                roster.give_up_place("Ben");
                settle().await;
                assert_eq!(roster.holders(), ["Ana"]);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn when_everybody_sleeps_the_first_comes_in_and_stays_up() {
        let mut roster = Roster::new(1);
        roster.clock = || 3.0 * 3600.0;
        let night = Night::of(0, crate::brain::hours::HoursDef { shortest: 7.0, longest: 7.0 });
        roster.set_nights(HashMap::from([("Ana".into(), night), ("Ben".into(), night)]));
        roster.join("Ana");
        roster.join("Ben");
        assert!(roster.is_next("Ana") && !roster.is_short());
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await);
        assert_eq!(roster.waiting(), 1);
        assert!(roster.needs_everybody(), "Ben would only go to bed too");
        roster.clock = || 12.0 * 3600.0;
        assert!(!roster.needs_everybody(), "Ben woke up while he waited");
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
    async fn one_that_is_called_has_a_place_of_its_own_and_takes_nobody_elses() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let roster = Rc::new(Roster::new(1));
                roster.set_most(3);
                let (_stop, stop) = watch::channel(false);
                let comes = |name: &'static str| {
                    let (roster, mut stop) = (Rc::clone(&roster), stop.clone());
                    tokio::task::spawn_local(async move { roster.take_place(name, &mut stop).await });
                };
                for name in ["Ana", "Ben", "Cyd"] {
                    comes(name);
                    settle().await;
                }
                roster.takes_a_break("Dee");
                assert_eq!(roster.may_be_called(), ["Ben", "Cyd", "Dee"]);
                assert!(!roster.call("Ana") && !roster.call("Eve"), "one plays already, one is not there");
                // Dee is called from her break: Ben, who waits, does not get her place.
                assert!(roster.call("Dee") && !roster.call("Dee"));
                settle().await;
                assert_eq!(roster.holders(), ["Ana"]);
                assert!(!roster.is_short(), "nobody else is called from a break for it");
                roster.break_is_over("Dee");
                comes("Dee");
                settle().await;
                assert_eq!(roster.holders(), ["Ana", "Dee"]);
                // Cyd waits behind Ben, but it is she who is called.
                assert!(roster.call("Cyd"));
                settle().await;
                assert_eq!((roster.holders().len(), roster.called(), roster.too_many()), (3, 2, 0));
                assert!(!roster.call("Ben"), "never more than the most there may be");
                // They go when they like, and their places with them.
                roster.give_up_place("Dee");
                roster.give_up_place("Cyd");
                settle().await;
                assert_eq!((roster.holders(), roster.called()), (vec!["Ana".to_string()], 0));
                // One of the others leaves: now it is Ben's turn.
                roster.give_up_place("Ana");
                settle().await;
                assert_eq!(roster.holders(), ["Ben"]);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn on_a_busy_machine_a_call_keeps_no_place_and_counts() {
        let roster = Roster::new(1);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await);
        roster.takes_a_break("Dee");
        assert!(roster.call("Dee"));
        assert_eq!((roster.asked_for(), roster.room()), (2, 2), "so many are weighed against the load");
        assert!(!roster.is_short(), "nobody waits, and still nobody else is called from a break");
        assert!(!roster.is_free_for("Ben"), "that place is hers");
        roster.set_limit(1);
        assert!(!roster.is_free_for("Ben") && !roster.is_free_for("Dee"));
        // Where nobody is ever called, all goes as if there were no such thing.
        roster.set_limit(0);
        assert_eq!((roster.too_many(), roster.could_play()), (1, 1));
        roster.set_most(3);
        assert_eq!(roster.could_play(), 3);
        roster.set_limit(1);
        roster.give_up_place("Ana");
        assert!(roster.is_free_for("Ben"), "who is not there yet keeps nobody out");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_character_without_a_connection_counts_until_it_is_out_of_the_game() {
        let minute = Some(Duration::from_secs(60));
        let roster = Roster::new(1);
        roster.set_most(2);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await);
        roster.takes_a_break("Yan");
        roster.takes_a_break("Xen");
        assert!(roster.call("Xen"));
        roster.break_is_over("Xen");
        assert!(roster.take_place("Xen", &mut stop).await);
        // Xen, who was called, is cut off: a third one does not come for that.
        roster.left_the_game("Xen", minute);
        roster.give_up_place("Xen");
        assert!(!roster.call("Yan") && roster.is_called("Xen"));
        assert!(!roster.is_free_for("Ben") && !roster.is_short());
        assert!(roster.take_place("Xen", &mut stop).await, "its own place is free for it");
        // Ana is cut off too. Ben waited before her, but the place is hers.
        roster.left_the_game("Ana", minute);
        roster.give_up_place("Ana");
        let waits = tokio::time::timeout(Duration::from_millis(20), roster.take_place("Ben", &mut stop)).await;
        assert!(waits.is_err() && roster.waiting() == 1);
        let back = tokio::time::timeout(Duration::from_secs(5), roster.take_place("Ana", &mut stop)).await;
        assert_eq!(back, Ok(true));
        // The time is over, or the server said that it is out: now others may come.
        roster.left_the_game("Ana", Some(Duration::ZERO));
        roster.give_up_place("Ana");
        assert!(!roster.is_free_for("Ben"));
        roster.forget_the_gone();
        assert!(roster.is_free_for("Ben"));
        roster.left_the_game("Xen", None);
        roster.give_up_place("Xen");
        assert!(!roster.is_called("Xen") && roster.call("Yan"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_waiting_to_reconnect_counts_only_once() {
        let roster = Roster::new(2);
        roster.set_most(3);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await);
        roster.left_the_game("Ana", Some(Duration::from_secs(60)));
        roster.give_up_place("Ana");
        roster.join("Ana");
        assert!(roster.is_short());
        roster.join("Ben");
        assert!(!roster.is_short());
    }

    #[test]
    fn a_few_may_be_missing_and_one_alone_takes_its_whole_break() {
        assert_eq!([1, 2, 3, 10, 15].map(least), [0, 1, 2, 7, 11]);
    }

    #[test]
    fn a_call_that_is_taken_back_leaves_the_break_alone() {
        let roster = Roster::new(1);
        roster.set_most(2);
        roster.takes_a_break("Ana");
        assert!(roster.call("Ana") && roster.is_on_its_way("Ana"));
        roster.call_off("Ana");
        assert!(!roster.is_on_its_way("Ana"));
        assert_eq!(roster.may_be_called(), ["Ana"]);
        assert!(roster.call("Ana"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn whoever_waits_to_log_in_counts_those_that_have_yet_to_leave() {
        // Three have a place, Ana has been asked to leave but is still in a fight, and Cyd is
        // not in yet. Then only two may play.
        let (_stop, mut stop) = watch::channel(false);
        for most in [None, Some(5)] {
            let roster = Roster::new(3);
            if let Some(most) = most {
                roster.set_most(most);
            }
            for name in ["Ana", "Ben", "Cyd"] {
                assert!(roster.take_place(name, &mut stop).await);
            }
            roster.ask_to_leave("Ana");
            roster.set_limit(2);
            assert!(roster.asked_to_leave("Ana") && roster.too_many() == 0);
            assert!(!roster.has_room_for("Cyd"));
            roster.give_up_place("Cyd");
            assert!(!roster.is_free_for("Cyd"));
            roster.give_up_place("Ana");
            assert!(roster.is_free_for("Cyd"), "now there are not three of them");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn when_nobody_is_to_play_nobody_stays_and_nobody_is_called() {
        let roster = Roster::new(2);
        roster.set_most(4);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await);
        roster.takes_a_break("Yan");
        roster.takes_a_break("Xen");
        assert!(roster.call("Xen"));
        roster.break_is_over("Xen");
        assert!(roster.take_place("Xen", &mut stop).await && roster.call("Yan"));
        roster.set_wanted(0);
        assert_eq!(roster.too_many(), 2, "the called one has to go like the other");
        assert!(!roster.is_called("Yan"), "she was called, but did not come yet");
        for name in ["Ana", "Xen"] {
            roster.left_the_game(name, None);
            roster.give_up_place(name);
        }
        assert!(!roster.call("Yan"));
        roster.set_wanted(2);
        assert!(roster.call("Yan"));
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
}
