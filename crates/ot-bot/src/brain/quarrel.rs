//! Somebody takes what is the bot's: hits the monster it is fighting, again and again, or
//! empties the body of what it killed. A person puts up with some of that, then says
//! something, and says it once more. What comes after is a matter of temperament: most
//! let it be or go somewhere else, and a few come to blows.
//!
//! Nothing here strikes. It says whom the bot would go for, and why; the hunting step
//! does it, if the switch for real players and the server's marks allow it.

use super::duel::Odds;
use super::temperament::{People, Temperament};
use crate::rng::Rng;
use crate::voice::Voice;
use ot_game::deed::Speech;
use std::collections::HashMap;

/// Hits at the same monster within this long are one and the same annoyance.
const SAME_SECONDS: f64 = 8.0;
/// A body emptied counts for so many monsters.
const THEFT_COUNTS: f64 = 2.5;
/// After so long without another one it has calmed down.
const CALMS_SECONDS: f64 = 420.0;
/// How long words are given to work: least and most.
const WORDS_SECONDS: (f64, f64) = (6.0, 14.0);
/// What it made up its mind to holds this long.
const HOLDS_SECONDS: f64 = 180.0;
/// Against somebody this much stronger nobody begins a fight.
const FAIR: f64 = 0.85;

/// What a bot says about it. `{name}` is the other one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub mine: Vec<String>,
    pub thief: Vec<String>,
    pub enough: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    TookMonster,
    Stole,
}

impl Wrong {
    fn in_words(self) -> &'static str {
        match self {
            Wrong::TookMonster => "kept taking its monsters",
            Wrong::Stole => "took what it had killed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    LetsBe,
    Leaves,
    Fights,
}

#[derive(Debug)]
struct Quarrel {
    name: String,
    /// How much there has been, and what it was last.
    anger: f64,
    wrong: Wrong,
    last: f64,
    /// How much this bot puts up with from this one.
    patience: f64,
    /// How often it has said something, and until when that is given to work.
    said: u32,
    waits_until: f64,
    answer: Option<(Answer, f64)>,
}

/// What the bot goes by when words were not enough.
pub struct Mood<'a> {
    pub temper: &'a Temperament,
    pub brave: f64,
    /// 0 to 1.
    pub patient: f64,
    /// The two sides, if the other one is in sight.
    pub odds: Option<Odds>,
    /// Whether the bot may strike at this one at all, and it would be no folly: no mark
    /// from the last fight, not too soon after it.
    pub may_fight: bool,
}

#[derive(Debug, Default)]
pub struct Quarrels {
    with: HashMap<String, Quarrel>,
    /// The monsters in sight that are a real player's: about those there is no quarrel.
    pub theirs: Vec<u32>,
}

impl Quarrels {
    /// Somebody did that to the bot just now.
    pub fn wronged(&mut self, name: &str, wrong: Wrong, patient: f64, rng: &mut Rng, now: f64) {
        self.with.retain(|_, quarrel| now - quarrel.last < CALMS_SECONDS);
        let fresh = || Quarrel {
            name: name.to_string(),
            anger: 0.0,
            wrong,
            last: f64::NEG_INFINITY,
            patience: 1.0 + 2.5 * patient * rng.range(0.6, 1.4) + rng.range(0.0, 1.0),
            said: 0,
            waits_until: now,
            answer: None,
        };
        let quarrel = self.with.entry(name.to_lowercase()).or_insert_with(fresh);
        if wrong == Wrong::TookMonster && now - quarrel.last < SAME_SECONDS {
            return;
        }
        // While its words are still sinking in, it does not count.
        if now >= quarrel.waits_until {
            quarrel.anger += if wrong == Wrong::Stole { THEFT_COUNTS } else { 1.0 };
        }
        (quarrel.wrong, quarrel.last) = (wrong, now);
    }

    /// Those it has something to say to, or to make up its mind about: the names.
    pub fn open(&self) -> Vec<String> {
        let open = |quarrel: &&Quarrel| quarrel.answer.is_none() && quarrel.anger >= quarrel.patience;
        self.with.values().filter(open).map(|quarrel| quarrel.name.clone()).collect()
    }

    /// Says something, or decides once that has been of no use.
    #[allow(clippy::too_many_arguments)]
    pub fn answer(
        &mut self,
        name: &str,
        mood: &Mood,
        lines: &Lines,
        people: &mut People,
        voice: &mut Voice,
        rng: &mut Rng,
        now: f64,
    ) {
        let Some(quarrel) = self.with.get_mut(&name.to_lowercase()) else { return };
        if quarrel.answer.is_some() || quarrel.anger < quarrel.patience || now < quarrel.waits_until {
            return;
        }
        // Once, and mostly a second time.
        if quarrel.said == 0 || (quarrel.said == 1 && rng.chance(0.4 + 0.5 * mood.patient)) {
            let lines = match (quarrel.said, quarrel.wrong) {
                (0, Wrong::TookMonster) => &lines.mine,
                (0, Wrong::Stole) => &lines.thief,
                _ => &lines.enough,
            };
            if let Some(line) = rng.pick(lines) {
                voice.say(Speech::Say(line.replace("{name}", name)), now, rng);
            }
            people.tell_for_good(format!("asks {name} to stop: {}", quarrel.wrong.in_words()), now);
            quarrel.said += 1;
            quarrel.waits_until = now + rng.range(WORDS_SECONDS.0, WORDS_SECONDS.1);
            // The next one is enough.
            quarrel.anger = quarrel.patience - 0.5;
            return;
        }
        let (answer, why) = decide(mood, rng);
        quarrel.answer = Some((answer, now + HOLDS_SECONDS));
        let does = match answer {
            Answer::LetsBe => "lets it be with",
            Answer::Leaves => "leaves the place to",
            Answer::Fights => "has had enough of",
        };
        people.tell_for_good(format!("{does} {name}, who {}: {why}", quarrel.wrong.in_words()), now);
    }

    /// Whom it has made up its mind to go for.
    pub fn fights(&self, now: f64) -> Option<&str> {
        self.with(Answer::Fights, now)
    }

    /// Whom it leaves the place to.
    pub fn leaves(&self, now: f64) -> Option<&str> {
        self.with(Answer::Leaves, now)
    }

    fn with(&self, wanted: Answer, now: f64) -> Option<&str> {
        let so = |quarrel: &&Quarrel| quarrel.answer.is_some_and(|(answer, until)| answer == wanted && now < until);
        self.with.values().find(so).map(|quarrel| quarrel.name.as_str())
    }

    /// It has come to blows, or cannot any more: that is that.
    pub fn is_over(&mut self, name: &str) {
        self.with.remove(&name.to_lowercase());
    }
}

/// Words were not enough. What now?
fn decide(mood: &Mood, rng: &mut Rng) -> (Answer, String) {
    let ratio = mood.odds.map(|odds| odds.ratio() * rng.range(0.8, 1.25));
    let willing = mood.temper.quarrels * (0.5 + mood.brave);
    if let (Some(ratio), Some(odds)) = (ratio, mood.odds) {
        if mood.may_fight && ratio >= FAIR && rng.chance((willing * ratio.min(1.5)).min(1.0)) {
            return (Answer::Fights, odds.in_words());
        }
    }
    // The patient stay and grumble, the others look for a better place.
    if rng.chance(0.25 + 0.5 * mood.patient) {
        (Answer::LetsBe, "not worth a fight".into())
    } else if ratio.is_some_and(|ratio| ratio < FAIR) {
        (Answer::Leaves, "no chance against them".into())
    } else {
        (Answer::Leaves, "rather hunts in peace".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVEN: Odds = Odds {
        my_level: 50.0,
        my_health: 1.0,
        their_level: 50.0,
        their_health: 1.0,
        others: 0,
        friends: 0,
        armed: true,
        heals: true,
        to_safety: Some(20),
        shut_out: false,
    };

    struct Scene {
        quarrels: Quarrels,
        temper: Temperament,
        people: People,
        voice: Voice,
        rng: Rng,
        now: f64,
        said: Vec<String>,
    }

    impl Scene {
        fn new(quarrels: f64, seed: u64) -> Self {
            Scene {
                quarrels: Quarrels::default(),
                temper: Temperament { quarrels, ..Temperament::neutral() },
                people: People::default(),
                voice: Voice::new(Vec::new(), &crate::profile::rules().talk),
                rng: Rng::seeded(seed),
                now: 0.0,
                said: Vec::new(),
            }
        }

        /// Ana takes a monster every fifteen seconds for so many seconds.
        fn pass(&mut self, seconds: u32, wrong: Option<Wrong>, odds: Odds, may_fight: bool) {
            let list = |line: &str| vec![line.to_string()];
            let lines =
                Lines { mine: list("mine {name}"), thief: list("give it back"), enough: list("last time {name}") };
            for second in 0..seconds {
                self.now += 1.0;
                if let Some(wrong) = wrong.filter(|_| second % 15 == 0) {
                    self.quarrels.wronged("Ana", wrong, 0.5, &mut self.rng, self.now);
                }
                for name in self.quarrels.open() {
                    let mood = Mood { temper: &self.temper, brave: 0.5, patient: 0.5, odds: Some(odds), may_fight };
                    let (people, voice) = (&mut self.people, &mut self.voice);
                    self.quarrels.answer(&name, &mood, &lines, people, voice, &mut self.rng, self.now);
                }
                let mut out = Vec::new();
                self.voice.tick(self.now, &mut out);
                self.said.extend(out.into_iter().filter_map(|deed| match deed {
                    ot_game::Deed::Say(speech) => Some(speech.text().to_string()),
                    _ => None,
                }));
            }
        }
    }

    #[test]
    fn once_is_nothing_and_words_come_before_blows() {
        let mut s = Scene::new(1.0, 3);
        s.pass(15, Some(Wrong::TookMonster), EVEN, true);
        s.pass(400, None, EVEN, true);
        assert!(s.said.is_empty() && s.quarrels.fights(s.now).is_none(), "{:?}", s.said);
        for _ in 0..40 {
            if s.quarrels.fights(s.now).is_some() {
                break;
            }
            s.pass(15, Some(Wrong::TookMonster), EVEN, true);
        }
        assert_eq!(s.quarrels.fights(s.now), Some("Ana"));
        assert_eq!(s.said[0], "mine Ana", "{:?}", s.said);
        assert!(s.people.news().iter().any(|line| line.contains("has had enough of Ana")));
        s.quarrels.is_over("Ana");
        assert_eq!(s.quarrels.fights(s.now), None);
    }

    #[test]
    fn whoever_stops_when_asked_hears_no_more_of_it() {
        let mut s = Scene::new(1.0, 5);
        while s.said.is_empty() {
            s.pass(15, Some(Wrong::Stole), EVEN, true);
        }
        assert_eq!(s.said, ["give it back"]);
        s.pass(600, None, EVEN, true);
        assert_eq!(s.said.len(), 1);
        assert_eq!((s.quarrels.fights(s.now), s.quarrels.leaves(s.now)), (None, None));
    }

    /// How a hundred quarrels end: let be, left, fought.
    fn ends(quarrels: f64, odds: Odds, may_fight: bool) -> [u32; 3] {
        let mut ends = [0; 3];
        for seed in 0..100 {
            let mut s = Scene::new(quarrels, seed);
            while s.quarrels.with.values().all(|quarrel| quarrel.answer.is_none()) {
                s.pass(15, Some(Wrong::TookMonster), odds, may_fight);
            }
            let (answer, _) = s.quarrels.with["ana"].answer.unwrap();
            ends[answer as usize] += 1;
        }
        ends
    }

    #[test]
    fn most_let_it_be_and_nobody_begins_what_it_must_not_or_cannot_win() {
        let [be, left, fought] = ends(0.05, EVEN, true);
        assert!(be > 25 && left > 25 && fought < 15, "{be} {left} {fought}");
        assert!(ends(0.7, EVEN, true)[2] > 45);
        assert_eq!(ends(1.0, EVEN, false)[2], 0, "the switch, or a mark from the last one");
        assert_eq!(ends(1.0, Odds { their_level: 120.0, ..EVEN }, true)[2], 0, "much stronger");
    }
}
