//! Travelling: a bot has a home city, and now and then a reason to take a boat to
//! another one: better hunting, something no shop at home sells, a friend who is
//! there, or that it has never seen the place. After a while it goes home again.
//!
//! It sails only where a boat leads back from, where it could earn its living,
//! and with the money for the way home as well: nobody is to be stranded.
//! The one passage without a way back is the one off the beginners' island.

use super::counter::{self, Approach, Coming};
use super::hunting::{self, Hunter};
use super::tree::{Ctx, Reason, Status};
use crate::api::stories::Topic;
use crate::config::Personality;
use crate::knowledge::{Crossing, Knowledge, Reply};
use crate::memory::Voyage;
use crate::rng::Rng;
use ot_game::{Deed, Position};

/// From setting out for the captain until the ship leaves, at most.
const BOARDING_SECONDS: f64 = 480.0;
/// How long an answer is waited for.
const ANSWER_SECONDS: f64 = 6.0;
/// Whoever is this near the place where one comes ashore has arrived.
const ASHORE_TILES: u32 = 8;
/// Another city has to promise this much more for each kill to be worth a trip.
const BETTER_HUNTING: f64 = 1.5;
const HOUR: f64 = 3600.0;

/// How the bots travel; from the behavior files. Without it they stay where they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TravelDefs {
    /// Gold that is left over when the way there and back is paid.
    pub keep_gold: u32,
    /// How long a bot stays in another city, in hours, and how long at home
    /// between two trips.
    pub stay_hours: (f64, f64),
    pub home_hours: (f64, f64),
    /// How often it asks itself whether to go anywhere, in minutes.
    pub think_minutes: (f64, f64),
    /// Somebody it stands this well with is worth a trip.
    pub friend_score: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    GrownUp(&'static str),
    Home,
    Hunting,
    Shopping,
    Friend,
    Curiosity,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::GrownUp(_) => "grown up",
            Why::Home => "home",
            Why::Hunting => "hunting",
            Why::Shopping => "shopping",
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
    /// What a shop in that city has for it that none here has.
    pub wares: &'a dyn Fn(usize) -> Option<String>,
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

    /// Whether it can pay the way there, and from there the way home.
    fn can_pay(&self, to: usize) -> bool {
        let Some((_, there)) = self.knowledge.boat(self.city, to) else { return false };
        let back = if to == self.home {
            0
        } else {
            let Some((_, back)) = self.knowledge.boat(to, self.home) else { return false };
            back + self.defs.keep_gold
        };
        self.money >= there + back
    }

    fn could_live_in(&self, city: usize) -> bool {
        hunting::any(self.knowledge, self.knowledge.cities()[city].temple, self.hunter)
    }

    fn journey(&self, to: usize, why: Why, reason: String) -> Journey {
        Journey { from: self.city, to, why, reason }
    }
}

/// Where the bot would like to go now, if anywhere.
pub fn think(eye: &Eye, rng: &mut Rng) -> Option<Journey> {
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
    if eye.city != eye.home {
        let stranded = !eye.can_hunt && eye.could_live_in(eye.home);
        let over = eye.stayed(eye.defs.stay_hours) || stranded;
        return (over && eye.can_pay(eye.home)).then(|| eye.journey(eye.home, Why::Home, "to go home".into()));
    }
    if eye.can_hunt && !eye.stayed(eye.defs.home_hours) {
        return None;
    }
    let here = hunting::promise(eye.knowledge, eye.knowledge.cities()[eye.city].temple, eye.hunter);
    let me = eye.personality;
    let mut wishes: Vec<(f64, Journey)> = Vec::new();
    for (to, city) in eye.knowledge.cities().iter().enumerate() {
        if to == eye.city || !eye.can_pay(to) {
            continue;
        }
        let there = hunting::promise(eye.knowledge, city.temple, eye.hunter);
        if there > here * BETTER_HUNTING {
            let weight = (there / here.max(1.0)).min(3.0) * (0.3 + 0.5 * me.brave);
            wishes.push((weight, eye.journey(to, Why::Hunting, "for better hunting".into())));
        }
        if let Some(ware) = (eye.wares)(to) {
            wishes.push((0.5 + me.greedy, eye.journey(to, Why::Shopping, format!("to buy a {ware}"))));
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
    let mut roll = rng.unit() * total;
    let chosen = wishes.into_iter().find(|(weight, _)| {
        roll -= weight;
        roll <= 0.0
    });
    chosen.map(|(_, journey)| journey).filter(|journey| eye.could_live_in(journey.to))
}

#[derive(Debug, Default)]
enum Stage {
    #[default]
    Walking,
    Greet,
    Talk(usize),
    Aboard,
}

/// Up to the NPC, a greeting and one reply to each question. The same again
/// where the way there takes more than one ship.
#[derive(Debug, Default)]
pub struct Sailing {
    boat: Option<Crossing>,
    stage: Stage,
    since: f64,
    next_at: f64,
    asked_at: f64,
    approach: Approach,
    greetings: u8,
}

impl Sailing {
    pub fn started(&self) -> bool {
        self.boat.is_some()
    }

    fn give_up(&mut self, captain: &str, why: &str, ctx: &mut Ctx) -> Status {
        ctx.people.tell(Topic::Travel.failed(format!("gets no passage from {captain}"), why), ctx.now);
        *self = Self::default();
        ctx.mover.stop();
        *ctx.journey = None;
        Status::Failure(Reason::NoPassage)
    }

    pub fn tick(&mut self, ctx: &mut Ctx) -> Status {
        let (world, now, knowledge) = (ctx.world, ctx.now, ctx.knowledge);
        let Some(here) = world.pos else { return Status::Running };
        let Some(journey) = ctx.journey.clone() else { return Status::Success };
        let Some(boat) = self.boat.clone() else {
            let Some(city) = knowledge.city_index(here).filter(|city| *city != journey.to) else {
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
            let (at, why) = (crate::wardrobe::today(), journey.why.name().to_string());
            ctx.people.sailed(Voyage { from: from.clone(), to: to.clone(), why, at });
            let (now_verb, past, trip) = match journey.why {
                Why::GrownUp(vocation) => ("leaves", "left", format!("the beginners' island for {to} as a {vocation}")),
                _ => ("sails", "sailed", format!("from {from} to {to} {}", journey.reason)),
            };
            let story = Topic::Travel.story(format!("{now_verb} {trip}")).in_log(format!("{past} {trip}"));
            ctx.people.tell_for_good(story, now);
            *self = Self::default();
            if boat.to != journey.to {
                return Status::Running;
            }
            *ctx.journey = None;
            return Status::Success;
        }
        if now - self.since > BOARDING_SECONDS {
            return self.give_up(&boat.captain, "it took too long", ctx);
        }
        let words = &world.rules.words;
        let captain = counter::npc_at(world, &boat.captain);
        let spoke = ctx.pack.shops.npc_spoke_at(&boat.captain) > self.asked_at;
        let silent = !spoke && now - self.asked_at > ANSWER_SECONDS;
        // Still here some time after the "yes": the captain said no, or nothing.
        let refused = matches!(self.stage, Stage::Aboard) && now - self.asked_at > ANSWER_SECONDS;
        if refused || (silent && !matches!(self.stage, Stage::Walking | Stage::Greet)) {
            if self.greetings >= counter::GREETINGS {
                return self.give_up(&boat.captain, "the ship does not leave with them", ctx);
            }
            self.stage = Stage::Walking;
            self.approach.again();
            return Status::Running;
        }
        match self.stage {
            Stage::Walking => match self.approach.tick(captain, world, &ctx.pack.shops, ctx.mover, now) {
                Coming::OnTheWay => {}
                Coming::Near => {
                    self.stage = Stage::Greet;
                    self.next_at = now + ctx.rng.range(0.6, 1.6);
                }
                Coming::Never(why) => return self.give_up(&boat.captain, why, ctx),
            },
            Stage::Greet if !counter::hears(world, captain) => self.stage = Stage::Walking,
            Stage::Greet if now >= self.next_at => {
                ctx.out.push(Deed::Say(words.greet()));
                self.greetings += 1;
                (self.stage, self.asked_at) = (Stage::Talk(0), now);
                self.next_at = now + ctx.rng.range(1.3, 2.4);
            }
            Stage::Talk(i) if now >= self.next_at && spoke => {
                let reply = match (&boat.replies[i], journey.why) {
                    (Reply::Word(word), _) => word.as_str(),
                    (Reply::Vocation, Why::GrownUp(vocation)) => vocation,
                    (Reply::Vocation, _) => return self.give_up(&boat.captain, "no vocation chosen", ctx),
                };
                ctx.out.push(Deed::Say(words.to_npc(reply)));
                self.asked_at = now;
                if i + 1 == boat.replies.len() {
                    self.stage = Stage::Aboard;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::data::Behavior;
    use crate::brain::{Brain, Shared};
    use crate::knowledge::tests::{islands, with_beginners};
    use crate::world::tests::{creature, item_types};
    use crate::world::{Event, World};
    use ot_game::deed::Speech;
    use ot_game::report::{TileData, Voice};
    use ot_game::{Item, Report, Thing};
    use std::rc::Rc;

    const DEFS: TravelDefs = TravelDefs {
        keep_gold: 10,
        stay_hours: (2.0, 4.0),
        home_hours: (3.0, 6.0),
        think_minutes: (5.0, 10.0),
        friend_score: 1.0,
    };
    const TODAY: u64 = 1_800_000_000;

    fn hunter() -> Hunter {
        Hunter {
            max_health: 185,
            brave: 0.5,
            died_at: None,
            pushy: false,
            bare_handed: false,
            spent: false,
            turn_seconds: 2.0,
            hits_harder: 1.0,
            helped_by: 0.0,
            wants_gold: 0.0,
            level: 8,
            with: ot_game::rules::FightsWith::Melee,
            party: 1,
            courage: None,
            daring: false,
        }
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
            wares: &|_| None,
            today: TODAY,
        };
        think(&eye, &mut Rng::seeded(3))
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
            money: 0,
            hunter: &hunter(),
            personality: &Personality::default(),
            voyages: &[],
            friends: &[],
            can_hunt: true,
            wares: &|_| None,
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
