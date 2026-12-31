//! Errands at shop NPCs: sell what was brought home to sell, buy food and
//! potions for the next trip. One plan step sees to a list of errands; it goes
//! to the nearest NPC that serves the first one, does there everything on the
//! list that NPC can do, and goes on to the next.
//!
//! The talk is what a player types: "hi" aloud, "trade" and "bye" to the NPC,
//! or whatever the rules of the game have for these words.
//! Which NPC deals in what comes from the server's own NPC scripts; what it
//! really offers and pays is read from the shop window once it is open. After
//! each deal the bot waits for the server to say what it has now.
//!
//! On starting up it counts saleable loot already in the backpack too.

use super::counter::{self, Approach, Coming};
use super::pack::{Armed, Kit, Pack, PackDefs};
use super::reflexes::{Potion, ReflexDefs, RuneKind};
use super::travel::Why;
use super::tree::{Ctx, Reason, Status};
use crate::api::stories::Topic;
use crate::day::{Fact, Fault};
use crate::knowledge::Knowledge;
use crate::world::{Shop, World};
use ot_data::npcs::Ware;
use ot_data::WeaponKind;
use ot_game::report::ShopOffer;
use ot_game::Deed;
use ot_game::Position;
use std::collections::HashMap;

/// A visit that takes longer than this, from the greeting on, is broken off.
const VISIT_SECONDS: f64 = 60.0;
/// And so is a walk to the shop that takes longer than this.
const WALK_SECONDS: f64 = 240.0;
/// The NPC answers a greeting within this long, or did not hear it.
const ANSWER_SECONDS: f64 = 6.0;
/// The server answers a deal within this long, or nothing came of it.
const DEAL_SECONDS: f64 = 3.0;
/// Nobody strikes more deals than this in one visit.
const DEALS_A_VISIT: u8 = 12;
/// After paying for nothing (too heavy, not enough money after all, or whatever
/// the NPC's reason), the bot does not try to buy that kind of thing again for
/// this long.
const FUTILE_SECONDS: f64 = 1800.0;
/// A shop where nobody answered is left alone for this long.
const SHUN_SECONDS: f64 = 600.0;
/// Below this share of its health a bot with nothing to eat needs food now.
const HURT_SHARE: f64 = 0.8;
/// A bot that fights with a wand and has less than this share of its mana is
/// in the same need: mana, like health, only comes back to the fed.
const DRAINED_SHARE: f64 = 0.5;
/// How many a bot likes to have of a weapon that comes in a bundle and breaks,
/// like spears.
const SPARE_WEAPONS: u32 = 12;
/// Nobody goes out with fewer of them than this: the last one would break among
/// the monsters. A bot that cannot pay for so many makes do with its fists first.
const WEAPONS_AT_LEAST: u32 = 3;
/// What a bot that is saving for something it cannot do without buys to eat
/// when it must: this many pieces, not a larder.
const FOOD_IN_NEED: u32 = 2;
/// Having bought what its money allowed of something, a bot does not walk back
/// for more of the same for this long, unless it cannot do without.
const BOUGHT_SECONDS: f64 = 1200.0;
/// Who greeted an NPC longer ago than this is forgotten, and so is what an NPC said.
const GREETED_SECONDS: f64 = 60.0;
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
    /// Potions that give mana, for a bot that fights with a wand.
    Mana,
    /// Arrows or bolts for the bow or crossbow the bot has.
    Ammo,
    /// A quiver, for an archer that has none in a world where bows shoot out of one.
    Quiver,
    /// A backpack, for a bot that has none.
    Bag,
    /// Something to fight with, for a bot that has nothing.
    Weapon,
    /// Something better than what it wears, for a bot that has the money.
    Gear,
    Runes,
}

impl Errand {
    pub const NAMES: &'static str = "sell, food, potions, mana, quiver, ammo, bag, weapon, gear, runes";

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "sell" => Some(Errand::Sell),
            "food" => Some(Errand::Food),
            "potions" => Some(Errand::Potions),
            "mana" => Some(Errand::Mana),
            "quiver" => Some(Errand::Quiver),
            "ammo" => Some(Errand::Ammo),
            "bag" => Some(Errand::Bag),
            "weapon" => Some(Errand::Weapon),
            "gear" => Some(Errand::Gear),
            "runes" => Some(Errand::Runes),
            _ => None,
        }
    }
}

/// What is for sale survives a break or a lost connection.
#[derive(Debug, Default)]
pub struct Sales {
    pub(super) counted: bool,
    pub(super) items: HashMap<u16, u32>,
}

/// What a bot remembers about its errands from one plan to the next.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    pub(super) sales: std::rc::Rc<std::cell::RefCell<Sales>>,
    /// Kinds of purchase that came to nothing, and until when they are left alone.
    futile: Vec<(Errand, f64)>,
    /// Kinds of purchase it has just made, and until when it does not walk to
    /// a shop for more of the same.
    bought: Vec<(Errand, f64)>,
    /// Shops where nobody answered, and until when they are left alone.
    shunned: Vec<(Position, f64)>,
    /// What the bot has in the bank, once it has heard or seen it, and when it
    /// last did.
    balance: Option<(u32, f64)>,
    /// When each NPC last said something to the bot: two may answer one greeting.
    npc_spoke: Vec<(String, String, f64)>,
    /// Routes to rulers still worth visiting from this town.
    pub(super) rulers: Vec<super::travel::Visit>,
    /// Who near by has said what one greets an NPC with, and when they last did.
    greeted: Vec<(String, f64)>,
    /// Bankers that turned out to keep no account for the bot: a guild's banker,
    /// say. Learned once, by asking.
    no_bank: Vec<Position>,
    /// What a shop did not have on its list after all (some deal in a thing only
    /// with those who did them a service): the shop, the item, and whether the
    /// bot could not sell it there or not buy it.
    not_dealt: Vec<(Position, u16, Side)>,
    /// What a shop really pays, where that is less than the bot had heard.
    pays_less: Vec<(Position, u16, u32)>,
    /// What the boat home costs, for a bot in another city: not to be spent on
    /// what can wait.
    pub fare_home: u32,
    /// When a captain last turned it away on a shopping trip, this session only.
    pub(super) failed_boarding: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Sells,
    Buys,
}

impl Memory {
    pub fn took_to_sell(&mut self, item: u16, count: u32) {
        if count > 0 {
            *self.sales.borrow_mut().items.entry(item).or_default() += count;
        }
    }

    /// The bot keeps it after all.
    pub fn no_longer_for_sale(&mut self, item: u16) {
        self.sold(item, 1);
    }

    pub(super) fn sold(&mut self, item: u16, count: u32) {
        let mut sales = self.sales.borrow_mut();
        if let Some(left) = sales.items.get_mut(&item) {
            *left = left.saturating_sub(count);
        }
        sales.items.retain(|_, left| *left > 0);
    }

    /// What the bot has in the bank, if it knows.
    pub fn balance(&self) -> Option<u32> {
        self.balance.map(|(gold, _)| gold)
    }

    /// When the bot last learned what it has in the bank; long ago if never.
    pub fn balance_heard_at(&self) -> f64 {
        self.balance.map_or(f64::NEG_INFINITY, |(_, at)| at)
    }

    pub(super) fn saving_for_promotion(&self, knowledge: &Knowledge, level: u16) -> bool {
        self.rulers.iter().any(|visit| level >= knowledge.promotions[visit.index].offer.level)
    }

    pub(super) fn check_savings(&self, knowledge: &Knowledge, level: u16) -> bool {
        self.balance.is_none() && self.saving_for_promotion(knowledge, level)
    }

    /// When this NPC last said something to the bot; long ago if it has not lately.
    pub fn npc_spoke_at(&self, npc: &str) -> f64 {
        self.answer(npc).map_or(f64::NEG_INFINITY, |(_, at)| at)
    }

    pub(super) fn answer(&self, npc: &str) -> Option<(&str, f64)> {
        let (_, text, at) = self.npc_spoke.iter().find(|(name, ..)| name.eq_ignore_ascii_case(npc))?;
        Some((text, *at))
    }

    pub fn npc_spoke(&mut self, npc: &str, text: &str, now: f64) {
        self.npc_spoke.retain(|(name, _, at)| !name.eq_ignore_ascii_case(npc) && now - at < GREETED_SECONDS);
        self.npc_spoke.push((npc.to_string(), text.to_string(), now));
    }

    /// When this player near by last greeted an NPC; long ago if never.
    pub fn greeted_an_npc_at(&self, player: &str) -> f64 {
        let greeted = self.greeted.iter().find(|(name, _)| name.eq_ignore_ascii_case(player));
        greeted.map_or(f64::NEG_INFINITY, |(_, at)| *at)
    }

    pub fn somebody_greeted(&mut self, player: &str, now: f64) {
        self.greeted.retain(|(name, at)| !name.eq_ignore_ascii_case(player) && now - at < GREETED_SECONDS);
        self.greeted.push((player.to_string(), now));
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

    pub(super) fn forget_balance(&mut self) {
        self.balance = None;
    }

    pub fn learn_balance(&mut self, gold: u32, now: f64) {
        self.balance = Some((gold, now));
    }

    pub(crate) fn for_sale(&self, item: u16) -> u32 {
        self.sales.borrow().items.get(&item).copied().unwrap_or(0)
    }

    /// A shop left alone for a while will still buy later.
    pub(super) fn has_buyer(&self, knowledge: &Knowledge, here: Position, item: u16, worth: u32) -> bool {
        self.bid(knowledge, here, item) >= worth.max(1)
    }

    pub(super) fn bid(&self, knowledge: &Knowledge, here: Position, item: u16) -> u32 {
        self.bids(knowledge, here, item).map(|(_, pays)| pays).max().unwrap_or(0)
    }

    /// Which shops buy it, and for how much.
    fn bids<'a>(
        &'a self,
        knowledge: &'a Knowledge,
        here: Position,
        item: u16,
    ) -> impl Iterator<Item = (Position, u32)> + 'a {
        knowledge
            .places_of(crate::knowledge::PlaceKind::Shop, here)
            .into_iter()
            .filter(move |place| !self.is_not_dealt(place.center, Errand::Sell, item))
            .flat_map(move |place| {
                let seen = self.pays_less.iter().find(|&&(at, id, _)| (at, id) == (place.center, item));
                let wares = knowledge.wares(&place.name).iter().filter(move |ware| ware.item == item);
                wares.map(move |ware| (place.center, seen.map_or(ware.pays, |&(.., pays)| pays)))
            })
    }

    fn is_futile(&self, errand: Errand, now: f64) -> bool {
        self.futile.iter().any(|(what, until)| *what == errand && now < *until)
    }

    fn has_bought(&self, errand: Errand, now: f64) -> bool {
        self.bought.iter().any(|(what, until)| *what == errand && now < *until)
    }

    /// Whether this shop is known not to deal in that ware for this errand.
    fn is_not_dealt(&self, shop: Position, errand: Errand, item: u16) -> bool {
        let side = if errand == Errand::Sell { Side::Sells } else { Side::Buys };
        self.not_dealt.contains(&(shop, item, side))
    }

    /// The window is open: what the bot thought it could do here, and cannot.
    fn learn_the_list(&mut self, at: Position, wares: &[Ware], shop: &Shop) {
        self.not_dealt.retain(|(known, ..)| *known != at);
        self.pays_less.retain(|(known, ..)| *known != at);
        for ware in wares {
            let offers = || shop.offers.iter().filter(|offer| offer.item_id == ware.item);
            if ware.pays > 0 {
                match offers().map(|offer| offer.sell_price).max().unwrap_or(0) {
                    0 => self.not_dealt.push((at, ware.item, Side::Sells)),
                    pays if pays < ware.pays => self.pays_less.push((at, ware.item, pays)),
                    _ => {}
                }
            }
            if ware.charges > 0 && !offers().any(|offer| offer.buy_price > 0) {
                self.not_dealt.push((at, ware.item, Side::Buys));
            }
        }
    }

    fn is_shunned(&self, shop: Position, now: f64) -> bool {
        self.shunned.iter().any(|(at, until)| *at == shop && now < *until)
    }

    fn forget_the_old(&mut self, now: f64) {
        self.futile.retain(|(_, until)| now < *until);
        self.bought.retain(|(_, until)| now < *until);
        self.shunned.retain(|(_, until)| now < *until);
    }
}

#[derive(Debug)]
enum Stage {
    Walking,
    Greet { closed_at: f64 },
    Ask { since: f64, asked: bool, next_at: f64 },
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
    approach: Approach,
    stage: Stage,
    since: f64,
    next_at: f64,
    greetings: u8,
    deals: u8,
    /// Items already offered for sale here, and errands already bought for.
    sold: Vec<u16>,
    tried: Vec<Errand>,
    // The kind it chose, and how many are still to be ordered. Deliveries can
    // land outside the open backpack: never order them twice.
    ammo: Option<(u16, u32)>,
    /// Whether the first order was the spare, and what is left for the other kind.
    runes: Option<(bool, u32)>,
    /// What may still be spent here; settled when the first purchase is thought of.
    allowance: Option<u32>,
    pending: Option<Pending>,
    /// The deals were gone through to the end.
    done: bool,
}

/// Two traders can answer one greeting, and the window has no name on it: it is somebody
/// else's when half of what this one deals in is missing. A thing or two both may have.
fn wrong_window(wares: &[Ware], shop: &Shop) -> bool {
    let there = |ware: &&Ware| shop.offers.iter().any(|offer| offer.item_id == ware.item);
    !wares.is_empty() && 2 * wares.iter().filter(there).count() <= wares.len()
}

/// A spot within earshot of this trader and of no other.
fn another_spot(ctx: &Ctx, here: Position, npc: Position) -> Option<Position> {
    let world = ctx.world;
    let hears = world.rules.talk.npc_hears;
    let others: Vec<_> = world
        .visible_creatures()
        .filter(|c| c.kind == ot_game::CreatureKind::Npc && c.pos.z == here.z && c.pos != npc)
        .filter(|c| !ctx.knowledge.wares(&c.name).is_empty())
        .map(|c| c.pos)
        .collect();
    let walk = |pos| (world.walkable(pos) && ctx.mover.may_step(pos)).then_some(0);
    let diagonal = world.rules.walking.diagonal_steps;
    let nearest = |margin: u32| {
        let suits = |pos: Position| {
            pos != here
                && pos.distance(npc) + margin <= hears
                && world.standable(pos)
                && others.iter().all(|other| pos.distance(*other) > hears + margin)
        };
        crate::pathfind::search(here, world.tiles.len(), diagonal, walk, suits, |_| 0).map(|(pos, _)| pos)
    };
    // Leave each trader a step to stroll if there is room.
    nearest(1).or_else(|| nearest(0))
}

#[derive(Debug, Default)]
pub struct Shopping {
    started: bool,
    checking_weapon: bool,
    waiting_since: Option<f64>,
    todo: Vec<Errand>,
    /// Shops already seen on this round: nobody goes back to argue.
    visited: Vec<Position>,
    visit: Option<Visit>,
}

#[derive(Clone, Copy, Debug)]
pub struct Upgrade {
    pub item: u16,
    pub price: u32,
    pub gain: u32,
    pub clear: bool,
    pub reserve: u32,
}

/// What the bot would do at a shop, given what it carries and the settings.
pub(super) struct Wishes<'a, 'p> {
    world: &'a World,
    knowledge: &'a Knowledge,
    /// What a bot with nothing to fight with would buy.
    weapon: Option<u16>,
    /// Interchangeable throwing weapons, best first.
    throws: Vec<u16>,
    /// How many of those it has, in its hands and its backpack.
    weapons: u32,
    /// It makes do with something that is not its calling's weapon (a mage
    /// with spears), and what it would buy is.
    makeshift: bool,
    food: u32,
    /// The potions of the heal reflex, best first: item and minimum level.
    potion_kinds: Vec<(u16, u16)>,
    /// The same for those that give mana.
    mana_kinds: Vec<(u16, u16)>,
    /// Item, missing count and whether it is the spare.
    runes: Vec<(u16, u32, bool)>,
    by_wand: bool,
    /// What the bot's bow or crossbow shoots, and how much of it the bot has.
    ammo_kind: Option<String>,
    /// In this world the bot's bow is of no use without a quiver.
    shoots_from_quiver: bool,
    has_quiver: bool,
    pack: &'p Pack,
    sales: std::cell::OnceCell<HashMap<u16, u32>>,
    /// The piece of equipment it would buy next.
    better: Option<u16>,
    /// For a clear improvement or a piece it sailed for, the price and what must be left.
    order: Option<(u32, u32)>,
    ammo: u32,
    gold: u32,
    now: f64,
    defs: &'a PackDefs,
    kit: Kit,
    /// Hurt enough to need food for it, or, fighting with a wand, short of the
    /// mana that only comes back to the fed.
    hurt: bool,
    /// What it keeps back for the things it cannot do without and cannot pay
    /// for yet: a backpack, something to fight with.
    saving: u32,
}

/// What a bot cannot well do without any longer, split by what it can get now.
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
    let wanted = [Errand::Bag, Errand::Quiver, Errand::Ammo, Errand::Weapon, Errand::Food];
    let fetch = wishes.can_fetch_weapon(here);
    let stored = |errand: &Errand| fetch && *errand == Errand::Weapon;
    let wanted = wanted.into_iter().filter(|errand| stored(errand) || wishes.pressing(*errand));
    wanted.partition(|errand| stored(errand) || !wishes.shops_for(*errand, here).is_empty())
}

/// Whether health and mana come back if the bot waits: it has something to eat, or food is
/// `worth_a_visit` to a shop. Where they come back to the hungry too, they always do.
pub fn mends(
    world: &World,
    knowledge: &Knowledge,
    pack: &Pack,
    defs: &PackDefs,
    reflex_defs: &ReflexDefs,
    now: f64,
) -> bool {
    let Some(here) = world.pos else { return false };
    let wishes = Wishes::new(world, knowledge, pack, defs, reflex_defs, now);
    let buys = pack.knows_its_bag(world) && !wishes.shops_for(Errand::Food, here).is_empty();
    world.rules.mending.without_food || wishes.food > 0 || buys
}

/// Whether a walk to a shop would do something for the bot right now.
pub fn worth_a_visit(
    world: &World,
    knowledge: &Knowledge,
    pack: &Pack,
    defs: &PackDefs,
    reflex_defs: &ReflexDefs,
    now: f64,
) -> bool {
    first_errand(world, knowledge, pack, defs, reflex_defs, now).is_some()
}

/// Selling comes first so the bot knows whether a visit would lighten its load.
pub(super) fn first_errand(
    world: &World,
    knowledge: &Knowledge,
    pack: &Pack,
    defs: &PackDefs,
    reflex_defs: &ReflexDefs,
    now: f64,
) -> Option<Errand> {
    let here = world.pos?;
    if !pack.knows_its_bag(world) {
        return None;
    }
    let wishes = Wishes::new(world, knowledge, pack, defs, reflex_defs, now);
    let reasons = [Errand::Sell, Errand::Food, Errand::Potions, Errand::Weapon, Errand::Quiver, Errand::Ammo];
    reasons.into_iter().chain([Errand::Mana, Errand::Gear]).find(|errand| {
        (*errand == Errand::Weapon && wishes.can_fetch_weapon(here)) || !wishes.shops_for(*errand, here).is_empty()
    })
}

/// It could not get to this shop, where it wanted that: another one, for as long as that.
/// Unless there is no other.
pub fn shuns(
    world: &World,
    knowledge: &Knowledge,
    pack: &mut Pack,
    (defs, reflex_defs): (&PackDefs, &ReflexDefs),
    (shop, errand): (Position, Errand),
    until: f64,
    now: f64,
) {
    let Some(here) = world.pos else { return };
    let wishes = Wishes::new(world, knowledge, pack, defs, reflex_defs, now);
    if wishes.shops_for(errand, here).iter().any(|place| place.center != shop) {
        pack.shops.shunned.retain(|(at, until)| *at != shop && now < *until);
        pack.shops.shunned.push((shop, until));
    }
}

impl Shopping {
    pub fn started(&self) -> bool {
        self.started
    }

    /// The shop it is on its way to or at, and what for.
    pub fn visits(&self) -> Option<(Position, Errand)> {
        self.visit.as_ref().map(|visit| visit.shop).zip(self.todo.first().copied())
    }

    pub fn tick(&mut self, errands: &[Errand], ctx: &mut Ctx) -> Status {
        let (world, knowledge, now) = (ctx.world, ctx.knowledge, ctx.now);
        let Some(here) = world.pos else { return Status::Failure(Reason::NoPosition) };
        // How far off an NPC hears a player, and what one says to it.
        let (earshot, words) = (world.rules.talk.npc_hears, &world.rules.words);
        if !self.started {
            // Nobody who is on the way out to hunt turns back for bread: a plan
            // that starts over after a fight on the road goes on from where it was.
            if ctx.trip.is_some() && !*ctx.trip_over {
                return Status::Success;
            }
            let fetch = errands
                .iter()
                .position(|e| *e == Errand::Weapon)
                .filter(|_| ctx.pack.depot.retry.is_none() && ctx.pack.depot_weapon(world).is_some());
            let defs = ctx.pack_defs;
            let buys = defs.supplies.is_some() || !defs.weapons.is_empty();
            if fetch.is_none() && !buys && defs.loot.as_ref().is_none_or(|loot| loot.worth.is_none()) {
                return Status::Success;
            }
            // Empty and not yet looked into are not the same.
            let unseen = !ctx.pack.knows_its_bag(world) || Wishes::of(ctx).unseen_quiver();
            if unseen && now - *self.waiting_since.get_or_insert(now) < BAG_SECONDS {
                return Status::Running;
            }
            ctx.pack.shops.forget_the_old(now);
            *self = Self { started: true, todo: errands.to_vec(), ..Self::default() };
            if let Some(at) = fetch {
                let wishes = Wishes::of(ctx);
                if wishes.kit.armed != Armed::Ready
                    || wishes.weapon.is_some_and(|id| wishes.short_of(Errand::Weapon, id) > 0)
                {
                    // Even a shop that sells both must wait for the bot to try its own weapon.
                    self.todo.truncate(at);
                    self.checking_weapon = true;
                }
            }
        }
        ctx.shopping = true;
        if self.visited.is_empty()
            && self.todo.contains(&Errand::Weapon)
            && !ctx.pack.depot.fetched.is_empty()
            && ctx.pack.chosen_weapon(world).is_some_and(|id| ctx.pack.depot.fetched.contains(&id))
            && now - *self.waiting_since.get_or_insert(now) < BAG_SECONDS
        {
            return Status::Running;
        }
        if self.visit.is_none() {
            // The next errand that is worth a walk, and who to see about it.
            while let Some(errand) = self.todo.first().copied() {
                let wishes = Wishes::of(ctx);
                let mut shops = wishes.shops_for(errand, here);
                if errand == Errand::Runes {
                    let city = knowledge.city_index(here);
                    shops.retain(|p| {
                        p.center.distance(here) <= earshot
                            || (!self.visited.is_empty() && city.is_some() && knowledge.city_index(p.center) == city)
                    });
                } else {
                    shops.retain(|p| !self.visited.contains(&p.center));
                }
                match shops.into_iter().next() {
                    Some(place) => {
                        // Where customers stand: an NPC behind a counter cannot
                        // be walked up to. One of the nearest few, not always the same.
                        let choice = ctx.rng.int(0, place.spots.len().clamp(1, 3) as i64 - 1) as usize;
                        let (stand, near) = match place.spots.get(choice) {
                            Some(spot) => (spot.pos, 1),
                            None => (place.center, earshot),
                        };
                        self.visited.push(place.center);
                        self.visit = Some(Visit {
                            npc: place.name.clone(),
                            shop: place.center,
                            approach: Approach::set_out(stand, near, ctx.mover, now),
                            stage: Stage::Walking,
                            since: now,
                            next_at: now,
                            greetings: 0,
                            deals: 0,
                            sold: Vec::new(),
                            tried: Vec::new(),
                            ammo: None,
                            runes: None,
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
            if self.checking_weapon {
                if world.inventory[super::pack::BACK].is_some()
                    && !ctx.pack.knows_its_bag(world)
                    && now - *self.waiting_since.get_or_insert(now) < BAG_SECONDS
                {
                    return Status::Running;
                }
                if super::depot::tick(ctx, true) != Status::Running {
                    let todo = errands.iter().copied().skip_while(|e| *e != Errand::Weapon).collect();
                    *self = Self { started: true, todo, ..Self::default() };
                }
                return Status::Running;
            }
            *self = Self::default();
            return Status::Success;
        };
        ctx.activity = format!("{} > at the shop: {}", ctx.trail.join(" > "), visit.npc);
        let npc_at = counter::npc_at(world, &visit.npc);
        let walking = matches!(visit.stage, Stage::Walking);
        let mut over = now - visit.since > if walking { WALK_SECONDS } else { VISIT_SECONDS };
        let mut why = if over { "it takes too long" } else { "" };
        // The NPC has answered what was last said to it.
        let answered = |since: f64| ctx.pack.shops.npc_spoke_at(&visit.npc) > since;
        match &mut visit.stage {
            _ if over => {}
            Stage::Walking => match visit.approach.tick(npc_at, world, &ctx.pack.shops, ctx.mover, now) {
                Coming::OnTheWay => {}
                Coming::Near => {
                    if visit.greetings == 0 {
                        visit.since = now;
                    }
                    visit.stage = Stage::Greet { closed_at: f64::NEG_INFINITY };
                    visit.next_at = now + ctx.rng.range(0.6, 1.6);
                }
                Coming::Never(reason) => (over, why) = (true, reason),
            },
            Stage::Greet { closed_at } => {
                if world.shop.is_some() {
                    // A window left open by an earlier talk: that one first.
                    if now - *closed_at > 2.0 {
                        ctx.out.push(Deed::ShopClose);
                        *closed_at = now;
                    }
                } else if !counter::hears(world, npc_at) {
                    // It has strolled off while the bot made up its mind to speak.
                    visit.stage = Stage::Walking;
                } else if now >= visit.next_at {
                    ctx.out.push(Deed::Say(words.greet()));
                    visit.greetings += 1;
                    visit.stage = Stage::Ask { since: now, asked: false, next_at: now + ctx.rng.range(1.3, 2.4) };
                }
            }
            Stage::Ask { since, asked, next_at } => {
                if *asked && world.shop.as_ref().is_some_and(|shop| shop.updates > 0) {
                    // A look down the list.
                    visit.stage = Stage::Deal;
                    visit.next_at = now + ctx.rng.range(1.0, 2.2);
                } else if !*asked && now >= *next_at && answered(*since) {
                    // Not before its welcome: it hears nobody it has not greeted.
                    ctx.out.push(Deed::Say(words.to_npc(words.trade)));
                    (*since, *asked) = (now, true);
                } else if now - *since > ANSWER_SECONDS {
                    // It did not hear, or walked off: once more, then never mind.
                    if visit.greetings < counter::GREETINGS {
                        visit.approach.again();
                        visit.stage = Stage::Walking;
                    } else {
                        let fault = Fact::unanswered(knowledge, Fault::Trader, Some(visit.shop), &visit.npc);
                        ctx.people.facts.push(fault);
                        (over, why) = (true, if *asked { "it shows no wares" } else { "it does not greet back" });
                    }
                }
            }
            // Not before it has looked down the list: the right window may still come, and an
            // NPC that has just been asked does not hear a goodbye.
            Stage::Deal
                if now >= visit.next_at
                    && world.shop.as_ref().is_some_and(|shop| wrong_window(knowledge.wares(&visit.npc), shop)) =>
            {
                let retry = npc_at.filter(|_| visit.greetings < counter::GREETINGS);
                if let Some(spot) = retry.and_then(|at| another_spot(ctx, here, at)) {
                    ctx.out.push(Deed::ShopClose);
                    // Closing the window ends no talk, and in the middle of one nobody greets back.
                    ctx.out.push(Deed::Say(words.to_npc(words.farewell)));
                    visit.pending = None;
                    visit.approach = Approach::set_out(spot, 0, ctx.mover, now);
                    visit.stage = Stage::Walking;
                } else {
                    ctx.out.push(Deed::Say(words.to_npc(words.farewell)));
                    (over, why) = (true, "another trader answered");
                }
            }
            Stage::Deal => match (&world.shop, visit.pending.take()) {
                // The window went away in the middle of it: a player asks again.
                (None, _) if visit.greetings < counter::GREETINGS => {
                    ctx.people.tell(Topic::Trade.story(format!("asks {} again: the window closed", visit.npc)), now);
                    visit.approach.again();
                    visit.stage = Stage::Walking;
                }
                (None, _) => (over, why) = (true, "its window closed"),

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
                                ctx.pack.shops.bought.retain(|(what, _)| *what != errand);
                                ctx.pack.shops.bought.push((errand, now + BOUGHT_SECONDS));
                                // A bot that ran out of a potion drinks it again.
                                let name = world.items().name(item).to_lowercase();
                                match errand {
                                    Errand::Potions => ctx.reflexes.restocked(&name),
                                    Errand::Mana | Errand::Runes => ctx.reflexes.drinks_again(&name),
                                    Errand::Gear
                                        if world.rules.talk.public.is_some()
                                            && ctx.pack.worth_telling(world, ctx.pack_defs, item) =>
                                    {
                                        ctx.people.happened(super::talk::channel::Kind::Bought, name, now);
                                    }
                                    Errand::Ammo => ctx.pack.bought_ammo(world),
                                    Errand::Quiver => ctx.pack.bought_quiver(),
                                    _ => {}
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
                    if !ctx.people.promotion.needs_banker && ctx.pack.shops.balance() != Some(in_the_bank) {
                        ctx.pack.shops.learn_balance(in_the_bank, now);
                    }
                    if visit.deals == 0 {
                        ctx.pack.shops.learn_the_list(visit.shop, knowledge.wares(&visit.npc), shop);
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
                            let wares = knowledge.wares(&visit.npc);
                            let could_not_buy = |&errand: &Errand| {
                                wishes.pressing(errand) && wares.iter().any(|ware| wishes.kind(errand, ware))
                            };
                            let failed: Vec<_> = self.todo.iter().copied().filter(could_not_buy).collect();
                            for errand in failed {
                                ctx.pack.shops.futile.push((errand, now + NEED_FUTILE_SECONDS));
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
                    ctx.out.push(Deed::Say(words.to_npc(words.farewell)));
                    *said = true;
                }
                over = (*said && world.shop.is_none()) || now - *since > ANSWER_SECONDS;
            }
        }
        if over {
            if world.shop.is_some() {
                ctx.out.push(Deed::ShopClose);
            }
            if self.todo.first() == Some(&Errand::Runes) {
                self.todo.remove(0);
            }
            if visit.done {
                // What this NPC could do for the bot is done. Selling goes on
                // elsewhere while something is left that another shop takes.
                let wares = knowledge.wares(&visit.npc);
                let wishes = Wishes::of(ctx);
                self.todo.retain(|errand| *errand == Errand::Sell || !wares.iter().any(|w| wishes.kind(*errand, w)));
            } else {
                // Nobody there, or no answer: another shop may do, this one not for a while.
                ctx.people.tell(Topic::Trade.failed(format!("gets nowhere with {}", visit.npc), why), now);
                ctx.pack.shops.shunned.push((visit.shop, now + SHUN_SECONDS));
            }
            self.visit = None;
        }
        Status::Running
    }
}

impl<'a, 'p> Wishes<'a, 'p> {
    fn of(ctx: &'p Ctx<'a>) -> Self {
        let mut wishes = Self::new(ctx.world, ctx.knowledge, ctx.pack, ctx.pack_defs, ctx.reflex_defs, ctx.now);
        let arrived =
            ctx.journey.as_ref().filter(|j| ctx.world.pos.and_then(|p| ctx.knowledge.city_index(p)) == Some(j.to));
        let saving = ctx.pack.shops.saving_for_promotion(ctx.knowledge, ctx.world.stats.level);
        if let Some(Why::Shopping { item, price, keep }) = arrived.filter(|_| !saving).map(|j| j.why) {
            wishes.better = ctx.pack.is_better(ctx.world, item).then_some(item);
            wishes.order = Some((price, keep));
        }
        wishes
    }

    pub(super) fn new(
        world: &'a World,
        knowledge: &'a Knowledge,
        pack: &'p Pack,
        defs: &'a PackDefs,
        reflex_defs: &ReflexDefs,
        now: f64,
    ) -> Self {
        let (potion_names, mana_names) =
            reflex_defs.heal.as_ref().map_or((&[][..], &[][..]), |heal| (&heal.potions[..], &heal.mana_potions[..]));
        let kind = |p: &Potion| {
            if !p.fits(pack.vocation(), world.stats.level) {
                return None;
            }
            Some((world.item_types().id_of(&p.name)?, p.level))
        };
        let potion_kinds: Vec<(u16, u16)> = potion_names.iter().filter_map(kind).collect();
        let mana_kinds: Vec<(u16, u16)> = mana_names.iter().filter_map(kind).collect();
        let count =
            |wanted: &dyn Fn(u16) -> bool| pack.at_hand(world).filter(|i| wanted(i.id)).map(|i| i.count()).sum();
        let mut runes = Vec::new();
        let mut stocked = [false; 2];
        for r in reflex_defs.strike.iter().flat_map(|s| &s.runes) {
            let Some(s) = r.usable(world, &knowledge.runes, pack.vocation()) else { continue };
            let spare = r.kind == RuneKind::Spare;
            if stocked[spare as usize] {
                continue;
            }
            let held = count(&|id| id == s.rune_id);
            if held > r.count / 2 {
                stocked[spare as usize] = true;
                runes.retain(|&(_, _, other)| other != spare);
            } else {
                runes.push((s.rune_id, r.count - held, spare));
            }
        }
        let items = world.item_types();
        // For the weapon the bot would fight with, not for one it means to sell.
        let ammo_kind = pack.shoots(world, |item| pack.shops.for_sale(item) > 0);
        let stats = &world.stats;
        let money = gold(world, pack.carried(world)).saturating_add(pack.shops.balance().unwrap_or(0));
        // The first on its vocation's list that it can pay for; if none, the
        // first that is to be had at all.
        // Not what the server would not let it hold, nor from a shop where
        // nobody answered a moment ago.
        let listed = defs.weapons.get(pack.vocation()).map_or(&[][..], Vec::as_slice);
        let allowed = |id: &u16| pack.can_use(world, *id);
        let choices = listed.iter().filter_map(|name| items.id_of(name)).filter(allowed);
        let sold = |item: u16, most: u32| {
            let offered = |ware: &Ware| ware.item == item && ware.charges > 0 && ware.charges <= most;
            let open = |place: &&crate::knowledge::Place| !pack.shops.is_shunned(place.center, now);
            world.pos.filter(|here| knowledge.shops_with(*here, offered).iter().any(open)).map(|_| item)
        };
        let weapon = choices
            .clone()
            .find_map(|id| sold(id, money))
            .or_else(|| choices.clone().find_map(|id| sold(id, u32::MAX)));
        let calling = super::pack::prefers(world.rules, pack.vocation());
        let thrown = |id: &u16| {
            calling == Some(WeaponKind::Distance)
                && items.arms(*id).is_some_and(|a| a.kind == WeaponKind::Distance && a.ammo.is_none())
        };
        let throws: Vec<u16> = choices.filter(thrown).collect();
        let proper = |item: u16| calling.is_some() && items.arms(item).map(|arms| arms.kind) == calling;
        let fights_with = pack.fights_with(world);
        let makeshift = weapon.is_some_and(proper) && fights_with.is_some_and(|kind| Some(kind) != calling);
        let by_wand = fights_with == Some(ot_data::items::WeaponKind::Wand);
        let drained = by_wand && f64::from(stats.mana) < f64::from(stats.max_mana) * DRAINED_SHARE;
        let mut wishes = Self {
            saving: 0,
            makeshift,
            weapon,
            weapons: count(&|id| Some(id) == weapon || throws.contains(&id)),
            throws,
            world,
            knowledge,
            ammo: ammo_kind.as_deref().map_or(0, |kind| pack.shots(world, kind)),
            shoots_from_quiver: items.has_quivers() && ammo_kind.is_some() && calling == Some(WeaponKind::Distance),
            has_quiver: pack.has_quiver(world),
            pack,
            sales: Default::default(),
            better: None,
            order: None,
            ammo_kind,
            food: count(&|id| knowledge.food(id).is_some()),
            potion_kinds,
            mana_kinds,
            runes,
            by_wand,
            // What is in the bank pays at a shop as well as what is in the backpack.
            gold: money,
            now,
            defs,
            kit: pack.kit(world, knowledge),
            // Where health and mana come back to the hungry too, being hurt is
            // no reason to need food.
            hurt: !world.rules.mending.without_food
                && (f64::from(stats.health) < f64::from(stats.max_health) * HURT_SHARE || drained),
        };
        wishes.saving = wishes.vital_cost() + pack.shops.fare_home;
        if let Some(gear) = world.pos.and_then(|here| wishes.better_gear(here, None)) {
            wishes.better = Some(gear.item);
            if gear.clear {
                wishes.order = Some((gear.price, gear.reserve));
            }
        }
        wishes
    }

    /// A weapon to fight with and the next hunt come first.
    pub(super) fn promotion_budget(&self, there: Position) -> Option<u32> {
        let here = self.world.pos?;
        if !self.pack.knows_its_bag(self.world)
            || self.kit.armed != Armed::Ready
            || !self.kit.bag
            || (self.food == 0 && self.likes(Errand::Food) > 0)
        {
            return None;
        }
        let supplies = [Errand::Food, Errand::Potions, Errand::Mana, Errand::Ammo, Errand::Quiver, Errand::Weapon];
        if supplies.into_iter().any(|e| !self.shops_for(e, here).is_empty()) {
            return None;
        }
        // It may eat once on the way.
        let cost = self.supplies_cost(here, true).max(self.supplies_cost(there, true));
        self.gold.checked_sub(cost)?.checked_sub(self.defs.travel?.keep_gold)
    }

    /// No crossing for a gain it can afford here, even from a different piece.
    pub(super) fn worth_a_voyage(&self, there: Position, fares: u32) -> Option<Upgrade> {
        let pack = self.pack;
        let rest = self.defs.travel?.shopping_rest();
        if pack.shops.failed_boarding.is_some_and(|at| self.now - at < rest) {
            return None;
        }
        if !pack.knows_its_bag(self.world) || pack.shops.is_futile(Errand::Gear, self.now) {
            return None;
        }
        let best = self.better_gear(there, Some(fares))?;
        if let Some(item) = self.better {
            let (_, gain) = super::gear::improves(self.world, pack.vocation(), item)?;
            if !best.clear || gain >= best.gain {
                return None;
            }
        }
        Some(best)
    }

    /// What it would cost to replace missing supplies at the cheapest known prices.
    fn supplies_cost(&self, there: Position, extra_meal: bool) -> u32 {
        let shops = self.knowledge.places_of(crate::knowledge::PlaceKind::Shop, there);
        let cost = |errand| {
            let meal = extra_meal && errand == Errand::Food && (1..=self.likes(errand)).contains(&self.food);
            shops
                .iter()
                .flat_map(|p| self.knowledge.wares(&p.name))
                .filter(|w| self.kind(errand, w))
                .map(|w| (self.short_of(errand, w.item) + u32::from(meal)) * w.charges)
                .min()
                .unwrap_or(0)
        };
        [Errand::Food, Errand::Potions, Errand::Mana, Errand::Ammo].into_iter().map(cost).sum()
    }

    /// A clear improvement can cost all but supplies, fares and the gold it keeps.
    /// Away shops replace the fare home in `saving` with both fares for the trip.
    fn better_gear(&self, here: Position, fares: Option<u32>) -> Option<Upgrade> {
        let pack = self.pack;
        let (carried, vocation) = (pack.carried(self.world), pack.vocation());
        let promoting = pack.shops.saving_for_promotion(self.knowledge, self.world.stats.level);
        if self.kit.armed != Armed::Ready
            || pack.bag_full(self.world)
            || super::gear::best(self.world, vocation, pack.refused_items(), carried, true).is_some()
        {
            return None;
        }
        let away = fares.is_some();
        let saving = if away { self.saving - pack.shops.fare_home } else { self.saving };
        let money = self.gold.saturating_sub(fares.unwrap_or(0));
        let share = self.budget(money);
        let mut keep = None;
        let mut stored = [0; ot_game::Slot::ALL.len()];
        for (_, slot, gain) in pack.depot_gear(self.world) {
            stored[slot as usize] = stored[slot as usize].max(gain);
        }
        let shops = self.knowledge.places_of(crate::knowledge::PlaceKind::Shop, here);
        let shops = shops.into_iter().filter(|p| !pack.shops.is_shunned(p.center, self.now));
        let wares = shops.flat_map(|p| self.knowledge.wares(&p.name).iter().map(move |w| (p.center, w)));
        // Not a better one of what it has only taken up until it has its own again.
        let prefers = super::pack::prefers(self.world.rules, vocation);
        let arms = |item| self.world.item_types().arms(item).filter(|arms| arms.kind != WeaponKind::Shield);
        let its_own = |item| arms(item).is_none_or(|arms| prefers.is_none_or(|kind| arms.kind == kind));
        let upgrade = |(at, w): (Position, &Ware)| {
            let (item, price) = (w.item, w.charges);
            if !its_own(item) {
                return None;
            }
            if price == 0 || price > money || pack.refuses(item) || pack.shops.is_not_dealt(at, Errand::Gear, item) {
                return None;
            }
            let (slot, gain) = super::gear::improves(self.world, vocation, item)?;
            if stored[slot as usize] >= gain || (promoting && self.world.inventory[slot].is_some()) {
                return None;
            }
            let items = self.world.item_types();
            if items.get(item).map_or(1, |kind| kind.weight.max(1)) > self.world.stats.free_capacity {
                return None;
            }
            let worn = items.gear(item)?.worth - gain;
            // A smaller gain is only worth a local visit on the usual budget.
            let travel = self.defs.travel.as_ref().filter(|d| gain >= d.gear_points);
            let clear = !promoting && travel.is_some_and(|d| f64::from(gain) >= d.gear_gain * f64::from(worn));
            if !clear && price > share {
                return None;
            }
            let mut reserve = 0;
            if clear || away {
                let defs = travel?;
                reserve = *keep.get_or_insert_with(|| saving + defs.keep_gold + self.supplies_cost(here, false));
                if price > money.saturating_sub(reserve) {
                    return None;
                }
            }
            Some(Upgrade { item, price, gain, clear, reserve })
        };
        wares.filter_map(upgrade).max_by_key(|g| (away && g.clear, g.gain, std::cmp::Reverse(g.price), g.item))
    }

    /// What the vital things the bot lacks cost at the cheapest shop near it.
    fn vital_cost(&self) -> u32 {
        let Some(here) = self.world.pos else { return 0 };
        let cost = |errand: Errand| {
            let least = self.likes(errand).clamp(1, WEAPONS_AT_LEAST);
            let shops = self.knowledge.shops_with(here, |ware| self.kind(errand, ware));
            let price = |ware: &Ware| self.kind(errand, ware).then_some(ware.charges);
            let cheapest = shops.iter().flat_map(|place| self.knowledge.wares(&place.name)).filter_map(price).min();
            cheapest.map_or(0, |price| price * least)
        };
        [Errand::Bag, Errand::Weapon].into_iter().filter(|errand| self.pressing(*errand)).map(cost).sum()
    }

    fn can_fetch_weapon(&self, here: Position) -> bool {
        self.kit.armed != Armed::Ready
            && self.kit.bag
            && self.pack.knows_its_bag(self.world)
            && self.pack.depot.retry.is_none()
            && self.pack.depot_weapon(self.world).is_some()
            && !self.knowledge.places_of(crate::knowledge::PlaceKind::Depot, here).is_empty()
    }

    /// Whether the bot cannot well do without this any longer: such a thing may
    /// cost all the money it has on it.
    fn pressing(&self, errand: Errand) -> bool {
        match errand {
            Errand::Bag => !self.kit.bag && self.likes(Errand::Bag) > 0,
            // An archer out of arrows, whether it still holds the bow or has put it
            // away. Pressing or not, arrows are bought by the quiver or not at all.
            Errand::Ammo => {
                self.kit.armed != Armed::Ready
                    && self.ammo_kind.is_some()
                    && self.ammo == 0
                    && self.likes(Errand::Ammo) > 0
            }
            Errand::Quiver => self.kit.armed != Armed::Ready && self.likes(errand) > 0 && !self.has_quiver,
            Errand::Weapon => self.kit.armed != Armed::Ready && self.weapon.is_some(),
            // Nothing heals on an empty stomach (where the rules have it so).
            Errand::Food => self.hurt && self.food == 0 && self.likes(Errand::Food) > 0,
            Errand::Sell | Errand::Potions | Errand::Mana | Errand::Gear | Errand::Runes => false,
        }
    }

    fn is_bag(&self, item: u16) -> bool {
        let name = self.world.items().name(item).to_lowercase();
        self.defs.supplies.as_ref().is_some_and(|supplies| supplies.bag.contains(&name))
    }

    fn is_quiver(&self, item: u16) -> bool {
        super::quiver::is_quiver(self.world.item_types(), item) && !self.pack.refuses(item)
    }

    /// Upgrades must fit the budget for a full supply, even on a small top-up.
    /// With little money, still buy as many ordinary bottles as possible.
    fn potion_rank(&self, errand: Errand, item: u16, price: u32, money: u32) -> Option<usize> {
        let kinds = if errand == Errand::Mana { &self.mana_kinds } else { &self.potion_kinds };
        kinds.iter().position(|&(id, level)| {
            let needed = if level == 0 { 1 } else { self.likes(errand) };
            id == item && price > 0 && needed <= money / price
        })
    }

    fn is_potion(&self, item: u16) -> bool {
        self.potion_kinds.iter().any(|(kind, _)| *kind == item)
    }

    /// How many of this item the bot would sell.
    fn sells(&self, item: u16, pays: u32) -> u32 {
        let Some(loot) = &self.defs.loot else { return 0 };
        let marked = self.pack.shops.for_sale(item);
        if marked == 0
            || loot.worth.is_none()
            || self.is_potion(item)
            || loot.keep.contains(&self.world.items().name(item).to_lowercase())
        {
            return 0;
        }
        let sales = self.sales.get_or_init(|| {
            let mut counts = self.pack.spares(self.world);
            counts.retain(|&id, _| !self.pack.needs_gear(self.world, id));
            let bag = self.pack.carried(self.world);
            for (slot, n) in self.pack.collection(loot, self.world, self.knowledge) {
                if let Some(left) = counts.get_mut(&bag[slot].id) {
                    *left = left.saturating_sub(n);
                }
            }
            counts
        });
        let amount = marked.min(sales.get(&item).copied().unwrap_or(0));
        let find = amount > 0 && self.pack.collectible(loot, self.world, self.knowledge, item);
        let shops = &self.pack.shops;
        let bids = self.world.pos.filter(|_| find).map(|here| shops.bids(self.knowledge, here, item));
        // A shop where it gets nowhere pays nothing.
        let within_reach = bids.into_iter().flatten().filter(|(shop, _)| !shops.is_shunned(*shop, self.now));
        let best = within_reach.map(|(_, pays)| pays).max().unwrap_or(0);
        // Nobody lets a find go for a few coins when another pays well for it.
        if pays >= best.div_ceil(2) {
            amount
        } else {
            0
        }
    }

    /// The most to spend in one visit on what can wait: a share of the money
    /// that is not being saved for something that cannot.
    fn budget(&self, money: u32) -> u32 {
        let share = self.defs.supplies.as_ref().map_or(0.0, |s| s.spend);
        (f64::from(money.saturating_sub(self.saving)) * share) as u32
    }

    /// What a visit may spend on this. A thrower down to its last spears does not
    /// keep the fare home out of it: without them it never earns that fare.
    fn budget_for(&self, errand: Errand, money: u32) -> u32 {
        if let (Errand::Gear, Some((price, keep))) = (errand, self.order) {
            return price.min(money.saturating_sub(keep));
        }
        let few = errand == Errand::Weapon && self.weapons < WEAPONS_AT_LEAST;
        self.budget(if few { money.saturating_add(self.pack.shops.fare_home) } else { money }).min(money)
    }

    /// How many pieces of food, or potions, the bot likes to have.
    fn likes(&self, errand: Errand) -> u32 {
        match (&self.defs.supplies, errand) {
            (Some(supplies), Errand::Food) => supplies.food,
            (Some(supplies), Errand::Potions) => supplies.potions,
            (Some(supplies), Errand::Mana) if self.by_wand => supplies.mana_potions,
            // Arrows are of no use before there is a quiver for them.
            (_, Errand::Ammo) if self.shoots_from_quiver && !self.has_quiver => 0,
            (Some(supplies), Errand::Ammo) => supplies.ammo,
            (_, Errand::Quiver) => u32::from(self.shoots_from_quiver),
            (_, Errand::Gear) => u32::from(self.better.is_some()),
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

    /// The fewest arrows worth leaving town with: a quiver that lasts a good
    /// part of a hunt. A handful is shot away within a minute.
    fn quiver(&self) -> u32 {
        self.defs.supplies.as_ref().map_or(0, |supplies| supplies.ammo_least.min(supplies.ammo))
    }

    /// An archer whose arrows will not last the trip: it needs something else
    /// to go on with when they are gone.
    fn thin_quiver(&self) -> bool {
        self.ammo_kind.is_some() && self.ammo < self.quiver()
    }

    /// How many more of them it wants.
    fn short_of(&self, errand: Errand, item: u16) -> u32 {
        let has = match errand {
            Errand::Food => self.food,
            Errand::Potions | Errand::Mana => {
                // Keep drinking the old bottles, but stock up on what this shop sells or better.
                let kinds = if errand == Errand::Mana { &self.mana_kinds } else { &self.potion_kinds };
                let Some(rank) = kinds.iter().position(|&(id, _)| id == item) else { return 0 };
                let counts = |bottle: &&ot_game::Item| kinds[..=rank].iter().any(|&(id, _)| id == bottle.id);
                self.pack.at_hand(self.world).filter(counts).map(ot_game::Item::count).sum()
            }
            Errand::Ammo => self.ammo,
            Errand::Quiver => u32::from(self.has_quiver),
            Errand::Bag => u32::from(self.kit.bag),
            // The few arrows it has left do not make an archer rich in weapons,
            // nor do spears make a mage one who has no wand.
            Errand::Weapon if self.thin_quiver() || self.makeshift => self.weapons,
            // Armed with spears, it counts them; armed with anything else, it is not short.
            Errand::Weapon if self.kit.armed == Armed::Ready && self.weapons > 0 => self.weapons,
            Errand::Weapon if self.kit.armed == Armed::Ready => self.likes(Errand::Weapon),
            Errand::Weapon => 0,
            Errand::Sell | Errand::Gear | Errand::Runes => 0,
        };
        self.likes(errand).saturating_sub(has)
    }

    /// How many of this offer the bot would take: what it is short of, what the
    /// money allows, and what it can still carry.
    fn affordable(&self, errand: Errand, offer: &ShopOffer, allowance: u32, missing: u32) -> u32 {
        if offer.buy_price == 0 {
            return 0;
        }
        let carries = self.world.stats.free_capacity / offer.weight.max(1);
        let all = missing.min(allowance / offer.buy_price).min(carries);
        // Arrows by the quiver, or none: what would be gone in a minute is
        // money thrown after the monsters.
        if errand == Errand::Ammo && self.likes(errand) - missing + all < self.quiver() {
            return 0;
        }
        // Hungry and saving for a weapon: a bite, and the rest stays in the purse.
        if errand == Errand::Food && self.saving > 0 {
            return all.min(FOOD_IN_NEED);
        }
        // With its last coins it buys the few spears it needs, not a dozen:
        // there is food to pay for too.
        if errand == Errand::Weapon && self.pressing(errand) {
            return all.min((self.budget(allowance) / offer.buy_price).max(WEAPONS_AT_LEAST));
        }
        all.min(self.world.rules.things.deal)
    }

    /// Whether the bot would give its last coin for this: what it cannot do
    /// without. Never for arrows, nor for the quiver they go into: they are gone with the hunt, and a spear
    /// does until there is money to spare.
    fn spends_all_on(&self, errand: Errand) -> bool {
        !matches!(errand, Errand::Ammo | Errand::Quiver) && self.pressing(errand)
    }

    fn unseen_quiver(&self) -> bool {
        self.shoots_from_quiver && self.has_quiver && self.pack.quiver(self.world).is_none()
    }

    fn ammo_offer(&self, id: u16, price: u32) -> bool {
        price > 0
            && self.defs.supplies.as_ref().is_some_and(|s| price <= s.ammo_price)
            && self.ammo_kind.is_some()
            && self
                .world
                .item_types()
                .arms(id)
                .is_some_and(|a| a.kind == WeaponKind::Ammunition && a.ammo == self.ammo_kind)
            && self.pack.can_use(self.world, id)
    }

    /// Whether this ware is of the kind the errand is about, whatever the need.
    fn kind(&self, errand: Errand, ware: &Ware) -> bool {
        match errand {
            Errand::Sell => ware.pays > 0,
            Errand::Food => ware.charges > 0 && self.knowledge.food(ware.item).is_some(),
            Errand::Potions | Errand::Mana => {
                self.potion_rank(errand, ware.item, ware.charges, self.budget(self.gold)).is_some()
            }
            Errand::Ammo => !self.unseen_quiver() && self.ammo_offer(ware.item, ware.charges),
            Errand::Quiver => ware.charges > 0 && self.is_quiver(ware.item),
            Errand::Bag => ware.charges > 0 && self.is_bag(ware.item),
            Errand::Weapon => ware.charges > 0 && (self.weapon == Some(ware.item) || self.throws.contains(&ware.item)),
            Errand::Gear => ware.charges > 0 && self.better == Some(ware.item),
            Errand::Runes => false,
        }
    }

    /// The shops that would get the errand anywhere, nearest first: not one where
    /// nobody answered a moment ago, nor one that did not have the thing on its list.
    fn shops_for(&self, errand: Errand, here: Position) -> Vec<&'a crate::knowledge::Place> {
        if errand == Errand::Mana && self.mana_can_wait(here) {
            return Vec::new();
        }
        let budget = if errand == Errand::Runes { self.rune_budget(self.gold) } else { 0 };
        let serves = |w: &Ware| match errand {
            Errand::Runes => {
                w.charges > 0 && self.runes.iter().any(|&(id, n, _)| id == w.item && n <= budget / w.charges)
            }
            _ => self.served_by(errand, w),
        };
        let deals = |place: &crate::knowledge::Place| {
            let mut wares = self.knowledge.wares(&place.name).iter();
            wares.any(|w| serves(w) && !self.pack.shops.is_not_dealt(place.center, errand, w.item))
        };
        let mut shops = self.knowledge.shops_with(here, serves);
        shops.retain(|place| !self.pack.shops.is_shunned(place.center, self.now) && deals(place));
        shops
    }

    /// Food first, which brings mana back too, and what heals: no money for mana potions
    /// while there is a shop to go to for one of those.
    fn mana_can_wait(&self, here: Position) -> bool {
        [Errand::Food, Errand::Potions].into_iter().any(|errand| !self.shops_for(errand, here).is_empty())
    }

    /// Whether going to an NPC with this ware would get the errand anywhere. For
    /// buying: only when the bot is down to half of what it likes to have, can
    /// pay, and was not turned away lately. What it cannot do without it goes
    /// for sooner, and with all its money.
    fn served_by(&self, errand: Errand, ware: &Ware) -> bool {
        match errand {
            Errand::Runes => false,
            Errand::Sell => ware.pays > 0 && self.sells(ware.item, ware.pays) > 0,
            Errand::Food
            | Errand::Potions
            | Errand::Mana
            | Errand::Quiver
            | Errand::Ammo
            | Errand::Bag
            | Errand::Weapon
            | Errand::Gear => {
                let (short, pressing) = (self.short_of(errand, ware.item), self.pressing(errand));
                // A handful of arrows is not worth the walk: enough to make a
                // quiver of what it has, or it saves up and fights with
                // something that lasts meanwhile.
                let least = match errand {
                    Errand::Ammo => short.min(self.quiver().saturating_sub(self.ammo).max(1)),
                    Errand::Weapon => short.min(WEAPONS_AT_LEAST),
                    _ => 1,
                };
                let money = if self.spends_all_on(errand) { self.gold } else { self.budget_for(errand, self.gold) };
                let ordered = errand == Errand::Gear && self.order.is_some();
                self.kind(errand, ware)
                    && !self.pack.shops.is_futile(errand, self.now)
                    && (pressing || ordered || !self.pack.shops.has_bought(errand, self.now))
                    && short > 0
                    && (pressing || short * 2 >= self.likes(errand))
                    && ware.charges * least <= money
            }
        }
    }

    fn rune_budget(&self, money: u32) -> u32 {
        let Some(here) = self.world.pos else { return 0 };
        let shops = &self.pack.shops;
        if self.runes.is_empty()
            || !self.pack.knows_its_bag(self.world)
            || self.pack.bag_full(self.world)
            || shops.has_bought(Errand::Runes, self.now)
            || shops.is_futile(Errand::Runes, self.now)
        {
            return 0;
        }
        let first = [
            Errand::Food,
            Errand::Potions,
            Errand::Mana,
            Errand::Weapon,
            Errand::Quiver,
            Errand::Ammo,
            Errand::Bag,
            Errand::Gear,
        ];
        if first.into_iter().any(|e| !self.shops_for(e, here).is_empty()) {
            return 0;
        }
        money.saturating_sub(self.saving) / 10
    }

    fn buy_runes(&self, shop: &Shop, visit: &mut Visit) -> Option<(Deed, Asked)> {
        let budget = visit.runes.map_or_else(|| self.rune_budget(shop.money), |(_, left)| left);
        let budget = budget.min(visit.allowance.unwrap_or_else(|| self.budget(shop.money)));
        if budget == 0 || self.pack.shops.is_futile(Errand::Runes, self.now) {
            return None;
        }
        for &(id, n, spare) in &self.runes {
            if visit.runes.is_some_and(|(ordered, _)| ordered == spare) {
                continue;
            }
            let offer = shop.offers.iter().find(|o| o.item_id == id && o.buy_price > 0);
            let Some(offer) = offer else { continue };
            if self.affordable(Errand::Runes, offer, budget, n) == n {
                let left = if visit.runes.is_some() { 0 } else { budget - n * offer.buy_price };
                visit.runes = Some((spare, left));
                return Some(purchase(Errand::Runes, offer, n));
            }
        }
        None
    }

    /// The next thing to do in the open shop: one sale or one purchase.
    fn next_deal(&self, shop: &Shop, todo: &[Errand], visit: &mut Visit) -> Option<(Deed, Asked)> {
        for errand in todo {
            match errand {
                Errand::Runes => return self.buy_runes(shop, visit),
                Errand::Mana if self.world.pos.is_none_or(|here| self.mana_can_wait(here)) => {}
                // Finish a refill already started, but look inside before starting another.
                Errand::Ammo if visit.ammo.is_none() && self.unseen_quiver() => {}
                Errand::Sell => {
                    let pays = |item: u16| shop.offers.iter().find(|o| o.item_id == item && o.sell_price > 0);
                    let next = shop.sellable.iter().find_map(|(item, there)| {
                        let offer = pays(*item).filter(|_| !visit.sold.contains(item))?;
                        let amount = self
                            .sells(*item, offer.sell_price)
                            .min(u32::from(*there))
                            .min(self.world.rules.things.deal);
                        (amount > 0).then_some((offer, amount))
                    });
                    if let Some((offer, amount)) = next {
                        visit.sold.push(offer.item_id);
                        let (item_id, subtype) = (offer.item_id, offer.subtype);
                        let request = Deed::ShopSell { item_id, subtype, amount: amount as u8, ignore_equipped: true };
                        return Some((request, Asked::Sale { item: item_id, amount }));
                    }
                }
                Errand::Food
                | Errand::Potions
                | Errand::Mana
                | Errand::Quiver
                | Errand::Ammo
                | Errand::Bag
                | Errand::Weapon
                | Errand::Gear
                    if !visit.tried.contains(errand) && !self.pack.shops.is_futile(*errand, self.now) =>
                {
                    let allowance = *visit.allowance.get_or_insert(self.budget(shop.money));
                    let allowance = match errand {
                        _ if self.spends_all_on(*errand) => shop.money,
                        Errand::Weapon => allowance.max(self.budget_for(*errand, shop.money)),
                        Errand::Gear if self.order.is_some() => self.budget_for(*errand, shop.money),
                        _ => allowance,
                    };
                    let ammo = visit.ammo;
                    let missing = |o: &ShopOffer| {
                        let short = self.short_of(*errand, o.item_id);
                        match (*errand, ammo) {
                            (Errand::Ammo, Some((_, left))) => short.min(left),
                            _ => short,
                        }
                    };
                    let amount = |o: &ShopOffer| self.affordable(*errand, o, allowance, missing(o));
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
                        Errand::Quiver => {
                            offers.filter(|o| self.is_quiver(o.item_id)).min_by_key(|o| (o.buy_price, o.item_id))
                        }
                        Errand::Weapon if !self.throws.is_empty() => {
                            // Keep the ordinary refill when the better pile costs or weighs too much.
                            let spare = visit.allowance.unwrap_or(0);
                            self.throws.iter().find_map(|id| {
                                offers.clone().find(|o| {
                                    o.item_id == *id
                                        && (Some(id) == self.throws.last()
                                            || (amount(o) == missing(o) && missing(o) <= spare / o.buy_price))
                                })
                            })
                        }
                        Errand::Weapon => offers.filter(|o| self.weapon == Some(o.item_id)).min_by_key(|o| o.buy_price),
                        Errand::Gear => offers.filter(|o| self.better == Some(o.item_id)).min_by_key(|o| o.buy_price),
                        Errand::Ammo => {
                            let upgrade = self
                                .defs
                                .supplies
                                .as_ref()
                                .is_some_and(|s| u32::from(self.world.stats.level) >= s.ammo_upgrade_level);
                            let same = |o: &&ShopOffer| visit.ammo.is_none_or(|(kind, _)| kind == o.item_id);
                            offers.filter(same).filter(|o| self.ammo_offer(o.item_id, o.buy_price)).min_by_key(|o| {
                                // Only pay extra if the whole refill fits this visit's allowance.
                                let attack = if upgrade && missing(o) <= allowance / o.buy_price {
                                    // Double the score to give elemental damage half weight without rounding.
                                    let score = |a: &ot_data::Arms| (2 * a.attack + a.elemental, a.attack);
                                    self.world.item_types().arms(o.item_id).map_or((0, 0), score)
                                } else {
                                    (0, 0)
                                };
                                (std::cmp::Reverse(attack), o.buy_price, o.item_id)
                            })
                        }
                        _ => offers
                            .filter_map(|o| Some((self.potion_rank(*errand, o.item_id, o.buy_price, allowance)?, o)))
                            .min_by_key(|(rank, _)| *rank)
                            .map(|(_, o)| o),
                    };
                    // One deal moves only so many: a quiver takes several.
                    if *errand == Errand::Ammo {
                        visit.ammo = offer.map(|o| (o.item_id, missing(o) - amount(o)));
                    }
                    if *errand != Errand::Ammo || visit.ammo.is_none_or(|(_, left)| left == 0) {
                        visit.tried.push(*errand);
                    }
                    if let Some(offer) = offer {
                        return Some(purchase(*errand, offer, amount(offer)));
                    }
                }
                _ => {}
            }
        }
        None
    }
}

fn purchase(errand: Errand, offer: &ShopOffer, amount: u32) -> (Deed, Asked) {
    let (item_id, subtype) = (offer.item_id, offer.subtype);
    let request =
        Deed::ShopBuy { item_id, subtype, amount: amount as u8, ignore_capacity: false, with_backpack: false };
    let cost = amount * offer.buy_price;
    (request, Asked::Purchase { errand, item: item_id, cost })
}

/// The coins the bot has on it, in gold: in the backpack and in its slots.
pub fn gold(world: &World, carried: &[ot_game::Item]) -> u32 {
    let value = |item: &ot_game::Item| {
        let each = world.rules.things.coin(&world.items().name(item.id).to_lowercase());
        each * item.count()
    };
    let worn: u32 = world.inventory.items().map(value).sum();
    worn + carried.iter().map(value).sum::<u32>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::pack::tests::{items, ARROW, BACKPACK, BOW, COIN, HAM, SHIELD, SPEAR, SWORD};
    use crate::brain::pack::{Loot, Supplies};
    use ot_game::{Item, Slot};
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
        let bag = vec!["backpack".into()];
        let supplies = Supplies {
            food: 8,
            potions: 0,
            mana_potions: 0,
            ammo: 100,
            ammo_least: 40,
            ammo_price: 12,
            ammo_upgrade_level: 25,
            area_ammo: Default::default(),
            spend: 0.6,
            bag,
        };
        let weapons = [("paladin".to_string(), vec!["spear".to_string()])].into();
        PackDefs { supplies: Some(supplies), weapons, ..PackDefs::default() }
    }

    /// A bot in the town with these things in its hand, belt and on its back, and
    /// this share of its health.
    fn bot(hand: Option<u16>, belt: Option<(u16, u8)>, back: bool, health: u32) -> World {
        let mut world = World::new(Rc::new(items()), crate::profile::rules());
        world.pos = Some(Position::new(102, 102, 7));
        world.inventory[Slot::LeftHand] = hand.map(Item::new);
        world.inventory[Slot::Belt] = belt.map(|(id, count)| Item { id, subtype: Some(count) });
        world.inventory[Slot::Back] = back.then(|| Item::new(BACKPACK));
        (world.stats.health, world.stats.max_health, world.stats.free_capacity) = (health, 100, 100_000);
        world
    }

    fn wants(world: &World) -> (Vec<Errand>, Vec<Errand>) {
        pressing(world, &town(), &Pack::default(), &defs(), &ReflexDefs::default(), 0.0)
    }

    #[test]
    fn of_two_who_answer_one_greeting_both_have_answered() {
        let mut memory = Memory::default();
        memory.npc_spoke("Cornelia", "", 10.0);
        memory.npc_spoke("Imalas", "", 10.1);
        assert_eq!([memory.npc_spoke_at("cornelia"), memory.npc_spoke_at("Imalas")], [10.0, 10.1]);
        memory.npc_spoke("Imalas", "", 100.0);
        assert_eq!(memory.npc_spoke_at("Cornelia"), f64::NEG_INFINITY, "that was long ago");
    }

    #[test]
    fn when_two_dealers_answer_it_moves_so_only_the_armour_dealer_hears() {
        use crate::brain::{tests::brain_with, Shared};
        use crate::world::tests::{creature, stand_at, world, CLUB, OLD_SHOE};
        use ot_game::Report;

        const ARMOUR: u16 = 21;
        for always_wrong in [false, true] {
            let mut town = crate::knowledge::tests::knowledge(&[
                "###########",
                "#....T....#",
                "#....N....#",
                "#.........#",
                "###########",
            ]);
            let dealer = town.places.iter_mut().find(|p| p.kind == crate::knowledge::PlaceKind::Shop).unwrap();
            dealer.name = "Smith".into();
            let smith = dealer.center;
            // North of the smith, the other dealer can hear the whole room.
            let neighbour = if always_wrong { smith.offset(0, -1) } else { smith.offset(1, 0) }.unwrap();
            let buys = |item| Ware { item, charges: 0, pays: 20 };
            // Both deal in the club.
            town.learn_wares("Smith", vec![buys(ARMOUR), buys(CLUB), buys(OLD_SHOE)]);
            town.learn_wares("Blades", vec![buys(CLUB)]);
            let plan = "[plan.main]\nsteps = [{ shop = [\"sell\"] }]\n[pack.loot]\nworth = 20";
            let mut brain = brain_with(plan, Shared { knowledge: Rc::new(town), ..Shared::default() });
            brain.in_the_game_since = Some(-100.0);
            brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
            brain.pack.shops.took_to_sell(ARMOUR, 1);
            brain.pack.shops.took_to_sell(CLUB, 1);
            let mut world = world();
            crate::brain::tests::has(&mut world, 200, 100);
            world.inventory[Slot::Back] = Some(Item::new(OLD_SHOE));
            world.inventory[Slot::LeftHand] = Some(Item::new(crate::world::tests::ROD));
            let items = vec![Item::new(ARMOUR), Item::new(CLUB)];
            world.containers.insert(0, crate::world::Container { capacity: 20, items, ..Default::default() });
            let mut here = smith.offset(0, 1).unwrap();
            let (mut greetings, mut talking, mut asked_at) = (0, false, 0.0);
            let mut last = None;
            for tick in 1..240 {
                let now = f64::from(tick) * 0.25;
                let mut events = Vec::new();
                world.begin_frame();
                stand_at(&mut world, here);
                for (id, name, pos) in [(0x8000_0001, "Smith", smith), (0x8000_0002, "Blades", neighbour)] {
                    let thing = creature(id, name, true, 0);
                    world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, now, &mut events);
                }
                world.end_frame(&mut events);
                brain.on_events(&world, &events, now);
                let mut out = Vec::new();
                brain.tick(&world, now, &mut out);
                assert!(brain.pack.shops.not_dealt.is_empty());
                if brain.pack.shops.is_shunned(smith, now) || brain.pack.shops.for_sale(ARMOUR) == 0 {
                    break;
                }
                let both = neighbour.distance(here) <= world.rules.talk.npc_hears;
                for deed in out {
                    match deed {
                        Deed::Walk(dir) => here = here.step(dir).unwrap(),
                        Deed::Say(words) if words.text() == world.rules.words.greeting => {
                            assert_eq!(both, greetings == 0 || always_wrong);
                            assert_ne!(last.replace(here), Some(here));
                            assert!(smith.distance(here) <= world.rules.talk.npc_hears);
                            greetings += 1;
                            assert!(!std::mem::replace(&mut talking, true), "it would not greet back");
                            brain.pack.shops.npc_spoke("Smith", "", now + 0.1);
                            if both {
                                brain.pack.shops.npc_spoke("Blades", "", now + 0.1);
                            }
                        }
                        Deed::Say(words) if words.text() == world.rules.words.farewell => {
                            assert!(now - asked_at >= 1.0, "it looks at the list first");
                            talking = false;
                        }
                        Deed::Say(words) if words.text() == world.rules.words.trade => {
                            assert_eq!(brain.pack.shops.balance(), None);
                            asked_at = now;
                            let mut open = |items: &[u16]| {
                                let offer = |item_id| ShopOffer {
                                    item_id,
                                    subtype: 1,
                                    name: String::new(),
                                    weight: 1,
                                    buy_price: 0,
                                    sell_price: 20,
                                };
                                let offers = items.iter().map(|item| offer(*item)).collect();
                                world.apply(Report::ShopOpen(offers), now, &mut events);
                                let goods = Report::ShopGoods { money: 0, sellable: vec![(items[0], 1)] };
                                world.apply(goods, now, &mut events);
                            };
                            open(&[ARMOUR, CLUB, OLD_SHOE]);
                            if both {
                                open(&[CLUB]);
                            }
                        }
                        Deed::ShopClose => world.apply(Report::ShopClose, now, &mut events),
                        Deed::ShopSell { item_id, .. } => {
                            assert_eq!(item_id, ARMOUR);
                            let goods = Report::ShopGoods { money: 20, sellable: Vec::new() };
                            world.apply(goods, now, &mut events);
                        }
                        _ => {}
                    }
                }
            }
            let memory = &brain.pack.shops;
            assert_eq!(greetings, if always_wrong { 1 } else { 2 });
            assert_eq!(memory.is_shunned(smith, 60.0), always_wrong);
            assert_eq!(memory.for_sale(ARMOUR), u32::from(always_wrong));
            assert_eq!(memory.for_sale(CLUB), 1);
        }
    }

    #[test]
    fn a_paladin_buys_spears_even_when_both_traders_stroll_a_step() {
        use crate::brain::{tests::brain_with, Shared};
        use crate::world::tests::{creature, stand_at, world, GROUND};
        use ot_game::{Place, Report};

        let mut town = crate::knowledge::tests::knowledge(&[
            "###########",
            "#....T....#",
            "#....N....#",
            "#.........#",
            "#.........#",
            "###########",
        ]);
        let dealer = town.places.iter_mut().find(|p| p.kind == crate::knowledge::PlaceKind::Shop).unwrap();
        dealer.name = "Smith".into();
        dealer.spots.clear();
        let counter = dealer.center;
        town.learn_wares("Smith", vec![Ware { item: SPEAR, charges: 5, pays: 0 }]);
        town.learn_wares("Cook", vec![Ware { item: HAM, charges: 8, pays: 0 }]);
        let plan = "[plan.main]\nsteps = [{ shop = [\"weapon\"] }]\n[pack.weapons]\npaladin = [\"spear\"]";
        let shared = Shared { knowledge: Rc::new(town), vocation: "paladin".into(), ..Shared::default() };
        let mut brain = brain_with(plan, shared);
        brain.in_the_game_since = Some(-100.0);
        brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
        let mut money = 33_000;
        brain.pack.shops.learn_balance(money, 0.0);
        let mut world = world();
        let mut rules = *world.rules;
        rules.talk.public = crate::profile::PROFILES.iter().find_map(|p| p.rules().talk.public);
        world.rules = Box::leak(Box::new(rules));
        let mut types = items();
        types.add(world.items().get(GROUND).unwrap().clone());
        world.set_items_for_tests(Rc::new(types));
        crate::brain::tests::has(&mut world, 200, 100);
        world.stats.free_capacity = 100_000;
        world.inventory[Slot::Back] = Some(Item::new(BACKPACK));
        world.containers.insert(0, crate::world::Container { capacity: 20, ..Default::default() });

        let mut here = counter.offset(0, 2).unwrap();
        let (mut smith, mut greetings) = (counter, Vec::new());
        for tick in 1..240 {
            let now = f64::from(tick) * 0.25;
            let cook = smith.offset(-3, 0).unwrap();
            let mut events = Vec::new();
            world.begin_frame();
            stand_at(&mut world, here);
            for (id, name, pos) in [(0x8000_0001, "Smith", smith), (0x8000_0002, "Cook", cook)] {
                let thing = creature(id, name, true, 0);
                world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, now, &mut events);
            }
            world.end_frame(&mut events);
            brain.on_events(&world, &events, now);
            let mut out = Vec::new();
            brain.tick(&world, now, &mut out);
            let hears = world.rules.talk.npc_hears;
            for deed in out {
                match deed {
                    Deed::Walk(dir) => here = here.step(dir).unwrap(),
                    Deed::Say(words) if words.text() == world.rules.words.greeting => {
                        greetings.push(here);
                        for (name, pos) in [("Smith", smith), ("Cook", cook)] {
                            if pos.distance(here) <= hears {
                                brain.pack.shops.npc_spoke(name, "", now + 0.1);
                            }
                        }
                    }
                    Deed::Say(words) if words.text() == world.rules.words.trade => {
                        for (item, pos) in [(SPEAR, smith), (HAM, cook)] {
                            if pos.distance(here) <= hears {
                                let mut shop = window(money);
                                shop.offers.retain(|offer| offer.item_id == item);
                                world.shop = Some(shop);
                            }
                        }
                        smith = counter;
                    }
                    Deed::ShopClose => world.shop = None,
                    Deed::Say(words) if words.text() == world.rules.words.farewell => {
                        // Both stroll a step while the customer walks to the next spot.
                        smith = counter.offset(1, -1).unwrap();
                    }
                    Deed::ShopBuy { item_id, amount, .. } => {
                        assert_eq!(item_id, SPEAR);
                        money -= 5 * u32::from(amount);
                        world.containers.get_mut(&0).unwrap().items.push(Item { id: item_id, subtype: Some(amount) });
                        world.apply(Report::ShopGoods { money: money.into(), sellable: vec![] }, now, &mut events);
                    }
                    Deed::MoveThing { from: Place::Held { container, index }, to: Place::Worn(slot), .. } => {
                        world.inventory[slot] =
                            Some(world.containers.get_mut(&container).unwrap().items.remove(index.into()));
                    }
                    _ => {}
                }
            }
            if world.inventory[Slot::LeftHand].is_some() {
                break;
            }
        }
        assert_eq!(world.inventory[Slot::LeftHand].map(|item| item.id), Some(SPEAR), "{greetings:?}");
        assert!(brain.shared.people.borrow_mut().take_news(60.0).is_none());
        assert_eq!(greetings, [counter.offset(0, 2).unwrap(), counter.offset(2, 2).unwrap()]);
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
        // Thirty gold buy a backpack. They would buy ten arrows too, and those
        // would be gone within a minute: arrows wait until there is money for a quiver.
        assert_eq!(wants(&bot(Some(BOW), Some((COIN, 30)), false, 100)), (vec![Errand::Bag], vec![Errand::Ammo]));
        // (A quiver of forty costs 120: six tenths of what is left after the backpack.)
        assert_eq!(wants(&bot(Some(BOW), Some((COIN, 219)), false, 100)), (vec![Errand::Bag], vec![Errand::Ammo]));
        assert_eq!(wants(&bot(Some(BOW), Some((COIN, 220)), false, 100)), (vec![Errand::Bag, Errand::Ammo], vec![]));
        // With arrows in the belt and a backpack, there is nothing to run for.
        let fine = bot(Some(BOW), Some((ARROW, 40)), true, 100);
        assert_eq!(Pack::default().kit(&fine, &town()).armed, Armed::Ready);
        assert_eq!(wants(&fine), (vec![], vec![]));
        assert_eq!(Pack::default().kit(&bot(Some(SWORD), None, true, 100), &town()).armed, Armed::Ready);
        assert_eq!(Pack::default().kit(&bot(None, None, true, 100), &town()).armed, Armed::Not);
    }

    /// A paladin with this in its hand, this many coins in its belt and these
    /// things in its open backpack; and what it wishes for at a shop.
    fn paladin(hand: u16, coins: u8, carried: &[(u16, u8)]) -> (World, Pack) {
        let mut world = bot(Some(hand), Some((COIN, coins)), true, 100);
        let items = carried.iter().map(|(id, count)| Item { id: *id, subtype: Some(*count) }).collect();
        world.containers.insert(0, crate::world::Container { capacity: 20, items, ..Default::default() });
        (world, Pack::of("paladin").with_open_bag(0))
    }

    /// The window of the town's shop, as the server shows it to a bot with this much money.
    fn window(money: u32) -> Shop {
        Shop { offers: vec![offer(ARROW, 3), offer(HAM, 8), offer(SPEAR, 5)], money, sellable: Vec::new(), updates: 1 }
    }

    fn a_visit() -> Visit {
        Visit {
            npc: "Rashid".into(),
            shop: Position::new(103, 103, 7),
            approach: Approach::default(),
            stage: Stage::Deal,
            since: 0.0,
            next_at: 0.0,
            greetings: 1,
            deals: 0,
            sold: Vec::new(),
            tried: Vec::new(),
            ammo: None,
            runes: None,
            allowance: None,
            pending: None,
            done: false,
        }
    }

    /// What the bot buys in one visit with this list of errands: (item, how many), deal by deal.
    fn buys(world: &mut World, pack: &Pack, money: u32, todo: &[Errand]) -> Vec<(u16, u32)> {
        deals(world, pack, window(money), todo, (&town(), &defs(), &ReflexDefs::default()))
    }

    fn deals(
        world: &mut World,
        pack: &Pack,
        mut shop: Shop,
        todo: &[Errand],
        (town, defs, reflexes): (&Knowledge, &PackDefs, &ReflexDefs),
    ) -> Vec<(u16, u32)> {
        let (mut visit, mut bought) = (a_visit(), Vec::new());
        for _ in 0..DEALS_A_VISIT {
            let wishes = Wishes::new(world, town, pack, defs, reflexes, 0.0);
            let Some((Deed::ShopBuy { item_id, amount, .. }, Asked::Purchase { cost, .. })) =
                wishes.next_deal(&shop, todo, &mut visit)
            else {
                break;
            };
            // The server takes the money and puts the things into the backpack.
            shop.money -= cost;
            visit.allowance = visit.allowance.map(|left| left.saturating_sub(cost));
            world.containers.get_mut(&0).unwrap().items.push(Item { id: item_id, subtype: Some(amount) });
            bought.push((item_id, u32::from(amount)));
        }
        bought
    }

    fn behavior() -> crate::brain::data::Behavior {
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        crate::brain::data::Behavior::load(&files, &[], crate::profile::rules()).unwrap()
    }

    fn offer(item_id: u16, buy_price: u32) -> ShopOffer {
        ShopOffer { item_id, subtype: 1, name: String::new(), weight: 1, buy_price, sell_price: 0 }
    }

    fn rune_shop() -> (Knowledge, Shop) {
        let mut town = town();
        let mut shop = window(10_000);
        shop.offers.clear();
        let mut wares = Vec::new();
        for (id, name, level, magic_level, price) in [
            (11, "sudden death rune", 45, 15, 100),
            (12, "holy missile rune", 27, 4, 10),
            (13, "fireball rune", 27, 4, 20),
            (14, "heavy magic missile rune", 25, 3, 10),
        ] {
            town.runes.push(ot_data::Spell {
                rune_id: id,
                name: name.into(),
                level,
                magic_level,
                ..Default::default()
            });
            shop.offers.push(offer(id, price));
            wares.push(Ware { item: id, charges: price, pays: 0 });
        }
        town.learn_wares("Rashid", wares);
        (town, shop)
    }

    #[test]
    fn buys_one_kind_plus_a_spare_with_a_tenth_of_what_is_left() {
        let behavior = behavior();
        let (town, shop) = rune_shop();
        let buy = |vocation: &str, level, magic_level, money, old: &[(u16, u8)]| {
            let (mut world, _) = paladin(SWORD, 0, old);
            world.stats.level = level;
            world.stats.magic_level = magic_level;
            let mut pack = Pack::of(vocation).with_open_bag(0);
            pack.shops.fare_home = 100;
            let mut shop = shop.clone();
            shop.money = money;
            deals(&mut world, &pack, shop, &[Errand::Runes], (&town, &behavior.pack, &behavior.reflexes))
        };
        assert!(buy("knight", 80, 20, 10_000, &[]).is_empty());
        assert!(buy("druid", 24, 20, 10_000, &[]).is_empty());
        assert!(buy("paladin", 40, 3, 10_000, &[]).is_empty());
        assert!(buy("druid", 40, 4, 3099, &[]).is_empty());
        assert_eq!(buy("paladin", 27, 4, 2100, &[]), [(12, 20)]);
        assert_eq!(buy("sorcerer", 25, 4, 10_000, &[]), [(14, 30)]);
        assert_eq!(buy("druid", 40, 4, 3100, &[]), [(14, 30)]);
        assert_eq!(buy("druid", 45, 14, 9100, &[]), [(13, 20)]);
        assert_eq!(buy("druid", 45, 15, 9100, &[]), [(11, 5), (13, 20)]);
        assert_eq!(buy("druid", 45, 15, 8100, &[]), [(11, 5), (14, 30)]);
        assert_eq!(buy("druid", 40, 4, 2100, &[(13, 10)]), [(13, 10)]);
        assert!(buy("druid", 40, 4, 9100, &[(13, 11)]).is_empty());
        // A rest of a kind that costs too much today does not keep it from another.
        assert_eq!(buy("druid", 40, 4, 3100, &[(13, 1)]), [(14, 30)]);
    }

    #[test]
    fn leaves_the_money_for_food_even_when_the_rune_shop_is_open() {
        let behavior = behavior();
        let (mut town, shop) = rune_shop();
        let (mut world, mut pack) = paladin(SWORD, 0, &[]);
        world.stats.level = 40;
        world.stats.magic_level = 4;
        pack.shops.learn_balance(shop.money, 0.0);
        town.learn_wares("Rashid", vec![Ware { item: HAM, charges: 8, pays: 0 }]);
        let wishes = Wishes::new(&world, &town, &pack, &behavior.pack, &behavior.reflexes, 0.0);
        assert!(wishes.next_deal(&shop, &[Errand::Runes], &mut a_visit()).is_none());
    }

    #[test]
    fn counts_worn_runes_keeps_them_and_never_reorders_an_unseen_delivery() {
        let behavior = behavior();
        let (town, shop) = rune_shop();
        let (mut world, mut pack) = paladin(SWORD, 0, &[(12, 6)]);
        world.stats.level = 40;
        world.stats.magic_level = 4;
        world.inventory[Slot::Belt] = Some(Item { id: 12, subtype: Some(4) });
        let mut types = items();
        types.set_name(12, "holy missile rune");
        world.set_items_for_tests(Rc::new(types));
        pack.shops.took_to_sell(12, 6);
        pack.shops.learn_balance(shop.money, 0.0);
        let mut visit = a_visit();
        let wishes = Wishes::new(&world, &town, &pack, &behavior.pack, &behavior.reflexes, 0.0);
        assert_eq!(wishes.sells(12, 20), 0);
        assert!(!worth_a_visit(&world, &town, &pack, &behavior.pack, &behavior.reflexes, 0.0));
        assert_eq!(wishes.shops_for(Errand::Runes, world.pos.unwrap()).len(), 1);
        let todo = [Errand::Runes];
        let (order, _) = wishes.next_deal(&shop, &todo, &mut visit).unwrap();
        assert!(matches!(order, Deed::ShopBuy { item_id: 12, amount: 10, .. }));
        assert!(wishes.next_deal(&shop, &todo, &mut visit).is_none());
        pack.shops.bought.push((Errand::Runes, BOUGHT_SECONDS));
        let next = Wishes::new(&world, &town, &pack, &behavior.pack, &behavior.reflexes, 1.0);
        assert!(next.next_deal(&shop, &todo, &mut a_visit()).is_none());
    }

    #[test]
    fn it_counts_only_bottles_as_good_as_the_ones_it_can_buy() {
        use crate::brain::pack::tests::WAND;
        let behavior = behavior();
        let mut types = items();
        let mut shop = window(5000);
        let bottles = [
            (11, "health potion", 50),
            (12, "strong health potion", 100),
            (13, "great health potion", 200),
            (14, "great spirit potion", 200),
            (15, "mana potion", 50),
            (16, "strong mana potion", 100),
            (17, "great mana potion", 200),
            (18, "small health potion", 20),
        ];
        for (id, name, price) in bottles {
            types.set_name(id, name);
            shop.offers.push(offer(id, price));
        }
        let buy = |vocation: &str, level, errand, money, old: &[(u16, u8)]| {
            let mage = matches!(vocation, "druid" | "sorcerer");
            let (mut world, _) = paladin(if mage { WAND } else { SWORD }, 0, old);
            world.inventory[Slot::Belt] = Some(Item { id: HAM, subtype: Some(8) });
            world.set_items_for_tests(Rc::new(types.clone()));
            world.stats.level = level;
            let pack = Pack::of(vocation).with_open_bag(0);
            let mut shop = shop.clone();
            shop.money = money;
            deals(&mut world, &pack, shop, &[errand], (&town(), &behavior.pack, &behavior.reflexes))
        };
        for (i, level) in [49, 50, 79, 80].into_iter().enumerate() {
            for (vocation, great) in [("knight", 13), ("paladin", 14)] {
                assert_eq!(buy(vocation, level, Errand::Potions, 5000, &[]), [([11, 12, 12, great][i], 5)]);
                assert!(buy(vocation, level, Errand::Mana, 5000, &[]).is_empty());
            }
            for vocation in ["druid", "sorcerer"] {
                assert_eq!(buy(vocation, level, Errand::Mana, 5000, &[]), [([15, 16, 16, 17][i], 10)]);
                assert_eq!(buy(vocation, level, Errand::Potions, 5000, &[(12, 3)]), [(11, 5)]);
            }
        }
        // 600 buys a full supply of strong potions, but not of great ones.
        assert_eq!(buy("knight", 80, Errand::Potions, 1000, &[(11, 1), (12, 1)]), [(12, 4)]);
        assert_eq!(buy("druid", 80, Errand::Mana, 1000, &[(15, 2), (16, 2)]), [(15, 6)]);
        assert_eq!(buy("paladin", 80, Errand::Potions, 5000, &[(11, 5)]), [(14, 5)]);
        assert_eq!(buy("druid", 75, Errand::Potions, 5000, &[(18, 5)]), [(11, 5)]);
        assert_eq!(buy("druid", 75, Errand::Mana, 5000, &[(15, 10)]), [(16, 10)]);
        assert!(buy("druid", 75, Errand::Mana, 5000, &[(15, 10), (16, 10)]).is_empty());
    }

    #[test]
    fn an_armed_paladin_refills_with_royal_spears_when_it_can() {
        let behavior = behavior();
        let mut types = items();
        let royal = 11;
        types.add(ot_data::ItemType { id: royal, ..types.get(SPEAR).unwrap().clone() });
        types.set_name(royal, "royal spear");
        let arms = types.arms(SPEAR).unwrap().clone();
        types.set_arms(royal, ot_data::Arms { level: 25, attack: 35, ..arms });
        let mut town = town();
        town.learn_wares(
            "Rashid",
            vec![Ware { item: SPEAR, charges: 5, pays: 0 }, Ware { item: royal, charges: 15, pays: 0 }],
        );
        let buy = |level, money, capacity, sold, bag: &[(u16, u8)]| {
            let (mut world, pack) = paladin(SPEAR, 0, bag);
            world.inventory[Slot::LeftHand] = Some(Item { id: SPEAR, subtype: Some(4) });
            world.set_items_for_tests(Rc::new(types.clone()));
            (world.stats.level, world.stats.free_capacity) = (level, capacity);
            let mut shop = window(money);
            if sold {
                shop.offers.push(ShopOffer { weight: 2500, ..offer(royal, 15) });
            }
            deals(&mut world, &pack, shop, &[Errand::Weapon], (&town, &behavior.pack, &behavior.reflexes))
        };
        assert_eq!(buy(24, 500, 30000, true, &[]), [(SPEAR, 8)]);
        assert_eq!(buy(25, 500, 30000, true, &[]), [(royal, 8)]);
        assert_eq!(buy(25, 500, 30000, true, &[(royal, 2)]), [(royal, 6)]);
        assert_eq!(buy(25, 500, 30000, false, &[]), [(SPEAR, 8)]);
        assert_eq!(buy(25, 100, 30000, true, &[]), [(SPEAR, 8)]);
        assert_eq!(buy(25, 500, 10000, true, &[]), [(SPEAR, 8)]);
    }

    #[test]
    fn the_best_safe_shots_for_the_bow_level_and_refill_budget() {
        let behavior = behavior();
        let mut types = items();
        let mut shop = window(5000);
        for (id, name, kind, attack, level, price) in [
            (11, "sniper arrow", "arrow", 28, 20, 5),
            (12, "onyx arrow", "arrow", 38, 40, 7),
            (13, "drill bolt", "bolt", 56, 70, 12),
            (14, "burst arrow", "arrow", 80, 0, 1),
            (15, "diamond arrow", "arrow", 90, 0, 2),
            (16, "firestorm arrow", "arrow", 100, 0, 1),
            (17, "dear arrow", "arrow", 50, 40, 13),
        ] {
            types.set_name(id, name);
            let arms = types.arms(ARROW).unwrap().clone();
            types.set_arms(id, ot_data::Arms { level, attack, ammo: Some(kind.into()), ..arms });
            shop.offers.push(offer(id, price));
        }
        let arrow = types.arms(ARROW).unwrap().clone();
        types.set_name(18, "flash arrow");
        types.set_arms(18, ot_data::Arms { level: 20, attack: 14, elemental: 14, ..arrow });
        shop.offers.push(offer(18, 4));
        let buy = |level, money, kind: &str| {
            let mut types = types.clone();
            let bow = types.arms(BOW).unwrap().clone();
            types.set_arms(BOW, ot_data::Arms { ammo: Some(kind.into()), ..bow });
            let (mut world, mut pack) = paladin(BOW, 0, &[(SPEAR, 12)]);
            pack.set_supplies(&behavior.pack);
            world.set_items_for_tests(Rc::new(types));
            world.stats.level = level;
            let mut shop = shop.clone();
            shop.money = money;
            deals(&mut world, &pack, shop, &[Errand::Ammo], (&town(), &behavior.pack, &behavior.reflexes))
        };
        assert_eq!(buy(24, 7000, "arrow"), [(ARROW, 100); 3]);
        assert_eq!(buy(25, 7000, "arrow"), [(11, 100); 3], "sniper beats the cheaper flash arrow");
        assert_eq!(buy(39, 7000, "arrow"), [(11, 100); 3]);
        assert_eq!(buy(40, 7000, "arrow"), [(12, 100); 3]);
        assert_eq!(buy(70, 3000, "arrow"), [(11, 100); 3]);
        assert_eq!(buy(70, 1500, "arrow"), [(ARROW, 100); 3]);
        assert_eq!(buy(70, 7000, "bolt"), [(13, 100); 3]);
    }

    #[test]
    fn mana_potions_wait_for_food_and_for_what_heals() {
        use crate::brain::reflexes::Heal;
        use crate::world::tests::{stand_at, world, OLD_SHOE, ROD};
        let id = |name: &str| world().item_types().id_of(name).unwrap();
        let (ham, heals, mana) = (3582, id("health potion"), id("mana potion"));
        let mut defs = defs();
        let supplies = defs.supplies.as_mut().unwrap();
        (supplies.potions, supplies.mana_potions) = (5, 10);
        let (potions, mana_potions) = (vec!["health potion".into()], vec!["mana potion".into()]);
        let reflexes = ReflexDefs { heal: Some(Heal { below: 0.6, potions, mana_potions }), ..ReflexDefs::default() };
        // Whether a mage with 150 gold in the bank walks to a shop with ham and mana potions for
        // the potions, and what it buys there. The one next door may have what heals.
        let buys = |food: u8, has: u8, next_door: bool| {
            let mut town = town();
            let sells = |item, charges| Ware { item, charges, pays: 0 };
            town.learn_foods(&[ot_data::foods::Food { item: ham, filling: 30 }]);
            town.learn_wares("Rashid", vec![sells(ham, 8), sells(mana, 56)]);
            if next_door {
                let mut place = town.places.iter().find(|place| place.name == "Rashid").unwrap().clone();
                (place.name, place.center.x) = ("Naji".into(), place.center.x + 1);
                town.places.push(place);
                town.learn_wares("Naji", vec![sells(heals, 50)]);
            }
            let mut world = world();
            stand_at(&mut world, Position::new(102, 102, 7));
            world.stats.free_capacity = 100_000;
            world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
            world.inventory[Slot::Back] = Some(Item::new(OLD_SHOE));
            let items = [(ham, food), (heals, has)].into_iter().filter(|(_, count)| *count > 0);
            let items = items.map(|(id, count)| Item { id, subtype: Some(count) }).collect();
            world.containers.insert(0, crate::world::Container { capacity: 20, items, ..Default::default() });
            let mut pack = Pack::of("druid").with_open_bag(0);
            pack.shops.learn_balance(150, 0.0);
            let offers = [(ham, 8), (mana, 56)].map(|(item_id, buy_price)| ShopOffer {
                item_id,
                subtype: 1,
                name: String::new(),
                weight: 1,
                buy_price,
                sell_price: 0,
            });
            let shop = Shop { offers: offers.into(), money: 150, sellable: Vec::new(), updates: 1 };
            let todo = [Errand::Food, Errand::Potions, Errand::Mana];
            let here = world.pos.unwrap();
            let shops = Wishes::new(&world, &town, &pack, &defs, &reflexes, 0.0).shops_for(Errand::Mana, here).len();
            (shops, deals(&mut world, &pack, shop, &todo, (&town, &defs, &reflexes)))
        };
        assert_eq!(buys(4, 0, true), (0, vec![(ham, 4)]), "the rest is for next door");
        assert_eq!(buys(8, 0, true), (0, vec![]));
        assert_eq!(buys(8, 5, true), (1, vec![(mana, 1)]));
        assert_eq!(buys(4, 0, false), (0, vec![(ham, 4), (mana, 1)]), "nobody has what heals");
    }

    #[test]
    fn a_thing_that_is_not_on_the_shops_list_is_no_reason_to_go_back() {
        let (town, defs, reflexes) = (town(), defs(), ReflexDefs::default());
        let (world, mut pack) = paladin(BOW, 50, &[]);
        let here = world.pos.unwrap();
        let shops = |pack: &Pack, errand| {
            let shops = Wishes::new(&world, &town, pack, &defs, &reflexes, 0.0).shops_for(errand, here);
            shops.into_iter().map(|place| place.center).collect::<Vec<_>>()
        };
        let there = shops(&pack, Errand::Food);
        assert_eq!((there.len(), shops(&pack, Errand::Weapon).len()), (1, 1));
        // Its window has no ham today, whatever the bot had heard.
        let mut shop = window(50);
        shop.offers.retain(|offer| offer.item_id != HAM);
        pack.shops.learn_the_list(there[0], town.wares("Rashid"), &shop);
        assert_eq!((shops(&pack, Errand::Food).len(), shops(&pack, Errand::Weapon).len()), (0, 1));
        // And once it has some again, that is learned too.
        pack.shops.learn_the_list(there[0], town.wares("Rashid"), &window(50));
        assert_eq!(shops(&pack, Errand::Food).len(), 1);
    }

    #[test]
    fn the_counter_leaves_an_unmarked_spare_sword_and_gift_alone() {
        const GIFT: u16 = 51;
        let mut town = crate::knowledge::tests::knowledge(&["###L###", "#..T..#", "#.....#", "#..N..#", "#######"]);
        let (mut world, mut pack) = paladin(BOW, 50, &[(ARROW, 30), (SWORD, 1), (GIFT, 1)]);
        world.rules = Box::leak(Box::new(ot_game::Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
        let mut types = items();
        types.add(ot_data::ItemType { id: GIFT, ..Default::default() });
        let mut shop = window(50);
        let mut wares = Vec::new();
        for id in [SWORD, GIFT] {
            types.get_mut(id).unwrap().weight = 100;
            town.values.insert(id, crate::value::Value { equipment: id == SWORD, effort: 50.0 });
            wares.push(Ware { item: id, charges: 0, pays: 1000 });
            shop.offers.push(ShopOffer { sell_price: 1000, ..offer(id, 0) });
            shop.sellable.push((id, 1));
        }
        world.set_items_for_tests(Rc::new(types));
        town.learn_wares("Rashid", wares);
        let defs = behavior().pack;
        pack.set_supplies(&defs);
        let wants = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 2.0);
        assert!(wants.next_deal(&shop, &[Errand::Sell], &mut a_visit()).is_none());
    }

    #[test]
    fn a_taken_booth_does_not_send_the_collection_to_the_shop() {
        use crate::brain::{tests::brain_with, Shared};
        use crate::world::tests::{stand_at, world, NUGGET};
        let mut town = crate::knowledge::tests::knowledge(&["###L###", "#..T..#", "#.....#", "#..N..#", "#######"]);
        town.values.insert(NUGGET, crate::value::Value { equipment: false, effort: 50.0 });
        town.learn_wares("Rashid", vec![Ware { item: NUGGET, charges: 0, pays: 20 }]);
        let mut world = world();
        stand_at(&mut world, Position::new(102, 102, 7));
        world.rules = Box::leak(Box::new(ot_game::Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
        let mut types = world.items().clone();
        types.get_mut(NUGGET).unwrap().weight = 100;
        world.set_items_for_tests(Rc::new(types));
        world
            .containers
            .insert(0, crate::world::Container { capacity: 20, items: vec![Item::new(NUGGET)], ..Default::default() });
        let shared = Shared { knowledge: Rc::new(town), ..Default::default() };
        shared.claims.borrow_mut().claim(Position::new(103, 101, 7), 8, std::time::Duration::from_secs(60));
        let mut brain = brain_with(
            r#"[pack.loot]
effort = 30
worth = 20
[plan.main]
steps = [{ depot = "store" }, { shop = ["sell"] }, { wait = 100 }]"#,
            shared,
        );
        brain.pack.bag = Some(0);
        brain.pack.shops.learn_balance(5000, 0.0);
        brain.pack.shops.took_to_sell(NUGGET, 1);
        for step in 1..=30 {
            brain.tick(&world, f64::from(step) / 10.0, &mut Vec::new());
        }
        assert!(brain.pack.depot.retry.is_some());
        assert_eq!(brain.pack.shops.for_sale(NUGGET), 1);
        let wants = Wishes::new(
            &world,
            &brain.shared.knowledge,
            &brain.pack,
            &brain.behavior.pack,
            &ReflexDefs::default(),
            3.0,
        );
        assert_eq!(wants.sells(NUGGET, 20), 0);
    }

    #[test]
    fn only_the_surplus_is_for_sale_unless_the_offer_matters_more_than_the_find() {
        use crate::value::Value;
        const SCALE: u16 = 51;
        const HELM: u16 = 52;
        let mut town = crate::knowledge::tests::knowledge(&["###L###", "#..T..#", "#.....#", "#..N..#", "#######"]);
        let (mut world, mut pack) = paladin(SWORD, 50, &[(SCALE, 8), (HELM, 1), (HELM, 1)]);
        world.rules = Box::leak(Box::new(ot_game::Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
        let mut items = items();
        for id in [SCALE, HELM] {
            items.add(ot_data::ItemType { id, weight: 100, ..Default::default() });
            town.values.insert(id, Value { equipment: id == HELM, effort: 50.0 });
        }
        world.set_items_for_tests(Rc::new(items));
        town.learn_wares("Rashid", vec![Ware { item: SCALE, charges: 0, pays: 20 }]);
        let defs = behavior().pack;
        let loot = defs.loot.as_ref().unwrap();
        pack.set_supplies(&defs);
        pack.depot.contents = Some(crate::memory::Depot { seen: 1, items: vec![(SCALE, 20)] });
        pack.shops.learn_balance(7950, 1.0);
        pack.count_sales(loot, &world, &town);
        assert_eq!(pack.shops.for_sale(SCALE), 8);
        assert_eq!(pack.collection(loot, &world, &town), [(0, 5), (1, 1)]);
        pack.depot.contents.as_mut().unwrap().items.push((HELM, 1));
        assert_eq!(pack.collection(loot, &world, &town), [(0, 5)]);
        let mut shop = window(50);
        shop.offers.push(ShopOffer { sell_price: 20, ..offer(SCALE, 0) });
        shop.sellable = vec![(SCALE, 8)];
        let sale = |pack: &Pack| {
            let wants = Wishes::new(&world, &town, pack, &defs, &ReflexDefs::default(), 2.0);
            let Some((Deed::ShopSell { amount, .. }, _)) = wants.next_deal(&shop, &[Errand::Sell], &mut a_visit())
            else {
                return 0;
            };
            amount
        };
        assert_eq!(sale(&pack), 3);
        pack.shops.learn_balance(7949, 2.0);
        assert_eq!(sale(&pack), 8);
    }

    #[test]
    fn only_a_buyer_who_pays_enough_gets_the_find() {
        const FIND: u16 = 51;
        let mut town = crate::knowledge::tests::knowledge(&["###L###", "#..T..#", "#.....#", "#..N..#", "#######"]);
        let (mut world, mut pack) = paladin(SWORD, 50, &[(FIND, 1)]);
        world.rules = Box::leak(Box::new(ot_game::Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
        let mut types = items();
        types.add(ot_data::ItemType { id: FIND, weight: 100, ..Default::default() });
        world.set_items_for_tests(Rc::new(types));
        town.values.insert(FIND, crate::value::Value { equipment: false, effort: 50.0 });
        let bid = |pays| Ware { item: FIND, charges: 0, pays };
        let defs = behavior().pack;
        pack.set_supplies(&defs);
        pack.shops.learn_balance(4950, 0.0);
        pack.shops.took_to_sell(FIND, 1);
        // Whether the box is full or not, and also when the best buyer pays little.
        for (entries, best, least) in [(0, 200, 100), (30, 200, 100), (30, 20, 10)] {
            town.learn_wares("Rashid", vec![bid(best)]);
            pack.depot.contents = Some(crate::memory::Depot { seen: 1, items: vec![(88, 1); entries] });
            let wants = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 2.0);
            for price in [5, 9, 10, 20, 99, 100, 200] {
                let sells = price >= least;
                assert_eq!(wants.served_by(Errand::Sell, &bid(price)), sells, "{entries} entries, price {price}");
                let mut shop = window(5000);
                shop.offers.push(ShopOffer { sell_price: price, ..offer(FIND, 0) });
                shop.sellable.push((FIND, 1));
                assert_eq!(wants.next_deal(&shop, &[Errand::Sell], &mut a_visit()).is_some(), sells);
            }
        }
        // It had heard of 200, and sees 80 at the counter: then that is what the find brings.
        town.learn_wares("Rashid", vec![bid(200)]);
        let there = town.places.iter().find(|p| p.name == "Rashid").unwrap().center;
        let mut shop = window(5000);
        shop.offers.push(ShopOffer { sell_price: 80, ..offer(FIND, 0) });
        shop.sellable.push((FIND, 1));
        for learned in [false, true] {
            let wants = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 2.0);
            assert_eq!(wants.next_deal(&shop, &[Errand::Sell], &mut a_visit()).is_some(), learned);
            pack.shops.learn_the_list(there, town.wares("Rashid"), &shop);
        }
        // While it shuns the best buyer, the next one will do.
        let mut other = town.places.iter().find(|p| p.name == "Rashid").unwrap().clone();
        (other.name, other.center.x) = ("Next door".into(), other.center.x + 1);
        town.learn_wares(&other.name, vec![bid(60)]);
        town.places.push(other);
        pack.shops.pays_less.clear();
        for shunned in [false, true] {
            if shunned {
                pack.shops.shunned.push((there, SHUN_SECONDS));
            }
            let wants = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 2.0);
            assert_eq!(wants.shops_for(Errand::Sell, world.pos.unwrap()).len(), 1);
            assert_eq!(wants.served_by(Errand::Sell, &bid(60)), shunned);
        }
        pack.shops.shunned.clear();
        town.places.pop();
        // More than it had heard is welcome, and it still sets out for what it had heard.
        town.learn_wares("Rashid", vec![bid(60)]);
        shop.offers.last_mut().unwrap().sell_price = 200;
        pack.shops.learn_the_list(there, town.wares("Rashid"), &shop);
        let wants = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 2.0);
        assert_eq!(wants.shops_for(Errand::Sell, world.pos.unwrap()).len(), 1);
        assert!(wants.next_deal(&shop, &[Errand::Sell], &mut a_visit()).is_some());
    }

    #[test]
    fn loot_still_has_a_buyer_at_a_shunned_shop_but_not_one_that_refused_it() {
        let mut town = town();
        let (world, mut pack) = paladin(SWORD, 0, &[]);
        let here = world.pos.unwrap();
        let mut shop = town.places_of(crate::knowledge::PlaceKind::Shop, here)[0].clone();
        let mut wares = town.wares(&shop.name).to_vec();
        wares.push(Ware { item: BOW, charges: 0, pays: 20 });
        town.learn_wares(&shop.name, wares.clone());
        let loot = Loot { take: vec![], free_ounces: 0, food: 0, worth: Some(20), keep: vec![] };
        let takes = |pack: &Pack, town: &Knowledge| pack.to_sell(&loot, &world, town, here, BOW);
        pack.shops.shunned.push((shop.center, SHUN_SECONDS));
        assert!(takes(&pack, &town));
        let list = window(0);
        assert!(!wrong_window(&wares, &list));
        assert!(!wrong_window(&[], &list));
        pack.shops.learn_the_list(shop.center, &wares, &list);
        assert!(!takes(&pack, &town));
        shop.name = "Next door".into();
        shop.center.x += 1;
        town.learn_wares(&shop.name, wares);
        town.places.push(shop);
        assert!(takes(&pack, &town));
    }

    #[test]
    fn a_buyer_is_no_reason_to_sell_what_the_bot_needs() {
        use ot_data::items::{Gear, ItemGroup, WornOn};
        const ARMOUR: u16 = 21;
        let mut town = town();
        let keep = [BOW, ARROW, SPEAR, COIN, BACKPACK, HAM, ARMOUR];
        let all = [SWORD, BOW, ARROW, SPEAR, COIN, BACKPACK, HAM, ARMOUR];
        let wares = all.map(|item| Ware { item, charges: 0, pays: 20 });
        town.learn_wares(&a_visit().npc, wares.into());
        let carried = all.map(|item| (item, 1));
        let (mut world, pack) = paladin(SWORD, 0, &carried);
        world.inventory[Slot::Belt] = None;
        world.inventory[Slot::Back] = Some(Item::new(22));
        let mut types = items();
        types.get_mut(BACKPACK).unwrap().group = ItemGroup::Container;
        let gear = Gear { on: WornOn::Body, worth: 2, line: String::new(), level: 0, vocations: vec![] };
        types.set_gear(ARMOUR, gear);
        world.set_items_for_tests(Rc::new(types));
        let loot = Loot { take: vec![], free_ounces: 0, food: 0, worth: Some(20), keep: vec![] };
        pack.count_sales(&loot, &world, &town);
        for item in keep {
            assert_eq!(pack.shops.for_sale(item), 0, "item {item}");
        }
        assert_eq!(pack.shops.for_sale(SWORD), 1, "it holds one like it");

        // Out of arrows it throws spears, and the bow waits in the backpack; so does the
        // shield while both hands are full.
        let (mut world, pack) = paladin(SPEAR, 0, &[(BOW, 1), (SHIELD, 1), (SHIELD, 1)]);
        world.inventory[Slot::Belt] = None;
        world.inventory[Slot::Back] = Some(Item::new(22));
        town.learn_wares(&a_visit().npc, [BOW, SHIELD].map(|item| Ware { item, charges: 0, pays: 20 }).into());
        pack.count_sales(&loot, &world, &town);
        assert_eq!([BOW, SHIELD].map(|item| pack.shops.for_sale(item)), [0, 1]);
    }

    #[test]
    fn a_shop_it_cannot_get_to_is_left_out_only_when_there_is_another() {
        let (mut town, defs, reflexes) = (town(), defs(), ReflexDefs::default());
        let (world, mut pack) = paladin(BOW, 50, &[]);
        let (here, rashid) = (world.pos.unwrap(), Position::new(103, 103, 7));
        let food = |town: &Knowledge, pack: &Pack, now: f64| {
            let shops = Wishes::new(&world, town, pack, &defs, &reflexes, now).shops_for(Errand::Food, here);
            shops.into_iter().map(|place| place.center).collect::<Vec<_>>()
        };
        assert_eq!(food(&town, &pack, 1.0), [rashid]);
        shuns(&world, &town, &mut pack, (&defs, &reflexes), (rashid, Errand::Food), 600.0, 1.0);
        assert_eq!(food(&town, &pack, 2.0), [rashid], "the only one there is");
        // Two more, right beside him.
        for (name, x) in [("Naji", 102), ("Esrik", 104)] {
            let mut place = town.places.iter().find(|place| place.center == rashid).unwrap().clone();
            (place.name, place.center.x) = (name.into(), x);
            town.places.push(place);
            town.learn_wares(name, vec![Ware { item: HAM, charges: 8, pays: 0 }]);
        }
        for _ in 0..3 {
            shuns(&world, &town, &mut pack, (&defs, &reflexes), (rashid, Errand::Food), 600.0, 3.0);
        }
        let left = food(&town, &pack, 4.0);
        assert!(left.len() == 2 && !left.contains(&rashid), "{left:?}");
        assert_eq!(pack.shops.shunned.len(), 1, "once is enough");
        assert_eq!(food(&town, &pack, 700.0).len(), 3);
    }

    #[test]
    fn a_poor_archer_fights_with_spears_and_saves_for_a_quiver_worth_a_trip() {
        let rounds = [Errand::Food, Errand::Weapon, Errand::Ammo];
        let wishes_for = |world: &World, pack: &Pack, errand: Errand, ware: Ware| {
            Wishes::new(world, &town(), pack, &defs(), &ReflexDefs::default(), 0.0).served_by(errand, &ware)
        };
        let (arrows, spears) = (Ware { item: ARROW, charges: 3, pays: 0 }, Ware { item: SPEAR, charges: 5, pays: 0 });
        // Spears in hand, the bow in the backpack, 60 gold: no walk for arrows
        // (a quiver of forty costs 120, and six tenths of its money are 36).
        let (mut world, pack) = paladin(SPEAR, 60, &[(BOW, 1), (HAM, 8)]);
        world.inventory[Slot::LeftHand] = Some(Item { id: SPEAR, subtype: Some(12) });
        assert_eq!(pack.kit(&world, &town()).armed, Armed::Ready);
        assert!(!wishes_for(&world, &pack, Errand::Ammo, arrows));
        assert!(!wishes_for(&world, &pack, Errand::Weapon, spears), "it has its dozen");
        assert_eq!(buys(&mut world, &pack, 60, &rounds), [], "nothing: it saves");
        // Down to five spears: a few more of those, and still no arrows.
        world.inventory[Slot::LeftHand] = Some(Item { id: SPEAR, subtype: Some(5) });
        assert!(wishes_for(&world, &pack, Errand::Weapon, spears));
        assert_eq!(buys(&mut world, &pack, 60, &rounds), [(SPEAR, 7)]);
        // Far from home it keeps the fare, but not before it has a few spears.
        let (mut world, mut pack) = paladin(SPEAR, 60, &[(BOW, 1), (HAM, 8)]);
        pack.shops.fare_home = 170;
        world.inventory[Slot::LeftHand] = Some(Item { id: SPEAR, subtype: Some(5) });
        assert!(!wishes_for(&world, &pack, Errand::Weapon, spears));
        world.inventory[Slot::LeftHand] = Some(Item { id: SPEAR, subtype: Some(1) });
        assert!(wishes_for(&world, &pack, Errand::Weapon, spears));
        assert!(!buys(&mut world, &pack, 60, &[Errand::Weapon]).is_empty());
        // With 200 gold it can pay for a quiver: forty arrows for 120, no more
        // than its budget allows, and it goes for them.
        let (mut world, pack) = paladin(SPEAR, 200, &[(BOW, 1), (HAM, 8)]);
        world.inventory[Slot::LeftHand] = Some(Item { id: SPEAR, subtype: Some(12) });
        assert!(wishes_for(&world, &pack, Errand::Ammo, arrows));
        assert_eq!(buys(&mut world, &pack, 200, &rounds), [(ARROW, 40)]);
        // Rich, it fills the quiver: a hundred, which is what it likes to have here.
        let (mut world, pack) = paladin(SPEAR, 200, &[(BOW, 1), (HAM, 8)]);
        world.inventory[Slot::LeftHand] = Some(Item { id: SPEAR, subtype: Some(12) });
        assert_eq!(buys(&mut world, &pack, 5000, &rounds), [(ARROW, 100)]);
        // The bow in hand and a few arrows left: it shoots those, and wants
        // spears to go on with when they are gone.
        let (mut world, pack) = paladin(BOW, 60, &[(ARROW, 9), (HAM, 8)]);
        assert_eq!(pack.kit(&world, &town()).armed, Armed::Ready);
        assert!(wishes_for(&world, &pack, Errand::Weapon, spears));
        assert_eq!(buys(&mut world, &pack, 60, &rounds), [(SPEAR, 7)], "36 gold of its 60 may go");
        // With a full quiver it has no use for spears.
        let (world, pack) = paladin(BOW, 60, &[(ARROW, 80), (HAM, 8)]);
        assert!(!wishes_for(&world, &pack, Errand::Weapon, spears));
        assert!(!wishes_for(&world, &pack, Errand::Ammo, arrows), "nor for arrows yet: it is not down to half");
    }

    #[test]
    fn a_bot_with_empty_hands_saves_for_its_weapon_before_it_fills_the_larder() {
        let rounds = [Errand::Weapon, Errand::Food];
        // Ten gold, healthy, nothing to eat, nothing to fight with: three
        // spears cost fifteen. No ham: the ten are kept.
        let (mut world, mut pack) = paladin(BOW, 10, &[]);
        world.inventory[Slot::LeftHand] = None;
        let town = town();
        let ham = Ware { item: HAM, charges: 8, pays: 0 };
        let defs = defs();
        fn wishes_of<'a>(world: &'a World, town: &'a Knowledge, pack: &'a Pack, defs: &'a PackDefs) -> Wishes<'a, 'a> {
            Wishes::new(world, town, pack, defs, &ReflexDefs::default(), 0.0)
        }
        let wishes = |world: &World, pack: &Pack| wishes_of(world, &town, pack, &defs).served_by(Errand::Food, &ham);
        assert_eq!(wishes_of(&world, &town, &pack, &defs).saving, 15);
        assert!(!wishes(&world, &pack));
        assert_eq!(buys(&mut world, &pack, 10, &[Errand::Food]), []);
        // Hurt, it must eat to mend: a bite or two, not eight hams.
        world.stats.health = 60;
        assert!(wishes(&world, &pack));
        let (mut hungry, _) = paladin(BOW, 40, &[]);
        (hungry.inventory[Slot::LeftHand], hungry.stats.health) = (None, 60);
        assert_eq!(buys(&mut hungry, &pack, 40, &[Errand::Food]), [(HAM, 2)]);
        // Twenty-two gold: three spears, and seven left for the next ham.
        let (mut world, _) = paladin(BOW, 22, &[]);
        world.inventory[Slot::LeftHand] = None;
        assert_eq!(buys(&mut world, &pack, 22, &rounds), [(SPEAR, 3)]);
        // With money to spare it takes the dozen, and food from what is left.
        let (mut world, _) = paladin(BOW, 200, &[]);
        world.inventory[Slot::LeftHand] = None;
        assert_eq!(buys(&mut world, &pack, 200, &rounds), [(SPEAR, 12), (HAM, 6)], "111 gold may go on this visit");
        // Having bought what its money allowed, it does not walk back at once
        // for more of the same; in need it does.
        let (mut world, _) = paladin(SPEAR, 30, &[(HAM, 1)]);
        world.inventory[Slot::LeftHand] = Some(Item { id: SPEAR, subtype: Some(12) });
        assert!(wishes(&world, &pack));
        pack.shops.bought.push((Errand::Food, 100.0));
        assert!(!wishes(&world, &pack));
        world.containers.get_mut(&0).unwrap().items.clear();
        world.stats.health = 60;
        assert!(wishes(&world, &pack), "hurt and nothing to eat");
    }

    #[test]
    fn a_mage_who_makes_do_with_spears_buys_a_wand_when_it_can_pay_for_one() {
        use crate::brain::pack::tests::WAND;
        let items = items();
        let mut town = town();
        town.learn_wares(
            "Rashid",
            vec![Ware { item: SPEAR, charges: 5, pays: 0 }, Ware { item: WAND, charges: 100, pays: 0 }],
        );
        let mut defs = defs();
        defs.weapons.insert("sorcerer".into(), vec!["wand".into(), "spear".into()]);
        let mage = |coins: u8, hand: Option<(u16, u8)>| {
            let mut world = World::new(Rc::new(items.clone()), crate::profile::rules());
            world.pos = Some(Position::new(102, 102, 7));
            world.inventory[Slot::LeftHand] = hand.map(|(id, count)| Item { id, subtype: Some(count) });
            world.inventory[Slot::Belt] = Some(Item { id: COIN, subtype: Some(coins) });
            world.inventory[Slot::Back] = Some(Item::new(BACKPACK));
            (world.stats.health, world.stats.max_health, world.stats.free_capacity) = (100, 100, 100_000);
            world.containers.insert(0, crate::world::Container { capacity: 20, ..Default::default() });
            world
        };
        let pack = Pack::of("sorcerer").with_open_bag(0);
        let wants = |world: &World| {
            let wishes = Wishes::new(world, &town, &pack, &defs, &ReflexDefs::default(), 0.0);
            (wishes.weapon, wishes.pressing(Errand::Weapon), wishes.short_of(Errand::Weapon, WAND))
        };
        // Nothing in its hands and 40 gold: no wand for that, so spears.
        assert_eq!(wants(&mage(40, None)), (Some(SPEAR), true, 12));
        // Spears in hand and 60 gold: it goes on with them.
        assert_eq!(wants(&mage(60, Some((SPEAR, 12)))), (Some(SPEAR), false, 0));
        // With 200 gold a wand is within reach: one, bought from what it may spend.
        assert_eq!(wants(&mage(200, Some((SPEAR, 12)))), (Some(WAND), false, 1));
        let saved_up = mage(200, Some((SPEAR, 12)));
        let wishes = Wishes::new(&saved_up, &town, &pack, &defs, &ReflexDefs::default(), 0.0);
        assert!(wishes.served_by(Errand::Weapon, &Ware { item: WAND, charges: 100, pays: 0 }));
        // The wand in hand, it wants nothing more.
        assert_eq!(wants(&mage(200, Some((WAND, 1)))), (Some(WAND), false, 0));
    }

    #[test]
    fn after_a_delivery_into_a_stowed_quiver_it_looks_inside_before_ordering_again() {
        use crate::brain::pack::tests::{carry_out, items_with_quivers, QUIVER};
        use crate::world::Container;
        let (mut world, mut pack) = paladin(SPEAR, 0, &[]);
        world.set_items_for_tests(Rc::new(items_with_quivers()));
        world.inventory[Slot::RightHand] = Some(Item::new(QUIVER));
        let empty = Container { item: Some(Item::new(QUIVER)), capacity: 4, ..Default::default() };
        world.containers.insert(1, empty.clone());
        let mut rng = crate::rng::Rng::seeded(1);
        pack.tick(&world, &Knowledge::default(), 1.0, &mut rng, &mut Vec::new());
        world.inventory[Slot::RightHand] = None;
        world.containers.remove(&1);
        world.containers.get_mut(&0).unwrap().items = vec![Item::new(BOW), Item::new(QUIVER)];

        let (town, defs) = (town(), defs());
        let order = |world: &World, pack: &Pack| {
            let wishes = Wishes::new(world, &town, pack, &defs, &ReflexDefs::default(), 0.0);
            wishes.next_deal(&window(5000), &[Errand::Ammo], &mut a_visit())
        };
        assert!(matches!(order(&world, &pack), Some((Deed::ShopBuy { amount: 100, .. }, _))));
        pack.bought_ammo(&world);
        assert!(order(&world, &pack).is_none());
        for tick in 2..30 {
            let mut out = Vec::new();
            pack.tick(&world, &town, f64::from(tick), &mut rng, &mut out);
            for step in out {
                match step {
                    Deed::UseItem { item_id: QUIVER, index, .. } => {
                        let items = vec![Item { id: ARROW, subtype: Some(100) }];
                        world.containers.insert(index, Container { items, ..empty.clone() });
                    }
                    _ => carry_out(&step, &mut world.inventory, &mut world.containers.get_mut(&0).unwrap().items),
                }
            }
        }
        assert_eq!(pack.shots(&world, "arrow"), 100);
        assert!(order(&world, &pack).is_none());
    }

    #[test]
    fn arrows_follow_a_new_quiver_in_the_same_visit() {
        use crate::brain::pack::tests::{items_with_quivers, QUIVER};
        let (mut world, mut pack) = paladin(SPEAR, 0, &[(BOW, 1), (QUIVER, 1)]);
        world.set_items_for_tests(Rc::new(items_with_quivers()));
        let (town, defs) = (town(), defs());
        let order = |pack: &Pack| {
            let wishes = Wishes::new(&world, &town, pack, &defs, &ReflexDefs::default(), 0.0);
            wishes.next_deal(&window(5000), &[Errand::Ammo], &mut a_visit())
        };
        assert!(order(&pack).is_none(), "one it has not looked into may be full");
        pack.bought_quiver();
        assert!(matches!(order(&pack), Some((Deed::ShopBuy { item_id: ARROW, .. }, _))));
    }

    #[test]
    fn unseen_deliveries_do_not_start_another_quiver_in_the_same_visit() {
        let mut defs = defs();
        defs.supplies.as_mut().unwrap().ammo = 300;
        defs.supplies.as_mut().unwrap().ammo_least = 150;
        let (world, pack) = paladin(BOW, 0, &[(ARROW, 45), (SPEAR, 12)]);
        let (town, shop, mut visit) = (town(), window(5000), a_visit());
        let wishes = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 0.0);
        let mut orders = Vec::new();
        for _ in 0..DEALS_A_VISIT {
            let Some((Deed::ShopBuy { amount, .. }, _)) = wishes.next_deal(&shop, &[Errand::Ammo], &mut visit) else {
                break;
            };
            orders.push(amount);
        }
        assert_eq!(orders, [100, 100, 55]);
    }

    #[test]
    fn a_quiver_is_bought_a_hundred_at_a_time_and_never_with_the_last_coin() {
        let mut defs = defs();
        defs.supplies.as_mut().unwrap().ammo = 300;
        defs.supplies.as_mut().unwrap().ammo_least = 150;
        let town = town();
        let (mut world, pack) = paladin(BOW, 0, &[(HAM, 8), (SPEAR, 12)]);
        let (mut visit, mut shop, mut bought) = (a_visit(), window(2000), Vec::new());
        for _ in 0..DEALS_A_VISIT {
            let wishes = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 0.0);
            assert!(!wishes.spends_all_on(Errand::Ammo));
            let Some((Deed::ShopBuy { item_id, amount, .. }, Asked::Purchase { cost, .. })) =
                wishes.next_deal(&shop, &[Errand::Ammo], &mut visit)
            else {
                break;
            };
            shop.money -= cost;
            visit.allowance = visit.allowance.map(|left| left.saturating_sub(cost));
            world.containers.get_mut(&0).unwrap().items.push(Item { id: item_id, subtype: Some(amount) });
            bought.push((item_id, u32::from(amount)));
        }
        assert_eq!(bought, [(ARROW, 100), (ARROW, 100), (ARROW, 100)]);
        // An empty bow and 400 gold: 240 may go, which is 80 arrows and no
        // quiver of 150. It keeps its money; a spear does meanwhile.
        let (world, pack) = paladin(BOW, 0, &[(HAM, 8)]);
        let wishes = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 0.0);
        assert!(wishes.pressing(Errand::Ammo) && wishes.pressing(Errand::Weapon));
        assert_eq!(wishes.next_deal(&window(400), &[Errand::Ammo], &mut a_visit()).map(|deal| deal.0), None);
        let spears = wishes.next_deal(&window(400), &[Errand::Weapon, Errand::Ammo], &mut a_visit());
        assert!(matches!(spears, Some((Deed::ShopBuy { item_id: SPEAR, amount: 12, .. }, _))), "{spears:?}");
    }

    #[test]
    fn a_mage_short_of_mana_with_nothing_to_eat_needs_food_as_the_hurt_do() {
        use crate::brain::pack::tests::WAND;
        let wants =
            |world: &World| pressing(world, &town(), &Pack::of("sorcerer"), &defs(), &ReflexDefs::default(), 0.0);
        let mage = |hand: u16, belt: (u16, u8), mana: u32| {
            let mut world = bot(Some(hand), Some(belt), true, 100);
            (world.stats.mana, world.stats.max_mana) = (mana, 1000);
            world
        };
        assert_eq!(wants(&mage(WAND, (COIN, 9), 300)), (vec![Errand::Food], vec![]));
        assert_eq!(wants(&mage(WAND, (COIN, 7), 300)), (vec![], vec![Errand::Food]), "and cannot pay for it");
        assert_eq!(wants(&mage(WAND, (COIN, 9), 600)), (vec![], vec![]), "mana enough");
        assert_eq!(wants(&mage(WAND, (HAM, 1), 300)), (vec![], vec![]), "it has something to eat");
        // Whoever fights with a blade does not live by its mana.
        assert_eq!(wants(&mage(SWORD, (COIN, 9), 0)), (vec![], vec![]));
    }

    #[test]
    fn a_hurt_bot_with_nothing_to_eat_needs_food_and_a_healthy_one_can_wait() {
        assert_eq!(wants(&bot(Some(SWORD), Some((COIN, 9)), true, 60)), (vec![Errand::Food], vec![]));
        assert_eq!(wants(&bot(Some(SWORD), Some((COIN, 7)), true, 60)), (vec![], vec![Errand::Food]));
        assert_eq!(wants(&bot(Some(SWORD), Some((COIN, 9)), true, 95)), (vec![], vec![]), "a scratch");
        assert_eq!(wants(&bot(Some(SWORD), Some((HAM, 1)), true, 60)), (vec![], vec![]), "it has something to eat");
    }

    #[test]
    fn where_health_comes_back_to_the_hungry_a_hurt_bot_does_not_need_food() {
        use ot_game::rules::{Mending, Rules};
        let mut world = bot(Some(SWORD), Some((COIN, 9)), true, 60);
        assert_eq!(wants(&world), (vec![Errand::Food], vec![]));
        let mending = Mending { without_food: true, ..world.rules.mending };
        world.rules = Box::leak(Box::new(Rules { mending, ..*world.rules }));
        assert_eq!(wants(&world), (vec![], vec![]));
    }

    #[test]
    fn an_archer_buys_a_quiver_before_arrows_where_bows_need_one() {
        use crate::brain::pack::tests::{items_with_quivers, QUIVER};
        let types = items_with_quivers();
        let mut town = town();
        let mut wares = town.wares("Rashid").to_vec();
        wares.push(Ware { item: QUIVER, charges: 400, pays: 0 });
        town.learn_wares("Rashid", wares);
        let world = |coins: u32, quiver: bool| {
            let mut world = bot(Some(BOW), None, true, 100);
            world.set_items_for_tests(Rc::new(types.clone()));
            let coins = (0..coins / 100).map(|_| Item { id: COIN, subtype: Some(100) });
            let open = |id, items| crate::world::Container { item: Some(Item::new(id)), items, ..Default::default() };
            world.containers.insert(0, open(BACKPACK, coins.collect()));
            if quiver {
                world.inventory[Slot::RightHand] = Some(Item::new(QUIVER));
                world.containers.insert(1, open(QUIVER, vec![]));
            }
            world
        };
        let wants = |world: &World, vocation: &str| {
            let pack = Pack::of(vocation).with_open_bag(0);
            pressing(world, &town, &pack, &defs(), &ReflexDefs::default(), 0.0).0
        };
        assert_eq!(wants(&world(1000, false), "paladin"), [Errand::Quiver, Errand::Weapon], "no arrows before it");
        assert_eq!(wants(&world(300, false), "paladin"), [Errand::Weapon], "too dear: it throws spears and saves");
        assert_eq!(wants(&world(1000, true), "paladin"), [Errand::Ammo, Errand::Weapon]);
        assert!(!wants(&world(1000, false), "knight").contains(&Errand::Quiver));
    }

    #[test]
    fn a_beginner_buys_a_better_blade_and_armour_when_it_can_afford_them() {
        use ot_data::items::{Gear, WornOn};
        const AXE: u16 = 12;
        const ARMOUR: u16 = 13;
        let mut types = items();
        let blade = WornOn::WeaponHand;
        let gear = [(AXE, blade, 8, "axe"), (SWORD, blade, 14, "sword"), (ARMOUR, WornOn::Body, 4, "")];
        for (id, on, worth, line) in gear {
            types.set_gear(id, Gear { on, worth, line: line.into(), level: 0, vocations: vec![] });
        }
        types.set_arms(AXE, types.arms(SWORD).unwrap().clone());
        let mut town = town();
        let sells = |item, charges| Ware { item, charges, pays: 0 };
        town.learn_wares("Rashid", vec![sells(SWORD, 25), sells(ARMOUR, 10)]);
        let mut world = bot(Some(AXE), None, true, 100);
        world.set_items_for_tests(Rc::new(types));
        let better = |world: &World, gold| {
            let mut pack = Pack::of("none").with_open_bag(0);
            pack.shops.learn_balance(gold, 0.0);
            Wishes::new(world, &town, &pack, &defs(), &ReflexDefs::default(), 0.0).better
        };
        assert_eq!(better(&world, 10), None);
        assert_eq!(better(&world, 50), Some(SWORD));
        world.inventory[Slot::LeftHand] = Some(Item::new(SWORD));
        assert_eq!(better(&world, 50), Some(ARMOUR));
    }

    #[test]
    fn an_archer_with_a_blade_for_the_moment_buys_no_better_blade() {
        use ot_data::items::{Gear, WornOn};
        const AXE: u16 = 12;
        let mut types = items();
        for (id, worth) in [(AXE, 8), (SWORD, 14)] {
            let line = "blade".into();
            types.set_gear(id, Gear { on: WornOn::WeaponHand, worth, line, level: 0, vocations: vec![] });
        }
        types.set_arms(AXE, types.arms(SWORD).unwrap().clone());
        let mut town = town();
        town.learn_wares("Rashid", vec![Ware { item: SWORD, charges: 25, pays: 0 }]);
        let mut world = bot(Some(AXE), None, true, 100);
        world.set_items_for_tests(Rc::new(types));
        let better = |vocation: &str| {
            let mut pack = Pack::of(vocation).with_open_bag(0);
            pack.shops.learn_balance(1000, 0.0);
            Wishes::new(&world, &town, &pack, &defs(), &ReflexDefs::default(), 0.0).better
        };
        assert_eq!(better("knight"), Some(SWORD));
        assert_eq!(better("paladin"), None);
        assert_eq!(better("druid"), None);
    }

    #[test]
    fn it_will_not_sail_for_boots_worth_one_point_or_too_heavy_to_carry() {
        use ot_data::items::{Gear, WornOn};

        const BOOTS: u16 = 12;
        let mut towns = crate::knowledge::tests::knowledge(&["....#.....", "..T.#...N.", "....#.....", "....#....."]);
        towns.learn_wares("Rashid", vec![Ware { item: BOOTS, charges: 2, pays: 0 }]);
        let there = Position::new(106, 102, 7);
        let defs = behavior().pack;
        let mut pack = Pack::of("knight").with_open_bag(0);
        pack.shops.learn_balance(1000, 0.0);
        let mut world = bot(Some(SWORD), None, true, 100);
        world.containers.insert(0, crate::world::Container::default());
        for (worth, capacity, goes) in [(1, 1500, false), (3, 1499, false), (3, 1500, true)] {
            let mut types = items();
            types.add(ot_data::ItemType { id: BOOTS, weight: 1500, ..Default::default() });
            types.set_gear(BOOTS, Gear { on: WornOn::Feet, worth, line: String::new(), level: 0, vocations: vec![] });
            world.set_items_for_tests(Rc::new(types));
            world.stats.free_capacity = capacity;
            let wishes = Wishes::new(&world, &towns, &pack, &defs, &ReflexDefs::default(), 0.0);
            assert_eq!(wishes.worth_a_voyage(there, 140).is_some(), goes);
        }
    }

    #[test]
    fn even_for_an_empty_slot_it_spends_beyond_its_share_only_for_a_clear_gain() {
        use ot_data::items::{Gear, WornOn};

        const ARMOUR: u16 = 12;
        let mut town = town();
        let mut wares = town.wares("Rashid").to_vec();
        wares.push(Ware { item: ARMOUR, charges: 1200, pays: 0 });
        town.learn_wares("Rashid", wares);
        let mut defs = defs();
        defs.travel = behavior().pack.travel;
        let buys = |worth, money| {
            let mut types = items();
            types.set_gear(ARMOUR, Gear { on: WornOn::Body, worth, line: String::new(), level: 0, vocations: vec![] });
            let mut world = bot(Some(SWORD), None, true, 100);
            world.set_items_for_tests(Rc::new(types));
            world.containers.insert(0, crate::world::Container::default());
            let mut pack = Pack::of("knight").with_open_bag(0);
            pack.shops.fare_home = 40;
            pack.shops.learn_balance(money, 0.0);
            let wishes = Wishes::new(&world, &town, &pack, &defs, &ReflexDefs::default(), 0.0);
            let mut shop = window(money);
            shop.offers.push(offer(ARMOUR, 1200));
            let visits = !wishes.shops_for(Errand::Gear, world.pos.unwrap()).is_empty();
            let deal = wishes.next_deal(&shop, &[Errand::Gear], &mut a_visit());
            assert_eq!(visits, deal.is_some());
            visits
        };
        // Eight hams at 8, the fare home and 100 gold to keep.
        assert!(buys(3, 1404));
        assert!(!buys(3, 1403));
        assert!(!buys(2, 1404));
        assert!(buys(2, 3000), "a small improvement still fits the usual share");
    }

    #[test]
    fn it_buys_only_what_beats_the_piece_in_its_box() {
        use ot_data::items::{Gear, WornOn};
        const PLATE: u16 = 21;
        const MAIL: u16 = 22;
        let mut town = town();
        town.learn_wares("Rashid", vec![Ware { item: PLATE, charges: 30, pays: 0 }]);
        let buys = |on, worth, level, refused, free| {
            let mut types = items();
            types.add(ot_data::ItemType { id: MAIL, weight: 100, ..Default::default() });
            types.add(ot_data::ItemType { id: PLATE, weight: 50, ..Default::default() });
            let armour = Gear { on: WornOn::Body, worth: 6, line: String::new(), level: 0, vocations: vec![] };
            types.set_gear(PLATE, armour.clone());
            types.set_gear(MAIL, Gear { on, worth, level, ..armour });
            let mut world = bot(Some(SWORD), None, true, 100);
            world.set_items_for_tests(Rc::new(types));
            world.rules = Box::leak(Box::new(ot_game::Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
            world.stats.level = 8;
            world.stats.free_capacity = free;
            let mut pack = Pack::of("knight").with_open_bag(0);
            pack.shops.learn_balance(3000, 0.0);
            pack.depot.contents = Some(crate::memory::Depot { seen: 1, items: vec![(MAIL, 1)] });
            if refused {
                pack.refused(MAIL);
            }
            Wishes::new(&world, &town, &pack, &defs(), &ReflexDefs::default(), 0.0).better
        };
        assert_eq!(buys(WornOn::Body, 6, 8, false, 100), None);
        assert_eq!(buys(WornOn::Body, 7, 8, false, 100), None);
        assert_eq!(buys(WornOn::Body, 5, 8, false, 100), Some(PLATE));
        assert_eq!(buys(WornOn::Body, 7, 9, false, 100), Some(PLATE));
        assert_eq!(buys(WornOn::Body, 7, 8, true, 100), Some(PLATE));
        assert_eq!(buys(WornOn::Head, 7, 8, false, 100), Some(PLATE));
        assert_eq!(buys(WornOn::Body, 7, 8, false, 99), Some(PLATE), "only the lighter one fits");
    }

    #[test]
    fn with_money_to_spare_it_buys_what_improves_it_most() {
        const OLD: u16 = 12;
        const CHAIN: u16 = 13;
        const PLATE: u16 = 14;
        let mut types = items();
        for (id, worth) in [(OLD, 4), (CHAIN, 6), (PLATE, 10)] {
            let (on, line) = (ot_data::items::WornOn::Body, String::new());
            types.set_gear(id, ot_data::items::Gear { on, worth, line, level: 0, vocations: vec![] });
        }
        let mut town = town();
        let mut wares = town.wares("Rashid").to_vec();
        wares.extend([(OLD, 10), (CHAIN, 200), (PLATE, 1200)].map(|(item, charges)| Ware { item, charges, pays: 0 }));
        town.learn_wares("Rashid", wares);
        let types = Rc::new(types);
        let better = |hand: Option<u16>, bank: u32, refused: &[u16]| {
            let mut world = bot(hand, None, true, 100);
            world.set_items_for_tests(types.clone());
            world.inventory[Slot::Armor] = Some(Item::new(OLD));
            let mut pack = Pack::of("knight").with_open_bag(0);
            pack.shops.learn_balance(bank, 0.0);
            refused.iter().for_each(|item| pack.refused(*item));
            Wishes::new(&world, &town, &pack, &defs(), &ReflexDefs::default(), 0.0).better
        };
        assert_eq!(better(Some(SWORD), 3000, &[]), Some(PLATE));
        assert_eq!(better(Some(SWORD), 3000, &[PLATE]), Some(CHAIN));
        assert_eq!(better(Some(SWORD), 1200, &[]), Some(CHAIN), "not with nearly all it has");
        assert_eq!(better(Some(SWORD), 100, &[]), None);
        assert_eq!(better(None, 3000, &[]), None, "something to fight with comes first");
    }
}
