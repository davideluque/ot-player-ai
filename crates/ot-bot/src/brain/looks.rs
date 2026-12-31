//! A look at a stranger tells their level. Their speed only hints at it.

use super::{skull_hunt, Brain, World};
use crate::rng::Rng;
use crate::world::Entry;
use ot_game::{CreatureKind, Deed, Place, Position};
use std::collections::HashMap;

/// For so long a look may take to be answered. After that a guess has to do.
const ANSWERED_IN: f64 = 3.0;
const LOOK_AGAIN: f64 = 60.0;
const BETWEEN_LOOKS: f64 = 1.0;

#[derive(Default)]
pub(super) struct Looks {
    /// By name in small letters: when it looks, or has looked.
    at: HashMap<String, (f64, bool)>,
    next: f64,
    rng: Option<Rng>,
}

impl Looks {
    /// Whether to wait a moment before judging somebody.
    pub(super) fn waits_for(&self, world: &World, name: &str, now: f64) -> bool {
        world.rules.looks.is_some()
            && world.level(name).is_none()
            && self.at.get(&name.to_lowercase()).is_some_and(|(at, _)| now < at + ANSWERED_IN)
    }
}

impl Brain {
    /// It looks at whoever strikes it, and at whom it might hunt.
    pub(super) fn look_at_strangers(
        &mut self,
        world: &World,
        here: Position,
        blows: &[(u32, f64)],
        now: f64,
        out: &mut Vec<Deed>,
    ) {
        let Some(rules) = world.rules.looks else { return };
        let hunts = self.hunts_players();
        let looks = &mut self.looks;
        for c in world.visible_creatures() {
            let of_interest = blows.iter().any(|(id, _)| *id == c.id)
                || (hunts && (skull_hunt::colour(c.skull).is_some() || self.skull_hunt.weighs(&c.name)));
            if !of_interest
                || c.kind != CreatureKind::Player
                || c.id == world.player_id
                || c.pos.z != here.z
                || world.level(&c.name).is_some()
            {
                continue;
            }
            let rng = looks.rng.get_or_insert_with(|| self.rng.clone());
            let (at, looked) =
                looks.at.entry(c.name.to_lowercase()).or_insert_with(|| (now + rng.range(0.3, 1.0), false));
            if *looked && now >= *at + LOOK_AGAIN {
                (*at, *looked) = (now, false);
            }
            if *looked || now < *at || now < looks.next {
                continue;
            }
            let is_them = |e: &Entry| matches!(e, Entry::Creature(id) if *id == c.id);
            let Some(stack) = world.tiles.get(&c.pos).and_then(|tile| tile.iter().position(is_them)) else { continue };
            (*at, *looked) = (now, true);
            looks.next = now + BETWEEN_LOOKS;
            out.push(Deed::LookAt { at: Place::Ground { pos: c.pos, stack: stack as u8 }, item_id: rules.creature });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::tests::in_the_street;
    use ot_game::{Notice, Report, Skull};

    const ANA: u32 = 0x1000_0010;

    fn met() -> (Brain, World) {
        in_the_street("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", 0)
    }

    fn looks(brain: &mut Brain, world: &World, blows: &[(u32, f64)], now: f64) -> usize {
        let mut out = Vec::new();
        brain.look_at_strangers(world, world.pos.unwrap(), blows, now, &mut out);
        assert!(out.iter().all(|deed| matches!(deed, Deed::LookAt { item_id: 99, .. })));
        out.len()
    }

    #[test]
    fn it_looks_once_at_whoever_strikes_it_and_then_knows_their_level() {
        let (mut brain, mut world) = met();
        let blows = [(ANA, 10.0)];
        assert_eq!(looks(&mut brain, &world, &[], 10.0), 0);
        assert_eq!(looks(&mut brain, &world, &blows, 10.0), 0);
        assert!(brain.looks.waits_for(&world, "Ana", 10.1));
        assert_eq!(looks(&mut brain, &world, &blows, 11.0), 1);
        assert_eq!(looks(&mut brain, &world, &blows, 12.0), 0);
        let text = "You see Ana (Level 55), Trolltrasher. She is a sorcerer.".into();
        world.apply(Report::TextMessage { class: Notice::Look, text }, 12.1, &mut Vec::new());
        assert_eq!(world.level("ANA"), Some(55));
        assert!(!brain.looks.waits_for(&world, "Ana", 12.2));
        assert_eq!(looks(&mut brain, &world, &blows, 200.0), 0);
    }

    #[test]
    fn without_an_answer_it_guesses_and_looks_again_later() {
        let (mut brain, world) = met();
        let blows = [(ANA, 10.0)];
        looks(&mut brain, &world, &blows, 10.0);
        assert_eq!(looks(&mut brain, &world, &blows, 11.0), 1);
        assert!(brain.looks.waits_for(&world, "Ana", 13.9));
        assert!(!brain.looks.waits_for(&world, "Ana", 14.0));
        assert_eq!(looks(&mut brain, &world, &blows, 70.9), 0);
        assert_eq!(looks(&mut brain, &world, &blows, 71.0), 1);
    }

    #[test]
    fn a_skull_is_looked_at_only_by_a_bot_that_hunts() {
        for hunts in [false, true] {
            let (mut brain, mut world) = met();
            world.creatures.get_mut(&ANA).unwrap().skull = Skull::Red;
            let behavior = std::rc::Rc::make_mut(&mut brain.behavior);
            behavior.hunts.skulls = hunts;
            behavior.temperaments.real_players = crate::brain::temperament::RealPlayers::Defend;
            looks(&mut brain, &world, &[], 10.0);
            assert_eq!(looks(&mut brain, &world, &[], 11.0) == 1, hunts);
        }
    }

    #[test]
    fn nothing_but_a_look_text_tells_a_level() {
        let mut world = crate::world::tests::world();
        for (class, text) in [
            (Notice::Event, "You see Ana (Level 55). She is a sorcerer."),
            (Notice::Look, "You see a parchment.\nYou read: Ana (Level 55)."),
            (Notice::Look, "You see Ana (Level x)."),
        ] {
            world.apply(Report::TextMessage { class, text: text.into() }, 1.0, &mut Vec::new());
            assert_eq!(world.level("Ana"), None, "{text}");
        }
    }

    #[test]
    fn a_slowed_bot_does_not_take_everybody_for_a_giant() {
        let (_, mut world) = met();
        let walking = world.rules.walking;
        world.stats.level = 93;
        world.creatures.get_mut(&ANA).unwrap().speed = walking.speed_at(55);
        let me = world.player_id;
        world.creatures.get_mut(&me).unwrap().speed = walking.speed_at(93) / 2;
        world.conditions = ot_game::Conditions::NONE.with(ot_game::Condition::Paralysed);
        let ana = &world.creatures[&ANA];
        assert!((crate::brain::duel::level_of(&world, ana, 0.0) - 55.0).abs() < 2.0);
    }
}
