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
/// With this many spears left, or fewer, a bot is as good as bare-handed.
const LAST_THROWS: u32 = 1;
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

    fn live(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        let before = out.len();
        let Some(here) = world.pos else { return };
        let bots = Rc::clone(&self.shared.bots);
        let is_bot = move |name: &str| bots.borrow().contains(&name.to_lowercase());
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
        self.pack.set_vocation(self.shared.vocation(world));
        // Whether it is on its way somewhere: a new plan has yet to set out.
        let walking = *self.mover.state() == crate::mover::MoveState::Moving;
        self.feels_the_hour(world, now);
        self.keep_the_peace(world, now, out);
        out.append(&mut self.outbox);
        self.shared.people.borrow_mut().here = world.pos;
        self.answer_complaints(now, out);
        if let Some(thief) = self.pack.robbed_by.take() {
            self.shared.people.borrow_mut().stole(&thief, now);
            if !self.goes_along_with(&thief) {
                let patient = self.personality.patient;
                self.quarrels.wronged(&thief, quarrel::Wrong::Stole, patient, &mut self.rng, now);
            }
        }
        if let Some((new, old)) = self.pack.dressed.take() {
            let name = |item: u16| world.items().name(item).to_string();
            let instead = old.map_or(String::new(), |old| format!(" instead of its {}", name(old)));
            self.shared
                .people
                .borrow_mut()
                .tell_for_good(format!("puts on better equipment: {}{instead}", name(new)), now);
        }
        // What it wears is seen to in town, not on a hunt.
        let in_town = self.trip.is_none();
        if let Some(dressed) =
            self.dresser.tick(world, &self.shared.name, &self.shared.figure, &self.shared.wardrobe, in_town, now, out)
        {
            self.shared.people.borrow_mut().tell(dressed, now);
        }
        let elapsed = self.last_tick.map_or(0.0, |t| (now - t).clamp(0.0, 5.0));
        self.last_tick = Some(now);
        let on_the_move = now - self.last_step < ON_THE_MOVE_SECONDS;
        let (hunt_share, hunt_pace) = self.hunt_share(world);
        self.needs.update(elapsed, on_the_move, &self.behavior.needs, &self.personality, hunt_pace);

        let behavior = Rc::clone(&self.behavior);
        let goals = &behavior.goals;
        let careful_for = self.behavior.reflexes.flee.as_ref().map_or(0.0, |flee| flee.careful_minutes * 60.0);
        let careful = self.shared.seconds_since_death.is_some_and(|s| s + now < careful_for);
        // Just arrived, the bot has not yet seen all it has on it: nothing is
        // called missing before that.
        let arrived = *self.in_the_game_since.get_or_insert(now);
        let kit = if now - arrived < SETTLE_IN_SECONDS {
            pack::Kit { bag: true, armed: pack::Armed::Ready, food: 1, archer: false }
        } else {
            if let Some(loot) = &behavior.pack.loot {
                self.pack.count_sales(loot, world, &self.shared.knowledge);
            }
            self.pack.kit(world, &self.shared.knowledge)
        };
        // Mana is to a wand what arrows are to a bow, and what a mage heals itself
        // with besides. One that is down to its last goes home, and stays there
        // until it is as good as back: not out again for every drop that returns.
        let mana = f64::from(world.stats.mana) / f64::from(world.stats.max_mana.max(1));
        let by_wand = now - arrived >= SETTLE_IN_SECONDS
            && world.stats.max_mana > 0
            && self.pack.fights_with(world) == Some(ot_data::items::WeaponKind::Wand);
        // On a hunt it drinks against that, as long as it has something to drink.
        let on_a_hunt =
            self.hunting_ground().is_some() && !self.shared.knowledge.is_safe(world.pos.unwrap_or_default());
        let keeps_mana = (by_wand && on_a_hunt).then(|| {
            let (defs, around) = (&self.behavior.reflexes, (world, &*self.shared.knowledge));
            self.reflexes.keeps_mana(defs, around, self.pack.vocation(), self.pack.at_hand(world), now)
        });
        let keeps_mana = keeps_mana.flatten();
        // Waiting brings nothing back to one with nothing to eat and no money for
        // food: such a bot hunts on with the mana it has, for the gold that feeds it.
        if now - arrived >= SETTLE_IN_SECONDS {
            self.drained = spent(self.drained, by_wand && (self.drained || keeps_mana.is_none()), mana);
        }
        self.spent = self.drained && by_wand && !self.wont_mend;
        // Who has nothing to heal with and has lost blood: home. Not when waiting there
        // mends nothing either.
        self.bare = self.reflexes.has_nothing_left(
            &self.behavior.reflexes,
            world,
            self.pack.vocation(),
            self.pack.at_hand(world),
        ) && reflexes::health_share(world) < tree::BARE_SHARE
            && !self.wont_mend;
        // Health that is not coming back is all the health there is: in tenths, so
        // that every scratch does not mean thinking the hunting grounds over.
        let tenth = (world.stats.max_health / 10).max(1);
        let lasting = if self.wont_mend { world.stats.health / tenth * tenth } else { world.stats.max_health };
        let level = u32::from(world.stats.level);
        let with = world.rules.characters.fights_with(self.pack.vocation());
        let style = with.unwrap_or(ot_game::rules::FightsWith::Melee);
        let hunter = hunting::Hunter {
            max_health: lasting,
            level: if self.wont_mend { 0 } else { level },
            with: style,
            party: 1,
            supported: false,
            courage: self.behavior.courage,
            daring: self.daring && self.trip.is_some(),
            brave: self.personality.brave,
            died_at: self.shared.death_place.filter(|_| careful),
            pushy: self.temper.takes_monsters,
            // The last spear may break with the next throw: whoever is down to
            // it goes only where fists would do as well.
            bare_handed: kit.armed == pack::Armed::Not
                || self.pack.throws_left(world).is_some_and(|left| left <= LAST_THROWS),
            spent: self.spent,
            turn_seconds: world.rules.fights.turn_seconds,
            hits_harder: world.rules.fights.hits_harder,
            helped_by: 0.0,
            hunt_cut: hunting::armed_cut(world.rules, style, level, lasting),
            hunt_minutes: behavior.hunt_minutes,
            walk_cost: hunting::walk_cost(world.rules.walking, level, behavior.hunt_minutes),
            wants_gold: hunting::wants_gold(
                shopping::gold(world, self.pack.carried(world)).saturating_add(self.savings().unwrap_or(0)),
                self.personality.greedy,
                level,
            ),
        };
        // With others, it plans for all of them.
        self.tell_the_others(world, &kit, hunt_share > 0.0, hunter.hunt_damage(), now);
        let hunter = self.shared.bands.borrow().together(self.shared.owner, hunter);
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
mod tests {
    use super::*;
    use crate::knowledge::Beast;
    use crate::world::tests::world;
    use ot_game::report::PlayerStats;
    use ot_game::{Conditions, Notice, Skull};

    #[test]
    fn a_mage_goes_home_with_its_last_mana_and_stays_until_it_is_as_good_as_back() {
        // Plenty left, and a little less than plenty: it hunts on.
        assert!(!spent(false, true, 1.0));
        assert!(!spent(false, true, 0.2));
        // Down to its last: the hunt is over.
        assert!(spent(false, true, 0.1));
        // Half of it back is no reason to go out again: that hunt is over in minutes.
        assert!(spent(true, true, 0.5));
        assert!(!spent(true, true, 0.9));
        // Whoever fights with a blade or a bow does not live by its mana.
        assert!(!spent(false, false, 0.0));
        assert!(!spent(true, false, 0.0));
    }

    pub(super) fn healing_spells() -> ot_data::Spells {
        let mut spells = ot_data::Spells::default();
        let spell = |words: &str, mana, friend: bool| ot_data::Spell {
            words: words.into(),
            group: "healing".into(),
            mana,
            vocations: vec!["druid".into()],
            restores_health: true,
            self_target: !friend,
            has_params: friend,
            player_name: friend,
            cooldown_ms: 1000,
            group_cooldown_ms: 1000,
            ..Default::default()
        };
        spells.add(spell("exura", 20, false));
        spells.add(spell("exura sio", 60, true));
        spells
    }

    pub(super) fn druid(owner: u32, bands: Rc<RefCell<band::Bands>>) -> Brain {
        let mut knowledge = Knowledge::default();
        knowledge.learn_spells(&healing_spells());
        let knowledge = Rc::new(knowledge);
        let shared = Shared { owner, bands, vocation: "druid".into(), knowledge, ..Default::default() };
        let plan = "[plan.main]\nsteps = [{ wait = [300, 300] }]\n[reflex.heal]\nbelow = 0.6";
        let mut brain = brain_with(&format!("{plan}\n[reflex.fight_back]\ncalm_after_seconds = 4"), shared);
        brain.reflexes.pace = Default::default();
        brain
    }

    #[test]
    fn the_druid_heals_the_worst_hurt_in_its_party_and_keeps_a_heal_for_itself() {
        use ot_game::{deed::Speech, PartyMark};
        let says = |health, mana, knight| {
            let mut brain = druid(0, Default::default());
            let (mut world, _) = hunting::tests::scene(&[
                (ANA, "Ana Bell", 103, 100, knight),
                (ANA + 1, "Paladin", 101, 100, if knight < 60 { 55 } else { 90 }),
                (ANA + 2, "Stranger", 100, 101, 10),
            ]);
            world.creatures.get_mut(&ANA).unwrap().party_shield = PartyMark::LeaderSharing;
            world.creatures.get_mut(&(ANA + 1)).unwrap().party_shield = PartyMark::Member;
            has(&mut world, health, mana);
            let mut out = Vec::new();
            brain.tick(&world, 3.0, &mut out);
            out.into_iter()
                .filter_map(|d| match d {
                    Deed::Say(Speech::Say(words)) => Some(words),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(says(200, 80, 50), ["exura sio \"Ana Bell"]);
        assert!(says(200, 100, 90).is_empty());
        assert_eq!(says(90, 100, 50), ["exura"]);
        assert!(says(200, 0, 50).is_empty());
        assert!(says(200, 79, 50).is_empty());
    }

    #[test]
    fn no_spell_for_either_side_of_a_fight_with_a_real_player() {
        let casts = |mark, bot, blows: &[(u32, u32)], now| {
            let mut brain = druid(0, Default::default());
            let (mut world, _) = hunting::tests::scene(&[
                (ANA, "Ana", 101, 100, 30),
                (ANA + 1, "Ben", 102, 100, 90),
                (ANA + 2, "Cam", 103, 100, 90),
            ]);
            has(&mut world, 200, 100);
            world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member;
            skull(&mut world, mark);
            if bot {
                brain.shared.bots.borrow_mut().insert("ana".into());
            }
            for &(by, who) in blows {
                let name = |i| &world.creatures[&(ANA + i)].name;
                let text = format!("{} loses 9 hitpoints due to an attack by {}.", name(who), name(by));
                brain.on_blow(&world, &text, 1.0);
            }
            let mut out = Vec::new();
            brain.tick(&world, now, &mut out);
            out.contains(&Deed::Say(ot_game::Speech::Say("exura sio \"Ana".into())))
        };
        for mark in [Skull::Yellow, Skull::White, Skull::Red, Skull::Black] {
            assert!(!casts(mark, false, &[], 3.0));
            assert!(casts(mark, true, &[], 3.0));
            assert!(!casts(mark, false, &[(1, 0), (0, 1)], 3.0));
            assert!(!casts(mark, false, &[(1, 0), (0, 2)], 3.0));
            assert!(!casts(mark, false, &[(1, 0)], 30.0));
        }
        assert!(!casts(Skull::None, false, &[(0, 1), (1, 0)], 3.0));
        assert!(casts(Skull::Green, false, &[(0, 1)], 30.0));
        for bot in [false, true] {
            assert!(!casts(Skull::None, bot, &[(1, 0)], 3.0));
            assert!(!casts(Skull::None, bot, &[(0, 1)], 3.0));
            assert!(casts(Skull::None, bot, &[(1, 0)], 17.0));
        }
    }

    #[test]
    fn a_players_blow_is_known_by_the_servers_own_words() {
        let blow = |text| blow(&crate::profile::rules().lines, text);
        assert_eq!(blow("You lose 12 hitpoints due to an attack by Ana Bell."), Some(("You", "Ana Bell")));
        assert_eq!(blow("You lose 3 mana due to an attack by Ana. (Prey Damage Reduction -5%)"), Some(("You", "Ana")));
        assert_eq!(blow("A rat loses 9 hitpoints due to an attack by Bruno."), Some(("A rat", "Bruno")));
        assert_eq!(blow("You lose 12 hitpoints due to your own attack."), None);
        assert_eq!(blow("You loses 9 hitpoints due to an attack by Bruno."), None);
        assert_eq!(blow("You lose loses 9 hitpoints due to an attack by Bruno."), None);
        assert_eq!(blow("You lose 12 hitpoints."), None);
    }

    pub(super) fn brain(plans: &str) -> Brain {
        brain_with(plans, Shared::default())
    }

    pub(super) fn brain_with(plans: &str, shared: Shared) -> Brain {
        let text = format!("[need.restless]\nrise_per_minute = 1\nfall_per_minute = 1\n[goal.go]\nplan = \"main\"\nscore = [{{ input = \"always\" }}]\n{plans}");
        let behavior =
            Behavior::from_sources(&[("test.toml".to_string(), text)], &[], crate::profile::rules()).unwrap();
        Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared)
    }

    const RUNS: &str = "[reflex.fight_back]\ncalm_after_seconds = 4\n[reflex.flee]\nbelow = 0.5\n";

    /// In a street some way from the temple, with a rat beside it that can take so much at
    /// once, and a player. The plan has begun, and nothing has happened yet.
    pub(super) fn in_the_street(plans: &str, worst_hit: u32) -> (Brain, World) {
        let rows = ["###########", "#.........#", "#.........#", "#...:::::.#", "#...::T::.#", "###########"];
        let mut town = crate::knowledge::tests::knowledge(&rows);
        let damage_per_second = f64::from(worst_hit) / 4.0;
        let rat = Beast { health: 20, worst_hit, hardest: worst_hit, damage_per_second, experience: 5, drops: true };
        town.add_beast("Rat", rat);
        let mut brain = brain_with(&format!("{plans}{RUNS}"), Shared { knowledge: Rc::new(town), ..Shared::default() });
        let mut world = world();
        world.pos = Some(Position::new(101, 101, 7));
        for (id, name, x) in [(RAT, "Rat", 102), (ANA, "Ana", 103)] {
            let thing = crate::world::tests::creature(id, name, true, 0);
            let pos = Position::new(x, 101, 7);
            world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        }
        has(&mut world, 200, 100);
        // It has long since seen what it has on it.
        brain.in_the_game_since = Some(-100.0);
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.chooser.current, Some(0));
        (brain, world)
    }

    pub(super) const RAT: u32 = 0x4000_0001;
    const ANA: u32 = 0x1000_0010;

    pub(super) fn has(world: &mut World, health: u32, mana: u32) {
        let stats = PlayerStats { health, max_health: 200, mana, max_mana: 100, level: 8, ..PlayerStats::default() };
        world.apply(ot_game::Report::Stats(stats), 0.0, &mut Vec::new());
    }

    #[test]
    fn only_at_home_on_the_island_does_it_tire_of_hunting_alone_or_in_company() {
        use ot_game::{PartyMark, Report};
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let mut behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        behavior.company.sociable = (1.0, 1.0);
        behavior.pack.savings = None; // or it asks at the bank first
        let behavior = Rc::new(behavior);
        let hunts = |lives_there: bool, island, level| {
            let (mut brain, mut world) = among_snakes(island);
            let knowledge = &brain.shared.knowledge;
            let home = if lives_there { knowledge.beginners().unwrap() } else { 0 };
            brain.shared.home = Some(knowledge.cities()[home].name.clone());
            brain.set_behavior(Rc::clone(&behavior));
            brain.in_the_game_since = Some(-100.0);
            brain.stay_up(true);
            brain.needs.set(needs::Need::Hunt, 0.8);
            let here = world.pos.unwrap();
            world.stats.level = level;
            appears(&mut world, ANA, "Visitor", here.offset(-2, 0).unwrap());
            world.apply(Report::CreatureShield { id: ANA, shield: PartyMark::Inviting }, 0.0, &mut Vec::new());
            let mut out = Vec::new();
            brain.tick(&world, 1.0, &mut out);
            let hunt = brain.status.scores.iter().find(|line| line.goal == "hunt").unwrap();
            let wish = hunt.factors.iter().find(|(name, _)| name == "need.hunt").unwrap().1;
            brain.tick(&world, 4.0, &mut out);
            let fit = brain.shared.bands.borrow().mate(brain.shared.owner).unwrap().fit;
            if brain.company.with().is_some() && island {
                appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
                brain.tick(&world, 5.0, &mut out);
                assert_eq!(brain.reflexes.target(), None, "it leaves even its companion's snake alone");
                brain.tick(&world, 25.0, &mut out);
                assert!(brain.company.with().is_none());
            }
            (wish, fit, out.contains(&Deed::PartyJoin(ANA)))
        };
        assert_eq!(hunts(true, true, 1), (0.8, true, true));
        assert_eq!(hunts(true, true, 10), (0.4, true, true));
        assert_eq!(hunts(true, true, 20), (0.8 * 0.47, true, true));
        assert_eq!(hunts(true, true, 21), (0.8 * 0.47, true, true));
        assert_eq!(hunts(true, true, 100), (0.8 * 0.47, true, true));
        assert_eq!(hunts(false, true, 20), (0.8, true, true));
        assert_eq!(hunts(true, false, 20), (0.8, true, true));
    }

    #[test]
    fn an_older_villager_hunts_briefly_and_wants_to_go_back_slowly() {
        let (mut brain, mut world) = among_snakes(true);
        let knowledge = &brain.shared.knowledge;
        brain.shared.home = Some(knowledge.cities()[knowledge.beginners().unwrap()].name.clone());
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let rates = Behavior::load(&files, &[], crate::profile::rules()).unwrap().needs;
        Rc::make_mut(&mut brain.behavior).needs = rates;
        world.stats.level = 20;
        brain.needs.set(needs::Need::Hunt, 0.1);
        let mut out = Vec::new();
        brain.tick(&world, 1.0, &mut out);
        brain.tick(&world, 6.0, &mut out);
        let rise = brain.needs.get(needs::Need::Hunt) - 0.1;
        assert!((0.001..0.002).contains(&rise), "in five seconds: {rise}");
        assert!(brain.plan_fights);
        // The ten minutes among the snakes have become three.
        brain.tick(&world, 182.0, &mut out);
        assert!(!brain.plan_fights);
    }

    pub(super) fn among_snakes(island: bool) -> (Brain, World) {
        let knowledge = Rc::new(crate::knowledge::tests::with_beginners());
        let city = if island { knowledge.beginners().unwrap() } else { 0 };
        let ground = knowledge.grounds.iter().position(|g| knowledge.city_index(g.center) == Some(city)).unwrap();
        let shared = Shared { knowledge: Rc::clone(&knowledge), ..Shared::default() };
        let words = include_str!("../../../../behavior/company.toml");
        let mut brain = brain_with(&format!("[plan.main]\nsteps = [{{ hunt = [10, 10] }}]\n{words}"), shared);
        brain.trip = Some(ground);
        brain.reflexes.pace = Default::default();
        let mut world = world();
        crate::world::tests::stand_at(&mut world, knowledge.grounds[ground].center);
        has(&mut world, 200, 100);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::CLUB));
        (brain, world)
    }

    fn skull(world: &mut World, mark: Skull) {
        world.apply(ot_game::Report::CreatureSkull { id: ANA, skull: mark }, 0.0, &mut Vec::new());
    }

    fn beside_ana(brave: f64) -> (Brain, World) {
        let (mut brain, mut world) = among_snakes(false);
        brain.personality.brave = brave;
        let near = world.pos.unwrap().offset(-2, 0).unwrap();
        appears(&mut world, ANA, "Ana", near);
        (brain, world)
    }

    fn gave_up(brain: &Brain, world: &World) -> bool {
        brain.shared.claims.borrow().keeps_away_from(world.pos.unwrap(), 0, brain.shared.owner)
    }

    #[test]
    fn a_killers_skull_even_on_somebody_already_there_makes_the_careful_leave_quietly() {
        for (mark, colour) in [(Skull::White, "white"), (Skull::Red, "red"), (Skull::Black, "black")] {
            let (mut brain, mut world) = beside_ana(0.1);
            let mut out = Vec::new();
            brain.tick(&world, 1.0, &mut out);
            brain.tick(&world, 7.0, &mut out);
            skull(&mut world, mark);
            brain.tick(&world, 8.0, &mut out);
            brain.tick(&world, 9.4, &mut out);
            assert!(brain.plan_fights && !gave_up(&brain, &world));
            brain.tick(&world, 13.0, &mut out);
            assert!(gave_up(&brain, &world) && !brain.plan_fights);
            assert!(brain.lasting().contains(&format!("leaves because of a player with a {colour} skull")));
            assert!(!out.iter().any(|d| matches!(d, Deed::Attack(_) | Deed::Say(_))));
        }
    }

    #[test]
    fn only_a_nearby_stranger_with_a_public_skull_counts_outside_safety() {
        let marks = [Skull::None, Skull::Yellow, Skull::Green, Skull::Other(6)];
        let others = ["safe", "friend", "partner", "party", "bot", "far", "upstairs"];
        for (mark, why) in marks.map(|mark| (mark, "mark")).into_iter().chain(others.map(|why| (Skull::Red, why))) {
            let (mut brain, mut world) = beside_ana(0.1);
            skull(&mut world, mark);
            let ana = world.creatures.get_mut(&ANA).unwrap();
            match why {
                "safe" => world.conditions = Conditions::NONE.with(ot_game::Condition::InProtectionZone),
                "friend" | "partner" => {
                    for at in [0.0, 2000.0, 4000.0] {
                        if why == "friend" {
                            brain.shared.people.borrow_mut().helped("Ana", at);
                        } else {
                            brain.shared.people.borrow_mut().hunts_with("Ana", at);
                        }
                    }
                    assert!(brain.goes_along_with("Ana"));
                }
                "party" => ana.party_shield = ot_game::PartyMark::MemberSharing,
                "bot" => {
                    brain.shared.bots.borrow_mut().insert("ana".into());
                }
                "far" => ana.pos = world.pos.unwrap().offset(-8, 0).unwrap(),
                "upstairs" => ana.pos.z -= 1,
                _ => {}
            }
            let mut out = Vec::new();
            for now in [1.0, 7.0] {
                brain.tick(&world, now, &mut out);
            }
            assert!(brain.plan_fights && !gave_up(&brain, &world), "{why}");
            assert!(!out.iter().any(|d| matches!(d, Deed::Attack(_))), "{why}");
        }
    }

    #[test]
    fn a_brave_hunter_stays_unless_hurt_or_outnumbered() {
        for why in ["fit", "hurt", "two"] {
            let (mut brain, mut world) = beside_ana(1.0);
            Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Full;
            brain.temper.attacks = true;
            skull(&mut world, Skull::Red);
            if why == "two" {
                let near = world.pos.unwrap().offset(-3, 0).unwrap();
                appears(&mut world, ANA + 1, "Bea", near);
                world.creatures.get_mut(&(ANA + 1)).unwrap().skull = Skull::White;
            }
            let mut out = Vec::new();
            brain.tick(&world, 1.0, &mut out);
            if why == "hurt" {
                has(&mut world, 60, 100);
            }
            brain.tick(&world, 6.0, &mut out);
            assert_eq!(gave_up(&brain, &world), why != "fit", "{why}");
            assert_eq!(brain.gets_out.is_some(), why == "hurt", "{why}");
            assert_eq!(brain.plan_fights, why == "fit", "{why}");
            assert!(!out.iter().any(|d| matches!(d, Deed::Attack(_) | Deed::Say(_))));
        }
    }

    #[test]
    fn a_skull_changes_nothing_while_defending_against_that_player() {
        let struck = |mark| {
            let (mut brain, mut world) = beside_ana(1.0);
            let behavior = Rc::make_mut(&mut brain.behavior);
            behavior.temperaments.real_players = RealPlayers::Defend;
            behavior.reflexes.fight_back = Some(reflexes::FightBack { calm_after_seconds: 4.0 });
            brain.temper.fights_back = 1.0;
            skull(&mut world, mark);
            let mut out = Vec::new();
            for tick in 0..24 {
                let now = 1.0 + f64::from(tick) * 0.5;
                let text = "You lose 12 hitpoints due to an attack by Ana.".to_string();
                brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], now);
                brain.tick(&world, now, &mut out);
            }
            assert!(!gave_up(&brain, &world));
            assert!(out.contains(&Deed::Attack(ANA)), "{:?} {out:?}", brain.lasting());
            out
        };
        assert_eq!(struck(Skull::Red), struck(Skull::None));
    }

    #[test]
    fn it_finishes_its_monster_and_leaves_the_skulled_player_alone() {
        let (mut brain, mut world) = beside_ana(0.1);
        let near = world.pos.unwrap().offset(1, 0).unwrap();
        appears(&mut world, RAT, "Snake", near);
        skull(&mut world, Skull::White);
        let mut out = Vec::new();
        brain.tick(&world, 1.0, &mut out);
        assert_eq!(brain.reflexes.target(), Some(RAT));
        brain.tick(&world, 6.0, &mut out);
        assert!(gave_up(&brain, &world));
        assert_eq!(brain.reflexes.target(), Some(RAT));
        assert!(!out.contains(&Deed::Attack(ANA)));
    }

    #[test]
    fn the_brave_decide_once_and_run_sooner_only_while_they_see_the_player() {
        for gone in [false, true] {
            let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = 500 }]\n", 8);
            world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::CLUB));
            brain.personality.brave = 1.0;
            skull(&mut world, Skull::Black);
            let mut out = Vec::new();
            brain.tick(&world, 2.0, &mut out);
            brain.tick(&world, 7.0, &mut out);
            // At 30% it would leave if it decided again. A rat makes it run below
            // 25% as usual, or 37.5% when it is on its guard.
            has(&mut world, 60, 100);
            world.creatures.get_mut(&ANA).unwrap().visible = !gone;
            brain.tick(&world, 8.0, &mut out);
            assert!(brain.gets_out.is_none());
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 8.1);
            brain.tick(&world, 8.1, &mut out);
            assert_eq!(brain.fleeing, !gone);
            assert!(!out.contains(&Deed::Attack(ANA)));
        }
    }

    #[test]
    fn a_skull_inside_the_depot_scares_nobody_in_the_street() {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = 500 }]\n", 8);
        brain.personality.brave = 0.1;
        let street = world.creatures[&ANA].pos;
        let depot = Position::new(104, 103, 7);
        assert!(brain.shared.knowledge.is_safe(depot) && !brain.shared.knowledge.is_safe(street));
        skull(&mut world, Skull::Red);
        let mut out = Vec::new();
        for (pos, from, leaves) in [(depot, 2.0, false), (street, 8.0, true)] {
            world.creatures.get_mut(&ANA).unwrap().pos = pos;
            brain.tick(&world, from, &mut out);
            brain.tick(&world, from + 5.1, &mut out);
            assert_eq!(brain.gets_out.is_some(), leaves);
        }
    }

    #[test]
    fn in_town_one_player_cannot_send_it_back_to_safety_twice() {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = 500 }]\n", 8);
        brain.personality.brave = 0.1;
        let street = world.pos;
        let mut out = Vec::new();
        skull(&mut world, Skull::White);
        brain.tick(&world, 2.0, &mut out);
        brain.tick(&world, 7.0, &mut out);
        let shelter = brain.mover.goal().unwrap();
        assert!(brain.shared.knowledge.is_safe(shelter));
        world.pos = Some(shelter);
        world.creatures.get_mut(&ANA).unwrap().visible = false;
        brain.tick(&world, 8.0, &mut out);
        world.pos = street;
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        skull(&mut world, Skull::Red);
        brain.tick(&world, 9.0, &mut out);
        brain.tick(&world, 14.0, &mut out);
        assert!(brain.gets_out.is_none());
        world.creatures.get_mut(&ANA).unwrap().name = "Bea".into();
        brain.tick(&world, 15.0, &mut out);
        brain.tick(&world, 20.0, &mut out);
        assert!(brain.gets_out.is_some(), "another player gets a decision of their own");
        assert!(!out.iter().any(|d| matches!(d, Deed::Attack(_) | Deed::Say(_))));
    }

    fn asks_for_place(brain: &mut Brain, world: &World, speaker: &str, text: &str, now: f64) {
        let request = Event::Heard {
            speaker: speaker.into(),
            class: ot_game::Voice::Say,
            text: text.into(),
            pos: world.pos.unwrap().offset(-1, 0),
            channel: None,
        };
        brain.on_events(world, &[request], now);
    }

    #[test]
    fn the_careful_and_everyone_on_the_island_go_only_after_answering() {
        for (island, brave) in [(false, 0.1), (false, 0.5), (true, 1.0)] {
            let (mut brain, world) = among_snakes(island);
            let here = world.pos.unwrap();
            brain.personality.brave = brave;
            brain.rng = Rng::seeded(2);
            Rc::make_mut(&mut brain.behavior).company.thinks_seconds = (5.0, 5.0);
            let mut out = Vec::new();
            asks_for_place(&mut brain, &world, "Visitor", "please go", 1.0);
            asks_for_place(&mut brain, &world, "Another", "vete", 4.0);
            let gone = |brain: &Brain| brain.shared.claims.borrow().keeps_away_from(here, 0, brain.shared.owner);
            brain.tick(&world, 5.9, &mut out);
            assert!(brain.voice.is_idle() && brain.plan_fights && !gone(&brain));
            brain.tick(&world, 6.0, &mut out);
            let said = brain.voice.done_at().expect("it is typing");
            assert!(said > 6.0);
            brain.tick(&world, said - 0.1, &mut out);
            assert!(brain.plan_fights && !gone(&brain));
            assert!(!out.iter().any(|deed| matches!(deed, Deed::Say(_))));
            brain.tick(&world, said, &mut out);
            assert!(gone(&brain) && !brain.plan_fights);
            assert!(brain.voice.is_idle(), "only one answer");
            let goes = &brain.behavior.company.tongues[0].goes;
            assert!(out.iter().any(|d| matches!(d, Deed::Say(s) if goes.iter().any(|line| line == s.text()))));
            assert!(brain.news().iter().any(|line| line == "was asked by Visitor to leave the place, and goes"));
        }
    }

    #[test]
    fn it_ignores_another_bot_but_keeps_its_word_in_a_fight_even_when_the_line_is_dropped() {
        let (mut brain, mut world) = among_snakes(false);
        let here = world.pos.unwrap();
        brain.shared.bots.borrow_mut().insert("bot two".into());
        asks_for_place(&mut brain, &world, "Bot Two", "please go", 1.0);
        assert!(!brain.company.gives_way(1.0, 20.0));
        appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
        let mut out = Vec::new();
        brain.tick(&world, 1.0, &mut out);
        assert_eq!(brain.reflexes.target(), Some(RAT));
        asks_for_place(&mut brain, &world, "Visitor", "please go", 2.0);
        for line in ["hi", "yes"] {
            assert!(brain.voice.say_typed(ot_game::Speech::Say(line.into()), 9.0));
        }
        brain.tick(&world, 9.0, &mut out);
        assert!(brain.shared.claims.borrow().keeps_away_from(here, 0, brain.shared.owner));
        assert_eq!(brain.reflexes.target(), Some(RAT), "it finishes its fight");
    }

    #[test]
    fn halfway_from_careful_to_bravest_it_stays_half_as_often() {
        let stays = |brave, seed| {
            let (mut brain, world) = among_snakes(false);
            brain.personality.brave = brave;
            brain.rng = Rng::seeded(seed);
            asks_for_place(&mut brain, &world, "Visitor", "please go", 1.0);
            brain.news().iter().any(|line| line.ends_with("and stays"))
        };
        // The first draws are about 0.26, 0.70 and 0.82. The chances are 0.4 and 0.8.
        assert!(stays(0.75, 4) && !stays(0.75, 1));
        assert!(stays(1.0, 1) && !stays(1.0, 8));
    }

    #[test]
    fn a_brave_one_stays_hunts_on_and_gives_the_same_answer_to_somebody_else() {
        let (mut brain, mut world) = among_snakes(false);
        let (here, trip) = (world.pos.unwrap(), brain.trip);
        brain.personality.brave = 1.0;
        brain.rng = Rng::seeded(1);
        let mut out = Vec::new();
        asks_for_place(&mut brain, &world, "Visitor", "please go", 1.0);
        brain.tick(&world, 8.0, &mut out);
        brain.tick(&world, 18.0, &mut out);
        assert!(brain.news().iter().any(|line| line == "was asked by Visitor to leave the place, and stays"));
        appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
        brain.tick(&world, 19.0, &mut out);
        assert_eq!((brain.trip, brain.reflexes.target()), (trip, Some(RAT)));
        assert!(!brain.shared.claims.borrow().keeps_away_from(here, 0, brain.shared.owner));
        // A fresh decision would go the other way.
        brain.personality.brave = 0.0;
        asks_for_place(&mut brain, &world, "Another", "vete", 20.0);
        brain.tick(&world, 40.0, &mut out);
        assert_eq!(out.iter().filter(|d| matches!(d, Deed::Say(_))).count(), 1);
        asks_for_place(&mut brain, &world, "Another", "vete", 80.0);
        assert!(brain.voice.is_idle());
        brain.tick(&world, 87.0, &mut out);
        brain.tick(&world, 97.0, &mut out);
        let said: Vec<_> =
            out.iter().filter_map(|d| if let Deed::Say(s) = d { Some(s.text()) } else { None }).collect();
        assert_eq!(said.len(), 2);
        for (tongue, text) in brain.behavior.company.tongues.iter().zip(said) {
            assert!(tongue.stays.iter().any(|line| line == text), "{text}");
        }
        assert!(!brain.company.gives_way(1219.0, 20.0));
        asks_for_place(&mut brain, &world, "Another", "vete", 1219.0);
        assert!(brain.news().iter().any(|line| line == "was asked by Another to leave the place, and goes"));
    }

    #[test]
    fn even_a_killer_and_thief_neither_attacks_nor_takes_the_players_kill_while_thinking_or_staying() {
        for asked in [false, true] {
            let (mut brain, mut world) = among_snakes(false);
            let here = world.pos.unwrap();
            appears(&mut world, ANA, "Visitor", here.offset(-2, 0).unwrap());
            appears(&mut world, RAT, "Rat", here.offset(-3, 0).unwrap());
            let rules = &mut Rc::make_mut(&mut brain.behavior).temperaments;
            rules.real_players = RealPlayers::Full;
            rules.steal_from_real_players = true;
            brain.temper.attacks = true;
            brain.temper.steals = true;
            brain.personality.brave = 1.0;
            brain.rng = Rng::seeded(2);
            if asked {
                asks_for_place(&mut brain, &world, "Visitor", "please go", 1.0);
            }
            let mut out = Vec::new();
            brain.tick(&world, 1.0, &mut out);
            world.apply(ot_game::Report::CreatureHealth { id: RAT, percent: 0 }, 2.0, &mut Vec::new());
            brain.tick(&world, 2.0, &mut out);
            assert_eq!(brain.pack.has_bodies(), !asked);
            if !asked {
                // Even a body it had already marked is left alone at once.
                asks_for_place(&mut brain, &world, "Visitor", "please go", 3.0);
                brain.tick(&world, 3.0, &mut out);
                assert!(!brain.pack.has_bodies());
            } else {
                brain.tick(&world, 8.0, &mut out);
                brain.tick(&world, 19.0, &mut out);
                assert!(brain.plan_fights);
                appears(&mut world, RAT + 1, "Rat", here.offset(-3, 0).unwrap());
                brain.tick(&world, 20.0, &mut out);
                world.apply(ot_game::Report::CreatureHealth { id: RAT + 1, percent: 0 }, 21.0, &mut Vec::new());
                brain.tick(&world, 21.0, &mut out);
                assert!(!brain.pack.has_bodies());
            }
            assert_eq!(out.contains(&Deed::Attack(ANA)), !asked);
        }
    }

    #[test]
    fn beside_a_beginner_it_only_defends_itself_or_finishes_its_fight() {
        for (island, bot) in [(true, false), (true, true), (false, false)] {
            let (mut brain, mut world) = among_snakes(island);
            let here = world.pos.unwrap();
            appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
            appears(&mut world, ANA, "Visitor", here.offset(-5, 0).unwrap());
            if bot {
                brain.shared.bots.borrow_mut().insert("visitor".into());
            }
            brain.tick(&world, 1.0, &mut Vec::new());
            assert_eq!(brain.reflexes.target(), (bot || !island).then_some(RAT));
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 2.0);
            brain.tick(&world, 2.0, &mut Vec::new());
            assert_eq!(brain.reflexes.target(), Some(RAT));
        }
        let (mut brain, mut world) = among_snakes(true);
        let here = world.pos.unwrap();
        appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
        brain.tick(&world, 1.0, &mut Vec::new());
        appears(&mut world, ANA, "Visitor", here.offset(-5, 0).unwrap());
        brain.tick(&world, 2.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(RAT), "it finishes what it began");
    }

    #[test]
    fn it_leaves_the_only_ground_to_a_beginner_who_stays_and_goes_home() {
        let (mut brain, mut world) = among_snakes(true);
        let here = world.pos.unwrap();
        let mut out = Vec::new();
        let visitor = here.offset(-5, 0).unwrap();
        appears(&mut world, ANA, "Visitor", visitor);
        brain.tick(&world, 1.0, &mut out);
        // Back after more than a minute, she counts anew; after a few seconds she does not.
        brain.tick(&world, 70.0, &mut out);
        crate::world::tests::stand_at(&mut world, here);
        brain.tick(&world, 80.0, &mut out);
        appears(&mut world, ANA, "Visitor", visitor);
        for now in [81.0, 89.0] {
            brain.tick(&world, now, &mut out);
            assert!(brain.plan_fights);
        }
        brain.tick(&world, 90.0, &mut out);
        assert!(!brain.plan_fights);
        assert!(brain.shared.claims.borrow().keeps_away_from(here, 0, brain.shared.owner));
        assert_eq!(brain.mover.goal(), brain.shared.knowledge.home(here));
        assert!(!out.iter().any(|deed| matches!(deed, Deed::Say(_))));
    }

    #[test]
    fn a_druid_cannot_heal_by_its_vocation_until_it_leaves_the_island() {
        let mut knowledge = crate::knowledge::tests::with_beginners();
        knowledge.healing.push(ot_data::Spell {
            words: "exura".into(),
            vocations: vec!["druid".into()],
            mana: 10,
            ..Default::default()
        });
        let knowledge = Rc::new(knowledge);
        let shared = Shared { knowledge: Rc::clone(&knowledge), vocation: "druid".into(), ..Shared::default() };
        let mut brain = brain_with("[reflex.heal]\nbelow = 0.6\n[plan.main]\nsteps = [{ wait = 100 }]\n", shared);
        let mut world = world();
        has(&mut world, 100, 100);
        let mut heals = |city: usize, since: f64| {
            crate::world::tests::stand_at(&mut world, knowledge.cities()[city].temple);
            let mut out = Vec::new();
            for tick in 0..50 {
                brain.tick(&world, since + f64::from(tick) * 0.1, &mut out);
            }
            out.iter().any(|deed| matches!(deed, Deed::Say(speech) if speech.text() == "exura"))
        };
        assert!(!heals(3, 0.0));
        assert!(heals(0, 5.0));
    }

    #[test]
    fn the_hunt_that_makes_a_beginner_old_enough_is_its_last_on_the_island() {
        let knowledge = Rc::new(crate::knowledge::tests::with_beginners());
        let boats = "[travel.boats]\nkeep_gold = 100\nstay_hours = [2, 7]\nhome_hours = [3, 12]\n\
                     think_minutes = [5, 20]\nfriend_score = 1.0\n[plan.main]\nsteps = [{ wait = 100 }]\n";
        let ends = |level: u16, home: &str, vocation: &str, thought_at: f64| {
            let (home, vocation) = (Some(home.to_string()), vocation.to_string());
            let mut brain =
                brain_with(boats, Shared { knowledge: Rc::clone(&knowledge), home, vocation, ..Shared::default() });
            let mut world = world();
            crate::world::tests::stand_at(&mut world, knowledge.cities()[3].temple);
            let stats = PlayerStats { health: 200, max_health: 200, level, ..PlayerStats::default() };
            world.apply(ot_game::Report::Stats(stats), 0.0, &mut Vec::new());
            (brain.trip, brain.next_travel_thought) = (Some(0), thought_at);
            brain.think_of_travelling(&world, &hunting::tests::novice(), 10.0);
            brain.trip_over
        };
        assert!(!ends(7, "Eastport", "druid", 0.0) && ends(8, "Eastport", "druid", 0.0));
        assert!(!ends(8, "Littleport", "druid", 0.0) && !ends(8, "Eastport", "", 0.0), "these stay");
        assert!(!ends(8, "Eastport", "druid", 5.0), "it has been to the guide in vain and hunts on");
    }

    #[test]
    fn a_mage_without_mana_walks_on_past_a_rat_and_runs_from_what_can_hurt_it() {
        let bitten = |worst_hit: u32| {
            let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n", worst_hit);
            world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::ROD));
            has(&mut world, 200, 0);
            let to = brain.mover.goal();
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 1.1);
            brain.tick(&world, 1.1, &mut Vec::new());
            assert_eq!(brain.chooser.current, Some(0), "it still wants to get there");
            (brain.fleeing, brain.alarmed, to.is_some() && brain.mover.goal() == to)
        };
        assert_eq!(bitten(8), (false, false, true));
        assert!(bitten(60).0);
    }

    #[test]
    fn a_mage_that_ran_dry_does_not_stop_to_fight_for_every_drop() {
        let street = || {
            let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n", 8);
            world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::ROD));
            has(&mut world, 200, 1);
            brain.tick(&world, 1.1, &mut Vec::new());
            (brain, world)
        };
        let bitten = |brain: &mut Brain, world: &mut World, mana: u32, now: f64| {
            has(world, 200, mana);
            brain.on_events(world, &[Event::AttackedBy { id: RAT }], now);
            brain.tick(world, now, &mut Vec::new());
            brain.status.activity.starts_with("fighting back")
        };
        let (mut brain, mut world) = street();
        assert!(!bitten(&mut brain, &mut world, 4, 1.2), "one shot more, and it would be dry again");
        assert!(!brain.fleeing && brain.mover.goal().is_some(), "it walks on");
        assert!(!bitten(&mut brain, &mut world, 14, 1.3));
        assert!(bitten(&mut brain, &mut world, 15, 1.4));
        assert!(bitten(&mut brain, &mut world, 4, 1.5), "down to the last of it");
        assert!(!bitten(&mut brain, &mut world, 2, 1.6));
        // Where it gets no further it fights with what it has, and sticks to that.
        let (mut brain, mut world) = street();
        let mut fights = Vec::new();
        for tenth in 12..90 {
            fights.push(bitten(&mut brain, &mut world, 4, f64::from(tenth) / 10.0));
            assert!(!brain.fleeing, "nor does it run for a moment first");
        }
        let at = fights.iter().position(|fights| *fights).expect("it does not just stand there");
        assert!((38..46).contains(&at) && fights[at..].iter().all(|fights| *fights), "{at}: {fights:?}");
    }

    #[test]
    fn it_walks_all_the_way_to_a_free_hangout() {
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        for plan in ["stand_somewhere", "stay_in_town", "find_a_place"] {
            let walk = &behavior.plans[plan].steps[0].action;
            assert!(matches!(walk, data::Action::WalkTo { place: pieces::Place::Hangout, near: 0 }), "{plan}");
        }
    }

    #[test]
    fn it_stands_beside_an_occupied_hangout() {
        use crate::mover::{MoveState, WalkFailure};
        use crate::world::tests::stand_at;

        // There is just one booth. Ana takes it while the bot is on its way.
        let stays = |rows: &[&str], x: u16, health| {
            let knowledge = Rc::new(crate::knowledge::tests::knowledge(rows));
            let shared = Shared { knowledge, ..Shared::default() };
            let mut brain = brain_with("[plan.main]\nsteps = [{ walk_to = \"hangout\" }]\n", shared);
            let mut world = world();
            has(&mut world, health, 100);
            let spot = Position::new(103, 100, 7);
            stand_at(&mut world, Position::new(x - 1, 100, 7));
            brain.tick(&world, 1.0, &mut Vec::new());
            assert_eq!(brain.mover.errand(), Some((spot, 0)));
            stand_at(&mut world, Position::new(x, 100, 7));
            appears(&mut world, ANA, "Ana", spot);
            brain.tick(&world, 1.1, &mut Vec::new());
            assert_eq!(*brain.mover.state(), MoveState::Failed(WalkFailure::Occupied));
            brain.tick(&world, 1.2, &mut Vec::new());
            brain.status.plans_done == 1
        };
        assert!(stays(&["....L", "...##"], 102, 160));
        assert!(stays(&["....L", "...##"], 101, 160), "two tiles away is near enough");
        assert!(!stays(&["....L"], 102, 200), "in the way");
        assert!(!stays(&["..:.L", "...##"], 102, 160), "hurt and still inside");
        assert!(stays(&["..:.L", "...##"], 102, 200));
    }

    #[test]
    fn a_failed_walk_reports_the_goal_and_obstacle_without_the_activity() {
        use crate::mover::WalkFailure;

        let mut facts = Vec::new();
        for why in [WalkFailure::Doorway, WalkFailure::Circles] {
            let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n", 8);
            brain.was_at = "private words from the last step".into();
            brain.mover.fail_for_tests(why);
            brain.tick(&world, 1.1, &mut Vec::new());
            facts.append(&mut brain.shared.people.borrow_mut().facts);
        }
        let report = crate::day::from_facts(facts);
        assert!(report.contains("gave up go (doorway blocked) 1"), "{report}");
        assert!(report.contains("gave up go (going in circles) 1"), "{report}");
        assert!(!report.contains("private words"));
    }

    #[test]
    fn at_the_end_of_its_walk_it_is_not_on_its_way_any_more() {
        let there = "[plan.main]\nsteps = [{ walk_to = \"random_spot\", radius = 1 }, { idle = [60, 240] }]\n";
        let (mut brain, mut world) = in_the_street(there, 8);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::ROD));
        has(&mut world, 200, 0);
        world.pos = brain.mover.goal();
        brain.mover.arrive_for_tests();
        brain.tick(&world, 1.1, &mut Vec::new());
        let bitten = |brain: &mut Brain, now: f64| {
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], now);
            brain.tick(&world, now, &mut Vec::new());
        };
        bitten(&mut brain, 1.2);
        assert!(!brain.fleeing, "it has only just run out of mana: a moment to turn to something else");
        bitten(&mut brain, 1.2 + SETS_OUT_SECONDS);
        assert!(brain.fleeing, "it does not stand there to be bitten");
        assert_eq!(brain.chooser.current, None, "nor does it come back to stand there");
    }

    #[test]
    fn only_out_hunting_it_puts_up_with_what_its_rod_does_nothing_to() {
        use crate::world::tests::ROD;
        let runs = |hunting: bool, poor: bool, mana: u32| {
            let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", 8);
            world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(ROD));
            brain.reflexes.does_nothing_for_tests(ROD, "rat");
            brain.tick(&world, 1.1, &mut Vec::new());
            brain.plan_fights = hunting;
            // With nothing to eat, and no money for food.
            (brain.wont_mend, brain.next_evaluation) = (poor, f64::INFINITY);
            has(&mut world, 200, mana);
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 9.0);
            brain.tick(&world, 9.0, &mut Vec::new());
            brain.fleeing
        };
        assert!(runs(false, false, 100) && !runs(true, false, 100));
        assert!(!runs(true, true, 50));
        assert!(runs(true, true, 2), "it has no mana for others either, and none will come back");
    }

    #[test]
    fn a_flight_ends_a_hunt_but_not_the_way_to_a_shop() {
        let walk = "[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n";
        let bitten = |brain: &mut Brain, world: &mut World, from: u32, now: f64| {
            has(world, 40, 100);
            brain.on_events(world, &[Event::AttackedBy { id: from }], now);
            brain.tick(world, now, &mut Vec::new());
            assert!(brain.fleeing);
            brain.chooser.current == Some(0)
        };
        // Whether anything is left of its plan when it runs, badly hurt, from whoever it is.
        let goes_on = |plans: &str, leaving: bool, from: u32| {
            let (mut brain, mut world) = in_the_street(plans, 8);
            brain.making_room = leaving.then_some((0.0, None));
            bitten(&mut brain, &mut world, from, 1.1)
        };
        assert!(goes_on(walk, false, RAT));
        assert!(!goes_on("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", false, RAT));
        let hunt = format!("satisfies = {{ hunt = 1.0 }}\n[need.hunt]\nrise_per_minute = 1\n{walk}");
        assert!(!goes_on(&hunt, false, RAT), "out hunting");
        // Nothing new for whoever is asked to leave, or runs from a player.
        assert!(!goes_on(walk, true, RAT));
        assert!(!goes_on(walk, false, ANA));

        let on_the_run = || {
            let (mut brain, mut world) = in_the_street(walk, 8);
            assert!(bitten(&mut brain, &mut world, RAT, 1.1));
            (brain, world)
        };
        // Nor when that comes only while it runs from the rat.
        let (mut brain, mut world) = on_the_run();
        assert!(!bitten(&mut brain, &mut world, ANA, 1.3), "a player joins in");
        let (mut brain, world) = on_the_run();
        brain.making_room = Some((1.2, None));
        brain.tick(&world, 1.3, &mut Vec::new());
        assert_eq!((brain.fleeing, brain.chooser.current), (true, None), "asked to leave");

        // Even if it loses the rat at once, the resumed walk already knows where it ran from.
        let (mut brain, mut world) = on_the_run();
        world.creatures.get_mut(&RAT).unwrap().visible = false;
        brain.tick(&world, 1.2, &mut Vec::new());
        assert!(!brain.fleeing && hunting::feared(brain.mover.fears(), world.pos.unwrap()));

        // Rid of the rat, it goes on.
        let rid_of_it = || {
            let (mut brain, mut world) = on_the_run();
            has(&mut world, 200, 100);
            brain.tick(&world, 9.0, &mut Vec::new());
            assert!(!brain.fleeing && brain.mover.goal().is_some());
            assert!(brain.status.activity.starts_with("go > main"), "{}", brain.status.activity);
            assert_eq!(brain.status.flights, 0, "no plan has ended by it");
            (brain, world)
        };
        // But not again and again to where the rat is waiting.
        let (mut brain, mut world) = rid_of_it();
        assert!(!bitten(&mut brain, &mut world, RAT, 20.0));
        assert_eq!(brain.status.flights, 1);
        let (mut brain, mut world) = rid_of_it();
        assert!(bitten(&mut brain, &mut world, RAT, 9.0 + RAN_BEFORE_SECONDS), "that was another one");
    }

    #[test]
    fn it_goes_round_where_it_ran_for_its_life_while_there_is_another_way() {
        use crate::world::tests::{creature, stand_at};
        let (home, danger, to) = (Position::new(102, 100, 7), Position::new(112, 100, 7), Position::new(123, 100, 7));
        let after = |streets: usize| {
            let mut rows = ["..#####################.."; 10];
            rows[0] = "::T:.....................";
            rows[9] = ".........................";
            let knowledge = Rc::new(crate::knowledge::tests::knowledge(&rows[..streets]));
            let plan = format!("[plan.main]\nsteps = [{{ wait = [500, 600] }}]\n{RUNS}");
            let mut brain = brain_with(&plan, Shared { knowledge, ..Shared::default() });
            let mut world = world();
            stand_at(&mut world, danger);
            has(&mut world, 200, 100);
            brain.tick(&world, 1.0, &mut Vec::new());
            let (pos, thing) = (Position::new(113, 100, 7), creature(RAT, "Rat", true, 0));
            world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 1.1, &mut Vec::new());
            has(&mut world, 40, 100);
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 1.1);
            brain.tick(&world, 1.1, &mut Vec::new());
            assert!(brain.fleeing);
            stand_at(&mut world, home);
            brain.tick(&world, 3.0, &mut Vec::new());
            brain.tick(&world, 20.0, &mut Vec::new());
            assert!(!brain.alarmed);
            assert!(brain.mover.fears().contains(&(danger, CROWDED_REACH)));
            (brain, world)
        };
        let way = |brain: &Brain| {
            let route = brain.shared.knowledge.route_fearing(home, to, 0, 0, brain.mover.fears()).unwrap();
            assert_eq!(route.last(), Some(&to));
            route
        };
        let (mut brain, world) = after(10);
        assert!(way(&brain).iter().all(|p| p.distance(danger) > CROWDED_REACH));
        assert!(way(&after(1).0).contains(&danger), "the only way through");
        brain.tick(&world, 299.0, &mut Vec::new());
        assert!(!way(&brain).contains(&danger));
        brain.tick(&world, 302.0, &mut Vec::new());
        assert!(way(&brain).contains(&danger), "the straight way is back");
    }

    #[test]
    fn in_full_health_it_only_goes_round_what_can_hurt_it_badly() {
        let avoids = |worst_hit| {
            let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", worst_hit);
            world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::ROD));
            has(&mut world, 200, 0);
            brain.tick(&world, 1.1, &mut Vec::new());
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 9.0);
            brain.tick(&world, 9.0, &mut Vec::new());
            assert!(brain.fleeing);
            !brain.crowded.is_empty()
        };
        assert!(!avoids(8));
        assert!(avoids(110));
    }

    #[test]
    fn time_away_counts_towards_going_round_where_it_died() {
        let place = Position::new(112, 100, 7);
        let shared = Shared { death_place: Some(place), seconds_since_death: Some(120.0), ..Shared::default() };
        let mut brain = brain_with("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", shared);
        let world = world();
        brain.tick(&world, 1.0, &mut Vec::new());
        assert!(hunting::feared(brain.mover.fears(), place));
        brain.tick(&world, 181.0, &mut Vec::new());
        assert!(!hunting::feared(brain.mover.fears(), place));
    }

    /// With the behaviour files as they are: an archer has come to its hunting ground, and sees
    /// nothing there. Also gives the time.
    pub(super) fn out_hunting() -> (Brain, World, f64) {
        out_hunting_after(|_| ())
    }

    fn out_hunting_after(prepare: impl Fn(&mut Brain)) -> (Brain, World, f64) {
        use crate::world::tests::{stand_at, ARROW, BOW};
        use ot_game::{Item, Slot};
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let hunt = behavior.goals.iter().position(|goal| goal.name == "hunt");
        let shared = Shared { knowledge: Rc::new(crate::knowledge::tests::islands()), ..Shared::default() };
        let mut brain = Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared);
        brain.in_the_game_since = Some(-100.0);
        // Whatever the hour is.
        brain.stay_up(true);
        brain.needs.set(needs::Need::Hunt, 1.0);
        brain.chooser.current = hunt;
        prepare(&mut brain);
        let mut world = world();
        stand_at(&mut world, Position::new(102, 102, 7));
        has(&mut world, 200, 100);
        world.inventory[Slot::LeftHand] = Some(Item::new(BOW));
        world.inventory[Slot::Belt] = Some(Item { id: ARROW, subtype: Some(50) });
        let now = comes_to_its_ground(&mut brain, &mut world, 1.0);
        assert_eq!(brain.chooser.current, hunt);
        (brain, world, now)
    }

    /// It sets out to hunt and gets there. Gives the time.
    fn comes_to_its_ground(brain: &mut Brain, world: &mut World, mut now: f64) -> f64 {
        let end = now + 60.0;
        while !brain.plan_fights && now < end {
            brain.tick(world, now, &mut Vec::new());
            if let Some(to) = brain.mover.goal().filter(|_| brain.trip.is_some()) {
                crate::world::tests::stand_at(world, to);
            }
            now += 0.5;
        }
        assert!(brain.plan_fights, "it hunts: {}", brain.status.activity);
        now
    }

    #[test]
    fn only_its_own_prey_counts_when_several_monsters_fall() {
        let (mut brain, mut world) = among_snakes(false);
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
        let here = world.pos.unwrap();
        appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(RAT));
        appears(&mut world, RAT + 1, "Worm", here.offset(-2, 0).unwrap());
        let mut events = Vec::new();
        for id in [RAT, RAT + 1] {
            world.apply(ot_game::Report::CreatureHealth { id, percent: 0 }, 2.0, &mut events);
        }
        brain.on_events(&world, &events, 2.0);
        assert_eq!(brain.trip_prey, HashSet::from(["snake".into()]));
    }

    #[test]
    fn a_short_fight_counts_even_without_a_kill_but_an_empty_cave_does_not() {
        let (mut brain, mut world) = among_snakes(false);
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
        let ground = brain.trip.unwrap();
        let pull = |b: &Brain| b.shared.people.borrow().recent_prey.pull(&b.shared.knowledge.grounds[ground]);
        brain.track_hunt(&world, 0.0);
        brain.trip_over = true;
        brain.track_hunt(&world, 300.0);
        assert_eq!(pull(&brain), 1.0);

        brain.trip_over = false;
        let here = world.pos.unwrap();
        appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
        brain.tick(&world, 301.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(RAT));
        let mut events = Vec::new();
        world.apply(ot_game::Report::CreatureHealth { id: RAT, percent: 80 }, 302.0, &mut events);
        brain.on_events(&world, &events, 302.0);
        brain.trip_over = true;
        brain.track_hunt(&world, 303.0);
        assert_eq!(pull(&brain), 0.875);
    }

    #[test]
    fn it_counts_only_what_it_earns_on_each_ground() {
        use pack::tests::{items, COIN};
        let (mut brain, mut world) = among_snakes(false);
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
        world.set_items_for_tests(Rc::new(items()));
        let purse = |gold| Some(ot_game::Item { id: COIN, subtype: Some(gold) });
        let first = world.pos.unwrap();
        world.inventory[ot_game::Slot::Belt] = purse(5);
        world.stats.experience = 200;
        brain.track_hunt(&world, 1.0);
        world.stats.experience += 300;
        world.inventory[ot_game::Slot::Belt] = purse(55);
        let k = &brain.shared.knowledge;
        let next = k.grounds.iter().position(|g| k.city_index(g.center) == Some(1)).unwrap();
        let second = k.grounds[next].center;
        brain.trip = Some(next);
        brain.track_hunt(&world, 601.0);
        world.stats.experience += 100;
        crate::world::tests::stand_at(&mut world, second);
        brain.track_hunt(&world, 661.0);
        world.stats.experience += 40;
        brain.trip_over = true;
        brain.track_hunt(&world, 961.0);
        let people = brain.shared.people.borrow();
        let hunts = people.grounds();
        assert_eq!((hunts[&first].experience, hunts[&first].gold), (30.0, 5.0));
        assert_eq!((hunts[&second].experience, hunts[&second].gold), (8.0, 0.0));
        assert_eq!(people.recent_prey.pull(&brain.shared.knowledge.grounds[next]), 0.875, "two visits on one trip");
    }

    #[test]
    fn a_death_does_not_take_away_what_the_hunt_earned() {
        use pack::tests::{items, COIN, SWORD};
        for (ticks, experience) in [(1, 3900), (3, 4100)] {
            let (mut brain, mut world) = among_snakes(false);
            Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
            world.set_items_for_tests(Rc::new(items()));
            world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(SWORD));
            let purse = |gold| Some(ot_game::Item { id: COIN, subtype: Some(gold) });
            world.inventory[ot_game::Slot::Belt] = purse(5);
            world.stats.experience = 4000;
            brain.track_hunt(&world, 0.0);
            world.stats.experience += 600;
            world.stats.level = 9;
            brain.track_hunt(&world, 290.0);
            world.inventory[ot_game::Slot::Belt] = purse(55);
            brain.on_events(&world, &[], 295.0);

            // The server takes its share before it tells the bot it died.
            let loss = PlayerStats { experience, level: 8, ..world.stats };
            let mut events = Vec::new();
            world.apply(ot_game::Report::Stats(loss), 296.0, &mut events);
            world.inventory[ot_game::Slot::Belt] = None;
            brain.on_events(&world, &events, 296.0);
            for tick in (1..=ticks).rev() {
                brain.tick(&world, 300.0 - f64::from(tick), &mut Vec::new());
            }
            brain.on_events(&world, &[Event::Died], 300.0);
            let hunts = brain.shared.people.borrow().grounds()[&world.pos.unwrap()];
            assert_eq!((hunts.experience, hunts.gold, hunts.died_level), (120.0, 10.0, 9));
        }
    }

    #[test]
    fn a_short_hunt_on_the_mainland_counts_for_boredom_and_death_but_not_earnings() {
        for island in [false, true] {
            let (mut brain, mut world) = among_snakes(island);
            Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
            brain.track_hunt(&world, 1.0);
            world.stats.experience += 300;
            brain.on_events(&world, &[Event::Died], 121.0);
            let people = brain.shared.people.borrow();
            assert_eq!(people.recent_prey.pull(&brain.shared.knowledge.grounds[0]), if island { 1.0 } else { 0.875 });
            if island {
                assert!(people.grounds().is_empty());
            } else {
                let hunts = people.grounds()[&world.pos.unwrap()];
                assert_eq!(hunts.died_level, 8);
                assert!(hunts.died_at > 0);
                assert_eq!((hunts.earned_at, hunts.experience, hunts.gold), (0, 0.0, 0.0));
            }
        }
    }

    #[test]
    fn a_death_can_end_a_hunt_without_counting_against_the_ground() {
        for player in [false, true] {
            let (mut brain, mut world) = among_snakes(false);
            Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
            let center = world.pos.unwrap();
            brain.track_hunt(&world, 0.0);
            world.stats.experience += 100;
            if player {
                brain.last_blow = Some((299.0, CreatureKind::Player, "Ana".into()));
            } else {
                world.pos = Some(brain.shared.knowledge.cities()[0].temple);
                brain.last_blow = Some((299.0, CreatureKind::Monster, "Snake".into()));
            }
            brain.on_events(&world, &[Event::Died], 300.0);
            brain.trip = None;
            assert_eq!(brain.shared.people.borrow().grounds()[&center].died_at, 0);
            assert_eq!(brain.hunt_to_tell(&world, 301.0).unwrap().0, talk::Hunt::Died);
        }
    }

    #[test]
    fn a_monsters_last_blow_counts_against_the_ground_but_a_players_does_not() {
        for (id, name, by) in [(ANA, "Ana", "Ana"), (RAT, "Rat", "a rat")] {
            let (mut brain, mut world) = among_snakes(false);
            Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
            let here = world.pos.unwrap();
            appears(&mut world, id, name, here.offset(-1, 0).unwrap());
            let text = format!("You lose 12 hitpoints due to an attack by {by}.");
            brain.on_events(&world, &[Event::Message { class: Notice::Event, text }, Event::Died], 1.0);
            let people = brain.shared.people.borrow();
            assert!(matches!(people.facts.last(), Some(Fact::Died(Some((_, killer)))) if killer == name));
            assert_eq!(people.grounds().get(&here).is_some_and(|h| h.died_at > 0), id == RAT);
        }
    }

    #[test]
    fn a_death_while_disconnected_does_not_count_against_the_ground() {
        let (mut brain, world) = among_snakes(false);
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
        let last = absence::Seen::of(&world).unwrap();
        assert_eq!(brain.ground_at(last.pos), Some(last.pos));
        brain.died_unseen(&last, 1.0);
        assert!(brain.shared.people.borrow().grounds().is_empty());
        assert_eq!(brain.shared.death_place, Some(last.pos));
    }

    #[test]
    fn running_from_a_player_does_not_count_against_the_ground() {
        let (mut brain, mut world, now) = out_hunting();
        let here = world.pos.unwrap();
        has(&mut world, 20, 100);
        appears(&mut world, ANA, "Ana", here.offset(-1, 0).unwrap());
        brain.on_events(&world, &[Event::AttackedBy { id: ANA }], now);
        brain.tick(&world, now, &mut Vec::new());
        assert!(brain.fleeing && brain.reflexes.runs_for_life);
        assert!(brain.shared.people.borrow().grounds().is_empty());
    }

    #[test]
    fn it_remembers_running_for_its_life_but_not_for_lack_of_mana_or_arrows() {
        use crate::world::tests::ROD;
        use ot_game::{Item, Slot};
        for (health, wand) in [(20, false), (200, true), (200, false)] {
            let (mut brain, mut world, now) = out_hunting();
            let here = world.pos.unwrap();
            let center = brain.hunting_ground().unwrap().center;
            if wand {
                world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
            }
            if health == 200 {
                world.inventory[Slot::Belt] = None;
            }
            has(&mut world, health, if wand { 0 } else { 100 });
            appears(&mut world, RAT, "Dragon", here.offset(-1, 0).unwrap());
            brain.on_events(&world, &[Event::AttackedBy { id: RAT }], now);
            brain.tick(&world, now, &mut Vec::new());
            assert!(brain.fleeing, "health {health}, wand {wand}");
            let hunts = brain.shared.people.borrow().grounds().get(&center).copied().unwrap_or_default();
            assert_eq!(hunts.ran_at > 0, health == 20);
            assert_eq!(hunts.ran_level, if health == 20 { 8 } else { 0 });
        }
    }

    #[test]
    fn a_ground_that_soon_drains_a_mage_counts_like_one_it_ran_from() {
        let drained_after = |seconds: f64| {
            let (mut brain, mut world) = back_from_a_flight(crate::world::tests::ROD, false);
            has(&mut world, 200, 100);
            let now = comes_to_its_ground(&mut brain, &mut world, 1.0) + seconds;
            let middle = brain.trip.map(|i| brain.shared.knowledge.grounds[i].center);
            has(&mut world, 200, 10);
            let long_ago = (Position::new(1, 1, 7), now - 1.0);
            brain.ran_from.push(long_ago);
            brain.tick(&world, now, &mut Vec::new());
            assert!(brain.trip_over, "{}", brain.status.activity);
            assert!(brain.ran_from == [long_ago] || !brain.ran_from.contains(&long_ago), "it piles up");
            brain.ran_from.iter().any(|(place, until)| Some(*place) == middle && *until > now)
        };
        assert!(drained_after(90.0));
        assert!(!drained_after(900.0), "a hunt like any other");
    }

    #[test]
    fn a_hunt_that_is_too_much_for_it_says_nothing_about_its_mana() {
        let (mut brain, mut world) = back_from_a_flight(crate::world::tests::ROD, false);
        has(&mut world, 200, 100);
        let now = comes_to_its_ground(&mut brain, &mut world, 1.0) + 90.0;
        // Out of mana, and at the same moment too weak for the place.
        has(&mut world, 10, 10);
        (world.stats.max_health, world.stats.level) = (10, 0);
        brain.next_evaluation = f64::INFINITY;
        brain.tick(&world, now, &mut Vec::new());
        let news = brain.news().join("; ");
        assert!(news.contains("not up to this place any more"), "{news}");
        assert!(brain.trip_over && brain.ran_from.is_empty(), "{:?}", brain.ran_from);
    }

    #[test]
    fn the_other_half_of_a_cave_is_no_way_out_of_it() {
        let last_resort = |tiles: u16| {
            let (mut brain, _, _) = out_hunting_after(|brain| {
                let knowledge = Rc::clone(&brain.shared.knowledge);
                brain.ran_from = knowledge.grounds.iter().map(|ground| (ground.center, 9999.0)).collect();
                brain.ran_from.iter_mut().for_each(|(place, _)| place.y += tiles);
            });
            brain.news().iter().any(|line| line.ends_with(", with nowhere else to go"))
        };
        // Two grounds of one cave on the same floor.
        assert!(last_resort(15));
        assert!(!last_resort(60));
    }

    #[test]
    fn it_says_where_it_goes_hunting_and_when_it_has_no_choice() {
        let told = |prepare: fn(&mut Brain)| {
            let (mut brain, _, _) = out_hunting_after(prepare);
            let ground = brain.shared.knowledge.grounds[brain.trip.unwrap()].center;
            let first = format!("chooses the hunting ground at {}, {}, {} (snake)", ground.x, ground.y, ground.z);
            let story =
                brain.stories().into_iter().find(|story| story.log.starts_with(first.as_str())).expect("the hunt");
            let why = story.log[first.len()..].to_string();
            let town = brain.shared.knowledge.area(ground).unwrap();
            let event = story.at(None);
            assert_eq!(event.text, format!("hunts snake near {town}{why}"));
            assert_eq!(event.detail, Some(format!("{first}{why}")));
            why
        };
        assert_eq!(told(|_| ()), "");
        let ran_from_all = |brain: &mut Brain| {
            let knowledge = Rc::clone(&brain.shared.knowledge);
            brain.ran_from = knowledge.grounds.iter().map(|ground| (ground.center, 9999.0)).collect();
        };
        assert_eq!(told(ran_from_all), ", with nowhere else to go");
        let went_well = |brain: &mut Brain| {
            let mut people = brain.shared.people.borrow_mut();
            let now = crate::wardrobe::today();
            for ground in &brain.shared.knowledge.grounds {
                let gain = if ground.center.x < 126 { 100.0 } else { 10.0 };
                people.hunted_at(ground.center, |h| h.earned(gain, gain, 0.25, now));
            }
        };
        assert_eq!(told(went_well), ", went well there last time");
    }

    /// The last arrow is shot, and the bot looks every second at what else there is to do.
    #[test]
    fn the_way_home_from_a_hunt_outlives_the_last_arrow_and_a_flight() {
        use crate::world::tests::creature;
        let (mut brain, mut world, mut now) = out_hunting();
        let hunt = brain.chooser.current;
        world.inventory[ot_game::Slot::Belt] = None;
        brain.next_evaluation = 0.0;
        for _ in 0..8 {
            brain.tick(&world, now, &mut Vec::new());
            assert!(brain.trip_over && brain.chooser.current == hunt, "at {now}: {}", brain.status.reason);
            now += 1.0;
        }
        // Something nobody knows comes along: it runs, and then goes on home.
        let beside = world.pos.and_then(|here| here.step(ot_game::Direction::East)).unwrap();
        let thing = creature(RAT, "Dragon", true, 0);
        world.apply(ot_game::Report::TileAdd { pos: beside, stack_pos: 1, thing }, now, &mut Vec::new());
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], now);
        brain.tick(&world, now, &mut Vec::new());
        assert!(brain.fleeing);
        while brain.fleeing && now < 120.0 {
            assert!(brain.trip_over && brain.chooser.current == hunt, "at {now}: {}", brain.status.reason);
            now += 1.0;
            brain.tick(&world, now, &mut Vec::new());
        }
        assert!(!brain.fleeing && brain.trip_over && brain.chooser.current == hunt, "{}", brain.status.reason);
        assert_eq!(brain.status.flights, 0);
    }

    /// A bot on its way to the snakes, with these in sight, of whom the first stands in the
    /// passage one tile wide that is the only way there. None of them has struck.
    fn on_the_way_past(foes: &[(&str, u16)], passage: char) -> (Brain, World) {
        use ot_data::monsters::{Attack, Monster, Monsters};
        let middle = format!("#T::::...{passage}{}s.s.s{}x.r.#", ".".repeat(26), ".".repeat(30));
        let side = format!("#:::::####{}#", ".".repeat(65));
        let rows: [&str; 5] = [&"#".repeat(76), &side, &middle, &side, &"#".repeat(48)];
        let mut monsters = Monsters::default();
        for (name, health, max_damage) in [("Snake", 15, 8), ("Rat", 15, 0), ("Mystery Beast", 400, 60)] {
            let bite = Attack { name: "melee".into(), interval_ms: 2000, chance: 100, max_damage, ..Attack::default() };
            let (name, attacks) = (name.to_string(), vec![bite]);
            monsters.add(Monster { name, health, experience: 10, attacks, ..Monster::default() });
        }
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let hunt = behavior.goals.iter().position(|goal| goal.name == "hunt");
        let mut knowledge = crate::knowledge::tests::knowledge_with(&rows, &monsters);
        let spell = |words: &str, level: u32, mana: u32| ot_data::Spell {
            words: words.into(),
            vocations: vec!["druid".into()],
            restores_health: true,
            self_target: true,
            level,
            mana,
            ..Default::default()
        };
        knowledge.healing = vec![spell("exura", 1, 10), spell("exura gran", 8, 30), spell("exura vita", 30, 80)];
        knowledge.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let knowledge = Rc::new(knowledge);
        let snakes = knowledge.grounds.iter().position(|g| g.monsters.iter().any(|(name, _)| name == "Snake"));
        let shared = Shared { knowledge, ..Shared::default() };
        let mut brain = Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared);
        brain.in_the_game_since = Some(-100.0);
        brain.stay_up(true);
        brain.needs.set(needs::Need::Hunt, 1.0);
        (brain.chooser.current, brain.trip) = (hunt, snakes);
        let mut world = world();
        crate::world::tests::stand_at(&mut world, Position::new(106, 102, 7));
        has(&mut world, 200, 100);
        let club = ot_game::Item::new(crate::world::tests::CLUB);
        world.inventory[ot_game::Slot::LeftHand] = Some(club);
        for (i, (name, x)) in foes.iter().enumerate() {
            appears(&mut world, RAT + i as u32, name, Position::new(*x, 102, 7));
        }
        (brain, world)
    }

    pub(super) fn appears(world: &mut World, id: u32, name: &str, pos: Position) {
        let thing = crate::world::tests::creature(id, name, true, 0);
        world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
    }

    fn moves(world: &mut World, from: (u16, u16), to: (u16, u16)) {
        let (from, to) = (Position::new(from.0, from.1, 7), Position::new(to.0, to.1, 7));
        world.apply(ot_game::Report::CreatureMove { from, stack_pos: 1, to }, 0.0, &mut Vec::new());
    }

    /// What it does in these seconds. It gets where it steps.
    fn does(brain: &mut Brain, world: &mut World, seconds: std::ops::Range<u32>) -> Vec<Deed> {
        let mut all = Vec::new();
        for quarter in seconds.start * 4..seconds.end * 4 {
            let (now, mut out, mut events) = (f64::from(quarter) * 0.25, Vec::new(), Vec::new());
            brain.tick(world, now, &mut out);
            let steps = out.iter().filter_map(|deed| if let Deed::Walk(dir) = deed { Some(*dir) } else { None });
            for dir in steps {
                let from = world.pos.unwrap();
                let to = from.step(dir).unwrap();
                world.begin_frame();
                world.apply(ot_game::Report::CreatureMove { from, stack_pos: 1, to }, now, &mut events);
                world.pos = Some(to);
                world.end_frame(&mut events);
            }
            brain.on_events(world, &events, now);
            all.extend(out);
        }
        all
    }

    #[test]
    fn what_stands_in_the_only_way_to_the_hunt_is_fought_unless_it_never_bites() {
        let fights = |foes: &[(&str, u16)], passage: char| {
            let (mut brain, mut world) = on_the_way_past(foes, passage);
            does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT))
        };
        assert!(fights(&[("Snake", 109)], '.'), "there is no other way to where it is going");
        assert!(!fights(&[("Rat", 109)], '.'), "a town's cat has done nobody any harm");
        assert!(!fights(&[("Snake", 109)], ':'), "nothing can be done to it in there");
        let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
        let fire = ot_game::Thing::Item(ot_game::Item::new(crate::world::tests::FIRE));
        let pos = Position::new(109, 102, 7);
        world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing: fire }, 0.0, &mut Vec::new());
        let does = does(&mut brain, &mut world, 1..7);
        assert!(!does.contains(&Deed::Attack(RAT)), "the fire would still be there");
        assert!(!fights(&[("Snake", 109), ("Mystery Beast", 111)], '.'), "it would have both of them at it");
        assert!(fights(&[("Snake", 109), ("Rat", 111)], '.'), "the other one does not count");
    }

    #[test]
    fn on_the_way_home_it_clears_the_passage_unless_the_monster_is_somebody_elses() {
        let fights = |name: &str, player: bool| {
            let (mut brain, mut world) = on_the_way_past(&[], '.');
            crate::world::tests::stand_at(&mut world, Position::new(110, 102, 7));
            brain.trip_over = true;
            brain.gets_out = Some(0.0);
            brain.mover.go(Position::new(105, 102, 7), 0, 0.0);
            appears(&mut world, RAT, name, Position::new(109, 102, 7));
            if player {
                appears(&mut world, ANA, "Ana", Position::new(110, 101, 7));
                world.creatures.get_mut(&RAT).unwrap().health_percent = 60;
            }
            does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT))
        };
        assert!(fights("Snake", false));
        assert!(!fights("Mystery Beast", false), "it is too strong");
        assert!(!fights("Snake", true), "she is fighting it");
    }

    #[test]
    fn what_stands_in_the_only_way_is_left_to_any_player_in_sight() {
        let fights = |x: u16, health: u8| {
            let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
            appears(&mut world, ANA, "Ana", Position::new(x, 101, 7));
            world.creatures.get_mut(&RAT).unwrap().health_percent = health;
            does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT))
        };
        assert!(!fights(110, 100), "she is at that one");
        assert!(!fights(111, 60), "she shoots at it");
        assert!(!fights(111, 100), "it may be hers");
        // She comes when the fight has begun.
        let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
        assert!(does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT)));
        appears(&mut world, ANA, "Ana", Position::new(111, 101, 7));
        does(&mut brain, &mut world, 7..8);
        assert_eq!(brain.reflexes.target(), None);
        // Unless she goes along with the bot.
        let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
        appears(&mut world, ANA, "Ana", Position::new(111, 101, 7));
        does(&mut brain, &mut world, 1..5);
        let hunter = hunting::Hunter { courage: brain.behavior.courage, ..hunting::tests::novice() };
        let (knowledge, mover) = (&brain.shared.knowledge, &brain.mover);
        let eye = clearing::Eye { world: &world, knowledge, mover, hunter: &hunter, now: 5.0 };
        assert_eq!(clearing::Clearing::default().tick(&eye, |name| name == "Ana"), Some(RAT));
    }

    #[test]
    fn it_fights_for_the_way_or_makes_way_and_never_both() {
        let does = |who: &str, player_beside_it: bool| {
            let (mut brain, mut world) = on_the_way_past(&[(who, 109)], '.');
            if player_beside_it {
                appears(&mut world, ANA, "Ana", Position::new(110, 101, 7));
            }
            let fights = does(&mut brain, &mut world, 1..14).contains(&Deed::Attack(RAT));
            (fights, brain.notes.iter().any(|note| note.log.starts_with("steps aside")))
        };
        assert_eq!(does("Snake", false), (true, false));
        assert_eq!(does("Snake", true), (false, true));
        assert_eq!(does("Rat", false), (false, true));
        // Nor while it is after one that strikes from behind a cat.
        let (mut brain, mut world) = on_the_way_past(&[("Rat", 109), ("Snake", 112)], '.');
        for second in 1..20 {
            brain.on_events(&world, &[Event::AttackedBy { id: RAT + 1 }], f64::from(second));
            self::does(&mut brain, &mut world, second..second + 1);
        }
        assert_eq!(brain.reflexes.target(), Some(RAT + 1));
        assert!(!brain.notes.iter().any(|note| note.log.starts_with("steps aside")), "{:?}", brain.notes);
    }

    #[test]
    fn what_never_bites_is_fought_too_when_it_shuts_the_bot_in() {
        // One before it and one behind it: no room to make way.
        let fights = |player: bool, seconds: std::ops::Range<u32>| {
            let (mut brain, mut world) = on_the_way_past(&[], '.');
            crate::world::tests::stand_at(&mut world, Position::new(108, 102, 7));
            appears(&mut world, RAT, "Rat", Position::new(109, 102, 7));
            appears(&mut world, RAT + 1, "Rat", Position::new(107, 102, 7));
            if player {
                appears(&mut world, ANA, "Ana", Position::new(111, 101, 7));
            }
            // Whichever is in the way to where it wants to go by then.
            let does = does(&mut brain, &mut world, seconds);
            let fights = [RAT, RAT + 1].iter().any(|id| does.contains(&Deed::Attack(*id)));
            (fights, format!("{:?}, {does:?}", brain.notes))
        };
        assert!(!fights(false, 1..6).0, "first it waits whether they go");
        let (fought, what) = fights(false, 1..60);
        assert!(fought, "{what}");
        assert!(!fights(true, 1..60).0, "it may be hers");
    }

    #[test]
    fn a_fight_for_the_way_ends_when_the_way_is_open() {
        let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
        assert!(does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT)));
        moves(&mut world, (109, 102), (111, 101));
        let after = does(&mut brain, &mut world, 7..11);
        assert_eq!(brain.reflexes.target(), None);
        assert!(after.contains(&Deed::Attack(0)) && !after.contains(&Deed::Attack(RAT)), "{after:?}");
        assert!(after.iter().any(|deed| matches!(deed, Deed::Walk(_))), "on it goes: {after:?}");
        // One that has struck is another matter.
        let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
        does(&mut brain, &mut world, 1..7);
        moves(&mut world, (109, 102), (111, 101));
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 7.0);
        does(&mut brain, &mut world, 7..11);
        assert_eq!(brain.reflexes.target(), Some(RAT));
    }

    #[test]
    fn it_fights_for_one_way_for_two_minutes_in_all_whoever_closes_it() {
        let (brain, mut world) = on_the_way_past(&[], '.');
        let hunter = hunting::Hunter { courage: brain.behavior.courage, ..hunting::tests::novice() };
        let (knowledge, mut mover) = (&brain.shared.knowledge, Mover::new(Rc::clone(&brain.shared.knowledge)));
        let mut clearing = clearing::Clearing::default();
        let mut fights = Vec::new();
        for second in 0..900_u32 {
            // Two of them take turns every five seconds, and one or the other is hurt now and then.
            crate::world::tests::stand_at(&mut world, Position::new(108, 102, 7));
            let id = RAT + second / 5 % 2;
            appears(&mut world, id, "Snake", Position::new(109, 102, 7));
            world.creatures.get_mut(&id).unwrap().health_percent = 100 - (second % 7) as u8;
            if second == 0 {
                mover.go(Position::new(111, 102, 7), 0, 0.0);
                for tick in 0..15 {
                    mover.tick(&world, f64::from(tick) * 0.1, &mut Rng::seeded(5), &mut Vec::new());
                }
            }
            let now = f64::from(second);
            let eye = clearing::Eye { world: &world, knowledge, mover: &mover, hunter: &hunter, now };
            if clearing.tick(&eye, |_| false).is_some() {
                fights.push(second);
            }
        }
        assert_eq!(fights, (0..120).chain(719..839).collect::<Vec<u32>>());
    }

    #[test]
    fn a_fight_for_the_way_is_over_when_it_leaves_the_game_or_runs() {
        let begun = || {
            let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
            assert!(does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT)));
            appears(&mut world, ANA, "Ana", Position::new(111, 101, 7));
            (brain, world)
        };
        let (mut brain, world) = begun();
        let mut out = Vec::new();
        brain.leave(&mut out);
        for tick in 0..100 {
            brain.survive(&world, 7.0 + f64::from(tick) * 0.1, &mut out);
        }
        assert!(!out.contains(&Deed::Attack(RAT)), "it may be hers: {out:?}");
        // Dead, it has no enemies left either.
        let (mut brain, world) = begun();
        brain.reflexes.on_events(&[Event::Died], world.rules, 7.0);
        assert!(brain.reflexes.monsters_attacking(&brain.behavior.reflexes, &world, 7.0).is_empty());
        // On the run it is after nobody for the sake of the way.
        let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
        does(&mut brain, &mut world, 1..7);
        brain.fleeing = true;
        brain.tick(&world, 7.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), None);
    }

    const HAM: u16 = 3582;

    /// A bot that got away with some mana left, where something to eat is known, with the
    /// behaviour files as they are and more wish to hunt than for anything else.
    fn back_from_a_flight(arms: u16, food: bool) -> (Brain, World) {
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let mut knowledge = crate::knowledge::tests::islands();
        knowledge.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let shared = Shared { knowledge: Rc::new(knowledge), ..Shared::default() };
        let mut brain = Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared);
        brain.in_the_game_since = Some(-100.0);
        brain.stay_up(true);
        brain.needs.set(needs::Need::Hunt, 1.0);
        // It never was down to its last.
        brain.drained = false;
        let mut world = world();
        crate::world::tests::stand_at(&mut world, Position::new(102, 102, 7));
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(arms));
        world.inventory[ot_game::Slot::Belt] = food.then(|| ot_game::Item::new(HAM));
        (brain, world)
    }

    fn hunts(brain: &Brain) -> bool {
        brain.chooser.current.is_some_and(|goal| brain.behavior.goals[goal].name == "hunt")
    }

    #[test]
    fn a_mage_sets_out_with_its_mana_back_and_hunts_on_with_less() {
        use crate::world::tests::{CLUB, ROD};
        let goes = |arms: u16, hunting: bool, mana: u32| {
            let (mut brain, mut world) = back_from_a_flight(arms, true);
            let hunt = brain.behavior.goals.iter().position(|goal| goal.name == "hunt");
            brain.chooser.current = hunt.filter(|_| hunting);
            has(&mut world, 200, mana);
            brain.tick(&world, 1.0, &mut Vec::new());
            hunts(&brain)
        };
        assert!(goes(ROD, false, 95), "as good as back");
        assert!(!goes(ROD, false, 60), "that hunt would be over in minutes");
        assert!(goes(ROD, true, 60), "one that has begun goes on");
        assert!(goes(CLUB, false, 60), "a blade needs no mana");
    }

    /// For how many minutes a mage with 60 of 100 mana stays in a town with a shop before it
    /// hunts, with so much ham on it and so much gold in the bank, and how often it has
    /// eaten by then. Its mana comes back only for a while after a meal, and what it buys
    /// it pays for. `None`: not within an hour.
    fn waits_for_its_mana(bag: bool, ham: u8, gold: u32) -> Option<(f64, u32)> {
        in_town(crate::world::tests::ROD, bag, ham, gold).0
    }

    const HAM_PRICE: u32 = 8;
    const POTION_PRICE: u32 = 56;

    /// A bot in a town whose one shop sells these things for so much, with this in its hand
    /// and so much gold in the bank. Its last mana potion is just gone.
    fn beside_a_shop(arms: u16, bag: bool, gold: u32, wares: &[(u16, u32)]) -> (Brain, World) {
        use ot_data::monsters::{Attack, Monster, Monsters};
        let rows = [
            "##############################",
            "#:::::.......................#",
            "#:T:::..N............s..s..s.#",
            "#:::::.......................#",
            "##############################",
        ];
        let bite = Attack { name: "melee".into(), interval_ms: 2000, chance: 100, max_damage: 8, ..Attack::default() };
        let snake =
            Monster { name: "Snake".into(), health: 15, experience: 10, attacks: vec![bite], ..Monster::default() };
        let mut monsters = Monsters::default();
        monsters.add(snake);
        let mut town = crate::knowledge::tests::knowledge_with(&rows, &monsters);
        town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let wares = wares.iter().map(|&(item, charges)| ot_data::npcs::Ware { item, charges, pays: 0 });
        town.learn_wares("Rashid", wares.collect());
        let (mut brain, mut world) = back_from_a_flight(arms, false);
        if arms == crate::world::tests::ROD {
            brain.shared.vocation = "druid".into();
            brain.pack.set_vocation("druid");
        }
        brain.shared.knowledge = Rc::new(town);
        brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
        brain.pack.shops.learn_balance(gold, 0.0);
        brain.reflexes.refused.insert("mana potion".into(), 1e9);
        if bag {
            brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
            world.inventory[ot_game::Slot::Back] = Some(ot_game::Item::new(crate::world::tests::OLD_SHOE));
            world.containers.insert(0, crate::world::Container { capacity: 20, ..Default::default() });
        }
        world.stats.free_capacity = 100_000;
        (brain, world)
    }

    fn short_of_gold(vocation: &str, weapon: u16) -> (Brain, World) {
        use crate::world::tests::{ARROW, MANA_POTION, POTION};
        use ot_data::npcs::Ware;
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let mut town = hunting::tests::road_to_a_snake();
        town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
        let prices = [(HAM, HAM_PRICE), (POTION, POTION_PRICE), (MANA_POTION, POTION_PRICE), (ARROW, 3)];
        town.learn_wares("Rashid", prices.map(|(item, charges)| Ware { item, charges, pays: 0 }).into());
        let shared = Shared {
            knowledge: Rc::new(town),
            vocation: vocation.into(),
            temperament: Some("friendly".into()),
            ..Shared::default()
        };
        shared.savings.set(Some(0));
        let personality = Personality { brave: 0.3, greedy: 0.3, social: 0.8, lazy: 0.6, patient: 0.7 };
        let mut brain = Brain::new(Rc::new(behavior), personality, Vec::new(), Rng::seeded(7), shared);
        brain.in_the_game_since = Some(-100.0);
        brain.stay_up(true);
        brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
        brain.needs.set(needs::Need::Hunt, 0.97);
        let mut world = world();
        crate::world::tests::stand_at(&mut world, Position::new(102, 102, 7));
        world.stats = PlayerStats {
            level: 16,
            health: 225,
            max_health: 225,
            mana: 330,
            max_mana: 330,
            free_capacity: 100_000,
            ..PlayerStats::default()
        };
        world.inventory[ot_game::Slot::Back] = Some(ot_game::Item::new(pack::tests::BACKPACK));
        world.containers.insert(0, crate::world::Container { capacity: 20, ..Default::default() });
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(weapon));
        world.inventory[ot_game::Slot::Belt] = Some(ot_game::Item { id: HAM, subtype: Some(4) });
        (brain, world)
    }

    #[test]
    fn a_well_supplied_druid_hunts_even_when_it_can_only_afford_ham() {
        use crate::world::tests::{MANA_POTION, ROD};
        for coins in [22, 43] {
            let (mut brain, mut world) = short_of_gold("druid", ROD);
            let mut items = world.items().clone();
            items.set_name(pack::tests::COIN, "gold coin");
            world.set_items_for_tests(Rc::new(items));
            let bag = &mut world.containers.get_mut(&0).unwrap().items;
            bag.push(ot_game::Item { id: pack::tests::COIN, subtype: Some(coins) });
            bag.push(ot_game::Item { id: MANA_POTION, subtype: Some(10) });
            brain.tick(&world, 1.0, &mut Vec::new());
            assert!(brain.errand && !brain.needy, "four ham is half a supply");
            assert!(hunts(&brain), "{:?}", brain.status.scores);
        }
    }

    #[test]
    fn a_knight_hunts_without_potions_but_not_badly_hurt() {
        for health in [30, 225] {
            let (mut brain, mut world) = short_of_gold("knight", crate::world::tests::CLUB);
            world.stats.health = health;
            brain.tick(&world, 1.0, &mut Vec::new());
            assert_eq!(hunts(&brain), health == 225);
        }
    }

    #[test]
    fn a_mage_hunts_without_mana_potions_but_not_without_mana() {
        for mana in [0, 330] {
            let (mut brain, mut world) = short_of_gold("sorcerer", crate::world::tests::ROD);
            world.stats.mana = mana;
            brain.tick(&world, 1.0, &mut Vec::new());
            assert_eq!(hunts(&brain), mana > 0);
        }
    }

    #[test]
    fn a_penniless_paladin_can_hunt_the_snake_after_putting_the_empty_bow_away() {
        use crate::world::tests::BOW;
        let (mut brain, mut world) = short_of_gold("paladin", BOW);
        let mut out = Vec::new();
        assert_eq!(brain.pack.kit(&world, &brain.shared.knowledge).armed, pack::Armed::Empty);
        brain.pack.tick(&world, 1.0, &mut brain.rng, &mut out);
        let stow = out.iter().find(|d| matches!(d, Deed::MoveThing { item_id: BOW, .. })).unwrap();
        pack::tests::carry_out(stow, &mut world.inventory, &mut world.containers.get_mut(&0).unwrap().items);
        assert_eq!(brain.pack.kit(&world, &brain.shared.knowledge).armed, pack::Armed::Not);
        brain.tick(&world, 3.0, &mut Vec::new());
        assert!(hunts(&brain), "{:?}", brain.status.scores);
    }

    #[test]
    fn after_starting_up_it_counts_the_armour_in_the_bag_once() {
        use crate::knowledge::PlaceKind;
        use ot_data::npcs::Ware;
        use ot_game::{Item, Slot};

        let (chain, rope) = (21, 22);
        let mut world = world();
        let mut items = world.items().clone();
        items.set_name(chain, "chain armor");
        items.set_name(rope, "rope");
        let potion = items.id_of("mana potion").unwrap();
        world.set_items_for_tests(Rc::new(items));
        let here = Position::new(102, 102, 7);
        crate::world::tests::stand_at(&mut world, here);
        let mut town = crate::knowledge::tests::knowledge(&["#######", "#..T..#", "#.....#", "#..N..#", "#######"]);
        let dealer = town.places_of(PlaceKind::Shop, here)[0].name.clone();
        town.learn_wares(&dealer, [chain, rope, potion].map(|item| Ware { item, charges: 0, pays: 20 }).into());
        let shared = Shared { knowledge: Rc::new(town), ..Shared::default() };
        let plan = "[plan.main]\nsteps = [{ wait = 600 }]\n[pack.loot]\nworth = 20\nkeep = [\"rope\"]\n\
                    [reflex.heal]\nbelow = 0.5\nmana_potions = [{ name = \"mana potion\", level = 0, vocations = [] }]";
        let mut brain = brain_with(plan, shared.clone());
        has(&mut world, 200, 100);
        world.inventory[Slot::Back] = Some(Item::new(crate::world::tests::OLD_SHOE));
        let items = [chain, rope, chain, potion].map(Item::new).into();
        world.containers.insert(0, crate::world::Container { capacity: 20, items, ..Default::default() });
        brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.pack.shops.for_sale(chain), 0);
        brain.tick(&world, 1.0 + SETTLE_IN_SECONDS, &mut Vec::new());
        assert_eq!([chain, rope, potion].map(|item| brain.pack.shops.for_sale(item)), [2, 0, 0]);
        brain.pack.shops.no_longer_for_sale(chain);
        brain.tick(&world, 20.0, &mut Vec::new());
        assert_eq!(brain.pack.shops.for_sale(chain), 1);
        // A new connection in the same run keeps the count.
        drop(brain);
        let mut back = brain_with(plan, shared);
        back.pack = std::mem::take(&mut back.pack).with_open_bag(0);
        back.in_the_game_since = Some(-100.0);
        back.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(back.pack.shops.for_sale(chain), 1);
    }

    #[test]
    fn short_of_room_it_breaks_off_a_hunt_only_for_gold_it_can_deposit() {
        use crate::knowledge::PlaceKind;
        use pack::tests::{items, COIN, SWORD};

        let goes = |free, coins, banker| {
            let (mut brain, mut world) = beside_a_shop(SWORD, true, 0, &[]);
            if banker {
                brain.mover = Mover::default();
                let town = Rc::get_mut(&mut brain.shared.knowledge).unwrap();
                let shop = town.places.iter_mut().find(|p| p.kind == PlaceKind::Shop).unwrap();
                shop.kind = PlaceKind::Bank;
                brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
            }
            world.set_items_for_tests(Rc::new(items()));
            let pile = |count| ot_game::Item { id: COIN, subtype: Some(count) };
            world.containers.get_mut(&0).unwrap().items = vec![pile(100), pile(100), pile(coins)];
            has(&mut world, 200, 100);
            world.stats.free_capacity = free;
            brain.chooser.current = brain.behavior.goals.iter().position(|g| g.name == "hunt");
            brain.trip = Some(0);
            brain.plan_fights = true;
            brain.tick(&world, 1.0, &mut Vec::new());
            if brain.status.goal.as_deref() == Some("bank") {
                assert!(brain.trip.is_none() && !brain.plan_fights);
                assert!(brain.at_a_counter);
                // A little more room on the way does not send it straight back.
                world.stats.free_capacity = 3000;
                brain.tick(&world, 2.0, &mut Vec::new());
                assert_eq!(brain.status.goal.as_deref(), Some("bank"));
            }
            brain.status.goal.take().unwrap()
        };
        assert_eq!(goes(2999, 51, true), "bank");
        assert_eq!(goes(3000, 51, true), "hunt");
        assert_eq!(goes(2999, 50, true), "hunt", "the bank would take nothing");
        assert_eq!(goes(2999, 51, false), "hunt", "no banker");
    }

    #[test]
    fn short_of_room_it_sets_out_unless_a_shop_can_take_something_off_it() {
        use crate::world::tests::{CLUB, NUGGET};
        use ot_data::npcs::Ware;

        let goes = |pays, resting| {
            let (mut brain, mut world) = beside_a_shop(CLUB, true, 200, &[]);
            brain.mover = Mover::default();
            let town = Rc::get_mut(&mut brain.shared.knowledge).unwrap();
            let food = Ware { item: HAM, charges: HAM_PRICE, pays: 0 };
            town.learn_wares("Rashid", vec![food, Ware { item: NUGGET, charges: 0, pays }]);
            brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
            world.containers.get_mut(&0).unwrap().items.push(ot_game::Item::new(NUGGET));
            brain.pack.shops.took_to_sell(NUGGET, 1);
            has(&mut world, 200, 100);
            world.stats.free_capacity = 50;
            if resting {
                let shop = brain.behavior.goals.iter().position(|g| g.name == "shop").unwrap();
                brain.chooser.rests(shop, 60.0);
            }
            brain.tick(&world, 1.0, &mut Vec::new());
            assert!(brain.errand, "it can at least buy food");
            if brain.status.goal.as_deref() == Some("shop") {
                assert!(brain.at_a_counter);
                brain.tick(&world, 2.0, &mut Vec::new());
                let bands = brain.shared.bands.borrow();
                assert!(!bands.mate(brain.shared.owner).unwrap().fit, "no invitation to another hunt");
            }
            brain.status.goal.take().unwrap()
        };
        assert_eq!(goes(20, false), "shop");
        assert_eq!(goes(0, false), "hunt", "buying alone would only make it heavier");
        assert_eq!(goes(20, true), "hunt", "it has just been to the shop");
    }

    fn with_gold_to_deposit() -> (Brain, World) {
        use crate::knowledge::{Place, PlaceKind};
        use pack::tests::{items, COIN, SWORD};

        let (mut brain, mut world) = beside_a_shop(SWORD, true, 0, &[]);
        brain.mover = Mover::default();
        let town = Rc::get_mut(&mut brain.shared.knowledge).unwrap();
        let shop = town.places.iter().find(|p| p.kind == PlaceKind::Shop).unwrap().clone();
        town.learn_wares(&shop.name, vec![ot_data::npcs::Ware { item: SWORD, charges: 0, pays: 20 }]);
        town.places.push(Place { kind: PlaceKind::Bank, ..shop });
        brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
        world.set_items_for_tests(Rc::new(items()));
        world.containers.get_mut(&0).unwrap().items = vec![ot_game::Item { id: COIN, subtype: Some(100) }; 3];
        has(&mut world, 200, 100);
        world.stats.free_capacity = 2999;
        (brain, world)
    }

    fn finish_visit(brain: &mut Brain, now: f64) {
        assert!(brain.at_a_counter);
        let goal = brain.chooser.current.unwrap();
        brain.plans[goal].reset(&mut brain.mover, &mut brain.voice);
        brain.chooser.finished(&brain.behavior.goals, false, now);
        brain.at_a_counter = false;
    }

    #[test]
    fn a_full_backpack_breaks_off_the_hunt_even_with_ounces_to_spare() {
        let (mut brain, mut world) = with_gold_to_deposit();
        world.stats.free_capacity = 100_000;
        world.containers.get_mut(&0).unwrap().capacity = 3;
        brain.chooser.current = brain.behavior.goals.iter().position(|g| g.name == "hunt");
        brain.trip = Some(0);
        brain.plan_fights = true;
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.status.goal.as_deref(), Some("bank"));
        assert!(brain.trip.is_none() && !brain.plan_fights);
    }

    #[test]
    fn it_remembers_what_it_is_taking_before_it_goes_to_unload() {
        use pack::tests::SWORD;

        let (mut brain, mut world) = with_gold_to_deposit();
        world
            .containers
            .insert(1, crate::world::Container { items: vec![ot_game::Item::new(SWORD)], ..Default::default() });
        brain.chooser.current = brain.behavior.goals.iter().position(|g| g.name == "hunt");
        brain.trip = Some(0);
        brain.plan_fights = true;
        brain.pack.takes_since(world.pos.unwrap(), SWORD, 1.0);
        brain.tick(&world, 1.0, &mut Vec::new());
        assert!(!brain.unload);
    }

    #[test]
    fn short_of_room_it_banks_then_sells_before_hunting() {
        use pack::tests::SWORD;

        let (mut brain, mut world) = with_gold_to_deposit();
        world.containers.get_mut(&0).unwrap().items.push(ot_game::Item::new(SWORD));
        brain.pack.shops.took_to_sell(SWORD, 1);
        let shop = brain.behavior.goals.iter().position(|g| g.name == "shop").unwrap();
        brain.chooser.rests(shop, 3.0);
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.status.goal.as_deref(), Some("bank"));

        // The gold is handed over before the goodbye, and the shop is not ready yet.
        world.containers.get_mut(&0).unwrap().items.drain(..2);
        world.stats.free_capacity = 5000;
        brain.tick(&world, 2.0, &mut Vec::new());
        assert!(brain.unload);
        assert_eq!(brain.status.goal.as_deref(), Some("bank"));
        finish_visit(&mut brain, 2.0);
        brain.tick(&world, 3.0, &mut Vec::new());
        assert_eq!(brain.status.goal.as_deref(), Some("shop"));

        world.containers.get_mut(&0).unwrap().items.truncate(1);
        finish_visit(&mut brain, 3.0);
        brain.tick(&world, 4.0, &mut Vec::new());
        assert!(hunts(&brain));
    }

    #[test]
    fn short_of_room_again_it_hunts_on_for_twenty_minutes() {
        use pack::tests::SWORD;

        let goes = |after| {
            let (mut brain, mut world) = with_gold_to_deposit();
            brain.tick(&world, 1.0, &mut Vec::new());
            assert_eq!(brain.status.goal.as_deref(), Some("bank"));
            world.containers.get_mut(&0).unwrap().items.truncate(1);
            world.stats.free_capacity = 5000;
            finish_visit(&mut brain, 1.0);
            let back = 2.0;
            brain.tick(&world, back, &mut Vec::new());
            assert!(hunts(&brain));

            // The shop would take the new loot at once.
            world.containers.get_mut(&0).unwrap().items.push(ot_game::Item::new(SWORD));
            brain.pack.shops.took_to_sell(SWORD, 1);
            world.stats.free_capacity = 2999;
            brain.tick(&world, back + after, &mut Vec::new());
            brain.status.goal.take().unwrap()
        };
        assert_eq!(goes(60.0), "hunt");
        assert_eq!(goes(1199.0), "hunt");
        assert_eq!(goes(1200.0), "shop");
    }

    #[test]
    fn settling_in_does_not_end_an_unloading_trip() {
        let (mut brain, world) = with_gold_to_deposit();
        brain.in_the_game_since = None;
        brain.unload = true;
        brain.tick(&world, 1.0, &mut Vec::new());
        assert!(brain.unload);
    }

    /// The same for a bot with this in its hand, and how many mana potions it has bought.
    fn in_town(arms: u16, bag: bool, mut ham: u8, mut gold: u32) -> (Option<(f64, u32)>, u32) {
        use ot_game::report::{ShopOffer, Speak, Voice};
        const RASHID: u32 = 0x8000_0001;
        let potion = world().item_types().id_of("mana potion").unwrap();
        let (mut brain, mut world) = beside_a_shop(arms, bag, gold, &[(HAM, HAM_PRICE), (potion, POTION_PRICE)]);
        let (mut mana, mut fed_until, mut meals, mut potions) = (60.0, 0.0, 0, 0);
        let mut here = Position::new(105, 102, 7);
        let mut moved = true;
        for tick in 0..14_400 {
            let now = 1.0 + f64::from(tick) * 0.25;
            let mut events = Vec::new();
            if std::mem::take(&mut moved) {
                world.begin_frame();
                crate::world::tests::stand_at(&mut world, here);
                let (pos, thing) =
                    (Position::new(108, 102, 7), crate::world::tests::creature(RASHID, "Rashid", true, 0));
                world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, now, &mut events);
                world.end_frame(&mut events);
            }
            mana = f64::min(mana + if now < fed_until { 0.1 } else { 0.0 }, 100.0);
            has(&mut world, 200, mana as u32);
            world.stats.free_capacity = 100_000;
            world.inventory[ot_game::Slot::Belt] = (ham > 0).then_some(ot_game::Item { id: HAM, subtype: Some(ham) });
            brain.on_events(&world, &events, now);
            brain.needs.set(needs::Need::Hunt, 1.0);
            let mut out = Vec::new();
            brain.tick(&world, now, &mut out);
            if hunts(&brain) {
                let drinks_again = !brain.reflexes.refused.contains_key("mana potion");
                assert_eq!(drinks_again, potions > 0);
                return (Some((now / 60.0, meals)), potions);
            }
            let mut reports = Vec::new();
            for deed in out {
                match deed {
                    Deed::Walk(dir) => (here, moved) = (here.step(dir).unwrap(), true),
                    Deed::UseItem { item_id: HAM, .. } if ham > 0 => {
                        (ham, meals, fed_until) = (ham - 1, meals + 1, f64::max(fed_until, now) + 360.0);
                    }
                    Deed::Say(speech) if speech.text() == world.rules.words.trade => {
                        let offer = |item_id, name: &str, buy_price| ShopOffer {
                            item_id,
                            subtype: 0,
                            name: name.into(),
                            weight: 100,
                            buy_price,
                            sell_price: 0,
                        };
                        let wares = vec![offer(HAM, "ham", HAM_PRICE), offer(potion, "mana potion", POTION_PRICE)];
                        reports.push(ot_game::Report::ShopOpen(wares));
                        reports.push(ot_game::Report::ShopGoods { money: gold.into(), sellable: Vec::new() });
                    }
                    Deed::Say(speech) => {
                        if speech.text() == world.rules.words.farewell {
                            reports.push(ot_game::Report::ShopClose);
                        }
                        let (speaker, text) = ("Rashid".to_string(), "Hello.".to_string());
                        let class = Voice::FromNpc;
                        let (statement_id, level, pos, channel) = (0, 0, None, None);
                        reports.push(ot_game::Report::Speak(Speak {
                            statement_id,
                            speaker,
                            level,
                            class,
                            pos,
                            channel,
                            text,
                        }));
                    }
                    Deed::ShopBuy { item_id: HAM, amount, .. } => {
                        (ham, gold) = (ham + amount, gold.checked_sub(HAM_PRICE * u32::from(amount)).unwrap());
                        reports.push(ot_game::Report::ShopGoods { money: gold.into(), sellable: Vec::new() });
                    }
                    Deed::ShopBuy { item_id, amount, .. } if item_id == potion => {
                        let amount = u32::from(amount);
                        (potions, gold) = (potions + amount, gold.checked_sub(POTION_PRICE * amount).unwrap());
                        let bag = &mut world.containers.get_mut(&0).unwrap().items;
                        bag.extend((0..amount).map(|_| ot_game::Item::new(potion)));
                        reports.push(ot_game::Report::ShopGoods { money: gold.into(), sellable: Vec::new() });
                    }
                    _ => {}
                }
            }
            // The answers are there before the next look.
            let (mut events, soon) = (Vec::new(), now + 0.1);
            for report in reports {
                world.apply(report, soon, &mut events);
            }
            brain.on_events(&world, &events, soon);
        }
        (None, potions)
    }

    /// Between half of its mana and nearly all of it, food does not press yet.
    #[test]
    fn a_mage_waits_for_its_mana_only_while_that_comes_back() {
        let (minutes, meals) = waits_for_its_mana(true, 5, 0).expect("it has eaten");
        assert!(minutes > 1.0 && meals > 0, "it set out after {minutes} minutes and {meals} meals");
        let (minutes, meals) = waits_for_its_mana(true, 0, 200).expect("there is a shop");
        assert!(minutes < 15.0 && meals > 0, "it set out after {minutes} minutes and {meals} meals");
        let (minutes, _) = waits_for_its_mana(true, 0, 0).expect("it hunts for the gold that feeds it");
        assert!(minutes < 1.0, "it set out after {minutes} minutes");
        // Without a backpack it buys nothing.
        assert!(waits_for_its_mana(false, 0, 200).is_some(), "nobody waits for what never comes");
    }

    #[test]
    fn a_mage_buys_mana_potions_for_the_hunt_from_what_it_may_spend() {
        use crate::world::tests::{CLUB, ROD};
        let buys = |arms: u16, ham: u8, gold: u32| in_town(arms, true, ham, gold).1;
        assert_eq!(buys(ROD, 8, 2000), 10);
        assert_eq!(buys(ROD, 8, 300), 3, "six tenths of its money are 180 gold");
        assert_eq!(buys(ROD, 8, 90), 0, "a poor one does without");
        // Hungry, with 54 gold to spend after a meal of eight: food comes first.
        assert_eq!(buys(ROD, 0, 196), 0);
        // What only sells mana potions is no way to go for one with a blade.
        let goes = |arms: u16| {
            let potion = world().item_types().id_of("mana potion").unwrap();
            let (brain, mut world) = beside_a_shop(arms, true, 2000, &[(potion, POTION_PRICE)]);
            world.inventory[ot_game::Slot::Belt] = Some(ot_game::Item { id: HAM, subtype: Some(8) });
            let (knowledge, defs) = (&brain.shared.knowledge, &brain.behavior);
            shopping::worth_a_visit(&world, knowledge, &brain.pack, &defs.pack, &defs.reflexes, 1.0)
        };
        assert_eq!((goes(ROD), goes(CLUB)), (true, false));
        // Wherever the files have it buy the one kind, it buys the other.
        for file in ["hunting.toml", "town.toml"] {
            let text = std::fs::read_to_string(format!("{}/../../behavior/{file}", env!("CARGO_MANIFEST_DIR")));
            let text = text.unwrap();
            let mut shops = text.lines().filter(|line| line.contains("shop = [") && line.contains("\"potions\""));
            assert!(shops.all(|line| line.contains("\"mana\"")), "{file}");
        }
    }

    /// A mage at the snakes, with one of them beside it that strikes, so much mana of 100, and
    /// so many mana potions. Its best healing spell costs 30 mana.
    fn at_the_snakes(mana: u32, potions: usize) -> (Brain, World) {
        use crate::world::tests::{OLD_SHOE, ROD};
        let (mut brain, mut world) = on_the_way_past(&[], '.');
        brain.shared.vocation = "druid".into();
        // It set out with its mana back, and has something to eat.
        brain.drained = false;
        world.inventory[ot_game::Slot::Belt] = Some(ot_game::Item::new(HAM));
        brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
        crate::world::tests::stand_at(&mut world, Position::new(140, 102, 7));
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(ROD));
        world.inventory[ot_game::Slot::Back] = Some(ot_game::Item::new(OLD_SHOE));
        let potion = ot_game::Item::new(world.item_types().id_of("mana potion").unwrap());
        let items = vec![potion; potions];
        world.containers.insert(0, crate::world::Container { capacity: 20, items, ..Default::default() });
        has(&mut world, 200, mana);
        appears(&mut world, RAT, "Snake", Position::new(141, 102, 7));
        (brain, world)
    }

    fn drinks(brain: &mut Brain, world: &mut World, strikes: bool) -> bool {
        let potion = world.item_types().id_of("mana potion").unwrap();
        (1..6).any(|second| {
            if strikes {
                brain.on_events(world, &[Event::AttackedBy { id: RAT }], f64::from(second));
            }
            let does = does(brain, world, second..second + 1);
            does.iter().any(|deed| matches!(deed, Deed::UseOnCreature { item_id, .. } if *item_id == potion))
        })
    }

    #[test]
    fn a_mage_in_a_fight_on_a_hunt_drinks_when_its_mana_no_longer_pays_for_its_best_healing_spell() {
        let at = |mana: u32| at_the_snakes(mana, 5);
        let (mut brain, mut world) = at(29);
        assert!(drinks(&mut brain, &mut world, true));
        let (mut brain, mut world) = at(30);
        assert!(!drinks(&mut brain, &mut world, true), "not sooner");
        // With nobody at it, it rests.
        let (mut brain, mut world) = at(29);
        world.creatures.remove(&RAT);
        world
            .tiles
            .get_mut(&Position::new(141, 102, 7))
            .unwrap()
            .retain(|e| !matches!(e, crate::world::Entry::Creature(_)));
        assert!(!drinks(&mut brain, &mut world, false));
        // The hunt is over, and it is on its way home.
        let (mut brain, mut world) = at(29);
        brain.trip_over = true;
        assert!(!drinks(&mut brain, &mut world, true));
        // With a blade it has no use for mana.
        let (mut brain, mut world) = at(29);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::CLUB));
        assert!(!drinks(&mut brain, &mut world, true));
        // Nor in the safety of a town.
        let (mut brain, mut world) = at(29);
        crate::world::tests::stand_at(&mut world, Position::new(102, 102, 7));
        appears(&mut world, RAT, "Snake", Position::new(103, 102, 7));
        assert!(!drinks(&mut brain, &mut world, true));
    }

    #[test]
    fn a_mage_drinks_for_its_mana_only_with_the_health_for_another_round_of_blows() {
        // Two snakes at it that take up to 8 each, and no mana for any spell.
        let drinks_with = |health: u32| {
            let (mut brain, mut world) = at_the_snakes(5, 5);
            (world.stats.health, world.stats.max_health) = (health, 20);
            appears(&mut world, RAT + 1, "Snake", Position::new(140, 101, 7));
            brain.on_events(&world, &[0, 1].map(|i| Event::AttackedBy { id: RAT + i }), 1.0);
            drinks(&mut brain, &mut world, false)
        };
        assert!(drinks_with(17));
        assert!(!drinks_with(16), "it may need a health potion next");
    }

    #[test]
    fn a_mage_is_out_of_mana_when_it_has_nothing_left_to_drink() {
        let spent = |potions: usize, refused: bool| {
            let (mut brain, mut world) = at_the_snakes(10, potions);
            if refused {
                brain.reflexes.refused.insert("mana potion".into(), 600.0);
            }
            drinks(&mut brain, &mut world, true);
            brain.spent
        };
        assert!(!spent(5, false), "it hunts on with what it drinks");
        assert!(spent(0, false));
        assert!(spent(5, true), "the server will not let it have them");
    }

    #[test]
    fn a_mage_that_waits_for_its_mana_is_not_asked_along_to_a_hunt() {
        let fit = |mana: u32| {
            let (mut brain, mut world) = back_from_a_flight(crate::world::tests::ROD, true);
            brain.needs.set(needs::Need::Hunt, 0.0);
            brain.can_hunt = true;
            has(&mut world, 200, mana);
            for tick in 0..10 {
                brain.tick(&world, 1.0 + f64::from(tick), &mut Vec::new());
            }
            let bands = brain.shared.bands.borrow();
            bands.mate(brain.shared.owner).expect("the others know of it").fit
        };
        assert!(fit(95));
        assert!(!fit(60));
    }

    #[test]
    fn it_makes_way_in_the_only_way_out_unless_somebody_is_at_it() {
        let rows = ["################", "#.......#::::::#", "#........::::T:#", "#.......#::::::#", "################"];
        const WOLF: u32 = RAT + 1;
        let steps_aside = |bitten_by: Option<u32>, health: u32| {
            let mut town = crate::knowledge::tests::knowledge(&rows);
            let tame =
                Beast { health: 20, worst_hit: 0, hardest: 0, damage_per_second: 0.0, experience: 0, drops: false };
            town.add_beast("Cat", tame);
            town.add_beast("Wolf", Beast { worst_hit: 60, hardest: 60, damage_per_second: 15.0, ..tame });
            let shared = Shared { knowledge: Rc::new(town), ..Shared::default() };
            let mut brain = brain_with(&format!("[plan.main]\nsteps = [{{ walk_to = \"temple\" }}]\n{RUNS}"), shared);
            brain.in_the_game_since = Some(-100.0);
            let mut world = world();
            crate::world::tests::stand_at(&mut world, Position::new(107, 102, 7));
            has(&mut world, health, 100);
            appears(&mut world, RAT, "Cat", Position::new(108, 102, 7));
            appears(&mut world, WOLF, "Wolf", Position::new(103, 101, 7));
            appears(&mut world, ANA, "Ana", Position::new(106, 103, 7));
            let mut furthest = 0;
            for second in 1..14 {
                if let Some(id) = bitten_by {
                    brain.on_events(&world, &[Event::AttackedBy { id }], f64::from(second));
                }
                does(&mut brain, &mut world, second..second + 1);
                furthest = furthest.max(108 - world.pos.unwrap().x);
            }
            let says = brain.notes.iter().any(|note| note.log == "steps aside, somebody stands in the only way (cat)");
            assert!(!says || furthest == 3, "it says so, and went {furthest}");
            says
        };
        assert!(steps_aside(None, 200));
        assert!(!steps_aside(Some(RAT), 200), "first things first");
        assert!(!steps_aside(Some(WOLF), 40), "it runs");
        assert!(!steps_aside(Some(ANA), 200), "she has just struck it");
    }

    #[test]
    fn a_fight_ends_when_a_reload_takes_away_the_plan_that_fought_it() {
        let mut brain = brain("[plan.main]\nsteps = [{ wait = [500, 600] }]\n");
        let mut world = world();
        let ana = 0x1000_0010;
        let thing = crate::world::tests::creature(ana, "Ana", true, 0);
        let pos = Position::new(101, 100, 7);
        world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        brain.shared.online.borrow_mut().insert("ana".into());
        let mut now = 0.0;
        while brain.reflexes.target().is_none() && now < 20.0 {
            now += 0.1;
            let around = pieces::Surroundings {
                world: &world,
                knowledge: &brain.shared.knowledge,
                claims: &brain.shared.claims,
                owner: 0,
            };
            brain.reflexes.engage(ana, &around, &mut brain.mover, now, &mut Vec::new());
        }
        assert_eq!(brain.reflexes.target(), Some(ana));
        brain.plan_fights = true;
        // Its only goal is one it has no wish for.
        let text = "[need.restless]\nrise_per_minute = 1\nfall_per_minute = 1\n[goal.go]\nplan = \"main\"\n\
                    score = [{ input = \"journey\" }]\n[plan.main]\nsteps = [{ wait = [500, 600] }]\n";
        let sources = [("test.toml".to_string(), text.to_string())];
        let nothing = Behavior::from_sources(&sources, &[], crate::profile::rules()).unwrap();
        brain.set_behavior(Rc::new(nothing));
        let mut out = Vec::new();
        brain.tick(&world, now + 0.1, &mut out);
        assert_eq!(brain.reflexes.target(), None);
        assert!(out.iter().any(|deed| matches!(deed, Deed::Attack(0))), "{out:?}");
    }

    /// Ana hits the rat the bot is fighting, every ten seconds; what the bot has to tell.
    fn ana_hits_its_rat(first_hers: bool, friend: bool, rats: u16) -> Vec<String> {
        use crate::world::tests::creature;
        let mut brain = brain(
            "[plan.main]\nsteps = [{ wait = [500, 600] }]\n\
             [relations.standing]\nfriend = 2.0\npartner_hunts = 3\npartner_days = 14\nrival = -2.0\nenemy = -6.0\n",
        );
        let mut world = world();
        let rat = 0x4000_0001;
        for (id, name, x) in [(0x1000_0010, "Ana", 102), (rat, "Rat", 101)] {
            let thing = creature(id, name, true, 0);
            let pos = Position::new(x, 100, 7);
            world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        }
        for more in 1..rats {
            let thing = creature(rat + u32::from(more), "Rat", true, 0);
            let pos = Position::new(100, 100 + more, 7);
            world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        }
        if friend {
            for at in 0..4 {
                brain.shared.people.borrow_mut().helped("Ana", f64::from(at) * 1000.0);
            }
        }
        brain.trip = Some(0);
        if first_hers {
            brain.quarrels.theirs = vec![rat];
        }
        let mut now = 5000.0;
        for tick in 0..1500 {
            now += 0.1;
            let around = pieces::Surroundings {
                world: &world,
                knowledge: &brain.shared.knowledge,
                claims: &brain.shared.claims,
                owner: 0,
            };
            brain.reflexes.engage(rat, &around, &mut brain.mover, now, &mut Vec::new());
            brain.quarrels.is_at(Some((rat, "Rat")), Vec::new, now);
            if tick % 100 == 99 {
                assert_eq!(brain.reflexes.target(), Some(rat));
                let text = "A rat loses 9 hitpoints due to an attack by Ana.".to_string();
                brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], now);
            }
        }
        brain.quarrels.open()
    }

    #[test]
    fn whoever_keeps_hitting_its_monster_makes_it_angry_but_not_a_friend_or_whose_it_was() {
        assert_eq!(ana_hits_its_rat(false, false, 1), ["Ana"]);
        assert!(ana_hits_its_rat(false, true, 1).is_empty(), "a friend may");
        assert!(ana_hits_its_rat(true, false, 1).is_empty(), "it was hers first");
        assert!(ana_hits_its_rat(false, false, 2).is_empty(), "nobody can say which rat it was");
    }

    /// The bot at 100,100, out for the hunting ground there or further east, and near it Ana,
    /// a friend with a rat at her.
    fn beside_ana_in_trouble(ground_at: u16) -> (Brain, World) {
        use hunting::tests::{ground, scene, ANA};
        let mut brain = brain(&format!(
            "[plan.main]\nsteps = [{{ wait = [500, 600] }}]\n[relations.standing]\nfriend = 2.0\n\
             [relations.help]\nfriends = 1.0\n{}",
            include_str!("../../../../behavior/company.toml")
        ));
        let (world, mut knowledge) = scene(&[(ANA, "Ana", 103, 100, 30), (0x4000_0001, "Rat", 104, 100, 100)]);
        knowledge.grounds = vec![ground(ground_at, 8, 2.0, 5)];
        brain.shared.knowledge = Rc::new(knowledge);
        brain.trip = Some(0);
        for at in 0..4 {
            brain.shared.people.borrow_mut().helped("Ana", f64::from(at) * 1000.0);
        }
        (brain, world)
    }

    #[test]
    fn no_rescue_potion_for_a_bot_just_struck_by_a_real_player() {
        use crate::world::tests::POTION;
        let (mut brain, mut world) = beside_ana_in_trouble(100);
        has(&mut world, 200, 100);
        world.creatures.get_mut(&ANA).unwrap().pos = Position::new(101, 100, 7);
        world.creatures.get_mut(&RAT).unwrap().pos = Position::new(102, 100, 7);
        appears(&mut world, ANA + 1, "Ben", Position::new(100, 101, 7));
        world.inventory[ot_game::Slot::Belt] = Some(ot_game::Item { id: POTION, subtype: Some(5) });
        brain.shared.bots.borrow_mut().insert("ana".into());
        Rc::get_mut(&mut brain.shared.knowledge).unwrap().learn_spells(&healing_spells());
        Rc::make_mut(&mut brain.behavior).reflexes.heal =
            Some(reflexes::Heal { below: 0.6, potions: vec!["health potion".into()], mana_potions: vec![] });
        brain.reflexes.pace = Default::default();
        brain.on_blow(&world, "Ana loses 9 hitpoints due to an attack by Ben.", 5000.0);
        let (people, novice) = (Rc::clone(&brain.shared.people), hunting::tests::novice());
        for (now, gives) in [(5001.0, false), (5016.0, true)] {
            let mut out = Vec::new();
            brain.help_a_friend(&novice, false, true, &mut people.borrow_mut(), &world, now, &mut out);
            assert_eq!(out.iter().any(|d| matches!(d, Deed::UseOnCreature { creature_id: ANA, .. })), gives);
        }
    }

    fn helps_a_friend(brain: &mut Brain, world: &World, now: f64) -> bool {
        let (people, novice) = (Rc::clone(&brain.shared.people), hunting::tests::novice());
        let mut people = people.borrow_mut();
        brain.help_a_friend(&novice, false, true, &mut people, world, now, &mut Vec::new())
    }

    /// In which of 200 seconds the bot helps Ana on its hunting ground, when Bruno asks it to
    /// leave at one of them.
    fn helps_ana_when_asked_to_leave(asked_at: Option<u32>) -> Vec<u32> {
        let (mut brain, world) = beside_ana_in_trouble(100);
        let mut helps = Vec::new();
        let mut now = 5000.0;
        for second in 0..200 {
            if asked_at == Some(second) {
                asks_for_place(&mut brain, &world, "Bruno", "please go", now);
                // Count its thirty seconds from the answer, after thinking and typing.
                brain.answer_place(now + 7.0, &mut Vec::new());
                now += 15.0;
                brain.answer_place(now, &mut Vec::new());
            }
            if helps_a_friend(&mut brain, &world, now) {
                helps.push(second);
            }
            now += 1.0;
        }
        helps
    }

    #[test]
    fn asked_to_leave_a_place_it_begins_no_rescue_there_and_ends_one_in_time() {
        let helps = helps_ana_when_asked_to_leave(None);
        assert!(helps.contains(&0) && helps.iter().any(|second| *second > 100), "again and again: {helps:?}");
        assert!(helps_ana_when_asked_to_leave(Some(0)).is_empty(), "it has gone, or is about to");
        // In the middle of one it has its thirty seconds, and does not begin anew.
        let helps = helps_ana_when_asked_to_leave(Some(5));
        assert_eq!((helps.first(), helps.last()), (Some(&0), Some(&35)), "{helps:?}");
    }

    #[test]
    fn it_runs_after_no_monster_to_where_it_was_asked_to_leave() {
        // The rat runs off to the edge of the hunting ground in the east.
        let runs_after_it = |asked_away: bool| {
            let (mut brain, mut world) = beside_ana_in_trouble(120);
            if asked_away {
                let (there, hour) = (Position::new(120, 100, 7), std::time::Duration::from_secs(3600));
                brain.shared.claims.borrow_mut().keep_away_from(there, brain.shared.owner, hour);
            }
            assert!(helps_a_friend(&mut brain, &world, 5000.0), "where Ana stands nobody minds it");
            world.creatures.get_mut(&0x4000_0001).unwrap().pos = Position::new(109, 100, 7);
            helps_a_friend(&mut brain, &world, 5001.0)
        };
        assert!(runs_after_it(false) && !runs_after_it(true));
    }

    #[test]
    fn the_report_follows_a_request_until_the_voice_sends_or_drops_it() {
        for cancel in [false, true] {
            let (mut brain, mut world) = among_snakes(false);
            let at = world.pos.unwrap().offset(-1, 0).unwrap();
            appears(&mut world, ANA, "Ana", at);
            asks_for_place(&mut brain, &world, "Ana", "please go", 1.0);
            let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
            let mut out = Vec::new();
            brain.answer_place(9.0, &mut out);
            assert!(!brain.voice.is_idle());
            if cancel {
                brain.voice.cancel_queued();
            }
            brain.voice.tick(14.0, &mut out);
            brain.voice.tick(30.0, &mut out);
            let report = crate::day::from_facts(facts);
            assert!(report.contains("topic asks to leave 1"));
            let answered = u64::from(!cancel);
            assert!(
                report.contains(&format!("player \"Ana\"  lines 1  meant for a bot 1  answered {answered}")),
                "{report}"
            );
        }
    }

    #[test]
    fn a_thief_apologising_counts_as_an_answer() {
        let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
        let lines = &mut Rc::make_mut(&mut brain.behavior).temperaments.thief_lines;
        lines.complaints = vec!["give that back".into()];
        lines.sorry = vec!["sorry".into()];
        brain.temper.steals = false;
        brain.caught.has_taken(1, 1.0);
        asks_for_place(&mut brain, &world, "Ana", "give that back", 1.1);
        let mut out = Vec::new();
        brain.answer_complaints(4.0, &mut out);
        brain.voice.tick(8.0, &mut out);
        let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
        let report = crate::day::from_facts(facts);
        assert!(report.contains("player \"Ana\"  lines 1  meant for a bot 1  answered 1"), "{report}");
        assert!(report.contains("within 15 seconds 0"));
    }

    #[test]
    fn one_hearing_even_when_a_greeting_and_a_question_overlap() {
        let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let defs = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let behavior = Rc::make_mut(&mut brain.behavior);
        behavior.talk = defs.talk;
        behavior.reactions = defs.reactions.into_iter().filter(|d| d.on == reactions::Trigger::Greeted).collect();
        for def in &mut behavior.reactions {
            def.chance = 0.0;
        }
        asks_for_place(&mut brain, &world, "Ana", "hi", 1.1);
        asks_for_place(&mut brain, &world, "Ana", "hi Me lvl?", 1.2);
        let mut out = Vec::new();
        for tick in 13..250 {
            brain.tick(&world, f64::from(tick) / 10.0, &mut out);
        }
        assert!(out.iter().any(|d| matches!(d, Deed::Say(_))));
        let report = crate::day::from_facts(std::mem::take(&mut brain.shared.people.borrow_mut().facts));
        assert!(report.contains("heard 2  answered 1"), "{report}");
        assert!(report.contains("chose not to answer 1"));
        assert!(report.contains("topic what level 1"));
        assert!(report.contains("player \"Ana\"  lines 2  meant for a bot 2  answered 1"));
    }

    #[test]
    fn after_a_hello_the_next_line_is_meant_for_it() {
        let (remark, question) = ("i found a dragon shield yesterday", "what level are you");
        for (hello, somebody_else, text, lines) in [
            (Some("hi Me"), false, remark, 2),
            (Some("hi"), false, remark, 2),
            (None, false, remark, 0),
            // It may be meant for the other one.
            (Some("hi"), true, question, 1),
            (Some("hi Me"), true, question, 2),
        ] {
            let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
            let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
            let defs = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
            let behavior = Rc::make_mut(&mut brain.behavior);
            behavior.talk = defs.talk;
            behavior.talk.as_mut().unwrap().nods = 1.0;
            behavior.reactions = defs.reactions.into_iter().filter(|d| d.on == reactions::Trigger::Greeted).collect();
            for def in &mut behavior.reactions {
                def.chance = 100.0;
            }
            if somebody_else {
                let thing = crate::world::tests::creature(ANA + 1, "Bob", true, 0);
                let add = ot_game::Report::TileAdd { pos: Position::new(104, 101, 7), stack_pos: 1, thing };
                world.apply(add, 1.0, &mut Vec::new());
            }
            if let Some(hello) = hello {
                asks_for_place(&mut brain, &world, "Ana", hello, 1.1);
            }
            let mut out = Vec::new();
            for tick in 12..350 {
                let now = f64::from(tick) / 10.0;
                if tick == 150 {
                    asks_for_place(&mut brain, &world, "Ana", text, now);
                }
                brain.tick(&world, now, &mut out);
            }
            assert_eq!(out.iter().filter(|d| matches!(d, Deed::Say(_))).count(), lines, "{hello:?} {text}: {out:?}");
        }
    }

    #[test]
    fn a_hello_gets_one_line_and_a_spell_none() {
        for (text, lines) in [("hi Me", 1), ("hi Me?", 1), ("exura sio \"Me", 0), ("Me it was huge", 1)] {
            let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
            let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
            let defs = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
            let behavior = Rc::make_mut(&mut brain.behavior);
            behavior.talk = defs.talk;
            behavior.talk.as_mut().unwrap().nods = 1.0;
            behavior.reactions = defs.reactions.into_iter().filter(|d| d.on == reactions::Trigger::Greeted).collect();
            let mut spells = ot_data::Spells::default();
            spells.add(ot_data::Spell { words: "exura sio".into(), ..Default::default() });
            let mut knowledge = Knowledge::default();
            knowledge.learn_spells(&spells);
            brain.shared.knowledge = Rc::new(knowledge);
            asks_for_place(&mut brain, &world, "Ana", text, 1.1);
            let mut out = Vec::new();
            for tick in 12..250 {
                brain.tick(&world, f64::from(tick) / 10.0, &mut out);
            }
            assert_eq!(out.iter().filter(|d| matches!(d, Deed::Say(_))).count(), lines, "{text}");
        }
    }

    #[test]
    fn counting_through_all_the_handlers_leaves_the_same_next_draw() {
        let run = |count| {
            let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
            brain.behavior = Rc::new(Behavior::load(&dir, &[], crate::profile::rules()).unwrap());
            let events = ["hi", "what level?", "join us"].map(|text| Event::Heard {
                speaker: "Ana".into(),
                class: ot_game::Voice::Say,
                text: text.into(),
                pos: world.pos,
                channel: None,
            });
            if count {
                brain.on_events(&world, &events, 1.1);
                let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
                assert!(crate::day::from_facts(facts).contains("topic asks to hunt together 1"));
            } else {
                brain.handle_events(&world, &events, 1.1, talk::Hearings::new());
            }
            brain.rng.next_u64()
        };
        assert_eq!(run(true), run(false));
    }

    #[test]
    fn only_a_real_player_in_earshot_or_in_private_counts() {
        let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
        brain.shared.bots.borrow_mut().insert("ana".into());
        asks_for_place(&mut brain, &world, "Ana", "hello", 1.1);
        asks_for_place(&mut brain, &world, "Unseen", "hello", 1.2);
        let private = Event::Heard {
            speaker: "Unseen".into(),
            class: ot_game::Voice::Private,
            text: "unprintablesecret".into(),
            pos: None,
            channel: None,
        };
        brain.on_events(&world, &[private], 1.3);
        let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
        let report = crate::day::from_facts(facts);
        assert!(report.contains("heard 1  answered 0"), "{report}");
        assert!(report.contains("player \"Unseen\"  lines 1  meant for a bot 1  answered 0"));
        assert!(!report.contains("player \"Ana\""));
        assert!(!report.contains("unprintable"));
    }

    #[test]
    fn the_daily_report_takes_the_killer_from_a_blow_and_never_takes_talk() {
        let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
        let foe = &world.creatures[&ANA].name;
        let words = "keep these words private";
        asks_for_place(&mut brain, &world, foe, words, 1.1);
        let text = format!("You lose 12 hitpoints due to an attack by {foe}.");
        brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], 1.2);
        for tick in 13..40 {
            brain.tick(&world, f64::from(tick) / 10.0, &mut Vec::new());
        }
        let text = "You lose 12 hitpoints due to an attack by a rat.".into();
        brain.on_events(&world, &[Event::Message { class: Notice::Event, text }, Event::Died], 4.0);
        let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
        let report = crate::day::from_facts(facts);
        assert!(report.contains(&format!("vs \"{foe}\"  other began")), "{report}");
        assert!(report.contains("killed by Rat"));
        assert!(!report.contains(words));
    }

    #[test]
    fn a_player_called_a_bear_does_not_answer_for_the_blows_of_a_bear() {
        use crate::world::tests::creature;
        let mut brain = brain("[plan.main]\nsteps = [{ wait = [50, 60] }]\n");
        let mut world = world();
        let player = creature(0x1000_0010, "A Bear", true, 0);
        let add = ot_game::Report::TileAdd { pos: Position::new(101, 100, 7), stack_pos: 1, thing: player };
        world.apply(add, 0.0, &mut Vec::new());
        let mut blamed = |by: &str| {
            let text = format!("You lose 12 hitpoints due to an attack by {by}.");
            brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], 1.0);
            brain.reflexes.players_attacking(&world, 1.0).len()
        };
        assert_eq!(blamed("a bear"), 0);
        assert_eq!(blamed("A Bear"), 1);
    }

    #[test]
    fn attack_magic_follows_the_duel_and_never_opens_one_even_under_full() {
        let plans = r#"
[plan.main]
steps = [{ wait = [50, 60] }]
[reflex.fight_back]
calm_after_seconds = 8
[reflex.strike]
keep_mana = 0.5
runes = [{ name = "bolt rune", vocations = ["paladin"], count = 5, health = 500, kind = "ordinary" }]
"#;
        let spell = ot_data::Spell {
            group: "attack".into(),
            aggressive: true,
            at_the_target: true,
            need_target: true,
            direct_hit: true,
            damage: "physical".into(),
            words: "exori con".into(),
            cooldown_ms: 60000,
            ..Default::default()
        };
        let mut knowledge = Knowledge::default();
        knowledge.strikes.push(spell.clone());
        knowledge.runes.push(ot_data::Spell { name: "bolt rune".into(), rune: true, rune_id: 401, ..spell });
        let knowledge = Rc::new(knowledge);
        let mut world = world();
        has(&mut world, 200, 100);
        world.inventory[reflexes::BELT] = Some(ot_game::Item::new(401));
        appears(&mut world, ANA, "Ana", Position::new(101, 100, 7));
        skull(&mut world, Skull::Yellow);
        let cast = Deed::Say(ot_game::Speech::Say("exori con".into()));
        let shot = |d: &Deed| matches!(d, Deed::UseOnCreature { item_id: 401, creature_id: ANA, .. });
        for (setting, willing, spared) in [
            (RealPlayers::Off, true, ""),
            (RealPlayers::Defend, false, ""),
            (RealPlayers::Defend, true, ""),
            (RealPlayers::Defend, true, "friend"),
            (RealPlayers::Defend, true, "reflected"),
            (RealPlayers::Full, true, ""),
            (RealPlayers::Full, true, "began"),
        ] {
            let shared = Shared { knowledge: Rc::clone(&knowledge), vocation: "paladin".into(), ..Shared::default() };
            let mut brain = brain_with(plans, shared);
            Rc::make_mut(&mut brain.behavior).temperaments.real_players = setting;
            brain.temper.fights_back = if willing { 1.0 } else { 0.0 };
            brain.personality.brave = 1.0;
            match spared {
                "began" => brain.shared.people.borrow_mut().picks_on("Ana", 0.0),
                "friend" => {
                    // An old one: a single blow does not end that.
                    for n in 0..8 {
                        brain.shared.people.borrow_mut().helped("Ana", f64::from(n) * 2000.0);
                    }
                    assert!(brain.goes_along_with("Ana"));
                }
                _ => {}
            }
            let mut pass = |from, hits| {
                let mut out = Vec::new();
                for tick in 0..40 {
                    let now = from + f64::from(tick) * 0.5;
                    // They slip once. One who goes on is no friend any more.
                    if hits && (spared != "friend" || tick == 0) {
                        let note = if spared == "reflected" { "  (damage reflection)" } else { "" };
                        let text = format!("You lose 12 hitpoints due to an attack by Ana.{note}");
                        brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], now);
                    }
                    brain.tick(&world, now, &mut out);
                }
                out
            };
            let quiet = pass(1.0, false);
            assert!(!quiet.contains(&cast) && !quiet.iter().any(shot));
            let out = pass(21.0, true);
            let answers = setting != RealPlayers::Off && willing && spared.is_empty();
            assert_eq!(out.contains(&cast), answers, "{setting:?} {spared} {out:?}");
            assert_eq!(out.iter().any(shot), answers, "{setting:?} {spared} {out:?}");
            let quiet = pass(41.0 + duel::LET_GO_SECONDS, false);
            assert!(!quiet.contains(&cast) && !quiet.iter().any(shot));
            let log = brain.news();
            assert_eq!(log.iter().any(|line| line == "answers Ana with exori con"), answers);
            assert_eq!(log.iter().any(|line| line == "answers Ana with bolt rune"), answers);
        }
    }

    #[test]
    fn a_real_player_who_strikes_is_never_struck_back_while_the_switch_is_off() {
        use crate::world::tests::creature;
        use ot_game::Report;
        let hothead = "[plan.main]\nsteps = [{ wait = [50, 60] }]\n[reflex.fight_back]\ncalm_after_seconds = 4\n\
                       [temperament.hothead]\nchance = 1\nfights_back = 1.0\n\
                       [players.attacks]\non_real_players = \"off\"\n";
        let mut brain = brain(hothead);
        let mut world = world();
        let ana = 0x1000_0010;
        let add =
            Report::TileAdd { pos: Position::new(101, 100, 7), stack_pos: 1, thing: creature(ana, "Ana", true, 0) };
        world.apply(add, 0.0, &mut Vec::new());
        // Ana strikes every half second for twelve seconds, or stands there and
        // does nothing for thirty; what the bot sends meanwhile.
        let mut clock = 1.0;
        let mut pass = |brain: &mut Brain, strikes: bool| {
            let mut out = Vec::new();
            for tick in 0..if strikes { 120 } else { 300 } {
                if strikes && tick % 5 == 0 {
                    let text = "You lose 12 hitpoints due to an attack by Ana.".to_string();
                    brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], clock);
                }
                brain.tick(&world, clock, &mut out);
                clock += 0.1;
            }
            out
        };
        let at_ana = |out: &[Deed]| out.iter().filter(|m| **m == Deed::Attack(ana)).count();
        let catch = |secure| Deed::FightModes { fight: Stance::Balanced, chase: false, secure };
        // A real player: remembered, and left alone.
        let out = pass(&mut brain, true);
        assert_eq!(at_ana(&out), 0, "{out:?}");
        assert!(!out.contains(&catch(false)), "{out:?}");
        assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 1);
        // Another bot that this program has in the game: that one is fought.
        pass(&mut brain, false);
        brain.shared.online.borrow_mut().insert("ana".into());
        let out = pass(&mut brain, true);
        assert_eq!(at_ana(&out), 1, "{out:?}");
        assert!(out.contains(&catch(false)), "{out:?}");
        // She is not the program's any more (or the switch was turned off under
        // way): the attack is called off at once, and not taken up again.
        brain.shared.online.borrow_mut().clear();
        let out = pass(&mut brain, true);
        assert_eq!(out[..2], [Deed::Attack(0), catch(true)], "{out:?}");
        assert_eq!(at_ana(&out), 0, "{out:?}");
        // Allowed to defend itself: not before she strikes, only while she
        // does, and not again afterwards.
        let mut behavior = (*brain.behavior).clone();
        behavior.temperaments.real_players = RealPlayers::Defend;
        brain.set_behavior(Rc::new(behavior));
        assert_eq!(at_ana(&pass(&mut brain, false)), 0);
        let out = pass(&mut brain, true);
        assert_eq!(at_ana(&out), 1, "{out:?}");
        let out = pass(&mut brain, false);
        assert!(out.contains(&Deed::Attack(0)) && out.contains(&catch(true)), "it lets go: {out:?}");
        assert_eq!(brain.reflexes.target(), None);
        assert_eq!(at_ana(&out), 0, "{out:?}");
    }

    fn turns(out: &[Deed]) -> usize {
        out.iter().filter(|m| matches!(m, Deed::Turn(_))).count()
    }

    #[test]
    fn a_skipped_step_lets_first_of_try_the_next_one() {
        let mut brain =
            brain("[plan.main]\nkind = \"first_of\"\nsteps = [{ say = [\"hi\"], chance = 0 }, { turn = \"north\" }]\n");
        let mut out = Vec::new();
        brain.tick(&world(), 1.0, &mut out);
        assert_eq!(turns(&out), 1, "{out:?}");
    }

    /// Ticks the brain every 100 ms from `from` for `seconds`: how often it turned.
    fn live(brain: &mut Brain, from: f64, seconds: f64) -> usize {
        let world = world();
        let mut out = Vec::new();
        for tick in 0..(seconds * 10.0) as u32 {
            brain.tick(&world, from + f64::from(tick) * 0.1, &mut out);
        }
        turns(&out)
    }

    #[test]
    fn an_idle_bot_stands_for_minutes_and_only_looks_about_now_and_then() {
        let mut brain = brain("[plan.main]\nsteps = [{ idle = [600, 600] }, { offline = [30, 30] }]\n");
        let turned = live(&mut brain, 1.0, 590.0);
        assert!(turned <= 8, "{turned} turns in ten minutes of standing");
        assert_eq!(brain.status.doing, "idle");
        assert_eq!((brain.status.plans_done, brain.status.changes_of_mind), (0, 0));
        assert_eq!(brain.wants_a_break(), None);
        // The stand over, it is time to log off: for half an hour, as written.
        live(&mut brain, 591.0, 20.0);
        assert_eq!(brain.wants_a_break(), Some(1800.0));
    }

    #[test]
    fn nobody_stands_stock_still_for_a_quarter_of_an_hour() {
        // Whether it stands about, where a coin decides if it looks another way,
        // or waits for something, where nothing does.
        for step in ["{ idle = [7200, 7200] }", "{ wait = [3600, 3600] }"] {
            let mut brain = brain(&format!("[plan.main]\nsteps = [{step}]\n"));
            let world = world();
            let (mut last, mut longest) = (0.0, 0.0_f64);
            for second in 1..40 * 3600 {
                let mut out = Vec::new();
                brain.tick(&world, f64::from(second), &mut out);
                if turns(&out) > 0 {
                    longest = longest.max(f64::from(second) - last);
                    last = f64::from(second);
                }
            }
            assert!(longest > 0.0 && longest < 660.0, "{step}: {longest} seconds without a sign of life");
        }
    }

    #[test]
    fn nobody_logs_off_in_a_fight_and_the_files_say_so_when_a_break_is_misplaced() {
        let mut brain = brain("[plan.main]\nsteps = [{ offline = [30, 30] }]\n");
        let mut world = world();
        world.conditions = Conditions::NONE.with(tree::IN_A_FIGHT);
        let mut out = Vec::new();
        for tick in 0..50 {
            brain.tick(&world, 1.0 + f64::from(tick) * 0.1, &mut out);
        }
        assert_eq!(brain.wants_a_break(), None, "the crossed swords are still up");
        world.conditions = Conditions::NONE;
        brain.tick(&world, 7.0, &mut out);
        assert_eq!(brain.wants_a_break(), Some(1800.0));
        // Steps after a break would never be done; a turn takes no time to stretch.
        let goal = "[goal.go]\nplan = \"main\"\nscore = [{ input = \"always\" }]\n";
        for (plan, complaint) in [
            ("steps = [{ offline = [5, 5] }, { turn = \"north\" }]", "last step"),
            ("steps = [{ turn = \"north\", longer_for = \"personality.lazy\" }]", "takes its time"),
            ("steps = [{ idle = [5, 5], longer_for = \"need.hunt\" }]", "side of the personality"),
            ("steps = [{ offline = [0, 5] }]", "in minutes"),
        ] {
            let text = format!("{goal}[plan.main]\n{plan}\n");
            let error =
                Behavior::from_sources(&[("test.toml".to_string(), text)], &[], crate::profile::rules()).unwrap_err();
            assert!(format!("{error:#}").contains(complaint), "{plan}: {error:#}");
        }
    }

    #[test]
    fn with_no_plan_left_after_a_flight_it_walks_to_safety_before_it_rests() {
        let town = Rc::new(crate::knowledge::tests::knowledge(&[
            "###########",
            "#.........#",
            "#.........#",
            "#...:::::.#",
            "#...::T::.#",
            "###########",
        ]));
        let (street, temple) = (Position::new(101, 101, 7), Position::new(106, 104, 7));
        // Its plan fails at once: there is no hangout anywhere.
        let mut world = world();
        // Whether it is on its way out of there in any of these seconds.
        let walks_out = |brain: &mut Brain, world: &World, seconds: std::ops::Range<u32>| {
            let mut out_of_here = false;
            for second in seconds {
                brain.tick(world, f64::from(second), &mut Vec::new());
                out_of_here |= brain.status.activity == "getting out of here";
            }
            out_of_here
        };
        let after = |fled: bool| {
            let mut brain = brain("[plan.main]\nsteps = [{ walk_to = \"hangout\" }]\n");
            brain.shared.knowledge = Rc::clone(&town);
            brain.fled_at = fled.then_some(0.0);
            brain
        };
        world.pos = Some(street);
        let mut fled = after(true);
        assert!(walks_out(&mut fled, &world, 1..40) && fled.gets_out.is_some());
        // There, it makes plans again.
        world.pos = Some(temple);
        assert!(!walks_out(&mut fled, &world, 41..42) && fled.gets_out.is_none());
        // Out again, a plan that comes to nothing has nothing to do with that flight.
        world.pos = Some(street);
        assert!(!walks_out(&mut fled, &world, 43..280), "that is over");
        assert!(!walks_out(&mut after(false), &world, 1..40), "nothing was after it");
        // Shut out after a fight with a player, it does not stand and wait for that to end:
        // its plans go on, and it sets out once it may.
        world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
        let mut shut = after(true);
        assert!(!walks_out(&mut shut, &world, 1..40) && shut.gets_out.is_some());
        world.conditions = Conditions::NONE;
        assert!(walks_out(&mut shut, &world, 40..120));
    }

    #[test]
    fn who_wants_to_go_while_a_fight_still_counts_logs_off_in_a_protection_zone() {
        let town = crate::knowledge::tests::knowledge(&[
            "###########",
            "#.........#",
            "#.........#",
            "#...:::::.#",
            "#...::T::.#",
            "###########",
        ]);
        let town = Rc::new(town);
        let (street, temple) = (Position::new(101, 101, 7), Position::new(106, 104, 7));
        assert!(!town.is_safe(street) && town.is_safe(temple));
        let mut world = world();
        world.pos = Some(street);
        // Poison keeps the crossed swords up for minutes.
        world.conditions = Conditions::NONE.with(tree::IN_A_FIGHT);
        // On its own account, and because it was asked to.
        for asked in [false, true] {
            let step = if asked { "{ wait = [3600, 3600] }" } else { "{ offline = [30, 30] }" };
            let mut brain = brain(&format!("[plan.main]\nsteps = [{step}]\n"));
            brain.shared.knowledge = Rc::clone(&town);
            // Where it sets out for meanwhile.
            let pass = |brain: &mut Brain, world: &World, from: u32| {
                let mut to = None;
                for second in from..from + 60 {
                    if asked {
                        brain.make_room(world, f64::from(second));
                    }
                    brain.tick(world, f64::from(second), &mut Vec::new());
                    to = to.or(brain.mover.goal());
                }
                to
            };
            world.pos = Some(street);
            let to = pass(&mut brain, &world, 1).expect("it sets out");
            assert_eq!(brain.wants_a_break(), None, "asked: {asked}");
            assert!(town.is_safe(to), "asked: {asked}, to {to:?}");
            world.pos = Some(temple);
            pass(&mut brain, &world, 100);
            assert!(brain.wants_a_break().is_some() && brain.mover.goal().is_none(), "asked: {asked}");
            // Pushed out again while it waits for the server: back in.
            brain.leave(&mut Vec::new());
            world.pos = Some(street);
            assert!(!brain.walks_out(&world));
            brain.survive(&world, 200.0, &mut Vec::new());
            assert!(brain.mover.goal().is_some_and(|to| town.is_safe(to)), "asked: {asked}");
            assert!(brain.walks_out(&world), "it gets the time for that");
        }
        // Shut out everywhere, it goes on with what it was about, and tries again later.
        let mut lost = brain("[plan.main]\nsteps = [{ wait = [3600, 3600] }]\n");
        lost.shared.knowledge = town.clone();
        world.pos = Some(street);
        lost.making_room = Some((0.0, Some(0.0)));
        lost.make_room(&world, 1.0);
        assert!(lost.to_shelter);
        let mut tried = Vec::new();
        while let Some(to) = lost.mover.goal() {
            assert!(!tried.contains(&to), "{to:?} twice");
            tried.push(to);
            lost.mover.fail_for_tests(crate::mover::WalkFailure::NoWay);
            lost.make_room(&world, 1.0);
        }
        assert!(tried.len() > 1, "{tried:?}");
        for second in 2..11 {
            lost.make_room(&world, f64::from(second));
            assert!(!lost.to_shelter && lost.mover.goal().is_none() && lost.wants_a_break().is_none());
        }
        lost.plan_fights = true;
        lost.make_room(&world, 13.0);
        assert!(lost.to_shelter && !lost.plan_fights, "it looks again, and fights back by itself");
        // Let off, it has its plans back.
        lost.may_stay();
        assert!(!lost.to_shelter);
        // In the middle of a deal it stays until that is done.
        let mut brain = brain("[plan.main]\nsteps = [{ wait = [3600, 3600] }]\n");
        brain.shared.knowledge = town;
        world.conditions = Conditions::NONE;
        brain.at_a_counter = true;
        for second in 1..100 {
            brain.make_room(&world, f64::from(second));
        }
        assert_eq!(brain.wants_a_break(), None);
        brain.at_a_counter = false;
        brain.make_room(&world, 101.0);
        assert!(brain.wants_a_break().is_some());
    }

    #[test]
    fn a_bot_goes_to_bed_by_its_own_hours_and_no_break_ends_in_its_night() {
        // The first of the bots goes to bed at midnight or a little later.
        let hours = "[sleep.night]\nhours = [7, 7]\n";
        let goals = "[goal.bed]\nplan = \"bed\"\nweight = 2\nscore = [{ input = \"night\" }]\n\
                     [plan.bed]\nsteps = [{ offline = \"night\" }]\n";
        let day = |brain: &mut Brain, clock| {
            brain.clock = clock;
            live(brain, 1.0, 5.0);
            brain.wants_a_break()
        };
        let plans = format!("{hours}{goals}[plan.main]\nsteps = [{{ wait = 60 }}]\n");
        let (mut awake, mut sleepy) = (brain(&plans), brain(&plans));
        assert_eq!(day(&mut awake, || 1000.0 * 86400.0 + 12.0 * 3600.0), None);
        let left = day(&mut sleepy, || 1000.0 * 86400.0 + 3.0 * 3600.0).unwrap();
        assert!((4.0 * 3600.0..5.0 * 3600.0).contains(&left), "{left}");
        let mut needed = brain(&plans);
        needed.stay_up(true);
        assert_eq!(day(&mut needed, || 1000.0 * 86400.0 + 3.0 * 3600.0), None, "nobody could take its place");
        // Off for an hour just before midnight: back in the morning.
        let mut tired = brain(&format!("{hours}[plan.main]\nsteps = [{{ offline = [90, 90] }}]\n"));
        let left = day(&mut tired, || 1000.0 * 86400.0 - 1800.0).unwrap();
        assert!((7.0 * 3600.0..9.0 * 3600.0).contains(&left), "{left}");
    }

    #[test]
    fn times_are_longer_for_those_it_is_in_their_nature() {
        let plans = "[plan.main]\nsteps = [{ offline = [100, 100], longer_for = \"personality.lazy\" }]\n";
        let text = format!("[goal.go]\nplan = \"main\"\nscore = [{{ input = \"always\" }}]\n{plans}");
        let behavior =
            Rc::new(Behavior::from_sources(&[("test.toml".to_string(), text)], &[], crate::profile::rules()).unwrap());
        let away = |lazy: f64| {
            let personality = Personality { lazy, ..Personality::default() };
            let mut brain =
                Brain::new(Rc::clone(&behavior), personality, Vec::new(), Rng::seeded(7), Shared::default());
            live(&mut brain, 1.0, 1.0);
            brain.wants_a_break().unwrap() / 60.0
        };
        assert_eq!((away(0.0).round(), away(0.5).round(), away(1.0).round()), (60.0, 100.0, 140.0));
    }

    #[test]
    fn a_plan_sends_one_thing_per_tick() {
        let steps = vec!["{ turn = \"north\" }"; 30].join(", ");
        let mut brain = brain(&format!("[plan.main]\nsteps = [{steps}]\n"));
        let world = world();
        let mut total = 0;
        for tick in 0..30 {
            let mut out = Vec::new();
            brain.tick(&world, 1.0 + f64::from(tick) * 0.1, &mut out);
            assert!(turns(&out) <= 1, "tick {tick}: {out:?}");
            total += turns(&out);
        }
        assert_eq!(total, 30);
    }

    #[test]
    fn an_abandoned_plan_takes_its_unsaid_line_back_and_a_reload_keeps_cooldowns() {
        let plans = "[plan.main]\nsteps = [{ say = [\"hello there\"] }, { wait = 60 }]\n";
        let mut brain = brain(plans);
        let world = world();
        let mut out = Vec::new();
        brain.tick(&world, 1.0, &mut out);
        assert!(!brain.voice.is_idle(), "the line is being typed");
        // A reload while typing: the old plan is dropped, and its line with it.
        let text = "[need.restless]\nrise_per_minute = 1\nfall_per_minute = 1\n[goal.go]\nplan = \"main\"\ncooldown_seconds = 600\nscore = [{ input = \"always\" }]\n[plan.main]\nsteps = [{ turn = \"north\" }]\n".to_string();
        let reloaded =
            Rc::new(Behavior::from_sources(&[("test.toml".to_string(), text)], &[], crate::profile::rules()).unwrap());
        brain.set_behavior(Rc::clone(&reloaded));
        assert!(brain.voice.is_idle());
        for tick in 0..100 {
            brain.tick(&world, 2.0 + f64::from(tick) * 0.1, &mut out);
        }
        assert!(!out.iter().any(|m| matches!(m, Deed::Say(_))), "{out:?}");
        assert_eq!(turns(&out), 1, "the goal ran once and now rests");
        // Reloading again does not wake the resting goal.
        brain.set_behavior(reloaded);
        for tick in 0..100 {
            brain.tick(&world, 20.0 + f64::from(tick) * 0.1, &mut out);
        }
        assert_eq!(turns(&out), 1);
    }
}
