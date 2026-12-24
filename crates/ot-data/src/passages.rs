//! What the server's scripts say about getting through things that the map
//! alone shows as closed.
//!
//! Ladders up and sewer grates down take a player to another floor when used,
//! not when stepped on. Which items those are stands in
//! `scripts/actions/others/teleport.lua`:
//!
//! ```lua
//! local upFloorIds = {1948, 1968}
//! ...
//! action:id(435, 1931, 1948, 1968)
//! ```
//!
//! Every id the action is registered for takes one down a floor, except those
//! in `upFloorIds`, which take one up and a step to the south.
//!
//! Doors stand in the tables of `lib/core/doors.lua`:
//!
//! ```lua
//! KeyDoorTable = {
//!     { lockedDoor = 1628, closedDoor = 1629, openDoor = 1630 },
//! }
//! CustomDoorTable = {
//!     { closedDoor = 6894, openDoor = 6895 },
//! }
//! ```
//!
//! A `closedDoor` of these two tables opens for whoever uses it. Locked doors,
//! and the doors of the other tables (for a quest, for a level), do not.

use crate::DataError;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Passages {
    /// Used, these take one up a floor.
    pub up: Vec<u16>,
    /// Used, these take one down a floor.
    pub down: Vec<u16>,
    /// Closed doors that anyone can open.
    pub doors: Vec<u16>,
    /// The same doors standing open: anyone may close them again.
    pub open_doors: Vec<u16>,
}

/// The numbers between the first `open` after `marker` and the next `close`.
fn numbers_after(source: &str, marker: &str, open: char, close: char) -> Vec<u16> {
    let rest = source.split_once(marker).and_then(|(_, rest)| rest.split_once(open));
    let Some((list, _)) = rest.and_then(|(_, rest)| rest.split_once(close)) else { return Vec::new() };
    list.split(',').filter_map(|word| word.trim().parse().ok()).collect()
}

/// Comments could hold anything; what is left holds only the lists.
fn without_comments(source: &str) -> String {
    source.lines().map(|line| line.split("--").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// Reads the ladder script: which items lead up, which down.
pub fn parse_ladders(source: &str) -> (Vec<u16>, Vec<u16>) {
    let code = without_comments(source);
    let up = numbers_after(&code, "upFloorIds", '{', '}');
    let all = numbers_after(&code, "action:id", '(', ')');
    let down = all.iter().copied().filter(|id| !up.contains(id)).collect();
    (up.into_iter().filter(|id| all.contains(id)).collect(), down)
}

/// Reads the door tables: the closed doors that open for anyone, and what they
/// look like open.
pub fn parse_doors(source: &str) -> (Vec<u16>, Vec<u16>) {
    let code = without_comments(source);
    let (mut doors, mut open, mut table) = (Vec::new(), Vec::new(), "");
    let number_after = |line: &str, key: &str| {
        let (_, rest) = line.split_once(key)?;
        let number = rest.trim_start().strip_prefix('=')?.trim_start();
        number.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u16>().ok()
    };
    for line in code.lines() {
        let line = line.trim();
        // `Name = {` begins a table; a row begins with a brace.
        if let Some((name, rest)) = line.split_once('=') {
            if !line.starts_with('{') && rest.trim_start().starts_with('{') {
                table = name.trim();
            }
        }
        if table != "KeyDoorTable" && table != "CustomDoorTable" {
            continue;
        }
        for (key, list) in [("closedDoor", &mut doors), ("openDoor", &mut open)] {
            if let Some(id) = number_after(line, key).filter(|id| !list.contains(id)) {
                list.push(id);
            }
        }
    }
    (doors, open)
}

/// The ladders, grates and doors of this server; none where it has no such script.
pub fn load(data_dir: &Path) -> Result<Passages, DataError> {
    let read = |file: &str| {
        let path = data_dir.join(file);
        if !path.is_file() {
            return Ok(String::new());
        }
        crate::read_file(&path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    };
    let (up, down) = parse_ladders(&read("scripts/actions/others/teleport.lua")?);
    let (doors, open_doors) = parse_doors(&read("lib/core/doors.lua")?);
    Ok(Passages { up, down, doors, open_doors })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_which_items_take_one_up_and_which_down() {
        let source = "local action = Action()\n\nlocal upFloorIds = {1948, 1968, 5542} -- ladders {1}\n\
                      function action.onUse(player, item)\n\tif table.contains(upFloorIds, item.itemid) then\n\tend\nend\n\n\
                      action:id(435, 1931, 1948, 1968, 5542)\naction:register()\n";
        assert_eq!(parse_ladders(source), (vec![1948, 1968, 5542], vec![435, 1931]));
        assert_eq!(parse_ladders("nothing of the kind"), (vec![], vec![]));
    }

    #[test]
    fn reads_the_doors_that_open_for_anyone_and_no_others() {
        let source = "-- Door tables\nkeysID = { 2967, 2968 }\n\n\
                      KeyDoorTable = {\n\t{ lockedDoor = 1628, closedDoor = 1629, openDoor = 1630 },\n\
                      \t{ lockedDoor = 1631, closedDoor = 1632, openDoor = 1633 }, -- closedDoor = 9\n}\n\n\
                      CustomDoorTable = {\n\t{ closedDoor = 6894, openDoor = 6895 },\n}\n\n\
                      QuestDoorTable = {\n\t{ closedDoor = 1642, openDoor = 1643 },\n}\n\
                      LevelDoorTable = {\n\t{ closedDoor = 1646, openDoor = 1647 },\n}\n";
        assert_eq!(parse_doors(source), (vec![1629, 1632, 6894], vec![1630, 1633, 6895]));
        assert_eq!(parse_doors(""), (vec![], vec![]));
    }
}
