//! When danger interrupts a plan, and what is left of it after a flight.

use super::temperament::People;
use super::tree;
use super::{
    back_at, close_a_stray_shop, pack, pieces, reflexes, Brain, Story, Topic, World, AFTER_A_FLIGHT_SECONDS,
    CROWDED_SECONDS, HEALTH_TO_LOOT, IN_TROUBLE_SHARE, RAN_BEFORE_SECONDS,
};
use ot_game::{Deed, Position};

pub(super) struct Danger<'a> {
    pub(super) here: Position,
    pub(super) kit: pack::Kit,
    pub(super) blows: &'a [(u32, f64)],
    pub(super) runs: bool,
    pub(super) attacking: &'a [u32],
}

impl Brain {
    /// Keep the goal. Its walk or conversation will have to start afresh.
    pub(super) fn hide(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        if !std::mem::replace(&mut self.hiding, true) {
            if let Some(cur) = self.chooser.current {
                self.plans[cur].pause(&mut self.mover, &mut self.voice);
            }
            self.finds.forget_the_job();
            self.reflexes.stand_down(&mut self.mover, out);
            self.pack.leave_the_bodies(out);
            self.plan_fights = false;
            self.at_a_counter = false;
            self.mover.hurry();
        }
        close_a_stray_shop(world, &mut self.shop_closed_at, now, out);
        self.prowl.hide(world, &self.shared.knowledge, |_| false, &mut self.mover, &mut self.rng, now);
        self.status.activity = "keeping out of sight".into();
        self.status.doing = if self.mover.goal().is_some() { "walking" } else { "idle" }.into();
        self.mover.tick(world, now, &mut self.rng, out);
        self.voice.tick(now, out);
    }

    pub(super) fn update_alarm(&mut self, urge: Option<&reflexes::Urge>, blocked: bool, out: &mut Vec<Deed>) {
        // A reflex takes the body away from whatever plan is running. The plan
        // starts over when the alarm has passed.
        if urge.is_some() != self.alarmed {
            self.alarmed = urge.is_some();
            if let Some(cur) = self.chooser.current {
                if blocked {
                    self.plans[cur].pause(&mut self.mover, &mut self.voice);
                } else {
                    self.plans[cur].reset(&mut self.mover, &mut self.voice);
                }
            }
            if !self.alarmed {
                self.reflexes.stand_down(&mut self.mover, out);
            }
        }
    }

    pub(super) fn start_flight(
        &mut self,
        world: &World,
        danger: &Danger,
        goes_on: bool,
        people: &mut People,
        now: f64,
        out: &mut Vec<Deed>,
    ) {
        let Danger { here, kit, blows, runs, attacking } = *danger;
        let defs = &self.behavior.reflexes;
        // Wherever it was going, it is not going there now.
        self.mover.stop();
        self.finds.forget_the_job();
        let share = reflexes::health_share(world);
        let health = (share * 100.0).round();
        let unarmed = match (self.out_of_its_depth, kit.armed) {
            (true, pack::Armed::Ready) => ", with little left to fight with",
            (true, _) => ", with nothing to fight with",
            (false, _) => "",
        };
        // The next hunt goes somewhere else, if there is such a place.
        let until = back_at(now, &self.personality);
        let ground = self.trip.and_then(|i| self.shared.knowledge.grounds.get(i)).map(|ground| ground.center);
        self.ran_from.retain(|(_, until)| now < *until);
        self.ran_from.extend(world.pos.into_iter().chain(ground).map(|place| (place, until)));
        // Even in good health it may be a blow or two from death.
        let enough = self.reflexes.has_had_enough();
        if self.reflexes.runs_for_life && blows.is_empty() && !runs {
            if let Some(center) = self.ground_at(here) {
                let at = crate::wardrobe::today();
                people.hunted_at(center, |h| (h.ran_level, h.ran_at) = (world.stats.level, at));
            }
        }
        let danger = self.reflexes.pressed || share < IN_TROUBLE_SHARE;
        if enough || (!attacking.is_empty() && danger) {
            let seconds = if enough { CROWDED_SECONDS } else { AFTER_A_FLIGHT_SECONDS };
            self.crowded.extend(world.pos.map(|here| (here, now + seconds)));
            self.can_hunt_known_until = now;
            self.next_evaluation = now;
        }
        if enough {
            self.notes.push(
                Topic::Fight.story(format!("walks away at {health:.0}% of their health: the monsters keep coming")),
            );
        } else {
            let foes = self.reflexes.after_it(defs, world, now);
            let from = if foes.is_empty() { String::new() } else { format!(", from {foes}") };
            self.notes.push(Topic::Fight.story(format!("runs for it at {health:.0}% of their health{unarmed}{from}")));
        }
        let again = |(goal, at): (usize, f64)| Some(goal) == self.chooser.current && now - at < RAN_BEFORE_SECONDS;
        self.keeps_its_plan = goes_on && !self.ran_on.is_some_and(again);
        self.ran_on = self.chooser.current.map(|goal| (goal, now));
        self.pack.leave_the_bodies(out);
        // Whoever it meant to make room for has got it, whatever becomes of its plan.
        self.quarrels.has_left(&mut self.rng, now);
        self.plan_fights = false;
    }

    pub(super) fn check_plan_in_flight(
        &mut self,
        fleeing: bool,
        sets_out: bool,
        danger: &Danger,
        leaving: bool,
        now: f64,
    ) {
        let Danger { blows, runs, .. } = *danger;
        let goals = &self.behavior.goals;
        // A hunt is over when the bot has to run, not put off, and so is standing about. The
        // way home or to a shop starts over when it has got away, unless a player is at it too
        // or it is asked to leave, be it only while it runs.
        if sets_out || self.keeps_its_plan {
            self.keeps_its_plan &= fleeing && blows.is_empty() && !runs && !leaving;
            if fleeing && !self.keeps_its_plan {
                self.status.flights += u32::from(self.chooser.current.is_some());
                self.chooser.finished(goals, true, now);
                (self.trip, self.trip_over) = (None, false);
            }
        }
    }

    pub(super) fn update_escape(&mut self, world: &World, fleeing: bool, urge: Option<&reflexes::Urge>, now: f64) {
        self.fleeing = fleeing;
        if fleeing {
            self.fled_at = Some(now);
            // With nothing left to heal with, getting rid of them is not enough.
            if self.bare {
                self.gets_out = Some(now);
            }
        } else if world.pos.is_some_and(|here| self.shared.knowledge.is_safe(here)) {
            // It got away: whatever goes wrong later has nothing to do with that.
            (self.fled_at, self.gets_out) = (None, None);
            if std::mem::take(&mut self.walks_out) {
                self.mover.stop();
            }
        }
        self.mover.keep_in(self.to_shelter || matches!(urge, Some(reflexes::Urge::Stay)));
        // With nobody at it, no player either, and nobody it is after, it has the time to make way.
        let at_ease = self.reflexes.target().is_none() && self.reflexes.players_attacking(world, now).is_empty();
        if urge.is_none() && at_ease {
            self.mover.may_step_aside();
        }
        self.notes.extend(self.mover.stepped_aside().map(Story::from));
    }

    pub(super) fn act_on_urge(&mut self, world: &World, urge: reflexes::Urge, now: f64, out: &mut Vec<Deed>) {
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        close_a_stray_shop(world, &mut self.shop_closed_at, now, out);
        let doing = self.reflexes.act(&urge, &around, &mut self.mover, now, out);
        self.status.activity = doing.unwrap_or_default();
        // On the way somewhere, too, a body within reach is seen to between blows.
        if let (reflexes::Urge::Fight { .. }, Some(loot)) = (&urge, &self.behavior.pack.loot) {
            if reflexes::health_share(world) >= HEALTH_TO_LOOT {
                let (knowledge, hold) = (&self.shared.knowledge, self.reflexes.remedy_pending(now));
                self.pack.watch_on_the_way(world, knowledge, self.reflexes.target(), now);
                self.pack.loot_in_reach(loot, world, knowledge, &mut self.mover, &mut self.rng, hold, now, out);
            }
        }
        // A fight or a flight: time out in the field either way.
        self.status.doing = "hunting".into();
        self.mover.tick(world, now, &mut self.rng, out);
        self.voice.tick(now, out);
    }

    pub(super) fn walk_to_safety(&mut self, world: &World, in_company: bool, now: f64, out: &mut Vec<Deed>) -> bool {
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        // With somebody else it goes where they go; alone again, it still wants to get out.
        if in_company {
            let safe = world.pos.is_some_and(|here| self.shared.knowledge.is_safe(here));
            self.gets_out = self.gets_out.filter(|_| !safe).map(|_| now);
        }
        let way_out = self.gets_out.filter(|_| !in_company && !self.to_shelter);
        let way_out = way_out.map(|since| tree::way_out(&around, &mut self.mover, since, now));
        match way_out {
            Some(tree::WayOut::Over) => self.gets_out = None,
            Some(tree::WayOut::To(shelter)) => {
                // Whatever plan was tried meanwhile gives way to that walk, and to what
                // is at it on the way.
                self.finds.forget_the_job();
                if std::mem::take(&mut self.plan_fights) {
                    self.reflexes.disengage(out);
                }
                if let Some(cur) = self.chooser.current {
                    self.plans[cur].reset(&mut self.mover, &mut self.voice);
                }
                self.mover.go(shelter, 0, now);
            }
            Some(tree::WayOut::Walks | tree::WayOut::Shut) | None => {}
        }
        let gets_out = matches!(way_out, Some(tree::WayOut::Walks | tree::WayOut::To(_)));
        // Nor does it walk on there by the side, whatever it does next.
        let walked = std::mem::replace(&mut self.walks_out, gets_out);
        if walked && matches!(way_out, Some(tree::WayOut::Over | tree::WayOut::Shut)) {
            self.mover.stop();
        }
        gets_out
    }
}
