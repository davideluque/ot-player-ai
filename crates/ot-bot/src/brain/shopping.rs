//! Errands at shop NPCs: sell what was brought home to sell, buy food and
//! potions for the next trip. One plan step sees to a list of errands; it goes
//! to the nearest NPC that serves the first one, does there everything on the
//! list that NPC can do, and goes on to the next.
//!
//! The talk is what a player types: "hi" aloud, "trade" and "bye" to the NPC.
//! Which NPC deals in what comes from the server's own NPC scripts; what it
//! really offers and pays is read from the shop window once it is open. After
//! each deal the bot waits for the server to say what it has now.
//!
//! Only what the bot took from a body in order to sell it is sold: never what
//! it came with.

use super::pack::{Armed, Kit, Pack, PackDefs};
use super::reflexes::ReflexDefs;
use super::tree::{Ctx, Status};
use crate::knowledge::Knowledge;
use crate::mover::MoveState;
use crate::world::{Shop, World};
use ot_data::npcs::Ware;
use ot_data::{ItemTypes, WeaponKind};
use ot_protocol::game::client::Speech;
use ot_protocol::game::server::ShopOffer;
use ot_protocol::game::ClientMsg;
use ot_protocol::{CreatureKind, Position};
use std::collections::HashMap;

/// A visit that takes longer than this, from the greeting on, is broken off.
const VISIT_SECONDS: f64 = 60.0;
/// And so is a walk to the shop that takes longer than this.
const WALK_SECONDS: f64 = 240.0;
/// The NPC answers a greeting within this long, or did not hear it.
const ANSWER_SECONDS: f64 = 6.0;
/// The server answers a deal within this long, or nothing came of it.
const DEAL_SECONDS: f64 = 3.0;
/// NPCs hear a player this far off.
const EARSHOT: u32 = 3;
/// How long to wait for an NPC that has strolled out of earshot behind its
/// counter to come back.
const STROLL_SECONDS: f64 = 20.0;
/// Nobody strikes more deals than this in one visit.
const DEALS_A_VISIT: u8 = 12;
/// After paying for nothing (too heavy, not enough money after all, or whatever
/// the NPC's reason), the bot does not try to buy that kind of thing again for
/// this long.
const FUTILE_SECONDS: f64 = 1800.0;
/// A shop where nobody answered is left alone for this long.
const SHUN_SECONDS: f64 = 600.0;
/// Nobody walks to a shop for fewer arrows than this, unless that is all it lacks.
const AMMO_AT_LEAST: u32 = 20;
/// With an empty quiver, fewer will do for a start.
const AMMO_IN_NEED: u32 = 10;
/// Below this share of its health a bot with nothing to eat needs food now.
const HURT_SHARE: f64 = 0.8;
/// How many a bot likes to have of a weapon that comes in a bundle and breaks,
/// like spears.
const SPARE_WEAPONS: u32 = 12;
/// Nobody goes out with fewer of them than this: the last one would break among
/// the monsters. A bot that cannot pay for so many makes do with its fists first.
const WEAPONS_AT_LEAST: u32 = 3;
/// How long something a bot needed and could not get at a shop is left alone.
const NEED_FUTILE_SECONDS: f64 = 600.0;
/// What the bot carries is not known before its backpack is open: the errands
/// wait this long for that, at most.
const BAG_SECONDS: f64 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Errand {
    Sell,
    Food,
    Potions,
    /// Arrows or bolts for the bow or crossbow the bot has.
    Ammo,
    /// A backpack, for a bot that has none.
    Bag,
    /// Something to fight with, for a bot that has nothing.
    Weapon,
}

impl Errand {
    pub const NAMES: &'static str = "sell, food, potions, ammo, bag";

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "sell" => Some(Errand::Sell),
            "food" => Some(Errand::Food),
            "potions" => Some(Errand::Potions),
            "ammo" => Some(Errand::Ammo),
            "bag" => Some(Errand::Bag),
            "weapon" => Some(Errand::Weapon),
            _ => None,
        }
    }
}

/// What a bot remembers about its errands from one plan to the next.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    /// What it took from bodies in order to sell it, and how many.
    for_sale: HashMap<u16, u32>,
    /// Kinds of purchase that came to nothing, and until when they are left alone.
    futile: Vec<(Errand, f64)>,
    /// Shops where nobody answered, and until when they are left alone.
    shunned: Vec<(Position, f64)>,
    /// What the bot has in the bank, once it has heard or seen it, and when it
    /// last did.
    balance: Option<(u32, f64)>,
    /// When an NPC last said something to the bot.
    npc_spoke: Option<(String, f64)>,
    /// Bankers that turned out to keep no account for the bot: a guild's banker,
    /// say. Learned once, by asking.
    no_bank: Vec<Position>,
}

impl Memory {
    pub fn took_to_sell(&mut self, item: u16, count: u32) {
        if count > 0 {
            *self.for_sale.entry(item).or_default() += count;
        }
    }

    fn sold(&mut self, item: u16, count: u32) {
        if let Some(left) = self.for_sale.get_mut(&item) {
            *left = left.saturating_sub(count);
        }
        self.for_sale.retain(|_, left| *left > 0);
    }

    /// What the bot has in the bank, if it knows.
    pub fn balance(&self) -> Option<u32> {
        self.balance.map(|(gold, _)| gold)
    }

    /// When the bot last learned what it has in the bank; long ago if never.
    pub fn balance_heard_at(&self) -> f64 {
        self.balance.map_or(f64::NEG_INFINITY, |(_, at)| at)
    }

    /// When this NPC last said something to the bot, if it was the last to; long ago if not.
    pub fn npc_spoke_at(&self, npc: &str) -> f64 {
        match &self.npc_spoke {
            Some((name, at)) if name.eq_ignore_ascii_case(npc) => *at,
            _ => f64::NEG_INFINITY,
        }
    }

    pub fn npc_spoke(&mut self, npc: &str, now: f64) {
        self.npc_spoke = Some((npc.to_string(), now));
    }

    /// Whether the bot has found this banker to be none for it.
    pub fn is_no_bank(&self, banker: Position) -> bool {
        self.no_bank.contains(&banker)
    }

    pub fn learn_it_is_no_bank(&mut self, banker: Position) {
        if !self.is_no_bank(banker) {
            self.no_bank.push(banker);
        }
    }

    pub fn learn_balance(&mut self, gold: u32, now: f64) {
        self.balance = Some((gold, now));
    }

    pub(crate) fn for_sale(&self, item: u16) -> u32 {
        self.for_sale.get(&item).copied().unwrap_or(0)
    }

    fn is_futile(&self, errand: Errand, now: f64) -> bool {
        self.futile.iter().any(|(what, until)| *what == errand && now < *until)
    }

    fn is_shunned(&self, shop: Position, now: f64) -> bool {
        self.shunned.iter().any(|(at, until)| *at == shop && now < *until)
    }

    fn forget_the_old(&mut self, now: f64) {
        self.futile.retain(|(_, until)| now < *until);
        self.shunned.retain(|(_, until)| now < *until);
    }
}

#[derive(Debug)]
enum Stage {
    Walking { walks: u8 },
    Greet { closed_at: f64 },
    Ask { since: f64, asked: bool },
    Deal,
    Leave { since: f64, said: bool },
}

/// A deal the server has been asked for.
#[derive(Clone, Copy, Debug)]
enum Asked {
    Sale { item: u16, amount: u32 },
    Purchase { errand: Errand, item: u16, cost: u32 },
}

#[derive(Debug)]
struct Pending {
    asked: Asked,
    at: f64,
    /// The shop window's count of updates and the bot's money when it asked.
    updates: u32,
    money: u32,
}

#[derive(Debug)]
struct Visit {
    npc: String,
    /// The shop's place in the knowledge.
    shop: Position,
    stage: Stage,
    since: f64,
    next_at: f64,
    greetings: u8,
    deals: u8,
    /// Items already offered for sale here, and errands already bought for.
    sold: Vec<u16>,
    tried: Vec<Errand>,
    /// What may still be spent here; settled when the first purchase is thought of.
    allowance: Option<u32>,
    pending: Option<Pending>,
    /// The deals were gone through to the end.
    done: bool,
}

#[derive(Debug, Default)]
pub struct Shopping {
    started: bool,
    waiting_since: Option<f64>,
    todo: Vec<Errand>,
    /// Shops already seen on this round: nobody goes back to argue.
    visited: Vec<Position>,
    visit: Option<Visit>,
}

/// What the bot would do at a shop, given what it carries and the settings.
struct Wishes<'a> {
    world: &'a World,
    knowledge: &'a Knowledge,
    /// What a bot with nothing to fight with would buy.
    weapon: Option<u16>,
    /// How many of those it has, in its hands and its backpack.
    weapons: u32,
    food: u32,
    /// The potions of the heal reflex, best first: item and the name it goes by there.
    potion_kinds: Vec<(u16, String)>,
    potions: u32,
    /// What the bot's bow or crossbow shoots, and how much of it the bot has.
    ammo_kind: Option<String>,
    ammo: u32,
    gold: u32,
    now: f64,
    memory: Memory,
    defs: &'a PackDefs,
    kit: Kit,
    /// Hurt enough to need food for it.
    hurt: bool,
    /// What is in the backpack.
    carried: Vec<u16>,
}

/// What a bot cannot well do without any longer: the errands a shop it can pay
/// would settle, and those it has no money for.
pub fn pressing(
    world: &World,
    knowledge: &Knowledge,
    pack: &Pack,
    defs: &PackDefs,
    reflex_defs: &ReflexDefs,
    now: f64,
) -> (Vec<Errand>, Vec<Errand>) {
    let Some(here) = world.pos else { return (Vec::new(), Vec::new()) };
    let wishes = Wishes::new(world, knowledge, pack, defs, reflex_defs, now);
    let wanted = [Errand::Bag, Errand::Ammo, Errand::Weapon, Errand::Food];
    let wanted = wanted.into_iter().filter(|errand| wishes.pressing(*errand));
    // A shop where nobody answered a moment ago is no help for now.
    let open = |place: &&crate::knowledge::Place| !wishes.memory.is_shunned(place.center, now);
    wanted.partition(|errand| knowledge.shops_with(here, |ware| wishes.served_by(*errand, ware)).iter().any(open))
}

/// Whether a walk to a shop would do something for the bot right now: one buys
/// what it carries to sell, or sells what it is short of and can pay for.
pub fn worth_a_visit(
    world: &World,
    knowledge: &Knowledge,
    pack: &Pack,
    defs: &PackDefs,
    reflex_defs: &ReflexDefs,
    now: f64,
) -> bool {
    let Some(here) = world.pos else { return false };
    if !pack.knows_its_bag(world) {
        return false;
    }
    let wishes = Wishes::new(world, knowledge, pack, defs, reflex_defs, now);
    let open = |place: &&crate::knowledge::Place| !wishes.memory.is_shunned(place.center, now);
    [Errand::Sell, Errand::Food, Errand::Potions, Errand::Ammo]
        .into_iter()
        .any(|errand| knowledge.shops_with(here, |ware| wishes.served_by(errand, ware)).iter().any(open))
}

impl Shopping {
    pub fn started(&self) -> bool {
        self.started
    }

    pub fn tick(&mut self, errands: &[Errand], ctx: &mut Ctx) -> Status {
        let (world, knowledge, now) = (ctx.world, ctx.knowledge, ctx.now);
        let Some(here) = world.pos else { return Status::Failure };
        if !self.started {
            // Nobody who is on the way out to hunt turns back for bread: a plan
            // that starts over after a fight on the road goes on from where it was.
            if ctx.trip.is_some() && !*ctx.trip_over {
                return Status::Success;
            }
            // Nothing to buy and nothing to sell, ever.
            let defs = ctx.pack_defs;
            let buys = defs.supplies.is_some() || !defs.weapons.is_empty();
            if !buys && defs.loot.as_ref().is_none_or(|loot| loot.worth.is_none()) {
                return Status::Success;
            }
            // Empty and not yet looked into are not the same.
            if !ctx.pack.knows_its_bag(world) && now - *self.waiting_since.get_or_insert(now) < BAG_SECONDS {
                return Status::Running;
            }
            ctx.pack.shops.forget_the_old(now);
            *self = Self { started: true, todo: errands.to_vec(), ..Self::default() };
        }
        ctx.shopping = true;
        if self.visit.is_none() {
            // The next errand that is worth a walk, and who to see about it.
            while let Some(errand) = self.todo.first().copied() {
                let wishes = Wishes::of(ctx);
                let shops = knowledge.shops_with(here, |ware| wishes.served_by(errand, ware));
                let unseen = |at: Position| !self.visited.contains(&at) && !wishes.memory.is_shunned(at, now);
                match shops.into_iter().find(|place| unseen(place.center)) {
                    Some(place) => {
                        // Where customers stand: an NPC behind a counter cannot
                        // be walked up to. One of the nearest few, not always the same.
                        let choice = ctx.rng.int(0, place.spots.len().clamp(1, 3) as i64 - 1) as usize;
                        match place.spots.get(choice) {
                            Some(spot) => ctx.mover.go(spot.pos, 1, now),
                            None => ctx.mover.go(place.center, EARSHOT, now),
                        }
                        self.visited.push(place.center);
                        self.visit = Some(Visit {
                            npc: place.name.clone(),
                            shop: place.center,
                            stage: Stage::Walking { walks: 1 },
                            since: now,
                            next_at: now,
                            greetings: 0,
                            deals: 0,
                            sold: Vec::new(),
                            tried: Vec::new(),
                            allowance: None,
                            pending: None,
                            done: false,
                        });
                        break;
                    }
                    None => {
                        self.todo.remove(0);
                    }
                }
            }
        }
        let Some(visit) = self.visit.as_mut() else {
            *self = Self::default();
            return Status::Success;
        };
        ctx.activity = format!("{} > at the shop: {}", ctx.trail.join(" > "), visit.npc);
        let npc_at = world
            .visible_creatures()
            .find(|c| c.kind == CreatureKind::Npc && c.name.eq_ignore_ascii_case(&visit.npc) && c.pos.z == here.z)
            .map(|c| c.pos);
        let walking = matches!(visit.stage, Stage::Walking { .. });
        let mut over = now - visit.since > if walking { WALK_SECONDS } else { VISIT_SECONDS };
        match &mut visit.stage {
            _ if over => {}
            Stage::Walking { walks } => match (ctx.mover.state(), npc_at) {
                (MoveState::Moving, _) => {}
                (MoveState::Arrived(_) | MoveState::Failed(_), Some(at)) if at.distance(here) <= EARSHOT => {
                    if visit.greetings == 0 {
                        visit.since = now;
                    }
                    visit.stage = Stage::Greet { closed_at: f64::NEG_INFINITY };
                    visit.next_at = now + ctx.rng.range(0.6, 1.6);
                }
                // The NPC strolls about: right up to it.
                (MoveState::Arrived(_), Some(at)) if *walks < 3 => {
                    ctx.mover.go(at, 2, now);
                    *walks += 1;
                }
                // Out of earshot behind its counter: it will stroll back.
                (MoveState::Arrived(_) | MoveState::Failed(_), Some(_)) if *walks < 4 => {
                    *walks = 4;
                    visit.next_at = now + STROLL_SECONDS;
                }
                (MoveState::Arrived(_) | MoveState::Failed(_), Some(_)) if now < visit.next_at => {}
                // Not at its post, or no way there.
                _ => over = true,
            },
            Stage::Greet { closed_at } => {
                if world.shop.is_some() {
                    // A window left open by an earlier talk: that one first.
                    if now - *closed_at > 2.0 {
                        ctx.out.push(ClientMsg::ShopClose);
                        *closed_at = now;
                    }
                } else if now >= visit.next_at {
                    ctx.out.push(ClientMsg::Say(Speech::Say("hi".into())));
                    visit.greetings += 1;
                    visit.stage = Stage::Ask { since: now, asked: false };
                    visit.next_at = now + ctx.rng.range(1.3, 2.4);
                }
            }
            Stage::Ask { since, asked } => {
                if *asked && world.shop.as_ref().is_some_and(|shop| shop.updates > 0) {
                    // A look down the list.
                    visit.stage = Stage::Deal;
                    visit.next_at = now + ctx.rng.range(1.0, 2.2);
                } else if !*asked && now >= visit.next_at {
                    ctx.out.push(ClientMsg::Say(Speech::ToNpc("trade".into())));
                    *asked = true;
                } else if now - *since > ANSWER_SECONDS {
                    // It did not hear, or walked off: once more from closer, then never mind.
                    match npc_at {
                        Some(at) if visit.greetings < 2 => {
                            ctx.mover.go(at, 1, now);
                            visit.stage = Stage::Walking { walks: 3 };
                        }
                        _ => over = true,
                    }
                }
            }
            Stage::Deal => match (&world.shop, visit.pending.take()) {
                (None, _) => over = true,

                // The server has not said yet what came of the last deal.
                (Some(shop), Some(pending)) if shop.updates == pending.updates && now - pending.at <= DEAL_SECONDS => {
                    visit.pending = Some(pending);
                }
                (Some(shop), Some(pending)) => {
                    let answered = shop.updates != pending.updates;
                    match pending.asked {
                        Asked::Sale { item, amount } => {
                            if answered && shop.money > pending.money {
                                ctx.pack.shops.sold(item, amount);
                            }
                        }
                        Asked::Purchase { errand, item, cost } => {
                            if answered && shop.money < pending.money {
                                visit.allowance = visit.allowance.map(|left| left.saturating_sub(cost));
                                // A bot that ran out of a potion drinks it again.
                                let wishes = Wishes::of(ctx);
                                if let Some((_, name)) = wishes.potion_kinds.iter().find(|(id, _)| *id == item) {
                                    ctx.reflexes.restocked(name);
                                }
                            } else {
                                ctx.pack.shops.futile.push((errand, now + FUTILE_SECONDS));
                            }
                        }
                    }
                    visit.next_at = now + ctx.rng.range(0.8, 1.8);
                }
                (Some(_), None) if now < visit.next_at => {}
                (Some(shop), None) => {
                    // The window counts what is in the bank as money too: what it
                    // shows beyond what the bot carries is its account, before
                    // the first deal and after every one.
                    let in_the_bank = shop.money.saturating_sub(gold(world, ctx.pack.carried(world)));
                    if ctx.pack.shops.balance() != Some(in_the_bank) {
                        ctx.pack.shops.learn_balance(in_the_bank, now);
                    }
                    let wishes = Wishes::of(ctx);
                    let deal =
                        (visit.deals < DEALS_A_VISIT).then(|| wishes.next_deal(shop, &self.todo, visit)).flatten();
                    match deal {
                        Some((request, asked)) => {
                            ctx.out.push(request);
                            visit.deals += 1;
                            visit.pending = Some(Pending { asked, at: now, updates: shop.updates, money: shop.money });
                        }
                        None => {
                            // What it came for in need and could not get here (too
                            // heavy, not on offer after all) is not tried again at once.
                            for errand in self.todo.iter().filter(|errand| wishes.pressing(**errand)) {
                                if wishes.knowledge.wares(&visit.npc).iter().any(|ware| wishes.kind(*errand, ware)) {
                                    ctx.pack.shops.futile.push((*errand, now + NEED_FUTILE_SECONDS));
                                }
                            }
                            visit.done = true;
                            visit.stage = Stage::Leave { since: now, said: false };
                            visit.next_at = now + ctx.rng.range(0.7, 1.6);
                        }
                    }
                }
            },
            Stage::Leave { since, said } => {
                if !*said && now >= visit.next_at {
                    ctx.out.push(ClientMsg::Say(Speech::ToNpc("bye".into())));
                    *said = true;
                }
                over = (*said && world.shop.is_none()) || now - *since > ANSWER_SECONDS;
            }
        }
        if over {
            if world.shop.is_some() {
                ctx.out.push(ClientMsg::ShopClose);
            }
            if visit.done {
                // What this NPC could do for the bot is done. Selling goes on
                // elsewhere while something is left that another shop takes.
                let wares = knowledge.wares(&visit.npc);
                let wishes = Wishes::of(ctx);
                self.todo.retain(|errand| *errand == Errand::Sell || !wares.iter().any(|w| wishes.kind(*errand, w)));
            } else {
                // Nobody there, or no answer: another shop may do, this one not for a while.
                ctx.people.tell(format!("gets nowhere with {}", visit.npc), now);
                ctx.pack.shops.shunned.push((visit.shop, now + SHUN_SECONDS));
            }
            self.visit = None;
        }
        Status::Running
    }
}

impl<'a> Wishes<'a> {
    fn of(ctx: &Ctx<'a>) -> Self {
        Self::new(ctx.world, ctx.knowledge, ctx.pack, ctx.pack_defs, ctx.reflex_defs, ctx.now)
    }

    fn new(
        world: &'a World,
        knowledge: &'a Knowledge,
        pack: &Pack,
        defs: &'a PackDefs,
        reflex_defs: &ReflexDefs,
        now: f64,
    ) -> Self {
        let potion_names = reflex_defs.heal.as_ref().map_or(&[][..], |heal| heal.potions.as_slice());
        let kind = |name: &String| Some((world.item_types().id_of(name)?, name.clone()));
        let potion_kinds: Vec<(u16, String)> = potion_names.iter().filter_map(kind).collect();
        let count =
            |wanted: &dyn Fn(u16) -> bool| pack.at_hand(world).filter(|i| wanted(i.id)).map(|i| i.count()).sum();
        let items = world.item_types();
        // For the weapon the bot would fight with, not for one it means to sell.
        let ammo_kind = pack.shoots(world, |item| pack.shops.for_sale(item) > 0);
        let stats = &world.stats;
        let is_ammo = |id: u16| is_ammo(items, id, ammo_kind.as_deref());
        let money = gold(world, pack.carried(world)) + pack.shops.balance().unwrap_or(0);
        // The first on its vocation's list that it can pay for; if none, the
        // first that is to be had at all.
        // Not what the server would not let it hold, nor from a shop where
        // nobody answered a moment ago.
        let sold = |name: &String, most: u32| {
            let item = items.id_of(name).filter(|item| !pack.refuses(*item))?;
            let offered = |ware: &Ware| ware.item == item && ware.charges > 0 && ware.charges <= most;
            let open = |place: &&crate::knowledge::Place| !pack.shops.is_shunned(place.center, now);
            world.pos.filter(|here| knowledge.shops_with(*here, offered).iter().any(open)).map(|_| item)
        };
        let listed = defs.weapons.get(pack.vocation()).map_or(&[][..], Vec::as_slice);
        let weapon =
            listed.iter().find_map(|name| sold(name, money)).or_else(|| listed.iter().find_map(|n| sold(n, u32::MAX)));
        Self {
            weapon,
            weapons: count(&|id| Some(id) == weapon),
            world,
            knowledge,
            ammo: count(&is_ammo),
            ammo_kind: ammo_kind.clone(),
            food: count(&|id| knowledge.food(id).is_some()),
            potions: count(&|id| potion_kinds.iter().any(|(kind, _)| *kind == id)),
            potion_kinds,
            // What is in the bank pays at a shop as well as what is in the backpack.
            gold: money,
            now,
            memory: pack.shops.clone(),
            defs,
            kit: pack.kit(world, knowledge),
            hurt: f64::from(stats.health) < f64::from(stats.max_health) * HURT_SHARE,
            carried: pack.carried(world).iter().map(|item| item.id).collect(),
        }
    }

    /// Whether the bot cannot well do without this any longer: such a thing may
    /// cost all the money it has on it.
    fn pressing(&self, errand: Errand) -> bool {
        match errand {
            Errand::Bag => !self.kit.bag && self.likes(Errand::Bag) > 0,
            // An archer out of arrows, whether it still holds the bow or has put it away.
            Errand::Ammo => {
                self.kit.armed != Armed::Ready
                    && self.ammo_kind.is_some()
                    && self.ammo == 0
                    && self.likes(Errand::Ammo) > 0
            }
            Errand::Weapon => self.kit.armed != Armed::Ready && self.weapon.is_some(),
            // Nothing heals on an empty stomach.
            Errand::Food => self.hurt && self.food == 0 && self.likes(Errand::Food) > 0,
            Errand::Sell | Errand::Potions => false,
        }
    }

    fn is_bag(&self, item: u16) -> bool {
        let name = self.world.items().name(item).to_lowercase();
        self.defs.supplies.as_ref().is_some_and(|supplies| supplies.bag.contains(&name))
    }

    fn is_potion(&self, item: u16) -> bool {
        self.potion_kinds.iter().any(|(kind, _)| *kind == item)
    }

    /// How many of this item the bot would sell: what it took from bodies for
    /// that, and nothing it is told to keep.
    fn sells(&self, item: u16) -> u32 {
        let Some(loot) = &self.defs.loot else { return 0 };
        let name = self.world.items().name(item).to_lowercase();
        if loot.worth.is_none() || loot.keep.contains(&name) || self.is_potion(item) {
            return 0;
        }
        self.memory.for_sale(item)
    }

    /// The most to spend in one visit.
    fn budget(&self, money: u32) -> u32 {
        let share = self.defs.supplies.as_ref().map_or(0.0, |s| s.spend);
        (f64::from(money) * share) as u32
    }

    /// How many pieces of food, or potions, the bot likes to have.
    fn likes(&self, errand: Errand) -> u32 {
        match (&self.defs.supplies, errand) {
            (Some(supplies), Errand::Food) => supplies.food,
            (Some(supplies), Errand::Potions) => supplies.potions,
            (Some(supplies), Errand::Ammo) => supplies.ammo,
            (Some(supplies), Errand::Bag) => u32::from(!supplies.bag.is_empty()),
            // Spears break: a few of what comes in a bundle, one of anything else.
            (_, Errand::Weapon) => match self.weapon.and_then(|item| self.world.item_types().get(item)) {
                Some(kind) if kind.is_stackable() => SPARE_WEAPONS,
                Some(_) => 1,
                None => 0,
            },
            _ => 0,
        }
    }

    /// How many more of them it wants.
    fn short_of(&self, errand: Errand) -> u32 {
        let has = match errand {
            Errand::Food => self.food,
            Errand::Potions => self.potions,
            Errand::Ammo => self.ammo,
            Errand::Bag => u32::from(self.kit.bag),
            // Armed with spears, it counts them; armed with anything else, it is not short.
            Errand::Weapon if self.kit.armed == Armed::Ready && self.weapons > 0 => self.weapons,
            Errand::Weapon if self.kit.armed == Armed::Ready => self.likes(Errand::Weapon),
            Errand::Weapon => 0,
            Errand::Sell => 0,
        };
        self.likes(errand).saturating_sub(has)
    }

    /// How many of this offer the bot would take: what it is short of, what the
    /// money allows, and what it can still carry.
    fn affordable(&self, errand: Errand, offer: &ShopOffer, allowance: u32) -> u32 {
        if offer.buy_price == 0 {
            return 0;
        }
        let carries = self.world.stats.free_capacity / offer.weight.max(1);
        self.short_of(errand).min(allowance / offer.buy_price).min(carries).min(100)
    }

    /// Whether this ware is of the kind the errand is about, whatever the need.
    fn kind(&self, errand: Errand, ware: &Ware) -> bool {
        match errand {
            Errand::Sell => ware.pays > 0,
            Errand::Food => ware.charges > 0 && self.knowledge.food(ware.item).is_some(),
            Errand::Potions => ware.charges > 0 && self.is_potion(ware.item),
            Errand::Ammo => ware.charges > 0 && is_ammo(self.world.item_types(), ware.item, self.ammo_kind.as_deref()),
            Errand::Bag => ware.charges > 0 && self.is_bag(ware.item),
            Errand::Weapon => ware.charges > 0 && self.weapon == Some(ware.item),
        }
    }

    /// Whether going to an NPC with this ware would get the errand anywhere. For
    /// buying: only when the bot is down to half of what it likes to have, can
    /// pay, and was not turned away lately. What it cannot do without it goes
    /// for sooner, and with all its money.
    fn served_by(&self, errand: Errand, ware: &Ware) -> bool {
        match errand {
            Errand::Sell => ware.pays > 0 && self.carried.contains(&ware.item) && self.sells(ware.item) > 0,
            Errand::Food | Errand::Potions | Errand::Ammo | Errand::Bag | Errand::Weapon => {
                let (short, pressing) = (self.short_of(errand), self.pressing(errand));
                // A handful of arrows is not worth the walk.
                let least = match errand {
                    Errand::Ammo if pressing => short.min(AMMO_IN_NEED),
                    Errand::Ammo => short.min(AMMO_AT_LEAST),
                    Errand::Weapon => short.min(WEAPONS_AT_LEAST),
                    _ => 1,
                };
                let money = if pressing { self.gold } else { self.budget(self.gold) };
                self.kind(errand, ware)
                    && !self.memory.is_futile(errand, self.now)
                    && short > 0
                    && (pressing || short * 2 >= self.likes(errand))
                    && ware.charges * least <= money
            }
        }
    }

    /// The next thing to do in the open shop: one sale or one purchase.
    fn next_deal(&self, shop: &Shop, todo: &[Errand], visit: &mut Visit) -> Option<(ClientMsg, Asked)> {
        for errand in todo {
            match errand {
                Errand::Sell => {
                    let pays = |item: u16| shop.offers.iter().find(|o| o.item_id == item && o.sell_price > 0);
                    let next = shop.sellable.iter().find_map(|(item, there)| {
                        let amount = self.sells(*item).min(u32::from(*there)).min(100);
                        let offer = pays(*item).filter(|_| amount > 0 && !visit.sold.contains(item))?;
                        Some((offer, amount))
                    });
                    if let Some((offer, amount)) = next {
                        visit.sold.push(offer.item_id);
                        let (item_id, subtype) = (offer.item_id, offer.subtype);
                        let request =
                            ClientMsg::ShopSell { item_id, subtype, amount: amount as u8, ignore_equipped: true };
                        return Some((request, Asked::Sale { item: item_id, amount }));
                    }
                }
                Errand::Food | Errand::Potions | Errand::Ammo | Errand::Bag | Errand::Weapon
                    if !visit.tried.contains(errand) && !self.memory.is_futile(*errand, self.now) =>
                {
                    visit.tried.push(*errand);
                    let allowance = *visit.allowance.get_or_insert(self.budget(shop.money));
                    let allowance = if self.pressing(*errand) { shop.money } else { allowance };
                    let amount = |o: &ShopOffer| self.affordable(*errand, o, allowance);
                    let offers = shop.offers.iter().filter(|o| amount(o) > 0);
                    let offer = match errand {
                        // What feeds longest, for what the bot can pay and carry;
                        // the cheaper way of two that feed alike.
                        Errand::Food => offers
                            .filter_map(|o| {
                                Some((o, u64::from(self.knowledge.food(o.item_id)?) * u64::from(amount(o))))
                            })
                            .max_by_key(|(o, feeds)| (*feeds, std::cmp::Reverse(o.buy_price * amount(o)), o.item_id))
                            .map(|(o, _)| o),
                        Errand::Bag => {
                            offers.filter(|o| self.is_bag(o.item_id)).min_by_key(|o| (o.buy_price, o.item_id))
                        }
                        Errand::Weapon => offers.filter(|o| self.weapon == Some(o.item_id)).min_by_key(|o| o.buy_price),
                        // The cheapest that the bow takes.
                        Errand::Ammo => offers
                            .filter(|o| is_ammo(self.world.item_types(), o.item_id, self.ammo_kind.as_deref()))
                            .min_by_key(|o| (o.buy_price, o.item_id)),
                        // The first of the bot's potions that is to be had.
                        _ => {
                            let offers: Vec<&ShopOffer> = offers.collect();
                            let had = |id: u16| offers.iter().copied().find(|o| o.item_id == id);
                            self.potion_kinds.iter().find_map(|(id, _)| had(*id))
                        }
                    };
                    if let Some(offer) = offer {
                        let amount = amount(offer);
                        let (item_id, subtype) = (offer.item_id, offer.subtype);
                        let (ignore_capacity, with_backpack) = (false, false);
                        let request = ClientMsg::ShopBuy {
                            item_id,
                            subtype,
                            amount: amount as u8,
                            ignore_capacity,
                            with_backpack,
                        };
                        let cost = amount * offer.buy_price;
                        return Some((request, Asked::Purchase { errand: *errand, item: item_id, cost }));
                    }
                }
                _ => {}
            }
        }
        None
    }
}

/// Whether the item is ammunition of this kind ("arrow", "bolt").
fn is_ammo(items: &ItemTypes, item: u16, kind: Option<&str>) -> bool {
    kind.is_some() && items.arms(item).is_some_and(|a| a.kind == WeaponKind::Ammunition && a.ammo.as_deref() == kind)
}

/// The coins the bot has on it, in gold: in the backpack and in its slots.
pub fn gold(world: &World, carried: &[ot_protocol::Item]) -> u32 {
    let value = |item: &ot_protocol::Item| {
        let each = match world.items().name(item.id).to_lowercase().as_str() {
            "gold coin" => 1,
            "platinum coin" => 100,
            "crystal coin" => 10_000,
            _ => 0,
        };
        each * item.count()
    };
    let worn: u32 = world.inventory.iter().flatten().map(value).sum();
    worn + carried.iter().map(value).sum::<u32>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::pack::tests::{items, ARROW, BACKPACK, BOW, COIN, HAM, SPEAR, SWORD};
    use crate::brain::pack::Supplies;
    use ot_protocol::Item;
    use std::rc::Rc;

    /// A town with one shop that sells arrows at 3, spears at 5, ham at 8 and backpacks at 20.
    fn town() -> Knowledge {
        let mut town = crate::knowledge::tests::knowledge(&["#######", "#..T..#", "#.....#", "#..N..#", "#######"]);
        let sells = |item, charges| Ware { item, charges, pays: 0 };
        town.learn_wares("Rashid", vec![sells(ARROW, 3), sells(HAM, 8), sells(BACKPACK, 20), sells(SPEAR, 5)]);
        town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        town
    }

    fn defs() -> PackDefs {
        let supplies = Supplies { food: 8, potions: 0, ammo: 100, spend: 0.6, bag: vec!["backpack".into()] };
        let weapons = [("paladin".to_string(), vec!["spear".to_string()])].into();
        PackDefs { supplies: Some(supplies), weapons, ..PackDefs::default() }
    }

    /// A bot in the town with these things in its hand, belt and on its back, and
    /// this share of its health.
    fn bot(hand: Option<u16>, belt: Option<(u16, u8)>, back: bool, health: u32) -> World {
        let mut world = World::new(Rc::new(items()));
        world.pos = Some(Position::new(102, 102, 7));
        world.inventory[6] = hand.map(Item::new);
        world.inventory[10] = belt.map(|(id, count)| Item { id, subtype: Some(count) });
        world.inventory[3] = back.then(|| Item::new(BACKPACK));
        (world.stats.health, world.stats.max_health, world.stats.free_capacity) = (health, 100, 100_000);
        world
    }

    fn wants(world: &World) -> (Vec<Errand>, Vec<Errand>) {
        pressing(world, &town(), &Pack::default(), &defs(), &ReflexDefs::default(), 0.0)
    }

    #[test]
    fn with_nothing_to_fight_with_a_bot_buys_what_its_money_reaches_to() {
        let wants =
            |world: &World| pressing(world, &town(), &Pack::of("Paladin"), &defs(), &ReflexDefs::default(), 0.0);
        // Not enough for arrows worth the walk, enough for a few spears.
        let poor = bot(Some(BOW), Some((COIN, 15)), true, 100);
        assert_eq!(wants(&poor), (vec![Errand::Weapon], vec![Errand::Ammo]));
        // One spear breaks among the monsters within a minute: with money for
        // one only, it makes do with its fists until it can pay for three.
        assert_eq!(wants(&bot(Some(BOW), Some((COIN, 9)), true, 100)), (vec![], vec![Errand::Ammo, Errand::Weapon]));
        assert_eq!(wants(&bot(Some(BOW), Some((COIN, 5)), true, 100)), (vec![], vec![Errand::Ammo, Errand::Weapon]));
        // The bow is lost and the hands are empty: a spear; arrows are no use without a bow.
        assert_eq!(wants(&bot(None, Some((COIN, 50)), true, 100)), (vec![Errand::Weapon], vec![]));
        assert_eq!(wants(&bot(Some(SPEAR), Some((COIN, 50)), true, 100)), (vec![], vec![]));
        // What the server would not let it hold it does not buy again.
        let mut burnt = Pack::of("paladin");
        burnt.refused(SPEAR);
        let again =
            pressing(&bot(None, Some((COIN, 50)), true, 100), &town(), &burnt, &defs(), &ReflexDefs::default(), 0.0);
        assert_eq!(again, (vec![], vec![]));
        // A knight's list is empty here: nothing to go for.
        let knight = pressing(
            &bot(None, Some((COIN, 50)), true, 100),
            &town(),
            &Pack::of("knight"),
            &defs(),
            &ReflexDefs::default(),
            0.0,
        );
        assert_eq!(knight, (vec![], vec![]));
    }

    #[test]
    fn what_a_bot_cannot_do_without_it_goes_for_when_it_can_pay() {
        // A paladin back from the dead: the bow, and nothing else.
        let broke = bot(Some(BOW), None, false, 100);
        assert_eq!(
            Pack::default().kit(&broke, &town()),
            Kit { bag: false, armed: Armed::Empty, food: 0, archer: true }
        );
        assert_eq!(wants(&broke), (vec![], vec![Errand::Bag, Errand::Ammo]), "no money: nothing a shop can do");
        // Thirty gold buy ten arrows, or a backpack: each is worth the walk.
        assert_eq!(wants(&bot(Some(BOW), Some((COIN, 30)), false, 100)), (vec![Errand::Bag, Errand::Ammo], vec![]));
        assert_eq!(wants(&bot(Some(BOW), Some((COIN, 25)), false, 100)), (vec![Errand::Bag], vec![Errand::Ammo]));
        // With arrows in the belt and a backpack, there is nothing to run for.
        let fine = bot(Some(BOW), Some((ARROW, 40)), true, 100);
        assert_eq!(Pack::default().kit(&fine, &town()).armed, Armed::Ready);
        assert_eq!(wants(&fine), (vec![], vec![]));
        assert_eq!(Pack::default().kit(&bot(Some(SWORD), None, true, 100), &town()).armed, Armed::Ready);
        assert_eq!(Pack::default().kit(&bot(None, None, true, 100), &town()).armed, Armed::Not);
    }

    #[test]
    fn a_hurt_bot_with_nothing_to_eat_needs_food_and_a_healthy_one_can_wait() {
        assert_eq!(wants(&bot(Some(SWORD), Some((COIN, 9)), true, 60)), (vec![Errand::Food], vec![]));
        assert_eq!(wants(&bot(Some(SWORD), Some((COIN, 7)), true, 60)), (vec![], vec![Errand::Food]));
        assert_eq!(wants(&bot(Some(SWORD), Some((COIN, 9)), true, 95)), (vec![], vec![]), "a scratch");
        assert_eq!(wants(&bot(Some(SWORD), Some((HAM, 1)), true, 60)), (vec![], vec![]), "it has something to eat");
    }
}
