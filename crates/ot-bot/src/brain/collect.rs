//! The same choice at a body, at home and at the counter.

use super::pack::{Loot, Pack};
use super::{gear, shopping};
use crate::knowledge::{Knowledge, PlaceKind};
use crate::world::World;
use ot_data::items::{ItemGroup, ItemKind, WeaponKind};
use ot_game::Item;

const WEIGHT: u32 = 6000;
const ENTRIES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub effort: f64,
    pub share: f64,
}

impl Pack {
    pub(super) fn collectible(&self, def: &Loot, world: &World, k: &Knowledge, id: u16) -> bool {
        let Some(limits) = self.depot.limits else { return false };
        let Some(value) = k.values.get(&id) else { return false };
        if !(value.ingredient || value.equipment) || value.effort <= limits.effort || world.rules.depot.is_none() {
            return false;
        }
        let items = world.items();
        let Some(kind) = items.get(id) else { return false };
        let name = items.name(id).to_lowercase();
        (1..=WEIGHT).contains(&kind.weight)
            && !matches!(kind.group, ItemGroup::Container | ItemGroup::Ammunition | ItemGroup::Fluid)
            && !matches!(kind.kind, ItemKind::Container | ItemKind::Rune)
            && !items.arms(id).is_some_and(|a| matches!(a.kind, WeaponKind::Ammunition | WeaponKind::Quiver))
            && !def.keep.contains(&name)
            && !def.take.contains(&name)
            && world.rules.things.coin(&name) == 0
            && k.food(id).is_none()
            && !k.runes.iter().any(|r| r.rune_id == id)
    }

    /// How many more pieces belong in the box, before counting the bag.
    fn wants(&self, def: &Loot, world: &World, k: &Knowledge, id: u16) -> u32 {
        let Some(here) = world.pos else { return 0 };
        let Some(limits) = self.depot.limits else { return 0 };
        if !self.collectible(def, world, k, id)
            || self.depot.retry.is_some()
            || self.depot.full()
            || k.places_of(PlaceKind::Depot, here).is_empty()
            || (world.items().arms(id).is_some() && self.chosen_weapon(world) == Some(id))
            || (!self.refuses(id) && gear::improves(world, self.vocation(), id).is_some())
        {
            return 0;
        }
        let wealth = shopping::gold(world, self.carried(world)).saturating_add(self.shops.balance().unwrap_or(0));
        let share = limits.share * (1.0 + self.depot.preference);
        let bid = self.shops.bid(k, here, id);
        if def.worth.is_some_and(|least| bid >= least) && f64::from(bid) > f64::from(wealth) * share {
            return 0;
        }
        let limit: u32 = if k.values[&id].equipment { 1 } else { 25 };
        limit.saturating_sub(self.depot.contents.as_ref().map_or(0, |d| d.count(id)))
    }

    /// What to put away, in bag order. Slots and counts are good only for this look.
    pub(super) fn collection(&self, def: &Loot, world: &World, k: &Knowledge) -> Vec<(usize, u32)> {
        let bag = self.carried(world);
        let mut kept: Vec<(usize, u32)> = Vec::new();
        let mut weight = WEIGHT;
        for (slot, item) in bag.iter().enumerate() {
            if kept.len() == ENTRIES {
                break;
            }
            let wanted = self.wants(def, world, k, item.id);
            if wanted == 0 || (self.put_aside(world, item.id) && !bag[..slot].iter().any(|it| it.id == item.id)) {
                continue;
            }
            let have: u32 = kept.iter().filter(|(i, _)| bag[*i].id == item.id).map(|(_, n)| *n).sum();
            let each = world.items().get(item.id).unwrap().weight;
            let count = item.count().min(wanted.saturating_sub(have)).min(weight / each);
            if count > 0 {
                kept.push((slot, count));
                weight -= count * each;
            }
        }
        kept
    }

    /// None means the usual sale rule applies. Zero means leave it for lack of room.
    pub(super) fn take_for_box(&self, def: &Loot, world: &World, k: &Knowledge, item: Item) -> Option<u32> {
        let wanted = self.wants(def, world, k, item.id);
        if wanted == 0 {
            return None;
        }
        let bag = self.carried(world);
        let have: u32 = bag.iter().filter(|it| it.id == item.id).map(Item::count).sum();
        if wanted <= have {
            return None;
        }
        let free = self.free_places(world);
        if free == usize::MAX || free < 2 {
            return Some(0);
        }
        let kept = self.collection(def, world, k);
        let used: u32 = kept.iter().map(|(slot, n)| world.items().get(bag[*slot].id).unwrap().weight * n).sum();
        let room = world.stats.free_capacity.saturating_sub(def.free_ounces * 100).min(WEIGHT - used);
        let kind = world.items().get(item.id)?;
        let count = item.count().min(wanted - have).min(room / kind.weight);
        if kind.is_stackable() {
            let pile = world.rules.things.pile;
            if let Some((i, stack)) = bag.iter().enumerate().find(|(_, it)| it.id == item.id && it.count() < pile) {
                if kept.iter().any(|(slot, _)| *slot == i) {
                    return Some(count.min(pile - stack.count()));
                }
            }
        }
        Some(if free > 2 && kept.len() < ENTRIES { count } else { 0 })
    }

    pub(super) fn sale_count(&self, def: &Loot, world: &World, k: &Knowledge, id: u16) -> u32 {
        if !self.collectible(def, world, k, id) {
            return self.shops.for_sale(id);
        }
        let Some(here) = world.pos else { return 0 };
        let bag = self.carried(world);
        let total: u32 = bag.iter().filter(|it| it.id == id).map(Item::count).sum();
        if total == 0 || !self.to_sell(def, world, k, here, id) {
            return 0;
        }
        let kept: u32 = self
            .collection(def, world, k)
            .into_iter()
            .filter(|(slot, _)| bag[*slot].id == id)
            .map(|(_, count)| count)
            .sum();
        total.saturating_sub(kept + u32::from(self.put_aside(world, id)))
    }
}
