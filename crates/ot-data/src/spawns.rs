//! The spawn file next to the map: where monsters and NPCs appear.

use crate::map::Xyz;
use crate::DataError;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spawn {
    pub name: String,
    pub is_npc: bool,
    pub pos: Xyz,
    /// How far from `pos` the creature roams.
    pub radius: u16,
}

pub fn load(path: &Path) -> Result<Vec<Spawn>, DataError> {
    parse(&String::from_utf8_lossy(&crate::read_file(path)?))
}

pub fn parse(xml: &str) -> Result<Vec<Spawn>, DataError> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| DataError::format(format!("spawn file: {e}")))?;
    let mut spawns = Vec::new();
    for area in doc.root_element().children().filter(|n| n.has_tag_name("spawn")) {
        let number =
            |node: roxmltree::Node, name: &str| node.attribute(name).and_then(|v| v.trim().parse::<i32>().ok());
        let (Some(cx), Some(cy), Some(cz)) =
            (number(area, "centerx"), number(area, "centery"), number(area, "centerz"))
        else {
            continue;
        };
        let radius = number(area, "radius").unwrap_or(0).clamp(0, 100) as u16;
        for creature in area.children().filter(|n| n.has_tag_name("monster") || n.has_tag_name("npc")) {
            let Some(name) = creature.attribute("name").filter(|n| !n.trim().is_empty()) else { continue };
            let x = cx + number(creature, "x").unwrap_or(0);
            let y = cy + number(creature, "y").unwrap_or(0);
            let z = number(creature, "z").unwrap_or(cz);
            let (Ok(x), Ok(y), Ok(z)) = (u16::try_from(x), u16::try_from(y), u8::try_from(z)) else { continue };
            spawns.push(Spawn {
                name: name.trim().to_string(),
                is_npc: creature.has_tag_name("npc"),
                pos: (x, y, z),
                radius,
            });
        }
    }
    Ok(spawns)
}

/// The kind of an NPC, taken from the folder its script lies in under the server's
/// `npc` folder ("shops", "bank", "travel", ...). `None` when no script carries its name.
pub fn npc_kind(npc_dir: &Path, name: &str) -> Option<String> {
    let wanted = format!("{}.lua", name.trim().to_lowercase().replace(' ', "_"));
    let mut folders = vec![npc_dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if entry.file_name().to_string_lossy().to_lowercase() == wanted {
                return folder.file_name().map(|f| f.to_string_lossy().into_owned());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_monsters_and_npcs_with_their_places() {
        let spawns = parse(
            r#"<?xml version="1.0"?>
<spawns>
	<spawn centerx="830" centery="1046" centerz="2" radius="3">
		<monster name="Warlock" x="0" y="-1" z="2" spawntime="60" />
		<monster name="" x="0" y="0" z="2" />
	</spawn>
	<spawn centerx="1023" centery="958" centerz="7" radius="1">
		<npc name="Rashid" x="1" y="0" spawntime="60" direction="2" />
	</spawn>
	<spawn radius="1"><npc name="Nowhere" x="0" y="0" /></spawn>
</spawns>"#,
        )
        .unwrap();
        assert_eq!(
            spawns,
            vec![
                Spawn { name: "Warlock".into(), is_npc: false, pos: (830, 1045, 2), radius: 3 },
                Spawn { name: "Rashid".into(), is_npc: true, pos: (1024, 958, 7), radius: 1 },
            ]
        );
        assert!(parse("<spawns><spawn").is_err());
    }

    #[test]
    fn an_npcs_kind_is_the_folder_of_its_script() {
        let dir = std::env::temp_dir().join(format!("ot-data-npc-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("server/shops")).unwrap();
        std::fs::write(dir.join("server/shops/Dark_Rodo.lua"), "").unwrap();
        assert_eq!(npc_kind(&dir, "Dark Rodo").as_deref(), Some("shops"));
        assert_eq!(npc_kind(&dir, "Nobody"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
