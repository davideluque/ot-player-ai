//! One decision per meeting, with a second chance to join a friend after declining alone.
//! Speed only hints at level. Boots of haste and paralysis can fool it.

mod meetings;
pub(super) mod sightings;
pub(crate) mod tracking;

use self::meetings::Meeting;
use super::pack::bodies_on;
use super::relations::Tie;
use super::temperament::People;
use super::{company, duel, hunting, pieces, quarrel, reflexes, tree, Brain, RealPlayers, Topic, World};
use crate::pathfind::find_path;
use crate::world::{Creature, Event};
use ot_game::{Condition, CreatureKind, Deed, Position, Skull};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

const HUNTERS: usize = 3;
const LEVEL_LEAD: f64 = 1.25;
const MOOD_LEVEL_SECONDS: f64 = 700.0;
const WEEK: u64 = 7 * 86_400;
const WAIT_SECONDS: f64 = 40.0;
pub(super) const HURT_SHARE: f64 = 0.8;
const STILL_WELL: f64 = 0.7;
/// Ignore blows already on their way. After that, defend without blaming a late reply.
const TRUCE_SECONDS: f64 = crate::memory::TRUCE_SECONDS as f64;
const LAST_BLOWS: f64 = crate::memory::HUNT_REPLY_SECONDS as f64;
const KILL_WITHIN_SECONDS: f64 = 10.0;
/// For the report: how long after a hunt ended, and after it began, a fall is still its doing.
pub(crate) const ENDS_WITHIN: u64 = KILL_WITHIN_SECONDS as u64;
pub(crate) const FALL_WITHIN: u64 = (tree::PICKED_FIGHT_SECONDS + KILL_WITHIN_SECONDS) as u64;

// Only these endings may follow a player's name in the support report.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reason(&'static str);

macro_rules! reasons {
    ($($id:ident = $text:literal),+ $(,)?) => {
        $(pub(super) const $id: Reason = Reason($text);)+
        pub(crate) const REASONS: &[&str] = &[$($text),+];
    };
}

reasons! {
    UNKNOWN = "cannot tell who they are", DISABLED = "the hunt is off",
    LOST_SIGHT = "lost sight of them", THEY_DIED = "they died",
    SKULL_GONE = "the skull is gone", TOO_WEAK = "they look too weak",
    NO_LEVEL = "could not read their level",
    SETTLED = "no longer holds a grudge", LATELY = "settled a score this week",
    EXEMPT = "on the list of players to leave in peace", PEACE = "leaving them in peace",
    FRIEND = "a friend or companion", JUST_IN = "they may have just logged in",
    CANNOT_JOIN = "cannot join the hunt", ANOTHER_SKULL = "another player has a skull",
    CROWDED = "someone else is too close", BEGINNERS = "on beginners' grounds",
    NEAR_SAFETY = "too close to safety", GIVING_WAY = "giving way",
    UNREACHABLE = "out of reach", NO_HUNT = "no hunt",
    OVER = "the hunt is over", TOO_LONG = "the fight has gone on long enough",
    LOST_TARGET = "lost the target", UNDER_ATTACK = "under attack",
    UNARMED = "nothing left to fight with", FLEEING = "getting away",
    OFFLINE = "no longer online", SEARCHED_LONG = "the search took too long", TOO_FAR = "too far away",
    NO_ANSWER = "no answer", OTHER_THINGS = "other things came first",
    DIED = "died in the fight", LEAVING = "leaving the game",
    IN_GROUP = "in a group", NOT_TODAY = "not today",
    NO_HEAL = "nothing to heal with", TOO_STRONG = "no easy win", BUSY = "busy too long",
    IDLE = "neither walking nor hunting", CLAIMED = "already enough hunters",
    SETTLING = "just logged in", LATE = "too close to restart", GATHERING = "joining a group",
    LOW_MANA = "too little mana", HURT = "still hurt", MARKED = "still marked",
}

/// One deadline for everyone who went after this player. Only actual replies
/// move it, never a later check of whether a blow was excused.
#[derive(Debug)]
pub(super) struct Replies {
    pub(super) until: Cell<f64>,
    limit: Cell<f64>,
}

impl Replies {
    pub(super) fn answered(&self, at: f64) {
        let until = self.until.get();
        if at < until {
            self.until.set(until.max(at + 10.0).min(self.limit.get()));
        }
    }

    fn end(&self, now: f64, died: bool) {
        if died {
            let until = self.until.get().min(now + TRUCE_SECONDS);
            self.until.set(until);
            self.limit.set(until);
        } else if self.limit.get().is_infinite() {
            self.until.set(now + LAST_BLOWS);
            self.limit.set(now + 180.0);
        }
    }
}

#[derive(Debug)]
struct HuntReplies {
    deadline: Rc<Replies>,
    /// A follower may first see the player just after the leader lets go.
    followers: Vec<u32>,
}

#[derive(Debug, Default)]
pub(super) struct Claims {
    origin: Option<Instant>,
    replies: HashMap<String, HuntReplies>,
    hunting: HashMap<String, Vec<u32>>,
    stopped: HashMap<String, Reason>,
    grudge: Option<String>,
    mood: Option<String>,
    /// Only after the leader actually began the fight.
    pub(super) leading: Option<u32>,
    travelling: std::collections::HashSet<String>,
    /// Shared wall clock, since each bot has its own session clock. Survives release.
    set_out: HashMap<String, u64>,
}

impl Claims {
    /// Translate the bots' different session clocks to seconds since the first session.
    fn elapsed(&mut self) -> f64 {
        let now = Instant::now();
        now.duration_since(*self.origin.get_or_insert(now)).as_secs_f64()
    }

    fn start_replies(&mut self, key: &str, now: f64) {
        self.replies.retain(|_, r| now < r.deadline.until.get());
        let deadline = Rc::new(Replies { until: Cell::new(f64::INFINITY), limit: Cell::new(f64::INFINITY) });
        self.replies.insert(key.to_owned(), HuntReplies { deadline, followers: Vec::new() });
    }

    fn end_replies(&self, name: &str, now: f64, died: bool) {
        if let Some(replies) = self.replies.get(&name.to_lowercase()) {
            replies.deadline.end(now, died);
        }
    }

    pub(super) fn followed(&self, owner: u32, now: f64) -> impl Iterator<Item = &str> {
        let lately = move |r: &HuntReplies| now < r.deadline.until.get() && r.followers.contains(&owner);
        self.replies.iter().filter(move |(_, r)| lately(r)).map(|(name, _)| name.as_str())
    }

    /// Also stops a joiner outside the band who takes the next turn before the leader.
    pub(super) fn warn(&mut self, together: impl Fn(u32) -> bool, why: impl Fn(&str) -> Option<Reason>) {
        for (name, hunters) in &self.hunting {
            if hunters.iter().copied().any(&together) {
                if let Some(reason) = why(name) {
                    self.stopped.insert(name.clone(), reason);
                }
            }
        }
    }

    pub(super) fn busy(&self, owner: u32) -> bool {
        self.hunting.values().any(|owners| owners.contains(&owner))
    }

    pub(super) fn exclusive(&self, name: &str) -> bool {
        let key = name.to_lowercase();
        self.mood.as_ref() == Some(&key) || self.grudge.as_ref() == Some(&key) || self.travelling.contains(&key)
    }

    fn available(&self, key: &str, owner: u32, joining: bool, together: bool) -> bool {
        self.hunting.values().map(Vec::len).sum::<usize>() < HUNTERS
            && self.hunting.contains_key(key) == joining
            && (!self.exclusive(key) || together)
            && !self.busy(owner)
    }

    pub(super) fn take_mood(&mut self, name: &str, owner: u32) -> bool {
        if self.mood.is_some() || !self.take(name, owner, false) {
            return false;
        }
        self.mood = Some(name.to_lowercase());
        true
    }

    pub(super) fn take(&mut self, name: &str, owner: u32, joining: bool) -> bool {
        self.claim(name, owner, joining, false)
    }

    fn claim(&mut self, name: &str, owner: u32, joining: bool, together: bool) -> bool {
        let key = name.to_lowercase();
        if !self.available(&key, owner, joining, together) {
            return false;
        }
        self.hunting.entry(key).or_default().push(owner);
        true
    }

    pub(super) fn on(&self, name: &str) -> usize {
        self.hunting.get(&name.to_lowercase()).map_or(0, Vec::len)
    }

    /// Who ends a hunt that had begun ends it for all, also for one that notices late.
    /// False for that one: the peace has begun without it, and may be over by now.
    pub(super) fn release(&mut self, name: &str, owner: u32, ends: bool) -> bool {
        let key = name.to_lowercase();
        let Some(owners) = self.hunting.get_mut(&key).filter(|ids| ids.contains(&owner)) else { return false };
        owners.retain(|&id| !ends && id != owner);
        if owners.is_empty() {
            self.hunting.remove(&key);
            self.stopped.remove(&key);
            self.travelling.remove(&key);
            if self.mood.as_ref() == Some(&key) {
                self.mood = None;
            }
            if self.grudge.as_ref() == Some(&key) {
                self.grudge = None;
                self.leading = None;
            }
        }
        true
    }
}

#[derive(Clone, Copy)]
pub(super) enum Choice {
    No(Reason),
    /// How it sees the two sides, and what it would want to see.
    TooStrong(duel::Odds, f64),
    Wait,
    Roll(f64),
    Search {
        chance: f64,
        level: Option<f64>,
        alone: bool,
    },
}

struct Chase {
    id: u32,
    grudge: bool,
    tracked: bool,
    name: String,
    began: Option<f64>,
    died: bool,
    prey: Option<Prey>,
}

/// Where a hunted player stood when we last looked, and how many bodies lay there.
#[derive(PartialEq)]
pub(super) struct Prey {
    pub(super) id: u32,
    name: String,
    at: Position,
    below: usize,
}

impl Prey {
    pub(super) fn seen(world: &World, foe: &Creature) -> Self {
        Self { id: foe.id, name: foe.name.clone(), at: foe.pos, below: bodies_on(world, foe.pos).len() }
    }

    fn body(&self, world: &World) -> Option<(Position, usize)> {
        let c = world.creatures.get(&self.id).filter(|c| c.name == self.name)?;
        // They may have taken a last step. While they stand there the bodies below can be told.
        if c.pos == self.at {
            Some((self.at, self.below))
        } else {
            c.visible.then(|| (c.pos, bodies_on(world, c.pos).len()))
        }
    }
}

impl Chase {
    fn ending(&self, why: Reason) -> String {
        format!("lets {} go: {}", self.name, why.0)
    }
}

#[derive(Default)]
pub(super) struct Hunt {
    session: f64,
    /// Last frame or turn, including a blow that ends a search between turns.
    now: f64,
    meetings: HashMap<String, Meeting>,
    due: Vec<u32>,
    refusals: Vec<String>,
    crowded: bool,
    chase: Option<Chase>,
    pub(super) tracking: tracking::Tracking,
    /// Recent combat matters even with the search off, and survives a reload.
    pub(super) fighting: HashMap<String, f64>,
    /// Only a hunt that got as far as attacking can leave a mark behind.
    pub(super) struck: bool,
    /// Cleared at the gate each turn. Reuse only the checks of the ground, at the same two tiles.
    checked: Cell<Option<(f64, Position, Position, u32)>>,
    /// When this turn began.
    pub(super) turn: f64,
}

impl Hunt {
    pub(super) fn new(claims: &mut Claims) -> Self {
        Self { session: claims.elapsed(), ..Self::default() }
    }

    pub(super) fn target(&self) -> Option<u32> {
        self.chase.as_ref().map(|c| c.id)
    }

    pub(super) fn due(&self) -> &[u32] {
        if self.chase.is_some() {
            &[]
        } else {
            &self.due
        }
    }
}

impl super::data::Hunts {
    pub(super) fn peace_seconds(&self, died: bool) -> u64 {
        if died {
            u64::from(self.peace_days) * 24 * 3600
        } else {
            u64::from(self.peace_minutes) * 60
        }
    }

    pub(super) fn considers(&self, skull: Skull) -> bool {
        colour(skull).is_some() && (skull != Skull::White || self.white != Default::default())
    }

    pub(super) fn for_skull(&self, skull: Skull) -> bool {
        self.skulls && self.considers(skull)
    }

    fn grudge_chance(&self, tie: Tie, age: u64, brave: f64) -> f64 {
        let weight = match tie {
            Tie::Rival => self.unmarked.rival,
            Tie::Enemy => self.unmarked.enemy,
            _ => return 0.0,
        };
        (weight * (0.5 + brave) * 0.5_f64.powf(age as f64 / WEEK as f64)).min(0.95)
    }

    fn chance(&self, skull: Skull, tie: Tie, brave: f64, joining: bool) -> f64 {
        let weights = if skull == Skull::White { self.white } else { self.red };
        let chance = match tie {
            Tie::Friend | Tie::Partner => return 0.0,
            Tie::Stranger => weights.stranger,
            Tie::Rival => weights.rival,
            Tie::Enemy => weights.enemy,
        };
        let chance = match (joining, skull) {
            (false, _) => chance,
            (true, Skull::White) => self.joins.min(chance),
            (true, _) => self.joins,
        };
        (chance * (0.5 + brave)).min(0.95)
    }
}

pub(super) fn colour(skull: Skull) -> Option<&'static str> {
    match skull {
        Skull::White => Some("white"),
        Skull::Red => Some("red"),
        Skull::Black => Some("black"),
        _ => None,
    }
}

// Two marks make the whole scene crowded. Even one can rule out a
// particular target, for instance an unmarked player with an old score.
fn marked_player(shared: &super::Shared, world: &World, other: &Creature, target: Option<&str>) -> bool {
    other.kind == CreatureKind::Player
        && other.id != world.player_id
        && tree::has_a_mark(other.skull)
        && !fellow_hunter(shared, &other.name, target)
}

// A place in the band alone doesn't mean this bot has joined the attack.
fn fellow_hunter(shared: &super::Shared, other: &str, target: Option<&str>) -> bool {
    let bands = shared.bands.borrow();
    let Some(name) = bands.against(shared.owner) else { return false };
    if target.is_some_and(|key| key != name) || !shared.online.borrow().contains(&other.to_lowercase()) {
        return false;
    }
    bands.skull_hunts.hunting.get(name).is_some_and(|ids| {
        ids.iter().any(|&id| {
            id != shared.owner
                && bands.same_band(shared.owner, id)
                && bands.mate(id).is_some_and(|m| m.name.eq_ignore_ascii_case(other))
        })
    })
}

fn friend_hunting(shared: &super::Shared, world: &World, people: &People, key: &str) -> Option<u32> {
    let here = world.pos?;
    let bands = shared.bands.borrow();
    let exclusive = bands.skull_hunts.exclusive(key);
    if exclusive && !bands.joins_score(shared.owner, key) {
        return None;
    }
    let hunters = bands.skull_hunts.hunting.get(key)?;
    // A follower must see the one who began, even if it knows another hunter.
    let hunters = if bands.follows(shared.owner) { hunters.get(..1)? } else { hunters.as_slice() };
    hunters.iter().find_map(|&owner| {
        let other = company::by_name(world, &bands.mate(owner)?.name)?;
        let ally = people.tie(&other.name).good()
            || (!exclusive
                && bands.same_band(shared.owner, owner)
                && company::in_a_party(other.party_shield)
                && world.me().is_some_and(|me| company::in_a_party(me.party_shield)));
        (owner != shared.owner && other.pos.z == here.z && other.health_percent > 0 && ally).then_some(other.id)
    })
}

impl People {
    pub(super) fn hunted_with_or_friend(&self, name: &str) -> bool {
        let standing = self.standing(name);
        standing.tie.good() || standing.hunted > 0
    }
}

fn easy(odds: &duel::Odds, brave: f64) -> bool {
    odds.my_level >= LEVEL_LEAD * odds.their_level && quarrel::looks_easy(odds, brave)
}

fn reachable(world: &World, here: Position, there: Position) -> bool {
    let diagonal = world.rules.walking.diagonal_steps;
    (here.distance(there) <= reflexes::fighting_reach(world) && world.clear_shot(here, there))
        || find_path(here, there, 1, 150, diagonal, |p| world.walkable(p)).is_some()
}

impl Brain {
    pub(super) fn hunt_stopped(&self) -> Option<Reason> {
        let chase = self.skull_hunt.chase.as_ref()?;
        self.shared.bands.borrow().skull_hunts.stopped.get(&chase.name.to_lowercase()).copied()
    }

    /// Only a player we actually went for counts. They can disappear in the same frame.
    pub(super) fn saw_player_fall(&mut self, world: &World, events: &[Event], now: f64) {
        let fell = |id| {
            world.dead_creature(id).is_some()
                || events.iter().any(|e| matches!(e, Event::CreatureHealth { id: who, new: 0, .. } if *who == id))
        };
        let told = self.skull_hunt.chase.as_ref().filter(|c| c.grudge && c.began.is_some() && !c.died).and_then(|c| {
            let saw = fell(c.id);
            let heard = self.shared.bands.borrow_mut().band_saw_fall(self.shared.owner, &c.name, saw);
            (heard && !saw).then_some(c.id)
        });
        let fell = |id| told == Some(id) || fell(id);
        let struck = &mut self.reflexes.struck_players;
        // The last swing may land after we give up, even if we never saw it in reach.
        struck.retain_mut(|(id, name, at)| {
            if self.mood_fight.as_ref().is_some_and(|fight| fight.id == *id && fight.name == *name) {
                *at = now;
            }
            now - *at <= KILL_WITHIN_SECONDS && world.creatures.get(id).is_none_or(|c| c.name == *name)
        });
        let mut fallen: Vec<_> = struck.extract_if(.., |(id, ..)| fell(*id)).collect();
        // Without a skull a death during the hunt counts as the bot's doing, seen to strike or not.
        let hunted = self.skull_hunt.chase.as_ref().filter(|c| c.grudge && c.began.is_some() && !c.died && fell(c.id));
        if let Some(chase) = hunted.filter(|c| fallen.iter().all(|(id, ..)| *id != c.id)) {
            fallen.push((chase.id, chase.name.clone(), now));
        }
        if let super::mood::Mood::Bored { prey, .. } = &mut self.mood {
            if let Some(victim) = prey.take_if(|p| fell(p.id)) {
                self.pack.prey_fell(world, victim.id, victim.body(world), now);
                // It may have closed the distance and killed them between turns.
                if fallen.iter().all(|(id, ..)| *id != victim.id) {
                    fallen.push((victim.id, victim.name, now));
                }
            }
        }
        for (_, name, _) in &fallen {
            let mut people = self.shared.people.borrow_mut();
            people.avenged(name);
            if let Some(day) = self.behavior.mood.as_ref().and_then(|_| world.rules.day((self.clock)())) {
                people.count_falls_on(day);
                people.fallen_today.push(name.to_lowercase());
            }
        }
        // Tell the ending after the fall and before the peace, even if the next turn releases the chase.
        if let Some(chase) = self.skull_hunt.chase.as_mut().filter(|c| !c.died && fell(c.id)) {
            let body = chase.prey.as_ref().and_then(|prey| prey.body(world));
            // One who only joined the hunt leaves the body to the first.
            let meeting = self.skull_hunt.meetings.get(&chase.name.to_lowercase());
            let body = body.filter(|_| told.is_none() && meeting.is_some_and(|m| m.joining.is_none()));
            self.pack.prey_fell(world, chase.id, body, now);
            chase.died = true;
            if chase.began.is_some() {
                self.shared.people.borrow_mut().skull_story(chase.ending(THEY_DIED));
            }
        }
        for (_, name, _) in fallen {
            self.shared.bands.borrow().skull_hunts.end_replies(&name, self.skull_hunt.session + now, true);
            self.leave_in_peace(&name, true);
        }
    }

    pub(super) fn begin_peace(&self, name: &str, died: bool) -> bool {
        let now = (self.clock)() as u64;
        let seconds = self.behavior.hunts.peace_seconds(died);
        self.shared.bands.borrow_mut().peace.begin(name, now, seconds, died)
    }

    fn leave_in_peace(&mut self, name: &str, died: bool) {
        let Some(line) = self.peace_line(name, died) else { return };
        if self.skull_hunt.fought(&name.to_lowercase()) {
            self.shared.people.borrow_mut().skull_story(line);
        } else {
            self.notes.push(Topic::Fight.story(line));
        }
    }

    fn peace_line(&self, name: &str, died: bool) -> Option<String> {
        self.begin_peace(name, died).then(|| {
            let rules = &self.behavior.hunts;
            let (n, unit) = if died { (rules.peace_days, "day") } else { (rules.peace_minutes, "minute") };
            let plural = if n == 1 { "" } else { "s" };
            format!("leaves {name} in peace for {n} {unit}{plural}")
        })
    }

    pub(super) fn hunts_players(&self) -> bool {
        let rules = &self.behavior.hunts;
        !self.bored()
            && !self.mood_over()
            && (rules.skulls || rules.grudges)
            && self.behavior.temperaments.real_players != RealPlayers::Off
    }

    /// Check before releasing a chase. The mark can arrive with the last blow
    /// or in the first update after it. Once clear, a new block is unrelated.
    pub(super) fn remember_skull_mark(&mut self, world: &World) {
        if !self.hunts_players()
            || (self.skull_hunt.chase.is_none() && !world.conditions.has(Condition::ProtectionZoneBlock))
        {
            self.skull_hunt.struck = false;
        }
    }

    pub(super) fn lost_the_skull(&self, world: &World) -> bool {
        let foe = self.skull_hunt.chase.as_ref().filter(|c| !c.grudge).and_then(|c| world.creatures.get(&c.id));
        foe.is_some_and(|c| !self.behavior.hunts.considers(c.skull))
    }

    /// Also checked against the last sighting before setting out. No position needed.
    fn eligible_foe(&self, world: &World, foe: duel::Opponent, people: &People) -> Result<(), Reason> {
        let rules = &self.behavior.hunts;
        let mark = foe.seen.map_or(Skull::None, |c| c.skull);
        if people.answers_mood(foe.name) {
            return Err(PEACE);
        }
        let grudge = self.over_a_grudge(foe.name, mark);
        if world.me().is_some_and(|me| me.skull == Skull::Orange)
            && (grudge || !matches!(mark, Skull::Red | Skull::Black))
        {
            return Err(MARKED);
        }
        if grudge {
            if !rules.grudges
                || self.shared.bots.borrow().contains(&foe.name.to_lowercase())
                || matches!(mark, Skull::Green | Skull::Other(_))
                || (people.grudge(foe.name).is_none()
                    && !self.shared.bands.borrow().joins_score(self.shared.owner, foe.name))
            {
                return Err(SETTLED);
            }
        } else if !rules.for_skull(mark) {
            return Err(SKULL_GONE);
        }
        self.fair_opponent(world, foe, people)
    }

    fn fair_opponent(&self, world: &World, foe: duel::Opponent, people: &People) -> Result<(), Reason> {
        if foe.level.is_some_and(|level| level < f64::from(world.stats.level) * self.behavior.hunts.weakest) {
            return Err(TOO_WEAK);
        }
        self.fair_player(foe.name, foe.seen, people)
    }

    fn fair_player(&self, name: &str, seen: Option<&Creature>, people: &People) -> Result<(), Reason> {
        if !self.behavior.temperaments.may_hunt(name) {
            return Err(EXEMPT);
        }
        if self.shared.bands.borrow().peace.holds(name, (self.clock)() as u64)
            && self.mood_fight.as_ref().is_none_or(|fight| fight.name != name)
        {
            return Err(PEACE);
        }
        if people.hunted_with_or_friend(name)
            || self.hunts_beside(name)
            || seen.is_some_and(|c| company::in_a_party(c.party_shield))
        {
            return Err(FRIEND);
        }
        Ok(())
    }

    fn over_a_grudge(&self, name: &str, mark: Skull) -> bool {
        let rules = &self.behavior.hunts;
        let skull = rules.for_skull(mark)
            && !self.skull_hunt.tracking.after(name)
            && !self.shared.bands.borrow().joins_score(self.shared.owner, name);
        self.skull_hunt.chase.as_ref().map_or(rules.grudges && !skull, |c| c.grudge)
    }

    /// Checked both when deciding and independently before each attack and cast.
    fn allowed_skull(&self, world: &World, foe: &Creature, people: &People, now: f64) -> Result<(), Reason> {
        if foe.name.is_empty() {
            return Err(UNKNOWN);
        }
        if !self.hunts_players() {
            return Err(DISABLED);
        }
        let here = Self::in_sight(world, foe)?;
        let key = foe.name.to_lowercase();
        if world.rules.looks.is_some() && world.level(&key).is_none() && !self.shared.bots.borrow().contains(&key) {
            return Err(NO_LEVEL);
        }
        self.eligible_foe(world, duel::Opponent::seen(world, foe), people)?;
        let rules = &self.behavior.hunts;
        if let Some(&why) = self.shared.bands.borrow().skull_hunts.stopped.get(&key) {
            return Err(why);
        }
        let meeting = self.met(&key, now)?;
        if meeting.joining.is_some()
            && (rules.joins == 0.0 || friend_hunting(&self.shared, world, people, &key).is_none())
        {
            return Err(CANNOT_JOIN);
        }
        self.bystanders(world, foe, people)?;
        let around = self.hunting_place(world, here, foe, now)?;
        let bands = self.shared.bands.borrow();
        if self.company.with().is_some() && !bands.follows(self.shared.owner) {
            return Err(IN_GROUP);
        }
        let grudge = self.over_a_grudge(&foe.name, foe.skull);
        if grudge && meeting.joining.is_some() && !bands.joins_score(self.shared.owner, &foe.name) {
            return Err(CANNOT_JOIN);
        }
        if bands.against(self.shared.owner).is_some() && !self.tracks_players() {
            return Err(DISABLED);
        }
        bands.check_band(&around, foe, grudge, meeting.joining.is_some(), rules.weakest)?;
        self.clear_path(world, here, foe, now)
    }

    fn bystanders(&self, world: &World, foe: &Creature, people: &People) -> Result<(), Reason> {
        let bots = self.shared.bots.borrow();
        let key = foe.name.to_lowercase();
        for other in world.visible_creatures() {
            if other.kind != CreatureKind::Player || other.id == world.player_id || other.id == foe.id {
                continue;
            }
            if marked_player(&self.shared, world, other, Some(&key)) {
                return Err(ANOTHER_SKULL);
            }
            if other.pos.z == foe.pos.z && other.pos.distance(foe.pos) <= 3 {
                let key = other.name.to_lowercase();
                let bot = bots.contains(&key)
                    && (!self.bored() || !self.mood_players() || self.shared.online.borrow().contains(&key));
                if !bot && (self.bored() || !people.tie(&other.name).good()) {
                    return Err(CROWDED);
                }
            }
        }
        Ok(())
    }

    /// Even under "full". Once the mood passes, a reply cannot restart the fight it picked.
    pub(super) fn mood_allows(&self, world: &World, foe: &Creature, people: &People, now: f64) -> bool {
        if !self.bored() {
            return !people.answers_mood(&foe.name) && (!self.mood_over() || !self.mood.victim(&foe.name));
        }
        self.mood_gate(world, foe, people, now, false)
    }

    // A look may supply the missing level. It excuses nothing else.
    pub(super) fn mood_gate(&self, world: &World, foe: &Creature, people: &People, now: f64, looking: bool) -> bool {
        let Ok(here) = Self::in_sight(world, foe) else { return false };
        let key = foe.name.to_lowercase();
        let bot = self.shared.bots.borrow().contains(&key);
        if world.unread
            || key.is_empty()
            || (bot && looking)
            || (!bot && !self.mood_players())
            || bot != self.shared.online.borrow().contains(&key)
            || people.fallen_today.contains(&key)
            || !self.alone(world, now)
            || self.met(&key, now).is_err()
            || self.bystanders(world, foe, people).is_err()
        {
            return false;
        }
        if bot {
            if self.mood_fight.is_some() || self.fair_opponent(world, duel::Opponent::seen(world, foe), people).is_err()
            {
                return false;
            }
        } else {
            if world.rules.looks.is_none()
                || !self.settled(now)
                || foe.party_shield != ot_game::PartyMark::None
                || people.asked_today.contains(&key)
                || self.fair_player(&foe.name, Some(foe), people).is_err()
                || self.skull_hunt.fighting.get(&key).is_some_and(|until| now < *until)
                || world.visible_creatures().any(|c| {
                    c.kind == CreatureKind::Monster
                        && c.health_percent > 0
                        && c.pos.z == foe.pos.z
                        && c.pos.distance(foe.pos) <= 3
                })
            {
                return false;
            }
            // Compare levels alone, both at full health, without credit for allies or supplies.
            let fresh = world.level_read_at(&key).is_some_and(|at| now - at <= MOOD_LEVEL_SECONDS);
            if let Some(level) = world.level(&key).filter(|_| fresh) {
                let (mine, theirs) = (f64::from(world.stats.level), f64::from(level));
                if level == 0
                    || theirs < mine * self.behavior.hunts.weakest
                    || mine < theirs * quarrel::easy_ratio(self.personality.brave).max(1.25)
                {
                    return false;
                }
            } else if !looking {
                return false;
            }
            let bands = self.shared.bands.borrow();
            let claims = &bands.skull_hunts;
            let owner = self.shared.owner;
            if bands.may_be_with_us(&key) || claims.stopped.contains_key(&key) {
                return false;
            }
            if let Some(fight) = &self.mood_fight {
                if fight.id != foe.id
                    || fight.name != foe.name
                    || !bands.peace.fighting(&key)
                    || now - fight.began >= tree::PICKED_FIGHT_SECONDS
                    || self.reflexes.target() != Some(foe.id)
                    || claims.mood.as_ref() != Some(&key)
                    || claims.hunting.get(&key).is_none_or(|owners| !owners.contains(&owner))
                    || bands.sent_against(&key) != 1
                {
                    return false;
                }
            } else if foe.health_percent <= 80
                || bands.peace.tried_today((self.clock)() as u64)
                || self.reflexes.target().is_some()
                || people.mood_victim.is_some()
                || !self.reflexes.players_attacking(world, now).is_empty()
                || people.seconds_since_pick(now).is_some_and(|since| since <= tree::PICK_A_FIGHT_AGAIN_SECONDS)
                || world.me().is_some_and(|me| tree::has_a_mark(me.skull))
                || quarrel::is_too_late(world.rules, (self.clock)())
                || bands.sent_against(&key) != 0
                || !claims.available(&key, owner, false, false)
            {
                return false;
            }
        }
        self.hunting_place(world, here, foe, now).is_ok() && self.clear_path(world, here, foe, now).is_ok()
    }

    fn met(&self, key: &str, now: f64) -> Result<&Meeting, Reason> {
        self.skull_hunt.meetings.get(key).filter(|m| now >= m.wait_until).ok_or(JUST_IN)
    }

    fn in_sight(world: &World, foe: &Creature) -> Result<Position, Reason> {
        let here = world.pos.ok_or(LOST_SIGHT)?;
        if foe.health_percent == 0 {
            return Err(THEY_DIED);
        }
        if world.dead
            || !foe.visible
            || foe.kind != CreatureKind::Player
            || foe.id == world.player_id
            || foe.pos.z != here.z
        {
            return Err(LOST_SIGHT);
        }
        Ok(here)
    }

    fn hunting_place<'a>(
        &'a self,
        world: &'a World,
        here: Position,
        foe: &Creature,
        now: f64,
    ) -> Result<pieces::Surroundings<'a>, Reason> {
        let knowledge = &self.shared.knowledge;
        if self.shared.island_at(here) || self.shared.island_at(foe.pos) {
            return Err(BEGINNERS);
        }
        if world.conditions.has(Condition::InProtectionZone) {
            return Err(NEAR_SAFETY);
        }
        let around = pieces::Surroundings { world, knowledge, claims: &self.shared.claims, owner: self.shared.owner };
        if self.giving_way(now) || tree::keeps_away_from(&around, here) || tree::keeps_away_from(&around, foe.pos) {
            return Err(GIVING_WAY);
        }
        Ok(around)
    }

    fn clear_path(&self, world: &World, here: Position, foe: &Creature, now: f64) -> Result<(), Reason> {
        let knowledge = &self.shared.knowledge;
        let rules = &self.behavior.hunts;
        let ground = (now, here, foe.pos, rules.far_from_safety);
        if self.skull_hunt.checked.get() != Some(ground) {
            if knowledge.near_safety(here, rules.far_from_safety)
                || (here != foe.pos && knowledge.near_safety(foe.pos, rules.far_from_safety))
            {
                return Err(NEAR_SAFETY);
            }
            if !reachable(world, here, foe.pos) {
                return Err(UNREACHABLE);
            }
            self.skull_hunt.checked.set(Some(ground));
        }
        Ok(())
    }

    fn lacks_healing(&self, world: &World, supplies: duel::Supplies, now: f64, mana: u32) -> bool {
        supplies.health == 0
            && !self.shared.knowledge.healing.iter().any(|s| {
                s.mana <= mana
                    && s.castable_by(self.pack.vocation(), u32::from(world.stats.level))
                    && self.reflexes.refused.get(&s.words).is_none_or(|until| now >= *until)
            })
    }

    fn short_of_mana(supplies: duel::Supplies) -> bool {
        supplies.mana_left.is_some_and(|mana| mana <= 0.6)
    }

    fn can_heal(&self, world: &World, supplies: duel::Supplies, now: f64) -> bool {
        self.settled(now)
            && world.stats.max_health > 0
            && self.behavior.reflexes.heal.is_some()
            && !self.lacks_healing(world, supplies, now, world.stats.mana)
    }

    pub(super) fn fit_to_hunt(&self, world: &World, supplies: duel::Supplies, now: f64) -> bool {
        self.can_heal(world, supplies, now)
            && reflexes::health_share(world) > HURT_SHARE
            && !Self::short_of_mana(supplies)
    }

    // Fear can decide before the hunt, and must reconsider even after a refusal.
    pub(super) fn can_watch_skulls(&self, eye: &duel::Eye, people: &People, armed: bool, now: f64) -> bool {
        let world = eye.world;
        let mut skulls = world.visible_creatures().filter(|c| {
            c.kind == CreatureKind::Player
                && c.id != world.player_id
                && c.health_percent > 0
                && colour(c.skull).is_some()
        });
        armed
            && eye.armed
            && super::dull::weapon(world).is_some()
            && self.can_heal(world, eye.supplies, now)
            // A few scratches from the monster in hand scare nobody off: the hunt waits for them to heal.
            && reflexes::health_share(world) >= super::IN_TROUBLE_SHARE
            && skulls.all(|foe| {
                let odds = duel::Odds { friends: 0, others: 0, my_health: 1.0, ..duel::odds(eye, foe, people) };
                easy(&odds, eye.brave)
            })
    }

    pub(super) fn skull_choice(
        &self,
        eye: &duel::Eye,
        people: &People,
        foe: duel::Opponent,
        armed: bool,
        busy: bool,
        now: f64,
    ) -> Choice {
        let world = eye.world;
        let mark = foe.seen.map_or(Skull::None, |c| c.skull);
        let tracking = self.skull_hunt.tracking.after(foe.name);
        // On its way to somebody it does not see yet.
        let away = tracking && !foe.seen.is_some_and(|c| c.visible);
        let meeting = self.skull_hunt.meetings.get(&foe.name.to_lowercase()).filter(|_| !away);
        let at = meeting.and_then(Meeting::decision_time).unwrap_or(now);
        let expired = now >= at + WAIT_SECONDS;
        if self.skull_hunt.crowded {
            return if expired { Choice::No(ANOTHER_SKULL) } else { Choice::Wait };
        }
        if !away && !expired && self.looks.waits_for(world, foe.name, now) {
            return Choice::Wait;
        }
        let joining = meeting.is_some_and(|m| m.joining.is_some());
        let rules = &self.behavior.hunts;
        let together = joining && self.shared.bands.borrow().joins_score(self.shared.owner, foe.name);
        let may_ask = tracking && rules.joins > 0.0;
        let chance = if together || (!tracking && rules.for_skull(mark)) {
            rules.chance(mark, people.tie(foe.name), eye.brave, joining)
        } else if joining {
            return Choice::No(CANNOT_JOIN);
        } else if people.last_avenged.is_some_and(|at| crate::wardrobe::today().saturating_sub(at) < WEEK) {
            return Choice::No(LATELY);
        } else {
            let Some((tie, age)) = people.grudge(foe.name).filter(|_| world.me().is_some()) else {
                return Choice::No(SETTLED);
            };
            rules.grudge_chance(tie, age, eye.brave)
        };
        // While busy, judge the fight as it would be alone and rested.
        let mut odds = duel::alone(eye, foe);
        if away {
            // On the road we judge the eventual fight. Seeing the player brings back the full checks.
            odds.my_health = 1.0;
            odds.their_health = 1.0;
        }
        let hurt = odds.my_health <= HURT_SHARE;
        let low = Self::short_of_mana(eye.supplies) || self.lacks_healing(world, eye.supplies, now, world.stats.mana);
        if hurt {
            odds.my_health = 1.0;
        }
        if low {
            odds.supplies.mana_left = None;
            odds.armed = true;
            odds.heals = true;
        }
        if may_ask && !away {
            odds.my_level += self.shared.bands.borrow().beside(self.shared.owner, world, odds.their_level);
        }
        let strong = if joining {
            odds.my_level >= self.behavior.hunts.joins_from * odds.their_level
        } else {
            easy(&odds, eye.brave)
        };
        let leaving = self.skulls.values().any(|d| matches!(d, super::skulls::Decision::Left { .. }));
        let walking =
            *self.mover.state() == crate::mover::MoveState::Moving || now - self.last_step < super::WALKING_SECONDS;
        let marked = world.me().is_some_and(|me| me.skull != Skull::Orange && tree::has_a_mark(me.skull))
            || world.conditions.has(Condition::ProtectionZoneBlock);
        let unready = busy
            || meeting.is_some_and(|m| m.ready != Some(true) || now < at)
            || hurt
            || low
            || self.fleeing
            || world.conditions.has(Condition::Paralysed)
            || self.at_a_counter
            || world.shop.is_some();
        let no_heal =
            self.behavior.reflexes.heal.is_none() || self.lacks_healing(world, eye.supplies, now, world.stats.max_mana);
        let allowed = match foe.seen {
            Some(c) if !away => self.allowed_skull(world, c, people, now),
            _ if away => self.eligible_foe(world, foe, people),
            _ => Err(UNKNOWN),
        };
        match allowed {
            Err(NO_LEVEL) if !expired => Choice::Wait,
            Err(why) => Choice::No(why),
            _ if !armed || super::dull::weapon(world).is_none() => Choice::No(UNARMED),
            _ if chance == 0.0 => Choice::No(NOT_TODAY),
            _ if world.stats.max_health == 0 || no_heal => Choice::No(NO_HEAL),
            _ if quarrel::is_too_late(world.rules, (self.clock)()) => Choice::No(LATE),
            _ if self.making_room.is_some() || self.to_shelter => Choice::No(LEAVING),
            _ if leaving || self.gets_out.is_some() => Choice::No(FLEEING),
            _ if self.company.begins(now) => Choice::No(GATHERING),
            _ if !self.settled(now) => Choice::No(SETTLING),
            _ if !strong && (!away || !may_ask) => Choice::TooStrong(odds, eye.brave),
            _ if expired && hurt => Choice::No(HURT),
            _ if expired && low => Choice::No(LOW_MANA),
            _ if expired && marked => Choice::No(MARKED),
            _ if expired => Choice::No(BUSY),
            _ if unready || marked => Choice::Wait,
            _ if away => Choice::Search {
                chance,
                level: foe.level.map(|_| odds.their_level),
                alone: foe.level.is_none() || strong,
            },
            _ if !may_ask && !together && !self.plan_fights && !walking && self.hunting_ground().is_none() => {
                Choice::No(IDLE)
            }
            _ => Choice::Roll(chance),
        }
    }

    pub(crate) fn refusals(&mut self) -> Vec<String> {
        std::mem::take(&mut self.skull_hunt.refusals)
    }

    pub(super) fn choose_skull(&mut self, world: &World, choices: &[(u32, Choice)], helping: bool) {
        let hunt = &mut self.skull_hunt;
        for &(id, choice) in choices {
            let foe = &world.creatures[&id];
            let Some(meeting) = hunt.meetings.get_mut(&foe.name.to_lowercase()) else { continue };
            let chance = match choice {
                Choice::No(why) => {
                    meeting.refuse(foe, why, &mut hunt.refusals);
                    continue;
                }
                Choice::TooStrong(odds, brave) => {
                    let known = hunt.refusals.len();
                    meeting.refuse(foe, TOO_STRONG, &mut hunt.refusals);
                    if let Some(line) = hunt.refusals.get_mut(known) {
                        *line += &format!(" ({}, strength {:.2}, brave {brave:.2})", odds.in_words(), odds.ratio());
                    }
                    continue;
                }
                Choice::Roll(chance) if !helping => chance,
                _ => continue,
            };
            meeting.decided = true;
            let mut bands = self.shared.bands.borrow_mut();
            let tracked = hunt.tracking.after(&foe.name);
            let together = meeting.joining.is_some() && bands.joins_score(self.shared.owner, &foe.name);
            let grudge = tracked || together || !self.behavior.hunts.for_skull(foe.skull);
            let limit = if grudge && !together { 1 } else { HUNTERS };
            if bands.sent_against(&foe.name) >= limit
                || (grudge && !together && bands.skull_hunts.grudge.is_some())
                || !bands.skull_hunts.claim(&foe.name, self.shared.owner, meeting.joining.is_some(), together)
            {
                meeting.refuse(foe, CLAIMED, &mut hunt.refusals);
                continue;
            }
            if tracked || self.rng.chance(chance) {
                if grudge && !together {
                    bands.skull_hunts.grudge = Some(foe.name.to_lowercase());
                }
                hunt.chase =
                    Some(Chase { id, grudge, tracked, name: foe.name.clone(), began: None, died: false, prey: None });
            } else {
                bands.skull_hunts.release(&foe.name, self.shared.owner, false);
                meeting.declined = true;
                meeting.refuse(foe, NOT_TODAY, &mut hunt.refusals);
            }
            break;
        }
    }

    fn check_chase(&self, world: &World, people: &People, now: f64) -> Result<u32, Reason> {
        let chase = self.skull_hunt.chase.as_ref().ok_or(NO_HUNT)?;
        if chase.died {
            return Err(THEY_DIED);
        }
        let foe = world.creatures.get(&chase.id).filter(|c| c.name == chase.name).ok_or(LOST_SIGHT)?;
        self.allowed_skull(world, foe, people, now)?;
        let bands = self.shared.bands.borrow();
        let owners = bands.skull_hunts.hunting.get(&chase.name.to_lowercase());
        if owners.is_none_or(|ids| !ids.contains(&self.shared.owner)) {
            return Err(OVER);
        }
        if bands.against(self.shared.owner).is_some() {
            let level = duel::level_of(world, foe, 0.0);
            let ours = f64::from(world.stats.level) + bands.beside(self.shared.owner, world, level);
            let needs = if chase.tracked { LEVEL_LEAD } else { self.behavior.hunts.joins_from };
            if ours < needs * level {
                return Err(TOO_STRONG);
            }
        }
        if chase.began.is_some_and(|at| now - at >= tree::PICKED_FIGHT_SECONDS) {
            return Err(TOO_LONG);
        }
        Ok(chase.id)
    }

    pub(super) fn skull_target(&self, world: &World, people: &People, now: f64) -> Option<u32> {
        self.check_chase(world, people, now).ok()
    }

    pub(super) fn guard_skull_hunt(&mut self, world: &World, now: f64) -> bool {
        self.skull_hunt.checked.set(None);
        let Some(chase) = &self.skull_hunt.chase else { return false };
        let check = self.check_chase(world, &self.shared.people.borrow(), now);
        let lost = chase.began.is_some() && self.reflexes.target() != Some(chase.id);
        let reason = match check {
            Err(why) => why,
            Ok(_) if lost => LOST_TARGET,
            Ok(id) if self.reflexes.players_attacking(world, now).iter().any(|&who| who != id) => UNDER_ATTACK,
            Ok(id) => return self.reflexes.target() == Some(id),
        };
        self.finish_skull_hunt(reason, now);
        self.mover.stop();
        false
    }

    fn driven_off_by_monsters(&self, world: &World, hunter: &hunting::Hunter, monsters: &[u32]) -> bool {
        if monsters.is_empty() {
            return false;
        }
        if reflexes::health_share(world) < STILL_WELL {
            return true;
        }
        // The danger map weighs at most three at once. In a larger crowd, only
        // stay to finish a fight that is already well on its way.
        if monsters.len() > crate::knowledge::AT_ONCE
            && self.skull_hunt.target().is_none_or(|id| world.creatures[&id].health_percent > 50)
        {
            return true;
        }
        let mut names: Vec<_> = monsters.iter().map(|id| world.creatures[id].name.as_str()).collect();
        names.sort_unstable();
        !hunting::takes_on_all(&self.shared.knowledge, &names, hunter)
    }

    /// Once the other player hits back, the duel decides whether to fight or run.
    pub(super) fn follow_skull(
        &mut self,
        world: &World,
        fight: &super::Fight,
        hunter: &hunting::Hunter,
        people: &mut People,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<u32> {
        let id = self.skull_hunt.target()?;
        let duel::Response { advice, armed, ref monsters, .. } = fight.response;
        let (reason, lost) = match self.check_chase(world, people, now) {
            Err(why) => (why, false),
            Ok(_) if !armed => (UNARMED, advice.runs),
            Ok(_) if advice.runs || advice.stays => (FLEEING, true),
            Ok(_) if self.driven_off_by_monsters(world, hunter, monsters) => (UNDER_ATTACK, false),
            Ok(_) => return Some(id),
        };
        self.end_skull_hunt(reason, lost, now, people);
        self.reflexes.stand_down(&mut self.mover, out);
        None
    }

    pub(super) fn pursued(&mut self, world: &World, people: &mut People, now: f64, sent: &[Deed]) {
        let Some(chase) = &mut self.skull_hunt.chase else { return };
        if chase.began.is_none() {
            if !sent.contains(&Deed::Attack(chase.id)) {
                self.drop_skull_claim();
                return;
            }
            chase.began = Some(now);
            self.skull_hunt.struck = true;
            let key = chase.name.to_lowercase();
            let mut bands = self.shared.bands.borrow_mut();
            if chase.tracked && bands.leads(self.shared.owner) {
                bands.skull_hunts.leading = Some(self.shared.owner);
                let members = bands.members(self.shared.owner);
                if let Some(replies) = bands.skull_hunts.replies.get_mut(&key) {
                    replies.followers = members.into_iter().map(|(id, _)| id).collect();
                }
            }
            let Some(meeting) = self.skull_hunt.meetings.get_mut(&key) else { return };
            if !chase.tracked && meeting.joining.is_none() {
                bands.skull_hunts.start_replies(&key, self.skull_hunt.session + now);
            }
            if let Some(replies) = bands.skull_hunts.replies.get(&key) {
                people.excuse_hunt(&chase.name, now, self.skull_hunt.session, &replies.deadline);
            }
            drop(bands);
            people.record_pick(&chase.name, now);
            meeting.fought = true;
            let line = match (meeting.joining, colour(world.creatures[&chase.id].skull)) {
                _ if chase.grudge => format!("goes for {}, over an old score", chase.name),
                (Some(id), Some(mark)) => {
                    format!(
                        "joins {} against {}, who has a {mark} skull",
                        world.creatures.get(&id).map_or("a friend", |c| &c.name),
                        chase.name
                    )
                }
                (None, Some(mark)) => format!("goes for {}, who has a {mark} skull", chase.name),
                (_, None) => return,
            };
            people.skull_story(line);
        }
        let Some(chase) = &mut self.skull_hunt.chase else { return };
        chase.prey = world.creatures.get(&chase.id).filter(|c| c.name == chase.name).map(|c| Prey::seen(world, c));
    }

    pub(super) fn finish_skull_hunt(&mut self, why: Reason, now: f64) {
        if self.skull_hunt.chase.is_some() {
            let people = Rc::clone(&self.shared.people);
            self.end_skull_hunt(why, false, now, &mut people.borrow_mut());
        }
    }

    pub(super) fn end_skull_hunt(&mut self, why: Reason, lost: bool, now: f64, people: &mut People) {
        let Some((chase, ended)) = self.release_skull(now) else { return };
        self.company.fought_with_band(now);
        let name = chase.name.to_lowercase();
        if !lost {
            self.reflexes.spare(chase.id, name, now + TRUCE_SECONDS);
        }
        if !chase.died {
            people.skull_story(chase.ending(why));
        }
        // If they fell to the bot the longer peace has begun already, and stays.
        if ended {
            if let Some(line) = self.peace_line(&chase.name, false) {
                people.skull_story(line);
            }
        }
    }

    /// Only a hunter who sent an attack can end the hunt for everybody.
    fn release_skull(&mut self, now: f64) -> Option<(Chase, bool)> {
        let chase = self.skull_hunt.chase.take()?;
        let began = chase.began.is_some();
        let mut bands = self.shared.bands.borrow_mut();
        let ended = bands.skull_hunts.release(&chase.name, self.shared.owner, began);
        if ended && (began || chase.tracked) {
            bands.skull_hunts.end_replies(&chase.name, self.skull_hunt.session + now, chase.died);
        }
        if chase.tracked {
            bands.dissolve(self.shared.owner);
        }
        if !began {
            self.skull_hunt.end_meeting(&chase.name, self.skull_hunt.turn);
        }
        began.then_some((chase, ended))
    }

    pub(super) fn drop_skull_claim(&mut self) {
        if self.skull_hunt.chase.is_none() {
            return;
        }
        let elapsed = self.shared.bands.borrow_mut().skull_hunts.elapsed() - self.skull_hunt.session;
        if let Some((chase, true)) = self.release_skull(self.skull_hunt.now.max(elapsed)) {
            self.begin_peace(&chase.name, false);
        }
    }
}

#[cfg(test)]
mod tests {
    mod bands;
    mod drops;
    mod grudges;
    mod joining;
    mod looks;
    mod tracking;
    mod white;

    use super::*;
    use crate::brain::tests::{among_snakes, appears, brain_with, druid, has, healing_spells, RAT};
    use crate::brain::{pace, Shared};
    use crate::rng::Rng;
    use crate::world::tests::{stand_at, world, HOLE, ME, ROD, XML_TELEPORT};
    use crate::world::Entry;
    use ot_game::report::Notice;
    use ot_game::{Conditions, Item, Slot, Speech};

    const ANA: u32 = 0x1000_0010;
    const PLAN: &str = r#"
[plan.main]
steps = [{ wait = [300, 300] }]
[players.attacks]
on_real_players = "defend"
[players.hunts]
skulls = true
red = { stranger = 1, rival = 1, enemy = 1 }
white = { stranger = 1, rival = 1, enemy = 1 }
far_from_safety = 15
weakest = 0.5
[reflex.fight_back]
calm_after_seconds = 8
[reflex.flee]
below = 0.5
[reflex.heal]
below = 0.6
[reflex.strike]
keep_mana = 0.5
runes = [{ name = "bolt rune", vocations = ["druid"], count = 5, health = 500, kind = "ordinary" }]
"#;

    // The safe tile is at x = 100. Both players are just outside the buffer.
    fn meeting(mark: Skull) -> (Brain, World) {
        meeting_with_rune(mark, true)
    }

    fn meeting_with_rune(mark: Skull, direct_hit: bool) -> (Brain, World) {
        let mut knowledge = crate::knowledge::tests::knowledge(&["T................................", ":", ":"]);
        knowledge.learn_spells(&healing_spells());
        let bolt = ot_data::Spell {
            group: "attack".into(),
            aggressive: true,
            at_the_target: true,
            need_target: true,
            direct_hit: true,
            damage: "physical".into(),
            words: "bolt".into(),
            cooldown_ms: 60000,
            ..Default::default()
        };
        // This would win on level if the cast path admitted a blast at the target.
        knowledge.strikes.push(ot_data::Spell { words: "blast".into(), direct_hit: false, level: 2, ..bolt.clone() });
        knowledge.strikes.push(bolt.clone());
        knowledge.runes.push(ot_data::Spell { name: "bolt rune".into(), rune: true, rune_id: 401, direct_hit, ..bolt });
        let shared = Shared { owner: 1, vocation: "druid".into(), knowledge: Rc::new(knowledge), ..Default::default() };
        let mut brain = brain_with(PLAN, shared);
        Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("bob".into());
        brain.in_the_game_since = Some(-100.0);
        brain.clock = || 100_000.0;
        brain.last_step = 10.0;
        brain.reflexes.pace = Default::default();
        brain.personality.brave = 1.0;
        Rc::make_mut(&mut brain.behavior).company.skull_seconds = (1.0, 1.0);
        let mut world = world();
        stand_at(&mut world, Position::new(115, 100, 7));
        has(&mut world, 200, 100);
        world.stats.level = 40;
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
        world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        world.inventory[Slot::Belt] = Some(Item::new(401));
        appears(&mut world, ANA, "Ana", Position::new(116, 100, 7));
        let ana = world.creatures.get_mut(&ANA).unwrap();
        ana.speed = world.rules.walking.speed_at(25);
        ana.skull = mark;
        passage(&mut world, HOLE);
        (brain, world)
    }

    // A visible way in, so the meeting need only wait for the bot's reaction.
    fn passage(world: &mut World, item: u16) {
        let beside = world.creatures[&ANA].pos.offset(0, 1).unwrap();
        world.tiles.get_mut(&beside).unwrap().push(crate::world::Entry::Item(Item::new(item)));
    }

    fn turn(brain: &mut Brain, world: &World, now: f64) -> Vec<Deed> {
        let mut out = Vec::new();
        brain.tick(world, now, &mut out);
        out
    }

    fn ana_hit() -> Event {
        blow_by(2, "Ana")
    }

    /// What the server says when `by` has struck the bot.
    pub(super) fn blow_by(lost: u32, by: &str) -> Event {
        let text = format!("You lose {lost} hitpoints due to an attack by {by}.");
        Event::Message { class: Notice::Event, text }
    }

    fn ana_strikes(brain: &mut Brain, world: &World, now: f64) {
        brain.on_events(world, &[ana_hit()], now);
    }

    fn with_world_chat(world: &mut World) {
        let talk = crate::profile::PROFILES.iter().map(|p| p.rules().talk).find(|t| t.public.is_some()).unwrap();
        world.rules = Box::leak(Box::new(ot_game::Rules { talk, ..*world.rules }));
    }

    const PUBLIC_SKULLS: [Skull; 3] = [Skull::White, Skull::Red, Skull::Black];

    #[test]
    fn a_public_skull_excuses_the_blow_but_peace_ends_and_the_bot_still_defends_itself() {
        use crate::brain::talk::channel::Kind as News;
        for mark in [Skull::None, Skull::Orange, Skull::Other(7)].into_iter().chain(PUBLIC_SKULLS) {
            let (mut brain, mut world) = meeting(Skull::Yellow);
            Rc::make_mut(&mut brain.behavior).hunts.skulls = false;
            with_world_chat(&mut world);
            brain.shared.bands.borrow_mut().peace.begin("Ana", 99_990, 3600, true);
            world.creatures.get_mut(&ME).unwrap().skull = mark;
            brain.temper.fights_back = 1.0;
            brain.personality.patient = 0.0;
            let wrong = !PUBLIC_SKULLS.contains(&mark);
            let mut fought = false;
            for second in 10..25 {
                let now = f64::from(second);
                ana_strikes(&mut brain, &world, now);
                assert!(!brain.shared.bands.borrow().peace.holds("Ana", 100_000));
                let news = brain.shared.people.borrow_mut().take_news(now);
                assert_eq!(news.is_some_and(|(story, _)| story.kind() == News::Hit), wrong, "{mark:?}");
                fought |= turn(&mut brain, &world, now).contains(&Deed::Attack(ANA));
            }
            assert!(fought, "{mark:?}");
            assert_eq!(brain.shared.people.borrow().standing("Ana").hurt > 0, wrong, "{mark:?}");
        }
    }

    #[test]
    fn a_public_skull_matters_when_the_blow_came_even_if_the_armour_stopped_it() {
        for hit in [[Event::AttackedBy { id: ANA }], [ana_hit()]] {
            let (mut brain, mut world) = meeting(Skull::Yellow);
            world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
            brain.on_events(&world, &hit, 10.0);
            world.creatures.get_mut(&ME).unwrap().skull = Skull::Orange;
            turn(&mut brain, &world, 10.1);
            assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 0);
            for now in [13.0, 16.0, 19.0] {
                brain.on_events(&world, &hit, now);
                turn(&mut brain, &world, now);
                assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 1);
            }
            // The earlier attack is still remembered, but the fatal blow was by right.
            world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
            ana_strikes(&mut brain, &world, 20.0);
            brain.on_events(&world, &[Event::Died], 21.1);
            assert_eq!(brain.shared.people.borrow().standing("Ana").killed, 0);
        }
    }

    #[test]
    fn two_notices_of_a_fresh_blow_while_poisoned_do_not_excuse_the_kill() {
        let (mut brain, mut world) = meeting(Skull::Yellow);
        world.conditions = Conditions::NONE.with(Condition::Poisoned);
        world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
        ana_strikes(&mut brain, &world, 10.0);
        world.creatures.get_mut(&ME).unwrap().skull = Skull::None;
        brain.on_events(&world, &[Event::AttackedBy { id: ANA }, ana_hit(), ana_hit()], 11.0);
        turn(&mut brain, &world, 11.0);
        brain.on_events(&world, &[Event::Died], 11.1);
        let standing = brain.shared.people.borrow().standing("Ana");
        assert_eq!((standing.hurt, standing.killed), (1, 1));
    }

    fn willing() -> Rng {
        let seed = (0..100).find(|&seed| Rng::seeded(seed).unit() < 0.2).unwrap();
        Rng::seeded(seed)
    }

    fn decide(brain: &mut Brain, world: &World) -> Vec<Deed> {
        for now in [10.0, 10.9] {
            assert!(!turn(brain, world, now).contains(&Deed::Attack(ANA)));
        }
        brain.next_evaluation = 20.0;
        // A willing roll even for a careful bot.
        brain.rng = willing();
        turn(brain, world, 11.0)
    }

    fn catch(out: &[Deed], on: bool) -> bool {
        out.iter().any(|d| matches!(d, Deed::FightModes { secure, .. } if *secure == on))
    }

    fn spell(out: &[Deed]) -> bool {
        out.contains(&Deed::Say(Speech::Say("bolt".into())))
    }

    fn rune(out: &[Deed]) -> bool {
        out.iter().any(|d| matches!(d, Deed::UseOnCreature { item_id: 401, creature_id: ANA, .. }))
    }

    fn gate_meeting(mark: Skull) -> (Brain, World) {
        let (mut brain, world) = meeting(mark);
        if mark == Skull::None {
            Rc::make_mut(&mut brain.behavior).hunts.grudges = true;
            brain.shared.people.borrow_mut().wronged_by("Ana");
        }
        (brain, world)
    }

    fn all_hunts<T: Copy>(cases: impl IntoIterator<Item = T>) -> impl Iterator<Item = (T, Skull)> {
        cases.into_iter().flat_map(|case| [Skull::Red, Skull::White, Skull::None].map(|mark| (case, mark)))
    }

    #[test]
    fn own_skull_changes_are_told_once_even_with_hunts_off() {
        let (mut brain, mut world) = meeting(Skull::Red);
        Rc::make_mut(&mut brain.behavior).hunts.skulls = false;
        for _ in 0..2 {
            brain.shared.people.borrow_mut().begin_session();
            brain.on_events(&world, &[], 0.0);
        }
        for skull in [Skull::None, Skull::Green, Skull::White, Skull::Red, Skull::Black, Skull::None] {
            for _ in 0..2 {
                let mut events = Vec::new();
                world.apply(ot_game::Report::CreatureSkull { id: ME, skull }, 1.0, &mut events);
                brain.on_events(&world, &events, 1.0);
            }
        }
        let lines = ["has a white skull now", "has a red skull now", "has a black skull now", "the skull is gone"];
        assert_eq!(brain.news(), lines);
        assert_eq!(brain.lasting(), lines);
    }

    #[test]
    fn the_log_and_diary_tell_the_hunt_in_order_even_if_read_only_at_the_end() {
        for died in [true, false] {
            let (mut brain, mut world) = meeting(Skull::Red);
            assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            let ana = world.creatures.get_mut(&ANA).unwrap();
            let (why, peace) = if died {
                ana.health_percent = 0;
                ("they died", "3 days")
            } else {
                ana.skull = Skull::None;
                ("the skull is gone", "60 minutes")
            };
            brain.on_events(&world, &[], 12.0);
            turn(&mut brain, &world, 12.0);
            let mut expected = vec![
                "goes for Ana, who has a red skull".to_string(),
                format!("lets Ana go: {why}"),
                format!("leaves Ana in peace for {peace}"),
            ];
            for (diary, lines) in [(false, brain.news()), (true, brain.lasting())] {
                if diary && died {
                    expected.insert(1, "fought until Ana fell".to_string());
                }
                let hunt: Vec<_> = lines.into_iter().filter(|s| expected.contains(s)).collect();
                assert_eq!(hunt, expected);
            }
        }
    }

    #[test]
    fn only_white_red_and_black_after_a_moment_even_on_another_bot() {
        let private = [Skull::None, Skull::Yellow, Skull::Green, Skull::Orange, Skull::Other(7)];
        for mark in private.into_iter().chain(PUBLIC_SKULLS) {
            for bot in [false, true] {
                let (mut brain, world) = meeting(mark);
                if bot {
                    brain.shared.bots.borrow_mut().insert("ana".into());
                    brain.shared.online.borrow_mut().insert("ana".into());
                }
                let out = decide(&mut brain, &world);
                let goes = PUBLIC_SKULLS.contains(&mark);
                assert_eq!(out.contains(&Deed::Attack(ANA)), goes, "{mark:?} bot {bot} {out:?}");
                assert_eq!(catch(&out, false), goes);
                assert_eq!(brain.shared.people.borrow().picked_on("ANA", 11.0), goes);
                if goes {
                    let colour = format!("{mark:?}").to_lowercase();
                    assert!(brain.news().contains(&format!("goes for Ana, who has a {colour} skull")));
                }
            }
        }
    }

    #[test]
    fn off_takes_no_roll_or_extra_reaction() {
        let (mut brain, world) = meeting(Skull::Red);
        Rc::make_mut(&mut brain.behavior).hunts.skulls = false;
        Rc::make_mut(&mut brain.behavior).company.skull_seconds = (1.0, 3.0);
        let mut expected = brain.rng.clone();
        brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
        let mut pace = brain.reflexes.pace.clone();
        brain.meet_skulls(&world, world.pos.unwrap(), 10.0);
        assert!(brain.skull_hunt.meetings.is_empty());
        assert_eq!(brain.rng.next_u64(), expected.next_u64());
        assert_eq!(brain.reflexes.pace.seconds(0.0), pace.seconds(0.0));
        brain.reflexes.pace = Default::default();
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    }

    #[test]
    fn an_unknown_player_gets_no_meeting_even_on_a_clear_path() {
        let (mut brain, mut world) = meeting(Skull::Red);
        world.creatures.get_mut(&ANA).unwrap().name.clear();
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert!(brain.skull_hunt.meetings.is_empty());
        assert_eq!(
            brain.allowed_skull(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), 11.0),
            Err(UNKNOWN)
        );
    }

    fn prowler(mark: Skull, bot: bool) -> (Brain, World) {
        let (mut brain, mut world) = among_snakes(false);
        let at = world.pos.unwrap().offset(-2, 0).unwrap();
        appears(&mut world, ANA, "Ana", at);
        world.creatures.get_mut(&ANA).unwrap().skull = mark;
        if bot {
            brain.shared.bots.borrow_mut().insert("ana".into());
            brain.shared.online.borrow_mut().insert("ana".into());
        }
        brain.clock = || 100_000.0;
        brain.temper.attacks = true;
        brain.rng = Rng::seeded(2);
        brain.personality.brave = if bot { 1.0 } else { 0.1 };
        Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Full;
        (brain, world)
    }

    #[test]
    fn with_hunts_off_naming_orange_changes_neither_deeds_nor_draws() {
        let setup = |mark| {
            let (mut brain, mut world) = prowler(mark, false);
            world.creatures.get_mut(&ME).unwrap().skull = mark;
            Rc::make_mut(&mut brain.behavior).hunts.skulls = false;
            brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
            (brain, world)
        };
        let (mut before, old) = setup(Skull::Other(7));
        let (mut after, orange) = setup(Skull::Orange);
        for now in [1.0, 2.0, 4.0, 7.0, 9.0] {
            assert_eq!(turn(&mut before, &old, now), turn(&mut after, &orange, now));
            assert_eq!(before.rng.clone().next_u64(), after.rng.clone().next_u64());
            assert_eq!(before.channel_rng.clone().next_u64(), after.channel_rng.clone().next_u64());
            assert_eq!(before.reflexes.pace.clone().seconds(0.0), after.reflexes.pace.clone().seconds(0.0));
        }
    }

    #[test]
    fn off_preserves_whole_turns_of_fear_and_ordinary_aggression() {
        for bot in [false, true] {
            // White triggers the same fear. Against another bot even an unmarked player is fair game.
            let (mut before, plain) = prowler(if bot { Skull::None } else { Skull::White }, bot);
            let (mut after, red) = prowler(Skull::Red, bot);
            before.reflexes.pace = pace::Pace::of(&before.personality, 23);
            after.reflexes.pace = before.reflexes.pace.clone();
            Rc::make_mut(&mut after.behavior).hunts.skulls = false;
            let mut attacked = false;
            for now in [1.0, 2.0, 4.0, 7.0, 9.0] {
                let deeds = turn(&mut after, &red, now);
                assert_eq!(deeds, turn(&mut before, &plain, now));
                let sample = |mut rng: Rng| [(); 4].map(|_| rng.next_u64());
                assert_eq!(sample(after.rng.clone()), sample(before.rng.clone()));
                assert_eq!(after.reflexes.pace.clone().seconds(0.0), before.reflexes.pace.clone().seconds(0.0));
                attacked |= deeds.contains(&Deed::Attack(ANA));
            }
            assert_eq!(attacked, bot);
            assert_eq!(after.news().iter().any(|s| s.contains("leaves because of a player")), !bot);
        }
    }

    #[test]
    fn a_marked_defender_takes_the_same_turns_and_draws_with_skull_hunts_on_or_off() {
        let (mut on, mut world) = meeting(Skull::Yellow);
        let (mut off, _) = meeting(Skull::Yellow);
        Rc::make_mut(&mut off.behavior).hunts.skulls = false;
        let mut fought = false;
        for second in 10..35 {
            let now = f64::from(second);
            if second < 20 {
                for brain in [&mut on, &mut off] {
                    ana_strikes(brain, &world, now);
                }
            }
            let deeds = turn(&mut on, &world, now);
            assert_eq!(deeds, turn(&mut off, &world, now));
            assert_eq!(on.news(), off.news());
            assert_eq!(on.status.activity, off.status.activity);
            let sample = |mut rng: Rng| [(); 4].map(|_| rng.next_u64());
            assert_eq!(sample(on.rng.clone()), sample(off.rng.clone()));
            assert!(!on.prowl.lies_in_wait() && !off.prowl.lies_in_wait());
            if deeds.contains(&Deed::Attack(ANA)) {
                fought = true;
                world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock);
            }
        }
        assert!(fought);
    }

    #[test]
    fn the_owner_can_spare_a_player_from_prowling_and_quarrels_even_under_full() {
        for quarrel in [false, true] {
            for spared in ["neither", "owner", "peace"] {
                let (mut brain, mut world) = prowler(Skull::None, false);
                brain.personality.brave = 1.0;
                world.creatures.get_mut(&ANA).unwrap().health_percent = 20;
                if quarrel {
                    brain.temper.attacks = false;
                    brain.temper.quarrels = 1.0;
                    brain.quarrels.has_beside("Ana", 1.0, 1.0);
                }
                match spared {
                    "owner" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into()),
                    "peace" => brain.leave_in_peace("aNA", true),
                    _ => {}
                }
                let mut out = turn(&mut brain, &world, 1.0);
                out.extend(turn(&mut brain, &world, 2.0));
                assert_eq!(out.contains(&Deed::Attack(ANA)), spared == "neither", "{quarrel} {spared} {out:?}");
            }
        }
    }

    #[test]
    fn another_bots_peace_stops_an_ordinary_fight_already_picked() {
        let (mut brain, mut world) = prowler(Skull::None, false);
        brain.personality.brave = 1.0;
        world.creatures.get_mut(&ANA).unwrap().health_percent = 20;
        let mut out = turn(&mut brain, &world, 1.0);
        out.extend(turn(&mut brain, &world, 2.0));
        assert!(out.contains(&Deed::Attack(ANA)));
        brain.shared.bands.borrow_mut().peace.begin("ANA", 100_000, 3600, false);
        let out = turn(&mut brain, &world, 3.0);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
        assert!(!out.contains(&Deed::Attack(ANA)));
    }

    #[test]
    fn a_fallen_player_is_spared_by_other_prowlers_a_fallen_bot_only_by_skull_hunts() {
        for bot in [false, true] {
            a_second_prowler_meets_the_fallen(bot);
        }
    }

    fn a_second_prowler_meets_the_fallen(bot: bool) {
        let (mut killer, mut world) = prowler(Skull::None, bot);
        let (mut next, mut elsewhere) = prowler(Skull::None, bot);
        killer.personality.brave = 1.0;
        next.personality.brave = 1.0;
        world.creatures.get_mut(&ANA).unwrap().health_percent = 20;
        elsewhere.creatures.get_mut(&ANA).unwrap().health_percent = 20;
        next.shared.owner = 2;
        next.shared.bands = Rc::clone(&killer.shared.bands);
        let mut out = turn(&mut killer, &world, 1.0);
        out.extend(turn(&mut killer, &world, 2.0));
        assert!(out.contains(&Deed::Attack(ANA)));
        // Not a blow before it stands beside them.
        assert!(killer.reflexes.struck_players.is_empty());
        let beside = world.pos.unwrap().offset(-1, 0).unwrap();
        world.creatures.get_mut(&ANA).unwrap().pos = beside;
        turn(&mut killer, &world, 2.5);
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        turn(&mut killer, &world, 3.0);
        assert!(next.shared.people.borrow().seconds_since_pick(1.0).is_none());
        next.clock = || 359_199.0;
        let struck =
            [1.0, 2.0, 4.0, 7.0, 9.0].iter().any(|&now| turn(&mut next, &elsewhere, now).contains(&Deed::Attack(ANA)));
        assert_eq!(struck, bot);
        let bands = next.shared.bands.borrow();
        assert!(bands.peace.holds("Ana", 359_199));
        assert!(!bands.peace.holds("Ana", 359_200));
    }

    #[test]
    fn arrival_in_the_middle_delays_only_the_hunt_and_the_gate_checks_the_time() {
        for (way, mark) in all_hunts(["middle", "stairs", "teleport", "edge"]) {
            let (mut brain, mut world) = gate_meeting(mark);
            brain.personality.brave = 0.2;
            let here = world.pos.unwrap();
            world.tiles.get_mut(&Position::new(116, 101, 7)).unwrap().pop();
            match way {
                "stairs" => passage(&mut world, HOLE),
                "teleport" => passage(&mut world, XML_TELEPORT),
                "edge" => {
                    let edge = here.offset(0, -world.rules.sight.view_y).unwrap();
                    appears(&mut world, ANA, "Ana", edge);
                    let ana = world.creatures.get_mut(&ANA).unwrap();
                    ana.skull = mark;
                    ana.speed = world.rules.walking.speed_at(25);
                }
                _ => {}
            }
            let out = decide(&mut brain, &world);
            assert_eq!(out.contains(&Deed::Attack(ANA)), way != "middle", "{way} {out:?}");
            if way == "middle" {
                assert!(brain.gets_out.is_none());
                brain.last_step = 39.0;
                assert!(!turn(&mut brain, &world, 39.99).contains(&Deed::Attack(ANA)));
                assert_eq!(
                    brain.allowed_skull(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), 39.99),
                    Err(JUST_IN)
                );
                brain.next_evaluation = 50.0;
                brain.rng = willing();
                assert!(turn(&mut brain, &world, 40.0).contains(&Deed::Attack(ANA)));
            }
        }
    }

    #[test]
    fn gone_and_back_between_turns_may_be_a_login() {
        let (mut brain, mut world) = meeting(Skull::Red);
        turn(&mut brain, &world, 10.0);
        world.tiles.get_mut(&Position::new(116, 101, 7)).unwrap().pop();
        brain.on_events(&world, &[Event::CreatureGone { id: ANA }], 10.5);
        brain.next_evaluation = 50.0;
        for now in [11.0, 40.99] {
            brain.last_step = now;
            brain.rng = willing();
            assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(ANA)));
        }
        brain.rng = willing();
        assert!(turn(&mut brain, &world, 41.0).contains(&Deed::Attack(ANA)));
    }

    #[test]
    fn the_buffer_includes_the_floor_above_and_below() {
        for tile in [":", "T"] {
            let map = crate::knowledge::tests::storeys(&[(7, &[tile])]);
            for z in [6, 7, 8] {
                assert!(map.near_safety(Position::new(114, 100, z), 15));
                assert!(!map.near_safety(Position::new(115, 100, z), 15));
            }
            assert!(!map.near_safety(Position::new(100, 100, 9), 15));
        }
    }

    #[test]
    fn the_attack_cooldown_delays_both_starting_and_joining_a_hunt() {
        let (first, _) = joining::leader();
        for joins in [false, true] {
            let (mut brain, mut world) =
                if joins { joining::beside(&first, 2, Tie::Friend) } else { meeting(Skull::Red) };
            Rc::make_mut(&mut brain.behavior).company.skull_seconds = (0.25, 0.25);
            attack_rat(&mut brain, &mut world, 9.9);
            joining::no_blow(&turn(&mut brain, &world, 10.0));
            brain.next_evaluation = 20.0;
            brain.rng = willing();
            let line = if joins { "joins " } else { "goes for " };
            joining::no_blow(&turn(&mut brain, &world, 10.5));
            assert!(!brain.skull_hunt.meetings["ana"].decided);
            assert_eq!(brain.shared.bands.borrow().skull_hunts.on("Ana"), usize::from(joins));
            assert!(!brain.news().iter().any(|s| s.starts_with(line)));
            assert_eq!(brain.rng.clone().next_u64(), willing().next_u64());
            assert!(turn(&mut brain, &world, 11.0).contains(&Deed::Attack(ANA)));
            assert!(!turn(&mut brain, &world, 12.0).contains(&Deed::Attack(ANA)));
            assert_eq!(brain.news().iter().filter(|s| s.starts_with(line)).count(), 1);
        }
    }

    fn attack_rat(brain: &mut Brain, world: &mut World, now: f64) {
        let pos = Position::new(114, 100, 7);
        appears(world, RAT, "Rat", pos);
        let mut out = Vec::new();
        brain.act_on_urge(world, reflexes::Urge::Fight { id: RAT }, now, &mut out);
        assert!(out.contains(&Deed::Attack(RAT)));
        world.apply(ot_game::Report::TileRemove { pos, stack_pos: 1 }, now + 0.05, &mut Vec::new());
        brain.on_events(world, &[Event::TargetLost, Event::CreatureGone { id: RAT }], now + 0.05);
    }

    #[test]
    fn a_claim_without_an_attack_neither_promises_peace_nor_reopens_for_a_friend() {
        let (mut first, world) = meeting(Skull::Red);
        first.shared.name = "Ben".into();
        let (mut second, other) = joining::beside(&first, 2, Tie::Friend);
        second.meet_skulls(&other, other.pos.unwrap(), 10.0);
        second.choose_skull(&other, &[(ANA, Choice::Roll(1.0))], false);
        assert_eq!(second.skull_hunt.target(), Some(ANA));
        second.finish_skull_hunt(ANOTHER_SKULL, 10.0);
        assert!(!second.left_in_peace("Ana"));
        assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
        for now in [12.0, 13.0, 14.0] {
            second.last_step = now;
            second.rng = willing();
            joining::no_blow(&turn(&mut second, &other, now));
        }
        assert!(!second.news().iter().any(|line| line.starts_with("goes for ") || line.starts_with("joins ")));
        first.finish_skull_hunt(ANOTHER_SKULL, 15.0);
        assert!(second.left_in_peace("Ana"));
    }

    #[test]
    fn an_existing_target_is_no_attack_for_a_new_hunt() {
        let (mut brain, world) = meeting(Skull::Red);
        brain.act_on_urge(&world, reflexes::Urge::Fight { id: ANA }, 9.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(ANA));
        brain.meet_skulls(&world, world.pos.unwrap(), 10.0);
        brain.choose_skull(&world, &[(ANA, Choice::Roll(1.0))], false);
        let people = Rc::clone(&brain.shared.people);
        brain.pursued(&world, &mut people.borrow_mut(), 10.0, &[]);
        assert!(brain.skull_hunt.target().is_none());
        assert!(!brain.news().iter().any(|line| line.starts_with("goes for ")));
        assert!(!brain.left_in_peace("Ana"));
    }

    #[test]
    fn another_mark_blocks_the_announcement_even_if_the_target_has_none() {
        for mark in [Skull::None, Skull::Red] {
            let (mut brain, mut world) = gate_meeting(mark);
            appears(&mut world, ANA + 1, "Visitor", Position::new(120, 100, 7));
            world.creatures.get_mut(&(ANA + 1)).unwrap().skull = Skull::Yellow;
            joining::no_blow(&decide(&mut brain, &world));
            assert!(brain.skull_hunt.target().is_none());
            assert!(!brain.news().iter().any(|line| line.starts_with("goes for ")));
            assert!(!brain.left_in_peace("Ana"));
        }
    }

    #[test]
    fn two_skulls_wait_and_the_remaining_decision_is_still_due() {
        let (mut brain, mut world) = meeting(Skull::Red);
        let ben = ANA + 1;
        two_skulls(&mut world, 25);
        for name in ["ana", "ben"] {
            brain.shared.bots.borrow_mut().insert(name.into());
        }
        let out = decide(&mut brain, &world);
        assert!(!catch(&out, false));
        assert_eq!(brain.skull_hunt.due, [ANA, ben]);
        world.creatures.get_mut(&ANA).unwrap().visible = false;
        brain.rng = willing();
        assert!(turn(&mut brain, &world, 11.1).contains(&Deed::Attack(ben)));
    }

    #[test]
    fn a_refusal_or_an_existing_claim_does_not_spend_the_turn() {
        // Exercise the queue separately. In live play a second skull would block both.
        for first in ["refused", "claimed", "rolled"] {
            let (mut brain, mut world) = meeting(Skull::Red);
            let ben = ANA + 1;
            appears(&mut world, ben, "Ben", Position::new(117, 100, 7));
            brain.meet_skulls(&world, world.pos.unwrap(), 10.0);
            let ana = if first == "refused" { Choice::No(IDLE) } else { Choice::Roll(0.0) };
            let choices = [(ANA, ana), (ben, Choice::Roll(1.0))];
            if first == "claimed" {
                assert!(brain.shared.bands.borrow_mut().skull_hunts.take("Ana", 2, false));
            }
            // Only the first available claim gets a roll.
            let mut expected = brain.rng.clone();
            expected.unit();
            brain.choose_skull(&world, &choices, false);
            assert_eq!(brain.rng.next_u64(), expected.next_u64());
            if first == "rolled" {
                assert_eq!(brain.skull_hunt.target(), None);
                assert!(!brain.skull_hunt.meetings["ben"].decided);
                let bands = brain.shared.bands.borrow();
                assert!(bands.skull_hunts.hunting.is_empty());
                assert!(!bands.peace.holds("Ana", 100_000));
            } else {
                assert_eq!(brain.skull_hunt.target(), Some(ben));
            }
        }
    }

    #[test]
    fn the_gate_rechecks_skulls_anywhere_and_strangers_within_three_tiles() {
        for (why, mark) in all_hunts(["skull", "near", "far", "bot", "friend"]) {
            let (mut brain, mut world) = gate_meeting(mark);
            assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            let far = matches!(why, "skull" | "far");
            let at = world.creatures[&ANA].pos.offset(if far { 4 } else { 3 }, 0).unwrap();
            appears(&mut world, ANA + 1, "Ben", at);
            match why {
                "skull" => world.creatures.get_mut(&(ANA + 1)).unwrap().skull = Skull::White,
                "bot" => {
                    brain.shared.bots.borrow_mut().insert("ben".into());
                }
                "friend" => {
                    for at in [0.0, 2000.0, 4000.0] {
                        brain.shared.people.borrow_mut().helped("Ben", at);
                    }
                }
                _ => {}
            }
            let allowed = !matches!(why, "skull" | "near");
            assert_eq!(brain.skull_target(&world, &brain.shared.people.borrow(), 11.0).is_some(), allowed);
            let out = turn(&mut brain, &world, 12.0);
            assert_eq!(catch(&out, true), !allowed, "{why} {out:?}");
            assert_eq!(spell(&out), allowed);
        }
    }

    #[test]
    fn the_gate_checks_the_ground_afresh_and_a_move_invalidates_the_result() {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        let here = world.pos.unwrap();
        let there = world.creatures[&ANA].pos;
        let closer = Position::new(114, 100, 7);
        // Even a stale permission with the right time and coordinates cannot pass the gate.
        world.creatures.get_mut(&ANA).unwrap().pos = closer;
        brain.skull_hunt.checked.set(Some((12.0, here, closer, 15)));
        assert!(catch(&turn(&mut brain, &world, 12.0), true));
        assert_eq!(brain.skull_hunt.target(), None);

        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert!(brain.guard_skull_hunt(&world, 12.0));
        assert_eq!(brain.skull_hunt.checked.get(), Some((12.0, here, there, 15)));
        world.pos = Some(closer);
        assert_eq!(brain.skull_target(&world, &brain.shared.people.borrow(), 12.0), None);
        world.pos = Some(here);
        world.creatures.get_mut(&ANA).unwrap().pos = closer;
        assert_eq!(brain.skull_target(&world, &brain.shared.people.borrow(), 12.0), None);
    }

    #[test]
    fn a_closed_way_is_not_searched_every_turn() {
        let (mut brain, mut world) = meeting(Skull::Red);
        let here = world.pos.unwrap();
        world.creatures.get_mut(&ANA).unwrap().pos.x = 118;
        for y in 95..=105 {
            let tile = world.tiles.get_mut(&Position::new(117, y, 7)).unwrap();
            tile.push(Entry::Item(Item::new(crate::world::tests::WALL)));
        }
        brain.meet_skulls(&world, here, 10.0);
        assert!(brain.skull_hunt.blocked("ana", 10.0));
        world.tiles.get_mut(&Position::new(117, 100, 7)).unwrap().pop();
        assert!(reachable(&world, here, world.creatures[&ANA].pos));
        brain.meet_skulls(&world, here, 12.0);
        assert!(brain.skull_hunt.blocked("ana", 12.0));
        brain.meet_skulls(&world, here, 14.0);
        assert!(!brain.skull_hunt.blocked("ana", 14.0));
    }

    fn let_go(mode: RealPlayers) -> (Brain, World) {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        let players = &mut Rc::make_mut(&mut brain.behavior).temperaments;
        players.real_players = mode;
        players.lines.warn = vec!["stop".into()];
        players.lines.help = vec!["help me".into()];
        brain.temper.fights_back = 1.0;
        brain.personality.patient = 0.0;
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::Yellow;
        brain.reflexes.struck_by(ANA, 12.0);
        let out = turn(&mut brain, &world, 12.0);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
        assert_eq!(brain.reflexes.target(), None);
        (brain, world)
    }

    #[test]
    fn low_health_still_means_flight_while_they_are_in_sight() {
        for visible in [false, true] {
            let (mut brain, mut world) = let_go(RealPlayers::Defend);
            world.stats.health = 20;
            world.creatures.get_mut(&ANA).unwrap().visible = visible;
            turn(&mut brain, &world, 13.0);
            assert_eq!(brain.fleeing, visible);
            assert!(brain.reflexes.blows_of_players(&world, 13.0).is_empty());
        }
    }

    #[test]
    fn an_earlier_flight_does_not_decide_the_next_duel() {
        let (mut brain, mut world) = let_go(RealPlayers::Defend);
        world.stats.health = 20;
        appears(&mut world, RAT, "Rat", Position::new(114, 100, 7));
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 12.1);
        turn(&mut brain, &world, 12.1);
        assert!(brain.fleeing);
        world.stats.health = 200;
        world.creatures.get_mut(&RAT).unwrap().visible = false;
        brain.on_events(&world, &[Event::CreatureGone { id: RAT }], 12.5);
        let ben = ANA + 1;
        appears(&mut world, ben, "Ben", Position::new(115, 101, 7));
        world.creatures.get_mut(&ben).unwrap().speed = world.rules.walking.speed_at(10);
        let mut out = Vec::new();
        for now in [13.0, 14.0, 15.0, 16.0, 17.0] {
            let text = "You lose 2 hitpoints due to an attack by Ben.".into();
            brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], now);
            out.extend(turn(&mut brain, &world, now));
            assert!(!brain.fleeing);
        }
        assert!(out.contains(&Deed::Attack(ben)), "{out:?}");
    }

    #[test]
    fn a_quiet_turn_a_changed_id_and_a_last_blow_then_silence_never_restart_the_duel() {
        for mode in [RealPlayers::Off, RealPlayers::Defend, RealPlayers::Full] {
            let (mut brain, mut world) = let_go(mode);
            world.creatures.get_mut(&ANA).unwrap().visible = false;
            turn(&mut brain, &world, 13.0);
            let back = ANA + 1;
            appears(&mut world, back, "Ana", Position::new(116, 100, 7));
            world.creatures.get_mut(&back).unwrap().skull = Skull::Yellow;
            for now in [14.0, 15.0, 17.99] {
                let text = "You lose 120 hitpoints due to an attack by Ana.".into();
                brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], now);
                brain.reflexes.struck_by(back, now);
                let out = turn(&mut brain, &world, now);
                assert!(!brain.reflexes.went_on(back) && brain.reflexes.blows_of_players(&world, now).is_empty());
                assert!(!out.contains(&Deed::Attack(back)) && !catch(&out, false));
            }
            for now in [18.0, 19.0, 21.0, 24.0] {
                let out = turn(&mut brain, &world, now);
                assert!(!out.contains(&Deed::Attack(back)) && !catch(&out, false) && !spell(&out));
                assert!(!out.contains(&Deed::Say(Speech::Say("stop".into()))));
            }
            assert_eq!(brain.reflexes.hardest_from("Ana"), 0);
            assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 0);
            assert!(!brain.news().iter().any(|line| line.contains("warns Ana")));
            assert!(!brain.shared.people.borrow().facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(_))));
        }
    }

    #[test]
    fn the_square_from_a_burn_outlasts_the_truce_but_a_fresh_blow_still_counts() {
        for effect in [Condition::Burning, Condition::Poisoned, Condition::Bleeding] {
            let (mut brain, mut world) = let_go(RealPlayers::Defend);
            brain.clock = || 100_060.0;
            world.conditions = Conditions::NONE.with(effect);
            let tick = if effect == Condition::Poisoned { ana_hit() } else { Event::AttackedBy { id: ANA } };
            for now in [13.0, 17.0, 21.0, 29.0, 41.0, 53.0, 65.0, 73.0] {
                brain.on_events(&world, std::slice::from_ref(&tick), now);
                joining::no_blow(&turn(&mut brain, &world, now));
                assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 0, "{effect:?} {now}");
            }
            assert!(brain.shared.bands.borrow().peace.holds("Ana", 100_060));
            if effect != Condition::Bleeding {
                brain.on_events(&world, &[ana_hit(), Event::Died], 77.0);
                let people = brain.shared.people.borrow();
                assert_eq!(people.standing("Ana").killed, 0);
                assert!(!people.facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(_))));
                continue;
            }
            world.conditions = Conditions::NONE;
            turn(&mut brain, &world, 80.0);
            assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 0);
            ana_strikes(&mut brain, &world, 81.0);
            turn(&mut brain, &world, 81.0);
            assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 1);
        }
    }

    #[test]
    fn a_late_reply_is_fought_off_without_blame_help_or_an_end_to_peace() {
        use crate::brain::talk::channel::Kind as News;
        let (mut brain, mut world) = let_go(RealPlayers::Defend);
        with_world_chat(&mut world);
        brain.clock = || 100_030.0;
        let mut fought = false;
        for second in 42..57 {
            let now = f64::from(second);
            ana_strikes(&mut brain, &world, now);
            assert!(brain.shared.bands.borrow().peace.holds("Ana", 100_030));
            assert!(brain.shared.people.borrow_mut().take_news(now).is_none());
            fought |= turn(&mut brain, &world, now).contains(&Deed::Attack(ANA));
            assert!(brain.shared.bands.borrow().calls.is_empty());
        }
        assert!(fought);
        brain.on_events(&world, &[ana_hit(), Event::Died], 57.0);
        let mut people = brain.shared.people.borrow_mut();
        let standing = people.standing("Ana");
        assert_eq!((standing.hurt, standing.killed), (0, 0));
        assert_eq!(people.take_news(57.0).unwrap().0.kind(), News::Died);
    }

    #[test]
    fn what_burns_after_a_fresh_blow_is_held_against_them() {
        for square in [false, true] {
            let (mut brain, mut world) = let_go(RealPlayers::Defend);
            ana_strikes(&mut brain, &world, 74.0);
            turn(&mut brain, &world, 74.0);
            world.conditions = Conditions::NONE.with(Condition::Burning);
            let mut frame = vec![ana_hit(), Event::Died];
            if square {
                frame.insert(0, Event::AttackedBy { id: ANA });
            }
            brain.on_events(&world, &frame, 76.5);
            let people = brain.shared.people.borrow();
            let standing = people.standing("Ana");
            assert_eq!((standing.hurt, standing.killed), (1, 1), "square {square}");
            assert!(people.facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(_))), "square {square}");
        }
    }

    #[test]
    fn a_death_report_uses_the_time_of_the_last_blow() {
        for at in [71.99, 72.0] {
            let (mut brain, world) = let_go(RealPlayers::Defend);
            let text = "You lose 120 hitpoints due to an attack by Ana.".into();
            brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], at);
            brain.on_events(&world, &[Event::Died], 72.1);
            let people = brain.shared.people.borrow();
            let blamed = people.facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(name) if name == "Ana"));
            assert_eq!(blamed, at >= 72.0);
        }
    }

    #[test]
    fn at_sixty_seconds_the_first_new_blow_counts_and_normal_defence_includes_magic_and_help() {
        for mode in [RealPlayers::Off, RealPlayers::Defend, RealPlayers::Full] {
            let (mut brain, world) = let_go(mode);
            let mut friend = druid(2, Rc::clone(&brain.shared.bands));
            friend.shared.name = "Bea".into();
            turn(&mut friend, &world, 13.0);
            for at in [0.0, 2000.0, 4000.0] {
                brain.shared.people.borrow_mut().helped("Bea", at);
            }
            let players = &mut Rc::make_mut(&mut brain.behavior).temperaments;
            players.never_hunted.push("ana".into());
            turn(&mut brain, &world, 13.0);
            // The last return blow and the new attack can arrive between the same two turns.
            brain.reflexes.struck_by(ANA, 71.0);
            assert!(brain.shared.people.borrow().picked_on("Ana", 71.99));
            assert!(!brain.shared.people.borrow().picked_on("Ana", 72.0));
            brain.reflexes.struck_by(ANA, 72.0);
            let mut out = turn(&mut brain, &world, 72.0);
            assert!(brain.reflexes.went_on(ANA)); // Both blows count for self-defence.
            assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 1);
            assert!(brain.shared.bands.borrow().calls.is_empty());
            for second in 73..94 {
                let now = f64::from(second);
                brain.reflexes.struck_by(ANA, now);
                out.extend(turn(&mut brain, &world, now));
            }
            let defends = mode != RealPlayers::Off;
            assert_eq!(out.contains(&Deed::Attack(ANA)), defends, "{mode:?} {out:?}");
            assert_eq!(spell(&out), defends);
            assert_eq!(rune(&out), defends);
            assert_eq!(out.iter().any(|d| matches!(d, Deed::Say(Speech::Private { to, .. }) if to == "Bea")), defends);
        }
    }

    #[test]
    fn no_fight_when_unready_or_when_either_player_is_protected() {
        for ((why, reason), mark) in all_hunts([
            ("friend", Some(FRIEND)),
            ("partner", Some(FRIEND)),
            ("party", Some(FRIEND)),
            ("leads", Some(IN_GROUP)),
            ("follows", Some(IN_GROUP)),
            ("never", Some(EXEMPT)),
            ("off", None),
            ("too strong", Some(TOO_STRONG)),
            ("too weak", Some(TOO_WEAK)),
            ("hurt", Some(HURT)),
            ("mana", Some(LOW_MANA)),
            ("empty", Some(LOW_MANA)),
            ("unarmed", Some(UNARMED)),
            ("no heal", Some(NO_HEAL)),
            ("own skull", Some(MARKED)),
            ("marked", Some(MARKED)),
            ("asked", Some(GIVING_WAY)),
            ("near us", Some(NEAR_SAFETY)),
            ("near them", Some(NEAR_SAFETY)),
            ("upstairs", None),
            ("gone", None),
            ("new", Some(SETTLING)),
            ("idle", Some(IDLE)),
            ("leaving", Some(LEAVING)),
            ("late", Some(LATE)),
            ("stranger", Some(CROWDED)),
        ]) {
            let (mut brain, mut world) = gate_meeting(mark);
            match why {
                "friend" | "partner" => {
                    let mut people = brain.shared.people.borrow_mut();
                    if mark == Skull::None {
                        for at in [-6000.0, -4000.0, -2000.0] {
                            people.helped("Ana", at);
                        }
                    }
                    for at in [0.0, 2000.0, 4000.0] {
                        if why == "friend" {
                            people.helped("Ana", at);
                        } else {
                            people.hunts_with("Ana", at);
                        }
                    }
                    assert!(people.tie("Ana").good());
                }
                "party" => world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member,
                "leads" | "follows" => {
                    let (leader, follower) = if why == "leads" { (1, 2) } else { (2, 1) };
                    let mut bands = brain.shared.bands.borrow_mut();
                    bands.begin(leader, world.pos.unwrap(), vec![follower]);
                    assert!(bands.answer(follower, true));
                }
                "never" if mark == Skull::None => {
                    Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into())
                }
                "never" => world.creatures.get_mut(&ANA).unwrap().name = "bOB".into(),
                "off" => Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Off,
                "too strong" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(45),
                "too weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(19),
                "hurt" => world.stats.health = 160,
                "mana" => world.stats.mana = 60,
                "empty" => world.stats.mana = 0,
                "unarmed" => world.inventory[Slot::LeftHand] = None,
                "no heal" => Rc::make_mut(&mut brain.behavior).reflexes.heal = None,
                "own skull" => world.creatures.get_mut(&ME).unwrap().skull = Skull::White,
                "marked" => world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock),
                "asked" => brain.company.give_way(world.pos.unwrap(), 10.0),
                "near us" => world.pos = Some(Position::new(114, 100, 7)),
                "near them" => world.creatures.get_mut(&ANA).unwrap().pos.x = 114,
                "upstairs" => world.creatures.get_mut(&ANA).unwrap().pos.z -= 1,
                "gone" => world.creatures.get_mut(&ANA).unwrap().visible = false,
                "new" => brain.in_the_game_since = None,
                "idle" => brain.last_step = f64::NEG_INFINITY,
                "leaving" => brain.make_room(&world, 10.0),
                "late" => {
                    world.rules = crate::profile::Profile::named("canary-860").unwrap().rules();
                    world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
                    world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(25);
                    let text = "You see Ana (Level 25). She is a druid.".into();
                    world.apply(ot_game::Report::TextMessage { class: Notice::Look, text }, 9.0, &mut Vec::new());
                    assert_eq!(world.level("Ana"), Some(25));
                    brain.clock = || 6.0 * 3600.0;
                }
                "stranger" => appears(&mut world, ANA + 1, "Ben", Position::new(117, 100, 7)),
                _ => unreachable!(),
            }
            let out = decide(&mut brain, &world);
            assert!(!catch(&out, false) && !out.contains(&Deed::Attack(ANA)), "{why}: {out:?}");
            // "near them" puts Ana down in plain view, as after a login.
            if why == "near them" || matches!(reason, Some(HURT | LOW_MANA | MARKED)) {
                assert!(brain.refusals().is_empty(), "{why}");
                turn(&mut brain, &world, 51.0);
            }
            let name = &world.creatures[&ANA].name;
            // Whoever is no enemy and has no skull is not even considered.
            let reason = reason.filter(|_| mark != Skull::None || !matches!(why, "friend" | "partner"));
            let expected = reason.map(|r| format!("lets {name} be: {}", r.0));
            let plain = |line: String| line.split(" (").next().unwrap_or_default().to_string();
            let refusals: Vec<_> = brain.refusals().into_iter().map(plain).collect();
            assert_eq!(refusals, expected.as_slice(), "{why}");
        }
    }

    fn hunter() -> (Brain, World) {
        let (mut brain, mut world) = among_snakes(false);
        let rules = Rc::make_mut(&mut brain.behavior);
        rules.hunts.skulls = true;
        rules.hunts.far_from_safety = 1;
        rules.temperaments.real_players = RealPlayers::Defend;
        rules.company.skull_seconds = (1.0, 1.0);
        rules.reflexes.fight_back = Some(reflexes::FightBack { calm_after_seconds: 8.0 });
        rules.reflexes.heal =
            Some(reflexes::Heal { below: 0.6, potions: vec!["health potion".into()], mana_potions: vec![] });
        brain.clock = || 100_000.0;
        brain.in_the_game_since = Some(-100.0);
        brain.personality.brave = 1.0;
        brain.temper.attacks = false;
        world.inventory[Slot::Belt] = Some(Item::new(crate::world::tests::POTION));
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(8);
        let beside = world.pos.unwrap().offset(-1, 0).unwrap();
        appears(&mut world, ANA, "Ana", beside);
        let ana = world.creatures.get_mut(&ANA).unwrap();
        ana.skull = Skull::Red;
        ana.speed = world.rules.walking.speed_at(5);
        passage(&mut world, HOLE);
        (brain, world)
    }

    #[test]
    fn only_the_mark_from_its_own_hunt_keeps_it_out_of_sight() {
        let (mut brain, mut world) = hunter();
        brain.temper.hunts_marked = 0.0;
        let ground = brain.trip;
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock);
        turn(&mut brain, &world, 11.5);
        assert!(brain.skull_hunt.target().is_some() && !brain.prowl.lies_in_wait());
        assert!(!brain.news().iter().any(|line| line.contains("mark of a fight")));
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::Yellow;
        let near = world.pos.unwrap().offset(1, 0).unwrap();
        appears(&mut world, RAT, "Snake", near);
        for now in [12.0, 13.0] {
            assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(RAT)));
            assert!(brain.status.activity.contains("keeping out of sight"));
            assert_eq!(brain.trip, ground);
        }
        world.conditions = Conditions::NONE;
        let out = turn(&mut brain, &world, 14.0);
        assert!(brain.news().iter().any(|line| line.contains("comes out again: the mark is gone")));
        assert!(brain.plan_fights && out.contains(&Deed::Attack(RAT)), "{out:?}");
        world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock);
        turn(&mut brain, &world, 15.0);
        assert!(!brain.prowl.lies_in_wait());
    }

    #[test]
    fn a_blow_while_hiding_still_makes_it_run() {
        for struck in [false, true] {
            let (mut brain, mut world) = hunter();
            let flee = reflexes::Flee { below: 0.5, careful_minutes: 0.0 };
            Rc::make_mut(&mut brain.behavior).reflexes.flee = Some(flee);
            brain.temper.hunts_marked = 0.0;
            assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock);
            world.creatures.remove(&ANA);
            turn(&mut brain, &world, 12.0);
            turn(&mut brain, &world, 13.0);
            assert!(brain.status.activity.contains("keeping out of sight"), "{}", brain.status.activity);
            let ben = ANA + 1;
            let at = world.pos.unwrap().offset(-1, 0).unwrap();
            appears(&mut world, ben, "Ben", at);
            world.stats.health = 20;
            if struck {
                brain.reflexes.struck_by(ben, 20.0);
            }
            turn(&mut brain, &world, 20.0);
            assert_eq!(brain.fleeing, struck);
            assert_eq!(brain.status.activity.contains("keeping out of sight"), !struck, "{}", brain.status.activity);
        }
    }

    #[test]
    fn on_the_road_the_mark_changes_nothing() {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        brain.trip = None;
        world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock);
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::Yellow;
        turn(&mut brain, &world, 12.0);
        assert!(!brain.status.activity.contains("keeping out of sight"));
        assert!(!brain.news().iter().any(|line| line.contains("mark of a fight")));
    }

    #[test]
    fn losing_the_weapon_ends_the_hunt_before_another_cast() {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        world.inventory[Slot::LeftHand] = None;
        let out = turn(&mut brain, &world, 12.0);
        assert!(catch(&out, true) && !spell(&out) && !rune(&out));
        assert!(brain.news().contains(&"lets Ana go: nothing left to fight with".to_string()));
    }

    #[test]
    fn the_plan_fights_a_monster_as_soon_as_the_hunt_ends() {
        let (mut brain, mut world) = hunter();
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::Yellow;
        turn(&mut brain, &world, 12.0);
        let near = world.pos.unwrap().offset(1, 0).unwrap();
        appears(&mut world, RAT, "Snake", near);
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 13.0);
        let out = turn(&mut brain, &world, 13.0);
        assert!(brain.plan_fights && !brain.alarmed);
        assert!(out.contains(&Deed::Attack(RAT)), "{out:?}");
        // Turning to a monster does not erase the last player struck.
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        brain.on_events(&world, &[Event::CreatureHealth { id: ANA, old: 10, new: 0 }], 14.0);
        assert!(brain.shared.bands.borrow().peace.holds("Ana", 359_199));
    }

    fn on_beginners_island(brain: &mut Brain, world: &mut World) {
        let mark = world.creatures[&ANA].skull;
        let knowledge = crate::knowledge::tests::with_beginners();
        let heal = Rc::make_mut(&mut brain.behavior).reflexes.heal.as_mut().unwrap();
        heal.potions = vec!["health potion".into()];
        world.inventory[Slot::Belt] = Some(Item::new(crate::world::tests::POTION));
        let index = knowledge.beginners().unwrap();
        let here = knowledge.grounds.iter().find(|g| knowledge.city_index(g.center) == Some(index)).unwrap().center;
        brain.shared.knowledge = Rc::new(knowledge);
        brain.mover = crate::mover::Mover::new(Rc::clone(&brain.shared.knowledge));
        stand_at(world, here);
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
        appears(world, ANA, "Ana", here.offset(-1, 0).unwrap());
        let ana = world.creatures.get_mut(&ANA).unwrap();
        ana.speed = world.rules.walking.speed_at(25);
        ana.skull = mark;
        passage(world, HOLE);
        assert!(brain.shared.on_island(world));
        assert!(!brain.shared.knowledge.near_safety(here, 15));
        assert!(!brain.shared.knowledge.near_safety(world.creatures[&ANA].pos, 15));
        brain.pack.set_vocation(brain.shared.vocation(world));
        let around = pieces::Surroundings {
            world,
            knowledge: &brain.shared.knowledge,
            claims: &brain.shared.claims,
            owner: brain.shared.owner,
        };
        let supplies = brain.reflexes.supplies(&brain.behavior.reflexes, &around, &brain.pack, None, 10.0);
        assert_eq!(supplies.health, 1);
    }

    #[test]
    fn not_on_the_beginners_island_even_far_from_the_temple() {
        let (mut brain, mut world) = meeting(Skull::Red);
        on_beginners_island(&mut brain, &mut world);
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert_eq!(brain.refusals(), ["lets Ana be: on beginners' grounds"]);
        assert_eq!(
            brain.allowed_skull(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), 11.0),
            Err(BEGINNERS)
        );
    }

    #[test]
    fn a_wall_or_a_monster_attacking_keeps_it_from_picking_a_fight() {
        for (wall, mark) in all_hunts([true, false]) {
            let (mut brain, mut world) = gate_meeting(mark);
            if wall {
                world.creatures.get_mut(&ANA).unwrap().pos.x = 118;
                for y in 95..=105 {
                    let tile = world.tiles.get_mut(&Position::new(117, y, 7)).unwrap();
                    tile.push(crate::world::Entry::Item(Item::new(crate::world::tests::WALL)));
                }
                assert!(!reachable(&world, world.pos.unwrap(), world.creatures[&ANA].pos));
            } else {
                let id = crate::brain::tests::RAT;
                appears(&mut world, id, "Rat", Position::new(115, 101, 7));
                brain.on_events(&world, &[Event::AttackedBy { id }], 10.0);
            }
            assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        }
    }

    #[test]
    fn a_monster_can_delay_the_decision_for_forty_seconds() {
        for now in [46.0, 56.0] {
            let (mut brain, mut world) = hunter();
            brain.personality.brave = 0.2;
            turn(&mut brain, &world, 10.0);
            assert!(brain.plan_fights);
            let near = world.pos.unwrap().offset(1, 0).unwrap();
            appears(&mut world, RAT, "Snake", near);
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 11.0);
            assert!(!turn(&mut brain, &world, 11.0).contains(&Deed::Attack(ANA)));
            assert!(!brain.skull_hunt.meetings["ana"].decided);
            assert_eq!(brain.reflexes.target(), Some(RAT));
            assert!(!brain.news().iter().any(|line| line.contains("leaves because")));
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], now - 1.0);
            turn(&mut brain, &world, now - 1.0);
            assert_eq!(brain.skull_hunt.meetings["ana"].decided, now == 56.0);
            assert!(!brain.news().iter().any(|line| line.contains("leaves because")));
            world.creatures.get_mut(&RAT).unwrap().health_percent = 0;
            brain.on_events(&world, &[Event::CreatureGone { id: RAT }], now);
            brain.next_evaluation = now + 1.0;
            brain.rng = willing();
            assert_eq!(turn(&mut brain, &world, now).contains(&Deed::Attack(ANA)), now == 46.0);
            if now == 56.0 {
                assert_eq!(brain.refusals(), ["lets Ana be: busy too long"]);
            }
        }
    }

    #[test]
    fn it_checks_the_odds_and_guards_again_while_busy() {
        for guard in [false, true] {
            let (mut brain, mut world) = meeting(Skull::Red);
            brain.personality.brave = 0.2;
            world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock);
            decide(&mut brain, &world);
            assert!(!brain.skull_hunt.meetings["ana"].decided);
            assert!(brain.gets_out.is_none());
            if guard {
                Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into());
            } else {
                world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(45);
            }
            turn(&mut brain, &world, 12.0);
            assert!(brain.skull_hunt.meetings["ana"].decided);
            assert_eq!(brain.gets_out, (!guard).then_some(12.0));
            let why = if guard { EXEMPT.0 } else { "no easy win (level 40 against about 45, " };
            let said = brain.refusals();
            assert_eq!(said.len(), 1);
            assert!(said[0].starts_with(&format!("lets Ana be: {why}")), "{said:?}");
        }
    }

    #[test]
    fn without_a_weapon_fear_decides_on_the_same_turn_as_with_hunts_off() {
        for enabled in [false, true] {
            let (mut brain, mut world) = meeting(Skull::Red);
            brain.personality.brave = 0.2;
            Rc::make_mut(&mut brain.behavior).hunts.skulls = enabled;
            world.inventory[Slot::LeftHand] = None;
            assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            assert_eq!(brain.gets_out, Some(11.0));
            assert!(brain.news().iter().any(|line| line.contains("leaves because of a player with a red skull")));
        }
    }

    #[test]
    fn a_careful_hunter_that_chose_to_fight_does_not_also_leave() {
        let (mut brain, world) = meeting(Skull::Red);
        brain.personality.brave = 0.2;
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        turn(&mut brain, &world, 12.0);
        assert!(brain.gets_out.is_none());
        assert_eq!(brain.reflexes.target(), Some(ANA));
    }

    #[test]
    fn a_careful_bot_watches_an_easy_opponent_even_when_it_declines() {
        // At level 32 the level gap just suffices. Half mana still buys a heal but changes the odds.
        for (level, mana, watches) in [(25, 100, true), (32, 100, true), (32, 50, false), (33, 100, false)] {
            let (mut brain, mut world) = meeting(Skull::Red);
            brain.personality.brave = 0.2;
            world.stats.mana = mana;
            world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(level);
            Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 0.0;
            assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            turn(&mut brain, &world, 12.0);
            assert_eq!(brain.gets_out.is_none(), watches, "{level} {mana}");
            assert_eq!(matches!(brain.skulls["ana"], crate::brain::skulls::Decision::Stronger), watches);
        }
    }

    #[test]
    fn watching_depends_on_both_players_as_they_are_now() {
        for change in ["stronger", "lost weapon", "hurt", "no healing", "mana", "wounded and spent"] {
            let (mut brain, mut world) = meeting(Skull::Red);
            brain.personality.brave = 0.2;
            Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 0.0;
            decide(&mut brain, &world);
            assert!(matches!(brain.skulls["ana"], crate::brain::skulls::Decision::Stronger));
            match change {
                "stronger" => {
                    world.creatures.get_mut(&ANA).unwrap().visible = false;
                    turn(&mut brain, &world, 12.0);
                    let ana = world.creatures.get_mut(&ANA).unwrap();
                    ana.visible = true;
                    ana.speed = world.rules.walking.speed_at(45);
                }
                "lost weapon" => world.inventory[Slot::LeftHand] = None,
                "hurt" => world.stats.health = 90,
                "no healing" => Rc::make_mut(&mut brain.behavior).reflexes.heal = None,
                "mana" => world.stats.mana = 10,
                "wounded and spent" => {
                    world.stats.health = 40;
                    world.stats.mana = 0;
                }
                _ => unreachable!(),
            }
            turn(&mut brain, &world, 13.0);
            turn(&mut brain, &world, 14.0);
            assert!(brain.gets_out.is_some(), "{change}");
            assert_eq!(brain.refusals(), ["lets Ana be: not today"]);
        }
    }

    #[test]
    fn scratched_by_a_monster_it_stays_and_hunts_once_it_has_healed() {
        let (mut brain, mut world) = meeting(Skull::Red);
        brain.personality.brave = 0.2;
        Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 1.0;
        let flee = reflexes::Flee { below: 0.35, careful_minutes: 30.0 };
        Rc::make_mut(&mut brain.behavior).reflexes.flee = Some(flee.clone());
        world.stats.health = world.stats.max_health / 2;
        assert!(brain.reflexes.low_health(&flee, &world, 0.2, true));
        assert!(!brain.reflexes.low_health(&flee, &world, 0.2, false));
        let pos = Position::new(114, 100, 7);
        appears(&mut world, RAT, "Rat", pos);
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 9.9);
        joining::no_blow(&decide(&mut brain, &world));
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 11.5);
        joining::no_blow(&turn(&mut brain, &world, 11.6));
        assert!(matches!(brain.skulls["ana"], crate::brain::skulls::Decision::Stronger));
        assert!(!brain.fleeing && brain.gets_out.is_none() && brain.refusals().is_empty());
        world.apply(ot_game::Report::TileRemove { pos, stack_pos: 1 }, 11.7, &mut Vec::new());
        brain.on_events(&world, &[Event::TargetLost, Event::CreatureGone { id: RAT }], 11.7);
        world.stats.health = world.stats.max_health;
        brain.next_evaluation = 100.0;
        // The healing spell has used up a draw.
        brain.rng = willing();
        let went = (12..20).any(|now| {
            brain.last_step = f64::from(now);
            turn(&mut brain, &world, f64::from(now)).contains(&Deed::Attack(ANA))
        });
        assert!(went);
    }

    #[test]
    fn who_watched_an_easy_opponent_leaves_when_the_skull_is_no_longer_hunted() {
        let (mut brain, mut world) = meeting(Skull::Red);
        brain.personality.brave = 0.2;
        Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 0.0;
        decide(&mut brain, &world);
        assert!(brain.gets_out.is_none());
        Rc::make_mut(&mut brain.behavior).hunts.white = Default::default();
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::White;
        turn(&mut brain, &world, 12.0);
        assert_eq!(brain.gets_out, Some(12.0));
    }

    #[test]
    fn just_arrived_it_does_not_count_on_its_weapon() {
        let (mut brain, world) = meeting(Skull::Red);
        brain.personality.brave = 0.2;
        brain.in_the_game_since = Some(5.0);
        decide(&mut brain, &world);
        assert_eq!(brain.gets_out, Some(11.0));
    }

    #[test]
    fn hands_off_the_loot_in_the_first_moment_without_a_delay_too() {
        for mark in [Skull::None, Skull::Red] {
            let (mut brain, world) = meeting(mark);
            Rc::make_mut(&mut brain.behavior).company.skull_seconds = (0.0, 5.0);
            let here = world.pos.unwrap();
            let nearby = brain.notice_players(&world, here, &|_: &str| false, 10.0, &mut Vec::new());
            assert_eq!(nearby.gives_way, mark == Skull::Red);
        }
    }

    fn two_skulls(world: &mut World, level: u32) {
        appears(world, ANA + 1, "Ben", Position::new(117, 100, 7));
        let ben = world.creatures.get_mut(&(ANA + 1)).unwrap();
        ben.skull = Skull::Black;
        ben.speed = world.rules.walking.speed_at(level);
    }

    #[test]
    fn fear_can_decide_first_during_login_grace_or_in_a_crowd() {
        for second in [None, Some(25), Some(45)] {
            let (mut brain, mut world) = meeting(Skull::Red);
            brain.personality.brave = 0.2;
            if let Some(level) = second {
                two_skulls(&mut world, level);
            } else {
                world.tiles.get_mut(&Position::new(116, 101, 7)).unwrap().pop();
            }
            Rc::make_mut(&mut brain.behavior).company.skull_seconds = (1.5, 5.0);
            // The first draws are the hunt delays, followed by the fear delays.
            let count = if second.is_some() { 2 } else { 1 };
            brain.rng = Rng::seeded(
                (0..10000)
                    .find(|&seed| {
                        let mut rng = Rng::seeded(seed);
                        (0..count).all(|_| rng.unit() > 0.6) && (0..count).all(|_| rng.unit() < 0.4)
                    })
                    .unwrap(),
            );
            turn(&mut brain, &world, 10.0);
            turn(&mut brain, &world, 13.0);
            assert!(brain.skull_hunt.due.is_empty());
            assert_eq!(brain.gets_out.is_some(), second == Some(45));
            if second != Some(45) {
                assert!(matches!(brain.skulls["ana"], crate::brain::skulls::Decision::Stronger));
            }
        }
    }

    #[test]
    fn even_a_brave_bot_needs_the_edge_over_both_skulls_in_view() {
        let (mut brain, mut world) = meeting(Skull::Red);
        two_skulls(&mut world, 25);
        let edge = world.pos.unwrap().offset(8, 0).unwrap();
        world.creatures.get_mut(&(ANA + 1)).unwrap().pos = edge;
        decide(&mut brain, &world);
        assert!(brain.gets_out.is_none());
        world.creatures.get_mut(&(ANA + 1)).unwrap().speed = world.rules.walking.speed_at(45);
        turn(&mut brain, &world, 12.0);
        assert_eq!(brain.gets_out, Some(12.0));
    }

    #[test]
    fn a_closed_path_after_first_sight_is_a_refusal() {
        let (mut brain, mut world) = meeting(Skull::Red);
        turn(&mut brain, &world, 10.0);
        world.creatures.get_mut(&ANA).unwrap().pos.x = 118;
        for y in 95..=105 {
            let tile = world.tiles.get_mut(&Position::new(117, y, 7)).unwrap();
            tile.push(Entry::Item(Item::new(crate::world::tests::WALL)));
        }
        turn(&mut brain, &world, 11.0);
        assert_eq!(brain.refusals(), ["lets Ana be: out of reach"]);
    }

    #[test]
    fn a_wounded_bot_leaves_even_while_the_hunt_is_pending() {
        for can_recover in [false, true] {
            let (mut brain, mut world) = meeting(Skull::Red);
            brain.personality.brave = 0.2;
            world.stats.health = 40;
            world.stats.mana = 0;
            if !can_recover {
                Rc::make_mut(&mut brain.behavior).reflexes.heal = None;
            }
            decide(&mut brain, &world);
            assert_eq!(brain.skull_hunt.meetings["ana"].decided, !can_recover);
            assert_eq!(brain.gets_out, Some(11.0));
            turn(&mut brain, &world, 12.0);
            let why = if can_recover { FLEEING } else { NO_HEAL };
            assert_eq!(brain.refusals(), [format!("lets Ana be: {}", why.0)]);
        }
    }

    #[test]
    fn a_crowd_expires_even_if_neither_skull_goes_away() {
        let (mut brain, mut world) = meeting(Skull::Red);
        two_skulls(&mut world, 25);
        brain.personality.brave = 0.2;
        decide(&mut brain, &world);
        turn(&mut brain, &world, 50.99);
        assert!(brain.refusals().is_empty());
        turn(&mut brain, &world, 51.0);
        assert_eq!(
            brain.refusals(),
            ["lets Ana be: another player has a skull", "lets Ben be: another player has a skull"]
        );
        assert!(brain.gets_out.is_none());
        world.creatures.get_mut(&(ANA + 1)).unwrap().visible = false;
        brain.last_step = 52.0;
        assert!(!turn(&mut brain, &world, 52.0).contains(&Deed::Attack(ANA)));
        assert!(brain.refusals().is_empty());
    }

    #[test]
    fn the_gate_closes_before_the_next_spell_or_rune_even_under_full() {
        let reasons =
            ["skull", "protected", "reload", "off", "never", "peace", "friend", "party", "changed", "too weak"];
        for (why, mark) in all_hunts(reasons) {
            for after_spell in [false, true] {
                let (mut brain, mut world) = gate_meeting(mark);
                Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Full;
                assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
                if after_spell {
                    assert!(spell(&turn(&mut brain, &world, 12.0)));
                }
                match why {
                    "skull" if mark == Skull::None => {
                        let mut people = brain.shared.people.borrow_mut();
                        people.helped("Ana", 13.0);
                        people.given("Ana", "bread", 14.0);
                    }
                    "skull" => world.creatures.get_mut(&ANA).unwrap().skull = Skull::None,
                    "protected" => {
                        let spot = Position::new(114, 100, 7);
                        world.creatures.get_mut(&ANA).unwrap().pos = spot;
                        assert!(world.sees(spot) && reachable(&world, world.pos.unwrap(), spot));
                        assert!(!brain.shared.knowledge.is_safe(spot));
                        assert_eq!(
                            brain.allowed_skull(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), 16.0),
                            Err(NEAR_SAFETY)
                        );
                    }
                    "reload" => {
                        let mut behavior = (*brain.behavior).clone();
                        behavior.hunts.skulls = false;
                        behavior.hunts.grudges = false;
                        brain.set_behavior(Rc::new(behavior));
                    }
                    "off" => Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Off,
                    "peace" => brain.leave_in_peace("Ana", true),
                    "never" => {
                        let mut behavior = (*brain.behavior).clone();
                        behavior.temperaments.never_hunted.push("ana".into());
                        brain.set_behavior(Rc::new(behavior));
                    }
                    "friend" => {
                        for at in [0.0, 2000.0, 4000.0] {
                            brain.shared.people.borrow_mut().helped("Ana", at);
                        }
                    }
                    "party" => world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member,
                    "changed" => world.creatures.get_mut(&ANA).unwrap().name = "Eve".into(),
                    "too weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(12),
                    _ => unreachable!(),
                }
                // Even with the old target still set, the spell path gets no permission.
                assert_eq!(brain.reflexes.target(), Some(ANA));
                assert_eq!(brain.skull_target(&world, &brain.shared.people.borrow(), 16.0), None);
                let out = turn(&mut brain, &world, 16.0);
                assert!(out.contains(&Deed::Attack(0)) && catch(&out, true), "{why} {out:?}");
                assert!(!out.contains(&Deed::Attack(ANA)) && !spell(&out) && !rune(&out));
                assert_eq!(brain.reflexes.target(), None);
                if why == "skull" && mark != Skull::None {
                    assert!(brain.news().contains(&"lets Ana go: the skull is gone".to_string()));
                }
            }
        }
    }

    #[test]
    fn a_visible_protected_tile_and_the_time_limit_both_end_pursuit() {
        for protected in [true, false] {
            let (mut brain, mut world) = meeting(Skull::Red);
            assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            let now = if protected {
                let map = crate::knowledge::tests::knowledge(&["..............:....."]);
                let spot = Position::new(114, 100, 7);
                assert!(world.sees(spot) && map.is_safe(spot) && reachable(&world, world.pos.unwrap(), spot));
                brain.shared.knowledge = Rc::new(map);
                Rc::make_mut(&mut brain.behavior).hunts.far_from_safety = 1;
                world.creatures.get_mut(&ANA).unwrap().pos = spot;
                12.0
            } else {
                11.0 + tree::PICKED_FIGHT_SECONDS
            };
            let out = turn(&mut brain, &world, now);
            assert!(catch(&out, true) && out.contains(&Deed::Attack(0)));
            assert!(brain.reflexes.return_blow("Ana", now + 5.99));
            assert!(!brain.reflexes.return_blow("Ana", now + 6.0));
        }
    }

    #[test]
    fn only_immediate_direct_hits_even_when_the_spell_is_spent() {
        for mark in [Skull::Red, Skull::White] {
            let (mut brain, world) = meeting_with_rune(mark, false);
            assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            assert!(spell(&turn(&mut brain, &world, 12.0)));
            let out = turn(&mut brain, &world, 16.0);
            assert_eq!(brain.reflexes.target(), Some(ANA));
            assert!(!out.contains(&Deed::Say(Speech::Say("blast".into()))));
            assert!(!rune(&out));
        }
    }

    #[test]
    fn direct_magic_reaches_only_the_chosen_one_and_a_return_blow_is_not_a_grudge() {
        let (mut brain, mut world) = meeting(Skull::Black);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert!(spell(&turn(&mut brain, &world, 12.0)));
        assert!(rune(&turn(&mut brain, &world, 16.0)));
        brain.temper.fights_back = 1.0;
        Rc::make_mut(&mut brain.behavior).temperaments.lines.warn = vec!["stop".into()];
        for now in 17..32 {
            let now = f64::from(now);
            brain.reflexes.struck_by(ANA, now);
            let out = turn(&mut brain, &world, now);
            assert!(brain.alarmed && !out.contains(&Deed::Attack(0)) && !catch(&out, true));
            assert_eq!(brain.reflexes.target(), Some(ANA));
            assert!(!out.contains(&Deed::Say(Speech::Say("stop".into()))));
        }
        assert!(!brain.news().iter().any(|line| line.contains("warns Ana")));
        assert!(!brain.shared.people.borrow().facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(_))));
        assert_eq!(brain.reflexes.target(), Some(ANA));
        assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 0);
        assert!(brain.shared.bands.borrow().calls.is_empty());
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::None;
        brain.reflexes.struck_by(ANA, 32.0);
        let out = turn(&mut brain, &world, 32.0);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
        assert!(!out.contains(&Deed::Attack(ANA)) && !spell(&out) && !rune(&out));
        // The blow that was on its way does not count.
        brain.reflexes.struck_by(ANA, 33.0);
        assert!(!turn(&mut brain, &world, 33.0).contains(&Deed::Attack(ANA)));
        // But whoever goes on striking is fought off like any attacker.
        let defends = (38..52).any(|now| {
            let now = f64::from(now);
            brain.reflexes.struck_by(ANA, now);
            turn(&mut brain, &world, now).contains(&Deed::Attack(ANA))
        });
        assert!(defends);
        assert_eq!(brain.skull_hunt.target(), None);
    }

    #[test]
    fn the_duel_takes_over_and_runs_from_a_bad_fight() {
        for (health, level) in [(50, 110), (20, 25)] {
            let (mut brain, mut world) = meeting(Skull::Red);
            assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            world.stats.health = health;
            world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(level);
            for now in [12.0, 13.0, 17.5] {
                brain.on_blow(&world, "You lose 20 hitpoints due to an attack by Ana.", now);
                let out = turn(&mut brain, &world, now);
                assert!(!out.contains(&Deed::Attack(ANA)));
                assert_eq!(brain.skull_hunt.target(), None);
                assert_eq!(brain.reflexes.blows_of_players(&world, now), [(ANA, now)]);
                assert_eq!(brain.duels.needs_help(), Some((ANA, true)));
                assert!(brain.fleeing);
                world.stats.health = 200;
            }
            assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 0);
            brain.reflexes.struck_by(ANA, 73.0);
            turn(&mut brain, &world, 73.0);
            assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 1);
        }
    }

    #[test]
    fn a_second_striker_starts_a_duel_in_the_same_turn() {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        let ben = ANA + 1;
        appears(&mut world, ben, "Ben", Position::new(120, 100, 7));
        brain.reflexes.struck_by(ben, 11.9);
        brain.reflexes.struck_by(ANA, 12.0);
        turn(&mut brain, &world, 12.0);
        assert_eq!(brain.skull_hunt.target(), None);
        let people = brain.shared.people.borrow();
        assert!(people.facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(name) if name == "Ben")));
        assert_eq!(people.standing("Ana").hurt, 0);
    }

    #[test]
    fn the_tie_sets_the_chance_and_courage_shifts_it_but_never_to_certainty() {
        let rules = crate::brain::data::Hunts::default();
        assert_eq!(rules.chance(Skull::Red, Tie::Enemy, 0.5, true), 0.7);
        assert_eq!(rules.chance(Skull::Red, Tie::Rival, 0.0, true), 0.35);
        assert_eq!(rules.chance(Skull::Red, Tie::Stranger, 1.0, true), 0.95);
        assert_eq!(rules.chance(Skull::Red, Tie::Stranger, 0.5, false), 0.6);
        assert_eq!(rules.chance(Skull::Red, Tie::Rival, 0.5, false), 0.75);
        assert_eq!(rules.chance(Skull::Red, Tie::Enemy, 0.5, false), 0.9);
        assert_eq!(rules.chance(Skull::Red, Tie::Enemy, 1.0, false), 0.95);
        assert_eq!(rules.chance(Skull::Red, Tie::Friend, 1.0, false), 0.0);
        assert_eq!(rules.chance(Skull::Red, Tie::Partner, 1.0, false), 0.0);
        assert!(
            rules.chance(Skull::Red, Tie::Stranger, 0.0, false) < 0.6
                && rules.chance(Skull::Red, Tie::Stranger, 1.0, false) > 0.6
        );
    }

    fn snakes_attack(brain: &mut Brain, world: &mut World, count: usize, now: f64) {
        for (i, (dx, dy)) in [(0, -1), (0, 1), (-1, -1), (1, -1)].into_iter().take(count).enumerate() {
            let id = RAT + i as u32;
            let beside = world.pos.unwrap().offset(dx, dy).unwrap();
            appears(world, id, "Snake", beside);
            brain.on_events(world, &[Event::AttackedBy { id }], now);
        }
    }

    const COURAGE: hunting::Courage = hunting::Courage { timid: 0.7, usual: 1.0, brave: 1.3, crazy: None };

    fn knows_monsters(brain: &mut Brain) {
        let rows = ["T..............................sr", ":", ":"];
        let mut knowledge = crate::knowledge::tests::knowledge_with(&rows, &hunting::tests::bestiary());
        knowledge.learn_spells(&healing_spells());
        knowledge.strikes.clone_from(&brain.shared.knowledge.strikes);
        knowledge.runes.clone_from(&brain.shared.knowledge.runes);
        brain.shared.knowledge = Rc::new(knowledge);
        brain.mover = crate::mover::Mover::new(Rc::clone(&brain.shared.knowledge));
    }

    #[test]
    fn even_with_the_prey_nearly_beaten_the_hunter_leaves_a_pack_it_cannot_handle() {
        for (other, courage) in [("Rat", Some(COURAGE)), ("Unknown", Some(COURAGE)), ("Snake", None)] {
            let (mut brain, mut world) = meeting(Skull::Red);
            knows_monsters(&mut brain);
            Rc::make_mut(&mut brain.behavior).courage = courage;
            assert_eq!(brain.shared.knowledge.kind_fits(other).is_some(), other != "Unknown");
            // Even the giant rat cannot kill this druid in two rounds.
            world.stats.max_health = 400;
            world.stats.health = 400;
            assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
            world.creatures.get_mut(&ANA).unwrap().health_percent = 20;
            snakes_attack(&mut brain, &mut world, 1, 11.5);
            let id = RAT + 1;
            appears(&mut world, id, other, Position::new(115, 101, 7));
            brain.on_events(&world, &[Event::AttackedBy { id }], 11.5);
            let out = turn(&mut brain, &world, 12.0);
            assert_eq!(brain.skull_hunt.target(), None);
            assert_ne!(brain.reflexes.target(), Some(ANA));
            assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
            assert!(brain.news().contains(&"lets Ana go: under attack".to_string()));
            joining::no_blow(&out);
            joining::no_blow(&turn(&mut brain, &world, 13.0));
        }
    }

    #[test]
    fn deciding_to_flee_cancels_the_attack_before_the_hunter_starts_running() {
        let (mut brain, mut world) = meeting(Skull::Red);
        knows_monsters(&mut brain);
        Rc::make_mut(&mut brain.behavior).courage = Some(COURAGE);
        brain.personality.brave = 0.0;
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
        // Above the hunt's 70% cutoff, below this timid druid's 75% flight threshold.
        world.stats.health = world.stats.max_health * 72 / 100;
        snakes_attack(&mut brain, &mut world, 2, 11.5);
        let out = turn(&mut brain, &world, 12.0);
        assert!(brain.fleeing);
        assert_eq!(brain.status.activity, "about to run");
        assert!(brain.news().contains(&"lets Ana go: getting away".to_string()));
        assert_eq!(brain.skull_hunt.target(), None);
        assert_eq!(brain.reflexes.target(), None);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
        joining::no_blow(&out);
        // What Ana strikes back in the first seconds still belongs to the hunt.
        for id in [RAT, RAT + 1] {
            world.creatures.remove(&id);
        }
        world.stats.health = world.stats.max_health;
        for now in [14.0, 15.5, 17.0] {
            brain.reflexes.struck_by(ANA, now);
            assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(ANA)));
            assert!(brain.reflexes.blows_of_players(&world, now).is_empty());
            assert_eq!(brain.duels.needs_help(), None);
        }
    }

    #[test]
    fn a_hunter_stays_with_its_prey_until_the_monsters_hurt_or_overwhelm_it() {
        for hunting in [true, false] {
            for (monsters, health, prey, goes_on) in [
                (1, 100, 100, true),
                (1, 65, 100, false),
                (2, 95, 20, true),
                (2, 70, 100, true),
                (2, 69, 20, false),
                (3, 100, 100, true),
                (4, 100, 51, false),
                (4, 100, 50, true),
            ] {
                let (mut brain, mut world) = if hunting { hunter() } else { meeting(Skull::Red) };
                if !hunting {
                    knows_monsters(&mut brain);
                }
                Rc::make_mut(&mut brain.behavior).courage = Some(COURAGE);
                assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
                world.stats.health = world.stats.max_health * health / 100;
                world.creatures.get_mut(&ANA).unwrap().health_percent = prey;
                snakes_attack(&mut brain, &mut world, monsters, 11.5);
                for now in [12.0, 13.0] {
                    turn(&mut brain, &world, now);
                    let case = format!("{hunting} {monsters} {health} {prey}");
                    assert_eq!(brain.skull_hunt.target() == Some(ANA), goes_on, "{case}");
                    assert_eq!(brain.reflexes.target() == Some(ANA), goes_on, "{case}");
                }
                if !goes_on {
                    assert!(brain.news().contains(&"lets Ana go: under attack".to_string()));
                }
            }
        }
    }

    #[test]
    fn a_refusal_goes_only_to_the_log_once_in_each_meeting() {
        let (mut brain, mut world) = meeting(Skull::Red);
        Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 0.0;
        for start in [10.0, 200.0] {
            world.creatures.get_mut(&ANA).unwrap().visible = true;
            for now in [start, start + 1.0, start + 2.0] {
                turn(&mut brain, &world, now);
            }
            assert_eq!(brain.refusals(), ["lets Ana be: not today"]);
            assert!(!brain.news().iter().chain(brain.lasting().iter()).any(|line| line.starts_with("lets Ana be")));
            world.creatures.get_mut(&ANA).unwrap().visible = false;
            turn(&mut brain, &world, start + 3.0);
        }
    }

    #[test]
    fn bad_luck_lasts_an_hour_however_often_they_meet() {
        let (mut brain, mut world) = meeting(Skull::Red);
        Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 1e-9;
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert!(brain.skull_hunt.meetings["ana"].declined);
        world.creatures.get_mut(&ANA).unwrap().visible = false;
        for (now, remembers) in [(200.0, true), (3600.0, true), (3700.0, false)] {
            brain.meet_skulls(&world, world.pos.unwrap(), now);
            assert_eq!(brain.skull_hunt.meetings.contains_key("ana"), remembers, "{now}");
        }
    }

    #[test]
    fn the_bot_says_whether_it_is_joining_or_already_in_company() {
        for together in [false, true] {
            let (mut brain, mut world) = meeting(Skull::Red);
            appears(&mut world, ANA + 1, "Cam", Position::new(120, 100, 7));
            let rules = &mut Rc::make_mut(&mut brain.behavior).company;
            rules.sociable = (1.0, 1.0);
            rules.tongues.push(company::Tongue { come: vec!["come".into()], ..Default::default() });
            let ask = Event::Heard {
                speaker: "Cam".into(),
                class: ot_game::Voice::Private,
                text: "come".into(),
                pos: None,
                channel: None,
            };
            rules.skull_seconds = (3.0, 3.0);
            if together {
                world.creatures.get_mut(&ANA).unwrap().visible = false;
                brain.on_events(&world, &[ask], 4.0);
                turn(&mut brain, &world, 7.0);
                assert_eq!(brain.company.with(), Some("Cam"));
                world.creatures.get_mut(&ANA).unwrap().visible = true;
                turn(&mut brain, &world, 10.0);
            } else {
                turn(&mut brain, &world, 10.0);
                brain.on_events(&world, &[ask], 10.1);
                assert!(brain.company.begins(13.0));
            }
            assert!(!turn(&mut brain, &world, 13.0).contains(&Deed::Attack(ANA)));
            let why = if together { "in a group" } else { "joining a group" };
            assert_eq!(brain.refusals(), [format!("lets Ana be: {why}")]);
        }
    }

    #[test]
    fn a_failed_roll_says_not_today_once() {
        let (mut brain, world) = meeting(Skull::Red);
        turn(&mut brain, &world, 10.0);
        brain.next_evaluation = 20.0;
        brain.rng = Rng::seeded((0..1000).find(|&seed| Rng::seeded(seed).unit() > 0.95).unwrap());
        for now in [11.0, 12.0, 13.0] {
            assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(ANA)));
        }
        assert_eq!(brain.refusals(), ["lets Ana be: not today"]);
    }

    #[test]
    fn a_refusal_lasts_until_several_minutes_out_of_sight() {
        let (mut brain, mut world) = meeting(Skull::Red);
        Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 0.0;
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 1.0;
        world.creatures.get_mut(&ANA).unwrap().visible = false;
        turn(&mut brain, &world, 12.0);
        appears(&mut world, ANA + 1, "Ana", Position::new(115, 101, 7));
        let ana = world.creatures.get_mut(&(ANA + 1)).unwrap();
        ana.skull = Skull::Red;
        ana.speed = world.rules.walking.speed_at(25);
        brain.last_step = 30.0;
        for now in [30.0, 31.0, 32.0] {
            assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(ANA + 1)));
        }
        world.creatures.get_mut(&(ANA + 1)).unwrap().visible = false;
        turn(&mut brain, &world, 220.0);
        world.creatures.get_mut(&(ANA + 1)).unwrap().visible = true;
        let beside = world.creatures[&(ANA + 1)].pos.offset(0, 1).unwrap();
        world.tiles.get_mut(&beside).unwrap().push(crate::world::Entry::Item(Item::new(HOLE)));
        brain.last_step = 221.0;
        turn(&mut brain, &world, 221.0);
        brain.next_evaluation = 230.0;
        brain.rng = willing();
        assert!(turn(&mut brain, &world, 222.0).contains(&Deed::Attack(ANA + 1)));
    }

    #[test]
    fn a_disconnect_mid_hunt_leaves_full_defence_after_the_time_limit() {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        let shared = brain.shared.clone();
        drop(brain);
        let limit = 11.0 + LAST_BLOWS;
        assert!(shared.people.borrow().picked_on("Ana", limit - 0.1));
        assert!(!shared.people.borrow().picked_on("Ana", limit));
        let mut back = brain_with(PLAN, shared);
        back.reflexes.pace = Default::default();
        back.personality.brave = 1.0;
        back.personality.patient = 0.0;
        back.temper.fights_back = 1.0;
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::Yellow;
        let mut out = Vec::new();
        for second in 0..15 {
            let now = limit + f64::from(second);
            back.on_blow(&world, "You lose 2 hitpoints due to an attack by Ana.", now);
            out.extend(turn(&mut back, &world, now));
        }
        assert_eq!(back.shared.people.borrow().standing("Ana").hurt, 1);
        assert!(out.contains(&Deed::Attack(ANA)) && spell(&out), "{out:?}");
    }

    #[test]
    fn ending_a_hunt_keeps_the_hour_for_an_earlier_fight() {
        let (mut brain, mut world) = meeting(Skull::Red);
        brain.shared.people.borrow_mut().picks_on("ANA", 1.0);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::Yellow;
        turn(&mut brain, &world, 12.0);
        let people = brain.shared.people.borrow();
        assert!(people.picked_on("Ana", 3600.0));
        assert!(!people.picked_on("Ana", 3601.0));
    }

    #[test]
    fn three_hunters_in_all_and_a_disconnect_releases_the_claim_with_a_pause() {
        let (mut brain, world) = meeting(Skull::Red);
        let bands = Rc::clone(&brain.shared.bands);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        {
            let mut bands = bands.borrow_mut();
            assert!(bands.skull_hunts.take("Ben", 2, false));
            assert!(bands.skull_hunts.take("Cam", 3, false));
            assert!(!bands.skull_hunts.take("Dan", 4, false));
        }
        drop(brain);
        let mut bands = bands.borrow_mut();
        assert!(!bands.skull_hunts.hunting.contains_key("ana"));
        assert!(bands.peace.holds("Ana", 103_599));
        assert!(!bands.peace.holds("Ana", 103_600));
        assert!(bands.skull_hunts.take("Dan", 4, false));
    }

    #[test]
    fn one_hunter_then_an_hour_of_peace_or_three_days_after_death() {
        for death in ["escaped", "seen", "forgotten"] {
            let (mut first, mut world) = meeting(Skull::Red);
            let (mut second, other) = meeting(Skull::Red);
            second.shared.owner = 2;
            second.shared.bands = Rc::clone(&first.shared.bands);
            first.shared.people.borrow_mut().hurt("Ana", 0.0);
            assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
            assert!(!decide(&mut second, &other).contains(&Deed::Attack(ANA)));
            let ana = world.creatures.get_mut(&ANA).unwrap();
            ana.visible = false;
            if death == "seen" {
                ana.health_percent = 0;
            } else if death == "forgotten" {
                world.creatures.remove(&ANA);
                first.on_events(&world, &[Event::CreatureHealth { id: ANA, old: 100, new: 0 }], 12.0);
            }
            first.on_events(&world, &[Event::CreatureGone { id: ANA }], 12.0);
            let out = turn(&mut first, &world, 12.0);
            assert!(catch(&out, true));
            let died = death != "escaped";
            let until = 100_000 + if died { 259200 } else { 3600 };
            let length = if died { "3 days" } else { "60 minutes" };
            assert!(first.news().contains(&format!("leaves Ana in peace for {length}")));
            let bands = second.shared.bands.borrow();
            assert!(bands.peace.holds("ANA", until - 1));
            assert!(!bands.peace.holds("ana", until));
            let people = first.shared.people.borrow();
            assert_eq!(people.standing("Ana").score, if died { 0.0 } else { -3.0 });
            let kills = people.moments_with("Ana").filter(|m| m.what == crate::memory::What::Avenged);
            assert_eq!(kills.count(), usize::from(died));
        }
    }

    #[test]
    fn another_bots_peace_blocks_a_hunt_silently_until_a_first_blow() {
        let (mut hunter, world) = meeting(Skull::Red);
        let (mut other, elsewhere) = meeting(Skull::Red);
        other.shared.owner = 2;
        other.shared.bands = Rc::clone(&hunter.shared.bands);
        other.leave_in_peace("aNA", true);
        assert!(!decide(&mut hunter, &world).contains(&Deed::Attack(ANA)));
        assert_eq!(hunter.refusals(), ["lets Ana be: leaving them in peace"]);
        assert!(!hunter.news().iter().any(|line| line.contains("peace")));
        let blow = "You lose 12 hitpoints due to an attack by Ana.";
        other.reflexes.spare(ANA, "ana".into(), 6.0);
        other.clock = || 100_006.0;
        hunter.clock = || 100_006.0;
        other.on_blow(&elsewhere, blow, 2.0);
        hunter.on_blow(&world, &format!("{blow}  (damage reflection)"), 11.5);
        assert!(hunter.shared.bands.borrow().peace.holds("Ana", 100_000));
        hunter.on_blow(&world, blow, 12.0);
        assert!(!other.shared.bands.borrow().peace.holds("Ana", 100_000));
    }

    #[test]
    fn a_new_attack_after_death_is_no_reply_to_the_old_hunt() {
        let (mut hunter, mut world) = meeting(Skull::Red);
        // Even if an earlier pick still excuses a reply, the death ended that fight too.
        hunter.shared.people.borrow_mut().picks_on("Ana", 1.0);
        assert!(decide(&mut hunter, &world).contains(&Deed::Attack(ANA)));
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        turn(&mut hunter, &world, 12.0);
        assert!(hunter.shared.bands.borrow().peace.holds("Ana", 100_000));
        assert!(hunter.shared.people.borrow().picked_on("Ana", 30.0));
        world.creatures.get_mut(&ANA).unwrap().health_percent = 100;
        hunter.clock = || 100_018.0;
        hunter.on_events(&world, &[Event::AttackedBy { id: ANA }], 17.99);
        assert!(hunter.shared.bands.borrow().peace.holds("Ana", 100_000));
        hunter.on_blow(&world, "You lose 12 hitpoints due to an attack by Ana.", 30.0);
        assert!(!hunter.shared.bands.borrow().peace.holds("Ana", 100_000));
    }

    #[test]
    fn a_blow_by_right_cannot_break_the_hour_even_after_the_first_minute() {
        let (mut brain, mut world) = let_go(RealPlayers::Defend);
        brain.clock = || 100_090.0;
        world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
        ana_strikes(&mut brain, &world, 102.0);
        assert!(brain.shared.bands.borrow().peace.holds("Ana", 100_090));
        world.creatures.get_mut(&ME).unwrap().skull = Skull::None;
        ana_strikes(&mut brain, &world, 104.0);
        assert!(!brain.shared.bands.borrow().peace.holds("Ana", 100_090));
    }

    #[test]
    fn each_reply_keeps_the_fight_open_for_ten_seconds_but_never_past_three_minutes() {
        let (mut brain, world) = let_go(RealPlayers::Defend);
        brain.clock = || 100_060.0;
        for second in (71..192).step_by(9) {
            let now = f64::from(second);
            if second == 80 {
                brain.on_events(&world, &[Event::AttackedBy { id: ANA }], now);
            } else {
                ana_strikes(&mut brain, &world, now);
            }
            let people = brain.shared.people.borrow();
            assert!(people.picked_on("Ana", now));
            assert!(people.picked_on("Ana", (now + 10.0).min(192.0) - 0.01));
            assert!(!people.picked_on("Ana", (now + 10.0).min(192.0)));
            assert!(brain.shared.bands.borrow().peace.holds("Ana", 100_060));
        }
        ana_strikes(&mut brain, &world, 192.0);
        assert!(!brain.shared.bands.borrow().peace.holds("Ana", 100_060));
    }

    #[test]
    fn the_first_blow_after_sixty_seconds_breaks_the_peace() {
        let (mut brain, world) = let_go(RealPlayers::Defend);
        let hit = [ana_hit()];
        // Old enough to be ended, but for the truce.
        brain.clock = || 100_060.0;
        brain.on_events(&world, &hit, 61.99);
        // A mark alone may be a burn that still hurts.
        brain.on_events(&world, &[Event::AttackedBy { id: ANA }], 72.0);
        assert!(brain.shared.bands.borrow().peace.holds("Ana", 100_000));
        brain.on_events(&world, &hit, 72.5);
        assert!(!brain.shared.bands.borrow().peace.holds("Ana", 100_000));
    }

    #[test]
    fn a_last_blow_at_a_hunter_that_runs_does_not_cost_them_the_hour() {
        let (mut brain, world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        let people = Rc::clone(&brain.shared.people);
        brain.end_skull_hunt(FLEEING, true, 12.0, &mut people.borrow_mut());
        for (at, clock, holds) in [(13.0, (|| 100_001.0) as fn() -> f64, true), (73.0, || 100_061.0, false)] {
            brain.clock = clock;
            brain.on_blow(&world, "You lose 12 hitpoints due to an attack by Ana.", at);
            assert_eq!(brain.shared.bands.borrow().peace.holds("Ana", 100_061), holds);
        }
    }

    #[test]
    fn whoever_dies_by_something_else_long_after_the_last_blow_gets_the_hour() {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        for struck in &mut brain.reflexes.struck_players {
            struck.2 = 0.0;
        }
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        turn(&mut brain, &world, 12.0);
        let bands = brain.shared.bands.borrow();
        assert!(bands.peace.holds("Ana", 103_599) && !bands.peace.holds("Ana", 103_600));
    }

    #[test]
    fn a_second_opponent_does_not_make_it_forget_whom_it_struck_before() {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        let ben = Creature { id: ANA + 1, name: "Ben".into(), ..world.creatures[&ANA].clone() };
        brain.reflexes.struck_player(&ben, 11.5);
        assert_eq!(brain.reflexes.struck_players.len(), 2);
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        turn(&mut brain, &world, 12.0);
        let bands = brain.shared.bands.borrow();
        assert!(bands.peace.holds("Ana", 359_199) && !bands.peace.holds("Ben", 100_001));
    }

    #[test]
    fn a_late_death_ends_the_excuse_for_every_hunter_six_seconds_after_the_fall() {
        let (mut first, world) = joining::leader();
        let (mut second, _) = joining::joined(&first, 2);
        first.finish_skull_hunt(OVER, 12.0);
        first.on_events(&world, &[Event::CreatureHealth { id: ANA, old: 5, new: 0 }], 15.0);
        second.finish_skull_hunt(OVER, 17.0);
        // Even a reply during these last six seconds cannot prolong them.
        ana_strikes(&mut first, &world, 20.0);
        for hunter in [&first, &second] {
            let people = hunter.shared.people.borrow();
            assert!(people.picked_on("Ana", 20.0));
            assert!(!people.picked_on("Ana", 21.0));
        }
    }

    #[test]
    fn a_late_death_counts_once_within_ten_seconds_of_the_last_blow() {
        for (at, killed) in [(15.0, true), (21.0, true), (21.01, false)] {
            // Struck at 11, let go at 12. The last burn can outlast the truce.
            let (mut brain, mut world) = let_go(RealPlayers::Defend);
            world.creatures.remove(&ANA);
            brain.on_events(&world, &[Event::TargetLost, Event::CreatureGone { id: ANA }], 13.0);
            let death = [Event::CreatureHealth { id: ANA, old: 5, new: 0 }];
            brain.on_events(&world, &death, at);
            brain.on_events(&world, &death, at + 0.1);
            let bands = brain.shared.bands.borrow();
            assert!(bands.peace.holds("Ana", 103_599));
            assert_eq!(bands.peace.holds("Ana", 359_199), killed);
            let people = brain.shared.people.borrow();
            let kills = people.moments_with("Ana").filter(|m| m.what == crate::memory::What::Avenged);
            assert_eq!(kills.count(), usize::from(killed));
        }
    }

    #[test]
    fn killing_in_self_defence_after_a_hunt_starts_three_days_of_peace() {
        let (mut brain, mut world) = let_go(RealPlayers::Defend);
        // Too late to count as a kill from the hunt.
        brain.clock = || 100_067.0;
        let fought = (79..99).map(f64::from).find(|&now| {
            brain.on_blow(&world, "You lose 2 hitpoints due to an attack by Ana.", now);
            turn(&mut brain, &world, now).contains(&Deed::Attack(ANA))
        });
        let at = fought.expect("fought back");
        assert_eq!(brain.skull_hunt.target(), None);
        assert!(!brain.shared.bands.borrow().peace.holds("Ana", 100_000));
        brain.on_events(&world, &[Event::TargetLost], at + 0.5);
        turn(&mut brain, &world, at + 7.0);
        assert_eq!(brain.reflexes.target(), None);
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        turn(&mut brain, &world, at + 9.0);
        assert!(brain.shared.bands.borrow().peace.holds("Ana", 359_199));
        assert_eq!(brain.shared.people.borrow().standing("Ana").score, 0.0);
    }

    #[test]
    fn reloading_can_shorten_but_never_prolong_either_pause() {
        let (mut brain, _) = meeting(Skull::Red);
        brain.leave_in_peace("Ana", true);
        brain.leave_in_peace("Ben", false);
        let mut rules = (*brain.behavior).clone();
        for (days, minutes) in [(1, 5), (4, 90)] {
            rules.hunts.peace_days = days;
            rules.hunts.peace_minutes = minutes;
            brain.set_behavior(Rc::new(rules.clone()));
            let bands = brain.shared.bands.borrow();
            for (name, end) in [("Ana", 186_400), ("Ben", 100_300)] {
                assert!(bands.peace.holds(name, end - 1));
                assert!(!bands.peace.holds(name, end));
            }
        }
        brain.leave_in_peace("Cal", false);
        assert!(brain.shared.bands.borrow().peace.holds("Cal", 105_399));
        assert!(!brain.shared.bands.borrow().peace.holds("Cal", 105_400));
    }
}
