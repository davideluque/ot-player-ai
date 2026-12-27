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
    /// The same with or without the mana for it: whatever the reason, it gets nowhere.
    in_all: f64,
    seen: f64,
}

#[derive(Default)]
pub struct Dull {
    fights: HashMap<u32, InVain>,
    /// The weapon and the monster's name in small letters, and until when that counts.
    known: HashMap<(u16, String), f64>,
}

/// The weapon in the bot's hands, and of which kind.
fn weapon(world: &World) -> Option<(u16, WeaponKind)> {
    let held = HANDS.iter().filter_map(|slot| world.inventory[*slot].as_ref());
    let mut arms = held.filter_map(|item| Some((item.id, world.item_types().arms(item.id)?.kind)));
    arms.find(|(_, kind)| super::pack::fights(*kind))
}

impl Dull {
    /// The bot strikes at this monster, from where its weapon reaches it: that far, now.
    pub fn strikes(&mut self, world: &World, foe: &Creature, reach: u32, now: f64) {
        let Some((weapon, kind)) = weapon(world) else { return };
        let wand = kind == WeaponKind::Wand;
        // A bow with nothing to shoot is a stick.
        let empty = kind == WeaponKind::Distance && reach <= 1;
        if foe.kind != CreatureKind::Monster {
            return;
        }
        let anew = || InVain { weapon, name: foe.name.to_lowercase(), seconds: 0.0, in_all: 0.0, seen: now };
        let fight = self.fights.entry(foe.id).or_insert_with(anew);
        if fight.weapon != weapon || now - fight.seen > ANOTHER_FIGHT_SECONDS {
            *fight = anew();
        }
        if now - fight.seen <= ONE_LOOK_SECONDS {
            fight.in_all += now - fight.seen;
            // That says nothing about the weapon when there is nothing to shoot with.
            if !(empty || (wand && world.stats.mana < WAND_MANA)) {
                fight.seconds += now - fight.seen;
            }
        }
        fight.seen = now;
        if fight.seconds >= if wand { WAND_SECONDS } else { OTHERS_SECONDS } {
            fight.seconds = 0.0;
            let what = (weapon, fight.name.clone());
            self.known.retain(|_, until| now < *until);
            self.known.insert(what, now + TRIES_AGAIN_SECONDS);
        }
    }

    /// This one was wounded. By somebody else, perhaps: then it thinks better of its weapon
    /// than it should, and finds out again.
    pub fn is_wounded(&mut self, id: u32, now: f64) {
        if let Some(fight) = self.fights.get_mut(&id).filter(|fight| now - fight.seen <= LANDS_SECONDS) {
            (fight.seconds, fight.in_all) = (0.0, 0.0);
            self.known.remove(&(fight.weapon, fight.name.clone()));
        }
    }

    /// Whether it has been at this very one for long without a scratch, for want of mana
    /// perhaps. It says nothing about others of its kind, and is soon forgotten.
    pub fn gets_nowhere(&self, id: u32, now: f64) -> bool {
        let fight = self.fights.get(&id).filter(|fight| now - fight.seen <= ANOTHER_FIGHT_SECONDS);
        fight.is_some_and(|fight| fight.in_all >= WAND_SECONDS)
    }

    /// Whether it knows that what it holds does nothing to this one.
    pub fn against(&self, world: &World, foe: &Creature, now: f64) -> bool {
        if self.known.is_empty() || foe.kind != CreatureKind::Monster {
            return false;
        }
        let known = |weapon| self.known.get(&(weapon, foe.name.to_lowercase())).is_some_and(|until| now < *until);
        weapon(world).is_some_and(|(weapon, _)| known(weapon))
    }

    pub fn is_gone(&mut self, id: u32) {
        self.fights.remove(&id);
    }
}
