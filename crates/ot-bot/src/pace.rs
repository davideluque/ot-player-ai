//! How long the bots' thoughts take, and how late their turns come. They all think one
//! after the other in one thread, so a slow thought of one keeps all the others waiting.
//! Once an hour the log says how it went, usually and at worst, and what the time went on.
//! It is time on the clock: whatever else keeps the machine busy meanwhile is in it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How often the log gets a line of it.
pub const TOLD_EVERY: Duration = Duration::from_secs(3600);
/// What takes longer than this gets a line of its own in the log, at the moment it happens.
const SLOW: Duration = Duration::from_millis(100);
/// Lengths are counted in steps, so many to each doubling: a fifth more or less at most.
const STEPS: f64 = 4.0;
const LENGTHS: usize = 128;
/// So many kinds of work are named.
const NAMED: usize = 4;

/// What a stretch of time was spent on, when it was no thought.
const LISTENING: &str = "taking in what the server says";

/// How often something took how long.
#[derive(Debug)]
struct Lengths {
    counts: [u32; LENGTHS],
    all: u32,
    longest: Duration,
}

impl Lengths {
    fn none() -> Self {
        Self { counts: [0; LENGTHS], all: 0, longest: Duration::ZERO }
    }

    fn add(&mut self, took: Duration) {
        let micros = took.as_secs_f64() * 1e6;
        let step = (micros.max(1.0).log2() * STEPS) as usize;
        self.counts[step.min(LENGTHS - 1)] += 1;
        self.all += 1;
        self.longest = self.longest.max(took);
    }

    /// In milliseconds: what this share of them did not take longer than.
    fn within(&self, share: f64) -> f64 {
        let mut left = f64::from(self.all) * share;
        let step = self.counts.iter().position(|count| {
            left -= f64::from(*count);
            left <= 0.0
        });
        let longest = self.longest.as_secs_f64() * 1000.0;
        // The last step has no end of its own.
        let end = step.filter(|step| *step < LENGTHS - 1);
        end.map_or(longest, |step| (2f64.powf((step + 1) as f64 / STEPS) / 1000.0).min(longest))
    }
}

#[derive(Debug)]
struct Tally {
    since: Instant,
    thoughts: Lengths,
    /// Who had the longest of them, and at what.
    slowest: Option<(String, String)>,
    /// How long after its time each turn came.
    late: Lengths,
    spent_on: HashMap<String, Duration>,
}

impl Tally {
    fn new(since: Instant) -> Self {
        let (thoughts, late, spent_on) = (Lengths::none(), Lengths::none(), HashMap::new());
        Self { since, thoughts, slowest: None, late, spent_on }
    }

    fn spend(&mut self, on: &str, took: Duration) {
        if let Some(sum) = self.spent_on.get_mut(on) {
            *sum += took;
        } else {
            self.spent_on.insert(on.to_string(), took);
        }
    }

    fn told(&self, passed: Duration) -> String {
        let minutes = passed.as_secs_f64() / 60.0;
        let Some((who, at)) = &self.slowest else {
            return format!("no bot had anything to think about in the last {minutes:.0} minutes");
        };
        let sum: Duration = self.spent_on.values().sum();
        let share = |part: Duration, of: Duration| 100.0 * part.as_secs_f64() / of.as_secs_f64().max(1e-9);
        let mut most: Vec<(&String, &Duration)> = self.spent_on.iter().collect();
        most.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let most: Vec<String> =
            most.iter().take(NAMED).map(|(what, took)| format!("{what} {:.0}%", share(**took, sum))).collect();
        // Rounded up: it did not take longer than that.
        let up = |ms: f64| (ms * 100.0).ceil() / 100.0;
        format!(
            "thinking and listening took {:.1}% of the last {minutes:.0} minutes: {} thoughts, half of them within \
             {:.2} ms, 99 of 100 within {:.2} ms, the longest {:.2} ms ({who}, {at}); 99 of 100 turns came at most \
             {:.2} ms late, the worst {:.2} ms; the time went on {}",
            share(sum, passed),
            self.thoughts.all,
            up(self.thoughts.within(0.5)),
            up(self.thoughts.within(0.99)),
            up(self.thoughts.within(1.0)),
            up(self.late.within(0.99)),
            up(self.late.within(1.0)),
            most.join(", ")
        )
    }
}

fn slow(at: &str, took: Duration) -> Option<String> {
    (took >= SLOW).then(|| format!("was slow: {} ms, {at}", took.as_millis()))
}

/// Kept by all the bots of the program together.
#[derive(Debug)]
pub struct Pace(RefCell<Tally>);

impl Default for Pace {
    fn default() -> Self {
        Self(RefCell::new(Tally::new(Instant::now())))
    }
}

impl Pace {
    /// A bot's turn has come, so long after its time.
    pub fn turn_came(&self, late: Duration) {
        self.0.borrow_mut().late.add(late);
    }

    /// `who` has thought for so long, being at this kind of thing.
    pub fn thought(&self, who: &str, at: &str, took: Duration) {
        if let Some(slow) = slow(at, took) {
            crate::log::line(who, slow);
        }
        let mut tally = self.0.borrow_mut();
        if tally.slowest.is_none() || took > tally.thoughts.longest {
            tally.slowest = Some((who.to_string(), at.to_string()));
        }
        tally.thoughts.add(took);
        tally.spend(at, took);
    }

    /// The same for what is not a thought: seeing and hearing.
    pub fn listened(&self, took: Duration) {
        if let Some(slow) = slow(LISTENING, took) {
            crate::log::line("otbot", slow);
        }
        self.0.borrow_mut().spend(LISTENING, took);
    }

    /// Once an hour what there is to say of it; then it counts anew.
    pub fn news(&self) -> Option<String> {
        self.news_at(Instant::now())
    }

    fn news_at(&self, now: Instant) -> Option<String> {
        let over = now.saturating_duration_since(self.0.borrow().since) >= TOLD_EVERY;
        over.then(|| self.begins_anew(now))
    }

    /// What there is to say of it now, if anybody has thought; then it counts anew.
    pub fn so_far(&self) -> Option<String> {
        let some = self.0.borrow().slowest.is_some();
        some.then(|| self.begins_anew(Instant::now()))
    }

    fn begins_anew(&self, now: Instant) -> String {
        let tally = self.0.replace(Tally::new(now));
        tally.told(now.saturating_duration_since(tally.since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_tells_what_is_usual_what_is_worst_and_what_it_went_on() {
        let pace = Pace::default();
        assert_eq!(pace.so_far(), None, "nobody has thought yet");
        for _ in 0..985 {
            pace.thought("Ana Lind", "hunting", Duration::from_micros(100));
        }
        for _ in 0..15 {
            pace.thought("Bruno", "shopping", Duration::from_millis(3));
        }
        pace.thought("Bruno", "shopping", Duration::from_millis(12));
        pace.listened(Duration::from_millis(40));
        for ms in [1, 1, 1, 700] {
            pace.turn_came(Duration::from_millis(ms));
        }
        assert_eq!(pace.news(), None, "once an hour is often enough");
        {
            let tally = pace.0.borrow();
            let (half, most) = (tally.thoughts.within(0.5), tally.thoughts.within(0.99));
            assert!((0.1..0.125).contains(&half), "{half}");
            assert!((3.0..3.75).contains(&most), "{most}");
            let (half, most) = (tally.late.within(0.5), tally.late.within(0.99));
            assert!((1.0..1.25).contains(&half), "{half}");
            assert!((699.9..700.1).contains(&most), "{most}");
        }
        let told = pace.so_far().unwrap();
        assert!(told.contains("1001 thoughts") && told.contains("the longest 12.00 ms (Bruno, shopping)"), "{told}");
        assert!(told.contains("late, the worst 700.00 ms"), "{told}");
        assert!(
            told.ends_with("the time went on hunting 50%, shopping 29%, taking in what the server says 20%"),
            "{told}"
        );
        assert_eq!(pace.so_far(), None, "it has begun anew");
    }

    #[test]
    fn only_what_keeps_the_others_waiting_gets_a_line_of_its_own() {
        assert_eq!(slow("walking", Duration::from_millis(99)), None);
        assert_eq!(slow("walking", Duration::from_millis(285)).unwrap(), "was slow: 285 ms, walking");
    }

    #[test]
    fn when_the_hour_is_over_it_says_so_once_also_when_nobody_was_there() {
        let pace = Pace::default();
        pace.thought("Ana Lind", "idle", Duration::from_micros(50));
        let later = Instant::now() + TOLD_EVERY;
        assert!(pace.news_at(later).unwrap().contains("the last 60 minutes: 1 thoughts"));
        assert_eq!(pace.news_at(later), None);
        let told = pace.news_at(later + TOLD_EVERY).unwrap();
        assert_eq!(told, "no bot had anything to think about in the last 60 minutes");
    }

    #[test]
    fn a_thought_of_any_length_is_counted_for_what_it_was() {
        let mut lengths = Lengths::none();
        lengths.add(Duration::ZERO);
        assert_eq!(lengths.within(0.5), 0.0);
        lengths.add(Duration::from_secs(1_000_000));
        assert!(lengths.within(0.5) < 0.01, "{}", lengths.within(0.5));
        assert_eq!(lengths.within(0.99), 1e9, "no thought is told shorter than it was");
    }
}
