//! Travelling: a bot has a home city, and now and then a reason to take a boat to
//! another one: better hunting, something no shop at home sells, a friend who is
//! there, or that it has never seen the place. After a while it goes home again.
//!
//! It sails only where a boat leads back from, where it could earn its living,
//! and with the money for the way home as well: nobody is to be stranded.
//! The one passage without a way back is the one off the beginners' island.

use super::counter::{self, Approach, Coming};
use super::hunting::{self, Hunter};
use super::shopping::{self, Errand, Shopping, Upgrade};
use super::tree::{Ctx, Reason, Status};
use super::{Brain, World};
use crate::api::stories::Topic;
use crate::config::Personality;
use crate::knowledge::{Crossing, Knowledge, Promoter, Reply};
use crate::memory::{Promotion, Voyage};
use crate::rng::Rng;
use ot_game::{Deed, Position};
use std::rc::Rc;

/// From setting out for the captain until the ship leaves, at most.
const BOARDING_SECONDS: f64 = 480.0;
/// How long an answer is waited for.
const ANSWER_SECONDS: f64 = 6.0;
/// Whoever is this near the place where one comes ashore has arrived.
const ASHORE_TILES: u32 = 8;
/// Another city has to promise this much more for each kill to be worth a trip.
const BETTER_HUNTING: f64 = 1.5;
const HOUR: f64 = 3600.0;
const PROMOTION_RETRY_SECONDS: u64 = 3 * 3600;

/// How the bots travel; from the behavior files. Without it they stay where they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TravelDefs {
    /// Gold that is left over when the way there and back is paid.
    pub keep_gold: u32,
    /// How long a bot stays in another city, in hours, and how long at home
    /// between two trips.
    pub stay_hours: (f64, f64),
    pub home_hours: (f64, f64),
    /// How much better than what it wears makes a trip worth taking at once.
    pub gear_gain: f64,
    pub gear_points: u32,
    /// How often it asks itself whether to go anywhere, in minutes.
    pub think_minutes: (f64, f64),
    /// Somebody it stands this well with is worth a trip.
    pub friend_score: f64,
}

impl TravelDefs {
    pub(super) fn shopping_rest(&self) -> f64 {
        self.home_hours.0 * HOUR
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    GrownUp(&'static str),
    Home,
    Hunting,
    Shopping { item: u16, price: u32, keep: u32 },
    Promotion(usize),
    Friend,
    Curiosity,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::GrownUp(_) => "grown up",
            Why::Home => "home",
            Why::Hunting => "hunting",
            Why::Shopping { .. } => "shopping",
            Why::Promotion(_) => "promotion",
            Why::Friend => "friend",
            Why::Curiosity => "curiosity",
        }
    }
}

/// A trip a bot has made up its mind to: where to, as a place in
/// `Knowledge::cities`, and what for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journey {
    pub from: usize,
    pub to: usize,
    pub why: Why,
    /// The reason in words that follow on "sails to Carlin".
    pub reason: String,
}

/// The city a bot is at home in: the one the bots file names, or one drawn from
/// the name it was born with.
pub fn home_of(knowledge: &Knowledge, named: Option<&str>, owner: u32) -> Option<usize> {
    let cities = knowledge.cities();
    let named = named.and_then(|name| cities.iter().position(|city| city.name.eq_ignore_ascii_case(name)));
    named.or_else(|| chosen_by_beginners(knowledge, owner)).or_else(|| {
        let mainland = knowledge.beginners().unwrap_or(cities.len());
        (mainland > 0).then(|| (owner >> 7) as usize % mainland)
    })
}

/// The town a beginner of this name chooses, the same one every time it is asked.
fn chosen_by_beginners(knowledge: &Knowledge, owner: u32) -> Option<usize> {
    let from = knowledge.beginners()?;
    let ways = knowledge.crossings().iter().filter(|way| way.from == from);
    let weight = |to: usize| {
        let name = &knowledge.cities()[to].name;
        knowledge.rules.beginners?.towns.iter().find(|(town, _)| town.eq_ignore_ascii_case(name)).map(|(_, w)| *w)
    };
    let towns: Vec<(usize, u32)> = ways.filter_map(|way| Some((way.to, weight(way.to)?))).collect();
    let mut roll = (owner >> 7) % towns.iter().map(|(_, weight)| weight).sum::<u32>().max(1);
    towns.into_iter().find_map(|(town, weight)| {
        let chosen = roll < weight;
        roll = roll.saturating_sub(weight);
        chosen.then_some(town)
    })
}

/// A ruler it can visit from this town, including the way home.
#[derive(Clone, Debug)]
pub(super) struct Visit {
    distance: (usize, usize),
    pub index: usize,
    pub to: usize,
    pub cost: u32,
}

/// Prefer a walk, then the fewest crossings. Count the walk from each landing.
pub(super) fn rulers(map: &Knowledge, here: Position, city: usize, home: usize) -> Vec<Visit> {
    let visit = |(index, npc): (usize, &Promoter)| {
        let stand = npc.stand;
        let to = map.city_index(stand)?;
        if !map.in_town(stand) || map.beginners() == Some(to) {
            return None;
        }
        let (there, back) = fares(map, city, to, home)?;
        let cost = npc.offer.price.checked_add(there)?.checked_add(back)?;
        let (mut from, mut at, mut steps, mut boats) = (city, here, 0, 0);
        while from != to {
            if boats >= map.cities().len() {
                return None;
            }
            let boat = map.boat(from, to)?.0;
            steps += map.route(at, boat.stand, 1, 0)?.len();
            (from, at) = (boat.to, boat.ashore);
            boats += 1;
        }
        steps += map.route(at, stand, 1, 0)?.len();
        Some(Visit { distance: (boats, steps), index, to, cost })
    };
    let mut visits: Vec<_> = map.promotions.iter().enumerate().filter_map(visit).collect();
    visits.sort_by_key(|visit| visit.distance);
    visits
}

fn fares(map: &Knowledge, city: usize, to: usize, home: usize) -> Option<(u32, u32)> {
    let there = if city == to { 0 } else { map.boat(city, to)?.1 };
    let back = if to == home { 0 } else { map.boat(to, home)?.1 };
    Some((there, back))
}

/// What a bot weighs when it thinks about going somewhere.
pub struct Eye<'a> {
    pub knowledge: &'a Knowledge,
    pub defs: &'a TravelDefs,
    pub owner: u32,
    pub city: usize,
    pub home: usize,
    /// Its own level and the vocation it means to take, even when hunting in a party.
    pub level: u16,
    pub vocation: &'a str,
    /// All it could pay with, in its pocket and at the bank.
    pub money: u32,
    pub hunter: &'a Hunter,
    pub personality: &'a Personality,
    /// Where it has been, oldest first.
    pub voyages: &'a [Voyage],
    /// Those it likes who are in the game now, and in which city.
    pub friends: &'a [(String, f64, usize)],
    /// There is somewhere to hunt where it is.
    pub can_hunt: bool,
    /// What the weapon in hand can hurt.
    pub hurts: &'a dyn Fn(&str) -> bool,
    /// What a shop in that city has for it, allowing for both fares.
    pub wares: &'a dyn Fn(usize, u32) -> Option<(Upgrade, String)>,
    /// In seconds since 1970.
    pub today: u64,
}

impl Eye<'_> {
    fn name(&self, city: usize) -> &str {
        &self.knowledge.cities()[city].name
    }

    /// Whether the time it means to spend where it is has passed. The length is
    /// drawn once for each arrival, and the same every time it is asked.
    fn stayed(&self, (least, most): (f64, f64)) -> bool {
        // Never sailed, or not here by boat: nothing holds it.
        let Some(last) = self.voyages.last().filter(|last| last.to.eq_ignore_ascii_case(self.name(self.city))) else {
            return true;
        };
        let roll = (u64::from(self.owner) ^ last.at).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
        let hours = least + (most - least) * (roll as f64 / f64::from(1u32 << 24));
        self.today.saturating_sub(last.at) as f64 >= hours * HOUR
    }

    /// The way there and from there home, if it can pay for both.
    fn fares(&self, to: usize) -> Option<(u32, u32)> {
        let (there, back) = fares(self.knowledge, self.city, to, self.home)?;
        let keep = if to == self.home { 0 } else { self.defs.keep_gold };
        (self.money >= there.checked_add(back)?.checked_add(keep)?).then_some((there, back))
    }

    fn could_live_in(&self, city: usize, scouting: &mut hunting::Scouting) -> Option<bool> {
        let home = self.knowledge.cities()[city].temple;
        let answer = scouting.any(self.knowledge, home, self.hunter, self.hurts);
        scouting.pending = answer.is_err();
        answer.ok()
    }

    fn journey(&self, to: usize, why: Why, reason: String) -> Journey {
        Journey { from: self.city, to, why, reason }
    }
}

/// Where the bot would like to go now, if anywhere.
pub fn think(eye: &Eye, rng: &mut Rng) -> Option<Journey> {
    think_with(eye, rng, &mut hunting::Scouting::unlimited())
}

/// Keep the same order of offers and the same wish when a walk takes another turn.
#[derive(Default)]
pub(super) struct Rolls {
    offers: Vec<u32>,
    wish: Option<f64>,
}

fn think_with(eye: &Eye, rng: &mut Rng, scouting: &mut hunting::Scouting) -> Option<Journey> {
    if eye.knowledge.beginners() == Some(eye.city) {
        let rules = eye.knowledge.rules;
        if eye.city == eye.home || eye.level < rules.beginners?.level {
            return None;
        }
        let &(vocation, _) = rules.characters.vocations.iter().find(|(v, _)| v.eq_ignore_ascii_case(eye.vocation))?;
        let goes_home = eye.knowledge.crossings().iter().any(|way| (way.from, way.to) == (eye.city, eye.home));
        let to = if goes_home { eye.home } else { chosen_by_beginners(eye.knowledge, eye.owner)? };
        return Some(eye.journey(to, Why::GrownUp(vocation), format!("to become a {vocation}")));
    }
    let me = eye.personality;
    let mut wishes = Vec::new();
    let mut upgrades = Vec::new();
    // After an errand the next trip is home.
    let here_to_shop = eye.city != eye.home
        && eye.voyages.last().is_some_and(|v| {
            matches!(v.why.as_str(), "shopping" | "promotion") && v.to.eq_ignore_ascii_case(eye.name(eye.city))
        });
    // Rest between shopping trips, and give the same city a full day.
    let shopping = eye.voyages.iter().rev().filter(|v| v.why == "shopping");
    let age = |v: &Voyage| eye.today.saturating_sub(v.at) as f64;
    let rested = shopping.clone().next().is_none_or(|v| age(v) >= eye.defs.shopping_rest());
    if !here_to_shop && rested {
        for to in (0..eye.knowledge.cities().len()).filter(|&to| to != eye.city) {
            let Some((there, back)) = eye.fares(to) else { continue };
            if shopping.clone().any(|v| age(v) < 24.0 * HOUR && v.to.eq_ignore_ascii_case(eye.name(to))) {
                continue;
            }
            let Some((ware, name)) = (eye.wares)(to, there + back) else { continue };
            let why = Why::Shopping { item: ware.item, price: ware.price, keep: back + ware.reserve };
            let trip = eye.journey(to, why, format!("to buy a {name}"));
            if ware.clear {
                let rolls = scouting.travel.get_or_insert_default();
                if rolls.offers.len() == upgrades.len() {
                    rolls.offers.push(rng.next_u32());
                }
                upgrades.push((std::cmp::Reverse(ware.gain), rolls.offers[upgrades.len()], trip));
            } else {
                wishes.push((0.5 + me.greedy, trip));
            }
        }
    }
    upgrades.sort_by_key(|&(gain, roll, _)| (gain, roll));
    for (_, _, trip) in upgrades {
        if eye.could_live_in(trip.to, scouting)? {
            return Some(trip);
        }
    }
    if eye.city != eye.home {
        let stranded = !eye.can_hunt && eye.could_live_in(eye.home, scouting)?;
        let over = here_to_shop || eye.stayed(eye.defs.stay_hours) || stranded;
        return (over && eye.fares(eye.home).is_some()).then(|| eye.journey(eye.home, Why::Home, "to go home".into()));
    }
    if eye.can_hunt && !eye.stayed(eye.defs.home_hours) {
        return None;
    }
    let here = hunting::promise(eye.knowledge, eye.knowledge.cities()[eye.city].temple, eye.hunter);
    for (to, city) in eye.knowledge.cities().iter().enumerate() {
        if to == eye.city || eye.fares(to).is_none() {
            continue;
        }
        let there = hunting::promise(eye.knowledge, city.temple, eye.hunter);
        if there > here * BETTER_HUNTING {
            let weight = (there / here.max(1.0)).min(3.0) * (0.3 + 0.5 * me.brave);
            wishes.push((weight, eye.journey(to, Why::Hunting, "for better hunting".into())));
        }
        for (friend, score, _) in eye.friends.iter().filter(|(_, _, at)| *at == to) {
            let weight = me.social * (1.0 + score / 4.0).min(3.0);
            wishes.push((weight, eye.journey(to, Why::Friend, format!("to see {friend}"))));
        }
        let been = eye.voyages.iter().any(|v| v.to.eq_ignore_ascii_case(&city.name));
        if !been {
            let weight = 0.2 + 0.4 * (1.0 - me.lazy);
            wishes.push((weight, eye.journey(to, Why::Curiosity, "to see a city new to them".into())));
        }
    }
    // By the dice, the stronger wish the likelier. Whether it could live there
    // means walking the ways in thought, so only the chosen one is looked into.
    let total: f64 = wishes.iter().map(|(weight, _)| weight).sum();
    let mut roll = *scouting.travel.get_or_insert_default().wish.get_or_insert_with(|| rng.unit()) * total;
    let chosen = wishes.into_iter().find(|(weight, _)| {
        roll -= weight;
        roll <= 0.0
    });
    let (_, journey) = chosen?;
    eye.could_live_in(journey.to, scouting)?.then_some(journey)
}

#[derive(Debug, Default)]
enum Stage {
    #[default]
    Walking,
    Greet,
    Talk(usize),
    Waiting,
}

/// Up to the NPC, a greeting and one reply to each question. The same again
/// where the way there takes more than one ship.
#[derive(Debug, Default)]
pub struct Sailing {
    boat: Option<Crossing>,
    shop: Option<Box<Shopping>>,
    promoting: bool,
    checking: bool,
    bank_cost: u32,
    stage: Stage,
    since: f64,
    next_at: f64,
    asked_at: f64,
    approach: Approach,
    greetings: u8,
}

impl Sailing {
    pub fn started(&self) -> bool {
        self.boat.is_some() || self.shop.is_some() || self.promoting
    }

    /// An interruption cannot undo a payment. Keep listening for the answer.
    pub(super) fn payment_pending(&self) -> bool {
        self.promoting && (self.checking || matches!(self.stage, Stage::Waiting))
    }

    fn give_up(&mut self, npc: &str, why: &str, ctx: &mut Ctx) -> Status {
        let what = if ctx.journey.as_ref().is_some_and(|j| matches!(j.why, Why::Promotion(_))) {
            let needs_banker = self.checking || ctx.people.promotion.needs_banker;
            if needs_banker {
                ctx.pack.shops.forget_balance();
            }
            let retry_at = ctx.clock as u64 + PROMOTION_RETRY_SECONDS;
            ctx.people.remember_promotion(Promotion { promoted: false, retry_at, needs_banker });
            format!("puts off the promotion after visiting {npc}")
        } else {
            format!("gets no passage from {npc}")
        };
        ctx.people.tell(Topic::Travel.failed(what, why), ctx.now);
        if ctx.journey.as_ref().is_some_and(|j| matches!(j.why, Why::Shopping { .. })) {
            ctx.pack.shops.failed_boarding = Some(ctx.now);
        }
        // A refusal ends the visit, as it does at the bank.
        let end = if self.promoting { Status::Success } else { Status::Failure(Reason::NoPassage) };
        *self = Self::default();
        ctx.mover.stop();
        *ctx.journey = None;
        end
    }

    fn paid(&self, ctx: &mut Ctx) {
        if let Some(bank) = ctx.pack.shops.balance().filter(|_| self.bank_cost > 0) {
            ctx.pack.shops.learn_balance(bank.saturating_sub(self.bank_cost), ctx.now);
        }
    }

    fn promoted(&mut self, ctx: &mut Ctx, already: bool) -> Status {
        if !already {
            self.paid(ctx);
        }
        ctx.people.remember_promotion(Promotion { promoted: true, ..Promotion::default() });
        let story = if already { "is already promoted" } else { "is promoted now" };
        ctx.people.tell_for_good(Topic::Trade.story(story), ctx.now);
        *self = Self::default();
        *ctx.journey = None;
        ctx.mover.stop();
        Status::Success
    }

    pub fn tick(&mut self, ctx: &mut Ctx) -> Status {
        let (world, now, knowledge) = (ctx.world, ctx.now, ctx.knowledge);
        let Some(here) = world.pos else { return Status::Running };
        let Some(journey) = ctx.journey.clone() else { return Status::Success };
        let Some(boat) = self.boat.clone() else {
            let Some(city) = knowledge.city_index(here).filter(|city| *city != journey.to && !self.promoting) else {
                if let Why::Promotion(index) = journey.why {
                    let npc = &knowledge.promotions[index];
                    if !self.promoting {
                        self.promoting = true;
                        self.since = now;
                        self.approach = Approach::set_out(npc.stand, 1, ctx.mover, now);
                    }
                    ctx.activity = format!("{} > {}", ctx.trail.join(" > "), journey.reason);
                    return self.talk(ctx, &npc.name, &[], Some(&npc.offer), journey.why);
                }
                // Keep the travel goal until it has been to the counter.
                if matches!(journey.why, Why::Shopping { .. }) {
                    let shop = self.shop.get_or_insert_with(Default::default);
                    if shop.tick(&[Errand::Gear], ctx) == Status::Running {
                        return Status::Running;
                    }
                    self.shop = None;
                }
                *ctx.journey = None;
                return Status::Success;
            };
            let Some((boat, _)) = knowledge.boat(city, journey.to) else {
                *ctx.journey = None;
                return Status::Failure(Reason::NoBoat);
            };
            *self = Self {
                boat: Some(boat.clone()),
                since: now,
                approach: Approach::set_out(boat.stand, 1, ctx.mover, now),
                ..Self::default()
            };
            return Status::Running;
        };
        let cities = knowledge.cities();
        let (from, to) = (&cities[boat.from].name, &cities[boat.to].name);
        ctx.activity = format!("{} > to {to}, {}", ctx.trail.join(" > "), journey.reason);
        // The ship is there as soon as it leaves.
        if is_ashore(here, boat.ashore) {
            ctx.mover.stop();
            self.paid(ctx);
            let (at, why) = (crate::wardrobe::today(), journey.why.name().to_string());
            ctx.people.sailed(Voyage { from: from.clone(), to: to.clone(), why, at });
            let (now_verb, past, trip) = match journey.why {
                Why::GrownUp(vocation) => ("leaves", "left", format!("the beginners' island for {to} as a {vocation}")),
                _ => ("sails", "sailed", format!("from {from} to {to} {}", journey.reason)),
            };
            let story = Topic::Travel.story(format!("{now_verb} {trip}")).in_log(format!("{past} {trip}"));
            ctx.people.tell_for_good(story, now);
            *self = Self::default();
            if boat.to != journey.to || matches!(journey.why, Why::Shopping { .. } | Why::Promotion(_)) {
                return Status::Running;
            }
            *ctx.journey = None;
            return Status::Success;
        }
        self.talk(ctx, &boat.captain, &boat.replies, None, journey.why)
    }

    fn talk(
        &mut self,
        ctx: &mut Ctx,
        name: &str,
        replies: &[Reply],
        offer: Option<&ot_data::npcs::Promotion>,
        why: Why,
    ) -> Status {
        let (world, now) = (ctx.world, ctx.now);
        if now - self.since > BOARDING_SECONDS && !self.payment_pending() {
            return self.give_up(name, "it took too long", ctx);
        }
        let words = &world.rules.words;
        let npc = counter::npc_at(world, name);
        let answer = ctx.pack.shops.answer(name).filter(|(_, at)| *at > self.asked_at).map(|(text, _)| text.trim());
        let spoke = answer.is_some();
        let silent = !spoke && now - self.asked_at > ANSWER_SECONDS;
        if let Some(offer) = offer {
            // Some rulers take payment in silence. A reply can also be lost.
            // Ask once more with the original price, even if the purse is empty.
            if silent && matches!(self.stage, Stage::Waiting) && !self.checking {
                self.checking = true;
                self.stage = Stage::Talk(0);
            } else if silent && matches!(self.stage, Stage::Talk(1) | Stage::Waiting) {
                return self.give_up(name, "no answer", ctx);
            }
            if let Some(line) = answer.filter(|_| matches!(self.stage, Stage::Talk(1) | Stage::Waiting)) {
                if Some(line) == world.rules.lines.already_promoted {
                    return self.promoted(ctx, !self.checking);
                }
                if self.payment_pending() && offer.done.as_deref() == Some(line) {
                    return self.promoted(ctx, false);
                }
                if matches!(self.stage, Stage::Waiting) || line != offer.question {
                    return self.give_up(name, "the promotion was refused", ctx);
                }
            }
        }
        // Still here some time after the "yes": the captain said no, or nothing.
        let refused = matches!(self.stage, Stage::Waiting) && now - self.asked_at > ANSWER_SECONDS;
        if offer.is_none() && (refused || (silent && matches!(self.stage, Stage::Talk(_)))) {
            if self.greetings >= counter::GREETINGS {
                return self.give_up(name, "the ship does not leave with them", ctx);
            }
            self.stage = Stage::Walking;
            self.approach.again();
            return Status::Running;
        }
        match self.stage {
            Stage::Walking => match self.approach.tick(npc, world, &ctx.pack.shops, ctx.mover, now) {
                Coming::OnTheWay => {}
                Coming::Near => {
                    self.stage = Stage::Greet;
                    self.next_at = now + ctx.rng.range(0.6, 1.6);
                }
                Coming::Never(why) => return self.give_up(name, why, ctx),
            },
            Stage::Greet if !counter::hears(world, npc) => self.stage = Stage::Walking,
            Stage::Greet if now >= self.next_at => {
                let greeting = offer.and_then(|p| p.greeting.as_deref()).unwrap_or(words.greeting);
                ctx.out.push(Deed::Say(words.greet_with(greeting)));
                self.greetings += 1;
                (self.stage, self.asked_at) = (Stage::Talk(0), now);
                self.next_at = now + ctx.rng.range(1.3, 2.4);
            }
            Stage::Talk(i) if now >= self.next_at && (spoke || silent) => {
                let (reply, last) = if let Some(offer) = offer {
                    if i == 0 {
                        (offer.word.as_str(), false)
                    } else {
                        (offer.confirm.as_str(), true)
                    }
                } else {
                    let word = match (&replies[i], why) {
                        (Reply::Word(word), _) => word.as_str(),
                        (Reply::Vocation, Why::GrownUp(vocation)) => vocation,
                        (Reply::Vocation, _) => return self.give_up(name, "no vocation chosen", ctx),
                    };
                    (word, i + 1 == replies.len())
                };
                if last && matches!(why, Why::Promotion(_)) && !self.checking {
                    let purse = shopping::gold(world, ctx.pack.carried(world));
                    if let Some(offer) = offer {
                        let money = purse.saturating_add(ctx.pack.shops.balance().unwrap_or(0));
                        let keep = ctx.pack_defs.travel.map_or(0, |d| d.keep_gold);
                        let left = money.checked_sub(offer.price).and_then(|n| n.checked_sub(ctx.pack.shops.fare_home));
                        if world.stats.level < offer.level || left.is_none_or(|n| n < keep) {
                            return self.give_up(name, "needs to save more first", ctx);
                        }
                        self.bank_cost = offer.price.saturating_sub(purse);
                    } else if let Some(boat) = &self.boat {
                        self.bank_cost = boat.price.saturating_sub(purse);
                    }
                }
                ctx.out.push(Deed::Say(words.to_npc(reply)));
                self.asked_at = now;
                if last {
                    self.stage = Stage::Waiting;
                } else {
                    self.stage = Stage::Talk(i + 1);
                    self.next_at = now + ctx.rng.range(1.5, 2.8);
                }
            }
            _ => {}
        }
        Status::Running
    }
}

fn is_ashore(here: Position, ashore: Position) -> bool {
    here.z.abs_diff(ashore.z) <= 1 && here.distance(ashore) <= ASHORE_TILES
}

impl Brain {
    /// The city it lives in, when the bots live in cities.
    pub(super) fn home_city(&self) -> Option<usize> {
        home_of(&self.shared.knowledge, self.shared.home.as_deref(), self.shared.owner)
    }

    /// Now and then, with nothing under way: is there a reason to go elsewhere?
    pub(super) fn think_of_travelling(&mut self, world: &World, hunter: &hunting::Hunter, now: f64) {
        let knowledge = Rc::clone(&self.shared.knowledge);
        let (Some(here), Some(home)) = (world.pos, self.home_city()) else { return };
        // Pushed off the known land it could be anywhere: what it knew before holds.
        if knowledge.region(here) == 0 {
            return;
        }
        let Some(city) = knowledge.city_index(here) else { return };
        let beginner = knowledge.beginners() == Some(city);
        let arrived = self.in_city.replace(city) != Some(city);
        // Trace the routes once per town, not every time it looks in a shop.
        if beginner || self.behavior.pack.travel.is_none() || self.shared.people.borrow().promotion.promoted {
            self.pack.shops.rulers.clear();
        } else if arrived {
            let start = if knowledge.in_town(here) { here } else { knowledge.cities()[city].temple };
            self.pack.shops.rulers = rulers(&knowledge, start, city, home);
        }
        if arrived {
            // What there is to do is another matter here; and a trip that ended
            // in some other way than by boat is over.
            self.can_hunt_known_until = 0.0;
            // Let Sailing finish the passage from the island or the errand ashore.
            if self.journey.as_ref().is_some_and(|j| {
                j.to == city && !matches!(j.why, Why::GrownUp(_) | Why::Shopping { .. } | Why::Promotion(_))
            }) {
                self.journey = None;
            }
        }
        self.pack.shops.fare_home =
            if city == home || beginner { 0 } else { knowledge.boat(city, home).map_or(0, |(_, fare)| fare) };
        let Some(defs) = &self.behavior.pack.travel else {
            self.journey = None;
            return;
        };
        // A beginner can set out as soon as it is old enough.
        let level = knowledge.rules.beginners.map_or(0, |b| b.level);
        if beginner && world.stats.level < level {
            return;
        }
        // The hunt that made it old enough ends there, but no later one: the guide may refuse it.
        let never_thought = self.next_travel_thought == 0.0;
        if beginner && never_thought && city != home && !self.shared.vocation.is_empty() && self.trip.is_some() {
            self.trip_over = true;
        }
        let busy = self.trip.is_some()
            || self.at_a_counter
            || self.company.with().is_some()
            || self.making_room.is_some()
            || self.shared.bands.borrow().leads(self.shared.owner);
        if self.journey.is_some() || busy || (self.scouting.travel.is_none() && now < self.next_travel_thought) {
            return;
        }
        // The first thought is had soon after coming into the game.
        if self.scouting.travel.is_none() {
            self.next_travel_thought = now + 60.0 * self.rng.range(defs.think_minutes.0, defs.think_minutes.1);
        }
        if never_thought && !beginner {
            self.next_travel_thought = now + 60.0 * self.rng.range(0.5, defs.think_minutes.1);
            return;
        }
        let money = shopping::gold(world, self.pack.carried(world)).saturating_add(self.savings().unwrap_or(0));
        let people = Rc::clone(&self.shared.people);
        let people = people.borrow();
        let friends: Vec<(String, f64, usize)> = self
            .shared
            .bands
            .borrow()
            .others(self.shared.owner)
            .into_iter()
            .filter_map(|(name, at)| Some((people.standing(&name).score, knowledge.city_index(at)?, name)))
            .filter(|(score, ..)| *score >= defs.friend_score)
            .map(|(score, at, name)| (name, score, at))
            .collect();
        let behavior = &self.behavior;
        let wishes = shopping::Wishes::new(world, &knowledge, &self.pack, &behavior.pack, &behavior.reflexes, now);
        let wares = |to: usize, fares| {
            let there = knowledge.cities()[to].temple;
            let ware = wishes.worth_a_voyage(there, fares)?;
            Some((ware, world.items().name(ware.item).to_string()))
        };
        let eye = Eye {
            knowledge: &knowledge,
            defs,
            owner: self.shared.owner,
            city,
            home,
            level: world.stats.level,
            vocation: &self.shared.vocation,
            money,
            hunter,
            personality: &self.personality,
            voyages: people.voyages(),
            friends: &friends,
            can_hunt: self.can_hunt || self.spent,
            hurts: &|name| !self.reflexes.dull.does_nothing_to(world, name, now),
            wares: &wares,
            today: (self.clock)() as u64,
        };
        if !self.needy
            && !self.unload
            && !self.spent
            && !self.bare
            && !self.pack.shops.rulers.is_empty()
            && eye.today >= people.promotion.retry_at
            && knowledge.in_town(here)
        {
            let visit = self.pack.shops.rulers.iter().find(|visit| {
                let npc = &knowledge.promotions[visit.index];
                eye.level >= npc.offer.level && wishes.promotion_budget(npc.stand).is_some_and(|n| n >= visit.cost)
            });
            if let Some(visit) = visit {
                let when = self
                    .promotion_at
                    .get_or_insert_with(|| now + 60.0 * (20.0 * self.personality.lazy + self.rng.range(0.0, 40.0)));
                if now >= *when {
                    let name = &knowledge.promotions[visit.index].name;
                    self.notes.push(Topic::Travel.story(format!("wants to be promoted and goes to {name}")));
                    self.journey = Some(Journey {
                        from: city,
                        to: visit.to,
                        why: Why::Promotion(visit.index),
                        reason: format!("to be promoted by {name}"),
                    });
                    return;
                }
            }
        }
        self.scouting.travel.get_or_insert_default();
        self.journey = think_with(&eye, &mut self.rng, &mut self.scouting);
        if self.scouting.pending {
            return;
        }
        self.scouting.travel = None;
        if let Some(journey) = &self.journey {
            self.notes.push(Topic::Travel.story(format!(
                "wants to go to {} {}",
                knowledge.cities()[journey.to].name,
                journey.reason
            )));
        }
    }

    /// Where it lives, where it is and where it is going, for the API.
    pub fn whereabouts(&self, at: Option<Position>) -> crate::api::view::Whereabouts {
        let cities = self.shared.knowledge.cities();
        let name = |city: usize| cities[city].name.clone();
        crate::api::view::Whereabouts {
            home: self.home_city().map(name),
            city: at.and_then(|at| self.shared.knowledge.city_index(at)).map(name),
            journey: self.journey.as_ref().map(|journey| crate::api::view::JourneyView {
                from: name(journey.from),
                to: name(journey.to),
                why: journey.why.name(),
                text: journey.reason.clone(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::data::Behavior;
    use crate::brain::pack::tests::{items, BACKPACK, COIN, HAM, WAND};
    use crate::brain::{Brain, Shared};
    use crate::knowledge::tests::{islands, with_beginners};
    use crate::world::tests::{creature, item_types};
    use crate::world::{Event, World};
    use ot_game::deed::Speech;
    use ot_game::report::{TileData, Voice};
    use ot_game::{Item, Report, Slot, Thing};
    use std::rc::Rc;

    const DEFS: TravelDefs = TravelDefs {
        keep_gold: 10,
        stay_hours: (2.0, 4.0),
        home_hours: (3.0, 6.0),
        gear_gain: 0.2,
        gear_points: 3,
        think_minutes: (5.0, 10.0),
        friend_score: 1.0,
    };
    const TODAY: u64 = 1_800_000_000;

    fn hunter() -> Hunter {
        crate::brain::hunting::tests::novice()
    }

    fn voyage(from: &str, to: &str, hours_ago: u64) -> Voyage {
        Voyage { from: from.into(), to: to.into(), why: "curiosity".into(), at: TODAY - hours_ago * 3600 }
    }

    /// What a bot of Westhaven that is in `city` thinks of, with this much gold.
    fn thinks(city: usize, money: u32, voyages: &[Voyage], friends: &[(String, f64, usize)]) -> Option<Journey> {
        let (knowledge, personality) = (islands(), Personality::default());
        let eye = Eye {
            knowledge: &knowledge,
            defs: &DEFS,
            owner: 7,
            city,
            home: 0,
            level: 8,
            vocation: "knight",
            money,
            hunter: &hunter(),
            personality: &personality,
            voyages,
            friends,
            can_hunt: true,
            hurts: &|_| true,
            wares: &|_, _| None,
            today: TODAY,
        };
        let mut rng = Rng::seeded(3);
        let mut once = rng.clone();
        let expected = think(&eye, &mut once);
        let mut scouting = hunting::Scouting::new();
        for _ in 0..1000 {
            scouting.left = 1;
            let journey = think_with(&eye, &mut rng, &mut scouting);
            if !scouting.pending {
                assert_eq!(journey, expected);
                assert_eq!(rng.next_u64(), once.next_u64());
                return journey;
            }
        }
        panic!("did not finish considering the trip");
    }

    #[test]
    fn a_bot_goes_to_see_a_city_only_with_the_fare_back_in_its_purse() {
        let journey = thinks(0, 80, &[], &[]).expect("thirty there, forty back and ten to spare");
        assert_eq!((journey.from, journey.to, journey.why), (0, 1, Why::Curiosity));
        assert_eq!(thinks(0, 79, &[], &[]), None);
    }

    #[test]
    fn a_bot_that_has_been_everywhere_goes_again_to_see_a_friend() {
        let been = [voyage("Westhaven", "Eastport", 90), voyage("Eastport", "Westhaven", 80)];
        assert_eq!(thinks(0, 500, &been, &[]), None);
        let journey = thinks(0, 500, &been, &[("Ana Lind".into(), 2.0, 1)]).unwrap();
        assert_eq!((journey.why, journey.reason.as_str()), (Why::Friend, "to see Ana Lind"));
        // Just back, it stays at home for a while first.
        let just_back = [voyage("Westhaven", "Eastport", 9), voyage("Eastport", "Westhaven", 1)];
        assert_eq!(thinks(0, 500, &just_back, &[("Ana Lind".into(), 2.0, 1)]), None);
    }

    #[test]
    fn a_bot_goes_home_when_it_has_stayed_long_enough_and_can_pay() {
        assert_eq!(thinks(1, 500, &[voyage("Westhaven", "Eastport", 1)], &[]), None);
        let long_here = [voyage("Westhaven", "Eastport", 5)];
        assert_eq!(thinks(1, 40, &long_here, &[]).map(|j| (j.to, j.why)), Some((0, Why::Home)));
        assert_eq!(thinks(1, 39, &long_here, &[]), None, "it has to earn the fare first");
        // One that never came by boat, moved by the server or a new home, goes too.
        assert_eq!(thinks(1, 40, &[], &[]).map(|j| j.to), Some(0));
    }

    #[test]
    fn after_shopping_it_takes_the_next_boat_home_if_it_can_pay() {
        let just_here = [Voyage { why: "shopping".into(), ..voyage("Westhaven", "Eastport", 0) }];
        assert_eq!(thinks(1, 40, &just_here, &[]).map(|j| (j.to, j.why)), Some((0, Why::Home)));
        assert_eq!(thinks(1, 39, &just_here, &[]), None);
    }

    const NEW_WAND: u16 = 12;

    /// An hour in Westhaven. The local dealer sells a slightly better wand.
    fn mage(home: &str, gold: u32, worth: u32) -> (Brain, World) {
        wand_shops(home, gold, 92, worth)
    }

    fn wand_shops(home: &str, gold: u32, local: u32, worth: u32) -> (Brain, World) {
        towns(home, gold, local, worth, &[])
    }

    fn towns(home: &str, gold: u32, local: u32, worth: u32, promotions: &[usize]) -> (Brain, World) {
        towns_with(home, gold, local, worth, promotions, |_, _| {})
    }

    fn towns_with(
        home: &str,
        gold: u32,
        local: u32,
        worth: u32,
        promotions: &[usize],
        setup: impl FnOnce(&mut Knowledge, &mut Behavior),
    ) -> (Brain, World) {
        use crate::knowledge::{Place, PlaceKind};
        use ot_data::items::{Gear, WornOn};
        use ot_data::npcs::Ware;

        let mut knowledge = islands();
        // Farholm has a captain for Westhaven too, so all three towns are connected.
        let mut captain = knowledge.places.iter().find(|p| p.name == "Captain East").unwrap().clone();
        captain.center = knowledge.cities()[2].temple;
        captain.region = knowledge.region(captain.center);
        captain.spots[0].pos = captain.center;
        knowledge.places.push(captain);
        knowledge.live_in(&["Westhaven".into(), "Eastport".into(), "Farholm".into()], 30, 0, 30).unwrap();
        let mut types = items();
        types.add(item_types().get(crate::world::tests::GROUND).unwrap().clone());
        for (id, value) in [(WAND, 90), (11, local), (NEW_WAND, worth)] {
            let gear = Gear {
                on: WornOn::WeaponHand,
                worth: value,
                line: "wand".into(),
                level: 50,
                vocations: vec!["sorcerer".into()],
            };
            types.set_gear(id, gear);
        }
        types.set_name(NEW_WAND, "silver wand");
        types.set_arms(NEW_WAND, types.arms(WAND).unwrap().clone());
        let ashore = knowledge.boat(0, 1).unwrap().0.ashore;
        let west = knowledge.cities()[0].temple;
        let east = ashore.offset(1, 0).unwrap();
        for (name, center, item, charges) in [("West", west, 11, 500), ("East", east, NEW_WAND, 15_000)] {
            let region = knowledge.region(center);
            knowledge.places.push(Place { kind: PlaceKind::Shop, name: name.into(), center, region, spots: vec![] });
            knowledge.learn_wares(name, vec![Ware { item, charges, pays: 0 }]);
        }
        knowledge.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let mut grocer = knowledge.places.last().unwrap().clone();
        grocer.name = "Grocer".into();
        knowledge.places.push(grocer);
        knowledge.learn_wares("Grocer", vec![Ware { item: HAM, charges: 10, pays: 0 }]);
        for &city in promotions {
            let stand = knowledge.cities()[city].temple;
            let offer = ot_data::npcs::Promotion {
                greeting: Some("hail ruler".into()),
                word: "advance".into(),
                confirm: "please".into(),
                question: QUESTION.into(),
                done: Some("You are promoted!".into()),
                level: 75,
                price: 20_000,
            };
            knowledge.promotions.push(Promoter { name: format!("Ruler {city}"), stand, offer });
        }
        let travel = include_str!("../../../../behavior/travel.toml");
        let files = [("test".into(), format!("{travel}\n[pack.supplies]\nfood = 2\nspend = 0.6"))];
        let mut behavior = Behavior::from_sources(&files, &[], knowledge.rules).unwrap();
        setup(&mut knowledge, &mut behavior);
        let shared = Shared {
            knowledge: Rc::new(knowledge),
            home: Some(home.into()),
            vocation: "sorcerer".into(),
            ..Shared::default()
        };
        shared.savings.set(Some(gold));
        shared.people.borrow_mut().sailed(voyage("Eastport", "Westhaven", 1));
        let mut world = World::new(Rc::new(types), shared.knowledge.rules);
        crate::brain::tests::has(&mut world, 200, 100);
        world.stats.level = 75;
        world.stats.free_capacity = 100_000;
        world.inventory[Slot::LeftHand] = Some(Item::new(WAND));
        world.inventory[Slot::Back] = Some(Item::new(BACKPACK));
        world.containers.insert(0, crate::world::Container { capacity: 20, ..Default::default() });
        if !promotions.is_empty() {
            world.containers.get_mut(&0).unwrap().items.push(Item { id: HAM, subtype: Some(2) });
        }
        world.pos = Some(west);
        let mut brain = Brain::new(Rc::new(behavior), Personality::default(), vec![], Rng::seeded(7), shared);
        brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
        brain.clock = || TODAY as f64;
        brain.can_hunt = true;
        brain.in_the_game_since = Some(-100.0);
        brain.think_of_travelling(&world, &hunter(), 1.0);
        assert!(brain.journey.is_none(), "each has its own time for the first thought");
        brain.think_of_travelling(&world, &hunter(), brain.next_travel_thought);
        (brain, world)
    }

    fn thinks_again(brain: &mut Brain, world: &World) {
        let when = brain.next_travel_thought.max(5000.0);
        brain.think_of_travelling(world, &hunter(), when);
    }

    fn errand(brain: &Brain, world: &World) -> Option<Errand> {
        let defs = &brain.behavior;
        shopping::first_errand(world, &brain.shared.knowledge, &brain.pack, &defs.pack, &defs.reflexes, 0.0)
    }

    #[test]
    fn it_only_saves_for_a_ruler_it_can_visit() {
        let (brain, world) = towns("Westhaven", 16_000, 92, 130, &[1]);
        assert_eq!(errand(&brain, &world), None, "it can sail there");
        assert!(brain.journey.is_none());
        let (brain, world) = towns_with("Westhaven", 16_000, 92, 130, &[1], |map, _| {
            map.live_in(&["Westhaven".into()], 30, 0, 30).unwrap();
        });
        assert_eq!(errand(&brain, &world), Some(Errand::Gear));
        let (brain, world) = towns_with("Westhaven", 16_000, 92, 130, &[0], |_, defs| defs.pack.travel = None);
        assert_eq!(errand(&brain, &world), Some(Errand::Gear));
    }

    #[test]
    fn a_villager_never_saves_for_a_mainland_ruler() {
        let (mut brain, mut world) = towns_with("Littleport", 16_000, 92, 130, &[0], |map, _| {
            let mut islands = with_beginners();
            islands.promotions = std::mem::take(&mut map.promotions);
            *map = islands;
        });
        let map = Rc::clone(&brain.shared.knowledge);
        world.pos = Some(map.cities()[map.beginners().unwrap()].temple);
        thinks_again(&mut brain, &world);
        assert!(!brain.pack.shops.saving_for_promotion(&map, world.stats.level));
    }

    #[test]
    fn while_saving_it_can_fill_an_empty_slot_on_the_usual_budget() {
        use ot_data::items::{Gear, WornOn};

        let (mut brain, mut world) = towns("Westhaven", 1_000, 92, 90, &[0]);
        let mut types = items();
        types.set_gear(11, Gear { on: WornOn::Body, worth: 10, line: String::new(), level: 0, vocations: vec![] });
        types.set_gear(12, Gear { on: WornOn::Body, worth: 2, line: String::new(), level: 0, vocations: vec![] });
        world.set_items_for_tests(Rc::new(types));
        assert_eq!(errand(&brain, &world), Some(Errand::Gear));
        world.inventory[Slot::Armor] = Some(Item::new(12));
        assert_eq!(errand(&brain, &world), None);
        world.inventory[Slot::Armor] = None;
        brain.pack.shops.learn_balance(800, 0.0);
        assert_eq!(errand(&brain, &world), None, "500 exceeds the usual 60% share");
    }

    #[test]
    fn waiting_to_set_out_does_not_keep_it_from_going_home() {
        let (mut brain, world) = towns("Eastport", 30_000, 92, 90, &[0]);
        brain.shared.people.borrow_mut().sailed(voyage("Eastport", "Westhaven", 10));
        brain.promotion_at = Some(f64::INFINITY);
        thinks_again(&mut brain, &world);
        assert_eq!(brain.journey.as_ref().unwrap().why, Why::Home);
    }

    #[test]
    fn it_saves_for_promotion_but_still_buys_supplies() {
        let (mut brain, mut world) = towns("Westhaven", 16_000, 92, 130, &[0]);
        assert!(brain.journey.is_none(), "no trip for the better wand");
        world.containers.get_mut(&0).unwrap().items.clear();
        assert_eq!(errand(&brain, &world), None, "no local upgrade either");
        let here = world.pos;
        world.pos = Some(brain.shared.knowledge.cities()[1].temple);
        assert_eq!(errand(&brain, &world), Some(Errand::Food));
        world.pos = here;
        brain.shared.people.borrow_mut().remember_promotion(Promotion { promoted: true, ..Promotion::default() });
        thinks_again(&mut brain, &world);
        assert_eq!(errand(&brain, &world), Some(Errand::Gear));
        assert!(mage("Westhaven", 16_000, 130).0.journey.is_some(), "no promotion on that server");
    }

    #[test]
    fn it_waits_for_town_supplies_level_and_both_fares() {
        for (money, cities, to) in [
            (19_999, &[0][..], None),
            (20_099, &[0], None),
            (20_100, &[1, 0], Some(0)),
            (20_169, &[1], None),
            (20_179, &[1], None),
            (20_180, &[1], Some(1)),
            (20_170, &[1, 0], Some(0)),
        ] {
            let (mut brain, world) = towns("Westhaven", money, 92, 130, cities);
            assert!(brain.journey.is_none(), "it takes its time");
            thinks_again(&mut brain, &world);
            assert_eq!(brain.journey.as_ref().map(|j| j.to), to, "with {money} and {cities:?}");
        }
        let (mut brain, mut world) = towns("Westhaven", 20_180, 92, 90, &[1]);
        world.containers.get_mut(&0).unwrap().items[0].subtype = Some(1);
        thinks_again(&mut brain, &world);
        assert!(brain.journey.is_none(), "it keeps the price of the missing food too");

        let (mut brain, mut world) = towns("Westhaven", 30_000, 92, 90, &[0]);
        brain.trip = Some(0);
        thinks_again(&mut brain, &world);
        assert!(brain.journey.is_none());
        brain.trip = None;
        world.stats.level -= 1;
        thinks_again(&mut brain, &world);
        assert!(brain.journey.is_none());
        world.stats.level += 1;
        world.containers.get_mut(&0).unwrap().items.clear();
        thinks_again(&mut brain, &world);
        assert!(brain.journey.is_none());
    }

    const QUESTION: &str = "Shall I promote you?";

    fn visits_ruler(scripted: bool, replies: &[Option<&str>]) -> (Brain, World) {
        let (mut brain, mut world) = towns_with("Westhaven", 20_100, 92, 90, &[0], |map, _| {
            if !scripted {
                map.promotions[0].offer.done = None;
            }
        });
        // The last meal is eaten on the walk. A coin paid out of the purse
        // must not be charged to the bank when it asks a second time.
        let check_payment = replies.len() > 3;
        let bag = &mut world.containers.get_mut(&0).unwrap().items;
        bag[0].subtype = Some(1);
        if check_payment {
            bag.push(Item::new(COIN));
            brain.pack.shops.learn_balance(20_099, 0.0);
        }
        let lines = ot_game::rules::Lines { already_promoted: Some("Already!"), ..world.rules.lines };
        world.rules = Box::leak(Box::new(ot_game::rules::Rules { lines, ..*world.rules }));
        thinks_again(&mut brain, &world);
        assert_eq!(brain.journey.as_ref().unwrap().why, Why::Promotion(0));
        world.containers.get_mut(&0).unwrap().items.remove(0);
        let here = world.pos.unwrap();
        world.apply(Report::SelfAppear { player_id: 1, can_report_bugs: false }, 0.0, &mut vec![]);
        stands_at(&mut world, here, Some(("Ruler 0", here.offset(1, 0).unwrap())));
        let mut said = Vec::new();
        for tick in 0..160 {
            let now = 5001.0 + f64::from(tick) * 0.25;
            let mut out = vec![];
            brain.tick(&world, now, &mut out);
            for deed in out {
                let Deed::Say(words) = deed else { continue };
                let reply = replies[said.len()];
                if words.text() == "please" && said.len() == 2 && check_payment {
                    world.containers.get_mut(&0).unwrap().items.clear();
                    if scripted {
                        let goal = brain.chooser.current.unwrap();
                        brain.plans[goal].reset(&mut brain.mover, &mut brain.voice);
                    }
                }
                said.push(words);
                if let Some(text) = reply {
                    let heard = Event::Heard {
                        speaker: "Ruler 0".into(),
                        class: Voice::FromNpc,
                        text: text.into(),
                        pos: Some(here),
                        channel: None,
                    };
                    brain.on_events(&world, &[heard], now + 0.05);
                }
            }
        }
        let expected = [
            Speech::Say("hail ruler".into()),
            Speech::ToNpc("advance".into()),
            Speech::ToNpc("please".into()),
            Speech::ToNpc("advance".into()),
            Speech::ToNpc("please".into()),
        ];
        assert_eq!(said, &expected[..replies.len()]);
        assert!(brain.journey.is_none());
        (brain, world)
    }

    fn restart(brain: &Brain) -> Brain {
        Brain::new(Rc::clone(&brain.behavior), Personality::default(), vec![], Rng::seeded(7), brain.shared.clone())
    }

    #[test]
    fn the_rulers_word_is_final_and_only_a_new_promotion_costs_money() {
        for (reply, left) in [("You are promoted!", 100), ("Already!", 20_100)] {
            let (mut brain, mut world) = visits_ruler(true, &[Some("Welcome"), Some(QUESTION), Some(reply)]);
            assert_eq!(brain.pack.shops.balance(), Some(left));
            let state = brain.shared.people.borrow().promotion;
            assert!(state.promoted);
            let news = brain.news();
            assert!(news.iter().any(|line| line == "wants to be promoted and goes to Ruler 0"));
            let story = if left == 100 { "is promoted now" } else { "is already promoted" };
            assert!(news.iter().any(|line| line == story));
            let remembered = crate::memory::Remembered { promotion: state, ..Default::default() };
            let people = crate::brain::temperament::People::remember(remembered, None);
            *brain.shared.people.borrow_mut() = people;
            brain.shared.savings.set(Some(30_000));
            world.containers.get_mut(&0).unwrap().items.push(Item::new(HAM));
            let mut again = restart(&brain);
            again.pack = std::mem::take(&mut again.pack).with_open_bag(0);
            again.next_travel_thought = 1.0;
            again.promotion_at = Some(0.0);
            thinks_again(&mut again, &world);
            assert_eq!(errand(&again, &world), Some(Errand::Gear));
            assert!(!matches!(again.journey.as_ref().map(|j| j.why), Some(Why::Promotion(_))));
        }
    }

    #[test]
    fn silence_after_the_greeting_still_allows_one_question() {
        let (brain, _) = visits_ruler(true, &[None, Some(QUESTION), Some("You are promoted!")]);
        assert!(brain.shared.people.borrow().promotion.promoted);
        let (brain, _) = visits_ruler(true, &[None, None]);
        assert_eq!(brain.pack.shops.balance(), Some(20_100));
        assert_eq!(brain.shared.people.borrow().promotion.retry_at, TODAY + 10800);
    }

    #[test]
    fn it_checks_a_silent_or_interrupted_payment_once_and_books_it_once() {
        for scripted in [false, true] {
            let replies = [Some("Welcome"), Some(QUESTION), None, Some(QUESTION), Some("Already!")];
            let (mut brain, _) = visits_ruler(scripted, &replies);
            assert_eq!(brain.pack.shops.balance(), Some(100));
            assert!(brain.shared.people.borrow().promotion.promoted);
            assert!(brain.news().iter().any(|line| line == "is promoted now"));
        }
    }

    #[test]
    fn an_unanswered_payment_needs_a_fresh_balance() {
        let no_question = [Some("Welcome"), Some(QUESTION), None, None];
        let no_answer = [Some("Welcome"), Some(QUESTION), None, Some(QUESTION), None];
        for replies in [&no_question[..], &no_answer[..]] {
            let (brain, world) = visits_ruler(false, replies);
            let wait = Promotion { promoted: false, retry_at: TODAY + 10800, needs_banker: true };
            assert_eq!(brain.shared.people.borrow().promotion, wait);
            assert_eq!(brain.savings(), None);
            // After a restart the last entry in its diary may predate the visit.
            brain.shared.savings.set(Some(20_100));
            let mut brain = restart(&brain);
            assert_eq!(brain.savings(), None);
            assert_eq!(brain.pack.shops.balance(), None);
            let heard = Event::Heard {
                speaker: "Banker".into(),
                class: Voice::FromNpc,
                text: "Your account balance is 100 gold.".into(),
                pos: world.pos,
                channel: None,
            };
            brain.on_events(&world, &[heard], 5050.0);
            assert_eq!(brain.pack.shops.balance(), Some(100));
            assert!(!brain.shared.people.borrow().promotion.needs_banker);
        }
    }

    #[test]
    fn a_refusal_ends_the_visit_for_hours() {
        for reply in ["Not enough money!", "Come back at a higher level."] {
            let (mut brain, mut world) = visits_ruler(true, &[Some("Welcome"), Some(QUESTION), Some(reply)]);
            world.containers.get_mut(&0).unwrap().items.push(Item::new(HAM));
            assert_eq!(brain.pack.shops.balance(), Some(20_100));
            assert!(!brain.shared.people.borrow().promotion.promoted);
            brain.clock = || (TODAY + 7200) as f64;
            thinks_again(&mut brain, &world);
            assert!(!matches!(brain.journey.take().map(|j| j.why), Some(Why::Promotion(_))));
            brain.clock = || (TODAY + 10801) as f64;
            thinks_again(&mut brain, &world);
            assert_eq!(brain.journey.as_ref().unwrap().why, Why::Promotion(0));
        }
    }

    #[test]
    fn an_hour_after_coming_home_a_rich_mage_sets_out_for_a_better_wand() {
        let (brain, _) = mage("Westhaven", 50_000, 130);
        let trip = brain.journey.clone().unwrap();
        assert_eq!((trip.to, trip.reason.as_str()), (1, "to buy a silver wand"));
    }

    #[test]
    fn a_mage_away_from_home_can_set_out_for_the_wand_too() {
        // Westhaven to Eastport costs 30. From there to Farholm costs 40 + 5.
        let (brain, _) = mage("Farholm", 15_195, 130);
        let trip = brain.journey.clone().unwrap();
        assert_eq!((trip.from, trip.to, trip.reason.as_str()), (0, 1, "to buy a silver wand"));
        assert!(mage("Farholm", 15_194, 130).0.journey.is_none());
        assert_eq!(mage("Eastport", 15_150, 130).0.journey.as_ref().unwrap().reason, "to buy a silver wand");
    }

    #[test]
    fn a_trifle_can_wait_and_the_wand_must_leave_both_fares_and_supplies() {
        assert!(mage("Westhaven", 50_000, 107).0.journey.is_none());
        assert!(mage("Westhaven", 15_189, 130).0.journey.is_none());
        assert!(mage("Westhaven", 15_190, 108).0.journey.is_some());
    }

    #[test]
    fn it_stays_for_a_different_wand_that_improves_it_just_as_much() {
        assert!(wand_shops("Westhaven", 50_000, 130, 130).0.journey.is_none());
        assert!(wand_shops("Westhaven", 50_000, 131, 130).0.journey.is_none());
        assert!(wand_shops("Westhaven", 50_000, 129, 130).0.journey.is_some());
    }

    #[test]
    fn turned_away_by_the_captain_it_leaves_shopping_trips_alone_for_a_few_hours() {
        let (mut brain, mut world) = mage("Westhaven", 50_000, 130);
        let boat = brain.shared.knowledge.boat(0, 1).unwrap().0.clone();
        brain.next_travel_thought = 1201.0 + HOUR;
        world.apply(Report::SelfAppear { player_id: 1, can_report_bugs: false }, 0.0, &mut vec![]);
        stands_at(&mut world, boat.stand, Some((&boat.captain, boat.at)));
        for tick in 0..480 {
            brain.tick(&world, 1201.0 + f64::from(tick) * 0.25, &mut vec![]);
        }
        assert!(brain.journey.is_none());
        assert_eq!(brain.shared.people.borrow().voyages().len(), 1, "no crossing");
        brain.can_hunt = true;
        brain.think_of_travelling(&world, &hunter(), 1201.0 + HOUR);
        assert!(brain.journey.is_none());
        brain.think_of_travelling(&world, &hunter(), 1201.0 + 4.0 * HOUR);
        assert_eq!(brain.journey.as_ref().unwrap().why.name(), "shopping");
    }

    #[test]
    fn back_without_the_wand_it_does_not_set_out_again_at_once() {
        let (mut brain, world) = mage("Westhaven", 50_000, 130);
        let trip = brain.journey.take().unwrap();
        let mut people = brain.shared.people.borrow_mut();
        people.sailed(Voyage { why: trip.why.name().into(), ..voyage("Westhaven", "Eastport", 0) });
        people.sailed(voyage("Eastport", "Westhaven", 0));
        drop(people);
        brain.think_of_travelling(&world, &hunter(), brain.next_travel_thought);
        assert!(brain.journey.is_none());
    }

    #[test]
    fn it_waits_a_day_before_shopping_in_the_same_city_again() {
        for (city, hours, goes) in [("Eastport", 23, false), ("Eastport", 24, true), ("Farholm", 3, true)] {
            let (mut brain, world) = mage("Westhaven", 50_000, 130);
            brain.journey = None;
            let mut people = brain.shared.people.borrow_mut();
            people.sailed(Voyage { why: "shopping".into(), ..voyage("Westhaven", city, hours) });
            people.sailed(voyage(city, "Westhaven", 1));
            drop(people);
            brain.think_of_travelling(&world, &hunter(), brain.next_travel_thought);
            assert_eq!(brain.journey.is_some(), goes);
        }
    }

    #[test]
    fn ashore_it_buys_the_wand_it_came_for_and_puts_it_on() {
        use ot_game::report::ShopOffer;

        let (mut brain, mut world) = mage("Westhaven", 15_190, 130);
        let boat = brain.shared.knowledge.boat(0, 1).unwrap().0.clone();
        world.apply(Report::SelfAppear { player_id: 1, can_report_bugs: false }, 0.0, &mut vec![]);
        stands_at(&mut world, boat.stand, Some((&boat.captain, boat.at)));
        brain.tick(&world, 1201.0, &mut vec![]);
        stands_at(&mut world, boat.ashore, Some(("East", boat.ashore.offset(1, 0).unwrap())));
        brain.next_evaluation = 1202.0;
        let (mut bought, mut worn) = (false, false);
        for tick in 0..120 {
            let now = 1202.0 + f64::from(tick) * 0.25;
            let mut out = vec![];
            brain.tick(&world, now, &mut out);
            for deed in out {
                match deed {
                    Deed::Say(words) if words.text() == world.rules.words.greeting => {
                        brain.pack.shops.npc_spoke("East", "", now + 0.1);
                    }
                    Deed::Say(words) if words.text() == world.rules.words.trade => {
                        let wand = ShopOffer {
                            item_id: NEW_WAND,
                            subtype: 1,
                            name: "silver wand".into(),
                            weight: 1,
                            buy_price: 15_000,
                            sell_price: 0,
                        };
                        world.apply(Report::ShopOpen(vec![wand]), now, &mut vec![]);
                        world.apply(Report::ShopGoods { money: 15_160, sellable: vec![] }, now, &mut vec![]);
                    }
                    Deed::ShopBuy { item_id, amount, .. } => {
                        assert_eq!((item_id, amount, bought), (NEW_WAND, 1, false));
                        bought = true;
                        world.containers.get_mut(&0).unwrap().items.push(Item::new(item_id));
                        world.apply(Report::ShopGoods { money: 160, sellable: vec![] }, now, &mut vec![]);
                    }
                    Deed::MoveThing { item_id: NEW_WAND, to: ot_game::Place::Worn(Slot::LeftHand), .. } => {
                        worn = true;
                        world.inventory[Slot::LeftHand] = world.containers.get_mut(&0).unwrap().items.pop();
                    }
                    _ => {}
                }
            }
        }
        assert!(bought && worn);
        assert_ne!(brain.journey.as_ref().map(|trip| trip.why.name()), Some("shopping"), "it is done here");
        assert_eq!(brain.shared.people.borrow().voyages().last().unwrap().why, "shopping");
    }

    #[test]
    fn a_home_is_the_one_named_or_drawn_from_the_name() {
        let k = islands();
        assert_eq!(home_of(&k, Some("eastport"), 1), Some(1));
        let drawn = home_of(&k, None, 12345);
        assert!(drawn.is_some_and(|home| home < 3) && drawn == home_of(&k, None, 12345));
        assert_eq!(home_of(&Knowledge::default(), Some("eastport"), 1), None);
        let more = with_beginners();
        assert_eq!(home_of(&more, Some("littleport"), 1), Some(3));
        // Without a home in the settings it chooses one of those the guide sends it to.
        let homes = (0..100).map(|i| home_of(&more, None, i << 7).unwrap());
        let count = homes.fold([0; 4], |mut count, home| {
            count[home] += 1;
            count
        });
        assert_eq!(count, [75, 25, 0, 0]);
    }

    #[test]
    fn beginners_choose_a_vocation_and_go_home_or_to_one_of_the_towns_offered() {
        let knowledge = with_beginners();
        let eye = Eye {
            knowledge: &knowledge,
            defs: &DEFS,
            owner: 7,
            city: 3,
            home: 0,
            level: 8,
            vocation: "Druid",
            money: 50_000,
            hunter: &hunter(),
            personality: &Personality::default(),
            voyages: &[],
            friends: &[],
            can_hunt: true,
            hurts: &|_| true,
            wares: &|_, _| panic!("a beginner never shops overseas"),
            today: TODAY,
        };
        let mut rng = Rng::seeded(3);
        assert_eq!(think(&Eye { level: 7, ..eye }, &mut rng), None);
        assert_eq!(think(&Eye { home: 3, ..eye }, &mut rng), None);
        assert_eq!(think(&Eye { vocation: "", ..eye }, &mut rng), None);
        let going = think(&eye, &mut rng).unwrap();
        assert_eq!((going.from, going.to, going.why), (3, 0, Why::GrownUp("druid")));
        assert_eq!(going.reason, "to become a druid");
        let away = Eye { home: 2, ..eye };
        let first = think(&away, &mut rng).unwrap();
        assert!(first.to < 2);
        assert_eq!(think(&away, &mut Rng::seeded(42)), Some(first));
    }

    /// Everything a bot standing at `center` sees: plain ground, itself, and a captain.
    fn stands_at(world: &mut World, center: Position, captain: Option<(&str, Position)>) {
        let me = world.player_id;
        let ground = Item { id: crate::world::tests::GROUND, subtype: None };
        let mut tiles = Vec::new();
        for (dx, dy) in (0..11u16).flat_map(|dx| (0..11u16).map(move |dy| (dx, dy))) {
            let pos = Position::new(center.x + dx - 5, center.y + dy - 5, center.z);
            let mut things = vec![Thing::Item(ground)];
            if pos == center {
                things.push(creature(me, "Me", true, 0));
            } else if let Some((name, _)) = captain.filter(|(_, at)| *at == pos) {
                things.push(creature(0x8000_0001, name, true, 0));
            }
            tiles.push(TileData { pos, things });
        }
        world.apply(Report::MapDescription { center, tiles }, 0.0, &mut Vec::new());
    }

    /// A bot on its way to Eastport. `answers`: whether the NPC takes it there.
    fn boards(knowledge: Knowledge, answers: bool) -> (Vec<Speech>, Brain) {
        let knowledge = Rc::new(knowledge);
        let beginner = knowledge.beginners().is_some();
        let boat = knowledge.boat(knowledge.beginners().unwrap_or(0), 1).unwrap().0.clone();
        let files = [(
            "test".to_string(),
            "[travel.boats]\n[goal.travel]\nplan = \"go\"\nscore = [{ input = \"journey\" }]\n\
             [plan.go]\nsteps = [{ bank = \"deposit\" }, { sail = \"where_it_wants\" }]\n\
             [pack.savings]\npocket = 0\nabove = 0\n"
                .to_string(),
        )];
        let behavior = Behavior::from_sources(&files, &[], knowledge.rules).unwrap();
        let home = if beginner { "Eastport" } else { "Westhaven" };
        let shared = Shared {
            knowledge: Rc::clone(&knowledge),
            home: Some(home.into()),
            vocation: "druid".into(),
            owner: 7,
            ..Shared::default()
        };
        let mut brain = Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared);
        let mut items = item_types();
        let coin = crate::world::tests::NUGGET;
        Rc::make_mut(&mut items).set_name(coin, "gold coin");
        let mut world = World::new(items, knowledge.rules);
        world.apply(Report::SelfAppear { player_id: 0x1000_0001, can_report_bugs: false }, 0.0, &mut Vec::new());
        stands_at(&mut world, boat.stand, Some((&boat.captain, boat.at)));
        if beginner {
            // Enough to deposit and a bank across town. It goes straight to the guide.
            world.stats.level = 8;
            world.inventory[ot_game::Slot::Back] = Some(Item::new(crate::world::tests::OLD_SHOE));
            world.containers.insert(0, crate::world::Container { items: vec![Item::new(coin)], ..Default::default() });
            brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
            brain.in_the_game_since = Some(-100.0);
            assert!(crate::brain::banking::bank(&knowledge, &brain.pack.shops, boat.stand).is_some());
        } else {
            brain.journey = Some(Journey { from: 0, to: 1, why: Why::Curiosity, reason: "to see a city".into() });
        }
        let (mut said, mut out) = (Vec::new(), Vec::new());
        for tick in 0..1200 {
            let now = f64::from(tick) * 0.1;
            brain.tick(&world, now, &mut out);
            if beginner && tick == 0 {
                assert!(!brain.at_a_counter, "no stop at the bank");
                assert_eq!(brain.pack.vocation(), "none");
                assert_eq!(brain.facts(&world).vocation, None);
                assert_eq!(brain.whereabouts(world.pos).journey.unwrap().why, "grown up");
            }
            for deed in out.drain(..) {
                let Deed::Say(speech) = deed else { continue };
                if speech.text() == "yes" && said.len() == boat.replies.len() && answers {
                    stands_at(&mut world, boat.ashore, None);
                    // Even if it thinks of travelling again before Sailing sees the new town.
                    brain.next_evaluation = now;
                } else {
                    let speaker = boat.captain.clone();
                    let (class, text) = (Voice::FromNpc, "Aye?".to_string());
                    let heard = Event::Heard { speaker, class, text, pos: Some(boat.at), channel: None };
                    brain.on_events(&world, &[heard], now + 0.05);
                }
                said.push(speech);
            }
        }
        if beginner && answers {
            assert_eq!(brain.pack.vocation(), "druid");
            let facts = brain.facts(&world);
            assert_eq!(facts.vocation.as_deref(), Some("druid"));
            assert_eq!(facts.from, None, "it did not come by boat");
        }
        (said, brain)
    }

    #[test]
    fn a_beginner_answers_the_guide_in_order_and_remembers_leaving_the_island() {
        let (said, mut brain) = boards(with_beginners(), true);
        assert_eq!(said.iter().map(Speech::text).collect::<Vec<_>>(), ["hi", "yes", "eastport", "druid", "yes"]);
        assert_eq!(brain.journey, None);
        assert_eq!(brain.lasting(), ["left the beginners' island for Eastport as a druid"]);
        let people = brain.shared.people.borrow();
        let [voyage] = people.voyages() else { panic!("one voyage: {:?}", people.voyages()) };
        assert_eq!(
            (voyage.from.as_str(), voyage.to.as_str(), voyage.why.as_str()),
            ("Littleport", "Eastport", "grown up")
        );
    }

    #[test]
    fn a_bot_asks_the_captain_and_remembers_where_it_sailed_and_why() {
        let (said, mut brain) = boards(islands(), true);
        assert_eq!(said.iter().map(Speech::text).collect::<Vec<_>>(), ["hi", "eastport", "yes"]);
        assert_eq!(brain.journey, None);
        assert_eq!(brain.lasting(), ["sailed from Westhaven to Eastport to see a city"]);
        let people = brain.shared.people.borrow();
        let [voyage] = people.voyages() else { panic!("one voyage: {:?}", people.voyages()) };
        assert_eq!(
            (voyage.from.as_str(), voyage.to.as_str(), voyage.why.as_str()),
            ("Westhaven", "Eastport", "curiosity")
        );
    }

    #[test]
    fn a_bot_the_captain_does_not_take_gives_up_after_a_few_tries() {
        let (said, brain) = boards(islands(), false);
        assert_eq!(said.iter().filter(|speech| speech.text() == "yes").count(), usize::from(counter::GREETINGS));
        assert_eq!(brain.journey, None);
        assert!(brain.shared.people.borrow().voyages().is_empty());
    }
}
