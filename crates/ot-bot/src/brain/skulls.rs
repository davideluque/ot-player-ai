//! A skull can make a bot leave, never give it a target.

use super::{company, reflexes, Brain, Story, World, IN_TROUBLE_SHARE};
use crate::pathfind::find_path;
use ot_game::rules::FightsWith;
use ot_game::{Condition, CreatureKind, Position, Skull};

pub(super) enum Decision {
    Thinking(f64),
    Watching,
    Left(f64),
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
    /// Look again every turn: somebody standing still can acquire a skull.
    /// Returns whether to run sooner from a fight.
    pub(super) fn sees_skulls(&mut self, world: &World, here: Position, blows: &[(u32, f64)], now: f64) -> bool {
        let safe = self.shared.knowledge.is_safe(here) || world.conditions.has(Condition::InProtectionZone);
        let mut nearby = Vec::new();
        if !safe {
            for c in world.visible_creatures() {
                let colour = match c.skull {
                    Skull::White => "white",
                    Skull::Red => "red",
                    Skull::Black => "black",
                    _ => continue,
                };
                let name = c.name.to_lowercase();
                if c.kind != CreatureKind::Player
                    || c.id == world.player_id
                    || c.health_percent == 0
                    || company::in_a_party(c.party_shield)
                    || c.pos.z != here.z
                    || blows.iter().any(|&(id, _)| id == c.id)
                    || self.shared.bots.borrow().contains(&name)
                    || self.goes_along_with(&c.name)
                {
                    continue;
                }
                // Once on guard it keeps watching even at the edge of the screen.
                if matches!(self.skulls.get(&name), Some(Decision::Watching)) || within_reach(world, here, c.pos) {
                    nearby.push((name, colour));
                }
            }
        }
        // The name survives a change of creature id. Only leaving outlasts the meeting.
        self.skulls.retain(|name, choice| {
            matches!(choice, Decision::Left(until) if now < *until) || nearby.iter().any(|(who, _)| who == name)
        });
        // While defending itself it leaves the decision and the flight to the duel.
        if nearby.is_empty() || !blows.is_empty() {
            return false;
        }
        // The client has no level for the stranger. Judge the bot against the
        // ground on its own, without counting on help from its companions.
        let ground = self.ground_here(here, now);
        let with = world.rules.characters.fights_with(self.shared.vocation(world)).unwrap_or(FightsWith::Melee);
        let needed = ground.and_then(|g| g.fits.level(with, 1));
        let weak = needed.is_some_and(|level| u32::from(world.stats.level) < level);
        let place = ground.map(|g| g.center);
        let hurt = reflexes::health_share(world) < IN_TROUBLE_SHARE;
        let stays = self.personality.brave > 0.5 && !weak && !hurt && nearby.len() == 1;
        let (least, most) = self.behavior.company.skull_seconds;
        let mut watching = false;
        let mut leaves = None;
        for (name, colour) in nearby {
            let choice =
                self.skulls.entry(name).or_insert_with(|| Decision::Thinking(now + self.rng.range(least, most)));
            if matches!(choice, Decision::Thinking(at) if now >= *at) {
                if stays {
                    *choice = Decision::Watching;
                } else {
                    *choice = Decision::Left(now + self.behavior.company.stay_away_minutes * 60.0);
                    leaves = Some(colour);
                }
            }
            watching |= matches!(choice, Decision::Watching);
        }
        if let Some(colour) = leaves {
            self.shared.people.borrow_mut().tell_for_good(Story::leaves_skull(colour), now);
            if place.is_some() || self.company.with().is_some() {
                self.company.give_way(place.unwrap_or(here), now);
            }
            if place.is_none() || hurt {
                self.gets_out = Some(now);
            }
        }
        watching
    }
}
