//! The reader for The Forgotten Server and its family: `items.otb` with
//! `items.xml`, an `.otbm` map with its spawn file, and the Lua scripts for
//! monsters, NPCs, spells, ladders, doors, food and the chat filter.
//!
//! Everything that knows these file formats, and where such a server keeps its
//! files, is in this module and nowhere else.

pub mod chat_filter;
pub mod foods;
pub mod items;
pub mod lua_table;
pub mod map;
pub mod monsters;
pub mod npcs;
pub mod outfits;
pub mod passages;
pub mod spawns;
pub mod spells;
pub mod tree;

use crate::{DataError, GameData, Monsters, Npc, Npcs, Reader, Source, Spawn, Spells};
use std::path::{Path, PathBuf};

/// What this reader is called.
pub const NAME: &str = "tfs";

/// Reads a data folder laid out the way The Forgotten Server lays it out.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tfs;

impl Reader for Tfs {
    fn name(&self) -> &'static str {
        NAME
    }

    /// Reads the item files, the map named in `map_file` or the only map in the
    /// data folder's `world` folder, the spawn file that goes with it, and the
    /// scripts.
    fn read(&self, source: &Source) -> Result<GameData, DataError> {
        let dir = source.dir;
        let otb = dir.join("items").join("items.otb");
        let items = items::load(&otb).map_err(|e| DataError::format(format!("cannot load {}: {e}", otb.display())))?;
        // A server without the filter file has no filter.
        let blocked_words = std::fs::read(dir.join("anti_advertising.lua"))
            .map(|b| chat_filter::blocked_words(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();
        let map_path = map_path(source)?;
        let bytes = crate::read_file(&map_path)
            .map_err(|e| DataError::format(format!("cannot load {}: {e}", map_path.display())))?;
        let map_id = file_id(&bytes);
        let map = map::from_otbm(&bytes, &items)
            .map_err(|e| DataError::format(format!("cannot load {}: {e}", map_path.display())))?;
        let spawn_path = map_path.with_file_name(&map.spawn_file);
        // A map without a spawn file has no monsters and no NPCs; it still has its streets.
        let spawns = if map.spawn_file.is_empty() || !spawn_path.exists() {
            Vec::new()
        } else {
            spawns::load(&spawn_path)
                .map_err(|e| DataError::format(format!("cannot load {}: {e}", spawn_path.display())))?
        };
        // A server without monster files has no monsters that are known here.
        let monster_dir = dir.join("monsters");
        let monsters = if monster_dir.is_dir() {
            monsters::load(&monster_dir)
                .map_err(|e| DataError::format(format!("cannot read the monster files: {e}")))?
        } else {
            Monsters::default()
        };
        let passages = passages::load(dir)
            .map_err(|e| DataError::format(format!("cannot read the scripts for ladders and doors: {e}")))?;
        // A server without spell scripts has no spells that are known here.
        let spell_dir = dir.join("scripts").join("spells");
        let spells = if spell_dir.is_dir() {
            spells::load(&spell_dir).map_err(|e| DataError::format(format!("cannot read the spell files: {e}")))?
        } else {
            Spells::default()
        };
        let npcs = npcs_of(&dir.join("npc"), &spawns);
        let foods = foods::load(dir).map_err(|e| DataError::format(format!("cannot read the food script: {e}")))?;
        // Without the file nobody can say whose looks are whose.
        let looks = std::fs::read(dir.join("XML").join("outfits.xml"))
            .map(|b| outfits::looks(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();
        drop(bytes);
        Ok(GameData {
            items,
            map,
            map_id,
            spawns,
            npcs,
            monsters,
            passages,
            spells,
            foods,
            looks,
            blocked_words,
            ingredients: Default::default(),
        })
    }
}

/// FNV-1a over the whole file: it never changes with the program.
pub fn file_id(bytes: &[u8]) -> String {
    let hash = bytes
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3));
    format!("{hash:016x}")
}

/// The map to read: the one `map_file` names, or the only one in the `world` folder.
fn map_path(source: &Source) -> Result<PathBuf, DataError> {
    if source.map_file.as_os_str().is_empty() {
        let world = source.dir.join("world");
        let mut maps: Vec<_> = std::fs::read_dir(&world)
            .map_err(|e| DataError::format(format!("cannot read {}: {e}", world.display())))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "otbm"))
            .collect();
        maps.sort();
        match maps.len() {
            1 => Ok(maps.remove(0)),
            0 => Err(DataError::format(format!("no .otbm map in {}: set server.map_file", world.display()))),
            _ => Err(DataError::format(format!(
                "several maps in {}: say which one with server.map_file",
                world.display()
            ))),
        }
    } else if source.map_file.is_absolute() {
        Ok(source.map_file.to_path_buf())
    } else {
        Ok(source.dir.join(source.map_file))
    }
}

/// What the scripts say of every NPC the spawn file names: its kind, and its
/// wares if it has a shop.
fn npcs_of(npc_dir: &Path, spawns: &[Spawn]) -> Npcs {
    let scripts = npcs::Scripts::index(npc_dir);
    let mut known = Npcs::default();
    for spawn in spawns.iter().filter(|spawn| spawn.is_npc) {
        if known.get(&spawn.name).is_none() {
            let (kind, wares) = (npcs::npc_kind(npc_dir, &spawn.name), scripts.wares_of(&spawn.name));
            known.add(&spawn.name, Npc { kind, wares, ..Npc::default() });
        }
    }
    known
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{MapItem, MapTile, Town};
    use crate::{Food, ItemGroup, ItemType, Map, Ware};

    /// A data folder with the item files and one map, as a server would have them.
    fn folder(test: &str, spawn_file: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ot-data-reader-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("items")).unwrap();
        std::fs::create_dir_all(dir.join("world")).unwrap();
        let types = [
            ItemType { id: 100, group: ItemGroup::Ground, speed: 150, ..ItemType::default() },
            ItemType { id: 200, ..ItemType::default() },
        ];
        std::fs::write(dir.join("items/items.otb"), items::write_otb(&types)).unwrap();
        std::fs::write(dir.join("items/items.xml"), r#"<items><item id="200" name="ham" /></items>"#).unwrap();
        let mut world = Map { width: 256, height: 256, spawn_file: spawn_file.into(), ..Map::default() };
        world.towns.push(Town { id: 1, name: "Testville".into(), temple: (100, 100, 7) });
        world.tiles.insert((100, 100, 7), MapTile { items: vec![MapItem::new(100)], ..MapTile::default() });
        std::fs::write(dir.join("world/world.otbm"), map::to_otbm(&world)).unwrap();
        dir
    }

    fn read(dir: &Path, map_file: &str) -> Result<GameData, DataError> {
        Tfs.read(&Source { dir, map_file: Path::new(map_file) })
    }

    #[test]
    fn reads_everything_a_data_folder_holds() {
        let dir = folder("whole", "world-spawn.xml");
        let write = |file: &str, text: &str| {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "world/world-spawn.xml",
            r#"<spawns><spawn centerx="100" centery="100" centerz="7" radius="2">
<npc name="Dark Rodo" x="1" y="0" /><npc name="dark rodo" x="2" y="0" /><npc name="Oldrak" x="0" y="1" />
<monster name="Rat" x="0" y="2" /></spawn></spawns>"#,
        );
        write("npc/shops/dark_rodo.lua", "shop:addItem(200, 8, 0)\n");
        write("npc/bank/banker.lua", "shop:addItem(200, 1, 1)\n");
        write("monsters/vermins/rat.lua", "monster.name = \"Rat\"\nmonster.maxHealth = 20\n");
        write(
            "scripts/spells/healing/light_healing.lua",
            "local spell = Spell(\"instant\")\nspell:words(\"exura\")\nspell:register()\n",
        );
        write("scripts/actions/others/food.lua", "local foods = {\n\t[200] = {30, \"Chomp.\"},\n}\n");
        write("scripts/actions/others/teleport.lua", "local upFloorIds = {1948}\naction:id(435, 1948)\n");
        write("lib/core/doors.lua", "CustomDoorTable = {\n\t{ closedDoor = 6894, openDoor = 6895 },\n}\n");
        write("anti_advertising.lua", "x.blockedWords = { \"COM\", \"www\" }\n");
        let data = read(&dir, "").unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((data.items.len(), data.items.name(200)), (2, "ham"));
        assert_eq!((data.map.tiles.len(), data.map.towns[0].name.as_str()), (1, "Testville"));
        assert_eq!(data.spawns.len(), 4);
        assert_eq!(data.npcs.len(), 2, "one for each name the spawn file has");
        assert_eq!(data.npcs.kind("Dark Rodo"), Some("shops"));
        assert_eq!(data.npcs.wares("Dark Rodo"), [Ware { item: 200, charges: 8, pays: 0 }]);
        assert_eq!(data.npcs.get("Oldrak"), Some(&Npc::default()), "no script carries its name");
        assert!(data.npcs.get("Banker").is_none(), "it has a script, but stands nowhere");
        assert_eq!(data.monsters.get("rat").map(|rat| rat.health), Some(20));
        assert_eq!(data.spells.iter().map(|spell| spell.words.as_str()).collect::<Vec<_>>(), ["exura"]);
        assert_eq!(data.foods, [Food { item: 200, filling: 30 }]);
        assert_eq!((data.passages.up.as_slice(), data.passages.down.as_slice()), (&[1948][..], &[435][..]));
        assert_eq!(data.passages.doors, [6894]);
        assert_eq!(data.blocked_words, ["com", "www"]);
    }

    #[test]
    fn a_folder_with_only_items_and_a_map_still_gives_its_streets() {
        // The map names a spawn file that is not there.
        let dir = folder("bare", "world-spawn.xml");
        let data = read(&dir, "").unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(data.map.tiles.len(), 1);
        assert!(data.spawns.is_empty() && data.npcs.is_empty() && data.monsters.is_empty());
        assert!(data.spells.is_empty() && data.foods.is_empty() && data.blocked_words.is_empty());
        assert_eq!(data.passages, crate::Passages::default());
    }

    #[test]
    fn the_map_is_the_one_named_or_the_only_one_there_is() {
        let dir = folder("maps", "");
        assert!(read(&dir, "world/world.otbm").is_ok(), "named, inside the folder");
        let elsewhere = dir.join("world/world.otbm");
        assert!(read(&dir.join("items"), elsewhere.to_str().unwrap()).is_err(), "no item files there");
        assert!(read(&dir, elsewhere.to_str().unwrap()).is_ok(), "named by its whole path");
        std::fs::copy(&elsewhere, dir.join("world/other.otbm")).unwrap();
        let several = read(&dir, "").unwrap_err().to_string();
        assert!(several.starts_with("several maps in "), "{several}");
        assert!(read(&dir, "world/other.otbm").is_ok());
        std::fs::remove_file(&elsewhere).unwrap();
        std::fs::remove_file(dir.join("world/other.otbm")).unwrap();
        let none = read(&dir, "").unwrap_err().to_string();
        assert!(none.starts_with("no .otbm map in "), "{none}");
        std::fs::remove_dir_all(dir.join("world")).unwrap();
        let no_folder = read(&dir, "").unwrap_err().to_string();
        assert!(no_folder.starts_with("cannot read "), "{no_folder}");
        let missing = read(&dir, "world/world.otbm").unwrap_err().to_string();
        assert!(missing.starts_with("cannot load "), "{missing}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
