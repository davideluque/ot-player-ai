//! The NPC scripts: one flat folder. An NPC is called what its script says, not
//! what the file is called. What it is there for shows in what it can do: one that
//! runs a bank calls `parseBank`, one that trades has a shop, a sailor says so.
//!
//! ```lua
//! npcConfig.shop = {
//!     { itemName = "ham", clientId = 3582, buy = 8 },
//!     { itemName = "vial", clientId = 2874, sell = 5 },
//! }
//! ```
//!
//! `buy` is what a player pays, `sell` what a player gets. Some scripts keep the
//! rows in tables of their own and put them into the shop one by one.
//!
//! A captain has a line for each passage: `addTravelKeyword("carlin", 110,
//! Position(32387, 31820, 6))`. Some have a condition behind it, a quest or the
//! like: those passages are nothing to count on, and left out.

use crate::npcs::{Npc, Sail, Ware};
use crate::tfs::lua_table::{self, Table, Value};
use crate::DataError;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    /// The name the spawn file knows it by: "Junkar (Thais)".
    pub name: String,
    /// The name players see over its head: "Junkar".
    pub shown: String,
    pub npc: Npc,
}

fn quoted(text: &str) -> Option<&str> {
    text.trim_start().strip_prefix('"')?.split_once('"').map(|(name, _)| name)
}

/// The text a script gives to `local <name> = "..."`.
fn local_text<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    source.lines().find_map(|line| {
        let (left, right) = line.trim().strip_prefix("local ")?.split_once('=')?;
        (left.trim() == name).then(|| quoted(right)).flatten()
    })
}

/// Every row of goods in a table, however deep it lies.
fn goods(table: &Table, wares: &mut Vec<Ware>) {
    let whole = |key: &str| table.number(key).map_or(0, |n| n.max(0.0) as u32);
    // What needs a quest first is nothing to count on.
    let for_anybody = !table.named.iter().any(|(key, _)| key.starts_with("storage"));
    if let Some(item) = table.number("clientId").and_then(|id| u16::try_from(id as u32).ok()) {
        let ware = Ware { item, charges: whole("buy"), pays: whole("sell") };
        if for_anybody && (ware.charges, ware.pays) != (0, 0) && !wares.contains(&ware) {
            wares.push(ware);
        }
        return;
    }
    for value in table.list.iter().chain(table.named.iter().map(|(_, value)| value)) {
        if let Value::Table(inner) = value {
            goods(inner, wares);
        }
    }
}

fn wares(source: &str) -> Vec<Ware> {
    let mut wares = Vec::new();
    for (key, value) in lua_table::assignments(source, "npcConfig") {
        if let ("shop", Value::Table(shop)) = (key.as_str(), &value) {
            // A second list takes the place of the first.
            wares.clear();
            goods(shop, &mut wares);
        }
    }
    if source.contains("table.insert(npcConfig.shop") {
        for (name, table) in lua_table::local_tables(source) {
            if source.contains(&format!("pairs({name})")) {
                goods(&table, &mut wares);
            }
        }
    }
    wares
}

/// The passages anybody can buy.
fn sails(source: &str) -> Vec<Sail> {
    const CALL: &str = "addTravelKeyword(";
    let defined = source.lines().find_map(|line| line.trim().strip_prefix("local function ")?.strip_prefix(CALL));
    let Some((takes, _)) = defined.and_then(|rest| rest.split_once(')')) else { return Vec::new() };
    let takes: Vec<&str> = takes.split(',').map(str::trim).collect();
    if !takes.starts_with(&["keyword", "cost", "destination"]) || source.contains("premium = true") {
        return Vec::new();
    }
    let calls: Vec<&str> = source.split(CALL).collect();
    let passage = |before: &str, call: &str| {
        if before.rsplit('\n').next().is_some_and(|line| line.contains("--")) {
            return None;
        }
        let word = quoted(call)?;
        let rest = call.trim_start().get(word.len() + 2..)?.trim_start().strip_prefix(',')?;
        let (price, rest) = rest.split_once(',')?;
        let (spot, rest) = rest.trim_start().strip_prefix("Position(")?.split_once(')')?;
        let spot: Vec<u16> = spot.split(',').filter_map(|n| n.trim().parse().ok()).collect();
        let [x, y, z] = spot[..] else { return None };
        // What follows is something that happens on the way, or what has to be
        // done first. Only a passage that surely has no condition counts.
        let free = rest.trim_start().starts_with(')')
            || (takes.get(3) == Some(&"action")
                && rest.trim_start().strip_prefix(',').is_some_and(|more| more.trim_start().starts_with("function"))
                && !call.contains("end, "));
        free.then_some(Sail {
            word: word.to_string(),
            price: price.trim().parse().ok()?,
            to: (x, y, u8::try_from(z).ok()?),
        })
    };
    calls.windows(2).filter_map(|pair| passage(pair[0], pair[1])).collect()
}

/// Reads one script. `None` when it makes no NPC with a name of its own.
pub fn parse(source: &str) -> Option<Script> {
    let (_, made) = source.split_once("Game.createNpcType(")?;
    let name = quoted(made).or_else(|| local_text(source, made.split_once(')')?.0.trim()))?.trim().to_string();
    let shown = lua_table::assignments(source, "npcConfig").into_iter().find_map(|(key, value)| match value {
        Value::Text(text) if key == "name" => Some(text),
        _ => None,
    });
    let wares = wares(source);
    let kind = if source.contains("parseBank(") || source.contains("player:depositMoney(") {
        Some("bank")
    } else if !wares.is_empty() {
        Some("shop")
    } else if source.contains("profession = \"sailor\"") {
        Some("travel")
    } else {
        None
    };
    Some(Script {
        shown: shown.unwrap_or_else(|| name.clone()),
        name,
        npc: Npc { kind: kind.map(str::to_string), wares, sails: sails(source) },
    })
}

/// Every NPC of the folder, by the name the spawn file knows it by, in lower case.
pub fn load(dir: &Path) -> Result<HashMap<String, Script>, DataError> {
    let entries = std::fs::read_dir(dir).map_err(|source| DataError::Io { path: dir.display().to_string(), source })?;
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    let mut scripts = HashMap::new();
    for path in paths.iter().filter(|path| path.extension().is_some_and(|x| x == "lua")) {
        if let Some(script) = parse(&String::from_utf8_lossy(&crate::read_file(path)?)) {
            scripts.insert(script.name.to_lowercase(), script);
        }
    }
    if scripts.is_empty() {
        return Err(DataError::format(format!("no NPC script in {}", dir.display())));
    }
    Ok(scripts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "local internalNpcName = \"Mirabel\"\nlocal npcType = Game.createNpcType(internalNpcName)\n\
                        npcConfig.name = internalNpcName\n";

    #[test]
    fn reads_a_shop_and_leaves_out_what_needs_a_quest() {
        let script = parse(&format!(
            "{HEAD}npcConfig.shop = {{ -- Sellable items\n\t{{ itemName = \"ham\", clientId = 3582, buy = 8 }},\n\
             \t{{ itemName = \"vial\", clientId = 2874, sell = 5, count = 0 }},\n\
             \t{{ itemName = \"drum\", clientId = 2966, buy = 1000, storageKey = tomes, storageValue = 6 }},\n}}\n"
        ))
        .unwrap();
        assert_eq!((script.name.as_str(), script.shown.as_str()), ("Mirabel", "Mirabel"));
        assert_eq!(script.npc.kind.as_deref(), Some("shop"));
        assert_eq!(
            script.npc.wares,
            [Ware { item: 3582, charges: 8, pays: 0 }, Ware { item: 2874, charges: 0, pays: 5 }]
        );
    }

    #[test]
    fn reads_a_shop_filled_from_tables_of_its_own() {
        let script = parse(&format!(
            "{HEAD}local itemsTable = {{\n\t[\"food\"] = {{\n\t\t{{ itemName = \"ham\", clientId = 3582, buy = 8 }},\n\
             \t}},\n}}\nlocal gifts = {{\n\t{{ itemName = \"ring\", clientId = 3004, sell = 9 }},\n}}\n\
             npcConfig.shop = {{}}\nfor _, categoryTable in pairs(itemsTable) do\n\
             \tfor _, itemTable in ipairs(categoryTable) do\n\t\ttable.insert(npcConfig.shop, itemTable)\n\tend\nend\n"
        ))
        .unwrap();
        assert_eq!(script.npc.wares, [Ware { item: 3582, charges: 8, pays: 0 }], "the gifts are not for sale");
    }

    #[test]
    fn the_last_of_two_shops_in_one_script_is_the_one_it_has() {
        let script = parse(&format!(
            "{HEAD}npcConfig.shop = {{\n\t{{ itemName = \"vial\", clientId = 2874, sell = 5 }},\n}}\n\
             npcConfig.shop = {{\n\t{{ itemName = \"ham\", clientId = 3582, buy = 8 }},\n}}\n"
        ))
        .unwrap();
        assert_eq!(script.npc.wares, [Ware { item: 3582, charges: 8, pays: 0 }]);
    }

    #[test]
    fn a_banker_and_a_sailor_are_known_by_what_they_do() {
        let kind = |body: &str| parse(&format!("{HEAD}{body}")).unwrap().npc.kind;
        assert_eq!(kind("npc:parseBank(message, npc, creature, npcHandler)\n").as_deref(), Some("bank"));
        assert_eq!(kind("if player:depositMoney(count[playerId]) then\nend\n").as_deref(), Some("bank"), "by itself");
        assert_eq!(kind("npcConfig.flags = {\n\tprofession = \"sailor\",\n}\n").as_deref(), Some("travel"));
        // Many a script calls its NPC a banker that has no bank.
        assert_eq!(kind("npcConfig.flags = {\n\tprofession = \"banker\",\n}\n"), None);
        assert_eq!(parse("local x = 1\n"), None);
    }

    #[test]
    fn a_captain_sells_passages_and_those_with_a_condition_are_left_out() {
        let sails = |takes: &str, body: &str| {
            let script = format!("{HEAD}local function addTravelKeyword({takes})\nend\n{body}");
            let sails = parse(&script).unwrap().npc.sails;
            sails.into_iter().map(|sail| (sail.word, sail.price, sail.to)).collect::<Vec<_>>()
        };
        let lines = "addTravelKeyword(\"port ann\", 110, Position(100, 200, 6), function(player)\n\tif quest then\n\t\tdo_it()\n\tend\nend)\n\
                     addTravelKeyword(\"the 'dell\", 130, Position(300, 200, 7))\n\
                     addTravelKeyword(\"far\", 200, Position(500, 200, 6), nil, function(player)\n\treturn false\nend)\n\
                     --addTravelKeyword(\"gone\", 5, Position(600, 200, 6))\n";
        let ann = ("port ann".to_string(), 110, (100, 200, 6));
        let dell = ("the 'dell".to_string(), 130, (300, 200, 7));
        assert_eq!(sails("keyword, cost, destination, action, condition", lines), [ann, dell.clone()]);
        // The same words, but what follows the place is a condition.
        assert_eq!(sails("keyword, cost, destination, condition", lines), [dell]);
        assert_eq!(sails("keyword, text, cost, destination", lines), []);
    }

    #[test]
    fn players_may_see_another_name_than_the_spawn_file_has() {
        let script = parse("local npcType = Game.createNpcType(\"Junk (Town)\")\nnpcConfig.name = \"Junk\"\n").unwrap();
        assert_eq!((script.name.as_str(), script.shown.as_str()), ("Junk (Town)", "Junk"));
    }
}
