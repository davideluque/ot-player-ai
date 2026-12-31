//! Needs: slow drives between 0 and 1 that rise and fall with what the bot does.
//! What moves each need is decided here; how fast is a number in the data files.

use super::{Brain, World, ON_THE_MOVE_SECONDS};
use crate::config::Personality;
use crate::rng::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// The urge to move: grows while standing still, fades while on the move.
    Restless,
    /// Things to see to in town (depot, shops, bank): grows with time, and eases
    /// when a goal that `satisfies` it is done.
    Errands,
    /// The wish to go out and fight something: grows with time, faster in the
    /// brave, and eases when a hunt is over.
    Hunt,
    /// Having been in the game long enough for now: grows all the time the bot
    /// is online, sooner in the lazy, and is gone when it comes back.
    Tired,
}

impl Need {
    pub const ALL: [Need; 4] = [Need::Restless, Need::Errands, Need::Hunt, Need::Tired];
    pub const NAMES: &'static str = "restless, errands, hunt, tired";

    pub fn name(self) -> &'static str {
        match self {
            Need::Restless => "restless",
            Need::Errands => "errands",
            Need::Hunt => "hunt",
            Need::Tired => "tired",
        }
    }

    pub fn parse(name: &str) -> Option<Need> {
        Need::ALL.into_iter().find(|n| n.name() == name)
    }
}

/// Change per minute, per need, in the order of `Need::ALL`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NeedRates {
    pub rise_per_minute: [f64; Need::ALL.len()],
    pub fall_per_minute: [f64; Need::ALL.len()],
    pub island_until_level: Option<u32>,
    pub island_hunt_floor: f64,
}

/// How long it lasts this time, as a share of what is usual for one like it.
const LASTS: (f64, f64) = (0.4, 2.0);

#[derive(Clone, Debug)]
pub struct Needs {
    values: [f64; Need::ALL.len()],
    /// Some days one plays for half an hour and some days for half the night: drawn anew
    /// each time it logs in. So those who began together do not all tire together.
    lasts: f64,
}

impl Needs {
    /// Bots do not all start in the same mood.
    pub fn new(rng: &mut Rng) -> Self {
        let mut needs = Self { values: std::array::from_fn(|_| rng.range(0.2, 0.8)), lasts: 1.0 };
        // Nobody logs in tired of the game.
        needs.values[Need::Tired as usize] = rng.range(0.0, 0.15);
        needs.lasts = rng.range(LASTS.0, LASTS.1);
        needs
    }

    pub fn get(&self, need: Need) -> f64 {
        self.values[need as usize]
    }

    pub fn set(&mut self, need: Need, value: f64) {
        self.values[need as usize] = value.clamp(0.0, 1.0);
    }

    /// Lowers a need: something was done about it.
    pub fn ease(&mut self, need: Need, amount: f64) {
        self.set(need, self.get(need) - amount);
    }

    /// Advances the needs by `seconds`.
    pub fn update(&mut self, seconds: f64, walking: bool, rates: &NeedRates, personality: &Personality, hunt_by: f64) {
        let minutes = seconds / 60.0;
        let i = Need::Restless as usize;
        // A lazy bot gets restless slowly and has enough of walking quickly.
        let change = if walking {
            -rates.fall_per_minute[i] * (0.6 + 0.8 * personality.lazy)
        } else {
            rates.rise_per_minute[i] * (1.4 - 0.8 * personality.lazy)
        };
        self.values[i] = (self.values[i] + change * minutes).clamp(0.0, 1.0);
        let i = Need::Errands as usize;
        self.values[i] = (self.values[i] + rates.rise_per_minute[i] * minutes).clamp(0.0, 1.0);
        let i = Need::Hunt as usize;
        let rise = rates.rise_per_minute[i] * (0.5 + personality.brave) * hunt_by;
        self.values[i] = (self.values[i] + rise * minutes).clamp(0.0, 1.0);
        let i = Need::Tired as usize;
        let rise = rates.rise_per_minute[i] * (0.6 + 0.8 * personality.lazy) / self.lasts;
        self.values[i] = (self.values[i] + rise * minutes).clamp(0.0, 1.0);
    }
}

impl Brain {
    pub(super) fn update_needs(&mut self, world: &World, now: f64) -> (f64, f64) {
        let elapsed = self.last_tick.map_or(0.0, |t| (now - t).clamp(0.0, 5.0));
        self.last_tick = Some(now);
        let on_the_move = now - self.last_step < ON_THE_MOVE_SECONDS;
        let (hunt_share, hunt_pace) = self.hunt_share(world);
        self.needs.update(elapsed, on_the_move, &self.behavior.needs, &self.personality, hunt_pace);
        (hunt_share, hunt_pace)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_who_began_together_do_not_tire_together() {
        let mut rates = NeedRates::default();
        rates.rise_per_minute[Need::Tired as usize] = 0.006;
        let mut rng = Rng::seeded(3);
        // The minute each of two hundred, all alike, has had enough.
        let mut minutes: Vec<u32> = (0..200)
            .map(|_| {
                let mut needs = Needs::new(&mut rng);
                let tires = |needs: &mut Needs| {
                    needs.update(60.0, false, &rates, &Personality::default(), 1.0);
                    needs.get(Need::Tired) > 0.7
                };
                (1..1000).find(|_| tires(&mut needs)).unwrap()
            })
            .collect();
        minutes.sort_unstable();
        assert!(minutes[20] * 2 < minutes[180], "{} {}", minutes[20], minutes[180]);
        // Never within half an hour does a third of them leave.
        let at_once = |from: u32| minutes.iter().filter(|m| (from..from + 30).contains(*m)).count();
        assert!((0..300).all(|from| at_once(from) < 67), "{minutes:?}");
    }
}
