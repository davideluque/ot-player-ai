//! A development tool: a player on strings. Logs one configured character in and has
//! it do what the command line says, printing what it hears and whom it sees. Good
//! for walking up to the bots as a stand-in for a real player.
//!
//!     cargo run --example visit -- config.toml "Character Name" goto:1000,996 wait:20 say:"hi all" wait:10
//!
//! Actions: `goto:X,Y[,NEAR]` (same floor), `to:X,Y,Z[,NEAR]` (any floor), `say:TEXT`, `wait:SECONDS`, `who`,
//! `until:NAME,SECONDS` (wait for a player), `follow:NAME,SECONDS` (stay close), `approach:NAME` (walk at them),
//! `attack:NAME` (the nearest of that name, `attack:nobody` stops), `strike:NAME,SECONDS` (wait, attack, stop),
//! `hunt:SECONDS` (chase monsters, back off below 40% health), `loot` (look in the nearest body within seven
//! tiles and take the coins), `loot:other` (only a monster seen dying that we never attacked),
//! `invite:NAME` (into a party), `disband` (leave it), `log:on` / `log:off` (print server reports, map aside).
//! `channel:ID[,TEXT]` (open a public channel, World Chat is 3, and speak there),
//! `steps:FILE` (stay in the game and do what gets written into this file, line by line, until `quit`).
//! Speech, server lines, invitations, attacks, blocked walks and death always show.

use anyhow::{anyhow, Result};
use ot_bot::brain::reflexes::Reflexes;
use ot_bot::config::Config;
use ot_bot::knowledge::Knowledge;
use ot_bot::mover::{MoveState, Mover};
use ot_bot::net::{Connection, Credentials, Layout};
use ot_bot::pathfind::find_path;
use ot_bot::profile::Profile;
use ot_bot::rng::Rng;
use ot_bot::world::{Entry, Event, World};
use ot_data::{ItemGroup, ItemTypes, Source};
use ot_game::deed::{Speech, Stance};
use ot_game::{CreatureKind, Direction, PartyMark, Place, Position, Skull, Slot};
use ot_game::{Deed, Report};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

struct Player {
    conn: Connection,
    world: World,
    mover: Mover,
    rng: Rng,
    items: Rc<ItemTypes>,
    start: Instant,
    reflexes: Reflexes,
    attackers: HashSet<u32>,
    attacked: HashSet<u32>,
    others: HashSet<Position>,
    target: Option<u32>,
    step: Option<Position>,
    stuck: Option<f64>,
    /// Print what the server sends, the map aside.
    log: bool,
}

impl Player {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    async fn attack(&mut self, id: u32) -> Result<()> {
        self.target = (id != 0).then_some(id);
        if id != 0 {
            self.attacked.insert(id);
        }
        self.conn.send(&Deed::Attack(id)).await
    }

    fn watch_walk(&mut self, now: f64) {
        let world = &self.world;
        let Some(here) = world.pos else { return };
        let foe = self.target.and_then(|id| world.creatures.get(&id));
        let chase = foe.filter(|c| c.visible && c.pos.z == here.z && c.health_percent > 0 && c.pos.distance(here) > 1);
        let goal = self.mover.errand().or_else(|| chase.map(|c| (c.pos, 1)));
        let Some((to, near)) = goal.or_else(|| self.step.map(|p| (p, 0))) else {
            self.stuck = None;
            return;
        };
        let since = self.stuck.get_or_insert(now);
        let occupied = |pos| world.creature_at(pos).filter(|c| c.id != world.player_id);
        let exact = (near == 0).then_some(to).and_then(occupied);
        let there = exact.filter(|c| c.last_moved >= now || here.distance(to) <= 2);
        let mut who = self.step.and_then(occupied).or(there);
        if who.is_none() && now - *since > 5.0 {
            // Look along the way we would take if everybody stepped aside.
            let (to, near) = self.mover.held_up().unwrap_or((to, near));
            let diagonal = world.rules.walking.diagonal_steps;
            let path = find_path(here, to, near, world.tiles.len(), diagonal, |p| world.walkable_when_left(p));
            let mut at = here;
            let steps = path.into_iter().flatten().filter_map(|dir| at.step(dir).inspect(|next| at = *next));
            who = steps.filter_map(occupied).find(|c| c.blocks_path);
        }
        if since.is_finite() && (who.is_some() || now - *since > 5.0) {
            let (name, pos) = who.map_or(("unknown", here), |c| (c.name.as_str(), c.pos));
            println!("{now:7.1}  blocked by {name} at {pos}");
            *since = f64::INFINITY;
        }
    }

    /// Lives for `time`, or until the walk under way is over when `walking`.
    async fn live(&mut self, time: Duration, walking: bool) -> Result<()> {
        let until = Instant::now() + time;
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let items = Rc::clone(&self.items);
        let layout = Layout(&items);
        while Instant::now() < until && !(walking && *self.mover.state() != MoveState::Moving) {
            tokio::select! {
                _ = tokio::time::sleep_until(until.into()) => break,
                heard = self.conn.recv(&layout) => {
                    let parsed = heard?.ok_or_else(|| anyhow!("the server closed the connection"))?;
                    let (now, mut events) = (self.now(), Vec::new());
                    self.world.begin_frame();
                    for msg in parsed.reports {
                        if msg == Report::Ping {
                            self.conn.send(&Deed::Ping).await?;
                        }
                        if let Report::CreatureShield { id, shield: PartyMark::Inviting } = msg {
                            if let Some(c) = self.world.creatures.get(&id) {
                                println!("{now:7.1}  {} invites me to a party", c.name);
                            }
                        }
                        if self.log && worth_printing(&msg) {
                            let text: String = format!("{msg:?}").chars().take(260).collect();
                            println!("{now:7.1}  << {text}");
                        }
                        self.world.apply(msg, now, &mut events);
                    }
                    self.world.end_frame(&mut events);
                    self.watch_walk(now);
                    self.reflexes.on_events(&events, self.world.rules, now);
                    self.others.retain(|p| self.world.tiles.contains_key(p));
                    for event in &events {
                        match event {
                            Event::Heard { speaker, class: ot_game::Voice::Channel, text, .. } => {
                                println!("{now:7.1}  [channel] {speaker}: {text}")
                            }
                            Event::Heard { speaker, text, .. } => println!("{now:7.1}  {speaker}: {text}"),
                            Event::Message { text, .. } => println!("{now:7.1}  {text}"),
                            Event::SelfMoved { .. } => (self.step, self.stuck) = (None, None),
                            Event::WalkRefused => self.step = None,
                            Event::TargetLost => self.target = None,
                            Event::CreatureHealth { id, new: 0, .. } => {
                                if let Some(c) = self.world.creatures.get(id) {
                                    self.others.remove(&c.pos);
                                    if c.kind == CreatureKind::Monster && !self.attacked.contains(id) {
                                        self.others.insert(c.pos);
                                    } else if self.attacked.contains(id) {
                                        println!("{now:7.1}  {} died at {}", c.name, c.pos);
                                    }
                                }
                            }
                            _ => {}
                        }
                        self.mover.on_event(event, now, &mut self.rng);
                    }
                    if self.world.dead {
                        return Err(anyhow!("{now:.1}: the character died"));
                    }
                }
                _ = tick.tick() => {
                    let (now, mut out) = (self.now(), Vec::new());
                    self.watch_walk(now);
                    self.mover.tick(&self.world, now, &mut self.rng, &mut out);
                    for msg in out {
                        if let Deed::Walk(dir) = msg {
                            self.step = self.world.pos.and_then(|p| p.step(dir));
                        }
                        self.conn.send(&msg).await?;
                    }
                }
            }
            let now = self.now();
            let attacking: HashSet<_> = self.reflexes.players_attacking(&self.world, now).into_iter().collect();
            for id in self.attackers.symmetric_difference(&attacking) {
                if let Some(c) = self.world.creatures.get(id) {
                    let what = if attacking.contains(id) { "attacks me" } else { "no longer seen attacking me" };
                    println!("{now:7.1}  {} {what}", c.name);
                }
            }
            self.attackers = attacking;
        }
        Ok(())
    }

    fn body(&self, pos: Position, other: bool) -> Option<(u8, u16)> {
        let things = self.world.rules.things;
        self.world.tiles.get(&pos)?.iter().enumerate().find_map(|(stack, entry)| {
            let Entry::Item(item) = entry else { return None };
            if self.items.get(item.id)?.group != ItemGroup::Container {
                return None;
            }
            let name = self.items.name(item.id).to_lowercase();
            let theirs = self.others.contains(&pos) && !things.is_a_players_body(&name);
            (things.names_a_body(&name) && (!other || theirs)).then_some((stack as u8, item.id))
        })
    }

    async fn loot(&mut self, other: bool) -> Result<()> {
        let here = self.world.pos.ok_or_else(|| anyhow!("not in the game"))?;
        let nearby = self.world.tiles.keys().copied().filter(|p| p.z == here.z && p.distance(here) <= 7);
        let Some(pos) = nearby.filter(|p| self.body(*p, other).is_some()).min_by_key(|p| p.distance(here)) else {
            println!("{:7.1}  no body nearby", self.now());
            return Ok(());
        };
        let things = self.world.rules.things;
        self.mover.go(pos, things.reach, self.now());
        self.live(Duration::from_secs(15), true).await?;
        self.mover.stop();
        let reached = self.world.pos.is_some_and(|p| p.z == pos.z && p.distance(pos) <= things.reach);
        let Some((stack, item_id)) = self.body(pos, other).filter(|_| reached) else {
            println!("{:7.1}  cannot reach the body at {pos}", self.now());
            return Ok(());
        };
        let Some(index) = (0..things.containers).find(|i| !self.world.containers.contains_key(i)) else {
            println!("{:7.1}  no free container", self.now());
            return Ok(());
        };
        println!("{:7.1}  opening {} at {pos}", self.now(), self.items.name(item_id));
        self.conn.send(&Deed::UseItem { at: Place::Ground { pos, stack }, item_id, index }).await?;
        self.live(Duration::from_millis(600), false).await?;
        let Some(body) = self.world.containers.get(&index) else {
            println!("{:7.1}  did not open", self.now());
            return Ok(());
        };
        println!("{:7.1}  {} holds {} stacks", self.now(), body.name, body.items.len());
        // Take from the end so the slots still to come keep their numbers.
        let items = body.items.clone();
        for (slot, item) in items.iter().enumerate().rev() {
            let name = self.items.name(item.id);
            println!("{:7.1}    [{slot}] {name} x{}", self.now(), item.count());
            if things.coin(&name.to_lowercase()) > 0 {
                let from = Place::Held { container: index, index: slot as u8 };
                let to = Place::Worn(Slot::Back);
                let count = item.count().min(things.pile) as u8;
                self.conn.send(&Deed::MoveThing { from, item_id: item.id, to, count }).await?;
                self.live(Duration::from_millis(600), false).await?;
            }
        }
        self.conn.send(&Deed::CloseContainer(index)).await
    }

    fn who(&self) {
        let Some(here) = self.world.pos else { return };
        if let Some(skull) = self.world.me().map(|me| me.skull).filter(|skull| *skull != Skull::None) {
            println!("{:7.1}  has a skull: {skull:?}", self.now());
        }
        let mut seen: Vec<String> = self
            .world
            .visible_creatures()
            .filter(|c| c.id != self.world.player_id && c.pos.z == here.z)
            .map(|c| {
                let what = if c.kind == CreatureKind::Player { "" } else { " (creature)" };
                format!(
                    "{}{what} at {},{} ({} away, {}%)",
                    c.name,
                    c.pos.x,
                    c.pos.y,
                    c.pos.distance(here),
                    c.health_percent
                )
            })
            .collect();
        seen.sort();
        println!("{:7.1}  at {},{},{}; in view: {}", self.now(), here.x, here.y, here.z, seen.join("; "));
    }
}

/// Everything but the map and the weather.
fn worth_printing(msg: &Report) -> bool {
    !matches!(
        msg,
        Report::Ping
            | Report::MapDescription { .. }
            | Report::MapStrip { .. }
            | Report::FloorChange { .. }
            | Report::WorldLight { .. }
            | Report::CreatureLight { .. }
    )
}

/// A slot of the body by the number this tool has always taken and printed:
/// 1 is the head, and so on down to 10, the belt (3 backpack, 5 right hand,
/// 6 left hand).
fn body_slot(number: u8) -> Option<Slot> {
    Slot::ALL.get(usize::from(number).checked_sub(1)?).copied()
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
    let profile = Profile::named(&config.server.profile)?;
    // The map itself is let go of once the knowledge is drawn from it.
    let (knowledge, items) = {
        let source = Source { dir: &config.server.data_dir, map_file: &config.server.map_file };
        let mut data = profile.reader().read(&source)?;
        (Rc::new(Knowledge::from_data(&mut data, profile.rules())), Rc::new(data.items))
    };
    let credentials = Credentials { account: &entry.account, character: &entry.name, password: &entry.password };
    let conn =
        Connection::login(&config.game_address(), &credentials, profile.wire(), &config.server.rsa_modulus).await?;
    let mut player = Player {
        conn,
        world: World::new(Rc::clone(&items), profile.rules()),
        mover: Mover::new(knowledge),
        rng: Rng::from_entropy(),
        items,
        start: Instant::now(),
        reflexes: Reflexes::default(),
        attackers: HashSet::new(),
        attacked: HashSet::new(),
        others: HashSet::new(),
        target: None,
        step: None,
        stuck: None,
        log: false,
    };
    player.live(Duration::from_secs(2), false).await?;
    player.who();
    let mut actions: VecDeque<String> = actions.iter().cloned().collect();
    let mut taken = 0;
    while let Some(action) = actions.pop_front() {
        let (verb, rest) = action.split_once(':').unwrap_or((action.as_str(), ""));
        if verb != "steps" {
            println!("{:7.1}  >>> {action}", player.now());
        }
        match verb {
            "goto" => {
                let parts: Vec<&str> = rest.split(',').collect();
                let (&[x, y], near) = parts.split_at(parts.len().min(2)) else {
                    return Err(anyhow!("goto:X,Y[,NEAR]"));
                };
                let near = near.first().map_or(Ok(0), |n| n.parse())?;
                let z = player.world.pos.map_or(7, |p| p.z);
                let now = player.now();
                player.mover.go(Position::new(x.parse()?, y.parse()?, z), near, now);
                player.live(Duration::from_secs(120), true).await?;
                println!("{:7.1}  walk: {:?}", player.now(), player.mover.state());
            }
            // to:X,Y,Z walks to a place on any floor: stairs, ladders and doors on the way.
            "to" => {
                let parts: Vec<&str> = rest.split(',').collect();
                let &[x, y, z, ref near @ ..] = parts.as_slice() else {
                    return Err(anyhow!("to:X,Y,Z[,NEAR]"));
                };
                let near = near.first().map_or(Ok(0), |n| n.parse())?;
                let now = player.now();
                player.mover.go(Position::new(x.parse()?, y.parse()?, z.parse()?), near, now);
                player.live(Duration::from_secs(180), true).await?;
                let at = player.world.pos.map(|p| (p.x, p.y, p.z));
                println!("{:7.1}  walk: {:?}, now at {at:?}", player.now(), player.mover.state());
            }
            "say" => {
                player.conn.send(&Deed::Say(Speech::Say(rest.to_string()))).await?;
                player.live(Duration::from_millis(300), false).await?;
            }
            "wait" => player.live(Duration::from_secs_f64(rest.parse()?), false).await?,
            "loot" if rest.is_empty() || rest == "other" => player.loot(rest == "other").await?,
            "until" | "follow" => {
                let (name, seconds) = rest.split_once(',').ok_or_else(|| anyhow!("{verb}:NAME,SECONDS"))?;
                let until = player.now() + seconds.parse::<f64>()?;
                while player.now() < until {
                    let here = player.world.pos.ok_or_else(|| anyhow!("not in the game"))?;
                    let found = player.world.visible_creatures().find(|c| {
                        c.kind == CreatureKind::Player
                            && c.id != player.world.player_id
                            && c.pos.z == here.z
                            && c.name.eq_ignore_ascii_case(name)
                    });
                    if verb == "until" && found.is_some() {
                        break;
                    }
                    let goal = found.map(|c| c.pos).filter(|pos| pos.distance(here) > 2);
                    if player.mover.goal() != goal {
                        match goal {
                            Some(pos) => player.mover.go(pos, 1, player.now()),
                            None => player.mover.stop(),
                        }
                    }
                    let wait = (until - player.now()).clamp(0.0, 0.2);
                    player.live(Duration::from_secs_f64(wait), false).await?;
                }
                player.mover.stop();
            }
            "who" => {}
            "steps" => {
                // Only whole lines: the last one may still be being written.
                let written = std::fs::read_to_string(rest)?;
                let lines = written.split_inclusive('\n').filter(|line| line.ends_with('\n'));
                let new: Vec<String> = lines.skip(taken).map(|line| line.trim().to_string()).collect();
                taken += new.len();
                actions.extend(new.into_iter().filter(|line| !line.is_empty()));
                if actions.is_empty() {
                    player.live(Duration::from_millis(500), false).await?;
                }
                if !actions.iter().any(|next| next == "quit") {
                    actions.push_back(action);
                }
                continue;
            }
            "quit" => break,
            "log" => player.log = rest == "on",
            // ambush:NAME,SECONDS waits for a player to come into view and goes
            // for them, with the safety catch off: for trying how bots take it.
            "ambush" => {
                let (who, patience) = rest.split_once(',').ok_or_else(|| anyhow!("ambush:NAME,SECONDS"))?;
                let (wanted, until) = (who.to_lowercase(), player.now() + patience.parse::<f64>()?);
                let seen = loop {
                    let here = player.world.pos.ok_or_else(|| anyhow!("not in the game"))?;
                    let found = player
                        .world
                        .visible_creatures()
                        .find(|c| c.name.to_lowercase() == wanted && c.pos.z == here.z)
                        .map(|c| (c.id, c.pos));
                    if found.is_some() || player.now() >= until {
                        break found;
                    }
                    player.live(Duration::from_millis(500), false).await?;
                };
                match seen {
                    Some((id, at)) => {
                        println!("{:7.1}  going for {who} (id {id:#x}) at {},{}", player.now(), at.x, at.y);
                        player
                            .conn
                            .send(&Deed::FightModes { fight: Stance::Balanced, chase: true, secure: false })
                            .await?;
                        player.attack(id).await?;
                    }
                    None => println!("{:7.1}  {who} never came", player.now()),
                }
            }
            "hunt" => {
                let until = player.now() + rest.parse::<f64>()?;
                if player.target.is_some() {
                    player.attack(0).await?;
                }
                player.conn.send(&Deed::FightModes { fight: Stance::Balanced, chase: true, secure: true }).await?;
                loop {
                    let here = player.world.pos.ok_or_else(|| anyhow!("not in the game"))?;
                    let stats = player.world.stats;
                    let hurt = u64::from(stats.health) * 5 < u64::from(stats.max_health) * 2;
                    if !hurt && player.now() >= until {
                        player.attack(0).await?;
                        break;
                    }
                    let monsters = player
                        .world
                        .visible_creatures()
                        .filter(|c| c.kind == CreatureKind::Monster && c.pos.z == here.z && c.health_percent > 0);
                    if hurt {
                        let foe = monsters.min_by_key(|c| (Some(c.id) != player.target, c.pos.distance(here)));
                        let away = foe.and_then(|c| {
                            let steps = Direction::ALL.into_iter().filter_map(|dir| here.step(dir));
                            let farther = |p: &Position| p.distance(c.pos) > here.distance(c.pos);
                            steps.filter(farther).find(|p| player.world.walkable(*p))
                        });
                        println!("{:7.1}  below 40% health, breaking off and backing away", player.now());
                        player.attack(0).await?;
                        if let Some(pos) = away {
                            player.mover.go(pos, 0, player.now());
                            player.live(Duration::from_secs(3), true).await?;
                            player.mover.stop();
                        }
                        break;
                    }
                    let next = monsters.min_by_key(|c| {
                        let busy = player.world.visible_creatures().any(|p| {
                            p.kind == CreatureKind::Player && p.id != player.world.player_id && p.pos.is_adjacent(c.pos)
                        });
                        (busy, Some(c.id) != player.target, c.pos.distance(here))
                    });
                    if let Some(c) = next.filter(|c| Some(c.id) != player.target) {
                        println!("{:7.1}  going for a {} at {}", player.now(), c.name, c.pos);
                        player.attack(c.id).await?;
                    }
                    let wait = (until - player.now()).clamp(0.0, 0.2);
                    player.live(Duration::from_secs_f64(wait), false).await?;
                }
            }
            // invite:NAME asks a player into the test player's party; disband: leaves it.
            "invite" => {
                let guest = player.world.visible_creatures().find(|c| c.name.eq_ignore_ascii_case(rest)).map(|c| c.id);
                match guest {
                    Some(id) => player.conn.send(&Deed::PartyInvite(id)).await?,
                    None => println!("{:7.1}  {rest} is not in view", player.now()),
                }
                player.live(Duration::from_millis(300), false).await?;
            }
            "disband" => {
                player.conn.send(&Deed::PartyLeave).await?;
                player.live(Duration::from_millis(300), false).await?;
            }
            "attack" => {
                let here = player.world.pos.ok_or_else(|| anyhow!("not in the game"))?;
                let wanted = rest.to_lowercase();
                let target = player
                    .world
                    .visible_creatures()
                    .filter(|c| c.name.to_lowercase() == wanted && c.pos.z == here.z)
                    .min_by_key(|c| c.pos.distance(here))
                    .map(|c| (c.id, c.pos, c.kind != CreatureKind::Player));
                match target {
                    // The safety catch comes off for a player, who is meant.
                    Some((id, at, secure)) => {
                        println!("{:7.1}  attacking {rest} (id {id:#x}) at {},{}", player.now(), at.x, at.y);
                        player.conn.send(&Deed::FightModes { fight: Stance::Balanced, chase: true, secure }).await?;
                        player.attack(id).await?;
                    }
                    None if wanted == "nobody" => player.attack(0).await?,
                    None => println!("{:7.1}  no {rest} in view", player.now()),
                }
            }
            // `strike:NAME,SECONDS`: waits up to two minutes for this player to come
            // into view, attacks them for so long, stops, and tells how that went.
            "strike" => {
                let (name, seconds) = rest.split_once(',').ok_or_else(|| anyhow!("strike:NAME,SECONDS"))?;
                let seconds: f64 = seconds.parse()?;
                let (from, mut since, mut on) = (player.now(), None, None);
                while since.map_or(player.now() - from < 120.0, |at| player.now() - at < seconds) {
                    let here = player.world.pos.ok_or_else(|| anyhow!("not in the game"))?;
                    let target = player.world.visible_creatures().find(|c| c.name == name && c.pos.z == here.z);
                    if let Some(id) = target.map(|c| c.id).filter(|id| on != Some(*id)) {
                        println!("{:7.1}  strikes at {name}", player.now());
                        let modes = Deed::FightModes { fight: Stance::Balanced, chase: true, secure: false };
                        player.conn.send(&modes).await?;
                        player.attack(id).await?;
                        (on, since) = (Some(id), since.or(Some(player.now())));
                    }
                    player.live(Duration::from_millis(200), false).await?;
                }
                player.attack(0).await?;
                println!("{:7.1}  stops, health {}", player.now(), player.world.stats.health);
                for _ in 0..12 {
                    player.live(Duration::from_secs(2), false).await?;
                    println!("{:7.1}  health {}", player.now(), player.world.stats.health);
                }
            }
            // Uses an item the character carries on itself, as a hotkey would.
            "use" => {
                let item_id: u16 = rest.parse().map_err(|_| anyhow!("use:ITEM_ID"))?;
                let creature_id = player.world.player_id;
                println!("{:7.1}  using item {item_id} on itself", player.now());
                player.conn.send(&Deed::UseOnCreature { from: Place::Anywhere, item_id, creature_id }).await?;
            }
            // What lies on a tile, bottom first, with the place of each thing in the stack.
            "tile" | "open" => {
                let here = player.world.pos.ok_or_else(|| anyhow!("not in the game"))?;
                // `near`: the closest tile within two steps on which something dead lies.
                let pos = if rest == "near" {
                    let dead = |p: &Position| {
                        player.world.tiles.get(p).is_some_and(|entries| {
                            entries.iter().any(|e| match e {
                                Entry::Item(item) => player.world.items().name(item.id).contains("dead"),
                                Entry::Creature(_) => false,
                            })
                        })
                    };
                    let around = player.world.tiles.keys().filter(|p| p.z == here.z && p.distance(here) <= 2);
                    let Some(pos) = around.filter(|p| dead(p)).min_by_key(|p| p.distance(here)).copied() else {
                        println!("{:7.1}  nothing dead nearby", player.now());
                        continue;
                    };
                    println!("{:7.1}  something dead at {},{}", player.now(), pos.x, pos.y);
                    pos
                } else {
                    let (x, y) = rest.split_once(',').ok_or_else(|| anyhow!("{verb}:X,Y or {verb}:near"))?;
                    Position::new(x.parse()?, y.parse()?, here.z)
                };
                let entries = player.world.tiles.get(&pos).cloned().unwrap_or_default();
                for (i, entry) in entries.iter().enumerate() {
                    match entry {
                        Entry::Item(item) => {
                            let kind = player.world.items().get(item.id).map(|t| t.kind);
                            let name = player.world.items().name(item.id).to_string();
                            println!("{:7.1}  [{i}] item {} \"{name}\" {kind:?}", player.now(), item.id);
                        }
                        Entry::Creature(id) => println!("{:7.1}  [{i}] creature {id:#x}", player.now()),
                    }
                }
                if verb == "open" {
                    // The last thing put down lies right above the creatures.
                    let body = entries.iter().enumerate().find_map(|(i, e)| match e {
                        Entry::Item(item)
                            if player
                                .world
                                .items()
                                .get(item.id)
                                .is_some_and(|t| t.top_order == 0 && !t.is_ground()) =>
                        {
                            Some((i, item.id))
                        }
                        _ => None,
                    });
                    let Some((stack_pos, item_id)) = body else {
                        println!("{:7.1}  nothing to open there", player.now());
                        continue;
                    };
                    let index = (0..16).find(|i| !player.world.containers.contains_key(i)).unwrap_or(0);
                    println!("{:7.1}  opening item {item_id} at stack {stack_pos} as container {index}", player.now());
                    let at = Place::Ground { pos, stack: stack_pos as u8 };
                    player.conn.send(&Deed::UseItem { at, item_id, index }).await?;
                    player.live(Duration::from_millis(600), false).await?;
                }
            }
            // What the character wears and what is in its open containers.
            "bag" => {
                for (slot, (_, item)) in (1..).zip(player.world.inventory.slots()) {
                    if let Some(item) = item {
                        let name = player.world.items().name(item.id).to_string();
                        println!("{:7.1}  slot {slot}: {} \"{name}\" x{}", player.now(), item.id, item.count());
                    }
                }
                for (id, c) in &player.world.containers {
                    println!(
                        "{:7.1}  container {id} \"{}\" holds {} of {}",
                        player.now(),
                        c.name,
                        c.items.len(),
                        c.capacity
                    );
                    for (slot, item) in c.items.iter().enumerate() {
                        let name = player.world.items().name(item.id).to_string();
                        println!("{:7.1}    [{slot}] {} \"{name}\" x{}", player.now(), item.id, item.count());
                    }
                }
            }
            // Opens the backpack the character wears.
            "openbag" => {
                let Some(bag) = player.world.inventory[Slot::Back] else {
                    println!("{:7.1}  no backpack", player.now());
                    continue;
                };
                let index = (0..16).find(|i| !player.world.containers.contains_key(i)).unwrap_or(0);
                player.conn.send(&Deed::UseItem { at: Place::Worn(Slot::Back), item_id: bag.id, index }).await?;
                player.live(Duration::from_millis(600), false).await?;
            }
            // Moves what lies in a slot of an open container into the backpack worn.
            "take" => {
                let parts: Vec<u8> = rest.split(',').map(str::parse).collect::<Result<_, _>>()?;
                let &[container, slot] = parts.as_slice() else { return Err(anyhow!("take:CONTAINER,SLOT")) };
                let item =
                    player.world.containers.get(&container).and_then(|c| c.items.get(usize::from(slot))).copied();
                let Some(item) = item else {
                    println!("{:7.1}  nothing in container {container} slot {slot}", player.now());
                    continue;
                };
                let from = Place::Held { container, index: slot };
                let to = Place::Worn(Slot::Back);
                let count = item.count().min(255) as u8;
                println!("{:7.1}  taking {} x{count}", player.now(), item.id);
                player.conn.send(&Deed::MoveThing { from, item_id: item.id, to, count }).await?;
                player.live(Duration::from_millis(600), false).await?;
            }
            // Puts what lies in a slot of an open container into a slot of the body
            // (5 right hand, 6 left hand, 10 belt).
            "wear" => {
                let parts: Vec<u8> = rest.split(',').map(str::parse).collect::<Result<_, _>>()?;
                let &[container, slot, onto] = parts.as_slice() else {
                    return Err(anyhow!("wear:CONTAINER,SLOT,BODY_SLOT"));
                };
                let to = Place::Worn(body_slot(onto).ok_or_else(|| anyhow!("wear: BODY_SLOT is 1 to 10"))?);
                let item =
                    player.world.containers.get(&container).and_then(|c| c.items.get(usize::from(slot))).copied();
                let Some(item) = item else {
                    println!("{:7.1}  nothing in container {container} slot {slot}", player.now());
                    continue;
                };
                let from = Place::Held { container, index: slot };
                let count = item.count().min(100) as u8;
                println!("{:7.1}  wearing {} x{count} in slot {onto}", player.now(), item.id);
                player.conn.send(&Deed::MoveThing { from, item_id: item.id, to, count }).await?;
                player.live(Duration::from_millis(800), false).await?;
            }
            // Puts what is worn in a slot of the body into the backpack.
            "stow" => {
                let slot: u8 = rest.parse().map_err(|_| anyhow!("stow:BODY_SLOT"))?;
                let worn = body_slot(slot).and_then(|slot| Some((slot, player.world.inventory[slot]?)));
                let Some((from, item)) = worn else {
                    println!("{:7.1}  nothing worn in slot {slot}", player.now());
                    continue;
                };
                let (from, to) = (Place::Worn(from), Place::Worn(Slot::Back));
                let count = item.count().min(100) as u8;
                println!("{:7.1}  stowing {} x{count}", player.now(), item.id);
                player.conn.send(&Deed::MoveThing { from, item_id: item.id, to, count }).await?;
                player.live(Duration::from_millis(800), false).await?;
            }
            // Lays what is worn in a slot on the ground at the character's feet.
            "drop" => {
                let slot: u8 = rest.parse().map_err(|_| anyhow!("drop:BODY_SLOT"))?;
                let worn = body_slot(slot).and_then(|slot| Some((slot, player.world.inventory[slot]?)));
                let (Some((from, item)), Some(to)) = (worn, player.world.pos) else {
                    println!("{:7.1}  nothing worn in slot {slot}", player.now());
                    continue;
                };
                let (from, to) = (Place::Worn(from), Place::tile(to));
                let count = item.count().min(100) as u8;
                println!("{:7.1}  dropping {} x{count}", player.now(), item.id);
                player.conn.send(&Deed::MoveThing { from, item_id: item.id, to, count }).await?;
                player.live(Duration::from_millis(800), false).await?;
            }
            // Eats (or otherwise uses) an item the character carries, as a hotkey would.
            "eat" => {
                let item_id: u16 = rest.parse().map_err(|_| anyhow!("eat:ITEM_ID"))?;
                player.conn.send(&Deed::UseItem { at: Place::Anywhere, item_id, index: 0 }).await?;
                player.live(Duration::from_millis(600), false).await?;
            }
            // Says something in the NPC channel, as a client does once an NPC has answered.
            "npc" => {
                player.conn.send(&Deed::Say(Speech::ToNpc(rest.to_string()))).await?;
                player.live(Duration::from_millis(1200), false).await?;
            }
            // Opens a public channel (World Chat is 3) and says something there; without text it only listens.
            "channel" => {
                let (id, text) = rest.split_once(',').unwrap_or((rest, ""));
                let channel: u16 = id.parse().map_err(|_| anyhow!("channel:ID[,TEXT]"))?;
                player.conn.send(&Deed::OpenChannel(channel)).await?;
                player.live(Duration::from_millis(600), false).await?;
                if !text.is_empty() {
                    player.conn.send(&Deed::Say(Speech::Channel { channel, text: text.to_string() })).await?;
                    println!("{:7.1}  in channel {channel}: {text}", player.now());
                }
            }
            // The same without waiting for the answer: for trying what an NPC
            // makes of a player who talks faster than it answers.
            "tell" => {
                player.conn.send(&Deed::Say(Speech::ToNpc(rest.to_string()))).await?;
                println!("{:7.1}  tells: {rest}", player.now());
            }
            // In an open shop window: buy:ITEM_ID,AMOUNT and sell:ITEM_ID,AMOUNT.
            "buy" | "sell" => {
                let parts: Vec<u16> = rest.split(',').map(str::parse).collect::<Result<_, _>>()?;
                let &[item_id, amount] = parts.as_slice() else { return Err(anyhow!("{verb}:ITEM_ID,AMOUNT")) };
                let amount = amount.min(100) as u8;
                let msg = if verb == "buy" {
                    Deed::ShopBuy { item_id, subtype: 0, amount, ignore_capacity: false, with_backpack: false }
                } else {
                    Deed::ShopSell { item_id, subtype: 0, amount, ignore_equipped: true }
                };
                player.conn.send(&msg).await?;
                player.live(Duration::from_millis(1200), false).await?;
            }
            "shopclose" => {
                player.conn.send(&Deed::ShopClose).await?;
                player.live(Duration::from_millis(500), false).await?;
            }
            "stats" => {
                let s = &player.world.stats;
                println!(
                    "{:7.1}  health {}/{}, mana {}/{}, level {}",
                    player.now(),
                    s.health,
                    s.max_health,
                    s.mana,
                    s.max_mana,
                    s.level
                );
            }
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
                    (tiles.len() == 3 && tiles.iter().all(|p| player.world.walkable(*p))).then(|| (dir, tiles[2]))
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
                    player.step = player.world.pos.and_then(|p| p.step(dir));
                    player.conn.send(&Deed::Walk(dir)).await?;
                    player.live(Duration::from_millis(450), false).await?;
                }
                player.step = None;
                let after = player.world.visible_creatures().find(|c| c.name == rest).map(|c| c.pos);
                println!("{:7.1}  {rest} is now at {:?}", player.now(), after.map(|p| (p.x, p.y)));
            }
            other => return Err(anyhow!("unknown action {other}")),
        }
        player.who();
    }
    // A fight keeps a character in the game; ask a few times before giving up.
    for _ in 0..15 {
        player.conn.send(&Deed::Logout).await?;
        if let Err(error) = player.live(Duration::from_secs(4), false).await {
            if player.world.dead {
                return Err(error);
            }
            println!("{:7.1}  logged out", player.now());
            return Ok(());
        }
    }
    Err(anyhow!("the server did not let the character log out"))
}
