//! `otbot fake`: the API with invented bots, so that a dashboard can be built
//! and tried without a game server. They live on an invented patch of land and
//! do a little of everything the API can tell of. Everybody here is made up.

use super::stories::Story;
use super::view::{Acquaintance, Bot, Counts, Day, Doing, Happening, Look, Named, Need, PlaceView, Score};
use super::view::{JourneyView, Recollection, Seen, SkillView, Step, Thing, Whereabouts, WorldView};
use super::{model::Note, now_ms, watch::floors, Feed};
use crate::rng::Rng;
use anyhow::Result;
use ot_game::report::Skill;
use ot_game::{Direction, Position, Slot};
use std::time::Duration;

/// The middle of the invented land, and how far it reaches.
const MIDDLE: Position = Position { x: 1000, y: 1000, z: 7 };
const REACH: i32 = 12;
/// As far as somebody sees.
const SIGHT: (i32, i32) = (8, 6);
const TICK: Duration = Duration::from_millis(100);

/// Name, vocation, temperament, sex, look, level.
const BOTS: [(&str, &str, &str, &str, u16, u16); 4] = [
    ("Ana Lind", "druid", "helper", "female", 138, 24),
    ("Bruno Falk", "knight", "brave", "male", 131, 31),
    ("Carla Moss", "paladin", "careful", "female", 137, 27),
    ("Dario Wren", "sorcerer", "loner", "male", 130, 22),
];

struct Body {
    seen: Seen,
    step_ms: u32,
    /// When it may take its next step.
    next: u64,
}

pub struct Fake {
    feed: Feed,
    rng: Rng,
    bots: Vec<Bot>,
    /// The bots first, in the same order, then everybody else.
    bodies: Vec<Body>,
    /// What each bot saw last.
    views: Vec<Vec<u32>>,
    ticks: u64,
}

fn body(id: u32, name: &str, kind: &'static str, look: u16, place: Position, step_ms: u32) -> Body {
    let outfit = Look { kind: look, colours: [78, 69, 58, 76], addons: 0 };
    let direction = Some(Direction::South);
    let seen = Seen { id, name: name.into(), kind, place, direction, health: 1.0, outfit };
    Body { seen, step_ms, next: 0 }
}

fn at(dx: i32, dy: i32) -> Position {
    Position::new((i32::from(MIDDLE.x) + dx) as u16, (i32::from(MIDDLE.y) + dy) as u16, MIDDLE.z)
}

fn sees(from: Position, to: Position) -> bool {
    let (dx, dy) = (i32::from(from.x) - i32::from(to.x), i32::from(from.y) - i32::from(to.y));
    from.z == to.z && dx.abs() <= SIGHT.0 && dy.abs() <= SIGHT.1
}

fn new_bot(
    id: u32,
    (name, vocation, temperament, sex, look, level): (&str, &str, &str, &'static str, u16, u16),
) -> Bot {
    let thing = |name: &str, count, slot| Thing { name: name.into(), count, slot };
    let need = |id: &str, value| Need { name: Named::of(id), value };
    let past = |what| Recollection { what, at: now_ms() - 86_400_000, place: Some(MIDDLE) };
    let friend = BOTS.iter().find(|b| b.0 != name).map_or("", |b| b.0);
    Bot {
        name: name.into(),
        id: Some(id),
        state: "online".into(),
        vocation: vocation.into(),
        sex: Some(sex),
        area: Some("Greendale".into()),
        whereabouts: Whereabouts {
            home: Some("Greendale".into()),
            city: Some("Greendale".into()),
            journey: (id == 1001).then(|| JourneyView {
                from: "Greendale".into(),
                to: "Port Amber".into(),
                why: "curiosity",
                text: "to see a city new to them".into(),
            }),
        },
        temperament: Named::of(temperament),
        level,
        level_percent: 40,
        experience: u32::from(level).pow(3) * 16,
        health: 200,
        max_health: 200,
        mana: 120,
        max_mana: 150,
        outfit: Some(Look { kind: look, colours: [78, 69, 58, 76], addons: 0 }),
        online_since: Some(now_ms()),
        needs: vec![need("restless", 0.2), need("errands", 0.1), need("hunt", 0.7), need("tired", 0.1)],
        gold: 87,
        bank: Some(1450),
        wears: vec![thing("backpack", 1, Some(Slot::Back)), thing("sword", 1, Some(Slot::RightHand))],
        carries: vec![thing("gold coin", 87, None), thing("ham", 3, None)],
        skills: vec![
            SkillView { name: Skill::Sword, level: 38, percent: 12 },
            SkillView { name: Skill::Shielding, level: 35, percent: 60 },
        ],
        people: vec![
            Acquaintance {
                name: friend.into(),
                kind: "bot",
                score: 2.0,
                standing: Some("friend"),
                helped: 2,
                hurt: 0,
                stole: 0,
                killed: 0,
                hunted: 0,
                memories: vec![past("helped")],
            },
            Acquaintance {
                name: "Edda Stone".into(),
                kind: "player",
                score: -3.0,
                standing: Some("rival"),
                helped: 0,
                hurt: 1,
                stole: 0,
                killed: 0,
                hunted: 0,
                memories: vec![past("attacked")],
            },
        ],
        counts: Counts { logins: 1, ..Counts::default() },
        minutes: Day::default(),
        ..Bot::default()
    }
}

impl Fake {
    pub fn new(feed: Feed, seed: u64) -> Self {
        let bots: Vec<Bot> = (0u32..).zip(BOTS).map(|(i, bot)| new_bot(1001 + i, bot)).collect();
        let mut bodies: Vec<Body> = (0i32..)
            .zip(&bots)
            .map(|(i, bot)| {
                let look = bot.outfit.map_or(128, |o| o.kind);
                body(bot.id.unwrap_or(0), &bot.name, "player", look, at(i * 4 - 6, -2), 420)
            })
            .collect();
        bodies.push(body(2001, "Gerda", "npc", 136, at(0, 0), 900));
        bodies.push(body(1101, "Edda Stone", "player", 136, at(3, 5), 380));
        for (i, (name, look)) in (0..).zip([("Rat", 21), ("Rat", 21), ("Snake", 28), ("Wolf", 27), ("Troll", 15)]) {
            bodies.push(body(3001 + i as u32, name, "monster", look, at(i * 3 - 6, 7), 600));
        }
        let views = vec![Vec::new(); bots.len()];
        Self { feed, rng: Rng::seeded(seed), bots, bodies, views, ticks: 0 }
    }

    /// The land and everybody on it, once at the beginning.
    pub fn begin(&mut self) {
        let place = |name: &str, kind, dx, dy| PlaceView { name: name.into(), kind, place: at(dx, dy) };
        let world = WorldView {
            map: "invented".into(),
            map_file: "invented".into(),
            floors: floors([6, 7, 8]),
            places: vec![
                place("Greendale", "temple", -8, -8),
                place("Greendale", "depot", 6, -8),
                place("Gerda", "shop", 0, 0),
            ],
        };
        self.feed.send(Note::World(Box::new(world)));
        for i in 0..self.bots.len() {
            self.decide(i);
            self.tell_bot(i);
            self.happened(i, Happening::new("login", "logged in", None));
        }
        self.look_around();
    }

    fn tell_bot(&mut self, i: usize) {
        let seen = &self.bodies[i].seen;
        (self.bots[i].place, self.bots[i].direction) = (Some(seen.place), seen.direction);
        self.feed.send(Note::Bot(Box::new(self.bots[i].clone())));
    }

    fn happened(&self, i: usize, what: Happening) {
        self.feed.send(Note::Happened { bot: self.bots[i].name.clone(), at: now_ms(), what });
    }

    /// The bot takes up something else.
    fn decide(&mut self, i: usize) {
        let plans = [
            ("hunt", "hunting", "Wolf", "Chosen for need hunt 0.7; next best was hang out at 0.45."),
            ("hang_out", "idle", "stand about", "Chosen for personality lazy 0.8; next best was hunt at 0.38."),
            ("shop", "shopping", "Gerda", "Chosen for errands 0.8; next best was hunt at 0.6."),
        ];
        let (goal, kind, step, why) = plans[self.rng.index(plans.len())];
        let bot = &mut self.bots[i];
        let what = Story::plan(Some(goal), why).at(bot.place);
        let goal = Named::of(goal);
        bot.why = why.into();
        bot.scores = plans
            .iter()
            .map(|(id, ..)| Score {
                goal: Named::of(id),
                band: "casual".into(),
                score: if *id == goal.id { 0.7 } else { 0.4 },
            })
            .collect();
        bot.doing = Doing {
            text: format!("{}{}: {step}", goal.label[..1].to_uppercase(), &goal.label[1..]),
            steps: vec![goal.label.clone(), step.into()],
            kind: kind.into(),
            goal: Some(goal),
            monsters: if kind == "hunting" { vec!["Wolf".into(), "Snake".into()] } else { Vec::new() },
        };
        self.happened(i, what);
    }

    /// A tenth of a second goes by.
    pub fn tick(&mut self) {
        self.ticks += 1;
        let now = now_ms();
        for b in 0..self.bodies.len() {
            if now >= self.bodies[b].next && self.rng.chance(0.3) {
                self.walk(b, now);
            }
        }
        if self.ticks.is_multiple_of(20) {
            self.blow();
        }
        if self.ticks.is_multiple_of(40) {
            let i = self.rng.index(self.bots.len());
            self.something(i);
        }
        self.look_around();
        if self.ticks.is_multiple_of(5) {
            for i in 0..self.bots.len() {
                self.tell_bot(i);
            }
        }
    }

    fn walk(&mut self, b: usize, now: u64) {
        let (dx, dy) = (self.rng.int(-1, 1) as i32, self.rng.int(-1, 1) as i32);
        let from = self.bodies[b].seen.place;
        let to = Position::new((i32::from(from.x) + dx) as u16, (i32::from(from.y) + dy) as u16, from.z);
        let off = (i32::from(to.x) - i32::from(MIDDLE.x)).abs().max((i32::from(to.y) - i32::from(MIDDLE.y)).abs());
        if to == from || off > REACH || self.bodies.iter().any(|other| other.seen.place == to) {
            return;
        }
        let body = &mut self.bodies[b];
        let ms = if dx != 0 && dy != 0 { body.step_ms * 3 } else { body.step_ms };
        body.next = now + u64::from(ms);
        body.seen.place = to;
        body.seen.direction = Direction::from_delta(dx, 0).or(Direction::from_delta(0, dy)).or(body.seen.direction);
        let (id, direction) = (body.seen.id, body.seen.direction);
        if let Some(bot) = self.bots.get_mut(b) {
            (bot.place, bot.direction) = (Some(to), direction);
            bot.counts.steps += 1;
        }
        for (bot, view) in self.bots.iter().zip(&self.views) {
            if view.contains(&id) {
                self.feed.send(Note::Step { bot: bot.name.clone(), step: Step { id, at: now, ms, from, to } });
            }
        }
    }

    /// Somebody is hurt a little, or gets better.
    fn blow(&mut self) {
        let b = self.rng.index(self.bodies.len());
        let health = if self.bodies[b].seen.health < 0.4 { 1.0 } else { self.rng.range(0.3, 1.0) };
        self.bodies[b].seen.health = (health * 100.0).round() / 100.0;
        if let Some(bot) = self.bots.get_mut(b) {
            bot.health = (f64::from(bot.max_health) * health) as u32;
        }
    }

    fn something(&mut self, i: usize) {
        let place = self.bots[i].place;
        let what = match self.rng.index(6) {
            0 => return self.decide(i),
            1 => {
                self.bots[i].counts.meals += 1;
                Happening::new("meal", "eats ham", place).with("ham", 1)
            }
            2 => {
                self.bots[i].counts.deals += 1;
                Happening::new("trade", "buys 5 spear", place).with("spear", 5)
            }
            3 => {
                self.bots[i].gold += 7;
                self.bots[i].counts.taken += 1;
                Happening::new("loot", "takes 7 gold coin", place).with("gold coin", 7)
            }
            4 => Story::ground(at(4, 3), Some("wolf"), self.bots[i].area.as_deref(), false).at(place),
            _ => Story::helped("Edda Stone").at(place),
        };
        self.happened(i, what);
    }

    /// What each bot sees now that it did not a moment ago, and what is out of sight.
    fn look_around(&mut self) {
        for i in 0..self.bots.len() {
            let here = self.bodies[i].seen.place;
            let now: Vec<Seen> =
                self.bodies.iter().filter(|b| sees(here, b.seen.place)).map(|b| b.seen.clone()).collect();
            let ids: Vec<u32> = now.iter().map(|seen| seen.id).collect();
            let gone = self.views[i].iter().copied().filter(|id| !ids.contains(id)).collect();
            self.views[i] = ids;
            // The model tells only what is new of it.
            self.feed.send(Note::Sees { bot: self.bots[i].name.clone(), whole: false, changed: now, gone });
        }
    }
}

/// Runs until it is stopped.
pub fn run(port: u16) -> Result<()> {
    let (feed, address) = super::open(port, None)?;
    println!("invented bots on http://{address}/v1, to this machine only; Ctrl-C ends it");
    let mut fake = Fake::new(feed, 7);
    fake.begin();
    loop {
        std::thread::sleep(TICK);
        fake.tick();
    }
}
