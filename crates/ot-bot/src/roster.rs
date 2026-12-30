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
use crate::log;
use crate::rng::Rng;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

#[derive(Clone, Copy)]
enum Number {
    Start,
    People { count: usize, places: usize },
    Fixed(usize),
}

pub struct Roster {
    play: usize,
    /// Set only with life_around_players, including after a manual change.
    fewest: Option<usize>,
    number: Cell<Number>,
    limit: Cell<usize>,
    trouble: RefCell<String>,
    /// Nobody plays before this moment.
    rest: Cell<Option<Instant>>,
    holders: RefCell<Vec<String>>,
    queue: RefCell<VecDeque<String>>,
    nights: RefCell<HashMap<String, Night>>,
    clock: fn() -> f64,
    leaving: RefCell<Vec<String>>,
    /// First choice for the next free place.
    called: RefCell<Option<String>>,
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
            play: wanted,
            fewest: None,
            number: Cell::new(Number::Start),
            limit: Cell::new(usize::MAX),
            trouble: RefCell::default(),
            rest: Cell::new(None),
            holders: RefCell::default(),
            queue: RefCell::default(),
            nights: RefCell::default(),
            clock: || crate::wardrobe::today() as f64,
            leaving: RefCell::default(),
            called: RefCell::default(),
            on_break: RefCell::default(),
            asked_at: Cell::new(None),
            next_return: Cell::new(None),
            standing: RefCell::default(),
            changes: watch::channel(0).0,
        }
    }

    pub fn with_players(mut self, fewest: usize) -> Self {
        self.fewest = Some(fewest);
        self
    }

    pub fn players_enabled(&self) -> bool {
        self.fewest.is_some()
    }

    pub fn waiting_for_people(&self) -> bool {
        self.players_enabled() && matches!(self.number.get(), Number::Start)
    }

    /// Meet the server's limit first, even if people need more places.
    pub fn making_room_for_people(&self) -> bool {
        matches!(self.number.get(), Number::People { .. }) && self.staying() <= self.limit()
    }

    /// The number set at the start or by the last `online N`.
    pub fn wanted(&self) -> usize {
        match self.number.get() {
            Number::Fixed(wanted) => wanted,
            _ => self.play,
        }
    }

    /// How many bot places we want before allowing for a slow server.
    pub fn target(&self) -> usize {
        match self.number.get() {
            Number::Start => self.fewest.unwrap_or(self.play),
            Number::People { places, .. } => places,
            Number::Fixed(wanted) => wanted,
        }
    }

    pub fn count_people(&self, count: usize, places: usize) {
        if self.players_enabled() && !matches!(self.number.get(), Number::Fixed(_)) {
            let before = self.room();
            self.number.set(Number::People { count, places });
            self.number_changed(before);
        }
    }

    pub fn limit(&self) -> usize {
        self.limit.get()
    }

    pub fn set_limit(&self, limit: usize, why: &str) {
        let before = self.room();
        self.limit.set(limit);
        self.trouble.replace(why.to_string());
        if self.room() != before {
            log::line("otbot", format!("{} allowed: {why}", self.room()));
        }
        self.reconsider();
    }

    pub fn allowance(&self) -> String {
        let room = self.room();
        if self.is_resting() {
            return "0 allowed: everybody rests".into();
        }
        if self.limit() <= self.target() {
            return format!("{room} allowed: {}", self.trouble.borrow());
        }
        match self.number.get() {
            Number::Start if self.players_enabled() => format!("{room} allowed: waiting for the players page"),
            Number::Start => format!("{room} allowed: {} to play", self.play),
            Number::Fixed(wanted) => format!("{room} allowed: {wanted} for this run"),
            Number::People { count, places } => {
                let fewest = self.fewest.unwrap_or(0);
                let target = self.play.saturating_sub(count).max(fewest);
                let note = if places != target {
                    format!(", on the way to {target}")
                } else if places == fewest {
                    ", the fewest".into()
                } else {
                    String::new()
                };
                let people = if count == 1 { "person" } else { "people" };
                format!("{room} allowed{note}: {} to play, {count} {people} online", self.play)
            }
        }
    }

    /// Everybody leaves now, all at once, and nobody comes back before this
    /// much time has gone by.
    pub fn rest(&self, time: Duration) {
        let before = self.room();
        self.rest.set(Some(Instant::now() + time));
        self.called.replace(None);
        self.next_return.set(None);
        for name in self.holders() {
            self.ask_to_leave(&name);
        }
        self.number_changed(before);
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
            self.number_changed(0);
        }
        over
    }

    /// How many may hold a place right now, all things counted.
    pub fn room(&self) -> usize {
        if self.is_resting() {
            return 0;
        }
        self.target().min(self.limit())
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
    /// this long.
    pub fn left_the_game(&self, name: &str, stands: Option<Duration>) {
        if self.players_enabled() {
            self.standing.borrow_mut().retain(|(other, _)| other != name);
            self.standing.borrow_mut().extend(stands.map(|time| (name.to_string(), Instant::now() + time)));
        }
    }

    /// Characters without a connection that must be gone by now count no longer; to be
    /// called now and then.
    pub fn forget_the_gone(&self) {
        let now = Instant::now();
        let before = self.standing.borrow().len();
        self.standing.borrow_mut().retain(|(_, until)| *until > now);
        if self.standing.borrow().len() != before {
            self.changed();
        }
    }

    fn is_free_for(&self, name: &str) -> bool {
        self.others_in(name) < self.room()
    }

    /// Pick who goes first when a place opens. A bot still on a break
    /// keeps nobody else waiting.
    pub fn call(&self, name: &str) -> bool {
        let choices = self.may_be_called();
        if self.room() == 0 || choices.iter().any(|other| self.is_called(other)) {
            return false;
        }
        if !choices.iter().any(|other| other == name) {
            return false;
        }
        self.called.replace(Some(name.to_string()));
        self.changed();
        true
    }

    pub fn is_called(&self, name: &str) -> bool {
        self.called.borrow().as_deref() == Some(name)
    }

    pub fn call_off(&self) {
        self.called.replace(None);
        self.changed();
    }

    /// Only call somebody off a break when nobody awake is waiting.
    pub fn may_be_called(&self) -> Vec<String> {
        let awake: Vec<_> = self.queue.borrow().iter().filter(|name| !self.asleep(name)).cloned().collect();
        if awake.is_empty() {
            self.on_break.borrow().clone()
        } else {
            awake
        }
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
        self.number.set(Number::Fixed(wanted));
        self.called.replace(None);
        self.asked_at.set(Some(Instant::now()));
        self.reconsider();
    }

    fn number_changed(&self, before: usize) {
        if self.room() != before {
            log::line("otbot", self.allowance());
            self.reconsider();
        }
    }

    // Those asked to leave for a smaller number may stay for a bigger one.
    fn reconsider(&self) {
        let excess = self.holding().saturating_sub(self.room());
        self.leaving.borrow_mut().truncate(excess);
        self.changed();
    }

    /// Who holds a place: logging in, or in the game.
    pub fn holders(&self) -> Vec<String> {
        self.holders.borrow().clone()
    }

    pub fn holding(&self) -> usize {
        self.holders.borrow().len()
    }

    pub fn anybody_leaving(&self) -> bool {
        !self.leaving.borrow().is_empty()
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
        let waiting = self.queue.borrow().iter().filter(|name| !self.stands(name)).count();
        self.others_in("") + waiting
    }

    /// Whether there is a place that nobody is about to take.
    pub fn is_short(&self) -> bool {
        self.expected() < self.room()
    }

    fn too_few(&self) -> bool {
        self.expected() < least(self.room())
    }

    /// Asked every few seconds after the first five minutes of a break.
    pub(crate) fn come_back(&self, name: &str, since: Instant, rng: &mut Rng) -> bool {
        if self.is_called(name) && self.is_free_for(name) {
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
        queue.push_back(name.to_string());
        // A call made before this one joined must not keep the queue waiting.
        if !self.asleep(name) && self.on_break.borrow().iter().any(|other| self.is_called(other)) {
            self.called.replace(None);
        }
    }

    /// A call puts a bot at the front. Otherwise the first awake goes in,
    /// or the first at all when it is night for everybody who could go in.
    fn is_next(&self, name: &str) -> bool {
        let queue = self.queue.borrow();
        if let Some(called) = self.called.borrow().as_ref() {
            if queue.contains(called) && self.is_free_for(called) {
                return called == name;
            }
        }
        let mut first = None;
        for waiting in queue.iter().filter(|waiting| self.is_free_for(waiting)) {
            if !self.asleep(waiting) {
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
                if self.is_called(name) {
                    self.called.replace(None);
                }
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
        self.changed();
    }

    fn staying(&self) -> usize {
        self.holding() - self.leaving.borrow().len()
    }

    /// How many more hold a place than may, not counting those already asked to go.
    pub fn too_many(&self) -> usize {
        self.staying().saturating_sub(self.room())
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
        self.is_free_for(name) && !self.asked_to_leave(name)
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
        if self.asked_at.get().is_some() && self.expected() >= self.wanted() {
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
                // Ana can be called once she wakes up.
                roster.set_nights(HashMap::new());
                roster.join("Dee");
                assert!(roster.call("Ana"));
                roster.set_limit(1, "test");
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
        roster.takes_a_break("Cyd");
        assert!(roster.call("Cyd"), "only Ben waits and he is asleep");
        roster.clock = || 12.0 * 3600.0;
        assert!(!roster.needs_everybody(), "Ben woke up while he waited");
        assert!(roster.call("Ben") && !roster.is_called("Cyd"));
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
        roster.set_limit(1, "test");
        assert_eq!((roster.wanted(), roster.too_many()), (2, 1));
        roster.ask_to_leave("Ana");
        roster.set_limit(usize::MAX, "test");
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
    async fn a_call_changes_the_order_without_adding_a_place() {
        let roster = Roster::new(1).with_players(1);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await);
        roster.join("Ben");
        roster.join("Cyd");
        roster.takes_a_break("Dee");
        assert_eq!(roster.may_be_called(), ["Ben", "Cyd"]);
        assert!(!roster.call("Dee"), "somebody awake is waiting");
        assert!(!roster.call("Ana") && !roster.call("Eve"));
        assert!(roster.call("Cyd") && !roster.call("Ben"));
        assert_eq!(roster.room(), 1);
        assert!(!roster.is_next("Cyd"));
        roster.give_up_place("Ana");
        assert!(!roster.is_next("Ben"));
        assert!(roster.take_place("Cyd", &mut stop).await);
        assert!(!roster.is_called("Cyd"));
        assert!(!roster.call("Dee"));
        assert!(!roster.come_back("Dee", Instant::now(), &mut Rng::seeded(1)), "full");
        roster.give_up_place("Cyd");
        assert!(roster.is_next("Ben"), "Dee is still on her break");
    }

    #[test]
    fn only_a_page_changes_play_and_a_number_for_this_run_puts_an_end_to_that() {
        let off = Roster::new(40);
        off.count_people(10, 30);
        assert_eq!(off.allowance(), "40 allowed: 40 to play");
        let roster = Roster::new(40).with_players(14);
        assert_eq!(roster.room(), 14);
        assert!(roster.waiting_for_people());
        roster.count_people(35, 14);
        assert_eq!(roster.allowance(), "14 allowed, the fewest: 40 to play, 35 people online");
        roster.count_people(10, 28);
        assert_eq!(roster.allowance(), "28 allowed, on the way to 30: 40 to play, 10 people online");
        roster.count_people(10, 30);
        assert_eq!(roster.allowance(), "30 allowed: 40 to play, 10 people online");
        roster.set_wanted(30);
        roster.count_people(0, 40);
        assert_eq!(roster.allowance(), "30 allowed: 30 for this run");
        roster.set_limit(15, "the server stood still for 640 ms");
        roster.set_wanted(40);
        assert_eq!(roster.room(), 15);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_change_for_people_does_not_call_bots_off_their_breaks() {
        let roster = Roster::new(3).with_players(1);
        roster.count_people(0, 3);
        let (_stop, mut stop) = watch::channel(false);
        for name in ["Ana", "Ben"] {
            assert!(roster.take_place(name, &mut stop).await);
        }
        let since = Instant::now();
        roster.takes_a_break("Cyd");
        roster.count_people(1, 2);
        assert_eq!(roster.too_many(), 0, "a place was free already");
        roster.count_people(0, 3);
        assert!(!roster.come_back("Cyd", since, &mut Rng::seeded(1)));
        assert_eq!(roster.room(), 3);
        roster.set_wanted(3);
        assert!(roster.come_back("Cyd", since, &mut Rng::seeded(1)), "an explicit request is different");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_character_without_a_connection_counts_until_it_is_out_of_the_game() {
        let minute = Some(Duration::from_secs(60));
        let roster = Roster::new(2).with_players(2);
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
        assert!(!roster.is_called("Xen") && !roster.is_free_for("Yan"));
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
        assert!(!roster.is_called("Xen") && !roster.call("Yan"), "Ben still waits");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_waiting_to_reconnect_counts_only_once() {
        let roster = Roster::new(2).with_players(2);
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
    fn a_call_from_a_break_gives_way_when_somebody_joins_the_queue() {
        let roster = Roster::new(1);
        roster.takes_a_break("Ana");
        assert!(roster.call("Ana"));
        roster.join("Ben");
        roster.join("Cyd");
        assert!(!roster.is_called("Ana"));
        assert!(roster.call("Cyd") && roster.is_next("Cyd"));
    }

    #[test]
    fn a_call_that_is_taken_back_leaves_the_break_alone() {
        let roster = Roster::new(1);
        roster.takes_a_break("Ana");
        assert!(roster.call("Ana") && roster.is_called("Ana"));
        roster.call_off();
        assert!(!roster.is_called("Ana"));
        assert_eq!(roster.may_be_called(), ["Ana"]);
        assert!(roster.call("Ana"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn whoever_waits_to_log_in_counts_those_that_have_yet_to_leave() {
        // Three have a place, Ana has been asked to leave but is still in a fight, and Cyd is
        // not in yet. Then only two may play.
        let (_stop, mut stop) = watch::channel(false);
        for roster in [Roster::new(3), Roster::new(3).with_players(3)] {
            for name in ["Ana", "Ben", "Cyd"] {
                assert!(roster.take_place(name, &mut stop).await);
            }
            roster.ask_to_leave("Ana");
            roster.set_limit(2, "test");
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
