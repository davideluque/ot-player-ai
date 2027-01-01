//! One chance a day for all the bots together. Going home does not give it back.

use super::temperament::{lot, Today};
use super::{company, data::MoodDef, pieces, skull_hunt::Prey, tree, Brain, World};
use ot_game::{Condition, CreatureKind, Skull};

pub(super) struct Attempt {
    pub id: u32,
    pub name: String,
    pub began: f64,
}

#[derive(PartialEq)]
pub(super) enum Mood {
    Usual,
    Late,
    Bored { day: i64, until: f64, victims: Vec<String>, prey: Option<Prey> },
    // No second wind late that same day.
    Over { day: i64, victims: Vec<String> },
}

impl Mood {
    pub(super) fn victim(&self, name: &str) -> bool {
        match self {
            Self::Bored { victims, .. } | Self::Over { victims, .. } => {
                victims.iter().any(|v| v.eq_ignore_ascii_case(name))
            }
            _ => false,
        }
    }
}

impl MoodDef {
    fn duration(&self, bot: &str, name: &str, today: Today) -> Option<f64> {
        let Today { day, hunted, left } = today;
        if hunted < 2.0 * 3600.0 {
            return None;
        }
        let bot = bot.to_lowercase();
        if self.now.is_empty() {
            if lot(&format!("trouble {day}")) >= 1.0 / f64::from(self.days) {
                return None;
            }
            // Leave room for the wait and a whole mood before the next restart.
            let hour = lot(&format!("hour {day}")) * (21.0 - self.hours.1).max(0.0);
            let wait = 3.0 * lot(&format!("{bot} waits {day}"));
            if 86_400.0 - left < (hour + wait) * 3600.0 {
                return None;
            }
        } else if !self.now.eq_ignore_ascii_case(name) {
            return None;
        }
        let (short, long) = self.hours;
        let seconds = (short + (long - short) * lot(&format!("{bot} bored {day}"))) * 3600.0;
        (left > seconds).then_some(seconds)
    }
}

impl Brain {
    pub(super) fn mood_day(&self, world: &World) {
        if let Some(day) = world.rules.day((self.clock)()) {
            self.shared.people.borrow_mut().count_falls_on(day);
        }
    }

    pub(super) fn mood_players(&self) -> bool {
        self.behavior.mood.as_ref().is_some_and(|m| m.players)
            && self.behavior.temperaments.real_players != super::RealPlayers::Off
    }

    pub(super) fn bored(&self) -> bool {
        matches!(self.mood, Mood::Bored { .. })
    }

    /// Whoever strikes a bot that has picked on somebody comes to their aid, and does no wrong.
    pub(super) fn had_it_coming(&self, world: &World, by: &str) -> bool {
        let picked = match &self.mood {
            Mood::Bored { victims, .. } => !victims.is_empty(),
            // For striking somebody with a skull the server gives none, but it still bars the temple.
            Mood::Over { .. } => tree::open_to_attack(world) || world.conditions.has(Condition::ProtectionZoneBlock),
            _ => false,
        };
        picked && !self.shared.bots.borrow().contains(&by.to_lowercase())
    }

    pub(super) fn mood_over(&self) -> bool {
        matches!(self.mood, Mood::Over { .. })
    }

    pub(super) fn alone(&self, world: &World, now: f64) -> bool {
        let (owner, bands) = (self.shared.owner, self.shared.bands.borrow());
        !bands.leads(owner)
            && !bands.follows(owner)
            && !bands.coming_to_help(owner)
            && self.company.with().is_none()
            && !self.company.begins(now)
            && world.me().is_some_and(|me| !company::in_a_party(me.party_shield))
    }

    // The profiles give no red skull threshold. Count even doubtful kills and stop at two.
    fn enough_kills(&self) -> bool {
        self.shared.people.borrow().fallen_today.len() >= 2
    }

    pub(super) fn try_mood(&mut self, world: &World, today: Today, now: f64, clock: f64) -> bool {
        let Some(def) = &self.behavior.mood else { return false };
        let day = today.day;
        let shared = &self.shared;
        if self.temper.attacks
            || self.temper.name.eq_ignore_ascii_case("friendly")
            || shared.bands.borrow().mood_day.is_some_and(|taken| taken >= day)
        {
            return false;
        }
        let Some(seconds) = def.duration(&shared.born, &shared.name, today) else { return false };
        shared.people.borrow_mut().count_falls_on(day);
        let around =
            pieces::Surroundings { world, knowledge: &shared.knowledge, claims: &shared.claims, owner: shared.owner };
        if world.dead
            || world.me().is_some_and(|me| tree::has_a_mark(me.skull))
            || world.conditions.has(Condition::ProtectionZoneBlock)
            || world.conditions.has(Condition::InAFight)
            || !self.alone(world, now)
            || self.giving_way(now)
            || shared.on_island(world)
            || world.pos.is_none_or(|here| tree::keeps_away_from(&around, here))
            || self.skull_hunt.target().is_some()
            || self.locating()
            || self.rescuer.whom().is_some()
            || self.reflexes.helping.is_some()
            || self.target(world).is_some_and(|c| c.kind == CreatureKind::Player)
            || self.making_room.is_some()
            || self.to_shelter
            || self.enough_kills()
        {
            return false;
        }
        let (mana, wand) = self.mana_and_wand(world, now);
        let with = world.rules.characters.fights_with(self.pack.vocation());
        let supplies = self.duel_supplies(&around, mana, wand, with, now);
        if !self.fit_to_hunt(world, supplies, now) {
            return false;
        }
        shared.bands.borrow_mut().mood_day = Some(day);
        shared.bands.borrow_mut().mood_bot = None;
        shared.bands.borrow_mut().mood_pair = None;
        self.mood = Mood::Bored { day, until: clock + seconds, victims: Vec::new(), prey: None };
        self.temper = self.temper.turned_naughty();
        shared.people.borrow_mut().skull_story("is bored and in a mood for trouble".into());
        true
    }

    // Count the attack order too. The server may land the first blow before our next turn.
    pub(super) fn remember_victim(&mut self, world: &World) {
        let Mood::Bored { until, victims, prey, .. } = &mut self.mood else { return };
        // The hunt may have watched the old target again just before giving up.
        if let Some(previous) = prey {
            self.pack.unwatch(previous.id);
        }
        let foe = self.reflexes.target().and_then(|id| world.creatures.get(&id));
        *prey = foe.filter(|c| c.kind == CreatureKind::Player).map(|c| {
            if !victims.contains(&c.name) {
                if self.mood_fight.is_some() {
                    self.shared.bands.borrow_mut().mood_pair = Some((self.shared.name.clone(), c.name.clone()));
                }
                victims.push(c.name.clone());
                self.shared.bands.borrow_mut().mood_bot = Some((self.shared.name.clone(), *until));
            }
            self.pack.unwatch(c.id);
            Prey::seen(world, c)
        });
    }

    pub(super) fn check_mood(&mut self, world: &World, now: f64) {
        let Mood::Bored { day, until, .. } = self.mood else { return };
        let clock = (self.clock)();
        let lost = self.mood_fight.as_ref().is_some_and(|fight| {
            world
                .creatures
                .get(&fight.id)
                .is_none_or(|foe| !self.mood_allows(world, foe, &self.shared.people.borrow(), now))
        });
        if lost
            || self.behavior.mood.is_none()
            || world.dead
            || clock >= until
            || world.rules.day(clock) != Some(day)
            || self.giving_way(now)
            || self.enough_kills()
            || world.me().is_some_and(|me| matches!(me.skull, Skull::Orange | Skull::Red | Skull::Black))
        {
            self.end_mood();
        }
    }

    pub(super) fn release_mood(&mut self) {
        let Some(fight) = self.mood_fight.take() else { return };
        let mut bands = self.shared.bands.borrow_mut();
        bands.skull_hunts.release(&fight.name, self.shared.owner, false);
        bands.peace.finish_mood(&fight.name, (self.clock)() as u64, self.behavior.hunts.peace_seconds(false));
        self.reflexes.drop_player(fight.id);
        self.mover.stop();
        self.gets_out = Some(self.skull_hunt.turn);
    }

    /// Witnesses excuse whoever strikes a bot in the mood, and may see the last blow a frame later.
    pub(super) fn end_witness_excuse(&self) {
        if !self.bored() {
            return;
        }
        if let Some((_, until)) = &mut self.shared.bands.borrow_mut().mood_bot {
            *until = (self.clock)() + super::temperament::KILLED_WITHIN_SECONDS;
        }
    }

    pub(super) fn end_mood(&mut self) {
        self.release_mood();
        self.end_witness_excuse();
        let Mood::Bored { day, victims, .. } = &mut self.mood else { return };
        self.mood = Mood::Over { day: *day, victims: std::mem::take(victims) };
        self.temper = self.behavior.temperaments.of(&self.shared.born, self.shared.temperament.as_deref());
        self.prowl.forget(&mut self.mover);
        self.shared.people.borrow_mut().skull_story("is no longer in a mood for trouble".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_day_hour_wait_and_duration_are_the_same_after_starting_over() {
        let draws = |bot: &str| {
            let rule = MoodDef { players: false, days: 7, hours: (1.0, 2.0), now: String::new() };
            (0..100)
                .map(|day| {
                    (1_i32..=22).find_map(|hour| {
                        let today = Today { day, hunted: 7200.0, left: f64::from(24 - hour) * 3600.0 };
                        rule.duration(bot, bot, today).map(|seconds| (hour, seconds))
                    })
                })
                .collect::<Vec<_>>()
        };
        let days = draws("Wisp");
        assert_eq!(days, draws("wisp"));
        assert!(days.iter().any(Option::is_none));
        assert!(days.iter().flatten().any(|(_, seconds)| (3600.0..7200.0).contains(seconds)));
        let others = draws("Ember");
        assert_ne!(days, others);
        for (one, other) in days.into_iter().zip(others) {
            assert_eq!(one.is_some(), other.is_some());
            if let (Some((a, _)), Some((b, _))) = (one, other) {
                assert!((a - b).abs() <= 3);
            }
        }
    }
}
