//! Errands at shop NPCs: sell what was brought home to sell, buy food and
//! potions for the next trip. One plan step sees to a list of errands; it goes
//! to the nearest NPC that serves the first one, does there everything on the
//! list that NPC can do, and goes on to the next.
//!
//! The talk is what a player types: "hi" aloud, "trade" and "bye" to the NPC.
//! Which NPC deals in what comes from the server's own NPC scripts; what it
//! really offers and pays is read from the shop window once it is open.

use super::pack::PackDefs;
use super::tree::{Ctx, Status};
use crate::mover::MoveState;
use crate::world::{Shop, World};
use ot_data::npcs::Ware;
use ot_protocol::game::client::Speech;
use ot_protocol::game::server::ShopOffer;
use ot_protocol::game::ClientMsg;
use ot_protocol::CreatureKind;

/// A visit that takes longer than this, from the greeting on, is broken off.
const VISIT_SECONDS: f64 = 60.0;
/// And so is a walk to the shop that takes longer than this.
const WALK_SECONDS: f64 = 240.0;
/// The NPC answers a greeting within this long, or did not hear it.
const ANSWER_SECONDS: f64 = 6.0;
/// NPCs hear a player this far off.
const EARSHOT: u32 = 3;
/// Nobody strikes more deals than this in one visit.
const DEALS_A_VISIT: u8 = 12;
/// After paying for nothing (too heavy, not enough money after all, or whatever
/// the NPC's reason), the bot does not try to buy again for this long.
const FUTILE_SECONDS: f64 = 1800.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Errand {
    Sell,
    Food,
    Potions,
}

impl Errand {
    pub const NAMES: &'static str = "sell, food, potions";

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "sell" => Some(Errand::Sell),
            "food" => Some(Errand::Food),
            "potions" => Some(Errand::Potions),
            _ => None,
        }
    }
}

#[derive(Debug)]
enum Stage {
    Walking { walks: u8 },
    Greet,
    Ask { since: f64, asked: bool },
    Deal,
    Leave { since: f64, said: bool },
}

#[derive(Debug)]
struct Visit {
    npc: String,
    stage: Stage,
    since: f64,
    next_at: f64,
    greetings: u8,
    deals: u8,
    /// Items already offered for sale here, and errands already bought for, with
    /// how much of the kind the bot had before.
    sold: Vec<u16>,
    bought: Vec<(Errand, u32)>,
}

#[derive(Debug, Default)]
pub struct Shopping {
    started: bool,
    todo: Vec<Errand>,
    /// NPCs already seen on this round: nobody goes back to argue.
    visited: Vec<String>,
    visit: Option<Visit>,
}

/// What the bot would do at a shop, given what it carries and the settings.
struct Wishes<'a> {
    world: &'a World,
    ctx_food: u32,
    potion_ids: Vec<u16>,
    potions: u32,
    gold: u32,
    /// Buying led nowhere lately.
    no_buying: bool,
    defs: &'a PackDefs,
}

impl Shopping {
    pub fn started(&self) -> bool {
        self.started
    }

    pub fn tick(&mut self, errands: &[Errand], ctx: &mut Ctx) -> Status {
        let (world, knowledge) = (ctx.world, ctx.knowledge);
        let Some(here) = world.pos else { return Status::Failure };
        if !self.started {
            // Nobody who is on the way out to hunt turns back for bread: a plan
            // that starts over after a fight on the road goes on from where it was.
            if ctx.trip.is_some() && !*ctx.trip_over {
                return Status::Success;
            }
            (self.started, self.todo, self.visited, self.visit) = (true, errands.to_vec(), Vec::new(), None);
        }
        ctx.shopping = true;
        let now = ctx.now;
        if self.visit.is_none() {
            // The next errand that is worth a walk, and who to see about it.
            while let Some(errand) = self.todo.first().copied() {
                let wishes = Wishes::of(ctx);
                let shop = knowledge
                    .shops_with(here, |ware| wishes.served_by(errand, ware, ctx))
                    .into_iter()
                    .find(|place| !self.visited.iter().any(|seen| seen.eq_ignore_ascii_case(&place.name)));
                match shop {
                    Some(place) => {
                        ctx.mover.go(place.center, EARSHOT, now);
                        self.visited.push(place.name.clone());
                        self.visit = Some(Visit {
                            npc: place.name.clone(),
                            stage: Stage::Walking { walks: 1 },
                            since: now,
                            next_at: now,
                            greetings: 0,
                            deals: 0,
                            sold: Vec::new(),
                            bought: Vec::new(),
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
                // The NPC strolls about: right up to it.
                (MoveState::Arrived(_), Some(at)) if at.distance(here) > EARSHOT && *walks < 3 => {
                    ctx.mover.go(at, 2, now);
                    *walks += 1;
                }
                (MoveState::Arrived(_), Some(_)) => {
                    if visit.greetings == 0 {
                        visit.since = now;
                    }
                    visit.stage = Stage::Greet;
                    visit.next_at = now + ctx.rng.range(0.6, 1.6);
                }
                // Not at its post, or no way there.
                _ => over = true,
            },
            Stage::Greet => {
                if now >= visit.next_at {
                    ctx.out.push(ClientMsg::Say(Speech::Say("hi".into())));
                    visit.greetings += 1;
                    visit.stage = Stage::Ask { since: now, asked: false };
                    visit.next_at = now + ctx.rng.range(1.3, 2.4);
                }
            }
            Stage::Ask { since, asked } => {
                if world.shop.is_some() {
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
            Stage::Deal => match &world.shop {
                None => over = true,
                Some(_) if now < visit.next_at => {}
                Some(shop) => {
                    let wishes = Wishes::of(ctx);
                    let deal = (visit.deals < DEALS_A_VISIT)
                        .then(|| wishes.next_deal(shop, &self.todo, &mut visit.sold, &mut visit.bought, ctx))
                        .flatten();
                    match deal {
                        Some(deal) => {
                            ctx.out.push(deal);
                            visit.deals += 1;
                            visit.next_at = now + ctx.rng.range(0.8, 1.8);
                        }
                        None => {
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
            // What this NPC could do for the bot is done, or cannot be done here.
            let wares = knowledge.wares(&visit.npc);
            let wishes = Wishes::of(ctx);
            // A deal was asked for and nothing came of it.
            if visit.bought.iter().any(|(errand, before)| wishes.has(*errand) <= *before) {
                ctx.pack.no_buying_until = now + FUTILE_SECONDS;
            }
            self.todo.retain(|errand| *errand == Errand::Sell || !wares.iter().any(|w| wishes.kind(*errand, w, ctx)));
            if !wishes.has_something_to_sell(ctx) {
                self.todo.retain(|errand| *errand != Errand::Sell);
            }
            self.visit = None;
        }
        Status::Running
    }
}

impl<'a> Wishes<'a> {
    fn of(ctx: &Ctx<'a>) -> Self {
        let (world, defs) = (ctx.world, ctx.pack_defs);
        let carried = ctx.pack.carried(world);
        let potion_names = ctx.reflex_defs.heal.as_ref().map_or(&[][..], |heal| heal.potions.as_slice());
        let potion_ids: Vec<u16> = potion_names.iter().filter_map(|name| world.item_types().id_of(name)).collect();
        let count = |wanted: &dyn Fn(u16) -> bool| carried.iter().filter(|i| wanted(i.id)).map(|i| i.count()).sum();
        Self {
            world,
            ctx_food: count(&|id| ctx.knowledge.food(id).is_some()),
            potions: count(&|id| potion_ids.contains(&id)),
            potion_ids,
            gold: gold(world, carried),
            no_buying: ctx.now < ctx.pack.no_buying_until,
            defs,
        }
    }

    /// Whether this is something the bot brought home to sell.
    fn sells(&self, item: u16, ctx: &Ctx) -> bool {
        let Some(loot) = &self.defs.loot else { return false };
        let name = self.world.items().name(item).to_lowercase();
        let enough = loot.worth.is_some_and(|worth| ctx.knowledge.worth(item) >= worth.max(1));
        enough && !loot.keep.contains(&name) && ctx.knowledge.food(item).is_none() && !self.potion_ids.contains(&item)
    }

    fn has_something_to_sell(&self, ctx: &Ctx) -> bool {
        ctx.pack.carried(self.world).iter().any(|item| self.sells(item.id, ctx))
    }

    /// The most to spend in one go.
    fn budget(&self, money: u32) -> u32 {
        let share = self.defs.supplies.as_ref().map_or(0.0, |s| s.spend);
        (f64::from(money) * share) as u32
    }

    /// How much the bot has of what the errand buys.
    fn has(&self, errand: Errand) -> u32 {
        match errand {
            Errand::Food => self.ctx_food,
            Errand::Potions => self.potions,
            Errand::Sell => 0,
        }
    }

    /// How many of this offer the bot could take: what it is short of, what the
    /// money allows, and what it can still carry.
    fn affordable(&self, errand: Errand, offer: &ShopOffer, money: u32) -> u32 {
        if offer.buy_price == 0 {
            return 0;
        }
        let carries = self.world.stats.free_capacity / offer.weight.max(1);
        self.short_of(errand).min(self.budget(money) / offer.buy_price).min(carries).min(100)
    }

    /// How many more pieces of food, or potions, the bot wants.
    fn short_of(&self, errand: Errand) -> u32 {
        let Some(supplies) = &self.defs.supplies else { return 0 };
        match errand {
            Errand::Food => supplies.food.saturating_sub(self.ctx_food),
            Errand::Potions => supplies.potions.saturating_sub(self.potions),
            Errand::Sell => 0,
        }
    }

    /// Whether this ware is of the kind the errand is about, whatever the need.
    fn kind(&self, errand: Errand, ware: &Ware, ctx: &Ctx) -> bool {
        match errand {
            Errand::Sell => ware.pays > 0,
            Errand::Food => ware.charges > 0 && ctx.knowledge.food(ware.item).is_some(),
            Errand::Potions => ware.charges > 0 && self.potion_ids.contains(&ware.item),
        }
    }

    /// Whether going to an NPC with this ware would get the errand anywhere. For
    /// buying: only when the bot is down to half of what it wants, and can pay.
    fn served_by(&self, errand: Errand, ware: &Ware, ctx: &Ctx) -> bool {
        if !self.kind(errand, ware, ctx) {
            return false;
        }
        match errand {
            Errand::Sell => {
                let carried = ctx.pack.carried(self.world).iter().any(|item| item.id == ware.item);
                carried && self.sells(ware.item, ctx)
            }
            Errand::Food | Errand::Potions => {
                let wanted = match (&self.defs.supplies, errand) {
                    (Some(s), Errand::Food) => s.food,
                    (Some(s), _) => s.potions,
                    (None, _) => 0,
                };
                let short = self.short_of(errand);
                !self.no_buying && short > 0 && short * 2 >= wanted && ware.charges <= self.budget(self.gold)
            }
        }
    }

    /// The next thing to do in the open shop: one sale or one purchase.
    fn next_deal(
        &self,
        shop: &Shop,
        todo: &[Errand],
        sold: &mut Vec<u16>,
        bought: &mut Vec<(Errand, u32)>,
        ctx: &Ctx,
    ) -> Option<ClientMsg> {
        for errand in todo {
            match errand {
                Errand::Sell => {
                    let pays = |item: u16| shop.offers.iter().find(|o| o.item_id == item && o.sell_price > 0);
                    let next = shop.sellable.iter().find_map(|(item, amount)| {
                        let offer = pays(*item).filter(|_| !sold.contains(item) && self.sells(*item, ctx))?;
                        Some((offer, (*amount).min(100)))
                    });
                    if let Some((offer, amount)) = next {
                        sold.push(offer.item_id);
                        let (item_id, subtype) = (offer.item_id, offer.subtype);
                        return Some(ClientMsg::ShopSell { item_id, subtype, amount, ignore_equipped: true });
                    }
                }
                Errand::Food | Errand::Potions if !self.no_buying && !bought.iter().any(|(done, _)| done == errand) => {
                    let amount = |o: &ShopOffer| self.affordable(*errand, o, shop.money);
                    let offers = shop.offers.iter().filter(|o| amount(o) > 0);
                    let offer = match errand {
                        // What feeds longest, for what the bot can pay and carry;
                        // the cheaper way of two that feed alike.
                        Errand::Food => offers
                            .filter_map(|o| Some((o, ctx.knowledge.food(o.item_id)? * amount(o))))
                            .max_by_key(|(o, feeds)| (*feeds, std::cmp::Reverse(o.buy_price * amount(o)), o.item_id))
                            .map(|(o, _)| o),
                        // The first of the bot's potions that is to be had.
                        _ => {
                            let offers: Vec<&ShopOffer> = offers.collect();
                            self.potion_ids.iter().find_map(|id| offers.iter().copied().find(|o| o.item_id == *id))
                        }
                    };
                    bought.push((*errand, self.has(*errand)));
                    if let Some(offer) = offer {
                        let amount = amount(offer) as u8;
                        let (item_id, subtype) = (offer.item_id, offer.subtype);
                        let (ignore_capacity, with_backpack) = (false, false);
                        return Some(ClientMsg::ShopBuy { item_id, subtype, amount, ignore_capacity, with_backpack });
                    }
                }
                _ => {}
            }
        }
        None
    }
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
