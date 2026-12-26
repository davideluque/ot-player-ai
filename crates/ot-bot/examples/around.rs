//! Draws a piece of the server's map as the bots read it, to see why they do or
//! do not find a way somewhere. Reads only.
//!
//! ```text
//! around PROFILE DATA_DIR MAP_FILE X Y Z [RADIUS]
//! ```
//!
//! `MAP_FILE` may be "" where the folder holds one map only.
//!
//! `.` can be walked on, `#` cannot, `D` a closed door anyone can open, `d` any
//! other door or window, `T` a teleport, `H` a ladder or a grate, and `n s e w v`
//! stairs by the way they lead. Below the drawing, what those tiles hold.

use anyhow::{bail, Result};
use ot_bot::profile::Profile;
use ot_data::items::{flag, floor};
use ot_data::{ItemGroup, ItemKind, Source};
use std::path::Path;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [profile, data, map_file, x, y, z, rest @ ..] = args.as_slice() else {
        bail!("usage: around PROFILE DATA_DIR MAP_FILE X Y Z [RADIUS]");
    };
    let (x, y, z): (u16, u16, u8) = (x.parse()?, y.parse()?, z.parse()?);
    let radius: u16 = rest.first().map_or(Ok(10), |r| r.parse())?;
    let profile = Profile::named(profile)?;
    let mut data = profile.reader().read(&Source { dir: Path::new(data), map_file: Path::new(map_file) })?;
    let (items, ladders, map) = (&data.items, &data.passages, &data.map);
    let mut notes = Vec::new();
    for ty in y.saturating_sub(radius)..=y.saturating_add(radius) {
        let mut row = String::new();
        for tx in x.saturating_sub(radius)..=x.saturating_add(radius) {
            let Some(tile) = map.tiles.get(&(tx, ty, z)) else {
                row.push(' ');
                continue;
            };
            let (mut ground, mut blocked, mut mark) = (false, false, None);
            let safe = tile.flags & ot_data::map::tile_flag::PROTECTION_ZONE != 0;
            for item in &tile.items {
                let Some(kind) = items.get(item.id) else {
                    blocked = true;
                    continue;
                };
                ground |= kind.is_ground();
                blocked |= kind.has(flag::BLOCK_SOLID) || kind.has(flag::BLOCK_PATHFIND);
                let stairs = [
                    (floor::DOWN, 'v'),
                    (floor::NORTH, 'n'),
                    (floor::SOUTH, 's'),
                    (floor::EAST, 'e'),
                    (floor::WEST, 'w'),
                    (floor::SOUTH_ALT, 'S'),
                    (floor::EAST_ALT, 'E'),
                ];
                let special = if let Some((_, c)) = stairs.into_iter().find(|(bit, _)| kind.floor & bit != 0) {
                    Some(c)
                } else if ladders.up.contains(&item.id) || ladders.down.contains(&item.id) {
                    Some('H')
                } else if kind.kind == ItemKind::Teleport || item.teleport_to.is_some() {
                    Some('T')
                } else if ladders.doors.contains(&item.id) {
                    Some('D')
                } else if kind.kind == ItemKind::Door || kind.group == ItemGroup::Door {
                    Some('d')
                } else if kind.floor_change || item.action_id != 0 || item.unique_id != 0 {
                    Some('?')
                } else {
                    None
                };
                if let Some(c) = special {
                    mark = Some(c);
                    notes.push(format!(
                        "{c} {tx},{ty},{z}: {} {} action {} unique {} to {:?}",
                        item.id,
                        items.name(item.id),
                        item.action_id,
                        item.unique_id,
                        item.teleport_to
                    ));
                }
            }
            // ':' is open ground in a protection zone.
            let open = if safe { ':' } else { '.' };
            row.push(mark.unwrap_or(if ground && !blocked { open } else { '#' }));
        }
        println!("{ty:5} {row}");
    }
    println!("{}", notes.join("\n"));
    let know = ot_bot::knowledge::Knowledge::from_data(&mut data, profile.rules());
    let here = ot_game::Position::new(x, y, z);
    let (patches, lands) = know.sizes();
    println!(
        "{patches} patches in {lands} lands on the whole map; the last patch number there is room for: {}",
        u16::MAX
    );
    println!("land {} at {x},{y},{z}", know.region(here));
    for link in know.links().filter(|link| link.at.z.abs_diff(z) <= 1 && link.at.distance(here) <= u32::from(radius)) {
        let (at, to) = (link.at, link.to);
        println!(
            "way {},{},{} (land around {:?}) -> {},{},{} (land {}) {:?}",
            at.x,
            at.y,
            at.z,
            ot_game::Direction::ALL
                .into_iter()
                .filter_map(|dir| at.step(dir))
                .map(|p| know.region(p))
                .filter(|r| *r != 0)
                .collect::<std::collections::BTreeSet<u16>>(),
            to.x,
            to.y,
            to.z,
            know.region(to),
            link.how
        );
    }
    Ok(())
}
