//! Plans at run time: a behavior tree built from the data files. Every leaf does one
//! small thing, takes as many ticks as it needs, and can be abandoned at any tick.

use super::banking::Banking;
use super::data::{Action, Behavior, PlanKind, StepDef};
use super::finds::{Eyes, Finds};
use super::hunting::{self, Hunter};
use super::pace::Sight;
use super::pack::{Armed, Look, Pack, PackDefs};
use super::pieces::{Input, Place, Surroundings, CLAIM_HOLD};
use super::reflexes::{self, ReflexDefs, Reflexes};
use super::shopping::{Errand, Shopping};
use super::temperament::{People, Temperament};
use super::travel::{Journey, Sailing};
use super::{duel, needs, Brain, Fact, Fight, Hunt, Nearby, AFTER_A_FLIGHT_SECONDS};
use crate::api::stories::{Story, Topic};
use crate::config::Personality;
use crate::knowledge::{Claims, Knowledge};
use crate::mover::{MoveState, Mover, WalkFailure};
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Creature, World};
use ot_game::deed::Speech;
use ot_game::Deed;
use ot_game::{Condition, CreatureKind, Direction, Position, Skull};
use std::cell::RefCell;

/// What stopped the step. The activity a bot describes can contain names
/// and may still be about an earlier step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Reason {
    Walk(WalkFailure),
    WalkInterrupted,
    NoDestination,
    LeftDestination,
    NoGround,
    NoPosition,
    NoPassage,
    NoBoat,
    CannotSpeak,
    NoAlternative,
    ErrandStalled,
    FightStalled,
    EscapeStalled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Success,
    Failure(Reason),
    /// The step was not tried: it is cooling down or lost its roll. A sequence moves
    /// on as if it had succeeded; a `first_of` looks at its next step.
    Skipped,
}

fn walk_failed(mover: &Mover) -> Status {
    Status::Failure(match mover.state() {
        MoveState::Failed(why) => Reason::Walk(*why),
        _ => Reason::WalkInterrupted,
    })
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
    pub waiting_for_band: bool,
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
    /// Where it had to run lately, and until when it rather hunts elsewhere.
    pub ran_from: &'a mut Vec<(Position, f64)>,
    pub reflexes: &'a mut Reflexes,
    pub quarrels: &'a mut super::quarrel::Quarrels,
    /// A real player is in sight on the beginners' island.
    pub beginner: bool,
    /// Whether the bot may begin a fight with a player at all just now.
    pub begins: bool,
    /// It has drunk its last potion, has no mana for a spell either, and is hurt.
    pub bare: bool,
    /// Players a killer believes it can beat.
    pub easy: &'a [u32],
    pub prowl: &'a mut super::prowl::Prowl,
    /// Whether it keeps out of sight, with the mark of a fight on it.
    pub hides: bool,
    pub rescuer: &'a mut super::rescue::Rescuer,
    pub reflex_defs: &'a ReflexDefs,
    pub pack: &'a mut Pack,
    pub pack_defs: &'a PackDefs,
    pub hunter: Hunter,
    pub hunt_memory: Option<hunting::MemoryDef>,
    /// The hunting ground of this trip: its place in `knowledge.grounds`.
    pub trip: &'a mut Option<usize>,
    /// The hunting of this trip is done: what is left is the way home. A plan that
    /// starts over (a bite on the road does that) does not go hunting again.
    pub trip_over: &'a mut bool,
    /// How much of the time it meant to hunt it really hunted, from 0 to 1.
    pub hunted: &'a mut f64,
    /// Older villagers go out for only part of the usual time.
    pub hunt_pace: f64,
    /// This trip is a crazy one.
    pub daring: &'a mut bool,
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
    mood_fight: &'a mut Option<super::mood::Attempt>,
    peace_seconds: u64,
    /// Whether this player may be attacked on this turn.
    pub fair_game: &'a dyn Fn(&str, &People) -> bool,
    /// Set by the bank step while it runs.
    pub banking: bool,
    /// What it has seen lying on the floor.
    pub finds: &'a mut Finds,
    /// Whether a player of this name is one of the program's own bots.
    pub is_bot: &'a dyn Fn(&str) -> bool,
    /// Whether it must leave the bodies of others alone just now.
    pub hands_off: bool,
    /// Whether a thief takes from real players' kills too.
    pub steals_from_real: bool,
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
/// Whom it makes up its mind about: anybody it holds a grudge against this close by, for
/// this long, the patient for longer. Somebody only passing is let pass.
const BESIDE_TILES: u32 = 8;
const BESIDE_SECONDS: (f64, f64) = (4.0, 14.0);
/// Hurt on a hunt that is no walk in the park, a bot catches its breath until it has
/// this share of its health again, and goes home when that takes longer than this.
const RESTED_SHARE: f64 = 0.85;
const REST_SECONDS: f64 = 90.0;
/// This far outside a hunting ground a bot is still on it.
const AROUND_TILES: u32 = 8;
/// With less of the hunt left than this, an empty ground means going home.
const MOVE_ON_SECONDS: f64 = 300.0;
/// A monster the hunter found no way to is left alone for this long.
const GIVEN_UP_SECONDS: f64 = 60.0;
/// ... after this many walks towards it failed in a row.
const WALKS_TO_GIVE_UP: u32 = 4;
/// A monster that has lost no health for this long is not worth going on with:
/// it cannot be hurt, or it cannot be caught.
const STALE_FIGHT_SECONDS: f64 = 45.0;
/// How long to try to get within striking distance without getting any nearer.
const NO_CLOSER_SECONDS: f64 = 6.0;
/// Less when another monster is hitting the hunter and it could hit back.
const NO_CLOSER_WHEN_BITTEN_SECONDS: f64 = 2.0;
/// However the fight stands, this long after its time the hunter turns for home.
const OVERTIME_SECONDS: f64 = 90.0;
/// A fight picked with a player is broken off after this long, and the next
/// one is not picked before the second time has passed. Servers count the players killed
/// without a cause over a day, from the death of each, and the third may bring the red
/// skull. With more than half a day between them three do not fit into a day, unless the
/// other one hits back and the first fight goes on for an hour.
pub(super) const PICKED_FIGHT_SECONDS: f64 = 90.0;
pub const PICK_A_FIGHT_AGAIN_SECONDS: f64 = 12.5 * 3600.0;
// The first falls at the very end of its fight, the third in the first moment of its own.
const _: () = assert!(2.0 * PICK_A_FIGHT_AGAIN_SECONDS - PICKED_FIGHT_SECONDS > 24.0 * 3600.0);
/// Below this share of its health a hunter picks no new fight and heads home.
const HURT_SHARE: f64 = 0.5;
/// With nothing left to heal itself with it goes home below this already, and does not wait
/// to get better among the monsters.
pub const BARE_SHARE: f64 = 0.7;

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
    Depot,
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
        progress: FightProgress,
        moving_on: MovingOn,
    },
}

#[derive(Default)]
struct FightProgress {
    target: u32,
    /// The least health it was seen with, and since when.
    health: u8,
    unchanged_since: f64,
    /// While no blow can land, the nearest it has been and when it got that close.
    out_of_reach: Option<(u32, f64)>,
}

impl FightProgress {
    fn stale(&mut self, foe: &Creature, distance: u32, can_hit: bool, can_hit_back: bool, now: f64) -> bool {
        if self.target != foe.id || foe.health_percent < self.health {
            *self = Self { target: foe.id, health: foe.health_percent, unchanged_since: now, out_of_reach: None };
        }
        if now - self.unchanged_since > STALE_FIGHT_SECONDS {
            return true;
        }
        if can_hit || foe.kind != CreatureKind::Monster {
            self.out_of_reach = None;
            return false;
        }
        // A monster pacing behind a wall starts the walk anew each time, but gets
        // no nearer than it was before.
        let (nearest, since) = self.out_of_reach.get_or_insert((distance, now));
        if distance < *nearest {
            (*nearest, *since) = (distance, now);
        }
        let patience = if can_hit_back { NO_CLOSER_WHEN_BITTEN_SECONDS } else { NO_CLOSER_SECONDS };
        now - *since >= patience
    }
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
    /// Whom it holds a grudge against and has had beside it, and since when.
    beside: Option<(String, f64)>,
    own_fights: hunting::OwnFights,
    /// Which ground a real player has asked it to leave, and when: until it is gone.
    sent_away: Option<(usize, f64)>,
    /// Something stands in its way out: until then it fights.
    breaks_out: Option<f64>,
    /// Since when it has been catching its breath, with nothing at it.
    rests: Option<f64>,
}

impl MovingOn {
    /// The hunt is over: says so, with the reason, for the log. `until` is when it
    /// was to end.
    fn over(&mut self, why: &str, until: Option<f64>, ctx: &mut Ctx) {
        *ctx.hunted = share_hunted(self.began, until, ctx.now);
        let minutes = self.began.map_or(0.0, |began| (ctx.now - began) / 60.0);
        ctx.people.tell(Topic::Hunt.story(format!("ends the hunt after {minutes:.0} minutes: {why}")), ctx.now);
        ctx.quarrels.has_left(ctx.rng, ctx.now);
        *self = MovingOn::default();
    }
}

/// How much of the time from when it began to when it was to end is over at `now`.
fn share_hunted(began: Option<f64>, until: Option<f64>, now: f64) -> f64 {
    let times = began.zip(until).filter(|(began, until)| until > began);
    times.map_or(0.0, |(began, until)| ((now - began) / (until - began)).clamp(0.0, 1.0))
}

/// Somebody close by whom the bot holds a grudge against, and has not made up its mind
/// about yet: the one it is thinking about already, if they are still there. Those who
/// push in on others do not mind.
fn no_company_for_it(ctx: &Ctx, here: Position, already: Option<&str>) -> Option<String> {
    let near = |c: &&crate::world::Creature| {
        c.kind == CreatureKind::Player && c.pos.z == here.z && c.pos.distance(here) <= BESIDE_TILES
    };
    let players = ctx.world.visible_creatures().filter(near).filter(|c| c.id != ctx.world.player_id);
    // With one it has words with just now, it goes by how that ends.
    let open = |name: &str| ctx.quarrels.is_about(name, ctx.now);
    let rivals = players.filter(|c| !ctx.hunter.pushy && !open(&c.name) && ctx.people.tie(&c.name).grudge());
    rivals.map(|c| c.name.clone()).max_by_key(|name| already == Some(name.as_str()))
}

/// Only a public skull gives everyone the right to hit the bot.
pub fn open_to_attack(world: &World) -> bool {
    world.me().is_some_and(|me| matches!(me.skull, Skull::White | Skull::Red | Skull::Black))
}

/// A reason to avoid another fight, even for a private or unknown mark. Green just means party.
pub fn has_a_mark(skull: Skull) -> bool {
    !matches!(skull, Skull::None | Skull::Green)
}

/// Where the real players in sight on this floor are.
fn real_players(ctx: &Ctx, here: Position) -> Vec<Position> {
    let others = ctx.world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.pos.z == here.z);
    let real = others.filter(|c| c.id != ctx.world.player_id && !(ctx.is_bot)(&c.name));
    real.map(|c| c.pos).collect()
}

/// Whether a real player has asked the bot to leave the place this spot belongs to.
pub fn keeps_away_from(around: &Surroundings, at: Position) -> bool {
    keeps_away_but_for(None, around, at)
}

pub fn keeps_away_but_for(one: Option<Position>, around: &Surroundings, at: Position) -> bool {
    let claims = around.claims.borrow();
    let asked = |center: Position, tiles: u32| claims.keeps_away_but_for(one, center, tiles, around.owner);
    let mut grounds = around.knowledge.grounds.iter().filter(|ground| is_on(ground, at));
    asked(at, AROUND_TILES) || grounds.any(|ground| asked(ground.center, ground.radius))
}

/// Whether a real player has asked the bot to leave this hunting place.
fn was_asked_away(ctx: &Ctx, ground: &crate::knowledge::Ground) -> bool {
    ctx.claims.borrow().keeps_away_from(ground.center, ground.radius, ctx.owner)
}

/// Whether this is still on the hunting ground, or just beside it.
pub fn is_on(ground: &crate::knowledge::Ground, here: Position) -> bool {
    here.z == ground.center.z && here.distance(ground.center) <= ground.radius + AROUND_TILES
}

fn past(ctx: &Ctx) -> hunting::Past {
    let Some(def) = ctx.hunt_memory else { return hunting::Past::default() };
    let own = Hunter { level: u32::from(ctx.world.stats.level), brave: ctx.personality.brave, ..ctx.hunter };
    let mut past = hunting::Past::of(ctx.people.grounds(), def, &own, crate::wardrobe::today());
    for (center, since) in ctx.bands.borrow().shunned_by_the_others(ctx.owner) {
        past.avoid(center, since);
    }
    past.recent = ctx.people.recent_prey.clone();
    past
}

/// For the log: the hunting ground it has chosen, by its middle and what most lives there.
fn tell_the_ground(choice: &hunting::Choice, avoided: &[usize], ctx: &mut Ctx) {
    let ground = &ctx.knowledge.grounds[choice.index];
    let monster = ground.main_prey();
    let town = ctx.knowledge.area(ground.center);
    let why = choice.reason(avoided.contains(&choice.index));
    ctx.people.tell(Story::ground(ground.center, monster, town, why), ctx.now);
}

/// The grounds it would rather avoid: beside a rival, where it has just had to run,
/// or where its weapon does nothing to at least half the monsters. With nowhere else
/// to go it tries them after all if there is anything it can hurt.
fn weigh_grounds(ctx: &Ctx) -> (hunting::Past, Vec<usize>) {
    let mut past = past(ctx);
    let mut grounds = grounds_of_rivals(ctx);
    let the_others = ctx.bands.borrow().the_others_ran_from(ctx.owner);
    let ran_from = |ground: &crate::knowledge::Ground| {
        let near = |place: Position| {
            place.z == ground.center.z && place.distance(ground.center) <= ground.radius + hunting::NEXT_TO_TILES
        };
        let own = ctx.ran_from.iter().filter(|(_, until)| ctx.now < *until).map(|(place, _)| *place);
        own.chain(the_others.iter().copied()).any(near)
    };
    let known = |name: &str| ctx.reflexes.dull.does_nothing_to(ctx.world, name, ctx.now);
    for (i, ground) in ctx.knowledge.grounds.iter().enumerate() {
        let unhurt: u32 = ground.monsters.iter().filter(|(name, _)| known(name)).map(|(_, n)| n).sum();
        if unhurt > 0 {
            past.limit_prey(ground.center, ground.prey_where(|name| !known(name)));
        }
        if ran_from(ground) || (unhurt > 0 && unhurt >= ground.count().div_ceil(2)) {
            grounds.push(i);
        }
    }
    (past, grounds)
}

/// A hunt that has used up a mage's mana sooner than this counts against its ground.
const DRAINED_SOON_SECONDS: f64 = 600.0;

/// How long a bot tries to get out of the wild after a flight, before it goes on with
/// whatever comes to its mind there.
const GET_OUT_SECONDS: f64 = 300.0;

/// After a flight nobody settles down among monsters: it walks to safety first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WayOut {
    /// It is safe, or has tried for long enough.
    Over,
    /// On its way there.
    Walks,
    /// Here it would go.
    To(Position),
    /// Nowhere lets it in just now: its plans go on until one does.
    Shut,
}

/// How that stands, for a bot that needs to get out `since` then.
pub fn way_out(around: &Surroundings, mover: &mut Mover, since: f64, now: f64) -> WayOut {
    let is_safe = |pos: Position| around.knowledge.is_safe(pos);
    if around.world.pos.is_some_and(is_safe) || now - since > GET_OUT_SECONDS {
        return WayOut::Over;
    }
    // Towards a closed door it does not walk, not even when it is on its way already.
    if around.world.conditions.has(Condition::ProtectionZoneBlock) {
        return WayOut::Shut;
    }
    if *mover.state() == MoveState::Moving && mover.goal().is_some_and(is_safe) {
        return WayOut::Walks;
    }
    shelter(around, mover, now).map_or(WayOut::Shut, WayOut::To)
}

/// The grounds that bots it holds a grudge against are on, or on their way to.
fn grounds_of_rivals(ctx: &Ctx) -> Vec<usize> {
    if ctx.hunter.pushy {
        return Vec::new();
    }
    let bands = ctx.bands.borrow();
    let rivals = bands.called(ctx.owner, |name| ctx.people.tie(name).grudge());
    let claims = ctx.claims.borrow();
    // Whoever goes along with somebody is where that one hunts.
    let along = |id: u32| bands.goes_with(id).and_then(|(ground, _)| ground);
    let with: Vec<usize> = rivals.iter().filter_map(|id| along(*id)).collect();
    let taken: Vec<Position> = rivals.into_iter().filter_map(|id| claims.hunts_where(id)).collect();
    let grounds = ctx.knowledge.grounds.iter().enumerate();
    grounds.filter(|(i, ground)| with.contains(i) || taken.contains(&ground.center)).map(|(i, _)| i).collect()
}

/// So long it does not try again to get to a hunting ground it found no way to.
const NO_WAY_HOLD: std::time::Duration = std::time::Duration::from_secs(300);

/// So long it fights what stands in its way out of a place it was asked to leave,
/// before it tries to walk again.
const BREAK_OUT_SECONDS: f64 = 8.0;

/// The server's sign for "was in a fight a moment ago": the crossed swords.
pub const IN_A_FIGHT: Condition = Condition::InAFight;

/// Whether the server would refuse to let the bot out of the game. A fight counts
/// for a while after the last blow, and poison keeps it going for minutes; in a
/// protection zone none of it matters.
pub fn held_by_a_fight(world: &World, knowledge: &Knowledge) -> bool {
    world.conditions.has(IN_A_FIGHT) && !world.pos.is_some_and(|here| knowledge.is_safe(here))
}

/// Sees to it that the server lets the bot out, and tells whether it does by now: held
/// by a fight, it walks to where that does not matter, once it is not on its way
/// somewhere already.
pub fn may_leave(around: &Surroundings, mover: &mut Mover, now: f64) -> bool {
    if !held_by_a_fight(around.world, around.knowledge) {
        return settled(around.world, mover, now);
    }
    if *mover.state() != MoveState::Moving {
        if let Some(shelter) = shelter(around, mover, now) {
            mover.go(shelter, 0, now);
        }
    }
    false
}

/// In a protection zone with a fight that still counts, a bot stands before it asks to
/// go: not on through the zone and out at the other end.
pub fn settled(world: &World, mover: &mut Mover, now: f64) -> bool {
    if !world.conditions.has(IN_A_FIGHT) {
        return true;
    }
    mover.forget_failures();
    if *mover.state() == MoveState::Moving {
        mover.stop();
    }
    world.pos.is_some_and(|here| mover.stands(here, now))
}

/// The nearest free place in a protection zone, for this bot from now on. None if none
/// lets it in, or it has just tried them all.
pub fn shelter(around: &Surroundings, mover: &mut Mover, now: f64) -> Option<Position> {
    let Surroundings { world, knowledge, claims, owner } = *around;
    if world.conditions.has(Condition::ProtectionZoneBlock) || !mover.may_find_shelter(now) {
        return None;
    }
    let taken = |pos: Position| (world.sees(pos) && !world.standable(pos)) || !claims.borrow().is_free(pos, owner);
    // Not again where it just found no way to: rather another place altogether, or else
    // another tile, which may have a door of its own.
    let but_for = |tiles: u32| knowledge.shelter(world.pos?, |pos| taken(pos) || mover.failed_near(pos, tiles));
    let shelter = if mover.failed_often() { None } else { but_for(SAME_PLACE_TILES).or_else(|| but_for(0)) };
    match shelter {
        Some(shelter) => _ = claims.borrow_mut().claim(shelter, owner, CLAIM_HOLD),
        None => mover.no_shelter(now),
    }
    shelter
}

/// Places to stand this near each other are the same depot or temple.
const SAME_PLACE_TILES: u32 = 10;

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
            Action::Depot => Node::leaf("depot", Kind::Depot),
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
                let (failed, progress, moving_on) = ((0, 0), FightProgress::default(), MovingOn::default());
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
                        failed @ Status::Failure(_) => {
                            *at = 0;
                            return failed;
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
                let mut reason = Reason::NoAlternative;
                while *at < children.len() {
                    match children[*at].tick(ctx) {
                        Status::Failure(why) => {
                            reason = why;
                            *at += 1;
                        }
                        Status::Skipped => *at += 1,
                        Status::Running => return Status::Running,
                        Status::Success => {
                            *at = 0;
                            return Status::Success;
                        }
                    }
                }
                // Nothing could be done.
                *at = 0;
                Status::Failure(reason)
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
                    let (reach, back) = (FIND_TILES_IDLE, true);
                    let busy = ctx.finds.tick(&eyes, reach, back, hold, ctx.pack, ctx.mover, ctx.rng, ctx.now, ctx.out);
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
                let around =
                    Surroundings { world: ctx.world, knowledge: ctx.knowledge, claims: ctx.claims, owner: ctx.owner };
                if !may_leave(&around, ctx.mover, ctx.now) {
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
                let around =
                    Surroundings { world: ctx.world, knowledge: ctx.knowledge, claims: ctx.claims, owner: ctx.owner };
                if !may_leave(&around, ctx.mover, ctx.now) {
                    return Status::Running;
                }
                if ctx.break_for.is_some() {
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
                    let Some(line) = ctx.rng.pick(lines).cloned() else { return Status::Failure(Reason::CannotSpeak) };
                    if !ctx.voice.say(Speech::Say(line), ctx.now, ctx.rng) {
                        return Status::Failure(Reason::CannotSpeak);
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
                let around =
                    Surroundings { world: ctx.world, knowledge: ctx.knowledge, claims: ctx.claims, owner: ctx.owner };
                if !*started {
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
                        return Status::Failure(Reason::NoDestination);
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
                            return Status::Failure(Reason::LeftDestination);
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
                        let stays = |here| ctx.mover.occupied_beside(here) && around.claim_here(here);
                        if *place == Place::Hangout && ctx.world.pos.is_some_and(stays) {
                            *no_friend = false;
                            return Status::Success;
                        }
                        // Somebody else was quicker, or the friend is out of reach.
                        if std::mem::take(to_a_friend) {
                            *no_friend = true;
                            return Status::Running;
                        }
                        *no_friend = false;
                        walk_failed(ctx.mover)
                    }
                }
            }
            Kind::Turn { dir } => {
                let dir = dir.unwrap_or_else(|| *ctx.rng.pick(&Direction::CARDINAL).unwrap());
                ctx.out.push(Deed::Turn(dir));
                ctx.acted = true;
                Status::Success
            }
            Kind::Depot => super::depot::tick(ctx, false),
            Kind::Shop { errands, state } => state.tick(errands, ctx),
            Kind::Bank { ask, state } => state.tick(*ask, ctx),
            Kind::Sail { state } => state.tick(ctx),
            Kind::Gather { minutes, state } => super::band::gather(state, *minutes, ctx),
            Kind::Part { started } => super::band::part(started, ctx),
            Kind::WalkToGround { started } => {
                let Some(here) = ctx.world.pos else { return Status::Failure(Reason::NoPosition) };
                if *ctx.trip_over {
                    return Status::Success;
                }
                if !*started {
                    // The ground is chosen once for the trip: an interruption on the
                    // way does not change the bot's mind.
                    if ctx.trip.is_none() {
                        let (past, rivals) = weigh_grounds(ctx);
                        let claims = ctx.claims.borrow();
                        let mut choice = None;
                        *ctx.daring = hunting::goes_crazy(&ctx.hunter, ctx.rng);
                        if *ctx.daring {
                            let crazy = Hunter { daring: true, ..ctx.hunter };
                            choice =
                                hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &crazy, &past, ctx.rng, &rivals);
                            match &choice {
                                Some(choice) => {
                                    let what = ctx.knowledge.grounds[choice.index].describe();
                                    let told = format!("sets out for something far too strong: {what}");
                                    ctx.people.tell_for_good(told, ctx.now);
                                }
                                None => *ctx.daring = false,
                            }
                        }
                        let mut pick = |not: &[usize]| {
                            hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &ctx.hunter, &past, ctx.rng, not)
                        };
                        // With nowhere else to go it goes there after all, and
                        // turns round if it does meet them.
                        if choice.is_none() {
                            choice = pick(&rivals);
                            if choice.is_none() && !rivals.is_empty() {
                                choice = pick(&[]);
                            }
                        }
                        drop(claims);
                        if let Some(choice) = choice {
                            *ctx.trip = Some(choice.index);
                            tell_the_ground(&choice, &rivals, ctx);
                        }
                    }
                    let Some(ground) = ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i)) else {
                        return Status::Failure(Reason::NoGround);
                    };
                    ctx.claims.borrow_mut().claim(ground.center, ctx.owner, CLAIM_HOLD);
                    ctx.claims.borrow_mut().hunts_at(ground.center, ctx.owner, ctx.hunter.party, CLAIM_HOLD);
                    ctx.mover.go(ground.center, ground.radius.min(3) + 1, ctx.now);
                    *started = true;
                }
                // Meanwhile a real player has asked it to leave, or the bot has lost those
                // it would need for it: somewhere else, then. A crazy trip stays one.
                let ground = ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i));
                let lost_heart = |g| ctx.hunter.courage.is_some() && !hunting::suits(g, &ctx.hunter);
                if ground.is_some_and(|g| was_asked_away(ctx, g) || lost_heart(g)) {
                    ctx.mover.stop();
                    *started = false;
                    let (past, not_there) = weigh_grounds(ctx);
                    let claims = ctx.claims.borrow();
                    let mut pick = |not: &[usize]| {
                        hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &ctx.hunter, &past, ctx.rng, not)
                    };
                    let choice = pick(&not_there).or_else(|| pick(&[]));
                    drop(claims);
                    *ctx.trip = choice.as_ref().map(|c| c.index);
                    if let Some(choice) = choice {
                        tell_the_ground(&choice, &not_there, ctx);
                    }
                    return if ctx.trip.is_some() { Status::Running } else { Status::Failure(Reason::NoGround) };
                }
                match ctx.mover.state() {
                    MoveState::Moving => Status::Running,
                    MoveState::Arrived(_) => {
                        *started = false;
                        Status::Success
                    }
                    MoveState::Idle | MoveState::Failed(_) => {
                        *started = false;
                        // No way there: it does not choose the same one again right away.
                        if let (MoveState::Failed(_), Some(ground)) = (ctx.mover.state(), ground) {
                            ctx.claims.borrow_mut().found_no_way_to(ground.center, ctx.owner, NO_WAY_HOLD);
                        }
                        *ctx.trip = None;
                        walk_failed(ctx.mover)
                    }
                }
            }
            Kind::Hunt { min, max, until, next_look, quiet_since, given_up, failed, progress, moving_on } => {
                if *ctx.trip_over {
                    if moving_on.began.is_some() {
                        moving_on.over("called home", until.take(), ctx);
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
                    // So soon out of mana, it is no ground for this mage: like one it ran from.
                    let soon = moving_on.began.is_some_and(|began| ctx.now - began < DRAINED_SOON_SECONDS);
                    if let (true, true, Some(ground)) = (ctx.hunter.spent && !beyond_it, soon, ground) {
                        let not_before = super::back_at(ctx.now, ctx.personality);
                        let places = ctx.world.pos.into_iter().chain([ground.center]);
                        ctx.ran_from.retain(|(_, until)| ctx.now < *until);
                        ctx.ran_from.extend(places.map(|place| (place, not_before)));
                    }
                    let why = match (beyond_it, ctx.hunter.spent) {
                        (true, _) if !ctx.hunter.bare_handed => "not up to this place any more",
                        (true, _) if armed == Armed::Ready => "little left to throw",
                        (true, _) => "nothing to fight with",
                        (false, true) => "out of mana",
                        (false, false) => "nothing left to shoot",
                    };
                    let stats = &ctx.world.stats;
                    let mana = format!(" ({} of {})", stats.mana, stats.max_mana);
                    moving_on.over(&format!("{why}{}", if ctx.hunter.spent { &mana } else { "" }), until.take(), ctx);
                    *quiet_since = None;
                    ctx.fights = false;
                    *ctx.trip_over = true;
                    return Status::Success;
                }
                let Some(here) = ctx.world.pos else { return Status::Failure(Reason::NoPosition) };
                let Some(ground) = ctx.trip.and_then(|i| ctx.knowledge.grounds.get(i)) else {
                    return Status::Failure(Reason::NoGround);
                };
                ctx.fights = true;
                ctx.quarrels.hunts_on(*ctx.trip, ctx.rng, ctx.now);
                // There, whatever is waiting for it.
                let there = here.z == ground.center.z && here.distance(ground.center) <= ground.radius + 2;
                if there && moving_on.walks.is_some() {
                    moving_on.walks = None;
                    *quiet_since = Some(ctx.now);
                }
                let real = real_players(ctx, here);
                let theirs = moving_on.own_fights.theirs(ctx.world, &real, ctx.reflexes.target());
                ctx.quarrels.theirs.clone_from(&theirs);
                // Of what it only defends itself against the body is not its own.
                let own = |target: Option<u32>| target.filter(|id| !theirs.contains(id));
                ctx.pack.watch(ctx.world, ctx.knowledge, own(ctx.reflexes.target()), ctx.now);
                // Sent away or caught, it has no eye for what others kill any more.
                if ctx.temper.steals && !ctx.hands_off && moving_on.sent_away.is_none() {
                    let (world, knowledge, target) = (ctx.world, ctx.knowledge, ctx.reflexes.target());
                    let look = Look { world, knowledge, target, real: &real, theirs: &theirs };
                    ctx.pack.looks_for_bodies(&look, ctx.steals_from_real, ctx.people, ctx.rng, ctx.now);
                }
                if !real.is_empty() && !ctx.steals_from_real {
                    ctx.pack.look_away();
                }
                let end = *until.get_or_insert_with(|| {
                    let seconds = ctx.rng.range(*min, *max) * 60.0 * ctx.stretch;
                    ctx.now + seconds * ctx.hunt_pace
                });
                let around =
                    Surroundings { world: ctx.world, knowledge: ctx.knowledge, claims: ctx.claims, owner: ctx.owner };
                // What it is fighting; else what is at it; else, while there is time,
                // the nearest thing worth going for.
                given_up.retain(|(_, until)| *until > ctx.now);
                let mut skip: Vec<u32> = given_up.iter().map(|(id, _)| *id).collect();
                // And nothing it cannot hurt, nor on with one of those.
                let in_vain = ctx.reflexes.all_in_vain(ctx.world, ctx.now);
                skip.extend(&in_vain);
                if ctx.reflexes.target().is_some_and(|id| in_vain.contains(&id)) {
                    ctx.reflexes.disengage(ctx.out);
                    ctx.mover.stop();
                    return Status::Running;
                }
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
                let attacking = ctx.reflexes.monsters_attacking(ctx.reflex_defs, ctx.world, ctx.now);
                let hits = hunting::can_hit(ctx.world, here);
                let within_reach = attacking.iter().copied().find(|id| {
                    !skip.contains(id)
                        && ctx.reflexes.struck_lately(*id, ctx.reflex_defs, ctx.now)
                        && ctx.world.creatures.get(id).is_some_and(|c| hits(c.pos))
                });
                // A fight that gets nowhere: the monster cannot be hurt, or keeps away.
                if let Some(foe) = ctx.reflexes.target().and_then(|id| ctx.world.creatures.get(&id)) {
                    let distance = here.distance(foe.pos);
                    let stale = progress.stale(foe, distance, hits(foe.pos), within_reach.is_some(), ctx.now);
                    if stale && !skip.contains(&foe.id) {
                        given_up.push((foe.id, ctx.now + GIVEN_UP_SECONDS));
                        ctx.reflexes.stand_down(ctx.mover, ctx.out);
                        return Status::Running;
                    }
                } else {
                    *progress = FightProgress::default();
                }
                // Hurt, it finishes what it is in and starts nothing new.
                let health = reflexes::health_share(ctx.world);
                let bare = ctx.bare;
                let hurt = health < HURT_SHARE || bare;
                // Where it can come to that every time, it waits for its health.
                let waits = ctx.hunter.courage.is_some() && ctx.hunter.level > 0;
                let bitten = !attacking.is_empty();
                moving_on.rests = match moving_on.rests {
                    None => (hurt && waits).then_some(ctx.now),
                    Some(_) if health >= RESTED_SHARE => None,
                    Some(_) if bitten || ctx.reflexes.target().is_some() => Some(ctx.now),
                    since => since,
                };
                // One that goes for others does not show itself with the mark of it.
                let hides = ctx.hides;
                let overtime = ctx.now >= end + OVERTIME_SECONDS && !hides;
                // Asked by a real player to leave, it ends its fight, takes what is its own
                // and goes. After a while it goes with whatever is still at it, unless that
                // stands in its way.
                // On its way there that counts as soon as it is near enough to be asked.
                let there = moving_on.walks.is_none() || is_on(ground, here);
                // The place it was sent away from before that does not matter any more.
                let new = moving_on.sent_away.is_none_or(|(i, _)| Some(i) != *ctx.trip);
                if new && there && was_asked_away(ctx, ground) {
                    moving_on.sent_away = ctx.trip.map(|i| (i, ctx.now));
                }
                let left = |i: usize| ctx.knowledge.grounds.get(i).is_none_or(|ground| !is_on(ground, here));
                let walks = moving_on.walks.is_some();
                moving_on.sent_away =
                    moving_on.sent_away.filter(|(i, _)| Some(*i) == *ctx.trip || (walks && !left(*i)));
                let gives_way = moving_on.sent_away.is_some_and(|(i, _)| Some(i) == *ctx.trip);
                if moving_on.sent_away.is_some() {
                    ctx.pack.hands_off(ctx.out);
                }
                let late = moving_on
                    .sent_away
                    .is_some_and(|(_, at)| ctx.now - at > super::nature::goes_within_seconds(ctx.personality.lazy));
                if late && matches!(ctx.mover.state(), MoveState::Failed(_)) {
                    moving_on.breaks_out = Some(ctx.now + BREAK_OUT_SECONDS);
                }
                let blocked = moving_on.breaks_out.is_some_and(|until| ctx.now < until);
                let foe = ctx.reflexes.target().and_then(|id| ctx.world.creatures.get(&id));
                let duels = foe.is_some_and(|c| c.kind == CreatureKind::Player);
                let off = late && !(blocked || duels);
                if off && ctx.reflexes.target().is_some() {
                    ctx.reflexes.stand_down(ctx.mover, ctx.out);
                }
                // On its way to a ground on another floor it does not hunt on this one.
                let elsewhere = moving_on.walks.is_some() && here.z != ground.center.z;
                let stays = moving_on.rests.is_none() && moving_on.sent_away.is_none() && !elsewhere;
                let can_fight = ctx.now < end && !hurt && stays && !hides && !ctx.beginner;
                let looking = can_fight && !ctx.waiting_for_band;
                let fears = ctx.mover.fears().to_vec();
                // What it is fighting and what is at it come first; then the bodies;
                // then, while there is time, the next one.
                let (mut busy_with, mut picking) = (None, false);
                let by_spell = &ctx.reflexes.dull.by_spell;
                let foes = attacking.iter().copied().filter(|id| !skip.contains(id));
                let attacker = foes.min_by_key(|id| (by_spell.contains(id), Some(*id) != within_reach));
                let target = ctx.reflexes.target();
                let protect = if can_fight && !duels {
                    ctx.bands.borrow().biting_a_mate(ctx.owner, ctx.world, target).filter(|id| {
                        let at = ctx.world.creatures[id].pos;
                        !skip.contains(id)
                            && !theirs.contains(id)
                            && !ctx.knowledge.is_safe(at)
                            && !hunting::feared(&fears, at)
                            && !keeps_away_from(&around, at)
                    })
                } else {
                    None
                };
                let mut at_it = [protect, target, attacker];
                if protect.is_none() || protect != target {
                    at_it.sort_by_key(|foe| foe.is_some_and(|id| by_spell.contains(&id)));
                }
                for id in at_it.into_iter().flatten().filter(|_| !overtime && !off) {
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
                    social: ctx.personality.social,
                    potions: ctx.reflex_defs.heal.as_ref().map_or(&[], |heal| heal.potions.as_slice()),
                    pack: ctx.pack,
                    heal_below: ctx.company.heal_below,
                    leaves_within: super::nature::goes_within_seconds(ctx.personality.lazy),
                    now: ctx.now,
                };
                if !ctx.reflexes.remedy_pending(ctx.now) {
                    ctx.rescuer.heal(&aid, ctx.people, ctx.reflexes, ctx.is_bot, ctx.out);
                }
                if let (None, true, false) = (&busy_with, looking, hurt) {
                    let (people, rescuer) = (&mut *ctx.people, &mut *ctx.rescuer);
                    busy_with = rescuer.tick(&aid, people, ctx.reflexes, ctx.mover, ctx.rng, ctx.out);
                }
                // Beside somebody it holds a grudge against it stops to think: stay, or go?
                // On its way it only passes them.
                let before = moving_on.beside.take();
                if moving_on.walks.is_none() {
                    let rival = no_company_for_it(ctx, here, before.as_ref().map(|(name, _)| name.as_str()));
                    let since = |name: &String| before.filter(|(who, _)| who == name).map_or(ctx.now, |(_, at)| at);
                    moving_on.beside = rival.map(|name| (name.clone(), since(&name)));
                }
                let (least, most) = BESIDE_SECONDS;
                let thinks_after = least + (most - least) * ctx.personality.patient;
                if let Some((rival, _)) = moving_on.beside.as_ref().filter(|(_, at)| ctx.now - at > thinks_after) {
                    ctx.quarrels.has_beside(rival, ctx.people.sore_about(rival), ctx.now);
                }
                let still_here = |name: &str| super::company::by_name(ctx.world, name).is_some();
                let rival = ctx.quarrels.leaves(ctx.now, still_here).filter(|_| moving_on.walks.is_none());
                let leaves = gives_way.then(|| "a real player".to_string()).or_else(|| rival.map(str::to_string));
                if ctx.pack_defs.loot.is_some() {
                    let players_too = ctx.steals_from_real;
                    let (world, knowledge, is_bot) = (ctx.world, ctx.knowledge, ctx.is_bot);
                    let eyes = super::bodies::Eyes { world, knowledge, is_bot, curious: 0.0, players_too };
                    let time = busy_with.is_none() && looking && !bitten && leaves.is_none() && !ctx.hands_off;
                    if ctx.pack.has_time(time, world, ctx.out) && busy_with.is_none() {
                        ctx.mover.stop();
                    }
                    if ctx.pack.look_about(&eyes, &fears, ctx.now) {
                        // Wherever it was strolling to can wait.
                        ctx.mover.stop();
                        ctx.people.tell("has a look at a body that somebody left behind", ctx.now);
                    }
                }
                if let (None, Some(loot), false) = (&busy_with, &ctx.pack_defs.loot, overtime || off || bare) {
                    let (world, knowledge) = (ctx.world, ctx.knowledge);
                    // The hands wait while a remedy waits for the server's answer.
                    let hold = ctx.reflexes.remedy_pending(ctx.now);
                    if ctx.pack.loot(loot, world, knowledge, ctx.mover, ctx.rng, hold, ctx.now, ctx.out) {
                        busy_with = Some("looting".to_string());
                    }
                }
                // Something worth having lies about, and nothing is at the bot.
                if let (None, Some(loot), false) =
                    (&busy_with, &ctx.pack_defs.loot, overtime || off || bare || gives_way)
                {
                    let eyes = Eyes { world: ctx.world, knowledge: ctx.knowledge, loot, is_bot: ctx.is_bot };
                    let hold = ctx.reflexes.remedy_pending(ctx.now);
                    let (reach, back) = (FIND_TILES_HUNTING, false);
                    if ctx.finds.tick(&eyes, reach, back, hold, ctx.pack, ctx.mover, ctx.rng, ctx.now, ctx.out) {
                        busy_with = Some("picking something up".to_string());
                        picking = true;
                    }
                    for (item, for_a_shop) in ctx.finds.taken() {
                        ctx.pack.shops.took_to_sell(item, for_a_shop);
                    }
                }
                // But it leaves where it was asked to, and does not sit still under fire.
                if let (None, true, false, None) = (&busy_with, hides, bitten, moving_on.sent_away) {
                    let ours = |name: &str| ctx.bands.borrow().hunts_beside(ctx.owner, name);
                    ctx.prowl.hide(ctx.world, ctx.knowledge, ours, ctx.mover, ctx.rng, ctx.now);
                    busy_with = Some("keeping out of sight".to_string());
                }
                // Skull hunts can also begin on a walk. Like duels they interrupt the plan.
                // The rare one that picks fights: with somebody it can beat, and unseen.
                let mut strikes = None;
                if !(ctx.temper.attacks && ctx.begins) || moving_on.sent_away.is_some() {
                    ctx.prowl.forget(ctx.mover);
                } else if busy_with.is_none() && looking && leaves.is_none() {
                    // Not even one of those goes for a friend. And what it has with
                    // somebody already goes its own way.
                    let suits = |c: &crate::world::Creature| {
                        ctx.easy.contains(&c.id)
                            && (ctx.fair_game)(&c.name, ctx.people)
                            && !ctx.people.tie(&c.name).good()
                            && !ctx.bands.borrow().hunts_beside(ctx.owner, &c.name)
                            && !ctx.quarrels.is_about(&c.name, ctx.now)
                    };
                    let good: Vec<u32> = ctx.world.visible_creatures().filter(|c| suits(c)).map(|c| c.id).collect();
                    let suits = |c: &crate::world::Creature| good.contains(&c.id);
                    let (world, knowledge, temper) = (ctx.world, ctx.knowledge, ctx.temper);
                    match ctx.prowl.tick(world, knowledge, temper, suits, ctx.people, ctx.mover, ctx.rng, ctx.now) {
                        super::prowl::Move::Follows => {
                            if ctx.reflexes.wait_for_attack {
                                ctx.mover.stop();
                            }
                            busy_with = Some("keeping an eye on somebody".to_string());
                        }
                        super::prowl::Move::Strikes(id) => strikes = Some(id),
                        super::prowl::Move::Nothing => {}
                    }
                }
                if let (None, true, None, None) = (&busy_with, looking, &leaves, strikes) {
                    let next = |skip: &[u32]| {
                        let targets = (skip, ctx.reflexes.dull.by_spell.as_slice());
                        hunting::prey(ctx.world, ground, here, targets, &fears, ctx.hunter.pushy, &theirs)
                    };
                    // One or the other escapes its notice as long as there are more.
                    let seen = ctx.world.visible_creatures().map(|c| c.id);
                    let overlooked: Vec<u32> = seen.filter(|id| ctx.reflexes.pace.overlooks(*id)).collect();
                    let prey = next(&[skip.as_slice(), &overlooked].concat()).or_else(|| next(&skip));
                    if let Some(id) = prey {
                        busy_with = ctx.reflexes.engage(id, &around, ctx.mover, ctx.now, ctx.out);
                        if ctx.reflexes.target() == Some(id) {
                            moving_on.own_fights.begin(id);
                        }
                    }
                }
                // Or one that has asked somebody to stop, and has had enough of them.
                let opponent = |name: &str| hunting::opponent(ctx.world, ctx.knowledge, here, name);
                let there = |name: &str| opponent(name).is_some() && (ctx.fair_game)(name, ctx.people);
                let enough_of = ctx.quarrels.fights(ctx.now, there).map(str::to_string);
                // But not of a friend.
                let enough_of = enough_of.filter(|name| !ctx.people.tie(name).good()).and_then(|name| opponent(&name));
                let victim = hunting::goes_for(ctx.begins, ctx.temper.attacks, ctx.easy, enough_of, strikes);
                if let (None, true, false, Some(id)) = (&busy_with, looking, hurt, victim) {
                    let foe = &ctx.world.creatures[&id];
                    let real = ctx.reflexes.wait_for_attack && !(ctx.is_bot)(&foe.name);
                    if real && !ctx.bands.borrow_mut().skull_hunts.take_mood(&foe.name, ctx.owner) {
                        return Status::Running;
                    }
                    let name = ctx.reflexes.engage(id, &around, ctx.mover, ctx.now, ctx.out);
                    busy_with = name.map(|name| format!("attacking {name}"));
                    // Only an attack that was really asked for counts as one.
                    let asked = ctx.reflexes.target() == Some(id);
                    if real {
                        let mut bands = ctx.bands.borrow_mut();
                        if asked {
                            let restart = ctx.clock + ctx.world.rules.restarts_after(ctx.clock).unwrap_or(86_400.0);
                            bands.peace.start_mood(&foe.name, ctx.clock as u64, restart as u64, ctx.peace_seconds);
                            ctx.reflexes.struck_player(foe, ctx.now);
                            ctx.people.mood_victim = Some(foe.name.clone());
                            *ctx.mood_fight = Some(super::mood::Attempt { id, name: foe.name.clone(), began: ctx.now });
                        } else {
                            bands.skull_hunts.release(&foe.name, ctx.owner, false);
                        }
                    }
                    if let (Some(doing), Some(victim), true) = (&busy_with, ctx.world.creatures.get(&id), asked) {
                        ctx.people.picks_on(&victim.name, ctx.now);
                        ctx.people.tell_for_good(format!("picks a fight: {doing}"), ctx.now);
                        ctx.quarrels.has_acted(&victim.name, ctx.rng, ctx.now);
                        ctx.prowl.has_struck();
                    }
                }
                // What was just gone for may be dead before the next look.
                ctx.pack.watch(ctx.world, ctx.knowledge, own(ctx.reflexes.target()), ctx.now);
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
                } else if bare {
                    Some("nothing left to heal with")
                } else if (hurt && !waits) || moving_on.rests.is_some_and(|since| ctx.now - since > REST_SECONDS) {
                    Some("hurt")
                } else if ctx.now - fought_at > BARREN_SECONDS {
                    Some("nothing to hunt anywhere")
                } else {
                    None
                };
                if home.is_none() && leaves.is_none() && moving_on.rests.is_some() {
                    // Something it cannot get at bites it: no place to rest.
                    let walks = *ctx.mover.state() == MoveState::Moving;
                    match ctx.knowledge.home(here).filter(|_| bitten) {
                        Some(temple) if !walks => {
                            if ctx.reflexes.ready(Sight::Danger, ctx.world, ctx.now) {
                                ctx.mover.go(temple, 5, ctx.now);
                            }
                        }
                        None if walks => ctx.mover.stop(),
                        _ => {}
                    }
                    *quiet_since = Some(ctx.now);
                    moving_on.fought_at = Some(ctx.now);
                    ctx.activity = format!("{} > catching its breath", ctx.trail.join(" > "));
                    return Status::Running;
                }
                // On the way to another ground: still walking, or no way.
                if let (Some(walks), None, None) = (moving_on.walks, home, &leaves) {
                    if *ctx.mover.state() == MoveState::Moving {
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
                // Only this one was asked: those who came with it are on their own now.
                if gives_way && ctx.bands.borrow_mut().dissolve(ctx.owner) {
                    ctx.people.tell("leaves the others behind", ctx.now);
                }
                // Nothing left to fight here: on to another ground while there is
                // time for one, and home when there is none.
                if home.is_none() && (leaves.is_some() || ctx.now - quiet > QUIET_SECONDS) {
                    if let (Some(whom), true) = (&leaves, gives_way) {
                        ctx.people.tell(format!("leaves the place to {whom}"), ctx.now);
                    }
                    moving_on.beside = None;
                    moving_on.left.extend(*ctx.trip);
                    let (past, not_there) = weigh_grounds(ctx);
                    moving_on.left.extend(&not_there);
                    let time_left = end - ctx.now > MOVE_ON_SECONDS;
                    let mut choose = |left: &[usize]| {
                        let claims = ctx.claims.borrow();
                        hunting::pick(ctx.knowledge, &claims, ctx.owner, here, &ctx.hunter, &past, ctx.rng, left)
                    };
                    let mut next = time_left.then(|| choose(&moving_on.left)).flatten();
                    // Been everywhere: back to where it began, for what has grown
                    // back there meanwhile. With one ground only, it waits on it.
                    // (Unless somebody is on it whom it will not have beside it.)
                    if let (None, true, Some(current), None) = (&next, time_left, *ctx.trip, &leaves) {
                        moving_on.left = [&[current][..], &not_there].concat();
                        next = choose(&moving_on.left);
                        if next.is_none() {
                            moving_on.left = vec![current];
                            next = choose(&moving_on.left);
                        }
                        if next.is_none() {
                            *quiet_since = Some(ctx.now);
                            return Status::Running;
                        }
                    }
                    match next {
                        Some(choice) => {
                            let next = &ctx.knowledge.grounds[choice.index];
                            *ctx.trip = Some(choice.index);
                            ctx.claims.borrow_mut().claim(next.center, ctx.owner, CLAIM_HOLD);
                            ctx.claims.borrow_mut().hunts_at(next.center, ctx.owner, ctx.hunter.party, CLAIM_HOLD);
                            ctx.mover.go(next.center, next.radius.min(3) + 1, ctx.now);
                            ctx.people.tell(Topic::Hunt.story("moves on to another hunting ground"), ctx.now);
                            tell_the_ground(&choice, &not_there, ctx);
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
                    moving_on.over(why, until.take(), ctx);
                    *quiet_since = None;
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

    /// Whether the step it is at is after something that may come to nothing. On a hunt that
    /// is a fight, a body or the way to another ground, not waiting for monsters or for its
    /// health. A boat may be long in coming, and has a limit of its own.
    pub fn is_after_something(&self) -> bool {
        match &self.kind {
            Kind::Sequence { children, at } | Kind::FirstOf { children, at } => {
                children.get(*at).is_some_and(Node::is_after_something)
            }
            Kind::OneOf { children, chosen } => {
                chosen.and_then(|i| children.get(i)).is_some_and(Node::is_after_something)
            }
            Kind::Hunt { quiet_since, moving_on, .. } => {
                quiet_since.is_none() || (moving_on.walks.is_some() && moving_on.rests.is_none())
            }
            Kind::Sail { .. } => false,
            _ => self.leads_somewhere(),
        }
    }

    fn current_step(&self) -> Option<&Kind> {
        match &self.kind {
            Kind::Sequence { children, at } | Kind::FirstOf { children, at } => children.get(*at)?.current_step(),
            Kind::OneOf { children, chosen } => children.get((*chosen)?)?.current_step(),
            step => Some(step),
        }
    }

    pub(super) fn sent_away(&self) -> bool {
        matches!(self.current_step(), Some(Kind::Hunt { moving_on, .. }) if moving_on.sent_away.is_some())
    }

    pub(super) fn time_to_go(&self, now: f64) -> bool {
        matches!(self.current_step(), Some(Kind::Hunt { until: Some(end), .. }) if now >= *end)
    }

    /// The shop that the step it is at has to do with, and what the bot wants there.
    pub fn visits(&self) -> Option<(Position, Errand)> {
        match &self.kind {
            Kind::Sequence { children, at } | Kind::FirstOf { children, at } => children.get(*at)?.visits(),
            Kind::OneOf { children, chosen } => children.get((*chosen)?)?.visits(),
            Kind::Shop { state, .. } => state.visits(),
            _ => None,
        }
    }

    /// The hunt it is at goes on elsewhere from now on.
    #[cfg(test)]
    pub(crate) fn moves_on_for_tests(&mut self) {
        match &mut self.kind {
            Kind::Sequence { children, at } | Kind::FirstOf { children, at } => children[*at].moves_on_for_tests(),
            Kind::Hunt { quiet_since, moving_on, .. } => (*quiet_since, moving_on.walks) = (None, Some(1)),
            _ => panic!("no hunt"),
        }
    }

    /// Whether the step it is at leads the bot somewhere. The others are done where it stands.
    pub fn leads_somewhere(&self) -> bool {
        match &self.kind {
            Kind::Sequence { children, at } | Kind::FirstOf { children, at } => {
                children.get(*at).is_some_and(Node::leads_somewhere)
            }
            Kind::OneOf { children, chosen } => chosen.and_then(|i| children.get(i)).is_some_and(Node::leads_somewhere),
            Kind::WalkTo { .. } | Kind::WalkToGround { .. } | Kind::Part { .. } => true,
            Kind::Depot | Kind::Shop { .. } | Kind::Bank { .. } | Kind::Sail { .. } => true,
            Kind::Wait { .. } | Kind::Idle { .. } | Kind::Say { .. } | Kind::Turn { .. } => false,
            Kind::Gather { .. } | Kind::Hunt { .. } | Kind::Offline { .. } | Kind::Sleep => false,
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
            Kind::Depot | Kind::Turn { .. } => {}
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
                if !state.payment_pending() {
                    *state = Sailing::default();
                }
            }
            Kind::Hunt { until, quiet_since, given_up, failed, progress, moving_on, .. } => {
                *moving_on = MovingOn::default();
                if until.is_some() {
                    mover.stop();
                }
                (*until, *quiet_since, *failed, *progress) = (None, None, (0, 0), FightProgress::default());
                given_up.clear();
            }
        }
    }
}

pub(super) struct Players<'a> {
    pub(super) is_bot: &'a dyn Fn(&str) -> bool,
    pub(super) fair_game: &'a dyn Fn(&str, &People) -> bool,
    pub(super) hands_off: bool,
    pub(super) steals_from_real: bool,
}

impl Brain {
    /// The plan under way starts over later: something else needs the legs, which
    /// were on their way to `before` until now.
    pub(super) fn put_the_plan_off(&mut self, before: Option<(Position, u32)>, now: f64) {
        let errand = self.mover.errand().filter(|errand| Some(*errand) != before);
        if let Some(cur) = self.chooser.current {
            self.plans[cur].reset(&mut self.mover, &mut self.voice);
        }
        self.finds.forget_the_job();
        // The plan has let go of its own walk; the new one goes on.
        if let Some((to, near)) = errand {
            self.mover.go(to, near, now);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_plan(
        &mut self,
        world: &World,
        cur: usize,
        hunt: &Hunt,
        fight: &Fight<'_>,
        players: Players<'_>,
        people: &mut People,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> (bool, bool) {
        let goals = &self.behavior.goals;
        let Hunt { hunter, hunt_pace, .. } = *hunt;
        let Nearby { island, beginner, .. } = *fight.nearby;
        let duel::Response { begins, ref easy, hides, .. } = fight.response;
        let bare = fight.bare;
        let Players { is_bot, fair_game, hands_off, steals_from_real } = players;
        let night = self.night();
        let mut ctx = Ctx {
            now,
            world,
            rng: &mut self.rng,
            mover: &mut self.mover,
            voice: &mut self.voice,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            bands: &self.shared.bands,
            company: &self.behavior.company,
            waiting_for_band: self.looking_back.waiting() || fight.nearby.waiting_for_hunters,
            owner: self.shared.owner,
            out,
            trail: vec![goals[cur].name.clone()],
            activity: String::new(),
            acted: false,
            ran_from: &mut self.ran_from,
            reflexes: &mut self.reflexes,
            quarrels: &mut self.quarrels,
            beginner,
            begins,
            easy,
            prowl: &mut self.prowl,
            hides,
            rescuer: &mut self.rescuer,
            bare,
            reflex_defs: &self.behavior.reflexes,
            pack: &mut self.pack,
            pack_defs: &self.behavior.pack,
            hunter,
            hunt_memory: self.behavior.hunt_memory.filter(|_| !island),
            trip: &mut self.trip,
            trip_over: &mut self.trip_over,
            hunt_pace,
            hunted: &mut self.hunted,
            daring: &mut self.daring,
            journey: &mut self.journey,
            fights: false,
            shopping: false,
            temper: &self.temper,
            people,
            fair_game,
            mood_fight: &mut self.mood_fight,
            peace_seconds: self.behavior.hunts.peace_seconds(false),
            banking: false,
            finds: &mut self.finds,
            is_bot,
            hands_off,
            steals_from_real,
            personality: &self.personality,
            stretch: 1.0,
            break_for: &mut self.break_for,
            night,
            clock: (self.clock)(),
        };
        self.at_its_plan = true;
        let status = self.plans[cur].tick(&mut ctx);
        let activity = std::mem::take(&mut ctx.activity);
        let fights = ctx.fights && status == Status::Running;
        let at_a_shop = ctx.shopping && status == Status::Running;
        let at_the_bank = ctx.banking && status == Status::Running;
        // The plan can start over while a monster still keeps it from its prey.
        if std::mem::replace(&mut self.plan_fights, fights) && !fights {
            self.reflexes.disengage(out);
            self.pack.leave_all_but_prey(out);
        }
        match status {
            Status::Running => {
                self.was_at.clone_from(&activity);
                self.status.activity = activity;
            }
            done => self.finish_plan(world, cur, done, people, now),
        }
        (at_a_shop, at_the_bank)
    }

    fn finish_plan(&mut self, world: &World, cur: usize, done: Status, people: &mut People, now: f64) {
        let goals = &self.behavior.goals;
        (self.trip, self.trip_over) = (None, false);
        // For the log: what it was at when the plan came to nothing.
        if let Status::Failure(reason) = done {
            let (goal, step) = (&goals[cur].name, &self.was_at);
            let (walk, failure) = match reason {
                Reason::Walk(why) => (self.mover.trouble(), Some(why.words())),
                _ => (None, None),
            };
            self.notes.push(Story::gives_up(goal, step, walk, failure));
            people.facts.push(Fact::GaveUp(goal.clone(), reason));
            let just_fled = self.fled_at.is_some_and(|at| now - at < AFTER_A_FLIGHT_SECONDS);
            if just_fled && !world.pos.is_some_and(|here| self.shared.knowledge.is_safe(here)) {
                self.mover.stop();
                self.gets_out.get_or_insert(now);
            }
        }
        // A plan whose steps were all skipped has seen to nothing.
        // And after a hunt that was cut short it still wants to hunt.
        let hunted = std::mem::replace(&mut self.hunted, 1.0);
        if done == Status::Success {
            for (need, amount) in &goals[cur].satisfies {
                let share = if *need == needs::Need::Hunt { hunted } else { 1.0 };
                self.needs.ease(*need, amount * share);
            }
        }
        self.chooser.finished(goals, matches!(done, Status::Failure(_)), now);
        self.finds.forget_the_job();
        self.status.plans_done += u32::from(done == Status::Success);
    }
}

#[cfg(test)]
mod tests {
    use super::super::hunting::tests::{ground, scene};
    use super::super::tests::{brain, has, RAT};
    use super::super::Brain;
    use super::*;
    use crate::world::tests::{creature, CLUB, ROD, WALL};
    use crate::world::Event;
    use ot_game::{Item, Report, Slot, Thing};

    #[test]
    fn it_hunts_elsewhere_if_its_weapon_does_nothing_to_half_the_monsters() {
        use ot_data::monsters::Monster;
        let mut monsters = ot_data::Monsters::default();
        for (name, experience) in [("Snake", 5), ("Rat", 100), ("Mystery Beast", 100)] {
            monsters.add(Monster { name: name.into(), health: 4, experience, ..Monster::default() });
        }
        let chosen = |weapon, near: &str, far: usize| {
            let mut brain = brain("[plan.main]\nsteps = [{ walk_to = \"hunting_ground\" }]\n");
            brain.shared.savings.set(Some(3000)); // hunting for experience
            let mut world = crate::world::tests::world();
            has(&mut world, 200, 100);
            world.inventory[Slot::LeftHand] = Some(Item::new(weapon));
            brain.reflexes.does_nothing_for_tests(ROD, "rat");
            brain.reflexes.does_nothing_for_tests(ROD, "mystery beast");
            let row = format!("::T:::{near}............{}", "s".repeat(far));
            let knowledge = crate::knowledge::tests::knowledge_with(&[&row], &monsters);
            brain.shared.knowledge = std::rc::Rc::new(knowledge);
            brain.tick(&world, 1.0, &mut Vec::new());
            assert_eq!(brain.can_hunt, brain.trip.is_some(), "weapon {weapon}, near {near}, far {far}");
            let last_resort = brain.news().iter().any(|line| line.ends_with(", with nowhere else to go"));
            (brain.trip, last_resort)
        };
        assert_eq!(chosen(ROD, "ssssrrrx", 1), (Some(1), false), "four out of eight");
        assert_eq!(chosen(ROD, "ssssrrrrx", 1), (Some(1), false), "five out of nine");
        assert_eq!(chosen(CLUB, "ssssrrrx", 1), (Some(0), false));
        assert_eq!(chosen(ROD, "ssssrrrx", 0), (Some(0), true));
        assert_eq!(chosen(ROD, "ssssrrx", 1), (Some(0), false), "three out of seven");
        assert_eq!(chosen(ROD, "ssssrx", 1), (Some(0), false), "two out of six");
        // Even below half, only the club can earn the extra experience.
        assert_eq!(chosen(ROD, "ssssrrx", 12), (Some(1), false));
        assert_eq!(chosen(CLUB, "ssssrrx", 12), (Some(0), false));
        assert_eq!(chosen(ROD, "rrx", 1), (Some(1), false));
        assert_eq!(chosen(ROD, "rrx", 0), (None, false));
    }

    /// A hunter at 100,100 has just gone for the rat on the other side of a wall.
    fn after_a_rat(weapon: u16) -> (Brain, World) {
        let mut brain = brain("[plan.main]\nsteps = [{ hunt = [10, 10] }]\n");
        let (mut world, mut knowledge) = scene(&[(RAT, "Rat", 103, 100, 100)]);
        let mut place = ground(100, 8, 1.5, 5);
        place.monsters = vec![("Rat".into(), 3)];
        knowledge.grounds.push(place);
        brain.shared.knowledge = std::rc::Rc::new(knowledge);
        brain.trip = Some(0);
        brain.reflexes.pace = Default::default();
        has(&mut world, 200, 100);
        world.inventory[Slot::LeftHand] = Some(Item::new(weapon));
        let pos = Position::new(101, 100, 7);
        world.apply(Report::TileAdd { pos, stack_pos: 1, thing: Thing::Item(Item::new(WALL)) }, 0.0, &mut Vec::new());
        for now in [1.0, 2.0] {
            brain.tick(&world, now, &mut Vec::new());
        }
        assert_eq!(brain.reflexes.target(), Some(RAT));
        (brain, world)
    }

    #[test]
    fn a_rat_running_to_and_fro_behind_a_wall_is_left_alone_for_a_minute() {
        let (mut brain, mut world) = after_a_rat(ROD);
        let mut out = Vec::new();
        for second in 3..=9 {
            let from = world.creatures[&RAT].pos;
            let to = Position::new(if from.x == 103 { 104 } else { 103 }, 100, 7);
            let now = f64::from(second);
            world.apply(Report::CreatureMove { from, stack_pos: 1, to }, now, &mut Vec::new());
            brain.tick(&world, now, &mut out);
        }
        assert!(out.contains(&Deed::Attack(0)));
        assert_eq!(brain.reflexes.target(), None);
        brain.tick(&world, 67.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), None);
        for now in [69.0, 70.0] {
            brain.tick(&world, now, &mut Vec::new());
            assert_eq!(brain.reflexes.target(), Some(RAT), "another try");
        }
    }

    #[test]
    fn it_turns_sooner_for_one_that_struck_it_and_can_be_hit_back() {
        let (mut brain, mut world) = after_a_rat(ROD);
        let mut bitten = |id, pos, now| {
            let thing = creature(id, "Rat", true, 0);
            world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, now, &mut Vec::new());
            brain.on_events(&world, &[Event::AttackedBy { id }], now);
            brain.tick(&world, now, &mut Vec::new());
            brain.reflexes.target()
        };
        assert_eq!(bitten(RAT + 1, Position::new(102, 100, 7), 4.5), Some(RAT), "also behind the wall");
        assert_eq!(bitten(RAT + 2, Position::new(100, 103, 7), 5.0), None);
        brain.tick(&world, 5.5, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(RAT + 2));
    }

    #[test]
    fn a_long_fight_with_a_rod_goes_on_until_the_wall_is_between_them_again() {
        let (mut brain, mut world) = after_a_rat(ROD);
        world.pos = Some(Position::new(100, 102, 7));
        // Even when it tries to come closer, the rod still reaches three tiles.
        for now in [3.0, 10.0, 17.0] {
            brain.tick(&world, now, &mut Vec::new());
            assert_eq!(brain.reflexes.target(), Some(RAT));
        }
        assert!(brain.reflexes.keeps() < 3);
        for (now, percent) in [(18.0, 90), (35.0, 80), (52.0, 70)] {
            let mut events = Vec::new();
            world.apply(Report::CreatureHealth { id: RAT, percent }, now, &mut events);
            brain.on_events(&world, &events, now);
            brain.tick(&world, now, &mut Vec::new());
            assert_eq!(brain.reflexes.target(), Some(RAT));
        }
        world.pos = Some(Position::new(100, 100, 7));
        brain.tick(&world, 53.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(RAT));
        brain.tick(&world, 60.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), None);
    }

    #[test]
    fn it_has_time_to_walk_round_a_corner_and_starts_afresh_if_the_rat_gets_away() {
        let (mut brain, mut world) = after_a_rat(CLUB);
        for (now, x) in [(7.0, 101), (11.0, 101), (12.0, 102), (20.0, 102), (21.0, 101), (26.0, 101)] {
            world.pos = Some(Position::new(x, 101, 7));
            brain.tick(&world, now, &mut Vec::new());
            assert_eq!(brain.reflexes.target(), Some(RAT), "at {now}");
        }
        brain.tick(&world, 28.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), None, "it is no longer getting nearer");
    }

    #[test]
    fn a_hunt_counts_by_the_share_of_its_time_that_was_hunted() {
        assert_eq!(share_hunted(Some(100.0), Some(1100.0), 200.0), 0.1);
        // It goes home when its last fight is over, a little after its time.
        assert_eq!(share_hunted(Some(100.0), Some(1100.0), 1150.0), 1.0);
        // Over before it could begin: nothing to shoot.
        assert_eq!(share_hunted(Some(100.0), None, 100.0), 0.0);
    }
}
