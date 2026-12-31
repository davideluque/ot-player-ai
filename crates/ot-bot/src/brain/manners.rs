//! Manners: the small things a person does without thinking. Step aside when
//! someone walks straight at you; do not stand around in a doorway.

use super::pieces::{self, Surroundings};
use super::{Brain, World};
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use ot_game::{CreatureKind, Direction, Position};

const CHECK_EVERY_SECONDS: f64 = 0.3;
/// Someone who stepped this recently is still walking.
const WALKING_SECONDS: f64 = 1.2;
/// After stepping aside, stay put for a moment.
const ASIDE_PAUSE_SECONDS: f64 = 2.5;
/// A bot notices it is in the way after standing there this long.
const IN_THE_WAY_SECONDS: f64 = 4.0;

/// What the bot is about, as far as manners go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// No business out in the wild right now.
    Town,
    /// Out hunting: the wild is where it means to be.
    Hunt,
    /// With somebody, standing where they want it: it only makes way.
    Company,
    /// At a shop's or the bank's counter: customers stand there, however narrow it
    /// is, and who walks off in the middle of a deal loses it.
    Counter,
}

#[derive(Default)]
pub struct Manners {
    next_check: f64,
    quiet_until: f64,
}

impl Manners {
    /// `still_since` is when the bot last took a step.
    pub fn tick(
        &mut self,
        around: &Surroundings,
        mover: &mut Mover,
        still_since: f64,
        about: About,
        now: f64,
        rng: &mut Rng,
    ) {
        if now < self.next_check || now < self.quiet_until || *mover.state() == MoveState::Moving {
            return;
        }
        self.next_check = now + CHECK_EVERY_SECONDS;
        let (Some(me), Some(here)) = (around.world.me(), around.world.pos) else { return };

        // Someone is walking straight at the bot: get out of their line.
        let coming = around.world.visible_creatures().find_map(|c| {
            let walking = c.kind == CreatureKind::Player && c.id != me.id && now - c.last_moved < WALKING_SECONDS;
            let facing = c.facing.filter(|_| walking && c.pos.z == here.z)?;
            let line: Vec<Position> = (1..=3).filter_map(|n| step_n(c.pos, facing, n)).collect();
            line.iter().take(2).any(|p| *p == here).then_some(line)
        });
        if let Some(line) = coming {
            let mut free: Vec<Position> = Direction::ALL
                .into_iter()
                .filter_map(|dir| here.step(dir))
                .filter(|p| !line.contains(p) && around.world.standable(*p) && around.knowledge.allows(*p))
                .filter(|p| around.claims.borrow().is_free(*p, around.owner))
                .collect();
            if free.iter().any(|p| around.knowledge.standable(*p)) {
                free.retain(|p| around.knowledge.standable(*p));
            }
            free.sort();
            // No room at the side, as in a tunnel: back, ahead of them.
            let back = line.iter().position(|p| *p == here).and_then(|at| line.get(at + 1)).copied();
            let back =
                back.filter(|p| about == About::Company && around.world.standable(*p) && around.knowledge.allows(*p));
            if let Some(aside) = rng.pick(&free).copied() {
                mover.go(aside, 0, now);
                self.quiet_until = now + ASIDE_PAUSE_SECONDS;
            } else if let Some(back) = back {
                mover.go(back, 0, now);
            }
            return;
        }
        if matches!(about, About::Company | About::Counter) {
            return;
        }

        // Out where the monsters live with nothing to do there: back towards town.
        // (A stroll never picks such a place, but a bot can be chased, pushed, or
        // logged in there.)
        if about == About::Town && around.knowledge.is_wild(here) && now - still_since > IN_THE_WAY_SECONDS {
            if let Some(home) = around.knowledge.home(here) {
                mover.go(home, 4, now);
                self.quiet_until = now + ASIDE_PAUSE_SECONDS;
                return;
            }
        }

        // Standing where people need to pass (a doorway, a narrow passage, the foot
        // of the stairs): move on, unless this is the very spot the bot came for.
        let in_the_way = around.knowledge.walkable(here) && !around.knowledge.standable(here);
        let own_spot = around.claims.borrow().held_by(around.owner) == Some(here);
        if in_the_way && !own_spot && now - still_since > IN_THE_WAY_SECONDS {
            // A place close by, or, in a long passage, the way out of it.
            let close = pieces::random_spot(around, rng, 3).filter(|p| around.knowledge.standable(*p));
            let out = || around.knowledge.random_standable(here, 2, 12, rng);
            if let Some(better) = close.or_else(out) {
                mover.go(better, 0, now);
                self.quiet_until = now + ASIDE_PAUSE_SECONDS;
            }
        }
    }
}

fn step_n(from: Position, dir: Direction, n: u32) -> Option<Position> {
    (0..n).try_fold(from, |pos, _| pos.step(dir))
}

impl Brain {
    pub(super) fn mind_manners(&mut self, world: &World, in_company: bool, now: f64) {
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        let about = match (in_company, self.trip) {
            (true, _) => About::Company,
            _ if self.at_a_counter => About::Counter,
            (false, Some(_)) => About::Hunt,
            (false, None) => About::Town,
        };
        self.manners.tick(&around, &mut self.mover, self.last_step, about, now, &mut self.rng);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{Claims, Knowledge};
    use crate::world::tests::{creature, world, ME};
    use crate::world::World;
    use ot_game::Report;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    fn tick(
        world: &World,
        knowledge: &Knowledge,
        claims: &RefCell<Claims>,
        mover: &mut Mover,
        still_since: f64,
        now: f64,
    ) {
        let around = Surroundings { world, knowledge, claims, owner: ME };
        Manners::default().tick(&around, mover, still_since, About::Town, now, &mut Rng::seeded(4));
    }

    #[test]
    fn steps_out_of_the_line_of_someone_walking_at_it() {
        let mut world = world();
        let here = world.pos.unwrap();
        let (knowledge, claims) = (Knowledge::default(), RefCell::new(Claims::default()));
        // Ana comes from the west, two steps away, walking east.
        let from = Position::new(97, 100, 7);
        let add = Report::TileAdd { pos: from, stack_pos: 1, thing: creature(7, "Ana", true, 0) };
        world.apply(add, 9.0, &mut Vec::new());
        world.apply(Report::CreatureMove { from, stack_pos: 1, to: Position::new(98, 100, 7) }, 10.0, &mut Vec::new());
        let mut mover = Mover::default();
        tick(&world, &knowledge, &claims, &mut mover, 0.0, 10.2);
        let aside = mover.goal().expect("the bot moves");
        assert!(aside.distance(here) == 1 && aside.y != here.y, "out of her line: {aside:?}");
        // Someone who merely stands there, facing the bot, is not walking at it.
        let mut mover = Mover::default();
        tick(&world, &knowledge, &claims, &mut mover, 0.0, 20.0);
        assert_eq!(mover.goal(), None);
    }

    #[test]
    fn in_a_tunnel_it_walks_back_ahead_of_the_one_it_is_with() {
        let mut world = world();
        let here = world.pos.unwrap();
        for tile in Direction::ALL.into_iter().filter_map(|dir| here.step(dir)).filter(|p| p.y != here.y) {
            world.tiles.remove(&tile);
        }
        let (knowledge, claims) = (Knowledge::default(), RefCell::new(Claims::default()));
        let from = Position::new(97, 100, 7);
        let add = Report::TileAdd { pos: from, stack_pos: 1, thing: creature(7, "Ana", true, 0) };
        world.apply(add, 9.0, &mut Vec::new());
        world.apply(Report::CreatureMove { from, stack_pos: 1, to: Position::new(98, 100, 7) }, 10.0, &mut Vec::new());
        let around = Surroundings { world: &world, knowledge: &knowledge, claims: &claims, owner: ME };
        let mut mover = Mover::default();
        Manners::default().tick(&around, &mut mover, 0.0, About::Company, 10.2, &mut Rng::seeded(4));
        assert!(mover.goal().is_some_and(|back| back.y == here.y && back.x == here.x + 1), "{:?}", mover.goal());
    }

    #[test]
    fn heads_back_to_town_when_it_finds_itself_among_monsters() {
        // The bot stands at the west end, next to where a snake lives; the temple
        // lies out of the snake's sight.
        let rows = [".s...............:::::", ".................::T::", ".................:::::"];
        let knowledge = crate::knowledge::tests::knowledge(&rows);
        let world = world();
        let here = world.pos.unwrap();
        assert!(knowledge.is_wild(here));
        let claims = RefCell::new(Claims::default());
        let mut mover = Mover::default();
        tick(&world, &knowledge, &claims, &mut mover, 9.0, 10.0);
        assert_eq!(mover.goal(), None, "not while it is still walking through");
        tick(&world, &knowledge, &claims, &mut mover, 0.0, 10.0);
        let home = mover.goal().expect("it sets off");
        assert!(knowledge.is_safe(home) && !knowledge.is_wild(home), "{home:?}");
        // With business out there, it stays.
        let mut mover = Mover::default();
        let around = Surroundings { world: &world, knowledge: &knowledge, claims: &claims, owner: ME };
        Manners::default().tick(&around, &mut mover, 0.0, About::Hunt, 10.0, &mut Rng::seeded(4));
        assert_eq!(mover.goal(), None);
    }

    #[test]
    fn does_not_stay_in_a_doorway_unless_that_is_its_spot() {
        // The bot of the test world stands at 100,100: make that a door in a wall.
        let rows: Vec<String> =
            (0..11).map(|y| if y == 5 { "#####d#####".to_string() } else { "...........".to_string() }).collect();
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        let (map, _) = crate::knowledge::tests::town(&rows);
        // Shift the drawing so that its door lies under the bot.
        let mut shifted = ot_data::Map::default();
        for ((x, y, z), tile) in map.tiles.iter() {
            shifted.tiles.insert((x - 5, y - 5, z), tile);
        }
        let knowledge = Knowledge::build(
            shifted,
            &crate::knowledge::tests::item_types(),
            &[],
            &ot_data::Monsters::default(),
            &crate::knowledge::tests::passages(),
            crate::profile::rules(),
            |_| None,
        );
        let world = world();
        let here = world.pos.unwrap();
        assert!(knowledge.walkable(here) && !knowledge.standable(here));
        let claims = RefCell::new(Claims::default());
        let mut mover = Mover::new(Rc::new(Knowledge::default()));
        tick(&world, &knowledge, &claims, &mut mover, 8.0, 10.0);
        assert_eq!(mover.goal(), None, "it only just stopped here");
        tick(&world, &knowledge, &claims, &mut mover, 0.0, 10.0);
        let better = mover.goal().expect("the bot moves on");
        assert!(knowledge.standable(better), "{better:?}");
        // At a counter it stays until it is done.
        let mut mover = Mover::default();
        let around = Surroundings { world: &world, knowledge: &knowledge, claims: &claims, owner: ME };
        Manners::default().tick(&around, &mut mover, 0.0, About::Counter, 10.0, &mut Rng::seeded(4));
        assert_eq!(mover.goal(), None);
        // A spot the bot came for is kept, whatever it looks like.
        let mut mover = Mover::default();
        claims.borrow_mut().claim(here, ME, Duration::from_secs(60));
        tick(&world, &knowledge, &claims, &mut mover, 0.0, 10.0);
        assert_eq!(mover.goal(), None);
    }
}
