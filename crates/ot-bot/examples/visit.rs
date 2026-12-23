//! A development tool: a player on strings. Logs one configured character in and has
//! it do what the command line says, printing what it hears and whom it sees. Good
//! for walking up to the bots as a stand-in for a real player.
//!
//!     cargo run --example visit -- config.toml "Character Name" goto:1000,996 wait:20 say:"hi all" wait:10
//!
//! Actions: `goto:X,Y` (same floor), `say:TEXT`, `wait:SECONDS`, `who` (players in view),
//! `approach:NAME` (walk straight at a player in view).

use anyhow::{anyhow, Context, Result};
use ot_bot::config::Config;
use ot_bot::knowledge::Knowledge;
use ot_bot::mover::{MoveState, Mover};
use ot_bot::net::{Connection, Credentials, Layout};
use ot_bot::rng::Rng;
use ot_bot::world::{Event, World};
use ot_data::ItemTypes;
use ot_protocol::game::client::Speech;
use ot_protocol::game::server::ServerMsg;
use ot_protocol::game::{ClientMsg, GameParser};
use ot_protocol::rsa::RsaPublicKey;
use ot_protocol::{CreatureKind, Direction, Position};
use std::rc::Rc;
use std::time::{Duration, Instant};

struct Player {
    conn: Connection,
    parser: GameParser,
    world: World,
    mover: Mover,
    rng: Rng,
    items: Rc<ItemTypes>,
    start: Instant,
}

impl Player {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    /// Lives for `time`, or until the walk under way is over when `walking`.
    async fn live(&mut self, time: Duration, walking: bool) -> Result<()> {
        let until = Instant::now() + time;
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        while Instant::now() < until && !(walking && *self.mover.state() != MoveState::Moving) {
            tokio::select! {
                payload = self.conn.recv() => {
                    let payload = payload?.ok_or_else(|| anyhow!("the server closed the connection"))?;
                    let parsed = self.parser.parse(&payload, &Layout(&self.items));
                    let (now, mut events) = (self.now(), Vec::new());
                    self.world.begin_frame();
                    for msg in parsed.msgs {
                        if msg == ServerMsg::Ping {
                            self.conn.send(&ClientMsg::Ping).await?;
                        }
                        self.world.apply(msg, now, &mut events);
                    }
                    self.world.end_frame(&mut events);
                    for event in &events {
                        if let Event::Heard { speaker, text, .. } = event {
                            println!("{now:7.1}  {speaker}: {text}");
                        }
                        self.mover.on_event(event, now, &mut self.rng);
                    }
                }
                _ = tick.tick() => {
                    let (now, mut out) = (self.now(), Vec::new());
                    self.mover.tick(&self.world, now, &mut self.rng, &mut out);
                    for msg in out {
                        self.conn.send(&msg).await?;
                    }
                }
            }
        }
        Ok(())
    }

    fn who(&self) {
        let Some(here) = self.world.pos else { return };
        let mut seen: Vec<String> = self
            .world
            .visible_creatures()
            .filter(|c| c.kind == CreatureKind::Player && c.id != self.world.player_id)
            .map(|c| format!("{} at {},{} ({} away)", c.name, c.pos.x, c.pos.y, c.pos.distance(here)))
            .collect();
        seen.sort();
        println!("{:7.1}  at {},{},{}; in view: {}", self.now(), here.x, here.y, here.z, seen.join("; "));
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [config_path, name, actions @ ..] = &args[..] else {
        return Err(anyhow!("usage: visit CONFIG \"Character Name\" [goto:X,Y] [say:TEXT] [wait:SECONDS] [who] ..."));
    };
    let config = Config::load(std::path::Path::new(config_path))?;
    let entry = config
        .load_bots()?
        .into_iter()
        .find(|b| &b.name == name)
        .ok_or_else(|| anyhow!("no enabled bot named {name}"))?;
    let data = &config.server.data_dir;
    let items = Rc::new(ItemTypes::load(&data.join("items/items.otb")).map_err(|e| anyhow!("{e}"))?);
    let knowledge = Rc::new(Knowledge::load(data, &config.server.map_file, &items)?);
    let rsa = match config.server.rsa_modulus.as_str() {
        "" => RsaPublicKey::otserv(),
        hex => RsaPublicKey::from_hex(hex).context("rsa_modulus")?,
    };
    let credentials = Credentials { account: &entry.account, character: &entry.name, password: &entry.password };
    let conn = Connection::login(&config.game_address(), &credentials, &rsa).await?;
    let mut player = Player {
        conn,
        parser: GameParser::new(),
        world: World::new(Rc::clone(&items)),
        mover: Mover::new(knowledge),
        rng: Rng::from_entropy(),
        items,
        start: Instant::now(),
    };
    player.live(Duration::from_secs(2), false).await?;
    player.who();
    for action in actions {
        let (verb, rest) = action.split_once(':').unwrap_or((action.as_str(), ""));
        println!("{:7.1}  >>> {action}", player.now());
        match verb {
            "goto" => {
                let (x, y) = rest.split_once(',').ok_or_else(|| anyhow!("goto:X,Y"))?;
                let z = player.world.pos.map_or(7, |p| p.z);
                let now = player.now();
                player.mover.go(Position::new(x.parse()?, y.parse()?, z), 0, now);
                player.live(Duration::from_secs(120), true).await?;
                println!("{:7.1}  walk: {:?}", player.now(), player.mover.state());
            }
            "say" => {
                player.conn.send(&ClientMsg::Say(Speech::Say(rest.to_string()))).await?;
                player.live(Duration::from_millis(300), false).await?;
            }
            "wait" => player.live(Duration::from_secs_f64(rest.parse()?), false).await?,
            "who" => {}
            // Walks straight at a player from three tiles away, as someone would who
            // wants to get past: the polite ones step aside.
            "approach" => {
                let Some(target) = player.world.visible_creatures().find(|c| c.name == rest).map(|c| c.pos) else {
                    println!("{:7.1}  {rest} is not in view", player.now());
                    continue;
                };
                let lane = Direction::CARDINAL.into_iter().find_map(|dir| {
                    let back = dir.opposite();
                    let tiles: Vec<Position> =
                        (1..=3).scan(target, |at, _| at.step(back).inspect(|next| *at = *next)).collect();
                    (tiles.len() == 3 && tiles.iter().all(|p| player.world.walkable(*p))).then_some((dir, tiles[2]))
                });
                let Some((dir, start)) = lane else {
                    println!("{:7.1}  no free lane towards {rest}", player.now());
                    continue;
                };
                let now = player.now();
                player.mover.go(start, 0, now);
                player.live(Duration::from_secs(30), true).await?;
                println!(
                    "{:7.1}  walking {} at {rest}, who stands at {},{}",
                    player.now(),
                    dir.name(),
                    target.x,
                    target.y
                );
                for _ in 0..4 {
                    player.conn.send(&ClientMsg::Walk(dir)).await?;
                    player.live(Duration::from_millis(450), false).await?;
                }
                let after = player.world.visible_creatures().find(|c| c.name == rest).map(|c| c.pos);
                println!("{:7.1}  {rest} is now at {:?}", player.now(), after.map(|p| (p.x, p.y)));
            }
            other => return Err(anyhow!("unknown action {other}")),
        }
        player.who();
    }
    // A fight keeps a character in the game; ask a few times before giving up.
    for _ in 0..15 {
        player.conn.send(&ClientMsg::Logout).await?;
        if player.live(Duration::from_secs(4), false).await.is_err() {
            println!("{:7.1}  logged out", player.now());
            return Ok(());
        }
    }
    Err(anyhow!("the server did not let the character log out"))
}
