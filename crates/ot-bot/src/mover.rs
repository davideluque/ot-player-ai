//! The movement channel: the only place that sends steps. Plans and reflexes ask it to
//! go somewhere; it paths around what the bot sees, one step at a time, and reports
//! whether it arrived. On the way it opens the doors that anyone can open, and
//! takes the stairs and ladders that lead to where it is going.

use crate::knowledge::{fears_on_floor, Knowledge, Link, Passage, Way};
use crate::pathfind::{find_path, find_path_by, MapTable, STRAIGHT_COST};
use crate::rng::Rng;
use crate::world::{Creature, Entry, Event, World};
use ot_game::Deed;
use ot_game::{Condition, CreatureKind, Direction, Place, Position, Sight};
use std::collections::HashMap;
use std::rc::Rc;

/// How long a tile that refused a step is avoided.
const BLOCKED_SECONDS: f64 = 4.0;
/// Give up after this long without any way to the goal.
const NO_WAY_SECONDS: f64 = 6.0;
/// How long the straight way to a nearby destination may look closed before the bot
/// takes the long way round.
const DIRECT_PATIENCE_SECONDS: f64 = 1.5;
/// Whoever only walks past is out of the way again after this long.
const HELD_SECONDS: f64 = 1.0;
/// So often it steps aside for who stands in one place, about: then not there for so long.
const ASIDES: u32 = 3;
const ASIDE_AGAIN_SECONDS: f64 = 600.0;
const SAME_PLACE_TILES: u32 = 3;
/// Stepping on the same tile this often within one walk is going in circles.
const MAX_VISITS: u8 = 4;
/// Give up after this long, or this many failed steps, without getting anywhere.
const NO_PROGRESS_SECONDS: f64 = 25.0;
/// So long after a walk that came to nothing the next one would do no better.
const FAILED_SECONDS: f64 = 10.0;
/// So many walks that came to nothing are remembered.
const FAILED_WALKS: usize = 16;
const MAX_FAILED_STEPS: u32 = 6;
const MAX_SEARCH_NODES: usize = 4000;
/// From this near it sees that somebody stands where it wants to go.
const TAKEN_TILES: u32 = 2;
/// How far inside the screen a destination or a waypoint must be.
const DIRECT_MARGIN: i32 = 1;
const ROUTE_MARGIN: i32 = 2;
/// How long a door is given to open before a hand is put on it again: a second
/// push on a door that was only slow would close it.
const DOOR_SECONDS: f64 = 3.0;
/// How often a ladder is tried before it is taken for one that does not work.
const LADDER_TRIES: u8 = 3;
/// Rather so many steps more than one through fire.
const FIRE_STEPS: u32 = 15;
/// Nobody goes through the same fire twice so soon: a way that leads back into it is none.
const BURNT_SECONDS: f64 = 30.0;

#[derive(Clone, Debug, PartialEq)]
pub enum MoveState {
    Idle,
    Moving,
    /// The bot got within reach of this destination.
    Arrived(Position),
    Failed(WalkFailure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum WalkFailure {
    MissingPassage,
    NoProgress,
    Circles,
    Occupied,
    UnknownWay,
    NoRoute,
    Lost,
    Doorway,
    NoWay,
}

impl WalkFailure {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::MissingPassage => "what led there is gone",
            Self::NoProgress => "not getting anywhere",
            Self::Circles => "going in circles",
            Self::Occupied => "someone is standing there",
            Self::UnknownWay => "no way there that the bot knows of",
            Self::NoRoute => "no route",
            Self::Lost => "lost the way",
            Self::Doorway => "somebody stands in a doorway",
            Self::NoWay => "there is no way",
        }
    }
}

/// A way across the map, including detours around what the bot sees.
struct Route {
    dest: Position,
    shut_out: bool,
    points: Vec<Position>,
    /// The furthest point the bot has had in reach so far.
    cursor: usize,
}

/// Whether `p` is well inside the screen of a bot standing at `pos`: `margin`
/// tiles or more from its edge.
fn within(sight: &Sight, pos: Position, p: Position, margin: i32) -> bool {
    let (dx, dy) = (sight.view_x - margin, sight.view_y - margin);
    pos.z == p.z && i32::from(pos.x.abs_diff(p.x)) <= dx && i32::from(pos.y.abs_diff(p.y)) <= dy
}

struct Pending {
    from: Position,
    target: Position,
    give_up_at: f64,
}

pub struct Mover {
    /// Where the last walk that came to nothing ended, and where it was bound: for the log.
    lost_at: Option<(Position, Position)>,
    /// Where the last walks that came to nothing were to end.
    failed_to: Vec<Position>,
    /// Until when it is no use looking for another place to leave from.
    no_shelter_until: f64,
    was_at: Option<Position>,
    knowledge: Rc<Knowledge>,
    route: Option<Route>,
    goal: Option<(Position, u32)>,
    state: MoveState,
    pending: Option<Pending>,
    blocked: MapTable<Position, f64>,
    next_step_at: f64,
    /// Standing still on purpose until then, as when answering someone.
    paused_until: f64,
    /// It goes through fire where there is no other way, with the next step only.
    braves_fire: bool,
    /// Where it turned to avoid a fire, for the flight reflex.
    refuge: Option<Position>,
    /// The fires it went through, and until when not again.
    burnt: MapTable<Position, f64>,
    /// Land to keep out of on the way: a tile and how far from it.
    fears: Vec<(Position, u32)>,
    /// How often each tile was stepped on during this walk: going back and forth
    /// is no way to get anywhere. Unlike our step targets, these come from the server.
    visits: HashMap<Position, u8>,
    /// The straight way to a nearby destination turned out to be closed.
    direct_failed: bool,
    stuck_since: Option<f64>,
    /// Where there has been no way to for a moment, and how near it was to get.
    held_up: Option<(Position, u32)>,
    last_progress: f64,
    failed_steps: u32,
    /// The passage to another floor the bot has made up its mind to take: choosing
    /// anew at every step, it could dither between two that are about as good.
    via: Option<Link>,
    /// How often the ladder there was tried.
    climbs: u8,
    /// Passages that would not let the bot through on this walk.
    shunned: Vec<Position>,
    /// The door the bot last put a hand on, and when.
    door_asked: Option<(Position, f64)>,
    /// No step may lead out of a safe place.
    keeps_in: bool,
    /// Nothing speaks against stepping aside just now: said anew for every look.
    may_step_aside: bool,
    /// Where it goes first, out of the way of somebody who stands in it.
    aside: Option<Position>,
    /// The place it last stepped aside for in vain, how often, and when it last did.
    asides: Option<(Position, u32, f64)>,
    /// Where making way was no use, for want of room or time and again, and when that was.
    in_vain: Option<(Position, f64)>,
    /// What to say about that in the log.
    stepped_aside: Option<String>,
    /// Once per failed walk, even if a new one has already begun.
    pub(crate) went_in_circles: bool,
}

/// For tests: a mover that knows nothing of any map.
#[cfg(test)]
impl Default for Mover {
    fn default() -> Self {
        Self::new(Rc::default())
    }
}

/// How long the server may take to carry out a step onto `target`, generously. The
/// server queues a step until the previous one is over, and a step takes longer on
/// slow ground and three times as long diagonally.
/// The closed door on this tile, if it is one that a hand opens: where in the pile
/// it is, and which item.
fn shut_door(knowledge: &Knowledge, world: &World, at: Position) -> Option<(u8, u16)> {
    if !knowledge.is_door(at) {
        return None;
    }
    world.tiles.get(&at)?.iter().enumerate().find_map(|(i, entry)| match entry {
        Entry::Item(item) if knowledge.opens(item.id) => Some((u8::try_from(i).ok()?, item.id)),
        _ => None,
    })
}

/// Whether the bot makes way for this one, and does not fight for it: a player who wants
/// in, an animal that never bites and only follows, and a monster some player is at. An
/// NPC goes back to its place by itself.
pub fn makes_way_for(knowledge: &Knowledge, world: &World, who: &Creature) -> bool {
    let mut players = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.id != world.player_id);
    match who.kind {
        CreatureKind::Player => true,
        CreatureKind::Monster => {
            knowledge.beast(&who.name).is_some_and(|beast| beast.worst_hit == 0)
                || players.any(|p| p.pos.z == who.pos.z && p.pos.distance(who.pos) <= 1)
        }
        CreatureKind::Npc => false,
    }
}

fn same_place(one: Position, other: Position) -> bool {
    one.z == other.z && one.distance(other) <= SAME_PLACE_TILES
}

fn step_patience(world: &World, target: Position, dir: Direction) -> f64 {
    let walking = &world.rules.walking;
    let ground = world.ground_speed(target).unwrap_or(walking.usual_ground).max(1);
    let speed = world.me().map_or(walking.usual_speed, |c| c.speed).max(1);
    let seconds = walking.step_seconds(ground, speed, dir.is_diagonal());
    2.0 + 2.5 * seconds
}

impl Mover {
    pub fn new(knowledge: Rc<Knowledge>) -> Self {
        Self {
            lost_at: None,
            failed_to: Vec::new(),
            no_shelter_until: 0.0,
            was_at: None,
            knowledge,
            route: None,
            goal: None,
            state: MoveState::Idle,
            pending: None,
            blocked: MapTable::default(),
            next_step_at: 0.0,
            paused_until: 0.0,
            braves_fire: false,
            refuge: None,
            burnt: MapTable::default(),
            fears: Vec::new(),
            visits: HashMap::new(),
            direct_failed: false,
            stuck_since: None,
            held_up: None,
            last_progress: 0.0,
            failed_steps: 0,
            via: None,
            climbs: 0,
            shunned: Vec::new(),
            door_asked: None,
            keeps_in: false,
            may_step_aside: false,
            aside: None,
            asides: None,
            in_vain: None,
            stepped_aside: None,
            went_in_circles: false,
        }
    }

    /// Whether one of the last walks was to end as near as this to `pos`, and came to nothing.
    pub fn failed_near(&self, pos: Position, tiles: u32) -> bool {
        self.failed_to.iter().any(|to| to.z == pos.z && to.distance(pos) <= tiles)
    }

    /// Whether it remembers as many of those as it can: time to begin again.
    pub fn failed_often(&self) -> bool {
        self.failed_to.len() >= FAILED_WALKS
    }

    /// Safe where it is: the ways it did not find no longer matter.
    pub fn forget_failures(&mut self) {
        self.failed_to.clear();
        self.no_shelter_until = 0.0;
    }

    /// There is no place to leave from that it has not tried: after a while from the start.
    pub fn no_shelter(&mut self, now: f64) {
        self.failed_to.clear();
        self.no_shelter_until = now + FAILED_SECONDS;
    }

    pub fn may_find_shelter(&self, now: f64) -> bool {
        now >= self.no_shelter_until
    }

    /// Whether it stands at `pos`, with no step from there under way either.
    pub fn stands(&self, pos: Position, now: f64) -> bool {
        self.state != MoveState::Moving && !self.step_under_way(pos, now)
    }

    pub(crate) fn step_under_way(&self, pos: Position, now: f64) -> bool {
        self.pending.as_ref().is_some_and(|step| step.from == pos && now <= step.give_up_at)
    }

    pub fn state(&self) -> &MoveState {
        &self.state
    }

    pub fn goal(&self) -> Option<Position> {
        self.goal.map(|(pos, _)| pos)
    }

    /// Whether its last walk led to this place and came to nothing.
    pub fn no_way_to(&self, pos: Position) -> bool {
        matches!(self.state, MoveState::Failed(_)) && self.failed_to.first() == Some(&pos)
    }

    /// Somebody stands where it wanted to go, and it has come as near as it goes then.
    pub(crate) fn occupied_beside(&self, here: Position) -> bool {
        matches!(self.state, MoveState::Failed(WalkFailure::Occupied))
            && self.failed_to.first().is_some_and(|dest| here.z == dest.z && here.distance(*dest) <= TAKEN_TILES)
    }

    /// Where it is walking, and how close to that it has to come.
    pub fn errand(&self) -> Option<(Position, u32)> {
        self.goal
    }

    /// Walk to within `near` tiles of `dest`.
    pub fn go(&mut self, dest: Position, near: u32, now: f64) {
        self.refuge = None;
        self.goal = Some((dest, near));
        self.state = MoveState::Moving;
        (self.stuck_since, self.held_up) = (None, None);
        self.last_progress = now;
        self.failed_steps = 0;
        self.visits.clear();
        self.direct_failed = false;
        (self.via, self.climbs) = (None, 0);
        self.shunned.clear();
        self.aside = None;
    }

    /// The end of the stretch it cannot walk just now, and how near to that it was to get:
    /// `who_closes` says for whom.
    pub fn held_up(&self) -> Option<(Position, u32)> {
        self.held_up
    }

    /// Where somebody stands in the only way, it may go a few steps back from there with
    /// its next steps: an animal comes along, a player comes in, and the way is free.
    /// Whoever has the time says so again on every look.
    pub fn may_step_aside(&mut self) {
        self.may_step_aside = true;
    }

    /// Whether it has made way for who stands there in vain, or had no room to.
    pub fn made_way_in_vain(&self, at: Position, now: f64) -> bool {
        self.in_vain.is_some_and(|(place, when)| same_place(place, at) && now - when < ASIDE_AGAIN_SECONDS)
    }

    /// That it has just begun to do so, and for whom.
    pub fn stepped_aside(&mut self) -> Option<String> {
        self.stepped_aside.take()
    }

    /// Stand still until `until`, then walk on as if nothing had happened.
    pub fn pause(&mut self, until: f64) {
        self.paused_until = self.paused_until.max(until);
        self.last_progress = self.last_progress.max(until);
    }

    /// Whether it stands still on purpose.
    pub fn pauses(&self, now: f64) -> bool {
        now < self.paused_until
    }

    /// Routes from now on keep out of reach of these wherever there is another way.
    pub fn fear(&mut self, fears: Vec<(Position, u32)>) {
        self.fears = fears;
    }

    pub fn fears(&self) -> &[(Position, u32)] {
        &self.fears
    }

    /// With its next step it goes through fire, where there is no other way. Whoever
    /// runs says so again on every look.
    pub fn braves_fire(&mut self) {
        self.braves_fire = true;
    }

    pub fn take_refuge(&mut self) -> Option<Position> {
        self.refuge.take()
    }

    /// Whether nothing the bot sees or not speaks against this tile: neither the map nor a
    /// step there that was refused a moment ago.
    pub fn may_step(&self, pos: Position) -> bool {
        self.knowledge.allows(pos) && !self.blocked.contains_key(&pos)
    }

    /// Whether it would go through the fire on this tile, if there is one.
    pub fn may_cross(&self, world: &World, pos: Position) -> bool {
        world.crossable(pos) && self.may_enter(world, pos) && !self.burnt.contains_key(&pos)
    }

    fn may_enter(&self, world: &World, pos: Position) -> bool {
        self.may_step(pos) && !(world.conditions.has(Condition::ProtectionZoneBlock) && self.knowledge.is_safe(pos))
    }

    /// From now on, whether a walk ends where the next step would leave safety.
    pub fn keep_in(&mut self, keeps_in: bool) {
        self.keeps_in = keeps_in;
    }

    fn open(&self, world: &World, pos: Position) -> bool {
        (world.walkable(pos) || shut_door(&self.knowledge, world, pos).is_some()) && self.may_enter(world, pos)
    }

    /// Before crossing fire, look beyond sight for dry ground all the way to safety.
    fn dry_refuge(&self, world: &World, here: Position) -> Option<(Position, Vec<Direction>)> {
        if world.conditions.has(Condition::ProtectionZoneBlock) || !self.knowledge.is_safe(self.goal()?) {
            return None;
        }
        let dry = |p| if world.sees(p) { self.open(world, p) } else { !here.is_adjacent(p) && self.may_step(p) };
        let safe = |p| self.knowledge.is_safe(p) && (!world.sees(p) || world.standable(p));
        let diagonal = world.rules.walking.diagonal_steps;
        crate::pathfind::search(here, MAX_SEARCH_NODES, diagonal, |p| dry(p).then_some(0), safe, |_| 0)
    }

    /// The monster but for which there would be a way in sight to within `to.1` tiles of
    /// `to.0`. Nobody, if there is one.
    pub fn who_closes(&self, world: &World, to: (Position, u32)) -> Option<u32> {
        self.who_is_between(world, to, |c| c.kind == CreatureKind::Monster)
    }

    /// The same for all those `counts` says yes to.
    fn who_is_between(
        &self,
        world: &World,
        (to, near): (Position, u32),
        counts: impl Fn(&Creature) -> bool,
    ) -> Option<u32> {
        let here = world.pos.filter(|here| here.z == to.z)?;
        let one = |c: &&Creature| c.id != world.player_id && c.pos.z == here.z && counts(c);
        // With none in sight there is nothing to search for.
        world.visible_creatures().find(one)?;
        let open = |p: Position| self.open(world, p);
        let foe = |p: Position| world.creature_at(p).filter(one).filter(|_| world.walkable_when_left(p));
        let past_them = |p: Position| open(p) || (self.may_step(p) && foe(p).is_some());
        let diagonal = world.rules.walking.diagonal_steps;
        if find_path(here, to, near, MAX_SEARCH_NODES, diagonal, open).is_some() {
            return None;
        }
        let way = find_path(here, to, near, MAX_SEARCH_NODES, diagonal, past_them)?;
        let mut at = here;
        let mut tiles = way.into_iter().filter_map(|dir| at.step(dir).inspect(|next| at = *next));
        tiles.find(|p| !open(*p)).and_then(foe).map(|c| c.id)
    }

    /// No time for manners: whatever pause was asked for is over.
    pub fn hurry(&mut self) {
        self.paused_until = 0.0;
    }

    /// Forget the goal. The step already under way finishes on the server.
    /// As if the walk were over: tests of what comes after one.
    #[cfg(test)]
    pub(crate) fn fail_for_tests(&mut self, why: WalkFailure) {
        self.fail(why);
    }

    #[cfg(test)]
    pub(crate) fn arrive_for_tests(&mut self) {
        let goal = self.goal.map(|(pos, _)| pos).unwrap_or_default();
        self.stop();
        self.state = MoveState::Arrived(goal);
    }

    pub fn stop(&mut self) {
        self.refuge = None;
        self.route = None;
        self.goal = None;
        self.state = MoveState::Idle;
        (self.stuck_since, self.held_up) = (None, None);
        self.via = None;
        self.aside = None;
    }

    /// Where to head for right now: the destination itself when it is on the screen,
    /// otherwise a point further along the route there.
    fn target(
        &mut self,
        pos: Position,
        dest: Position,
        near: u32,
        world: &World,
        rng: &mut Rng,
    ) -> Result<(Position, u32), WalkFailure> {
        let sight = &world.rules.sight;
        if within(sight, pos, dest, DIRECT_MARGIN) && !self.direct_failed {
            self.route = None;
            return Ok((dest, near));
        }
        // The furthest point of the route that is still on the screen without the
        // route having left it in between: a later stretch may pass close by on the
        // other side of a wall.
        let ahead = |route: &Route| {
            let points = route.points.iter().enumerate().skip(route.cursor);
            points.take_while(|(_, p)| within(sight, pos, **p, ROUTE_MARGIN)).map(|(i, _)| i).last()
        };
        // No route yet, a route to somewhere else, or the bot was moved off it.
        let shut_out = world.conditions.has(Condition::ProtectionZoneBlock);
        if !self.route.as_ref().is_some_and(|r| r.dest == dest && r.shut_out == shut_out && ahead(r).is_some()) {
            let whim = rng.next_u64();
            let points = if shut_out {
                // The next passage, if any, is already the destination on this floor.
                self.knowledge.stretch(pos, dest, near, whim, &fears_on_floor(&self.fears, pos.z), true)
            } else {
                self.knowledge.route_fearing(pos, dest, near, whim, &self.fears)
            }
            .ok_or(WalkFailure::UnknownWay)?;
            self.route = Some(Route { dest, shut_out, points, cursor: 0 });
        }
        let route = self.route.as_mut().ok_or(WalkFailure::NoRoute)?;
        let index = ahead(route).ok_or(WalkFailure::Lost)?;
        route.cursor = index;
        // The end of the route is in sight: from here it is the destination that counts.
        if index + 1 == route.points.len() {
            return Ok((dest, near));
        }
        Ok((route.points[index], 1))
    }

    /// Goes through the passage the bot stands next to: a step onto the stairs,
    /// which no walk takes by accident, or a hand on the ladder.
    fn take(&mut self, link: Link, pos: Position, world: &World, now: f64, rng: &mut Rng, out: &mut Vec<Deed>) {
        // It would not let the bot through a moment ago: another way, if there is one.
        if self.blocked.contains_key(&link.at) || self.climbs >= LADDER_TRIES {
            self.shunned.push(link.at);
            (self.via, self.climbs) = (None, 0);
            return;
        }
        match link.how {
            Passage::Step => {
                let Some(dir) = pos.direction_to(link.at) else { return };
                out.push(Deed::Walk(dir));
                let give_up_at = now + step_patience(world, link.at, dir);
                self.pending = Some(Pending { from: pos, target: link.at, give_up_at });
            }
            Passage::Use(item) => {
                let pile = world.tiles.get(&link.at);
                let found = pile.and_then(|pile| pile.iter().position(|e| matches!(e, Entry::Item(i) if i.id == item)));
                let Some(stack) = found.and_then(|i| u8::try_from(i).ok()) else {
                    return self.fail(WalkFailure::MissingPassage);
                };
                out.push(Deed::UseItem { at: Place::Ground { pos: link.at, stack }, item_id: item, index: 0 });
                // Counted as a step that failed until the bot finds itself elsewhere.
                self.failed_steps += 1;
                self.climbs += 1;
                self.next_step_at = now + rng.range(0.8, 1.4);
            }
        }
    }

    /// On with the walk, by way of `aside` if there is one, with nothing held against it.
    fn walks_afresh(&mut self, aside: Option<Position>) {
        (self.aside, self.via) = (aside, None);
        (self.stuck_since, self.held_up, self.direct_failed, self.route) = (None, None, false, None);
        self.visits.clear();
    }

    /// Sets out for a place to wait until the way to `to` is free again, if somebody it makes
    /// way for is all that closes it: some steps from there, each time a little further. (It
    /// remembers one such place only. And if somebody closes the way it has chosen, the
    /// walk there may lead through what it fears, as any walk does that has no other way.)
    fn makes_way(
        &mut self,
        world: &World,
        (dest, near): (Position, u32),
        to: (Position, u32),
        now: f64,
        rng: &mut Rng,
    ) -> bool {
        let Some(here) = world.pos else { return false };
        let who = self.who_is_between(world, to, |c| c.kind != CreatureKind::Npc);
        let who = who.and_then(|id| world.creatures.get(&id)).filter(|who| makes_way_for(&self.knowledge, world, who));
        let Some(who) = who else { return false };
        // How often it has done so for this place.
        let lately = self.asides.filter(|(at, _, last)| same_place(*at, who.pos) && now - last < ASIDE_AGAIN_SECONDS);
        let (place, times) = lately.map_or((who.pos, 0), |(at, times, _)| (at, times));
        // Not where the map knows another way round.
        let route = self.knowledge.route_fearing(here, dest, near, 0, &[(who.pos, 0)]);
        if route.is_some_and(|tiles| !tiles.contains(&who.pos)) {
            return false;
        }
        if times >= ASIDES {
            self.in_vain = Some((who.pos, now));
            return false;
        }
        // Any nearer, whoever comes along would still stand in the way. And not by a long
        // way round.
        let wanted = 3 + times;
        let feared = fears_on_floor(&self.fears, here.z);
        let (mut seen, mut from) = (vec![here], 0);
        for _ in 0..wanted + 3 {
            for i in std::mem::replace(&mut from, seen.len())..seen.len() {
                let at = seen[i];
                for tile in Direction::ALL.into_iter().filter_map(|dir| at.step(dir)) {
                    if !seen.contains(&tile) && self.open(world, tile) && !feared(tile) {
                        seen.push(tile);
                    }
                }
            }
        }
        let sheltered = self.keeps_in && self.knowledge.is_safe(here);
        let may_stop = |p: Position| {
            world.standable(p) && self.knowledge.standable(p) && (!sheltered || self.knowledge.is_safe(p))
        };
        seen.retain(|p| *p != here && may_stop(*p));
        let off = |p: &Position| p.distance(who.pos).abs_diff(wanted);
        let nearest = seen.iter().map(off).min();
        seen.retain(|p| Some(off(p)) == nearest);
        let Some(spot) = rng.pick(&seen).copied() else {
            self.in_vain = Some((who.pos, now));
            return false;
        };
        let what = if who.kind == CreatureKind::Player { "a player".to_string() } else { who.name.to_lowercase() };
        let which = if self.knowledge.is_door(who.pos) { "doorway" } else { "only way" };
        self.stepped_aside = Some(format!("steps aside, somebody stands in the {which} ({what})"));
        self.asides = Some((place, times + 1, now));
        self.walks_afresh(Some(spot));
        true
    }

    /// What to write in the log about a walk that came to nothing.
    pub fn trouble(&self) -> Option<String> {
        let (MoveState::Failed(why), Some((at, dest))) = (&self.state, self.lost_at) else { return None };
        let spot = |p: Position| format!("{},{},{}", p.x, p.y, p.z);
        Some(format!("{}: from {} to {}", why.words(), spot(at), spot(dest)))
    }

    fn fail(&mut self, why: WalkFailure) {
        if let Some(to) = self.goal() {
            self.failed_to.truncate(FAILED_WALKS - 1);
            self.failed_to.insert(0, to);
        }
        self.lost_at = self.was_at.zip(self.via.map(|link| link.at).or(self.goal.map(|(dest, _)| dest)));
        self.route = None;
        self.goal = None;
        self.state = MoveState::Failed(why);
    }

    pub fn on_event(&mut self, event: &Event, now: f64, rng: &mut Rng) {
        match event {
            Event::WalkRefused => {
                if let Some(pending) = self.pending.take() {
                    // It has not been in that fire.
                    self.burnt.remove(&pending.target);
                    self.blocked.insert(pending.target, now + BLOCKED_SECONDS);
                    self.failed_steps += 1;
                }
                // A person notices and reconsiders; they do not retry within a frame.
                self.next_step_at = now + rng.range(0.3, 0.9);
            }
            Event::SelfMoved { to, .. } => {
                let visits = self.visits.entry(*to).or_default();
                *visits = visits.saturating_add(1);
                self.pending = None;
                self.last_progress = now;
                self.failed_steps = 0;
            }
            _ => {}
        }
    }

    pub fn tick(&mut self, world: &World, now: f64, rng: &mut Rng, out: &mut Vec<Deed>) {
        let braves_fire = std::mem::take(&mut self.braves_fire);
        let may_step_aside = std::mem::take(&mut self.may_step_aside);
        // Also while it stands and fights: the way out it looks for may be open again.
        self.blocked.retain(|_, until| *until > now);
        self.burnt.retain(|_, until| *until > now);
        let (Some((dest, near)), Some(pos)) = (self.goal, world.pos) else { return };
        let shut_out = world.conditions.has(Condition::ProtectionZoneBlock);
        if shut_out && self.knowledge.is_safe(dest) {
            return self.stop();
        }
        let before = self.was_at.replace(pos);
        if let Some(pending) = &self.pending {
            if pos != pending.from {
                self.pending = None;
            } else if now > pending.give_up_at {
                // Neither confirmed nor refused: treat it as lost.
                self.burnt.remove(&pending.target);
                self.blocked.insert(pending.target, now + BLOCKED_SECONDS);
                self.failed_steps += 1;
                self.pending = None;
            } else {
                return;
            }
        }
        // Out of the way of somebody first, and a moment there: then on, as if nothing had been.
        if let Some(spot) = self.aside {
            let taken = world.creature_at(spot).is_some_and(|c| c.id != world.player_id);
            // Stairs or a teleport: that is another place.
            let moved = before.is_some_and(|before| before.z != pos.z || before.distance(pos) > 1);
            if spot == pos {
                self.pause(now + rng.range(2.0, 4.0) + self.asides.map_or(0.0, |(_, times, _)| f64::from(times)));
            }
            if spot == pos || taken || moved || !may_step_aside {
                self.walks_afresh(None);
            }
        }
        // It has got through there.
        self.asides = self.asides.filter(|(place, ..)| *place != pos);
        self.in_vain = self.in_vain.filter(|(place, _)| *place != pos);
        let (dest, near) = self.aside.map_or((dest, near), |spot| (spot, 0));
        if pos.z == dest.z && pos.distance(dest) <= near {
            self.goal = None;
            self.state = MoveState::Arrived(dest);
            return;
        }
        // A step the server keeps refusing for a reason the bot cannot see must not
        // be retried for ever.
        if self.failed_steps >= MAX_FAILED_STEPS || now - self.last_progress > NO_PROGRESS_SECONDS {
            return self.fail(WalkFailure::NoProgress);
        }
        if self.visits.get(&pos).is_some_and(|n| *n >= MAX_VISITS) {
            self.went_in_circles = true;
            return self.fail(WalkFailure::Circles);
        }
        if now < self.next_step_at || now < self.paused_until {
            return;
        }
        // Nobody walks onto the exact tile someone else is standing on.
        if near == 0
            && pos.z == dest.z
            && pos.distance(dest) <= TAKEN_TILES
            && world.creature_at(dest).is_some_and(|c| c.id != world.player_id)
        {
            return self.fail(WalkFailure::Occupied);
        }
        // Another floor, or a part of this one that only stairs lead to: first to
        // the passage that leads there.
        // One passage is chosen and kept to until the bot is through it.
        let kept = self.via.filter(|link| link.at.z == pos.z && !self.shunned.contains(&link.at));
        let via = match kept {
            Some(link) => Some(link),
            None => match self.knowledge.way(pos, dest, near, &self.shunned) {
                Way::Here => None,
                Way::Through(link) => Some(link),
                // In plain sight the eyes may know better than the map.
                Way::None if within(&world.rules.sight, pos, dest, DIRECT_MARGIN) => None,
                Way::None => return self.fail(WalkFailure::UnknownWay),
            },
        };
        if shut_out && via.is_some_and(|link| self.knowledge.is_safe(link.at) || self.knowledge.is_safe(link.to)) {
            return self.stop();
        }
        if via != self.via {
            (self.via, self.climbs) = (via, 0);
        }
        // A step is taken from the next tile; a hand reaches as far as the rules say.
        let reach = |link: &Link| match link.how {
            Passage::Step => 1,
            Passage::Use(_) => world.rules.things.reach,
        };
        let sheltered = self.keeps_in && self.knowledge.is_safe(pos);
        if let Some(link) = via.filter(|link| pos.z == link.at.z && pos.distance(link.at) <= reach(link)) {
            if sheltered {
                return self.stop();
            }
            return self.take(link, pos, world, now, rng, out);
        }
        let (dest, near) = via.map_or((dest, near), |link| (link.at, 1));
        let (target, target_near) = match self.target(pos, dest, near, world, rng) {
            Ok(target) => target,
            Err(why) => return self.fail(why),
        };
        // What the bot sees decides, but never against what the map says: a tile the
        // map marks as a teleport or a hole stays one, whatever it looks like. A
        // closed door that a hand opens is no wall.
        let knowledge = self.knowledge.clone();
        let open = |p: Position| self.open(world, p);
        // Round what the bot fears where there is a way round, on the short
        // stretches too. Already in it, or bound for it, there is nothing to go round.
        let feared = fears_on_floor(&self.fears, pos.z);
        let careful = !self.fears.is_empty() && !feared(pos) && !feared(target);
        let diagonal = world.rules.walking.diagonal_steps;
        let round =
            careful.then(|| find_path(pos, target, target_near, MAX_SEARCH_NODES, diagonal, |p| open(p) && !feared(p)));
        let mut path =
            round.flatten().or_else(|| find_path(pos, target, target_near, MAX_SEARCH_NODES, diagonal, open));
        let burns = |p: Position| !world.walkable(p) && self.may_cross(world, p);
        // Without a fire in sight the same search would end the same way.
        if path.is_none() && braves_fire && world.tiles.keys().any(|p| p.z == pos.z && burns(*p)) {
            if let Some((at, dry)) = self.dry_refuge(world, pos) {
                if self.goal() != Some(at) {
                    self.go(at, 0, now);
                    self.refuge = Some(at);
                }
                path = Some(dry);
            } else {
                let extra = |p| if burns(p) { Some(FIRE_STEPS * STRAIGHT_COST) } else { open(p).then_some(0) };
                path = find_path_by(pos, target, target_near, MAX_SEARCH_NODES, diagonal, extra);
            }
        }
        match path.as_deref() {
            Some(steps @ [first, ..]) => {
                (self.stuck_since, self.held_up) = (None, None);
                let Some(target) = pos.step(*first) else { return };
                if sheltered && !self.knowledge.is_safe(target) {
                    return self.stop();
                }
                if let Some((stack, item_id)) = shut_door(&self.knowledge, world, target) {
                    // A hand on the handle first; the step follows when it is open.
                    // A door already asked takes its time: no second push.
                    if self.door_asked.is_some_and(|(at, when)| at == target && now - when < DOOR_SECONDS) {
                        return;
                    }
                    out.push(Deed::UseItem { at: Place::Ground { pos: target, stack }, item_id, index: 0 });
                    self.door_asked = Some((target, now));
                    self.failed_steps += 1;
                    self.next_step_at = now + rng.range(0.4, 0.9);
                    return;
                }
                if !world.walkable(target) {
                    self.burnt.insert(target, now + BURNT_SECONDS);
                }
                out.push(Deed::Walk(*first));
                self.pending =
                    Some(Pending { from: pos, target, give_up_at: now + step_patience(world, target, *first) });
                // Keep the detour if this step takes the destination or waypoint
                // past its margin. A new route from there may turn us straight back.
                let (aim, margin) = match &self.route {
                    Some(route) => (route.points[route.cursor], ROUTE_MARGIN),
                    None => (dest, DIRECT_MARGIN),
                };
                if !within(&world.rules.sight, target, aim, margin) {
                    let detour = steps.iter().scan(pos, |at, dir| {
                        *at = at.step(*dir)?;
                        Some(*at)
                    });
                    let route =
                        self.route.get_or_insert_with(|| Route { dest, shut_out, points: Vec::new(), cursor: 0 });
                    route.points.splice(..route.cursor, detour);
                    route.cursor = 0;
                }
            }
            Some([]) if target == dest && via.is_none() => {
                self.goal = None;
                self.state = MoveState::Arrived(dest);
            }
            // Already at this point of the route; the next tick aims further.
            Some([]) => {}
            None => {
                // Someone may be standing in the way: wait a little before giving up.
                let since = *self.stuck_since.get_or_insert(now);
                if now - since > HELD_SECONDS && self.aside.is_none() {
                    self.held_up = Some((target, target_near));
                }
                if self.aside.is_some() {
                    if now - since > DIRECT_PATIENCE_SECONDS {
                        self.walks_afresh(None);
                    }
                } else if target == dest && !self.direct_failed && now - since > DIRECT_PATIENCE_SECONDS {
                    // Near, but not by any way in sight: around the block, then.
                    self.direct_failed = true;
                    self.stuck_since = None;
                } else if now - since > NO_WAY_SECONDS {
                    if may_step_aside && self.makes_way(world, (dest, near), (target, target_near), now, rng) {
                        return;
                    }
                    // Nobody can be pushed aside: worth telling from a real dead end.
                    let someone = world
                        .visible_creatures()
                        .any(|c| c.id != world.player_id && c.blocks_path && knowledge.is_door(c.pos));
                    self.fail(if someone { WalkFailure::Doorway } else { WalkFailure::NoWay });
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

    /// What the bot sees of one floor of a drawn map, standing at `me`. A closed
    /// door is a thing the world's own files do not describe: not to be walked on.
    fn sight(floors: &[(u8, &[&str])], me: Position, opened: &[Position]) -> World {
        use crate::knowledge::tests::{LADDER, SHUT_DOOR};
        use ot_game::report::TileData;
        use ot_game::Report;
        use ot_game::{Item, Thing};
        let item = |id| Thing::Item(Item { id, subtype: None });
        let mut world = World::new(crate::world::tests::item_types(), crate::profile::rules());
        let rows = floors.iter().find(|(z, _)| *z == me.z).expect("a floor that was drawn").1;
        let mut tiles = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                let pos = Position::new(100 + x as u16, 100 + y as u16, me.z);
                let mut things = vec![item(100)];
                match c {
                    '#' => things.push(item(1000)),
                    'H' => things.push(item(LADDER)),
                    '~' => things.push(item(crate::world::tests::FIRE)),
                    'D' | 'o' if !opened.contains(&pos) => things.push(item(SHUT_DOOR)),
                    _ => {}
                }
                if pos == me {
                    things.push(crate::world::tests::creature(crate::world::tests::ME, "Me", true, 0));
                }
                tiles.push(TileData { pos, things });
            }
        }
        let mut events = Vec::new();
        let me_appears = Report::SelfAppear { player_id: crate::world::tests::ME, can_report_bugs: false };
        world.apply(me_appears, 0.0, &mut events);
        world.apply(Report::MapDescription { center: me, tiles }, 0.0, &mut events);
        world
    }

    /// Plays the server for a walk through a drawn map: steps are taken, stairs and
    /// ladders lead where they lead, walls and closed doors refuse, a door that is
    /// used opens. Says how the walk ended, where it went and what the bot did.
    fn walk(floors: &[(u8, &[&str])], from: Position, to: Position) -> (MoveState, Vec<Position>, Vec<Deed>) {
        use crate::knowledge::tests::{storeys, SHUT_DOOR};
        let knowledge = Rc::new(storeys(floors));
        let mut mover = Mover::new(knowledge.clone());
        let (mut rng, mut now, mut me) = (Rng::seeded(5), 0.0, from);
        let (mut opened, mut trail, mut asked) = (Vec::new(), Vec::new(), Vec::new());
        let drawn = |p: Position| {
            let rows = floors.iter().find(|(z, _)| *z == p.z).map(|(_, rows)| *rows)?;
            rows.get(usize::from(p.y - 100))?.chars().nth(usize::from(p.x - 100))
        };
        mover.go(to, 0, now);
        while now < 120.0 && *mover.state() == MoveState::Moving {
            let world = sight(floors, me, &opened);
            let mut out = Vec::new();
            mover.tick(&world, now, &mut rng, &mut out);
            for msg in out {
                let before = me;
                match &msg {
                    Deed::Walk(dir) => {
                        let target = me.step(*dir).expect("a step on the map");
                        let shut = matches!(drawn(target), Some('D' | 'o')) && !opened.contains(&target);
                        if drawn(target).is_none_or(|c| c == '#') || shut {
                            mover.on_event(&Event::WalkRefused, now, &mut rng);
                        } else {
                            let stairs = knowledge.links().find(|l| l.at == target && l.how == Passage::Step);
                            me = stairs.map_or(target, |l| l.to);
                        }
                    }
                    Deed::UseItem { at: Place::Ground { pos, .. }, item_id, .. } if *item_id == SHUT_DOOR => {
                        opened.push(*pos)
                    }
                    Deed::UseItem { at: Place::Ground { pos, .. }, item_id, .. } => {
                        let ladder = knowledge.links().find(|l| l.at == *pos && l.how == Passage::Use(*item_id));
                        me = ladder.map_or(me, |l| l.to);
                    }
                    _ => {}
                }
                if me != before {
                    mover.on_event(&Event::SelfMoved { from: before, to: me }, now, &mut rng);
                    trail.push(me);
                }
                asked.push(msg);
            }
            now += 0.1;
        }
        (mover.state().clone(), trail, asked)
    }

    /// A bot inside and somebody who stands in the only door, on a map seen as far as the bot
    /// sees. It wants to get to the other side.
    struct ShutIn<'a> {
        floors: &'a [(u8, &'a [&'a str])],
        mover: Mover,
        rng: Rng,
        now: f64,
        me: Position,
        door: Position,
        to: Position,
        who: (u32, &'a str, Position),
        /// Comes along and stops beside the bot, a step a second.
        follows: bool,
        has_time: bool,
        told: Vec<String>,
        /// How far from the door it really got, for each time it said that it steps aside.
        went: Vec<u32>,
    }

    const SHOP: [&str; 9] = [
        "##############################",
        "##########..........##########",
        "##########..........##########",
        "##########..........##########",
        "###############D##############",
        "#............................#",
        "#............................#",
        "#............................#",
        "##############################",
    ];
    const IN_THE_SHOP: [Position; 3] =
        [Position::new(115, 103, 7), Position::new(115, 104, 7), Position::new(115, 107, 7)];
    const DOG: u32 = 0x4000_0001;
    const PLAYER: u32 = 0x1000_0010;

    impl<'a> ShutIn<'a> {
        /// With `me` right before the `door`.
        fn new(floors: &'a [(u8, &'a [&'a str])], [me, door, to]: [Position; 3], who: (u32, &'a str)) -> Self {
            use crate::knowledge::{tests::storeys, Beast};
            let mut knowledge = storeys(floors);
            let beast = |worst_hit| Beast {
                health: 20,
                worst_hit,
                hardest: worst_hit,
                damage_per_second: f64::from(worst_hit),
                experience: 0,
                drops: false,
            };
            knowledge.add_beast("Dog", beast(0));
            knowledge.add_beast("Wolf", beast(20));
            let mut mover = Mover::new(Rc::new(knowledge));
            mover.go(to, 0, 0.0);
            let who = (who.0, who.1, door);
            let (rng, told, went) = (Rng::seeded(5), Vec::new(), Vec::new());
            Self { floors, mover, rng, now: 0.0, me, door, to, who, follows: false, has_time: true, told, went }
        }

        fn shop(id: u32, name: &'a str) -> Self {
            Self::new(&[(7, &SHOP)], IN_THE_SHOP, (id, name))
        }

        /// A tenth of a second, with these in sight besides.
        fn tick(&mut self, others: &[Position]) {
            let mut world = sight(self.floors, self.me, &[self.door]);
            let who = self.who;
            let others = others.iter().zip(DOG + 1..).map(|(at, id)| (id, "Wolf", *at));
            for (id, name, pos) in others.chain([who]) {
                let thing = crate::world::tests::creature(id, name, true, 0);
                world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, self.now, &mut Vec::new());
            }
            let (seen, me) = (world.rules.sight, self.me);
            world.tiles.retain(|p, _| within(&seen, me, *p, 0));
            if self.has_time {
                self.mover.may_step_aside();
            }
            let mut out = Vec::new();
            self.mover.tick(&world, self.now, &mut self.rng, &mut out);
            if let Some(told) = self.mover.stepped_aside() {
                self.told.push(told);
                self.went.push(0);
            }
            for deed in out {
                let Deed::Walk(dir) = deed else { continue };
                let from = self.me;
                self.me = from.step(dir).expect("a step on the map");
                assert_ne!(self.me, self.who.2, "nobody walks through anybody");
                self.mover.on_event(&Event::SelfMoved { from, to: self.me }, self.now, &mut self.rng);
            }
            if let Some(went) = self.went.last_mut().filter(|_| self.me.y <= self.door.y) {
                *went = self.me.distance(self.door).max(*went);
            }
            self.now += 0.1;
            let (me, other) = (self.me, self.who.2);
            if self.follows && ((self.now * 10.0).round() as u32).is_multiple_of(10) && other.distance(me) > 1 {
                let diagonal = world.rules.walking.diagonal_steps;
                let way = find_path(other, me, 1, MAX_SEARCH_NODES, diagonal, |p| world.walkable(p));
                self.who.2 = way.and_then(|way| other.step(*way.first()?)).unwrap_or(other);
            }
        }

        /// Until the walk has ended: how, what it told, and how far it went for that.
        fn ends(&mut self) -> (MoveState, Vec<String>, Vec<u32>) {
            let end = self.now + 120.0;
            while self.now < end && *self.mover.state() == MoveState::Moving {
                self.tick(&[]);
            }
            (self.mover.state().clone(), self.told.clone(), self.went.clone())
        }

        fn until_it_steps_aside(mut self) -> Self {
            while self.told.is_empty() && self.now < 60.0 {
                self.tick(&[]);
            }
            assert_eq!(self.told.len(), 1);
            self
        }
    }

    #[test]
    fn it_steps_aside_for_who_follows_it_into_the_only_door_and_gets_out() {
        let out = MoveState::Arrived(Position::new(115, 107, 7));
        let shut = MoveState::Failed(WalkFailure::Doorway);
        let ends =
            |id: u32, name: &str, has_time: bool| ShutIn { follows: true, has_time, ..ShutIn::shop(id, name) }.ends();
        let told = |who: &str| vec![format!("steps aside, somebody stands in the doorway ({who})")];
        assert_eq!(ends(DOG, "Dog", true), (out.clone(), told("dog"), vec![3]));
        // A player who wants in is let in, and nobody's name is told.
        assert_eq!(ends(PLAYER, "Ana", true), (out, told("a player"), vec![3]));
        // In a fight or on the run it does nothing of the kind.
        assert_eq!(ends(DOG, "Dog", false), (shut.clone(), Vec::new(), Vec::new()));
        // Nor for what bites.
        assert_eq!(ends(DOG, "Wolf", true), (shut, Vec::new(), Vec::new()));
    }

    #[test]
    fn it_steps_aside_three_times_for_one_place_and_then_not_for_ten_minutes() {
        let mut shop = ShutIn::shop(DOG, "Dog");
        let (ended, _, went) = shop.ends();
        assert_eq!((ended, went), (MoveState::Failed(WalkFailure::Doorway), vec![3, 4, 5]));
        // It is sent there again and again.
        let last = shop.now;
        while shop.now < last + 700.0 {
            if *shop.mover.state() != MoveState::Moving {
                shop.mover.go(shop.to, 0, shop.now);
            }
            shop.tick(&[]);
            assert!(shop.told.len() == 3 || shop.now > last + 580.0, "after {} seconds", shop.now - last);
        }
        assert_eq!(shop.told.len(), 6);
        // Once it has got through, the count begins anew.
        let mut shop = ShutIn { follows: true, ..ShutIn::shop(DOG, "Dog") };
        for times in 1..=4 {
            shop.ends();
            assert_eq!((shop.me, shop.told.len()), (shop.to, times));
            (shop.me, shop.who.2) = (Position::new(115, 103, 7), shop.door);
            shop.mover.go(shop.to, 0, shop.now);
        }
    }

    #[test]
    fn it_does_not_step_aside_where_there_is_another_way_round() {
        // The other door is further off than the bot sees.
        let mut rows = SHOP;
        for row in &mut rows[1..4] {
            *row = "#...................##########";
        }
        rows[4] = "#D#############D##############";
        assert_eq!(ShutIn::new(&[(7, &rows)], IN_THE_SHOP, (DOG, "Dog")).ends().1, Vec::<String>::new());
    }

    #[test]
    fn a_detour_can_take_the_destination_out_of_direct_reach() {
        // Five tiles north, but the near exit is taken. One step south puts
        // the destination beyond direct reach, and the map says to go north.
        let rows = [".....", ".###.", ".###.", ".###.", ".###.", ".###.", "....."];
        let at = |y| Position::new(100, y, 7);
        let floors = [(7, &rows[..])];
        let mut shop = ShutIn::new(&floors, [at(105), at(101), at(100)], (PLAYER, "Ana"));
        assert_eq!(shop.ends().0, MoveState::Arrived(at(100)));
    }

    #[test]
    fn it_keeps_the_same_detour_on_the_way_to_the_stairs() {
        use crate::knowledge::tests::on;

        let rows = ["#####", "^....", ".###.", ".###.", ".###.", ".###.", ".###.", "....."];
        let floors: [(u8, &[&str]); 2] = [(7, &rows), (6, &[".", "v"])];
        let mut shop = ShutIn::new(&floors, [on(0, 6, 7), on(0, 2, 7), on(0, 0, 6)], (PLAYER, "Ana"));
        // ShutIn plays only the steps on this floor, up to and onto the stairs.
        let stairs = on(0, 1, 7);
        while shop.me != stairs && shop.now < 5.0 {
            shop.tick(&[]);
        }
        assert_eq!(shop.me, stairs);
    }

    #[test]
    fn a_detour_away_from_the_waypoint_does_not_turn_straight_back() {
        // The street runs west. Somebody stands in the near exit, so the first
        // steps have to lead east, away from the point picked on the street.
        let rows = [
            "...................",
            ".............####.#",
            "...........####....",
            "#########.####.....",
            "#######.........###",
        ];
        let at = |x, y| Position::new(x, y, 7);
        let (here, exit, to) = (at(109, 104), at(109, 103), at(100, 102));
        let floors = [(7, &rows[..])];
        let mut shop = ShutIn::new(&floors, [here, exit, to], (PLAYER, "Ana"));
        assert_eq!(shop.ends().0, MoveState::Arrived(to));
    }

    #[test]
    fn it_does_not_step_aside_into_what_it_fears() {
        let at = |x, y| Position::new(x, y, 7);
        let beside = vec![(at(110, 102), 4), (at(120, 102), 4)];
        let mut shop = ShutIn::shop(DOG, "Dog");
        shop.mover.fear(beside.clone());
        while shop.now < 60.0 && *shop.mover.state() == MoveState::Moving {
            shop.tick(&[]);
            assert_eq!(shop.me.x, 115, "straight back is the only way it does not fear");
        }
        assert_eq!(shop.told.len(), 3);
        // With no such place at all it stays where it is.
        let mut shop = ShutIn::shop(DOG, "Dog");
        shop.mover.fear([beside, vec![(at(115, 100), 2)]].concat());
        assert_eq!(shop.ends().1, Vec::<String>::new());
    }

    #[test]
    fn it_steps_aside_to_what_is_near_and_not_a_long_way_round() {
        let rows = [
            "############",
            "#......#####",
            "#.##########",
            "#.##########",
            "#.....D....#",
            "####.#######",
            "############",
        ];
        let floors: [(u8, &[&str]); 1] = [(7, &rows)];
        let places = [105, 106, 109].map(|x| Position::new(x, 104, 7));
        let passage = ShutIn::new(&floors, places, (DOG, "Dog")).until_it_steps_aside();
        // Behind the wall there is a place as far from the dog as it likes: twelve steps away.
        assert!(passage.mover.aside.is_some_and(|spot| spot.x == 104 && spot.y >= 104), "{:?}", passage.mover.aside);
    }

    #[test]
    fn somebody_on_the_spot_it_steps_aside_to_does_not_end_the_walk() {
        let mut shop = ShutIn::shop(DOG, "Dog").until_it_steps_aside();
        let spot = shop.mover.aside.expect("it says so");
        for _ in 0..30 {
            shop.tick(&[spot]);
        }
        assert_eq!(*shop.mover.state(), MoveState::Moving);
    }

    #[test]
    fn moved_elsewhere_while_it_steps_aside_it_goes_on_from_there() {
        // To where it was going.
        let mut shop = ShutIn::shop(DOG, "Dog").until_it_steps_aside();
        shop.me = shop.to;
        shop.tick(&[]);
        assert_eq!(*shop.mover.state(), MoveState::Arrived(shop.to));
        // To the other side of the door, which is free now.
        let mut shop = ShutIn::shop(DOG, "Dog").until_it_steps_aside();
        (shop.me, shop.who.2) = (Position::new(108, 106, 7), Position::new(101, 107, 7));
        while shop.now < 60.0 && *shop.mover.state() == MoveState::Moving {
            shop.tick(&[]);
            assert!(shop.me.y > 104, "back in again: {:?}", shop.me);
        }
        assert_eq!(shop.me, shop.to);
    }

    #[test]
    fn on_its_way_to_the_stairs_it_steps_aside_too() {
        let here = ["############", "#.....#....#", "#.....D....#", "#.....##^..#", "########...#", "############"];
        let above = ["############", "#..........#", "#..........#", "########v###", "############", "############"];
        let places = [Position::new(105, 102, 7), Position::new(106, 102, 7), Position::new(102, 101, 6)];
        assert_eq!(ShutIn::new(&[(7, &here), (6, &above)], places, (DOG, "Dog")).ends().2, [3, 4, 5]);
    }

    #[test]
    fn who_is_in_the_way_of_a_step_aside_does_not_close_the_way() {
        let at = |x| Position::new(x, 101, 7);
        let floors: [(u8, &[&str]); 1] = [(7, &["###########", "#.....D...#", "###########"])];
        let mut passage = ShutIn::new(&floors, [at(105), at(106), at(109)], (DOG, "Dog"));
        passage = passage.until_it_steps_aside();
        for _ in 0..14 {
            passage.tick(&[Position::new(104, 101, 7)]);
            assert_eq!(passage.mover.held_up(), None);
        }
    }

    #[test]
    fn it_steps_aside_by_any_step_it_can_take_and_never_onto_its_own_tile() {
        let mut rows = ["##########", "#....#####", "#....#####", "#####.D..#", "##########"];
        let places = [105, 106, 108].map(|x| Position::new(x, 103, 7));
        assert_eq!(
            ShutIn::new(&[(7, &rows)], places, (DOG, "Dog")).ends().2,
            [3, 4, 5],
            "the way back is a diagonal step"
        );
        // At the end of a passage it stands well enough, and nowhere else.
        (rows[1], rows[2], rows[3]) = ("##########", "##########", "####..D..#");
        let places = [104, 106, 108].map(|x| Position::new(x, 103, 7));
        assert_eq!(ShutIn::new(&[(7, &rows)], places, (DOG, "Dog")).ends().1, Vec::<String>::new());
    }

    #[test]
    fn it_knows_who_stands_in_the_only_way() {
        use crate::knowledge::tests::knowledge;
        use crate::world::tests::creature;
        let who_closes = |rows: &[&str], id: u32| {
            let me = Position::new(101, 101, 7);
            let mut world = sight(&[(7, rows)], me, &[]);
            let pos = Position::new(103, 101, 7);
            let thing = creature(id, "Somebody", true, 0);
            world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
            let mut mover = Mover::new(Rc::new(knowledge(rows)));
            mover.go(Position::new(105, 101, 7), 0, 0.0);
            let mut out = Vec::new();
            mover.tick(&world, 0.0, &mut Rng::seeded(5), &mut out);
            assert_eq!(mover.held_up(), None, "it may only be walking past");
            for tick in 1..15 {
                mover.tick(&world, f64::from(tick) * 0.1, &mut Rng::seeded(5), &mut out);
            }
            mover.held_up().and_then(|to| mover.who_closes(&world, to))
        };
        let (monster, player) = (0x4000_0001, 0x1000_0010);
        let passage = ["#######", "#.....#", "#######"];
        assert_eq!(who_closes(&passage, monster), Some(monster));
        assert_eq!(who_closes(&passage, player), None, "nobody pushes past a player");
        assert_eq!(who_closes(&["#######", "#.....#", "#.....#", "#######"], monster), None, "there is a way round");
    }

    #[test]
    fn with_no_other_way_one_that_runs_goes_through_the_fire() {
        use crate::knowledge::tests::knowledge;
        let me = Position::new(102, 101, 7);
        let first_step = |rows: &[&str], runs: bool| {
            let world = sight(&[(7, rows)], me, &[]);
            let mut mover = Mover::new(Rc::new(knowledge(&["......", "......", "......"])));
            mover.go(Position::new(105, 101, 7), 0, 0.0);
            if runs {
                mover.braves_fire();
            }
            let mut out = Vec::new();
            mover.tick(&world, 0.0, &mut Rng::seeded(5), &mut out);
            out.first().map(|deed| match deed {
                Deed::Walk(way) => me.step(*way).unwrap(),
                other => panic!("{other:?}"),
            })
        };
        let ring = [".~~~..", ".~.~..", ".~~~.."];
        assert_eq!(first_step(&ring, false), None, "nobody walks into a fire for nothing");
        assert_eq!(first_step(&ring, true).map(|to| to.x), Some(103));
        // With a gap in it, it takes the gap.
        let gap = ["......", ".~.~..", ".~~~.."];
        assert_eq!(first_step(&gap, true).map(|to| to.y), Some(100));
        // Of two ways it takes the one with less of it.
        let two = ["##.~..", "##.~~.", "######"];
        assert_eq!(first_step(&two, true), Some(Position::new(102, 100, 7)), "one fire, not two");
        // A wall stays a wall.
        assert_eq!(first_step(&[".###..", ".#.#..", ".###.."], true), None);
    }

    #[test]
    fn it_braves_fire_with_one_step_only_and_not_the_same_fire_twice() {
        let ring = [".~~~..", ".~.~..", ".~~~.."];
        let me = Position::new(102, 101, 7);
        let world = sight(&[(7, &ring)], me, &[]);
        let to = Position::new(105, 101, 7);
        let steps = |mover: &mut Mover, now: f64| {
            let mut out = Vec::new();
            mover.tick(&world, now, &mut Rng::seeded(5), &mut out);
            out.len()
        };
        // Said for a step that never came: the next walk knows nothing of it.
        let mut mover = Mover::default();
        mover.braves_fire();
        assert_eq!(steps(&mut mover, 0.0), 0);
        mover.go(to, 0, 0.1);
        assert_eq!(steps(&mut mover, 0.1), 0);
        // All the fires on the way east it has just gone through.
        let mut mover = Mover::default();
        mover.burnt.extend((100..103).map(|y| (Position::new(103, y, 7), 30.0)));
        mover.go(to, 0, 1.0);
        mover.braves_fire();
        assert_eq!(steps(&mut mover, 1.0), 0);
        let mut mover = Mover::default();
        mover.go(to, 0, 1.0);
        mover.braves_fire();
        assert_eq!((steps(&mut mover, 1.0), mover.burnt.len()), (1, 1), "it remembers the one it goes into");
        // The server would not let it: it has not been in there, and may try again soon,
        // also when it has stopped to fight meanwhile.
        mover.on_event(&Event::WalkRefused, 1.2, &mut Rng::seeded(5));
        assert_eq!((mover.burnt.len(), mover.blocked.len()), (0, 1));
        mover.stop();
        assert_eq!((steps(&mut mover, 1.3 + BLOCKED_SECONDS), mover.blocked.len()), (0, 0));
    }

    #[test]
    fn a_walk_that_leaves_safety_ends_there_when_the_bot_is_to_stay_in() {
        use crate::knowledge::tests::knowledge;
        let rows = [".......", "..:::..", "......."];
        let knowledge = Rc::new(knowledge(&rows));
        let me = Position::new(103, 101, 7);
        let world = sight(&[(7, &rows)], me, &[]);
        let steps = |keeps_in: bool, to: u16| {
            let mut mover = Mover::new(knowledge.clone());
            mover.keep_in(keeps_in);
            mover.go(Position::new(to, 101, 7), 0, 0.0);
            let mut out = Vec::new();
            mover.tick(&world, 0.0, &mut Rng::seeded(5), &mut out);
            (out.len(), mover.state().clone())
        };
        assert_eq!(steps(true, 104), (1, MoveState::Moving), "off the doorstep");
        assert_eq!(steps(false, 104), (1, MoveState::Moving));
        // At the edge of it the walk is over.
        let world = sight(&[(7, &rows)], Position::new(104, 101, 7), &[]);
        let mut mover = Mover::new(knowledge.clone());
        mover.keep_in(true);
        mover.go(Position::new(106, 101, 7), 0, 0.0);
        let mut out = Vec::new();
        mover.tick(&world, 0.0, &mut Rng::seeded(5), &mut out);
        assert!(out.is_empty() && *mover.state() == MoveState::Idle);
        mover.keep_in(false);
        mover.go(Position::new(106, 101, 7), 0, 1.0);
        mover.tick(&world, 1.0, &mut Rng::seeded(5), &mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn stairs_are_taken_on_purpose_when_the_way_leads_over_them() {
        use crate::knowledge::tests::{on, HOUSE};
        let (state, trail, _) = walk(&HOUSE, on(1, 1, 7), on(6, 1, 6));
        assert_eq!(state, MoveState::Arrived(on(6, 1, 6)));
        assert!(trail.contains(&on(4, 1, 6)), "up the stairs: {trail:?}");
        assert!(!trail.contains(&on(6, 4, 8)), "and never down the pit");
    }

    #[test]
    fn somebody_on_the_spot_upstairs_is_no_reason_to_give_up_below_it() {
        use crate::knowledge::tests::{on, storeys, HOUSE};
        let mut world = sight(&HOUSE, on(5, 1, 7), &[]);
        let ana = crate::world::tests::creature(crate::world::tests::ME + 1, "Ana", true, 0);
        let tiles = vec![ot_game::report::TileData { pos: on(6, 1, 6), things: vec![ana] }];
        world.apply(ot_game::Report::MapStrip { center: on(5, 1, 7), tiles }, 0.0, &mut Vec::new());
        assert!(world.creature_at(on(6, 1, 6)).is_some());
        let mut mover = Mover::new(Rc::new(storeys(&HOUSE)));
        mover.go(on(6, 1, 6), 0, 0.0);
        let mut out = Vec::new();
        mover.tick(&world, 0.0, &mut Rng::seeded(5), &mut out);
        assert_eq!((mover.state().clone(), out.len()), (MoveState::Moving, 1));
    }

    #[test]
    fn a_mark_closes_a_ladder_whose_landing_is_safe() {
        use crate::knowledge::tests::{on, storeys, LADDER};
        let floors: &[(u8, &[&str])] = &[(7, &[".....", ".H...", "....."]), (6, &[".....", ".G...", ".:..."])];
        let mut world = sight(floors, on(0, 1, 7), &[]);
        let mut mover = Mover::new(Rc::new(storeys(floors)));
        let mut rng = Rng::seeded(3);
        let mut out = Vec::new();
        let beyond = on(4, 2, 6);
        mover.go(beyond, 0, 1.0);
        world.conditions = ot_game::Conditions::NONE.with(Condition::ProtectionZoneBlock);
        mover.tick(&world, 1.0, &mut rng, &mut out);
        assert!(out.is_empty() && mover.goal().is_none());
        world.conditions = ot_game::Conditions::NONE;
        mover.go(beyond, 0, 2.0);
        mover.tick(&world, 2.0, &mut rng, &mut out);
        assert!(matches!(out.as_slice(), [Deed::UseItem { item_id: LADDER, .. }]));
    }

    #[test]
    fn a_mark_changes_the_route_even_beyond_sight() {
        use crate::knowledge::tests::{on, storeys};
        let wall = ".##################.";
        let floors: &[(u8, &[&str])] =
            &[(7, &["..........:.........", wall, wall, wall, wall, "...................."])];
        let start = on(0, 0, 7);
        let mut world = sight(floors, start, &[]);
        let knowledge = Rc::new(storeys(floors));
        let mut mover = Mover::new(knowledge.clone());
        let mut rng = Rng::seeded(4);
        for marked in [false, true] {
            if marked {
                world.conditions = ot_game::Conditions::NONE.with(Condition::ProtectionZoneBlock);
            }
            mover.target(start, on(19, 0, 7), 0, &world, &mut rng).unwrap();
            let route = &mover.route.as_ref().unwrap().points;
            assert_eq!(route.iter().any(|&p| knowledge.is_safe(p)), !marked);
        }
    }

    #[test]
    fn a_ladder_is_climbed_by_hand_and_the_way_next_door_leads_down_and_up_again() {
        use crate::knowledge::tests::{on, HOUSE, LADDER};
        let (state, trail, asked) = walk(&HOUSE, on(1, 1, 6), on(6, 5, 6));
        assert_eq!(state, MoveState::Arrived(on(6, 5, 6)));
        let mut floors: Vec<u8> = trail.iter().map(|p| p.z).collect();
        floors.dedup();
        assert_eq!(floors, vec![6, 7, 6], "{trail:?}");
        let climbs = asked.iter().filter(|m| matches!(m, Deed::UseItem { item_id: LADDER, .. })).count();
        assert_eq!(climbs, 1, "one hand on the ladder: {asked:?}");
    }

    /// Somebody's walk is recorded, comes back as a route of a few points, and is
    /// walked again from point to point: over stairs, a ladder and through a door.
    #[test]
    fn a_route_learned_from_a_recording_is_walked_leg_by_leg() {
        use crate::knowledge::tests::{on, storeys, HOUSE};
        use crate::learning::routes::tests::{recorded, routes};
        type Storeys<'a> = &'a [(u8, &'a [&'a str])];
        let door: &[&str] =
            &["###########", "#....#....#", "#....#....#", "#....D....#", "#....#....#", "#....#....#", "###########"];
        let door: Storeys = &[(7, door)];
        let walks: [(Storeys, Position, Position); 2] =
            [(&HOUSE, on(1, 1, 6), on(6, 5, 6)), (door, on(1, 1, 7), on(9, 5, 7))];
        for (floors, from, to) in walks {
            let (_, trail, _) = walk(floors, from, to);
            let tiles: Vec<Position> = std::iter::once(from).chain(trail).collect();
            let found = routes(&recorded(&[&tiles]));
            assert_eq!(found.len(), 1, "{found:?}");
            let points = &found[0].points;
            assert_eq!((points[0], points[points.len() - 1]), (from, to));
            assert!(points.len() < tiles.len(), "{points:?} for {tiles:?}");
            assert_eq!(found[0].blocked(&storeys(floors)), None);
            for leg in points.windows(2) {
                let (state, _, _) = walk(floors, leg[0], leg[1]);
                assert_eq!(state, MoveState::Arrived(leg[1]), "from {} in {points:?}", leg[0]);
            }
        }
        // One that leads into the pit nobody climbs out of is found out.
        let pit = vec![on(1, 1, 7), on(6, 4, 8)];
        let lost = crate::learning::routes::Route { times: 1, steps: 9, points: pit };
        assert_eq!(lost.blocked(&storeys(&HOUSE)), Some((on(1, 1, 7), on(6, 4, 8))));
    }

    #[test]
    fn nobody_sets_out_for_the_bottom_of_a_pit() {
        use crate::knowledge::tests::{on, HOUSE};
        let (state, trail, _) = walk(&HOUSE, on(1, 1, 7), on(6, 4, 8));
        assert!(matches!(state, MoveState::Failed(_)), "{state:?}");
        assert!(trail.is_empty(), "{trail:?}");
    }

    #[test]
    fn a_closed_door_is_opened_and_walked_through() {
        use crate::knowledge::tests::{on, SHUT_DOOR};
        let rows: &[&str] = &["#########", "#...#...#", "#...D...#", "#...#...#", "#########"];
        let (state, trail, asked) = walk(&[(7, rows)], on(1, 1, 7), on(7, 3, 7));
        assert_eq!(state, MoveState::Arrived(on(7, 3, 7)));
        assert!(trail.contains(&on(4, 2, 7)), "{trail:?}");
        let opened: Vec<&Deed> =
            asked.iter().filter(|m| matches!(m, Deed::UseItem { item_id: SHUT_DOOR, .. })).collect();
        assert_eq!(opened.len(), 1, "the door is opened once, and not walked into: {asked:?}");
    }

    #[test]
    fn a_door_that_stood_open_on_the_map_and_was_closed_since_is_opened_too() {
        use crate::knowledge::tests::{on, SHUT_DOOR};
        let rows: &[&str] = &["#########", "#...#...#", "#...o...#", "#...#...#", "#########"];
        let (state, _, asked) = walk(&[(7, rows)], on(1, 1, 7), on(7, 3, 7));
        assert_eq!(state, MoveState::Arrived(on(7, 3, 7)));
        assert!(asked.iter().any(|m| matches!(m, Deed::UseItem { item_id: SHUT_DOOR, .. })));
    }

    #[test]
    fn a_door_that_is_slow_to_open_is_not_pushed_shut_again() {
        use crate::knowledge::tests::{knowledge, on, SHUT_DOOR};
        let rows: &[&str] = &["#####", "#.D.#", "#####"];
        let mut mover = Mover::new(Rc::new(knowledge(rows)));
        let (mut rng, mut now, mut hands) = (Rng::seeded(5), 0.0, 0);
        // The server never answers: the door stays as it is.
        let world = sight(&[(7, rows)], on(1, 1, 7), &[]);
        mover.go(on(3, 1, 7), 0, now);
        while now < DOOR_SECONDS - 0.2 {
            let mut out = Vec::new();
            mover.tick(&world, now, &mut rng, &mut out);
            hands += out.iter().filter(|m| matches!(m, Deed::UseItem { item_id: SHUT_DOOR, .. })).count();
            now += 0.1;
        }
        assert_eq!(hands, 1);
    }

    #[test]
    fn one_of_two_staircases_is_chosen_and_kept_to() {
        use crate::knowledge::tests::on;
        // Each staircase is reached by first walking away from it, towards the
        // other: a bot that chose anew at every step would turn round for ever.
        let ground: &[&str] = &[
            "#############",
            "#^.........##",
            "##########.##",
            "#...........#",
            "#.###########",
            "#..........^#",
            "#############",
        ];
        let upstairs: &[&str] = &[
            "#.###########",
            "#...........#",
            "#...........#",
            "#.....v.....#",
            "#...........#",
            "#...........#",
            "#############",
        ];
        let (state, trail, _) = walk(&[(7, ground), (6, upstairs)], on(6, 3, 7), on(6, 5, 6));
        assert_eq!(state, MoveState::Arrived(on(6, 5, 6)), "{trail:?}");
    }

    #[test]
    fn stairs_that_refuse_are_left_for_another_way() {
        use crate::knowledge::tests::{on, storeys};
        let ground: &[&str] = &["#######", "#^...^#", "#.....#", "#######"];
        let upstairs: &[&str] = &["#.###.#", "#.....#", "#..v..#", "#######"];
        let floors: &[(u8, &[&str])] = &[(7, ground), (6, upstairs)];
        let mut mover = Mover::new(Rc::new(storeys(floors)));
        let (mut rng, mut now, mut me) = (Rng::seeded(5), 0.0, on(2, 2, 7));
        let mut stepped_on = Vec::new();
        mover.go(on(3, 1, 6), 0, now);
        while now < 60.0 && *mover.state() == MoveState::Moving && me.z == 7 {
            let world = sight(floors, me, &[]);
            let mut out = Vec::new();
            mover.tick(&world, now, &mut rng, &mut out);
            for msg in out {
                let Deed::Walk(dir) = msg else { continue };
                let target = me.step(dir).expect("a step on the map");
                if target == on(1, 1, 7) {
                    // The nearer stairs do not work today.
                    stepped_on.push(target);
                    mover.on_event(&Event::WalkRefused, now, &mut rng);
                } else if target == on(5, 1, 7) {
                    stepped_on.push(target);
                    mover.on_event(&Event::SelfMoved { from: me, to: on(5, 0, 6) }, now, &mut rng);
                    me = on(5, 0, 6);
                } else {
                    mover.on_event(&Event::SelfMoved { from: me, to: target }, now, &mut rng);
                    me = target;
                }
            }
            now += 0.1;
        }
        assert_eq!(stepped_on, vec![on(1, 1, 7), on(5, 1, 7)], "{:?}", mover.state());
    }

    #[test]
    fn a_pause_holds_the_next_step_and_is_not_taken_for_being_stuck() {
        let world = world();
        let (mut mover, mut rng) = (Mover::default(), Rng::seeded(3));
        mover.go(Position::new(104, 100, 7), 0, 0.0);
        mover.pause(40.0);
        let (mut first_step, mut now) = (None, 0.0);
        while first_step.is_none() && now < 60.0 {
            let mut out = Vec::new();
            mover.tick(&world, now, &mut rng, &mut out);
            first_step = (!out.is_empty()).then_some(now);
            now += 0.1;
        }
        assert!(first_step.is_some_and(|at| (40.0..41.0).contains(&at)), "{first_step:?}");
        assert_eq!(*mover.state(), MoveState::Moving);
    }

    /// Ticks the mover for a while and returns when it first asked for a step.
    fn first_step(mover: &mut Mover, world: &World, until: f64) -> Option<f64> {
        let (mut rng, mut now) = (Rng::seeded(3), 0.0);
        while now < until {
            let mut out = Vec::new();
            mover.tick(world, now, &mut rng, &mut out);
            if !out.is_empty() {
                return Some(now);
            }
            now += 0.1;
        }
        None
    }

    #[test]
    fn going_back_and_forth_over_the_same_tiles_ends_the_walk() {
        let world = world();
        let here = world.pos.unwrap();
        let (mut mover, mut rng) = (Mover::default(), Rng::seeded(3));
        mover.go(Position::new(104, 100, 7), 0, 0.0);
        // The server reports the bot back on this very tile again and again.
        for n in 0..MAX_VISITS {
            assert_eq!(*mover.state(), MoveState::Moving);
            let from = Position::new(101, 100, 7);
            mover.on_event(&Event::SelfMoved { from, to: here }, f64::from(n), &mut rng);
            mover.tick(&world, f64::from(n) + 0.5, &mut rng, &mut Vec::new());
        }
        assert_eq!(*mover.state(), MoveState::Failed(WalkFailure::Circles));
        assert!(mover.went_in_circles);
    }

    #[test]
    fn a_wide_arrival_radius_does_not_stall_at_the_end_of_the_route() {
        // A lane three tiles wide running south from the bot, longer than it can see.
        let lane = vec!["..."; 14];
        let mut mover = Mover::new(Rc::new(crate::knowledge::tests::knowledge(&lane)));
        let world = world();
        // Seven tiles south, and six tiles short of it is near enough: the route
        // ends one step from here, yet the bot is not there.
        mover.go(Position::new(100, 107, 7), 6, 0.0);
        assert!(first_step(&mut mover, &world, 3.0).is_some(), "{:?}", mover.state());
    }

    #[test]
    fn a_destination_close_by_but_behind_a_wall_is_reached_the_long_way_round() {
        // The wall ends beyond what the bot can see from where it stands.
        let rows = [".........", ".........", "########.", ".........", "........."];
        let mut mover = Mover::new(Rc::new(crate::knowledge::tests::knowledge(&rows)));
        let world = world();
        mover.go(Position::new(100, 104, 7), 0, 0.0);
        let started = first_step(&mut mover, &world, 5.0);
        assert!(started.is_some_and(|at| at > DIRECT_PATIENCE_SECONDS), "{started:?} {:?}", mover.state());
        assert_eq!(*mover.state(), MoveState::Moving);
    }

    #[test]
    fn what_the_map_forbids_is_not_walked_on_even_when_it_looks_fine() {
        // The map has a wall right through the open ground the bot sees.
        let rows = ["...", "###", "..."];
        let mut mover = Mover::new(Rc::new(crate::knowledge::tests::knowledge(&rows)));
        let world = world();
        mover.go(Position::new(100, 102, 7), 0, 0.0);
        assert_eq!(first_step(&mut mover, &world, 10.0), None);
        assert!(matches!(mover.state(), MoveState::Failed(_)), "{:?}", mover.state());
    }

    #[test]
    fn steps_the_server_keeps_refusing_end_the_walk() {
        let world = world();
        let (mut mover, mut rng) = (Mover::default(), Rng::seeded(3));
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
        assert_eq!(*mover.state(), MoveState::Failed(WalkFailure::NoProgress));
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
