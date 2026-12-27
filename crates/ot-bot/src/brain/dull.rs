//! What a bot's own blows teach it: some monsters take no harm at all from what it
//! holds in its hands, as a wasp from a rod that poisons. It is told by nobody. It sees
//! that blow after blow changes nothing, and keeps that in mind for this weapon and this
//! kind of monster, until it sees one of them hurt after all.

use super::reflexes::HANDS;
use crate::world::{Creature, World};
use ot_data::WeaponKind;
use std::collections::HashMap;

/// A wand never misses: so many seconds of it without a scratch are no bad luck.
const WAND_SECONDS: f64 = 16.0;
/// A blade glances off and a spear misses, again and again.
const OTHERS_SECONDS: f64 = 40.0;
/// Between two looks at one fight there is no more than this; else it was another one.
const ONE_LOOK_SECONDS: f64 = 1.0;
/// With less mana than this a wand may well do nothing to anybody.
const WAND_MANA: u32 = 25;
/// Later it may be stronger, or was wrong: it tries again.
const TRIES_AGAIN_SECONDS: f64 = 3600.0;

/// How long a monster has been struck at in vain: its health, for how long, and when last.
struct InVain {
    health: u8,
    seconds: f64,
    seen: f64,
}

#[derive(Default)]
pub struct Dull {
    fights: HashMap<u32, InVain>,
    /// The weapon and the monster's name in small letters, and until when that counts.
    known: HashMap<(u16, String), f64>,
}

/// The weapon in the bot's hands, and whether it is a wand.
fn weapon(world: &World) -> Option<(u16, bool)> {
    let held = HANDS.iter().filter_map(|slot| world.inventory[*slot].as_ref());
    let mut arms = held.filter_map(|item| Some((item.id, world.item_types().arms(item.id)?.kind)));
    let (id, kind) = arms.find(|(_, kind)| super::pack::fights(*kind))?;
    Some((id, kind == WeaponKind::Wand))
}

impl Dull {
    /// The bot strikes at this one, from where its weapon reaches it.
    pub fn strikes(&mut self, world: &World, foe: &Creature, now: f64) {
        let Some((weapon, wand)) = weapon(world) else { return };
        if wand && world.stats.mana < WAND_MANA {
            return;
        }
        let health = foe.health_percent;
        let fight = self.fights.entry(foe.id).or_insert(InVain { health, seconds: 0.0, seen: now });
        if health < fight.health {
            self.known.remove(&(weapon, foe.name.to_lowercase()));
            fight.seconds = 0.0;
        } else if now - fight.seen <= ONE_LOOK_SECONDS {
            fight.seconds += now - fight.seen;
        }
        (fight.health, fight.seen) = (health, now);
        if fight.seconds >= if wand { WAND_SECONDS } else { OTHERS_SECONDS } {
            fight.seconds = 0.0;
            self.known.insert((weapon, foe.name.to_lowercase()), now + TRIES_AGAIN_SECONDS);
        }
    }

    /// Whether it knows that what it holds does nothing to this one.
    pub fn against(&self, world: &World, foe: &Creature, now: f64) -> bool {
        let known = |weapon| self.known.get(&(weapon, foe.name.to_lowercase())).is_some_and(|until| now < *until);
        !self.known.is_empty() && weapon(world).is_some_and(|(weapon, _)| known(weapon))
    }

    pub fn is_gone(&mut self, id: u32) {
        self.fights.remove(&id);
    }
}
