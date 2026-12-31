//! A short stop at a free locker on the way through town.

use super::collect::Limits;
use super::pack::{Pack, BACK};
use super::tree::{Ctx, Status};
use super::Brain;
use crate::knowledge::{Claims, PlaceKind, Spot};
use crate::memory::Depot;
use crate::mover::{MoveState, Mover};
use crate::world::{Entry, World};
use ot_game::{Deed, Item, Place, Position};
use std::time::Duration;

const FULL: usize = 30;
const REPLY: f64 = 3.0;
const WALK: f64 = 90.0;
const STOP: f64 = 45.0;

#[derive(Debug, Default)]
pub(super) struct State {
    pub limits: Option<Limits>,
    pub preference: f64,
    pub contents: Option<Depot>,
    pub retry: Option<f64>,
    pub refused: bool,
    pub active: bool,
    pub needs_care: bool,
    pub next_request: f64,
    visit: Option<Visit>,
}

impl State {
    pub fn full(&self) -> bool {
        self.contents.as_ref().is_some_and(|d| d.items.len() >= FULL)
    }

    pub fn at_booth(&self) -> bool {
        self.visit.as_ref().is_some_and(|v| v.opening.is_some() || !v.windows.is_empty())
    }

    /// Depot replies never hold up a remedy or a meal.
    pub fn asks(&mut self, now: f64, rng: &mut crate::rng::Rng) {
        self.next_request = now + rng.range(0.8, 2.0);
    }

    fn pause(&mut self, now: f64) {
        self.retry = Some(now + 600.0);
        self.refused = false;
    }
}

#[derive(Debug)]
struct Visit {
    booth: Position,
    locker: Position,
    started: f64,
    arrived: Option<f64>,
    windows: Vec<u8>,
    opening: Option<(u8, f64)>,
    closing: Option<(u8, f64)>,
    moving: Option<Transfer>,
    looked: bool,
}

#[derive(Debug)]
struct Transfer {
    item: u16,
    count: u32,
    in_bag: u32,
    in_box: u32,
    sent: f64,
}

fn count(items: &[Item], id: u16) -> u32 {
    items.iter().filter(|it| it.id == id).map(Item::count).sum()
}

fn free(world: &World, pos: Position) -> bool {
    !world.sees(pos) || world.standable(pos)
}

impl Visit {
    fn start(ctx: &mut Ctx, here: Position) -> Option<Self> {
        let places = ctx.knowledge.places_of(PlaceKind::Depot, here);
        let available = |s: &&Spot| free(ctx.world, s.pos) && ctx.claims.borrow().is_free(s.pos, ctx.owner);
        let spot = places.iter().flat_map(|p| &p.spots).filter(available).min_by_key(|s| here.distance(s.pos))?;
        let booth = spot.pos;
        let locker = booth.step(spot.face?)?;
        ctx.claims.borrow_mut().claim(booth, ctx.owner, Duration::from_secs_f64(WALK + STOP));
        ctx.mover.go(booth, 0, ctx.now);
        Some(Self {
            booth,
            locker,
            started: ctx.now,
            arrived: None,
            windows: Vec::new(),
            opening: None,
            closing: None,
            moving: None,
            looked: false,
        })
    }

    fn step(&mut self, ctx: &mut Ctx, here: Position) -> Result<Status, &'static str> {
        let (world, now) = (ctx.world, ctx.now);
        let layout = world.rules.depot.ok_or("no locker")?;
        if ctx.pack.depot.refused {
            return Err("server refused");
        }
        if ctx.waiting_for_band
            || ctx.reflexes.target().is_some()
            || !ctx.reflexes.players_attacking(world, now).is_empty()
            || !ctx.reflexes.monsters_attacking(ctx.reflex_defs, world, now).is_empty()
        {
            return Err("called away");
        }
        if !free(world, self.booth) || !ctx.claims.borrow().is_free(self.booth, ctx.owner) {
            return Err("booth taken");
        }
        if here != self.booth {
            if self.arrived.is_some()
                || now - self.started >= WALK
                || ctx.mover.goal() != Some(self.booth)
                || *ctx.mover.state() != MoveState::Moving
            {
                return Err("cannot reach the booth");
            }
            return Ok(Status::Running);
        }
        let since = *self.arrived.get_or_insert(now);
        if now - since >= STOP {
            return Err("too long at the booth");
        }
        if world.inventory[BACK].is_some() && !ctx.pack.knows_its_bag(world) {
            if !self.windows.is_empty() || now - since >= 10.0 {
                return Err("bag closed");
            }
            return Ok(Status::Running);
        }
        let ready = now >= ctx.pack.depot.next_request && ctx.pack.hands_free(now) && !ctx.reflexes.remedy_pending(now);
        if let Some((number, sent)) = self.closing {
            if world.containers.contains_key(&number) {
                if now - sent >= REPLY {
                    return Err("window stayed open");
                }
                return Ok(Status::Running);
            }
            if !ready {
                return Ok(Status::Running);
            }
            self.windows.pop();
            return self.close(ctx);
        }
        let locker = world
            .tiles
            .get(&self.locker)
            .and_then(|tile| {
                tile.iter().enumerate().find_map(|(slot, entry)| match entry {
                    Entry::Item(item) if layout.lockers.contains(&item.id) => Some((slot as u8, item.id)),
                    _ => None,
                })
            })
            .ok_or("locker gone")?;

        if let Some((number, sent)) = self.opening {
            if !world.containers.contains_key(&number) {
                if now - sent >= REPLY {
                    return Err("no answer");
                }
                return Ok(Status::Running);
            }
            self.windows.push(number);
            self.opening = None;
        }
        for (&number, expected) in self.windows.iter().zip(layout.windows) {
            if world.containers.get(&number).and_then(|c| c.item).is_none_or(|item| item.id != expected) {
                return Err("wrong window");
            }
        }
        if self.windows.len() < 3 {
            if !ready {
                return Ok(Status::Running);
            }
            let (at, item_id) = if let Some(&container) = self.windows.last() {
                let item = layout.windows[self.windows.len()];
                let slot = world.containers[&container]
                    .items
                    .iter()
                    .position(|it| it.id == item)
                    .ok_or("missing chest or box")?;
                (Place::Held { container, index: slot as u8 }, item)
            } else {
                (Place::Ground { pos: self.locker, stack: locker.0 }, locker.1)
            };
            let index = ctx.pack.window(world).ok_or("no free window")?;
            ctx.out.push(Deed::UseItem { at, item_id, index });
            ctx.pack.depot.asks(now, ctx.rng);
            self.opening = Some((index, now));
            return Ok(Status::Running);
        }

        self.store(ctx, ready, layout.anywhere)
    }

    fn store(&mut self, ctx: &mut Ctx, ready: bool, anywhere: u8) -> Result<Status, &'static str> {
        let (world, now) = (ctx.world, ctx.now);
        let number = self.windows[2];
        let items = &world.containers[&number].items;
        let contents = Depot { seen: ctx.clock as u64, items: items.iter().map(|it| (it.id, it.count())).collect() };
        if !self.looked || ctx.pack.depot.contents.as_ref().is_none_or(|old| old.items != contents.items) {
            ctx.people.remember_depot(&contents);
            ctx.pack.depot.contents = Some(contents.clone());
            self.looked = true;
        }
        let bag = ctx.pack.carried(world);
        if self.moving.is_some() || !bag.is_empty() {
            let source = ctx.pack.bag.ok_or("bag closed")?;
            let worn = world.inventory[BACK].ok_or("bag gone")?;
            if self.windows.contains(&source) || world.containers.get(&source).and_then(|c| c.item) != Some(worn) {
                return Err("wrong bag");
            }
        }
        if let Some(sent) = &self.moving {
            let there = contents.count(sent.item);
            let gained = there.saturating_sub(sent.in_box);
            let gone = sent.in_bag.saturating_sub(count(bag, sent.item));
            if gained == 0 || gone == 0 {
                if now - sent.sent >= REPLY {
                    return Err("move unconfirmed");
                }
                return Ok(Status::Running);
            }
            if gained != gone || gained > sent.count {
                return Err("unexpected change");
            }
            let name = world.items().name(sent.item);
            let line = format!("puts {gained} {name} into the depot, {there} there now");
            ctx.people.put_away(line, ctx.knowledge.values[&sent.item].equipment, now);
            ctx.pack.shops.sold(sent.item, gained);
            if gained < sent.count {
                return Err("only part went in");
            }
            self.moving = None;
        }
        if ctx.pack.depot.full() || items.len() >= usize::from(world.containers[&number].capacity) {
            return Err("box full");
        }
        if !ready {
            return Ok(Status::Running);
        }
        let Some(def) = &ctx.pack_defs.loot else { return self.close(ctx) };
        let keep = ctx.pack.collection(def, world, ctx.knowledge);
        let Some(&(slot, amount)) = keep.first() else { return self.close(ctx) };
        let source = ctx.pack.bag.ok_or("bag closed")?;
        let item = bag[slot].id;
        let from = Place::Held { container: source, index: slot as u8 };
        let to = Place::Held { container: number, index: anywhere };
        ctx.out.push(Deed::MoveThing { from, item_id: item, to, count: amount as u8 });
        self.moving =
            Some(Transfer { item, count: amount, in_bag: count(bag, item), in_box: contents.count(item), sent: now });
        ctx.pack.depot.asks(now, ctx.rng);
        Ok(Status::Running)
    }

    fn close(&mut self, ctx: &mut Ctx) -> Result<Status, &'static str> {
        let Some(&number) = self.windows.last() else { return Ok(Status::Success) };
        let expected = ctx.world.rules.depot.ok_or("no locker")?.windows[self.windows.len() - 1];
        if ctx.world.containers.get(&number).and_then(|c| c.item).is_none_or(|it| it.id != expected) {
            return Err("wrong window");
        }
        ctx.out.push(Deed::CloseContainer(number));
        ctx.pack.depot.asks(ctx.now, ctx.rng);
        self.closing = Some((number, ctx.now));
        Ok(Status::Running)
    }

    fn leave(self, pack: &mut Pack, mover: &mut Mover, claims: &mut Claims, owner: u32, world: &World, now: f64) {
        if claims.held_by(owner) == Some(self.booth) {
            claims.release(owner);
        }
        if mover.goal() == Some(self.booth) {
            mover.stop();
        }
        if let Some(layout) = world.rules.depot {
            if let Some((number, _)) = self.opening {
                pack.expect_late(number, layout.windows[self.windows.len()], now);
            }
            for (&number, expected) in self.windows.iter().zip(layout.windows).rev() {
                pack.expect_late(number, expected, now);
            }
        }
        if world.pos == Some(self.booth) && mover.goal().is_none() {
            let away = ot_game::Direction::CARDINAL
                .into_iter()
                .filter_map(|dir| self.booth.step(dir))
                .find(|&at| at != self.locker && world.standable(at) && claims.is_free(at, owner));
            if let Some(at) = away {
                mover.go(at, 0, now);
            }
        }
    }
}

pub(super) fn tick(ctx: &mut Ctx) -> Status {
    let Some(here) = ctx.world.pos else { return Status::Skipped };
    if ctx.world.rules.depot.is_none() || ctx.pack.depot.retry.is_some() || ctx.pack.depot.needs_care {
        return Status::Skipped;
    }
    ctx.pack.depot.active = true;
    let mut visit = match ctx.pack.depot.visit.take() {
        Some(visit) => visit,
        None => {
            if ctx.pack.depot.contents.as_ref().is_some_and(|d| (ctx.clock as u64).saturating_sub(d.seen) <= 86_400)
                && ctx
                    .pack_defs
                    .loot
                    .as_ref()
                    .is_none_or(|def| ctx.pack.collection(def, ctx.world, ctx.knowledge).is_empty())
            {
                return Status::Skipped;
            }
            let Some(visit) = Visit::start(ctx, here) else {
                ctx.people.tell("skips depot, no free booth", ctx.now);
                ctx.pack.depot.pause(ctx.now);
                return Status::Success;
            };
            visit
        }
    };
    match visit.step(ctx, here) {
        Ok(Status::Running) => {
            ctx.pack.depot.visit = Some(visit);
            Status::Running
        }
        result => {
            if let Err(why) = result {
                ctx.people.tell(format!("skips depot, {why}"), ctx.now);
                ctx.pack.depot.pause(ctx.now);
            }
            visit.leave(ctx.pack, ctx.mover, &mut ctx.claims.borrow_mut(), ctx.owner, ctx.world, ctx.now);
            ctx.acted = true;
            Status::Success
        }
    }
}

impl Brain {
    /// Another plan or a reflex can take the legs at any time.
    pub(super) fn finish_depot_tick(&mut self, world: &World, now: f64) {
        if !self.pack.depot.active {
            if let Some(visit) = self.pack.depot.visit.take() {
                visit.leave(
                    &mut self.pack,
                    &mut self.mover,
                    &mut self.shared.claims.borrow_mut(),
                    self.shared.owner,
                    world,
                    now,
                );
                self.pack.depot.pause(now);
                self.notes.push("skips depot, called away".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::{tests::brain_with, Shared};
    use crate::world::{
        tests::{stand_at, world, NUGGET},
        Container,
    };
    use std::rc::Rc;

    fn at_locker() -> (Brain, World) {
        let mut town = crate::knowledge::tests::knowledge(&["##L##", "#...#", "#.T.#", "#####"]);
        town.learn_spells(&crate::brain::tests::healing_spells());
        let mut world = world();
        world.rules = Box::leak(Box::new(ot_game::Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
        stand_at(&mut world, Position::new(102, 101, 7));
        world.tiles.get_mut(&Position::new(102, 100, 7)).unwrap().push(Entry::Item(Item::new(ot_sim::LOCKER)));
        let shared = Shared { knowledge: Rc::new(town), vocation: "druid".into(), ..Default::default() };
        let mut brain = brain_with(
            r#"[reflex.heal]
below = 0.6
[plan.main]
steps = [{ depot = "store" }, { wait = 100 }]"#,
            shared,
        );
        brain.reflexes.pace = Default::default();
        (brain, world)
    }

    #[test]
    fn a_full_box_gets_another_look_after_a_day() {
        for age in [86400, 86401] {
            let (mut brain, world) = at_locker();
            brain.clock = || 100_000.0;
            brain.pack.depot.contents = Some(Depot { seen: 100_000 - age, items: vec![(88, 1); FULL] });
            let mut out = Vec::new();
            for second in 1..=3 {
                brain.tick(&world, f64::from(second), &mut out);
            }
            assert_eq!(out.iter().any(|d| matches!(d, Deed::UseItem { item_id: ot_sim::LOCKER, .. })), age > 86400);
        }
    }

    #[test]
    fn poison_ends_the_visit_even_at_full_health() {
        let (mut brain, mut world) = at_locker();
        crate::brain::tests::has(&mut world, 200, 100);
        let mut out = Vec::new();
        brain.tick(&world, 3.0, &mut out);
        let number = out
            .iter()
            .find_map(|d| match d {
                Deed::UseItem { item_id: ot_sim::LOCKER, index, .. } => Some(*index),
                _ => None,
            })
            .unwrap();
        world.containers.insert(
            number,
            Container {
                item: Some(Item::new(ot_sim::LOCKER)),
                items: vec![Item::new(ot_sim::CHEST)],
                ..Default::default()
            },
        );
        world.conditions = world.conditions.with(ot_game::Condition::Poisoned);
        out.clear();
        brain.tick(&world, 3.1, &mut out);
        assert!(brain.shared.claims.borrow().held_by(0).is_none());
        world.stats.health = 90;
        brain.tick(&world, 3.2, &mut out);
        assert!(out.iter().any(|d| matches!(d, Deed::Say(words) if words.text() == "exura")));
        world.stats.health = 200;
        for second in 4..=9 {
            brain.tick(&world, f64::from(second), &mut out);
        }
        assert!(out.contains(&Deed::CloseContainer(number)));
        assert!(!out.iter().any(|d| matches!(d, Deed::UseItem { .. })));
        assert!(brain.pack.last_request() < 1.0);
    }

    #[test]
    fn a_failed_stop_gives_up_the_booth_and_runs_the_next_step() {
        let booth = Position::new(102, 101, 7);
        let locker = Position::new(102, 100, 7);
        for (case, expected) in [("taken", 0), ("silent", 1), ("wrong", 2), ("full", 3), ("unconfirmed", 3)] {
            let mut town = crate::knowledge::tests::knowledge(&["##L##", "#...#", "#.T.#", "#####"]);
            let mut world = world();
            world.rules = Box::leak(Box::new(ot_game::Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
            stand_at(&mut world, booth);
            world.tiles.get_mut(&locker).unwrap().push(Entry::Item(Item::new(ot_sim::LOCKER)));
            if case == "unconfirmed" {
                town.values.insert(NUGGET, crate::value::Value { equipment: false, effort: 50.0 });
                let mut types = world.items().clone();
                types.get_mut(NUGGET).unwrap().weight = 100;
                world.set_items_for_tests(Rc::new(types));
                let item = Some(Item::new(ot_sim::BACKPACK));
                world.inventory[BACK] = item;
                world
                    .containers
                    .insert(0, Container { item, capacity: 20, items: vec![Item::new(NUGGET)], ..Default::default() });
            }
            let shared = Shared { knowledge: Rc::new(town), ..Default::default() };
            if case == "taken" {
                shared.claims.borrow_mut().claim(booth, 8, Duration::from_secs(60));
            }
            let mut brain = brain_with(
                r#"[pack.loot]
effort = 30
[plan.main]
steps = [{ depot = "store" }, { turn = "north" }, { wait = 100 }]"#,
                shared,
            );
            if case == "unconfirmed" {
                brain.pack.bag = Some(0);
            }
            let mut moved = false;
            let mut opened = 0;
            let mut went_on = false;
            for step in 1..=200 {
                let mut out = Vec::new();
                brain.tick(&world, f64::from(step) / 10.0, &mut out);
                for deed in out {
                    match deed {
                        Deed::UseItem { item_id, index, .. } => {
                            opened += 1;
                            if case == "silent" {
                                continue;
                            }
                            let (id, items) = match item_id {
                                ot_sim::LOCKER => (item_id, vec![Item::new(ot_sim::CHEST)]),
                                ot_sim::CHEST if case == "wrong" => (99, Vec::new()),
                                ot_sim::CHEST => (item_id, vec![Item::new(ot_sim::BOX_I)]),
                                ot_sim::BOX_I if case == "unconfirmed" => (item_id, vec![Item::new(88)]),
                                ot_sim::BOX_I => (item_id, vec![Item::new(88); FULL]),
                                _ => panic!("unexpected use {item_id}"),
                            };
                            let window =
                                Container { item: Some(Item::new(id)), items, capacity: 32, ..Default::default() };
                            world.containers.insert(index, window);
                        }
                        Deed::CloseContainer(number) => {
                            world.containers.remove(&number);
                        }
                        Deed::MoveThing { from, item_id, to, count } => {
                            assert!(case == "unconfirmed" && !moved);
                            assert_eq!((item_id, count), (NUGGET, 1));
                            assert_eq!(from, Place::Held { container: 0, index: 0 });
                            assert_eq!(to, Place::Held { container: 3, index: ot_sim::DEPOT.anywhere });
                            world.containers.get_mut(&0).unwrap().items.clear();
                            moved = true;
                        }
                        Deed::Turn(ot_game::Direction::North) => went_on = true,
                        _ => {}
                    }
                }
            }
            assert_eq!(opened, expected, "{case}");
            assert!(went_on && brain.pack.depot.retry.unwrap() >= 600.0, "{case}");
            assert_eq!(moved, case == "unconfirmed");
            if moved {
                assert_eq!(brain.pack.depot.contents.as_ref().unwrap().items, [(88, 1)]);
                world.containers.remove(&0).unwrap();
            }
            if case == "wrong" {
                assert_eq!(world.containers.remove(&1).unwrap().item, Some(Item::new(99)));
            }
            assert!(world.containers.is_empty(), "{case}");
            assert!(brain.shared.claims.borrow().held_by(0).is_none());
            assert_eq!(brain.pack.depot.full(), case == "full");
            let news = brain.news();
            assert!(!news.iter().any(|s| s.contains("puts ")));
            assert_eq!(news.iter().filter(|s| s.contains("skips depot")).count(), 1);
        }
    }
}
