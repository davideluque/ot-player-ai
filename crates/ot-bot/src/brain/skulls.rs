//! When a skull makes a bot watch or leave.

use super::temperament::People;
use super::{company, reflexes, Brain, Story, World, HEALTH_TO_GO_ALONG, IN_TROUBLE_SHARE};
use crate::pathfind::find_path;
use ot_game::{Condition, CreatureKind, Position};

/// For so long after a blow at a friend. Longer than a call for help takes to be written.
const STAYS_SECONDS: f64 = 15.0;

pub(super) enum Decision {
    Thinking(f64),
    Watching,
    /// Watches only as long as it could win.
    Stronger,
    /// Until when, and the place it left.
    Left {
        until: f64,
        place: Position,
    },
}

fn within_reach(world: &World, here: Position, from: Position) -> bool {
    if here.distance(from) > 7 {
        return false;
    }
    let diagonal = world.rules.walking.diagonal_steps;
    world.clear_shot(from, here)
        || find_path(from, here, 1, 100, diagonal, |p| world.walkable(p)).is_some_and(|way| way.len() <= 7)
}

impl Brain {
    /// The place it left because of this player's skull. Nothing once somebody has asked it
    /// to leave: the two may be the same place, and the request counts for more.
    pub(super) fn left_because_of(&self, name: &str, now: f64) -> Option<Position> {
        if self.company.gives_way(now, self.behavior.company.stay_away_minutes) {
            return None;
        }
        match self.skulls.get(&name.to_lowercase()) {
            Some(Decision::Left { place, .. }) => Some(*place),
            _ => None,
        }
    }

    /// Look again every turn: somebody standing still can acquire a skull.
    /// Returns whether to run sooner from a fight.
    pub(super) fn sees_skulls(
        &mut self,
        world: &World,
        here: Position,
        blows: &[(u32, f64)],
        people: &mut People,
        now: f64,
        can_watch: bool,
    ) -> bool {
        let safe = self.shared.knowledge.is_safe(here) || world.conditions.has(Condition::InProtectionZone);
        let mut nearby = Vec::new();
        let mut threats = 0;
        if !safe {
            for c in world.visible_creatures() {
                let Some(colour) = super::skull_hunt::colour(c.skull) else { continue };
                let name = c.name.to_lowercase();
                if c.kind != CreatureKind::Player
                    || c.id == world.player_id
                    || c.health_percent == 0
                    || company::in_a_party(c.party_shield)
                    || c.pos.z != here.z
                    // Nobody strikes from a protection zone, and shelter may lie right there.
                    || self.shared.knowledge.is_safe(c.pos)
                    || blows.iter().any(|&(id, _)| id == c.id)
                    || self.shared.bots.borrow().contains(&name)
                    || self.hunts_beside(&c.name)
                    || people.tie(&c.name).good()
                    // It said yes to a friend: whoever they strike at is no reason to go.
                    || self.shared.bands.borrow().helps_against(self.shared.owner, &c.name)
                {
                    continue;
                }
                threats += 1;
                if self.hunts_players() && self.skull_hunt.blocked(&name, now) {
                    continue;
                }
                // Once on guard it keeps watching even at the edge of the screen.
                if matches!(self.skulls.get(&name), Some(Decision::Watching | Decision::Stronger))
                    || within_reach(world, here, c.pos)
                {
                    let weighs = self.hunts_players() && self.behavior.hunts.for_skull(c.skull);
                    let thinks = self.hunts_players() && self.behavior.hunts.considers(c.skull);
                    let at = if thinks { self.skull_hunt.thinking(&name) } else { None };
                    nearby.push((name, colour, c.id, at, weighs));
                }
            }
        }
        // The name survives a change of creature id. Only leaving outlasts the meeting.
        self.skulls.retain(|name, choice| {
            matches!(choice, Decision::Left { until, .. } if now < *until) || nearby.iter().any(|(who, ..)| who == name)
        });
        // While defending itself it leaves the decision and the flight to the duel.
        if nearby.is_empty() || !blows.is_empty() {
            return false;
        }
        // The game does not tell the stranger's level.
        let place = self.ground_here(here, now).map(|g| g.center);
        let hurt = reflexes::health_share(world) < IN_TROUBLE_SHARE;
        let stays = self.personality.brave > 0.5 && !hurt && nearby.len() == 1;
        // Nobody in good health leaves a friend who is being struck, whoever else is there.
        let loyal = reflexes::health_share(world) >= HEALTH_TO_GO_ALONG;
        let waits = loyal && self.mate_struck_at.is_some_and(|at| now - at < STAYS_SECONDS);
        let (least, most) = self.behavior.company.skull_seconds;
        let mut watching = false;
        let mut leaves = None;
        for (name, colour, id, at, weighs) in nearby {
            // Share the initial delay. A hunt that is still waiting cannot keep a wounded bot here.
            let choice = self
                .skulls
                .entry(name)
                .or_insert_with(|| Decision::Thinking(at.unwrap_or_else(|| now + self.rng.range(least, most))));
            // Only a skull it hunts can be watched, so over an old score the hunt decides first.
            let thinks = self.skull_hunt.target() == Some(id)
                || (!weighs && at.is_some())
                || matches!(choice, Decision::Thinking(at) if now < *at);
            let decides = matches!(choice, Decision::Thinking(_) | Decision::Stronger)
                || (weighs && matches!(choice, Decision::Watching));
            if !thinks && !waits && decides {
                if stays && (!weighs || threats == 1) {
                    *choice = Decision::Watching;
                } else if weighs && can_watch {
                    *choice = Decision::Stronger;
                } else {
                    let until = now + self.behavior.company.stay_away_minutes * 60.0;
                    *choice = Decision::Left { until, place: place.unwrap_or(here) };
                    leaves = Some(colour);
                }
            }
            // One that left keeps an eye on them too, should they come after it.
            // Who would win easily does not run from its monster any sooner.
            watching |= !thinks && !matches!(choice, Decision::Stronger);
        }
        if let Some(colour) = leaves {
            people.tell_for_good(Story::leaves_skull(colour), now);
            if place.is_some() || self.company.with().is_some() {
                self.company.leaves(place.unwrap_or(here), now);
            }
            if place.is_none() || hurt {
                self.gets_out = Some(now);
            }
        }
        watching
    }
}
