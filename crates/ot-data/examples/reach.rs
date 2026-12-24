//! Development tool: what can be reached on foot from a point, with and without doors.
use ot_data::items::flag;
use ot_data::{tfs, ItemKind};
use std::collections::{HashSet, VecDeque};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = Path::new(&args[0]);
    let start: (u16, u16, u8) = (args[1].parse()?, args[2].parse()?, args[3].parse()?);
    let items = tfs::items::load(&data.join("items/items.otb"))?;
    let map = tfs::map::load(&data.join("world/world.otbm"), &items)?;
    let spawns = tfs::spawns::load(&data.join("world").join(&map.spawn_file))?;
    for with_doors in [false, true] {
        let ok = |p: &(u16, u16, u8)| {
            let Some(tile) = map.tiles.get(p) else { return false };
            let mut ground = false;
            for item in &tile.items {
                let Some(t) = items.get(item.id) else { return false };
                ground |= t.is_ground();
                let door = t.kind == ItemKind::Door
                    && tile.house_id == 0
                    && item.action_id == 0
                    && item.unique_id == 0
                    && items.name(item.id) == "closed door";
                if t.has(flag::BLOCK_SOLID) && !(with_doors && door) {
                    return false;
                }
                if t.has(flag::BLOCK_PATHFIND) && !(with_doors && door)
                    || t.floor_change
                    || matches!(t.kind, ItemKind::Teleport | ItemKind::MagicField)
                    || item.teleport_to.is_some()
                {
                    return false;
                }
            }
            ground
        };
        let mut seen: HashSet<(u16, u16, u8)> = HashSet::from([start]);
        let mut queue = VecDeque::from([start]);
        while let Some(p) = queue.pop_front() {
            for (dx, dy) in [(0i32, -1i32), (1, 0), (0, 1), (-1, 0)] {
                let n = ((i32::from(p.0) + dx) as u16, (i32::from(p.1) + dy) as u16, p.2);
                if ok(&n) && seen.insert(n) {
                    queue.push_back(n);
                }
            }
        }
        let near = |p: (u16, u16, u8)| {
            (-3i32..=3).any(|dx| {
                (-3i32..=3).any(|dy| seen.contains(&((i32::from(p.0) + dx) as u16, (i32::from(p.1) + dy) as u16, p.2)))
            })
        };
        println!("doors {with_doors}: {} tiles reachable from {start:?}", seen.len());
        for s in spawns.iter().filter(|s| s.is_npc && s.pos.2 == start.2) {
            println!(
                "  npc {:14} {:?} kind {:?} reachable-next-to: {}",
                s.name,
                s.pos,
                tfs::npcs::npc_kind(&data.join("npc"), &s.name),
                near(s.pos)
            );
        }
        let lockers: Vec<_> = map
            .tiles
            .iter()
            .filter(|(p, t)| p.2 == start.2 && t.items.iter().any(|i| i.depot_id.is_some()))
            .map(|(p, _)| p)
            .collect();
        println!(
            "  depot lockers reachable-next-to: {}/{}",
            lockers.iter().filter(|p| near(**p)).count(),
            lockers.len()
        );
        for t in &map.towns {
            println!("  temple {} reachable: {}", t.name, seen.contains(&t.temple));
        }
        let doors: Vec<_> = seen
            .iter()
            .filter(|p| {
                map.tiles
                    .get(p)
                    .unwrap()
                    .items
                    .iter()
                    .any(|i| items.get(i.id).is_some_and(|t| t.kind == ItemKind::Door))
            })
            .collect();
        println!("  door tiles inside the reachable area: {}", doors.len());
    }
    Ok(())
}
