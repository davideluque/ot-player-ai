//! The quiver, in worlds where bows shoot out of one: a small container worn in
//! the hand the bow leaves free. Everywhere else
//! the arrows lie in the belt and nothing here applies.

use ot_data::items::{ItemTypes, WeaponKind};
use ot_game::{Item, Slot};

use super::reflexes::HANDS;
use crate::world::{Container, Inventory, World};

/// The hand the quiver goes into.
pub const QUIVER_HAND: Slot = Slot::RightHand;

pub fn is_quiver(items: &ItemTypes, item: u16) -> bool {
    items.arms(item).is_some_and(|arms| arms.kind == WeaponKind::Quiver)
}

/// The quiver the bot wears, and in which hand.
pub fn worn(items: &ItemTypes, inventory: &Inventory) -> Option<(Slot, Item)> {
    HANDS.iter().filter_map(|slot| Some((*slot, inventory[*slot]?))).find(|(_, item)| is_quiver(items, item.id))
}

/// The worn quiver, when it is open: only then does the bot see what is in it.
pub fn open(world: &World) -> Option<&Container> {
    let (_, quiver) = worn(world.item_types(), &world.inventory)?;
    world.containers.values().find(|open| open.item.is_some_and(|item| item.id == quiver.id))
}

/// How many of this ammunition may go into the quiver now. One kind at a time:
/// a bow takes the first in it that fits.
pub fn takes(quiver: &Container, ammo: Item, fits: impl Fn(&Item) -> bool, pile: u32) -> u32 {
    if quiver.items.iter().any(|item| fits(item) && item.id != ammo.id) {
        return 0;
    }
    if quiver.items.len() < usize::from(quiver.capacity) {
        return ammo.count().min(pile);
    }
    let started = quiver.items.iter().filter(|item| item.id == ammo.id).map(|item| pile.saturating_sub(item.count()));
    started.sum::<u32>().min(ammo.count()).min(pile)
}
