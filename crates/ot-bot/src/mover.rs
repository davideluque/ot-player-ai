//! The movement channel: the only place that sends steps. Plans and reflexes ask it to
//! go somewhere; it paths around what the bot sees, one step at a time, and reports
//! whether it arrived.

use crate::pathfind::find_path;
use crate::rng::Rng;
use crate::world::{Event, World};
use ot_protocol::game::ClientMsg;
use ot_protocol::Position;
use std::collections::HashMap;

/// A step the server neither confirmed nor refused within this long is treated as lost.
const STEP_TIMEOUT: f64 = 3.0;
/// How long a tile that refused a step is avoided.
const BLOCKED_SECONDS: f64 = 4.0;
/// Give up after this long without any way to the goal.
const NO_WAY_SECONDS: f64 = 6.0;
const MAX_SEARCH_NODES: usize = 4000;

#[derive(Clone, Debug, PartialEq)]
pub enum MoveState {
    Idle,
    Moving,
    Arrived,
    Failed(&'static str),
}

struct Pending {
    from: Position,
    target: Position,
    sent_at: f64,
}

pub struct Mover {
    goal: Option<(Position, u32)>,
    state: MoveState,
    pending: Option<Pending>,
    blocked: HashMap<Position, f64>,
    next_step_at: f64,
    stuck_since: Option<f64>,
}

impl Default for Mover {
    fn default() -> Self {
        Self::new()
    }
}

impl Mover {
    pub fn new() -> Self {
        Self {
            goal: None,
            state: MoveState::Idle,
            pending: None,
            blocked: HashMap::new(),
            next_step_at: 0.0,
            stuck_since: None,
        }
    }

    pub fn state(&self) -> &MoveState {
        &self.state
    }

    pub fn goal(&self) -> Option<Position> {
        self.goal.map(|(pos, _)| pos)
    }

    /// Walk to within `near` tiles of `dest`.
    pub fn go(&mut self, dest: Position, near: u32) {
        self.goal = Some((dest, near));
        self.state = MoveState::Moving;
        self.stuck_since = None;
    }

    /// Forget the goal. The step already under way finishes on the server.
    pub fn stop(&mut self) {
        self.goal = None;
        self.state = MoveState::Idle;
        self.stuck_since = None;
    }

    pub fn on_event(&mut self, event: &Event, now: f64, rng: &mut Rng) {
        match event {
            Event::WalkRefused => {
                if let Some(pending) = self.pending.take() {
                    self.blocked.insert(pending.target, now + BLOCKED_SECONDS);
                }
                // A person notices and reconsiders; they do not retry within a frame.
                self.next_step_at = now + rng.range(0.3, 0.9);
            }
            Event::SelfMoved { .. } => self.pending = None,
            _ => {}
        }
    }

    pub fn tick(&mut self, world: &World, now: f64, rng: &mut Rng, out: &mut Vec<ClientMsg>) {
        let (Some((dest, near)), Some(pos)) = (self.goal, world.pos) else { return };
        if let Some(pending) = &self.pending {
            if pos != pending.from {
                self.pending = None;
            } else if now - pending.sent_at > STEP_TIMEOUT {
                self.blocked.insert(pending.target, now + BLOCKED_SECONDS);
                self.pending = None;
            } else {
                return;
            }
        }
        if pos.z == dest.z && pos.distance(dest) <= near {
            self.goal = None;
            self.state = MoveState::Arrived;
            return;
        }
        if now < self.next_step_at {
            return;
        }
        self.blocked.retain(|_, until| *until > now);
        let path =
            find_path(pos, dest, near, MAX_SEARCH_NODES, |p| world.walkable(p) && !self.blocked.contains_key(&p));
        match path.as_deref() {
            Some([first, ..]) => {
                self.stuck_since = None;
                let Some(target) = pos.step(*first) else { return };
                out.push(ClientMsg::Walk(*first));
                self.pending = Some(Pending { from: pos, target, sent_at: now });
            }
            Some([]) => {
                self.goal = None;
                self.state = MoveState::Arrived;
            }
            None => {
                // Someone may be standing in the way: wait a little before giving up.
                let since = *self.stuck_since.get_or_insert(now);
                if now - since > NO_WAY_SECONDS {
                    self.goal = None;
                    self.state = MoveState::Failed("there is no way");
                } else {
                    self.next_step_at = now + rng.range(0.4, 1.0);
                }
            }
        }
    }
}
