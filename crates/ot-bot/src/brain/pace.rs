//! How quick a bot is. Nobody acts the moment something happens: they have to see it,
//! understand it, and move a hand. Every bot has a pace of its own, it gets slower when
//! too much happens at once, and now and then something is noticed late or overlooked.

use crate::config::Personality;
use crate::rng::Rng;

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

#[derive(Clone, Debug)]
pub struct Pace {
    /// What it usually takes, in seconds. Zero (only tests have it): no time at all.
    usual: f64,
    seed: u64,
    rng: Rng,
}

impl Default for Pace {
    fn default() -> Self {
        Self { usual: 0.0, seed: 0, rng: Rng::seeded(0) }
    }
}

impl Pace {
    pub fn of(personality: &Personality, seed: u64) -> Self {
        let Personality { brave, lazy, patient, .. } = *personality;
        let usual = 0.4 + 0.22 * lazy + 0.12 * patient - 0.1 * brave;
        Self { usual, seed, rng: Rng::seeded(seed) }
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
