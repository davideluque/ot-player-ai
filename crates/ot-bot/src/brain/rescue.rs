//! Coming to somebody's help: a player near the bot is badly hurt, with a monster
//! at them. Out hunting, those whose temperament it is help anybody; a friend is
//! helped by nearly everybody, and also by a bot that was only standing about in
//! town or on its way somewhere. Somebody the bot holds a grudge against is not.
//!
//! It goes for the monster, never for a player: a fight that a real player has a
//! hand in is left alone altogether, unless the switch for real players is on. And where
//! a real player has asked it to leave, it comes to nobody's help: it goes.

use super::company::spare_potion;
use super::hunting::{self, Hunter};
use super::pace::Sight;
use super::pieces::Surroundings;
use super::reflexes::Reflexes;
use super::temperament::People;
use super::tree;
use crate::api::stories::Topic;
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use ot_game::{CreatureKind, Deed, Place, Position};

/// A rescue that takes longer than this has come to nothing.
const RESCUE_SECONDS: f64 = 60.0;
/// And that monster is left alone for this long.
const LEFT_ALONE_SECONDS: f64 = 60.0;
/// It does not chase what was at them further than this from where it stands.
const CHASE_TILES: u32 = 9;

/// What the bot goes by.
pub struct Eye<'a> {
    pub around: Surroundings<'a>,
    pub hunter: &'a Hunter,
    /// Land it keeps out of.
    pub fears: &'a [(Position, u32)],
    /// Monsters it found no way to, and those it cannot hurt.
    pub given_up: &'a [u32],
    /// How often it helps somebody who is nothing to it; `None`: friends only.
    pub strangers: Option<f64>,
    /// 0 to 1: the sociable see sooner that somebody needs help.
    pub social: f64,
    /// The healing potions it knows how to use, by name, and what it carries.
    pub potions: &'a [super::reflexes::Potion],
    pub pack: &'a super::pack::Pack,
    /// Below this share of their health a friend is given a potion.
    pub heal_below: f64,
    /// Asked to leave, it has so many seconds for a rescue it is in the middle of.
    pub leaves_within: f64,
    pub now: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct Rescue {
    monster: u32,
    name: String,
    since: f64,
    /// When a real player first asked the bot to leave the place, if one has meanwhile.
    asked_away_at: Option<f64>,
}

#[derive(Debug, Default)]
pub struct Rescuer {
    current: Option<Rescue>,
    left_alone: Vec<(u32, f64)>,
    next_potion: f64,
}

impl Rescuer {
    /// Whom it is helping.
    pub fn whom(&self) -> Option<&str> {
        self.current.as_ref().map(|rescue| rescue.name.as_str())
    }

    pub fn forget(&mut self) {
        self.current = None;
    }

    /// A real player has asked the bot to leave. Asking twice gives it no more time.
    pub fn was_asked_away(&mut self, now: f64) {
        if let Some(rescue) = self.current.as_mut() {
            rescue.asked_away_at.get_or_insert(now);
        }
    }

    /// Somebody to help right now: the monster at them, and their name. Friends
    /// go before the others, and among those the nearest.
    fn find(&self, eye: &Eye, people: &mut People, rng: &mut Rng, by_spell: &[u32]) -> Option<(u32, String)> {
        let (world, here) = (eye.around.world, eye.around.world.pos?);
        let mut skip = eye.given_up.to_vec();
        skip.extend(self.left_alone.iter().map(|(id, _)| *id));
        let targets = (skip.as_slice(), by_spell);
        let mut hurt =
            hunting::in_trouble(world, eye.around.knowledge, here, eye.hunter, targets, eye.fears, eye.social);
        hurt.retain(|(_, name)| !people.in_a_feud(name, eye.now));
        let keeps_away = |at: Position| tree::keeps_away_from(&eye.around, at);
        hurt.retain(|(id, _)| !keeps_away(here) && !world.creatures.get(id).is_some_and(|c| keeps_away(c.pos)));
        hurt.sort_by_key(|(_, name)| !people.tie(name).good());
        hurt.into_iter().find(|(_, name)| {
            let chance = match eye.strangers {
                None if !people.tie(name).good() => 0.0,
                strangers => people.helps(name, strangers.unwrap_or(0.0)),
            };
            chance > 0.0 && people.chooses(name, "help", chance, rng, eye.now)
        })
    }

    /// Helps, if there is somebody to help. Returns what it is doing.
    pub fn tick(
        &mut self,
        eye: &Eye,
        people: &mut People,
        reflexes: &mut Reflexes,
        mover: &mut Mover,
        rng: &mut Rng,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let (world, knowledge, now) = (eye.around.world, eye.around.knowledge, eye.now);
        let here = world.pos?;
        self.left_alone.retain(|(_, until)| *until > now);
        let too_long = |rescue: &Rescue| {
            now - rescue.since > RESCUE_SECONDS
                || rescue.asked_away_at.is_some_and(|asked| now - asked > eye.leaves_within)
        };
        if self.current.as_ref().is_some_and(too_long) {
            let rescue = self.current.take()?;
            self.left_alone.push((rescue.monster, now + LEFT_ALONE_SECONDS));
        }
        let worth_it = |rescue: &Rescue| {
            let foe = world.creatures.get(&rescue.monster).filter(|c| c.visible && c.health_percent > 0);
            foe.is_some_and(|c| {
                let near = c.pos.z == here.z && c.pos.distance(here) <= CHASE_TILES;
                let of_use = !eye.given_up.contains(&c.id);
                // Nor does it run after one to where it was asked to leave before.
                let may_be_there = rescue.asked_away_at.is_some() || !tree::keeps_away_from(&eye.around, c.pos);
                let open = may_be_there && !hunting::feared(eye.fears, c.pos);
                near && of_use && open && !people.in_a_feud(&rescue.name, now)
            })
        };
        if !self.current.as_ref().is_some_and(worth_it) {
            let found = self.find(eye, people, rng, &reflexes.dull.by_spell);
            self.current = found.map(|(monster, name)| Rescue { monster, name, since: now, asked_away_at: None });
            if let Some(name) = self.whom() {
                people.tell_for_good(Topic::Help.story(format!("helps {name}")), now);
            }
        }
        let Rescue { monster, name, .. } = self.current.clone()?;
        let at = world.creatures.get(&monster)?.pos;
        if knowledge.is_safe(here) {
            // From where nobody can be attacked nobody can attack: out of there first.
            if mover.goal().is_none_or(|goal| goal.distance(at) > 1) || *mover.state() != MoveState::Moving {
                mover.hurry();
                mover.go(at, 1, now);
            }
            return Some(format!("running to help {name}"));
        }
        let what = reflexes.engage(monster, &eye.around, mover, now, out)?;
        Some(format!("helping {name}: {what}"))
    }

    /// A potion for a friend right beside the bot who needs it more: that takes a
    /// free hand and no steps.
    pub fn heal(
        &mut self,
        eye: &Eye,
        people: &mut People,
        reflexes: &mut Reflexes,
        is_bot: &dyn Fn(&str) -> bool,
        out: &mut Vec<Deed>,
    ) {
        let (world, now) = (eye.around.world, eye.now);
        let roles = !eye.around.knowledge.healing_others.is_empty();
        let Some(here) = world.pos.filter(|_| now >= self.next_potion) else { return };
        let monsters = || world.visible_creatures().filter(|c| c.kind == CreatureKind::Monster && c.health_percent > 0);
        let friend = world.visible_creatures().find(|c| {
            let near = |at: Position| at.z == c.pos.z && at.distance(c.pos) <= 1;
            let below = super::nature::sees_need_below(eye.heal_below, eye.social);
            let hurt = c.health_percent > 0 && f64::from(c.health_percent) < below * 100.0;
            c.kind == CreatureKind::Player
                && c.id != world.player_id
                && hurt
                && near(here)
                && monsters().any(|monster| near(monster.pos))
                && people.tie(&c.name).good()
                && if roles {
                    reflexes.may_aid(eye.pack, c, is_bot(&c.name), now)
                } else {
                    !people.in_a_feud(&c.name, now)
                }
        });
        let Some(friend) = friend else { return };
        let Some(item_id) = spare_potion(world, eye.potions, eye.pack) else { return };
        if !reflexes.ready(Sight::Friend(friend.id), world, now) {
            return;
        }
        out.push(Deed::UseOnCreature { from: Place::Anywhere, item_id, creature_id: friend.id });
        self.next_potion = now + super::company::POTION_PAUSE_SECONDS;
        if roles {
            reflexes.aided(eye.pack, friend.id, self.next_potion);
        }
        people.tell_for_good(Topic::Help.story(format!("gives {} a potion", friend.name)), now);
    }
}
