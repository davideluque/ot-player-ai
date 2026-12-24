//! Plans at run time: a behavior tree built from the data files. Every leaf does one
//! small thing, takes as many ticks as it needs, and can be abandoned at any tick.

use super::data::{Action, Behavior, PlanKind, StepDef};
use super::hunting::{self, Hunter};
use super::pieces::{Place, Surroundings, CLAIM_HOLD};
use super::reflexes::{ReflexDefs, Reflexes};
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
    /// The body's own fighting, which a hunting step borrows.
    pub reflexes: &'a mut Reflexes,
    pub reflex_defs: &'a ReflexDefs,
    pub hunter: Hunter,
    /// The hunting ground of this trip: its place in `knowledge.grounds`.
    pub trip: &'a mut Option<usize>,
    /// Set by a step that fights of its own accord: being attacked is then its
    /// business, not an interruption.
    pub fights: bool,
}

/// A hunter who has seen nothing to fight for this long has had enough.
const QUIET_SECONDS: f64 = 100.0;
/// A monster the hunter found no way to is left alone for this long.
const GIVEN_UP_SECONDS: f64 = 60.0;
/// ... after this many walks towards it failed in a row.
const WALKS_TO_GIVE_UP: u32 = 4;

enum Kind {
    Sequence {
        children: Vec<Node>,
        at: usize,
    },
    FirstOf {
        children: Vec<Node>,
        at: usize,
    },
    OneOf {
        children: Vec<Node>,
        chosen: Option<usize>,
    },
    Wait {
        min: f64,
        max: f64,
        until: Option<f64>,
    },
    Say {
        lines: Vec<String>,
        queued: bool,
    },
    WalkTo {
        place: Place,
        near: u32,
        started: bool,
        face: Option<Direction>,
    },
    Turn {
        dir: Option<Direction>,
    },
    WalkToGround {
        started: bool,
    },
    Hunt {
        min: f64,
        max: f64,
        until: Option<f64>,
        next_look: f64,
        quiet_since: Option<f64>,
        /// Monsters there was no way to, and until when they are left alone.
        given_up: Vec<(u32, f64)>,
        /// The monster the walk to which last failed, and how often in a row.
        failed: (u32, u32),
    },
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
            Action::WalkToGround => Node::leaf("walk to the hunting ground", Kind::WalkToGround { started: false }),
            Action::Hunt { min, max } => {
                let (until, quiet_since, given_up) = (None, None, Vec::new());
                let failed = (0, 0);
                let kind = Kind::Hunt { min: *min, max: *max, until, next_look: 0.0, quiet_since, given_up, failed };
                Node::leaf("hunt", kind)
            }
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
            Kind::WalkToGround { started } => {
                let Some(here) = ctx.world.pos else { return Status::Failure };
                if !*started {
                    // The ground is chosen once for the trip: an interruption on the
                    // way does not change the bot's mind.
                    if ctx.trip.is_none() {
                        let claims = ctx.claims.borrow();
                        *ctx.trip = hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &ctx.hunter, ctx.rng);
                    }
                    let Some(ground) = ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i)) else {
                        return Status::Failure;
                    };
                    ctx.claims.borrow_mut().claim(ground.center, ctx.owner, CLAIM_HOLD);
                    ctx.mover.go(ground.center, ground.radius.min(3) + 1, ctx.now);
                    *started = true;
                }
                match ctx.mover.state() {
                    MoveState::Moving => Status::Running,
                    MoveState::Arrived(_) => {
                        *started = false;
                        Status::Success
                    }
                    MoveState::Idle | MoveState::Failed(_) => {
                        *started = false;
                        *ctx.trip = None;
                        Status::Failure
                    }
                }
            }
            Kind::Hunt { min, max, until, next_look, quiet_since, given_up, failed } => {
                let (Some(here), Some(ground)) = (ctx.world.pos, ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i)))
                else {
                    return Status::Failure;
                };
                ctx.fights = true;
                let end = *until.get_or_insert_with(|| ctx.now + ctx.rng.range(*min, *max) * 60.0);
                let around =
                    Surroundings { world: ctx.world, knowledge: ctx.knowledge, claims: ctx.claims, owner: ctx.owner };
                // What it is fighting; else what is at it; else, while there is time,
                // the nearest thing worth going for.
                given_up.retain(|(_, until)| *until > ctx.now);
                let skip: Vec<u32> = given_up.iter().map(|(id, _)| *id).collect();
                // The walk to the one it was after keeps coming to nothing (once or
                // twice, something was only in the way): not that one, then.
                if let (Some(id), MoveState::Failed(_)) = (ctx.reflexes.target(), ctx.mover.state()) {
                    let next_to_it = ctx.world.creatures.get(&id).is_some_and(|c| c.pos.distance(here) <= 1);
                    *failed =
                        if failed.0 == id && !next_to_it { (id, failed.1 + 1) } else { (id, u32::from(!next_to_it)) };
                    ctx.mover.stop();
                    if failed.1 >= WALKS_TO_GIVE_UP && !skip.contains(&id) {
                        given_up.push((id, ctx.now + GIVEN_UP_SECONDS));
                        ctx.reflexes.disengage(ctx.out);
                        return Status::Running;
                    }
                }
                let attacking = ctx.reflexes.monsters_attacking(ctx.reflex_defs, ctx.world, ctx.now);
                let candidates = [
                    ctx.reflexes.target(),
                    attacking.iter().copied().find(|id| !skip.contains(id)),
                    (ctx.now < end).then(|| hunting::prey(ctx.world, ground, here, &skip)).flatten(),
                ];
                for id in candidates.into_iter().flatten() {
                    if let Some(name) = ctx.reflexes.engage(id, &around, ctx.mover, ctx.now, ctx.out) {
                        *quiet_since = None;
                        ctx.activity = format!("{} > {}", ctx.trail.join(" > "), name);
                        return Status::Running;
                    }
                }
                let quiet = *quiet_since.get_or_insert(ctx.now);
                if ctx.now >= end || ctx.now - quiet > QUIET_SECONDS {
                    (*until, *quiet_since) = (None, None);
                    ctx.fights = false;
                    return Status::Success;
                }
                // Nothing in sight: have a look elsewhere on the ground.
                if *ctx.mover.state() != MoveState::Moving && ctx.now >= *next_look {
                    // Somewhere on the ground that is not a long way round: the
                    // other bank of a river is no place to have a look at.
                    let spot = (0..5).find_map(|_| {
                        let spot = ctx.knowledge.roam_point(ground.center, ground.radius + 3, ctx.rng)?;
                        let way = ctx.knowledge.route(here, spot, 1, 0)?;
                        (way.len() <= 2 * here.distance(spot) as usize + 10).then_some(spot)
                    });
                    if let Some(spot) = spot {
                        ctx.mover.go(spot, 1, ctx.now);
                    }
                    *next_look = ctx.now + ctx.rng.range(3.0, 8.0);
                }
                Status::Running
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
            Kind::WalkToGround { started } => {
                if *started {
                    mover.stop();
                }
                *started = false;
            }
            Kind::Hunt { until, quiet_since, given_up, failed, .. } => {
                if until.is_some() {
                    mover.stop();
                }
                (*until, *quiet_since, *failed) = (None, None, (0, 0));
                given_up.clear();
            }
        }
    }
}
