//! Plans at run time: a behavior tree built from the data files. Every leaf does one
//! small thing, takes as many ticks as it needs, and can be abandoned at any tick.

use super::banking::Banking;
use super::data::{Action, Behavior, PlanKind, StepDef};
use super::finds::{Eyes, Finds};
use super::hunting::{self, Hunter};
use super::pack::{Armed, Pack, PackDefs};
use super::pieces::{Input, Place, Surroundings, CLAIM_HOLD};
use super::reflexes::{self, ReflexDefs, Reflexes};
use super::shopping::{Errand, Shopping};
use super::temperament::{People, Temperament};
use super::travel::{Journey, Sailing};
use crate::config::Personality;
use crate::knowledge::{Claims, Knowledge};
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::World;
use ot_game::deed::Speech;
use ot_game::Deed;
use ot_game::{Condition, CreatureKind, Direction, Position, Skull};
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
    /// Which bots hunt together, and how one asks another.
    pub bands: &'a RefCell<super::band::Bands>,
    pub company: &'a super::company::CompanyDefs,
    /// This bot, to the other bots of the program.
    pub owner: u32,
    pub out: &'a mut Vec<Deed>,
    /// Names of the steps being run, outermost first: the debug view's "what is it doing".
    pub trail: Vec<String>,
    pub activity: String,
    /// Set by a step that sent something and finished at once. The plan then waits
    /// for the next tick, so one tick never floods the server with packets.
    pub acted: bool,
    /// The body's own fighting, which a hunting step borrows.
    pub reflexes: &'a mut Reflexes,
    pub rescuer: &'a mut super::rescue::Rescuer,
    pub reflex_defs: &'a ReflexDefs,
    pub pack: &'a mut Pack,
    pub pack_defs: &'a PackDefs,
    pub hunter: Hunter,
    /// The hunting ground of this trip: its place in `knowledge.grounds`.
    pub trip: &'a mut Option<usize>,
    /// The hunting of this trip is done: what is left is the way home. A plan that
    /// starts over (a bite on the road does that) does not go hunting again.
    pub trip_over: &'a mut bool,
    /// This trip is a crazy one.
    pub daring: &'a mut bool,
    /// The place it walks out of now, whatever is at it, to leave it to a real player.
    pub makes_room: &'a mut Option<MakesRoom>,
    /// The boat trip it has made up its mind to.
    pub journey: &'a mut Option<Journey>,
    /// Set by a step that fights of its own accord: being attacked is then its
    /// business, not an interruption.
    pub fights: bool,
    /// Set by a step that is at a shop: the open window is its business.
    pub shopping: bool,
    /// The bot's good and bad sides, and whom it remembers.
    pub temper: &'a Temperament,
    pub people: &'a mut People,
    /// Whether this player may be attacked at all: another bot, or anybody when
    /// the switch for real players is on.
    pub fair_game: &'a dyn Fn(&str) -> bool,
    /// Set by the bank step while it runs.
    pub banking: bool,
    /// What it has seen lying on the floor.
    pub finds: &'a mut Finds,
    /// Whether a player of this name is one of the program's own bots.
    pub is_bot: &'a dyn Fn(&str) -> bool,
    /// Whether and how it leaves hunting places to real players.
    pub gives_way: Option<hunting::GivesWay>,
    pub personality: &'a Personality,
    /// How much longer than written the step being run takes for this bot.
    pub stretch: f64,
    /// Set by a step that wants the bot out of the game for a while: seconds.
    pub break_for: &'a mut Option<f64>,
    /// This bot's night, if it has hours of its own, and what time it is
    /// (seconds since 1970).
    pub night: Option<super::hours::Night>,
    pub clock: f64,
}

/// A hunter who has seen nothing to fight for this long has had enough.
const QUIET_SECONDS: f64 = 100.0;
/// A hunter that has found nothing to fight for this long, wherever it looked,
/// goes home.
const BARREN_SECONDS: f64 = 600.0;
/// Whom it does not hunt beside: anybody it holds a grudge against this close by,
/// for this long. Somebody only passing is let pass.
const BESIDE_TILES: u32 = 8;
const BESIDE_SECONDS: f64 = 8.0;
/// Hurt on a hunt that is no walk in the park, a bot catches its breath until it has
/// this share of its health again, and goes home when that takes longer than this.
const RESTED_SHARE: f64 = 0.85;
const REST_SECONDS: f64 = 90.0;
/// This far outside a hunting ground a bot is still on it.
const AROUND_TILES: u32 = 8;
/// Who has made up its mind to leave a hunting place to a real player ends the fight it is
/// in and takes what lies there, for so long. Then it walks out.
const LEAVES_SECONDS: f64 = 8.0;
/// With less of the hunt left than this, an empty ground means going home.
const MOVE_ON_SECONDS: f64 = 300.0;
/// A monster the hunter found no way to is left alone for this long.
const GIVEN_UP_SECONDS: f64 = 60.0;
/// ... after this many walks towards it failed in a row.
const WALKS_TO_GIVE_UP: u32 = 4;
/// A monster that has lost no health for this long is not worth going on with:
/// it cannot be hurt, or it cannot be caught.
const STALE_FIGHT_SECONDS: f64 = 45.0;
/// However the fight stands, this long after its time the hunter turns for home.
const OVERTIME_SECONDS: f64 = 90.0;
/// A fight picked with a player is broken off after this long, and the next
/// one is not picked before the second time has passed.
const PICKED_FIGHT_SECONDS: f64 = 90.0;
const PICK_A_FIGHT_AGAIN_SECONDS: f64 = 8.0 * 3600.0;
/// Below this share of its health a hunter picks no new fight and heads home.
const HURT_SHARE: f64 = 0.5;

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
        /// On its way to stand beside a friend. If there is no getting there, it goes
        /// where it would have gone without one.
        to_a_friend: bool,
        no_friend: bool,
        face: Option<Direction>,
    },
    Turn {
        dir: Option<Direction>,
    },
    Gather {
        minutes: f64,
        state: super::band::Gathering,
    },
    Part {
        started: bool,
    },
    WalkToGround {
        started: bool,
    },
    Shop {
        errands: Vec<Errand>,
        state: Shopping,
    },
    Bank {
        ask: bool,
        state: Banking,
    },
    Sail {
        state: Sailing,
    },
    Idle {
        min: f64,
        max: f64,
        until: Option<f64>,
        next_turn: f64,
    },
    Offline {
        min: f64,
        max: f64,
    },
    Sleep,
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
        /// The monster being fought, the least health it was seen with, and since when.
        progress: (u32, u8, f64),
        moving_on: MovingOn,
    },
}

pub struct Node {
    label: String,
    kind: Kind,
    chance: Option<f64>,
    cooldown: Option<f64>,
    longer_for: Option<Input>,
    ready_at: f64,
    /// Between the tick that started this step and the one that ended it.
    active: bool,
}

/// A hunting place that a bot leaves to a real player.
#[derive(Clone, Debug, PartialEq)]
pub struct MakesRoom {
    pub player: String,
    pub center: Position,
    /// So far from the middle it still counts as there.
    pub radius: u32,
}

impl MakesRoom {
    pub fn is_out(&self, here: Position) -> bool {
        here.z != self.center.z || here.distance(self.center) > self.radius
    }
}

/// A hunter whose ground has gone quiet: the grounds it has left on this trip,
/// and how many times it has set out for the next one, while it is on the way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MovingOn {
    left: Vec<usize>,
    walks: Option<u32>,
    /// When it last had something to fight or to take, on this trip.
    fought_at: Option<f64>,
    /// When the hunt began.
    began: Option<f64>,
    /// Since when it has had somebody in sight whom it will not hunt beside.
    beside: Option<f64>,
    /// Since when a real player has been in sight on this ground, and to whom it has
    /// made up its mind to leave it.
    real_since: Option<f64>,
    gives_way_to: Option<String>,
    gives_way_since: Option<f64>,
    /// Since when it has been catching its breath, with nothing at it.
    rests: Option<f64>,
}

impl MovingOn {
    /// The hunt is over: says so, with the reason, for the log.
    fn over(&mut self, why: &str, ctx: &mut Ctx) {
        let minutes = self.began.map_or(0.0, |began| (ctx.now - began) / 60.0);
        ctx.people.tell(format!("ends the hunt after {minutes:.0} minutes: {why}"), ctx.now);
        *self = MovingOn::default();
    }
}

/// Somebody close by whom the bot holds a grudge against. Those who push in on
/// others do not mind.
fn no_company_for_it(ctx: &Ctx, here: Position) -> Option<String> {
    let near = |c: &&crate::world::Creature| {
        c.kind == CreatureKind::Player && c.pos.z == here.z && c.pos.distance(here) <= BESIDE_TILES
    };
    let mut players = ctx.world.visible_creatures().filter(near).filter(|c| c.id != ctx.world.player_id);
    let rival = players.find(|c| !ctx.hunter.pushy && ctx.people.tie(&c.name).grudge());
    rival.map(|c| c.name.clone())
}

/// The real players in sight on this floor that it gives way to: name and place.
fn real_players(ctx: &Ctx, here: Position) -> Vec<(String, Position)> {
    if ctx.gives_way.is_none() {
        return Vec::new();
    }
    let others = ctx.world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.pos.z == here.z);
    let real = others.filter(|c| c.id != ctx.world.player_id && !(ctx.is_bot)(&c.name));
    real.map(|c| (c.name.clone(), c.pos)).collect()
}

/// Whether one of the bots has found a real player hunting there lately.
fn is_left_to_players(ctx: &Ctx, ground: &crate::knowledge::Ground) -> bool {
    ctx.gives_way.is_some() && ctx.claims.borrow().is_left_to_players(ground.center, ground.radius)
}

/// The grounds that bots it holds a grudge against are on, or on their way to.
fn grounds_of_rivals(ctx: &Ctx) -> Vec<usize> {
    if ctx.hunter.pushy {
        return Vec::new();
    }
    let rivals = ctx.bands.borrow().called(ctx.owner, |name| ctx.people.tie(name).grudge());
    let claims = ctx.claims.borrow();
    let taken: Vec<Position> = rivals.into_iter().filter_map(|id| claims.held_by(id)).collect();
    let grounds = ctx.knowledge.grounds.iter().enumerate();
    grounds.filter(|(_, ground)| taken.contains(&ground.center)).map(|(i, _)| i).collect()
}

/// The server's sign for "was in a fight a moment ago": the crossed swords.
pub const IN_A_FIGHT: Condition = Condition::InAFight;

/// How far a bot goes for something on the floor: out hunting, and standing about.
const FIND_TILES_HUNTING: u32 = 6;
const FIND_TILES_IDLE: u32 = 3;

/// How often someone standing idle may turn to look another way: seconds.
const FIDGET_SECONDS: (f64, f64) = (40.0, 170.0);

/// The side of a personality a step's time grows with, 0 to 1.
fn side_of(side: Input, personality: &Personality) -> f64 {
    match side {
        Input::Brave => personality.brave,
        Input::Greedy => personality.greedy,
        Input::Social => personality.social,
        Input::Lazy => personality.lazy,
        Input::Patient => personality.patient,
        _ => 0.5,
    }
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
        let (chance, cooldown, longer_for) = (None, None, None);
        Node { label: plan.to_string(), kind, chance, cooldown, longer_for, ready_at: f64::NEG_INFINITY, active: false }
    }

    fn from_step(behavior: &Behavior, step: &StepDef) -> Node {
        let mut node = match &step.action {
            Action::Plan { name } => Node::build(behavior, name),
            Action::Wait { min, max } => Node::leaf("wait", Kind::Wait { min: *min, max: *max, until: None }),
            Action::Say { lines } => Node::leaf("say", Kind::Say { lines: lines.clone(), queued: false }),
            Action::WalkTo { place, near } => Node::leaf(
                &place.label(),
                Kind::WalkTo {
                    place: *place,
                    near: *near,
                    started: false,
                    to_a_friend: false,
                    no_friend: false,
                    face: None,
                },
            ),
            Action::Turn { dir } => Node::leaf("turn", Kind::Turn { dir: *dir }),
            Action::Shop { errands } => {
                Node::leaf("shop", Kind::Shop { errands: errands.clone(), state: Shopping::default() })
            }
            Action::Bank { ask } => Node::leaf("bank", Kind::Bank { ask: *ask, state: Banking::default() }),
            Action::Sail => Node::leaf("sail", Kind::Sail { state: Sailing::default() }),
            Action::Idle { min, max } => {
                Node::leaf("idle", Kind::Idle { min: *min, max: *max, until: None, next_turn: 0.0 })
            }
            Action::Sleep => Node::leaf("sleep", Kind::Sleep),
            Action::Offline { min, max } => Node::leaf("log off", Kind::Offline { min: *min, max: *max }),
            Action::Gather { minutes } => {
                Node::leaf("gather", Kind::Gather { minutes: *minutes, state: Default::default() })
            }
            Action::Part => Node::leaf("home together", Kind::Part { started: false }),
            Action::WalkToGround => Node::leaf("walk to the hunting ground", Kind::WalkToGround { started: false }),
            Action::Hunt { min, max } => {
                let (until, quiet_since, given_up) = (None, None, Vec::new());
                let (failed, progress, moving_on) = ((0, 0), (0, 0, 0.0), MovingOn::default());
                let (min, max, next_look) = (*min, *max, 0.0);
                let kind =
                    Kind::Hunt { min, max, until, next_look, quiet_since, given_up, failed, progress, moving_on };
                Node::leaf("hunt", kind)
            }
        };
        node.chance = step.chance;
        node.cooldown = step.cooldown;
        node.longer_for = step.longer_for;
        node
    }

    fn leaf(label: &str, kind: Kind) -> Node {
        Node {
            label: label.to_string(),
            kind,
            chance: None,
            cooldown: None,
            longer_for: None,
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
        ctx.stretch = self.longer_for.map_or(1.0, |side| 0.6 + 0.8 * side_of(side, ctx.personality));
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
            Kind::Idle { min, max, until, next_turn } => {
                let end = *until.get_or_insert_with(|| {
                    *next_turn = ctx.now + ctx.rng.range(FIDGET_SECONDS.0, FIDGET_SECONDS.1);
                    ctx.now + ctx.rng.range(*min, *max) * ctx.stretch
                });
                if ctx.now >= end {
                    *until = None;
                    ctx.finds.forget_the_job();
                    return Status::Success;
                }
                // Something worth having lies a few steps away: fetch it, and back.
                if let Some(loot) = &ctx.pack_defs.loot {
                    let eyes = Eyes { world: ctx.world, knowledge: ctx.knowledge, loot, is_bot: ctx.is_bot };
                    let hold = ctx.reflexes.remedy_pending(ctx.now);
                    let busy = ctx.finds.tick(&eyes, FIND_TILES_IDLE, true, hold, ctx.mover, ctx.rng, ctx.now, ctx.out);
                    for (item, for_a_shop) in ctx.finds.taken() {
                        ctx.pack.shops.took_to_sell(item, for_a_shop);
                    }
                    if busy {
                        ctx.activity = format!("{} > picking something up", ctx.trail.join(" > "));
                        return Status::Running;
                    }
                }
                // Somebody at the keyboard after all: a look in another direction.
                if ctx.now >= *next_turn {
                    *next_turn = ctx.now + ctx.rng.range(FIDGET_SECONDS.0, FIDGET_SECONDS.1);
                    if ctx.rng.chance(0.5) {
                        ctx.out.push(Deed::Turn(*ctx.rng.pick(&Direction::CARDINAL).unwrap()));
                    }
                }
                Status::Running
            }
            Kind::Offline { min, max } => {
                // Nobody logs off in the middle of a fight, whoever started it:
                // the server would refuse, and it is no way to leave.
                if ctx.world.conditions.has(IN_A_FIGHT) {
                    return Status::Running;
                }
                if ctx.break_for.is_none() {
                    let away = ctx.rng.range(*min, *max) * 60.0 * ctx.stretch;
                    // Nobody comes back in the middle of the night only to go to bed.
                    let night = ctx.night.and_then(|night| night.left(ctx.clock + away));
                    *ctx.break_for = Some(away + night.unwrap_or(0.0));
                }
                Status::Running
            }
            Kind::Sleep => {
                if ctx.world.conditions.has(IN_A_FIGHT) || ctx.break_for.is_some() {
                    return Status::Running;
                }
                // The night may have ended on the way to bed.
                let Some(left) = ctx.night.and_then(|night| night.left(ctx.clock)) else { return Status::Success };
                *ctx.break_for = Some(left);
                Status::Running
            }
            Kind::Wait { min, max, until } => {
                let end = *until.get_or_insert_with(|| ctx.now + ctx.rng.range(*min, *max) * ctx.stretch);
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
            Kind::WalkTo { place, near, started, to_a_friend, no_friend, face } => {
                if !*started {
                    let around = Surroundings {
                        world: ctx.world,
                        knowledge: ctx.knowledge,
                        claims: ctx.claims,
                        owner: ctx.owner,
                    };
                    // Rather with a friend who stands about than anywhere else.
                    let chance = ctx.people.stands_with_friends() * (0.4 + 1.2 * ctx.personality.social);
                    let friend = (*place == Place::Hangout && !*no_friend && ctx.rng.chance(chance.min(1.0)))
                        .then(|| {
                            let mut idle = ctx.bands.borrow().idle_mates(ctx.owner);
                            idle.retain(|(_, mate)| ctx.people.tie(&mate.name).good());
                            let here = ctx.world.pos?;
                            idle.into_iter().map(|(_, mate)| mate).min_by_key(|mate| mate.at.distance(here))
                        })
                        .flatten();
                    let beside = friend.and_then(|friend| {
                        let found = super::pieces::beside(&around, friend.at, ctx.rng)?;
                        ctx.people.tell(format!("goes and stands with {}", friend.name), ctx.now);
                        Some(found)
                    });
                    *to_a_friend = beside.is_some();
                    let Some(found) = beside.or_else(|| place.find(&around, ctx.rng)) else {
                        return Status::Failure;
                    };
                    ctx.mover.go(found.pos, *near, ctx.now);
                    *face = found.face;
                    *started = true;
                }
                match ctx.mover.state() {
                    MoveState::Moving => Status::Running,
                    MoveState::Arrived(dest) => {
                        (*started, *no_friend) = (false, false);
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
                            ctx.out.push(Deed::Turn(dir));
                            ctx.acted = true;
                        }
                        Status::Success
                    }
                    MoveState::Idle | MoveState::Failed(_) => {
                        *started = false;
                        // Somebody else was quicker, or the friend is out of reach.
                        if std::mem::take(to_a_friend) {
                            *no_friend = true;
                            return Status::Running;
                        }
                        *no_friend = false;
                        Status::Failure
                    }
                }
            }
            Kind::Turn { dir } => {
                let dir = dir.unwrap_or_else(|| *ctx.rng.pick(&Direction::CARDINAL).unwrap());
                ctx.out.push(Deed::Turn(dir));
                ctx.acted = true;
                Status::Success
            }
            Kind::Shop { errands, state } => state.tick(errands, ctx),
            Kind::Bank { ask, state } => state.tick(*ask, ctx),
            Kind::Sail { state } => state.tick(ctx),
            Kind::Gather { minutes, state } => super::band::gather(state, *minutes, ctx),
            Kind::Part { started } => super::band::part(started, ctx),
            Kind::WalkToGround { started } => {
                let Some(here) = ctx.world.pos else { return Status::Failure };
                if *ctx.trip_over {
                    return Status::Success;
                }
                if !*started {
                    // The ground is chosen once for the trip: an interruption on the
                    // way does not change the bot's mind.
                    if ctx.trip.is_none() {
                        let rivals = grounds_of_rivals(ctx);
                        let claims = ctx.claims.borrow();
                        *ctx.daring = hunting::goes_crazy(&ctx.hunter, ctx.rng);
                        if *ctx.daring {
                            let crazy = Hunter { daring: true, ..ctx.hunter };
                            *ctx.trip =
                                hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &crazy, ctx.rng, &rivals);
                            match ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i)) {
                                Some(ground) => {
                                    let what = ground.describe();
                                    let told = format!("sets out for something far too strong: {what}");
                                    ctx.people.tell_for_good(told, ctx.now);
                                }
                                None => *ctx.daring = false,
                            }
                        }
                        let mut pick = |not: &[usize]| {
                            hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &ctx.hunter, ctx.rng, not)
                        };
                        // With nowhere else to go it goes there after all, and
                        // turns round if it does meet them.
                        if ctx.trip.is_none() {
                            let elsewhere = pick(&rivals);
                            let there = if elsewhere.is_none() && !rivals.is_empty() { pick(&[]) } else { None };
                            *ctx.trip = elsewhere.or(there);
                        }
                    }
                    let Some(ground) = ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i)) else {
                        return Status::Failure;
                    };
                    ctx.claims.borrow_mut().claim(ground.center, ctx.owner, CLAIM_HOLD);
                    ctx.mover.go(ground.center, ground.radius.min(3) + 1, ctx.now);
                    *started = true;
                }
                // Meanwhile a real player has been found there, or the bot has lost those
                // it would need for it: somewhere else, then. A crazy trip stays one.
                let ground = ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i));
                let lost_heart = |g| ctx.hunter.courage.is_some() && !hunting::suits(g, &ctx.hunter);
                if ground.is_some_and(|g| is_left_to_players(ctx, g) || lost_heart(g)) {
                    ctx.mover.stop();
                    *started = false;
                    let claims = ctx.claims.borrow();
                    *ctx.trip = hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &ctx.hunter, ctx.rng, &[]);
                    return if ctx.trip.is_some() { Status::Running } else { Status::Failure };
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
            Kind::Hunt { min, max, until, next_look, quiet_since, given_up, failed, progress, moving_on } => {
                if *ctx.trip_over {
                    if moving_on.began.is_some() {
                        moving_on.over("called home", ctx);
                    }
                    return Status::Success;
                }
                if moving_on.began.is_none() {
                    moving_on.began = Some(ctx.now);
                    for (_, name) in ctx.bands.borrow().members(ctx.owner) {
                        ctx.people.hunts_with(&name, ctx.now);
                    }
                }
                // The last arrow is shot: the hunt is over, whatever the clock says.
                // So it is for one left with its fists, or its last spear, where
                // fists will not do, and for one whose wand has drunk its mana.
                let armed = ctx.pack.kit(ctx.world, ctx.knowledge).armed;
                let ground = ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i));
                // Or for one whose company has gone, where it is not up to it alone.
                let may_change = ctx.hunter.bare_handed || ctx.hunter.courage.is_some();
                let beyond_it = may_change && ground.is_some_and(|g| !hunting::suits(g, &ctx.hunter));
                if armed == Armed::Empty || beyond_it || ctx.hunter.spent {
                    let why = match (beyond_it, ctx.hunter.spent) {
                        (true, _) if !ctx.hunter.bare_handed => "not up to this place any more",
                        (true, _) if armed == Armed::Ready => "little left to throw",
                        (true, _) => "nothing to fight with",
                        (false, true) => "out of mana",
                        (false, false) => "nothing left to shoot",
                    };
                    let stats = &ctx.world.stats;
                    let mana = format!(" ({} of {})", stats.mana, stats.max_mana);
                    moving_on.over(&format!("{why}{}", if ctx.hunter.spent { &mana } else { "" }), ctx);
                    (*until, *quiet_since) = (None, None);
                    ctx.fights = false;
                    *ctx.trip_over = true;
                    return Status::Success;
                }
                let (Some(here), Some(ground)) = (ctx.world.pos, ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i)))
                else {
                    return Status::Failure;
                };
                ctx.fights = true;
                ctx.pack.watch(ctx.world, ctx.knowledge, ctx.reflexes.target(), ctx.now);
                let real = real_players(ctx, here);
                let theirs: Vec<Position> = real.iter().map(|(_, at)| *at).collect();
                if ctx.temper.steals
                    && real.is_empty()
                    && ctx.pack.spy(ctx.world, ctx.knowledge, ctx.reflexes.target(), ctx.now) > 0
                {
                    ctx.people.tell("has an eye on a body that is not their own".into(), ctx.now);
                }
                if !real.is_empty() {
                    ctx.pack.look_away();
                }
                let end = *until.get_or_insert_with(|| ctx.now + ctx.rng.range(*min, *max) * 60.0 * ctx.stretch);
                let around =
                    Surroundings { world: ctx.world, knowledge: ctx.knowledge, claims: ctx.claims, owner: ctx.owner };
                // What it is fighting; else what is at it; else, while there is time,
                // the nearest thing worth going for.
                given_up.retain(|(_, until)| *until > ctx.now);
                let skip: Vec<u32> = given_up.iter().map(|(id, _)| *id).collect();
                // The walk to the one it was after keeps coming to nothing (once or
                // twice, something was only in the way): not that one, then.
                if let (Some(id), MoveState::Failed(_)) = (ctx.reflexes.target(), ctx.mover.state()) {
                    let near = ctx.reflexes.keeps();
                    let next_to_it = ctx.world.creatures.get(&id).is_some_and(|c| c.pos.distance(here) <= near);
                    *failed =
                        if failed.0 == id && !next_to_it { (id, failed.1 + 1) } else { (id, u32::from(!next_to_it)) };
                    ctx.mover.stop();
                    if failed.1 >= WALKS_TO_GIVE_UP && !skip.contains(&id) {
                        given_up.push((id, ctx.now + GIVEN_UP_SECONDS));
                        ctx.reflexes.disengage(ctx.out);
                        return Status::Running;
                    }
                }
                // A fight that gets nowhere: the monster cannot be hurt, or keeps away.
                if let Some(id) = ctx.reflexes.target() {
                    let health = ctx.world.creatures.get(&id).map_or(0, |c| c.health_percent);
                    if progress.0 != id || health < progress.1 {
                        *progress = (id, health, ctx.now);
                    } else if ctx.now - progress.2 > STALE_FIGHT_SECONDS && !skip.contains(&id) {
                        given_up.push((id, ctx.now + GIVEN_UP_SECONDS));
                        ctx.reflexes.disengage(ctx.out);
                        ctx.mover.stop();
                        return Status::Running;
                    }
                }
                // Hurt, it finishes what it is in and starts nothing new.
                let health = reflexes::health_share(ctx.world);
                let hurt = health < HURT_SHARE;
                // Where it can come to that every time, it waits for its health.
                let waits = ctx.hunter.courage.is_some() && ctx.hunter.level > 0;
                let attacking = ctx.reflexes.monsters_attacking(ctx.reflex_defs, ctx.world, ctx.now);
                let bitten = !attacking.is_empty();
                moving_on.rests = match moving_on.rests {
                    None => (hurt && waits).then_some(ctx.now),
                    Some(_) if health >= RESTED_SHARE => None,
                    Some(_) if bitten || ctx.reflexes.target().is_some() => Some(ctx.now),
                    since => since,
                };
                let overtime = ctx.now >= end + OVERTIME_SECONDS;
                let stays = moving_on.rests.is_none() && moving_on.gives_way_to.is_none();
                let looking = ctx.now < end && !hurt && stays;
                let fears = ctx.mover.fears().to_vec();
                // What it is fighting and what is at it come first; then the bodies;
                // then, while there is time, the next one.
                let (mut busy_with, mut picking) = (None, false);
                let at_it = [ctx.reflexes.target(), attacking.iter().copied().find(|id| !skip.contains(id))];
                for id in at_it.into_iter().flatten().filter(|_| !overtime) {
                    busy_with = busy_with.or_else(|| ctx.reflexes.engage(id, &around, ctx.mover, ctx.now, ctx.out));
                }
                // Between two blows a hand is free for a body that lies right there.
                if let (Some(_), Some(loot), false) = (&busy_with, &ctx.pack_defs.loot, hurt || overtime) {
                    let (world, knowledge) = (ctx.world, ctx.knowledge);
                    let hold = ctx.reflexes.remedy_pending(ctx.now);
                    ctx.pack.loot_in_reach(loot, world, knowledge, ctx.mover, ctx.rng, hold, ctx.now, ctx.out);
                }
                // A fight it picked with a player does not go on for ever.
                let picked = ctx.people.seconds_since_pick(ctx.now).filter(|_| {
                    let target = ctx.reflexes.target().and_then(|id| ctx.world.creatures.get(&id));
                    target.is_some_and(|c| c.kind == CreatureKind::Player)
                });
                if picked.is_some_and(|since| since > PICKED_FIGHT_SECONDS) {
                    ctx.reflexes.stand_down(ctx.mover, ctx.out);
                    busy_with = None;
                }
                // Somebody nearby is in trouble with a monster: those who help, help.
                let aid = super::rescue::Eye {
                    around,
                    hunter: &ctx.hunter,
                    fears: &fears,
                    given_up: &skip,
                    strangers: Some(ctx.temper.helps),
                    potions: ctx.reflex_defs.heal.as_ref().map_or(&[], |heal| heal.potions.as_slice()),
                    carried: ctx.pack.carried(ctx.world),
                    heal_below: ctx.company.heal_below,
                    now: ctx.now,
                };
                if !ctx.reflexes.remedy_pending(ctx.now) {
                    ctx.rescuer.heal(&aid, ctx.people, ctx.out);
                }
                if let (None, true, false) = (&busy_with, looking, hurt) {
                    let (people, rescuer) = (&mut *ctx.people, &mut *ctx.rescuer);
                    busy_with = rescuer.tick(&aid, people, ctx.reflexes, ctx.mover, ctx.rng, ctx.out);
                }
                // Beside somebody it holds a grudge against it does not hunt.
                let rival = no_company_for_it(ctx, here);
                moving_on.beside = rival.as_ref().map(|_| moving_on.beside.unwrap_or(ctx.now));
                let leaves = rival.filter(|_| moving_on.beside.is_some_and(|since| ctx.now - since > BESIDE_SECONDS));
                // Real players come first: where one hunts it does not. Once it has made up
                // its mind it goes, whatever else happens first.
                let around_it =
                    here.z == ground.center.z && here.distance(ground.center) <= ground.radius + AROUND_TILES;
                let on_it = |at: Position| at.distance(ground.center) <= ground.radius + AROUND_TILES;
                let beside = real.iter().find(|(_, at)| moving_on.walks.is_none() && around_it && on_it(*at));
                moving_on.real_since = beside.map(|_| moving_on.real_since.unwrap_or(ctx.now));
                let since = moving_on.real_since.map_or(0.0, |since| ctx.now - since);
                if let (Some(way), Some((name, _))) = (ctx.gives_way.filter(|way| since > way.after_seconds), beside) {
                    let hold = std::time::Duration::from_secs_f64(way.stay_away_minutes * 60.0);
                    ctx.claims.borrow_mut().leave_to_players(ground.center, hold);
                    moving_on.gives_way_to.get_or_insert_with(|| name.clone());
                } else if is_left_to_players(ctx, ground) {
                    moving_on.gives_way_to.get_or_insert_with(|| "a real player".to_string());
                }
                let gives_way = moving_on.gives_way_to.is_some();
                if !gives_way {
                    moving_on.gives_way_since = None;
                } else if ctx.now - *moving_on.gives_way_since.get_or_insert(ctx.now) > LEAVES_SECONDS && around_it {
                    // Where the next one always comes before the last is dead, there would
                    // never be a moment to go.
                    let player = moving_on.gives_way_to.clone().unwrap_or_default();
                    let radius = ground.radius + AROUND_TILES;
                    *ctx.makes_room = Some(MakesRoom { player, center: ground.center, radius });
                }
                let leaves = moving_on.gives_way_to.clone().or(leaves);
                if let (None, Some(loot), false) = (&busy_with, &ctx.pack_defs.loot, overtime) {
                    let (world, knowledge) = (ctx.world, ctx.knowledge);
                    // The hands wait while a remedy waits for the server's answer.
                    let hold = ctx.reflexes.remedy_pending(ctx.now);
                    if ctx.pack.loot(loot, world, knowledge, ctx.mover, ctx.rng, hold, ctx.now, ctx.out) {
                        busy_with = Some("looting".to_string());
                    }
                }
                // Something worth having lies about, and nothing is at the bot.
                if let (None, Some(loot), false) = (&busy_with, &ctx.pack_defs.loot, overtime || gives_way) {
                    let eyes = Eyes { world: ctx.world, knowledge: ctx.knowledge, loot, is_bot: ctx.is_bot };
                    let hold = ctx.reflexes.remedy_pending(ctx.now);
                    let (reach, back) = (FIND_TILES_HUNTING, false);
                    if ctx.finds.tick(&eyes, reach, back, hold, ctx.mover, ctx.rng, ctx.now, ctx.out) {
                        busy_with = Some("picking something up".to_string());
                        picking = true;
                    }
                    for (item, for_a_shop) in ctx.finds.taken() {
                        ctx.pack.shops.took_to_sell(item, for_a_shop);
                    }
                }
                if let (None, true, None) = (&busy_with, looking, &leaves) {
                    let prey = hunting::prey(ctx.world, ground, here, &skip, &fears, ctx.hunter.pushy, &theirs);
                    busy_with = prey.and_then(|id| ctx.reflexes.engage(id, &around, ctx.mover, ctx.now, ctx.out));
                }
                // The rare one that picks fights: somebody alone, now and then.
                // Not while the server has it marked for the last one: that way lies
                // the red skull.
                let marked = ctx.world.creatures.get(&ctx.world.player_id).is_some_and(|me| me.skull != Skull::None);
                let since = ctx.people.seconds_since_pick(ctx.now);
                let rested = !marked && since.is_none_or(|since| since > PICK_A_FIGHT_AGAIN_SECONDS);
                if let (None, true, false, true, true) = (&busy_with, looking, hurt, ctx.temper.attacks, rested) {
                    // Not even one of those goes for a friend.
                    let fair_game = |name: &str| (ctx.fair_game)(name) && !ctx.people.tie(name).good();
                    if let Some(id) = hunting::victim(ctx.world, ctx.knowledge, here, fair_game) {
                        let name = ctx.reflexes.engage(id, &around, ctx.mover, ctx.now, ctx.out);
                        busy_with = name.map(|name| format!("attacking {name}"));
                        // Only an attack that was really asked for counts as one.
                        let asked = ctx.reflexes.target() == Some(id);
                        if let (Some(doing), Some(victim), true) = (&busy_with, ctx.world.creatures.get(&id), asked) {
                            ctx.people.picks_on(&victim.name, ctx.now);
                            ctx.people.tell_for_good(format!("picks a fight: {doing}"), ctx.now);
                        }
                    }
                }
                // What was just gone for may be dead before the next look.
                ctx.pack.watch(ctx.world, ctx.knowledge, ctx.reflexes.target(), ctx.now);
                let fought_at = *moving_on.fought_at.get_or_insert(ctx.now);
                if let Some(what) = busy_with {
                    // Something picked up is no sign of life on the ground.
                    if !picking {
                        *quiet_since = None;
                        moving_on.fought_at = Some(ctx.now);
                    }
                    ctx.activity = format!("{} > {}", ctx.trail.join(" > "), what);
                    return Status::Running;
                }
                let quiet = *quiet_since.get_or_insert(ctx.now);
                // Time is up, or it is hurt, or there has been nothing to fight
                // anywhere for so long that the day is better spent in town.
                let mut home = if ctx.now >= end {
                    Some("time to go")
                } else if (hurt && !waits) || moving_on.rests.is_some_and(|since| ctx.now - since > REST_SECONDS) {
                    Some("hurt")
                } else if ctx.now - fought_at > BARREN_SECONDS {
                    Some("nothing to hunt anywhere")
                } else {
                    None
                };
                if home.is_none() && leaves.is_none() && moving_on.rests.is_some() && (real.is_empty() || bitten) {
                    // Something it cannot get at bites it: no place to rest.
                    let walks = *ctx.mover.state() == MoveState::Moving;
                    match ctx.knowledge.home(here).filter(|_| bitten) {
                        Some(temple) if !walks => ctx.mover.go(temple, 5, ctx.now),
                        None if walks => ctx.mover.stop(),
                        _ => {}
                    }
                    *quiet_since = Some(ctx.now);
                    moving_on.fought_at = Some(ctx.now);
                    ctx.activity = format!("{} > catching its breath", ctx.trail.join(" > "));
                    return Status::Running;
                }
                // On the way to another ground: there, or still walking, or no way.
                if let (Some(walks), None, None) = (moving_on.walks, home, &leaves) {
                    if here.z == ground.center.z && here.distance(ground.center) <= ground.radius + 2 {
                        moving_on.walks = None;
                        *quiet_since = Some(ctx.now);
                    } else if *ctx.mover.state() == MoveState::Moving {
                        ctx.activity = format!("{} > moving on to another ground", ctx.trail.join(" > "));
                    } else if !matches!(ctx.mover.state(), MoveState::Failed(_)) {
                        // Something on the way had to be fought or picked up: on with the walk.
                        ctx.mover.go(ground.center, ground.radius.min(3) + 1, ctx.now);
                    } else if walks < WALKS_TO_GIVE_UP {
                        ctx.mover.go(ground.center, ground.radius.min(3) + 1, ctx.now);
                        moving_on.walks = Some(walks + 1);
                    } else {
                        home = Some("no way to the next ground");
                    }
                    if home.is_none() {
                        return Status::Running;
                    }
                }
                // Nothing left to fight here: on to another ground while there is
                // time for one, and home when there is none.
                if home.is_none() && (leaves.is_some() || ctx.now - quiet > QUIET_SECONDS) {
                    if let Some(rival) = &leaves {
                        if gives_way {
                            ctx.people.tell(format!("leaves the place to {rival}"), ctx.now);
                        } else {
                            ctx.people.tell_for_good(format!("does not hunt beside {rival}"), ctx.now);
                        }
                        (moving_on.beside, moving_on.real_since, moving_on.gives_way_to) = (None, None, None);
                    }
                    moving_on.left.extend(*ctx.trip);
                    moving_on.left.extend(grounds_of_rivals(ctx));
                    let time_left = end - ctx.now > MOVE_ON_SECONDS;
                    let mut choose = |left: &[usize]| {
                        let claims = ctx.claims.borrow();
                        hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &ctx.hunter, ctx.rng, left)
                    };
                    let mut next = time_left.then(|| choose(&moving_on.left)).flatten();
                    // Been everywhere: back to where it began, for what has grown
                    // back there meanwhile. With one ground only, it waits on it.
                    // (Unless somebody is on it whom it will not have beside it.)
                    if let (None, true, Some(current), None) = (next, time_left, *ctx.trip, &leaves) {
                        moving_on.left = vec![current];
                        next = choose(&moving_on.left);
                        if next.is_none() {
                            *quiet_since = Some(ctx.now);
                            return Status::Running;
                        }
                    }
                    match next.and_then(|i| Some((i, ctx.knowledge.grounds.get(i)?))) {
                        Some((i, next)) => {
                            *ctx.trip = Some(i);
                            ctx.claims.borrow_mut().claim(next.center, ctx.owner, CLAIM_HOLD);
                            ctx.mover.go(next.center, next.radius.min(3) + 1, ctx.now);
                            ctx.people.tell("moves on to another hunting ground".into(), ctx.now);
                            moving_on.walks = Some(1);
                            *quiet_since = None;
                            return Status::Running;
                        }
                        None if leaves.is_some() => {
                            // Not staying about either.
                            if let Some(temple) = ctx.knowledge.home(here) {
                                ctx.mover.go(temple, 5, ctx.now);
                            }
                            home = Some("no other ground to go to");
                        }
                        None => home = Some("this ground is empty and there is no time for another"),
                    }
                }
                if let Some(why) = home {
                    moving_on.over(why, ctx);
                    (*until, *quiet_since) = (None, None);
                    ctx.fights = false;
                    *ctx.trip_over = true;
                    return Status::Success;
                }
                // Nothing in sight: have a look elsewhere on the ground.
                if *ctx.mover.state() != MoveState::Moving && ctx.now >= *next_look {
                    // Somewhere on the ground that is not a long way round: the
                    // other bank of a river is no place to have a look at.
                    let spot = (0..5).find_map(|_| {
                        let spot = ctx.knowledge.roam_point(ground.center, ground.radius + 3, ctx.rng)?;
                        if hunting::feared(&fears, spot) {
                            return None;
                        }
                        let way = ctx.knowledge.route_fearing(here, spot, 1, 0, &fears)?;
                        let short = way.len() <= 2 * here.distance(spot) as usize + 10;
                        (short && !way.iter().any(|p| hunting::feared(&fears, *p))).then_some(spot)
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
            Kind::Wait { until, .. } | Kind::Idle { until, .. } => *until = None,
            Kind::Offline { .. } | Kind::Sleep => {}
            Kind::Say { queued, .. } => {
                if *queued {
                    voice.cancel_queued();
                }
                *queued = false;
            }
            Kind::WalkTo { started, no_friend, .. } => {
                if std::mem::take(started) {
                    mover.stop();
                }
                *no_friend = false;
            }
            Kind::Turn { .. } => {}
            Kind::Gather { state, .. } => {
                if state.under_way() {
                    // A question that is no longer meant is not asked.
                    voice.cancel_queued();
                    mover.stop();
                }
                *state = Default::default();
            }
            Kind::WalkToGround { started } | Kind::Part { started } => {
                if *started {
                    mover.stop();
                }
                *started = false;
            }
            Kind::Shop { state, .. } => {
                if state.started() {
                    mover.stop();
                }
                *state = Shopping::default();
            }
            Kind::Bank { state, .. } => {
                if state.started() {
                    mover.stop();
                }
                *state = Banking::default();
            }
            Kind::Sail { state } => {
                if state.started() {
                    mover.stop();
                }
                *state = Sailing::default();
            }
            Kind::Hunt { until, quiet_since, given_up, failed, progress, moving_on, .. } => {
                *moving_on = MovingOn::default();
                if until.is_some() {
                    mover.stop();
                }
                (*until, *quiet_since, *failed, *progress) = (None, None, (0, 0), (0, 0, 0.0));
                given_up.clear();
            }
        }
    }
}
