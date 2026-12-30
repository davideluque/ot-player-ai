//! What became of a character while its bot had lost the connection: it stands in the
//! game without help, and nobody tells the bot when it dies there.

use super::Brain;
use crate::knowledge::Knowledge;
use crate::world::World;
use ot_game::Position;
use std::time::Instant;

/// Whoever logs in on an occupied tile is put next to it.
const BESIDE: u32 = 2;

/// What a bot knows of its character at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub at: Instant,
    pub pos: Position,
    level: u16,
    experience: u32,
}

impl Seen {
    /// `None` until the server has said where the character is and how it is.
    pub fn of(world: &World) -> Option<Self> {
        let pos = world.pos.filter(|_| world.stats.max_health > 0)?;
        Some(Self { at: Instant::now(), pos, level: world.stats.level, experience: world.stats.experience })
    }

    /// Whether the character has died between this and `now`, the first the bot sees of it
    /// again: it stands in a temple and has lost something. A server that goes back to an
    /// older save, made while the character stood in a temple, looks the same.
    pub fn died_before(&self, now: &Self, knowledge: &Knowledge) -> bool {
        (now.level < self.level || now.experience < self.experience)
            && knowledge.temples.iter().any(|at| at.z == now.pos.z && at.distance(now.pos) <= BESIDE)
    }
}

impl Brain {
    /// It died after `last`, and finds that out only now: it is careful, and keeps away from
    /// the place. Who did it, it does not know.
    pub fn died_unseen(&mut self, last: &Seen, now: f64) {
        self.shared.seconds_since_death = Some(last.at.elapsed().as_secs_f64() - now);
        self.shared.death_place = Some(last.pos);
        self.died_at(last.pos, last.level, crate::wardrobe::today().saturating_sub(last.at.elapsed().as_secs()));
        // What it had for sale may be lost: it looks through the backpack again.
        *self.pack.shops.sales.borrow_mut() = Default::default();
        self.avoid_death_place(now);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{data::Behavior, Personality, Shared};
    use super::*;
    use crate::rng::Rng;
    use std::rc::Rc;
    use std::time::Duration;

    fn seen(pos: Position, level: u16, experience: u32) -> Seen {
        Seen { at: Instant::now(), pos, level, experience }
    }

    #[test]
    fn only_a_loss_and_a_temple_together_are_taken_for_a_death() {
        let mut data = ot_data::GameData { map: ot_sim::map(), items: ot_sim::Sim::item_types(), ..Default::default() };
        let (away, temple) = (ot_sim::TELEPORT_TO, ot_sim::TEMPLE);
        // So small a temple that nobody stands about there.
        for (dx, dy) in (-5..=5).flat_map(|dx| (-5..=5).map(move |dy| (dx, dy))) {
            let at = temple.offset(dx, dy).unwrap();
            if at.distance(temple) >= 2 {
                data.map.tiles.insert((at.x, at.y, at.z), ot_data::map::MapTile::default());
            }
        }
        let knowledge = Knowledge::from_data(&mut data, crate::profile::rules());
        assert!(knowledge.places.iter().all(|place| place.kind != crate::knowledge::PlaceKind::Temple));
        let died = |pos, level, experience| seen(away, 8, 5000).died_before(&seen(pos, level, experience), &knowledge);
        assert!(died(temple, 8, 4600) && died(temple, 7, 5000));
        assert!(died(Position::new(temple.x + 1, temple.y + 2, temple.z), 8, 4600), "beside the temple's own tile");
        assert!(!died(temple, 8, 5000) && !died(temple, 9, 5100), "somebody carried it there");
        assert!(!died(away, 8, 4600), "an older save");
        assert!(!died(Position::new(temple.x, temple.y, temple.z + 1), 8, 4600), "below the temple");
    }

    #[test]
    fn it_is_careful_and_shuns_the_place_as_after_a_death_that_it_saw() {
        let text =
            "[goal.go]\nplan = \"go\"\nscore = [{ input = \"always\" }]\n[plan.go]\nsteps = [{ idle = [5, 5] }]\n";
        let files = [("test".to_string(), text.to_string())];
        let behavior = Behavior::from_sources(&files, &[], crate::profile::rules()).unwrap();
        let (who, rng) = (Personality::default(), Rng::seeded(7));
        let mut brain = Brain::new(Rc::new(behavior), who, Vec::new(), rng, Shared::default());
        let last = Seen { at: Instant::now() - Duration::from_secs(40), ..seen(ot_sim::TELEPORT_TO, 8, 5000) };
        brain.died_unseen(&last, 10.0);
        assert_eq!(brain.shared.death_place, Some(ot_sim::TELEPORT_TO));
        // Before this session began.
        assert!((30.0..35.0).contains(&brain.shared.seconds_since_death.unwrap()));
        let &[(place, until)] = brain.crowded.as_slice() else { panic!("it walks straight back") };
        assert_eq!(place, last.pos);
        assert!((265.0..=270.0).contains(&until));
    }
}
