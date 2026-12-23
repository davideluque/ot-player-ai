//! Plans at run time: a behavior tree built from the data files. Every leaf does one
//! small thing, takes as many ticks as it needs, and can be abandoned at any tick.

use super::data::{Action, Behavior, PlanKind, StepDef};
use super::pieces::{Place, Surroundings};
use crate::knowledge::{Claims, Knowledge};
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::World;
use ot_protocol::game::client::Speech;
use ot_protocol::game::ClientMsg;
use ot_protocol::Direction;
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Success,
    Failure,
    /// The step was not tried: it is cooling down or lost its roll. A sequence moves
    /// on as if it had succeeded; a `first_of` looks at its next step.
    Skipped,
}

/// What a running plan may read and touch.
pub struct Ctx<'a> {
    pub now: f64,
    pub world: &'a World,
    pub rng: &'a mut Rng,
    pub mover: &'a mut Mover,
    pub voice: &'a mut Voice,
    pub knowledge: &'a Knowledge,
    pub claims: &'a RefCell<Claims>,
    /// This bot, to the other bots of the program.
    pub owner: u32,
    pub out: &'a mut Vec<ClientMsg>,
    /// Names of the steps being run, outermost first: the debug view's "what is it doing".
    pub trail: Vec<String>,
    pub activity: String,
    /// Set by a step that sent something and finished at once. The plan then waits
    /// for the next tick, so one tick never floods the server with packets.
    pub acted: bool,
}

enum Kind {
    Sequence { children: Vec<Node>, at: usize },
    FirstOf { children: Vec<Node>, at: usize },
    OneOf { children: Vec<Node>, chosen: Option<usize> },
    Wait { min: f64, max: f64, until: Option<f64> },
    Say { lines: Vec<String>, queued: bool },
    WalkTo { place: Place, near: u32, started: bool, face: Option<Direction> },
    Turn { dir: Option<Direction> },
}

pub struct Node {
    label: String,
    kind: Kind,
    chance: Option<f64>,
    cooldown: Option<f64>,
    ready_at: f64,
    /// Between the tick that started this step and the one that ended it.
    active: bool,
}

impl Node {
    /// Builds the tree for the plan named `plan`. The data loader has already checked
    /// that every plan it uses exists and that none uses itself.
    pub fn build(behavior: &Behavior, plan: &str) -> Node {
        let def = &behavior.plans[plan];
        let children: Vec<Node> = def.steps.iter().map(|step| Node::from_step(behavior, step)).collect();
        let kind = match def.kind {
            PlanKind::Sequence => Kind::Sequence { children, at: 0 },
            PlanKind::FirstOf => Kind::FirstOf { children, at: 0 },
            PlanKind::OneOf => Kind::OneOf { children, chosen: None },
        };
        Node { label: plan.to_string(), kind, chance: None, cooldown: None, ready_at: f64::NEG_INFINITY, active: false }
    }

    fn from_step(behavior: &Behavior, step: &StepDef) -> Node {
        let mut node = match &step.action {
            Action::Plan { name } => Node::build(behavior, name),
            Action::Wait { min, max } => Node::leaf("wait", Kind::Wait { min: *min, max: *max, until: None }),
            Action::Say { lines } => Node::leaf("say", Kind::Say { lines: lines.clone(), queued: false }),
            Action::WalkTo { place, near } => {
                Node::leaf(&place.label(), Kind::WalkTo { place: *place, near: *near, started: false, face: None })
            }
            Action::Turn { dir } => Node::leaf("turn", Kind::Turn { dir: *dir }),
        };
        node.chance = step.chance;
        node.cooldown = step.cooldown;
        node
    }

    fn leaf(label: &str, kind: Kind) -> Node {
        Node {
            label: label.to_string(),
            kind,
            chance: None,
            cooldown: None,
            ready_at: f64::NEG_INFINITY,
            active: false,
        }
    }

    pub fn tick(&mut self, ctx: &mut Ctx) -> Status {
        if !self.active {
            if ctx.now < self.ready_at || self.chance.is_some_and(|p| !ctx.rng.chance(p)) {
                return Status::Skipped;
            }
            self.active = true;
        }
        ctx.trail.push(self.label.clone());
        let status = self.run(ctx);
        if status == Status::Running && ctx.activity.is_empty() {
            ctx.activity = ctx.trail.join(" > ");
        }
        ctx.trail.pop();
        if status != Status::Running {
            self.active = false;
            if let (Status::Success, Some(seconds)) = (status, self.cooldown) {
                self.ready_at = ctx.now + seconds;
            }
        }
        status
    }

    fn run(&mut self, ctx: &mut Ctx) -> Status {
        match &mut self.kind {
            Kind::Sequence { children, at } => {
                while *at < children.len() {
                    match children[*at].tick(ctx) {
                        Status::Success | Status::Skipped => *at += 1,
                        Status::Running => return Status::Running,
                        Status::Failure => {
                            *at = 0;
                            return Status::Failure;
                        }
                    }
                    if ctx.acted && *at < children.len() {
                        return Status::Running;
                    }
                }
                *at = 0;
                Status::Success
            }
            Kind::FirstOf { children, at } => {
                while *at < children.len() {
                    match children[*at].tick(ctx) {
                        Status::Failure | Status::Skipped => *at += 1,
                        Status::Running => return Status::Running,
                        Status::Success => {
                            *at = 0;
                            return Status::Success;
                        }
                    }
                }
                // Nothing could be done.
                *at = 0;
                Status::Failure
            }
            Kind::OneOf { children, chosen } => {
                let index = *chosen.get_or_insert_with(|| ctx.rng.index(children.len()));
                let status = children[index].tick(ctx);
                if status != Status::Running {
                    *chosen = None;
                }
                status
            }
            Kind::Wait { min, max, until } => {
                let end = *until.get_or_insert_with(|| ctx.now + ctx.rng.range(*min, *max));
                if ctx.now >= end {
                    *until = None;
                    Status::Success
                } else {
                    Status::Running
                }
            }
            Kind::Say { lines, queued } => {
                if !*queued {
                    let Some(line) = ctx.rng.pick(lines).cloned() else { return Status::Failure };
                    if !ctx.voice.say(Speech::Say(line), ctx.now, ctx.rng) {
                        return Status::Failure;
                    }
                    *queued = true;
                }
                if ctx.voice.is_idle() {
                    *queued = false;
                    Status::Success
                } else {
                    Status::Running
                }
            }
            Kind::WalkTo { place, near, started, face } => {
                if !*started {
                    let around = Surroundings {
                        world: ctx.world,
                        knowledge: ctx.knowledge,
                        claims: ctx.claims,
                        owner: ctx.owner,
                    };
                    let Some(found) = place.find(&around, ctx.rng) else { return Status::Failure };
                    ctx.mover.go(found.pos, *near, ctx.now);
                    *face = found.face;
                    *started = true;
                }
                match ctx.mover.state() {
                    MoveState::Moving => Status::Running,
                    MoveState::Arrived(dest) => {
                        *started = false;
                        // Arriving counts only if the bot is still there: it may have
                        // been pushed or teleported since.
                        let there = ctx.world.pos.is_some_and(|pos| pos.z == dest.z && pos.distance(*dest) <= *near);
                        if !there {
                            return Status::Failure;
                        }
                        // At a counter or a locker one looks at it.
                        if let Some(dir) =
                            face.take().filter(|dir| ctx.world.me().is_some_and(|me| me.facing != Some(*dir)))
                        {
                            ctx.out.push(ClientMsg::Turn(dir));
                            ctx.acted = true;
                        }
                        Status::Success
                    }
                    MoveState::Idle | MoveState::Failed(_) => {
                        *started = false;
                        Status::Failure
                    }
                }
            }
            Kind::Turn { dir } => {
                let dir = dir.unwrap_or_else(|| *ctx.rng.pick(&Direction::CARDINAL).unwrap());
                ctx.out.push(ClientMsg::Turn(dir));
                ctx.acted = true;
                Status::Success
            }
        }
    }

    /// Abandons whatever the tree was doing, so it starts fresh next time, and takes
    /// back what it had asked of the channels: a walk under way, a line not yet said.
    /// Cooldowns are kept: they are about the past, not about this run.
    pub fn reset(&mut self, mover: &mut Mover, voice: &mut Voice) {
        self.active = false;
        match &mut self.kind {
            Kind::Sequence { children, at } | Kind::FirstOf { children, at } => {
                *at = 0;
                children.iter_mut().for_each(|c| c.reset(mover, voice));
            }
            Kind::OneOf { children, chosen } => {
                *chosen = None;
                children.iter_mut().for_each(|c| c.reset(mover, voice));
            }
            Kind::Wait { until, .. } => *until = None,
            Kind::Say { queued, .. } => {
                if *queued {
                    voice.cancel_queued();
                }
                *queued = false;
            }
            Kind::WalkTo { started, .. } => {
                if *started {
                    mover.stop();
                }
                *started = false;
            }
            Kind::Turn { .. } => {}
        }
    }
}
