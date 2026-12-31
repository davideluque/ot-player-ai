//! Better equipment: what would serve the bot better than what it wears.

use ot_data::items::{Gear, WeaponKind, WornOn};
use ot_game::{Item, Slot};

use super::quiver::QUIVER_HAND;
use crate::world::World;

/// The hand a weapon is held in.
const WEAPON_HAND: Slot = Slot::LeftHand;

fn is_for(vocation: &str, gear: &Gear) -> bool {
    gear.vocations.is_empty() || gear.vocations.iter().any(|v| v == vocation)
}

pub(super) fn fits(world: &World, vocation: &str, gear: &Gear) -> bool {
    u32::from(world.stats.level) >= gear.level && is_for(vocation, gear)
}

/// Whether it is for the bot's own vocation, at a higher level.
pub(super) fn is_for_later(world: &World, vocation: &str, item: u16) -> bool {
    let gear = world.item_types().gear(item);
    gear.is_some_and(|g| g.level > u32::from(world.stats.level) && is_for(vocation, g))
}

/// Where the bot would wear this, and how much better it is than what is there
/// now. `None` for what is no better, or not for its level or vocation.
///
/// What it holds is replaced only by something of the same kind: its skill is
/// in axes, or in swords. Beginners can still change their minds. Something
/// worn whose worth nobody told (boots that make one faster, say) is left where it is.
pub fn improves(world: &World, vocation: &str, item: u16) -> Option<(Slot, u32)> {
    let items = world.item_types();
    let gear = items.gear(item)?;
    if !fits(world, vocation, gear) {
        return None;
    }
    let worn = |slot: Slot| world.inventory[slot];
    let over = |slot: Slot, same: &dyn Fn(&Gear) -> bool| {
        let now = match worn(slot) {
            Some(old) => items.gear(old.id).filter(|old| old.on == gear.on && same(old))?.worth,
            None => 0,
        };
        (gear.worth > now).then(|| (slot, gear.worth - now))
    };
    let two_handed = |item: Item| items.arms(item.id).is_some_and(|arms| arms.two_handed);
    match gear.on {
        WornOn::Head => over(Slot::Head, &|_| true),
        WornOn::Body => over(Slot::Armor, &|_| true),
        WornOn::Legs => over(Slot::Legs, &|_| true),
        WornOn::Feet => over(Slot::Feet, &|_| true),
        WornOn::Shield => {
            let weapon = worn(WEAPON_HAND).filter(|weapon| !two_handed(*weapon))?;
            // Whoever holds nothing to fight with has other worries.
            items.arms(weapon.id).filter(|arms| arms.kind != WeaponKind::Shield)?;
            over(QUIVER_HAND, &|_| true)
        }
        WornOn::WeaponHand => {
            let held = worn(WEAPON_HAND)?;
            let hands = two_handed(Item::new(item)) && worn(QUIVER_HAND).is_some();
            if hands {
                return None;
            }
            let melee = |id| items.arms(id).is_some_and(|arms| arms.kind == WeaponKind::Melee);
            let beginner = vocation == ot_game::rules::NO_VOCATION && melee(item) && melee(held.id);
            over(WEAPON_HAND, &|old| beginner || old.line == gear.line)
        }
    }
}

/// The best of these for the bot to put on next: where among them it is, and
/// where it goes.
pub fn best(world: &World, vocation: &str, refused: &[u16], things: &[Item], room: bool) -> Option<(usize, Slot)> {
    let better = things.iter().enumerate().filter(|(_, item)| !refused.contains(&item.id));
    let better = better.filter_map(|(i, item)| improves(world, vocation, item.id).map(|(slot, by)| (i, slot, by)));
    // The old piece goes into the bag before the new one leaves it.
    let better = better.filter(|&(_, slot, _)| room || world.inventory[slot].is_none());
    better.max_by_key(|(i, _, by)| (*by, std::cmp::Reverse(*i))).map(|(i, slot, _)| (i, slot))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::pack::tests::items;
    use std::rc::Rc;

    const OLD: u16 = 20;
    const PLATE: u16 = 21;
    const HIGH: u16 = 22;
    const ROBE: u16 = 23;
    const AXE: u16 = 24;
    const BETTER_AXE: u16 = 25;
    const SWORD: u16 = 26;
    const HALBERD: u16 = 27;
    const SHIELD: u16 = 28;
    const FAST: u16 = 29;
    const BOOTS: u16 = 30;

    fn world() -> World {
        let mut types = items();
        let gear = |on, worth, line: &str, level, vocation: &str| Gear {
            on,
            worth,
            line: line.into(),
            level,
            vocations: (!vocation.is_empty()).then(|| vocation.to_string()).into_iter().collect(),
        };
        types.set_gear(OLD, gear(WornOn::Body, 4, "", 0, ""));
        types.set_gear(PLATE, gear(WornOn::Body, 10, "", 0, ""));
        types.set_gear(HIGH, gear(WornOn::Body, 15, "", 80, ""));
        types.set_gear(ROBE, gear(WornOn::Body, 12, "", 0, "druid"));
        types.set_gear(AXE, gear(WornOn::WeaponHand, 17, "axe", 0, ""));
        types.set_gear(BETTER_AXE, gear(WornOn::WeaponHand, 21, "axe", 0, ""));
        types.set_gear(SWORD, gear(WornOn::WeaponHand, 30, "sword", 0, ""));
        types.set_gear(HALBERD, gear(WornOn::WeaponHand, 35, "axe", 0, ""));
        types.set_gear(SHIELD, gear(WornOn::Shield, 21, "", 0, ""));
        types.set_gear(BOOTS, gear(WornOn::Feet, 1, "", 0, ""));
        let arms = |two_handed| ot_data::items::Arms {
            kind: WeaponKind::Melee,
            range: 0,
            ammo: None,
            two_handed,
            level: 0,
            attack: 0,
            elemental: 0,
        };
        types.set_arms(AXE, arms(false));
        types.set_arms(SWORD, arms(false));
        types.set_arms(HALBERD, arms(true));
        let mut world = World::new(Rc::new(types), crate::profile::rules());
        world.stats.level = 40;
        world
    }

    #[test]
    fn knows_what_is_better_than_what_it_wears() {
        let mut world = world();
        let better = |world: &World, item| improves(world, "knight", item);
        assert_eq!(better(&world, OLD), Some((Slot::Armor, 4)), "anything is better than nothing");
        world.inventory[Slot::Armor] = Some(Item::new(OLD));
        assert_eq!(better(&world, OLD), None);
        assert_eq!(better(&world, PLATE), Some((Slot::Armor, 6)));
        assert_eq!((better(&world, HIGH), better(&world, ROBE)), (None, None), "not for its level, or vocation");
        assert_eq!(improves(&world, "druid", ROBE), Some((Slot::Armor, 8)));
        // Boots nobody told the worth of are kept.
        world.inventory[Slot::Feet] = Some(Item::new(FAST));
        assert_eq!(better(&world, BOOTS), None);
        let things = [OLD, HIGH, PLATE].map(Item::new);
        assert_eq!(best(&world, "knight", &[], &things, true), Some((2, Slot::Armor)));
        assert_eq!(best(&world, "knight", &[PLATE], &things, true), None, "the server said no before");
        let full = [PLATE, BOOTS].map(Item::new);
        world.inventory[Slot::Feet] = None;
        assert_eq!(best(&world, "knight", &[], &full, false), Some((1, Slot::Feet)));
        assert_eq!(best(&world, "knight", &[], &full, true), Some((0, Slot::Armor)));
    }

    #[test]
    fn a_beginner_wears_the_best_of_what_it_finds_even_if_it_means_changing_weapons() {
        let mut world = world();
        world.inventory[WEAPON_HAND] = Some(Item::new(AXE));
        let things = [PLATE, ROBE, SWORD].map(Item::new);
        assert_eq!(best(&world, "none", &[], &things, true), Some((2, WEAPON_HAND)));
        world.inventory[WEAPON_HAND] = Some(Item::new(SWORD));
        assert_eq!(best(&world, "none", &[], &things, true), Some((0, Slot::Armor)));
    }

    #[test]
    fn keeps_to_the_weapon_it_has_learnt() {
        let mut world = world();
        let better = |world: &World, item| improves(world, "knight", item);
        assert_eq!((better(&world, AXE), better(&world, SHIELD)), (None, None), "arming comes first");
        world.inventory[WEAPON_HAND] = Some(Item::new(AXE));
        assert_eq!(better(&world, BETTER_AXE), Some((WEAPON_HAND, 4)));
        assert_eq!(better(&world, SWORD), None);
        assert_eq!(better(&world, HALBERD), Some((WEAPON_HAND, 18)));
        assert_eq!(better(&world, SHIELD), Some((QUIVER_HAND, 21)));
        world.inventory[QUIVER_HAND] = Some(Item::new(SHIELD));
        assert_eq!(better(&world, HALBERD), None, "it needs both hands");
        world.inventory[WEAPON_HAND] = Some(Item::new(HALBERD));
        world.inventory[QUIVER_HAND] = None;
        assert_eq!(better(&world, SHIELD), None);
    }
}
