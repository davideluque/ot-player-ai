//! The monsters of a game: how tough each one is, how hard it hits and what it
//! leaves behind.

use std::collections::HashMap;

/// Roughly how long a poisoning or burning takes to run its course.
const LINGERING_SECONDS: f64 = 8.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Monster {
    pub name: String,
    pub experience: u32,
    pub health: u32,
    pub speed: u32,
    /// The item its body becomes.
    pub corpse: u16,
    pub hostile: bool,
    pub attackable: bool,
    /// Below this much health it runs away.
    pub run_health: u32,
    /// 1 for a monster that comes close; more for one that keeps its distance.
    pub target_distance: u32,
    pub armor: u32,
    pub defense: u32,
    pub elements: HashMap<String, i32>,
    pub attacks: Vec<Attack>,
    pub loot: Vec<Loot>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attack {
    /// "melee", "combat", or the name of a spell.
    pub name: String,
    pub interval_ms: u32,
    /// Percent of the turns on which it is used.
    pub chance: u32,
    /// Damage as positive numbers, smallest first.
    pub min_damage: u32,
    pub max_damage: u32,
    /// 0 or 1 for a blow from the next tile.
    pub range: u32,
    /// Hits an area, not one target.
    pub area: bool,
    /// What it leaves on its victim, lower case: "poison", "fire", ...
    pub condition: Option<String>,
    /// The condition's damage over its whole time.
    pub condition_damage: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loot {
    pub item: LootItem,
    /// Out of 100,000 kills.
    pub chance: u32,
    pub max_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LootItem {
    Id(u16),
    /// Lower case, as in the server's item list.
    Name(String),
}

impl Attack {
    /// What it takes each second on average when it always lands, without what it
    /// leaves on its victim.
    fn damage_per_second(&self) -> f64 {
        let per_use = f64::from(self.min_damage + self.max_damage) / 2.0;
        per_use * f64::from(self.chance.min(100)) / 100.0 / (f64::from(self.interval_ms.max(500)) / 1000.0)
    }
}

impl Monster {
    /// The damage it deals per second on average when every attack lands. Poison,
    /// fire and the like do not pile up: the strongest one counts once, spread over
    /// the seconds it lasts.
    pub fn damage_per_second(&self) -> f64 {
        let direct: f64 = self.attacks.iter().map(Attack::damage_per_second).sum();
        let lingering = self.attacks.iter().map(|a| a.condition_damage).max().unwrap_or(0);
        direct + f64::from(lingering) / LINGERING_SECONDS
    }

    /// The part of `damage_per_second` that is plain blows from the next tile.
    pub fn blows_per_second(&self) -> f64 {
        self.attacks.iter().filter(|a| a.name == "melee").map(Attack::damage_per_second).sum()
    }

    /// The most a single one of its attacks can take.
    pub fn hardest_blow(&self) -> u32 {
        self.attacks.iter().map(|a| a.max_damage).max().unwrap_or(0)
    }

    /// The most a single turn can cost: every attack at once at its worst.
    pub fn worst_hit(&self) -> u32 {
        self.attacks.iter().map(|a| a.max_damage).sum()
    }

    pub fn has_ranged_attack(&self) -> bool {
        self.attacks.iter().any(|a| a.range > 1 || a.area)
    }
}

/// Every monster of a server, by lower-case name.
#[derive(Clone, Debug, Default)]
pub struct Monsters {
    by_name: HashMap<String, Monster>,
    /// Other creatures with the same visible name can have different drops.
    others: Vec<Monster>,
    /// Files that did not describe a monster the reader understands.
    pub skipped: usize,
}

impl Monsters {
    pub fn add(&mut self, monster: Monster) {
        if let Some(other) = self.by_name.insert(monster.name.to_lowercase(), monster) {
            self.others.push(other);
        }
    }

    pub(crate) fn add_other(&mut self, monster: Monster) {
        self.others.push(monster);
    }

    pub fn all_sources(&self) -> impl Iterator<Item = &Monster> {
        self.iter().chain(&self.others)
    }

    pub fn get(&self, name: &str) -> Option<&Monster> {
        self.by_name.get(&name.trim().to_lowercase())
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Monster> {
        self.by_name.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_a_monster_by_its_attacks_and_finds_it_whatever_the_case() {
        let bite = Attack {
            name: "melee".into(),
            interval_ms: 2000,
            chance: 100,
            max_damage: 20,
            condition: Some("poison".into()),
            condition_damage: 30,
            ..Attack::default()
        };
        let fire = Attack {
            name: "combat".into(),
            interval_ms: 2000,
            chance: 15,
            min_damage: 60,
            max_damage: 140,
            range: 7,
            area: true,
            ..Attack::default()
        };
        let spider =
            Monster { name: "Poison Spider".into(), health: 26, attacks: vec![bite, fire], ..Monster::default() };
        assert_eq!(spider.worst_hit(), 160);
        assert!(spider.has_ranged_attack());
        // 10 / 2 s  +  100 × 15% / 2 s  +  30 poison / 8 s
        assert!((spider.damage_per_second() - 16.25).abs() < 1e-9, "{}", spider.damage_per_second());
        assert_eq!((spider.blows_per_second(), spider.hardest_blow()), (5.0, 140));
        let mut monsters = Monsters::default();
        monsters.add(spider);
        assert_eq!(monsters.len(), 1);
        assert_eq!(monsters.get(" poison SPIDER").map(|m| m.health), Some(26));
        assert!(monsters.get("rat").is_none());
    }
}
