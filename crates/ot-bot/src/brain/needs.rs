//! Needs: slow drives between 0 and 1 that rise and fall with what the bot does.
//! What moves each need is decided here; how fast is a number in the data files.

use crate::config::Personality;
use crate::rng::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// The urge to move: grows while standing still, fades while on the move.
    Restless,
}

impl Need {
    pub const ALL: [Need; 1] = [Need::Restless];

    pub fn name(self) -> &'static str {
        match self {
            Need::Restless => "restless",
        }
    }

    pub fn parse(name: &str) -> Option<Need> {
        Need::ALL.into_iter().find(|n| n.name() == name)
    }
}

/// Change per minute, per need, in the order of `Need::ALL`.
#[derive(Clone, Debug, PartialEq)]
pub struct NeedRates {
    pub rise_per_minute: [f64; Need::ALL.len()],
    pub fall_per_minute: [f64; Need::ALL.len()],
}

#[derive(Clone, Debug)]
pub struct Needs {
    values: [f64; Need::ALL.len()],
}

impl Needs {
    /// Bots do not all start in the same mood.
    pub fn new(rng: &mut Rng) -> Self {
        Self { values: std::array::from_fn(|_| rng.range(0.2, 0.8)) }
    }

    pub fn get(&self, need: Need) -> f64 {
        self.values[need as usize]
    }

    pub fn set(&mut self, need: Need, value: f64) {
        self.values[need as usize] = value.clamp(0.0, 1.0);
    }

    /// Advances the needs by `seconds`.
    pub fn update(&mut self, seconds: f64, walking: bool, rates: &NeedRates, personality: &Personality) {
        let i = Need::Restless as usize;
        // A lazy bot gets restless slowly and has enough of walking quickly.
        let change = if walking {
            -rates.fall_per_minute[i] * (0.6 + 0.8 * personality.lazy)
        } else {
            rates.rise_per_minute[i] * (1.4 - 0.8 * personality.lazy)
        };
        self.values[i] = (self.values[i] + change * seconds / 60.0).clamp(0.0, 1.0);
    }
}
