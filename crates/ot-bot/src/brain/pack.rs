//! What the bot carries, and what it does about it: it keeps its backpack open as
//! players do, eats when it is not at its best, and takes what it wants out of the
//! bodies of what it killed.
//!
//! All of it happens beside whatever plan is running; only the walk to a body
//! needs the legs, and the hunting step lends them.

use super::reflexes::{BELT, HANDS};
use crate::knowledge::Knowledge;
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::world::{Entry, Event, World};
use ot_data::items::{flag, ItemGroup};
use ot_data::{ItemTypes, WeaponKind};
use ot_protocol::game::server::message_class;
use ot_protocol::game::ClientMsg;
use ot_protocol::{Item, Position};

/// Something carried is addressed like this, whichever bag it is in.
const CARRIED: Position = Position { x: 0xFFFF, y: 0, z: 0 };
/// The inventory slot of the backpack.
const BACK: u16 = 3;
/// The server answers a request about a container within this long, or not at all.
const ANSWER_SECONDS: f64 = 2.0;
/// A body nobody got round to is forgotten after this long.
const BODY_SECONDS: f64 = 60.0;
/// Bodies further off than this are somebody else's.
const BODY_TILES: u32 = 8;
/// After "You are full." there is no point in trying for a while.
const FULL_SECONDS: f64 = 300.0;
/// With nothing to eat, look again after this long.
const NO_FOOD_SECONDS: f64 = 5.0;
/// A body that takes longer than this is not worth it.
const JOB_SECONDS: f64 = 30.0;
/// The walk to a body is tried this often.
const WALKS_TO_A_BODY: u8 = 2;
/// The hand a weapon is held in.
const WEAPON_HAND: usize = 6;
/// When putting on a weapon came to nothing, it is not tried again for this long.
const ARM_AGAIN_SECONDS: f64 = 600.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackDefs {
    /// `None`: bodies are left alone.
    pub loot: Option<Loot>,
    /// `None`: the bot does not eat.
    pub eat: Option<Eat>,
    /// `None`: the bot buys nothing.
    pub supplies: Option<Supplies>,
}

/// What a bot likes to leave town with.
#[derive(Clone, Debug, PartialEq)]
pub struct Supplies {
    /// Pieces of food.
    pub food: u32,
    /// Potions, of the kinds the heal reflex drinks.
    pub potions: u32,
    /// Arrows or bolts, for a bot that has a bow or crossbow.
    pub ammo: u32,
    /// The share of the money at hand that one visit to a shop may cost.
    pub spend: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loot {
    /// Item names, in lower case, that are always taken.
    pub take: Vec<String>,
    /// Whether anything edible is taken too.
    pub food: bool,
    /// Anything a shop the bot knows pays at least this much for is taken, and
    /// sold in town. `None`: nothing is taken to be sold.
    pub worth: Option<u32>,
    /// Item names, in lower case, that are never sold.
    pub keep: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Eat {
    /// The shortest and the longest time between two bites, in seconds.
    pub every: (f64, f64),
}

/// A body being seen to.
#[derive(Debug)]
struct Job {
    at: Position,
    since: f64,
    /// How often the bot set out for it.
    walks: u8,
    /// The number asked for the body's container, the body's item, and when.
    asked: Option<(u8, u16, f64)>,
    /// The body is open under this number.
    open: Option<u8>,
    /// What is on its way into the backpack: how full the body was, the item,
    /// since when, and how many of it are meant for a shop.
    moving: Option<(usize, u16, f64, u32)>,
    /// Things that would not come out.
    stuck: Vec<u16>,
}

#[derive(Debug, Default)]
pub struct Pack {
    /// The number of the open backpack.
    bag: Option<u8>,
    asked: Option<(u8, f64)>,
    next_try: Option<f64>,
    next_meal: f64,
    /// What is being fought, where it was last seen, and whether its kind ever
    /// carries anything.
    watched: Option<(u32, Position, bool)>,
    /// Where things the bot killed lie, and since when.
    bodies: Vec<(Position, f64)>,
    job: Option<Job>,
    /// Nobody's hands are faster than this.
    hands_free_at: f64,
    /// A weapon or its ammunition is being put on: what the bot wore when it
    /// asked, and when.
    arming: Option<([Option<Item>; 11], f64)>,
    no_arming_until: f64,
    /// When the server was last asked something it may answer in words.
    last_request: f64,
    /// Bodies asked for and then left: should one still open, it is closed.
    /// What the bot remembers about its errands at shops.
    pub shops: super::shopping::Memory,
    late: Vec<(u8, u16, f64)>,
}

impl Pack {
    pub fn on_events(&mut self, events: &[Event], now: f64) {
        for event in events {
            match event {
                Event::Message { class, text } if *class == message_class::STATUS_SMALL && text == "You are full." => {
                    self.next_meal = now + FULL_SECONDS;
                }
                Event::Died => *self = Self::default(),
                _ => {}
            }
        }
    }

    /// Keeps the backpack open: that is how the bot knows what it carries.
    pub fn tick(&mut self, world: &World, now: f64, rng: &mut Rng, out: &mut Vec<ClientMsg>) {
        // A body that opens after the bot has turned away from it.
        self.late.retain(|(_, _, asked)| now - asked <= 2.0 * ANSWER_SECONDS);
        let opened = |(number, item, _): &(u8, u16, f64)| {
            world.containers.get(number).is_some_and(|c| c.item.is_some_and(|it| it.id == *item))
        };
        if let Some(i) = self.late.iter().position(opened) {
            out.push(ClientMsg::CloseContainer(self.late.remove(i).0));
        }
        let Some(bag) = world.inventory.get(usize::from(BACK)).copied().flatten() else { return };
        if self.bag.is_some_and(|number| !world.containers.contains_key(&number)) {
            self.bag = None;
        }
        if self.bag.is_some() {
            self.arm(world, now, rng, out);
            return;
        }
        if let Some((number, at)) = self.asked {
            let opened = world.containers.get(&number).is_some_and(|c| c.item.is_some_and(|item| item.id == bag.id));
            if opened {
                (self.bag, self.asked) = (Some(number), None);
            } else if now - at > ANSWER_SECONDS {
                // No answer, or it was open already and this closed it: once more.
                (self.asked, self.next_try) = (None, Some(now + rng.range(1.0, 3.0)));
            }
            return;
        }
        // Not the very moment it arrives.
        let next_try = *self.next_try.get_or_insert_with(|| now + rng.range(2.0, 6.0));
        if now < next_try {
            return;
        }
        let for_a_body = self.job.as_ref().and_then(|job| job.asked).map(|(number, _, _)| number);
        let Some(number) = free_number(world, for_a_body) else { return };
        let pos = Position { x: 0xFFFF, y: BACK, z: 0 };
        out.push(ClientMsg::UseItem { pos, item_id: bag.id, stack_pos: 0, index: number });
        self.asked = Some((number, now));
        self.last_request = now;
    }

    /// Sees to it that a bot with a bow and arrows in its backpack holds them: one
    /// thing at a time, as hands do it.
    fn arm(&mut self, world: &World, now: f64, rng: &mut Rng, out: &mut Vec<ClientMsg>) {
        if let Some((before, at)) = self.arming {
            if world.inventory != before {
                self.arming = None;
                self.hands_free_at = now + rng.range(0.8, 2.0);
            } else if now - at > ANSWER_SECONDS {
                // Too heavy, not for this vocation, no room: whatever the reason.
                self.arming = None;
                self.no_arming_until = now + ARM_AGAIN_SECONDS;
            }
            return;
        }
        if self.job.is_some() || now < self.hands_free_at || now < self.no_arming_until {
            return;
        }
        let Some((number, bag)) = self.bag.and_then(|number| Some((number, world.containers.get(&number)?))) else {
            return;
        };
        let room = bag.items.len() < usize::from(bag.capacity);
        if let Some(step) = arming(world.item_types(), &world.inventory, number, &bag.items, room) {
            out.push(step);
            self.arming = Some((world.inventory, now));
            self.last_request = now;
        }
    }

    /// What is in the backpack, as far as the bot has seen.
    pub fn carried<'a>(&self, world: &'a World) -> &'a [ot_protocol::Item] {
        self.bag.and_then(|number| world.containers.get(&number)).map_or(&[], |c| c.items.as_slice())
    }

    /// Whether the backpack is open, so that what is in it is known.
    pub fn knows_its_bag(&self, world: &World) -> bool {
        self.bag.is_some_and(|number| world.containers.contains_key(&number))
    }

    /// Everything the bot has on it: what it wears or holds, and what is in the
    /// backpack. A shop puts what was bought into a free hand or the belt before
    /// it uses the backpack, so food and potions are counted here.
    pub fn at_hand<'a>(&self, world: &'a World) -> impl Iterator<Item = &'a ot_protocol::Item> {
        world.inventory.iter().flatten().chain(self.carried(world))
    }

    /// When the server was last asked something it may answer with a line like
    /// "Sorry, not possible.": whoever else waits for such an answer should know.
    pub fn last_request(&self) -> f64 {
        self.last_request
    }

    /// Eats when health or mana are not full and there is something to eat.
    /// Returns what it did, for the debug view.
    pub fn eat(
        &mut self,
        def: &Eat,
        world: &World,
        knowledge: &Knowledge,
        rng: &mut Rng,
        now: f64,
        out: &mut Vec<ClientMsg>,
    ) -> Option<String> {
        let stats = &world.stats;
        let at_its_best = stats.health >= stats.max_health && stats.mana >= stats.max_mana;
        if world.dead || stats.max_health == 0 || at_its_best || now < self.next_meal {
            return None;
        }
        let Some(food) = self.at_hand(world).find(|item| knowledge.food(item.id).is_some()) else {
            self.next_meal = now + NO_FOOD_SECONDS;
            return None;
        };
        out.push(ClientMsg::UseItem { pos: CARRIED, item_id: food.id, stack_pos: 0, index: 0 });
        self.last_request = now;
        self.next_meal = now + rng.range(def.every.0, def.every.1);
        Some(format!("eats: {}", world.items().name(food.id)))
    }

    /// Follows the fight: when what the bot was fighting is dead, its body is one
    /// to see to. Called on every step of a hunt.
    pub fn watch(&mut self, world: &World, knowledge: &Knowledge, target: Option<u32>, now: f64) {
        let alive = |id: u32| world.creatures.get(&id).is_some_and(|c| c.health_percent > 0);
        if let Some((id, at, drops)) = self.watched {
            if target != Some(id) || !alive(id) {
                self.watched = None;
                let near = world.pos.is_some_and(|here| here.z == at.z && here.distance(at) <= BODY_TILES);
                if !alive(id) && near && drops {
                    self.bodies.push((at, now));
                }
            }
        }
        if let Some(foe) = target.and_then(|id| world.creatures.get(&id)).filter(|c| c.health_percent > 0) {
            // Everybody knows which monsters never carry anything; of one the
            // files do not describe, the bot has a look.
            let drops = knowledge.beast(&foe.name).is_none_or(|beast| beast.drops);
            self.watched = Some((foe.id, foe.pos, drops));
        }
    }

    /// Sees to the bodies, one at a time: walks up, opens, takes what is wanted.
    /// Returns whether it is busy with one. With `hold` it keeps its hands still:
    /// something else is waiting for the server's answer.
    #[allow(clippy::too_many_arguments)]
    pub fn loot(
        &mut self,
        def: &Loot,
        world: &World,
        knowledge: &Knowledge,
        mover: &mut Mover,
        rng: &mut Rng,
        hold: bool,
        now: f64,
        out: &mut Vec<ClientMsg>,
    ) -> bool {
        let Some(here) = world.pos else { return false };
        self.bodies.retain(|(_, since)| now - since < BODY_SECONDS);
        if self.job.is_none() {
            let nearest = (0..self.bodies.len()).min_by_key(|i| self.bodies[*i].0.distance(here));
            let Some(i) = nearest else { return false };
            let (at, _) = self.bodies.remove(i);
            let (since, walks) = (now, 0);
            self.job = Some(Job { at, since, walks, asked: None, open: None, moving: None, stuck: Vec::new() });
            // A look at what fell, then the hands.
            self.hands_free_at = now + rng.range(0.3, 1.0);
        }
        if self.job.as_ref().is_some_and(|job| now - job.since > JOB_SECONDS) {
            self.drop_job(out);
            return false;
        }
        let Some(job) = self.job.as_mut() else { return false };
        if here.z != job.at.z || here.distance(job.at) > 1 {
            let under_way = mover.goal() == Some(job.at) && *mover.state() == MoveState::Moving;
            if !under_way && job.walks >= WALKS_TO_A_BODY {
                // No way to it: leave it.
                self.drop_job(out);
                return false;
            }
            if !under_way {
                mover.go(job.at, 1, now);
                job.walks += 1;
            }
            return true;
        }
        if now < self.hands_free_at || hold {
            return true;
        }
        let pause = |rng: &mut Rng| now + rng.range(0.3, 0.9);
        let Some(number) = job.open else {
            match job.asked {
                None => match body_on(world, job.at).zip(free_number(world, self.asked.map(|(number, _)| number))) {
                    Some(((stack_pos, item_id), index)) => {
                        out.push(ClientMsg::UseItem { pos: job.at, item_id, stack_pos, index });
                        job.asked = Some((index, item_id, now));
                        self.last_request = now;
                    }
                    // Rotted away, or somebody carried it off.
                    None => self.job = None,
                },
                // Open, and the body it asked for rather than something else
                // that came to sit under the same number.
                Some((number, item, _))
                    if world.containers.get(&number).is_some_and(|c| c.item.is_some_and(|it| it.id == item)) =>
                {
                    job.open = Some(number);
                    self.hands_free_at = pause(rng);
                }
                // Nothing in it, or not the bot's to open.
                Some((_, _, at)) if now - at > ANSWER_SECONDS => self.job = None,
                Some(_) => {}
            }
            return self.job.is_some();
        };
        let Some(body) = world.containers.get(&number) else {
            self.job = None;
            return false;
        };
        if let Some((before, item, since, to_sell)) = job.moving {
            if body.items.len() < before {
                self.shops.took_to_sell(item, to_sell);
                job.moving = None;
                self.hands_free_at = pause(rng);
            } else if now - since > ANSWER_SECONDS {
                // Too heavy, no room: whatever the reason, not this one.
                job.stuck.push(item);
                job.moving = None;
            }
            return true;
        }
        // What is taken to be kept, and what only because a shop pays for it.
        let kept = |item: &ot_protocol::Item| {
            let name = world.items().name(item.id).to_lowercase();
            def.take.contains(&name) || (def.food && knowledge.food(item.id).is_some())
        };
        let to_sell = |item: &ot_protocol::Item| {
            !kept(item) && def.worth.is_some_and(|worth| knowledge.worth(item.id) >= worth.max(1))
        };
        let wanted = |item: &ot_protocol::Item| !job.stuck.contains(&item.id) && (kept(item) || to_sell(item));
        match body.items.iter().position(wanted) {
            Some(slot) => {
                let item = body.items[slot];
                let for_a_shop = if to_sell(&item) { item.count().min(100) } else { 0 };
                let from = Position { x: 0xFFFF, y: 0x40 | u16::from(number), z: slot as u8 };
                let to = Position { x: 0xFFFF, y: BACK, z: 0 };
                let count = item.count().min(100) as u8;
                out.push(ClientMsg::MoveThing { from, item_id: item.id, stack_pos: slot as u8, to, count });
                job.moving = Some((body.items.len(), item.id, now, for_a_shop));
                self.last_request = now;
            }
            None => {
                out.push(ClientMsg::CloseContainer(number));
                self.job = None;
                self.hands_free_at = pause(rng);
            }
        }
        true
    }

    /// The hunt is over or was broken off: what lies there stays there.
    pub fn leave_the_bodies(&mut self, out: &mut Vec<ClientMsg>) {
        self.drop_job(out);
        self.bodies.clear();
        self.watched = None;
    }

    /// Turns away from the body in hand: closes it, or remembers to close it
    /// should the server still open it.
    fn drop_job(&mut self, out: &mut Vec<ClientMsg>) {
        let Some(job) = self.job.take() else { return };
        match (job.open, job.asked) {
            (Some(number), _) => out.push(ClientMsg::CloseContainer(number)),
            (None, Some(asked)) => self.late.push(asked),
            (None, None) => {}
        }
    }
}

/// A container number nobody uses: the lowest, as a client would pick.
fn free_number(world: &World, taken: Option<u8>) -> Option<u8> {
    (0..16).find(|number| !world.containers.contains_key(number) && Some(*number) != taken)
}

/// The newest body on a tile: its place in the stack and its item. A body is
/// something that holds things and cannot be picked up, or is called dead.
fn body_on(world: &World, at: Position) -> Option<(u8, u16)> {
    let looks_dead = |id: u16| {
        let name = world.items().name(id).to_lowercase();
        let by_name = name.starts_with("dead ") || name.starts_with("slain ") || name.starts_with("remains of ");
        let Some(kind) = world.items().get(id) else { return by_name };
        let lies_there = kind.top_order == 0 && !kind.is_ground();
        let holds_things = kind.group == ItemGroup::Container && !kind.has(flag::PICKUPABLE);
        lies_there && (by_name || holds_things)
    };
    world.tiles.get(&at)?.iter().enumerate().find_map(|(i, entry)| match entry {
        Entry::Item(item) if looks_dead(item.id) => Some((u8::try_from(i).ok()?, item.id)),
        _ => None,
    })
}
/// The next thing to move so that the bot holds a distance weapon it has
/// ammunition for: what is in the way goes into the backpack, the weapon into
/// the hand, the ammunition into the belt. `None` when there is nothing to do:
/// who holds a blade or a wand keeps it.
fn arming(
    items: &ItemTypes,
    inventory: &[Option<Item>; 11],
    number: u8,
    bag: &[Item],
    room: bool,
) -> Option<ClientMsg> {
    let arms = |item: &Item| items.arms(item.id);
    let is_ammo = |item: &Item, kind: &str| {
        arms(item).is_some_and(|a| a.kind == WeaponKind::Ammunition && a.ammo.as_deref() == Some(kind))
    };
    let body = |slot: usize| Position { x: 0xFFFF, y: slot as u16, z: 0 };
    let stow = |slot: usize, item: Item| {
        let count = item.count().min(100) as u8;
        room.then_some(ClientMsg::MoveThing {
            from: body(slot),
            item_id: item.id,
            stack_pos: 0,
            to: body(BACK.into()),
            count,
        })
    };
    let wear = |index: usize, slot: usize| {
        let (item, from) = (bag[index], Position { x: 0xFFFF, y: 0x40 | u16::from(number), z: index as u8 });
        let count = item.count().min(100) as u8;
        ClientMsg::MoveThing { from, item_id: item.id, stack_pos: index as u8, to: body(slot), count }
    };
    let held: Vec<(usize, Item)> = HANDS.iter().filter_map(|slot| Some((*slot, inventory[*slot]?))).collect();
    let fights_near = |item: &Item| arms(item).is_some_and(|a| matches!(a.kind, WeaponKind::Melee | WeaponKind::Wand));
    if held.iter().any(|(_, item)| fights_near(item)) {
        return None;
    }
    let in_hand = held.iter().find_map(|(_, item)| arms(item).filter(|a| a.kind == WeaponKind::Distance));
    let Some(weapon) = in_hand else {
        // One in the backpack, with something to shoot.
        let loaded = |kind: &str| bag.iter().chain(inventory[BELT].iter()).any(|item| is_ammo(item, kind));
        let (index, weapon) = bag.iter().enumerate().find_map(|(index, item)| {
            let weapon = arms(item).filter(|a| a.kind == WeaponKind::Distance)?;
            weapon.ammo.as_deref().is_some_and(loaded).then_some((index, weapon))
        })?;
        return match held.iter().find(|(slot, _)| weapon.two_handed || *slot == WEAPON_HAND) {
            Some((slot, item)) => stow(*slot, *item),
            None => Some(wear(index, WEAPON_HAND)),
        };
    };
    let kind = weapon.ammo.as_deref()?;
    let spare = bag.iter().position(|item| is_ammo(item, kind));
    match inventory[BELT] {
        Some(item) if is_ammo(&item, kind) => None,
        Some(item) => spare.and_then(|_| stow(BELT, item)),
        None => spare.map(|index| wear(index, BELT)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SWORD: u16 = 1;
    const BOW: u16 = 2;
    const ARROW: u16 = 3;
    const SHIELD: u16 = 4;
    const HAM: u16 = 5;

    fn items() -> ItemTypes {
        let mut items = ItemTypes::from_types((1..=5).map(|id| ot_data::ItemType { id, ..Default::default() }));
        let xml = r#"<items>
	<item id="1" name="sword"><attribute key="weaponType" value="sword" /></item>
	<item id="2" name="bow">
		<attribute key="weaponType" value="distance" />
		<attribute key="slotType" value="two-handed" />
		<attribute key="ammotype" value="arrow" />
		<attribute key="range" value="6" />
	</item>
	<item id="3" name="arrow">
		<attribute key="weaponType" value="ammunition" />
		<attribute key="ammotype" value="arrow" />
	</item>
	<item id="4" name="shield"><attribute key="weaponType" value="shield" /></item>
	<item id="5" name="ham" />
</items>"#;
        items.apply_xml(xml).unwrap();
        items
    }

    /// Does what the server would do with the move, so the next can be asked for.
    fn carry_out(step: &ClientMsg, inventory: &mut [Option<Item>; 11], bag: &mut Vec<Item>) {
        let ClientMsg::MoveThing { from, to, .. } = step else { panic!("{step:?}") };
        let item = if from.y >= 0x40 {
            bag.remove(usize::from(from.z))
        } else {
            inventory[usize::from(from.y)].take().expect("something worn there")
        };
        if to.y == BACK {
            bag.insert(0, item);
        } else {
            assert!(inventory[usize::from(to.y)].replace(item).is_none(), "the slot was taken");
        }
    }

    #[test]
    fn a_paladin_puts_on_the_bow_and_arrows_it_carries() {
        let items = items();
        let arrows = Item { id: ARROW, subtype: Some(50) };
        let mut inventory = [None; 11];
        inventory[5] = Some(Item::new(SHIELD));
        inventory[BELT] = Some(Item::new(HAM));
        let mut bag = vec![Item::new(HAM), Item::new(BOW), arrows];
        let mut moves = 0;
        while let Some(step) = arming(&items, &inventory, 0, &bag, true) {
            carry_out(&step, &mut inventory, &mut bag);
            moves += 1;
            assert!(moves <= 4, "it never ends: {inventory:?} {bag:?}");
        }
        // The shield off, the bow on, the ham out of the belt, the arrows in.
        assert_eq!(moves, 4);
        assert_eq!((inventory[5], inventory[6], inventory[BELT]), (None, Some(Item::new(BOW)), Some(arrows)));
        assert_eq!(bag.iter().map(|item| item.id).collect::<Vec<_>>(), [HAM, SHIELD, HAM]);
    }

    #[test]
    fn nobody_swaps_a_blade_for_a_bow_or_takes_up_a_bow_without_arrows() {
        let items = items();
        let quiver = [Item::new(BOW), Item { id: ARROW, subtype: Some(50) }];
        let mut knight = [None; 11];
        knight[6] = Some(Item::new(SWORD));
        knight[5] = Some(Item::new(SHIELD));
        assert_eq!(arming(&items, &knight, 0, &quiver, true), None);
        let mut hands_full = [None; 11];
        hands_full[5] = Some(Item::new(SHIELD));
        assert_eq!(arming(&items, &hands_full, 0, &[Item::new(BOW)], true), None, "no arrows");
        assert_eq!(arming(&items, &hands_full, 0, &quiver, false), None, "no room for the shield");
        // With the bow in hand and the arrows spent, what is left in the backpack goes in the belt.
        let mut archer = [None; 11];
        archer[6] = Some(Item::new(BOW));
        assert!(arming(&items, &archer, 0, &[Item::new(HAM)], true).is_none());
        let refill = arming(&items, &archer, 3, &[Item::new(HAM), Item { id: ARROW, subtype: Some(7) }], true);
        let from = Position { x: 0xFFFF, y: 0x43, z: 1 };
        let to = Position { x: 0xFFFF, y: BELT as u16, z: 0 };
        assert_eq!(refill, Some(ClientMsg::MoveThing { from, item_id: ARROW, stack_pos: 1, to, count: 7 }));
    }
}
