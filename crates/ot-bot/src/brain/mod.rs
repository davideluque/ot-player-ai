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
pub mod company;
pub mod counter;
pub mod data;
pub mod duel;
pub mod dull;
pub mod finds;
mod friends;
pub mod gear;
pub mod gifts;
pub mod goals;
pub mod hours;
pub mod hunting;
pub mod manners;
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
mod skulls;
mod supplies;
pub mod talk;
pub mod temperament;
pub mod travel;
pub mod tree;

use crate::api::stories::{Story, Topic};
use crate::config::Personality;
use crate::day::{Fact, Kit};
use crate::knowledge::{Claims, Knowledge};
use crate::mover::Mover;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Event, World};
use data::Behavior;
use goals::{Chooser, ScoreLine};
use needs::Needs;
use ot_game::rules::{Lines, NO_VOCATION};
use ot_game::{CreatureKind, Position};
use ot_game::{Deed, Stance};
use pieces::Mind;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use talk::channel::Kind as News;
use temperament::RealPlayers;
use tree::{Ctx, Node, Reason, Status};

/// "A rat" is a rat.
fn without_article(name: &str) -> &str {
    let articles = ["a ", "an ", "the ", "A ", "An ", "The "];
    articles.iter().find_map(|article| name.strip_prefix(article)).unwrap_or(name)
}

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
    watching: bool,
    gives_way: bool,
}

pub struct Brain {
    shared: Shared,
    /// The player who attacks it, and what it does about that.
    duels: duel::Duels,
    last_blow: Option<(f64, CreatureKind, String)>,
    behavior: Rc<Behavior>,
    /// One plan per goal, in the order of `behavior.goals`.
    plans: Vec<Node>,
    chooser: Chooser,
    needs: Needs,
    personality: Personality,
    rng: Rng,
    channel_rng: Rng,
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
    /// It is late, and not quite itself: `temper` is what has become of it.
    naughty: bool,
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

/// Who lost health and who struck, from the server's "You lose 12 hitpoints due
/// to an attack by Ana." or, to onlookers, "A rat loses 9 hitpoints due to an
/// attack by Ana." (also said of mana, and sometimes with a note after it).
/// `lines` has the words the server of this game puts it in.
fn blow<'a>(lines: &Lines, text: &'a str) -> Option<(&'a str, &'a str)> {
    let (lost, by) = lines.blow_by.iter().find_map(|by| text.split_once(by))?;
    let (who, rest) = lost.split_once(lines.blow_lost)?;
    // A character may be called what the server calls the bot: "You loses 9 hitpoints".
    let mut rest = rest.chars();
    if who == lines.you && !(rest.next() == Some(' ') && rest.next().is_some_and(|c| c.is_ascii_digit())) {
        return None;
    }
    Some((who, by.split('.').next()?.trim()))
}

/// Who healed the bot, from the server's "You were healed by Ana for 50 hitpoints."
/// `None` for anything else, also when it did so itself.
fn healer<'a>(lines: &Lines, text: &'a str) -> Option<&'a str> {
    let (who, _) = text.strip_prefix(lines.healed_by)?.split_once(lines.healed_for)?;
    Some(who.trim())
}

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
        let status = MindStatus { temperament: temper.name.clone(), ..MindStatus::default() };
        let pace = pace::Pace::of(&personality, rng.clone().next_u64());
        let nowhere = nowhere::Nowhere::of(&personality, rng.clone().next_u64());
        let mut pack = pack::Pack::of(&shared.vocation);
        pack.set_supplies(&behavior.pack);
        pack.shops.sales = Rc::clone(&shared.sales);
        pack.band = Some((Rc::clone(&shared.bands), shared.owner));
        if shared.people.borrow().promotion.needs_banker {
            shared.savings.set(None);
        } else if let Some(balance) = shared.savings.get() {
            pack.shops.learn_balance(balance, f64::NEG_INFINITY);
        }
        let mut brain = Brain {
            temper,
            mover: Mover::new(Rc::clone(&shared.knowledge)),
            shared,
            duels: duel::Duels::default(),
            last_blow: None,
            behavior,
            plans,
            chooser,
            needs,
            personality,
            channel_rng: rng.clone(),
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
            mate_struck_at: None,
            band_goal: None,
            looking_back: band::LookingBack::default(),
            reflexes: reflexes::Reflexes::at(pace),
            quarrels: quarrel::Quarrels::default(),
            caught: caught::Caught::default(),
            naughty: false,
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
            notes: Vec::new(),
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
        self.naughty = false;
        self.status.temperament = self.temper.name.clone();
        // The chances may have changed: yesterday's choices do not stand.
        self.shared.people.borrow_mut().forget_choices();
        self.shared.people.borrow_mut().draw_the_lines(&behavior.relations);
        self.voice.slips(talk::slips(&behavior));
        self.pack.set_supplies(&behavior.pack);
        self.in_city = None;
        self.behavior = behavior;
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

    /// The city it lives in, when the bots live in cities.
    fn home_city(&self) -> Option<usize> {
        travel::home_of(&self.shared.knowledge, self.shared.home.as_deref(), self.shared.owner)
    }

    /// The share of the wish that counts in the draw, then the share of the usual
    /// hunting time and of the rate at which the wish returns.
    fn hunt_share(&self, world: &World) -> (f64, f64) {
        let rates = &self.behavior.needs;
        let Some(until) = rates.island_until_level else { return (1.0, 1.0) };
        let level = u32::from(world.stats.level);
        if level <= 1 || !self.shared.on_island(world) || self.home_city() != self.shared.knowledge.beginners() {
            return (1.0, 1.0);
        }
        // A full wish still gets nearly half the draws against hanging out. At three tenths
        // of the usual pace a middling villager hunts for about 13 minutes and rests for 50.
        if level >= until {
            return (rates.island_hunt_floor, 0.3);
        }
        let share = f64::from(until - level) / f64::from(until);
        (share.max(rates.island_hunt_floor), 1.0)
    }

    /// Now and then, with nothing under way: is there a reason to go elsewhere?
    fn think_of_travelling(&mut self, world: &World, hunter: &hunting::Hunter, now: f64) {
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
            self.pack.shops.rulers = travel::rulers(&knowledge, start, city, home);
        }
        if arrived {
            // What there is to do is another matter here; and a trip that ended
            // in some other way than by boat is over.
            self.can_hunt_known_until = 0.0;
            // Let Sailing finish the passage from the island or the errand ashore.
            if self.journey.as_ref().is_some_and(|j| {
                j.to == city
                    && !matches!(
                        j.why,
                        travel::Why::GrownUp(_) | travel::Why::Shopping { .. } | travel::Why::Promotion(_)
                    )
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
        if self.journey.is_some() || busy || now < self.next_travel_thought {
            return;
        }
        // The first thought is had soon after coming into the game.
        self.next_travel_thought = now + 60.0 * self.rng.range(defs.think_minutes.0, defs.think_minutes.1);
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
        let eye = travel::Eye {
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
                    self.journey = Some(travel::Journey {
                        from: city,
                        to: visit.to,
                        why: travel::Why::Promotion(visit.index),
                        reason: format!("to be promoted by {name}"),
                    });
                    return;
                }
            }
        }
        self.journey = travel::think(&eye, &mut self.rng);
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

    pub fn on_events(&mut self, world: &World, events: &[Event], now: f64) {
        let within = self.behavior.talk.as_ref().map_or(company::HEARS_TILES, |defs| defs.within);
        let hearings = talk::listen(events, world, &self.shared.knowledge, &self.shared.bots.borrow(), within, now);
        self.handle_events(world, events, now, hearings);
    }

    fn handle_events(&mut self, world: &World, events: &[Event], now: f64, mut hearings: talk::Hearings) {
        // With its hand in a body that is not its own it is as good as caught.
        if let Some(body) = self.pack.stole.take().or(self.pack.at_anothers_body()) {
            self.caught.has_taken(body, now);
        }
        let bots = Rc::clone(&self.shared.bots);
        let bots = bots.borrow();
        {
            let people = self.shared.people.borrow();
            let tie = |name: &str| people.tie(name);
            let clock = (self.clock)() as u64;
            let met = |name: &str, named| talk::said_hello(&self.shared.partners, world, &bots, (name, named), clock);
            let scene =
                reactions::Scene { world, personality: &self.personality, bots: &bots, tie: &tie, met: &met, now };
            let heard = events.iter().any(|event| matches!(event, Event::Heard { .. }));
            // "Hey, please go" is no hello.
            let (me, defs) = (&self.shared.name, &self.behavior.company);
            // Nor is "hey, that's my loot", to a thief.
            let (guilty, thief_lines) = (self.caught.is_guilty(now), &self.behavior.temperaments.thief_lines);
            let no_hello = |event: &Event| {
                let Event::Heard { class: ot_game::Voice::Say, text, .. } = event else { return false };
                let told_off =
                    || caught::complains(&company::without_name(&company::words_of(text), me, &[]).0, thief_lines);
                company::sends_away(text, me, defs) || (guilty && told_off())
            };
            let hellos = events.iter().enumerate().filter(|(_, event)| !no_hello(event));
            self.reactions.listening(&self.behavior.reactions, hellos, &scene, &mut self.rng, &mut hearings);
            if let Some(defs) = self.behavior.talk.as_ref().filter(|_| heard) {
                let mut facts = self.facts(world);
                if !hearings.is_empty() {
                    self.add_hunt_facts(&mut facts, world, now);
                }
                let (social, people) = (self.personality.social, &*people);
                let scene = talk::Scene {
                    world,
                    defs,
                    bots: &bots,
                    people,
                    partners: &self.shared.partners,
                    reactions: &self.behavior.reactions,
                    facts: &facts,
                    social,
                    still: false,
                    can_chat: self.can_chat(world)
                        && self.voice.can_say_now(now)
                        && self.reflexes.players_attacking(world, now).is_empty()
                        && self.reflexes.monsters_attacking(&self.behavior.reflexes, world, now).is_empty(),
                    now,
                    clock,
                };
                let (company, orders) = (&self.company, &self.behavior.company);
                // Nor does a thief that is told off make small talk about it.
                let is_order = |speaker: &str, said: &[String]| {
                    company.is_order(speaker, said, orders) || (guilty && caught::complains(said, thief_lines))
                };
                let cast = |event: &Event| match event {
                    Event::Heard { class: ot_game::Voice::Say, text, .. } => {
                        talk::is_cast(text, &self.shared.knowledge)
                    }
                    _ => false,
                };
                let channel = |event: &Event| matches!(event, Event::Heard { class: ot_game::Voice::Channel, .. });
                let spoken = events.iter().enumerate().filter(|(_, event)| !channel(event) && !cast(event));
                self.talker.listening(spoken, &scene, &is_order, &mut self.rng, &mut hearings);
                let chat = events.iter().enumerate().filter(|(_, event)| channel(event));
                self.talker.listening(chat, &scene, &is_order, &mut self.channel_rng, &mut hearings);
            }
        }
        let ground = self.hunting_ground().filter(|g| world.pos.is_some_and(|here| tree::is_on(g, here)));
        let scene = company::Scene {
            around: pieces::Surroundings {
                world,
                knowledge: &self.shared.knowledge,
                claims: &self.shared.claims,
                owner: self.shared.owner,
            },
            defs: &self.behavior.company,
            bots: &bots,
            bands: &self.shared.bands,
            social: self.personality.social,
            patient: self.personality.patient,
            lazy: self.personality.lazy,
            busy: false,
            spent: self.spent || self.hunt_share(world).0 == 0.0,
            harmless: false,
            must_leave: self.making_room.is_some(),
            ground: ground.map(|g| g.center),
            brave: if self.shared.on_island(world) { 0.0 } else { self.personality.brave },
            at_me: &[],
            bodies_left: false,
            potions: &[],
            now,
        };
        self.company.listening(
            events,
            &scene,
            &mut self.shared.people.borrow_mut(),
            &mut self.voice,
            &mut self.rng,
            &mut hearings,
        );
        if let Some(place) = self.company.asked_away() {
            self.leave_place(place, now);
        }
        self.hear_complaints(world, events, now, &hearings);
        // All listeners have had their turn. Each hearing creates just one
        // fact, even when more than one reply may still reach the voice.
        if !hearings.is_empty() {
            self.shared.people.borrow_mut().facts.extend(hearings.into_values().map(Fact::Talk));
        }
        // Count only the bot's own targets, before losing sight of one clears the target.
        if let (Some(foe), Some(visit)) = (self.target(world), &mut self.visit) {
            let hurt = |e: &Event| matches!(e, Event::CreatureHealth { id, old, new } if *id == foe.id && new < old);
            if foe.kind == CreatureKind::Monster && events.iter().any(hurt) {
                self.trip_prey.insert(foe.name.to_lowercase());
                visit.fallback = None;
            }
        }
        let died = events.contains(&Event::Died);
        let visit = self.visit.as_ref().map(|v| v.center);
        if died {
            self.in_city = None;
            // Death makes the pack forget which bag was open.
            self.finish_visit(world, now);
        } else {
            // Several updates can arrive between turns.
            self.update_visit(world);
        }
        self.reflexes.on_events(events, world.rules, now);
        self.pack.on_events(events, world.rules, now);
        if self.pack.shops.balance_heard_at() == now {
            self.shared.savings.set(self.pack.shops.balance());
            let mut people = self.shared.people.borrow_mut();
            if people.promotion.needs_banker {
                let state = crate::memory::Promotion { needs_banker: false, ..people.promotion };
                people.remember_promotion(state);
            }
        }
        let (wardrobe, looks) = (&self.shared.wardrobe, &self.behavior.outfit);
        let (name, last_colour) = (&self.shared.name, world.rules.characters.last_colour);
        let dressed = self.dresser.on_events(
            events,
            name,
            &self.shared.figure,
            wardrobe,
            looks,
            last_colour,
            &mut self.rng,
            &mut self.outbox,
        );
        if let Some(dressed) = dressed {
            self.shared.people.borrow_mut().tell(dressed, now);
        }
        for event in events {
            if let Event::LevelChanged { old, new } = *event {
                let mut people = self.shared.people.borrow_mut();
                let best = people.highest_level.max(old);
                people.highest_level = best.max(new);
                if old > 0 && new > old {
                    people.last_find = None;
                }
                let grown = world.rules.beginners.is_some_and(|b| b.level == new);
                if world.rules.talk.public.is_some() && old > 0 && new > best && (new.is_multiple_of(10) || grown) {
                    people.happened(News::Level, new.to_string(), now);
                }
            }
            if let Event::Message { text, .. } = event {
                self.on_blow(world, text, now);
            }
            if let Event::CreatureHealth { id, new: 0, .. } = event {
                if let Some(foe) = world.creatures.get(id).filter(|c| c.kind == CreatureKind::Player) {
                    let over = Fact::Over(foe.name.clone(), duel::End::TheyDied);
                    self.shared.people.borrow_mut().facts.push(over);
                }
            }
            if matches!(event, Event::Died) {
                self.shared.people.borrow_mut().died(now);
            }
            if matches!(event, Event::SelfMoved { .. }) {
                self.last_step = now;
            }
            self.mover.on_event(event, now, &mut self.rng);
        }
        let mut people = self.shared.people.borrow_mut();
        people.highest_level = people.highest_level.max(self.level_alive);
        if died {
            self.shared.bands.borrow_mut().gone(self.shared.owner);
            let recent = self.last_blow.take().filter(|(at, ..)| now - at < temperament::KILLED_WITHIN_SECONDS);
            if let Some((_, CreatureKind::Player, name)) = &recent {
                // The first blow may have killed it before it had a turn.
                people.facts.push(Fact::Attacked(name.clone()));
            } else if let Some(center) = world.pos.and_then(|here| self.ground_at(here)) {
                let at = crate::wardrobe::today();
                people.hunted_at(center, |h| (h.died_level, h.died_at) = (self.level_alive, at));
            }
            if visit.is_some() {
                people.fatal_visit = visit;
            }
            if world.rules.talk.public.is_some() {
                people.death_news(recent.as_ref(), now);
            }
            people.facts.push(Fact::Died(recent.map(|(_, kind, name)| (kind, name))));
        }
    }

    /// Somebody close by wants back what it has just taken.
    fn hear_complaints(&mut self, world: &World, events: &[Event], now: f64, hearings: &talk::Hearings) {
        if !self.caught.is_guilty(now) {
            return;
        }
        self.caught.honest = !self.temper.steals;
        for (i, event) in events.iter().enumerate() {
            let Event::Heard { speaker, class: ot_game::Voice::Say | ot_game::Voice::Yell, text, .. } = event else {
                continue;
            };
            let there = company::by_name(world, speaker).is_some_and(|c| c.id != world.player_id);
            let players =
                world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.id != world.player_id);
            let others: Vec<String> = players.map(|c| c.name.clone()).collect();
            let me = &self.shared.name;
            // A request to leave gets only the answer about the place.
            if !there || company::sends_away(text, me, &self.behavior.company) {
                continue;
            }
            let said = caught::said_to(text, speaker, me, &others);
            if said.is_some_and(|said| caught::complains(&said, &self.behavior.temperaments.thief_lines)) {
                self.caught.complaint(speaker, &self.personality, &mut self.rng, now, hearings.get(&i));
            }
        }
    }

    /// What a thief that was told off does about it.
    fn answer_complaints(&mut self, now: f64, out: &mut Vec<Deed>) {
        let Some((name, reply, answer)) = self.caught.answer_to(now) else { return };
        if let Some(seconds) = reply.hands_off(&mut self.rng) {
            self.pack.hands_off(out);
            self.shared.people.borrow_mut().told_off(seconds, now);
        }
        let lines = &self.behavior.temperaments.thief_lines;
        let (lines, does) = match reply {
            caught::Reply::GivesIn => (&lines.sorry[..], "is sorry, and leaves the bodies of others alone for now"),
            caught::Reply::RunsOff => {
                self.quarrels.runs_from(&name, now);
                (&[][..], "runs off")
            }
            caught::Reply::Cheeky => (&lines.cheeky[..], "does not care"),
        };
        if let Some(line) = self.rng.pick(lines) {
            let speech = ot_game::Speech::Say(line.replace("{name}", company::first_name(&name)));
            self.voice.answering(answer, |v| v.say(speech, now, &mut self.rng));
        } else if let Some(answer) = answer {
            answer.missed(crate::day::talks::Outcome::Silent);
        }
        let told = format!("caught stealing by {name}: {does}");
        let story = Story::from(format!("is {told}")).in_log(told);
        self.shared.people.borrow_mut().tell_for_good(story, now);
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

    /// Whether the bot may fight this player at all: another bot that this
    /// program has in the game, or anybody once the switch for real players is on.
    fn may_fight(&self, name: &str) -> bool {
        let online = self.shared.online.borrow();
        self.behavior.temperaments.real_players == RealPlayers::Full || online.contains(&name.to_lowercase())
    }

    /// Whether somebody who struck at `whom` meddles with the monster the bot is fighting:
    /// nobody it goes along with, no friend, and nobody who was at it first.
    fn is_after_its_own(&self, world: &World, whom: &str, by: &str) -> bool {
        let target = self.reflexes.target().and_then(|id| world.creatures.get(&id));
        let Some(target) = target.filter(|c| c.kind == CreatureKind::Monster) else { return false };
        // The server names the kind only: with two of them about, nobody can say which.
        let kind = |c: &&crate::world::Creature| c.name.eq_ignore_ascii_case(&target.name);
        let only_one = world.visible_creatures().filter(kind).count() == 1;
        let its_own = only_one && without_article(whom).eq_ignore_ascii_case(&target.name);
        let helps_them = self.rescuer.whom().is_some_and(|name| name.eq_ignore_ascii_case(by));
        its_own
            && self.trip.is_some()
            && !helps_them
            && self.quarrels.is_its_own(target.id, by)
            && !self.goes_along_with(by)
    }

    /// One it hunts with, or a friend.
    fn goes_along_with(&self, name: &str) -> bool {
        self.hunts_beside(name) || self.shared.people.borrow().tie(name).good()
    }

    fn hunts_beside(&self, name: &str) -> bool {
        self.company.with().is_some_and(|with| with.eq_ignore_ascii_case(name))
            || self.shared.bands.borrow().hunts_beside(self.shared.owner, name)
    }

    fn names_of_attackers(&self, world: &World, now: f64) -> Vec<String> {
        let name = |id: u32| world.creatures.get(&id).map(|c| c.name.clone());
        let blows = self.reflexes.blows_of_players(world, now).into_iter();
        blows.filter(|(_, at)| now - at <= duel::LET_GO_SECONDS).filter_map(|(id, _)| name(id)).collect()
    }

    /// Drops any target the bot may not fight, whatever led to it.
    fn keep_the_peace(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        // One who attacks may be fought off, and nobody a moment longer than they do.
        let defends = self.behavior.temperaments.real_players == RealPlayers::Defend;
        let attackers = if defends { self.names_of_attackers(world, now) } else { Vec::new() };
        let helping = self.reflexes.helping.and_then(|id| world.creatures.get(&id));
        let may_fight = |name: &str| {
            self.may_fight(name)
                || attackers.iter().any(|at| at == name)
                || (defends && helping.is_some_and(|c| c.name == name))
        };
        let may_fight: Vec<String> = world
            .visible_creatures()
            .filter(|c| c.kind == CreatureKind::Player && may_fight(&c.name))
            .map(|c| c.name.clone())
            .collect();
        let may_fight = |name: &str| may_fight.iter().any(|may| may == name);
        self.reflexes.keep_the_peace(world, may_fight, out);
    }

    /// The hunting ground the bot is out for, by itself or with other bots.
    fn hunting_ground(&self) -> Option<&crate::knowledge::Ground> {
        let along = || self.shared.bands.borrow().goes_with(self.shared.owner).and_then(|(ground, _)| ground);
        let ground = self.trip.filter(|_| !self.trip_over).or_else(along)?;
        self.shared.knowledge.grounds.get(ground)
    }

    fn ground_here(&self, here: Position, now: f64) -> Option<&crate::knowledge::Ground> {
        match self.hunting_ground() {
            Some(g) => tree::is_on(g, here).then_some(g),
            // Following a player it has picked no ground of its own.
            None if self.company.with().is_some() || self.company.begins(now) => {
                self.shared.knowledge.grounds.iter().find(|g| tree::is_on(g, here))
            }
            None => None,
        }
    }

    /// The ground it is actually on. It may have dropped the plan to run for its life.
    fn ground_at(&self, here: Position) -> Option<Position> {
        let knowledge = &self.shared.knowledge;
        if self.behavior.hunt_memory.is_none() || self.shared.island_at(here) || knowledge.is_safe(here) {
            return None;
        }
        let chosen = self.hunting_ground().filter(|g| tree::is_on(g, here));
        let nearest = || {
            let region = knowledge.region(here);
            knowledge
                .grounds
                .iter()
                .filter(|g| g.region == region && tree::is_on(g, here))
                .min_by_key(|g| g.center.distance(here))
        };
        chosen.or_else(nearest).map(|g| g.center)
    }

    // Only death costs experience. Keep the last standing before the loss,
    // even if the server takes several turns to tell us about the death.
    fn update_visit(&mut self, world: &World) {
        self.level_alive = self.level_alive.max(world.stats.level);
        let Some(mut visit) = self.visit.take() else { return };
        if u64::from(world.stats.experience) >= visit.last.experience {
            visit.last = self.standing(world);
        }
        self.visit = Some(visit);
    }

    fn track_hunt(&mut self, world: &World, now: f64) {
        let ground = self.hunting_ground().filter(|_| !self.fleeing && self.behavior.hunt_memory.is_some());
        let Some(ground) = ground else {
            self.finish_visit(world, now);
            return;
        };
        let center = ground.center;
        if self.visit.as_ref().is_some_and(|v| v.center == center) {
            self.update_visit(world);
            return;
        }
        let arrived = world.pos.is_some_and(|here| tree::is_on(ground, here)) && !self.shared.on_island(world);
        let main = ground.monsters.first().filter(|_| arrived).map(|(name, _)| name.to_lowercase());
        self.record_visit(world, now);
        if let Some(kind) = main {
            let before = self.standing(world);
            self.visit = Some(Visit { center, began: now, before, last: before, fallback: Some(kind) });
        }
    }

    /// The last visit ends the trip. It may already be over if the bot was between grounds.
    pub(crate) fn finish_visit(&mut self, world: &World, now: f64) {
        self.record_visit(world, now);
        if !self.trip_prey.is_empty() {
            let prey = std::mem::take(&mut self.trip_prey);
            if let Some(def) = self.behavior.hunt_memory {
                self.shared.people.borrow_mut().recent_prey.hunted(prey, def);
            }
        }
    }

    fn record_visit(&mut self, world: &World, now: f64) {
        self.update_visit(world);
        let (Some(visit), Some(def)) = (self.visit.take(), self.behavior.hunt_memory) else { return };
        if visit.last.experience > visit.before.experience {
            self.trip_prey.extend(visit.fallback);
        }
        let minutes = (now - visit.began) / 60.0;
        if minutes < def.min_minutes {
            return;
        }
        let experience = visit.last.experience.saturating_sub(visit.before.experience) as f64 / minutes;
        let gold = f64::from(visit.last.gold.saturating_sub(visit.before.gold)) / minutes;
        let mut people = self.shared.people.borrow_mut();
        people.last_gain = Some((visit.center, experience > 0.0 || gold > 0.0));
        people.hunted_at(visit.center, |h| {
            h.earned(experience, gold, def.latest, crate::wardrobe::today());
        });
        if world.rules.talk.public.is_some() && self.behavior.talk.is_some() && self.channel_rng.chance(0.2) {
            if let Some(place) = self.name_of_hunt(visit.center) {
                people.happened(News::Hunted, place, now);
            }
        }
    }

    fn name_of_hunt(&self, center: Position) -> Option<String> {
        let knowledge = &self.shared.knowledge;
        let ground = knowledge.grounds.iter().find(|g| g.center == center)?;
        let (monster, _) = ground.monsters.first()?;
        let town = knowledge.area(center)?;
        let place = format!("{monster} near {town}");
        talk::channel::name_ok(&place).then(|| place.to_lowercase())
    }

    fn hunt_to_tell(&self, world: &World, now: f64) -> Option<(talk::Hunt, String)> {
        use talk::Hunt;
        if let Some(ground) = world.pos.and_then(|here| self.ground_here(here, now)).filter(|_| !self.fleeing) {
            return Some((Hunt::Hunting, self.name_of_hunt(ground.center).unwrap_or_default()));
        }
        let people = self.shared.people.borrow();
        if let Some(center) = people.fatal_visit {
            return Some((Hunt::Died, self.name_of_hunt(center)?));
        }
        let latest = |h: &crate::memory::Hunts| h.earned_at.max(h.ran_at).max(h.died_at);
        let (center, h) = people.grounds().iter().max_by_key(|(_, h)| latest(h))?;
        let gained = people
            .last_gain
            .filter(|(at, _)| at == center)
            .map_or(h.experience > 0.0 || h.gold > 0.0, |(_, gain)| gain);
        let at = latest(h);
        // Earnings can be recorded on the same turn as a death or a flight.
        let result = if at == 0 {
            return None;
        } else if at == h.died_at {
            Hunt::Died
        } else if at == h.ran_at {
            Hunt::Ran
        } else if gained {
            Hunt::Earned
        } else {
            Hunt::Quiet
        };
        Some((result, self.name_of_hunt(*center)?))
    }

    fn answer_place(&mut self, now: f64, out: &mut Vec<Deed>) {
        let minutes = self.behavior.company.stay_away_minutes;
        self.company.answer_place(&mut self.voice, &mut self.rng, minutes, now, out);
        if let Some(place) = self.company.asked_away() {
            self.leave_place(place, now);
        }
    }

    fn leave_place(&mut self, place: Position, now: f64) {
        let hold = std::time::Duration::from_secs_f64(self.behavior.company.stay_away_minutes * 60.0);
        self.shared.claims.borrow_mut().keep_away_from(place, self.shared.owner, hold);
        self.caught.goes();
        self.rescuer.was_asked_away(now);
    }

    /// The server tells who struck whom. "You lose 12 hitpoints due to an attack
    /// by Ana." names a player who struck the bot (the black square is drawn
    /// only around monsters); "A rat loses 9 hitpoints due to an attack by
    /// Ana." names one who strikes at the monster that has the bot in trouble.
    fn on_blow(&mut self, world: &World, text: &str, now: f64) {
        let other = |name: &str| company::by_name(world, name).filter(|c| c.id != world.player_id);
        if let Some(friend) = healer(&world.rules.lines, text).and_then(other) {
            self.shared.people.borrow_mut().healed(&friend.name, now);
            return;
        }
        let Some((who, by)) = blow(&world.rules.lines, text) else { return };
        self.company.struck(by, who, now);
        let player = other(by).filter(|c| c.name == by);
        if who == world.rules.lines.you {
            // Only a name seen in the game, never words from a message.
            let monster = || {
                world
                    .visible_creatures()
                    .find(|c| c.kind == CreatureKind::Monster && c.name.eq_ignore_ascii_case(without_article(by)))
            };
            self.last_blow = player.or_else(monster).map(|c| (now, c.kind, c.name.clone()));
            // A reply to our help belongs to that fight, even if it kills us.
            if player.is_some_and(|c| self.reflexes.helping == Some(c.id)) {
                return;
            }
        }
        // By the name as it is written: "a bear" is a bear, whatever players are called.
        let Some(player) = player else { return };
        if self.goes_along_with(who) {
            self.mate_struck_at = Some(now);
        }
        // A call for help is answered separately. Neither side gets a heal.
        if let Some(victim) = other(who).filter(|c| c.id != player.id) {
            let bots = self.shared.bots.borrow();
            if !bots.contains(&player.name.to_lowercase()) || !bots.contains(&victim.name.to_lowercase()) {
                let mut people = self.shared.people.borrow_mut();
                people.saw_a_feud(&player.name, now);
                people.saw_a_feud(&victim.name, now);
            }
        }
        // What it fights, and what is at it: one that runs fights nothing.
        let at_me = self.reflexes.monsters_attacking(&self.behavior.reflexes, world, now);
        let mine = self.reflexes.target().into_iter().chain(at_me).filter_map(|id| world.creatures.get(&id));
        let mut mine = mine.filter(|c| c.kind == CreatureKind::Monster).map(|c| c.name.to_lowercase());
        if who == world.rules.lines.you {
            if !text.contains(world.rules.lines.blow_came_back) {
                if world.rules.talk.public.is_some() && !world.conditions.lingers() {
                    let mut people = self.shared.people.borrow_mut();
                    if !people.picked_on(by, now) && !people.helped_against(by, now) {
                        people.happened(News::Hit, player.name.clone(), now);
                    }
                }
                self.reflexes.told_of_blow(player.id, world.conditions, now);
            }
        } else if reflexes::health_share(world) < IN_TROUBLE_SHARE
            && mine.any(|mine| who.to_lowercase().ends_with(&mine))
        {
            self.shared.people.borrow_mut().helped(&player.name, now);
            self.quarrels.is_welcome(&player.name);
        } else if self.is_after_its_own(world, who, &player.name) {
            let patient = self.personality.patient;
            self.quarrels.wronged(&player.name, quarrel::Wrong::TookMonster, patient, &mut self.rng, now);
        }
        self.quarrels.saw_a_blow(without_article(who), &player.name, now);
    }

    fn can_chat(&self, world: &World) -> bool {
        self.can_answer(world) && !world.conditions.has(tree::IN_A_FIGHT)
    }

    /// Between two monsters too: the swords stay for a while after each blow.
    fn can_answer(&self, world: &World) -> bool {
        self.talker.joined(world)
            && !world.dead
            && !self.fleeing
            && !self.walks_out
            && !self.to_shelter
            && self.reflexes.target().is_none()
            && !self.at_a_counter
            && world.shop.is_none()
            && self.journey.is_none()
            && self.making_room.is_none()
            && self.break_for.is_none()
    }

    pub fn tick(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        let before = out.len();
        if let Some(defs) = &self.behavior.talk {
            self.talker.join(world, now, defs.channel.join_seconds, out);
        }
        self.live(world, now, out);
        if world.rules.talk.public.is_some() && self.behavior.talk.is_some() {
            let mut people = self.shared.people.borrow_mut();
            self.talker.finds(world, &self.pack, &self.behavior.pack, &mut people, now, &out[before..]);
        }
        self.shared.savings.set(self.pack.shops.balance());
        self.sees_whether_it_gets_anywhere(world, now, out);
        self.track_hunt(world, now);
        self.shows_it_is_there(world, now, before, out);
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

    /// Late in the server's day, after hours of hunting, some get naughty.
    fn feels_the_hour(&mut self, world: &World, now: f64) {
        // Once a second is often enough for that.
        if self.counted_to.is_some_and(|at| now - at < 1.0) {
            return;
        }
        let since = self.counted_to.replace(now).unwrap_or(now);
        let clock = (self.clock)();
        let (Some(day), Some(left)) = (world.rules.day(clock), world.rules.restarts_after(clock)) else { return };
        let hunting = if self.status.doing == "hunting" { (now - since).clamp(0.0, 5.0) } else { 0.0 };
        let hunted = self.shared.people.borrow_mut().hunted_today(day, hunting);
        let nature = || self.behavior.temperaments.of(&self.shared.born, self.shared.temperament.as_deref());
        let nature = if self.naughty { nature() } else { self.temper.clone() };
        let naughty = nature.is_late_and_naughty(&self.shared.born, &temperament::Today { day, hunted, left });
        if naughty != self.naughty {
            self.naughty = naughty;
            self.temper = if naughty { nature.turned_naughty() } else { nature };
            self.notes.push(if naughty {
                format!("feels like trouble: it is late, and they have hunted for {:.0} hours", hunted / 3600.0).into()
            } else {
                "is their old self again".into()
            });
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
        let blows = self.reflexes.blows_of_players(world, now);
        let watching = self.sees_skulls(world, here, &blows, now);
        self.answer_place(now, out);
        let gives_way = !self.skulls.is_empty() || self.company.gives_way(now, self.behavior.company.stay_away_minutes);
        if gives_way {
            self.pack.hands_off(out);
        }
        Nearby { island, beginner, blows, watching, gives_way }
    }

    fn remember_theft(&mut self, now: f64) {
        if let Some(thief) = self.pack.robbed_by.take() {
            self.shared.people.borrow_mut().stole(&thief, now);
            if !self.goes_along_with(&thief) {
                let patient = self.personality.patient;
                self.quarrels.wronged(&thief, quarrel::Wrong::Stole, patient, &mut self.rng, now);
            }
        }
    }

    fn update_needs(&mut self, world: &World, now: f64) -> (f64, f64) {
        let elapsed = self.last_tick.map_or(0.0, |t| (now - t).clamp(0.0, 5.0));
        self.last_tick = Some(now);
        let on_the_move = now - self.last_step < ON_THE_MOVE_SECONDS;
        let (hunt_share, hunt_pace) = self.hunt_share(world);
        self.needs.update(elapsed, on_the_move, &self.behavior.needs, &self.personality, hunt_pace);
        (hunt_share, hunt_pace)
    }

    fn live(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        let before = out.len();
        let Some(here) = world.pos else { return };
        let bots = Rc::clone(&self.shared.bots);
        let is_bot = move |name: &str| bots.borrow().contains(&name.to_lowercase());
        let Nearby { island, beginner, blows, watching, gives_way } =
            self.notice_players(world, here, &is_bot, now, out);
        self.pack.set_vocation(self.shared.vocation(world));
        // Whether it is on its way somewhere: a new plan has yet to set out.
        let walking = *self.mover.state() == crate::mover::MoveState::Moving;
        self.feels_the_hour(world, now);
        self.keep_the_peace(world, now, out);
        out.append(&mut self.outbox);
        self.shared.people.borrow_mut().here = world.pos;
        self.answer_complaints(now, out);
        self.remember_theft(now);
        self.see_to_gear(world, now, out);
        let (hunt_share, hunt_pace) = self.update_needs(world, now);

        let behavior = Rc::clone(&self.behavior);
        let goals = &behavior.goals;
        let careful_for = self.behavior.reflexes.flee.as_ref().map_or(0.0, |flee| flee.careful_minutes * 60.0);
        let careful = self.shared.seconds_since_death.is_some_and(|s| s + now < careful_for);
        let supplies::Stock { arrived, kit, mana, by_wand, keeps_mana } = self.take_stock(world, &behavior, now);
        let (with, hunter) = self.hunter(world, &behavior, kit, careful, hunt_share, now);
        // Going along with somebody, it has no plans of its own.
        let own_plans = self.company.with().is_none();
        if now >= self.next_evaluation || (own_plans && self.chooser.current.is_none()) {
            self.next_evaluation = now + EVALUATE_EVERY;
            // Where it could hunt is judged from home, and what it fears, from here.
            // Finding out means walking the ways there in thought: now and then is enough.
            // A follower uses support only when judging the leader's ground below.
            let bonus = hunter.supported_level() > hunter.level;
            let strength = (hunter.max_health, hunter.bare_handed, hunter.level, hunter.party, hunter.daring, bonus);
            let grown = strength != self.can_hunt_at_health;
            if let Some(here) = world.pos.filter(|_| now >= self.can_hunt_known_until || grown) {
                self.can_hunt_at_health = strength;
                // Standing somewhere the map does not know as land (pushed onto
                // something odd, or just arrived), there is no telling: ask again soon.
                let home = self.shared.knowledge.home(here);
                let hurts = |name: &str| !self.reflexes.dull.does_nothing_to(world, name, now);
                self.can_hunt = home.is_some_and(|home| hunting::any(&self.shared.knowledge, home, &hunter, hurts));
                let mut fears = hunting::fears(&self.shared.knowledge, here, &hunter);
                self.crowded.retain(|(_, until)| now < *until);
                self.can_hunt_known_until = now + if home.is_some() { CAN_HUNT_HOLDS_SECONDS } else { 3.0 };
                for &(place, until) in &self.crowded {
                    fears.push((place, CROWDED_REACH));
                    self.can_hunt_known_until = self.can_hunt_known_until.min(until);
                }
                self.mover.fear(fears);
            }
            // With bare hands a bot holds its own only where it would go hunting
            // that way; anywhere wilder it is as good as unarmed.
            self.out_of_its_depth = hunter.bare_handed
                && world
                    .pos
                    .is_some_and(|here| hunting::feared(&hunting::fears(&self.shared.knowledge, here, &hunter), here));
            let (settled, stuck) = if now - arrived < SETTLE_IN_SECONDS {
                (Vec::new(), Vec::new())
            } else {
                let (knowledge, defs) = (&self.shared.knowledge, &self.behavior);
                shopping::pressing(world, knowledge, &self.pack, &defs.pack, &defs.reflexes, now)
            };
            // With no money on it for what it lacks, there may be some in the bank:
            // a bot that does not know goes and asks.
            let (knowledge, savings) = (&self.shared.knowledge, self.behavior.pack.savings.is_some());
            let bank = world.pos.is_some_and(|here| banking::bank(knowledge, &self.pack.shops, here).is_some());
            let ask_the_bank = !stuck.is_empty() && savings && bank && self.pack.shops.balance().is_none();
            let needy_before = self.needy;
            self.needy = !settled.is_empty() || ask_the_bank;
            // Reasons for a walk to the shops or the bank, if there are any.
            let settled_in = now - arrived >= SETTLE_IN_SECONDS;
            let (knowledge, defs) = (&self.shared.knowledge, &self.behavior);
            // A visit under way is finished, deal and goodbye, though the reason
            // for it went with the deal: nobody walks off in the middle of one.
            let at_a_counter = self.at_a_counter;
            self.needy |= at_a_counter && needy_before;
            let errand = if settled_in {
                shopping::first_errand(world, knowledge, &self.pack, &defs.pack, &defs.reflexes, now)
            } else {
                None
            };
            let deposit = settled_in && bank && banking::surplus(&self.pack, world, defs.pack.savings) > 0;
            self.errand = (at_a_counter && self.errand) || errand.is_some();
            let ask = settled_in
                && savings
                && bank
                && self.trip.is_none()
                && self.pack.shops.check_savings(knowledge, world.stats.level);
            self.savings = (at_a_counter && self.savings) || deposit || ask;
            if settled_in {
                // Buying alone would only make it heavier.
                let sells = errand == Some(shopping::Errand::Sell);
                let can = (deposit && self.chooser.ready_for(goals, pieces::Input::Savings, now))
                    || (sells && self.chooser.ready_for(goals, pieces::Input::Errand, now));
                if self.unload && !can && !at_a_counter {
                    self.unload = false;
                    self.unload_again_at = now + UNLOAD_PAUSE_SECONDS;
                } else if !self.unload && can && now >= self.unload_again_at && !self.pack.is_taking() {
                    let heavy = defs.pack.loot.as_ref().is_some_and(|loot| !loot.has_room(world));
                    self.unload = heavy || self.pack.bag_full(world);
                }
            }
            // Food presses only where nothing mends without it: the rules say.
            self.wont_mend = stuck.contains(&shopping::Errand::Food);
            self.status.kit = match (kit.missing(), stuck.is_empty()) {
                (missing, _) if missing.is_empty() => missing,
                (missing, true) => missing,
                (missing, false) => format!("{missing} (and no money to put it right)"),
            };
            if settled_in {
                self.think_of_travelling(world, &hunter, now);
            }
            let before = self.chooser.current;
            // Nobody goes hunting with a bow and nothing to shoot, or with a wand and no
            // mana. Whoever runs out of it on a hunt finds that out there, and the way home
            // still belongs to the hunt.
            // Nor does anybody set out with a wand and only some of its mana, however it came
            // to that: after a flight it is rarely down to its last.
            let hunts = |goal: usize| goals[goal].satisfies.iter().any(|(need, _)| *need == needs::Need::Hunt);
            let sets_out = !before.is_some_and(hunts);
            let (knowledge, defs) = (&self.shared.knowledge, &self.behavior);
            // With nothing to eat and no money for it, the hunt is what feeds it.
            self.gathers_mana = by_wand
                && mana < MANA_BACK
                && shopping::mends(world, knowledge, &self.pack, &defs.pack, &defs.reflexes, now);
            let ran_out = kit.armed == pack::Armed::Empty || self.spent || (sets_out && self.gathers_mana);
            let may_hunt = self.trip_over || (self.can_hunt && !self.unload && (!ran_out || self.plan_fights));
            let mut needs = self.needs.clone();
            needs.set(needs::Need::Hunt, needs.get(needs::Need::Hunt) * hunt_share);
            let mind = Mind {
                world,
                personality: &self.personality,
                needs: &needs,
                now,
                can_hunt: may_hunt && !self.bare,
                needy: self.needy,
                wont_mend: self.wont_mend,
                errand: self.errand,
                savings: self.savings,
                journey: self.journey.is_some(),
                night: self.night().is_some_and(|night| night.left((self.clock)()).is_some()),
            };
            let chosen = if own_plans { self.chooser.evaluate(goals, &mind, &mut self.rng) } else { None };
            if let Some(chosen) = chosen {
                let goal = chosen.map(|i| goals[i].name.as_str());
                self.notes.push(Story::plan(goal, &self.chooser.reason));
                if let Some(old) = before {
                    self.status.changes_of_mind += 1;
                    self.finds.forget_the_job();
                    self.plans[old].reset(&mut self.mover, &mut self.voice);
                    // With nothing left to heal with it goes to safety first, whatever comes next.
                    let hunted = hunts(old);
                    let safe = world.pos.is_some_and(|here| self.shared.knowledge.is_safe(here));
                    if self.bare && hunted && !safe {
                        self.gets_out = Some(now);
                    }
                    // The hunting trip, if there was one, is off.
                    (self.trip, self.trip_over) = (None, false);
                    if std::mem::take(&mut self.plan_fights) {
                        self.reflexes.stand_down(&mut self.mover, out);
                        self.pack.leave_the_bodies(out);
                    }
                }
            }
            // Where it hunts, with everybody who came along, for the others who look for a
            // ground. Whoever goes along with a leader is counted there.
            let (owner, hunts) = (self.shared.owner, self.trip.filter(|_| !self.trip_over));
            let heads = {
                let bands = self.shared.bands.borrow();
                bands.goes_with(owner).is_none().then(|| bands.heads(owner))
            };
            match hunts.and_then(|i| self.shared.knowledge.grounds.get(i)).zip(heads) {
                Some((ground, heads)) => {
                    self.shared.claims.borrow_mut().hunts_at(ground.center, owner, heads, pieces::CLAIM_HOLD);
                }
                None => self.shared.claims.borrow_mut().hunts_no_more(owner),
            }
            // A spot belongs to the bot while it walks there and while it stands on it;
            // a hunting ground, for the whole trip.
            let held = self.shared.claims.borrow().held_by(self.shared.owner);
            if let Some(spot) = held {
                let ground = self.trip.and_then(|i| self.shared.knowledge.grounds.get(i)).map(|g| g.center);
                // A few steps away for something on the floor, it still has its spot.
                let fetching = self.finds.home() == Some(spot);
                if self.mover.goal() == Some(spot) || world.pos == Some(spot) || ground == Some(spot) || fetching {
                    self.shared.claims.borrow_mut().claim(spot, self.shared.owner, pieces::CLAIM_HOLD);
                } else {
                    self.shared.claims.borrow_mut().release(self.shared.owner);
                }
            }
            self.status.scores = self.chooser.last.clone();
            self.status.reason = self.chooser.reason.clone();
            self.status.goal = self.chooser.current.map(|i| goals[i].name.clone());
            self.status.needs = needs::Need::ALL.iter().map(|n| (n.name().to_string(), needs.get(*n))).collect();
            self.status.people = self.shared.people.borrow().summary();
        }
        self.status.activity.clear();
        let ground = self.trip.and_then(|i| self.shared.knowledge.grounds.get(i));
        if self.status.ground.is_empty() != ground.is_none() || self.ground_shown != self.trip {
            self.ground_shown = self.trip;
            self.status.ground =
                ground.map_or(Vec::new(), |g| g.monsters.iter().map(|(name, _)| name.clone()).collect());
        }
        // What lies about is noted whatever the bot is doing: a thing dropped
        // while it fought is still known to have been dropped by somebody.
        let steals_from_real = self.behavior.temperaments.steal_from_real_players && !gives_way;
        if let Some(loot) = &self.behavior.pack.loot {
            let eyes = finds::Eyes { world, knowledge: &self.shared.knowledge, loot, is_bot: &is_bot };
            self.finds.watch(&eyes, &self.pack, &mut self.rng, now);
            let players_too = steals_from_real;
            let (knowledge, is_bot) = (&*self.shared.knowledge, &is_bot);
            let curious = bodies::curiosity(self.personality.greedy);
            let eyes = bodies::Eyes { world, knowledge, is_bot, curious, players_too };
            let given_up = self.pack.minds_whose_it_is(&eyes, &mut self.rng, now, out);
            if given_up.is_some_and(|at| self.mover.goal() == Some(at)) {
                self.mover.stop();
            }
        }
        // Balanced, and standing its ground: the bot does its own walking in a fight.
        if !std::mem::replace(&mut self.fight_modes_sent, true) {
            out.push(Deed::FightModes { fight: Stance::Balanced, chase: false, secure: true });
        }
        // A reflex takes the body away from whatever plan is running. The plan
        // starts over when the alarm has passed.
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        // Players who struck at the bot: remembered, and fought by those who are
        // that way, if such a player may be fought at all.
        let people = Rc::clone(&self.shared.people);
        let mut people = people.borrow_mut();
        for (id, last) in &blows {
            if let Some(attacker) = world.creatures.get(id) {
                people.hurt(&attacker.name, *last);
            }
        }
        let brave = self.personality.brave;
        let bare = self.bare;
        let careful = careful || bare || watching;
        // A wand does nothing at all without mana: no standing off with it then.
        // Unless running gets it nowhere: to fight its way out a few shots are better than none.
        let still = self.dry && !self.reflexes.gets_nowhere(now);
        self.dry = self.spent && mana < if still { MANA_SPENT } else { MANA_OUT };
        let dry = self.dry;
        let harmless = kit.armed == pack::Armed::Empty || (hunter.bare_handed && self.out_of_its_depth) || dry;
        let defs = &behavior.reflexes;
        let monsters = self.reflexes.monsters_attacking(defs, world, now).len();
        let at_it = blows.len() + monsters;
        let reaction = self.reflexes.pace.seconds(pace::trouble(reflexes::health_share(world), at_it));
        // A player at it: sized up, and then warned, left, run from or fought.
        let magic = by_wand || with == Some(ot_game::rules::FightsWith::Wand);
        let supplies = if world.visible_creatures().any(|c| c.kind == CreatureKind::Player && c.id != world.player_id) {
            self.reflexes.supplies(defs, &around, &self.pack, magic.then_some(mana), now)
        } else {
            duel::Supplies::default()
        };
        let vocation = self.pack.vocation();
        let heals = mana > MANA_OUT || !self.reflexes.out_of_potions(defs, world, vocation, self.pack.at_hand(world));
        let eye = duel::Eye {
            world,
            knowledge: &self.shared.knowledge,
            attackers: &blows,
            monsters: monsters as u32,
            armed: !harmless,
            heals,
            supplies,
            reflexes: &self.reflexes,
            brave,
            patient: self.personality.patient,
            reaction,
            fleeing: self.fleeing,
            temper: &self.temper,
            lines: &self.behavior.temperaments.lines,
        };
        // A blow at the bot is enough for its own defence.
        let may_defend = self.behavior.temperaments.real_players != RealPlayers::Off;
        let online = Rc::clone(&self.shared.online);
        let may_fight = |name: &str| may_defend || online.borrow().contains(&name.to_lowercase());
        let advice = self.duels.tick(&eye, may_fight, &mut people, (&mut self.voice, out), &mut self.rng, now);
        let duel::Advice { fights, stopped, runs, away, stays } = advice;
        // What it is fighting, and who was at that before it.
        let monster = |c: &&crate::world::Creature| c.kind == CreatureKind::Monster;
        let target = self.reflexes.target().and_then(|id| world.creatures.get(&id)).filter(monster);
        let beside = || {
            let near = |c: &&crate::world::Creature| {
                let at = target.map_or(c.pos, |target| target.pos);
                c.kind == CreatureKind::Player && c.id != world.player_id && c.pos.z == at.z && c.pos.distance(at) <= 1
            };
            world.visible_creatures().filter(near).map(|c| c.name.clone()).collect()
        };
        self.quarrels.is_at(target.map(|c| (c.id, c.name.as_str())), beside, now);
        let odds_with = |name: &str| company::by_name(world, name).map(|foe| duel::odds(&eye, foe, &people));
        for name in self.quarrels.thinks_again(odds_with, now) {
            people.tell_for_good(format!("leaves {name} in peace after all: no chance against them"), now);
        }
        // Whether it may begin a fight with anybody just now.
        let begins = {
            let rested = people.seconds_since_pick(now).is_none_or(|since| since > tree::PICK_A_FIGHT_AGAIN_SECONDS);
            // Not while the server has it marked for the last one: that way lies the red skull.
            // Nor does it pick a fight after a request to leave, whatever the answer.
            let too_late = quarrel::is_too_late(world.rules, (self.clock)());
            rested && !gives_way && !tree::is_marked(world) && !too_late
        };
        let easy: Vec<u32> = if self.temper.attacks && begins {
            let players = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player);
            let others = players.filter(|c| c.id != world.player_id);
            others.filter(|c| quarrel::looks_easy(&duel::odds(&eye, c, &people), brave)).map(|c| c.id).collect()
        } else {
            Vec::new()
        };
        let marked = tree::is_marked(world) || world.conditions.has(ot_game::Condition::ProtectionZoneBlock);
        let marked = marked && self.temper.attacks;
        let hides = self.prowl.hides(marked, &self.temper, &mut people, &mut self.rng, now);
        // Somebody goes on taking what is its own: words first, and then it depends.
        for name in self.quarrels.open() {
            // One that attacks for the sake of it goes only for those it can beat easily.
            let foe = company::by_name(world, &name);
            let winnable = !self.temper.attacks || foe.is_some_and(|foe| easy.contains(&foe.id));
            let mood = quarrel::Mood {
                temper: &self.temper,
                brave,
                patient: self.personality.patient,
                odds: foe.map(|foe| duel::odds(&eye, foe, &people)),
                may_fight: begins && winnable && self.may_fight(&name),
            };
            let (lines, voice) = (&self.behavior.temperaments.quarrel_lines, &mut self.voice);
            self.quarrels.answer(&name, &mood, lines, &mut people, voice, &mut self.rng, now);
        }
        let request = self.duels.needs_help().and_then(|(id, runs)| {
            let (_, last) = blows.iter().find(|(who, _)| *who == id)?;
            let foe = world.creatures.get(&id)?;
            let odds = duel::odds(&eye, foe, &people);
            let calls = self.reflexes.went_on(id)
                && now - last <= duel::LET_GO_SECONDS
                && may_fight(&foe.name)
                && !people.picked_on(&foe.name, now)
                && !people.helped_against(&foe.name, *last)
                && !self.shared.on_island(world)
                && !tree::keeps_away_but_for(self.left_because_of(&foe.name, now), &around, here);
            calls.then_some((foe, odds, *last, runs))
        });
        if let Some(id) = stopped {
            self.reflexes.they_stopped(id);
        }
        let busy = world.dead
            || runs
            || stays
            || !blows.is_empty()
            || harmless
            || kit.armed != pack::Armed::Ready
            || self.rescuer.whom().is_some();
        // Monsters come first, for whoever helps as for whoever is struck.
        let held_up = monsters > 0 || self.reflexes.target().is_some_and(|id| self.reflexes.helping != Some(id));
        let help = self.friends(world, &mut people, request, busy, now, out).filter(|_| !held_up);
        let helping = match help {
            Some(reflexes::Urge::Fight { id }) => Some(id),
            _ => None,
        };
        if self.reflexes.helping.is_some() && self.reflexes.helping != helping {
            self.reflexes.stand_down(&mut self.mover, out);
        }
        self.reflexes.helping = helping;
        let fights = fights.or(helping);
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        let vocation = self.shared.vocation(world);
        let leaving = self.making_room.is_some();
        let thirsty = (self.reflexes.target().is_some() || monsters > 0)
            && keeps_mana.is_some_and(|keeps| world.stats.mana < keeps)
            && self.reflexes.stands_a_round(defs, world, &self.shared.knowledge, now);
        let parched = (self.drained && self.wont_mend) || thirsty;
        // What it came for, or came along for with the one that leads them.
        let grounds = &self.shared.knowledge.grounds;
        let own = self.trip.filter(|_| !self.trip_over);
        self.shared.bands.borrow_mut().heads_for(self.shared.owner, own);
        let goes_with = self.shared.bands.borrow().goes_with(self.shared.owner);
        let (ground, party) = goes_with.unwrap_or((own, hunter.party));
        let ground = ground.and_then(|i| grounds.get(i));
        let going = hunting::Hunter { party, ..hunter };
        let ground = ground.filter(|ground| hunter.courage.is_some() && hunting::suits(ground, &going));
        let mut hunts = Cow::Borrowed(ground.map_or(&[][..], |ground| &ground.monsters));
        // On any errand it does not wait for the first blow of what stands in the only way.
        let mut closes = None;
        if help.is_none() && !self.fleeing && kit.armed == pack::Armed::Ready {
            let (knowledge, mover) = (&self.shared.knowledge, &self.mover);
            let eye = clearing::Eye { world, knowledge, mover, hunter: &going, now };
            let bands = self.shared.bands.borrow();
            let with = self.company.with();
            closes = self.clearing.tick(&eye, |name| {
                with.is_some_and(|with| with.eq_ignore_ascii_case(name)) || bands.hunts_beside(self.shared.owner, name)
            });
        } else {
            self.clearing.forget();
        }
        self.reflexes.clears(closes, defs, &mut self.mover, now, out);
        // And whatever else is at it that it is up to, on a hunt or not.
        let attacking = self.reflexes.monsters_attacking(defs, world, now);
        let names = attacking.iter().filter_map(|id| Some(&world.creatures.get(id)?.name));
        let up_to = |name: &&String| hunting::takes_on(&self.shared.knowledge, name, &going);
        let others: Vec<(String, u32)> = names.filter(up_to).map(|name| (name.clone(), 1)).collect();
        if !others.is_empty() {
            hunts.to_mut().extend(others);
        }
        let hunts = &hunts[..];
        // Home from a hunt or to a shop it still wants after a flight; to hunt it does not.
        let goes_on = self.chooser.current.is_some_and(|cur| {
            let hunts = goals[cur].satisfies.iter().any(|(need, _)| *need == needs::Need::Hunt);
            self.trip_over || (!hunts && self.plans[cur].leads_somewhere())
        });
        let about = (self.chooser.current, self.trip_over, harmless);
        if std::mem::replace(&mut self.about, about) != about {
            self.turned_at = now;
        }
        let me = reflexes::Me {
            carried: self.pack.carried(world),
            vocation,
            brave,
            careful,
            fights,
            harmless,
            on_its_way: walking || now - self.turned_at < SETS_OUT_SECONDS,
            in_company: !own_plans,
            runs,
            away,
            leaving,
            stays,
            parched,
            bare,
            hunts,
            // Without mana for a shot, and none to come, there is nobody it could fight.
            hunting: self.plan_fights && !(self.drained && self.wont_mend && mana < MANA_OUT),
        };
        // Healing needs no hands: it goes on beside whatever else is done. Only
        // one thing at a time waits for the server's answer, though: "Sorry, not
        // possible." must not be taken for the answer to something else.
        let asked_lately = now - self.pack.last_request() <= reflexes::ANSWER_SECONDS;
        let mut remedy = if asked_lately {
            self.reflexes.notices_wounds(defs, world, me, now);
            None
        } else {
            self.reflexes.heal(defs, &around, me, &mut self.rng, now, out)
        };
        // A plan that fights of its own accord sees to the monsters at it itself.
        // A player it has made up its mind to fight is not the plan's business.
        let monster = |id: &u32| world.creatures.get(id).is_none_or(|c| c.kind != CreatureKind::Player);
        let urge = match self.reflexes.urge(defs, &around, me, now).or(help) {
            Some(reflexes::Urge::Fight { id }) if (self.plan_fights || !own_plans) && monster(&id) => None,
            urge => urge,
        };
        let free = !asked_lately && !self.reflexes.remedy_pending(now);
        if free && remedy.is_none() && blows.is_empty() && fights.is_none() && !self.company.is_leaving() {
            let with = self.company.with();
            let ally = |r: &reflexes::Reflexes, c: &crate::world::Creature| {
                let bands = self.shared.bands.borrow();
                let together =
                    company::in_a_party(c.party_shield) || with.is_some_and(|n| n.eq_ignore_ascii_case(&c.name));
                together
                    && !(bands.two_mages(around.owner) && bands.hunts_beside(around.owner, &c.name))
                    && r.may_aid(&self.pack, &people, c, is_bot(&c.name), band::Aid::Spell, now)
            };
            remedy = self.reflexes.heal_friend(defs, &around, me, &self.pack, ally, &mut self.rng, now, out);
        }
        if free && remedy.is_none() {
            // Never in a fight the bot started itself, nor at a friend, who hardly meant it.
            let lawful =
                |name: &str| !people.picked_on(name, now) && !people.tie(name).good() && !self.hunts_beside(name);
            let fights = fights.filter(|&id| {
                urge == Some(reflexes::Urge::Fight { id }) && world.creatures.get(&id).is_some_and(|c| lawful(&c.name))
            });
            let attack = self.reflexes.strike(defs, &around, reflexes::Me { fights, ..me }, &mut self.rng, now, out);
            if let Some(what) = attack {
                if let Some(foe) = self.target(world).filter(|c| c.kind == CreatureKind::Player) {
                    let log = format!("answers {} with {what}", foe.name);
                    self.notes.push(Topic::Fight.story(format!("fights back with {what}")).in_log(log));
                }
            }
        }
        if let Some(remedy) = remedy {
            self.status.reflex = remedy;
            self.reflex_shown_until = now + 3.0;
        } else if now >= self.reflex_shown_until {
            self.status.reflex.clear();
        }
        // Nor does what the bot carries: the backpack stays open, and it eats.
        if !self.reflexes.remedy_pending(now) {
            self.pack.tick(world, now, &mut self.rng, out);
            if let Some(eat) = &self.behavior.pack.eat {
                if let Some(meal) = self.pack.eat(eat, world, &self.shared.knowledge, &mut self.rng, now, out) {
                    self.status.reflex = meal;
                    self.reflex_shown_until = now + 3.0;
                }
            }
        }
        // What waits outside goes away sooner when nobody is there.
        if self.reflexes.besieged(now)
            && self.break_for.is_none()
            && !tree::held_by_a_fight(world, &self.shared.knowledge)
        {
            self.notes.push("logs off until what waits outside has gone".into());
            self.break_for = Some(self.rng.range(BESIEGED_SECONDS.0, BESIEGED_SECONDS.1));
        }
        if urge.is_some() != self.alarmed {
            self.alarmed = urge.is_some();
            if let Some(cur) = self.chooser.current {
                self.plans[cur].reset(&mut self.mover, &mut self.voice);
            }
            if !self.alarmed {
                self.reflexes.stand_down(&mut self.mover, out);
            }
        }
        let fleeing = matches!(urge, Some(reflexes::Urge::Flee { .. }));
        let sets_out = fleeing && !self.fleeing;
        if sets_out {
            // Wherever it was going, it is not going there now.
            self.mover.stop();
            self.finds.forget_the_job();
            let share = reflexes::health_share(world);
            let health = (share * 100.0).round();
            let unarmed = match (self.out_of_its_depth, kit.armed) {
                (true, pack::Armed::Ready) => ", with little left to fight with",
                (true, _) => ", with nothing to fight with",
                (false, _) => "",
            };
            // The next hunt goes somewhere else, if there is such a place.
            let until = back_at(now, &self.personality);
            let ground = self.trip.and_then(|i| self.shared.knowledge.grounds.get(i)).map(|ground| ground.center);
            self.ran_from.retain(|(_, until)| now < *until);
            self.ran_from.extend(world.pos.into_iter().chain(ground).map(|place| (place, until)));
            // Even in good health it may be a blow or two from death.
            let enough = self.reflexes.has_had_enough();
            if self.reflexes.runs_for_life && blows.is_empty() && !runs {
                if let Some(center) = self.ground_at(here) {
                    let at = crate::wardrobe::today();
                    people.hunted_at(center, |h| (h.ran_level, h.ran_at) = (world.stats.level, at));
                }
            }
            let danger = self.reflexes.pressed || share < IN_TROUBLE_SHARE;
            if enough || (!attacking.is_empty() && danger) {
                let seconds = if enough { CROWDED_SECONDS } else { AFTER_A_FLIGHT_SECONDS };
                self.crowded.extend(world.pos.map(|here| (here, now + seconds)));
                self.can_hunt_known_until = now;
                self.next_evaluation = now;
            }
            if enough {
                self.notes.push(
                    Topic::Fight.story(format!("walks away at {health:.0}% of their health: the monsters keep coming")),
                );
            } else {
                let foes = self.reflexes.after_it(defs, world, now);
                let from = if foes.is_empty() { String::new() } else { format!(", from {foes}") };
                self.notes
                    .push(Topic::Fight.story(format!("runs for it at {health:.0}% of their health{unarmed}{from}")));
            }
            let again = |(goal, at): (usize, f64)| Some(goal) == self.chooser.current && now - at < RAN_BEFORE_SECONDS;
            self.keeps_its_plan = goes_on && !self.ran_on.is_some_and(again);
            self.ran_on = self.chooser.current.map(|goal| (goal, now));
            self.pack.leave_the_bodies(out);
            // Whoever it meant to make room for has got it, whatever becomes of its plan.
            self.quarrels.has_left(&mut self.rng, now);
            self.plan_fights = false;
        }
        // A hunt is over when the bot has to run, not put off, and so is standing about. The
        // way home or to a shop starts over when it has got away, unless a player is at it too
        // or it is asked to leave, be it only while it runs.
        if sets_out || self.keeps_its_plan {
            self.keeps_its_plan &= fleeing && blows.is_empty() && !runs && !leaving;
            if fleeing && !self.keeps_its_plan {
                self.status.flights += u32::from(self.chooser.current.is_some());
                self.chooser.finished(goals, true, now);
                (self.trip, self.trip_over) = (None, false);
            }
        }
        self.fleeing = fleeing;
        if fleeing {
            self.fled_at = Some(now);
            // With nothing left to heal with, getting rid of them is not enough.
            if self.bare {
                self.gets_out = Some(now);
            }
        } else if world.pos.is_some_and(|here| self.shared.knowledge.is_safe(here)) {
            // It got away: whatever goes wrong later has nothing to do with that.
            (self.fled_at, self.gets_out) = (None, None);
            if std::mem::take(&mut self.walks_out) {
                self.mover.stop();
            }
        }
        self.mover.keep_in(self.to_shelter || matches!(urge, Some(reflexes::Urge::Stay)));
        // With nobody at it, no player either, and nobody it is after, it has the time to make way.
        let at_ease = self.reflexes.target().is_none() && self.reflexes.players_attacking(world, now).is_empty();
        if urge.is_none() && at_ease {
            self.mover.may_step_aside();
        }
        self.notes.extend(self.mover.stepped_aside().map(Story::from));
        if let Some(urge) = urge {
            close_a_stray_shop(world, &mut self.shop_closed_at, now, out);
            let doing = self.reflexes.act(&urge, &around, &mut self.mover, now, out);
            self.status.activity = doing.unwrap_or_default();
            // On the way somewhere, too, a body within reach is seen to between blows.
            if let (reflexes::Urge::Fight { .. }, Some(loot)) = (&urge, &self.behavior.pack.loot) {
                if reflexes::health_share(world) >= HEALTH_TO_LOOT {
                    let (knowledge, hold) = (&self.shared.knowledge, self.reflexes.remedy_pending(now));
                    self.pack.watch_on_the_way(world, knowledge, self.reflexes.target(), now);
                    self.pack.loot_in_reach(loot, world, knowledge, &mut self.mover, &mut self.rng, hold, now, out);
                }
            }
            // A fight or a flight: time out in the field either way.
            self.status.doing = "hunting".into();
            self.mover.tick(world, now, &mut self.rng, out);
            self.voice.tick(now, out);
            return;
        }
        if self.help_a_friend(
            &hunter,
            harmless || kit.armed != pack::Armed::Ready,
            own_plans,
            &mut people,
            world,
            now,
            out,
        ) || self.give_and_take(own_plans, asked_lately, &mut people, world, now, out)
        {
            self.mover.tick(world, now, &mut self.rng, out);
            self.voice.tick(now, out);
            return;
        }
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        let defs = &self.behavior.reflexes;
        // The fight is over: what fell right here is seen to before going on. A plan
        // that hunts does so by itself, and goes further for it.
        if let (Some(loot), false) = (&self.behavior.pack.loot, self.plan_fights || !own_plans) {
            let (knowledge, hold) = (&self.shared.knowledge, self.reflexes.remedy_pending(now));
            // What it was fighting has just fallen, and nothing else is at it.
            self.pack.watch_on_the_way(world, knowledge, None, now);
            if self.pack.loot_in_reach(loot, world, knowledge, &mut self.mover, &mut self.rng, hold, now, out) {
                self.status.activity = "looting".into();
                self.status.doing = "hunting".into();
                self.voice.tick(now, out);
                return;
            }
        }
        let (mut at_a_shop, mut at_the_bank) = (false, false);
        let attack_real = self.behavior.temperaments.real_players == RealPlayers::Full;
        let online = Rc::clone(&self.shared.online);
        let fair_game = move |name: &str| attack_real || online.borrow().contains(&name.to_lowercase());
        let hands_off = gives_way || people.keeps_hands_off(now);
        // Somebody asked it along: that comes before any plan of its own.
        let at_me = self.reflexes.monsters_attacking(defs, world, now);
        if let Some(cur) = self.chooser.current.filter(|_| self.company.begins(now) && !self.at_a_counter) {
            // Before the yes is said: a plan let go of takes back its own lines.
            self.plans[cur].reset(&mut self.mover, &mut self.voice);
        }
        // What has just fallen, before it is decided whether there is anything left to take.
        let follows = self.shared.bands.borrow().follows(self.shared.owner);
        if self.behavior.pack.loot.is_some() && follows {
            let target = self.reflexes.target().filter(|id| !self.company.is_theirs(*id));
            self.pack.watch(world, &self.shared.knowledge, target, now);
        }
        let leaves = self.company.is_leaving();
        let company = {
            let bots = self.shared.bots.borrow();
            let scene = company::Scene {
                around,
                defs: &self.behavior.company,
                bots: &bots,
                bands: &self.shared.bands,
                social: self.personality.social,
                patient: self.personality.patient,
                lazy: self.personality.lazy,
                busy: self.at_a_counter,
                spent: self.spent
                    || self.bare
                    || (follows && self.unload)
                    || kit.armed == pack::Armed::Empty
                    || hunt_share == 0.0,
                harmless,
                must_leave: self.making_room.is_some(),
                ground: None,
                brave,
                at_me: &at_me,
                bodies_left: self.pack.has_bodies(),
                potions: defs.heal.as_ref().map_or(&[], |heal| heal.potions.as_slice()),
                now,
            };
            let (voice, mover, reflexes) = (&mut self.voice, &mut self.mover, &mut self.reflexes);
            self.company.tick(&scene, &mut people, voice, reflexes, mover, &self.pack, &mut self.rng, out)
        };
        if leaves && self.company.with().is_none() {
            // Its time is up: whatever still lies here stays here.
            self.pack.leave_the_bodies(out);
        }
        let company = match &self.behavior.pack.loot {
            // Between fights, and between blows, its share of the bodies.
            Some(loot) if company.is_some() && self.shared.bands.borrow().follows(self.shared.owner) => {
                let (knowledge, target) = (&self.shared.knowledge, self.reflexes.target());
                let hold = self.reflexes.remedy_pending(now);
                self.pack.watch(world, knowledge, target.filter(|id| !self.company.is_theirs(*id)), now);
                let (mover, rng) = (&mut self.mover, &mut self.rng);
                let beside = self.company.with().and_then(|name| company::by_name(world, name));
                let together = beside.is_some_and(|c| c.pos.z == here.z && c.pos.distance(here) <= band::BEHIND_TILES);
                if target.is_some() || !at_me.is_empty() || !together {
                    self.pack.loot_in_reach(loot, world, knowledge, mover, rng, hold, now, out);
                    company
                } else if self.pack.loot(loot, world, knowledge, mover, rng, hold, now, out) {
                    Some("with the others: looting".to_string())
                } else {
                    company
                }
            }
            _ => company,
        };
        let in_company = company.is_some();
        // With somebody else it goes where they go; alone again, it still wants to get out.
        if in_company {
            let safe = world.pos.is_some_and(|here| self.shared.knowledge.is_safe(here));
            self.gets_out = self.gets_out.filter(|_| !safe).map(|_| now);
        }
        let way_out = self.gets_out.filter(|_| !in_company && !self.to_shelter);
        let way_out = way_out.map(|since| tree::way_out(&around, &mut self.mover, since, now));
        match way_out {
            Some(tree::WayOut::Over) => self.gets_out = None,
            Some(tree::WayOut::To(shelter)) => {
                // Whatever plan was tried meanwhile gives way to that walk, and to what
                // is at it on the way.
                self.finds.forget_the_job();
                if std::mem::take(&mut self.plan_fights) {
                    self.reflexes.disengage(out);
                }
                if let Some(cur) = self.chooser.current {
                    self.plans[cur].reset(&mut self.mover, &mut self.voice);
                }
                self.mover.go(shelter, 0, now);
            }
            Some(tree::WayOut::Walks | tree::WayOut::Shut) | None => {}
        }
        let gets_out = matches!(way_out, Some(tree::WayOut::Walks | tree::WayOut::To(_)));
        // Nor does it walk on there by the side, whatever it does next.
        let walked = std::mem::replace(&mut self.walks_out, gets_out);
        if walked && matches!(way_out, Some(tree::WayOut::Over | tree::WayOut::Shut)) {
            self.mover.stop();
        }
        if let Some(doing) = company {
            if self.chooser.current.is_some() {
                // Whatever it was about is dropped for them.
                self.finds.forget_the_job();
                self.pack.leave_the_bodies(out);
                self.chooser.finished(goals, false, now);
                (self.trip, self.trip_over, self.plan_fights) = (None, false, false);
            }
            self.status.goal = Some("company".into());
            self.status.reason.clear();
            self.status.activity = doing;
        } else if gets_out {
            self.status.activity = "getting out of here".into();
        } else if let Some(cur) = self.chooser.current.filter(|_| !self.to_shelter) {
            let night = self.night();
            let mut ctx = Ctx {
                now,
                world,
                rng: &mut self.rng,
                mover: &mut self.mover,
                voice: &mut self.voice,
                knowledge: &self.shared.knowledge,
                claims: &self.shared.claims,
                bands: &self.shared.bands,
                company: &self.behavior.company,
                waiting_for_band: self.looking_back.waiting(),
                owner: self.shared.owner,
                out,
                trail: vec![goals[cur].name.clone()],
                activity: String::new(),
                acted: false,
                ran_from: &mut self.ran_from,
                reflexes: &mut self.reflexes,
                quarrels: &mut self.quarrels,
                beginner,
                begins,
                easy: &easy,
                prowl: &mut self.prowl,
                hides,
                rescuer: &mut self.rescuer,
                bare,
                reflex_defs: &self.behavior.reflexes,
                pack: &mut self.pack,
                pack_defs: &self.behavior.pack,
                hunter,
                hunt_memory: self.behavior.hunt_memory.filter(|_| !island),
                trip: &mut self.trip,
                trip_over: &mut self.trip_over,
                hunt_pace,
                hunted: &mut self.hunted,
                daring: &mut self.daring,
                journey: &mut self.journey,
                fights: false,
                shopping: false,
                temper: &self.temper,
                people: &mut people,
                fair_game: &fair_game,
                banking: false,
                finds: &mut self.finds,
                is_bot: &is_bot,
                hands_off,
                steals_from_real,
                personality: &self.personality,
                stretch: 1.0,
                break_for: &mut self.break_for,
                night,
                clock: (self.clock)(),
            };
            self.at_its_plan = true;
            let status = self.plans[cur].tick(&mut ctx);
            let activity = std::mem::take(&mut ctx.activity);
            let fights = ctx.fights && status == Status::Running;
            at_a_shop = ctx.shopping && status == Status::Running;
            at_the_bank = ctx.banking && status == Status::Running;
            // The fighting step is over: let go of whatever it was fighting.
            if std::mem::replace(&mut self.plan_fights, fights) && !fights {
                self.reflexes.disengage(out);
                self.pack.leave_the_bodies(out);
            }
            match status {
                Status::Running => {
                    self.was_at.clone_from(&activity);
                    self.status.activity = activity;
                }
                done => {
                    (self.trip, self.trip_over) = (None, false);
                    // For the log: what it was at when the plan came to nothing.
                    if let Status::Failure(reason) = done {
                        let (goal, step) = (&goals[cur].name, &self.was_at);
                        let (walk, failure) = match reason {
                            Reason::Walk(why) => (self.mover.trouble(), Some(why.words())),
                            _ => (None, None),
                        };
                        self.notes.push(Story::gives_up(goal, step, walk, failure));
                        people.facts.push(Fact::GaveUp(goal.clone(), reason));
                        let just_fled = self.fled_at.is_some_and(|at| now - at < AFTER_A_FLIGHT_SECONDS);
                        if just_fled && !world.pos.is_some_and(|here| self.shared.knowledge.is_safe(here)) {
                            self.mover.stop();
                            self.gets_out.get_or_insert(now);
                        }
                    }
                    // A plan whose steps were all skipped has seen to nothing.
                    // And after a hunt that was cut short it still wants to hunt.
                    let hunted = std::mem::replace(&mut self.hunted, 1.0);
                    if done == Status::Success {
                        for (need, amount) in &goals[cur].satisfies {
                            let share = if *need == needs::Need::Hunt { hunted } else { 1.0 };
                            self.needs.ease(*need, amount * share);
                        }
                    }
                    self.chooser.finished(goals, matches!(done, Status::Failure(_)), now);
                    self.finds.forget_the_job();
                    self.status.plans_done += u32::from(done == Status::Success);
                }
            }
        } else if std::mem::take(&mut self.plan_fights) {
            // The plan that fought is gone, by a reload, and no other has taken over.
            self.reflexes.disengage(out);
            self.pack.leave_the_bodies(out);
        }
        drop(people);
        self.lead(world, now);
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
        let bots = Rc::clone(&self.shared.bots);
        let bots = bots.borrow();
        let can_answer = self.can_answer(world)
            && at_it == 0
            && !out[before..].iter().any(|d| matches!(d, Deed::Say(_) | Deed::Logout | Deed::Attack(_)));
        let can_chat = can_answer && self.can_chat(world);
        let news = if can_chat { self.shared.people.borrow_mut().take_news(now) } else { None };
        let about_me = self.behavior.talk.is_some().then(|| {
            let mut facts = self.facts(world);
            if can_answer && self.talker.channel_answer_due(now) {
                self.add_hunt_facts(&mut facts, world, now);
            }
            (facts, self.stands_about(world, now))
        });
        let stand_until = {
            let people = self.shared.people.borrow();
            let tie = |name: &str| people.tie(name);
            let clock = (self.clock)() as u64;
            let met = |name: &str, named| talk::said_hello(&self.shared.partners, world, &bots, (name, named), clock);
            let scene =
                reactions::Scene { world, personality: &self.personality, bots: &bots, tie: &tie, met: &met, now };
            let greets = self.reactions.tick(&self.behavior.reactions, &scene, &mut self.voice, &mut self.rng, out);
            let talks = self.behavior.talk.as_ref().zip(about_me.as_ref()).and_then(|(defs, (facts, still))| {
                let (social, people) = (self.personality.social, &*people);
                let scene = talk::Scene {
                    world,
                    defs,
                    bots: &bots,
                    people,
                    partners: &self.shared.partners,
                    reactions: &self.behavior.reactions,
                    facts,
                    social,
                    still: *still,
                    can_chat,
                    now,
                    clock,
                };
                let pause = self.talker.tick(&scene, &mut self.voice, &mut self.rng);
                if can_answer {
                    self.talker.speak(&scene, news, &mut self.voice, &mut self.channel_rng);
                }
                pause
            });
            greets.into_iter().chain(talks).reduce(f64::max)
        };
        if let Some(until) = stand_until {
            self.mover.pause(until);
        }
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        let about = match (in_company, self.trip) {
            (true, _) => manners::About::Company,
            _ if self.at_a_counter => manners::About::Counter,
            (false, Some(_)) => manners::About::Hunt,
            (false, None) => manners::About::Town,
        };
        self.manners.tick(&around, &mut self.mover, self.last_step, about, now, &mut self.rng);
        // About to go, it does not step out of safety to make way for anybody.
        if self.break_for.is_some() {
            self.mover.keep_in(true);
        }
        self.mover.tick(world, now, &mut self.rng, out);
        self.looking_back.resume(&mut self.mover, now);
        self.voice.tick(now, out);
    }
}

impl Brain {
    /// The plan under way starts over later: something else needs the legs, which
    /// were on their way to `before` until now.
    fn put_the_plan_off(&mut self, before: Option<(Position, u32)>, now: f64) {
        let errand = self.mover.errand().filter(|errand| Some(*errand) != before);
        if let Some(cur) = self.chooser.current {
            self.plans[cur].reset(&mut self.mover, &mut self.voice);
        }
        self.finds.forget_the_job();
        // The plan has let go of its own walk; the new one goes on.
        if let Some((to, near)) = errand {
            self.mover.go(to, near, now);
        }
    }

    /// A friend in trouble nearby goes before whatever the bot was about, in town
    /// or on the way somewhere. (On a hunt the hunting step sees to that.)
    /// Returns whether it is helping one.
    #[allow(clippy::too_many_arguments)]
    fn help_a_friend(
        &mut self,
        hunter: &hunting::Hunter,
        harmless: bool,
        own_plans: bool,
        people: &mut temperament::People,
        world: &World,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> bool {
        if self.plan_fights {
            return false;
        }
        let helping = self.rescuer.whom().is_some();
        let health = if helping { HEALTH_TO_LOOT } else { HEALTH_TO_GO_ALONG };
        let able = own_plans
            && !harmless
            && !self.spent
            && !self.at_a_counter
            && self.making_room.is_none()
            && reflexes::health_share(world) >= health;
        let before = self.mover.errand();
        let heal_below = self.behavior.company.heal_below;
        let in_need = || hunting::somebody_is_hurt(world, self.personality.social, heal_below);
        let doing = if able && (helping || in_need()) {
            let behavior = Rc::clone(&self.behavior);
            let fears = self.mover.fears().to_vec();
            let in_vain = self.reflexes.all_in_vain(world, now);
            let eye = rescue::Eye {
                around: pieces::Surroundings {
                    world,
                    knowledge: &self.shared.knowledge,
                    claims: &self.shared.claims,
                    owner: self.shared.owner,
                },
                hunter,
                fears: &fears,
                given_up: &in_vain,
                strangers: None,
                social: self.personality.social,
                potions: behavior.reflexes.heal.as_ref().map_or(&[], |heal| heal.potions.as_slice()),
                pack: &self.pack,
                heal_below: behavior.company.heal_below,
                leaves_within: nature::goes_within_seconds(self.personality.lazy),
                now,
            };
            let is_bot = |name: &str| self.shared.bots.borrow().contains(&name.to_lowercase());
            self.rescuer.heal(&eye, people, &mut self.reflexes, &is_bot, out);
            self.rescuer.tick(&eye, people, &mut self.reflexes, &mut self.mover, &mut self.rng, out)
        } else {
            None
        };
        let Some(doing) = doing else {
            if helping {
                self.rescuer.forget();
                self.reflexes.stand_down(&mut self.mover, out);
            }
            return false;
        };
        if !helping {
            self.put_the_plan_off(before, now);
        }
        (self.status.activity, self.status.doing) = (doing, "hunting".into());
        true
    }

    /// What the bot could tell of itself.
    fn facts(&self, world: &World) -> talk::Facts {
        let cities = self.shared.knowledge.cities();
        let name = |city: usize| cities[city].name.clone();
        let city = world.pos.and_then(|at| self.shared.knowledge.city_index(at)).map(name);
        let today = (self.clock)() as u64;
        let people = self.shared.people.borrow();
        let sailed = people.voyages().last().filter(|v| today.saturating_sub(v.at) < 86_400 / 2);
        let sailed = sailed.filter(|v| self.shared.knowledge.beginners().is_none_or(|i| cities[i].name != v.from));
        talk::Facts {
            level: u32::from(world.stats.level),
            on_island: self.shared.on_island(world),
            vocation: Some(self.vocation(world).to_string()).filter(|v| !v.is_empty()),
            from: sailed.filter(|v| city.as_ref() == Some(&v.to)).map(|v| v.from.clone()),
            city,
            home: self.home_city().map(name),
            goal: self.chooser.current.map(|goal| self.behavior.goals[goal].name.clone()),
            ..talk::Facts::default()
        }
    }

    fn add_hunt_facts(&self, facts: &mut talk::Facts, world: &World, now: f64) {
        facts.hunt = self.hunt_to_tell(world, now);
        if !matches!(facts.hunt, Some((talk::Hunt::Hunting, _))) {
            let area = world.pos.and_then(|at| self.shared.knowledge.area(at));
            facts.nearby = area.or(facts.city.as_deref()).map(str::to_lowercase);
        }
        facts.find.clone_from(&self.shared.people.borrow().last_find);
    }

    /// In town with nothing under way: neither a trip nor a deal nor somebody to
    /// go along with.
    fn at_leisure(&self, own_plans: bool) -> bool {
        own_plans && self.trip.is_none() && !self.trip_over && !self.at_a_counter && self.making_room.is_none()
    }

    /// The same, and standing still.
    fn stands_about(&self, world: &World, now: f64) -> bool {
        let still = now - self.last_step > STANDING_SECONDS && *self.mover.state() != crate::mover::MoveState::Moving;
        let calm = !self.plan_fights && !self.alarmed && self.rescuer.whom().is_none();
        let wild = world.pos.is_none_or(|here| self.shared.knowledge.is_wild(here));
        self.at_leisure(self.company.with().is_none()) && still && calm && !wild
    }

    /// Presents among friends. Returns whether the bot is on its way to pick one up.
    fn give_and_take(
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
        let scene = gifts::Scene {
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

    /// Lets the other bots know how things stand, so that they can ask it along.
    fn tell_the_others(&mut self, world: &World, kit: &pack::Kit, wants_hunts: bool, hunt_cut: f64, now: f64) {
        let Some(at) = world.pos else { return };
        let owner = self.shared.owner;
        let busy = self.company.with().is_some()
            || self.trip.is_some()
            || self.trip_over
            || self.plan_fights
            || self.alarmed
            || self.at_a_counter
            || self.making_room.is_some()
            || self.shared.bands.borrow().leads(owner);
        // Just arrived, it has not yet looked at what it has on it.
        let settled = self.in_the_game_since.is_some_and(|since| now - since >= SETTLE_IN_SECONDS + EVALUATE_EVERY);
        let fit = settled
            && wants_hunts
            && kit.armed == pack::Armed::Ready
            && self.pack.throws_left(world).is_none_or(|left| left >= THROWS_TO_LEAD)
            && !self.spent
            && !self.gathers_mana
            && !self.needy
            && !self.unload
            && self.can_hunt
            && reflexes::health_share(world) >= HEALTH_TO_GO_ALONG;
        let weapon = self.pack.fights_with(world);
        let in_front = weapon == Some(ot_data::items::WeaponKind::Melee);
        let defs = &self.behavior.reflexes;
        let knowledge = &self.shared.knowledge;
        let vocation = self.pack.vocation();
        let stats = &world.stats;
        let healer = defs.heal.is_some()
            && knowledge.healing_others.iter().any(|s| {
                s.castable_by(vocation, u32::from(stats.level))
                    && s.magic_level <= u32::from(stats.magic_level)
                    && s.mana <= stats.max_mana
            });
        let dry = healer && self.reflexes.friend_spell(world, knowledge, vocation, None, now).is_none();
        let empty = dry || self.reflexes.has_nothing_left(defs, world, vocation, self.pack.at_hand(world));
        let out = kit.armed == pack::Armed::Empty
            || (empty && !self.reflexes.has_mana_potion(defs, world, vocation, self.pack.at_hand(world), now));
        self.out_since = out.then(|| self.out_since.unwrap_or(now));
        let exhausted = self.out_since.is_some_and(|since| now - since >= 45.0);
        let bitten_by = if !in_front && self.shared.bands.borrow().follows(owner) {
            self.reflexes
                .monsters_attacking(defs, world, now)
                .into_iter()
                .filter(|id| self.reflexes.struck_lately(*id, defs, now) && world.creatures[id].pos.distance(at) <= 2)
                .collect()
        } else {
            Vec::new()
        };
        let mate = band::Mate {
            name: self.shared.name.clone(),
            in_front,
            mage: !in_front && world.rules.characters.fights_with(vocation) == Some(ot_game::rules::FightsWith::Wand),
            healer,
            exhausted,
            bitten_by,
            level: u32::from(world.stats.level),
            max_health: world.stats.max_health,
            hunt_cut,
            brave: self.personality.brave,
            at,
            fit,
            idle: !busy,
            still: settled && self.stands_about(world, now),
            short: match &self.behavior.reflexes.heal {
                _ if !settled || busy || self.behavior.relations.gifts.is_none() => gifts::Short::default(),
                heal => {
                    let potions = heal.as_ref().map_or(&[][..], |heal| heal.potions.as_slice());
                    let (knowledge, defs) = (&self.shared.knowledge, &self.behavior.pack);
                    let short = gifts::Short::of(world, knowledge, &self.pack, defs, potions);
                    gifts::Short { in_need: self.wont_mend, ..short }
                }
            },
        };
        self.shared.bands.borrow_mut().report(owner, mate);
    }

    /// Leading a band: waits for those behind; and when the plan it was for is
    /// over, however it ended, so is the band.
    fn lead(&mut self, world: &World, now: f64) {
        let owner = self.shared.owner;
        if !self.shared.bands.borrow().leads(owner) {
            if self.band_goal.take().is_some() {
                self.looking_back = band::LookingBack::default();
                self.company.leave_party_soon(now);
            }
            return;
        }
        let goal = *self.band_goal.get_or_insert(self.chooser.current.unwrap_or(usize::MAX));
        if self.chooser.current != Some(goal) {
            self.shared.bands.borrow_mut().dissolve(owner);
            return;
        }
        // Before they set out nobody is behind yet.
        if self.trip.is_none() && !self.trip_over {
            return;
        }
        // Clear the doorway or landing first.
        let clear = world.pos.is_some_and(|here| !self.shared.knowledge.is_door_or_landing(here));
        // On a hunt, what lies there from the fight is part of it.
        let loots = self.plan_fights && self.pack.has_bodies_of_its_own();
        let free = self.reflexes.target().is_none() && !loots;
        let mover = (clear && free).then_some(&mut self.mover);
        let lost = self.looking_back.tick(&mut self.shared.bands.borrow_mut(), owner, world, mover, now);
        for name in lost {
            self.notes.push(format!("goes on without {name}").into());
        }
    }
}

impl Drop for Brain {
    /// A bot that leaves the game keeps no spot.
    fn drop(&mut self) {
        self.shared.claims.borrow_mut().release(self.shared.owner);
        self.shared.claims.borrow_mut().hunts_no_more(self.shared.owner);
        self.shared.bands.borrow_mut().gone(self.shared.owner);
    }
}

#[cfg(test)]
mod tests;
