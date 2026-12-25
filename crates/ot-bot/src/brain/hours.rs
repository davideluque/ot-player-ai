//! Each bot's own hours: when it goes to bed, and how long it sleeps. They come
//! from its place among the bots of the program, so that they are the same every
//! day and after every restart, and spread around the clock: some sleep while
//! others play, however many there are.

const HOUR: f64 = 3600.0;
const DAY: f64 = 24.0 * HOUR;
/// Steps of this share of a circle never fall together, and leave no large gap
/// after any number of them.
const GOLDEN: f64 = 0.618_033_988_749_895;
/// Nobody goes to bed by the clock: a night begins up to this much later.
const LATER: f64 = 0.75 * HOUR;

/// How long the bots sleep, in hours: the shortest and the longest night.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoursDef {
    pub shortest: f64,
    pub longest: f64,
}

/// One bot's night, in seconds; `bed` counts from midnight, UTC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Night {
    bed: f64,
    length: f64,
}

impl Night {
    /// The night of the bot that is number `rank` in the list of them.
    pub fn of(rank: usize, def: HoursDef) -> Self {
        let share = |step: f64| (rank as f64 * step).fract();
        Self {
            bed: share(GOLDEN) * DAY,
            length: (def.shortest + (def.longest - def.shortest) * share(GOLDEN * GOLDEN)) * HOUR,
        }
    }

    /// How much of the night is left at this moment (seconds since 1970), if it
    /// is night for this bot.
    pub fn left(&self, at: f64) -> Option<f64> {
        // The night that is on may have begun yesterday.
        let today = (at / DAY).floor();
        [today - 1.0, today].into_iter().find_map(|day| {
            let begins = day * DAY + self.bed + (day * GOLDEN).fract() * LATER;
            let left = begins + self.length - at;
            (at >= begins && left > 0.0).then_some(left)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEF: HoursDef = HoursDef { shortest: 6.0, longest: 8.0 };

    #[test]
    fn a_bot_sleeps_once_a_day_for_as_long_as_written() {
        for rank in 0..10 {
            let night = Night::of(rank, DEF);
            let asleep = (0..10 * 24 * 60).filter(|m| night.left(1000.0 * DAY + f64::from(*m) * 60.0).is_some());
            let hours = asleep.count() as f64 / 600.0;
            assert!((5.9..=8.1).contains(&hours), "bot {rank} sleeps {hours} hours a day");
        }
    }

    #[test]
    fn what_is_left_of_a_night_ends_in_the_morning_even_past_midnight() {
        let night = Night { bed: 23.0 * HOUR, length: 7.0 * HOUR };
        let after_midnight = 1000.0 * DAY + 2.0 * HOUR;
        let left = night.left(after_midnight).unwrap();
        assert!((4.0 * HOUR..=4.0 * HOUR + LATER).contains(&left));
        assert_eq!(night.left(after_midnight + left), None);
        assert!(night.left(after_midnight + left - 1.0).is_some());
    }

    #[test]
    fn some_are_always_awake() {
        for bots in [3, 5, 10] {
            let nights: Vec<Night> = (0..bots).map(|rank| Night::of(rank, DEF)).collect();
            for minute in 0..3 * 24 * 60 {
                let at = 1000.0 * DAY + f64::from(minute) * 60.0;
                let asleep = nights.iter().filter(|night| night.left(at).is_some()).count();
                assert!(asleep * 3 <= bots * 2, "{asleep} of {bots} asleep at minute {minute}");
            }
        }
    }
}
