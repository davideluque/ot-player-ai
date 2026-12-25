//! How somebody plays, in a few numbers: pauses, healing, looting, standing
//! about, and how long and when they are in the game.

use super::read::{Recording, LONGEST_MS};
use super::routes::{same_place, Stay};
use super::{Did, From, Saw, What};
use ot_game::Position;
use serde::Serialize;
use std::collections::BTreeMap;

/// Doing nothing for so long is a pause, and not only the time between two deeds.
const PAUSE_MS: u64 = 2000;
/// What is taken out of a body so long after a kill has nothing to do with it.
const LOOT_MS: u64 = 120_000;
/// So many of the places where most time was spent are told.
const PLACES: usize = 10;
const HOUR_MS: u64 = 3_600_000;

/// Many cases of the same thing, summed up.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Measure {
    pub seen: usize,
    /// A tenth of the cases are below this.
    pub low: f64,
    /// Half of them are.
    pub typical: f64,
    /// A tenth of them are above this.
    pub high: f64,
}

impl Measure {
    /// `None` of nothing.
    pub fn of(mut cases: Vec<f64>) -> Option<Self> {
        cases.sort_by(f64::total_cmp);
        let last = cases.len().checked_sub(1)?;
        let at = |share: f64| (cases[(last as f64 * share).round() as usize] * 100.0).round() / 100.0;
        Some(Self { seen: cases.len(), low: at(0.1), typical: at(0.5), high: at(0.9) })
    }
}

/// What nothing was seen of is left out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Habits {
    pub hours_played: f64,
    /// Minutes played in each hour of the day, from midnight on, UTC.
    pub minutes_by_hour: [u64; 24],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_minutes: Option<Measure>,
    pub pauses_per_hour: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_seconds: Option<Measure>,
    /// The share of health at which it heals.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heals_at_health: Option<Measure>,
    pub kills: usize,
    /// From a kill to the first thing taken out of a body, where it is clear whose
    /// body it was: with two dead and neither looked into, it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds_from_kill_to_loot: Option<Measure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stands_for_seconds: Option<Measure>,
    /// Where it stands most of the time.
    #[serde(rename = "stands_at")]
    pub places: Vec<Haunt>,
}

/// A place somebody comes back to.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Haunt {
    #[serde(serialize_with = "super::routes::as_numbers")]
    pub place: Position,
    pub times: usize,
    pub minutes: f64,
}

/// The cases themselves, gathered from one recording after the other.
#[derive(Default)]
pub struct Observed {
    pauses: Vec<f64>,
    heals: Vec<f64>,
    loots: Vec<f64>,
    kills: usize,
    stays: Vec<Stay>,
    /// When each session began and ended, by what its files call it.
    sessions: BTreeMap<u64, (u64, u64)>,
    played: u64,
    by_hour: [u64; 24],
}

impl Observed {
    pub fn take(&mut self, recording: &Recording, stays: &[Stay]) {
        self.time(recording);
        self.stays.extend(stays);
        let seconds = |ms: u64| ms as f64 / 1000.0;
        let (mut busy, mut health, mut foe, mut killed) = (None::<u64>, None, None, Vec::<u64>::new());
        for line in &recording.lines {
            match &line.what {
                // A pause ends with a deed. A step only says that a walk goes on.
                What::Did(did) => {
                    self.pauses.extend(busy.map(|since| line.t - since).filter(|ms| *ms >= PAUSE_MS).map(seconds));
                    busy = Some(line.t);
                    match did {
                        Did::Attack { id } => foe = Some(*id),
                        Did::Cast { heals: true, .. } | Did::Use { heals: true, .. } => self.heals.extend(health),
                        Did::Take { from: From::Container, .. } => {
                            killed.retain(|since| line.t - since <= LOOT_MS);
                            if let [since] = killed[..] {
                                self.loots.push(seconds(line.t - since));
                            }
                            killed.clear();
                        }
                        _ => {}
                    }
                }
                What::Saw(Saw::Step { .. }) => busy = Some(line.t),
                What::Saw(Saw::Me { health: Some(now), .. }) => health = Some(*now),
                What::Saw(Saw::Creature { id, health: Some(left), .. }) if *left <= 0.0 && foe == Some(*id) => {
                    foe = None;
                    killed.push(line.t);
                    self.kills += 1;
                }
                What::Saw(Saw::Died | Saw::Gap) => {
                    (busy, health, foe) = (None, None, None);
                    killed.clear();
                }
                What::Saw(_) => {}
            }
        }
    }

    fn time(&mut self, recording: &Recording) {
        let (header, length) = (&recording.header, recording.length());
        let end = header.began.saturating_add(length);
        // A session that began at an impossible time began with its file.
        let session = header.session.filter(|at| *at <= header.began && header.began - at <= LONGEST_MS);
        let began = session.unwrap_or(header.began);
        let known = self.sessions.entry(began).or_insert((began, end));
        known.1 = known.1.max(end);
        self.played += length;
        let mut at = header.began;
        while at < end {
            let next = (at / HOUR_MS + 1).saturating_mul(HOUR_MS).min(end);
            self.by_hour[(at / HOUR_MS % 24) as usize] += next - at;
            at = next;
        }
    }

    pub fn habits(self) -> Habits {
        let hours = self.played as f64 / HOUR_MS as f64;
        let tenths = |value: f64| (value * 10.0).round() / 10.0;
        let sessions = self.sessions.values().map(|(began, end)| (end - began) as f64 / 60_000.0).collect();
        Habits {
            hours_played: (hours * 100.0).round() / 100.0,
            minutes_by_hour: self.by_hour.map(|ms| (ms + 30_000) / 60_000),
            session_minutes: Measure::of(sessions),
            pauses_per_hour: if hours > 0.0 { tenths(self.pauses.len() as f64 / hours) } else { 0.0 },
            pause_seconds: Measure::of(self.pauses),
            heals_at_health: Measure::of(self.heals),
            kills: self.kills,
            seconds_from_kill_to_loot: Measure::of(self.loots),
            stands_for_seconds: Measure::of(self.stays.iter().map(|stay| stay.seconds).collect()),
            places: haunts(&self.stays),
        }
    }
}

/// The places most time was spent at; a few tiles more or less are the same place.
fn haunts(stays: &[Stay]) -> Vec<Haunt> {
    let mut haunts: Vec<Haunt> = Vec::new();
    for stay in stays {
        let minutes = stay.seconds / 60.0;
        match haunts.iter_mut().find(|haunt| same_place(haunt.place, stay.at)) {
            Some(haunt) => (haunt.times, haunt.minutes) = (haunt.times + 1, haunt.minutes + minutes),
            None => haunts.push(Haunt { place: stay.at, times: 1, minutes }),
        }
    }
    haunts.sort_by(|a, b| b.minutes.total_cmp(&a.minutes));
    haunts.truncate(PLACES);
    haunts.iter_mut().for_each(|haunt| haunt.minutes = (haunt.minutes * 10.0).round() / 10.0);
    haunts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learning::read::Learner;

    fn habits(files: &[&str]) -> Habits {
        let mut learner = Learner::default();
        for file in files {
            let recording = Recording::read(file.as_bytes()).unwrap();
            assert_eq!(recording.passed_over, 0, "{file}");
            learner.take(&recording);
        }
        learner.learned().habits
    }

    #[test]
    fn many_cases_come_to_three_numbers() {
        assert_eq!(Measure::of(Vec::new()), None);
        let one_to_eleven = (1..=11).rev().map(f64::from).collect();
        assert_eq!(Measure::of(one_to_eleven), Some(Measure { seen: 11, low: 2.0, typical: 6.0, high: 10.0 }));
    }

    #[test]
    fn healing_looting_and_pauses_are_noticed() {
        let got = habits(&[r#"{"learning":1,"began":0}
{"t":0,"saw":"me","place":{"x":100,"y":100,"z":7},"health":1.0}
{"t":100,"saw":"creature","id":1,"kind":"monster","name":"Rat","health":1.0}
{"t":100,"saw":"creature","id":2,"kind":"monster","name":"Rat","health":1.0}
{"t":1000,"did":"attack","id":1}
{"t":2000,"saw":"me","health":0.4}
{"t":2500,"did":"cast","spell":"exura","heals":true}
{"t":2600,"did":"cast","spell":"utani hur"}
{"t":4000,"saw":"creature","id":2,"health":0.0}
{"t":5000,"saw":"creature","id":1,"health":0.0}
{"t":7000,"did":"take","item":"gold coin","from":"container"}
{"t":7500,"did":"take","item":"cheese","from":"container"}
{"t":8000,"did":"walk","way":"east"}
{"t":10500,"saw":"step","to":{"x":101,"y":100,"z":7}}
{"t":11000,"did":"walk","way":"east"}
{"t":36000,"saw":"gone","id":1}"#]);
        let once = |value| Some(Measure { seen: 1, low: value, typical: value, high: value });
        assert_eq!(got.heals_at_health, once(0.4));
        assert_eq!((got.kills, got.seconds_from_kill_to_loot), (1, once(2.0)), "the other rat was somebody else's");
        assert_eq!(got.pause_seconds, once(4.4), "a slow step is no pause");
        assert_eq!(got.pauses_per_hour, 100.0);
        assert_eq!(got.stands_for_seconds, once(25.5), "the fight before is not standing about");
        assert_eq!((got.places[0].place, got.places[0].times), (Position::new(101, 100, 7), 1));
    }

    #[test]
    fn with_two_bodies_on_the_ground_nobody_can_say_which_one_was_looted_when() {
        let got = habits(&[r#"{"learning":1,"began":0}
{"t":1,"did":"attack","id":1}
{"t":1000,"saw":"creature","id":1,"health":0.0}
{"t":1001,"did":"attack","id":2}
{"t":5000,"saw":"creature","id":2,"health":0.0}
{"t":5100,"did":"take","item":"gold coin","from":"container"}
{"t":6000,"did":"attack","id":3}
{"t":7000,"saw":"creature","id":3,"health":0.0}
{"t":300000,"did":"attack","id":4}
{"t":301000,"saw":"creature","id":4,"health":0.0}
{"t":304000,"did":"take","item":"gold coin","from":"container"}"#]);
        assert_eq!(got.kills, 4);
        assert_eq!(got.seconds_from_kill_to_loot, Some(Measure { seen: 1, low: 3.0, typical: 3.0, high: 3.0 }));
    }

    #[test]
    fn the_files_of_one_session_are_one_session_and_the_hours_of_the_day_add_up() {
        // Half past nine to half past ten, in two files; and ten minutes the next day.
        let half_past_nine = 19 * HOUR_MS / 2;
        let file = |began: u64, session: u64, minutes: u64| {
            format!(
                "{{\"learning\":1,\"began\":{began},\"session\":{session}}}\n{{\"t\":{},\"saw\":\"gap\"}}",
                minutes * 60_000
            )
        };
        let next_day = half_past_nine + 24 * HOUR_MS;
        let got = habits(&[
            &file(half_past_nine, half_past_nine, 40),
            &file(half_past_nine + 40 * 60_000, half_past_nine, 20),
            &file(next_day, next_day, 10),
        ]);
        assert_eq!(got.session_minutes.map(|m| (m.seen, m.low, m.high)), Some((2, 10.0, 60.0)));
        assert_eq!((got.minutes_by_hour[9], got.minutes_by_hour[10]), (40, 30));
        assert_eq!(got.minutes_by_hour.iter().sum::<u64>(), 70);
        assert_eq!(got.hours_played, 1.17);
        // Nonsense in a header costs nothing.
        assert_eq!(habits(&[&file(u64::MAX, 3, 10)]).session_minutes.unwrap().seen, 1);
    }
}
