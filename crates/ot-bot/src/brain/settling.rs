//! How a bot feels about the cities it knows, and when it moves its home. Good hunts and
//! kind people make it like a place; an empty hunt, an enemy or a death there count
//! against it; and each has a taste of its own. What was long ago weighs less.
//!
//! It moves only where it has been several times over some days, when it has liked it
//! clearly better there than at home, and not again for a good while. The restless move
//! sooner, the patient hardly ever.

use crate::config::Personality;
use crate::rng::Rng;
use std::collections::HashMap;

const DAY: u64 = 24 * 3600;
/// What it has lived through in a city counts half after so many days.
const HALF_LIFE_DAYS: f64 = 20.0;
/// So much experience has to come together before a feeling is more than a first look.
const FIRST_LOOKS: f64 = 3.0;
/// How far taste alone goes, either way.
const TASTE: f64 = 0.25;
/// Having been there less often than this it does not think of staying.
const VISITS: usize = 3;
/// After a move it lives there for this many times as long as it wants to know a city.
const LIVES_TIMES: f64 = 3.0;
/// When everything speaks for it, it still sleeps on it half of the time.
const MAKES_UP_ITS_MIND: f64 = 0.5;

/// What a bot can live through in a city.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Hunts,
    People,
    Deaths,
}

/// What a bot has lived through in one city.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fondness {
    /// The good less the bad, as it was at `at`: of its hunts, of whom it met, and of its
    /// deaths. And how much there was of all of it.
    pub hunts: f64,
    pub people: f64,
    pub deaths: f64,
    pub weight: f64,
    /// In seconds since 1970.
    pub at: u64,
    /// Since when it has lived there, if it once moved there.
    pub home_since: Option<u64>,
}

impl Fondness {
    /// What is left of it now.
    fn faded(&self, now: u64) -> Self {
        // To the second: things happen every few minutes, and each time it is counted anew.
        let days = now.saturating_sub(self.at) as f64 / DAY as f64;
        let left = 0.5_f64.powf(days / HALF_LIFE_DAYS);
        Self {
            hunts: self.hunts * left,
            people: self.people * left,
            deaths: self.deaths * left,
            weight: self.weight * left,
            at: now,
            home_since: self.home_since,
        }
    }

    /// Something happened there: `how` good, from -1 to 1, and how much that counts.
    fn feels(&mut self, of: Of, how: f64, weight: f64, now: u64) {
        *self = self.faded(now);
        let part = match of {
            Of::Hunts => &mut self.hunts,
            Of::People => &mut self.people,
            Of::Deaths => &mut self.deaths,
        };
        *part += how.clamp(-1.0, 1.0) * weight;
        self.weight += weight;
    }

    /// What it makes of its hunts, of the people and of its deaths there, the little it
    /// knows counting for little. Together they are from -1 to 1.
    fn parts(&self, now: u64) -> [f64; 3] {
        let left = self.faded(now);
        [left.hunts, left.people, left.deaths].map(|part| part / (left.weight + FIRST_LOOKS))
    }

    /// From -1 to 1: what it makes of it all together.
    pub fn liking(&self, now: u64) -> f64 {
        self.parts(now).iter().sum()
    }
}

/// The cities a bot has a feeling about, by their names.
#[derive(Clone, Debug, Default)]
pub struct Cities(HashMap<String, Fondness>);

impl Cities {
    pub fn remember(known: Vec<(String, Fondness)>) -> Self {
        Self(known.into_iter().collect())
    }

    pub fn feels(&mut self, city: &str, of: Of, how: f64, weight: f64, now: u64) -> Fondness {
        let fondness = self.0.entry(city.to_string()).or_default();
        fondness.feels(of, how, weight, now);
        *fondness
    }

    pub fn moves_to(&mut self, city: &str, now: u64) -> Fondness {
        let fondness = self.0.entry(city.to_string()).or_insert(Fondness { at: now, ..Fondness::default() });
        fondness.home_since = Some(now);
        *fondness
    }

    /// The city it last moved to, and when; `None` for one that lives where it always has.
    pub fn home(&self) -> Option<(&str, u64)> {
        let moved = self.0.iter().filter_map(|(name, f)| Some((name.as_str(), f.home_since?)));
        moved.max_by_key(|(name, since)| (*since, *name))
    }

    /// What it has lived through there, from -1 to 1.
    pub fn liking(&self, city: &str, now: u64) -> f64 {
        self.0.get(city).map_or(0.0, |fondness| fondness.liking(now))
    }

    fn parts(&self, city: &str, now: u64) -> [f64; 3] {
        self.0.get(city).map_or([0.0; 3], |fondness| fondness.parts(now))
    }
}

/// What a bot just likes or does not like about a city: always the same for the same two.
fn taste(owner: u32, city: &str) -> f64 {
    let mixed = city.bytes().fold(u64::from(owner) ^ 0x51_7C_C1_B7, |all, byte| {
        (all ^ u64::from(byte)).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23)
    });
    TASTE * (2.0 * Rng::seeded(mixed).unit() - 1.0)
}

/// What a bot weighs that is about to go home from `city`.
pub struct Stay<'a> {
    pub cities: &'a Cities,
    pub owner: u32,
    pub city: &'a str,
    pub home: &'a str,
    /// When it has come here by boat, in seconds since 1970, oldest first.
    pub visits: &'a [u64],
    /// So many days a city wants to be known.
    pub settle_days: f64,
    pub personality: &'a Personality,
    pub now: u64,
}

impl Stay<'_> {
    /// Whether it would rather live here.
    pub fn likes_it_better_here(&self) -> bool {
        let days = |since: u64| self.now.saturating_sub(since) as f64 / DAY as f64;
        let patient = self.personality.patient.clamp(0.0, 1.0);
        let known = self.visits.len() >= VISITS && self.visits.first().is_some_and(|at| days(*at) >= self.settle_days);
        let just_moved =
            self.cities.home().is_some_and(|(_, at)| days(at) < self.settle_days * LIVES_TIMES * (0.5 + patient));
        let all_told = |city: &str| taste(self.owner, city) + self.cities.liking(city, self.now);
        known && !just_moved && all_told(self.city) - all_told(self.home) > 0.1 + 0.4 * patient
    }

    pub fn stays_for_good(&self, rng: &mut Rng) -> bool {
        self.likes_it_better_here() && rng.chance(MAKES_UP_ITS_MIND)
    }

    /// Why, in plain words for its story: what tells this city from its home the most, and
    /// which of the two that is owed to.
    pub fn why(&self) -> String {
        let (here, home) = (self.cities.parts(self.city, self.now), self.cities.parts(self.home, self.now));
        let better = |part: usize| here[part] - home[part];
        let for_itself = |part: usize| here[part] + home[part] >= 0.0;
        let hunts = if for_itself(0) {
            "the hunting is better there".to_string()
        } else {
            format!("hunting around {} came to little", self.home)
        };
        let people = if for_itself(1) {
            "they have good company there".to_string()
        } else {
            format!("they had too much trouble with others in {}", self.home)
        };
        let deaths = format!("they died too often around {}", self.home);
        let tastes = taste(self.owner, self.city) - taste(self.owner, self.home);
        let reasons = [
            (better(0), hunts),
            (better(1), people),
            (better(2), deaths),
            (tastes, "they just like it there".to_string()),
        ];
        reasons.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).map_or(String::new(), |(_, why)| why)
    }
}

/// How good a hunt was, from -1 to 1, by the share of its time that was hunted.
pub fn hunt_was(share: f64) -> f64 {
    (1.4 * share - 0.6).clamp(-0.6, 0.8)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    #[test]
    fn a_death_is_forgiven_slowly_and_one_good_hunt_is_no_love() {
        let mut cities = Cities::default();
        cities.feels("Thais", Of::Hunts, 0.8, 1.0, NOW);
        let first = cities.liking("Thais", NOW);
        assert!(first > 0.0 && first < 0.25, "{first}");
        for _ in 0..9 {
            cities.feels("Thais", Of::Hunts, 0.8, 1.0, NOW);
        }
        let fond = cities.liking("Thais", NOW);
        cities.feels("Thais", Of::Deaths, -1.0, 3.0, NOW);
        let sore = cities.liking("Thais", NOW);
        assert!(fond > 0.5 && sore < fond - 0.25, "{fond} {sore}");
        assert!(cities.liking("Thais", NOW + 60 * DAY) < sore, "what was long ago matters less");
        assert_eq!(cities.liking("Carlin", NOW), 0.0);
        // A little every ten minutes fades like all at once.
        let mut often = Cities::default();
        often.feels("Thais", Of::Hunts, 1.0, 8.0, NOW);
        for minutes in 1..=2880 {
            often.feels("Thais", Of::People, 0.0, 0.0, NOW + minutes * 600);
        }
        let mut once = Cities::default();
        once.feels("Thais", Of::Hunts, 1.0, 8.0, NOW);
        let later = NOW + 20 * DAY;
        assert!((often.liking("Thais", later) - once.liking("Thais", later)).abs() < 1e-6);
        assert!((once.liking("Thais", later) - 4.0 / 7.0).abs() < 1e-6, "half of it is left after twenty days");
        assert!(hunt_was(0.0) < 0.0 && hunt_was(1.0) > 0.5);
    }

    #[test]
    fn it_stays_only_where_it_has_been_for_some_days_and_not_again_soon() {
        let mut cities = Cities::default();
        for _ in 0..20 {
            cities.feels("Carlin", Of::Hunts, 0.8, 1.0, NOW);
            cities.feels("Thais", Of::Hunts, -0.6, 1.0, NOW);
        }
        let restless = Personality { patient: 0.0, ..Personality::default() };
        let visits = [NOW - 5 * DAY, NOW - 3 * DAY, NOW - DAY];
        let likes = |cities: &Cities, city: &str, home: &str, visits: &[u64], now: u64| {
            let stay = Stay { cities, owner: 7, city, home, visits, settle_days: 4.0, personality: &restless, now };
            stay.likes_it_better_here()
        };
        assert!(likes(&cities, "Carlin", "Thais", &visits, NOW));
        assert!(!likes(&cities, "Thais", "Carlin", &visits, NOW));
        assert!(!likes(&cities, "Carlin", "Thais", &visits[1..], NOW), "been there twice");
        assert!(!likes(&cities, "Carlin", "Thais", &[NOW - DAY; 3], NOW), "since yesterday only");
        // It has moved, and then everything goes wrong there: not back the next day.
        cities.moves_to("Carlin", NOW);
        assert_eq!(cities.home(), Some(("Carlin", NOW)));
        for _ in 0..60 {
            cities.feels("Carlin", Of::Hunts, -1.0, 1.0, NOW);
            cities.feels("Thais", Of::Hunts, 0.8, 1.0, NOW);
        }
        assert!(!likes(&cities, "Thais", "Carlin", &visits, NOW + DAY));
        assert!(likes(&cities, "Thais", "Carlin", &visits, NOW + 7 * DAY));
    }

    #[test]
    fn it_can_say_what_made_the_city_dear_or_drove_it_from_home() {
        let why = |lived: &[(&str, Of, f64)]| {
            let mut cities = Cities::default();
            for (city, of, how) in lived {
                for _ in 0..20 {
                    cities.feels(city, *of, *how, 1.0, NOW);
                }
            }
            let (settle_days, personality) = (4.0, &Personality::default());
            let (city, home, visits) = ("Carlin", "Thais", &[][..]);
            Stay { cities: &cities, owner: 7, city, home, visits, settle_days, personality, now: NOW }.why()
        };
        assert_eq!(why(&[("Carlin", Of::Hunts, 0.8), ("Thais", Of::Hunts, 0.1)]), "the hunting is better there");
        assert_eq!(
            why(&[("Carlin", Of::Hunts, 0.1), ("Thais", Of::Hunts, -0.6)]),
            "hunting around Thais came to little"
        );
        assert_eq!(why(&[("Carlin", Of::People, 0.9), ("Thais", Of::Hunts, -0.1)]), "they have good company there");
        let trouble = "they had too much trouble with others in Thais";
        assert_eq!(why(&[("Carlin", Of::Hunts, 0.1), ("Thais", Of::People, -0.9)]), trouble);
        assert_eq!(why(&[("Thais", Of::Deaths, -1.0)]), "they died too often around Thais");
        // Both are much the same to it, but for what it just likes.
        let owner = (0..100).find(|owner| taste(*owner, "Carlin") > taste(*owner, "Thais")).unwrap();
        let (cities, personality) = (Cities::default(), &Personality::default());
        let (city, home, visits, settle_days) = ("Carlin", "Thais", &[][..], 4.0);
        let stay = Stay { cities: &cities, owner, city, home, visits, settle_days, personality, now: NOW };
        assert_eq!(stay.why(), "they just like it there");
    }

    /// A month of a hundred bots in five cities, made up: hunts go better in some than in
    /// others, now and then one dies, and every other day it goes to see another city.
    #[test]
    fn in_a_month_some_move_and_not_all_to_the_same_city() {
        let names = ["Thais", "Venore", "Carlin", "Ab'Dendriel", "Port Hope"];
        let (mut moves, mut lives) = (Vec::new(), HashMap::<&str, usize>::new());
        for bot in 0..100_u32 {
            let mut rng = Rng::seeded(u64::from(bot) + 1);
            let owner = 0x1000_0000 + bot * 131;
            let personality = Personality { patient: rng.unit(), ..Personality::default() };
            let mut home = names[bot as usize % names.len()];
            // Not every hunt suits everybody.
            let luck: Vec<f64> = names.iter().map(|_| rng.range(0.4, 0.95)).collect();
            let (mut cities, mut visits, mut moved) = (Cities::default(), HashMap::<&str, Vec<u64>>::new(), 0);
            for day in 0..30 {
                let now = NOW + day * DAY;
                let away = names[rng.index(names.len())];
                let hunts = if day % 2 == 0 && away != home { [(home, 3), (away, 4)] } else { [(home, 6), (home, 0)] };
                for (city, hunts) in hunts {
                    let at = names.iter().position(|name| *name == city).unwrap();
                    for _ in 0..hunts {
                        let share = (luck[at] + rng.range(-0.3, 0.3)).clamp(0.0, 1.0);
                        cities.feels(city, Of::Hunts, hunt_was(share), 1.0, now);
                    }
                    if rng.chance(0.05) {
                        cities.feels(city, Of::Deaths, -1.0, 3.0, now);
                    }
                }
                let city = hunts[1].0;
                if city == home {
                    continue;
                }
                let visits = visits.entry(city).or_default();
                visits.push(now);
                let (cities_now, personality) = (&cities, &personality);
                let settle_days = 4.0;
                let stay = Stay { cities: cities_now, owner, city, home, visits, settle_days, personality, now };
                if stay.stays_for_good(&mut rng) {
                    cities.moves_to(city, now);
                    (home, moved) = (city, moved + 1);
                }
            }
            moves.push(moved);
            *lives.entry(home).or_default() += 1;
        }
        let movers = moves.iter().filter(|n| **n > 0).count();
        assert!((10..=70).contains(&movers), "{movers} of a hundred have moved");
        assert!(moves.iter().all(|n| *n <= 3), "{moves:?}");
        assert!(lives.len() == names.len() && lives.values().all(|n| *n < 45), "{lives:?}");
    }
}
