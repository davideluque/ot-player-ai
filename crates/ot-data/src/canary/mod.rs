//! The reader for Canary: `appearances.dat` with `items.xml`, an `.otbm` map with
//! a spawn file for the monsters and one for the NPCs, JSON layers that put scripts
//! on the map, and Lua scripts. Where a script looks as at The Forgotten Server, its
//! reader is used.
//!
//! Such a server keeps its files in two folders next to each other: `data` with what
//! every world shares, and a datapack (`data-...`) with the world. The folder to name
//! is the one that holds both.
//!
//! What this reader does not find is an error: a bot that knows of no monsters or no
//! shops would only stand around.

pub mod appearances;
pub mod monsters;
pub mod npcs;
pub mod passages;
pub mod world;

use crate::map::{tile_flag, Map, MapItem};
use crate::spawns::Spawn;
use crate::{tfs, DataError, GameData, ItemTypes, Npcs, Reader, Source};
use std::path::{Path, PathBuf};

/// What this reader is called.
pub const NAME: &str = "canary";

/// Reads the folder that holds `data` and the datapack.
#[derive(Clone, Copy, Debug, Default)]
pub struct Canary;

impl Reader for Canary {
    fn name(&self) -> &'static str {
        NAME
    }

    fn read(&self, source: &Source) -> Result<GameData, DataError> {
        let folders = Folders::find(source)?;
        let mut data = read_files(&folders)?;
        (data.map, data.map_id) = read_map(&folders, &data.items)?;
        Ok(data)
    }
}

/// Where the files of one server are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    /// What every world shares.
    pub data: PathBuf,
    /// The world: its monsters, NPCs and map.
    pub pack: PathBuf,
    pub map: PathBuf,
}

impl Folders {
    /// The map is the one `map_file` names, or the only one in a `data-*/world`
    /// folder; the datapack is the one around the map.
    pub fn find(source: &Source) -> Result<Self, DataError> {
        let data = source.dir.join("data");
        if !data.is_dir() {
            return Err(DataError::format(format!(
                "{} has no folder \"data\": name the folder that holds \"data\" and the datapack",
                source.dir.display()
            )));
        }
        let map = if source.map_file.as_os_str().is_empty() {
            only_map(source.dir)?
        } else {
            source.dir.join(source.map_file)
        };
        let pack =
            map.parent().and_then(Path::parent).map(Path::to_path_buf).ok_or_else(|| {
                DataError::format(format!("{} is not in the world folder of a datapack", map.display()))
            })?;
        Ok(Folders { data, pack, map })
    }

    /// A file that goes with the map: `world.otbm` has `world-npc.xml`.
    fn beside_map(&self, ending: &str) -> PathBuf {
        let stem = self.map.file_stem().unwrap_or_default().to_string_lossy();
        self.map.with_file_name(format!("{stem}{ending}"))
    }
}

fn only_map(dir: &Path) -> Result<PathBuf, DataError> {
    let list = |dir: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
    };
    let packs =
        list(dir).into_iter().filter(|p| p.file_name().is_some_and(|name| name.to_string_lossy().starts_with("data-")));
    let mut maps: Vec<PathBuf> = packs
        .flat_map(|pack| list(&pack.join("world")))
        .filter(|path| path.extension().is_some_and(|x| x == "otbm"))
        .collect();
    match maps.len() {
        1 => Ok(maps.remove(0)),
        0 => Err(DataError::format(format!("no .otbm map in a data-*/world folder of {}", dir.display()))),
        _ => Err(DataError::format(format!("several maps in {}: say which one with server.map_file", dir.display()))),
    }
}

/// An error that says which file it was about.
fn within<T>(path: &Path, result: Result<T, DataError>) -> Result<T, DataError> {
    result.map_err(|e| DataError::format(format!("cannot read {}: {e}", path.display())))
}

fn filled<T>(what: &str, path: &Path, list: T, empty: impl Fn(&T) -> bool) -> Result<T, DataError> {
    if empty(&list) {
        return Err(DataError::format(format!("found no {what} in {}", path.display())));
    }
    Ok(list)
}

/// The map as the server has it once it has started, and the id of the file.
pub fn read_map(folders: &Folders, items: &ItemTypes) -> Result<(Map, String), DataError> {
    let layers = world::load(&folders.beside_map(".world.json"))?;
    let bytes = crate::read_file(&folders.map)?;
    let mut map = within(&folders.map, tfs::map::from_otbm(&bytes, items))?;
    let id = tfs::file_id(&bytes);
    drop(bytes);
    if map.tiles.is_empty() || map.towns.is_empty() {
        return Err(DataError::format(format!("{} has no tiles or no towns", folders.map.display())));
    }
    for (at, item) in layers.added {
        if let Some(mut tile) = map.tiles.get(&at) {
            tile.items.push(MapItem::new(item));
            map.tiles.insert(at, tile);
        }
    }
    for at in &layers.scripted {
        map.tiles.mark(at, tile_flag::SCRIPTED);
    }
    let mut stairs = Vec::new();
    for dir in [&folders.data, &folders.pack] {
        passages::scripted_stairs(dir, items, &mut stairs)?;
    }
    map.tiles.mark_items(&stairs, tile_flag::SCRIPTED);
    Ok((map, id))
}

fn imbuements(path: &Path) -> Result<std::collections::HashSet<u16>, DataError> {
    if !path.exists() {
        return Ok(Default::default());
    }
    let bytes = crate::read_file(path)?;
    let source = String::from_utf8_lossy(&bytes);
    let doc = roxmltree::Document::parse(&source).map_err(|e| DataError::format(e.to_string()))?;
    Ok(doc
        .descendants()
        .filter(|n| n.has_tag_name("attribute") && n.attribute("key") == Some("item"))
        .filter_map(|n| n.attribute("value")?.parse().ok())
        .collect())
}

/// Everything but the map.
pub fn read_files(folders: &Folders) -> Result<GameData, DataError> {
    let (data, pack) = (&folders.data, &folders.pack);

    let (flags, xml) = (data.join("items/appearances.dat"), data.join("items/items.xml"));
    let mut items = within(&flags, crate::read_file(&flags).and_then(|bytes| appearances::parse(&bytes)))?;
    let text = String::from_utf8_lossy(&crate::read_file(&xml)?).into_owned();
    let described = within(&xml, tfs::items::apply_xml(&mut items, &text))?;
    filled("items", &xml, described, |n| *n == 0)?;
    items.shoot_out_of_quivers();
    let passages = passages::load(data, &text)?;

    let mut ingredients = imbuements(&data.join("XML/imbuements.xml"))?;
    let scripts = npcs::load(&pack.join("npc"), &mut ingredients)?;
    let (beasts, people) = (folders.beside_map("-monster.xml"), folders.beside_map("-npc.xml"));
    let mut spawns: Vec<Spawn> = within(&beasts, tfs::spawns::load(&beasts))?;
    spawns.retain(|spawn| !spawn.is_npc);
    let folder = pack.join("monster");
    let (monsters, shown) = monsters::load(&folder)?;
    let monsters = filled("monsters", &folder, monsters, |m| m.is_empty())?;
    for spawn in &mut spawns {
        if let Some(name) = shown.get(&spawn.name.to_lowercase()) {
            spawn.name.clone_from(name);
        }
    }
    let mut spawns = filled("monsters", &beasts, spawns, Vec::is_empty)?;
    let mut standing = within(&people, tfs::spawns::load(&people))?;
    standing.retain(|spawn| spawn.is_npc);
    let mut npcs = Npcs::default();
    for mut spawn in filled("NPCs", &people, standing, Vec::is_empty)? {
        if let Some(script) = scripts.get(&spawn.name.to_lowercase()) {
            // Two that share a name over their heads cannot be told apart by it: they
            // keep the one the spawn file has.
            if npcs.get(&script.shown).is_none_or(|known| *known == script.npc) {
                spawn.name.clone_from(&script.shown);
            }
            npcs.add(&spawn.name, script.npc.clone());
        }
        spawns.push(spawn);
    }

    let folder = data.join("scripts/spells");
    let spells = filled("spells", &folder, tfs::spells::load(&folder)?, |s| s.iter().next().is_none())?;
    let script = data.join("scripts/actions/items/foods.lua");
    let foods = tfs::foods::parse(&String::from_utf8_lossy(&crate::read_file(&script)?));
    let foods = filled("food", &script, foods, Vec::is_empty)?;
    let clothes = data.join("XML/outfits.xml");
    let looks = tfs::outfits::looks(&String::from_utf8_lossy(&crate::read_file(&clothes)?));
    let looks = filled("outfits", &clothes, looks, |l| l.is_empty())?;
    Ok(GameData { ingredients, items, spawns, npcs, monsters, passages, spells, foods, looks, ..GameData::default() })
}

#[cfg(test)]
mod tests;
