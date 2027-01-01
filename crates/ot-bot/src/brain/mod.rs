//! The bot's mind: the systems that decide what it does. They read the senses
//! (`World`) and act only through the movement and voice channels.
//!
//! Logic lives in Rust (`pieces`, `tree`, `goals`, `needs`); what the bots actually
//! do is described in data files (`data`), which only name those pieces.

pub mod absence;
pub mod band;
pub mod banking;
pub mod bodies;
pub mod caught;
mod clearing;
mod collect;
pub mod company;
pub mod counter;
pub mod data;
mod depot;
pub mod duel;
pub mod dull;
mod events;
pub mod finds;
mod flight;
mod friends;
pub mod gear;
pub mod gifts;
pub mod goals;
pub mod hours;
pub mod hunting;
mod looks;
pub mod manners;
mod mood;
mod nature;
pub mod needs;
mod nowhere;
pub mod pace;
pub mod pack;
pub mod pieces;
pub mod prowl;
pub mod quarrel;
pub mod quiver;
pub mod reactions;
pub mod reflexes;
pub mod relations;
pub mod rescue;
pub mod shopping;
pub(crate) mod skull_hunt;
mod skulls;
mod supplies;
pub mod talk;
pub mod temperament;
pub mod travel;
pub mod tree;
mod watchlist;

use crate::api::stories::{Story, Topic};
use crate::config::Personality;
use crate::day::{Fact, Kit};
use crate::knowledge::{Claims, Knowledge};
use crate::mover::Mover;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Event, World};
use data::Behavior;
use events::blow;
use goals::{Chooser, ScoreLine};
use needs::Needs;
use ot_game::rules::NO_VOCATION;
use ot_game::{CreatureKind, Position};
use ot_game::{Deed, Stance};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use temperament::RealPlayers;
use tree::Node;

/// A bot that took a step this recently counts as on the move: a stroll with short
/// pauses is still a stroll.
/// Below this share of its health a bot under attack thinks of nothing but the fight.
const HEALTH_TO_LOOT: f64 = 0.5;
const ON_THE_MOVE_SECONDS: f64 = 8.0;
/// Goals are re-scored this often, and at once when a plan ends.
const EVALUATE_EVERY: f64 = 1.0;
/// Nobody at a keyboard does nothing at all for longer than this.
const STOCK_STILL_SECONDS: f64 = 600.0;
/// A bot that fights with a wand ends its hunt when its mana is down to this
/// share: what is left is for the way home.
const MANA_SPENT: f64 = 0.15;
/// And it does not set out again, nor after coming into the game, with less than
/// this: with half of it a hunt is over after minutes, and somebody watching sees
/// a mage running to and fro.
pub(crate) const MANA_BACK: f64 = 0.9;
/// Whoever throws what it fights with asks others along only with this many left:
/// they break, and the hunt ends for everybody when its leader has none.
const THROWS_TO_LEAD: u32 = 3;
/// Below this share the wand does nothing to speak of: such a bot cannot fight. Nor does
/// it begin again before it has `MANA_SPENT`: a shot or two, and it would be out once more.
const MANA_OUT: f64 = 0.03;

/// Whether a bot is spent: it fights with a wand (`by_wand`) and its mana, as a
/// share of all it can have, is down to its last, or was and is not as good as back.
fn spent(was: bool, by_wand: bool, mana: f64) -> bool {
    by_wand && mana < if was { MANA_BACK } else { MANA_SPENT }
}

/// Hurt worse than this, nobody is asked along to a hunt.
const HEALTH_TO_GO_ALONG: f64 = 0.7;

/// How long a bot that has just come into the game takes to see what it has on it.
const SETTLE_IN_SECONDS: f64 = 15.0;
/// After unloading in town, hunt at least this long before going back for more room.
const UNLOAD_PAUSE_SECONDS: f64 = 1200.0;
/// Asked to make room in town, a bot logs off after this long.
const MAKE_ROOM_SECONDS: (f64, f64) = (5.0, 40.0);
/// A place where monsters keep coming is gone round for this long, by this many tiles.
const CROWDED_SECONDS: f64 = 1800.0;
/// About so long a bot rather hunts elsewhere than where it had to run.
const RAN_FROM_SECONDS: f64 = 1800.0;

/// Until when a bot rather hunts elsewhere than where it had no luck now. The bold are
/// back sooner.
fn back_at(now: f64, personality: &Personality) -> f64 {
    now + RAN_FROM_SECONDS * (1.5 - personality.brave)
}

/// A plan that comes to nothing so soon after a flight leaves the bot among monsters.
/// For this long it also goes round the place where it ran for its life or died.
const AFTER_A_FLIGHT_SECONDS: f64 = 300.0;
/// Within this time of the last flight on it, a plan does not go on after another one: what
/// it ran from is still on that way.
const RAN_BEFORE_SECONDS: f64 = 300.0;
const CROWDED_REACH: u32 = 8;
/// How long it stays out of the game when monsters wait for it outside.
const BESIEGED_SECONDS: (f64, f64) = (480.0, 900.0);
/// However far from home, it is gone this long after being asked.
const MAKE_ROOM_PATIENCE: f64 = 480.0;
/// A step this long ago still counts as being on the way somewhere.
const WALKING_SECONDS: f64 = 3.0;
/// With a new goal, the hunt over or the last arrow shot, a bot is as good as on its way for
/// so long: what it does next has yet to set out.
const SETS_OUT_SECONDS: f64 = 2.5;
/// One who has not taken a step for this long stands about.
const STANDING_SECONDS: f64 = 4.0;
/// Whether there is somewhere to hunt is looked into this often.
const CAN_HUNT_HOLDS_SECONDS: f64 = 60.0;

/// What the debug view shows about one bot's mind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MindStatus {
    pub goal: Option<String>,
    /// Why this goal was chosen, in words.
    pub reason: String,
    /// The plan steps being run right now.
    pub activity: String,
    /// The monsters its hunting ground is known for, most numerous first; empty
    /// when it is not on a hunting trip.
    #[serde(default)]
    pub ground: Vec<String>,
    /// What a reflex did a moment ago beside that, such as healing.
    #[serde(default)]
    pub reflex: String,
    pub scores: Vec<ScoreLine>,
    pub needs: Vec<(String, f64)>,
    /// The bot's temperament, and how it stands with the people it remembers.
    #[serde(default)]
    pub temperament: String,
    #[serde(default)]
    pub people: Vec<String>,
    /// What the bot lacks of the things it should not be without.
    #[serde(default)]
    pub kit: String,
    /// Where it has tried one thing after the other, and nothing got it anywhere.
    #[serde(default)]
    pub stuck: String,
    /// What kind of thing it is doing: hunting, idle, shopping or walking.
    #[serde(default)]
    pub doing: String,
    /// How many times this session it dropped what it was doing for something
    /// else before it was done, and how many plans it carried through.
    #[serde(default)]
    pub changes_of_mind: u32,
    #[serde(default)]
    pub plans_done: u32,
    /// Plans that ended because the bot had to run.
    #[serde(default)]
    pub flights: u32,
}

/// What a bot shares with the other bots of the program.
#[derive(Clone)]
#[cfg_attr(test, derive(Default))]
pub struct Shared {
    pub knowledge: Rc<Knowledge>,
    pub claims: Rc<RefCell<Claims>>,
    /// Which of them hunt together.
    pub bands: Rc<RefCell<band::Bands>>,
    /// Which of them talks with which real player.
    pub partners: Rc<RefCell<talk::Partners>>,
    /// Lower-case names of all the bots this program runs.
    pub bots: Rc<RefCell<HashSet<String>>>,
    /// Those of them that are in the game right now, by this program's hand:
    /// the only players a bot may fight while real players are off limits.
    pub online: Rc<RefCell<HashSet<String>>>,
    /// Whom this bot remembers. It outlives the session.
    pub people: Rc<RefCell<temperament::People>>,
    /// What this bot has in the bank, as far as it knows. Likewise.
    pub savings: Rc<std::cell::Cell<Option<u32>>>,
    /// Loot set aside for shops, from one login to the next.
    pub sales: Rc<RefCell<shopping::Sales>>,
    /// What each bot wears, from one run of the program to the next.
    pub wardrobe: Rc<RefCell<crate::wardrobe::Wardrobe>>,
    /// Whether this bot is a woman or a man, and whose looks are whose.
    pub figure: crate::wardrobe::Figure,
    /// This bot's number among them.
    pub owner: u32,
    /// As the bots file says: "knight", "druid", ...
    pub vocation: String,
    /// The bot's own name, and the temperament the bots file gives it, if any.
    pub name: String,
    /// The name it began with: what is drawn from a name stays the same when the
    /// character is renamed.
    pub born: String,
    pub temperament: Option<String>,
    /// The city the bots file says it lives in.
    pub home: Option<String>,
    /// When it sleeps, if the bots file says; otherwise its hours are drawn.
    pub night: Option<hours::Night>,
    /// How long before this session began the bot last died, if it has.
    pub seconds_since_death: Option<f64>,
    /// And where.
    pub death_place: Option<Position>,
}

impl Shared {
    fn on_island(&self, world: &World) -> bool {
        world.pos.is_some_and(|here| self.island_at(here))
    }

    fn island_at(&self, here: Position) -> bool {
        self.knowledge.beginners().is_some_and(|i| self.knowledge.city_index(here) == Some(i))
    }

    fn vocation(&self, world: &World) -> &str {
        if self.on_island(world) {
            return NO_VOCATION;
        }
        &self.vocation
    }
}

struct Visit {
    center: Position,
    began: f64,
    before: crate::memory::Standing,
    last: crate::memory::Standing,
    /// When experience rises without a visible fight, go by the most numerous kind.
    fallback: Option<String>,
}

struct Nearby {
    island: bool,
    beginner: bool,
    blows: Vec<(u32, f64)>,
    watching: Option<bool>,
    gives_way: bool,
    waiting_for_hunters: bool,
}

struct Hunt {
    stock: supplies::Stock,
    with: Option<ot_game::rules::FightsWith>,
    careful: bool,
    hunter: hunting::Hunter,
    own_plans: bool,
    hunt_share: f64,
    hunt_pace: f64,
}

struct Fight<'a> {
    here: Position,
    nearby: &'a Nearby,
    brave: f64,
    bare: bool,
    careful: bool,
    harmless: bool,
    walking: bool,
    response: duel::Response,
}

pub struct Brain {
    shared: Shared,
    /// The player who attacks it, and what it does about that.
    duels: duel::Duels,
    last_blow: Option<(f64, CreatureKind, String)>,
    // A protected name can still be in the message after its owner has disappeared.
    last_mood_reply: Option<f64>,
    behavior: Rc<Behavior>,
    /// One plan per goal, in the order of `behavior.goals`.
    plans: Vec<Node>,
    chooser: Chooser,
    needs: Needs,
    personality: Personality,
    rng: Rng,
    channel_rng: Rng,
    watchlist: watchlist::Watchlist,
    looks: looks::Looks,
    next_evaluation: f64,
    last_tick: Option<f64>,
    last_step: f64,
    /// When it last did something the server counts as being there.
    stirred_at: Option<f64>,
    reactions: reactions::Reactions,
    talker: talk::Talker,
    manners: manners::Manners,
    /// The player it goes along with, if any.
    company: company::Company,
    skulls: HashMap<String, skulls::Decision>,
    skull_hunt: skull_hunt::Hunt,
    /// When a player last struck somebody it goes along with.
    mate_struck_at: Option<f64>,
    /// Leading a band: the goal whose plan it is for, and who falls behind.
    band_goal: Option<usize>,
    looking_back: band::LookingBack,
    reflexes: reflexes::Reflexes,
    /// With whom it is at odds over monsters and loot.
    quarrels: quarrel::Quarrels,
    caught: caught::Caught,
    prowl: prowl::Prowl,
    /// Whose help it has come to.
    rescuer: rescue::Rescuer,
    giving: gifts::Giving,
    pack: pack::Pack,
    shop_closed_at: f64,
    temper: temperament::Temperament,
    mood: mood::Mood,
    mood_fight: Option<mood::Attempt>,
    /// Whether it gets anywhere with what it is after, and whether that is its plan just now.
    nowhere: nowhere::Nowhere,
    at_its_plan: bool,
    /// Up to when its hunting is counted.
    counted_to: Option<f64>,
    /// A reflex has the body; the plan waits.
    alarmed: bool,
    /// The server has been told how this bot fights.
    fight_modes_sent: bool,
    reflex_shown_until: f64,
    /// The hunting ground of the trip under way: its place in the knowledge.
    trip: Option<usize>,
    /// One trip can take in several grounds.
    visit: Option<Visit>,
    trip_prey: HashSet<String>,
    /// Death ends the session. It can cost a level even after a flight has ended the visit.
    level_alive: u16,
    /// The boat trip it has made up its mind to, and when it next thinks about one.
    journey: Option<travel::Journey>,
    next_travel_thought: f64,
    promotion_at: Option<f64>,
    /// The city it was in when it last looked.
    in_city: Option<usize>,
    /// The one whose monsters the status tells.
    ground_shown: Option<usize>,
    /// The hunting of this trip is done; the bot is on its way home.
    trip_over: bool,
    /// How much of the time it meant to hunt it hunted, from 0 to 1.
    hunted: f64,
    /// It has set out for something far too strong.
    daring: bool,
    /// The plan under way does its own fighting.
    plan_fights: bool,
    fleeing: bool,
    can_hunt: bool,
    /// When this session's first tick was.
    in_the_game_since: Option<f64>,
    dresser: crate::wardrobe::Dresser,
    /// A plan wants the bot out of the game for this many seconds.
    break_for: Option<f64>,
    /// The time of day, in seconds since 1970: the bots' own hours go by it.
    clock: fn() -> f64,
    /// At a shop's or the bank's counter, in the middle of a visit.
    at_a_counter: bool,
    /// Asked to go, it is on its way to where the server lets it out.
    to_shelter: bool,
    /// The step the plan was on when it last ran.
    was_at: String,
    /// Asked to make room: since when, and when it means to log off.
    making_room: Option<(f64, Option<f64>)>,
    /// Places to go round on any walk, and until when.
    crowded: Vec<(Position, f64)>,
    /// Where it had to run or was soon out of mana, and where it was going to hunt then,
    /// and until when it rather hunts elsewhere.
    ran_from: Vec<(Position, f64)>,
    /// When it last ran for its life.
    fled_at: Option<f64>,
    /// It is running, and its plan goes on when it has got away.
    keeps_its_plan: bool,
    /// What it was about when it last began to run, and when that was.
    ran_on: Option<(usize, f64)>,
    /// What it was about at the last look (its goal, whether the hunt is over, whether it has
    /// nothing to fight with), and when that last changed.
    about: (Option<usize>, bool, bool),
    turned_at: f64,
    /// With nothing better to do after a flight it is on its way to safety, since then.
    gets_out: Option<f64>,
    /// It was walking there a moment ago.
    walks_out: bool,
    /// Nobody could take its place: it does not go to bed.
    stays_up: bool,
    /// What the bot turned to, and why, since the log last asked.
    notes: Vec<Story>,
    finds: finds::Finds,
    errand: bool,
    savings: bool,
    /// Back in town for room, until it has banked and sold what it can.
    unload: bool,
    unload_again_at: f64,
    /// What a reaction to an event wants sent: it goes out with the next tick.
    outbox: Vec<Deed>,
    /// With nothing but its fists, on ground it would not hunt on that way.
    out_of_its_depth: bool,
    /// It fights with a wand and has no mana for it, or not enough again: see `MANA_OUT`.
    dry: bool,
    /// It fights with a wand and its mana is as good as gone: see `MANA_SPENT`.
    spent: bool,
    /// It has drunk its last potion, has hardly any mana, and is hurt.
    bare: bool,
    /// The same, whether or not waiting would help. A bot that comes into the game
    /// counts as drained until a look at its mana says otherwise.
    drained: bool,
    /// It lacks something vital that a shop it can pay would sell it.
    needy: bool,
    /// Hurt, nothing to eat and no money for food.
    wont_mend: bool,
    clearing: clearing::Clearing,
    /// It fights with a wand, has only some of its mana, and waiting brings back the rest.
    gathers_mana: bool,
    /// Since when the band has had to do without this bot's supplies.
    out_since: Option<f64>,
    can_hunt_known_until: f64,
    can_hunt_at_health: (u32, bool, u32, usize, bool, bool),
    pub mover: Mover,
    pub voice: Voice,
    pub status: MindStatus,
}

/// Below this share of its health the bot is glad of anybody's help.
const IN_TROUBLE_SHARE: f64 = 0.5;

/// A shop window nobody is at any more is closed, as a player would close it.
fn close_a_stray_shop(world: &World, closed_at: &mut f64, now: f64, out: &mut Vec<Deed>) {
    if world.shop.is_some() && now >= *closed_at + 2.0 {
        out.push(Deed::ShopClose);
        *closed_at = now;
    }
}

impl Brain {
    pub fn new(
        behavior: Rc<Behavior>,
        personality: Personality,
        blocked_words: Vec<String>,
        mut rng: Rng,
        shared: Shared,
    ) -> Brain {
        let rules = shared.knowledge.rules;
        let plans = behavior.goals.iter().map(|g| Node::build(&behavior, &g.plan)).collect();
        let voice = Voice::new(blocked_words, &rules.talk).slipping(talk::slips(&behavior));
        let chooser = Chooser::new(behavior.goals.len());
        let needs = Needs::new(&mut rng);
        let temper = behavior.temperaments.of(&shared.born, shared.temperament.as_deref());
        shared.people.borrow_mut().begin_session();
        shared.people.borrow_mut().draw_the_lines(&behavior.relations);
        shared.bands.borrow_mut().peace.limit(|died| behavior.hunts.peace_seconds(died));
        let status = MindStatus { temperament: temper.name.clone(), ..MindStatus::default() };
        let pace = pace::Pace::of(&personality, rng.clone().next_u64());
        let nowhere = nowhere::Nowhere::of(&personality, rng.clone().next_u64());
        let mut pack = pack::Pack::of(&shared.vocation);
        pack.set_supplies(&behavior.pack);
        pack.depot.preference = (personality.lazy - personality.greedy) * 0.5;
        pack.depot.contents = shared.people.borrow().depot.clone();
        let mut notes = Vec::new();
        if let Some(contents) = &pack.depot.contents {
            let kinds = contents.items.iter().map(|(id, _)| id).collect::<std::collections::HashSet<_>>().len();
            notes.push(format!("remembers {kinds} kinds of things in the depot").into());
        }
        pack.shops.sales = Rc::clone(&shared.sales);
        pack.band = Some((Rc::clone(&shared.bands), shared.owner));
        if shared.people.borrow().promotion.needs_banker {
            shared.savings.set(None);
        } else if let Some(balance) = shared.savings.get() {
            pack.shops.learn_balance(balance, f64::NEG_INFINITY);
        }
        let skull_hunt = skull_hunt::Hunt::new(&mut shared.bands.borrow_mut().skull_hunts);
        let mut brain = Brain {
            temper,
            mover: Mover::new(Rc::clone(&shared.knowledge)),
            shared,
            duels: duel::Duels::default(),
            last_blow: None,
            last_mood_reply: None,
            behavior,
            plans,
            chooser,
            needs,
            personality,
            channel_rng: rng.clone(),
            watchlist: watchlist::Watchlist::default(),
            looks: looks::Looks::default(),
            rng,
            next_evaluation: 0.0,
            last_tick: None,
            last_step: f64::NEG_INFINITY,
            stirred_at: None,
            reactions: reactions::Reactions::default(),
            talker: talk::Talker::default(),
            manners: manners::Manners::default(),
            company: company::Company::default(),
            skulls: HashMap::new(),
            skull_hunt,
            mate_struck_at: None,
            band_goal: None,
            looking_back: band::LookingBack::default(),
            reflexes: reflexes::Reflexes::at(pace),
            quarrels: quarrel::Quarrels::default(),
            caught: caught::Caught::default(),
            mood: mood::Mood::Usual,
            mood_fight: None,
            nowhere,
            at_its_plan: false,
            counted_to: None,
            prowl: prowl::Prowl::default(),
            rescuer: Default::default(),
            giving: Default::default(),
            pack,
            shop_closed_at: 0.0,
            alarmed: false,
            fight_modes_sent: false,
            reflex_shown_until: 0.0,
            trip: None,
            visit: None,
            trip_prey: HashSet::new(),
            level_alive: 0,
            journey: None,
            next_travel_thought: 0.0,
            promotion_at: None,
            in_city: None,
            ground_shown: None,
            trip_over: false,
            hunted: 1.0,
            daring: false,
            plan_fights: false,
            fleeing: false,
            can_hunt: false,
            in_the_game_since: None,
            dresser: Default::default(),
            break_for: None,
            clock: || crate::wardrobe::today() as f64,
            at_a_counter: false,
            to_shelter: false,
            was_at: String::new(),
            making_room: None,
            crowded: Vec::new(),
            ran_from: Vec::new(),
            fled_at: None,
            keeps_its_plan: false,
            ran_on: None,
            about: (None, false, false),
            turned_at: f64::NEG_INFINITY,
            gets_out: None,
            walks_out: false,
            stays_up: false,
            notes,
            finds: Default::default(),
            errand: false,
            savings: false,
            unload: false,
            unload_again_at: 0.0,
            outbox: Vec::new(),
            out_of_its_depth: false,
            dry: false,
            spent: false,
            bare: false,
            drained: true,
            needy: false,
            wont_mend: false,
            clearing: clearing::Clearing::default(),
            gathers_mana: false,
            out_since: None,
            can_hunt_known_until: 0.0,
            can_hunt_at_health: (0, false, 0, 1, false, false),
            voice,
            status,
        };
        brain.avoid_death_place(0.0);
        brain
    }

    fn avoid_death_place(&mut self, now: f64) {
        if let (Some(place), Some(ago)) = (self.shared.death_place, self.shared.seconds_since_death) {
            let until = AFTER_A_FLIGHT_SECONDS - ago;
            if now < until {
                self.crowded.push((place, until));
                self.can_hunt_known_until = now;
            }
        }
    }

    /// Swaps in reloaded data files. The bot drops what it was doing and chooses again;
    /// its needs carry over.
    pub fn set_behavior(&mut self, behavior: Rc<Behavior>) {
        if let Some(cur) = self.chooser.current {
            self.plans[cur].reset(&mut self.mover, &mut self.voice);
        }
        self.plans = behavior.goals.iter().map(|g| Node::build(&behavior, &g.plan)).collect();
        // A goal that is resting keeps resting: a reload must not make every bot greet again.
        self.chooser = self.chooser.carried_over(&self.behavior.goals, &behavior.goals);
        self.temper = behavior.temperaments.of(&self.shared.born, self.shared.temperament.as_deref());
        if self.bored() {
            self.temper = self.temper.turned_naughty();
        } else if self.mood == mood::Mood::Late {
            self.mood = mood::Mood::Usual;
        }
        self.status.temperament = self.temper.name.clone();
        // The chances may have changed: yesterday's choices do not stand.
        self.shared.people.borrow_mut().forget_choices();
        self.shared.people.borrow_mut().draw_the_lines(&behavior.relations);
        self.shared.bands.borrow_mut().peace.limit(|died| behavior.hunts.peace_seconds(died));
        self.voice.slips(talk::slips(&behavior));
        self.pack.set_supplies(&behavior.pack);
        self.in_city = None;
        self.behavior = behavior;
        if self.mood_fight.is_some() {
            self.end_mood();
        }
        if !self.tracks_players() {
            self.end_search(skull_hunt::DISABLED);
            self.skull_hunt.tracking = Default::default();
            self.shared.bands.borrow_mut().sightings.gone(self.shared.owner);
        }
        self.reactions.forget_pending();
        self.talker.forget_pending();
        self.next_evaluation = 0.0;
        // A trip belongs to the plan that was dropped. The fight it may have been
        // in is let go of at the next step, when no fighting plan answers for it.
        self.end_trip();
        // Nor do the numbers of the goals mean the same.
        (self.keeps_its_plan, self.ran_on) = (false, None);
    }

    /// The hunting trip, if there was one, is off.
    fn end_trip(&mut self) {
        (self.trip, self.trip_over) = (None, false);
    }

    /// The bot is about to leave the game: whatever it was fighting or walking to
    /// is dropped. Only what attacks it is still seen to, in `survive`.
    /// A plan wants the bot out of the game for a while: for how many seconds.
    pub fn wants_a_break(&self) -> Option<f64> {
        self.break_for
    }

    /// Whether as many bots are asked for as there are awake, so that this one is
    /// needed. Hours that the settings give it are kept all the same.
    pub fn stay_up(&mut self, needed: bool) {
        self.stays_up = needed;
    }

    /// Fewer bots may be online, and this one is to go. It does so as a player
    /// would: out hunting it turns for home and finishes its round of the
    /// shops first; in town it logs off after a moment. It does not take for ever.
    pub fn make_room(&mut self, world: &World, now: f64) {
        let (asked, leave_at) = self.making_room.get_or_insert((now, None));
        if self.trip.is_some() && now - *asked < MAKE_ROOM_PATIENCE {
            self.trip_over = true;
            return;
        }
        let at = *leave_at.get_or_insert_with(|| now + self.rng.range(MAKE_ROOM_SECONDS.0, MAKE_ROOM_SECONDS.1));
        // Nor in the middle of a deal, unless that takes for ever.
        let deals = self.at_a_counter && now - *asked < MAKE_ROOM_PATIENCE;
        if now < at || self.break_for.is_some() || deals {
            return;
        }
        // Not in the middle of a fight: the server would refuse, and it is no way to leave.
        if !tree::held_by_a_fight(world, &self.shared.knowledge) {
            // No plan leads it out again while it comes to a stand.
            self.to_shelter = !tree::settled(world, &mut self.mover, now);
            self.break_for = (!self.to_shelter).then_some(0.0);
            return;
        }
        if self.alarmed || self.reflexes.target().is_some() {
            self.to_shelter = false;
            return;
        }
        if self.to_shelter && *self.mover.state() == crate::mover::MoveState::Moving {
            return;
        }
        let shared = &self.shared;
        let around =
            pieces::Surroundings { world, knowledge: &shared.knowledge, claims: &shared.claims, owner: shared.owner };
        let shelter = tree::shelter(&around, &mut self.mover, now);
        if let Some(shelter) = shelter {
            // Whatever it was about gives way to that walk. With nowhere to go it goes on.
            if let Some(cur) = self.chooser.current.filter(|_| !self.to_shelter) {
                self.plans[cur].reset(&mut self.mover, &mut self.voice);
            }
            // Fighting back is its own business again, not a hunting plan's.
            self.plan_fights = false;
            self.mover.go(shelter, 0, now);
        }
        self.to_shelter = shelter.is_some();
    }

    /// There is room after all: whoever was asked to go and has not gone yet stays.
    pub fn may_stay(&mut self) {
        self.making_room = None;
        self.to_shelter = false;
    }

    pub fn leave(&mut self, out: &mut Vec<Deed>) {
        self.end_mood();
        self.end_search(skull_hunt::LEAVING);
        self.finish_skull_hunt(skull_hunt::LEAVING, self.skull_hunt.turn);
        self.reflexes.stand_down(&mut self.mover, out);
        self.pack.leave_the_bodies(out);
        self.end_trip();
        self.shared.claims.borrow_mut().hunts_no_more(self.shared.owner);
        self.plan_fights = false;
        self.company = company::Company::default();
        self.rescuer.forget();
        self.shared.bands.borrow_mut().calls.retain_mut(|call| call.stays(self.shared.owner));
        self.reflexes.helping = None;
    }

    pub fn needs_mut(&mut self) -> &mut Needs {
        &mut self.needs
    }

    /// For the time between asking to log out and the server letting the bot go:
    /// it does nothing of its own accord, but it does not stand there and die.
    pub fn survive(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        self.pack.set_vocation(self.shared.vocation(world));
        self.keep_the_peace(world, now, out);
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        let (vocation, brave) = (self.pack.vocation(), self.personality.brave);
        let harmless = self.pack.kit(world, &self.shared.knowledge).armed == pack::Armed::Empty;
        let me = reflexes::Me {
            carried: self.pack.carried(world),
            vocation,
            brave,
            careful: false,
            fights: None,
            skull_target: None,
            harmless,
            on_its_way: false,
            in_company: false,
            hunting: false,
            runs: false,
            away: None,
            leaving: true,
            stays: false,
            parched: false,
            bare: false,
            hunts: &[],
        };
        let defs = &self.behavior.reflexes;
        // It is not on its way anywhere now.
        self.reflexes.clears(None, defs, &mut self.mover, now, out);
        // No plans, but it still heals, still runs, and still sees off what is at
        // it: the server lets nobody go while a monster keeps biting.
        let healing = self.reflexes.heal(defs, &around, me, &mut self.rng, now, out);
        // Once in safety, no step leads out of it again.
        self.mover.keep_in(true);
        let doing = match self.reflexes.urge(defs, &around, me, now) {
            Some(urge) => self.reflexes.act(&urge, &around, &mut self.mover, now, out),
            None => {
                // Nothing is at it any more: no reason to keep hitting anything.
                if self.reflexes.target().is_some() {
                    self.reflexes.stand_down(&mut self.mover, out);
                }
                // Poison is enough to hold it where a fight counts.
                tree::may_leave(&around, &mut self.mover, now);
                healing
            }
        };
        self.status.activity = doing.unwrap_or_default();
        self.mover.tick(world, now, &mut self.rng, out);
    }

    /// Whether it is on its way to where the server lets it out, held by a fight.
    pub fn walks_out(&self, world: &World) -> bool {
        let to_safety = self.mover.goal().is_some_and(|goal| self.shared.knowledge.is_safe(goal));
        to_safety
            && *self.mover.state() == crate::mover::MoveState::Moving
            && tree::held_by_a_fight(world, &self.shared.knowledge)
    }

    pub fn knowledge(&self) -> &Knowledge {
        &self.shared.knowledge
    }

    /// What is in the backpack, as far as the bot has looked.
    pub fn carried<'a>(&self, world: &'a World) -> &'a [ot_game::Item] {
        self.pack.carried(world)
    }

    /// When this bot sleeps, if the bots have hours of their own.
    fn night(&self) -> Option<hours::Night> {
        if self.shared.night.is_some() {
            return self.shared.night;
        }
        let def = self.behavior.sleep.filter(|_| !self.stays_up)?;
        Some(hours::Night::among(&self.shared.bots.borrow(), &self.shared.name, def))
    }

    /// How the bot is doing: a line of its life.
    pub fn standing(&self, world: &World) -> crate::memory::Standing {
        crate::memory::Standing {
            level: world.stats.level,
            experience: u64::from(world.stats.experience),
            gold: shopping::gold(world, self.pack.carried(world)),
            bank: self.savings(),
        }
    }

    /// What is in the bank, as far as the bot knows.
    pub fn savings(&self) -> Option<u32> {
        self.shared.savings.get()
    }

    pub(crate) fn kit_for_report(&self, world: &World) -> Kit {
        let free = self.pack.free_places(world);
        let coins = self.pack.knows_its_bag(world).then(|| shopping::gold(world, self.carried(world)));
        Kit {
            coins,
            bank: self.savings(),
            weapon: dull::weapon(world).is_some(),
            free: (free != usize::MAX).then_some(free),
        }
    }

    pub(crate) fn target<'a>(&self, world: &'a World) -> Option<&'a crate::world::Creature> {
        world.creatures.get(&self.reflexes.target()?)
    }

    /// What it can tell others of its vocation.
    pub fn vocation(&self, world: &World) -> &str {
        match self.shared.vocation(world) {
            NO_VOCATION => "",
            vocation => vocation,
        }
    }

    /// The town whose surroundings this is, for the API.
    pub fn area(&self, at: ot_game::Position) -> Option<String> {
        self.shared.knowledge.area(at).map(str::to_string)
    }

    /// Everybody the bot remembers, for the API.
    pub fn acquaintances(&self) -> Vec<crate::api::view::Acquaintance> {
        crate::api::watch::acquaintances(&self.shared.people.borrow(), &self.shared.bots.borrow())
    }

    /// Whether something is on its way out of a body into its backpack.
    pub fn is_taking(&self) -> bool {
        self.pack.is_taking()
    }

    /// What belongs in the bot's diary, since the last time this was asked.
    pub fn lasting(&mut self) -> Vec<String> {
        self.shared.people.borrow_mut().lasting()
    }

    /// The lines for the log alone.
    pub fn news(&mut self) -> Vec<String> {
        self.stories().into_iter().map(|story| story.log).collect()
    }

    pub(crate) fn stories(&mut self) -> Vec<Story> {
        let mut news = std::mem::take(&mut self.notes);
        news.extend(self.shared.people.borrow_mut().stories());
        news
    }

    pub fn tick(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        let before = out.len();
        if let Some(defs) = &self.behavior.talk {
            self.talker.join(world, now, defs.channel.join_seconds, out);
        }
        self.pack.depot.active = false;
        if self.pack.depot.retry.is_some_and(|until| now >= until) {
            self.pack.depot.retry = None;
        }
        self.mood_day(world);
        self.see_party(world, false);
        self.report_company(now);
        self.pack.grudges = self.behavior.hunts.grudges;
        self.live(world, now, out);
        // Check company while the bot is still at the body.
        if self.behavior.hunts.grudges {
            self.remember_theft(now);
        }
        self.remember_victim(world);
        self.report_company(now);
        self.finish_depot_tick(world, now);
        if let Some(item) = self.pack.prey_find.take() {
            let line = format!("finds {} on a fallen player", world.items().name(item));
            self.shared.people.borrow_mut().tell_for_good(line, now);
        }
        if let Some((item, count)) = self.pack.kept.take() {
            self.notes.push(format!("keeps {count} {}", world.items().name(item)).into());
        }
        if world.rules.talk.public.is_some() && self.behavior.talk.is_some() {
            let mut people = self.shared.people.borrow_mut();
            self.talker.finds(world, &self.pack, &self.behavior.pack, &mut people, now, &out[before..]);
        }
        self.shared.savings.set(self.pack.shops.balance());
        self.sees_whether_it_gets_anywhere(world, now, out);
        if self.mood_fight.as_ref().is_some_and(|fight| self.reflexes.target() != Some(fight.id)) {
            self.end_mood();
        }
        self.track_hunt(world, now);
        self.shows_it_is_there(world, now, before, out);
        self.tend_watchlist(world, now, out);
        self.tell_friends(world, now, out);
    }

    /// Servers throw out whoever does nothing for a quarter of an hour. Whatever a
    /// bot stands there for, it looks another way before that.
    fn shows_it_is_there(&mut self, world: &World, now: f64, before: usize, out: &mut Vec<Deed>) {
        let stirs = |deed: &Deed| matches!(deed, Deed::Walk(_) | Deed::AutoWalk(_) | Deed::Turn(_) | Deed::Say(_));
        let since = *self.stirred_at.get_or_insert(now);
        if out[before..].iter().any(stirs) {
            self.stirred_at = Some(now);
        } else if now - since > STOCK_STILL_SECONDS && world.pos.is_some() && !world.dead {
            let facing = world.me().and_then(|me| me.facing);
            let ways: Vec<_> = ot_game::Direction::CARDINAL.into_iter().filter(|way| Some(*way) != facing).collect();
            out.extend(self.rng.pick(&ways).map(|way| Deed::Turn(*way)));
            self.stirred_at = Some(now);
        }
    }

    fn notice_players(
        &mut self,
        world: &World,
        here: Position,
        is_bot: &impl Fn(&str) -> bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Nearby {
        let mut others = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.pos.z == here.z);
        let island = self.shared.on_island(world);
        let beginner = island && others.any(|c| c.id != world.player_id && !is_bot(&c.name));
        let place = if beginner { self.ground_here(here, now).map(|g| g.center) } else { None };
        self.company.sees_beginner(place, now);
        self.reflexes.let_go(world, &self.shared.knowledge, here);
        let assess = self.meet_skulls(world, here, now);
        self.keep_the_peace(world, now, out);
        self.reflexes.update_truces(world, now);
        let blows = self.reflexes.blows_of_players(world, now);
        let watching = (!assess && self.skull_hunt.due().is_empty()).then(|| {
            let people = Rc::clone(&self.shared.people);
            let mut people = people.borrow_mut();
            self.sees_skulls(world, here, &blows, &mut people, now, false)
        });
        self.answer_place(now, out);
        let gives_way =
            assess || !self.skulls.is_empty() || self.company.gives_way(now, self.behavior.company.stay_away_minutes);
        if gives_way {
            self.pack.hands_off(out);
        }
        let waiting_for_hunters = self.waiting_for_hunters();
        Nearby { island, beginner, blows, watching, gives_way, waiting_for_hunters }
    }

    fn live(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        let before = out.len();
        self.notice_sought_player(world, now);
        let Some(here) = world.pos else {
            self.end_search(skull_hunt::LOST_SIGHT);
            if self.skull_hunt.target().is_some() || self.bored() || self.mood_over() {
                self.keep_the_peace(world, now, out);
            }
            return;
        };
        let bots = Rc::clone(&self.shared.bots);
        let is_bot = move |name: &str| bots.borrow().contains(&name.to_lowercase());
        let nearby = self.notice_players(world, here, &is_bot, now, out);
        self.pack.set_vocation(self.shared.vocation(world));
        // Whether it is on its way somewhere: a new plan has yet to set out.
        let walking = *self.mover.state() == crate::mover::MoveState::Moving;
        self.feels_the_hour(world, now);
        out.append(&mut self.outbox);
        self.shared.people.borrow_mut().here = world.pos;
        self.answer_complaints(now, out);
        if !self.behavior.hunts.grudges {
            self.remember_theft(now);
        }
        self.see_to_gear(world, now, out);
        let (hunt_share, hunt_pace) = self.update_needs(world, now);

        let behavior = Rc::clone(&self.behavior);
        let goals = &behavior.goals;
        let hunt = self.prepare_hunt(world, &behavior, hunt_share, hunt_pace, now);
        let waiting = nearby.waiting_for_hunters;
        let was_fleeing = self.fleeing;
        if waiting {
            self.looking_back.wait_for_fight();
        }
        self.evaluate_goals(world, goals, &hunt, now, out);
        self.show_ground();
        let steals_from_real = self.watch_loot(world, nearby.gives_way, &is_bot, now, out);

        self.set_fight_modes(out);
        // Players who struck at the bot: remembered, and fought by those who are
        // that way, if such a player may be fought at all.
        let people = Rc::clone(&self.shared.people);
        let mut people = people.borrow_mut();
        let mut fight = self.assess_threats(world, here, &nearby, &hunt, walking, &mut people, now, out);
        let (urge, asked_lately) = self.react_to_danger(world, &hunt, &mut fight, &mut people, &is_bot, now, out);
        if let Some(urge) = urge {
            self.end_search(skull_hunt::OTHER_THINGS);
            self.act_on_urge(world, urge, now, out);
            self.pursued(world, &mut people, now, &out[before..]);
            return;
        }
        if waiting && fight.response.at_it == 0 && self.reflexes.target().is_none() {
            if !was_fleeing && self.can_wait_for_hunters(world, now, &hunt) {
                self.mover.pause(now + 0.5);
                self.status.activity = "waiting for the others to finish fighting".into();
                self.voice.tick(now, out);
                return;
            }
            self.mover.hurry();
        }
        if self.locating() {
            if let Err(why) = self.seek(world, now, out) {
                self.end_search(why);
            } else {
                return;
            }
        }
        let Hunt { hunter, own_plans, .. } = hunt;
        let unarmed = fight.harmless || hunt.stock.kit.armed != pack::Armed::Ready;
        if !waiting
            && (self.help_a_friend(&hunter, unarmed, own_plans, &mut people, world, now, out)
                || self.give_and_take(own_plans, asked_lately, &mut people, world, now, out))
        {
            self.mover.tick(world, now, &mut self.rng, out);
            self.voice.tick(now, out);
            return;
        }
        if self.loot_after_fight(world, own_plans, fight.response.at_it == 0, now, out) {
            return;
        }

        let (mut at_a_shop, mut at_the_bank) = (false, false);
        let picking_players = self.bored() && self.mood_players();
        let easy = &fight.response.easy;
        let attack_real = self.behavior.temperaments.real_players == RealPlayers::Full;
        let online = Rc::clone(&self.shared.online);
        // A prowler or quarrel gets no second choice about a hunt.
        let hunts = self.behavior.hunts.skulls;
        let bands = Rc::clone(&self.shared.bands);
        let (bots, clock) = (Rc::clone(&self.shared.bots), self.clock);
        let fair_game = move |name: &str, people: &temperament::People| {
            let allowed = if picking_players {
                company::by_name(world, name).is_some_and(|c| easy.contains(&c.id))
            } else {
                attack_real || online.borrow().contains(&name.to_lowercase())
            };
            allowed
                && !waiting
                && behavior.temperaments.may_hunt(name)
                && !people.answers_mood(name)
                && (!bands.borrow().peace.holds(name, clock() as u64) || bots.borrow().contains(&name.to_lowercase()))
                && !(behavior.hunts.grudges
                    && people.tie(name).grudge()
                    && !bots.borrow().contains(&name.to_lowercase()))
                && !bands.borrow().skull_hunts.exclusive(name)
                && !(hunts && company::by_name(world, name).is_some_and(|c| behavior.hunts.considers(c.skull)))
        };
        let hands_off = nearby.gives_way || people.keeps_hands_off(now);
        let company = self.join_company(world, &hunt, &fight, &mut people, now, out);
        let in_company = company.is_some();
        let gets_out = self.walk_to_safety(world, in_company, now, out);
        if let Some(doing) = company {
            self.go_with_company(doing, now, out);
        } else if gets_out {
            self.status.activity = "getting out of here".into();
        } else if let Some(cur) = self.chooser.current.filter(|_| !self.to_shelter) {
            let players = tree::Players { is_bot: &is_bot, fair_game: &fair_game, hands_off, steals_from_real };
            (at_a_shop, at_the_bank) = self.run_plan(world, cur, &hunt, &fight, players, &mut people, now, out);
        } else if std::mem::take(&mut self.plan_fights) {
            // The plan that fought is gone, by a reload, and no other has taken over.
            self.reflexes.disengage(out);
            self.pack.leave_the_bodies(out);
        }
        drop(people);

        self.lead(world, now);
        self.report_activity(world, in_company, at_a_shop, at_the_bank, now, out);
        let bots = Rc::clone(&self.shared.bots);
        let bots = bots.borrow();
        self.chat(world, &bots, before, fight.response.at_it, now, out);
        self.mind_manners(world, in_company, now);
        self.finish_tick(world, now, out);
    }

    fn report_activity(
        &mut self,
        world: &World,
        in_company: bool,
        at_a_shop: bool,
        at_the_bank: bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) {
        self.at_a_counter = at_a_shop || at_the_bank;
        // What kind of thing this moment was spent on, for the day's tally.
        let on_the_ground = self.plan_fights
            || (in_company && self.reflexes.target().is_some())
            || self.trip.is_some_and(|i| {
                let ground = self.shared.knowledge.grounds.get(i);
                ground
                    .zip(world.pos)
                    .is_some_and(|(g, here)| g.center.z == here.z && g.center.distance(here) <= g.radius + 8)
            });
        self.status.doing = if on_the_ground {
            "hunting"
        } else if now - self.last_step < WALKING_SECONDS {
            "walking"
        } else if at_a_shop || at_the_bank {
            "shopping"
        } else {
            "idle"
        }
        .into();
        if !at_a_shop {
            close_a_stray_shop(world, &mut self.shop_closed_at, now, out);
        }
    }

    fn finish_tick(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        // About to go, it does not step out of safety to make way for anybody.
        if self.break_for.is_some() {
            self.mover.keep_in(true);
        }
        self.mover.tick(world, now, &mut self.rng, out);
        self.looking_back.resume(&mut self.mover, now);
        self.voice.tick(now, out);
    }
}

impl Drop for Brain {
    /// A bot that leaves the game keeps no spot.
    fn drop(&mut self) {
        self.end_search(skull_hunt::LEAVING);
        self.release_mood();
        self.end_witness_excuse();
        self.drop_skull_claim();
        self.shared.claims.borrow_mut().release(self.shared.owner);
        self.shared.claims.borrow_mut().hunts_no_more(self.shared.owner);
        self.shared.bands.borrow_mut().gone(self.shared.owner);
    }
}

#[cfg(test)]
mod tests;
