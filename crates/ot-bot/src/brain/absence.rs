//! What became of a character while its bot had lost the connection: it stands in the
//! game without help, and nobody tells the bot when it dies there.

use super::{tree, Brain};
use crate::knowledge::{Knowledge, PlaceKind};
use crate::world::World;
use ot_game::Position;
use std::time::Instant;

/// Whoever logs in on an occupied tile is put next to it.
const BESIDE: u32 = 2;
/// Further from the temple than this, nobody got there by the last step they had asked for.
const FAR: u32 = 10;

/// What a bot knows of its character at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub at: Instant,
    pub pos: Position,
    level: u16,
    experience: u32,
    unhurt: bool,
    in_a_fight: bool,
}

impl Seen {
    /// `None` until the server has said where the character is and how it is.
    pub fn of(world: &World, knowledge: &Knowledge) -> Option<Self> {
        let stats = &world.stats;
        Some(Self {
            at: Instant::now(),
            pos: world.pos.filter(|_| stats.max_health > 0)?,
            level: stats.level,
            experience: stats.experience,
            unhurt: stats.health >= stats.max_health,
            in_a_fight: tree::held_by_a_fight(world, knowledge),
        })
    }

    /// Whether the character has died between this and `now`, the first the bot sees of it
    /// again. Whoever dies wakes up in a temple; anywhere else, less experience only means
    /// that the server has gone back to what it had saved.
    pub fn died_before(&self, now: &Self, knowledge: &Knowledge) -> bool {
        let temples = knowledge.places.iter().filter(|place| place.kind == PlaceKind::Temple).map(|place| place.center);
        let Some(temple) = temples.into_iter().find(|at| at.z == now.pos.z && at.distance(now.pos) <= BESIDE) else {
            return false;
        };
        let lost = now.level < self.level || now.experience < self.experience;
        lost || (self.in_a_fight && now.unhurt && self.pos.distance(temple) > FAR)
    }
}

impl Brain {
    /// It died after `last`, and finds that out only now: it remembers the place and whoever
    /// was at it then, as after a death that it saw.
    pub fn died_unseen(&mut self, last: &Seen, now: f64) {
        let ago = last.at.elapsed().as_secs_f64();
        (self.shared.seconds_since_death, self.shared.death_place) = (Some(ago - now), Some(last.pos));
        let mut people = self.shared.people.borrow_mut();
        let here = people.here.replace(last.pos);
        people.died(now - ago);
        people.here = here;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_nothing_but_a_death_explains_is_taken_for_one() {
        let mut data = ot_data::GameData { map: ot_sim::map(), ..Default::default() };
        data.items = ot_sim::Sim::item_types();
        let knowledge = Knowledge::from_data(&mut data, crate::profile::rules());
        let away = Position::new(1015, 1005, 7);
        let before =
            Seen { at: Instant::now(), pos: away, level: 8, experience: 5000, unhurt: false, in_a_fight: true };
        let woken = Seen { pos: ot_sim::TEMPLE, unhurt: true, in_a_fight: false, ..before };
        let died = |before: Seen, now: Seen| before.died_before(&now, &knowledge);

        assert!(died(before, woken), "carried off out of a fight");
        let calm = Seen { in_a_fight: false, ..before };
        assert!(died(calm, Seen { experience: 4600, ..woken }) && died(calm, Seen { level: 7, ..woken }));
        assert!(died(before, Seen { pos: Position::new(995, 996, 7), ..woken }), "beside the temple's own tile");

        assert!(!died(before, before), "still where it was");
        assert!(!died(calm, woken), "no fight");
        assert!(!died(before, Seen { unhurt: false, ..woken }), "whoever dies wakes up unhurt");
        let near = Seen { pos: Position::new(1000, 994, 7), ..before };
        assert!(!died(near, woken), "it was all but there");
        assert!(!died(before, Seen { experience: 4600, ..before }), "an older save");
    }
}
