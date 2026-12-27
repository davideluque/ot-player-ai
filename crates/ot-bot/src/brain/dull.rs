//! What a bot's own blows teach it: some monsters take no harm at all from what it
//! holds in its hands, as a wasp from a rod that poisons. It is told by nobody. It sees
//! that blow after blow changes nothing, and keeps that in mind for this weapon and this
//! kind of monster, until it sees one of them hurt after all.

use super::reflexes::HANDS;
use crate::world::{Creature, World};
use ot_data::WeaponKind;
use ot_game::CreatureKind;
use std::collections::HashMap;

/// A wand never misses: so many seconds of it without a scratch are no bad luck.
const WAND_SECONDS: f64 = 16.0;
/// A blade glances off and a spear misses, again and again.
const OTHERS_SECONDS: f64 = 40.0;
/// Looks further apart than this had something else in between, which does not count.
const ONE_LOOK_SECONDS: f64 = 1.0;
/// After so long it is another fight.
const ANOTHER_FIGHT_SECONDS: f64 = 30.0;
/// No weapon has this number.
const BARE_HANDS: u16 = 0;
/// With less mana than this a wand may well do nothing to anybody.
const WAND_MANA: u32 = 25;
/// A wound seen this long after its last blow may still be from that.
const LANDS_SECONDS: f64 = 3.0;
/// Later it may be stronger, or was wrong: it tries again.
const TRIES_AGAIN_SECONDS: f64 = 3600.0;

/// A monster struck at in vain: with what, its name in small letters, for how long, and
/// when last.
struct InVain {
    weapon: u16,
    name: String,
    seconds: f64,
    /// The same whatever the reason: no mana for it, bare hands, no way to get there.
    in_all: f64,
    seen: f64,
    /// When it last was where its blows can land.
    struck: f64,
}

#[derive(Default)]
pub struct Dull {
    fights: HashMap<u32, InVain>,
    /// Whom it has been at for long without a scratch: with what, and when it last had
    /// enough of them.
    tried: HashMap<u32, (u16, f64)>,
    /// The weapon and the monster's name in small letters, and until when that counts.
    known: HashMap<(u16, String), f64>,
    /// Whom it has given up on, whatever the reason, and until when.
    let_be: HashMap<u32, f64>,
}

/// The weapon in the bot's hands, and of which kind.
fn weapon(world: &World) -> Option<(u16, WeaponKind)> {
    let held = HANDS.iter().filter_map(|slot| world.inventory[*slot].as_ref());
    let mut arms = held.filter_map(|item| Some((item.id, world.item_types().arms(item.id)?.kind)));
    arms.find(|(_, kind)| super::pack::fights(*kind))
}

impl Dull {
    /// The bot is after this monster with a weapon that reaches so far. It strikes only
    /// when it is `at_it`; else something keeps it from getting there.
    pub fn strikes(&mut self, world: &World, foe: &Creature, reach: u32, at_it: bool, now: f64) {
        let (weapon, kind) = weapon(world).map_or((BARE_HANDS, None), |(id, kind)| (id, Some(kind)));
        let wand = kind == Some(WeaponKind::Wand);
        // A bow with nothing to shoot is a stick.
        let empty = kind.is_none() || (kind == Some(WeaponKind::Distance) && reach <= 1);
        if foe.kind != CreatureKind::Monster {
            return;
        }
        let anew = || InVain {
            weapon,
            name: foe.name.to_lowercase(),
            seconds: 0.0,
            in_all: 0.0,
            seen: now,
            struck: f64::NEG_INFINITY,
        };
        let fight = self.fights.entry(foe.id).or_insert_with(anew);
        if fight.weapon != weapon || now - fight.seen > ANOTHER_FIGHT_SECONDS {
            *fight = anew();
        }
        if now - fight.seen <= ONE_LOOK_SECONDS {
            fight.in_all += now - fight.seen;
            // That says nothing about the weapon when there is nothing to shoot with.
            if at_it && !(empty || (wand && world.stats.mana < WAND_MANA)) {
                fight.seconds += now - fight.seen;
            }
        }
        fight.seen = now;
        if at_it {
            fight.struck = now;
        }
        let long = if wand { WAND_SECONDS } else { OTHERS_SECONDS };
        if fight.in_all >= long {
            fight.in_all = 0.0;
            self.tried.insert(foe.id, (weapon, now));
        }
        if fight.seconds >= long {
            fight.seconds = 0.0;
            let what = (weapon, fight.name.clone());
            self.known.retain(|_, until| now < *until);
            self.known.insert(what, now + TRIES_AGAIN_SECONDS);
        }
    }

    /// This one was wounded. By somebody else, perhaps: then it thinks better of its weapon
    /// than it should, and finds out again. Not when it could not even get there. The one it
    /// has already turned away from, no longer its `target`, does not call it back.
    pub fn is_wounded(&mut self, id: u32, target: bool, now: f64) {
        if let Some(fight) = self.fights.get_mut(&id).filter(|fight| now - fight.struck <= LANDS_SECONDS) {
            (fight.seconds, fight.in_all) = (0.0, 0.0);
            if target {
                self.tried.remove(&id);
                self.let_be.remove(&id);
            }
            self.known.remove(&(fight.weapon, fight.name.clone()));
        }
    }

    /// Whose turn it is, the lowest first: whoever it has not been at for long without a
    /// scratch, then the one that was longest ago. It says nothing about others of its kind,
    /// and nothing any more with another weapon in hand.
    pub fn turn(&self, world: &World, id: u32) -> u64 {
        let held = weapon(world).map_or(BARE_HANDS, |(weapon, _)| weapon);
        let tried = self.tried.get(&id).filter(|(weapon, _)| *weapon == held);
        tried.map_or(0, |(_, at)| 1 + (at * 1000.0) as u64)
    }

    /// It got nowhere with these. They might as well be made of stone.
    pub fn lets_be(&mut self, foes: &[u32], until: f64, now: f64) {
        self.let_be.retain(|_, until| now < *until);
        self.let_be.extend(foes.iter().map(|id| (*id, until)));
    }

    pub fn lets_nobody_be(&mut self) {
        self.let_be.clear();
    }

    /// Whether it knows that what it holds does nothing to this one, or has given up on it.
    pub fn against(&self, world: &World, foe: &Creature, now: f64) -> bool {
        if foe.kind == CreatureKind::Monster && self.let_be.get(&foe.id).is_some_and(|until| now < *until) {
            return true;
        }
        if self.known.is_empty() || foe.kind != CreatureKind::Monster {
            return false;
        }
        let known = |weapon| self.known.get(&(weapon, foe.name.to_lowercase())).is_some_and(|until| now < *until);
        weapon(world).is_some_and(|(weapon, _)| known(weapon))
    }

    pub fn is_gone(&mut self, id: u32) {
        self.fights.remove(&id);
        self.tried.remove(&id);
    }
}
