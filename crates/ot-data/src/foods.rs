//! What can be eaten, from the server's food script
//! (`scripts/actions/others/food.lua`): a table of item ids, each with how
//! filling it is and the sound of eating it.

use crate::DataError;
use std::path::Path;

/// One food: the item, and how filling it is (the server feeds a player twelve
/// seconds for every point).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Food {
    pub item: u16,
    pub filling: u32,
}

/// Reads the rows of the script's table: `[3577] = {15, "Munch."}, -- meat`.
pub fn parse(source: &str) -> Vec<Food> {
    let row = |line: &str| {
        let rest = line.trim().strip_prefix('[')?;
        let (id, rest) = rest.split_once(']')?;
        let rest = rest.trim_start().strip_prefix('=')?.trim_start().strip_prefix('{')?;
        let (filling, _) = rest.split_once(',')?;
        Some(Food { item: id.trim().parse().ok()?, filling: filling.trim().parse().ok()? })
    };
    source.lines().filter_map(row).collect()
}

/// The foods of this server; none when it has no such script.
pub fn load(data_dir: &Path) -> Result<Vec<Food>, DataError> {
    let path = data_dir.join("scripts/actions/others/food.lua");
    if !path.is_file() {
        return Ok(Vec::new());
    }
    Ok(parse(&String::from_utf8_lossy(&crate::read_file(&path)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_table_and_nothing_else() {
        let source = r#"local action = Action()

local foods = {
	[3577] = {15, "Munch."}, -- meat
	[3607] = { 9, "Smack." },
	-- [1] = {99, "Not this."},
	[oops] = {1, "No."},
}

function action.onUse(player, item)
	local food = foods[item.itemid]
	player:feed(food[1] * 12)
end
"#;
        let foods = parse(source);
        assert_eq!(foods, vec![Food { item: 3577, filling: 15 }, Food { item: 3607, filling: 9 }]);
    }
}
