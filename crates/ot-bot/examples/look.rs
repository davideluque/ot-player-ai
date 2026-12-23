//! A development tool: logs one configured bot in, prints what it sees and how the
//! server answers a few simple actions, then logs out.
//!
//!     cargo run --example look -- config.toml "Character Name" [turn] [say] [walk]

use anyhow::{anyhow, Context, Result};
use ot_bot::config::Config;
use ot_bot::net::{Connection, Credentials, Layout};
use ot_bot::world::{Entry, World};
use ot_data::ItemTypes;
use ot_protocol::game::client::Speech;
use ot_protocol::game::server::ServerMsg;
use ot_protocol::game::{ClientMsg, GameParser};
use ot_protocol::rsa::RsaPublicKey;
use ot_protocol::Direction;
use std::rc::Rc;
use std::time::{Duration, Instant};

async fn listen(
    conn: &mut Connection,
    parser: &mut GameParser,
    world: &mut World,
    items: &ItemTypes,
    start: Instant,
    quiet: bool,
    time: Duration,
) -> Result<bool> {
    let until = Instant::now() + time;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let Ok(payload) = tokio::time::timeout(left, conn.recv()).await else { return Ok(true) };
        let Some(payload) = payload? else {
            println!("{:7.2}  the server closed the connection", start.elapsed().as_secs_f64());
            return Ok(false);
        };
        let parsed = parser.parse(&payload, &Layout(items));
        let mut events = Vec::new();
        world.begin_frame();
        for msg in parsed.msgs {
            if msg == ServerMsg::Ping {
                conn.send(&ClientMsg::Ping).await?;
            }
            if !quiet {
                let text = match &msg {
                    ServerMsg::MapDescription { center, tiles } => {
                        format!("MapDescription at {center}, {} tiles", tiles.len())
                    }
                    ServerMsg::MapStrip { center, tiles } => {
                        format!("MapStrip, now at {center}, {} tiles", tiles.len())
                    }
                    ServerMsg::FloorChange { center, tiles } => {
                        format!("FloorChange, now at {center}, {} tiles", tiles.len())
                    }
                    other => format!("{other:?}").chars().take(220).collect(),
                };
                println!("{:7.2}  {text}", start.elapsed().as_secs_f64());
            }
            world.apply(msg, start.elapsed().as_secs_f64(), &mut events);
        }
        world.end_frame(&mut events);
        if let Some(error) = parsed.error {
            println!(
                "{:7.2}  UNREAD: {error}; frame starts {:02x?}",
                start.elapsed().as_secs_f64(),
                &payload[..payload.len().min(24)]
            );
        }
    }
}

fn picture(world: &World) {
    let Some(me) = world.pos else { return };
    for dy in -6..=7 {
        let row: String = (-8..=9)
            .map(|dx| {
                let Some(pos) = me.offset(dx, dy) else { return ' ' };
                match world.tiles.get(&pos) {
                    None => ' ',
                    Some(_) if pos == me => '@',
                    Some(stack) if stack.iter().any(|e| matches!(e, Entry::Creature(_))) => 'c',
                    Some(stack)
                        if stack.iter().any(|e| matches!(e, Entry::Item(i) if world.items().get(i.id).is_none())) =>
                    {
                        '?'
                    }
                    Some(_) if world.walkable(pos) => '.',
                    Some(_) => '#',
                }
            })
            .collect();
        println!("    {row}");
    }
    println!(
        "  tiles known: {}, walkable: {}",
        world.tiles.len(),
        world.tiles.keys().filter(|p| world.walkable(**p)).count()
    );
    let mut spots: Vec<_> =
        [(0, 0), (1, 0), (0, 1), (-1, 0), (0, -1)].into_iter().filter_map(|(dx, dy)| me.offset(dx, dy)).collect();
    // Also every tile on this floor holding something the server's own path finder avoids.
    let mut odd: Vec<_> = world
        .tiles
        .iter()
        .filter(|(p, stack)| {
            p.z == me.z
                && stack.iter().any(|e| matches!(e, Entry::Item(i) if world.items().get(i.id).is_none_or(|t| !t.has(1) && (t.has(4) || t.group == ot_data::ItemGroup::Teleport))))
        })
        .map(|(p, _)| *p)
        .collect();
    odd.sort();
    spots.extend(odd);
    for pos in spots {
        let stack: Vec<String> = world
            .tiles
            .get(&pos)
            .into_iter()
            .flatten()
            .map(|e| match e {
                Entry::Creature(id) => format!("creature {}", world.creatures.get(id).map_or("?", |c| c.name.as_str())),
                Entry::Item(i) => match world.items().get(i.id) {
                    Some(t) => format!("{} {:?} flags {:#x} top {}", i.id, t.group, t.flags, t.top_order),
                    None => format!("{} UNKNOWN", i.id),
                },
            })
            .collect();
        println!("  {pos} walkable={}: {stack:?}", world.walkable(pos));
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [config_path, name, actions @ ..] = &args[..] else {
        return Err(anyhow!("usage: look CONFIG \"Character Name\" [turn] [say] [walk]"));
    };
    let config = Config::load(std::path::Path::new(config_path))?;
    let entry = config
        .load_bots()?
        .into_iter()
        .find(|b| &b.name == name)
        .ok_or_else(|| anyhow!("no enabled bot named {name}"))?;
    let items = Rc::new(ItemTypes::load(&config.server.data_dir.join("items/items.otb")).map_err(|e| anyhow!("{e}"))?);
    let rsa = match config.server.rsa_modulus.as_str() {
        "" => RsaPublicKey::otserv(),
        hex => RsaPublicKey::from_hex(hex).context("rsa_modulus")?,
    };
    let start = Instant::now();
    let mut conn = Connection::login(
        &config.game_address(),
        &Credentials { account: &entry.account, character: &entry.name, password: &entry.password },
        &rsa,
    )
    .await?;
    let (mut parser, mut world) = (GameParser::new(), World::new(Rc::clone(&items)));
    listen(&mut conn, &mut parser, &mut world, &items, start, true, Duration::from_secs(2)).await?;
    println!(
        "in the game at {:?}, {} creatures in view, desyncs {}",
        world.pos,
        world.visible_creatures().count(),
        world.desyncs
    );
    picture(&world);
    for action in actions {
        let msg = match action.as_str() {
            "turn" => ClientMsg::Turn(Direction::West),
            "say" => ClientMsg::Say(Speech::Say("hello".into())),
            "walk" => {
                let me = world.pos.unwrap();
                let dir = Direction::CARDINAL
                    .into_iter()
                    .find(|d| me.step(*d).is_some_and(|p| world.walkable(p)))
                    .unwrap_or(Direction::South);
                ClientMsg::Walk(dir)
            }
            other => return Err(anyhow!("unknown action {other}")),
        };
        println!("{:7.2}  >>> {msg:?}", start.elapsed().as_secs_f64());
        conn.send(&msg).await?;
        listen(&mut conn, &mut parser, &mut world, &items, start, false, Duration::from_secs(3)).await?;
    }
    println!("{:7.2}  >>> Logout", start.elapsed().as_secs_f64());
    conn.send(&ClientMsg::Logout).await?;
    if listen(&mut conn, &mut parser, &mut world, &items, start, false, Duration::from_secs(8)).await? {
        println!("the server did not close the connection after the logout");
    }
    Ok(())
}
