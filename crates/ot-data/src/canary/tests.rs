use super::*;
use crate::map::MapTile;
use std::collections::HashSet;

/// A small server, as its folders look.
fn server(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ot-data-canary-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |file: &str, bytes: &[u8]| {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    let items = appearances::write(&[
        (410, &[(1, Some(100)), (14, None)]),
        (1948, &[(13, None), (14, None)]),
        (3582, &[(6, None), (18, None)]),
    ]);
    write("data/items/appearances.dat", &items);
    write(
        "data/items/items.xml",
        br#"<items><item id="1948" name="ladder"><attribute key="type" value="ladder"/></item>
<item id="3582" name="ham"/></items>"#,
    );
    write("data/scripts/actions/items/ladder_up.lua", b"ladder:id(435, unpack(ladderTable))\n");
    write("data/libs/tables/doors.lua", b"KeyDoorTable = {\n\t{ lockedDoor = 1, closedDoor = 2, openDoor = 3 },\n}\n");
    write("data/scripts/actions/items/foods.lua", b"local foods = {\n\t[3582] = { 30, \"Chomp.\" }, -- ham\n}\n");
    write("data/XML/outfits.xml", br#"<outfits><outfit type="0" looktype="136" name="Citizen"/></outfits>"#);
    write(
        "data/scripts/spells/healing/light_healing.lua",
        b"local spell = Spell(\"instant\")\nspell:words(\"exura\")\nspell:register()\n",
    );
    write(
        "data/scripts/runes/bolt.lua",
        br#"combat:setParameter(COMBAT_PARAM_TYPE, COMBAT_HOLYDAMAGE)
local rune = Spell("rune")
rune:id(12)
rune:runeId(456)
rune:name("bolt rune")
rune:group("attack")
rune:level(27)
rune:magicLevel(4)
rune:vocation("paladin;true", "royal paladin;true")
rune:allowFarUse(true)
rune:needTarget(true)
rune:cooldown(2 * 1000)
rune:groupCooldown(1000)
rune:register()"#,
    );
    write(
        "data-town/monster/mammals/rat.lua",
        br#"local mType = Game.createMonsterType("Rat")
local monster = {}
monster.maxHealth = 20
monster.elements = {
    { type = COMBAT_HOLYDAMAGE, percent = 50 },
    { type = COMBAT_ICEDAMAGE, percent = -10 },
    { type = COMBAT_LIFEDRAIN, percent = 100 },
}"#,
    );
    write(
        "data-town/monster/nostalgia/old_rat.lua",
        b"local mType = Game.createMonsterType(\"Old Rat\")\nmonster.name = \"Rat\"\nmonster.maxHealth = 15\n",
    );
    for (file, name, shown, wares) in [
        ("mirabel", "Mirabel", "Mirabel", "{ itemName = \"ham\", clientId = 3582, buy = 8 }"),
        ("junk_town", "Junk (Town)", "Junk", "{ itemName = \"ham\", clientId = 3582, sell = 1 }"),
        ("junk_mines", "Junk (Mines)", "Junk", "{ itemName = \"ham\", clientId = 3582, sell = 2 }"),
    ] {
        let script = format!(
            "local npcType = Game.createNpcType(\"{name}\")\nnpcConfig.name = \"{shown}\"\nnpcConfig.shop = {{\n\t{wares},\n}}\n"
        );
        write(&format!("data-town/npc/{file}.lua"), script.as_bytes());
    }
    let mut map = Map::default();
    map.towns.push(crate::map::Town { id: 8, name: "Town".into(), temple: (100, 100, 7) });
    for x in 100..104 {
        map.tiles.insert((x, 100, 7), MapTile { items: vec![MapItem::new(410)], ..MapTile::default() });
    }
    write("data-town/world/town.otbm", &tfs::map::to_otbm(&map));
    write("data-town/world/town.world.json", br#"{"layers": [{"file": "layers/doors.json", "enabled": true}, {"file": "not/there.json", "enabled": false}]}"#);
    write("data-town/world/layers/doors.json", br#"{"objects": [
{"attributes": {"aid": 5}, "source": {"mode": "map", "selector": {"itemId": 410, "part": "ground", "position": {"x": 101, "y": 100, "z": 7}}}},
{"source": {"mode": "create", "itemId": 1948, "placement": {"position": {"x": 102, "y": 100, "z": 7}}}}]}"#);
    write(
        "data-town/world/town-monster.xml",
        br#"<monsters><monster centerx="100" centery="100" centerz="7" radius="2"><monster name="Rat" x="1" y="0" z="7"/><monster name="Old Rat" x="2" y="0" z="7"/></monster></monsters>"#,
    );
    write(
        "data-town/world/town-npc.xml",
        br#"<npcs><npc centerx="50" centery="60" centerz="7" radius="1"><npc name="Mirabel" x="0" y="0" z="7"/></npc>
<npc centerx="70" centery="60" centerz="7" radius="1"><npc name="Junk (Town)" x="0" y="0" z="7"/><npc name="Junk (Mines)" x="5" y="0" z="7"/></npc></npcs>"#,
    );
    dir
}

fn read(dir: &Path) -> Result<GameData, DataError> {
    Canary.read(&Source { dir, map_file: Path::new("") })
}

#[test]
fn only_recipe_items_and_literal_costs_of_addon_scripts_are_ingredients() {
    let dir = server("ingredients");
    assert!(read(&dir).unwrap().ingredients.is_empty());
    std::fs::write(dir.join("data/XML/imbuements.xml"),
        r#"<imbuements><imbuement><attribute key="item" value="41"/><attribute key="effect" value="42"/></imbuement></imbuements>"#).unwrap();
    let npc = dir.join("data-town/npc");
    std::fs::write(
        npc.join("tailor.lua"),
        "p:removeItem(43, 2) p:removeItem(id, 1) p:addOutfitAddon(1,1) -- p:removeItem(44,1)",
    )
    .unwrap();
    std::fs::write(npc.join("other.lua"), "p:removeItem(45, 1) -- p:addOutfitAddon(1,1)").unwrap();
    assert_eq!(read(&dir).unwrap().ingredients, HashSet::from([41, 43]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reads_both_folders_of_a_server() {
    let dir = server("whole");
    let data = read(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((data.items.len(), data.items.name(3582)), (3, "ham"));
    let rat = data.monsters.get("rat").unwrap();
    assert_eq!((rat.health, rat.elements["holy"], rat.elements["ice"]), (20, 50, -10));
    assert_eq!(rat.elements["lifedrain"], 100);
    let [rune] = data.spells.runes.as_slice() else { panic!("expected one rune") };
    assert_eq!((rune.rune_id, rune.level, rune.magic_level), (456, 27, 4));
    assert_eq!(rune.vocations, ["paladin", "royal paladin"]);
    assert_eq!((rune.cooldown_ms, rune.group_cooldown_ms), (2000, 1000));
    assert!(rune.need_target && rune.far_use && rune.strikes_one());
    assert_eq!(rune.damage, "holy");
    assert_eq!((data.passages.up.as_slice(), data.passages.down.as_slice()), (&[1948][..], &[435][..]));
    assert_eq!((data.passages.doors.as_slice(), data.passages.open_doors.as_slice()), (&[2][..], &[3][..]));
    assert_eq!((data.foods.len(), data.spells.iter().count(), data.looks.len()), (1, 1, 1));
    assert_eq!((data.map.tiles.len(), data.map.towns[0].id, data.map_id.len()), (4, 8, 16));
    let tile = |x| data.map.tiles.get(&(x, 100, 7)).unwrap();
    assert_eq!([100, 101, 102].map(|x| tile(x).flags), [0, tile_flag::SCRIPTED, 0]);
    assert_eq!(tile(102).items, [MapItem::new(410), MapItem::new(1948)], "a ladder put there by a layer");
    let names: Vec<_> = data.spawns.iter().map(|s| (s.name.as_str(), s.is_npc, s.pos)).collect();
    assert_eq!(
        names,
        [
            ("Rat", false, (101, 100, 7)),
            ("Rat", false, (102, 100, 7)),
            ("Mirabel", true, (50, 60, 7)),
            ("Junk", true, (70, 60, 7)),
            ("Junk (Mines)", true, (75, 60, 7)),
        ]
    );
    assert_eq!((data.npcs.wares("Junk")[0].pays, data.npcs.wares("Junk (Mines)")[0].pays), (1, 2));
    assert!(data.items.has_quivers(), "bows shoot out of a quiver there");
}

#[test]
fn stairs_that_send_a_player_back_are_scripted_even_without_a_mark_on_the_map() {
    let dir = server("stairs");
    let folder = dir.join("data-town/scripts/movements/town");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("stairs.lua"),
        br#"local back = MoveEvent()
function back.onStepIn(creature, item, position, fromPosition)
    creature:teleportTo(fromPosition)
    return true
end
back:type("stepin")
back:id(700, 1948)
back:register()

local hint = MoveEvent()
function hint.onStepIn(creature, item, position, fromPosition)
    -- creature:teleportTo(fromPosition)
    return true
end
hint:id(410)
hint:register()
"#,
    )
    .unwrap();
    let folders = Folders::find(&Source { dir: &dir, map_file: Path::new("") }).unwrap();
    // Give the ground and the item added by the layer the same change of floor.
    let items = ItemTypes::from_types([410, 1948].map(|id| crate::ItemType {
        id,
        floor_change: true,
        floor: crate::items::floor::NORTH,
        ..Default::default()
    }));
    let (map, _) = read_map(&folders, &items).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let flags = |x| map.tiles.get(&(x, 100, 7)).unwrap().flags;
    assert_eq!([100, 101, 102].map(flags), [0, tile_flag::SCRIPTED, tile_flag::SCRIPTED]);
}

#[test]
fn whatever_is_missing_or_empty_is_an_error_that_names_it() {
    for (file, empty) in [
        ("data/items/appearances.dat", ""),
        ("data/items/items.xml", "<items/>"),
        ("data/scripts/actions/items/ladder_up.lua", ""),
        ("data/libs/tables/doors.lua", ""),
        ("data/scripts/actions/items/foods.lua", ""),
        ("data/XML/outfits.xml", "<outfits/>"),
        ("data/scripts/spells/healing/light_healing.lua", ""),
        ("data-town/world/town-monster.xml", "<monsters/>"),
        ("data-town/world/town-npc.xml", "<npcs/>"),
        ("data-town/world/town.world.json", "{\"layers\": []}"),
        ("data-town/world/layers/doors.json", "{\"objects\": []}"),
        ("data-town/world/town.otbm", ""),
    ] {
        let dir = server("empty");
        std::fs::write(dir.join(file), empty).unwrap();
        assert!(read(&dir).is_err(), "{file} is empty, and nobody minds");
        std::fs::remove_file(dir.join(file)).unwrap();
        assert!(read(&dir).is_err(), "{file} is not there, and nobody minds");
        std::fs::remove_dir_all(&dir).unwrap();
    }
    let dir = server("none");
    std::fs::remove_dir_all(dir.join("data")).unwrap();
    assert!(read(&dir).unwrap_err().to_string().contains("no folder \"data\""));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// With `OT_CANARY` naming the folder of a real server:
/// `cargo test -p ot-data canary -- --ignored --nocapture`.
#[test]
#[ignore = "needs a Canary server's files, which are no part of this repository"]
fn a_real_server_is_read_whole() {
    let dir = PathBuf::from(std::env::var("OT_CANARY").expect("OT_CANARY names the folder"));
    let folders = Folders::find(&Source { dir: &dir, map_file: Path::new("") }).unwrap();
    let mut data = read_files(&folders).unwrap();
    let start = std::time::Instant::now();
    (data.map, data.map_id) = read_map(&folders, &data.items).unwrap();
    let (mut houses, mut scripted, mut safe) = (0, 0, 0);
    data.map.tiles.each(|_, tile| {
        houses += usize::from(tile.house_id != 0);
        scripted += usize::from(tile.flags & tile_flag::SCRIPTED != 0);
        safe += usize::from(tile.is_protection_zone());
    });
    println!(
        "map read in {:?}: {} tiles, {houses} in houses, {scripted} scripted, {safe} safe; {} towns",
        start.elapsed(),
        data.map.tiles.len(),
        data.map.towns.len()
    );
    assert_eq!((data.map.tiles.len(), houses, data.map.towns.len()), (17_863_222 + 109_539, 109_539, 30));
    let thais = data.map.towns.iter().find(|town| town.name == "Thais").unwrap();
    assert_eq!((thais.id, thais.temple), (8, (32369, 32241, 7)));
    let depots = data
        .map
        .tiles
        .special()
        .filter(|((x, y, _), item)| item.depot_id.is_some() && x.abs_diff(32349) < 60 && y.abs_diff(32225) < 60);
    println!("depots near Thais: {:?}", depots.map(|(at, item)| (at, item.id, item.depot_id)).collect::<Vec<_>>());
    let (people, beasts): (Vec<_>, Vec<_>) = data.spawns.iter().partition(|spawn| spawn.is_npc);
    let kinds: HashSet<String> = beasts.iter().map(|spawn| spawn.name.to_lowercase()).collect();
    let unknown: Vec<_> = kinds.iter().filter(|kind| data.monsters.get(kind).is_none()).collect();
    let of_kind = |kind: &str| data.npcs.iter().filter(|(_, npc)| npc.kind.as_deref() == Some(kind)).count();
    let strangers: Vec<_> = people.iter().filter(|s| data.npcs.get(&s.name).is_none()).map(|s| &s.name).collect();
    println!(
        "{} items; {} monsters of {} kinds, unknown {unknown:?}; {} NPCs, without a script {strangers:?}; \
         {} shops, {} banks, {} sailors; {} spells; {} foods; {} looks; {} ladders, {} doors",
        data.items.len(),
        beasts.len(),
        kinds.len(),
        people.len(),
        of_kind("shop"),
        of_kind("bank"),
        of_kind("travel"),
        data.spells.iter().count(),
        data.foods.len(),
        data.looks.len(),
        data.passages.up.len(),
        data.passages.doors.len(),
    );
    let layers = world::load(&folders.beside_map(".world.json")).unwrap();
    println!("{} tiles with a script, {} items added", layers.scripted.len(), layers.added.len());
    assert_eq!(data.items.len(), 42_107);
    assert_eq!((beasts.len(), people.len()), (83_286, 1_008));
    // As the spawn file names them; to players some are one more of another kind.
    let named = tfs::spawns::load(&folders.beside_map("-monster.xml")).unwrap();
    assert_eq!(named.iter().map(|spawn| spawn.name.to_lowercase()).collect::<HashSet<_>>().len(), 897);
    assert!(unknown.is_empty() && strangers.is_empty());
    assert!(of_kind("bank") >= 20 && of_kind("shop") >= 250);
}
