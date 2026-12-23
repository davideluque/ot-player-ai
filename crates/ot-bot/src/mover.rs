//! The movement channel: the only place that sends steps. Plans and reflexes ask it to
//! go somewhere; it paths around what the bot sees, one step at a time, and reports
//! whether it arrived.

use crate::pathfind::find_path;
use crate::rng::Rng;
use crate::world::{Event, World};
use ot_protocol::game::ClientMsg;
use ot_protocol::{Direction, Position};
use std::collections::HashMap;

/// How long a tile that refused a step is avoided.
const BLOCKED_SECONDS: f64 = 4.0;
/// Give up after this long without any way to the goal.
const NO_WAY_SECONDS: f64 = 6.0;
/// Give up after this long, or this many failed steps, without getting anywhere.
const NO_PROGRESS_SECONDS: f64 = 25.0;
const MAX_FAILED_STEPS: u32 = 6;
const MAX_SEARCH_NODES: usize = 4000;

#[derive(Clone, Debug, PartialEq)]
pub enum MoveState {
    Idle,
    Moving,
    /// The bot got within reach of this destination.
    Arrived(Position),
    Failed(&'static str),
}

struct Pending {
    from: Position,
    target: Position,
    give_up_at: f64,
}

pub struct Mover {
    goal: Option<(Position, u32)>,
    state: MoveState,
    pending: Option<Pending>,
    blocked: HashMap<Position, f64>,
    next_step_at: f64,
    stuck_since: Option<f64>,
    last_progress: f64,
    failed_steps: u32,
}

impl Default for Mover {
    fn default() -> Self {
        Self::new()
    }
}

/// How long the server may take to carry out a step onto `target`, generously. The
/// server queues a step until the previous one is over, and a step takes longer on
/// slow ground and three times as long diagonally.
fn step_patience(world: &World, target: Position, dir: Direction) -> f64 {
    let ground = world.ground_speed(target).unwrap_or(150).max(1);
    let speed = world.me().map_or(220, |c| c.speed).max(1);
    let seconds = f64::from(ground) / f64::from(speed) * if dir.is_diagonal() { 3.0 } else { 1.0 };
    2.0 + 2.5 * seconds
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
            last_progress: 0.0,
            failed_steps: 0,
        }
    }

    pub fn state(&self) -> &MoveState {
        &self.state
    }

    pub fn goal(&self) -> Option<Position> {
        self.goal.map(|(pos, _)| pos)
    }

    /// Walk to within `near` tiles of `dest`.
    pub fn go(&mut self, dest: Position, near: u32, now: f64) {
        self.goal = Some((dest, near));
        self.state = MoveState::Moving;
        self.stuck_since = None;
        self.last_progress = now;
        self.failed_steps = 0;
    }

    /// Forget the goal. The step already under way finishes on the server.
    pub fn stop(&mut self) {
        self.goal = None;
        self.state = MoveState::Idle;
        self.stuck_since = None;
    }

    fn fail(&mut self, why: &'static str) {
        self.goal = None;
        self.state = MoveState::Failed(why);
    }

    pub fn on_event(&mut self, event: &Event, now: f64, rng: &mut Rng) {
        match event {
            Event::WalkRefused => {
                if let Some(pending) = self.pending.take() {
                    self.blocked.insert(pending.target, now + BLOCKED_SECONDS);
                    self.failed_steps += 1;
                }
                // A person notices and reconsiders; they do not retry within a frame.
                self.next_step_at = now + rng.range(0.3, 0.9);
            }
            Event::SelfMoved { .. } => {
                self.pending = None;
                self.last_progress = now;
                self.failed_steps = 0;
            }
            _ => {}
        }
    }

    pub fn tick(&mut self, world: &World, now: f64, rng: &mut Rng, out: &mut Vec<ClientMsg>) {
        let (Some((dest, near)), Some(pos)) = (self.goal, world.pos) else { return };
        if let Some(pending) = &self.pending {
            if pos != pending.from {
                self.pending = None;
            } else if now > pending.give_up_at {
                // Neither confirmed nor refused: treat it as lost.
                self.blocked.insert(pending.target, now + BLOCKED_SECONDS);
                self.failed_steps += 1;
                self.pending = None;
            } else {
                return;
            }
        }
        if pos.z == dest.z && pos.distance(dest) <= near {
            self.goal = None;
            self.state = MoveState::Arrived(dest);
            return;
        }
        // A step the server keeps refusing for a reason the bot cannot see must not
        // be retried for ever.
        if self.failed_steps >= MAX_FAILED_STEPS || now - self.last_progress > NO_PROGRESS_SECONDS {
            return self.fail("not getting anywhere");
        }
        if now < self.next_step_at {
            return;
        }
        // Nobody walks onto the exact tile someone else is standing on.
        if near == 0 && pos.distance(dest) <= 2 && world.creature_at(dest).is_some_and(|c| c.id != world.player_id) {
            return self.fail("someone is standing there");
        }
        self.blocked.retain(|_, until| *until > now);
        let path =
            find_path(pos, dest, near, MAX_SEARCH_NODES, |p| world.walkable(p) && !self.blocked.contains_key(&p));
        match path.as_deref() {
            Some([first, ..]) => {
                self.stuck_since = None;
                let Some(target) = pos.step(*first) else { return };
                out.push(ClientMsg::Walk(*first));
                self.pending =
                    Some(Pending { from: pos, target, give_up_at: now + step_patience(world, target, *first) });
            }
            Some([]) => {
                self.goal = None;
                self.state = MoveState::Arrived(dest);
            }
            None => {
                // Someone may be standing in the way: wait a little before giving up.
                let since = *self.stuck_since.get_or_insert(now);
                if now - since > NO_WAY_SECONDS {
                    self.fail("there is no way");
                } else {
                    self.next_step_at = now + rng.range(0.4, 1.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::world;

    #[test]
    fn steps_the_server_keeps_refusing_end_the_walk() {
        let world = world();
        let (mut mover, mut rng) = (Mover::new(), Rng::seeded(3));
        mover.go(Position::new(104, 100, 7), 0, 0.0);
        let (mut sent, mut now) = (0, 0.0);
        while *mover.state() == MoveState::Moving && now < 120.0 {
            let mut out = Vec::new();
            mover.tick(&world, now, &mut rng, &mut out);
            if !out.is_empty() {
                // Open ground all around, yet the server says no every time.
                sent += out.len();
                mover.on_event(&Event::WalkRefused, now + 0.05, &mut rng);
            }
            now += 0.1;
        }
        assert_eq!(*mover.state(), MoveState::Failed("not getting anywhere"));
        assert_eq!(sent as u32, MAX_FAILED_STEPS);
    }

    #[test]
    fn a_step_on_slow_ground_is_given_its_time() {
        let world = world();
        // Plain ground at the test speed: well above the server's own step time.
        let patience = step_patience(&world, Position::new(101, 100, 7), Direction::East);
        assert!((3.5..4.5).contains(&patience), "{patience}");
        assert!(step_patience(&world, Position::new(101, 101, 7), Direction::SouthEast) > patience);
    }
}
