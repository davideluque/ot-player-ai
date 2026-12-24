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
///
/// A row alone does not make an item food: the script must also be registered
/// for it (`action:id(3577, 3578, ...)`). Where the script registers ids, an
/// item in the table that is not among them cannot be eaten, and is left out.
pub fn parse(source: &str) -> Vec<Food> {
    let row = |line: &str| {
        let rest = line.trim().strip_prefix('[')?;
        let (id, rest) = rest.split_once(']')?;
        let rest = rest.trim_start().strip_prefix('=')?.trim_start().strip_prefix('{')?;
        let (filling, _) = rest.split_once(',')?;
        Some(Food { item: id.trim().parse().ok()?, filling: filling.trim().parse().ok()? })
    };
    let code = source.lines().filter(|line| !line.trim_start().starts_with("--"));
    let registered: Vec<u16> = code
        .flat_map(|line| line.split(":id(").skip(1))
        .filter_map(|rest| rest.split_once(')'))
        .flat_map(|(ids, _)| ids.split(','))
        .filter_map(|id| id.trim().parse().ok())
        .collect();
    let eaten = |food: &Food| registered.is_empty() || registered.contains(&food.item);
    source.lines().filter_map(row).filter(eaten).collect()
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

    #[test]
    fn what_the_script_is_not_registered_for_is_no_food() {
        // The egg has its row, but using one does nothing on this server.
        let source = r#"local foods = {
	[3577] = {15, "Munch."}, -- meat
	[5678] = {8, "Gulp."}, -- tortoise egg
	[3607] = {9, "Smack."},
}
-- action:id(5678)
action:id(3577, 3607)
action:register()
"#;
        assert_eq!(parse(source), vec![Food { item: 3577, filling: 15 }, Food { item: 3607, filling: 9 }]);
    }
}
