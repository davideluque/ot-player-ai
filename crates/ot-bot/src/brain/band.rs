//! Bots that hunt together. One that is about to go hunting asks others who are
//! idle in town, they meet, form the server's own party, and go. A hand-to-hand
//! fighter leads when they have one. They take turns with the bodies, walk home
//! together and part there.
//!
//! What is agreed between them is kept here, for all the bots of the program; what
//! they see of each other they see in the game.

use super::company;
use super::gifts::{Gifts, Short};
use super::hunting::{self, Hunter};
use super::relations::Tie;
use super::skull_hunt::{self, Reason};
use super::temperament::People;
use super::tree::{Ctx, Status};
use super::{
    gifts, pack, reflexes, Brain, World, EVALUATE_EVERY, HEALTH_TO_GO_ALONG, SETTLE_IN_SECONDS, THROWS_TO_LEAD,
};
use crate::knowledge::PlaceKind;
use crate::mover::{MoveState, Mover};
use ot_game::{Deed, Notice, PartyMark, Position};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Nobody is asked to come further than this.
const ASK_TILES: u32 = 100;
/// The lowest level among them is at least this share of the highest: the games
/// share out the experience of a party only within that.
const LEVEL_SHARE: f64 = 2.0 / 3.0;
/// They have met when everybody is this close to the leader.
const MEET_TILES: u32 = 6;
/// Give others time to finish shopping or settle in.
const LOOK_FOR_SECONDS: f64 = 30.0;
const INVITE_AGAIN_SECONDS: f64 = 8.0;
/// One who is at a counter answers when the deal is done.
const ANSWER_SECONDS: f64 = 100.0;
/// What a bot said about itself is good for this long.
const NEWS_HOLDS: Duration = Duration::from_secs(5);
/// Which of them a body belongs to is remembered this long.
const TURN_HOLDS: Duration = Duration::from_secs(120);

/// What a bot lets the others know about itself.
#[derive(Clone, Debug)]
pub struct Mate {
    pub name: String,
    /// It fights hand to hand: such a one goes in front.
    pub in_front: bool,
    pub mage: bool,
    /// Knows a heal for others, even between casts.
    pub healer: bool,
    pub exhausted: bool,
    pub bitten_by: Vec<u32>,
    pub level: u32,
    pub max_health: u32,
    pub hunt_cut: f64,
    pub brave: f64,
    /// The hunting grounds it had a bad time at, and since when it keeps away.
    pub shuns: Vec<(Position, u64)>,
    /// Where it has just had to run.
    pub ran_from: Vec<Position>,
    pub at: Position,
    /// In good health and with all it needs.
    pub fit: bool,
    /// Idle in town.
    pub idle: bool,
    /// And standing still there, with nothing under way.
    pub still: bool,
    /// What it would be glad to be given.
    pub short: Short,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Aid {
    Spell,
    Potion,
}

#[derive(Debug, Default)]
struct Band {
    leader: u32,
    /// Even if the one who saw the player has since left.
    with_player: bool,
    /// Only the friend who holds the score leads this band.
    against: Option<String>,
    fallen: bool,
    /// Where they meet.
    meet: Position,
    gathering: bool,
    /// Asked, and no answer yet.
    asked: Vec<u32>,
    members: Vec<u32>,
    /// The hunting ground they are out for, as a place in `Knowledge::grounds`.
    ground: Option<usize>,
    /// Whose each fallen monster is, by its id.
    turns: Vec<(u32, u32, Instant)>,
    next: usize,
    /// Who last helped each friend and until when the others wait.
    aided: HashMap<(u32, Aid), (u32, Instant)>,
    /// Bodies that fell to somebody who was busy with another monster: whose, where, and
    /// how many lay there already.
    kept: Vec<(u32, Position, usize)>,
}

impl Band {
    fn goes_for(&self, name: &str) -> bool {
        self.against.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))
    }

    fn includes(&self, owner: u32) -> bool {
        self.leader == owner || self.members.contains(&owner)
    }
}

#[derive(Debug, Default)]
struct CompanyReport {
    people: Weak<RefCell<People>>,
    companion: Option<String>,
    gives_way: bool,
    free_to_search: bool,
    /// The share of the opponent's level this bot needs to join, if ready to fight.
    joins_from: Option<f64>,
    /// The leader can disappear before this follower sees the player's reply.
    last_hunt: Option<(String, f64)>,
    with_player: bool,
    /// The bot saw another of ours in this party before they lost sight of each other.
    with_bot: bool,
    /// A fellow member's shield cannot confirm the search leader's invitation.
    with_leader: Option<u32>,
    /// None until we see our own shield for the first time this session.
    in_party: Option<bool>,
    invitations: HashSet<String>,
    /// A player's shield can arrive before ours and outlast sight of the player.
    player_shields: HashSet<String>,
    /// An unresolved shield or a mark that disappeared in this frame.
    warning: bool,
}

impl CompanyReport {
    fn player_involved(&self) -> bool {
        self.with_player || self.warning || !self.invitations.is_empty()
    }

    fn may_hunt(&self) -> bool {
        !self.player_involved() && self.in_party.is_some_and(|in_party| !in_party || self.with_bot)
    }

    fn see_mark(&mut self, name: String, mark: PartyMark, bot: bool) {
        if !crate::world::our_party(mark) {
            self.invitations.remove(&name);
        } else if company::in_a_party(mark) {
            self.invitations.remove(&name);
            self.with_bot |= bot;
            self.with_player |= !bot;
            if !bot && !name.is_empty() {
                self.player_shields.insert(name);
            }
        } else if !bot {
            if !name.is_empty() {
                self.invitations.insert(name);
            }
            self.warning = true;
        }
    }
}

#[derive(Debug, Default)]
pub struct Bands {
    pub(crate) peace: crate::memory::Peace,
    /// The day is taken even if its one prowler has already gone home. A restart allows another mood.
    pub(super) mood_day: Option<i64>,
    /// Whose attackers a witness should excuse, and until when on the shared clock.
    pub(super) mood_bot: Option<(String, f64)>,
    pub(super) mood_pair: Option<(String, String)>,
    pub(super) skull_hunts: super::skull_hunt::Claims,
    pub(super) sightings: super::skull_hunt::sightings::Sightings,
    mates: HashMap<u32, (Mate, Instant)>,
    company: HashMap<u32, CompanyReport>,
    bands: Vec<Band>,
    pub(super) calls: Vec<super::friends::Call>,
    /// What they have thrown each other to pick up.
    pub gifts: Gifts,
}

impl Bands {
    pub fn report(&mut self, owner: u32, mate: Mate) {
        self.mates.insert(owner, (mate, Instant::now()));
    }

    /// The bot left the game, one way or the other.
    pub fn gone(&mut self, owner: u32) {
        self.mates.remove(&owner);
        self.company.remove(&owner);
        self.sightings.gone(owner);
        self.calls.retain_mut(|call| call.stays(owner));
        self.gifts.gone(owner);
        self.dissolve(owner);
        self.leave(owner);
    }

    /// How things stand with this one, as far as it has told lately.
    pub fn mate(&self, owner: u32) -> Option<&Mate> {
        self.mates.get(&owner).filter(|(_, at)| at.elapsed() < NEWS_HOLDS).map(|(mate, _)| mate)
    }

    /// All the others in the game, and where they are.
    pub fn others(&self, owner: u32) -> Vec<(String, Position)> {
        let others = self.mates.keys().filter(|id| **id != owner).filter_map(|id| self.mate(*id));
        others.map(|mate| (mate.name.clone(), mate.at)).collect()
    }

    /// The others who stand about in town with nothing under way.
    pub fn idle_mates(&self, owner: u32) -> Vec<(u32, Mate)> {
        let others = self.mates.keys().filter(|id| **id != owner);
        let mut idle: Vec<(u32, Mate)> =
            others.filter_map(|id| Some((*id, self.mate(*id).filter(|mate| mate.still)?.clone()))).collect();
        idle.sort_by_key(|(id, _)| *id);
        idle
    }

    /// The numbers of those others whose name `named` says yes to.
    pub fn called(&self, owner: u32, named: impl Fn(&str) -> bool) -> Vec<u32> {
        let others = self.mates.keys().filter(|id| **id != owner);
        others.filter(|id| self.mate(**id).is_some_and(|mate| named(&mate.name))).copied().collect()
    }

    /// Whether the one of this name is in the same band.
    pub fn hunts_beside(&self, owner: u32, name: &str) -> bool {
        let ours = self.band_of(owner);
        let named = |id: &u32| self.mate(*id).is_some_and(|mate| mate.name.eq_ignore_ascii_case(name));
        ours.is_some_and(|band| named(&band.leader) || band.members.iter().any(named))
    }

    // A shield can outlast sight of the other members. When we cannot tell
    // who is in a bot's mixed party, leave all real players alone.
    pub(super) fn may_be_with_us(&self, key: &str) -> bool {
        self.company.values().any(|c| {
            c.companion.as_deref() == Some(key)
                || c.warning
                || c.invitations.contains(key)
                || c.with_player
                || !c.player_shields.is_empty()
        })
    }

    fn band_of(&self, owner: u32) -> Option<&Band> {
        self.bands.iter().find(|b| b.includes(owner))
    }

    pub(super) fn against(&self, owner: u32) -> Option<&str> {
        self.band_of(owner)?.against.as_deref()
    }

    pub(super) fn remember_hunt(&mut self, leader: u32, name: &str, until: f64) {
        let Some(band) = self.bands.iter().find(|b| b.leader == leader && b.goes_for(name)) else { return };
        for id in &band.members {
            if let Some(report) = self.company.get_mut(id) {
                report.last_hunt = Some((name.to_owned(), until));
            }
        }
    }

    pub(super) fn following_against(&self, owner: u32, clock: fn() -> f64) -> Option<&str> {
        let following = self.band_of(owner).filter(|b| b.leader != owner && !b.gathering);
        following.and_then(|b| b.against.as_deref()).or_else(|| {
            let (name, until) = self.company.get(&owner)?.last_hunt.as_ref()?;
            (clock() < *until).then_some(name.as_str())
        })
    }

    pub(super) fn follows_leader(&self, owner: u32, name: &str) -> bool {
        self.band_of(owner).is_some_and(|b| {
            b.leader != owner && self.mate(b.leader).is_some_and(|leader| leader.name.eq_ignore_ascii_case(name))
        })
    }

    pub(super) fn same_band(&self, owner: u32, other: u32) -> bool {
        self.band_of(owner).is_some_and(|b| b.includes(other))
    }

    pub(super) fn joins_score(&self, owner: u32, name: &str) -> bool {
        self.band_of(owner)
            .is_some_and(|b| b.leader != owner && self.skull_hunts.leading == Some(b.leader) && b.goes_for(name))
    }

    /// A follower can see the fall first. The leader settles its score on its own turn.
    pub(super) fn band_saw_fall(&mut self, owner: u32, name: &str, saw: bool) -> bool {
        let Some(band) = self.of(owner) else { return false };
        if !band.goes_for(name) {
            return false;
        }
        band.fallen |= saw;
        band.leader == owner && band.fallen
    }

    pub(super) fn may_search(&self, owner: u32, name: &str, underway: bool) -> bool {
        let Some(me) = self.company.get(&owner) else { return false };
        let Some(band) = self.band_of(owner) else { return me.may_hunt() && me.in_party == Some(false) };
        let clear = |c: &CompanyReport| c.may_hunt() || (band.gathering && !c.player_involved());
        underway
            && band.leader == owner
            && !band.with_player
            && band.goes_for(name)
            && clear(me)
            && band.members.iter().all(|id| self.company.get(id).is_some_and(clear))
    }

    pub(super) fn beside(&self, leader: u32, world: &World, level: f64) -> f64 {
        let Some(band) = self.led_by(leader).filter(|b| b.against.is_some() && !b.gathering) else { return 0.0 };
        band.members
            .iter()
            .filter_map(|&id| {
                let mate = self.mate(id)?;
                let c = company::by_name(world, &mate.name)?;
                (f64::from(mate.level) >= self.company.get(&id)?.joins_from? * level
                    && f64::from(c.health_percent) > 100.0 * skull_hunt::HURT_SHARE
                    && c.pos.z == world.pos?.z
                    && company::in_a_party(c.party_shield))
                .then_some(f64::from(mate.level))
            })
            .sum()
    }

    pub(super) fn check_band(
        &self,
        around: &super::pieces::Surroundings,
        foe: &crate::world::Creature,
        grudge: bool,
        joining: bool,
        weakest: f64,
    ) -> Result<(), Reason> {
        let owner = around.owner;
        let band = self.band_of(owner);
        let together = band.is_some_and(|b| b.goes_for(&foe.name));
        if self.company.get(&owner).is_some_and(|c| !c.may_hunt() || (grudge && !together && c.with_bot)) {
            return Err(skull_hunt::IN_GROUP);
        }
        let Some(band) = band else { return Ok(()) };
        if grudge != band.against.is_some()
            || (grudge && !together)
            || band.gathering
            || band.with_player
            || (band.leader != owner && !joining)
        {
            return Err(skull_hunt::IN_GROUP);
        }
        for id in std::iter::once(band.leader).chain(band.members.iter().copied()).filter(|&id| id != owner) {
            if together {
                let level = self.mate(id).ok_or(skull_hunt::IN_GROUP)?.level;
                if super::duel::level_of(around.world, foe, 0.0) < f64::from(level) * weakest {
                    return Err(skull_hunt::TOO_WEAK);
                }
            }
            let other = self.company.get(&id).ok_or(skull_hunt::IN_GROUP)?;
            if !other.may_hunt() {
                return Err(skull_hunt::IN_GROUP);
            }
            let people = other.people.upgrade().ok_or(skull_hunt::IN_GROUP)?;
            let people = people.try_borrow().map_err(|_| skull_hunt::IN_GROUP)?;
            if together && id == band.leader && people.grudge(&foe.name).is_none() {
                return Err(skull_hunt::SETTLED);
            }
            if people.hunted_with_or_friend(&foe.name) {
                return Err(skull_hunt::FRIEND);
            }
            let there = super::pieces::Surroundings { owner: id, ..*around };
            if other.gives_way
                || super::tree::keeps_away_from(&there, foe.pos)
                || around.world.pos.is_some_and(|here| super::tree::keeps_away_from(&there, here))
            {
                return Err(skull_hunt::GIVING_WAY);
            }
        }
        Ok(())
    }

    pub(super) fn waits_for_hunters(&self, leader: u32) -> bool {
        self.led_by(leader).is_some_and(|band| {
            band.against.is_none()
                && (self.skull_hunts.busy(leader) || band.members.iter().any(|&id| self.skull_hunts.busy(id)))
        })
    }

    pub(super) fn just_helped(&self, owner: u32, friend: u32, aid: Aid) -> bool {
        self.band_of(owner)
            .and_then(|b| b.aided.get(&(friend, aid)))
            .is_some_and(|&(by, until)| by != owner && until > Instant::now())
    }

    pub(super) fn helped(&mut self, owner: u32, friend: u32, aid: Aid) {
        if let Some(band) = self.of(owner) {
            let now = Instant::now();
            band.aided.retain(|_, (_, until)| *until > now);
            band.aided.insert((friend, aid), (owner, now + Duration::from_secs(2)));
        }
    }

    /// Two mages keep fighting as they did before, each tending its own wounds.
    pub(super) fn two_mages(&self, owner: u32) -> bool {
        self.band_of(owner).is_some_and(|band| {
            let mage = |id| self.mate(id).is_some_and(|m| m.mage);
            matches!(band.members.as_slice(), [other] if mage(band.leader) && mage(*other))
        })
    }

    fn led_by(&self, leader: u32) -> Option<&Band> {
        self.bands.iter().find(|band| band.leader == leader)
    }

    fn of(&mut self, owner: u32) -> Option<&mut Band> {
        self.bands.iter_mut().find(|band| band.includes(owner))
    }

    pub fn leads(&self, owner: u32) -> bool {
        self.led_by(owner).is_some()
    }

    /// Whether this bot goes along in somebody's band.
    pub fn follows(&self, owner: u32) -> bool {
        self.bands.iter().any(|band| band.members.contains(&owner))
    }

    pub(super) fn behind_a_knight(&self, owner: u32) -> bool {
        let band = self.bands.iter().find(|b| !b.gathering && b.members.contains(&owner));
        band.and_then(|b| self.mate(b.leader)).is_some_and(|leader| leader.in_front)
    }

    /// What a companion says has bitten it, while both are still in sight.
    pub(super) fn biting_a_mate(&self, owner: u32, world: &crate::world::World, target: Option<u32>) -> Option<u32> {
        let band = self.led_by(owner)?;
        let here = world.pos?;
        if band.gathering || !self.mate(owner)?.in_front {
            return None;
        }
        let mates = band.members.iter().filter_map(|id| self.mate(*id)).filter(|m| !m.in_front);
        let bitten = mates.flat_map(|mate| mate.bitten_by.iter().map(move |id| (mate, id)));
        let threats = bitten.filter_map(|(mate, id)| {
            let foe = world.creatures.get(id)?;
            let friend = company::by_name(world, &mate.name)?;
            let near = foe.pos.z == here.z && foe.pos.distance(here) <= company::FIGHT_TILES;
            let alive = foe.visible && foe.kind == ot_game::CreatureKind::Monster && foe.health_percent > 0;
            // The one it bit may already have taken a step back.
            (near && alive && friend.health_percent > 0 && friend.pos.z == here.z && friend.pos.distance(foe.pos) <= 2)
                .then_some((Some(foe.id) != target, friend.health_percent, foe.id))
        });
        threats.min().map(|(.., id)| id)
    }

    /// Those this bot could ask along, the nearest first. One who does not fight
    /// hand to hand leads only others like it: a knight goes in front.
    fn willing(&self, owner: u32) -> Vec<(u32, Mate)> {
        // Nobody calls the others together with an empty quiver.
        let Some(me) = self.mate(owner).filter(|me| me.fit) else { return Vec::new() };
        let alike = |other: &Mate| {
            let (low, high) = (me.level.min(other.level), me.level.max(other.level));
            f64::from(low) >= f64::from(high) * LEVEL_SHARE
        };
        self.available(owner, me.at).into_iter().filter(|(_, m)| alike(m) && (me.in_front || !m.in_front)).collect()
    }

    fn available(&self, owner: u32, here: Position) -> Vec<(u32, Mate)> {
        let taken =
            |id: u32| self.bands.iter().any(|b| b.leader == id || b.members.contains(&id) || b.asked.contains(&id));
        let mut found: Vec<(u32, Mate)> = self
            .mates
            .keys()
            .filter(|id| **id != owner && !taken(**id))
            .filter_map(|id| Some((*id, self.mate(*id)?.clone())))
            .filter(|(_, m)| m.fit && m.idle && m.at.distance(here) <= ASK_TILES)
            .collect();
        found.sort_by_key(|(id, mate)| (mate.at.distance(here), *id));
        found
    }

    pub(super) fn begin(&mut self, leader: u32, meet: Position, asked: Vec<u32>) {
        self.dissolve(leader);
        self.bands.push(Band { leader, meet, gathering: true, asked, ..Band::default() });
    }

    /// Who asks this bot along, if somebody does, and where they are to meet.
    pub fn question(&self, owner: u32) -> Option<(String, Position)> {
        let band = self.bands.iter().find(|band| band.asked.contains(&owner))?;
        Some((self.mate(band.leader)?.name.clone(), band.meet))
    }

    /// The answer; false when it comes too late.
    pub fn answer(&mut self, owner: u32, yes: bool) -> bool {
        let Some(band) = self.bands.iter_mut().find(|band| band.asked.contains(&owner)) else { return false };
        band.asked.retain(|id| *id != owner);
        if yes {
            band.members.push(owner);
        }
        yes
    }

    /// They go now: whoever has not answered is not asked any more.
    pub(super) fn set_out(&mut self, leader: u32) {
        if let Some(band) = self.bands.iter_mut().find(|band| band.leader == leader) {
            band.asked.clear();
            band.gathering = false;
        }
    }

    /// Whoever is not there by now is not waited for.
    fn depart<'a>(&mut self, owner: u32, world: &World, members: &'a [(u32, String)]) -> Vec<&'a str> {
        let mut with = Vec::new();
        for (id, name) in members {
            if company::by_name(world, name).is_some_and(|c| company::in_a_party(c.party_shield)) {
                with.push(name.as_str());
            } else {
                self.leave(*id);
            }
        }
        if with.is_empty() {
            self.dissolve(owner);
        } else {
            self.set_out(owner);
        }
        with
    }

    /// Once they set out, losing sight of the leader never sends a bot back to town.
    pub fn meeting(&self, owner: u32) -> Option<Position> {
        self.bands.iter().find(|band| band.gathering && band.members.contains(&owner)).map(|band| band.meet)
    }

    pub fn leave(&mut self, owner: u32) {
        for band in &mut self.bands {
            band.members.retain(|id| *id != owner);
            band.asked.retain(|id| *id != owner);
        }
    }

    /// The leader's band is no more; returns whether there was one.
    pub fn dissolve(&mut self, leader: u32) -> bool {
        let before = self.bands.len();
        self.bands.retain(|band| band.leader != leader);
        self.bands.len() < before
    }

    /// Those who go along with this leader, by name.
    pub fn members(&self, leader: u32) -> Vec<(u32, String)> {
        let members = self.led_by(leader).map_or(&[][..], |band| &band.members);
        members.iter().filter_map(|id| Some((*id, self.mates.get(id)?.0.name.clone()))).collect()
    }

    /// Where a leader takes its band to hunt; `None` when they are on the way home.
    pub fn heads_for(&mut self, leader: u32, ground: Option<usize>) {
        if let Some(band) = self.bands.iter_mut().find(|band| band.leader == leader) {
            band.ground = ground;
        }
    }

    /// What this bot is out for if it goes along with somebody: the hunting ground, and
    /// how many they are.
    pub fn goes_with(&self, owner: u32) -> Option<(Option<usize>, usize)> {
        let band = self.bands.iter().find(|band| band.members.contains(&owner))?;
        let with_us = band.members.iter().filter(|id| self.mate(**id).is_some());
        Some((band.ground, 1 + with_us.count()))
    }

    /// How many hunt where this one goes: those who go along with it, and itself.
    pub fn heads(&self, leader: u32) -> usize {
        let members = self.led_by(leader).map_or(&[][..], |band| &band.members);
        1 + members.iter().filter(|id| self.mate(**id).is_some()).count()
    }

    /// The hunter that a leader's plans are made for: whoever is bitten may be the
    /// weakest of them, and the least brave has a say; but they strike together.
    pub fn together(&self, leader: u32, mut hunter: Hunter) -> Hunter {
        hunter.supported = self.supported(leader);
        let members = self.led_by(leader).map_or(&[][..], |band| &band.members);
        let mut strike = hunting::cut(hunter.max_health);
        for mate in members.iter().filter_map(|id| self.mate(*id)) {
            hunter.max_health = hunter.max_health.min(mate.max_health);
            hunter.brave = hunter.brave.min(mate.brave);
            hunter.level = hunter.level.min(mate.level);
            hunter.party += 1;
            hunter.hunt_cut += mate.hunt_cut;
            strike += hunting::cut(mate.max_health);
        }
        if !members.is_empty() {
            hunter.helped_by = strike - hunting::cut(hunter.max_health);
            hunter.daring = false;
        }
        hunter
    }

    /// Where those who come along with this leader would rather not go.
    pub fn shunned_by_the_others(&self, leader: u32) -> Vec<(Position, u64)> {
        self.led(leader).flat_map(|mate| mate.shuns.iter().copied()).collect()
    }

    pub fn the_others_ran_from(&self, leader: u32) -> Vec<Position> {
        self.led(leader).flat_map(|mate| mate.ran_from.iter().copied()).collect()
    }

    fn led(&self, leader: u32) -> impl Iterator<Item = &Mate> {
        let members = self.led_by(leader).map_or(&[][..], |band| &band.members);
        members.iter().filter_map(|id| self.mate(*id))
    }

    fn supported(&self, owner: u32) -> bool {
        let Some(band) = self.band_of(owner) else { return false };
        let ready = |id| self.mate(id).filter(|m| !m.exhausted);
        !band.gathering
            && ready(band.leader).is_some_and(|m| m.in_front)
            && band.members.iter().any(|id| ready(*id).is_some_and(|m| m.healer))
    }

    /// A monster this bot was fighting fell here: whether its body is for this bot.
    /// In a band they take turns; what is another's is kept for that one, with the number
    /// of bodies that lay there already.
    pub fn mine(&mut self, owner: u32, monster: u32, at: Position, below: usize) -> bool {
        let Some(band) = self.of(owner).filter(|band| !band.members.is_empty()) else { return true };
        band.turns.retain(|(.., since)| since.elapsed() < TURN_HOLDS);
        if band.turns.iter().any(|(id, ..)| *id == monster) {
            return false;
        }
        let whose = match band.next % (band.members.len() + 1) {
            0 => band.leader,
            n => band.members[n - 1],
        };
        band.next += 1;
        band.turns.push((monster, whose, Instant::now()));
        if whose != owner {
            band.kept.push((whose, at, below));
        }
        whose == owner
    }

    /// The bodies that were kept for this bot: where, and how many lay there already.
    pub fn kept_for(&mut self, owner: u32) -> Vec<(Position, usize)> {
        let Some(band) = self.of(owner) else { return Vec::new() };
        let (mine, others) = band.kept.drain(..).partition(|(whose, ..)| *whose == owner);
        band.kept = others;
        let mine: Vec<(u32, Position, usize)> = mine;
        mine.into_iter().map(|(_, at, below)| (at, below)).collect()
    }
}

/// Whom to ask along, out of those who could: nobody asks those they do not like,
/// and regular partners are asked before friends, friends before the others.
fn in_order_of_asking(mut willing: Vec<(u32, Mate)>, stands: impl Fn(&str) -> (f64, Tie)) -> Vec<(u32, Mate)> {
    willing.retain(|(_, mate)| {
        let (score, tie) = stands(&mate.name);
        score >= 0.0 && !tie.grudge()
    });
    // Among equals the nearest stays first.
    willing.sort_by_key(|(_, mate)| match stands(&mate.name).1 {
        Tie::Partner => 0,
        Tie::Friend => 1,
        _ => 2,
    });
    willing
}

/// Where a leader is with getting its band together.
#[derive(Debug, Default)]
pub struct Gathering {
    /// Where to meet and when to stop looking for company.
    looking: Option<(Position, f64)>,
    since: Option<f64>,
    invited: Vec<(u32, f64)>,
}

impl Gathering {
    fn invite(
        &mut self,
        members: &[(u32, String)],
        world: &World,
        walking: bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> usize {
        let Some(here) = world.pos else { return 0 };
        let near = |at: Position| at.z == here.z && at.distance(here) <= MEET_TILES;
        let mut joined = 0;
        for (id, name) in members {
            let Some(them) = company::by_name(world, name) else { continue };
            if company::in_a_party(them.party_shield) {
                joined += 1;
                continue;
            }
            let lately = self.invited.iter().any(|(who, at)| who == id && now - at < INVITE_AGAIN_SECONDS);
            if near(them.pos) && !walking && !lately {
                if them.party_shield != PartyMark::Invited {
                    out.push(Deed::PartyInvite(them.id));
                }
                self.invited.retain(|(who, _)| who != id);
                self.invited.push((*id, now));
            }
        }
        joined
    }

    /// The searcher stays where it asked. A depot would be too near safety.
    pub(super) fn assembled(
        &mut self,
        bands: &mut Bands,
        owner: u32,
        world: &World,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Result<bool, Reason> {
        let members = bands.members(owner);
        let time_left = self.since.is_some_and(|at| now - at < ANSWER_SECONDS);
        if time_left {
            let waiting = bands.led_by(owner).is_some_and(|b| !b.asked.is_empty());
            let joined = self.invite(&members, world, false, now, out);
            if waiting || joined < members.len() {
                return Ok(false);
            }
        }
        // The two sides can hear about their own shields first, or last.
        let agrees = |id, joined| {
            bands.company.get(&id).is_some_and(|c| {
                c.in_party == Some(joined) && c.may_hunt() && (!joined || id == owner || c.with_leader == Some(owner))
            })
        };
        let mut party = false;
        let clear = members.iter().all(|(id, name)| {
            let joined = company::by_name(world, name).is_some_and(|c| company::in_a_party(c.party_shield));
            party |= joined;
            agrees(*id, joined)
        });
        if !clear || !agrees(owner, party) {
            return if time_left { Ok(false) } else { Err(skull_hunt::IN_GROUP) };
        }
        bands.depart(owner, world, &members);
        Ok(true)
    }

    pub fn under_way(&self) -> bool {
        self.looking.is_some() || self.since.is_some()
    }
}

/// The step that gets a band together before a hunt. It always ends well: with
/// nobody to go with, the bot goes alone.
pub fn gather(state: &mut Gathering, minutes: f64, ctx: &mut Ctx) -> Status {
    // On the way already, or on the way back.
    if ctx.trip.is_some() || *ctx.trip_over {
        return Status::Success;
    }
    let Some(here) = ctx.world.pos else { return Status::Success };
    let Some(lines) = ctx.company.tongues.first().filter(|_| ctx.company.band_most > 1) else {
        return Status::Success;
    };
    let Some(since) = state.since else {
        let meet = if let Some((meet, until)) = state.looking {
            if ctx.now >= until || ctx.mover.no_way_to(meet) {
                state.looking = None;
                ctx.mover.stop();
                return Status::Success;
            }
            meet
        } else {
            let depots = ctx.knowledge.places_of(PlaceKind::Depot, here);
            let Some(depot) = depots.first() else { return Status::Success };
            depot.center
        };
        // Somebody was quicker and asks this bot along: it hears them out.
        if ctx.bands.borrow().question(ctx.owner).is_some() {
            state.looking.get_or_insert((meet, ctx.now + LOOK_FOR_SECONDS));
            ctx.activity = format!("{} > somebody has a question", ctx.trail.join(" > "));
            return Status::Running;
        }
        let willing = ctx.bands.borrow().willing(ctx.owner);
        let mut willing = in_order_of_asking(willing, |name| {
            let standing = ctx.people.standing(name);
            (standing.score, standing.tie)
        });
        willing.truncate(ctx.company.band_most.saturating_sub(1));
        // A line the voice could not queue will never get an answer.
        willing.retain(|(_, mate)| company::say(&lines.ask, &mate.name, true, ctx.voice, ctx.rng, ctx.now));
        if willing.is_empty() {
            if state.looking.is_none() {
                if here.distance(meet) > ASK_TILES {
                    return Status::Success;
                }
                state.looking = Some((meet, ctx.now + LOOK_FOR_SECONDS));
                ctx.mover.go(meet, 2, ctx.now);
            }
            ctx.activity = format!("{} > looking for company", ctx.trail.join(" > "));
            return Status::Running;
        }
        let called = |mate: &Mate| match ctx.people.tie(&mate.name) {
            tie if tie.good() => format!("{} ({})", mate.name, tie.in_words()),
            _ => mate.name.clone(),
        };
        let names: Vec<String> = willing.iter().map(|(_, mate)| called(mate)).collect();
        ctx.people.tell(format!("asks along: {}", names.join(", ")), ctx.now);
        ctx.bands.borrow_mut().begin(ctx.owner, meet, willing.iter().map(|(id, _)| *id).collect());
        state.looking = None;
        ctx.mover.go(meet, 2, ctx.now);
        state.since = Some(ctx.now);
        return Status::Running;
    };
    let (members, waiting, stranded) = {
        let bands = ctx.bands.borrow();
        let band = bands.led_by(ctx.owner);
        let waiting = band.is_some_and(|band| !band.asked.is_empty());
        let stranded = band.is_some_and(|band| ctx.mover.no_way_to(band.meet));
        (bands.members(ctx.owner), waiting, stranded)
    };
    // No answer is an answer too, after a while.
    let waiting = waiting && ctx.now - since < ANSWER_SECONDS;
    let near = |at: Position| at.z == here.z && at.distance(here) <= MEET_TILES;
    let seen = members.iter().filter_map(|(_, name)| company::by_name(ctx.world, name));
    let nearby = seen.filter(|them| near(them.pos)).count();
    if stranded && nearby == 0 {
        ctx.voice.cancel_queued();
        for (_, name) in &members {
            company::say(&lines.no_way, name, true, ctx.voice, ctx.rng, ctx.now);
        }
        ctx.bands.borrow_mut().dissolve(ctx.owner);
        ctx.people.tell("cannot reach the meeting", ctx.now);
        *state = Gathering::default();
        return Status::Success;
    }
    if !waiting && nearby > 0 && nearby == members.len() {
        ctx.mover.stop();
    }
    let walking = *ctx.mover.state() == MoveState::Moving;
    let joined = state.invite(&members, ctx.world, walking, ctx.now, ctx.out);
    let complete = !waiting && joined == members.len();
    if !complete && ctx.now - since < minutes * 60.0 {
        ctx.activity =
            format!("{} > waiting for {} of {}", ctx.trail.join(" > "), members.len() - joined, members.len());
        return Status::Running;
    }
    state.since = None;
    state.invited.clear();
    let with = ctx.bands.borrow_mut().depart(ctx.owner, ctx.world, &members);
    if with.is_empty() {
        ctx.people.tell("goes hunting alone after all", ctx.now);
        return Status::Success;
    }
    ctx.out.push(Deed::PartySharedExperience(true));
    ctx.acted = true;
    ctx.people.tell_for_good(format!("sets out with {}", with.join(", ")), ctx.now);
    Status::Success
}

/// The step that ends a hunt together: home to where they met, and goodbye.
pub fn part(started: &mut bool, ctx: &mut Ctx) -> Status {
    let meet = ctx.bands.borrow().led_by(ctx.owner).map(|band| band.meet);
    let Some(meet) = meet else { return Status::Success };
    if !std::mem::replace(started, true) {
        ctx.mover.go(meet, 3, ctx.now);
    }
    if *ctx.mover.state() == MoveState::Moving {
        return Status::Running;
    }
    *started = false;
    ctx.bands.borrow_mut().dissolve(ctx.owner);
    ctx.people.tell("is home with the others, who go their own ways", ctx.now);
    Status::Success
}

/// What the leader last saw of one companion.
#[derive(Debug, Default)]
struct Companion {
    last: Option<Position>,
    behind_since: Option<f64>,
    /// Not to be gone back for before this.
    fetch_from: f64,
}

#[derive(Debug)]
struct Fetch {
    who: u32,
    at: Position,
    onward: Option<(Position, u32)>,
}

/// A leader waits for those behind and goes back once for somebody it lost.
#[derive(Debug, Default)]
pub struct LookingBack {
    companions: HashMap<u32, Companion>,
    fetching: Option<Fetch>,
}

/// Leave room on the screen for a step already under way.
pub(super) const BEHIND_TILES: u32 = 4;
/// Give them a moment to come through a door or up the stairs.
const GO_BACK_AFTER: f64 = 2.0;
/// Something else took the legs on the way back: then not before this.
const GO_BACK_AGAIN_AFTER: f64 = 10.0;
/// This long the others are waited for.
const WAIT_FOR_SECONDS: f64 = 60.0;

impl LookingBack {
    pub(super) fn wait_for_fight(&mut self) {
        for companion in self.companions.values_mut() {
            companion.behind_since = None;
        }
    }

    pub fn waiting(&self) -> bool {
        self.companions.values().any(|c| c.behind_since.is_some())
    }

    /// Keep track even in a fight. Only a leader free to wait lends its mover.
    pub fn tick(
        &mut self,
        bands: &mut Bands,
        owner: u32,
        world: &crate::world::World,
        mut mover: Option<&mut Mover>,
        now: f64,
    ) -> Vec<String> {
        let mut lost = Vec::new();
        let members = bands.members(owner);
        // In a fight an archer keeps its distance and is not behind.
        let near = if mover.is_some() { BEHIND_TILES } else { company::FIGHT_TILES };
        self.companions.retain(|id, _| members.iter().any(|(member, _)| member == id));
        for (id, name) in members {
            let companion = self.companions.entry(id).or_default();
            let seen = company::by_name(world, &name);
            if let Some(them) = seen {
                companion.last = Some(them.pos);
                if world.pos.is_some_and(|me| me.z == them.pos.z && me.distance(them.pos) <= near) {
                    companion.behind_since = None;
                    companion.fetch_from = 0.0;
                    continue;
                }
            }
            let behind_for = now - *companion.behind_since.get_or_insert(now);
            if behind_for > WAIT_FOR_SECONDS {
                self.companions.remove(&id);
                bands.leave(id);
                lost.push(name);
            } else if seen.is_none()
                && behind_for >= GO_BACK_AFTER
                && now >= companion.fetch_from
                && self.fetching.is_none()
            {
                // Never go back down the stairs after somebody coming up.
                let last = companion.last.filter(|at| world.pos.is_some_and(|here| here.z == at.z));
                if let (Some(at), Some(walk)) = (last, mover.as_deref_mut()) {
                    self.fetching = Some(Fetch { who: id, at, onward: walk.errand() });
                    walk.go(at, 1, now);
                }
            }
        }
        if let Some(mover) = mover.filter(|_| self.waiting() && self.fetching.is_none()) {
            mover.pause(now + 0.5);
        }
        lost
    }

    /// Resume the original walk before the plan sees the end of the detour.
    pub fn resume(&mut self, mover: &mut Mover, now: f64) {
        let Some(fetch) = &self.fetching else { return };
        let walking = mover.goal() == Some(fetch.at);
        if walking && self.companions.get(&fetch.who).is_some_and(|c| c.behind_since.is_some()) {
            return;
        }
        // Once is enough, but not if a fight took the legs on the way.
        let over = matches!(mover.state(), MoveState::Arrived(at) if *at == fetch.at) || mover.no_way_to(fetch.at);
        if let Some(companion) = self.companions.get_mut(&fetch.who) {
            companion.fetch_from = if over { f64::INFINITY } else { now + GO_BACK_AGAIN_AFTER };
        }
        if walking || over {
            if let Some((to, near)) = fetch.onward {
                mover.go(to, near, now);
            } else {
                mover.stop();
            }
        }
        self.fetching = None;
    }
}

impl Brain {
    pub(super) fn ask_to_search(
        &mut self,
        people: &People,
        here: Position,
        name: &str,
        level: f64,
        now: f64,
    ) -> Option<Gathering> {
        let owner = self.shared.owner;
        let bands = self.shared.bands.borrow();
        let rules = &self.behavior.hunts;
        if bands.question(owner).is_some() || !self.voice.is_idle() {
            return None;
        }
        let k = &self.shared.knowledge;
        let online = self.shared.online.borrow();
        let fits = |(id, m): &(u32, Mate)| {
            let Some(report) = bands.company.get(id) else { return false };
            report.free_to_search
                && report.may_hunt()
                && report.in_party == Some(false)
                && !report.gives_way
                && !bands.skull_hunts.busy(*id)
                && online.contains(&m.name.to_lowercase())
                && m.at.z == here.z
                && k.city_index(m.at) == k.city_index(here)
                && k.region(m.at) == k.region(here)
                && f64::from(m.level) >= rules.joins_from * level
                && level >= f64::from(m.level) * rules.weakest
                && people.tie(&m.name).good()
                && report.people.upgrade().is_some_and(|other| {
                    other.try_borrow().is_ok_and(|p| p.tie(&self.shared.name).good() && !p.hunted_with_or_friend(name))
                })
        };
        let most = self.behavior.company.band_most.saturating_sub(1).min(2);
        let lines: Vec<_> =
            self.behavior.temperaments.lines.lets_get.iter().map(|l| l.replace("{name}", name)).collect();
        let mut friends: Vec<_> = bands.available(owner, here).into_iter().filter(fits).take(most).collect();
        drop(online);
        drop(bands);
        if friends.is_empty() || !lines.iter().any(|line| self.voice.allowed(line)) {
            return None;
        }
        self.put_the_plan_off(self.mover.errand(), now);
        friends.retain(|(_, m)| company::say(&lines, &m.name, true, &mut self.voice, &mut self.rng, now));
        if friends.is_empty() {
            return None;
        }
        let mut bands = self.shared.bands.borrow_mut();
        bands.begin(owner, here, friends.into_iter().map(|(id, _)| id).collect());
        bands.of(owner)?.against = Some(name.to_lowercase());
        Some(Gathering { since: Some(now), ..Gathering::default() })
    }

    pub(super) fn waiting_for_hunters(&self) -> bool {
        self.hunts_players() && self.shared.bands.borrow().waits_for_hunters(self.shared.owner)
    }

    pub(super) fn can_wait_for_hunters(&self, world: &World, now: f64, hunt: &super::Hunt) -> bool {
        self.gets_out.is_none()
            && self.making_room.is_none()
            && !self.to_shelter
            && !self.giving_way(now)
            && !self.skulls.values().any(|d| matches!(d, super::skulls::Decision::Left { .. }))
            && reflexes::health_share(world) >= HEALTH_TO_GO_ALONG
            && !self.needy
            && !self.wont_mend
            && !self.bare
            && !self.spent
            && !self.unload
            && hunt.stock.kit.armed == pack::Armed::Ready
            && hunt.hunt_share > 0.0
            && !self.trip_over
            && self.band_goal.is_none_or(|goal| self.chooser.current == Some(goal))
            && !self.chooser.current.is_some_and(|cur| self.plans[cur].time_to_go(now))
    }

    pub(super) fn giving_way(&self, now: f64) -> bool {
        self.company.gives_way(now, self.behavior.company.stay_away_minutes)
            || self.company.is_leaving()
            || self.chooser.current.is_some_and(|cur| self.plans[cur].sent_away())
    }

    pub(super) fn see_party(&self, world: &World, frame: Option<&[super::Event]>) {
        let owner = self.shared.owner;
        let mut bands = self.shared.bands.borrow_mut();
        let online = self.shared.online.borrow();
        let leader = bands.band_of(owner).filter(|b| b.against.is_some() && b.leader != owner);
        let with_leader = leader.and_then(|band| {
            let leader = company::by_name(world, &bands.mate(band.leader)?.name)?;
            company::in_a_party(leader.party_shield).then_some(band.leader)
        });
        let company = bands.company.entry(owner).or_default();
        company.with_leader = with_leader;
        if let Some(me) = world.me() {
            let in_party = company::in_a_party(me.party_shield);
            // On reconnect there may be other members beyond our sight.
            company.with_player = in_party && (company.in_party.is_none() || company.with_player);
            company.with_bot &= in_party;
            company.in_party = Some(in_party);
        }
        company.warning = !world.unknown_party.is_empty();
        if let Some(events) = frame {
            if events.iter().any(|e| match e {
                super::Event::Message { class: Notice::Event | Notice::Status, text } => {
                    world.rules.lines.party_ended.contains(&text.as_str())
                }
                _ => false,
            }) {
                company.player_shields.clear();
            }
            for (name, mark) in &world.frame_party {
                if !online.contains(name) {
                    company.see_mark(name.clone(), *mark, false);
                }
            }
        }
        let unmarked = world.me().is_some_and(|me| me.visible && me.party_shield == PartyMark::None);
        for c in world.visible_creatures() {
            if c.id == world.player_id || c.kind != ot_game::CreatureKind::Player {
                continue;
            }
            let both_unmarked = unmarked && c.party_shield == PartyMark::None && !company.player_shields.is_empty();
            if crate::world::our_party(c.party_shield) || !company.invitations.is_empty() || both_unmarked {
                let name = c.name.to_lowercase();
                if both_unmarked {
                    company.player_shields.remove(&name);
                }
                let bot = online.contains(&name);
                company.see_mark(name, c.party_shield, bot);
            }
        }
    }

    /// Tell the band before a goodbye or death too. A warning belongs to the band
    /// even when the witness goes. Friendships are checked afresh at each blow.
    pub(super) fn report_company(&self, now: f64) {
        let owner = self.shared.owner;
        let mut bands = self.shared.bands.borrow_mut();
        let company = bands.company.entry(owner).or_default();
        company.last_hunt.take_if(|(_, until)| (self.clock)() >= *until);
        company.people = Rc::downgrade(&self.shared.people);
        company.companion = self.company.with().map(str::to_lowercase);
        let gives_way = self.giving_way(now);
        company.gives_way = gives_way;
        company.with_player |= self.company.with_player();
        let involved = company.player_involved();
        let with_player = company.with_player;
        let may_hunt = company.may_hunt();
        let Bands { bands, skull_hunts, company, .. } = &mut *bands;
        let mut band = bands.iter_mut().find(|b| b.includes(owner));
        if let Some(band) = band.as_mut() {
            band.with_player |= involved;
            // The party can outlast the band. Keep the warning until the shield goes.
            if with_player {
                for id in std::iter::once(&band.leader).chain(&band.members) {
                    if let Some(other) = company.get_mut(id).filter(|c| c.in_party == Some(true)) {
                        other.with_player = true;
                    }
                }
            }
        }
        let together = |id| id == owner || band.as_ref().is_some_and(|b| b.includes(id));
        skull_hunts.warn(together, |name| {
            let gathering = band.as_ref().is_some_and(|b| b.gathering && b.goes_for(name));
            if !may_hunt && (involved || !gathering) {
                return Some(skull_hunt::IN_GROUP);
            }
            if self.shared.people.borrow().hunted_with_or_friend(name) {
                return Some(skull_hunt::FRIEND);
            }
            gives_way.then_some(skull_hunt::GIVING_WAY)
        });
    }

    /// One it hunts with, or a friend.
    pub(super) fn goes_along_with(&self, name: &str) -> bool {
        self.hunts_beside(name) || self.shared.people.borrow().tie(name).good()
    }

    pub(super) fn hunts_beside(&self, name: &str) -> bool {
        self.company.with().is_some_and(|with| with.eq_ignore_ascii_case(name))
            || self.shared.bands.borrow().hunts_beside(self.shared.owner, name)
    }

    /// Lets the other bots know how things stand, so that they can ask it along.
    pub(super) fn tell_the_others(
        &mut self,
        world: &World,
        kit: &pack::Kit,
        wants_hunts: bool,
        hunt_cut: f64,
        now: f64,
    ) {
        let Some(at) = world.pos else { return };
        let owner = self.shared.owner;
        let busy = self.company.with().is_some()
            || self.trip.is_some()
            || self.trip_over
            || self.plan_fights
            || self.alarmed
            || self.at_a_counter
            || self.making_room.is_some()
            || self.shared.bands.borrow().leads(owner);
        // Just arrived, it has not yet looked at what it has on it.
        let settled = self.in_the_game_since.is_some_and(|since| now - since >= SETTLE_IN_SECONDS + EVALUATE_EVERY);
        let fit = settled
            && wants_hunts
            && kit.armed == pack::Armed::Ready
            && self.pack.throws_left(world).is_none_or(|left| left >= THROWS_TO_LEAD)
            && !self.spent
            && !self.gathers_mana
            && !self.needy
            && !self.unload
            && self.can_hunt
            && reflexes::health_share(world) >= HEALTH_TO_GO_ALONG;
        let weapon = self.pack.fights_with(world);
        let in_front = weapon == Some(ot_data::items::WeaponKind::Melee);
        let defs = &self.behavior.reflexes;
        let knowledge = &self.shared.knowledge;
        let vocation = self.pack.vocation();
        let stats = &world.stats;
        let healer = defs.heal.is_some()
            && knowledge.healing_others.iter().any(|s| {
                s.castable_by(vocation, u32::from(stats.level))
                    && s.magic_level <= u32::from(stats.magic_level)
                    && s.mana <= stats.max_mana
            });
        let dry = healer && self.reflexes.friend_spell(world, knowledge, vocation, None, now).is_none();
        let empty = dry || self.reflexes.has_nothing_left(defs, world, vocation, self.pack.at_hand(world));
        let out = kit.armed == pack::Armed::Empty
            || (empty && !self.reflexes.has_mana_potion(defs, world, vocation, self.pack.at_hand(world), now));
        self.out_since = out.then(|| self.out_since.unwrap_or(now));
        let exhausted = self.out_since.is_some_and(|since| now - since >= 45.0);
        let bitten_by = if !in_front && self.shared.bands.borrow().follows(owner) {
            self.reflexes
                .monsters_attacking(defs, world, now)
                .into_iter()
                .filter(|id| self.reflexes.struck_lately(*id, defs, now) && world.creatures[id].pos.distance(at) <= 2)
                .collect()
        } else {
            Vec::new()
        };
        let (level, brave, today) = (u32::from(stats.level), self.personality.brave, crate::wardrobe::today());
        let shuns = self.behavior.hunt_memory.map_or_else(Vec::new, |def| {
            let people = self.shared.people.borrow();
            let shuns = |h| hunting::still_avoids(h, def, level, brave, today);
            people.grounds().iter().filter_map(|(at, h)| Some((*at, shuns(h)?))).collect()
        });
        let mate = Mate {
            name: self.shared.name.clone(),
            in_front,
            mage: !in_front && world.rules.characters.fights_with(vocation) == Some(ot_game::rules::FightsWith::Wand),
            healer,
            exhausted,
            bitten_by,
            level: u32::from(world.stats.level),
            max_health: world.stats.max_health,
            hunt_cut,
            brave: self.personality.brave,
            shuns,
            ran_from: self.ran_from.iter().filter(|(_, until)| now < *until).map(|(place, _)| *place).collect(),
            at,
            fit,
            idle: !busy,
            still: settled && self.stands_about(world, now),
            short: match &self.behavior.reflexes.heal {
                _ if !settled || busy || self.behavior.relations.gifts.is_none() => gifts::Short::default(),
                heal => {
                    let potions = heal.as_ref().map_or(&[][..], |heal| heal.potions.as_slice());
                    let (knowledge, defs) = (&self.shared.knowledge, &self.behavior.pack);
                    let short = gifts::Short::of(world, knowledge, &self.pack, defs, potions);
                    gifts::Short { in_need: self.wont_mend, ..short }
                }
            },
        };
        let joins = self.tracks_players() && self.behavior.hunts.joins > 0.0;
        let mut bands = self.shared.bands.borrow_mut();
        let asked = joins
            && bands
                .bands
                .iter()
                .any(|b| b.against.is_some() && (b.asked.contains(&owner) || b.members.contains(&owner)));
        let report = bands.company.entry(owner).or_default();
        let armed = kit.armed == pack::Armed::Ready && !self.spent && super::dull::weapon(world).is_some();
        report.joins_from = if asked && armed {
            let around = super::pieces::Surroundings { world, knowledge, claims: &self.shared.claims, owner };
            let (mana, wand) = self.mana_and_wand(world, now);
            let supplies = self.duel_supplies(&around, mana, wand, world.rules.characters.fights_with(vocation), now);
            self.fit_to_hunt(world, supplies, now).then_some(self.behavior.hunts.joins_from)
        } else {
            None
        };
        report.free_to_search = joins
            && !self.locating()
            && !world.dead
            && world.stats.health == world.stats.max_health
            && !world.trading
            && self.journey.is_none()
            && !world.conditions.has(ot_game::Condition::InAFight)
            && !self.reflexes.is_hunted()
            && self.reflexes.target().is_none();
        bands.report(owner, mate);
    }

    /// Leading a band: waits for those behind; and when the plan it was for is
    /// over, however it ended, so is the band.
    pub(super) fn lead(&mut self, world: &World, now: f64) {
        let owner = self.shared.owner;
        if !self.shared.bands.borrow().leads(owner) {
            if self.band_goal.take().is_some() {
                self.looking_back = LookingBack::default();
            }
            return;
        }
        let goal = *self.band_goal.get_or_insert(self.chooser.current.unwrap_or(usize::MAX));
        if self.chooser.current != Some(goal) {
            self.shared.bands.borrow_mut().dissolve(owner);
            return;
        }
        // Before they set out nobody is behind yet.
        if (self.trip.is_none() && !self.trip_over) || self.waiting_for_hunters() {
            return;
        }
        // Clear the doorway or landing first.
        let clear = world.pos.is_some_and(|here| !self.shared.knowledge.is_door_or_landing(here));
        // On a hunt, what lies there from the fight is part of it.
        let loots = self.plan_fights && self.pack.has_bodies_of_its_own();
        let free = self.reflexes.target().is_none() && !loots;
        let mover = (clear && free).then_some(&mut self.mover);
        let lost = self.looking_back.tick(&mut self.shared.bands.borrow_mut(), owner, world, mover, now);
        for name in lost {
            self.notes.push(format!("goes on without {name}").into());
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::brain::tests::{appears, brain, druid, has, healing_spells, RAT};
    use crate::brain::Brain;
    use crate::world::{tests::world, World};
    use std::rc::Rc;

    pub(in crate::brain) fn mate(name: &str, level: u32, in_front: bool, free: bool) -> Mate {
        let at = Position::new(100, 100, 7);
        Mate {
            name: name.into(),
            in_front,
            mage: false,
            healer: false,
            exhausted: false,
            bitten_by: Vec::new(),
            level,
            max_health: level * 10,
            hunt_cut: f64::from(level),
            brave: 0.5,
            shuns: Vec::new(),
            ran_from: Vec::new(),
            at,
            fit: free,
            idle: true,
            still: true,
            short: Short::default(),
        }
    }

    fn names(bands: &Bands, owner: u32) -> Vec<String> {
        bands.willing(owner).into_iter().map(|(_, mate)| mate.name).collect()
    }

    #[test]
    fn a_leader_waits_while_the_other_can_still_see_it() {
        use crate::world::tests::creature;
        let mut world = world();
        let here = world.pos.unwrap();
        let mut bands = Bands::default();
        bands.report(2, mate("B", 50, true, true));
        bands.begin(1, here, vec![2]);
        bands.answer(2, true);
        let mut back = LookingBack::default();
        let id = 0x1000_0002;
        let pos = here.offset(0, 5).unwrap();
        let add = ot_game::Report::TileAdd { pos, stack_pos: 1, thing: creature(id, "B", true, 0) };
        world.apply(add, 0.0, &mut Vec::new());
        let mut mover = Mover::default();
        let ground = here.offset(0, -30).unwrap();
        mover.go(ground, 3, 0.0);
        back.tick(&mut bands, 1, &world, Some(&mut mover), 1.0);
        assert!(mover.pauses(1.0));
        world.creatures.get_mut(&id).unwrap().pos = here.offset(0, 2).unwrap();
        back.tick(&mut bands, 1, &world, Some(&mut mover), 2.0);
        assert!(!mover.pauses(2.0));
        world.creatures.get_mut(&id).unwrap().visible = false;
        back.tick(&mut bands, 1, &world, Some(&mut mover), 3.0);
        assert!(mover.pauses(3.0));
        back.tick(&mut bands, 1, &world, None, 6.0);
        assert_eq!(mover.goal(), Some(ground), "a fight comes first");
        back.tick(&mut bands, 1, &world, Some(&mut mover), 7.0);
        assert_eq!(mover.goal(), here.offset(0, 2), "where it last saw the other");
        mover.arrive_for_tests();
        back.resume(&mut mover, 8.0);
        // A glimpse at the edge of the screen does not start another search.
        let other = world.creatures.get_mut(&id).unwrap();
        (other.visible, other.pos) = (true, pos);
        back.tick(&mut bands, 1, &world, Some(&mut mover), 9.0);
        world.creatures.get_mut(&id).unwrap().visible = false;
        back.tick(&mut bands, 1, &world, Some(&mut mover), 62.0);
        assert!(mover.pauses(62.0));
        assert_eq!(mover.errand(), Some((ground, 3)), "it goes back only once");
        let lost = back.tick(&mut bands, 1, &world, Some(&mut mover), 64.0);
        assert!(!back.waiting() && !bands.follows(2));
        assert_eq!(lost, ["B"]);
    }

    #[test]
    fn a_leader_neither_loses_the_archer_in_a_long_fight_nor_forgets_to_go_back_after_one() {
        use crate::world::tests::creature;
        let mut world = world();
        let here = world.pos.unwrap();
        let mut bands = Bands::default();
        bands.report(2, mate("B", 50, true, true));
        bands.begin(1, here, vec![2]);
        bands.answer(2, true);
        let mut back = LookingBack::default();
        let id = 0x1000_0002;
        let pos = here.offset(0, 6).unwrap();
        let add = ot_game::Report::TileAdd { pos, stack_pos: 1, thing: creature(id, "B", true, 0) };
        world.apply(add, 0.0, &mut Vec::new());
        for now in [1.0, 40.0, 80.0] {
            assert!(back.tick(&mut bands, 1, &world, None, now).is_empty(), "it shoots from there");
        }
        let mut mover = Mover::default();
        let (ground, body) = (here.offset(0, -30).unwrap(), here.offset(3, 0).unwrap());
        mover.go(ground, 3, 80.0);
        world.creatures.get_mut(&id).unwrap().visible = false;
        back.tick(&mut bands, 1, &world, Some(&mut mover), 81.0);
        back.tick(&mut bands, 1, &world, Some(&mut mover), 84.0);
        assert_eq!(mover.goal(), Some(pos));
        // A fight, or what it left behind, takes the legs before it gets there.
        mover.go(body, 1, 85.0);
        back.resume(&mut mover, 85.0);
        back.tick(&mut bands, 1, &world, Some(&mut mover), 85.1);
        assert_eq!(mover.goal(), Some(body), "nobody is pulled back and forth");
        back.tick(&mut bands, 1, &world, Some(&mut mover), 96.0);
        assert_eq!(mover.goal(), Some(pos), "and then it goes back all the same");
    }

    #[test]
    fn the_leader_clears_the_door_before_waiting() {
        let mut brain = brain("[plan.main]\nsteps = [{ wait = [300, 300] }]");
        let mut world = world();
        let here = world.pos.unwrap();
        brain.shared.knowledge = Rc::new(crate::knowledge::tests::knowledge(&["D...."]));
        brain.chooser.current = Some(0);
        brain.trip = Some(0);
        let mut bands = brain.shared.bands.borrow_mut();
        bands.report(2, mate("B", 50, true, true));
        bands.begin(brain.shared.owner, here, vec![2]);
        bands.answer(2, true);
        drop(bands);
        brain.lead(&world, 1.0);
        assert!(!brain.mover.pauses(1.0));
        world.pos = here.offset(1, 0);
        brain.lead(&world, 1.2);
        assert!(brain.mover.pauses(1.2));
        // Only for what it is about to loot does it not wait.
        for (now, hunts, own, waits) in [(3.0, false, true, true), (5.0, true, false, true), (7.0, true, true, false)] {
            brain.plan_fights = hunts;
            brain.pack = crate::brain::pack::Pack::default().with_a_body(here, own);
            brain.lead(&world, now);
            assert_eq!(brain.mover.pauses(now), waits, "hunts {hunts}, its own {own}");
        }
    }

    fn invited(world: &World, meet: Position) -> Brain {
        let mut brain = brain("[plan.main]\nsteps = [{ wait = [300, 300] }]");
        let owner = brain.shared.owner;
        let defs = &mut Rc::make_mut(&mut brain.behavior).company;
        defs.sociable = (1.0, 1.0);
        defs.tongues.push(company::Tongue { no_way: vec!["no way".into()], ..Default::default() });
        brain.shared.bands.borrow_mut().report(1, mate("A", 50, true, true));
        brain.shared.bands.borrow_mut().begin(1, meet, vec![owner]);
        let ask = crate::world::Event::Heard {
            speaker: "A".into(),
            class: ot_game::Voice::Private,
            text: "hunt together?".into(),
            pos: None,
            channel: None,
        };
        brain.on_events(world, &[ask], 0.0);
        brain
    }

    #[test]
    fn a_follower_stays_with_its_share_until_it_has_tried_to_open_it() {
        use crate::world::tests::DEAD_RAT;
        use ot_game::{Item, Report, Thing};

        let (mut world, _) = hunting::tests::scene(&[(0x1000_0002, "A", 104, 100, 100)]);
        let here = world.pos.unwrap();
        let leader = Position::new(104, 100, 7);
        let body = Position::new(99, 100, 7);
        let mut brain = invited(&world, here);
        Rc::make_mut(&mut brain.behavior).pack.loot =
            Some(pack::Loot { take: vec![], free_ounces: 0, food: 0, worth: None, keep: vec![] });
        brain.tick(&world, 3.0, &mut Vec::new());
        assert_eq!(brain.mover.goal(), Some(leader));

        // The leader saw both fall. The second is ours, but our hands are still busy.
        let mut bands = brain.shared.bands.borrow_mut();
        bands.set_out(1);
        assert!(bands.mine(1, RAT, leader, 0));
        assert!(!bands.mine(1, RAT + 1, body, 0));
        drop(bands);
        let add = Report::TileAdd { pos: body, stack_pos: 1, thing: Thing::Item(Item::new(DEAD_RAT)) };
        world.apply(add, 3.1, &mut Vec::new());
        brain.pack.asks(3.1, &mut brain.rng);
        let mut out = Vec::new();
        brain.tick(&world, 3.1, &mut out);
        assert_eq!(brain.mover.goal(), None, "it stops following four tiles away");

        // One step was already on its way. Three tiles from the leader, the walk
        // back to the body must last more than two ticks without being restarted.
        world.pos = here.offset(1, 0);
        for now in [3.2, 3.3, 3.4] {
            brain.tick(&world, now, &mut out);
            assert_eq!(brain.mover.goal(), Some(body));
        }
        world.pos = Some(here);
        brain.tick(&world, 3.5, &mut out);
        assert_eq!(brain.mover.goal(), None);
        assert!(!brain.pack.hands_free(3.5));
        brain.tick(&world, 5.2, &mut out);
        assert!(out.iter().any(|d| matches!(d, Deed::UseItem { item_id: DEAD_RAT, .. })));

        // No answer. It gives up on this body and catches up.
        brain.tick(&world, 7.3, &mut out);
        assert!(!brain.pack.has_bodies());
        brain.tick(&world, 7.4, &mut out);
        assert_eq!(brain.mover.goal(), Some(leader));
    }

    #[test]
    fn the_archer_waits_a_moment_for_the_knight_but_not_for_another_archer() {
        use crate::world::tests::{ARROW, BOW};
        use ot_game::{Item, Slot};
        for (knight, spells) in [(true, true), (true, false), (false, true)] {
            let (mut world, mut knowledge) =
                hunting::tests::scene(&[(0x1000_0002, "A", 101, 100, 100), (RAT, "Rat", 105, 100, 80)]);
            has(&mut world, 200, 100);
            world.inventory[Slot::LeftHand] = Some(Item::new(BOW));
            world.inventory[Slot::Belt] = Some(Item { id: ARROW, subtype: Some(50) });
            let mut brain = invited(&world, world.pos.unwrap());
            if spells {
                knowledge.learn_spells(&healing_spells());
            } else {
                let mut hidden = ot_data::Spells::default();
                let mut spell = healing_spells().iter().find(|s| s.heals_a_friend()).unwrap().clone();
                spell.words = "###123".into();
                hidden.add(spell);
                knowledge.learn_spells(&hidden);
                assert!(knowledge.healing_others.is_empty());
            }
            brain.shared.knowledge = Rc::new(knowledge);
            brain.shared.vocation = "paladin".into();
            brain.reflexes.pace = Default::default();
            brain.tick(&world, 3.0, &mut Vec::new());
            brain.shared.bands.borrow_mut().report(1, mate("A", 50, knight, true));
            brain.shared.bands.borrow_mut().set_out(1);
            brain.company.struck("A", "A rat", 4.0);
            brain.tick(&world, 4.0, &mut Vec::new());
            assert_eq!(brain.reflexes.target(), (!knight).then_some(RAT));
            if knight {
                assert_eq!(brain.mover.goal(), None);
            }
            brain.tick(&world, 7.0, &mut Vec::new());
            assert_eq!(brain.reflexes.target(), Some(RAT));
            if knight {
                let at = Position::new(104, 100, 7);
                world.creatures.get_mut(&RAT).unwrap().pos = at;
                brain.tick(&world, 8.0, &mut Vec::new());
                assert_eq!(brain.mover.goal(), None, "it already has a clear shot");
                brain.tick(&world, 14.1, &mut Vec::new());
                assert_eq!(brain.mover.errand(), Some((at, 3)), "six seconds without a scratch");
            }
        }
    }

    #[test]
    fn a_shooter_only_backs_off_from_its_own_threat_and_only_once_in_three_seconds() {
        use crate::world::tests::ROD;
        use crate::world::Event;
        use ot_game::{Item, Slot};
        for (name, other, bites, runs) in [
            ("Sheep", false, false, false),
            ("Sheep", false, false, true),
            ("Rat", true, false, true),
            ("Rat", false, false, false),
            ("Rat", false, true, false),
            ("Rat", false, false, true),
        ] {
            let (mut world, mut knowledge) =
                hunting::tests::scene(&[(0x1000_0002, "A", 101, 100, 100), (RAT, name, 99, 100, 100)]);
            if other {
                appears(&mut world, 0x1000_0010, "Other", Position::new(98, 100, 7));
            }
            knowledge.learn_spells(&healing_spells());
            has(&mut world, 200, 100);
            world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
            let mut brain = invited(&world, world.pos.unwrap());
            brain.shared.knowledge = Rc::new(knowledge);
            brain.reflexes.pace = Default::default();
            brain.tick(&world, 3.0, &mut Vec::new());
            brain.shared.bands.borrow_mut().set_out(1);
            if bites {
                brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 4.0);
            }
            if runs {
                let to = world.creatures[&RAT].pos;
                let from = to.offset(-1, 0).unwrap();
                brain.on_events(&world, &[Event::CreatureMoved { id: RAT, from, to }], 4.0);
            }
            brain.tick(&world, 4.0, &mut Vec::new());
            let retreats = !other && name == "Rat" && (bites || runs);
            assert_eq!(brain.mover.goal().is_some(), retreats, "{name}, other {other}, runs {runs}");
            if bites {
                // Try again from the same tile, with no pending walk holding it back.
                brain.mover = Mover::default();
                brain.tick(&world, 6.9, &mut Vec::new());
                assert_eq!(brain.mover.goal(), None);
                brain.tick(&world, 7.0, &mut Vec::new());
                assert!(brain.mover.goal().is_some());
            }
        }
    }

    #[test]
    fn a_knight_turns_from_its_own_monster_to_the_one_biting_the_mage() {
        let (mut brain, mut world) = crate::brain::tests::among_snakes(false);
        let (first, second) = (RAT, RAT + 1);
        let here = world.pos.unwrap();
        appears(&mut world, first, "Snake", here.offset(1, 0).unwrap());
        appears(&mut world, second, "Snake", here.offset(-2, 0).unwrap());
        appears(&mut world, 0x1000_0010, "Mage", here.offset(-3, 0).unwrap());
        brain.shared.bots.borrow_mut().insert("archer".into());
        brain.shared.bots.borrow_mut().insert("mage".into());
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(first));
        let owner = brain.shared.owner;
        {
            let mut bands = brain.shared.bands.borrow_mut();
            bands.begin(owner, here, vec![2, 3]);
            bands.answer(2, true);
            bands.answer(3, true);
            bands.set_out(owner);
            bands.report(3, mate("Archer", 8, false, true));
            bands.report(2, mate("Mage", 8, false, true));
        }
        brain.tick(&world, 2.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(first));
        assert!(brain.looking_back.waiting());
        let mage = Mate { bitten_by: vec![second], ..mate("Mage", 8, false, true) };
        brain.shared.bands.borrow_mut().report(2, mage);
        brain.tick(&world, 3.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(second), "even while waiting and without a healing spell");
        appears(&mut world, 0x1000_0011, "Archer", here.offset(2, 0).unwrap());
        let archer = Mate { bitten_by: vec![first], ..mate("Archer", 8, false, true) };
        brain.shared.bands.borrow_mut().report(3, archer);
        world.creatures.get_mut(&0x1000_0011).unwrap().health_percent = 40;
        brain.tick(&world, 4.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(second), "the mage is still being bitten");
    }

    #[test]
    fn after_following_upstairs_it_does_not_turn_straight_back() {
        use crate::knowledge::tests::{on, storeys, HOUSE};
        use crate::world::tests::{creature, stand_at};
        let mut world = world();
        let here = on(2, 2, 7);
        stand_at(&mut world, here);
        let pos = on(3, 2, 7);
        let thing = creature(0x1000_0002, "A", true, 0);
        world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        let mut brain = invited(&world, here);
        brain.shared.knowledge = Rc::new(storeys(&HOUSE));
        brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
        brain.tick(&world, 3.0, &mut Vec::new());
        brain.shared.bands.borrow_mut().set_out(1);
        world.apply(ot_game::Report::TileRemove { pos, stack_pos: 1 }, 4.0, &mut Vec::new());
        brain.tick(&world, 4.0, &mut Vec::new());
        let landing = on(4, 1, 6);
        assert_eq!(brain.mover.goal(), Some(landing));
        stand_at(&mut world, landing);
        brain.tick(&world, 5.0, &mut Vec::new());
        assert_eq!(brain.mover.goal(), None);
        assert!(brain.company.with().is_some());
    }

    #[test]
    fn a_follower_that_steps_back_up_goes_down_again_to_its_leader() {
        use crate::knowledge::tests::{on, storeys, HOUSE};
        use crate::world::tests::{creature, stand_at};
        let mut world = world();
        let above = on(4, 1, 6);
        let below = on(4, 3, 7);
        stand_at(&mut world, above);
        let mut brain = invited(&world, below);
        brain.shared.knowledge = Rc::new(storeys(&HOUSE));
        brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
        brain.tick(&world, 3.0, &mut Vec::new());
        brain.shared.bands.borrow_mut().set_out(1);

        let pos = on(5, 2, 7);
        let thing = creature(0x1000_0002, "A", true, 0);
        let leader = ot_game::Report::TileAdd { pos, stack_pos: 1, thing };
        stand_at(&mut world, below);
        brain.on_events(&world, &[crate::world::Event::SelfMoved { from: above, to: below }], 4.0);
        world.apply(leader.clone(), 4.0, &mut Vec::new());
        brain.tick(&world, 4.0, &mut Vec::new());
        assert_eq!(brain.status.activity, "with A: at their side");

        stand_at(&mut world, above);
        let mut out = Vec::new();
        brain.tick(&world, 5.0, &mut out);
        assert_eq!(brain.mover.goal(), Some(pos));
        assert!(out.contains(&Deed::Walk(ot_game::Direction::South)));
        stand_at(&mut world, below);
        world.apply(leader, 6.0, &mut Vec::new());
        brain.tick(&world, 6.0, &mut Vec::new());
        assert_eq!(brain.status.activity, "with A: at their side");
        assert_eq!(brain.mover.goal(), None);
    }

    #[test]
    fn one_that_cannot_reach_the_meeting_says_so_and_lets_the_others_go() {
        use ot_game::deed::Speech;
        let world = world();
        let mut brain = invited(&world, world.pos.unwrap().offset(40, 0).unwrap());
        let owner = brain.shared.owner;
        let mut out = Vec::new();
        brain.tick(&world, 3.0, &mut out);
        assert!(brain.shared.bands.borrow().follows(owner));
        for second in 4..20 {
            brain.tick(&world, f64::from(second), &mut out);
        }
        assert!(out.contains(&Deed::Say(Speech::Private { to: "A".into(), text: "no way".into() })));
        assert!(!brain.shared.bands.borrow().follows(owner));
        assert!(brain.company.with().is_none());
    }

    #[test]
    fn the_leader_invites_the_one_blocking_the_doorway() {
        use crate::world::tests::{creature, CLUB};
        for failed in [false, true] {
            let mut brain = brain("[plan.main]\nsteps = [{ gather = 4 }, { wait = [300, 300] }]");
            let ask = company::Tongue { ask: vec!["hunt together?".into()], ..Default::default() };
            Rc::make_mut(&mut brain.behavior).company.tongues.push(ask);
            brain.shared.knowledge = Rc::new(crate::knowledge::tests::knowledge(&[".o....L"]));
            brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
            let mut world = world();
            world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(CLUB));
            crate::brain::tests::has(&mut world, 200, 100);
            let id = 0x1000_0002;
            let pos = world.pos.unwrap().offset(1, 0).unwrap();
            let thing = creature(id, "B", true, 0);
            world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
            brain.shared.bands.borrow_mut().report(2, mate("B", 8, true, true));
            brain.tick(&world, 1.0, &mut Vec::new());
            brain.can_hunt = true;
            brain.tick(&world, 18.0, &mut Vec::new());
            assert!(brain.shared.bands.borrow_mut().answer(2, true));
            assert_eq!(brain.mover.goal(), world.pos.unwrap().offset(5, 0));
            if failed {
                brain.mover.fail_for_tests(crate::mover::WalkFailure::Doorway);
            }
            brain.last_step = 18.0;
            let mut out = Vec::new();
            brain.tick(&world, 19.0, &mut out);
            assert!(out.contains(&Deed::PartyInvite(id)));
            assert_eq!(brain.mover.goal(), None);
            assert!(!brain.news().iter().any(|line| line == "cannot reach the meeting"));
        }
    }

    #[test]
    fn it_looks_again_for_company_but_goes_alone_after_half_a_minute() {
        let looks = |ready: bool| {
            let plans = "[plan.main]\nsteps = [{ gather = 4 }, { wait = [300, 300] }]";
            let mut brain = brain(plans);
            let ask = company::Tongue { ask: vec!["hunt together?".into()], ..Default::default() };
            Rc::make_mut(&mut brain.behavior).company.tongues.push(ask);
            brain.shared.knowledge = Rc::new(crate::knowledge::tests::knowledge(&["...L", "...."]));
            let mut world = world();
            world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::CLUB));
            crate::brain::tests::has(&mut world, 200, 100);
            brain.shared.bands.borrow_mut().report(2, mate("B", 8, true, true));
            brain.tick(&world, 1.0, &mut Vec::new());
            assert!(brain.status.activity.contains("gather"));
            assert!(brain.shared.bands.borrow().question(2).is_none());
            brain.can_hunt = ready;
            brain.tick(&world, 18.0, &mut Vec::new());
            assert_eq!(brain.shared.bands.borrow().question(2).is_some(), ready);
            brain.tick(&world, 31.0, &mut Vec::new());
            brain.status.activity.contains("gather")
        };
        assert!(looks(true), "it waits for the answer");
        assert!(!looks(false), "nobody was ready");
    }

    #[test]
    fn only_idle_ones_of_a_like_level_are_asked_and_knights_go_in_front() {
        let mut bands = Bands::default();
        bands.report(1, mate("Knight", 60, true, true));
        bands.report(2, mate("Druid", 45, false, true));
        bands.report(3, mate("Busy", 60, false, false));
        bands.report(4, mate("Beginner", 39, false, true));
        assert_eq!(names(&bands, 1), ["Druid"]);
        assert_eq!(names(&bands, 3), Vec::<String>::new(), "one that lacks something asks nobody");
        assert_eq!(names(&bands, 2), ["Beginner"], "a druid does not lead a knight");
    }

    #[test]
    fn partners_are_asked_first_and_rivals_not_at_all() {
        let mates = ["Stranger", "Rival", "Friend", "Partner", "Sore"];
        let willing: Vec<(u32, Mate)> = (1..).zip(mates.map(|name| mate(name, 50, true, true))).collect();
        let asked = in_order_of_asking(willing, |name| match name {
            "Rival" => (-3.0, Tie::Rival),
            "Friend" => (4.0, Tie::Friend),
            "Partner" => (2.0, Tie::Partner),
            "Sore" => (-1.0, Tie::Stranger),
            _ => (0.0, Tie::Stranger),
        });
        assert_eq!(asked.iter().map(|(_, m)| m.name.as_str()).collect::<Vec<_>>(), ["Partner", "Friend", "Stranger"]);
    }

    #[test]
    fn bodies_go_round_and_nobody_gets_one_twice() {
        let mut bands = Bands::default();
        for (id, name) in [(1, "A"), (2, "B"), (3, "C")] {
            bands.report(id, mate(name, 50, true, true));
        }
        let at = Position::new(100, 100, 8);
        assert!(bands.mine(1, 900, at, 0), "alone, everything is its own");
        bands.begin(1, at, vec![2, 3]);
        assert!(bands.answer(2, true) && !bands.answer(3, false));
        assert!(bands.follows(2) && !bands.follows(3) && bands.leads(1));
        // Both fought the first one; it is the leader's.
        assert!(bands.mine(1, 901, at, 0));
        assert!(!bands.mine(2, 901, at, 0));
        // The second is the other's, though the leader saw it fall.
        assert!(!bands.mine(1, 902, at, 1));
        assert_eq!(bands.kept_for(1), []);
        assert_eq!(bands.kept_for(2), [(at, 1)]);
        assert_eq!(bands.kept_for(2), [], "once");
        assert!(bands.dissolve(1) && !bands.follows(2));
    }

    #[test]
    fn only_another_healer_waits_after_a_spell_and_only_above_critical_health() {
        use crate::world::tests::POTION;
        use ot_game::{Item, Slot, Speech};
        let (mut world, mut knowledge) =
            hunting::tests::scene(&[(0x1000_0002, "A", 101, 100, 30), (0x1000_0003, "B", 102, 100, 40)]);
        has(&mut world, 200, 100);
        for id in [0x1000_0002, 0x1000_0003] {
            world.creatures.get_mut(&id).unwrap().party_shield = PartyMark::Member;
        }
        let cast = |name| Deed::Say(Speech::Say(format!("exura sio \"{name}")));
        knowledge.learn_spells(&healing_spells());
        let knowledge = Rc::new(knowledge);
        for (vocation, health, next) in [("druid", 30, "B"), ("druid", 29, "A"), ("paladin", 30, "A")] {
            world.creatures.get_mut(&0x1000_0002).unwrap().health_percent = health;
            let mut first = invited(&world, world.pos.unwrap());
            first.shared.knowledge = Rc::clone(&knowledge);
            first.reflexes.pace = Default::default();
            let bands = Rc::clone(&first.shared.bands);
            let mut second = druid(2, Rc::clone(&bands));
            bands.borrow_mut().of(1).unwrap().asked.push(2);
            bands.borrow_mut().answer(2, true);
            first.tick(&world, 3.0, &mut Vec::new());
            bands.borrow_mut().set_out(1);

            let mut heal = second.behavior.reflexes.heal.clone().unwrap();
            heal.potions.push("health potion".into());
            Rc::make_mut(&mut first.behavior).reflexes.heal = Some(heal);
            first.shared.vocation = vocation.into();
            let potion = vocation == "paladin";
            world.inventory[Slot::Belt] = potion.then_some(Item { id: POTION, subtype: Some(5) });
            let mut out = Vec::new();
            first.tick(&world, 4.0, &mut out);
            if potion {
                assert!(out.iter().any(|d| matches!(d, Deed::UseOnCreature { creature_id: 0x1000_0002, .. })));
            } else {
                assert!(out.contains(&cast("A")));
                out.clear();
                first.tick(&world, 8.0, &mut out);
                assert!(out.contains(&cast("A")), "its own note never delays the next cast");
            }
            out.clear();
            second.tick(&world, 90.0, &mut out); // The bots logged in at different times.
            assert!(out.contains(&cast(next)), "after a {vocation} helped at {health}%");
            if potion {
                assert!(bands.borrow().just_helped(2, 0x1000_0002, Aid::Potion));
            }
            for (_, until) in bands.borrow_mut().of(1).unwrap().aided.values_mut() {
                *until = Instant::now();
            }
            out.clear();
            second.tick(&world, 94.0, &mut out);
            assert!(out.contains(&cast("A")));
        }
    }

    #[test]
    fn support_survives_a_fight_and_the_first_stairs_but_not_running_dry() {
        use crate::world::tests::{stand_at, MANA_POTION, ROD};
        use crate::world::Event;
        use ot_game::{Item, Slot};

        let (mut knight, mut front) = crate::brain::tests::among_snakes(false);
        let mut knowledge = crate::knowledge::tests::with_beginners();
        knowledge.learn_spells(&healing_spells());
        knight.shared.knowledge = Rc::new(knowledge);
        let bands = Rc::clone(&knight.shared.bands);
        let mut mage = druid(2, Rc::clone(&bands));
        let courage = hunting::Courage { timid: 0.7, usual: 1.0, brave: 1.3, crazy: None };
        Rc::make_mut(&mut mage.behavior).courage = Some(courage);
        Rc::make_mut(&mut knight.behavior).courage = Some(courage);
        let leader = knight.shared.owner;
        let here = front.pos.unwrap();
        let mut back = world();
        stand_at(&mut back, Position::new(here.x + 10, here.y, here.z + 1));
        back.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        appears(&mut front, RAT, "Snake", here.offset(1, 0).unwrap());
        let upstairs = back.pos.unwrap().offset(1, 0).unwrap();
        appears(&mut back, RAT + 1, "Snake", upstairs);
        has(&mut back, 200, 100);
        front.stats.level = 30;
        back.stats.level = 30;
        knight.tick(&front, 1.0, &mut Vec::new());
        mage.tick(&back, 1.0, &mut Vec::new());
        assert_eq!(knight.reflexes.target(), Some(RAT));
        bands.borrow_mut().begin(leader, here, vec![2]);
        bands.borrow_mut().answer(2, true);
        bands.borrow_mut().set_out(leader);
        let supported = || bands.borrow().supported(leader);
        assert!(supported());
        let search = mage.can_hunt_known_until;
        front.stats.health = 100;
        back.stats.mana = 60;
        mage.on_events(&back, &[Event::AttackedBy { id: RAT + 1 }], 2.0);
        mage.tick(&back, 2.0, &mut Vec::new());
        knight.tick(&front, 2.0, &mut Vec::new());
        assert_eq!(mage.reflexes.target(), Some(RAT + 1));
        assert!(supported() && bands.borrow().supported(2));
        assert!(knight.can_hunt_at_health.5);
        assert_eq!(mage.can_hunt_known_until, search, "a follower has no new ground to look for");
        let search = knight.can_hunt_known_until;
        front.stats.health = 200;
        knight.tick(&front, 3.0, &mut Vec::new());
        assert_eq!(knight.can_hunt_known_until, search);

        let heal = Rc::make_mut(&mut mage.behavior).reflexes.heal.as_mut().unwrap();
        heal.mana_potions.push("mana potion".into());
        let mut report = |now, mana, potion: bool| {
            back.inventory[Slot::Belt] = potion.then_some(Item::new(MANA_POTION));
            back.stats.mana = mana;
            let kit = mage.pack.kit(&back, &mage.shared.knowledge);
            mage.tell_the_others(&back, &kit, true, 1.0, now);
            supported()
        };
        assert!(report(4.0, 80, false) && report(5.0, 0, false) && report(49.0, 0, false));
        assert!(report(50.0, 0, true) && report(51.0, 79, false) && report(95.0, 79, false));
        assert!(!report(96.0, 79, false), "60 for the friend and 20 in reserve");
        assert!(report(97.0, 80, false));
        mage.on_events(&back, &[Event::Died], 98.0);
        assert!(!supported());
    }

    #[test]
    fn without_a_healing_spell_a_druid_still_leaves_the_band_on_death() {
        let mut world = world();
        has(&mut world, 200, 100);
        let mut mage = druid(2, Default::default());
        mage.shared.knowledge = Default::default();
        mage.tick(&world, 1.0, &mut Vec::new());
        let bands = Rc::clone(&mage.shared.bands);
        assert!(!bands.borrow().mate(2).unwrap().healer);
        bands.borrow_mut().begin(1, world.pos.unwrap(), vec![2]);
        bands.borrow_mut().answer(2, true);
        mage.on_events(&world, &[crate::world::Event::Died], 2.0);
        assert!(!bands.borrow().follows(2));
    }

    #[test]
    fn a_harder_ground_needs_both_the_fighter_and_the_healer() {
        use crate::danger::{Fits, Foe};
        use ot_game::rules::FightsWith;
        let foes = [(Foe { health: 500.0, blows: 45.0, other: 0.0, hardest: 105.0 }, 3)];
        let mut ground = hunting::tests::ground(100, 105, 45.0, 200);
        ground.fits = Fits::of(&foes, crate::profile::rules().fighters);
        let level = ground.fits.level(FightsWith::Melee, 2).unwrap() - 1;
        let courage = hunting::Courage { timid: 0.7, usual: 1.0, brave: 1.3, crazy: None };
        let hunter = Hunter { level, max_health: 350, courage: Some(courage), ..hunting::tests::novice() };
        let mut bands = Bands::default();
        let fighter = mate("A", level, true, true);
        let other = Mate { mage: true, max_health: 350, ..mate("B", level, false, true) };
        bands.report(1, fighter.clone());
        bands.report(2, other.clone());
        bands.begin(1, fighter.at, vec![2]);
        bands.answer(2, true);
        bands.set_out(1);
        let goes = |bands: &Bands| hunting::suits(&ground, &bands.together(1, hunter));
        assert!(!hunting::suits(&ground, &hunter) && !goes(&bands));
        let healer = Mate { healer: true, ..other };
        bands.report(2, healer.clone());
        assert!(goes(&bands));
        assert!(!hunting::suits(&ground, &bands.together(1, Hunter { max_health: 210, ..hunter })));
        assert!(!hunting::suits(&ground, &bands.together(1, Hunter { level: level / 2, ..hunter })));
        assert!(!bands.two_mages(2));
        bands.report(1, Mate { in_front: false, mage: true, ..fighter.clone() });
        assert!(bands.two_mages(1) && bands.two_mages(2));
        assert!(!goes(&bands), "two mages");
        bands.report(1, Mate { fit: false, ..fighter.clone() });
        bands.report(2, Mate { fit: false, ..healer });
        assert!(goes(&bands));
        bands.report(1, Mate { exhausted: true, ..fighter.clone() });
        assert!(!goes(&bands));
        bands.report(1, fighter);
        assert!(goes(&bands));
        bands.gone(2);
        assert!(!goes(&bands), "the same ground is too much now");
    }

    #[test]
    fn plans_are_made_for_the_weakest_but_they_strike_together() {
        let mut bands = Bands::default();
        bands.report(1, mate("A", 60, true, true));
        let shuns = vec![(Position::new(300, 300, 7), 5)];
        bands.report(2, Mate { shuns: shuns.clone(), ..mate("B", 45, false, true) });
        bands.begin(1, Position::new(100, 100, 7), vec![2]);
        assert!(bands.shunned_by_the_others(1).is_empty(), "it has not said yes yet");
        bands.answer(2, true);
        assert_eq!(bands.shunned_by_the_others(1), shuns);
        assert!(bands.shunned_by_the_others(2).is_empty(), "who goes along picks nothing");
        let hunter = Hunter {
            max_health: 600,
            brave: 0.9,
            level: 60,
            hunt_cut: 90.0,
            hits_harder: 2.5,
            ..hunting::tests::novice()
        };
        let both = bands.together(1, hunter);
        assert_eq!((both.max_health, both.brave, both.level, both.party), (450, 0.5, 45, 2));
        assert_eq!((bands.goes_with(1), bands.goes_with(2)), (None, Some((None, 2))));
        bands.heads_for(1, Some(7));
        assert_eq!(bands.goes_with(2), Some((Some(7), 2)), "who goes along knows what for");
        assert!(!bands.together(1, Hunter { daring: true, ..hunter }).daring, "nobody takes others on a crazy trip");
        // 600 and 450 health: 30 and 22.5 a second, of which 22.5 are the weakest's own.
        assert_eq!(both.helped_by, 30.0);
        assert_eq!(both.hunt_damage(), 135.0, "both fighters already include the server's pace");
        assert_eq!(bands.together(2, hunter).helped_by, 0.0, "who goes along plans nothing");
    }
}
