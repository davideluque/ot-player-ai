//! How long the bots' thoughts take. They all think one after the other in one thread, so
//! a slow thought of one keeps all the others waiting. Once an hour the log says how long
//! one takes, usually and at worst, and what they were spent on.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How often the log gets a line of it.
pub const TOLD_EVERY: Duration = Duration::from_secs(3600);
/// Lengths are counted in steps, so many to each doubling: a fifth more or less at most.
const STEPS: f64 = 4.0;
const LENGTHS: usize = 128;
/// So many kinds of work are named.
const NAMED: usize = 4;

/// What a stretch of time was spent on, when it was no thought.
const LISTENING: &str = "taking in what the server says";

#[derive(Debug)]
struct Tally {
    since: Instant,
    /// How many thoughts were of each length.
    lengths: [u32; LENGTHS],
    thoughts: u32,
    longest: Option<(Duration, String, String)>,
    spent_on: HashMap<String, Duration>,
}

impl Tally {
    fn new() -> Self {
        let (since, spent_on) = (Instant::now(), HashMap::new());
        Self { since, lengths: [0; LENGTHS], thoughts: 0, longest: None, spent_on }
    }

    fn spend(&mut self, on: &str, took: Duration) {
        if let Some(sum) = self.spent_on.get_mut(on) {
            *sum += took;
        } else {
            self.spent_on.insert(on.to_string(), took);
        }
    }

    /// In milliseconds: the length that this share of the thoughts stays under.
    fn under(&self, share: f64) -> f64 {
        let mut left = f64::from(self.thoughts) * share;
        let step = self.lengths.iter().position(|count| {
            left -= f64::from(*count);
            left <= 0.0
        });
        2f64.powf((step.unwrap_or(LENGTHS - 1) + 1) as f64 / STEPS) / 1000.0
    }

    /// `None` when nobody has thought anything.
    fn told(&self, passed: Duration) -> Option<String> {
        let (longest, who, at) = self.longest.as_ref()?;
        let sum: Duration = self.spent_on.values().sum();
        let share = |part: Duration, of: Duration| 100.0 * part.as_secs_f64() / of.as_secs_f64().max(1e-9);
        let mut most: Vec<(&String, &Duration)> = self.spent_on.iter().collect();
        most.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let most: Vec<String> =
            most.iter().take(NAMED).map(|(what, took)| format!("{what} {:.0}%", share(**took, sum))).collect();
        Some(format!(
            "thinking took {:.1}% of one processor in the last {:.0} minutes: {} thoughts, half of them under \
             {:.2} ms, 99 of 100 under {:.2} ms, the longest {:.1} ms ({who}, {at}); it went on {}",
            share(sum, passed),
            passed.as_secs_f64() / 60.0,
            self.thoughts,
            self.under(0.5),
            self.under(0.99),
            longest.as_secs_f64() * 1000.0,
            most.join(", ")
        ))
    }
}

/// Kept by all the bots of the program together.
#[derive(Debug)]
pub struct Pace(RefCell<Tally>);

impl Default for Pace {
    fn default() -> Self {
        Self(RefCell::new(Tally::new()))
    }
}

impl Pace {
    /// `who` has thought for so long, being at this kind of thing.
    pub fn thought(&self, who: &str, at: &str, took: Duration) {
        let mut tally = self.0.borrow_mut();
        let micros = took.as_secs_f64() * 1e6;
        let step = (micros.max(1.0).log2() * STEPS) as usize;
        tally.lengths[step.min(LENGTHS - 1)] += 1;
        tally.thoughts += 1;
        if tally.longest.as_ref().is_none_or(|(longest, ..)| took > *longest) {
            tally.longest = Some((took, who.to_string(), at.to_string()));
        }
        tally.spend(at, took);
    }

    /// The same for what is not a thought: seeing and hearing.
    pub fn listened(&self, took: Duration) {
        self.0.borrow_mut().spend(LISTENING, took);
    }

    /// Once an hour what there is to say of it; then it counts anew.
    pub fn news(&self) -> Option<String> {
        let passed = self.0.borrow().since.elapsed();
        if passed >= TOLD_EVERY {
            self.so_far()
        } else {
            None
        }
    }

    /// What there is to say of it now; then it counts anew.
    pub fn so_far(&self) -> Option<String> {
        let tally = self.0.replace(Tally::new());
        tally.told(tally.since.elapsed())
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
        assert_eq!(pace.news(), None, "once an hour is often enough");
        let tally = pace.0.replace(Tally::new());
        let (half, most) = (tally.under(0.5), tally.under(0.99));
        assert!((0.1..0.125).contains(&half), "{half}");
        assert!((3.0..3.75).contains(&most), "{most}");
        let told = tally.told(Duration::from_secs(60)).unwrap();
        assert!(told.contains("1001 thoughts") && told.contains("the longest 12.0 ms (Bruno, shopping)"), "{told}");
        assert!(told.ends_with("it went on hunting 50%, shopping 29%, taking in what the server says 20%"), "{told}");
        assert_eq!(pace.so_far(), None, "it has begun anew");
    }

    #[test]
    fn when_the_hour_is_over_it_says_so_once() {
        let pace = Pace::default();
        pace.thought("Ana Lind", "idle", Duration::from_micros(50));
        // A machine that has only just started has no hour to go back.
        let Some(long_ago) = Instant::now().checked_sub(TOLD_EVERY) else { return };
        pace.0.borrow_mut().since = long_ago;
        assert!(pace.news().unwrap().contains("in the last 60 minutes: 1 thoughts"));
        assert_eq!(pace.news(), None);
    }

    #[test]
    fn a_thought_of_any_length_is_counted() {
        let pace = Pace::default();
        pace.thought("Ana Lind", "idle", Duration::ZERO);
        pace.thought("Ana Lind", "idle", Duration::from_secs(1_000_000));
        assert!(pace.so_far().unwrap().contains("2 thoughts"));
    }
}
