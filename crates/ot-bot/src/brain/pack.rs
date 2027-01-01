//! What the bot carries, and what it does about it: it keeps its backpack open as
//! players do, eats when it is not at its best, and takes what it wants out of the
//! bodies of what it killed.
//!
//! All of it happens beside whatever plan is running; only the walk to a body
//! needs the legs, and the hunting step lends them.

use super::gear;
use super::quiver::{self, is_quiver, QUIVER_HAND};
use super::reflexes::{ReflexDefs, BELT, HANDS};
use super::temperament::People;
use crate::knowledge::Knowledge;
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::world::{Container, Entry, Event, Inventory, World};
use ot_data::items::{flag, ItemGroup, ItemKind};
use ot_data::{Arms, ItemTypes, WeaponKind};
use ot_game::report::{Notice, Voice};
use ot_game::rules::FightsWith;
use ot_game::Deed;
use ot_game::{CreatureKind, Item, Place, Position, Rules, Slot};
use std::collections::HashMap;
use std::sync::Arc;

/// So long a thief leaves real players in peace after it had an eye on a body of theirs.
const CONTENT_SECONDS: (f64, f64) = (20.0 * 60.0, 90.0 * 60.0);

/// A thrower takes spears out of bodies while it has fewer than this.
const THROWS_WANTED: u32 = 12;

/// Something carried is addressed like this, whichever bag it is in.
const CARRIED: Place = Place::Anywhere;
/// The inventory slot of the backpack.
pub(crate) const BACK: Slot = Slot::Back;
/// The server answers a request about a container within this long, or not at all.
const ANSWER_SECONDS: f64 = 2.0;
/// A body nobody got round to is forgotten after this long.
const BODY_SECONDS: f64 = 60.0;
/// Bodies further off than this are somebody else's.
const BODY_TILES: u32 = 8;
/// A player this near a hurt monster is taken to be the one fighting it.
const REACH_TILES: u32 = 5;
/// So long after it was last seen the bot remembers a real player, or that a monster is theirs.
const FORGET_SECONDS: f64 = 600.0;
/// After "You are full." there is no point in trying for a while.
const FULL_SECONDS: f64 = 300.0;
/// With nothing to eat, look again after this long.
const NO_FOOD_SECONDS: f64 = 5.0;
/// A body that takes longer than this is not worth it.
const JOB_SECONDS: f64 = 30.0;
/// Full piles of coins that would not change are let be for this long.
const CHANGE_AGAIN_SECONDS: f64 = 300.0;
/// The walk to a body is tried this often.
const WALKS_TO_A_BODY: u8 = 2;
/// And it asks for one so often at most, if it was drawn away in between.
const ASKS_FOR_A_BODY: u8 = 3;
/// The hand a weapon is held in.
const WEAPON_HAND: Slot = Slot::LeftHand;
/// When putting something away or into the quiver came to nothing, it is tried again
/// after a moment, and then after twice as long each time, up to this.
const ARM_AGAIN_SECONDS: f64 = 600.0;
/// So often a thing may stay off before the bot takes it for one it cannot wear. Once
/// says little: a step at the wrong moment, and the server forgets what it was asked.
const REFUSALS: u32 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackDefs {
    /// `None`: bodies are left alone.
    pub loot: Option<Loot>,
    pub collect: Option<super::collect::Limits>,
    /// `None`: the bot does not eat.
    pub eat: Option<Eat>,
    /// `None`: the bot buys nothing.
    pub supplies: Option<Supplies>,
    /// `None`: the bot takes nothing to the bank.
    pub savings: Option<super::banking::Savings>,
    /// What it sets aside for travel and when it will sail for better gear.
    pub travel: Option<super::travel::TravelDefs>,
    /// By vocation, in small letters: what a bot left with nothing to fight
    /// with buys, the first on its list that it can pay for.
    pub weapons: std::collections::HashMap<String, Vec<String>>,
}

/// What a bot likes to leave town with.
#[derive(Clone, Debug, PartialEq)]
pub struct Supplies {
    /// Pieces of food.
    pub food: u32,
    /// Potions, of the kinds the heal reflex drinks.
    pub potions: u32,
    /// Potions that give mana, for a bot that fights with a wand.
    pub mana_potions: u32,
    /// Arrows or bolts, for a bot that has a bow or crossbow: what it likes to
    /// leave town with, enough for a whole hunt.
    pub ammo: u32,
    /// The fewest worth buying for: with money for less than brings its quiver
    /// to this, an archer buys none and fights with something that lasts.
    pub ammo_least: u32,
    pub ammo_price: u32,
    pub ammo_upgrade_level: u32,
    pub area_ammo: Arc<[String]>,
    /// The share of the money at hand that one visit to a shop may cost.
    pub spend: f64,
    /// What a bot without a backpack buys to carry its things in: names, the
    /// first the shop has.
    pub bag: Vec<String>,
}

/// Whether a bot can fight with what it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Armed {
    Ready,
    /// A bow or crossbow, and nothing to shoot with it.
    Empty,
    /// Bare hands.
    Not,
}

/// What a bot should have on it before it goes anywhere, and what it has of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kit {
    pub bag: bool,
    pub armed: Armed,
    /// Pieces of food.
    pub food: u32,
    /// It has a bow or crossbow it would fight with.
    pub archer: bool,
}

impl Kit {
    /// What is missing, in words; empty when nothing is.
    pub fn missing(&self) -> String {
        let mut missing = Vec::new();
        if !self.bag {
            missing.push("no backpack");
        }
        match self.armed {
            Armed::Ready => {}
            Armed::Empty => missing.push("nothing to shoot with"),
            Armed::Not if self.archer => missing.push("nothing to shoot with"),
            Armed::Not => missing.push("no weapon"),
        }
        if self.food == 0 {
            missing.push("no food");
        }
        missing.join(", ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loot {
    /// Item names, in lower case, to take regardless of price.
    pub take: Vec<String>,
    /// Ounces to keep free when taking things from bodies.
    pub free_ounces: u32,
    /// Food is taken from bodies while the bot carries fewer pieces than this.
    pub food: u32,
    /// Anything else a shop the bot knows pays at least this much for is taken, and
    /// sold in town. `None`: nothing is taken to be sold.
    pub worth: Option<u32>,
    /// Item names, in lower case, that are never sold.
    pub keep: Vec<String>,
}

impl Loot {
    pub fn has_room(&self, world: &World) -> bool {
        world.stats.free_capacity / 100 >= self.free_ounces
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Eat {
    /// The shortest and the longest time between two bites, in seconds.
    pub every: (f64, f64),
}

/// Whose a body is that the bot means to look into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Whose {
    /// A monster it has killed, or its share of the hunt.
    #[default]
    Own,
    /// A player it has beaten itself, and may take from.
    Beaten,
    /// A player who fell while it hunted them.
    Prey,
    /// Somebody else's monster, which it had an eye on.
    Others,
    /// It just lay there, with nobody about.
    Found,
}

impl Whose {
    fn is_its_own(self) -> bool {
        matches!(self, Whose::Own | Whose::Beaten | Whose::Prey)
    }
}

/// What the bot is fighting.
#[derive(Clone, Copy, Debug)]
struct Watched {
    id: u32,
    at: Position,
    /// Whether its kind ever carries anything, and whether it is a player.
    drops: bool,
    player: bool,
    /// How many bodies lay there.
    below: usize,
    /// Only for a monster seen from full health with nobody else in sight.
    alone_until: Option<f64>,
}

/// Which of the bodies on a tile is meant. The tile alone does not say: others fall there
/// too, and the newest lies on top.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pile {
    /// How many bodies lay there when the bot last looked.
    there: usize,
    /// How many of them lie on top of the one that is meant; `None` until that has fallen.
    above: Option<usize>,
}

impl Pile {
    /// For a body about to fall where so many lie already.
    fn on(below: usize) -> Self {
        Self { there: below, above: None }
    }

    /// Looks again: so many lie there now. Returns whether it is still clear which one is
    /// meant. When one of several is gone, nobody can say which.
    fn looks(&mut self, now_there: usize) -> bool {
        let before = std::mem::replace(&mut self.there, now_there);
        match self.above {
            None if now_there <= before => true,
            None => {
                self.above = Some(0);
                now_there == before + 1
            }
            Some(above) => {
                self.above = Some(above + now_there.saturating_sub(before));
                now_there >= before
            }
        }
    }
}

/// A body it means to look into, and since when: a time still to come means not before.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lies {
    at: Position,
    since: f64,
    whose: Whose,
    pile: Pile,
    /// A share kept by a companion has no witnessed time of death.
    owned_until: Option<f64>,
}

/// A bag inside a body may look just like the backpack the bot wears.
#[derive(Clone, Copy, Debug)]
struct Opening {
    number: u8,
    item: u16,
    since: f64,
    in_body: bool,
}

impl Opening {
    fn opened(self, world: &World) -> Option<&Container> {
        world
            .containers
            .get(&self.number)
            .filter(|c| (!self.in_body || c.has_parent) && c.item.is_some_and(|it| it.id == self.item))
    }
}

/// A body being seen to.
#[derive(Debug, Default)]
struct Job {
    at: Position,
    whose: Whose,
    pile: Pile,
    since: f64,
    /// How often the bot set out for it.
    walks: u8,
    asked: Option<Opening>,
    /// The body is open under this number.
    open: Option<u8>,
    /// From the body down, the open bags and the next bag to try in each parent.
    bags: Vec<Opening>,
    searched: [usize; 2],
    told: bool,
    /// What is on its way into the backpack: how many of it were in the body, the item,
    /// since when, and how many of it are meant for a shop.
    moving: Option<(u32, u16, f64, u32)>,
    /// For sales and dear finds, how many were in the bag before the move.
    in_bag: Option<u32>,
    /// Things left alone after a failed or partial move.
    stuck: Vec<u16>,
    /// Wait for a place to open before trying to take anything.
    dropping: Option<f64>,
    /// Keep the freed place for another valuable item if a move fails.
    made_room: bool,
    /// How many things were in it when the bot last looked.
    held: Option<usize>,
    /// Taken on the first loss, even when it is unclear who took the loot.
    owned_until: Option<f64>,
    visitor_id: Option<u32>,
    /// Whether it has taken a step since it asked, and how often it has asked.
    moved: bool,
    asks: u8,
}

impl Job {
    /// Anybody else who could have reached the open body makes blame uncertain.
    fn visitor<'a>(&mut self, world: &'a World) -> Option<&'a str> {
        let mut near = world.visible_creatures().filter(|c| {
            c.kind == CreatureKind::Player
                && c.id != world.player_id
                && c.pos.z == self.at.z
                && c.pos.distance(self.at) <= 1
        });
        let Some(one) = near.next() else {
            // A later arrival cannot explain a loss already seen in an earlier frame.
            let body = self.open.and_then(|number| world.containers.get(&number));
            if self.moving.is_none() && self.held.zip(body).is_some_and(|(held, body)| body.items.len() < held) {
                self.owned_until = None;
            }
            return None;
        };
        if near.next().is_some() {
            self.owned_until = None;
            return None;
        }
        if self.visitor_id.replace(one.id).is_some_and(|id| id != one.id)
            || one.name.is_empty()
            || crate::world::our_party(one.party_shield)
            || world.unknown_party.contains(&one.id)
            || world.frame_party.iter().any(|(name, _)| name.eq_ignore_ascii_case(&one.name))
        {
            self.owned_until = None;
        }
        Some(&one.name)
    }

    fn expired(&self, now: f64) -> bool {
        now - self.since > if self.whose == Whose::Prey { 40.0 } else { JOB_SECONDS }
    }

    fn close_bags(&mut self, out: &mut Vec<Deed>) {
        out.extend(self.bags.drain(..).rev().map(|bag| Deed::CloseContainer(bag.number)));
    }

    fn next_bag(&mut self, world: &World, body: &Container) -> Option<(u8, u16)> {
        if self.whose != Whose::Prey {
            return None;
        }
        // Count bags, not slots: taking a thing shifts the slots, and two
        // bags side by side may have the same item number.
        let seen = self.searched.get_mut(self.bags.len())?;
        let mut bags = body.items.iter().enumerate().filter(|(_, it)| is_container(world, it.id));
        let (slot, item) = bags.nth(*seen)?;
        *seen += 1;
        Some((slot as u8, item.id))
    }

    /// It opened nothing, or closed again. Whoever was drawn away meanwhile asks once more:
    /// the server opens a body only for one who stands beside it. Returns whether it does.
    fn asks_again(&mut self) -> bool {
        let again = self.moved && self.asks < ASKS_FOR_A_BODY;
        if again {
            (self.asked, self.open, self.moving, self.held) = (None, None, None, None);
            self.searched = [0; 2];
        }
        again
    }
}

fn alone_on_floor(world: &World, at: Position) -> bool {
    !world.visible_creatures().any(|c| c.kind == CreatureKind::Player && c.id != world.player_id && c.pos.z == at.z)
}

/// A thing on its way from the backpack onto the bot, or back.
#[derive(Debug)]
struct Arming {
    /// What the bot wore and had in the backpack when it asked, and when that was.
    wore: Inventory,
    had: Vec<Item>,
    at: f64,
    /// The item, and where it goes if it is being put on.
    item: u16,
    putting_on: Option<Slot>,
    /// Better equipment, with the old piece meant for a shop.
    upgrade: bool,
}

/// What a thief sees when it looks round.
pub struct Look<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    /// What the bot itself is fighting.
    pub target: Option<u32>,
    /// Where the real players in sight stand, and which monsters are plainly theirs.
    pub real: &'a [Position],
    pub theirs: &'a [u32],
}

/// A real player, or a monster one has had a hand in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Theirs {
    /// They were at it before the bot was, and not only near it.
    plainly: bool,
    /// It is a real player themselves.
    player: bool,
    /// When it was last seen, and where it last was alive.
    seen: f64,
    at: Option<Position>,
}

/// What a thief has just made out for itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Marked {
    pub bodies: usize,
    /// One of them is of a real player's hunt.
    pub of_real: bool,
}

#[derive(Debug, Default)]
pub struct Pack {
    /// Who appeared to take loot and whether this body can count for a grudge.
    pub(super) robbed_by: Option<(String, bool)>,
    pub(super) grudges: bool,
    /// It has just taken something out of a body that was not its own: out of which one.
    pub stole: Option<u64>,
    /// Better equipment it has just put on, and what that took the place of.
    pub dressed: Option<(u16, Option<u16>)>,
    /// Whether it has time for bodies that are not its own, on this step.
    free: bool,
    /// Whether it may look into what is left of players it has not beaten itself.
    players_too: bool,
    /// How many bodies it has seen to: the number of the one it is at.
    body: u64,
    /// The number of the open backpack.
    pub(super) bag: Option<u8>,
    asked: Option<(u8, f64)>,
    next_try: Option<f64>,
    next_meal: f64,
    /// What is being fought, where it was last seen, whether its kind ever carries
    /// anything, whether it is a player, and how many bodies lay there.
    watched: Option<Watched>,
    /// Where things the bot killed lie, and since when. A thief's finds are
    /// entered with a time still to come: not before then.
    bodies: Vec<Lies>,
    /// Monsters that others are fighting, where each was last seen, and how many bodies
    /// lay there: a thief's list.
    spied: Vec<(u32, Position, usize)>,
    /// Real players, and monsters one has had a hand in. They stay theirs, whoever fights them
    /// later, and also when the thief forgets the rest.
    of_real: HashMap<u32, Theirs>,
    /// Which fights are its own, whatever it is doing.
    fights: super::hunting::OwnFights,
    job: Option<Job>,
    /// Leave these on the floor until we see that they are gone.
    pub(super) dropped: std::collections::BTreeMap<(Position, u16), f64>,
    /// What lies about, whoever killed it.
    lying: super::bodies::Bodies,
    /// Nobody's hands are faster than this.
    hands_free_at: f64,
    /// A weapon or its ammunition is being moved: what the bot wore when it
    /// asked, when, and the item if it was being put on.
    arming: Option<Arming>,
    no_arming_until: f64,
    /// What came to nothing last, and how many times in a row.
    in_vain: (u16, u32),
    /// The worn quiver was asked to open: under which number, and when.
    quiver_asked: Option<(u8, f64)>,
    /// What was in the quiver when it was last seen open.
    last_quiver: Option<Container>,
    next_quiver_try: f64,
    /// Coins are being changed: how many full piles there were, and when.
    changing: Option<(u16, usize, f64)>,
    next_change: f64,
    /// What the server would not let the bot put on: not for its level or vocation.
    unwearable: Vec<u16>,
    area_ammo: Arc<[String]>,
    /// The bot's vocation, in small letters, and so the kind of weapon it
    /// would rather fight with.
    vocation: String,
    /// When the server was last asked something it may answer in words.
    last_request: f64,
    /// What the bot remembers about its errands at shops.
    pub shops: super::shopping::Memory,
    pub(super) depot: super::depot::State,
    pub(super) kept: Option<(u16, u32)>,
    pub(super) prey_find: Option<u16>,
    /// Those it hunts with take turns with the bodies.
    pub band: Option<(std::rc::Rc<std::cell::RefCell<super::band::Bands>>, u32)>,
    /// Windows that may still open after the bot has turned away.
    late: Vec<Opening>,
}

impl Pack {
    pub fn on_events(&mut self, events: &[Event], rules: &Rules, now: f64) {
        for event in events {
            match event {
                Event::SelfMoved { .. } => {
                    if let Some(job) = self.job.as_mut() {
                        job.moved = true;
                    }
                }
                Event::Message { class: Notice::Small, text } if text == rules.lines.full => {
                    self.next_meal = now + FULL_SECONDS;
                }
                // Any stranger can ask for a trade and call it off.
                Event::Message { class: Notice::Small, text } if text == rules.lines.trade_cancelled => {}
                Event::Message { class: Notice::Small, .. } if self.depot.at_booth() => self.depot.refused = true,
                // What is in the bank outlives the bot; the rest it must look at anew.
                Event::Died => {
                    let balance = self.shops.balance();
                    let sales = std::mem::take(&mut self.shops.sales);
                    *sales.borrow_mut() = Default::default();
                    let depot = std::mem::take(&mut self.depot);
                    *self = Self::of(&self.vocation);
                    self.depot = depot;
                    self.shops.sales = sales;
                    if let Some(balance) = balance {
                        self.shops.learn_balance(balance, f64::NEG_INFINITY);
                    }
                }
                // Somebody greets an NPC, aloud as one does: it is theirs for a while.
                Event::Heard { class: Voice::Say, text, speaker, .. }
                    if text.trim().eq_ignore_ascii_case(rules.words.greeting) =>
                {
                    self.shops.somebody_greeted(speaker, now);
                }
                Event::Heard { class: Voice::FromNpc, text, speaker, .. } => {
                    self.shops.npc_spoke(speaker, text, now);
                    if let Some(balance) = super::banking::account(&rules.lines, text, self.shops.balance()) {
                        self.shops.learn_balance(balance, now);
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn window(&self, world: &World) -> Option<u8> {
        let body = self.job.as_ref().and_then(|job| job.asked.map(|ask| ask.number).or(job.open));
        let quiver = self.quiver_asked.map(|(number, _)| number);
        free_number(world, [body, quiver], &self.late)
    }

    pub(super) fn expect_late(&mut self, number: u8, item: u16, now: f64) {
        self.late.push(Opening { number, item, since: now, in_body: false });
    }

    /// Whether something is on its way out of a body, and the server has not answered yet.
    pub fn is_taking(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.moving.is_some())
    }

    /// The pack of a bot of this vocation.
    pub fn of(vocation: &str) -> Self {
        Self { vocation: vocation.to_lowercase(), ..Self::default() }
    }

    pub fn vocation(&self) -> &str {
        &self.vocation
    }

    pub fn set_vocation(&mut self, vocation: &str) {
        if !self.vocation.eq_ignore_ascii_case(vocation) {
            self.vocation = vocation.to_lowercase();
            self.unwearable.clear();
        }
    }

    /// In the middle of taking this out of a body, for tests.
    #[cfg(test)]
    pub(crate) fn takes_since(&mut self, at: Position, item: u16, now: f64) {
        self.job = Some(Job { at, open: Some(1), since: now, moving: Some((1, item, now, 1)), ..Job::default() });
    }

    #[cfg(test)]
    pub(crate) fn with_a_body(mut self, at: Position, own: bool) -> Self {
        let whose = if own { Whose::Own } else { Whose::Others };
        self.bodies.push(Lies { at, since: 0.0, whose, pile: Pile::default(), owned_until: None });
        self
    }

    /// For tests: the backpack is open under this number.
    #[cfg(test)]
    pub(crate) fn with_open_bag(mut self, number: u8) -> Self {
        self.bag = Some(number);
        self
    }

    #[cfg(test)]
    pub(crate) fn refused(&mut self, item: u16) {
        self.unwearable.push(item);
    }

    /// What the server would not let the bot put on.
    pub fn refused_items(&self) -> &[u16] {
        &self.unwearable
    }

    /// Whether the server would not let the bot put this on.
    pub fn refuses(&self, item: u16) -> bool {
        self.unwearable.contains(&item)
    }

    pub fn set_supplies(&mut self, defs: &PackDefs) {
        self.depot.limits = defs.collect;
        self.area_ammo = defs.supplies.as_ref().map(|s| Arc::clone(&s.area_ammo)).unwrap_or_default();
    }

    pub(super) fn can_use(&self, world: &World, item: u16) -> bool {
        if self.refuses(item) {
            return false;
        }
        let Some(arms) = world.item_types().arms(item) else { return true };
        if world.items().gear(item).is_some_and(|g| !gear::fits(world, self.vocation(), g)) {
            return false;
        }
        let ammo = arms.kind == WeaponKind::Ammunition;
        if (ammo || thrown(arms)) && arms.level > u32::from(world.stats.level) {
            return false;
        }
        !ammo || !self.area_ammo.iter().any(|name| name.eq_ignore_ascii_case(world.items().name(item)))
    }

    /// Keeps the backpack open: that is how the bot knows what it carries.
    pub fn tick(&mut self, world: &World, knowledge: &Knowledge, now: f64, rng: &mut Rng, out: &mut Vec<Deed>) {
        self.dropped.retain(|(at, id), since| {
            now - *since <= ANSWER_SECONDS
                || is_full(world, *at)
                || world
                    .tiles
                    .get(at)
                    .is_none_or(|tile| tile.iter().any(|entry| matches!(entry, Entry::Item(item) if item.id == *id)))
        });
        if let Some(i) = self.late.iter().position(|ask| ask.opened(world).is_some()) {
            if self.hands_free(now) && now >= self.depot.next_request {
                out.push(Deed::CloseContainer(self.late.remove(i).number));
                self.depot.asks(now, rng);
            }
            return;
        }
        self.late.retain(|ask| now - ask.since <= 10.0);
        let Some(bag) = world.inventory[BACK] else { return };
        if self.bag.is_some_and(|number| !world.containers.contains_key(&number)) {
            self.bag = None;
        }
        // A body it has walked away from keeps its hands no longer than any other.
        if self.job.as_ref().is_some_and(|job| job.expired(now)) {
            self.drop_job(out);
        }
        if self.bag.is_some() {
            self.look_into_the_quiver(world, now, rng, out);
            self.arm(world, knowledge, now, rng, out);
            self.change_coins(world, now, rng, out);
            return;
        }
        if let Some((number, at)) = self.asked {
            let opened = world.containers.get(&number).is_some_and(|c| c.item.is_some_and(|item| item.id == bag.id));
            if opened {
                (self.bag, self.asked) = (Some(number), None);
            } else if now - at > ANSWER_SECONDS {
                // No answer, or it was open already and this closed it: once more.
                self.expect_late(number, bag.id, at);
                (self.asked, self.next_try) = (None, Some(now + rng.range(1.0, 3.0)));
            }
            return;
        }
        // Not the very moment it arrives.
        let next_try = *self.next_try.get_or_insert_with(|| now + rng.range(2.0, 6.0));
        if now < next_try || !self.hands_free(now) {
            return;
        }
        let Some(number) = self.window(world) else { return };
        out.push(Deed::UseItem { at: Place::Worn(BACK), item_id: bag.id, index: number });
        self.asked = Some((number, now));
        self.asks(now, rng);
    }

    /// Makes one coin of the next kind out of a full pile, as players do: a bag full
    /// of gold holds nothing else.
    fn change_coins(&mut self, world: &World, now: f64, rng: &mut Rng, out: &mut Vec<Deed>) {
        let things = &world.rules.things;
        let worth = |item: &Item| {
            let name = world.items().name(item.id).to_lowercase();
            things.coins.iter().find(|(coin, _)| *coin == name).map(|(_, worth)| *worth)
        };
        let changes = |item: &Item| {
            let next = worth(item).filter(|_| item.count() == things.pile).map(|worth| worth * things.pile);
            next.is_some_and(|next| things.coins.iter().any(|(_, worth)| *worth == next))
        };
        if !things.coins_change || now < self.next_change {
            return;
        }
        // Counted by kind: a pile of gold gone may make a full pile of platinum.
        let piles_of = |id: u16| self.carried(world).iter().filter(|item| item.id == id && changes(item)).count();
        if let Some((id, before, since)) = self.changing {
            let piles = piles_of(id);
            if piles >= before && now - since <= ANSWER_SECONDS {
                return;
            }
            self.changing = None;
            self.next_change = now + if piles < before { rng.range(0.5, 1.5) } else { CHANGE_AGAIN_SECONDS };
            return;
        }
        if self.job.is_some() || self.arming.is_some() || !self.hands_free(now) {
            return;
        }
        let Some((at, item)) = self.pile_of(world, changes) else { return };
        out.push(Deed::UseItemWith { from: at, from_item_id: item.id, to: at, to_item_id: item.id });
        self.changing = Some((item.id, piles_of(item.id), now));
        // Servers let a second go by after this one.
        self.asks_and_waits(now, rng.range(1.2, 2.2));
    }

    /// Keeps the worn quiver open: that is how the bot knows how many are left.
    fn look_into_the_quiver(&mut self, world: &World, now: f64, rng: &mut Rng, out: &mut Vec<Deed>) {
        let Some((slot, worn)) = quiver::worn(world.item_types(), &world.inventory) else { return };
        if let Some(open) = quiver::open(world) {
            if self.last_quiver.as_ref() != Some(open) {
                self.last_quiver = Some(open.clone());
            }
            self.quiver_asked = None;
            return;
        }
        if let Some((_, at)) = self.quiver_asked {
            // No answer, or it was open unseen and this closed it: once more.
            if now - at > ANSWER_SECONDS {
                (self.quiver_asked, self.next_quiver_try) = (None, now + rng.range(1.0, 3.0));
            }
            return;
        }
        if self.job.is_some() || self.arming.is_some() || now < self.next_quiver_try || !self.hands_free(now) {
            return;
        }
        let asked = [self.asked.map(|(number, _)| number), None];
        let Some(number) = free_number(world, asked, &self.late) else { return };
        out.push(Deed::UseItem { at: Place::Worn(slot), item_id: worn.id, index: number });
        self.quiver_asked = Some((number, now));
        self.asks(now, rng);
    }

    /// What is in the quiver, as far as the bot knows: in one it put away is still what
    /// was in it. `None` for one it has not looked into yet.
    pub(super) fn quiver<'a>(&'a self, world: &'a World) -> Option<&'a Container> {
        let put_away = || quiver::worn(world.item_types(), &world.inventory).is_none();
        quiver::open(world).or_else(|| self.last_quiver.as_ref().filter(|_| put_away()))
    }

    /// A purchase can land inside the stowed quiver. Wear it and look again.
    pub(super) fn bought_ammo(&mut self, world: &World) {
        if quiver::worn(world.item_types(), &world.inventory).is_none() {
            self.last_quiver = None;
        }
    }

    /// A new quiver is empty: no need to look.
    pub(super) fn bought_quiver(&mut self) {
        self.last_quiver = Some(Container::default());
    }

    /// Whether the bot has a quiver it may use, worn or in the backpack.
    pub fn has_quiver(&self, world: &World) -> bool {
        self.at_hand(world).any(|item| is_quiver(world.item_types(), item.id) && !self.refuses(item.id))
    }

    /// Sees to it that a bot holds the weapon it would fight with, and has its
    /// arrows in the belt: one thing at a time, as hands do it.
    fn arm(&mut self, world: &World, knowledge: &Knowledge, now: f64, rng: &mut Rng, out: &mut Vec<Deed>) {
        if let Some(Arming { wore, had, at, item, putting_on, upgrade }) = &self.arming {
            let moved = match *putting_on {
                Some(slot) => world.inventory[slot].is_some_and(|worn| worn.id == *item),
                // Arrows that go into the quiver only leave the backpack.
                None => world.inventory != *wore || self.carried(world) != had.as_slice(),
            };
            if moved {
                if putting_on.is_some() {
                    self.depot.fetched.retain(|id| id != item);
                }
                // The old piece is for the shop now, and the new one is not.
                if let (true, Some(slot)) = (*upgrade, *putting_on) {
                    let old = wore[slot].map(|piece| piece.id);
                    self.shops.no_longer_for_sale(*item);
                    self.dressed = Some((*item, old));
                    if let Some(old) = old {
                        self.shops.took_to_sell(old, 1);
                    }
                }
                (self.arming, self.in_vain) = (None, (0, 0));
            } else if now - *at > ANSWER_SECONDS {
                let times = if self.in_vain.0 == *item { self.in_vain.1 + 1 } else { 1 };
                self.in_vain = (*item, times);
                if putting_on.is_some() && times >= REFUSALS {
                    // Not for its level or vocation: something else may do.
                    self.unwearable.push(*item);
                    if !self.depot.fetched.contains(item) {
                        // After a restart a valuable piece may have come from the box.
                        let find = self.depot.limits.zip(knowledge.values.get(item));
                        let valuable = find.is_some_and(|(limit, v)| v.equipment && v.effort > limit.effort);
                        if world.rules.depot.is_some() && valuable {
                            self.depot.fetched.push(*item);
                        } else if *upgrade && self.shops.for_sale(*item) == 0 {
                            self.shops.took_to_sell(*item, 1);
                        }
                    }
                    self.in_vain = (0, 0);
                } else {
                    let wait = rng.range(1.0, 3.0) * f64::from(1u32 << (times - 1).min(10));
                    self.no_arming_until = now + wait.min(ARM_AGAIN_SECONDS);
                }
                self.arming = None;
            }
            return;
        }
        if self.job.is_some() || !self.hands_free(now) {
            return;
        }
        let Some((number, bag)) = self.bag.and_then(|number| Some((number, world.containers.get(&number)?))) else {
            return;
        };
        let free = usize::from(bag.capacity).saturating_sub(bag.items.len());
        let prefers = prefers(world.rules, &self.vocation);
        let pile = world.rules.things.pile;
        let fighting = self.watched.is_some_and(|foe| world.creatures.contains_key(&foe.id));
        let step = arming(
            world.item_types(),
            &world.inventory,
            number,
            &bag.items,
            free,
            self.quiver(world),
            &|id| self.can_use(world, id),
            prefers,
            pile,
            fighting,
        );
        // What came to nothing waits a while; anything else need not.
        let waits = |item: u16| now < self.no_arming_until && self.in_vain.0 == item;
        if let Some((request, putting_on)) = step {
            let Deed::MoveThing { item_id: item, .. } = request else { return };
            if waits(item) {
                return;
            }
            out.push(request);
            let had = bag.items.clone();
            self.arming = Some(Arming { wore: world.inventory, had, at: now, item, putting_on, upgrade: false });
            self.asks(now, rng);
            return;
        }
        if fighting {
            return;
        }
        if let Some((index, slot)) = gear::best(world, &self.vocation, &self.unwearable, &bag.items, free > 0) {
            let (item, from) = (bag.items[index], Place::Held { container: number, index: index as u8 });
            if waits(item.id) {
                return;
            }
            out.push(Deed::MoveThing { from, item_id: item.id, to: Place::Worn(slot), count: 1 });
            self.arming = Some(Arming {
                wore: world.inventory,
                had: Vec::new(),
                at: now,
                item: item.id,
                putting_on: Some(slot),
                upgrade: true,
            });
            self.asks(now, rng);
        }
    }

    /// Count a put-away quiver from the last look inside it, just as when choosing a bow.
    pub fn shots(&self, world: &World, kind: &str) -> u32 {
        let quiver = self.quiver(world).filter(|_| self.has_quiver(world));
        let arrows = quiver.into_iter().flat_map(|open| &open.items);
        let fits = |item: &&Item| {
            world.item_types().arms(item.id).is_some_and(|arms| is_ammo(arms, kind)) && self.can_use(world, item.id)
        };
        world.inventory.items().chain(self.carried(world)).chain(arrows).filter(fits).map(Item::count).sum()
    }

    /// What the bot's bow or crossbow shoots ("arrow", "bolt"), for a bot that
    /// would fight with one. Things in `not_these` places of the backpack are
    /// left out of the reckoning (what is only carried to be sold).
    pub fn shoots(&self, world: &World, for_sale: impl Fn(u16) -> bool) -> Option<String> {
        let own: Vec<Item> = self.carried(world).iter().copied().filter(|item| !for_sale(item.id)).collect();
        let (items, prefers) = (world.item_types(), prefers(world.rules, &self.vocation));
        let choice = weapon(items, &world.inventory, &own, self.quiver(world), &|id| self.can_use(world, id), prefers);
        if let Some(kind) = choice.and_then(|choice| choice.arms.ammo.clone()) {
            return Some(kind);
        }
        // An archer that has taken up something else for want of arrows still wants them.
        let held = HANDS.iter().filter_map(|slot| world.inventory[*slot].as_ref());
        let bows = held.chain(&own).filter(|item| !self.unwearable.contains(&item.id));
        let mut kinds = bows.filter_map(|item| items.arms(item.id).filter(|a| fights(a.kind))?.ammo.clone());
        kinds.next().filter(|_| prefers == Some(WeaponKind::Distance))
    }

    /// The kind of weapon the bot would fight with right now, if it has one
    /// that is of use: a blade, a wand, something thrown or shot.
    pub fn fights_with(&self, world: &World) -> Option<WeaponKind> {
        let own: Vec<Item> = self.carried(world).iter().copied().filter(|i| self.shops.for_sale(i.id) == 0).collect();
        let prefers = prefers(world.rules, &self.vocation);
        let can_use = |id| self.can_use(world, id);
        let choice = weapon(world.item_types(), &world.inventory, &own, self.quiver(world), &can_use, prefers)?;
        choice.loaded.then_some(choice.arms.kind)
    }

    /// How many of what it throws the bot has left, when what it fights with
    /// is thrown (spears and the like): every throw may be the last of one.
    pub fn throws_left(&self, world: &World) -> Option<u32> {
        let items = world.item_types();
        let own: Vec<Item> = self.carried(world).iter().copied().filter(|i| self.shops.for_sale(i.id) == 0).collect();
        let choice = weapon(
            items,
            &world.inventory,
            &own,
            self.quiver(world),
            &|id| self.can_use(world, id),
            prefers(world.rules, &self.vocation),
        )?;
        let left = world
            .inventory
            .items()
            .chain(&own)
            .filter(|item| items.arms(item.id).is_some_and(thrown) && self.can_use(world, item.id));
        (choice.loaded && thrown(choice.arms)).then(|| left.map(Item::count).sum())
    }

    /// What the bot has of the things it should not be without.
    pub fn kit(&self, world: &World, knowledge: &Knowledge) -> Kit {
        let items = world.item_types();
        // A bow it only carries to sell is not its weapon.
        let own: Vec<Item> = self.carried(world).iter().copied().filter(|i| self.shops.for_sale(i.id) == 0).collect();
        let bag = self.bag.and_then(|number| world.containers.get(&number));
        let room = bag.is_some_and(|bag| bag.items.len() < usize::from(bag.capacity));
        let all = weapons(
            items,
            &world.inventory,
            &own,
            self.quiver(world),
            &|id| self.can_use(world, id),
            prefers(world.rules, &self.vocation),
        );
        let held = |loaded: bool| all.iter().any(|(_, w)| w.carried.is_none() && w.loaded == loaded);
        let armed = match all.iter().max_by_key(|(worth, _)| *worth).map(|(_, choice)| choice) {
            Some(choice) if choice.loaded && (choice.carried.is_none() || room || held(true)) => Armed::Ready,
            // What it would use is in a backpack too full to put the empty bow into.
            Some(choice) if choice.loaded && !held(false) => Armed::Ready,
            Some(_) if held(false) => Armed::Empty,
            _ => Armed::Not,
        };
        let food = self.food_at_hand(world, knowledge);
        let archer = self.shoots(world, |item| self.shops.for_sale(item) > 0).is_some();
        Kit { bag: world.inventory[BACK].is_some(), armed, food, archer }
    }

    fn food_at_hand(&self, world: &World, knowledge: &Knowledge) -> u32 {
        self.at_hand(world).filter(|item| knowledge.food(item.id).is_some()).map(Item::count).sum()
    }

    /// What is in the backpack, as far as the bot has seen.
    pub fn carried<'a>(&self, world: &'a World) -> &'a [ot_game::Item] {
        self.bag.and_then(|number| world.containers.get(&number)).map_or(&[], |c| c.items.as_slice())
    }

    /// Whether the backpack is open, so that what is in it is known.
    pub fn knows_its_bag(&self, world: &World) -> bool {
        self.bag.is_some_and(|number| world.containers.contains_key(&number))
    }

    /// Something better than what it wears, unless it has one like it already.
    pub(super) fn is_better(&self, world: &World, item: u16) -> bool {
        !self.refuses(item)
            && !self.carried(world).iter().any(|own| own.id == item)
            && gear::improves(world, &self.vocation, item).is_some()
    }

    /// Something worth talking about must improve a piece it already has.
    pub(super) fn worth_telling(&self, world: &World, defs: &PackDefs, item: u16) -> bool {
        let Some(travel) = defs.travel else { return false };
        gear::improves(world, &self.vocation, item)
            .is_some_and(|(slot, gain)| world.inventory[slot].is_some() && gain >= travel.gear_points)
    }

    /// What the bot would take from a body just to sell. The second of what it wears is:
    /// a shop never gets the piece it has on.
    pub(super) fn to_sell(&self, def: &Loot, world: &World, knowledge: &Knowledge, here: Position, item: u16) -> bool {
        let Some(worth) = def.worth else { return false };
        let items = world.item_types();
        let name = items.name(item).to_lowercase();
        if def.take.contains(&name)
            || def.keep.contains(&name)
            || knowledge.food(item).is_some()
            || world.rules.things.coin(&name) > 0
            || is_container(world, item)
            || self.needs_gear(world, item)
        {
            return false;
        }
        if let Some(arms) = items.arms(item) {
            if arms.kind == WeaponKind::Quiver || (arms.kind == WeaponKind::Distance && arms.ammo.is_none()) {
                return false;
            }
            if arms.kind == WeaponKind::Ammunition {
                let shoots = self.shoots(world, |id| self.shops.for_sale(id) > 0);
                if shoots.is_some_and(|kind| is_ammo(arms, &kind)) {
                    return false;
                }
            }
        }
        self.shops.has_buyer(knowledge, here, item, worth)
    }

    pub(super) fn needs_gear(&self, world: &World, item: u16) -> bool {
        (!self.refuses(item) && gear::improves(world, &self.vocation, item).is_some())
            || (world.items().arms(item).is_some_and(|arms| fights(arms.kind))
                && self.chosen_weapon(world) == Some(item))
    }

    pub(super) fn chosen_weapon(&self, world: &World) -> Option<u16> {
        let bag = self.carried(world);
        let prefers = prefers(world.rules, &self.vocation);
        let can_use = |id| self.can_use(world, id);
        let chosen = weapon(world.items(), &world.inventory, bag, self.quiver(world), &can_use, prefers)?;
        Some(bag[chosen.carried?].id)
    }

    /// One piece stays in the bag for later use or return to the box.
    pub(super) fn put_aside(&self, world: &World, id: u16) -> bool {
        if self.refuses(id) && self.depot.fetched.contains(&id) {
            return true;
        }
        let kind = |id| world.items().arms(id).map(|a| a.kind);
        match kind(id) {
            Some(WeaponKind::Distance) => prefers(world.rules, &self.vocation) == Some(WeaponKind::Distance),
            Some(WeaponKind::Shield) => {
                self.can_use(world, id) && !world.inventory.items().any(|it| kind(it.id) == Some(WeaponKind::Shield))
            }
            _ => false,
        }
    }

    pub(super) fn spares(&self, world: &World) -> HashMap<u16, u32> {
        let mut counts = HashMap::<u16, u32>::new();
        for item in self.carried(world) {
            *counts.entry(item.id).or_default() += item.count();
        }
        for (&id, count) in &mut counts {
            *count = count.saturating_sub(u32::from(self.put_aside(world, id)));
        }
        counts
    }

    /// Count what was already here at startup, once the open bag is up to date.
    pub(super) fn count_sales(&self, def: &Loot, world: &World, knowledge: &Knowledge) {
        if self.shops.sales.borrow().counted || !self.knows_its_bag(world) || self.is_taking() || self.arming.is_some()
        {
            return;
        }
        let Some(here) = world.pos else { return };
        // Out of reach of every shop it cannot tell yet.
        if knowledge.shops_with(here, |ware| ware.pays > 0).is_empty() {
            return;
        }
        let mut counts = self.spares(world);
        counts.retain(|&item, n| *n > 0 && self.to_sell(def, world, knowledge, here, item));
        let mut sales = self.shops.sales.borrow_mut();
        // Some of it may have been picked up while settling in.
        sales.items.extend(counts);
        sales.counted = true;
    }

    pub(super) fn bag_full(&self, world: &World) -> bool {
        self.free_places(world) == 0
    }

    /// As many as anybody could want while the bot does not know how large its backpack is.
    pub(super) fn free_places(&self, world: &World) -> usize {
        let bag = self.bag.and_then(|number| world.containers.get(&number)).filter(|bag| bag.capacity > 0);
        bag.map_or(usize::MAX, |bag| usize::from(bag.capacity).saturating_sub(bag.items.len()))
    }

    /// Everything the bot has on it: what it wears or holds, and what is in the
    /// backpack and the quiver. A shop puts what was bought into a free hand or the belt before
    /// it uses the backpack, so food and potions are counted here.
    pub fn at_hand<'a>(&self, world: &'a World) -> impl Iterator<Item = &'a ot_game::Item> {
        let quiver = quiver::open(world).map_or(&[][..], |open| open.items.as_slice());
        world.inventory.items().chain(self.carried(world)).chain(quiver)
    }

    /// When the server was last asked something it may answer with a line like
    /// "Sorry, not possible.": whoever else waits for such an answer should know.
    pub fn last_request(&self) -> f64 {
        self.last_request
    }

    pub(super) fn hands_free(&self, now: f64) -> bool {
        now >= self.hands_free_at
    }

    /// Asked for something else right after, the server puts that off, and the next
    /// step makes it forget. The hands wait from the moment they ask.
    pub(super) fn asks(&mut self, now: f64, rng: &mut Rng) {
        self.asks_and_waits(now, rng.range(0.8, 2.0));
    }

    fn asks_and_waits(&mut self, now: f64, seconds: f64) {
        self.last_request = now;
        self.hands_free_at = now + seconds;
    }

    /// Where in the open backpack the first pile is that `wanted` takes.
    pub fn pile_of(&self, world: &World, wanted: impl Fn(&Item) -> bool) -> Option<(Place, Item)> {
        let container = self.bag?;
        let index = self.carried(world).iter().position(wanted)?;
        Some((Place::Held { container, index: u8::try_from(index).ok()? }, self.carried(world)[index]))
    }

    /// Eats when health or mana are not full and there is something to eat:
    /// where nothing mends without food, that is. Returns what it did, for the
    /// debug view.
    pub fn eat(
        &mut self,
        def: &Eat,
        world: &World,
        knowledge: &Knowledge,
        rng: &mut Rng,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let stats = &world.stats;
        let at_its_best = stats.health >= stats.max_health && stats.mana >= stats.max_mana;
        if world.dead || stats.max_health == 0 || at_its_best || now < self.next_meal || !self.hands_free(now) {
            return None;
        }
        // Where health and mana come back to the hungry too, nobody eats to mend.
        if world.rules.mending.without_food {
            return None;
        }
        let Some(food) = self.at_hand(world).find(|item| knowledge.food(item.id).is_some()) else {
            self.next_meal = now + NO_FOOD_SECONDS;
            return None;
        };
        out.push(Deed::UseItem { at: CARRIED, item_id: food.id, index: 0 });
        self.asks(now, rng);
        self.next_meal = now + rng.range(def.every.0, def.every.1);
        Some(format!("eats: {}", world.items().name(food.id)))
    }

    /// A helper or a second visitor may come and go between turns.
    pub(super) fn watch_company(&mut self, world: &World) {
        if let Some(fight) = self.watched.as_mut().filter(|fight| fight.alone_until.is_some()) {
            if !alone_on_floor(world, fight.at) {
                fight.alone_until = None;
            }
        }
        if let Some(job) = self.job.as_mut().filter(|job| job.open.is_some() && job.owned_until.is_some()) {
            job.visitor(world);
        }
    }

    /// Follows the fight: when what the bot was fighting is dead, its body is one
    /// to see to. Called on every step of a hunt.
    pub fn watch(&mut self, world: &World, knowledge: &Knowledge, target: Option<u32>, now: f64) {
        let alive = |id: u32| world.creatures.get(&id).is_some_and(|c| c.health_percent > 0);
        if let Some(Watched { id, at: was_at, drops, player, below, alone_until }) = self.watched {
            if target != Some(id) || !alive(id) {
                // It may have taken a last step since the bot looked.
                let dead = world.dead_creature(id);
                let at = dead.map_or(was_at, |c| c.pos);
                self.watched = None;
                if !alive(id) {
                    self.lying.is_done_with(at, now);
                }
                let near = world.pos.is_some_and(|here| here.z == at.z && here.distance(at) <= BODY_TILES);
                // How many lay where it took that step to can still be told while it stands there.
                let below = match dead {
                    _ if at == was_at => Some(below),
                    Some(c) if c.visible => Some(bodies_on(world, at).len()),
                    _ => None,
                };
                let mine =
                    |below| self.band.as_ref().is_none_or(|(bands, me)| bands.borrow_mut().mine(*me, id, at, below));
                // What was plainly a real player's is not the bot's for having finished it.
                let theirs = self.is_real_players(id, true);
                let fell = !alive(id) && near && drops && !theirs;
                if let Some(below) = below.filter(|below| fell && mine(*below)) {
                    let whose = if player { Whose::Beaten } else { Whose::Own };
                    // Disappearing alone is no proof of death. Even a possible
                    // share in the fight rules out a theft, whoever began it.
                    let owned_until = alone_until
                        .filter(|_| dead.is_some() && alone_on_floor(world, at) && !self.of_real.contains_key(&id));
                    self.bodies.push(Lies { at, since: now, whose, pile: Pile::on(below), owned_until });
                }
            }
        }
        if let Some((bands, me)) = &self.band {
            let kept = bands.borrow_mut().kept_for(*me);
            let lies =
                |(at, below)| Lies { at, since: now, whose: Whose::Own, pile: Pile::on(below), owned_until: None };
            self.bodies.extend(kept.into_iter().map(lies));
        }
        if let Some(foe) = target.and_then(|id| world.creatures.get(&id)).filter(|c| c.health_percent > 0) {
            // Everybody knows which monsters never carry anything; of one the
            // files do not describe, the bot has a look.
            let drops = knowledge.beast(&foe.name).is_none_or(|beast| beast.drops);
            let (id, at, player) = (foe.id, foe.pos, foe.kind == CreatureKind::Player);
            // Count from the last sight of it alive, never from opening the body.
            let solo = self.watched.map_or(foe.health_percent == 100, |fight| fight.alone_until.is_some());
            let alone_until =
                (self.grudges && solo && foe.visible && foe.kind == CreatureKind::Monster && alone_on_floor(world, at))
                    .then_some(now + world.rules.things.body_owner_seconds);
            self.watched = Some(Watched { id, at, drops, player, below: bodies_on(world, at).len(), alone_until });
            if !self.is_real_players(id, true) {
                self.fights.begin(id);
            }
        }
        self.follows_the_piles(world, now);
    }

    /// The same on the way somewhere, where nothing is the bot's that a real player was
    /// anywhere near: they may well have fought it too.
    pub fn watch_on_the_way(&mut self, world: &World, knowledge: &Knowledge, target: Option<u32>, now: f64) {
        self.watched = self.watched.filter(|was| !self.is_real_players(was.id, false));
        self.watch(world, knowledge, target.filter(|id| !self.is_real_players(*id, false)), now);
    }

    /// Whether what is left of this one is a real player's: a monster they had a hand in, or
    /// `plainly` so, or one of themselves, unless the bot may take from them.
    fn is_real_players(&self, id: u32, plainly: bool) -> bool {
        let theirs = self.of_real.get(&id).filter(|theirs| theirs.plainly || !plainly);
        theirs.is_some_and(|theirs| !(theirs.player && self.players_too))
    }

    /// Follows what is real players'. Where that falls the bot has no business, whoever
    /// killed it in the end.
    fn follows_theirs(&mut self, world: &World, now: f64) {
        for (id, theirs) in &mut self.of_real {
            let there = world.creatures.get(id);
            if let Some(alive) = there.filter(|c| c.health_percent > 0) {
                theirs.at = Some(alive.pos);
                continue;
            }
            let Some(at) = theirs.at.take() else { continue };
            let at = there.map_or(at, |c| c.pos);
            if world.sees(at) && !(theirs.player && self.players_too) {
                self.lying.is_done_with(at, now);
            }
        }
    }

    /// Follows what falls and rots where the bodies lie that it means to look into. It
    /// leaves one alone when nobody can say any more which it was, or after a while.
    fn follows_the_piles(&mut self, world: &World, now: f64) {
        let looks = |at: Position, pile: &mut Pile| {
            !world.sees(at) || (!is_full(world, at) && pile.looks(bodies_on(world, at).len()))
        };
        self.bodies.retain_mut(|lies| now - lies.since < BODY_SECONDS && looks(lies.at, &mut lies.pile));
        let shut = self.job.as_mut().filter(|job| job.open.is_none());
        if shut.is_some_and(|job| !looks(job.at, &mut job.pile)) {
            self.late.extend(self.job.take().and_then(|job| job.asked));
        }
    }

    /// Forgets the monsters that others are fighting, and the bodies it had an eye on.
    /// What is a real player's it remembers, to keep its hands off it.
    pub fn look_away(&mut self) {
        self.spied.clear();
        self.bodies.retain(|lies| lies.whose.is_its_own());
    }

    /// Leaves alone what others killed: the bodies it had an eye on, and the one in hand.
    pub fn hands_off(&mut self, out: &mut Vec<Deed>) {
        self.look_away();
        self.lets_go(out);
    }

    /// Turns away from the body in hand if it is not its own. Returns whether it did.
    fn lets_go(&mut self, out: &mut Vec<Deed>) -> bool {
        let anothers = self.job.as_ref().is_some_and(|job| !job.whose.is_its_own());
        if anothers {
            self.drop_job(out);
        }
        anothers
    }

    /// Whether it has `time` for bodies that are not its own, and room for what is in them.
    /// To be said on every step it has: when nobody does, or without it, the bot lets go of
    /// the one in hand. Returns whether it just did.
    pub fn has_time(&mut self, time: bool, world: &World, out: &mut Vec<Deed>) -> bool {
        let bag = self.bag.and_then(|number| world.containers.get(&number));
        self.free = time && bag.is_some_and(|bag| bag.items.len() < usize::from(bag.capacity));
        !self.free && self.lets_go(out)
    }

    /// The number of the body it has open, if somebody else killed that one.
    pub fn at_anothers_body(&self) -> Option<u64> {
        let open = |job: &&Job| job.open.is_some() && !job.whose.is_its_own();
        self.job.as_ref().filter(open).map(|_| self.body)
    }

    /// Keeps an eye on the bodies that lie about, on real players, and on what they have had
    /// a hand in. A body that just lay there is left alone when somebody turns up who looks
    /// after it. To be called on every step, whatever the bot is doing, before anything else.
    /// Returns where the body lay that it had in hand or was on its way to.
    pub fn minds_whose_it_is(
        &mut self,
        eyes: &super::bodies::Eyes,
        rng: &mut Rng,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<Position> {
        self.players_too = eyes.players_too;
        let (world, knowledge) = (eyes.world, eyes.knowledge);
        let job_at = self.job.as_ref().map(|job| job.at);
        // What it had time for on the last step counts for no other.
        self.has_time(self.free, world, out);
        self.free = false;
        let players = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.id != world.player_id);
        let mut real = Vec::new();
        for player in players.filter(|c| !(eyes.is_bot)(&c.name)) {
            let one = self.of_real.entry(player.id).or_default();
            (one.plainly, one.player) = (true, true);
            real.push(player.pos);
        }
        let theirs = self.fights.theirs(world, &real, None);
        self.notes_whose(&Look { world, knowledge, target: None, real: &real, theirs: &theirs }, now);
        self.follows_theirs(world, now);
        self.lying.watch(eyes, rng, now);
        let theirs = |at: Position, whose: Whose| whose == Whose::Found && super::bodies::is_looked_after(eyes, at);
        self.bodies.retain(|lies| !theirs(lies.at, lies.whose));
        if self.job.as_ref().is_some_and(|job| theirs(job.at, job.whose)) {
            self.drop_job(out);
        }
        job_at.filter(|_| self.job.is_none())
    }

    /// Whether there are bodies it has not looked into yet, or is just looking into.
    pub fn has_bodies(&self) -> bool {
        self.job.is_some() || !self.bodies.is_empty()
    }

    pub(super) fn unwatch(&mut self, id: u32) {
        self.watched = self.watched.filter(|was| was.id != id);
    }

    /// The player it hunted has just fallen. If the `body` is the bot's: where, and how many
    /// lay there already. No other rule gives it a claim to that one.
    pub(super) fn prey_fell(&mut self, world: &World, id: u32, body: Option<(Position, usize)>, now: f64) {
        self.unwatch(id);
        let near = |at: Position| world.pos.is_some_and(|here| here.z == at.z && here.distance(at) <= BODY_TILES);
        if let Some((at, below)) = body.filter(|(at, _)| near(*at)) {
            self.bodies.push(Lies { at, since: now, whose: Whose::Prey, pile: Pile::on(below), owned_until: None });
        }
    }

    pub(super) fn leave_prey(&mut self, out: &mut Vec<Deed>) {
        self.bodies.retain(|lies| lies.whose != Whose::Prey);
        if self.at_prey() {
            self.drop_job(out);
        }
    }

    pub(super) fn at_prey(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.whose == Whose::Prey)
    }

    pub(super) fn has_prey(&self) -> bool {
        self.at_prey() || self.bodies.iter().any(|lies| lies.whose == Whose::Prey)
    }

    pub fn has_bodies_of_its_own(&self) -> bool {
        self.job.is_some() || self.bodies.iter().any(|lies| lies.whose.is_its_own())
    }

    /// For thieves: has an eye on what others kill. From real players it takes something
    /// only if it `robs_real` ones, and after one body it is content for a good while.
    pub fn looks_for_bodies(&mut self, look: &Look, robs_real: bool, people: &mut People, rng: &mut Rng, now: f64) {
        let marked = self.spy(look, robs_real && !people.is_content(now), now);
        if marked.bodies > 0 {
            people.tell("has an eye on a body that is not their own", now);
        }
        if marked.of_real {
            people.robs(rng.range(CONTENT_SECONDS.0, CONTENT_SECONDS.1), now);
        }
    }

    /// Remembers which monsters the real players in sight have had a hand in: those that
    /// are plainly theirs, and all that they could be fighting from where they stand.
    fn notes_whose(&mut self, look: &Look, now: f64) {
        let reaches = |at: Position| look.real.iter().any(|p| p.z == at.z && p.distance(at) <= REACH_TILES);
        for creature in look.world.visible_creatures() {
            let plainly = look.theirs.contains(&creature.id);
            if creature.kind == CreatureKind::Monster && (plainly || reaches(creature.pos)) {
                self.of_real.entry(creature.id).or_default().plainly |= plainly;
            }
            if let Some(theirs) = self.of_real.get_mut(&creature.id) {
                theirs.seen = now;
            }
        }
        self.of_real.retain(|_, theirs| now - theirs.seen < FORGET_SECONDS);
    }

    /// Keeps an eye on monsters that others are fighting, and remembers where they
    /// fall. The server keeps a fresh body for its killer for a moment, so the thief
    /// gives it as long as the rules say.
    ///
    /// Of what real players had a hand in it takes nothing, or, if it `may_rob` them, one
    /// body. What falls while one is in sight counts as theirs too: nobody can say.
    fn spy(&mut self, look: &Look, may_rob: bool, now: f64) -> Marked {
        self.notes_whose(look, now);
        let Look { world, knowledge, target: own_target, real, .. } = *look;
        let mut marked = Marked::default();
        let Some(here) = world.pos else { return marked };
        let alive = |id: u32| world.creatures.get(&id).is_some_and(|c| c.health_percent > 0);
        let near = |at: Position| here.z == at.z && here.distance(at) <= BODY_TILES;
        // What it fights itself is its own, and is seen to as its own.
        self.spied.retain(|(id, ..)| own_target != Some(*id));
        let (fallen, standing): (Vec<_>, Vec<_>) = self.spied.drain(..).partition(|(id, ..)| !alive(*id));
        self.spied = standing;
        for (id, at, below) in fallen {
            let theirs = !real.is_empty() || self.of_real.contains_key(&id);
            // Only what fell where the bot can see: gone from sight is not dead.
            if near(at) && world.sees(at) && !(theirs && (marked.of_real || !may_rob)) {
                let since = now + world.rules.things.body_owner_seconds;
                self.bodies.push(Lies { at, since, whose: Whose::Others, pile: Pile::on(below), owned_until: None });
                marked.bodies += 1;
                marked.of_real |= theirs;
            }
        }
        let players: Vec<Position> = world
            .visible_creatures()
            .filter(|c| c.kind == CreatureKind::Player && c.id != world.player_id)
            .map(|c| c.pos)
            .collect();
        for monster in world.visible_creatures().filter(|c| c.kind == CreatureKind::Monster && c.health_percent > 0) {
            // Somebody else is at it: beside it, or within a spear's or an arrow's reach.
            let at_it = |p: &Position| p.z == monster.pos.z && p.distance(monster.pos) <= REACH_TILES;
            let fought = players.iter().any(at_it);
            let drops = knowledge.beast(&monster.name).is_none_or(|beast| beast.drops);
            if own_target == Some(monster.id) || !drops {
                continue;
            }
            let lie_there = || bodies_on(world, monster.pos).len();
            match self.spied.iter_mut().find(|(id, ..)| *id == monster.id) {
                Some(entry) => (entry.1, entry.2) = (monster.pos, lie_there()),
                // Somebody is at it. One blow may be all it takes, so it is
                // watched from the first moment, not only when nearly down.
                None if fought && near(monster.pos) => self.spied.push((monster.id, monster.pos, lie_there())),
                None => {}
            }
        }
        marked
    }

    /// If it has time, goes for a body that nobody looks after. Returns whether it has just
    /// made up its mind to.
    pub fn look_about(&mut self, eyes: &super::bodies::Eyes, fears: &[(Position, u32)], now: f64) -> bool {
        if !self.free || self.has_bodies() {
            return false;
        }
        let Some(at) = self.lying.left_behind(eyes, now) else { return false };
        // The other bank of a river is a long way round.
        let here = eyes.world.pos.unwrap_or(at);
        let way = eyes.knowledge.route_fearing(here, at, 1, 0, fears);
        if way.is_none_or(|way| way.len() > 2 * here.distance(at) as usize + 4) {
            self.lying.is_done_with(at, now);
            return false;
        }
        let pile = Pile { there: bodies_on(eyes.world, at).len(), above: Some(0) };
        self.bodies.push(Lies { at, since: now, whose: Whose::Found, pile, owned_until: None });
        true
    }

    /// Sees to a body of its own that lies within reach, without taking a step: a hand is
    /// free for that between two blows. Returns whether it is busy with one.
    #[allow(clippy::too_many_arguments)]
    pub fn loot_in_reach(
        &mut self,
        def: &Loot,
        world: &World,
        knowledge: &Knowledge,
        mover: &mut Mover,
        rng: &mut Rng,
        hold: bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> bool {
        let Some(here) = world.pos else { return false };
        let near = |whose: Whose, at: Position| {
            whose.is_its_own()
                && whose != Whose::Prey
                && at.z == here.z
                && at.distance(here) <= world.rules.things.reach
        };
        let one = match &self.job {
            Some(job) => near(job.whose, job.at),
            None => self.bodies.iter().any(|l| l.since <= now && near(l.whose, l.at)),
        };
        one && self.loot(def, world, knowledge, mover, rng, hold, now, out)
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
        out: &mut Vec<Deed>,
    ) -> bool {
        self.loot_with(def, None, world, knowledge, mover, rng, hold, now, out)
    }

    /// Only the quiet turn after a fight allows searching prey. Its reflexes say
    /// which potions and runes the bot can use.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn loot_with(
        &mut self,
        def: &Loot,
        calm: Option<&ReflexDefs>,
        world: &World,
        knowledge: &Knowledge,
        mover: &mut Mover,
        rng: &mut Rng,
        hold: bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> bool {
        let Some(here) = world.pos else { return false };
        let allowed = |whose| calm.is_some() || whose != Whose::Prey;
        let has_bodies = match &self.job {
            Some(job) => allowed(job.whose),
            None => self.bodies.iter().any(|lies| allowed(lies.whose)),
        };
        if !has_bodies {
            return false;
        }
        let room = def.has_room(world);
        // Whoever throws spears takes those the monsters had, up to a trip's worth.
        let needs_throws = self.throws_left(world).is_some_and(|left| left < THROWS_WANTED);
        // Let the last move finish so the bot remembers what it took to sell.
        if !room && !needs_throws && !self.is_taking() {
            self.drop_job(out);
            for body in self.bodies.drain(..) {
                self.lying.is_done_with(body.at, now);
            }
            return false;
        }
        self.follows_the_piles(world, now);
        if self.job.is_none() {
            // A body that is not the bot's yet (a thief's find) waits its moment.
            let ripe = |lies: &Lies| lies.since <= now && (self.free || lies.whose.is_its_own()) && allowed(lies.whose);
            let ripe = (0..self.bodies.len()).filter(|i| ripe(&self.bodies[*i]));
            let nearest = ripe.min_by_key(|i| self.bodies[*i].at.distance(here));
            let Some(i) = nearest else { return false };
            let Lies { at, whose, pile, owned_until, .. } = self.bodies.remove(i);
            self.lying.is_done_with(at, now);
            self.body += 1;
            let (since, walks) = (now, 0);
            self.job = Some(Job { at, whose, pile, since, walks, owned_until, ..Job::default() });
            // A look at what fell, then the hands.
            self.hands_free_at = self.hands_free_at.max(now + rng.range(0.3, 1.0));
        }
        if self.job.as_ref().is_some_and(|job| job.expired(now)) {
            self.drop_job(out);
            return false;
        }
        if self.job.is_none() {
            return false;
        }
        let food = self.food_at_hand(world, knowledge);
        let wants_food = food < def.food;
        let bag = self.carried(world);
        let places = self.free_places(world);
        let hands_free = self.hands_free(now);
        let Some(job) = self.job.as_mut() else { return false };
        let things = &world.rules.things;
        if here.z != job.at.z || here.distance(job.at) > things.reach {
            let under_way = mover.goal() == Some(job.at) && *mover.state() == MoveState::Moving;
            if !under_way && job.walks >= WALKS_TO_A_BODY {
                // No way to it: leave it.
                self.drop_job(out);
                return false;
            }
            if !under_way {
                mover.go(job.at, things.reach, now);
                job.walks += 1;
            }
            return true;
        }
        if !hands_free || hold {
            return true;
        }
        let pause = |rng: &mut Rng| rng.range(0.3, 0.9);
        let asked = [self.asked, self.quiver_asked].map(|asked| asked.map(|(number, _)| number));
        if let Some(ask) = job.asked {
            if let Some(opened) = ask.opened(world) {
                if ask.in_body {
                    job.bags.push(ask);
                    if let Some(seen) = job.searched.get_mut(job.bags.len()) {
                        *seen = 0;
                    }
                } else {
                    job.open = Some(ask.number);
                    if self.grudges && job.owned_until.is_some() {
                        job.visitor(world);
                        job.held = Some(opened.items.len());
                    }
                }
                job.asked = None;
            } else if now - ask.since > ANSWER_SECONDS {
                if ask.in_body {
                    self.late.extend(job.asked.take());
                } else if !job.asks_again() {
                    self.job = None;
                }
            }
            return self.job.is_some();
        }
        let Some(mut number) = job.open else {
            let a_players = |item: u16| things.is_a_players_body(&world.items().name(item).to_lowercase());
            let may = self.players_too || matches!(job.whose, Whose::Beaten | Whose::Prey);
            let body = job.pile.above.and_then(|above| bodies_on(world, job.at).get(above).copied());
            let body = body.filter(|(_, item)| may || !a_players(*item));
            let Some(((stack, item_id), index)) = body.zip(free_number(world, asked, &self.late)) else {
                self.job = None;
                return false;
            };
            out.push(Deed::UseItem { at: Place::Ground { pos: job.at, stack }, item_id, index });
            job.asked = Some(Opening { number: index, item: item_id, since: now, in_body: false });
            job.moved = false;
            job.asks += 1;
            self.asks_and_waits(now, pause(rng));
            return true;
        };
        let Some(mut body) = world.containers.get(&number) else {
            job.close_bags(out);
            let again = job.asks_again();
            if !again {
                self.job = None;
            }
            return again;
        };
        let prey = job.whose == Whose::Prey;
        job.made_room = places > 0 && (job.dropping.take().is_some() || job.made_room);
        let made_room = job.made_room;
        if job.dropping.is_some_and(|since| now - since <= ANSWER_SECONDS) {
            return true;
        }
        let can_drop = prey && places == 0 && job.dropping.is_none();
        for ask in &job.bags {
            let Some(bag) = ask.opened(world) else {
                job.bags.retain(|ask| ask.opened(world).is_some());
                self.drop_job(out);
                return false;
            };
            (number, body) = (ask.number, bag);
        }
        let own_monster = job.whose == Whose::Own
            && body.item.is_some_and(|corpse| !things.is_a_players_body(&world.items().name(corpse.id).to_lowercase()));
        // Something is gone that the bot did not take: whoever stands at the
        // body took it, if it is only one who does. Taking a friend's things back is no theft.
        let its_own = job.whose.is_its_own() && job.whose != Whose::Prey;
        if job.moving.is_none() && job.held.is_some_and(|held| body.items.len() < held) && its_own {
            let thief = job.visitor(world);
            let fresh = job.owned_until.take().is_some_and(|until| now < until);
            if let Some(name) = thief {
                self.robbed_by = Some((name.to_owned(), fresh && own_monster));
            }
        }
        job.held = Some(body.items.len());
        // A partial move leaves just as many slots in the body.
        let left = |id| body.items.iter().filter(|item| item.id == id).map(Item::count).sum::<u32>();
        let in_bag = |id| bag.iter().filter(|item| item.id == id).map(Item::count).sum::<u32>();
        if let Some((before, item, since, to_sell)) = job.moving {
            let taken = before.saturating_sub(left(item));
            if taken > 0 {
                let have = in_bag(item);
                if job.in_bag.is_some_and(|was| have < was + taken) && now - since <= ANSWER_SECONDS {
                    return true;
                }
                if !job.whose.is_its_own() {
                    self.stole = Some(self.body);
                }
                job.moving = None;
                if let Some(was) = job.in_bag.take() {
                    let received = taken.min(have.saturating_sub(was));
                    if prey && received > 0 && !job.told {
                        self.prey_find = Some(item);
                        job.told = true;
                    }
                    self.shops.took_to_sell(item, to_sell.min(received));
                    if received == 0 || !self.collectible(def, world, knowledge, item) {
                        return true;
                    }
                    let kept: u32 = self
                        .collection(def, world, knowledge)
                        .into_iter()
                        .filter(|(slot, _)| bag[*slot].id == item)
                        .map(|(_, n)| n)
                        .sum();
                    let stored = received.min(kept.saturating_sub(was));
                    if stored > 0 {
                        self.kept = Some((item, stored));
                    }
                }
            } else if now - since > ANSWER_SECONDS {
                // Too heavy, no room: whatever the reason, not this one.
                // A late answer could look like somebody else taking it.
                job.owned_until = None;
                job.stuck.push(item);
                job.moving = None;
            }
            return true;
        }
        let throwable = |item: &Item| world.item_types().arms(item.id).is_some_and(thrown);
        let throws = |item: &Item| needs_throws && throwable(item);
        let uses = |id| prey && calm.is_some_and(|defs| self.uses_supply(world, knowledge, defs, id));
        // What is taken to be kept, and what only because a shop pays for it.
        let kept = |item: &ot_game::Item| {
            let name = world.items().name(item.id).to_lowercase();
            def.take.contains(&name) || knowledge.food(item.id).is_some() || throws(item)
        };
        // The last free place is for coins, unless gold has one: with it gone, that all stays
        // behind. Only what the bot is better off with may have it too.
        let coin = |item: &Item| things.coin(&world.items().name(item.id).to_lowercase());
        let valuable = |item: &Item| {
            coin(item) > 1 || self.is_better(world, item.id) || self.to_sell(def, world, knowledge, here, item.id)
        };
        let spare = usize::from(!made_room && !bag.iter().any(|own| coin(own) == 1 && own.count() < things.pile));
        let matters = |item: &Item| {
            let starving = food == 0 && knowledge.food(item.id).is_some();
            coin(item) > 0 || throws(item) || starving || self.is_better(world, item.id)
        };
        // The server fills the first pile that is not full.
        let fits = |item: &Item| {
            let left_free = if matters(item) { 0 } else { spare };
            if places > left_free {
                return item.count().min(things.pile);
            }
            if !world.items().get(item.id).is_some_and(|kind| kind.is_stackable()) {
                return 0;
            }
            bag.iter()
                .find(|own| own.id == item.id && own.count() < things.pile)
                .map_or(0, |own| item.count().min(things.pile - own.count()))
        };
        let available = |(slot, item): (usize, &Item)| {
            if (prey && is_container(world, item.id)) || (throwable(item) && !self.can_use(world, item.id)) {
                return None;
            }
            if self.job.as_ref()?.stuck.contains(&item.id)
                || !(room || throws(item))
                || (!wants_food && knowledge.food(item.id).is_some())
            {
                return None;
            }
            if !own_monster && !prey && self.collectible(def, world, knowledge, item.id) {
                return None;
            }
            Some((slot, *item))
        };
        let mut available = body.items.iter().enumerate().filter_map(available);
        let mut choices = available.clone().filter_map(|(slot, item)| {
            let count = fits(&item);
            (count > 0).then_some((slot, item, count))
        });
        let mut wanted = choices.clone().filter_map(|(slot, item, count)| {
            if kept(&item) || self.is_better(world, item.id) || uses(item.id) || (made_room && coin(&item) > 1) {
                return Some((slot, count, 0));
            }
            self.to_sell(def, world, knowledge, here, item.id).then_some((slot, count, count))
        });
        let wanted = if prey {
            wanted.min_by_key(|&(slot, _, sell)| {
                let item = &body.items[slot];
                let price = if sell > 0 { self.shops.bid(knowledge, here, item.id) } else { 0 };
                let ordinary = !self.is_better(world, item.id);
                (
                    made_room && !valuable(item),
                    std::cmp::Reverse(coin(item)),
                    std::cmp::Reverse(price),
                    ordinary,
                    knowledge.food(item.id).is_some(),
                )
            })
        } else {
            wanted.next()
        }
        .or_else(|| {
            if !own_monster || self.depot.limits.is_none() {
                return None;
            }
            let kept = self.collection(def, world, knowledge);
            choices.find_map(|(slot, item, fits)| {
                let n = fits.min(self.take_for_box(def, world, knowledge, item, &kept));
                (n > 0).then_some((slot, n, n))
            })
        });
        let blocked = can_drop && wanted.is_none() && available.any(|(_, item)| valuable(&item) && fits(&item) == 0);
        let discard = if blocked { self.spare_slot(def, world, knowledge, here, food) } else { None };
        // The dear thing may be in the next bag, so only what takes the place ends this.
        let reserve = made_room && wanted.is_none_or(|(slot, ..)| valuable(&body.items[slot]));
        let bag_open = self.knows_its_bag(world);
        let Some(job) = self.job.as_mut() else { return false };
        job.made_room = reserve;
        if let Some((from, item)) = discard {
            let count = item.count().max(1) as u8;
            out.push(Deed::MoveThing { from, item_id: item.id, to: Place::tile(here), count });
            self.dropped.insert((here, item.id), now);
            job.dropping = Some(now);
            self.asks_and_waits(now, pause(rng));
            return true;
        }
        match wanted {
            Some((slot, count, for_a_shop)) => {
                let item = body.items[slot];
                let from = Place::Held { container: number, index: slot as u8 };
                out.push(Deed::MoveThing { from, item_id: item.id, to: Place::Worn(BACK), count: count as u8 });
                if count < item.count() {
                    job.stuck.push(item.id);
                }
                // Besides shop finds, remember upgrades and coins worth more than a full pile of gold.
                let dear =
                    prey && (coin(&item) > things.pile || gear::improves(world, &self.vocation, item.id).is_some());
                job.in_bag = ((for_a_shop > 0 || dear) && bag_open).then(|| in_bag(item.id));
                job.moving = Some((left(item.id), item.id, now, for_a_shop));
                self.asks_and_waits(now, pause(rng));
            }
            None => {
                let next =
                    job.next_bag(world, body).and_then(|bag| free_number(world, asked, &self.late).map(|n| (bag, n)));
                if let Some(((slot, item_id), index)) = next {
                    let at = Place::Held { container: number, index: slot };
                    out.push(Deed::UseItem { at, item_id, index });
                    job.asked = Some(Opening { number: index, item: item_id, since: now, in_body: true });
                    self.asks_and_waits(now, pause(rng));
                } else {
                    out.push(Deed::CloseContainer(number));
                    if job.bags.pop().is_none() {
                        self.job = None;
                    }
                    self.hands_free_at = now + pause(rng);
                }
            }
        }
        true
    }

    /// Only a whole stack frees a place. Keep the food reserve even if the
    /// only stack we could spare part of is the last one in the bag.
    fn spare_slot(&self, def: &Loot, world: &World, k: &Knowledge, here: Position, food: u32) -> Option<(Place, Item)> {
        let container = self.bag?;
        let items = world.items();
        let things = &world.rules.things;
        let rank = |item: &Item| {
            let id = item.id;
            let name = items.name(id).to_lowercase();
            let kind = items.get(id);
            if name.is_empty()
                || def.keep.contains(&name)
                || def.take.contains(&name)
                || things.coin(&name) > 0
                || self.shops.for_sale(id) > 0
                || self.collectible(def, world, k, id)
                || self.needs_gear(world, id)
                || self.put_aside(world, id)
                || is_container(world, id)
                || gear::is_for_later(world, &self.vocation, id)
                || kind.is_some_and(|t| t.kind == ItemKind::Rune || t.group == ItemGroup::Ammunition)
                || k.runes.iter().any(|r| r.rune_id == id)
                || items
                    .arms(id)
                    .is_some_and(|a| matches!(a.kind, WeaponKind::Ammunition | WeaponKind::Quiver) || thrown(a))
                || things.supplies.iter().any(|&end| name.ends_with(end))
            {
                return None;
            }
            if kind.is_some_and(|t| t.group == ItemGroup::Fluid) && item.subtype != Some(0) {
                return None;
            }
            if things.flasks.iter().any(|&end| name.ends_with(end)) && !self.to_sell(def, world, k, here, id) {
                return Some(0);
            }
            if k.food(id).is_some() {
                return (food >= def.food.saturating_add(item.count())).then_some(2);
            }
            // A ring is dear to somebody, and another town may pay for what this one does not want.
            let wearable = items.gear(id).is_some()
                || items.arms(id).is_some()
                || name.split(' ').any(|word| things.trinkets.contains(&word));
            (!wearable && !k.is_bought_anywhere(id)).then_some(1)
        };
        let slots = self.carried(world).iter().enumerate();
        let (_, slot, item) = slots.filter_map(|(i, item)| Some((rank(item)?, i, *item))).min_by_key(|s| s.0)?;
        Some((Place::Held { container, index: slot as u8 }, item))
    }

    fn uses_supply(&self, world: &World, knowledge: &Knowledge, defs: &ReflexDefs, id: u16) -> bool {
        let name = world.items().name(id);
        let potion = defs.heal.as_ref().is_some_and(|heal| {
            heal.potions
                .iter()
                .chain(&heal.mana_potions)
                .any(|p| p.name.eq_ignore_ascii_case(name) && p.fits(self.vocation(), world.stats.level))
        });
        let rune = defs.strike.as_ref().is_some_and(|strike| {
            strike
                .runes
                .iter()
                .any(|r| r.usable(world, &knowledge.runes, self.vocation()).is_some_and(|spell| spell.rune_id == id))
        });
        potion
            || rune
            || world.items().arms(id).is_some_and(|a| {
                a.kind == WeaponKind::Ammunition
                    && self.can_use(world, id)
                    && self.shoots(world, |i| self.shops.for_sale(i) > 0).is_some_and(|kind| is_ammo(a, &kind))
            })
    }

    /// The hunt is over or was broken off: what lies there stays there.
    pub fn leave_the_bodies(&mut self, out: &mut Vec<Deed>) {
        self.drop_job(out);
        self.bodies.clear();
        self.spied.clear();
        self.watched = None;
    }

    /// Turns away from the body in hand: closes it, or remembers to close it
    /// should the server still open it.
    fn drop_job(&mut self, out: &mut Vec<Deed>) {
        let Some(mut job) = self.job.take() else { return };
        job.close_bags(out);
        out.extend(job.open.map(Deed::CloseContainer));
        self.late.extend(job.asked);
    }
}

fn is_container(world: &World, id: u16) -> bool {
    world.items().get(id).is_some_and(|t| t.group == ItemGroup::Container || t.kind == ItemKind::Container)
}

/// A container number nobody uses: the lowest, as a client would pick. Those `asked` for
/// are as good as in use, and so are those of bodies it has turned away from, which may
/// still open.
fn free_number(world: &World, asked: [Option<u8>; 2], late: &[Opening]) -> Option<u8> {
    let waits = |number: u8| late.iter().any(|ask| ask.number == number);
    let free =
        |number: &u8| !world.containers.contains_key(number) && !asked.contains(&Some(*number)) && !waits(*number);
    (0..world.rules.things.containers).find(free)
}

/// Whether there is no more room on a tile: the bot is not shown what lies at the bottom.
pub(super) fn is_full(world: &World, at: Position) -> bool {
    world.tiles.get(&at).is_some_and(|tile| tile.len() >= world.rules.sight.tile_things)
}

/// The bodies on a tile, the newest first: the place in the stack and the item of each. A
/// body is something that holds things and cannot be picked up, or is called dead.
pub(super) fn bodies_on(world: &World, at: Position) -> Vec<(u8, u16)> {
    let looks_dead = |id: u16| {
        let by_name = world.rules.things.names_a_body(&world.items().name(id).to_lowercase());
        let Some(kind) = world.items().get(id) else { return by_name };
        let lies_there = kind.top_order == 0 && !kind.is_ground();
        let holds_things = kind.group == ItemGroup::Container && !kind.has(flag::PICKUPABLE);
        lies_there && (by_name || holds_things)
    };
    let things = world.tiles.get(&at).into_iter().flatten().enumerate();
    let bodies = things.filter_map(|(i, entry)| match entry {
        Entry::Item(item) if looks_dead(item.id) => Some((u8::try_from(i).ok()?, item.id)),
        _ => None,
    });
    bodies.collect()
}
/// What a bot of this vocation fights with by choice, as the rules have it.
pub fn prefers(rules: &Rules, vocation: &str) -> Option<WeaponKind> {
    Some(match rules.characters.fights_with(&vocation.to_lowercase())? {
        FightsWith::Melee => WeaponKind::Melee,
        FightsWith::Distance => WeaponKind::Distance,
        FightsWith::Wand => WeaponKind::Wand,
    })
}

/// The weapon a bot would fight with, of all it holds and carries: one it can
/// use at once before a bow with nothing to shoot, its vocation's kind before
/// another, and what is in its hand before what is in the backpack. An archer
/// takes the bow it has arrows for before a spear. `None` for a bot with
/// nothing of the kind.
pub struct Weapon<'a> {
    /// Where in the backpack it lies; `None` when it is in a hand.
    pub carried: Option<usize>,
    pub arms: &'a Arms,
    /// It needs no ammunition, or the bot has some.
    pub loaded: bool,
}

type WeaponRank = (u32, u32, bool);

/// Everything the bot could fight with, each with what it is worth to it:
/// what is in its hands first, then the backpack in its order.
fn weapons<'a>(
    items: &'a ItemTypes,
    inventory: &Inventory,
    bag: &[Item],
    quiver: Option<&Container>,
    can_use: &dyn Fn(u16) -> bool,
    prefers: Option<WeaponKind>,
) -> Vec<(WeaponRank, Weapon<'a>)> {
    let arms = |item: &Item| items.arms(item.id).filter(|_| can_use(item.id));
    let held = || HANDS.iter().filter_map(|slot| inventory[*slot].as_ref());
    let everything = || bag.iter().chain(held()).chain(inventory[BELT].iter());
    let loaded = |weapon: &Arms| match weapon.ammo.as_deref() {
        None => true,
        Some(kind) => {
            let fits = |item: &Item| arms(item).is_some_and(|a| is_ammo(a, kind));
            if !items.has_quivers() {
                return everything().any(fits);
            }
            // Out of a quiver, then: one not looked into yet is held to be full.
            let own = |item: &Item| arms(item).is_some_and(|a| a.kind == WeaponKind::Quiver);
            everything().any(own) && (quiver.is_none_or(|open| open.items.iter().any(fits)) || everything().any(fits))
        }
    };
    let fights = |item: &Item| arms(item).filter(|a| fights(a.kind));
    let worth = |weapon: &Weapon| {
        let archer = prefers == Some(WeaponKind::Distance) && weapon.arms.ammo.is_some();
        let priority =
            u32::from(weapon.loaded) * 100 + u32::from(prefers == Some(weapon.arms.kind)) * 20 + u32::from(archer) * 15;
        // A loaded bow still comes first. Between spears, take the stronger pile.
        let spear = prefers == Some(WeaponKind::Distance) && thrown(weapon.arms);
        (priority, if spear { weapon.arms.attack + weapon.arms.elemental } else { 0 }, weapon.carried.is_none())
    };
    let in_hand = held().filter_map(fights).map(|arms| Weapon { carried: None, arms, loaded: loaded(arms) });
    let in_bag = bag.iter().enumerate().filter_map(|(index, item)| {
        let arms = fights(item)?;
        Some(Weapon { carried: Some(index), arms, loaded: loaded(arms) })
    });
    in_hand.chain(in_bag).map(|weapon| (worth(&weapon), weapon)).collect()
}

pub fn weapon<'a>(
    items: &'a ItemTypes,
    inventory: &Inventory,
    bag: &[Item],
    quiver: Option<&Container>,
    can_use: &dyn Fn(u16) -> bool,
    prefers: Option<WeaponKind>,
) -> Option<Weapon<'a>> {
    // The first of the best: nobody swaps one blade for another like it.
    weapons(items, inventory, bag, quiver, can_use, prefers)
        .into_iter()
        .fold(None, |best: Option<(WeaponRank, Weapon)>, next| match best {
            Some(best) if best.0 >= next.0 => Some(best),
            _ => Some(next),
        })
        .map(|(_, weapon)| weapon)
}

/// Whether this is something to fight with, in a hand.
pub fn fights(kind: WeaponKind) -> bool {
    matches!(kind, WeaponKind::Melee | WeaponKind::Wand | WeaponKind::Distance)
}

fn thrown(arms: &Arms) -> bool {
    arms.kind == WeaponKind::Distance && arms.ammo.is_none()
}

fn is_ammo(arms: &Arms, kind: &str) -> bool {
    arms.kind == WeaponKind::Ammunition && arms.ammo.as_deref() == Some(kind)
}

/// What has to go in the bag before taking up this weapon.
pub(super) fn in_the_way<'a>(
    items: &'a ItemTypes,
    inventory: &'a Inventory,
    weapon: &'a Arms,
) -> impl Iterator<Item = (Slot, Item)> + Clone + 'a {
    HANDS.into_iter().filter_map(move |slot| {
        let item = inventory[slot]?;
        if slot != WEAPON_HAND && is_quiver(items, item.id) {
            return None;
        }
        let blocks = weapon.two_handed
            || slot == WEAPON_HAND
            || items.arms(item.id).is_some_and(|a| a.two_handed || fights(a.kind));
        blocks.then_some((slot, item))
    })
}

/// The next thing to move so that the bot holds the weapon it would fight
/// with: what is in the way goes into the backpack, the weapon into the hand,
/// the ammunition into the belt. A bow with nothing left to shoot is put away.
/// `None` when there is nothing to do. With the move comes the slot, when an item
/// is being put on. `pile` is the most one pile holds.
#[allow(clippy::too_many_arguments)]
fn arming(
    items: &ItemTypes,
    inventory: &Inventory,
    number: u8,
    bag: &[Item],
    free: usize,
    quiver: Option<&Container>,
    can_use: &dyn Fn(u16) -> bool,
    prefers: Option<WeaponKind>,
    pile: u32,
    fighting: bool,
) -> Option<(Deed, Option<Slot>)> {
    let room = free > 0;
    let stow = |slot: Slot, item: Item| {
        let (from, to, count) = (Place::Worn(slot), Place::Worn(BACK), item.count().min(pile) as u8);
        room.then_some((Deed::MoveThing { from, item_id: item.id, to, count }, None))
    };
    let wear = |index: usize, slot: Slot| {
        let (item, from) = (bag[index], Place::Held { container: number, index: index as u8 });
        let count = item.count().min(pile) as u8;
        let request = Deed::MoveThing { from, item_id: item.id, to: Place::Worn(slot), count };
        (request, Some(slot))
    };
    let held = |slot: &Slot| Some((*slot, inventory[*slot]?));
    let arms = |item: &Item| items.arms(item.id);
    // A weapon the shop put into the belt is of no use there.
    if let Some(item) = inventory[BELT].filter(|item| room && arms(item).is_some_and(|a| fights(a.kind))) {
        return stow(BELT, item);
    }
    let Some(choice) = weapon(items, inventory, bag, quiver, can_use, prefers).filter(|choice| choice.loaded) else {
        // Nothing to fight with: a bow without arrows is not held like a club.
        let empty = |(_, item): &(Slot, Item)| arms(item).is_some_and(|a| fights(a.kind) && a.ammo.is_some());
        let (slot, item) = HANDS.iter().filter_map(held).find(empty)?;
        return stow(slot, item);
    };
    if let Some(index) = choice.carried {
        // Keep throwing until the fight ends or the pile in hand runs out.
        let in_use = |(_, item): (Slot, Item)| can_use(item.id) && arms(&item).is_some_and(thrown);
        if fighting && thrown(choice.arms) && HANDS.iter().filter_map(held).any(in_use) {
            return None;
        }
        // If only the shield fits, the spear stays in hand and the shield goes straight back on.
        let mut blocked = in_the_way(items, inventory, choice.arms);
        if blocked.clone().count() > free {
            return None;
        }
        return match blocked.next() {
            Some((slot, item)) => stow(slot, item),
            None => Some(wear(index, WEAPON_HAND)),
        };
    }
    let Some(kind) = choice.arms.ammo.as_deref() else {
        // Nothing to shoot with a spear: the quiver makes room for a shield.
        let shield = |item: &Item| can_use(item.id) && arms(item).is_some_and(|a| a.kind == WeaponKind::Shield);
        let quiver = inventory[QUIVER_HAND].filter(|item| is_quiver(items, item.id))?;
        return (!choice.arms.two_handed && bag.iter().any(shield)).then(|| stow(QUIVER_HAND, quiver)).flatten();
    };
    let ammo = |item: &Item| can_use(item.id) && items.arms(item.id).is_some_and(|a| is_ammo(a, kind));
    let spare = bag.iter().position(ammo);
    if items.has_quivers() {
        if let Some((slot, item)) = HANDS.iter().filter_map(held).find(|(_, item)| ammo(item)) {
            return stow(slot, item);
        }
        let Some((slot, _)) = quiver::worn(items, inventory) else {
            let own = |item: &Item| is_quiver(items, item.id) && can_use(item.id);
            let index = bag.iter().position(own)?;
            return match inventory[QUIVER_HAND] {
                Some(item) => stow(QUIVER_HAND, item),
                None => Some(wear(index, QUIVER_HAND)),
            };
        };
        // Filled up whenever there is something to fill it with: when it is
        // empty the shots just stop, and nobody says so.
        let room = |item: &Item| quiver.map_or(0, |open| quiver::takes(open, *item, ammo, pile));
        let index = bag.iter().position(|item| ammo(item) && room(item) > 0)?;
        let (item, from) = (bag[index], Place::Held { container: number, index: index as u8 });
        let count = room(&item) as u8;
        return Some((Deed::MoveThing { from, item_id: item.id, to: Place::Worn(slot), count }, None));
    }
    match inventory[BELT] {
        Some(item) if ammo(&item) => None,
        // Arrows in a hand are of no use there.
        _ if HANDS.iter().filter_map(held).any(|(_, item)| ammo(&item)) => {
            let (slot, item) = HANDS.iter().filter_map(held).find(|(_, item)| ammo(item))?;
            stow(slot, item)
        }
        Some(item) => spare.and_then(|_| stow(BELT, item)),
        None => spare.map(|index| wear(index, BELT)),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SWORD: u16 = 1;
    pub(crate) const BOW: u16 = 2;
    pub(crate) const ARROW: u16 = 3;
    pub(crate) const SHIELD: u16 = 4;
    pub(crate) const HAM: u16 = 5;
    pub(crate) const COIN: u16 = 6;
    const PLATINUM: u16 = 10;
    pub(crate) const BACKPACK: u16 = 7;
    pub(crate) const SPEAR: u16 = 8;
    pub(crate) const WAND: u16 = 9;

    pub(crate) fn items() -> ItemTypes {
        // Spears come in bundles, like arrows and coins.
        let flags = |id| if [ARROW, COIN, SPEAR, PLATINUM].contains(&id) { ot_data::items::flag::STACKABLE } else { 0 };
        let mut items =
            ItemTypes::from_types((1..=10).map(|id| ot_data::ItemType { id, flags: flags(id), ..Default::default() }));
        for (id, name) in (1..).zip([
            "sword",
            "bow",
            "arrow",
            "shield",
            "ham",
            "gold coin",
            "backpack",
            "spear",
            "wand",
            "platinum coin",
        ]) {
            items.set_name(id, name);
        }
        let arms = |kind, range, ammo: Option<&str>, two_handed| Arms {
            kind,
            range,
            ammo: ammo.map(str::to_string),
            two_handed,
            level: 0,
            attack: 0,
            elemental: 0,
        };
        items.set_arms(SWORD, arms(WeaponKind::Melee, 0, None, false));
        items.set_arms(BOW, arms(WeaponKind::Distance, 6, Some("arrow"), true));
        items.set_arms(ARROW, arms(WeaponKind::Ammunition, 0, Some("arrow"), false));
        items.set_arms(SHIELD, arms(WeaponKind::Shield, 0, None, false));
        // A spear is thrown: it needs nothing to shoot.
        items.set_arms(SPEAR, arms(WeaponKind::Distance, 3, None, false));
        items.set_arms(WAND, arms(WeaponKind::Wand, 3, None, false));
        items
    }

    /// The next thing to move, where a pile holds what the default profile's rules say.
    fn arming(
        items: &ItemTypes,
        inventory: &Inventory,
        number: u8,
        bag: &[Item],
        room: bool,
        refused: &[u16],
        prefers: Option<WeaponKind>,
    ) -> Option<(Deed, Option<Slot>)> {
        let pile = crate::profile::rules().things.pile;
        let free = if room { HANDS.len() } else { 0 };
        super::arming(items, inventory, number, bag, free, None, &|id| !refused.contains(&id), prefers, pile, false)
    }

    /// Does what the server would do with the move, so the next can be asked for.
    pub(crate) fn carry_out(step: &Deed, inventory: &mut Inventory, bag: &mut Vec<Item>) {
        let Deed::MoveThing { from, to, .. } = step else { panic!("{step:?}") };
        let item = match *from {
            Place::Held { index, .. } => bag.remove(usize::from(index)),
            Place::Worn(slot) => inventory[slot].take().expect("something worn there"),
            _ => panic!("{step:?}"),
        };
        match *to {
            Place::Worn(BACK) => bag.insert(0, item),
            Place::Worn(slot) => assert!(inventory[slot].replace(item).is_none(), "the slot was taken"),
            _ => panic!("{step:?}"),
        }
    }

    #[test]
    fn a_looted_spear_waits_for_the_fight_to_end_unless_the_hand_is_empty() {
        use crate::world::tests::{creature, world};
        let mut world = world();
        let rat = 0x4000_0001;
        let add = ot_game::Report::TileAdd {
            pos: Position::new(101, 100, 7),
            stack_pos: 1,
            thing: creature(rat, "Rat", true, 0),
        };
        world.apply(add, 0.0, &mut Vec::new());
        let mut types = items();
        let arms = types.arms(SPEAR).unwrap().clone();
        types.set_arms(11, Arms { level: 25, attack: 35, ..arms });
        world.set_items_for_tests(std::rc::Rc::new(types));
        world.stats.level = 25;
        let mut rng = Rng::seeded(1);
        for empty in [true, false] {
            world.inventory[WEAPON_HAND] = (!empty).then(|| Item::new(SPEAR));
            let items = vec![Item::new(11)];
            world.containers.insert(0, Container { capacity: 20, items, ..Default::default() });
            let mut pack = Pack::of("paladin").with_open_bag(0);
            pack.watch(&world, &Knowledge::default(), Some(rat), 0.0);
            let mut moves = Vec::new();
            for tick in 1..10 {
                if tick == 2 && !empty {
                    world.creatures.remove(&rat);
                }
                let mut out = Vec::new();
                pack.arm(&world, &Knowledge::default(), f64::from(tick), &mut rng, &mut out);
                for step in out {
                    moves.push(tick);
                    carry_out(&step, &mut world.inventory, &mut world.containers.get_mut(&0).unwrap().items);
                }
            }
            assert_eq!(moves[0], if empty { 1 } else { 2 });
            assert_eq!(moves.len(), if empty { 1 } else { 2 });
            assert_eq!(world.inventory[WEAPON_HAND], Some(Item::new(11)));
        }
    }

    #[test]
    fn a_paladin_puts_on_the_bow_and_arrows_it_carries() {
        let items = items();
        let arrows = Item { id: ARROW, subtype: Some(50) };
        let mut inventory = Inventory::default();
        inventory[Slot::RightHand] = Some(Item::new(SHIELD));
        inventory[BELT] = Some(Item::new(HAM));
        let mut bag = vec![Item::new(HAM), Item::new(BOW), arrows];
        let mut moves = 0;
        while let Some((step, _)) = arming(&items, &inventory, 0, &bag, true, &[], None) {
            carry_out(&step, &mut inventory, &mut bag);
            moves += 1;
            assert!(moves <= 4, "it never ends: {inventory:?} {bag:?}");
        }
        // The shield off, the bow on, the ham out of the belt, the arrows in.
        assert_eq!(moves, 4);
        assert_eq!(
            (inventory[Slot::RightHand], inventory[Slot::LeftHand], inventory[BELT]),
            (None, Some(Item::new(BOW)), Some(arrows))
        );
        assert_eq!(bag.iter().map(|item| item.id).collect::<Vec<_>>(), [HAM, SHIELD, HAM]);
    }

    pub(crate) const QUIVER: u16 = 10;
    const BOLT: u16 = 11;

    /// The items of a world where bows shoot out of a quiver.
    pub(crate) fn items_with_quivers() -> ItemTypes {
        let mut items = items();
        let stackable = ot_data::items::flag::STACKABLE;
        items.add(ot_data::ItemType { id: QUIVER, ..Default::default() });
        items.shoot_out_of_quivers();
        items.add(ot_data::ItemType { id: BOLT, flags: stackable, ..Default::default() });
        let arms = |kind, ammo: Option<&str>| Arms {
            kind,
            range: 0,
            ammo: ammo.map(str::to_string),
            two_handed: false,
            level: 0,
            attack: 0,
            elemental: 0,
        };
        items.set_arms(QUIVER, arms(WeaponKind::Quiver, None));
        // Another arrow, for all the bow knows.
        items.set_arms(BOLT, arms(WeaponKind::Ammunition, Some("arrow")));
        items
    }

    #[test]
    fn the_bow_skips_a_pile_above_the_archers_level() {
        let mut types = items_with_quivers();
        let mut high = types.arms(BOLT).unwrap().clone();
        high.level = 40;
        types.set_arms(BOLT, high);
        let mut world = World::new(std::rc::Rc::new(types), crate::profile::rules());
        world.stats.level = 25;
        world.inventory[WEAPON_HAND] = Some(Item::new(BOW));
        world.inventory[QUIVER_HAND] = Some(Item::new(QUIVER));
        let items = vec![Item::new(BOLT), Item::new(ARROW)];
        world.containers.insert(1, Container { item: Some(Item::new(QUIVER)), items, ..Default::default() });
        let pack = Pack::of("paladin");
        assert_eq!(pack.fights_with(&world), Some(WeaponKind::Distance));
        assert_eq!(pack.shots(&world, "arrow"), 1);
    }

    #[test]
    fn where_there_are_quivers_the_arrows_go_into_one_and_not_into_the_belt() {
        let items = items_with_quivers();
        let archer = Some(WeaponKind::Distance);
        let pile = crate::profile::rules().things.pile;
        let of = |id, count| Item { id, subtype: Some(count) };
        let next = |inventory: &Inventory, bag: &[Item], open: Option<&Container>| {
            super::arming(&items, inventory, 0, bag, HANDS.len(), open, &|_| true, archer, pile, false)
        };
        let from_bag = |index, item_id, to, count| {
            let from = Place::Held { container: 0, index };
            Deed::MoveThing { from, item_id, to: Place::Worn(to), count }
        };
        let quiver = |items: Vec<Item>| Container {
            item: Some(Item::new(QUIVER)),
            name: "quiver".into(),
            capacity: 2,
            has_parent: false,
            items,
        };
        // A bow and arrows without a quiver are no weapon.
        let mut inventory = Inventory::default();
        let bag = [Item::new(BOW), of(ARROW, 50)];
        assert_eq!(next(&inventory, &bag, None), None);
        // With one: the bow, then the quiver into the other hand, the shield out of the way.
        let bag = [Item::new(BOW), Item::new(QUIVER), of(ARROW, 50)];
        assert_eq!(next(&inventory, &bag, None), Some((from_bag(0, BOW, WEAPON_HAND, 1), Some(WEAPON_HAND))));
        inventory[WEAPON_HAND] = Some(Item::new(BOW));
        assert_eq!(next(&inventory, &bag[1..], None), Some((from_bag(0, QUIVER, QUIVER_HAND, 1), Some(QUIVER_HAND))));
        inventory[QUIVER_HAND] = Some(Item::new(SHIELD));
        let (stow, _) = next(&inventory, &bag[1..], None).unwrap();
        assert!(matches!(stow, Deed::MoveThing { from: Place::Worn(QUIVER_HAND), item_id: SHIELD, .. }));
        // Not before the bot has seen what is in it; then it is filled up.
        inventory[QUIVER_HAND] = Some(Item::new(QUIVER));
        let bag = [Item::new(HAM), of(ARROW, 50)];
        assert_eq!(next(&inventory, &bag, None), None);
        assert_eq!(next(&inventory, &bag, Some(&quiver(vec![]))), Some((from_bag(1, ARROW, QUIVER_HAND, 50), None)));
        let nearly = quiver(vec![of(ARROW, 100), of(ARROW, 80)]);
        assert_eq!(next(&inventory, &bag, Some(&nearly)), Some((from_bag(1, ARROW, QUIVER_HAND, 20), None)));
        assert_eq!(next(&inventory, &bag, Some(&quiver(vec![of(ARROW, 100), of(ARROW, 100)]))), None, "full");
        assert_eq!(next(&inventory, &bag, Some(&quiver(vec![of(BOLT, 5)]))), None, "kinds are not mixed");
        // The last one shot, and none in the backpack: the bow goes away, the quiver stays.
        let (stow, _) = next(&inventory, &[], Some(&quiver(vec![]))).unwrap();
        assert!(matches!(stow, Deed::MoveThing { from: Place::Worn(WEAPON_HAND), item_id: BOW, .. }));
        inventory[WEAPON_HAND] = None;
        assert_eq!(next(&inventory, &[Item::new(BOW)], Some(&quiver(vec![]))), None);
        // It takes the bow up again next to the quiver it wears.
        let bag = [Item::new(BOW), of(ARROW, 9)];
        let bow = from_bag(0, BOW, WEAPON_HAND, 1);
        assert_eq!(next(&inventory, &bag, Some(&quiver(vec![]))), Some((bow, Some(WEAPON_HAND))));
        // With a spear and no arrows the empty quiver only keeps a shield out.
        inventory[WEAPON_HAND] = Some(of(SPEAR, 5));
        let bag = [Item::new(BOW)];
        assert_eq!(next(&inventory, &bag, Some(&quiver(vec![]))), None);
        let bag = [Item::new(BOW), Item::new(SHIELD)];
        let (stow, _) = next(&inventory, &bag, Some(&quiver(vec![]))).unwrap();
        assert!(matches!(stow, Deed::MoveThing { from: Place::Worn(QUIVER_HAND), item_id: QUIVER, .. }));
    }

    #[test]
    fn a_paladin_keeps_its_shield_until_there_is_room_for_both_spear_and_shield() {
        use ot_data::items::{Gear, WornOn};

        let mut types = items_with_quivers();
        let shield = Gear { on: WornOn::Shield, worth: 10, line: String::new(), level: 0, vocations: vec![] };
        types.set_gear(SHIELD, shield);
        let mut world = World::new(std::rc::Rc::new(types), crate::profile::rules());
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        world.inventory[WEAPON_HAND] = Some(Item::new(SPEAR));
        world.inventory[QUIVER_HAND] = Some(Item::new(SHIELD));
        let arrows = Item { id: ARROW, subtype: Some(100) };
        let items = vec![Item::new(HAM), Item::new(BOW), Item::new(QUIVER), arrows, arrows, arrows];
        let bag = Container { item: Some(Item::new(BACKPACK)), capacity: 7, items, ..Default::default() };
        world.containers.insert(0, bag);
        let (mut pack, mut rng) = (Pack::of("paladin").with_open_bag(0), Rng::seeded(1));
        let mut run = |world: &mut World, start| {
            let mut moves = Vec::new();
            for tick in start..start + 240 {
                let mut out = Vec::new();
                pack.tick(world, &Knowledge::default(), f64::from(tick) * 0.25, &mut rng, &mut out);
                for deed in out {
                    match deed {
                        Deed::UseItem { item_id: QUIVER, index, .. } => {
                            let open = Container { item: Some(Item::new(QUIVER)), capacity: 4, ..Default::default() };
                            world.containers.insert(index, open);
                        }
                        Deed::MoveThing { item_id, from, to, .. } => {
                            moves.push(item_id);
                            let bag = &mut world.containers.get_mut(&0).unwrap().items;
                            if let (ARROW, Place::Held { index, .. }, Place::Worn(QUIVER_HAND)) = (item_id, from, to) {
                                let pile = bag.remove(usize::from(index));
                                world.containers.get_mut(&1).unwrap().items.push(pile);
                            } else {
                                carry_out(&deed, &mut world.inventory, bag);
                                if item_id == QUIVER && to == Place::Worn(BACK) {
                                    world.containers.remove(&1);
                                }
                            }
                        }
                        _ => panic!("{deed:?}"),
                    }
                }
            }
            moves
        };
        let hands = |world: &World| [WEAPON_HAND, QUIVER_HAND].map(|slot| world.inventory[slot].map(|i| i.id));
        // One free place holds the shield, but then where would the spear go?
        let moves = run(&mut world, 1);
        assert!(moves.is_empty(), "{moves:?}");
        assert_eq!(hands(&world), [Some(SPEAR), Some(SHIELD)]);
        // After a meal there is room for both.
        world.containers.get_mut(&0).unwrap().items.remove(0);
        assert_eq!(run(&mut world, 241), [SHIELD, SPEAR, BOW, QUIVER, ARROW, ARROW, ARROW]);
        assert_eq!(hands(&world), [Some(BOW), Some(QUIVER)]);
        assert_eq!(world.containers[&1].items, [arrows; 3]);
        // Out of arrows, back to the spear and shield.
        world.containers.get_mut(&1).unwrap().items.clear();
        assert_eq!(run(&mut world, 481), [BOW, SPEAR, QUIVER, SHIELD]);
        assert_eq!(hands(&world), [Some(SPEAR), Some(SHIELD)]);
    }

    #[test]
    fn a_quiver_put_away_empty_is_not_taken_for_a_full_one() {
        let mut world = World::new(std::rc::Rc::new(items_with_quivers()), crate::profile::rules());
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        world.inventory[WEAPON_HAND] = Some(Item { id: SPEAR, subtype: Some(5) });
        let bag = |items| Container { item: Some(Item::new(BACKPACK)), items, ..Default::default() };
        world.containers.insert(0, bag(vec![Item::new(BOW), Item::new(QUIVER)]));
        let mut pack = Pack::of("paladin").with_open_bag(0);
        let throws = |pack: &Pack, world: &World| pack.throws_left(world);
        assert_eq!(throws(&pack, &world), None, "never looked into: it may be full, and the bow is the better weapon");
        pack.last_quiver = Some(Container { items: vec![Item::new(HAM)], ..Default::default() });
        assert_eq!(throws(&pack, &world), Some(5), "nothing in it that a bow shoots");
        pack.last_quiver = Some(Container::default());
        assert_eq!(throws(&pack, &world), Some(5), "it goes on with its spears");
        let arrows = Item { id: ARROW, subtype: Some(50) };
        world.containers.insert(0, bag(vec![Item::new(BOW), Item::new(QUIVER), arrows]));
        assert_eq!(throws(&pack, &world), None, "arrows again: the bow");
        pack.last_quiver = Some(bag(vec![arrows]));
        assert_eq!(pack.shots(&world, "arrow"), 100, "both in the backpack and in the stowed quiver");
    }

    #[test]
    fn a_beginner_can_throw_spears_but_prefers_a_blade_until_it_becomes_a_mage() {
        let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
        world.inventory[WEAPON_HAND] = Some(Item::new(SPEAR));
        let mut pack = Pack::of("none").with_open_bag(0);
        assert_eq!(pack.fights_with(&world), Some(WeaponKind::Distance));
        let items = vec![Item::new(SWORD), Item::new(WAND)];
        world.containers.insert(0, Container { items, ..Default::default() });
        assert_eq!(pack.fights_with(&world), Some(WeaponKind::Melee));
        pack.refused(WAND);
        pack.set_vocation("Druid");
        assert_eq!(pack.fights_with(&world), Some(WeaponKind::Wand));
    }

    #[test]
    fn a_druid_waits_for_the_level_of_its_rod() {
        let mut types = items();
        types.set_gear(
            WAND,
            ot_data::items::Gear {
                on: ot_data::items::WornOn::WeaponHand,
                worth: 10,
                line: "wand".into(),
                level: 9,
                vocations: vec!["druid".into()],
            },
        );
        let mut world = World::new(std::rc::Rc::new(types), crate::profile::rules());
        world.inventory[WEAPON_HAND] = Some(Item::new(SPEAR));
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        world.containers.insert(0, Container { capacity: 2, items: vec![Item::new(WAND)], ..Default::default() });
        let mut pack = Pack::of("druid").with_open_bag(0);
        pack.shops.took_to_sell(WAND, 1);
        let mut rng = Rng::seeded(1);
        let mut out = Vec::new();
        world.stats.level = 8;
        pack.tick(&world, &Knowledge::default(), 1.0, &mut rng, &mut out);
        assert!(out.is_empty());
        world.stats.level = 9;
        assert!(pack.needs_gear(&world, WAND));
        for tick in 2..20 {
            pack.tick(&world, &Knowledge::default(), f64::from(tick), &mut rng, &mut out);
            for deed in out.drain(..) {
                carry_out(&deed, &mut world.inventory, &mut world.containers.get_mut(&0).unwrap().items);
            }
        }
        assert_eq!(world.inventory[WEAPON_HAND], Some(Item::new(WAND)));
    }

    #[test]
    fn an_archer_puts_aside_only_a_shield_it_can_use() {
        let mut types = items_with_quivers();
        types.set_gear(
            SHIELD,
            ot_data::items::Gear {
                on: ot_data::items::WornOn::Shield,
                worth: 10,
                line: String::new(),
                level: 9,
                vocations: vec!["paladin".into()],
            },
        );
        let mut world = World::new(std::rc::Rc::new(types), crate::profile::rules());
        world.inventory[WEAPON_HAND] = Some(Item::new(BOW));
        world.inventory[QUIVER_HAND] = Some(Item::new(QUIVER));
        world.containers.insert(0, Container { items: vec![Item::new(SHIELD)], ..Default::default() });
        for (vocation, level, refused, spare) in
            [("knight", 9, false, 1), ("paladin", 8, false, 1), ("paladin", 9, true, 1), ("paladin", 9, false, 0)]
        {
            let mut pack = Pack::of(vocation).with_open_bag(0);
            world.stats.level = level;
            if refused {
                pack.refused(SHIELD);
            }
            assert_eq!(pack.spares(&world)[&SHIELD], spare);
        }
    }

    #[test]
    fn better_equipment_from_the_backpack_goes_on_and_the_old_piece_is_for_sale() {
        const OLD: u16 = 12;
        const PLATE: u16 = 13;
        let mut types = items();
        for (id, worth) in [(OLD, 4), (PLATE, 10)] {
            let (on, line) = (ot_data::items::WornOn::Body, String::new());
            types.set_gear(id, ot_data::items::Gear { on, worth, line, level: 0, vocations: vec![] });
        }
        let mut world = World::new(std::rc::Rc::new(types), crate::profile::rules());
        world.inventory[WEAPON_HAND] = Some(Item::new(SWORD));
        world.inventory[Slot::Armor] = Some(Item::new(OLD));
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        let bag = |id| Container {
            item: Some(Item::new(BACKPACK)),
            capacity: 2,
            items: vec![Item::new(id)],
            ..Default::default()
        };
        world.containers.insert(0, bag(PLATE));
        let mut rng = Rng::seeded(1);
        let mut run = |pack: &mut Pack, world: &World, now: f64| {
            let mut out = Vec::new();
            pack.tick(world, &Knowledge::default(), now, &mut rng, &mut out);
            out
        };
        let swap = Deed::MoveThing {
            from: Place::Held { container: 0, index: 0 },
            item_id: PLATE,
            to: Place::Worn(Slot::Armor),
            count: 1,
        };
        let mut pack = Pack::of("knight").with_open_bag(0);
        pack.shops.took_to_sell(PLATE, 1);
        world.containers.get_mut(&0).unwrap().items.push(Item::new(HAM));
        for now in [1.0, 5.0, 10.0, 15.0] {
            assert!(run(&mut pack, &world, now).is_empty(), "the bag is full");
        }
        assert!(!pack.refuses(PLATE));
        world.containers.get_mut(&0).unwrap().items.pop();
        assert_eq!(run(&mut pack, &world, 16.0), std::slice::from_ref(&swap));
        assert!(!pack.hands_free(16.1));
        // A change elsewhere, even the same item in a free hand, says nothing about the armour.
        world.inventory[QUIVER_HAND] = Some(Item::new(PLATE));
        assert!(run(&mut pack, &world, 16.1).is_empty());
        assert_eq!(pack.dressed, None);
        assert_eq!((pack.shops.for_sale(OLD), pack.shops.for_sale(PLATE)), (0, 1));
        world.inventory[QUIVER_HAND] = None;
        world.inventory[Slot::Armor] = None;
        assert!(run(&mut pack, &world, 16.2).is_empty());
        assert_eq!(pack.dressed, None, "the old piece off is not the new one on");
        world.inventory[Slot::Armor] = Some(Item::new(PLATE));
        world.containers.insert(0, bag(OLD));
        assert!((17..100).all(|now| run(&mut pack, &world, f64::from(now)).is_empty()), "once is enough");
        assert_eq!((pack.shops.for_sale(OLD), pack.shops.for_sale(PLATE)), (1, 0));
        assert_eq!(pack.dressed, Some((PLATE, Some(OLD))));
        // Refused twice: it goes to the shop once, even if it was on the list already.
        world.inventory[Slot::Armor] = Some(Item::new(OLD));
        world.containers.insert(0, bag(PLATE));
        for listed in [0, 1] {
            let mut pack = Pack::of("knight").with_open_bag(0);
            pack.shops.took_to_sell(PLATE, listed);
            assert_eq!(run(&mut pack, &world, 1.0), std::slice::from_ref(&swap));
            let again: Vec<Deed> = (2..100).flat_map(|now| run(&mut pack, &world, f64::from(now))).collect();
            assert_eq!(again, std::slice::from_ref(&swap));
            assert!(pack.refuses(PLATE));
            assert_eq!((pack.shops.for_sale(OLD), pack.shops.for_sale(PLATE), pack.dressed), (0, 1, None));
        }
    }

    #[test]
    fn a_meal_opening_the_backpack_and_taking_up_a_blade_each_wait_their_turn() {
        let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        world.inventory[BELT] = Some(Item::new(HAM));
        world.stats.max_health = 100;
        world.stats.health = 80;
        let mut knowledge = Knowledge::default();
        knowledge.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let eat = Eat { every: (5.0, 5.0) };
        let mut pack = Pack { next_try: Some(1.0), ..Pack::default() };
        let (mut rng, mut out) = (Rng::seeded(1), Vec::new());
        assert!(pack.eat(&eat, &world, &knowledge, &mut rng, 1.0, &mut out).is_some());
        pack.tick(&world, &knowledge, 1.1, &mut rng, &mut out);
        assert!(matches!(out[..], [Deed::UseItem { item_id: HAM, .. }]));
        out.clear();
        pack.tick(&world, &knowledge, 6.0, &mut rng, &mut out);
        assert!(matches!(out[..], [Deed::UseItem { item_id: BACKPACK, .. }]));
        assert!(pack.eat(&eat, &world, &knowledge, &mut rng, 6.0, &mut out).is_none());
        let bag = Container { item: Some(Item::new(BACKPACK)), items: vec![Item::new(SWORD)], ..Default::default() };
        world.containers.insert(0, bag);
        out.clear();
        pack.tick(&world, &knowledge, 6.1, &mut rng, &mut out);
        pack.tick(&world, &knowledge, 6.2, &mut rng, &mut out);
        assert!(out.is_empty());
        pack.tick(&world, &knowledge, 9.0, &mut rng, &mut out);
        assert!(matches!(out[..], [Deed::MoveThing { item_id: SWORD, .. }]));
        assert!(pack.eat(&eat, &world, &knowledge, &mut rng, 9.1, &mut out).is_none());
        world.containers.get_mut(&0).unwrap().items.clear();
        pack.tick(&world, &knowledge, 9.2, &mut rng, &mut out);
        assert!(pack.arming.is_some(), "the sword left the bag but has yet to reach the hand");
        world.inventory[WEAPON_HAND] = Some(Item::new(SWORD));
        pack.tick(&world, &knowledge, 9.3, &mut rng, &mut out);
        assert!(pack.arming.is_none());
        assert_eq!(pack.last_request(), 9.0);
        assert!(pack.eat(&eat, &world, &knowledge, &mut rng, 12.0, &mut out).is_some());
    }

    #[test]
    fn arrows_that_did_not_reach_the_quiver_are_put_in_again_within_seconds() {
        let mut world = World::new(std::rc::Rc::new(items_with_quivers()), crate::profile::rules());
        world.inventory[WEAPON_HAND] = Some(Item::new(BOW));
        world.inventory[QUIVER_HAND] = Some(Item::new(QUIVER));
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        let open = |id, items| Container { item: Some(Item::new(id)), capacity: 6, items, ..Default::default() };
        let arrows = Item { id: ARROW, subtype: Some(100) };
        world.containers.insert(0, open(BACKPACK, vec![arrows]));
        let (mut pack, mut rng) = (Pack::of("paladin").with_open_bag(0), Rng::seeded(1));
        let mut asks = |pack: &mut Pack, world: &World, now: f64| {
            let mut out = Vec::new();
            pack.tick(world, &Knowledge::default(), now, &mut rng, &mut out);
            out
        };
        assert!(matches!(asks(&mut pack, &world, 1.0)[..], [Deed::UseItem { .. }]), "it looks into the quiver");
        world.containers.insert(1, open(QUIVER, vec![]));
        assert!(asks(&mut pack, &world, 1.1).is_empty(), "nobody does both in one go");
        // The server forgets the first two, as it does when a step comes between.
        let mut asked = Vec::new();
        for t in 12..3000 {
            let now = f64::from(t) / 10.0;
            for deed in asks(&mut pack, &world, now) {
                assert!(
                    matches!(deed, Deed::MoveThing { item_id: ARROW, to: Place::Worn(QUIVER_HAND), .. }),
                    "{deed:?}"
                );
                asked.push(now);
                if asked.len() == 3 {
                    world.containers.insert(0, open(BACKPACK, vec![]));
                    world.containers.insert(1, open(QUIVER, vec![arrows]));
                }
            }
        }
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert!(asked[1] - asked[0] < 6.0 && asked[2] - asked[1] < 9.0, "{asked:?}");
        assert!(!pack.refuses(ARROW) && pack.fights_with(&world) == Some(WeaponKind::Distance));
        // One that never goes in is not asked for over and over.
        world.containers.insert(0, open(BACKPACK, vec![arrows]));
        let often = (3000..39_000).filter(|t| !asks(&mut pack, &world, f64::from(*t) / 10.0).is_empty()).count();
        assert!((8..=16).contains(&often), "{often} times in an hour");
        // But that keeps it from nothing else: with a spear instead, the bow goes at once.
        world.containers.insert(0, open(BACKPACK, vec![Item { id: SPEAR, subtype: Some(5) }]));
        world.containers.insert(1, open(QUIVER, vec![]));
        let next: Vec<Deed> = (39_000..39_050).flat_map(|t| asks(&mut pack, &world, f64::from(t) / 10.0)).collect();
        assert!(matches!(next[..], [Deed::MoveThing { item_id: BOW, .. }, ..]), "{next:?}");
    }

    #[test]
    fn a_number_that_was_asked_for_is_not_given_away_again() {
        let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
        world.containers.insert(1, Container::default());
        assert_eq!(free_number(&world, [None, None], &[]), Some(0));
        assert_eq!(free_number(&world, [Some(0), Some(2)], &[]), Some(3));
        let late = Opening { number: 2, item: 600, since: 0.0, in_body: false };
        assert_eq!(free_number(&world, [Some(0), None], &[late]), Some(3), "a body may still open there");
    }

    #[test]
    fn a_late_answer_for_the_worn_backpack_keeps_its_number() {
        let mut world = crate::world::tests::world();
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        let mut pack = Pack { next_try: Some(0.0), ..Pack::default() };
        let (town, mut rng, mut out) = (Knowledge::default(), Rng::seeded(1), Vec::new());
        pack.tick(&world, &town, 1.0, &mut rng, &mut out);
        assert_eq!(out, [Deed::UseItem { at: Place::Worn(BACK), item_id: BACKPACK, index: 0 }]);
        out.clear();
        pack.tick(&world, &town, 4.0, &mut rng, &mut out);
        assert_eq!(pack.window(&world), Some(1));
        world.containers.insert(0, Container { item: Some(Item::new(BACKPACK)), ..Default::default() });
        pack.tick(&world, &town, 5.0, &mut rng, &mut out);
        assert_eq!(out, [Deed::CloseContainer(0)]);
    }

    #[test]
    fn a_body_it_has_walked_away_from_does_not_keep_the_arrows_out_of_the_quiver() {
        let mut world = World::new(std::rc::Rc::new(items_with_quivers()), crate::profile::rules());
        world.inventory[WEAPON_HAND] = Some(Item::new(BOW));
        world.inventory[QUIVER_HAND] = Some(Item::new(QUIVER));
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        let open = |id, items| Container { item: Some(Item::new(id)), capacity: 6, items, ..Default::default() };
        world.containers.insert(0, open(BACKPACK, vec![Item { id: ARROW, subtype: Some(100) }]));
        world.containers.insert(1, open(QUIVER, vec![]));
        let (mut pack, mut rng) = (Pack::of("paladin").with_open_bag(0), Rng::seeded(1));
        let at = Position::new(100, 100, 7);
        pack.job = Some(Job { at, ..Job::default() });
        let mut asks = |now: f64| {
            let mut out = Vec::new();
            pack.tick(&world, &Knowledge::default(), now, &mut rng, &mut out);
            out
        };
        assert!(asks(JOB_SECONDS).is_empty(), "its hands are at the body");
        assert!(matches!(asks(JOB_SECONDS + 0.1)[..], [Deed::MoveThing { item_id: ARROW, .. }]));
    }

    #[test]
    fn opening_a_body_and_taking_something_both_keep_the_hands_busy_from_the_request() {
        use crate::world::tests::{world, DEAD_RAT, NUGGET};
        use ot_game::{Report, Thing};
        let mut world = world();
        let at = Position::new(101, 100, 7);
        let thing = Thing::Item(Item::new(DEAD_RAT));
        world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        let mut pack = Pack { bodies: vec![lies(at, 0.0, Whose::Own)], ..Pack::default() };
        let loot = Loot { take: vec!["gold nugget".into()], free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
        let (knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
        let mut run = |pack: &mut Pack, world: &World, now: f64| {
            let mut out = Vec::new();
            pack.loot(&loot, world, &knowledge, &mut mover, &mut rng, false, now, &mut out);
            out
        };
        assert!(run(&mut pack, &world, 0.0).is_empty());
        assert!(matches!(run(&mut pack, &world, 1.0)[..], [Deed::UseItem { item_id: DEAD_RAT, index: 0, .. }]));
        assert!(!pack.hands_free(1.1));
        let body = Container { item: Some(Item::new(DEAD_RAT)), items: vec![Item::new(NUGGET)], ..Default::default() };
        world.containers.insert(0, body);
        assert!(run(&mut pack, &world, 2.0).is_empty());
        assert!(!pack.is_taking());
        assert!(matches!(run(&mut pack, &world, 3.0)[..], [Deed::MoveThing { item_id: NUGGET, .. }]));
        assert!(!pack.hands_free(3.1));
        // Until it is out of the body, or has not come out for too long.
        assert!(pack.is_taking());
        run(&mut pack, &world, 3.0 + ANSWER_SECONDS + 0.1);
        assert!(!pack.is_taking());
    }

    #[test]
    fn a_body_keeps_its_order_and_the_extra_find_comes_last() {
        use crate::world::tests::{world, DEAD_RAT, NUGGET, OLD_SHOE};
        let mut town = crate::knowledge::tests::knowledge(&["##L##", "#...#", "#.T.#", "#.N.#", "#####"]);
        town.learn_wares("Rashid", vec![ot_data::npcs::Ware { item: NUGGET, charges: 0, pays: 20 }]);
        town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        town.values.insert(OLD_SHOE, crate::value::Value { equipment: false, effort: 45.0 });
        let mut world = world();
        world.rules = Box::leak(Box::new(Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
        let at = Position::new(102, 101, 7);
        world.pos = Some(at);
        let mut types = world.items().clone();
        types.get_mut(OLD_SHOE).unwrap().weight = 100;
        world.set_items_for_tests(std::rc::Rc::new(types));
        world.stats.free_capacity = 4000;
        world.containers.insert(0, Container { capacity: 10, ..Default::default() });
        let items = [OLD_SHOE, NUGGET, HAM].map(Item::new).to_vec();
        world.containers.insert(1, Container { item: Some(Item::new(DEAD_RAT)), items, ..Default::default() });
        let job = Job { at, open: Some(1), ..Default::default() };
        let mut pack = Pack { job: Some(job), ..Default::default() }.with_open_bag(0);
        pack.depot.limits = Some(crate::brain::collect::Limits { effort: 30.0, share: 0.02 });
        let loot = Loot { take: vec![], free_ounces: 30, food: 1, worth: Some(20), keep: vec![] };
        for (i, expected) in [NUGGET, HAM, OLD_SHOE].into_iter().enumerate() {
            let mut out = Vec::new();
            let now = 1.0 + 2.0 * i as f64;
            pack.loot(&loot, &world, &town, &mut Mover::default(), &mut Rng::seeded(1), false, now, &mut out);
            assert!(matches!(out[..], [Deed::MoveThing { item_id, .. }] if item_id == expected));
            world.containers.get_mut(&1).unwrap().items.retain(|it| it.id != expected);
            world.containers.get_mut(&0).unwrap().items.push(Item::new(expected));
            pack.loot(&loot, &world, &town, &mut Mover::default(), &mut Rng::seeded(1), false, now + 1.0, &mut out);
        }
        assert_eq!(pack.shops.for_sale(OLD_SHOE), 1);
    }

    fn a_nugget_for_the_box() -> (World, Knowledge, Loot) {
        use crate::world::tests::{world, NUGGET};
        let mut town = crate::knowledge::tests::knowledge(&["##L##", "#...#", "#.T.#", "#####"]);
        town.values.insert(NUGGET, crate::value::Value { equipment: false, effort: 45.0 });
        let mut world = world();
        world.rules = Box::leak(Box::new(Rules { depot: Some(ot_sim::DEPOT), ..*world.rules }));
        let at = Position::new(102, 101, 7);
        world.pos = Some(at);
        let mut items = world.items().clone();
        let kind = items.get_mut(NUGGET).unwrap();
        kind.weight = 100;
        kind.flags |= flag::STACKABLE;
        world.set_items_for_tests(std::rc::Rc::new(items));
        world.stats.free_capacity = 3350;
        let loot = Loot { take: Vec::new(), free_ounces: 30, food: 0, worth: None, keep: Vec::new() };
        (world, town, loot)
    }

    #[test]
    fn only_what_reaches_the_backpack_is_marked_for_sale() {
        use crate::world::tests::{DEAD_RAT, NUGGET};
        let (mut world, town, loot) = a_nugget_for_the_box();
        let at = world.pos.unwrap();
        let pile = |n| Item { id: NUGGET, subtype: Some(n) };
        for received in [0, 2, 3] {
            world.containers.insert(0, Container { capacity: 10, items: vec![pile(1)], ..Default::default() });
            let body = Container { item: Some(Item::new(DEAD_RAT)), items: vec![pile(3)], ..Default::default() };
            world.containers.insert(1, body);
            let job = Job { at, open: Some(1), ..Default::default() };
            let mut pack = Pack { job: Some(job), ..Default::default() }.with_open_bag(0);
            pack.depot.limits = Some(crate::brain::collect::Limits { effort: 30.0, share: 0.02 });
            let mut run = |world: &World, now| {
                let mut out = Vec::new();
                pack.loot(&loot, world, &town, &mut Mover::default(), &mut Rng::seeded(1), false, now, &mut out);
                out
            };
            assert!(matches!(run(&world, 1.0)[..], [Deed::MoveThing { item_id: NUGGET, count: 3, .. }]));
            world.containers.get_mut(&1).unwrap().items.clear();
            // A pile is filled up first, and the rest comes a moment later.
            world.containers.get_mut(&0).unwrap().items[0] = pile(1 + received.min(1));
            run(&world, 2.0);
            world.containers.get_mut(&0).unwrap().items[0] = pile(1 + received);
            run(&world, 1.0 + ANSWER_SECONDS + 0.1);
            assert!(!pack.is_taking());
            assert_eq!(pack.shops.for_sale(NUGGET), u32::from(received));
        }
    }

    #[test]
    fn crystal_coins_from_a_monster_count_at_the_shop_and_the_bank_but_bags_stay_shut() {
        use crate::brain::{banking, shopping, Behavior};
        use crate::world::tests::{world, DEAD_RAT, POTION};
        const CRYSTAL: u16 = 11;
        let mut world = world();
        let mut types = world.items().clone();
        types.add(ot_data::ItemType { id: BACKPACK, kind: ItemKind::Container, ..Default::default() });
        types.add(ot_data::ItemType { id: CRYSTAL, flags: flag::STACKABLE, ..Default::default() });
        types.set_name(CRYSTAL, "crystal coin");
        world.set_items_for_tests(std::rc::Rc::new(types));
        world.stats.free_capacity = 10_000;
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let defs = Behavior::load(&files, &[], world.rules).unwrap().pack;
        let loot = defs.loot.unwrap();
        let coins = Item { id: CRYSTAL, subtype: Some(2) };
        let at = world.pos.unwrap();
        for whose in [Whose::Own, Whose::Others, Whose::Found, Whose::Beaten] {
            let job = Job { at, open: Some(1), whose, ..Default::default() };
            let mut pack = Pack { job: Some(job), ..Pack::default() }.with_open_bag(0);
            world.containers.insert(0, Container { capacity: 10, ..Default::default() });
            let items = vec![Item::new(BACKPACK), Item::new(POTION), coins];
            world.containers.insert(1, Container { item: Some(Item::new(DEAD_RAT)), items, ..Default::default() });
            let mut out = Vec::new();
            for now in 1..=3 {
                pack.loot(
                    &loot,
                    &world,
                    &Knowledge::default(),
                    &mut Mover::default(),
                    &mut Rng::seeded(1),
                    false,
                    f64::from(now),
                    &mut out,
                );
                if now == 1 {
                    assert!(matches!(out[..], [Deed::MoveThing { item_id: CRYSTAL, count: 2, .. }]));
                    world.containers.get_mut(&1).unwrap().items.pop();
                    world.containers.get_mut(&0).unwrap().items.push(coins);
                }
            }
            assert_eq!(out[1..], [Deed::CloseContainer(1)]);
            assert_eq!(shopping::gold(&world, pack.carried(&world)), 20_000);
            assert_eq!(banking::surplus(&pack, &world, defs.savings), 20_000 - defs.savings.unwrap().pocket);
        }
    }

    #[test]
    fn prey_in_reach_does_not_send_a_fighting_bot_to_a_distant_monster() {
        let (mut world, town, loot) = a_nugget_for_the_box();
        let here = world.pos.unwrap();
        let fight = here.offset(-2, 0).unwrap();
        let mut pack = Pack::default().with_a_body(here.offset(4, 0).unwrap(), true);
        pack.prey_fell(&world, 1, Some((here, 0)), 0.0);
        let (mut mover, mut rng, mut out) = (Mover::default(), Rng::seeded(1), Vec::new());
        mover.go(fight, 0, 0.0);
        assert!(!pack.loot_in_reach(&loot, &world, &town, &mut mover, &mut rng, false, 1.0, &mut out));
        assert_eq!(mover.goal(), Some(fight));
        assert!(pack.job.is_none());

        // With only prey left, even the check for room waits until the fight is over.
        pack.bodies.retain(|lies| lies.whose == Whose::Prey);
        world.stats.free_capacity = 0;
        assert!(!pack.loot(&loot, &world, &town, &mut mover, &mut rng, false, 2.0, &mut out));
        assert!(pack.has_prey());
    }

    #[test]
    fn prey_supplies_must_suit_the_archer_and_its_level() {
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let mut world = crate::world::tests::world();
        let defs = crate::brain::Behavior::load(&files, &[], world.rules).unwrap().reflexes;
        let mut types = items();
        types.set_name(11, "strong health potion");
        types.set_name(12, "great health potion");
        world.set_items_for_tests(std::rc::Rc::new(types));
        let pack = Pack::of("paladin");
        let uses = |world: &World, id| pack.uses_supply(world, &Knowledge::default(), &defs, id);
        assert!(!uses(&world, ARROW));
        world.inventory[WEAPON_HAND] = Some(Item::new(BOW));
        assert!(uses(&world, ARROW));
        world.stats.level = 49;
        assert!(!uses(&world, 11));
        world.stats.level = 80;
        assert!(uses(&world, 11));
        assert!(!uses(&world, 12));
    }

    #[test]
    fn only_a_lone_visitor_at_a_fresh_unshared_kill_counts_and_only_once() {
        use crate::brain::tests::appears;
        use crate::world::tests::{DEAD_RAT, NUGGET};
        use ot_game::{PartyMark, Report, Thing};

        let visitor = 0x1000_0010;
        for case in ["alone", "two", "one left", "party", "helped", "free"] {
            let (mut world, knowledge, mut loot) = a_nugget_for_the_box();
            loot.take.push("gold nugget".into());
            let at = world.pos.unwrap().offset(1, 0).unwrap();
            let beside = at.offset(1, 0).unwrap();
            let mut pack = Pack { grudges: true, ..Default::default() };
            appears(&mut world, RATS, "Rat", at);
            pack.watch(&world, &knowledge, Some(RATS), 0.0);
            if case == "helped" {
                appears(&mut world, visitor, "Visitor", beside);
                pack.watch_company(&world);
                world.creatures.get_mut(&visitor).unwrap().visible = false;
                pack.watch(&world, &knowledge, Some(RATS), 0.5);
            }
            world.apply(Report::CreatureHealth { id: RATS, percent: 0 }, 1.0, &mut Vec::new());
            let thing = Thing::Item(Item::new(DEAD_RAT));
            world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing }, 1.0, &mut Vec::new());
            pack.watch(&world, &knowledge, None, 1.0);
            assert_eq!(pack.bodies[0].owned_until.is_some(), case != "helped");
            let (mut mover, mut rng) = (Mover::default(), Rng::seeded(1));
            let mut run = |world: &World, now| {
                pack.loot(&loot, world, &knowledge, &mut mover, &mut rng, false, now, &mut Vec::new());
                pack.robbed_by.take()
            };
            assert!(run(&world, 2.0).is_none());
            assert!(run(&world, 3.0).is_none());
            let items = vec![Item::new(NUGGET); 3];
            world.containers.insert(0, Container { item: Some(Item::new(DEAD_RAT)), items, ..Default::default() });
            if case == "helped" {
                world.creatures.get_mut(&visitor).unwrap().visible = true;
            } else {
                appears(&mut world, visitor, "Visitor", beside);
            }
            if case == "party" {
                world.creatures.get_mut(&visitor).unwrap().party_shield = PartyMark::Member;
            }
            if matches!(case, "two" | "one left") {
                appears(&mut world, visitor + 1, "Other", at.offset(0, 1).unwrap());
            }
            assert!(run(&world, 4.0).is_none());
            if case == "one left" {
                world.creatures.get_mut(&(visitor + 1)).unwrap().visible = false;
            }
            let now = if case == "free" { 1.0 + world.rules.things.body_owner_seconds } else { 5.0 };
            world.containers.get_mut(&0).unwrap().items.pop();
            let loss = run(&world, now);
            assert_eq!(loss.as_ref().is_some_and(|(_, sure)| *sure), case == "alone", "{case}");
            if case == "two" {
                assert!(loss.is_none());
            }
            if case == "alone" {
                // The bot takes one itself, then the visitor takes the last.
                world.containers.get_mut(&0).unwrap().items.pop();
                assert!(run(&world, now + 1.0).is_none());
                world.containers.get_mut(&0).unwrap().items.pop();
                assert_eq!(run(&world, now + 2.0), Some(("Visitor".into(), false)));
            }
        }
    }

    #[test]
    fn nobody_is_blamed_for_taking_from_hunted_prey() {
        let (mut world, town, loot) = a_nugget_for_the_box();
        let at = world.pos.unwrap();
        crate::brain::tests::appears(&mut world, 0x1000_0010, "Visitor", at.offset(1, 0).unwrap());
        world.containers.insert(1, Container::default());
        for (whose, blamed) in [(Whose::Beaten, Some("Visitor")), (Whose::Prey, None)] {
            let job = Job { at, open: Some(1), held: Some(1), whose, ..Default::default() };
            let mut pack = Pack { job: Some(job), ..Default::default() };
            pack.loot_with(
                &loot,
                Some(&ReflexDefs::default()),
                &world,
                &town,
                &mut Mover::default(),
                &mut Rng::seeded(1),
                false,
                1.0,
                &mut Vec::new(),
            );
            assert_eq!(pack.robbed_by.as_ref().map(|(name, _)| name.as_str()), blamed);
        }
    }

    #[test]
    fn only_its_own_monster_gives_a_find_and_it_leaves_room_for_supplies() {
        use crate::world::tests::{DEAD_HUMAN, DEAD_RAT, NUGGET};
        let (mut world, town, loot) = a_nugget_for_the_box();
        let at = world.pos.unwrap();
        let mut take = |whose, corpse, capacity| {
            world.containers.insert(0, Container { capacity, ..Default::default() });
            let items = vec![Item { id: NUGGET, subtype: Some(8) }];
            world.containers.insert(1, Container { item: Some(Item::new(corpse)), items, ..Default::default() });
            let job = Job { at, open: Some(1), whose, ..Default::default() };
            let mut pack = Pack { job: Some(job), ..Default::default() }.with_open_bag(0);
            pack.depot.limits = Some(crate::brain::collect::Limits { effort: 30.0, share: 0.02 });
            let mut out = Vec::new();
            pack.loot(&loot, &world, &town, &mut Mover::default(), &mut Rng::seeded(1), false, 1.0, &mut out);
            out
        };
        assert!(matches!(take(Whose::Own, DEAD_RAT, 3)[..], [Deed::MoveThing { count: 3, .. }]));
        for (whose, corpse, slots) in [
            (Whose::Beaten, DEAD_HUMAN, 3),
            (Whose::Own, DEAD_HUMAN, 3),
            (Whose::Others, DEAD_RAT, 3),
            (Whose::Own, DEAD_RAT, 2),
        ] {
            assert_eq!(take(whose, corpse, slots), [Deed::CloseContainer(1)]);
        }
    }

    #[test]
    fn short_of_room_it_leaves_bodies_shut_whoever_killed_the_monster() {
        use crate::world::tests::{world, DEAD_RAT};
        use ot_game::{Report, Thing};

        let mut world = world();
        let at = Position::new(101, 100, 7);
        let thing = Thing::Item(Item::new(DEAD_RAT));
        world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        let loot = Loot { take: Vec::new(), free_ounces: 17, food: 0, worth: None, keep: Vec::new() };
        let (knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
        for whose in [Whose::Own, Whose::Others, Whose::Found] {
            for free in [1699, 1700] {
                world.stats.free_capacity = free;
                let mut pack = Pack { free: true, bodies: vec![lies(at, 0.0, whose)], ..Pack::default() };
                let mut out = Vec::new();
                for now in [0.0, 1.0] {
                    let busy = pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, now, &mut out);
                    assert_eq!(busy, free == 1700);
                }
                assert_eq!(matches!(out[..], [Deed::UseItem { item_id: DEAD_RAT, .. }]), free == 1700);
            }
        }
    }

    #[test]
    fn a_full_bag_makes_one_place_at_a_time_only_for_valuable_prey_loot() {
        use ot_data::items::{Gear, WornOn};
        const VIAL: u16 = 11;
        const WING: u16 = 12;
        const GEM: u16 = 13;
        const PLATE: u16 = 14;
        const BAG: u16 = 15;
        let mut types = items();
        types.add(ot_data::ItemType { id: VIAL, group: ItemGroup::Fluid, ..Default::default() });
        types.add(ot_data::ItemType { id: BAG, group: ItemGroup::Container, ..Default::default() });
        for (id, name) in [(VIAL, "vial"), (WING, "bat wing"), (GEM, "ruby"), (PLATE, "plate armour"), (BAG, "bag")] {
            types.set_name(id, name);
        }
        types.set_gear(PLATE, Gear { on: WornOn::Body, worth: 10, line: String::new(), level: 0, vocations: vec![] });
        let mut world = World::new(std::rc::Rc::new(types), crate::profile::rules());
        let at = Position::new(102, 101, 7);
        world.pos = Some(at);
        world.stats.free_capacity = 100_000;
        let mut town = crate::knowledge::tests::knowledge(&["#####", "#...#", "#.T.#", "#.N.#", "#####"]);
        let shop = town.places_of(crate::knowledge::PlaceKind::Shop, at)[0].name.clone();
        town.learn_wares(&shop, vec![ot_data::npcs::Ware { item: GEM, charges: 0, pays: 200 }]);
        town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let loot = Loot {
            take: vec!["gold coin".into(), "platinum coin".into()],
            free_ounces: 0,
            food: 12,
            worth: Some(20),
            keep: vec![],
        };
        let stack = |id, n| Item { id, subtype: Some(n) };
        let items = vec![stack(HAM, 12), stack(HAM, 2), Item::new(WING), stack(VIAL, 0)];
        world.containers.insert(0, Container { capacity: 4, items, ..Default::default() });
        let items = [COIN, PLATE, GEM, PLATINUM].map(Item::new).to_vec();
        world.containers.insert(1, Container { items, ..Default::default() });
        let pack = |whose| Pack {
            job: Some(Job { at, open: Some(1), whose, ..Default::default() }),
            bag: Some(0),
            ..Default::default()
        };
        let run = |p: &mut Pack, world: &World, now| {
            let mut out = Vec::new();
            p.loot_with(
                &loot,
                Some(&ReflexDefs::default()),
                world,
                &town,
                &mut Mover::default(),
                &mut Rng::seeded(1),
                false,
                now,
                &mut out,
            );
            out
        };
        for whose in [Whose::Own, Whose::Beaten, Whose::Found] {
            assert_eq!(run(&mut pack(whose), &world, 1.0), [Deed::CloseContainer(1)]);
        }
        let mut refused = pack(Whose::Prey);
        assert!(matches!(run(&mut refused, &world, 1.0)[..], [Deed::MoveThing { item_id: VIAL, .. }]));
        assert_eq!(run(&mut refused, &world, 4.0), [Deed::CloseContainer(1)]);
        world.containers.get_mut(&0).unwrap().items[2] = stack(PLATINUM, 40);
        let out = run(&mut pack(Whose::Prey), &world, 1.0);
        assert!(matches!(out[..], [Deed::MoveThing { item_id: PLATINUM, to: Place::Worn(BACK), .. }]));
        world.containers.get_mut(&0).unwrap().items[2] = Item::new(WING);
        // The platinum is too heavy. The ruby still gets the place ahead of gold.
        let mut heavy = pack(Whose::Prey);
        assert!(matches!(run(&mut heavy, &world, 1.0)[..], [Deed::MoveThing { item_id: VIAL, .. }]));
        let vial = world.containers.get_mut(&0).unwrap().items.pop().unwrap();
        assert!(matches!(run(&mut heavy, &world, 2.0)[..], [Deed::MoveThing { item_id: PLATINUM, .. }]));
        assert!(run(&mut heavy, &world, 2.1 + ANSWER_SECONDS).is_empty());
        assert!(matches!(run(&mut heavy, &world, 5.0)[..], [Deed::MoveThing { item_id: GEM, .. }]));
        // With nothing loose that is dear, the place waits for what is in the next bag.
        let mut nested = pack(Whose::Prey);
        nested.job.as_mut().unwrap().made_room = true;
        let loose = std::mem::replace(&mut world.containers.get_mut(&1).unwrap().items, vec![Item::new(BAG)]);
        let Deed::UseItem { item_id: BAG, index, .. } = run(&mut nested, &world, 1.0)[0] else { panic!() };
        let items = [COIN, GEM].map(Item::new).to_vec();
        world
            .containers
            .insert(index, Container { item: Some(Item::new(BAG)), has_parent: true, items, ..Default::default() });
        assert!(run(&mut nested, &world, 3.0).is_empty(), "it sees that the bag is open");
        assert!(matches!(run(&mut nested, &world, 5.0)[..], [Deed::MoveThing { item_id: GEM, .. }]));
        world.containers.remove(&index);
        world.containers.get_mut(&1).unwrap().items = loose;
        world.containers.get_mut(&0).unwrap().items.push(vial);
        let mut p = pack(Whose::Prey);
        for (now, index, item_id, count, take) in
            [(1.0, 3, VIAL, 1, PLATINUM), (4.0, 2, WING, 1, GEM), (7.0, 1, HAM, 2, PLATE)]
        {
            let from = Place::Held { container: 0, index };
            assert_eq!(run(&mut p, &world, now), [Deed::MoveThing { from, item_id, count, to: Place::tile(at) }]);
            assert!(!p.hands_free(now + 0.1));
            assert!(run(&mut p, &world, now + 1.0).is_empty(), "still waiting for the slot");
            world.containers.get_mut(&0).unwrap().items.remove(usize::from(index));
            let out = run(&mut p, &world, now + 1.5);
            assert!(matches!(out[..], [Deed::MoveThing { item_id, to: Place::Worn(BACK), .. }] if item_id == take));
            world.containers.get_mut(&1).unwrap().items.retain(|i| i.id != take);
            world.containers.get_mut(&0).unwrap().items.push(Item::new(take));
            assert!(run(&mut p, &world, now + 2.5).is_empty());
        }
        assert_eq!(p.shops.for_sale(GEM), 1);
        assert_eq!(p.food_at_hand(&world, &town), loot.food);
        assert!(p.dropped.contains_key(&(at, HAM)));
        world.containers.get_mut(&0).unwrap().items[0] = Item::new(WING);
        assert_eq!(run(&mut p, &world, 10.0), [Deed::CloseContainer(1)], "gold alone");
    }

    #[test]
    fn no_slot_is_spare_among_supplies_kept_items_and_sales() {
        let mut types = items();
        for (id, name) in [(11, "mana potion"), (12, "ice rune"), (13, "rope"), (14, "ruby"), (15, "vial")] {
            types.set_name(id, name);
        }
        types.add(ot_data::ItemType { id: 15, group: ItemGroup::Fluid, ..Default::default() });
        types.get_mut(BACKPACK).unwrap().group = ItemGroup::Container;
        let (ring, pelt) = (16, 17);
        types.set_name(ring, "ring of healing");
        types.set_name(pelt, "pelt");
        let mut world = World::new(std::rc::Rc::new(types), crate::profile::rules());
        let at = Position::new(102, 101, 7);
        world.pos = Some(at);
        let mut town = Knowledge::default();
        town.learn_wares("Far away", vec![ot_data::npcs::Ware { item: pelt, charges: 0, pays: 5 }]);
        town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let loot =
            Loot { take: vec!["sword".into()], free_ounces: 0, food: 2, worth: Some(20), keep: vec!["rope".into()] };
        let mut p = Pack::default().with_open_bag(0);
        p.shops.took_to_sell(14, 1);
        let mut items = [SWORD, ARROW, SPEAR, COIN, BACKPACK, 11, 12, 13, 14, ring, pelt].map(Item::new).to_vec();
        items.push(Item { id: 15, subtype: Some(3) });
        items.push(Item { id: HAM, subtype: Some(3) });
        world.containers.insert(0, Container { capacity: items.len() as u8, items, ..Default::default() });
        assert_eq!(p.spare_slot(&loot, &world, &town, at, 3), None);
    }

    #[test]
    fn with_a_full_backpack_it_takes_only_what_fits_on_one_pile() {
        let at = Position::new(102, 102, 7);
        let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
        world.pos = Some(at);
        world.stats.free_capacity = 100_000;
        world.inventory[WEAPON_HAND] = Some(Item::new(SPEAR));
        let take = vec!["gold coin".into(), "sword".into()];
        let loot = Loot { take, free_ounces: 17, food: 0, worth: None, keep: Vec::new() };
        let (knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
        let gold = |count| Item { id: COIN, subtype: Some(count) };
        for first in [gold(61), Item::new(SWORD), Item::new(SPEAR)] {
            for capacity in [3, 4, 0] {
                let items = vec![gold(40), gold(41), Item::new(SWORD)];
                world.containers.insert(0, Container { capacity, items, ..Default::default() });
                let items = vec![first, gold(60)];
                world.containers.insert(1, Container { items, ..Default::default() });
                let job = Job { at, open: Some(1), ..Job::default() };
                let mut pack = Pack { job: Some(job), ..Pack::of("paladin") }.with_open_bag(0);
                let mut out = Vec::new();
                pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, 1.0, &mut out);
                if capacity == 3 {
                    assert!(matches!(out[..], [Deed::MoveThing { item_id: COIN, count: 60, .. }]));
                    let body = &mut world.containers.get_mut(&1).unwrap().items;
                    if first.id == COIN {
                        body[0] = gold(1);
                    } else {
                        body.pop();
                    }
                    world.containers.get_mut(&0).unwrap().items[0] = gold(100);
                    out.clear();
                    for now in [2.0, 3.0] {
                        pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, now, &mut out);
                    }
                    assert_eq!(out, [Deed::CloseContainer(1)]);
                } else {
                    assert!(matches!(out[..], [Deed::MoveThing { from: Place::Held { index: 0, .. }, .. }]));
                }
            }
        }
    }

    #[test]
    fn the_last_free_place_is_for_coins() {
        let at = Position::new(102, 102, 7);
        let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
        world.pos = Some(at);
        world.stats.free_capacity = 100_000;
        let take = vec!["gold coin".into(), "platinum coin".into(), "sword".into()];
        let loot = Loot { take, free_ounces: 17, food: 12, worth: None, keep: Vec::new() };
        let (mut knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
        knowledge.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let gold = |count| Item { id: COIN, subtype: Some(count) };
        let mut takes = |carried: &[Item], body: &[Item]| {
            world.containers.insert(0, Container { capacity: 3, items: carried.to_vec(), ..Default::default() });
            world.containers.insert(1, Container { items: body.to_vec(), ..Default::default() });
            let job = Job { at, open: Some(1), ..Job::default() };
            let mut pack = Pack { job: Some(job), ..Pack::default() }.with_open_bag(0);
            let mut out = Vec::new();
            pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, 1.0, &mut out);
            match out[..] {
                [Deed::MoveThing { item_id, .. }] => Some(item_id),
                _ => None,
            }
        };
        let sword = Item::new(SWORD);
        assert_eq!(takes(&[sword], &[sword, gold(5)]), Some(SWORD), "two places");
        assert_eq!(takes(&[sword, sword], &[sword, gold(5)]), Some(COIN), "one place, and no coins yet");
        assert_eq!(takes(&[sword, gold(100)], &[sword, gold(5)]), Some(COIN), "no more fit on that pile");
        assert_eq!(takes(&[sword, gold(40)], &[sword, gold(5)]), Some(SWORD), "the coins have their place");
        assert_eq!(takes(&[sword, sword], &[sword]), None);
        assert_eq!(takes(&[sword, sword], &[sword, Item::new(PLATINUM)]), Some(PLATINUM));
        let ham = Item::new(HAM);
        assert_eq!(takes(&[sword, sword], &[ham]), Some(HAM), "with nothing to eat that comes first");
        assert_eq!(takes(&[sword, ham], &[ham, gold(5)]), Some(COIN), "it has something to eat");
    }

    #[test]
    fn it_tops_up_the_first_pile_and_leaves_the_rest_in_the_body() {
        let at = Position::new(102, 102, 7);
        let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
        world.pos = Some(at);
        let gold = |count| Item { id: COIN, subtype: Some(count) };
        let items = vec![gold(100), gold(98), gold(40)];
        world.containers.insert(0, Container { capacity: 3, items, ..Default::default() });
        world.containers.insert(1, Container { items: vec![gold(14)], ..Default::default() });
        let job = Job { at, open: Some(1), ..Job::default() };
        let mut pack = Pack { job: Some(job), ..Pack::default() }.with_open_bag(0);
        let loot = Loot { take: vec!["gold coin".into()], free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
        let (knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
        let mut out = Vec::new();
        pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, 1.0, &mut out);
        assert!(matches!(out[..], [Deed::MoveThing { item_id: COIN, count: 2, .. }]));
        world.containers.get_mut(&0).unwrap().items[1] = gold(100);
        world.containers.get_mut(&1).unwrap().items[0] = gold(12);
        out.clear();
        for now in [2.0, 3.0, 4.0] {
            pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, now, &mut out);
            assert!(!pack.is_taking());
        }
        assert_eq!(out, [Deed::CloseContainer(1)]);
    }

    #[test]
    fn short_of_room_it_takes_only_spears_it_still_needs() {
        let at = Position::new(102, 102, 7);
        let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
        world.pos = Some(at);
        world.stats.free_capacity = 50;
        let mut types = world.items().clone();
        let arms = types.arms(SPEAR).unwrap().clone();
        types.set_arms(11, Arms { level: 25, ..arms });
        world.set_items_for_tests(std::rc::Rc::new(types));
        let items = vec![Item::new(COIN), Item::new(11), Item::new(SPEAR)];
        world.containers.insert(1, Container { items, ..Default::default() });
        let loot = Loot { take: vec!["gold coin".into()], free_ounces: 17, food: 0, worth: None, keep: Vec::new() };
        let (knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
        let mut takes = |count| {
            world.inventory[WEAPON_HAND] = Some(Item { id: SPEAR, subtype: Some(count) });
            let mut pack = Pack::of("paladin");
            pack.job = Some(Job { at, open: Some(1), ..Job::default() });
            let mut out = Vec::new();
            pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, 1.0, &mut out);
            out
        };
        assert!(matches!(takes(2)[..], [Deed::MoveThing { item_id: SPEAR, .. }]));
        assert_eq!(takes(THROWS_WANTED as u8), [Deed::CloseContainer(1)]);
    }

    #[test]
    fn the_last_thing_that_fit_is_still_for_sale() {
        use crate::world::tests::NUGGET;
        let mut world = crate::world::tests::world();
        let at = world.pos.unwrap();
        world.stats.free_capacity = 50;
        world.containers.insert(1, Container::default());
        world.containers.insert(0, Container { items: vec![Item::new(NUGGET)], ..Default::default() });
        let job = Job { at, open: Some(1), moving: Some((1, NUGGET, 0.0, 1)), in_bag: Some(0), ..Job::default() };
        let mut pack = Pack { job: Some(job), ..Pack::default() }.with_open_bag(0);
        let loot = Loot { take: Vec::new(), free_ounces: 17, food: 0, worth: Some(1), keep: Vec::new() };
        let (knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
        let mut out = Vec::new();
        pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, 1.0, &mut out);
        assert_eq!(pack.shops.for_sale(NUGGET), 1);
        assert!(!pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, 2.0, &mut out));
        assert_eq!(out, [Deed::CloseContainer(1)]);
    }

    #[test]
    fn it_takes_ham_only_while_short_of_food_even_when_a_shop_buys_it() {
        use crate::knowledge::PlaceKind;
        use ot_data::npcs::Ware;

        let at = Position::new(102, 102, 7);
        let mut town = crate::knowledge::tests::knowledge(&["#######", "#..T..#", "#.....#", "#..N..#", "#######"]);
        town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let shop = town.places_of(PlaceKind::Shop, at)[0].name.clone();
        town.learn_wares(&shop, vec![Ware { item: HAM, charges: 0, pays: 20 }]);
        assert_eq!(town.worth(HAM, at), 20);
        let takes = |in_bag, worth| {
            let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
            world.pos = Some(at);
            world.inventory[BACK] = Some(Item::new(BACKPACK));
            world.inventory[BELT] = Some(Item::new(HAM));
            let bag = vec![Item { id: HAM, subtype: Some(in_bag) }];
            world.containers.insert(0, Container { items: bag, ..Default::default() });
            let body = vec![Item::new(HAM), Item::new(COIN)];
            world.containers.insert(1, Container { items: body, ..Default::default() });
            let job = Job { at, open: Some(1), ..Job::default() };
            let mut pack = Pack { job: Some(job), ..Pack::default() }.with_open_bag(0);
            let loot = Loot { take: vec!["gold coin".into()], free_ounces: 0, food: 12, worth, keep: Vec::new() };
            let (mut mover, mut rng, mut out) = (Mover::default(), Rng::seeded(1), Vec::new());
            pack.loot(&loot, &world, &town, &mut mover, &mut rng, false, 1.0, &mut out);
            out
        };
        // One more piece is on the belt.
        assert!(matches!(takes(10, None)[..], [Deed::MoveThing { item_id: HAM, .. }]));
        assert!(matches!(takes(11, None)[..], [Deed::MoveThing { item_id: COIN, .. }]));
        assert!(matches!(takes(12, Some(20))[..], [Deed::MoveThing { item_id: COIN, .. }]));
    }

    #[test]
    fn whoever_is_drawn_away_from_a_body_opens_it_when_it_is_back() {
        use crate::world::tests::{world, DEAD_RAT};
        use ot_game::{Report, Thing};
        let (at, beside, away) = (Position::new(101, 100, 7), Position::new(100, 100, 7), Position::new(99, 100, 7));
        // How often it asks for a body that does not open, or opens and closes again.
        let asks = |drawn_away: bool, opens: bool| {
            let mut world = world();
            let add = Report::TileAdd { pos: at, stack_pos: 1, thing: Thing::Item(Item::new(DEAD_RAT)) };
            world.apply(add, 0.0, &mut Vec::new());
            let mut pack = Pack { bodies: vec![lies(at, 0.0, Whose::Own)], ..Pack::default() };
            let loot = Loot { take: Vec::new(), free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
            let (knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
            let (mut asked, mut asked_at) = (0, None);
            for tick in 0..290 {
                let (now, mut out) = (f64::from(tick) * 0.1, Vec::new());
                let since = asked_at.map_or(0.0, |at| now - at);
                // A monster half a second later: two seconds and a half of fighting it.
                let fights = drawn_away && (0.5..3.0).contains(&since);
                let to = if fights { away } else { beside };
                if let Some(from) = world.pos.replace(to).filter(|from| *from != to) {
                    pack.on_events(&[Event::SelfMoved { from, to }], world.rules, now);
                }
                pack.tick(&world, &knowledge, now, &mut rng, &mut out);
                if !fights {
                    pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, now, &mut out);
                }
                for deed in &out {
                    if let Deed::UseItem { index, .. } = deed {
                        (asked, asked_at) = (asked + 1, Some(now));
                        // Open while it stands there; its hands do not get to it.
                        let open = Container { item: Some(Item::new(DEAD_RAT)), items: vec![], ..Default::default() };
                        if opens {
                            world.containers.insert(*index, open);
                        }
                    }
                }
                if fights {
                    world.containers.clear();
                }
            }
            assert!(!pack.has_bodies(), "it does not stay at it for ever");
            asked
        };
        assert_eq!(asks(false, false), 1, "not its own to open");
        assert_eq!(asks(true, false), u32::from(ASKS_FOR_A_BODY));
        assert_eq!(asks(false, true), 1, "open, and nothing in it");
    }

    fn lies(at: Position, since: f64, whose: Whose) -> Lies {
        Lies { at, since, whose, pile: Pile::default(), owned_until: None }
    }

    #[test]
    fn of_several_bodies_on_a_tile_it_opens_the_one_it_is_after() {
        use crate::world::tests::{creature, world, DEAD_RAT};
        use ot_game::{Report, Thing};
        let (rat, at) = (0x4000_0001, Position::new(101, 100, 7));
        let falls = |world: &mut World| {
            let add = Report::TileAdd { pos: at, stack_pos: 1, thing: Thing::Item(Item::new(DEAD_RAT)) };
            world.apply(add, 0.0, &mut Vec::new());
        };
        // Which place in the stack it asks for, with so many bodies there before its rat
        // falls (or does not leave one), so many on top of that, and so many rotted since.
        let opens = |before: usize, leaves: usize, after: usize, rotted: usize| {
            let (mut world, knowledge, mut pack) = (world(), Knowledge::default(), Pack::default());
            (0..before).for_each(|_| falls(&mut world));
            let add = Report::TileAdd { pos: at, stack_pos: 1, thing: creature(rat, "Rat", true, 0) };
            world.apply(add, 0.0, &mut Vec::new());
            pack.watch(&world, &knowledge, Some(rat), 1.0);
            world.apply(Report::CreatureHealth { id: rat, percent: 0 }, 1.1, &mut Vec::new());
            world.apply(Report::TileRemove { pos: at, stack_pos: 1 }, 1.1, &mut Vec::new());
            (0..leaves).for_each(|_| falls(&mut world));
            pack.watch(&world, &knowledge, None, 1.1);
            for _ in 0..after {
                falls(&mut world);
                pack.watch(&world, &knowledge, None, 1.2);
            }
            for _ in 0..rotted {
                let last = world.tiles[&at].len() as u8 - 1;
                world.apply(Report::TileRemove { pos: at, stack_pos: last }, 1.3, &mut Vec::new());
                pack.watch(&world, &knowledge, None, 1.3);
            }
            let loot = Loot { take: Vec::new(), free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
            let (mut mover, mut rng, mut out) = (Mover::default(), Rng::seeded(1), Vec::new());
            for tick in 0..20 {
                let now = 1.4 + f64::from(tick) * 0.1;
                pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, now, &mut out);
            }
            out.iter().find_map(|deed| match deed {
                Deed::UseItem { at: Place::Ground { stack, .. }, .. } => Some(*stack),
                _ => None,
            })
        };
        assert_eq!(opens(0, 1, 0, 0), Some(1));
        assert_eq!(opens(2, 1, 0, 0), Some(1), "the newest is its own");
        assert_eq!(opens(0, 1, 1, 0), Some(2), "another has fallen on top");
        assert_eq!(opens(1, 1, 2, 0), Some(3));
        assert_eq!(opens(1, 1, 1, 1), None, "one is gone, and who can say which");
        assert_eq!(opens(1, 0, 0, 0), None, "its own has left nothing");
    }

    #[test]
    fn a_worn_quiver_is_kept_open_and_what_is_in_it_counts() {
        let mut world = World::new(std::rc::Rc::new(items_with_quivers()), crate::profile::rules());
        world.inventory[WEAPON_HAND] = Some(Item::new(BOW));
        world.inventory[QUIVER_HAND] = Some(Item::new(QUIVER));
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        let open = |id, items| Container {
            item: Some(Item::new(id)),
            name: String::new(),
            capacity: 6,
            has_parent: false,
            items,
        };
        world.containers.insert(0, open(BACKPACK, vec![]));
        let (mut pack, mut rng) = (Pack::of("paladin").with_open_bag(0), Rng::seeded(1));
        let ask = Deed::UseItem { at: Place::Worn(QUIVER_HAND), item_id: QUIVER, index: 1 };
        let mut asks = |pack: &mut Pack, world: &World, now: f64| {
            let mut out = Vec::new();
            pack.tick(world, &Knowledge::default(), now, &mut rng, &mut out);
            out
        };
        assert_eq!(asks(&mut pack, &world, 1.0), std::slice::from_ref(&ask));
        assert!(asks(&mut pack, &world, 1.5).is_empty(), "it waits for the answer");
        // It was open unseen, and that closed it: once more.
        let again: Vec<Deed> = (20..70).flat_map(|t| asks(&mut pack, &world, f64::from(t) / 10.0)).collect();
        assert_eq!(again, [ask]);
        world.containers.insert(1, open(QUIVER, vec![Item { id: ARROW, subtype: Some(40) }]));
        assert!((70..200).all(|t| asks(&mut pack, &world, f64::from(t) / 10.0).is_empty()));
        assert_eq!(pack.at_hand(&world).filter(|item| item.id == ARROW).map(Item::count).sum::<u32>(), 40);
        assert_eq!(pack.fights_with(&world), Some(WeaponKind::Distance));
        world.containers.insert(1, open(QUIVER, vec![]));
        assert_eq!(pack.fights_with(&world), None);
    }

    #[test]
    fn a_full_pile_of_gold_is_changed_where_that_can_be_done() {
        let changed = |coins_change: bool, gold: u8, works: bool| {
            let rules = crate::profile::rules();
            let things = ot_game::rules::Things { coins_change, ..rules.things };
            let rules = Box::leak(Box::new(Rules { things, ..*rules }));
            let mut world = World::new(std::rc::Rc::new(items()), rules);
            world.inventory[BACK] = Some(Item::new(BACKPACK));
            let pile = |count| Item { id: COIN, subtype: Some(count) };
            let platinum = |count| Item { id: PLATINUM, subtype: Some(count) };
            let items = vec![pile(gold), pile(40), platinum(99)];
            let (item, name) = (Some(Item::new(BACKPACK)), String::new());
            world.containers.insert(0, Container { item, name, capacity: 20, has_parent: false, items });
            let (mut pack, mut rng, mut all) = (Pack::of("knight").with_open_bag(0), Rng::seeded(1), Vec::new());
            for t in 10..600 {
                let mut out = Vec::new();
                pack.tick(&world, &Knowledge::default(), f64::from(t) / 10.0, &mut rng, &mut out);
                if works && !out.is_empty() {
                    // The new coin fills up the pile of platinum, which is next.
                    let items = &mut world.containers.get_mut(&0).unwrap().items;
                    let done = items.iter().position(|item| item.count() == 100).unwrap();
                    if items.remove(done).id == COIN {
                        *items.last_mut().unwrap() = platinum(100);
                    }
                }
                all.extend(out);
            }
            all
        };
        let at = Place::Held { container: 0, index: 0 };
        let change = Deed::UseItemWith { from: at, from_item_id: COIN, to: at, to_item_id: COIN };
        let next = Place::Held { container: 0, index: 1 };
        let platinum = Deed::UseItemWith { from: next, from_item_id: PLATINUM, to: next, to_item_id: PLATINUM };
        assert_eq!(changed(true, 100, true), [change.clone(), platinum], "one after the other");
        assert_eq!(changed(true, 100, false), [change], "refused, it is not tried for ever");
        // The same use would turn a smaller pile of platinum back into gold.
        assert!(changed(true, 99, true).is_empty() && changed(false, 100, true).is_empty());
    }

    #[test]
    fn a_bot_that_throws_spears_knows_how_many_it_has_left() {
        let with = |hand: Option<Item>, bag: Vec<Item>| {
            let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
            world.inventory[Slot::LeftHand] = hand;
            world.containers.insert(0, crate::world::Container { capacity: 20, items: bag, ..Default::default() });
            Pack::of("paladin").with_open_bag(0).throws_left(&world)
        };
        let spears = |count: u8| Item { id: SPEAR, subtype: Some(count) };
        assert_eq!(with(Some(spears(1)), vec![]), Some(1));
        assert_eq!(with(Some(spears(2)), vec![Item::new(HAM), spears(3)]), Some(5));
        // A paladin takes the spears in its backpack up before the sword in its hand.
        assert_eq!(with(Some(Item::new(SWORD)), vec![spears(3)]), Some(3));
        // What is not thrown does not run out: a blade, a bow with its arrows.
        assert_eq!(with(Some(Item::new(SWORD)), vec![]), None);
        assert_eq!(with(Some(Item::new(BOW)), vec![Item { id: ARROW, subtype: Some(50) }, spears(3)]), None);
        assert_eq!(with(None, vec![]), None);
    }

    #[test]
    fn nobody_swaps_a_blade_for_a_bow_or_takes_up_a_bow_without_arrows() {
        let items = items();
        let quiver = [Item::new(BOW), Item { id: ARROW, subtype: Some(50) }];
        let mut knight = Inventory::default();
        knight[Slot::LeftHand] = Some(Item::new(SWORD));
        knight[Slot::RightHand] = Some(Item::new(SHIELD));
        assert!(arming(&items, &knight, 0, &quiver, true, &[], None).is_none());
        let mut hands_full = Inventory::default();
        hands_full[Slot::RightHand] = Some(Item::new(SHIELD));
        assert!(arming(&items, &hands_full, 0, &[Item::new(BOW)], true, &[], None).is_none(), "no arrows");
        assert!(arming(&items, &hands_full, 0, &quiver, false, &[], None).is_none(), "no room for the shield");
        assert!(arming(&items, &hands_full, 0, &quiver, true, &[ARROW], None).is_none(), "arrows it may not use");
        // With the bow in hand, the arrows that are left in the backpack go in the belt.
        let mut archer = Inventory::default();
        archer[Slot::LeftHand] = Some(Item::new(BOW));
        let refill =
            arming(&items, &archer, 3, &[Item::new(HAM), Item { id: ARROW, subtype: Some(7) }], true, &[], None);
        let (from, to) = (Place::Held { container: 3, index: 1 }, Place::Worn(BELT));
        let wanted = Deed::MoveThing { from, item_id: ARROW, to, count: 7 };
        assert_eq!(refill, Some((wanted, Some(BELT))));
        // Arrows the shop put into the free hand go into the backpack, then into the belt.
        let mut inventory = Inventory::default();
        inventory[Slot::RightHand] = Some(Item { id: ARROW, subtype: Some(20) });
        let mut bag = vec![Item::new(BOW)];
        let mut moves = 0;
        while let Some((step, _)) = arming(&items, &inventory, 0, &bag, true, &[], None) {
            carry_out(&step, &mut inventory, &mut bag);
            moves += 1;
            assert!(moves <= 3, "it never ends: {inventory:?} {bag:?}");
        }
        assert_eq!(
            (inventory[Slot::RightHand], inventory[Slot::LeftHand].map(|i| i.id), inventory[BELT].map(|i| i.id)),
            (None, Some(BOW), Some(ARROW))
        );
    }

    /// Moves things until the hands are content, and says how many moves it took.
    fn settle(inventory: &mut Inventory, bag: &mut Vec<Item>, prefers: Option<WeaponKind>) -> usize {
        let (items, mut moves) = (items(), 0);
        while let Some((step, _)) = arming(&items, inventory, 0, bag, true, &[], prefers) {
            carry_out(&step, inventory, bag);
            moves += 1;
            assert!(moves <= 6, "it never ends: {inventory:?} {bag:?}");
        }
        moves
    }

    #[test]
    fn an_empty_bow_is_put_away_and_whatever_else_fights_is_taken_up() {
        let archer = Some(WeaponKind::Distance);
        let arrows = Item { id: ARROW, subtype: Some(30) };
        // The last arrow is shot: the bow goes into the backpack, and the hands stay empty.
        let mut inventory = Inventory::default();
        inventory[Slot::LeftHand] = Some(Item::new(BOW));
        let mut bag = vec![Item::new(HAM)];
        assert_eq!(settle(&mut inventory, &mut bag, archer), 1);
        assert_eq!((inventory[Slot::RightHand], inventory[Slot::LeftHand]), (None, None));
        let types = items();
        let none = weapon(&types, &inventory, &bag, None, &|_| true, archer);
        assert!(none.is_some_and(|bow| !bow.loaded && bow.carried.is_some()), "all it has is the empty bow");
        // A sword it finds is better than fists.
        bag.push(Item::new(SWORD));
        assert_eq!(settle(&mut inventory, &mut bag, archer), 1);
        assert_eq!(inventory[Slot::LeftHand], Some(Item::new(SWORD)));
        // Spears from the shop land in the belt: an archer would rather throw than strike.
        inventory[BELT] = Some(Item::new(SPEAR));
        assert_eq!(settle(&mut inventory, &mut bag, archer), 3, "spear out of the belt, sword off, spear on");
        assert_eq!(inventory[Slot::LeftHand], Some(Item::new(SPEAR)));
        // With arrows again, back to the bow, and the arrows into the belt.
        bag.push(arrows);
        assert_eq!(settle(&mut inventory, &mut bag, archer), 3);
        assert_eq!((inventory[Slot::LeftHand], inventory[BELT]), (Some(Item::new(BOW)), Some(arrows)));
        assert_eq!(bag.iter().map(|item| item.id).collect::<Vec<_>>(), [SPEAR, SWORD, HAM]);
    }

    #[test]
    fn a_sword_in_a_backpack_too_full_for_the_bow_is_no_weapon_yet() {
        use crate::world::Container;
        let mut world = World::new(std::rc::Rc::new(items()), crate::profile::rules());
        world.inventory[Slot::LeftHand] = Some(Item::new(BOW));
        world.inventory[BACK] = Some(Item::new(BACKPACK));
        let full = Container { capacity: 2, items: vec![Item::new(SWORD), Item::new(HAM)], ..Container::default() };
        world.containers.insert(0, full);
        let pack = Pack { bag: Some(0), ..Pack::of("paladin") };
        let knowledge = Knowledge::default();
        assert_eq!(pack.kit(&world, &knowledge).armed, Armed::Empty, "the bow cannot be put away");
        let bag = world.containers[&0].items.clone();
        assert!(arming(world.item_types(), &world.inventory, 0, &bag, false, &[], pack_prefers(&pack)).is_none());
        // With room for the bow, the sword is as good as in the hand.
        world.containers.get_mut(&0).unwrap().capacity = 3;
        assert_eq!(pack.kit(&world, &knowledge).armed, Armed::Ready);
        // A spear stuck in the belt of a bot with a full backpack does not stop the hands.
        world.containers.get_mut(&0).unwrap().capacity = 2;
        world.inventory[Slot::LeftHand] = None;
        world.inventory[BELT] = Some(Item::new(SPEAR));
        let step = arming(world.item_types(), &world.inventory, 0, &bag, false, &[], Some(WeaponKind::Melee));
        assert!(matches!(step, Some((Deed::MoveThing { item_id: SWORD, .. }, Some(WEAPON_HAND)))), "{step:?}");
    }

    fn pack_prefers(pack: &Pack) -> Option<WeaponKind> {
        prefers(crate::profile::rules(), pack.vocation())
    }

    #[test]
    fn a_knight_keeps_the_blade_in_its_hand_and_takes_one_up_when_it_has_none() {
        let knight = Some(WeaponKind::Melee);
        let mut inventory = Inventory::default();
        inventory[Slot::RightHand] = Some(Item::new(SHIELD));
        inventory[Slot::LeftHand] = Some(Item::new(SWORD));
        let mut bag = vec![Item::new(SWORD), Item::new(SPEAR), Item::new(BOW), Item { id: ARROW, subtype: Some(9) }];
        assert_eq!(settle(&mut inventory, &mut bag, knight), 0, "nothing in the backpack is better than what it holds");
        // After a death the hand is empty: the sword, not the spear, and the shield stays.
        inventory[Slot::LeftHand] = None;
        bag.swap(0, 1);
        assert_eq!(settle(&mut inventory, &mut bag, knight), 1);
        assert_eq!(
            (inventory[Slot::RightHand], inventory[Slot::LeftHand]),
            (Some(Item::new(SHIELD)), Some(Item::new(SWORD)))
        );
        // Someone whose calling is not known keeps to what is in the hand, too.
        assert_eq!(settle(&mut inventory, &mut bag, None), 0);
    }

    #[test]
    fn a_thief_marks_where_somebody_elses_monster_falls_and_waits_its_moment() {
        use crate::knowledge::Beast;
        use crate::world::tests::{creature, world};
        use ot_game::Report;
        let (rat, ana) = (0x4000_0001, 0x1000_0010);
        let mut world = world();
        let at = Position::new(103, 100, 7);
        // Ana stands three steps from the rat: she throws spears.
        for (id, name, pos) in [(rat, "Rat", at), (ana, "Ana", Position::new(106, 100, 7))] {
            let add = Report::TileAdd { pos, stack_pos: 1, thing: creature(id, name, true, 0) };
            world.apply(add, 0.0, &mut Vec::new());
        }
        let mut knowledge = Knowledge::default();
        knowledge.add_beast(
            "Rat",
            Beast { health: 20, worst_hit: 8, hardest: 8, damage_per_second: 2.0, experience: 5, drops: true },
        );
        let mut pack = Pack::default();
        fn look<'a>(world: &'a World, knowledge: &'a Knowledge, target: Option<u32>) -> Look<'a> {
            Look { world, knowledge, target, real: &[], theirs: &[] }
        }
        pack.spy(&look(&world, &knowledge, Some(rat)), false, 2.0);
        assert!(pack.spied.is_empty(), "its own fight is not spied on");
        pack.spy(&look(&world, &knowledge, None), false, 2.0);
        assert_eq!(pack.spied, [(rat, at, 0)]);
        pack.spy(&look(&world, &knowledge, Some(rat)), false, 2.2);
        assert!(pack.spied.is_empty(), "what it has come to fight itself is its own");
        pack.spy(&look(&world, &knowledge, None), false, 2.4);
        assert_eq!(pack.spied, [(rat, at, 0)]);
        // One blow, and it is dead.
        world.apply(Report::CreatureHealth { id: rat, percent: 0 }, 3.0, &mut Vec::new());
        pack.spy(&look(&world, &knowledge, None), false, 3.0);
        let owners = world.rules.things.body_owner_seconds;
        assert_eq!(pack.bodies, [lies(at, 3.0 + owners, Whose::Others)], "not before the killer had its turn");
        assert!(pack.spied.is_empty());
    }

    #[test]
    fn a_player_who_fell_on_top_of_a_monster_is_left_alone() {
        use crate::world::tests::{world, DEAD_HUMAN, DEAD_RAT};
        use ot_game::{Report, Thing};
        let at = Position::new(101, 100, 7);
        // It means the rat, or the player on top of it.
        let opens = |whose: Whose, players_too: bool, player: bool| {
            let mut world = world();
            for item in [DEAD_RAT, DEAD_HUMAN] {
                let add = Report::TileAdd { pos: at, stack_pos: 1, thing: Thing::Item(Item::new(item)) };
                world.apply(add, 0.0, &mut Vec::new());
            }
            let pile = Pile { there: 2, above: Some(usize::from(!player)) };
            let bodies = vec![Lies { at, since: 0.0, whose, pile, owned_until: None }];
            let mut pack = Pack { players_too, free: true, bodies, ..Pack::default() };
            let loot = Loot { take: Vec::new(), free_ounces: 0, food: 0, worth: None, keep: Vec::new() };
            let (knowledge, mut mover, mut rng) = (Knowledge::default(), Mover::default(), Rng::seeded(1));
            let mut out = Vec::new();
            for tick in 0..20 {
                let now = f64::from(tick) * 0.1;
                pack.loot(&loot, &world, &knowledge, &mut mover, &mut rng, false, now, &mut out);
            }
            out.iter().find_map(|deed| match deed {
                Deed::UseItem { item_id, .. } => Some(*item_id),
                _ => None,
            })
        };
        for whose in [Whose::Own, Whose::Others, Whose::Found] {
            assert_eq!(opens(whose, false, false), Some(DEAD_RAT), "{whose:?}");
            assert_eq!(opens(whose, false, true), None, "{whose:?}");
        }
        assert_eq!(opens(Whose::Beaten, false, true), Some(DEAD_HUMAN));
        assert_eq!(opens(Whose::Others, true, true), Some(DEAD_HUMAN));
    }

    #[test]
    fn a_thief_that_is_sent_away_leaves_the_bodies_of_others_and_keeps_its_own() {
        let (own, marked) = (Position::new(101, 100, 7), Position::new(102, 100, 7));
        for whose in [Whose::Own, Whose::Others, Whose::Found] {
            let own_kill = whose == Whose::Own;
            let job = Job { at: Position::new(100, 101, 7), whose, open: Some(3), ..Job::default() };
            let bodies =
                vec![lies(own, 0.0, Whose::Own), lies(marked, 10.0, Whose::Others), lies(marked, 0.0, Whose::Found)];
            let (spied, of_real) = (vec![(7, own, 0), (8, own, 0)], HashMap::from([(7, Theirs::default())]));
            let mut pack = Pack { bodies, spied, of_real, job: Some(job), ..Pack::default() };
            let mut out = Vec::new();
            pack.hands_off(&mut out);
            assert_eq!(pack.bodies, [lies(own, 0.0, Whose::Own)]);
            assert_eq!(pack.job.is_some(), own_kill, "its own it may finish");
            assert!(pack.spied.is_empty() && pack.of_real.contains_key(&7), "it looks away, and knows whose it was");
            let closed = if own_kill { Vec::new() } else { vec![Deed::CloseContainer(3)] };
            assert_eq!(out, closed);
        }
    }

    const RATS: u32 = 0x4000_0001;
    const ANA: Position = Position::new(103, 100, 7);

    /// A thief looks on: three rats at Ana, a real player, and a fourth far from her, at a bot.
    struct Hunt {
        world: World,
        knowledge: Knowledge,
        pack: Pack,
        people: People,
        rng: Rng,
    }

    impl Hunt {
        fn new() -> Self {
            use crate::knowledge::Beast;
            let mut knowledge = crate::knowledge::tests::knowledge(&["......."]);
            let (damage_per_second, experience, drops) = (2.0, 5, true);
            let rat = Beast { health: 20, worst_hit: 8, hardest: 8, damage_per_second, experience, drops };
            knowledge.add_beast("Rat", rat);
            let world = crate::world::tests::world();
            let (pack, people, rng) = (Pack::default(), People::default(), Rng::seeded(3));
            let mut hunt = Self { world, knowledge, pack, people, rng };
            hunt.appears(0x1000_0010, "Ana", ANA);
            for (id, y) in (RATS..).zip([99, 100, 101]) {
                hunt.appears(id, "Rat", Position::new(104, y, 7));
            }
            hunt.appears(0x1000_0011, "Bot One", Position::new(96, 104, 7));
            hunt.appears(RATS + 3, "Rat", Position::new(95, 104, 7));
            hunt
        }

        fn appears(&mut self, id: u32, name: &str, pos: Position) {
            let thing = crate::world::tests::creature(id, name, true, 0);
            let add = ot_game::Report::TileAdd { pos, stack_pos: 1, thing };
            self.world.apply(add, 0.0, &mut Vec::new());
        }

        fn fall(&mut self, ids: std::ops::Range<u32>) {
            for id in ids {
                self.world.apply(ot_game::Report::CreatureHealth { id, percent: 0 }, 2.0, &mut Vec::new());
            }
        }

        fn spy(&mut self, target: Option<u32>, real: &[Position], may_rob: bool, now: f64) -> Marked {
            let look = Look { world: &self.world, knowledge: &self.knowledge, target, real, theirs: &[] };
            self.pack.spy(&look, may_rob, now)
        }

        /// What it does at the start of every step, and where a body lies then that it would
        /// go for, of those that are nobody's.
        fn minds(&mut self, players_too: bool, now: f64) -> Option<Position> {
            let is_bot = |name: &str| name.starts_with("Bot");
            let (world, knowledge) = (&self.world, &self.knowledge);
            let eyes = super::super::bodies::Eyes { world, knowledge, is_bot: &is_bot, curious: 1.0, players_too };
            self.pack.minds_whose_it_is(&eyes, &mut self.rng, now, &mut Vec::new());
            self.pack.lying.left_behind(&eyes, now)
        }

        /// Whose the bodies are that it means to look into after `id`, its target, has fallen.
        fn kills(&mut self, id: u32, on_the_way: bool, players_too: bool) -> Vec<Whose> {
            for (target, now) in [(Some(id), 10.0), (None, 10.1)] {
                if target.is_none() {
                    self.world.apply(ot_game::Report::CreatureHealth { id, percent: 0 }, now, &mut Vec::new());
                }
                self.minds(players_too, now);
                if on_the_way {
                    self.pack.watch_on_the_way(&self.world, &self.knowledge, target, now);
                } else {
                    self.pack.watch(&self.world, &self.knowledge, target, now);
                }
            }
            self.pack.bodies.iter().map(|lies| lies.whose).collect()
        }

        /// How many bodies it has an eye on once it has looked.
        fn looks(&mut self, robs_real: bool, now: f64) -> usize {
            let look = Look { world: &self.world, knowledge: &self.knowledge, target: None, real: &[ANA], theirs: &[] };
            self.pack.looks_for_bodies(&look, robs_real, &mut self.people, &mut self.rng, now);
            self.pack.bodies.len()
        }
    }

    #[test]
    fn a_thief_takes_one_body_of_a_real_players_hunt_and_none_if_it_may_not() {
        // It may: of all that fall it takes one of Ana's, though she is out of sight by
        // then, and the other bot's as ever.
        let mut s = Hunt::new();
        assert_eq!(s.spy(None, &[ANA], true, 1.0), Marked::default());
        assert_eq!(s.pack.spied.len(), 4);
        s.fall(RATS..RATS + 4);
        assert_eq!(s.spy(None, &[], true, 2.0), Marked { bodies: 2, of_real: true });
        assert!(s.pack.bodies.len() == 2 && s.pack.spied.is_empty());
        assert!(s.pack.bodies.iter().all(|lies| lies.whose == Whose::Others));
        // It may not: nothing of hers, whether she is still in sight or not.
        let mut s = Hunt::new();
        s.spy(None, &[ANA], false, 1.0);
        s.fall(RATS..RATS + 4);
        assert_eq!(s.spy(None, &[], false, 2.0), Marked { bodies: 1, of_real: false });
    }

    #[test]
    fn what_a_real_player_had_a_hand_in_stays_theirs() {
        // Ana goes, and another bot goes on with her rats.
        let mut s = Hunt::new();
        s.spy(None, &[ANA], false, 1.0);
        s.appears(0x1000_0012, "Bot Two", Position::new(105, 101, 7));
        s.world.creatures.remove(&0x1000_0010).unwrap();
        s.spy(None, &[], false, 2.0);
        s.fall(RATS..RATS + 3);
        assert_eq!(s.spy(None, &[], false, 3.0), Marked::default());
        // The thief strikes at one itself for a moment, or has looked away meanwhile.
        for looks_away in [false, true] {
            let mut s = Hunt::new();
            s.spy(None, &[ANA], false, 1.0);
            if looks_away {
                s.pack.hands_off(&mut Vec::new());
            } else {
                s.spy(Some(RATS), &[], false, 1.5);
            }
            s.spy(None, &[], false, 2.0);
            assert!(s.pack.spied.iter().any(|(id, ..)| *id == RATS));
            s.fall(RATS..RATS + 1);
            assert_eq!(s.spy(None, &[], false, 3.0), Marked::default());
        }
        // She comes into sight only as it falls: who can say it was not hers?
        let mut s = Hunt::new();
        s.spy(None, &[], false, 1.0);
        s.fall(RATS + 3..RATS + 4);
        assert_eq!(s.spy(None, &[ANA], false, 2.0), Marked::default());
    }

    #[test]
    fn what_a_real_player_was_at_first_is_not_the_thiefs_for_having_finished_it() {
        // Ana has wounded one of the rats, and goes; the thief goes on with that one, or
        // with another.
        for (id, bodies) in [(RATS, 0), (RATS + 1, 1)] {
            let mut s = Hunt::new();
            let look = Look { world: &s.world, knowledge: &s.knowledge, target: None, real: &[ANA], theirs: &[RATS] };
            s.pack.spy(&look, true, 1.0);
            s.world.creatures.remove(&0x1000_0010).unwrap();
            s.spy(Some(id), &[], true, 1.5);
            s.pack.watch(&s.world, &s.knowledge, Some(id), 1.5);
            s.fall(id..id + 1);
            s.pack.watch(&s.world, &s.knowledge, None, 2.0);
            assert_eq!(s.pack.bodies.len(), bodies);
        }
    }

    #[test]
    fn whose_a_monster_was_is_forgotten_some_minutes_after_it_was_last_seen() {
        let mut s = Hunt::new();
        s.spy(None, &[ANA], false, 1.0);
        assert_eq!(s.pack.of_real.len(), 3);
        // Ana is gone and one of her rats with her; the others are still about.
        s.world.creatures.remove(&0x1000_0010).unwrap();
        s.world.creatures.remove(&RATS).unwrap();
        s.spy(None, &[], false, FORGET_SECONDS);
        assert_eq!(s.pack.of_real.len(), 3);
        s.spy(None, &[], false, FORGET_SECONDS + 2.0);
        assert!(s.pack.of_real.len() == 2 && !s.pack.of_real.contains_key(&RATS));
    }

    #[test]
    fn what_is_left_of_a_real_player_is_only_for_those_who_may() {
        // Struck down in self-defence: Ana, and another bot.
        for on_the_way in [false, true] {
            assert_eq!(Hunt::new().kills(0x1000_0010, on_the_way, false), []);
            assert_eq!(Hunt::new().kills(0x1000_0010, on_the_way, true), [Whose::Beaten]);
            assert_eq!(Hunt::new().kills(0x1000_0011, on_the_way, false), [Whose::Beaten]);
        }
    }

    #[test]
    fn a_monster_killed_beside_a_real_player_is_left_to_them() {
        // On its way somewhere nothing is its own that fell near Ana, also when she has
        // gone meanwhile; what fell at the other bot is.
        for gone in [false, true] {
            let mut s = Hunt::new();
            s.minds(false, 1.0);
            if gone {
                s.world.creatures.remove(&0x1000_0010).unwrap();
            }
            assert_eq!(s.kills(RATS, true, false), []);
            assert_eq!(s.kills(RATS + 3, true, false), [Whose::Own]);
        }
        // On a hunt it goes by who was at it first. Ana has wounded the one far off: that holds
        // when she is gone, and before the hunt began. But not if the bot was at it before her.
        for (begun, bodies) in [(false, 0), (true, 1)] {
            let mut s = Hunt::new();
            if begun {
                s.pack.watch(&s.world, &s.knowledge, Some(RATS + 3), 0.5);
            }
            s.world.apply(ot_game::Report::CreatureHealth { id: RATS + 3, percent: 50 }, 1.0, &mut Vec::new());
            s.minds(false, 1.0);
            s.world.creatures.remove(&0x1000_0010).unwrap();
            assert_eq!(s.kills(RATS + 3, false, false).len(), bodies);
        }
    }

    #[test]
    fn a_body_that_is_not_its_own_is_left_as_soon_as_it_has_no_time_for_it() {
        let mut s = Hunt::new();
        s.world.creatures.remove(&0x1000_0010).unwrap();
        let bag = |items| Container { capacity: 1, items, ..Container::default() };
        for whose in [Whose::Own, Whose::Others, Whose::Found] {
            // It is said to have time, or not to, or nothing is said on that step; or its
            // backpack is full.
            for (time, full, keeps) in [
                (Some(true), false, true),
                (Some(false), false, false),
                (None, false, false),
                (Some(true), true, false),
            ] {
                s.world.containers.insert(0, bag(if full { vec![Item::new(1)] } else { Vec::new() }));
                let job = Job { at: Position::new(100, 101, 7), whose, open: Some(3), ..Job::default() };
                s.pack = Pack { job: Some(job), ..Pack::default() }.with_open_bag(0);
                if let Some(time) = time {
                    s.pack.has_time(time, &s.world, &mut Vec::new());
                }
                s.minds(false, 1.0);
                assert_eq!(s.pack.job.is_some(), keeps || whose == Whose::Own, "{whose:?} {time:?} {full}");
            }
        }
    }

    #[test]
    fn nobody_comes_back_for_the_body_of_what_a_real_player_had_a_hand_in() {
        use crate::world::tests::DEAD_RAT;
        let at = Position::new(104, 100, 7);
        for ana_was_there in [true, false] {
            let mut s = Hunt::new();
            if ana_was_there {
                s.minds(false, 1.0);
            }
            // She goes; a good while later the rat falls to somebody else, and they go too.
            s.world.creatures.remove(&0x1000_0010).unwrap();
            s.minds(false, 100.0);
            s.world.creatures.remove(&(RATS + 1)).unwrap();
            s.minds(false, 100.1);
            let body = ot_game::Thing::Item(Item::new(DEAD_RAT));
            s.world.apply(ot_game::Report::TileAdd { pos: at, stack_pos: 1, thing: body }, 100.2, &mut Vec::new());
            let finds = (0..800).any(|step| s.minds(false, 101.0 + f64::from(step)) == Some(at));
            assert_eq!(finds, !ana_was_there);
        }
    }

    #[test]
    fn a_thief_that_has_had_its_body_leaves_real_players_in_peace_for_a_while() {
        let mut s = Hunt::new();
        assert_eq!(s.looks(true, 1.0), 0);
        s.fall(RATS..RATS + 1);
        assert_eq!(s.looks(true, 2.0), 1);
        s.fall(RATS + 1..RATS + 2);
        assert_eq!(s.looks(true, 3.0), 1, "it has had its one");
        s.fall(RATS + 2..RATS + 3);
        assert_eq!(s.looks(true, 2.0 + CONTENT_SECONDS.0 - 1.0), 1, "and goes on having had it");
        // Later that day the next one is as good as the first.
        let later = 3.0 + CONTENT_SECONDS.1;
        s.appears(RATS + 4, "Rat", Position::new(104, 99, 7));
        s.looks(true, later);
        s.fall(RATS + 4..RATS + 5);
        assert_eq!(s.looks(true, later + 1.0), 2);
        // And with the setting off there is not even a first.
        let mut s = Hunt::new();
        s.looks(false, 1.0);
        s.fall(RATS..RATS + 4);
        assert_eq!(s.looks(false, 2.0), 0);
    }
}
