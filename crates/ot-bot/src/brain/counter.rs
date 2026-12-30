//! Coming up to an NPC to talk with it, the same for a shop and a bank.
//!
//! An NPC hears only who stands near, and one that talks with nobody strolls
//! about: a bot that greets from the edge of its hearing may find it a step too
//! far away by the time the words are out. So it steps up closer than it has
//! to, looks where the NPC is at the moment it speaks, waits for one that has
//! strolled off, and lets somebody who was there first have their word.

use super::shopping::Memory;
use crate::mover::{MoveState, Mover};
use crate::world::World;
use ot_game::{CreatureKind, Position};

/// How long to wait for an NPC that has strolled out of hearing behind its
/// counter to come back.
const STROLL_SECONDS: f64 = 20.0;
/// Walks up to an NPC that keeps strolling off, before the bot stands and waits.
const WALKS: u8 = 3;
/// Times the way to the NPC may come to nothing before the bot believes it.
const SETBACKS: u8 = 2;
/// Whoever greeted the NPC this short a while ago is still talking with it.
const TURN_SECONDS: f64 = 12.0;
/// Nobody waits longer than this for their turn: the NPC can talk with several.
const PATIENCE_SECONDS: f64 = 20.0;
/// A bot greets an NPC this often at most before it gives up on it.
pub const GREETINGS: u8 = 3;

/// How far the bot has come towards the NPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coming {
    OnTheWay,
    /// Near enough to be heard, and it is the bot's turn.
    Near,
    /// It will not come to a talk, and why.
    Never(&'static str),
}

#[derive(Debug, Default)]
pub struct Approach {
    /// Where customers of this NPC stand, and how near to it is near enough.
    dest: (Position, u32),
    walks: u8,
    setbacks: u8,
    strolled_at: Option<f64>,
    queued_at: Option<f64>,
}

impl Approach {
    /// Sets out for the place where the NPC's customers stand.
    pub fn set_out(dest: Position, near: u32, mover: &mut Mover, now: f64) -> Self {
        mover.go(dest, near, now);
        Self { dest: (dest, near), walks: 0, setbacks: 0, strolled_at: None, queued_at: None }
    }

    /// Whether this is where the customers stand.
    fn is_there(&self, here: Position) -> bool {
        let (dest, near) = self.dest;
        here.z == dest.z && here.distance(dest) <= near
    }

    /// Once more up to the same NPC: it did not answer.
    pub fn again(&mut self) {
        (self.walks, self.strolled_at) = (0, None);
    }

    /// One look at how things stand; `npc` is where the bot sees it.
    pub fn tick(
        &mut self,
        npc: Option<Position>,
        world: &World,
        memory: &Memory,
        mover: &mut Mover,
        now: f64,
    ) -> Coming {
        let Some(here) = world.pos else { return Coming::OnTheWay };
        let state = mover.state().clone();
        if state == MoveState::Moving {
            return Coming::OnTheWay;
        }
        if self.dest.1 == 0 && !self.is_there(here) && self.walks == 0 {
            return Coming::Never("it could not reach the other spot");
        }
        let Some(at) = npc else {
            return match state {
                // Something else stopped it on the way: on it goes.
                MoveState::Idle => {
                    mover.go(self.dest.0, self.dest.1, now);
                    Coming::OnTheWay
                }
                // Something stood in the way: whoever wants bread sets out again.
                MoveState::Failed(_) if self.setbacks < SETBACKS => {
                    self.setbacks += 1;
                    mover.go(self.dest.0, self.dest.1, now);
                    Coming::OnTheWay
                }
                MoveState::Failed(why) => Coming::Never(why.words()),
                // It had to make way for somebody, and is back in a moment.
                _ if self.setbacks < SETBACKS && !self.is_there(here) => {
                    self.setbacks += 1;
                    mover.go(self.dest.0, self.dest.1, now);
                    Coming::OnTheWay
                }
                _ => Coming::Never("it is not at its place"),
            };
        };
        let hears = world.rules.talk.npc_hears;
        let far = at.distance(here);
        // On the edge of its hearing one step of the NPC is enough to be missed:
        // a step closer first, where there is room for one.
        // A spot chosen to avoid another trader may be right on that edge.
        let exact = self.dest == (here, 0);
        if far < hears || (far == hears && (self.walks > 0 || exact)) {
            self.strolled_at = None;
            let first = self.queued_at.unwrap_or(now);
            if now - first < PATIENCE_SECONDS && somebody_is_served(memory, world, at, now) {
                self.queued_at = Some(first);
                return Coming::OnTheWay;
            }
            return Coming::Near;
        }
        if self.walks < WALKS {
            self.walks += 1;
            mover.go(at, hears.saturating_sub(1).max(1), now);
            return Coming::OnTheWay;
        }
        // Behind its counter, where nobody can follow it: it will stroll back.
        if now - *self.strolled_at.get_or_insert(now) > STROLL_SECONDS {
            return Coming::Never("it stays out of hearing");
        }
        Coming::OnTheWay
    }
}

/// Where the NPC of this name stands, if the bot sees it on its own floor.
pub fn npc_at(world: &World, name: &str) -> Option<Position> {
    let here = world.pos?;
    world
        .visible_creatures()
        .find(|c| c.kind == CreatureKind::Npc && c.name.eq_ignore_ascii_case(name) && c.pos.z == here.z)
        .map(|c| c.pos)
}

/// Whether an NPC there would hear the bot if it spoke right now.
pub fn hears(world: &World, npc: Option<Position>) -> bool {
    npc.zip(world.pos).is_some_and(|(at, here)| at.z == here.z && at.distance(here) <= world.rules.talk.npc_hears)
}

/// Whether another player has just greeted the NPC there and still stands by it.
/// What they say to it after that only the two of them hear.
fn somebody_is_served(memory: &Memory, world: &World, npc: Position, now: f64) -> bool {
    let me = world.me().map(|me| me.id);
    world.visible_creatures().any(|c| {
        c.kind == CreatureKind::Player
            && Some(c.id) != me
            && c.pos.z == npc.z
            && c.pos.distance(npc) <= world.rules.talk.npc_hears
            && now - memory.greeted_an_npc_at(&c.name) < TURN_SECONDS
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::{creature, world};
    use ot_game::Report;

    const BANKER: u32 = 0x8000_0001;
    const ANA: u32 = 0x1000_0077;

    /// A town square with an NPC on it, `far` tiles east of the bot.
    fn square(far: u16) -> (World, Position) {
        let mut world = world();
        let here = world.pos.unwrap();
        let at = Position::new(here.x + far, here.y, here.z);
        let thing = creature(BANKER, "Banker", true, 0);
        world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        (world, at)
    }

    /// A bot that has come to where customers stand.
    fn arrived(world: &World) -> (Approach, Mover) {
        let mut mover = Mover::default();
        let approach = Approach::set_out(world.pos.unwrap(), 1, &mut mover, 0.0);
        mover.arrive_for_tests();
        (approach, mover)
    }

    #[test]
    fn a_bot_steps_closer_than_the_edge_of_an_npcs_hearing_before_it_speaks() {
        let (world, at) = square(3);
        let (mut approach, mut mover) = arrived(&world);
        let memory = Memory::default();
        assert_eq!(approach.tick(Some(at), &world, &memory, &mut mover, 1.0), Coming::OnTheWay);
        assert_eq!(mover.goal(), Some(at), "a step up to the counter first");
        // There is no room for one: the edge will do.
        mover.arrive_for_tests();
        assert_eq!(approach.tick(Some(at), &world, &memory, &mut mover, 2.0), Coming::Near);
    }

    #[test]
    fn a_bot_waits_for_an_npc_that_has_strolled_out_of_hearing_but_not_for_ever() {
        let (world, at) = square(4);
        let (mut approach, mut mover) = arrived(&world);
        let memory = Memory::default();
        let mut tick = |approach: &mut Approach, now| {
            let coming = approach.tick(Some(at), &world, &memory, &mut mover, now);
            mover.arrive_for_tests();
            coming
        };
        for now in 1..=20 {
            assert_eq!(tick(&mut approach, f64::from(now)), Coming::OnTheWay, "after {now} seconds");
        }
        assert_eq!(tick(&mut approach, 30.0), Coming::Never("it stays out of hearing"));
    }

    #[test]
    fn a_bot_lets_somebody_who_greeted_the_npc_first_have_their_word() {
        let (mut world, at) = square(2);
        let beside = Position::new(at.x, at.y + 1, at.z);
        let ana = creature(ANA, "Ana Lind", true, 0);
        world.apply(Report::TileAdd { pos: beside, stack_pos: 1, thing: ana }, 0.0, &mut Vec::new());
        let (mut approach, mut mover) = arrived(&world);
        let mut memory = Memory::default();
        memory.somebody_greeted("Ana Lind", 1.0);
        assert_eq!(approach.tick(Some(at), &world, &memory, &mut mover, 2.0), Coming::OnTheWay);
        assert_eq!(approach.tick(Some(at), &world, &memory, &mut mover, 1.0 + TURN_SECONDS), Coming::Near);
        // Somebody who greets it again and again does not keep the bot for ever.
        let (mut approach, mut mover) = arrived(&world);
        for now in 100..119 {
            memory.somebody_greeted("Ana Lind", f64::from(now));
            let coming = approach.tick(Some(at), &world, &memory, &mut mover, f64::from(now));
            assert_eq!(coming, Coming::OnTheWay, "at {now}");
        }
        memory.somebody_greeted("Ana Lind", 121.0);
        assert_eq!(approach.tick(Some(at), &world, &memory, &mut mover, 121.0), Coming::Near);
    }

    #[test]
    fn a_bot_that_was_held_up_on_the_way_to_an_npc_walks_on() {
        let (world, _) = square(2);
        let (mut approach, mut mover) = arrived(&world);
        mover.stop();
        assert_eq!(approach.tick(None, &world, &Memory::default(), &mut mover, 1.0), Coming::OnTheWay);
        assert_eq!(*mover.state(), MoveState::Moving);
    }

    #[test]
    fn a_bot_that_ended_up_elsewhere_goes_back_before_it_calls_the_npc_gone() {
        let (world, _) = square(3);
        let here = world.pos.unwrap();
        let mut mover = Mover::default();
        let mut approach = Approach::set_out(Position::new(here.x + 9, here.y, here.z), 1, &mut mover, 0.0);
        let memory = Memory::default();
        mover.arrive_for_tests();
        assert_eq!(approach.tick(None, &world, &memory, &mut mover, 1.0), Coming::OnTheWay);
        assert_eq!(*mover.state(), MoveState::Moving);
        // At the counter, and nobody there: gone it is.
        let (mut approach, mut mover) = arrived(&world);
        let gone = Coming::Never("it is not at its place");
        assert_eq!(approach.tick(None, &world, &memory, &mut mover, 1.0), gone);
    }

    #[test]
    fn a_bot_whose_way_was_blocked_sets_out_again_and_then_says_what_stopped_it() {
        let (world, _) = square(3);
        let mut mover = Mover::new(std::rc::Rc::new(crate::knowledge::Knowledge::default()));
        let mut approach = Approach::set_out(Position::new(500, 500, 7), 1, &mut mover, 0.0);
        let memory = Memory::default();
        for _ in 0..SETBACKS {
            mover.fail_for_tests(crate::mover::WalkFailure::NoProgress);
            assert_eq!(approach.tick(None, &world, &memory, &mut mover, 1.0), Coming::OnTheWay);
            assert_eq!(*mover.state(), MoveState::Moving, "it is on its way again");
        }
        mover.fail_for_tests(crate::mover::WalkFailure::NoProgress);
        assert_eq!(approach.tick(None, &world, &memory, &mut mover, 2.0), Coming::Never("not getting anywhere"));
    }
}
