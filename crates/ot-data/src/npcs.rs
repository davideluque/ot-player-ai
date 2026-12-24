//! What a shop NPC sells and buys, from its script under the server's `npc`
//! folder: rows such as `shop:addItem(2854, 20, 0)` (the item, the price the NPC
//! charges, the price it pays; 0 where it does not deal that way).

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ware {
    pub item: u16,
    /// What the NPC charges; 0 when it does not sell this.
    pub charges: u32,
    /// What the NPC pays; 0 when it does not buy this.
    pub pays: u32,
}

/// Reads the `addItem(item, charges, pays)` rows of a script. Lines that are
/// commented out do not count.
pub fn parse_wares(source: &str) -> Vec<Ware> {
    let row = |line: &str| {
        let line = line.split("--").next()?;
        let (_, rest) = line.split_once(":addItem(")?;
        let (args, _) = rest.split_once(')')?;
        let mut numbers = args.split(',').map(|n| n.trim().parse::<u32>());
        let (item, charges, pays) = (numbers.next()?.ok()?, numbers.next()?.ok()?, numbers.next()?.ok()?);
        Some(Ware { item: u16::try_from(item).ok()?, charges, pays })
    };
    source.lines().filter_map(row).collect()
}

/// Every script under `npc_dir` that carries this NPC's name (`Dark Rodo` is
/// `dark_rodo.lua` or `Dark Rodo.lua`), in a fixed order.
fn scripts(npc_dir: &Path, name: &str) -> Vec<PathBuf> {
    let plain = |s: &str| s.trim().to_lowercase().replace(' ', "_");
    let wanted = format!("{}.lua", plain(name));
    let (mut folders, mut found) = (vec![npc_dir.to_path_buf()], Vec::new());
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if plain(&entry.file_name().to_string_lossy()) == wanted {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// What the NPC of this name deals in; nothing when it has no script or no shop.
/// Where a server keeps several scripts for one name, the first that lists wares
/// is taken.
pub fn wares_of(npc_dir: &Path, name: &str) -> Vec<Ware> {
    scripts(npc_dir, name)
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .map(|bytes| parse_wares(&String::from_utf8_lossy(&bytes)))
        .find(|wares| !wares.is_empty())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_shop_sells_and_buys() {
        let source = r#"local shop = NpcShop("Somebody", 1)
shop:addItem(2854,    20, 0)   -- backpack
shop:addItem( 3327, 0,110 ) -- a mace it buys
-- shop:addItem(1, 2, 3)
shop:addItem(5710, 2000)
shop:addItem(name, 1, 2)
trade:shop(1)
"#;
        let wares = parse_wares(source);
        let expected = vec![Ware { item: 2854, charges: 20, pays: 0 }, Ware { item: 3327, charges: 0, pays: 110 }];
        assert_eq!(wares, expected);
    }
}
