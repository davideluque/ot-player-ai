//! A short stop at a free locker on the way through town.

use super::collect::Limits;
use super::gear;
use super::pack::{self, Pack, PackDefs, BACK};
use super::tree::{Ctx, Status};
use super::Brain;
use crate::knowledge::{Claims, Knowledge, PlaceKind, Spot};
use crate::memory::Depot;
use crate::mover::{MoveState, Mover};
use crate::world::{Entry, World};
use ot_game::{Deed, Item, Place, Position, Slot};
use std::time::Duration;

const FULL: usize = 30;
const REPLY: f64 = 3.0;
const WALK: f64 = 240.0;
const STOP: f64 = 45.0;

#[derive(Debug, Default)]
pub(super) struct State {
    pub limits: Option<Limits>,
    pub preference: f64,
    pub contents: Option<Depot>,
    /// Pieces still to be worn or returned.
    pub fetched: Vec<u16>,
    pub retry: Option<f64>,
    pub refused: bool,
    pub active: bool,
    pub needs_care: bool,
    pub next_request: f64,
    visit: Option<Visit>,
}

impl Pack {
    /// The box is remembered in window order, including after each deposit.
    fn within_reach<'a>(&'a self, world: &'a World) -> impl Iterator<Item = (usize, u16)> + 'a {
        let contents = self.depot.contents.as_ref().filter(|_| world.rules.depot.is_some());
        let (_, capacity) = self.room(world);
        contents.into_iter().flat_map(|d| &d.items).enumerate().filter_map(move |(i, &(id, _))| {
            let weight = world.items().get(id)?.weight;
            (self.can_use(world, id) && (1..=capacity).contains(&weight)).then_some((i, id))
        })
    }

    /// A piece from the box that the server would not let it wear.
    fn to_return(&self, world: &World) -> Option<usize> {
        let refused = |it: &Item| self.refuses(it.id) && self.depot.fetched.contains(&it.id);
        self.carried(world).iter().position(refused).filter(|_| !self.depot.full())
    }

    /// Free places and capacity at the box, where such a piece goes back first.
    fn room(&self, world: &World) -> (usize, u32) {
        let back = self.to_return(world).and_then(|slot| world.items().get(self.carried(world)[slot].id));
        let weight = back.map_or(0, |kind| kind.weight);
        (self.free_places(world).saturating_add(usize::from(back.is_some())), world.stats.free_capacity + weight)
    }

    pub(super) fn depot_gear<'a>(&'a self, world: &'a World) -> impl Iterator<Item = (usize, Slot, u32)> + 'a {
        self.within_reach(world).filter_map(move |(i, id)| {
            let (slot, gain) = gear::improves(world, self.vocation(), id)?;
            Some((i, slot, gain))
        })
    }

    /// With empty hands or a makeshift weapon, there is no skill line to improve on.
    pub(super) fn depot_weapon(&self, world: &World) -> Option<usize> {
        self.depot.contents.as_ref()?;
        let calling = pack::prefers(world.rules, self.vocation())?;
        if self.fights_with(world) == Some(calling) {
            return None;
        }
        let items = world.items();
        let (free, _) = self.room(world);
        self.within_reach(world)
            .filter_map(|(i, id)| {
                let arms = items.arms(id)?;
                let rated = items.gear(id);
                if arms.kind != calling
                    || arms.level > u32::from(world.stats.level)
                    || free <= pack::in_the_way(items, &world.inventory, arms).count()
                {
                    return None;
                }
                let mut bag = self.carried(world).to_vec();
                bag.push(Item::new(id));
                let choice = pack::weapon(
                    items,
                    &world.inventory,
                    &bag,
                    self.quiver(world),
                    &|id| self.can_use(world, id),
                    Some(calling),
                )?;
                (choice.loaded && choice.carried == Some(bag.len() - 1))
                    .then_some((i, rated.map_or(arms.attack, |g| g.worth)))
            })
            .max_by_key(|&(i, worth)| (worth, std::cmp::Reverse(i)))
            .map(|(i, _)| i)
    }

    fn fetch(&self, world: &World) -> Option<usize> {
        world.inventory[BACK]?;
        if let Some(weapon) = self.depot_weapon(world) {
            return Some(weapon);
        }
        let (free, _) = self.room(world);
        self.depot_gear(world)
            .filter(|&(_, slot, gain)| {
                free > usize::from(world.inventory[slot].is_some())
                    && !self.carried(world).iter().any(|it| {
                        !self.refuses(it.id)
                            && gear::improves(world, self.vocation(), it.id)
                                .is_some_and(|(s, by)| s == slot && by >= gain)
                    })
            })
            .max_by_key(|&(i, _, gain)| (gain, std::cmp::Reverse(i)))
            .map(|(i, _, _)| i)
    }

    fn to_store(&self, defs: &PackDefs, world: &World, k: &Knowledge) -> Option<(usize, u32)> {
        if self.depot.full() {
            return None;
        }
        if let Some(slot) = self.to_return(world) {
            return Some((slot, 1));
        }
        self.collection(defs.loot.as_ref()?, world, k).into_iter().next()
    }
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
    weapon_only: bool,
    booth: Position,
    locker: Position,
    started: f64,
    arrived: Option<f64>,
    windows: Vec<u8>,
    opening: Option<(u8, f64)>,
    closing: Option<(u8, f64)>,
    moving: Option<Transfer>,
    took: bool,
    looked: bool,
}

#[derive(Debug)]
struct Transfer {
    taking: bool,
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
    fn start(ctx: &mut Ctx, here: Position, weapon_only: bool) -> Option<Self> {
        let places = ctx.knowledge.places_of(PlaceKind::Depot, here);
        let available = |s: &&Spot| free(ctx.world, s.pos) && ctx.claims.borrow().is_free(s.pos, ctx.owner);
        let spot = places.iter().flat_map(|p| &p.spots).filter(available).min_by_key(|s| here.distance(s.pos))?;
        let booth = spot.pos;
        let locker = booth.step(spot.face?)?;
        ctx.claims.borrow_mut().claim(booth, ctx.owner, Duration::from_secs_f64(WALK + STOP));
        ctx.mover.go(booth, 0, ctx.now);
        Some(Self {
            weapon_only,
            booth,
            locker,
            started: ctx.now,
            arrived: None,
            windows: Vec::new(),
            opening: None,
            closing: None,
            moving: None,
            took: false,
            looked: false,
        })
    }

    fn step(&mut self, ctx: &mut Ctx, here: Position) -> Result<Status, &'static str> {
        let (world, now) = (ctx.world, ctx.now);
        let layout = world.rules.depot.ok_or("no locker")?;
        if ctx.pack.depot.refused {
            return Err("server refused");
        }
        // On the way there it is like any other trip: a fight puts the plan off, and it starts over.
        if here == self.booth
            && (ctx.pack.depot.needs_care
                || ctx.waiting_for_band
                || ctx.reflexes.target().is_some()
                || !ctx.reflexes.players_attacking(world, now).is_empty()
                || !ctx.reflexes.monsters_attacking(ctx.reflex_defs, world, now).is_empty())
        {
            return Err("called away");
        }
        if !free(world, self.booth) || !ctx.claims.borrow().is_free(self.booth, ctx.owner) {
            return Err("booth taken");
        }
        if here != self.booth {
            if ctx.waiting_for_band && self.arrived.is_none() {
                return Ok(Status::Running);
            }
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
        if self.moving.is_some() || ctx.pack.bag.is_some() {
            let backpack = ctx.pack.bag.ok_or("bag closed")?;
            let worn = world.inventory[BACK].ok_or("bag gone")?;
            if self.windows.contains(&backpack) || world.containers.get(&backpack).and_then(|c| c.item) != Some(worn) {
                return Err("wrong bag");
            }
        }
        if let Some(sent) = &self.moving {
            let there = contents.count(sent.item);
            let here = count(bag, sent.item);
            let (gained, gone) = if sent.taking {
                (here.saturating_sub(sent.in_bag), sent.in_box.saturating_sub(there))
            } else {
                (there.saturating_sub(sent.in_box), sent.in_bag.saturating_sub(here))
            };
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
            if sent.taking {
                let article = if name.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
                ctx.people.depot_move(format!("takes {article} {name} out of the depot"), true, now);
                ctx.pack.depot.fetched.push(sent.item);
                self.took = true;
            } else {
                let line = format!("puts {gained} {name} into the depot, {there} there now");
                ctx.people.depot_move(line, world.items().gear(sent.item).is_some(), now);
                ctx.pack.depot.fetched.retain(|&id| id != sent.item);
                ctx.pack.shops.sold(sent.item, gained);
                if gained < sent.count {
                    return Err("only part went in");
                }
            }
            self.moving = None;
        }
        if !ready {
            return Ok(Status::Running);
        }
        if self.took {
            return self.close(ctx);
        }
        let full = ctx.pack.depot.full() || items.len() >= usize::from(world.containers[&number].capacity);
        let keep = if full { None } else { ctx.pack.to_store(ctx.pack_defs, world, ctx.knowledge) };
        let fetch = || if self.weapon_only { ctx.pack.depot_weapon(world) } else { ctx.pack.fetch(world) };
        let (taking, slot, item, amount) = if let Some((slot, amount)) = keep {
            (false, slot, bag[slot].id, amount)
        } else if let Some(slot) = fetch().filter(|_| ctx.pack.free_places(world) != usize::MAX) {
            (true, slot, items[slot].id, 1)
        } else if full {
            return Err("box full");
        } else {
            return self.close(ctx);
        };
        let backpack = ctx.pack.bag.ok_or("bag closed")?;
        let (source, target) = if taking { (number, backpack) } else { (backpack, number) };
        let from = Place::Held { container: source, index: slot as u8 };
        let to = Place::Held { container: target, index: anywhere };
        ctx.out.push(Deed::MoveThing { from, item_id: item, to, count: amount as u8 });
        self.moving = Some(Transfer {
            taking,
            item,
            count: amount,
            in_bag: count(bag, item),
            in_box: contents.count(item),
            sent: now,
        });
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

pub(super) fn tick(ctx: &mut Ctx, weapon_only: bool) -> Status {
    let Some(here) = ctx.world.pos else { return Status::Skipped };
    if ctx.world.rules.depot.is_none() || ctx.pack.depot.retry.is_some() {
        return Status::Skipped;
    }
    ctx.pack.depot.active = true;
    let mut visit = match ctx.pack.depot.visit.take() {
        Some(visit) => visit,
        None => {
            if weapon_only
                && (ctx.world.inventory[BACK].is_none()
                    || !ctx.pack.knows_its_bag(ctx.world)
                    || ctx.pack.depot_weapon(ctx.world).is_none())
            {
                return Status::Skipped;
            }
            if !weapon_only
                && ctx.pack.depot.contents.as_ref().is_some_and(|d| (ctx.clock as u64).saturating_sub(d.seen) <= 86_400)
                && ctx.pack.to_store(ctx.pack_defs, ctx.world, ctx.knowledge).is_none()
                && ctx.pack.fetch(ctx.world).is_none()
            {
                return Status::Skipped;
            }
            let Some(visit) = Visit::start(ctx, here, weapon_only) else {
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
                let on_the_way = visit.arrived.is_none() && world.pos != Some(visit.booth);
                visit.leave(
                    &mut self.pack,
                    &mut self.mover,
                    &mut self.shared.claims.borrow_mut(),
                    self.shared.owner,
                    world,
                    now,
                );
                if !on_the_way && !super::duel::shut_out(world) {
                    self.pack.depot.pause(now);
                    self.notes.push("skips depot, called away".into());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::{tests::brain_with, Shared};
    use crate::world::{
        tests::{stand_at, world, NUGGET, ROD},
        Container,
    };
    use ot_sim::HELMET;
    use std::rc::Rc;

    fn at_locker() -> (Brain, World) {
        with_steps(r#"{ depot = "store" }, { wait = 100 }"#)
    }

    fn locker() -> (Knowledge, World) {
        let mut town = crate::knowledge::tests::knowledge(&["##L##", "#..N#", "#.T.#", "#####"]);
        town.learn_wares(
            "Rashid",
            [ROD, ot_sim::BACKPACK].map(|item| ot_data::npcs::Ware { item, charges: 20, pays: 0 }).into(),
        );
        town.learn_spells(&crate::brain::tests::healing_spells());
        let mut world = world();
        world.rules = Box::leak(Box::new(ot_game::Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
        stand_at(&mut world, Position::new(102, 101, 7));
        world.tiles.get_mut(&Position::new(102, 100, 7)).unwrap().push(Entry::Item(Item::new(ot_sim::LOCKER)));
        (town, world)
    }

    fn with_steps(steps: &str) -> (Brain, World) {
        let (town, world) = locker();
        let shared = Shared { knowledge: Rc::new(town), vocation: "druid".into(), ..Default::default() };
        let mut brain = brain_with(
            &format!(
                r#"[reflex.heal]
below = 0.6
[pack.supplies]
spend = 0.5
bag = ["backpack"]
[pack.weapons]
druid = ["rod"]
[plan.main]
steps = [{steps}]"#
            ),
            shared,
        );
        brain.reflexes.pace = Default::default();
        (brain, world)
    }

    fn helmet_in_the_box(brain: &mut Brain, world: &mut World) {
        let sim = ot_sim::Sim::item_types();
        let mut types = world.items().clone();
        types.add(sim.get(HELMET).unwrap().clone());
        types.set_name(HELMET, sim.name(HELMET));
        types.set_gear(HELMET, sim.gear(HELMET).unwrap().clone());
        world.set_items_for_tests(Rc::new(types));
        crate::brain::tests::has(world, 200, 100);
        world.stats.free_capacity = 4600;
        let item = Some(Item::new(ot_sim::BACKPACK));
        world.inventory[BACK] = item;
        world.containers.insert(0, Container { item, capacity: 1, ..Default::default() });
        brain.pack.bag = Some(0);
        brain.clock = || 100_000.0;
        brain.pack.depot.contents = Some(Depot { seen: 100_000, items: vec![(HELMET, 1)] });
    }

    #[test]
    fn the_piece_must_fit_the_bot_and_the_bag() {
        let (mut brain, mut world) = at_locker();
        helmet_in_the_box(&mut brain, &mut world);
        let pack = &mut brain.pack;
        world.stats.level = 9;
        assert_eq!(pack.fetch(&world), None, "a druid");
        pack.set_vocation("knight");
        world.stats.level = 8;
        assert_eq!(pack.fetch(&world), None, "too young");
        world.stats.level = 9;
        world.stats.free_capacity -= 1;
        assert_eq!(pack.fetch(&world), None, "too heavy");
        world.stats.free_capacity += 1;
        world.containers.get_mut(&0).unwrap().items.push(Item::new(NUGGET));
        assert_eq!(pack.fetch(&world), None, "bag full");
        world.containers.get_mut(&0).unwrap().items.clear();
        assert_eq!(pack.fetch(&world), Some(0));

        let mut types = world.items().clone();
        let mut lighter = types.gear(HELMET).unwrap().clone();
        lighter.worth -= 1;
        types.set_gear(NUGGET, lighter);
        types.get_mut(NUGGET).unwrap().weight = 100;
        world.set_items_for_tests(Rc::new(types));
        pack.depot.contents.as_mut().unwrap().items.insert(0, (NUGGET, 1));
        assert_eq!(pack.fetch(&world), Some(1), "the better piece comes second");
        world.stats.free_capacity -= 1;
        assert_eq!(pack.fetch(&world), Some(0), "the lighter one still fits");
        world.stats.free_capacity += 1;
        world.inventory[Slot::Head] = Some(Item::new(NUGGET));
        assert_eq!(pack.fetch(&world), None, "the old helmet needs a place too");
        world.containers.get_mut(&0).unwrap().capacity = 2;
        assert_eq!(pack.fetch(&world), Some(1));
    }

    fn open_window(world: &mut World, index: u8, id: u16, stored: &[Item]) {
        let items = match id {
            ot_sim::LOCKER => vec![Item::new(ot_sim::CHEST)],
            ot_sim::CHEST => vec![Item::new(ot_sim::BOX_I)],
            ot_sim::BOX_I => stored.to_vec(),
            _ => panic!("unexpected use {id}"),
        };
        let item = Some(Item::new(id));
        world.containers.insert(index, Container { item, capacity: 32, items, ..Default::default() });
    }

    #[test]
    fn a_penniless_bot_sets_out_for_its_rod() {
        use crate::brain::pack::tests::WAND;
        // Also with its last place taken by a wand from the box that it may not hold.
        for (sells_rod, refused) in [(true, false), (false, false), (false, true)] {
            let (mut town, mut world) = locker();
            if !sells_rod {
                town.learn_wares("Rashid", vec![ot_data::npcs::Ware { item: ot_sim::BACKPACK, charges: 20, pays: 0 }]);
            }
            let shared = Shared { knowledge: Rc::new(town), vocation: "druid".into(), ..Default::default() };
            let mut brain = brain_with(
                r#"[pack.weapons]
druid = ["rod"]
[goal.restock]
plan = "restock"
band = "important"
score = [{ input = "needy" }]
[plan.restock]
steps = [{ shop = ["bag", "weapon"] }]
[plan.main]
steps = [{ wait = 100 }]"#,
                shared,
            );
            helmet_in_the_box(&mut brain, &mut world);
            let mut types = world.items().clone();
            types.get_mut(ROD).unwrap().weight = 200;
            types.add(ot_data::ItemType { id: WAND, weight: 200, ..Default::default() });
            types.set_arms(WAND, types.arms(ROD).unwrap().clone());
            world.set_items_for_tests(Rc::new(types));
            brain.pack.depot.contents = Some(Depot { seen: 100_000, items: vec![(ROD, 1)] });
            if refused {
                world.containers.get_mut(&0).unwrap().items.push(Item::new(WAND));
                world.stats.free_capacity = 0;
                brain.pack.refused(WAND);
                assert_eq!(brain.pack.depot_weapon(&world), None, "a wand of its own stays in the bag");
                brain.pack.depot.fetched.push(WAND);
            }
            brain.pack.shops.learn_balance(0, 0.0);
            brain.in_the_game_since = Some(-100.0);
            let mut out = Vec::new();
            brain.tick(&world, 1.0, &mut out);
            assert!(brain.needy && brain.errand);
            assert!(out.iter().any(|d| matches!(d, Deed::UseItem { item_id: ot_sim::LOCKER, .. })));
        }
    }

    #[test]
    fn a_weapon_errand_tries_the_remembered_rod_once_then_buys_if_needed() {
        use crate::brain::pack::tests::{carry_out, SPEAR, WAND};
        use ot_game::{report::ShopOffer, Report};

        for case in ["unarmed", "makeshift", "gone", "silent", "refused", "unknown", "lost both", "lost both and gone"]
        {
            let (mut brain, mut world) = with_steps(r#"{ shop = ["bag", "weapon"] }, { wait = 100 }"#);
            helmet_in_the_box(&mut brain, &mut world);
            let mut types = world.items().clone();
            let stored = if case == "refused" { WAND } else { ROD };
            types.add(ot_data::ItemType { id: stored, weight: 200, ..Default::default() });
            types.set_arms(stored, types.arms(ROD).unwrap().clone());
            types.set_gear(
                stored,
                ot_data::items::Gear {
                    on: ot_data::items::WornOn::WeaponHand,
                    worth: 10,
                    line: "wand".into(),
                    level: 8,
                    vocations: vec!["druid".into()],
                },
            );
            if case == "makeshift" {
                let spear = crate::brain::pack::tests::items().arms(SPEAR).unwrap().clone();
                types.set_arms(SPEAR, spear);
                world.inventory[Slot::LeftHand] = Some(Item::new(SPEAR));
            }
            types.set_name(ot_sim::BACKPACK, "backpack");
            world.set_items_for_tests(Rc::new(types));
            world.containers.get_mut(&0).unwrap().capacity = 2;
            if case.starts_with("lost both") {
                world.inventory[BACK] = None;
                world.containers.clear();
                brain.pack.bag = None;
            }
            brain.pack.shops.learn_balance(200, 0.0);
            brain.pack.depot.contents =
                (case != "unknown").then_some(Depot { seen: 100_000, items: vec![(stored, 1)] });
            if case == "makeshift" {
                world.containers.get_mut(&0).unwrap().capacity = 1;
                assert_eq!(brain.pack.fetch(&world), None, "nowhere to put the spear");
                world.containers.get_mut(&0).unwrap().capacity = 2;
                assert_eq!(brain.pack.fetch(&world), Some(0), "also on an ordinary visit");
            }
            let pos = Position::new(103, 101, 7);
            let thing = crate::world::tests::creature(0x8000_0001, "Rashid", true, 0);
            world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
            let mut visits = 0usize;
            let mut bought = false;
            let mut money = 200;
            for step in 1..=650 {
                let now = f64::from(step) / 10.0;
                let mut out = Vec::new();
                brain.tick(&world, now, &mut out);
                for deed in out {
                    match deed {
                        Deed::UseItem { item_id: ot_sim::BACKPACK, index, .. } => {
                            let item = world.inventory[BACK];
                            world.containers.insert(index, Container { item, capacity: 2, ..Default::default() });
                        }
                        Deed::UseItem { item_id, index, .. } => {
                            if item_id == ot_sim::LOCKER {
                                assert!(brain.pack.knows_its_bag(&world));
                                visits += 1;
                                if case == "silent" {
                                    continue;
                                }
                            }
                            let there = if case.ends_with("gone") { HELMET } else { stored };
                            open_window(&mut world, index, item_id, &[Item::new(there)]);
                        }
                        Deed::CloseContainer(number) => {
                            world.containers.remove(&number);
                        }
                        Deed::MoveThing { from: Place::Held { container: 3, .. }, item_id, .. } => {
                            assert_eq!(item_id, stored);
                            world.containers.get_mut(&3).unwrap().items.clear();
                            world.containers.get_mut(&0).unwrap().items.push(Item::new(stored));
                        }
                        Deed::MoveThing { item_id: WAND, .. } => {} // The server refuses this one.
                        Deed::MoveThing { .. } => {
                            carry_out(&deed, &mut world.inventory, &mut world.containers.get_mut(&0).unwrap().items);
                        }
                        Deed::Say(words) if words.text() == world.rules.words.greeting => {
                            brain.pack.shops.npc_spoke("Rashid", "", now + 0.01);
                        }
                        Deed::Say(words) if words.text() == world.rules.words.trade => {
                            let rod = ShopOffer {
                                item_id: ROD,
                                subtype: 1,
                                name: "rod".into(),
                                weight: 200,
                                buy_price: 20,
                                sell_price: 0,
                            };
                            let bag = ShopOffer { item_id: ot_sim::BACKPACK, name: "backpack".into(), ..rod.clone() };
                            world.apply(Report::ShopOpen(vec![rod, bag]), now, &mut Vec::new());
                            world.apply(Report::ShopGoods { money, sellable: vec![] }, now, &mut Vec::new());
                        }
                        Deed::Say(words) if words.text() == world.rules.words.farewell => {
                            world.apply(Report::ShopClose, now, &mut Vec::new());
                        }
                        Deed::ShopBuy { item_id: ot_sim::BACKPACK, .. } => {
                            assert!(world.inventory[BACK].is_none());
                            world.inventory[BACK] = Some(Item::new(ot_sim::BACKPACK));
                            money -= 20;
                            world.apply(Report::ShopGoods { money, sellable: vec![] }, now, &mut Vec::new());
                        }
                        Deed::ShopBuy { item_id, .. } => {
                            assert_eq!(item_id, ROD);
                            bought = true;
                        }
                        _ => {}
                    }
                }
                if bought {
                    break;
                }
            }
            let found = matches!(case, "unarmed" | "makeshift" | "lost both");
            assert_eq!(visits, usize::from(case != "unknown"), "{case}");
            assert_eq!(world.containers.len(), 1, "{case}");
            assert!(brain.pack.depot.retry.is_none() || case == "silent", "{case}");
            assert_eq!(brain.pack.refuses(WAND), case == "refused", "{case}");
            assert_eq!(world.inventory[Slot::LeftHand], found.then_some(Item::new(ROD)), "{case}");
            assert_eq!(bought, !found, "{case}");
        }
    }

    #[test]
    fn after_a_restart_a_refused_valuable_helmet_still_goes_back_in_the_box() {
        let (mut town, mut world) = locker();
        town.values.insert(HELMET, crate::value::Value { equipment: true, effort: 50.0 });
        town.learn_wares("Rashid", vec![ot_data::npcs::Ware { item: HELMET, charges: 500, pays: 200 }]);
        let shared = Shared { knowledge: Rc::new(town), vocation: "knight".into(), ..Default::default() };
        let mut brain = brain_with(
            r#"[pack.loot]
effort = 30
worth = 20
[plan.main]
steps = [{ wait = 100 }]"#,
            shared,
        );
        helmet_in_the_box(&mut brain, &mut world);
        world.stats.level = 9;
        brain.pack.depot.contents.as_mut().unwrap().items.clear();
        world.containers.get_mut(&0).unwrap().items.push(Item::new(HELMET));
        for second in 1..=30 {
            brain.tick(&world, f64::from(second), &mut Vec::new());
        }
        assert!(brain.pack.refuses(HELMET));
        assert_eq!(brain.pack.shops.for_sale(HELMET), 0);
        assert_eq!(brain.pack.to_store(&brain.behavior.pack, &world, &brain.shared.knowledge), Some((0, 1)));
    }

    #[test]
    fn a_refused_helmet_goes_back_on_the_next_visit_and_stays_there() {
        for arrives in [true, false] {
            let (mut brain, mut world) = with_steps(
                r#"
                { depot = "store" }, { wait = 20 }, { depot = "store" },
                { wait = 5 }, { depot = "store" }, { wait = 100 }
            "#,
            );
            helmet_in_the_box(&mut brain, &mut world);
            brain.shared.vocation = "knight".into();
            world.stats.level = 9;
            let helmet = Item::new(HELMET);
            let mut stored = vec![helmet];
            let mut visits = 0usize;
            let mut moves = Vec::new();
            for step in 1..=700 {
                let mut out = Vec::new();
                brain.tick(&world, f64::from(step) / 10.0, &mut out);
                for deed in out {
                    match deed {
                        Deed::UseItem { item_id, index, .. } => {
                            visits += usize::from(item_id == ot_sim::LOCKER);
                            open_window(&mut world, index, item_id, &stored);
                        }
                        Deed::CloseContainer(number) => {
                            world.containers.remove(&number);
                        }
                        Deed::MoveThing { from, item_id, to, count } => {
                            assert_eq!((item_id, count), (HELMET, 1));
                            moves.push((visits, to));
                            if to == Place::Worn(Slot::Head) {
                                assert_eq!(world.containers.len(), 1);
                                continue; // The server leaves it in the bag.
                            }
                            let Place::Held { container, index } = to else { panic!("unexpected move") };
                            assert_eq!(index, ot_sim::DEPOT.anywhere);
                            let source = if container == 0 { 3 } else { 0 };
                            assert_eq!(from, Place::Held { container: source, index: 0 });
                            assert_eq!(world.containers.get_mut(&source).unwrap().items.pop(), Some(helmet));
                            if arrives {
                                world.containers.get_mut(&container).unwrap().items.push(helmet);
                            }
                            stored.clone_from(&world.containers[&3].items);
                        }
                        _ => {}
                    }
                }
            }
            let line = "takes a steel helmet out of the depot";
            assert_eq!(brain.news().iter().filter(|s| *s == line).count(), usize::from(arrives));
            assert_eq!(brain.lasting().iter().any(|s| s == line), arrives);
            assert_eq!(world.containers.len(), 1);
            let into = |container| Place::Held { container, index: ot_sim::DEPOT.anywhere };
            let wear = Place::Worn(Slot::Head);
            if arrives {
                assert_eq!(moves, [(1, into(0)), (1, wear), (1, wear), (2, into(3))]);
                assert_eq!(visits, 2);
                assert_eq!(stored, [helmet]);
                assert!(brain.pack.refuses(HELMET));
                assert_eq!(brain.pack.shops.for_sale(HELMET), 0);
                assert_eq!(brain.pack.fetch(&world), None);
            } else {
                assert_eq!(moves, [(1, into(0))]);
                assert!(brain.pack.depot.retry.is_some());
            }
        }
    }

    #[test]
    fn a_fight_on_the_way_puts_the_visit_off_and_one_at_the_locker_ends_it() {
        let booth = Position::new(102, 101, 7);
        let street = Position::new(101, 102, 7);
        for (start, interrupted) in [(street, street), (street, booth), (booth, booth)] {
            let (mut brain, mut world) = at_locker();
            stand_at(&mut world, start);
            world.conditions = world.conditions.with(ot_game::Condition::Poisoned);
            let mut out = Vec::new();
            brain.tick(&world, 1.0, &mut out);
            assert_eq!(
                brain.shared.claims.borrow().held_by(0).is_some(),
                start != booth,
                "poison matters at the locker"
            );
            stand_at(&mut world, interrupted);
            let on_the_way = interrupted != booth;
            brain.pack.depot.active = false; // Something else had the legs this time.
            brain.finish_depot_tick(&world, 1.1);
            assert!(brain.shared.claims.borrow().held_by(0).is_none());
            if on_the_way {
                assert!(brain.pack.depot.retry.is_none());
            } else {
                assert!(brain.pack.depot.retry.is_some_and(|until| until >= 601.0));
            }
            brain.tick(&world, 1.2, &mut out);
            assert_eq!(brain.shared.claims.borrow().held_by(0).is_some(), on_the_way, "it sets out again");
        }
    }

    #[test]
    fn what_a_shop_sells_is_kept_only_to_grow_into() {
        let (mut brain, mut world) = at_locker();
        helmet_in_the_box(&mut brain, &mut world);
        let mut town = crate::knowledge::tests::knowledge(&["##L##", "#...#", "#.T.#", "#####"]);
        town.values.insert(HELMET, crate::value::Value { equipment: true, effort: 50.0 });
        let loot = super::super::pack::Loot { take: vec![], free_ounces: 30, food: 1, worth: Some(20), keep: vec![] };
        let pack = &mut brain.pack;
        pack.depot.limits = Some(Limits { effort: 30.0, share: 0.02 });
        world.stats.level = 8;
        assert!(pack.collectible(&loot, &world, &town, HELMET), "nobody sells it");
        town.learn_wares("Rashid", vec![ot_data::npcs::Ware { item: HELMET, charges: 500, pays: 0 }]);
        assert!(!pack.collectible(&loot, &world, &town, HELMET), "a druid never wears it");
        pack.set_vocation("knight");
        assert!(pack.collectible(&loot, &world, &town, HELMET), "for the next level");
        world.stats.level = 9;
        assert!(!pack.collectible(&loot, &world, &town, HELMET), "it can buy one now");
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
    fn a_full_stomach_or_a_trade_called_off_does_not_end_the_visit() {
        let lines = at_locker().1.rules.lines;
        for (line, goes_on) in [(lines.full, true), (lines.trade_cancelled, true), ("Sorry, not possible.", false)] {
            let (mut brain, mut world) = at_locker();
            brain.tick(&world, 1.0, &mut Vec::new());
            let (number, _) = brain.pack.depot.visit.as_ref().unwrap().opening.unwrap();
            open_window(&mut world, number, ot_sim::LOCKER, &[]);
            let said = crate::world::Event::Message { class: ot_game::report::Notice::Small, text: line.into() };
            brain.on_events(&world, &[said], 1.1);
            let mut out = Vec::new();
            brain.tick(&world, 3.1, &mut out);
            let opens = out.iter().any(|d| matches!(d, Deed::UseItem { item_id: ot_sim::CHEST, .. }));
            assert_eq!(opens, goes_on, "{line}");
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
