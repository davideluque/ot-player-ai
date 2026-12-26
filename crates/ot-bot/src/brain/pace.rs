//! How quick a bot is. Nobody acts the moment something happens: they have to see it,
//! understand it, and move a hand. Every bot has a pace of its own, it gets slower when
//! too much happens at once, and now and then something is noticed late or overlooked.

use crate::config::Personality;
use crate::rng::Rng;
use std::collections::HashMap;

/// Quicker than this is no human, however good.
pub const SOONEST_SECONDS: f64 = 0.2;
/// How often something is noticed late: when all is calm, and so much more often in
/// the greatest trouble.
const LATE: f64 = 0.04;
const LATE_IN_TROUBLE: f64 = 0.08;
/// The greatest trouble makes everything take this much longer.
const TROUBLE_SLOWS: f64 = 0.6;
/// One monster in so many is overlooked while there are others to go for.
const OVERLOOKED_ONE_IN: u64 = 25;

/// Something a bot has to see before it can act on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sight {
    /// Somebody to fight.
    Foe(u32),
    /// Several of them right beside it.
    Crowd,
    /// It is time to run.
    Danger,
    /// It is hurt.
    Wound,
    /// It is out of mana.
    Thirst,
    /// Somebody else is hurt.
    Friend(u32),
}

impl Sight {
    /// What was gone for so many seconds is something new again. One it thought of
    /// fighting a moment ago it still knows.
    fn lasts(self) -> f64 {
        if matches!(self, Sight::Foe(_)) {
            3.0
        } else {
            0.5
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Seen {
    acts_at: f64,
    last: f64,
}

#[derive(Clone, Debug)]
pub struct Pace {
    /// What it usually takes, in seconds. Zero (only tests have it): no time at all.
    usual: f64,
    seed: u64,
    rng: Rng,
    seen: HashMap<Sight, Seen>,
}

impl Default for Pace {
    fn default() -> Self {
        Self { usual: 0.0, seed: 0, rng: Rng::seeded(0), seen: HashMap::new() }
    }
}

impl Pace {
    pub fn of(personality: &Personality, seed: u64) -> Self {
        let Personality { brave, lazy, patient, .. } = *personality;
        let usual = 0.4 + 0.22 * lazy + 0.12 * patient - 0.1 * brave;
        Self { usual, seed, rng: Rng::seeded(seed), seen: HashMap::new() }
    }

    /// How long until it acts on what it sees now. `trouble` goes from 0 to 1.
    pub fn seconds(&mut self, trouble: f64) -> f64 {
        if self.usual == 0.0 {
            return 0.0;
        }
        let trouble = trouble.clamp(0.0, 1.0);
        let late = self.rng.chance(LATE + LATE_IN_TROUBLE * trouble);
        let late = if late { self.rng.range(1.8, 3.0) } else { 1.0 };
        let seconds = self.usual * self.rng.range(0.7, 1.5) * (1.0 + TROUBLE_SLOWS * trouble) * late;
        seconds.max(SOONEST_SECONDS)
    }

    /// Whether it can act by now on what it sees: called for as long as it is there.
    pub fn ready(&mut self, sight: Sight, trouble: f64, now: f64) -> bool {
        self.seen.retain(|sight, seen| now - seen.last <= sight.lasts());
        let acts_at = match self.seen.get(&sight) {
            Some(seen) => seen.acts_at,
            None => now + self.seconds(trouble),
        };
        self.seen.insert(sight, Seen { acts_at, last: now });
        now >= acts_at
    }

    /// That is over: the next time it is something new.
    pub fn forget(&mut self, sight: Sight) {
        self.seen.remove(&sight);
    }

    /// A fight began or ended: whom to go for next is a new question.
    pub fn forget_foes(&mut self) {
        self.seen.retain(|sight, _| !matches!(sight, Sight::Foe(_)));
    }

    /// Whether this monster escapes its notice at first, with others about.
    pub fn overlooks(&self, id: u32) -> bool {
        self.usual > 0.0 && Rng::seeded(self.seed ^ u64::from(id)).next_u64().is_multiple_of(OVERLOOKED_ONE_IN)
    }
}

/// How much is happening to it at once, 0 to 1: how badly it is hurt, and how many are at it.
pub fn trouble(health: f64, attackers: usize) -> f64 {
    let hurt = ((0.6 - health) / 0.4).clamp(0.0, 1.0);
    let beset = (attackers.saturating_sub(1) as f64 / 4.0).min(1.0);
    (0.6 * hurt + 0.6 * beset).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thousand reactions, the quickest first.
    fn thousand(personality: Personality, trouble: f64) -> Vec<f64> {
        let mut pace = Pace::of(&personality, 7);
        let mut all: Vec<f64> = (0..1000).map(|_| pace.seconds(trouble)).collect();
        all.sort_by(f64::total_cmp);
        all
    }

    #[test]
    fn everybody_has_a_pace_of_their_own_and_nobody_is_a_machine() {
        let quick = Personality { brave: 1.0, lazy: 0.0, patient: 0.0, ..Personality::default() };
        let slow = Personality { brave: 0.0, lazy: 1.0, patient: 1.0, ..Personality::default() };
        let (quick, slow) = (thousand(quick, 0.0), thousand(slow, 0.0));
        assert!(quick[0] >= SOONEST_SECONDS, "{}", quick[0]);
        assert!((0.25..0.45).contains(&quick[500]), "{}", quick[500]);
        assert!((0.6..1.0).contains(&slow[500]), "{}", slow[500]);
        // Now and then something is noticed late.
        assert!(quick[990] > 1.5 * quick[500], "{} and {}", quick[990], quick[500]);
    }

    #[test]
    fn everything_new_takes_its_own_moment_and_nothing_waits_for_ever() {
        let mut pace = Pace::of(&Personality::default(), 7);
        let first = |pace: &mut Pace, sight: Sight, from: f64| {
            let mut ticks = (0..60).map(|i| from + f64::from(i) / 10.0);
            ticks.find(|now| pace.ready(sight, 0.0, *now)).expect("some time") - from
        };
        assert!(first(&mut pace, Sight::Foe(1), 10.0) >= 0.2);
        // Another one is new, however long it has looked at the first.
        assert!(first(&mut pace, Sight::Foe(2), 16.0) >= 0.2);
        // Two that take turns are both seen in the end.
        let mut turns = (0..60).map(|i| (u32::from(i % 2 == 0), 30.0 + f64::from(i) / 10.0));
        assert!(turns.any(|(id, now)| pace.ready(Sight::Foe(id), 0.0, now)));
        // One that comes and goes is no stranger each time.
        let mut comes = (0..100).filter(|i| i % 20 < 4).map(|i| 50.0 + f64::from(i) / 10.0);
        assert!(comes.any(|now| pace.ready(Sight::Foe(9), 0.0, now)));
        // The next fight is a new question.
        pace.forget_foes();
        assert!(!pace.ready(Sight::Foe(9), 0.0, 60.0));
        assert!(Pace::default().ready(Sight::Danger, 1.0, 0.0));
    }

    #[test]
    fn trouble_makes_slower() {
        assert_eq!((trouble(1.0, 0), trouble(1.0, 1)), (0.0, 0.0));
        assert!(trouble(0.3, 1) > 0.3 && trouble(0.3, 5) > trouble(0.3, 1) && trouble(0.0, 50) <= 1.0);
        let calm = thousand(Personality::default(), 0.0);
        let beset = thousand(Personality::default(), 1.0);
        assert!(beset[500] > 1.4 * calm[500], "{} and {}", beset[500], calm[500]);
    }

    #[test]
    fn some_monsters_are_overlooked_and_not_the_same_by_everybody() {
        let (one, other) = (Pace::of(&Personality::default(), 1), Pace::of(&Personality::default(), 2));
        let count = (0..10_000).filter(|id| one.overlooks(*id)).count();
        assert!((300..500).contains(&count), "{count}");
        assert!((0..10_000).any(|id| one.overlooks(id) != other.overlooks(id)));
        assert!(!Pace::default().overlooks(3));
    }
}
