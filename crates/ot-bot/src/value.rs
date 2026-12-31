//! How much fighting it takes to find one item, by its easiest source.

use ot_data::{monsters::LootItem, GameData};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Value {
    pub ingredient: bool,
    pub equipment: bool,
    pub effort: f64,
}

pub(crate) fn learn(data: &GameData) -> HashMap<u16, Value> {
    let mut values = HashMap::new();
    for item in data.items.iter() {
        let ingredient = data.ingredients.contains(&item.id);
        let equipment = data.items.gear(item.id).is_some();
        values.insert(item.id, Value { ingredient, equipment, effort: f64::INFINITY });
    }
    for monster in data.monsters.all_sources() {
        let mut drops = HashMap::<u16, f64>::new();
        for loot in &monster.loot {
            let id = match &loot.item {
                LootItem::Id(id) => *id,
                LootItem::Name(name) => {
                    let Some(id) = data.items.id_of(name.trim()) else { continue };
                    id
                }
            };
            let chance = f64::from(loot.chance.min(100_000)) / 100_000.0;
            *drops.entry(id).or_default() += chance * (1.0 + f64::from(loot.max_count.max(1))) / 2.0;
        }
        let fight = (f64::from(monster.health) + 5.0 * f64::from(monster.hardest_blow())) / 100.0;
        for (id, per_kill) in drops {
            let Some(value) = values.get_mut(&id) else { continue };
            if per_kill > 0.0 {
                value.effort = value.effort.min(fight / per_kill);
            }
        }
    }
    for value in values.values_mut() {
        if !value.effort.is_finite() {
            value.effort = 0.0;
        }
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use ot_data::{
        items::ItemType,
        monsters::{Attack, Loot, Monster},
    };

    #[test]
    fn both_rolls_of_the_easier_source_count_even_when_monsters_share_a_name() {
        let mut data = GameData::default();
        data.items.add(ItemType { id: 8, ..Default::default() });
        data.items.set_name(8, "Scale");
        data.ingredients.insert(8);
        let roll = |item| Loot { item, chance: 1000, max_count: 3 };
        let mut beast = Monster {
            name: "Snake".into(),
            health: 100,
            attacks: vec![Attack { max_damage: 20, ..Default::default() }],
            loot: vec![roll(LootItem::Id(8)), roll(LootItem::Name("scale".into()))],
            ..Default::default()
        };
        data.monsters.add(beast.clone());
        beast.health = 900;
        data.monsters.add(beast);
        let value = learn(&data)[&8];
        assert!(value.ingredient && !value.equipment);
        assert!((value.effort - 50.0).abs() < 1e-8);
    }
}
