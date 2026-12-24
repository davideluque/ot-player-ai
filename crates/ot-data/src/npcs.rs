//! What a shop NPC sells and buys, from its script under the server's `npc`
//! folder: rows such as `shop:addItem(2854, 20, 0)` (the item, the price the NPC
//! charges, the price it pays; 0 where it does not deal that way).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ware {
    pub item: u16,
    /// What the NPC charges; 0 when it does not sell this.
    pub charges: u32,
    /// What the NPC pays; 0 when it does not buy this.
    pub pays: u32,
}

/// Reads the `shop:addItem(item, charges, pays)` rows of a script. What is
/// commented out, by line or by block, does not count.
pub fn parse_wares(source: &str) -> Vec<Ware> {
    let mut in_block = false;
    let mut uncommented = |line: &str| -> String {
        let mut rest = line;
        let mut kept = String::new();
        loop {
            if in_block {
                let Some((_, after)) = rest.split_once("]]") else { return kept };
                (in_block, rest) = (false, after);
            } else if let Some((before, after)) = rest.split_once("--") {
                kept += before;
                if !after.starts_with("[[") {
                    return kept;
                }
                (in_block, rest) = (true, after);
            } else {
                return kept + rest;
            }
        }
    };
    let row = |line: String| {
        let (_, rest) = line.split_once("shop:addItem(")?;
        let (args, _) = rest.split_once(')')?;
        let mut numbers = args.split(',').map(|n| n.trim().parse::<u32>());
        let (item, charges, pays) = (numbers.next()?.ok()?, numbers.next()?.ok()?, numbers.next()?.ok()?);
        Some(Ware { item: u16::try_from(item).ok()?, charges, pays })
    };
    source.lines().map(&mut uncommented).filter_map(row).collect()
}

/// The NPC scripts of a server, by the name they carry (`Dark Rodo` is
/// `dark_rodo.lua` or `Dark Rodo.lua`).
#[derive(Debug, Default)]
pub struct Scripts {
    by_name: HashMap<String, Vec<PathBuf>>,
}

fn plain(name: &str) -> String {
    name.trim().to_lowercase().replace(' ', "_")
}

impl Scripts {
    /// Looks through everything under the server's `npc` folder, once.
    pub fn index(npc_dir: &Path) -> Self {
        let mut by_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut folders = vec![npc_dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if let Some(name) = entry.file_name().to_string_lossy().strip_suffix(".lua") {
                    by_name.entry(plain(name)).or_default().push(path);
                }
            }
        }
        by_name.values_mut().for_each(|paths| paths.sort());
        Self { by_name }
    }

    /// What the NPC of this name deals in; nothing when it has no script or no
    /// shop. Where a server keeps several scripts for one name, the first that
    /// lists wares is taken.
    pub fn wares_of(&self, name: &str) -> Vec<Ware> {
        let paths = self.by_name.get(&plain(name)).map_or(&[][..], Vec::as_slice);
        paths
            .iter()
            .filter_map(|path| std::fs::read(path).ok())
            .map(|bytes| parse_wares(&String::from_utf8_lossy(&bytes)))
            .find(|wares| !wares.is_empty())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_shop_sells_and_buys() {
        let source = r#"local shop = NpcShop("Somebody", 1)
shop:addItem(2854,    20, 0)   -- backpack
-- shop:addItem(1, 2, 3)
--[[ shop:addItem(4, 5, 6)
shop:addItem(7, 8, 9) ]] shop:addItem( 3327, 0,110 ) -- a mace it buys
shop:addItem(5710, 2000)
shop:addItem(name, 1, 2)
other:addItem(10, 11, 12)
trade:shop(1)
"#;
        let wares = parse_wares(source);
        let expected = vec![Ware { item: 2854, charges: 20, pays: 0 }, Ware { item: 3327, charges: 0, pays: 110 }];
        assert_eq!(wares, expected);
    }
}
