//! A change of skull or creature id does not buy another roll.

use super::{reachable, Brain, Hunt, Position, World};
use crate::brain::pace;
use crate::world::Creature;
use ot_game::{CreatureKind, Direction, Skull};

const OUT_OF_SIGHT: f64 = 180.0;
const JUST_IN: f64 = 30.0;
const TRY_AGAIN: f64 = 4.0;

#[derive(Default)]
pub(super) struct Meeting {
    /// What happens during this meeting can count only at a later one.
    pub(super) old_score: bool,
    pub(super) told: bool,
    seen: f64,
    id: Option<u32>,
    pub(super) wait_until: f64,
    retry_at: f64,
    pub(super) decide_at: Option<f64>,
    /// None when this turn's meeting cannot lead to a decision.
    pub(super) ready: Option<bool>,
    pub(super) decided: bool,
    /// An abandoned hunt is final even if a friend starts one later.
    abandoned: bool,
    /// Its luck said no. Until an hour apart, meeting again is no new chance.
    pub(super) declined: bool,
    refused: bool,
    pub(super) fought: bool,
    pub(super) joining: Option<u32>,
}

impl Meeting {
    pub(super) fn decision_time(&self) -> Option<f64> {
        self.decide_at.map(|at| at.max(self.wait_until))
    }

    pub(super) fn refuse(&mut self, foe: &Creature, why: super::Reason, log: &mut Vec<String>) {
        self.decided = true;
        if !std::mem::replace(&mut self.refused, true) {
            log.push(format!("lets {} be: {}", foe.name, why.0));
        }
    }
}

// Away from the screen edge and passages an appearance might be a login.
fn just_in(world: &World, here: Position, at: Position) -> bool {
    let around = Direction::ALL.into_iter().filter_map(|dir| at.step(dir));
    !around.chain([at]).any(|p| !world.rules.sight.can_see(here, p) || world.changes_place(p))
}

impl Hunt {
    pub(super) fn end_meeting(&mut self, name: &str, seen: f64) {
        // A blow can end a search before the first turn with this player in sight.
        let meeting = self.meetings.entry(name.to_lowercase()).or_default();
        meeting.seen = meeting.seen.max(seen);
        meeting.decided = true;
        meeting.abandoned = true;
    }

    pub(in crate::brain) fn gone(&mut self, id: u32) {
        for meeting in self.meetings.values_mut().filter(|m| m.id == Some(id)) {
            meeting.id = None;
        }
    }

    /// Who hunted somebody does not come back to them as a helper.
    pub(in crate::brain) fn fought(&self, name: &str) -> bool {
        self.meetings.get(name).is_some_and(|m| m.fought)
    }

    #[cfg(test)]
    pub(in crate::brain) fn has_fought(&mut self, name: &str) {
        self.meetings.entry(name.to_lowercase()).or_default().fought = true;
    }

    pub(in crate::brain) fn thinking(&self, name: &str) -> Option<f64> {
        let meeting = self.meetings.get(name)?;
        meeting.decide_at.filter(|_| !meeting.decided && !self.crowded && self.turn >= meeting.wait_until)
    }

    /// Whether it may yet decide to go for them.
    pub(in crate::brain) fn weighs(&self, name: &str) -> bool {
        self.meetings.get(&name.to_lowercase()).is_some_and(|m| m.decide_at.is_some() && !m.decided)
    }

    pub(in crate::brain) fn blocked(&self, name: &str, now: f64) -> bool {
        self.meetings.get(name).is_some_and(|m| now < m.retry_at)
    }
}

impl Brain {
    /// Whether fear needs this turn's assessment of weapons, supplies and opponents.
    pub(in crate::brain) fn meet_skulls(&mut self, world: &World, here: Position, now: f64) -> bool {
        let enabled = self.hunts_players();
        let tracks = self.tracks_players();
        let notice = enabled || self.behavior.mood.is_some();
        let rules = &self.behavior.hunts;
        let hunt = &mut self.skull_hunt;
        let last = std::mem::replace(&mut hunt.turn, now);
        hunt.due.clear();
        let declined = (f64::from(rules.peace_minutes) * 60.0).max(OUT_OF_SIGHT);
        hunt.meetings.retain(|_, m| now - m.seen < if m.declined { declined } else { OUT_OF_SIGHT });
        if !notice && hunt.meetings.is_empty() {
            return false;
        }
        let mut reassess = false;
        let marked = |c: &&Creature| super::marked_player(&self.shared, world, c, None);
        hunt.crowded = world.visible_creatures().filter(marked).nth(1).is_some();
        let (least, most) = self.behavior.company.skull_seconds;
        for c in world.visible_creatures() {
            if c.name.is_empty()
                || c.kind != CreatureKind::Player
                || c.id == world.player_id
                || c.pos.z != here.z
                || c.health_percent == 0
            {
                continue;
            }
            let key = c.name.to_lowercase();
            if !notice && !hunt.meetings.contains_key(&key) {
                continue;
            }
            let meeting = hunt.meetings.entry(key.clone()).or_insert_with(|| Meeting {
                old_score: rules.grudges
                    && !self.shared.bots.borrow().contains(&key)
                    && self.shared.people.borrow().grudge(&c.name).is_some(),
                ..Meeting::default()
            });
            if (meeting.id != Some(c.id) || meeting.seen != last) && just_in(world, here, c.pos) {
                let waited = rules.joins > 0.0
                    && hunt.tracking.after(&key)
                    && world
                        .watching(&key)
                        .is_some_and(|w| w.online && w.login_at.is_some_and(|at| now - at > JUST_IN));
                meeting.wait_until = if waited { now } else { now + JUST_IN };
            }
            meeting.id = Some(c.id);
            meeting.seen = now;
            meeting.ready = None;
            let skull = rules.for_skull(c.skull);
            // Orange can be the very kill it remembers. A fresh attack (yellow) belongs to the duel.
            let grudge = rules.grudges
                && meeting.old_score
                && (matches!(c.skull, Skull::None | Skull::Orange)
                    || (!rules.skulls && super::colour(c.skull).is_some()));
            let together = tracks
                && rules.joins > 0.0
                && c.skull != Skull::Yellow
                && self.shared.bands.borrow().joins_score(self.shared.owner, &key);
            let considers = enabled && (skull || grudge || together);
            if !considers || meeting.abandoned || now < meeting.retry_at {
                continue;
            }
            // The first sighting starts the reaction timer, unless the delay can be zero.
            reassess |= (least == 0.0 && super::colour(c.skull).is_some()) || self.skulls.contains_key(&key);
            // Only a refusal alone leaves a chance to join. Keep checking both players
            // while we wait for the reaction or for a monster to let go.
            let can_join = (skull || together) && rules.joins > 0.0 && hunt.chase.is_none() && !meeting.fought;
            if can_join && (!meeting.decided || meeting.joining.is_none()) {
                let friend = super::friend_hunting(&self.shared, world, &self.shared.people.borrow(), &key);
                if let Some(id) = friend {
                    meeting.joining = Some(id);
                    if meeting.decided {
                        meeting.decided = false;
                        meeting.decide_at = None;
                    }
                } else if meeting.joining.is_some() {
                    meeting.refuse(c, super::CANNOT_JOIN, &mut hunt.refusals);
                }
            }
            if meeting.decided {
                continue;
            }
            if meeting.decide_at.is_none() {
                if !reachable(world, here, c.pos) {
                    meeting.retry_at = now + TRY_AGAIN;
                    continue;
                }
                meeting.decide_at = Some(now + self.rng.range(least, most));
            }
            meeting.ready = Some(
                self.reflexes.ready(pace::Sight::Foe(c.id), world, now) && self.reflexes.can_ask_to_attack(c.id, now),
            );
            if now >= meeting.wait_until && meeting.decide_at.is_some_and(|at| now >= at) {
                hunt.due.push(c.id);
            }
        }
        hunt.due.sort_by_key(|id| (here.distance(world.creatures[id].pos), *id));
        reassess
    }
}
