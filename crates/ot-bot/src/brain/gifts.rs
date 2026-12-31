//! Presents among friends. A bot standing about in town that sees a friend short
//! of something it can spare itself (food, potions, arrows it has no bow for)
//! throws a few of them at the friend's feet, and the friend picks them up.
//!
//! This is no trade with a window: it is one hand letting go of a thing and
//! another taking it, so nothing can be there twice. Nor is it litter: only bots
//! of this program are given anything, for only of them it is certain that they
//! will pick it up; what one of them leaves lying the giver takes back. With a
//! real player in sight nobody throws anything about.
//!
//! What a friend is short of the bots tell each other, as friends do (`band::Mate`);
//! what was thrown for whom stands on a board they share.

use super::band::Bands;
use super::company;
use super::finds::top_of;
use super::pack::{Pack, PackDefs, BACK};
use super::reflexes::Potion;
use super::temperament::People;
use super::{temperament, Brain};
use crate::knowledge::Knowledge;
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::World;
use ot_data::WeaponKind;
use ot_game::{CreatureKind, Deed, Item, Place, Position};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Nobody throws a present further than this.
const THROW_TILES: u32 = 3;
/// Nor walks further for one.
const FETCH_TILES: u32 = 6;
/// It looks round for somebody to give something to this often, in seconds.
const LOOK_SECONDS: (f64, f64) = (3.0, 8.0);
/// Nobody picks a thing up the moment it lands.
const NOTICE_SECONDS: (f64, f64) = (0.8, 2.5);
/// The server's answer comes within this long, or not at all.
const ANSWER_SECONDS: f64 = 2.0;
/// A throw that is not seen to land within this long did not happen.
const LANDS_WITHIN: Duration = Duration::from_secs(4);
/// It is the friend's for this long. Then the giver takes it back...
const FRIENDS_FOR: Duration = Duration::from_secs(25);
/// ...unless that does not work out either, for this long in all.
const OPEN_FOR: Duration = Duration::from_secs(70);

/// How generous the bots are, from the behavior files.
#[derive(Clone, Debug, PartialEq)]
pub struct GiftDefs {
    pub chance: f64,
    /// The same friend is given nothing more for this long.
    pub again_seconds: f64,
    /// What the giver keeps for itself.
    pub keep_potions: u32,
    pub keep_food: u32,
    /// Pieces at once.
    pub most: u32,
    pub say: Vec<String>,
    pub thanks: Vec<String>,
}

/// What a bot has too little of, and how many pieces would do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Short {
    pub food: u32,
    pub potions: u32,
    /// "arrow" or "bolt", for one with a bow.
    pub ammo: Option<(String, u32)>,
    /// It is hurt, or a mage out of mana, with nothing to eat and no money for
    /// food: without help it stays that way.
    pub in_need: bool,
}

impl Short {
    /// What the bot is short of: less than half of what it likes to have on it.
    pub fn of(world: &World, knowledge: &Knowledge, pack: &Pack, defs: &PackDefs, potions: &[Potion]) -> Self {
        let (Some(likes), true) = (&defs.supplies, pack.knows_its_bag(world)) else { return Self::default() };
        let lacks = |likes: u32, has: u32| if has * 2 < likes { likes - has } else { 0 };
        let count = |wanted: &dyn Fn(&Item) -> bool| pack.at_hand(world).filter(|i| wanted(i)).map(Item::count).sum();
        let usable = |item: &Item| {
            potions.iter().any(|p| {
                p.fits(pack.vocation(), world.stats.level) && world.item_types().id_of(&p.name) == Some(item.id)
            })
        };
        let ammo = pack.shoots(world, |item| pack.shops.for_sale(item) > 0).map(|kind| {
            let few = lacks(likes.ammo, pack.shots(world, &kind));
            (kind, few)
        });
        Self {
            food: lacks(likes.food, count(&|item| knowledge.food(item.id).is_some())),
            potions: lacks(likes.potions, count(&usable)),
            ammo: ammo.filter(|(_, few)| *few > 0),
            in_need: false,
        }
    }

    fn of_nothing(&self) -> bool {
        *self == Self::default()
    }
}

fn is_potion(world: &World, item: &Item, potions: &[Potion]) -> bool {
    // We don't know the recipient's level or vocation.
    potions.iter().any(|p| p.for_anyone() && world.item_types().id_of(&p.name) == Some(item.id))
}

/// Give only shots the friend could use even at the lowest level.
fn spare_shot(pack: &Pack, world: &World, item: &Item, kind: &str) -> bool {
    world
        .item_types()
        .arms(item.id)
        .is_some_and(|a| a.kind == WeaponKind::Ammunition && a.level == 0 && a.ammo.as_deref() == Some(kind))
        && pack.can_use(world, item.id)
}

/// Something in the backpack that a friend is `short` of and the bot can spare:
/// where it is, what, and how many of it.
fn spare(scene: &Scene, pack: &Pack, short: &Short) -> Option<(Place, Item, u32)> {
    let (world, knowledge, defs) = (scene.world, scene.knowledge, scene.defs);
    let count =
        |wanted: &dyn Fn(&Item) -> bool| pack.at_hand(world).filter(|i| wanted(i)).map(Item::count).sum::<u32>();
    let offer = |wanted: &dyn Fn(&Item) -> bool, keeps: u32, short: u32| {
        let most = count(wanted).saturating_sub(keeps).min(short).min(defs.most);
        let (place, item) = pack.pile_of(world, wanted).filter(|_| most > 0)?;
        Some((place, item, most.min(item.count())))
    };
    let food = || offer(&|item| knowledge.food(item.id).is_some(), defs.keep_food, short.food);
    let potions = || offer(&|item| is_potion(world, item, scene.potions), defs.keep_potions, short.potions);
    let ammo = || {
        let (kind, few) = short.ammo.as_ref()?;
        // One who shoots the same needs every one of them.
        let own = pack.shoots(world, |item| pack.shops.for_sale(item) > 0);
        (own.as_ref() != Some(kind)).then(|| offer(&|item| spare_shot(pack, world, item, kind), 0, *few))?
    };
    // Food first for the hungry: nothing mends without it.
    let first = food().filter(|_| short.in_need);
    first.or_else(potions).or_else(ammo).or_else(food)
}

/// Something thrown at somebody's feet, for them alone.
#[derive(Clone, Debug, PartialEq)]
struct Gift {
    from: u32,
    giver: String,
    to: u32,
    friend: String,
    item: u16,
    count: u32,
    at: Position,
    thrown: Instant,
    /// The giver has seen it land.
    landed: bool,
    /// The friend has left the game: it is the giver's again.
    declined: bool,
}

/// What lies about for whom. All bots of the program share it.
#[derive(Debug, Default)]
pub struct Gifts {
    open: Vec<Gift>,
    /// Who gave whom something, and when last.
    given: HashMap<(u32, u32), Instant>,
}

impl Gifts {
    /// The present this bot is to pick up now: one for it, or one of its own that
    /// the friend left lying.
    fn next_for(&mut self, owner: u32) -> Option<Gift> {
        self.open.retain(|gift| gift.thrown.elapsed() < OPEN_FOR);
        let whose = |gift: &Gift| match gift.declined || gift.thrown.elapsed() >= FRIENDS_FOR {
            true => gift.from,
            false => gift.to,
        };
        self.open.iter().find(|gift| gift.landed && whose(gift) == owner).cloned()
    }

    fn done(&mut self, gift: &Gift) {
        self.open.retain(|open| (open.from, open.to) != (gift.from, gift.to));
    }

    pub fn gone(&mut self, owner: u32) {
        self.open.retain(|gift| gift.from != owner);
        self.open.iter_mut().filter(|gift| gift.to == owner).for_each(|gift| gift.declined = true);
    }

    /// Whether this one may be given something by that one now.
    fn may(&self, from: u32, to: u32, again_seconds: f64) -> bool {
        let lately = self.given.get(&(from, to)).is_some_and(|at| at.elapsed().as_secs_f64() < again_seconds);
        // One present at a time, for whoever gives and whoever gets.
        !lately && !self.open.iter().any(|gift| gift.to == to || gift.from == from)
    }
}

/// What a bot goes by when it gives or takes something.
pub struct Scene<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    pub bands: &'a RefCell<Bands>,
    pub owner: u32,
    pub defs: &'a GiftDefs,
    pub potions: &'a [Potion],
    /// Lower-case names of this program's own bots.
    pub bots: &'a HashSet<String>,
    /// It stands about in town, with nothing under way.
    pub still: bool,
    pub now: f64,
}

/// One bot's hands in all this.
#[derive(Debug, Default)]
pub struct Giving {
    next_look: f64,
    /// When it will have noticed the present that lies there.
    notices_at: Option<f64>,
    /// When it last put its hand on it, and how many lay there then.
    asked: Option<(f64, u32)>,
}

impl Giving {
    /// Gives and takes. Returns whether it is on its way to pick something up: its
    /// legs are not free for anything else then.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        scene: &Scene,
        pack: &mut Pack,
        people: &mut People,
        mover: &mut Mover,
        voice: &mut Voice,
        rng: &mut Rng,
        out: &mut Vec<Deed>,
    ) -> bool {
        self.see_it_land(scene, people, voice, rng);
        let gift = scene.bands.borrow_mut().gifts.next_for(scene.owner);
        if let Some(gift) = gift {
            return self.fetch(&gift, scene, pack, people, mover, voice, rng, out);
        }
        (self.notices_at, self.asked) = (None, None);
        if scene.still && scene.now >= self.next_look && pack.hands_free(scene.now) {
            self.next_look = scene.now + rng.range(LOOK_SECONDS.0, LOOK_SECONDS.1);
            self.give(scene, pack, people, rng, out);
        }
        false
    }

    /// Throws a friend something, if there is a friend, and something.
    fn give(&self, scene: &Scene, pack: &mut Pack, people: &mut People, rng: &mut Rng, out: &mut Vec<Deed>) {
        let (world, now) = (scene.world, scene.now);
        let Some(here) = world.pos else { return };
        let stranger = |name: &str| !scene.bots.contains(&name.to_lowercase());
        let mut players = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player);
        if players.any(|c| c.id != world.player_id && stranger(&c.name)) {
            return;
        }
        let friends = scene.bands.borrow().idle_mates(scene.owner);
        for (id, mate) in friends.into_iter().filter(|(_, mate)| !mate.short.of_nothing()) {
            let Some(at) = company::by_name(world, &mate.name).map(|them| them.pos) else { continue };
            let near = at.z == here.z && at.distance(here) <= THROW_TILES && world.clear_shot(here, at);
            let may = scene.bands.borrow().gifts.may(scene.owner, id, scene.defs.again_seconds);
            // Somebody in real need gets help from anybody who has nothing against them.
            let (tie, in_need) = (people.tie(&mate.name), mate.short.in_need);
            if !near || !may || !(tie.good() || (in_need && !tie.grudge())) {
                continue;
            }
            let Some((from, item, count)) = spare(scene, pack, &mate.short) else { continue };
            if !in_need && !people.chooses(&mate.name, "give", scene.defs.chance, rng, now) {
                continue;
            }
            let to = Place::Ground { pos: at, stack: 0 };
            out.push(Deed::MoveThing { from, item_id: item.id, to, count: count as u8 });
            pack.asks(now, rng);
            let gifts = &mut scene.bands.borrow_mut().gifts;
            gifts.given.insert((scene.owner, id), Instant::now());
            gifts.open.push(Gift {
                from: scene.owner,
                giver: world.me().map(|me| me.name.clone()).unwrap_or_default(),
                to: id,
                friend: mate.name,
                item: item.id,
                count,
                at,
                thrown: Instant::now(),
                landed: false,
                declined: false,
            });
            return;
        }
    }

    /// The giver looks where it fell. A throw the server did not allow is none.
    fn see_it_land(&self, scene: &Scene, people: &mut People, voice: &mut Voice, rng: &mut Rng) {
        let gifts = &mut scene.bands.borrow_mut().gifts;
        let Some(gift) = gifts.open.iter_mut().find(|gift| gift.from == scene.owner && !gift.landed) else { return };
        if top_of(scene.world, gift.at).is_some_and(|(_, item)| item.id == gift.item) {
            gift.landed = true;
            people.tell_for_good(format!("gives {} {}", gift.friend, in_words(scene.world, gift)), scene.now);
            company::say(&scene.defs.say, &gift.friend, false, voice, rng, scene.now);
        } else if gift.thrown.elapsed() > LANDS_WITHIN {
            let gift = gift.clone();
            gifts.done(&gift);
        }
    }

    /// Picks up what lies there for it.
    #[allow(clippy::too_many_arguments)]
    fn fetch(
        &mut self,
        gift: &Gift,
        scene: &Scene,
        pack: &mut Pack,
        people: &mut People,
        mover: &mut Mover,
        voice: &mut Voice,
        rng: &mut Rng,
        out: &mut Vec<Deed>,
    ) -> bool {
        let (world, now) = (scene.world, scene.now);
        let Some(here) = world.pos else { return false };
        if here.z != gift.at.z || here.distance(gift.at) > FETCH_TILES {
            return false;
        }
        let there = top_of(world, gift.at).filter(|(_, item)| item.id == gift.item);
        let left = there.map_or(0, |(_, item)| item.count());
        if there.is_none() || self.asked.is_some_and(|(_, before)| left < before) {
            // Gone after the bot put its hand on it: that was the bot.
            if self.asked.is_some() && gift.to == scene.owner {
                people.given(&gift.giver, &in_words(world, gift), now);
                company::say(&scene.defs.thanks, &gift.giver, false, voice, rng, now);
            } else if self.asked.is_some() {
                people.tell(format!("takes back what {} left lying", gift.friend), now);
            }
            scene.bands.borrow_mut().gifts.done(gift);
            (self.notices_at, self.asked) = (None, None);
            return false;
        }
        let notices_at = *self.notices_at.get_or_insert_with(|| now + rng.range(NOTICE_SECONDS.0, NOTICE_SECONDS.1));
        if now < notices_at {
            return false;
        }
        let reach = world.rules.things.reach;
        if here.distance(gift.at) > reach {
            if mover.goal() != Some(gift.at) || *mover.state() != MoveState::Moving {
                mover.go(gift.at, reach, now);
            }
            return true;
        }
        if self.asked.is_none_or(|(at, _)| now - at > ANSWER_SECONDS) && pack.hands_free(now) {
            let (stack, _) = there.expect("it lies there");
            let (from, to) = (Place::Ground { pos: gift.at, stack }, Place::Worn(BACK));
            out.push(Deed::MoveThing { from, item_id: gift.item, to, count: gift.count.min(left) as u8 });
            pack.asks(now, rng);
            self.asked = Some((now, left));
        }
        false
    }
}

/// "4 ham".
fn in_words(world: &World, gift: &Gift) -> String {
    format!("{} {}", gift.count, world.items().name(gift.item))
}

impl Brain {
    /// Presents among friends. Returns whether the bot is on its way to pick one up.
    pub(super) fn give_and_take(
        &mut self,
        own_plans: bool,
        hands_full: bool,
        people: &mut temperament::People,
        world: &World,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> bool {
        let behavior = Rc::clone(&self.behavior);
        let Some(defs) = &behavior.relations.gifts else { return false };
        if hands_full || !self.at_leisure(own_plans) || self.reflexes.remedy_pending(now) {
            return false;
        }
        let (still, before) = (self.stands_about(world, now), self.mover.errand());
        let bots = self.shared.bots.borrow().clone();
        let scene = Scene {
            world,
            knowledge: &self.shared.knowledge,
            bands: &self.shared.bands,
            owner: self.shared.owner,
            defs,
            potions: behavior.reflexes.heal.as_ref().map_or(&[], |heal| heal.potions.as_slice()),
            bots: &bots,
            still,
            now,
        };
        let (mover, voice, rng) = (&mut self.mover, &mut self.voice, &mut self.rng);
        if !self.giving.tick(&scene, &mut self.pack, people, mover, voice, rng, out) {
            return false;
        }
        if self.mover.errand() != before {
            self.put_the_plan_off(before, now);
        }
        (self.status.activity, self.status.doing) = ("picking up a present".into(), "walking".into());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::band::Mate;
    use crate::world::tests::{creature, world};
    use crate::world::Container;
    use ot_game::{Report, Thing};

    #[test]
    fn throwing_a_present_and_taking_it_back_both_wait_for_free_hands() {
        let mut world = world();
        let at = Position::new(101, 100, 7);
        let thing = creature(0x1000_0010, "Bot", false, 0);
        world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        let potion = world.item_types().id_of("health potion").unwrap();
        let bag = Container { items: vec![Item::new(potion)], ..Default::default() };
        world.containers.insert(0, bag);
        let bands = RefCell::new(Bands::default());
        let mate = Mate {
            name: "Bot".into(),
            in_front: false,
            mage: false,
            healer: false,
            exhausted: false,
            bitten_by: Vec::new(),
            level: 10,
            max_health: 100,
            hunt_cut: 10.0,
            brave: 0.5,
            shuns: Vec::new(),
            ran_from: Vec::new(),
            at,
            fit: false,
            idle: true,
            still: true,
            short: Short { potions: 1, in_need: true, ..Default::default() },
        };
        bands.borrow_mut().report(2, mate);
        let defs = GiftDefs {
            chance: 1.0,
            again_seconds: 60.0,
            keep_potions: 0,
            keep_food: 0,
            most: 1,
            say: Vec::new(),
            thanks: Vec::new(),
        };
        let (mut giving, mut pack) = (Giving::default(), Pack::default().with_open_bag(0));
        let (mut people, mut mover) = (People::default(), Mover::default());
        let mut voice = Voice::new(Vec::new(), &world.rules.talk);
        let mut rng = Rng::seeded(1);
        let mut run = |world: &World, pack: &mut Pack, now: f64| {
            let scene = Scene {
                world,
                knowledge: &Knowledge::default(),
                bands: &bands,
                owner: 1,
                defs: &defs,
                potions: &["health potion".into()],
                bots: &HashSet::from(["bot".into()]),
                still: true,
                now,
            };
            let mut out = Vec::new();
            giving.tick(&scene, pack, &mut people, &mut mover, &mut voice, &mut rng, &mut out);
            out
        };
        pack.asks(1.0, &mut Rng::seeded(2));
        assert!(run(&world, &mut pack, 1.1).is_empty());
        assert!(bands.borrow().gifts.open.is_empty());
        let to = Place::Ground { pos: at, stack: 0 };
        let from = Place::Held { container: 0, index: 0 };
        assert_eq!(run(&world, &mut pack, 3.0), [Deed::MoveThing { from, item_id: potion, to, count: 1 }]);
        assert!(!pack.hands_free(3.1));

        // The friend leaves. The giver sees it land even while its hands are busy.
        bands.borrow_mut().gone(2);
        world.containers.get_mut(&0).unwrap().items.clear();
        let thing = Thing::Item(Item::new(potion));
        world.apply(Report::TileAdd { pos: at, stack_pos: 1, thing }, 3.1, &mut Vec::new());
        assert!(run(&world, &mut pack, 3.1).is_empty());
        assert!(bands.borrow().gifts.open[0].landed);
        pack.asks(6.0, &mut Rng::seeded(2));
        assert!(run(&world, &mut pack, 6.1).is_empty());
        let (from, to) = (Place::Ground { pos: at, stack: 1 }, Place::Worn(BACK));
        assert_eq!(run(&world, &mut pack, 8.0), [Deed::MoveThing { from, item_id: potion, to, count: 1 }]);
        assert!(!pack.hands_free(8.1));
    }
}
