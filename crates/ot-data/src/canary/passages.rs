//! What one gets through by using it: ladders are the items `items.xml` calls
//! `ladder`, and `scripts/actions/items/ladder_up.lua` adds the grate that leads
//! down; the doors stand in `libs/tables/doors.lua`, in the same tables as at The
//! Forgotten Server.

use crate::passages::Passages;
use crate::{tfs, DataError, ItemTypes};
use std::path::Path;

/// The items `items.xml` gives the type "ladder".
pub fn ladders(items_xml: &str) -> Result<Vec<u16>, DataError> {
    let doc = roxmltree::Document::parse(items_xml).map_err(|e| DataError::format(format!("items.xml: {e}")))?;
    let mut ladders = Vec::new();
    for item in doc.root_element().children().filter(|n| n.has_tag_name("item")) {
        let is = |n: &roxmltree::Node, name: &str, value: &str| {
            n.attribute(name).is_some_and(|v| v.trim().eq_ignore_ascii_case(value))
        };
        if item.children().any(|n| is(&n, "key", "type") && is(&n, "value", "ladder")) {
            let number = |name: &str| item.attribute(name).and_then(|v| v.trim().parse::<u16>().ok());
            match (number("id"), number("fromid"), number("toid")) {
                (Some(id), _, _) => ladders.push(id),
                (None, Some(from), Some(to)) => ladders.extend(from..=to),
                _ => {}
            }
        }
    }
    Ok(ladders)
}

/// The numbers a script is registered for by themselves: `ladder:id(435, unpack(ids))`.
fn registered(script: &str) -> Vec<u16> {
    let calls = script.lines().filter_map(|line| line.trim().split_once(":id(")).map(|(_, rest)| rest);
    calls.flat_map(|rest| rest.split([',', ')'])).filter_map(|word| word.trim().parse().ok()).collect()
}

/// A step-in script can move the player again after the usual change of floor.
/// Such stairs are marked by item id, without anything on the individual tile.
pub(super) fn scripted_stairs(dir: &Path, items: &ItemTypes, stairs: &mut Vec<u16>) -> Result<(), DataError> {
    let folder = dir.join("scripts/movements");
    if !folder.exists() {
        return Ok(());
    }
    tfs::monsters::each_script(&folder, |source| {
        let Some(source) = source else { return };
        let mut event = None;
        let mut moves = false;
        let mut ids = Vec::new();
        for line in source.lines() {
            let line = line.split("--").next().unwrap_or_default().trim();
            if let Some(function) = line.strip_prefix("function ") {
                event = function.split_once(".onStepIn(").map(|(name, _)| name);
                moves = false;
                ids.clear();
            }
            let Some(name) = event else { continue };
            moves |= line.starts_with("player:teleportTo(") || line.starts_with("creature:teleportTo(");
            let Some(call) = line.strip_prefix(name) else { continue };
            if call.starts_with(":id(") {
                ids.extend(registered(line));
            } else if call.starts_with(":register(") {
                if moves {
                    stairs.extend(ids.iter().copied().filter(|id| items.get(*id).is_some_and(|t| t.floor != 0)));
                }
                event = None;
            }
        }
    })
}

pub fn load(data: &Path, items_xml: &str) -> Result<Passages, DataError> {
    let text =
        |file: &str| Ok::<_, DataError>(String::from_utf8_lossy(&crate::read_file(&data.join(file))?).into_owned());
    let up = ladders(items_xml)?;
    let down: Vec<u16> =
        registered(&text("scripts/actions/items/ladder_up.lua")?).into_iter().filter(|id| !up.contains(id)).collect();
    let (doors, open_doors) = tfs::passages::parse_doors(&text("libs/tables/doors.lua")?);
    for (what, found) in [("ladder", &up), ("way down", &down), ("door", &doors)] {
        if found.is_empty() {
            return Err(DataError::format(format!("no {what} in the files under {}", data.display())));
        }
    }
    Ok(Passages { up, down, doors, open_doors })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ladders_and_the_grate() {
        let xml = r#"<items><item id="1948" name="ladder"><attribute key="type" value="ladder"/></item>
<item fromid="20474" toid="20475" name="rung"><attribute key="type" value="ladder"/></item>
<item id="433" name="ladder"><attribute key="floorchange" value="down"/></item></items>"#;
        assert_eq!(ladders(xml).unwrap(), [1948, 20474, 20475]);
        assert_eq!(registered("local a = 7\nladder:id(435, unpack(ladderTable))\nladder:register()\n"), [435]);
    }
}
