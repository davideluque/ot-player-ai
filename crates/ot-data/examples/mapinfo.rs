//! A development tool: prints what a server's map holds, and a picture of one area.
//!
//!     cargo run --release -p ot-data --example mapinfo -- /path/to/data [x y z [radius]]

use ot_data::items::flag;
use ot_data::tfs;
use std::collections::BTreeMap;
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = Path::new(args.first().ok_or("usage: mapinfo DATA_DIR [x y z [radius]]")?);
    let items = tfs::items::load(&data.join("items/items.otb"))?;
    let map = tfs::map::load(&data.join("world/world.otbm"), &items)?;
    println!(
        "{}x{}, {} tiles, spawns in {:?}, houses in {:?}",
        map.width,
        map.height,
        map.tiles.len(),
        map.spawn_file,
        map.house_file
    );
    for town in &map.towns {
        println!("town {} {:?} temple {:?}", town.id, town.name, town.temple);
    }
    for (name, at) in &map.waypoints {
        println!("waypoint {name:?} {at:?}");
    }
    let mut floors: BTreeMap<u8, usize> = BTreeMap::new();
    let (mut teleports, mut depots, mut scripted, mut unknown) = (0, 0, 0, 0);
    for (pos, tile) in map.tiles.iter() {
        *floors.entry(pos.2).or_default() += 1;
        for item in &tile.items {
            teleports += usize::from(item.teleport_to.is_some());
            depots += usize::from(item.depot_id.is_some());
            scripted += usize::from(item.action_id != 0 || item.unique_id != 0);
            unknown += usize::from(items.get(item.id).is_none());
        }
    }
    println!("tiles per floor: {floors:?}");
    let mut lockers: Vec<_> = map
        .tiles
        .iter()
        .flat_map(|(pos, tile)| tile.items.into_iter().filter_map(move |i| i.depot_id.map(|d| (d, pos, i.id))))
        .collect();
    lockers.sort();
    println!("depot lockers (town, position, item): {lockers:?}");
    println!(
        "{teleports} teleports, {depots} depot lockers, {scripted} scripted items, {unknown} items not in items.otb"
    );
    if let [_, x, y, z, rest @ ..] = &args[..] {
        let (cx, cy, z): (i32, i32, u8) = (x.parse()?, y.parse()?, z.parse()?);
        let r: i32 = rest.first().map_or(Ok(20), |r| r.parse())?;
        let mut notes = Vec::new();
        for y in cy - r..=cy + r {
            let row: String = (cx - r * 2..=cx + r * 2)
                .map(|x| {
                    let Some(tile) = map.tiles.get(&(x as u16, y as u16, z)) else { return ' ' };
                    let kind = |f: u32| tile.items.iter().any(|i| items.get(i.id).is_some_and(|t| t.has(f)));
                    if let Some(item) = tile.items.iter().find(|i| {
                        i.teleport_to.is_some()
                            || i.depot_id.is_some()
                            || i.action_id != 0
                            || i.unique_id != 0
                            || i.house_door_id.is_some()
                    }) {
                        notes.push(format!(
                            "({x},{y}) item {} aid {} uid {} tp {:?} depot {:?} door {:?}",
                            item.id,
                            item.action_id,
                            item.unique_id,
                            item.teleport_to,
                            item.depot_id,
                            item.house_door_id
                        ));
                        if item.depot_id.is_some() {
                            'D'
                        } else if item.teleport_to.is_some() {
                            'T'
                        } else if item.house_door_id.is_some() {
                            'H'
                        } else {
                            '*'
                        }
                    } else if kind(flag::BLOCK_SOLID) {
                        '#'
                    } else if kind(flag::BLOCK_PATHFIND) {
                        '~'
                    } else if tile.house_id != 0 {
                        'h'
                    } else if tile.is_protection_zone() {
                        '.'
                    } else {
                        ','
                    }
                })
                .collect();
            println!("{y:5} {row}");
        }
        for note in notes.iter().take(60) {
            println!("{note}");
        }
    }
    Ok(())
}
