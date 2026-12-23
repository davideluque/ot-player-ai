//! Reflexes: what the body does before the mind has a say. They are few, fast, and
//! any of them interrupts whatever plan is running. For now there is one: a bot
//! that a monster attacks fights back.
//!
//! The numbers come from the `[reflex.*]` sections of the behavior files.

use super::pieces::Surroundings;
use crate::mover::{MoveState, Mover};
use crate::world::{Event, World};
use ot_protocol::game::ClientMsg;
use ot_protocol::CreatureKind;
use std::collections::HashMap;

/// Asking the server again for a target it did not take is not done faster than this.
const ASK_AGAIN_SECONDS: f64 = 1.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReflexDefs {
    /// `None`: the bot lets itself be bitten.
    pub fight_back: Option<FightBack>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FightBack {
    /// An attacker that has not struck for this long is no longer one.
    pub calm_after_seconds: f64,
}

#[derive(Default)]
pub struct Reflexes {
    /// Who struck at the bot, and when last.
    attackers: HashMap<u32, f64>,
    /// The creature the server was last asked to attack, and when.
    target: Option<u32>,
    asked_at: f64,
}

impl Reflexes {
    pub fn on_events(&mut self, events: &[Event], now: f64) {
        for event in events {
            match event {
                Event::AttackedBy { id } => {
                    self.attackers.insert(*id, now);
                }
                Event::CreatureGone { id } => {
                    self.attackers.remove(id);
                    if self.target == Some(*id) {
                        self.target = None;
                    }
                }
                Event::TargetLost => self.target = None,
                Event::Died => {
                    self.attackers.clear();
                    self.target = None;
                }
                _ => {}
            }
        }
    }

    /// The monsters that are at the bot right now, nearest first.
    fn threats(&self, defs: &ReflexDefs, world: &World, now: f64) -> Vec<u32> {
        let (Some(fight), Some(here)) = (&defs.fight_back, world.pos) else { return Vec::new() };
        let mut found: Vec<(u32, u8, u32)> = world
            .visible_creatures()
            .filter(|c| c.kind == CreatureKind::Monster && c.pos.z == here.z && c.health_percent > 0)
            .filter(|c| self.attackers.get(&c.id).is_some_and(|at| now - at < fight.calm_after_seconds))
            .map(|c| (c.pos.distance(here), c.health_percent, c.id))
            .collect();
        found.sort();
        found.into_iter().map(|(_, _, id)| id).collect()
    }

    /// Whether a reflex wants the body now.
    pub fn alarmed(&self, defs: &ReflexDefs, world: &World, now: f64) -> bool {
        !self.threats(defs, world, now).is_empty()
    }

    /// Acts on the alarm. Returns what the bot is doing, for the debug view.
    pub fn act(
        &mut self,
        defs: &ReflexDefs,
        around: &Surroundings,
        mover: &mut Mover,
        now: f64,
        out: &mut Vec<ClientMsg>,
    ) -> Option<String> {
        let threats = self.threats(defs, around.world, now);
        // Finish what was started before turning to the next one.
        let id = self.target.filter(|t| threats.contains(t)).or_else(|| threats.first().copied())?;
        let foe = around.world.creatures.get(&id)?;
        let here = around.world.pos?;
        if self.target != Some(id) && now - self.asked_at >= ASK_AGAIN_SECONDS {
            out.push(ClientMsg::Attack(id));
            self.target = Some(id);
            self.asked_at = now;
        }
        if foe.pos.distance(here) > 1 {
            // Close in. The monster moves, so the walk is aimed anew when it has.
            if mover.goal() != Some(foe.pos) || *mover.state() != MoveState::Moving {
                mover.go(foe.pos, 1, now);
            }
        } else if *mover.state() == MoveState::Moving {
            mover.stop();
        }
        Some(format!("fighting back: {}", foe.name))
    }

    /// The alarm is over: let go of the fight.
    pub fn stand_down(&mut self, mover: &mut Mover, out: &mut Vec<ClientMsg>) {
        if self.target.take().is_some() {
            out.push(ClientMsg::Attack(0));
        }
        mover.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{Claims, Knowledge};
    use crate::world::tests::{creature, world, ME};
    use ot_protocol::game::server::ServerMsg;
    use ot_protocol::Position;
    use std::cell::RefCell;

    const RAT: u32 = 0x4000_0001;
    const BEAR: u32 = 0x4000_0002;

    struct Setup {
        world: World,
        reflexes: Reflexes,
        mover: Mover,
        defs: ReflexDefs,
        knowledge: Knowledge,
        claims: RefCell<Claims>,
    }

    impl Setup {
        fn new() -> Setup {
            Setup {
                world: world(),
                reflexes: Reflexes::default(),
                mover: Mover::default(),
                defs: ReflexDefs { fight_back: Some(FightBack { calm_after_seconds: 8.0 }) },
                knowledge: Knowledge::default(),
                claims: RefCell::new(Claims::default()),
            }
        }

        fn appears(&mut self, id: u32, name: &str, x: u16, y: u16) {
            let pos = Position::new(x, y, 7);
            let add = ServerMsg::TileAdd { pos, stack_pos: 1, thing: creature(id, name, true, 0) };
            self.world.apply(add, 0.0, &mut Vec::new());
        }

        fn server_says(&mut self, msg: ServerMsg, now: f64) {
            let mut events = Vec::new();
            self.world.apply(msg, now, &mut events);
            self.reflexes.on_events(&events, now);
        }

        fn act(&mut self, now: f64) -> (Option<String>, Vec<ClientMsg>) {
            let around =
                Surroundings { world: &self.world, knowledge: &self.knowledge, claims: &self.claims, owner: ME };
            let mut out = Vec::new();
            let doing = self.reflexes.act(&self.defs, &around, &mut self.mover, now, &mut out);
            (doing, out)
        }
    }

    #[test]
    fn a_bitten_bot_turns_on_the_one_that_bit_it_and_finishes_it_first() {
        let mut s = Setup::new();
        s.appears(RAT, "Rat", 101, 100);
        s.appears(BEAR, "Bear", 103, 100);
        assert!(!s.reflexes.alarmed(&s.defs, &s.world, 1.0), "a monster that only stands there is left alone");
        s.server_says(ServerMsg::CreatureSquare { id: BEAR, color: 0 }, 1.0);
        assert!(s.reflexes.alarmed(&s.defs, &s.world, 1.0));
        let (doing, out) = s.act(1.1);
        assert_eq!(doing.as_deref(), Some("fighting back: Bear"));
        assert_eq!(out, [ClientMsg::Attack(BEAR)]);
        assert_eq!(s.mover.goal(), Some(Position::new(103, 100, 7)), "it closes in");
        // The rat joins in, and is nearer: the bear is finished first all the same.
        s.server_says(ServerMsg::CreatureSquare { id: RAT, color: 0 }, 2.0);
        let (doing, out) = s.act(2.1);
        assert_eq!((doing.as_deref(), out.len()), (Some("fighting back: Bear"), 0), "asked once");
        // The bear dies: on to the rat, which is right here, so no more walking.
        s.server_says(ServerMsg::CancelTarget, 3.0);
        s.server_says(ServerMsg::TileRemove { pos: Position::new(103, 100, 7), stack_pos: 1 }, 3.0);
        let (doing, out) = s.act(3.1);
        assert_eq!(doing.as_deref(), Some("fighting back: Rat"));
        assert_eq!(out, [ClientMsg::Attack(RAT)]);
        assert_ne!(*s.mover.state(), MoveState::Moving);
    }

    #[test]
    fn the_alarm_ends_when_the_attacker_is_gone_or_gives_up() {
        let mut s = Setup::new();
        s.appears(RAT, "Rat", 101, 100);
        s.server_says(ServerMsg::CreatureSquare { id: RAT, color: 0 }, 1.0);
        assert!(s.reflexes.alarmed(&s.defs, &s.world, 5.0));
        assert!(!s.reflexes.alarmed(&s.defs, &s.world, 9.5), "it has not struck for a while");
        s.server_says(ServerMsg::CreatureSquare { id: RAT, color: 0 }, 10.0);
        let (_, out) = s.act(10.1);
        assert_eq!(out, [ClientMsg::Attack(RAT)]);
        s.server_says(ServerMsg::TileRemove { pos: Position::new(101, 100, 7), stack_pos: 1 }, 11.0);
        assert!(!s.reflexes.alarmed(&s.defs, &s.world, 11.1));
        // Standing down tells the server so, once.
        let mut out = Vec::new();
        s.reflexes.target = Some(RAT);
        s.reflexes.stand_down(&mut s.mover, &mut out);
        s.reflexes.stand_down(&mut s.mover, &mut out);
        assert_eq!(out, [ClientMsg::Attack(0)]);
        // A bot told not to fight back does not.
        s.defs.fight_back = None;
        s.appears(BEAR, "Bear", 101, 101);
        s.server_says(ServerMsg::CreatureSquare { id: BEAR, color: 0 }, 12.0);
        assert!(!s.reflexes.alarmed(&s.defs, &s.world, 12.1));
    }

    #[test]
    fn a_player_who_attacks_is_not_fought_by_reflex() {
        let mut s = Setup::new();
        s.appears(0x1000_0077, "Ana", 101, 100);
        s.server_says(ServerMsg::CreatureSquare { id: 0x1000_0077, color: 0 }, 1.0);
        assert!(!s.reflexes.alarmed(&s.defs, &s.world, 1.1));
    }
}
