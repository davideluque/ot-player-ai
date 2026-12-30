//! The server's monster files (`data/monsters/**/*.lua`): how tough each monster is,
//! how hard it hits and what it leaves behind. The files are read as data, never run.

use super::lua_table::{self, Table, Value};
use crate::monsters::{Attack, Loot, LootItem, Monster, Monsters};
use crate::DataError;
use std::path::Path;

/// Reads one monster file. `None` when the text describes no monster, or gives it no
/// name with `monster.name = "Rat"`.
pub fn parse(source: &str) -> Option<Monster> {
    parse_named(source, None)
}

/// The same for a monster that is called `name` when its file has no `monster.name`.
pub fn parse_named(source: &str, name: Option<&str>) -> Option<Monster> {
    let fields = lua_table::assignments(source, "monster");
    let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    let number = |key: &str| get(key).and_then(Value::as_number).map(to_u32);
    let name = get("name").and_then(Value::as_text).or(name)?.trim().to_string();
    let health = number("maxHealth").or_else(|| number("health"))?;
    if name.is_empty() {
        return None;
    }
    let flags = get("flags").and_then(Value::as_table);
    let flag = |key: &str| flags.and_then(|f| f.bool(key));
    let flag_number = |key: &str| flags.and_then(|f| f.number(key)).map(to_u32);
    let defenses = get("defenses").and_then(Value::as_table);
    let defense_number = |key: &str| defenses.and_then(|d| d.number(key)).map(to_u32).unwrap_or(0);
    Some(Monster {
        name,
        experience: number("experience").unwrap_or(0),
        health,
        speed: number("speed").unwrap_or(0),
        corpse: number("corpse").and_then(|n| u16::try_from(n).ok()).unwrap_or(0),
        hostile: flag("hostile").unwrap_or(true),
        attackable: flag("attackable").unwrap_or(true),
        run_health: flag_number("runHealth").unwrap_or(0),
        target_distance: flag_number("targetDistance").unwrap_or(1).max(1),
        armor: defense_number("armor"),
        defense: defense_number("defense"),
        elements: get("elements")
            .and_then(Value::as_table)
            .into_iter()
            .flat_map(Table::rows)
            .filter_map(|row| {
                let Value::Name(kind) = row.get("type")? else { return None };
                Some((super::spells::element(kind)?, row.number("percent")? as i32))
            })
            .collect(),
        attacks: get("attacks")
            .and_then(Value::as_table)
            .map(|t| t.rows().filter_map(attack).collect())
            .unwrap_or_default(),
        loot: get("loot").and_then(Value::as_table).map(|t| t.rows().filter_map(loot).collect()).unwrap_or_default(),
    })
}

/// The name in `Game.createMonsterType("Rat")`.
pub fn made_as(source: &str) -> Option<&str> {
    let (_, rest) = source.split_once("Game.createMonsterType(\"")?;
    rest.split_once('"').map(|(name, _)| name)
}

/// Damage is written as a negative number; a positive one would be healing.
fn damage(table: &Table, key: &str) -> u32 {
    table.number(key).filter(|n| *n < 0.0).map_or(0, |n| to_u32(-n))
}

fn to_u32(n: f64) -> u32 {
    n.round().clamp(0.0, f64::from(u32::MAX)) as u32
}

fn attack(row: &Table) -> Option<Attack> {
    let name = row.text("name")?.to_lowercase();
    let (a, b) = (damage(row, "minDamage"), damage(row, "maxDamage"));
    let condition = row.table("condition");
    let kind = condition.and_then(|c| match c.get("type") {
        Some(Value::Name(n)) => Some(n.trim_start_matches("CONDITION_").to_lowercase()),
        _ => None,
    });
    // A spell named after what it does ("poisonfield", "speed") still counts as an
    // attack to be wary of; one without damage adds nothing to the numbers.
    Some(Attack {
        interval_ms: row.number("interval").map_or(2000, to_u32),
        chance: row.number("chance").map_or(100, to_u32),
        min_damage: a.min(b),
        max_damage: a.max(b),
        range: row.number("range").map_or(u32::from(name != "melee") * 7, to_u32),
        area: row.get("radius").is_some() || row.get("length").is_some(),
        condition_damage: condition.map_or(0, |c| {
            let total = c.number("totalDamage").or_else(|| c.number("startDamage")).unwrap_or(0.0);
            to_u32(total.abs())
        }),
        condition: kind,
        name,
    })
}

fn loot(row: &Table) -> Option<Loot> {
    let item = match (row.number("id"), row.text("name")) {
        (Some(id), _) => LootItem::Id(u16::try_from(to_u32(id)).ok()?),
        (None, Some(name)) => LootItem::Name(name.trim().to_lowercase()),
        (None, None) => return None,
    };
    Some(Loot {
        item,
        chance: row.number("chance").map_or(0, to_u32).min(100_000),
        max_count: row.number("maxCount").map_or(1, to_u32).max(1),
    })
}

/// Reads every `.lua` file under `dir`, folders included.
pub fn load(dir: &Path) -> Result<Monsters, DataError> {
    let mut monsters = Monsters::default();
    each_script(dir, |text| match text.and_then(parse) {
        Some(monster) => monsters.add(monster),
        None => monsters.skipped += 1,
    })?;
    Ok(monsters)
}

/// Shows `see` the text of every `.lua` file under `dir`, folders included; `None`
/// for one that cannot be read.
pub fn each_script(dir: &Path, mut see: impl FnMut(Option<&str>)) -> Result<(), DataError> {
    let mut folders = vec![dir.to_path_buf()];
    let mut first = true;
    while let Some(folder) = folders.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            // The folder asked for must be there; what lies below may not be readable.
            Err(source) if first => return Err(DataError::Io { path: folder.display().to_string(), source }),
            Err(_) => continue,
        };
        first = false;
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|x| x == "lua") {
                let text = std::fs::read(&path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
                see(text.ok().as_deref());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPIDER: &str = r#"
local mType = Game.createMonsterType("Poison Spider")
local monster = {}

monster.name = "Poison Spider"
monster.description = "a poison spider"
monster.experience = 22
monster.outfit = {
	lookType = 36,
}
monster.health = 26
monster.maxHealth = 26
monster.race = "venom"
monster.corpse = 5974
monster.speed = 80

monster.flags = {
	summonable = true,
	attackable = true,
	hostile = true,
	targetDistance = 1,
	runHealth = 6,
}

monster.loot = {
	{ name = "Gold Coin", chance = 75000, maxCount = 4 },
	{ id = 8031, chance = 1140 }, -- poison spider shell
}

monster.attacks = {
	{ name = "melee", interval = 2000, chance = 100, minDamage = 0, maxDamage = -20, condition = { type = CONDITION_POISON, totalDamage = 30, interval = 4000 } },
	{ name = "combat", interval = 2000, chance = 15, type = COMBAT_FIREDAMAGE, minDamage = -60, maxDamage = -140, range = 7, radius = 4, target = true },
	{ name = "speed", interval = 2000, chance = 10, speedChange = -600, range = 7, duration = 20000 },
}

monster.defenses = {
	defense = 5,
	armor = 2,
	{ name = "combat", interval = 2000, chance = 15, type = COMBAT_HEALING, minDamage = 10, maxDamage = 20 },
}

mType.onThink = function(monster, interval) end

mType:register(monster)
"#;

    #[test]
    fn reads_a_monster_file() {
        let m = parse(SPIDER).unwrap();
        assert_eq!((m.name.as_str(), m.experience, m.health, m.speed, m.corpse), ("Poison Spider", 22, 26, 80, 5974));
        assert_eq!((m.hostile, m.attackable, m.run_health, m.target_distance), (true, true, 6, 1));
        assert_eq!((m.armor, m.defense), (2, 5));
        assert_eq!(m.attacks.len(), 3);
        let bite = &m.attacks[0];
        assert_eq!((bite.name.as_str(), bite.min_damage, bite.max_damage, bite.range), ("melee", 0, 20, 0));
        assert_eq!((bite.condition.as_deref(), bite.condition_damage), (Some("poison"), 30));
        let fire = &m.attacks[1];
        assert_eq!((fire.min_damage, fire.max_damage, fire.range, fire.area, fire.chance), (60, 140, 7, true, 15));
        assert_eq!(m.attacks[2].max_damage, 0, "a slowing spell deals no damage");
        assert_eq!(m.worst_hit(), 160);
        assert!(m.has_ranged_attack());
        // 10 / 2 s  +  100 × 15% / 2 s  +  30 poison / 8 s
        assert!((m.damage_per_second() - 16.25).abs() < 1e-9, "{}", m.damage_per_second());
        assert_eq!(
            m.loot,
            [
                Loot { item: LootItem::Name("gold coin".into()), chance: 75000, max_count: 4 },
                Loot { item: LootItem::Id(8031), chance: 1140, max_count: 1 },
            ]
        );
    }

    #[test]
    fn a_file_without_a_monster_is_skipped_and_names_are_found_whatever_the_case() {
        assert_eq!(parse("-- nothing here\nlocal x = 1\n"), None);
        assert_eq!(parse("monster.name = \"Ghost of a File\"\n"), None, "no health, no monster");
        let dir = std::env::temp_dir().join(format!("ot-data-monsters-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("vermins")).unwrap();
        std::fs::write(dir.join("vermins/poison_spider.lua"), SPIDER).unwrap();
        std::fs::write(dir.join("readme.lua"), "-- not a monster\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let monsters = load(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((monsters.len(), monsters.skipped), (1, 1));
        assert_eq!(monsters.get(" poison SPIDER").map(|m| m.health), Some(26));
        assert!(load(&dir).is_err(), "a missing folder is an error");
    }
}
