//! Reflexes: what the body does before the mind has a say. They are few and fast.
//!
//! - **Heal**: hurt enough, the bot says a healing spell it knows, or drinks a
//!   potion. It does so whatever else it is doing.
//! - **Flee**: attacked and badly hurt, or attacked by something that could kill it
//!   in two blows, the bot runs for the temple.
//! - **Fight back**: a bot that a monster attacks turns on it. With nothing to fight
//!   with, it walks on past what can hardly hurt it, and runs from the rest.
//!
//! Fleeing and fighting take the body away from whatever plan is running; the plan
//! starts over when the alarm has passed. The numbers come from the `[reflex.*]`
//! sections of the behavior files.

use super::band::Aid;
use super::duel::LET_GO_SECONDS;
use super::dull::Dull;
use super::pace::{self, Pace, Sight};
use super::pieces::Surroundings;
use super::temperament::People;
use super::{
    band, clearing, company, duel, flight, hunting, needs, pack, supplies, tree, Brain, Fight, Hunt, Topic,
    BESIEGED_SECONDS, MANA_OUT, SETS_OUT_SECONDS,
};
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::world::{Container, Creature, Event, Inventory, World};
use ot_data::spells::Spell;
use ot_data::{Arms, ItemTypes, WeaponKind};
use ot_game::deed::Speech;
use ot_game::report::Notice;
use ot_game::{Conditions, CreatureKind, Place, Position, Rules, Skull, Slot};
use ot_game::{Deed, Stance};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

pub(super) fn marked_foe(foe: &Creature) -> bool {
    !super::company::in_a_party(foe.party_shield) && hostile_skull(foe.skull)
}

fn hostile_skull(skull: Skull) -> bool {
    matches!(skull, Skull::Yellow | Skull::White | Skull::Red | Skull::Black)
}

fn direct(s: &Spell) -> bool {
    s.strikes_one() && s.need_target && s.direct_hit
}

fn alone_on_floor(world: &World) -> bool {
    !world.visible_creatures().any(|c| {
        c.kind == CreatureKind::Player && c.id != world.player_id && world.pos.is_some_and(|here| c.pos.z == here.z)
    })
}

pub(crate) fn monsters_around(world: &World) -> impl Iterator<Item = &Creature> {
    world.visible_creatures().filter(move |c| {
        c.kind == CreatureKind::Monster && c.health_percent > 0 && world.pos.is_some_and(|here| c.pos.is_adjacent(here))
    })
}

/// The best heal it can repeat as soon as the healing group is ready again.
fn ordinary_heal<'a>(world: &World, spells: impl Iterator<Item = &'a Spell>) -> Option<u32> {
    let fights = &world.rules.fights;
    spells
        .filter(|s| s.mana <= world.stats.max_mana)
        .filter(|s| fights.spell_seconds(s.cooldown_ms) <= fights.group_seconds(s.group_cooldown_ms))
        .max_by_key(|s| (s.level, s.mana))
        .map(|s| s.mana)
}

/// A bot in worse shape than this keeps the turn for a potion instead of a rune.
const RUNE_HEALTH: f64 = 0.7;
/// Somebody in sight with less than this may need a potion from it.
const FRIEND_HURT_PERCENT: u8 = 50;
/// A monster that shrugs off this much of a rune is not worth one.
const RESISTANT_PERCENT: i32 = 50;
/// Asking the server again for a target it did not take is not done faster than this.
const ASK_AGAIN_SECONDS: f64 = 1.0;
/// An attacker counts for this long after its last blow when no reflex says otherwise.
const CALM_AFTER_SECONDS: f64 = 8.0;
/// One who got away from a player mends itself up to this share of its health.
const MENDING_BELOW: f64 = 0.9;
/// A remedy the server refused is not tried again for this long.
const REFUSED_SECONDS: f64 = 600.0;
/// From this much mana on a mage's healing spell does as much as a health potion or more:
/// `exura gran` is the first. Badly hurt, it drinks for one of those before it says a weaker one.
const STRONG_SPELL_MANA: u32 = 70;
/// Those who fight from afar stand this far off at most, whatever the weapon reaches.
const STAND_OFF: u32 = 4;
/// A foe that takes no harm for this long is closed in on by a step: something
/// may be in the way of the shot.
const NO_EFFECT_SECONDS: f64 = 6.0;
/// After this many blows from one kind of monster the bot knows how hard they hit it,
/// through its armour, and no longer goes by the worst they could do.
const BLOWS_TO_KNOW: u32 = 20;
/// The target stands within reach and is none the worse for it for this long: a
/// server may have dropped the attack without a word. The bot attacks a monster again.
const ATTACK_AGAIN_SECONDS: f64 = 10.0;
/// The server's answer to a spell or a potion comes within this time.
pub(crate) const ANSWER_SECONDS: f64 = 1.0;
/// A bot on the run turns round again when it is this much above the health at
/// which it ran, as a share of full health.
const TURN_ROUND_MARGIN: f64 = 0.25;
/// Pressed is whom so many times the danger that makes it run would make run.
const PRESSED: f64 = 1.5;
/// Getting past a monster takes about so long. Whoever cannot fight walks on past those that
/// take no more than this share of the health it has now in that time, with one round of
/// their worst blows to begin with. That is by the book, which knows nothing of its armour:
/// as a rule they take much less.
const PASSES_SECONDS: f64 = 5.0;
const HARDLY_HURTS: f64 = 0.6;
/// They come along, though, and with this share of its full health lost to them on the way
/// it has not got past them: it runs while there is enough left for that.
const WORN_DOWN: f64 = 0.25;
/// Out hunting, a bot puts up for so long with those its weapon does nothing to while it
/// wounds nobody else. Then it goes elsewhere.
const PUTS_UP_SECONDS: f64 = 15.0;
/// After a death, a bot runs this much sooner.
const CAREFUL_FACTOR: f64 = 1.5;
/// With no more than this share of its mana a bot has no spells to live on.
const HARDLY_ANY_MANA: f64 = 0.15;
/// Setting out for safety again (the way was blocked, or led nowhere safe) is not
/// tried more often than this.
const SET_OUT_AGAIN_SECONDS: f64 = 1.0;
/// On the run and not a step further for this long: something stands in the only
/// way out, even if there is a free tile beside the bot.
const HELD_UP_SECONDS: f64 = 4.0;
/// Then it tries for this long to get away in another direction, but not again and again:
/// two ways that lead nowhere are not a way out. Else it fights its way out for so long.
const ASIDE_SECONDS: f64 = 3.0;
const ASIDE_AGAIN_SECONDS: f64 = 45.0;
const CUTS_SECONDS: f64 = 8.0;
/// And for so long when it has run for minutes and got nowhere.
const STANDS_SECONDS: f64 = 60.0;
/// After that it all begins again, with so long for the straight way.
const TRIES_AGAIN_SECONDS: f64 = 2.0;
/// A safe place it sees, and could walk to in so many steps, it runs to before any other;
/// and so often it looks for one. To the one it has chosen it keeps for so long, though it
/// may take more steps than it looked: it does not run to and fro between two.
const REFUGE_STEPS: u32 = 8;
const REFUGE_SECONDS: f64 = 1.0;
const REFUGE_HOLDS: f64 = 15.0;
/// So many steps more it takes to one where it does not block a doorway.
const REFUGE_ROOM_STEPS: u32 = 2;
/// This far away, in steps, it looks for a place to get to in another direction.
const ASIDE_TILES: std::ops::RangeInclusive<u32> = 3..=6;
/// Below this share of its health it runs through fire rather than stay. Before that only
/// when it has not got anywhere for a moment.
const BRAVES_FIRE_SHARE: f64 = 0.5;
const BRAVES_FIRE_SECONDS: f64 = 2.0;
/// Using something the character carries, as with a hotkey: the server looks for it.
const CARRIED: Place = Place::Anywhere;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReflexDefs {
    /// `None`: the bot lets itself be bitten.
    pub fight_back: Option<FightBack>,
    pub heal: Option<Heal>,
    pub flee: Option<Flee>,
    /// `None`: it fights with its weapon alone.
    pub strike: Option<Strike>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FightBack {
    /// An attacker that has not struck for this long is no longer one.
    pub calm_after_seconds: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Potion {
    pub name: String,
    pub level: u16,
    pub vocations: Vec<String>,
}

impl Potion {
    pub fn fits(&self, vocation: &str, level: u16) -> bool {
        level >= self.level
            && (self.vocations.is_empty() || self.vocations.iter().any(|v| v.eq_ignore_ascii_case(vocation)))
    }

    pub fn for_anyone(&self) -> bool {
        self.level == 0 && self.vocations.is_empty()
    }
}

#[cfg(test)]
impl From<&str> for Potion {
    fn from(name: &str) -> Self {
        Self { name: name.into(), level: 0, vocations: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heal {
    /// Heal when health is below this share of full health.
    pub below: f64,
    /// Potions to drink when no spell can be cast, best first.
    pub potions: Vec<Potion>,
    /// Potions that give mana, to pay for a healing spell with.
    pub mana_potions: Vec<Potion>,
}

/// Attack spells.
#[derive(Clone, Debug, PartialEq)]
pub struct Strike {
    /// The share of its mana it usually keeps for healing.
    pub keep_mana: f64,
    /// With this many monsters beside it, it saves for a strike all around.
    pub crowd: usize,
    pub runes: Vec<Rune>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuneKind {
    Ordinary,
    Strong,
    Spare,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rune {
    pub name: String,
    pub vocations: Vec<String>,
    pub count: u32,
    pub health: u32,
    pub kind: RuneKind,
}

impl Rune {
    pub fn usable<'a>(&self, world: &World, runes: &'a [Spell], vocation: &str) -> Option<&'a Spell> {
        if !self.vocations.iter().any(|v| v == vocation) {
            return None;
        }
        runes.iter().find(|s| {
            s.name.eq_ignore_ascii_case(&self.name)
                && s.level <= u32::from(world.stats.level)
                && s.magic_level <= u32::from(world.stats.magic_level)
                && (s.vocations.is_empty() || s.vocations.iter().any(|v| v == vocation))
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flee {
    /// Run when attacked with health below this share of full health. A brave bot
    /// runs later, a timid one sooner.
    pub below: f64,
    /// After a death the bot runs sooner for this long.
    pub careful_minutes: f64,
}

/// Whom the reflexes act for.
#[derive(Clone, Copy, Debug)]
pub struct Me<'a> {
    pub carried: &'a [ot_game::Item],
    pub vocation: &'a str,
    /// 0 to 1.
    pub brave: f64,
    /// It died not long ago, or has nothing left to heal itself with: it runs sooner.
    pub careful: bool,
    /// A player it decided to fight in defence of itself or a friend.
    pub fights: Option<u32>,
    /// A hunt checked again for this strike.
    pub(super) skull_target: Option<u32>,
    /// It has nothing to fight with, such as a bow without arrows or a wand without mana.
    pub harmless: bool,
    /// What it is about leads it somewhere: it does not just stand there.
    pub on_its_way: bool,
    /// It goes where a friend goes, even when both stand still.
    pub in_company: bool,
    /// It is out hunting just now: there may be others to fight.
    pub hunting: bool,
    /// It has made up its mind to get away from a player, blows or no blows.
    pub runs: bool,
    /// Where to, when it may not enter a safe place.
    pub away: Option<Position>,
    /// It was asked to leave the game: no time to see off one monster after another.
    pub leaving: bool,
    /// It stays in the safe place it is in, and mends.
    pub stays: bool,
    /// It drinks for its mana, hurt or not: a mage out of mana that waiting does not bring
    /// back (nothing to eat, and no money for food), or one in a fight on a hunt whose mana
    /// no longer pays for its best healing spell.
    pub parched: bool,
    /// Hurt, and nothing left to heal itself with: one at a time it still fights, or two that
    /// can hardly hurt it, no more.
    pub bare: bool,
    /// What lives where it is hunting, if it is up to that, and whatever else is at it
    /// that it is up to: blows of these are part of the game.
    pub hunts: &'a [(String, u32)],
}

/// What a reflex wants the body for.
#[derive(Clone, Debug, PartialEq)]
pub enum Urge {
    /// To stay where it is, for that is a safe place.
    Stay,
    Help {
        at: Position,
    },
    Flee {
        to: Position,
    },
    Fight {
        id: u32,
    },
}

struct Truce {
    id: Option<u32>,
    name: String,
    until: f64,
}

struct PlayerBlows {
    last: f64,
    /// The most recent pair close enough to count as going on.
    pair: Option<(f64, f64)>,
}

#[derive(Default)]
pub struct Reflexes {
    truces: Vec<Truce>,
    /// Who struck at the bot, and when last.
    attackers: HashMap<u32, f64>,
    /// Distinct blows. This alone never gives us a target.
    player_blows: HashMap<u32, PlayerBlows>,
    /// Only while answering a friend's live call. Never recorded as a blow at us.
    pub(super) helping: Option<u32>,
    /// When the server last told of a blow by each player.
    last_told: HashMap<u32, f64>,
    /// When it last burnt, bled or was poisoned.
    lingered_at: Option<f64>,
    /// The one that closes its way, and the target it has only for that.
    clearing: Option<u32>,
    begun: Option<u32>,
    /// Blows struck at the bot since it last looked who they came from.
    struck: HashMap<u32, u32>,
    /// How often each kind of monster, by lower-case name, has struck at it.
    blows_from: HashMap<String, u32>,
    /// The most one blow took, by who the server said it came from ("a troll").
    hardest: HashMap<String, u32>,
    /// How the fight from afar is going.
    aim: Option<Aim>,
    /// The player for whom the safety catch is off.
    catch_off: Option<u32>,
    /// Whom it struck, and when last. A burn can kill after the fight has moved on.
    pub(super) struck_players: Vec<(u32, String, f64)>,
    /// The creature the server was last asked to attack, and when.
    target: Option<u32>,
    asked_at: f64,
    /// In a killer's mood it must have an attack to cancel before it follows a player.
    pub(super) wait_for_attack: bool,
    fleeing: bool,
    /// Not much more, and it has to run: time to heal.
    pub(super) pressed: bool,
    /// Low health or a blow it may not survive would alone make it run.
    pub(super) runs_for_life: bool,
    next_remedy: f64,
    /// Give a potion or spell time to help before trying the other.
    next_aid: f64,
    /// The same for potions: the server has the next one wait, but no spell.
    next_potion: f64,
    /// When each spell may be said again: some have a long pause of their own.
    ready_at: HashMap<String, f64>,
    /// When the walk to safety was last set out on.
    set_out_at: f64,
    /// Running came to where there is no way on: until then it stands its ground.
    no_way_until: f64,
    /// Who is after it just now, and whether it has nothing to fight them with.
    after_it_now: Vec<u32>,
    harmless: bool,
    /// Since when only those are at it that its weapon does nothing to, and it has wounded
    /// nobody else.
    in_vain_since: Option<f64>,
    /// The health it had when it began to walk on past those that are at it.
    walked_on_with: Option<u32>,
    /// What its weapon or spells do nothing to.
    pub(super) dull: Dull,
    /// Strike costs it ran short of. Wait for two before counting on one again.
    short_of_mana: HashSet<u32>,
    /// Where the bot stands on the run, since when, and when it last looked.
    held_up: Option<(Position, f64, f64)>,
    /// Where else it tries to get to while the straight way is closed, and until when.
    aside: Option<(Position, f64)>,
    /// Not before then does it look for such a place again.
    aside_again_at: f64,
    /// The nearest safe place it saw a way to and until when it keeps to that, and when it
    /// looks again.
    refuge: Option<(Position, f64)>,
    refuge_again_at: f64,
    /// The monster it is cutting down to get out.
    cutting: Option<u32>,
    /// The remedy last tried, and when.
    tried: Option<(String, f64)>,
    /// Whether that was a potion for its mana.
    for_mana: bool,
    /// Whether it was a potion at all, and no spell.
    drank: bool,
    /// The last drink for its mana.
    sip: Option<Sip>,
    /// Remedies the server refused, and until when they are left alone.
    pub(super) refused: HashMap<String, f64>,
    /// The attack spell last said, and when; and when the next may be.
    struck_with: Option<(String, f64)>,
    next_strike: f64,
    /// How many potions are left, once the server has said.
    pub potions_left: Option<u32>,
    siege: Siege,
    brawl: Brawl,
    /// How quick this bot is.
    pub pace: Pace,
}

/// So many drinks for its mana in a row that changed nothing, and that potion is left alone
/// for a while.
const SIPS_IN_VAIN: u32 = 3;
/// A potion gives more mana than this, and what comes back by itself meanwhile is less.
const A_SIP: u32 = 20;

/// A drink for its mana: of what, how many of those it had, with how much mana, and how
/// often in a row it has drunk that and still had both.
#[derive(Debug)]
struct Sip {
    item: u16,
    left: u32,
    mana: u32,
    times: u32,
}

/// Fighting back against so many monsters in a row, and for so long, is no longer
/// seeing off the odd one on the way: they come back as fast as they fall.
const BRAWL_FOES: usize = 4;
const BRAWL_SECONDS: f64 = 60.0;
/// The same for a bot that was asked to leave the game.
const BRAWL_FOES_LEAVING: usize = 2;
const BRAWL_SECONDS_LEAVING: f64 = 10.0;
/// With so long between two blows, the next fight is another one.
const BRAWL_PAUSE_SECONDS: f64 = 15.0;

/// Whoever has come this many tiles further meanwhile is getting on.
const BRAWL_REACH: u32 = 5;

/// The monsters a bot has been fighting back against in one place, without a pause.
#[derive(Debug, Default)]
struct Brawl {
    foes: Vec<u32>,
    at: Position,
    since: f64,
    last: f64,
    /// It has had enough, and is on its way out.
    over: bool,
}

impl Brawl {
    fn goes_on(&mut self, foe: u32, here: Position, now: f64) {
        self.calms_down(now);
        if self.foes.is_empty() || self.at.z != here.z || self.at.distance(here) > BRAWL_REACH {
            *self = Brawl { at: here, since: now, ..Brawl::default() };
        }
        self.last = now;
        if !self.foes.contains(&foe) {
            self.foes.push(foe);
        }
    }

    fn calms_down(&mut self, now: f64) {
        if now - self.last > BRAWL_PAUSE_SECONDS {
            *self = Brawl::default();
        }
    }

    /// Whether to walk out of it.
    fn enough(&mut self, leaving: bool, attacked: bool, now: f64) -> bool {
        if self.over && attacked {
            self.last = now;
        }
        self.calms_down(now);
        let (foes, seconds) =
            if leaving { (BRAWL_FOES_LEAVING, BRAWL_SECONDS_LEAVING) } else { (BRAWL_FOES, BRAWL_SECONDS) };
        self.over |= self.foes.len() >= foes && now - self.since >= seconds;
        self.over
    }
}

/// Whoever reaches safety so long after it last ran has not run there.
const CHASE_SECONDS: f64 = 90.0;
/// Out of sight for so long, the monsters have gone.
const UNSEEN_SECONDS: f64 = 15.0;
/// So many flights within this time, or one of them outside for so long, and
/// waiting is no use.
const FLIGHTS: usize = 3;
const FLIGHTS_SECONDS: f64 = 600.0;
const SIEGE_SECONDS: f64 = 240.0;

/// What a bot that ran from monsters into a safe place knows of those outside.
/// Without it, it would forget them the moment nothing can hurt it, and walk out
/// to them again and again.
#[derive(Debug, Default)]
struct Siege {
    /// The monsters it ran from, and when it last did.
    chasers: Vec<u32>,
    ran_at: f64,
    /// Since when it has been in safety, and when it last saw one of them.
    sheltered: Option<f64>,
    seen_at: f64,
    /// When it had to run into safety lately and one of them came along.
    flights: Vec<f64>,
}

impl Siege {
    fn runs_from(&mut self, monsters: impl Iterator<Item = u32>, now: f64) {
        let before = self.chasers.len();
        self.chasers.extend(monsters);
        if self.chasers.len() > before {
            self.chasers.sort_unstable();
            self.chasers.dedup();
        }
        if !self.chasers.is_empty() {
            (self.ran_at, self.sheltered) = (now, None);
        }
    }

    /// In a safe place: whether to stay in it.
    fn stays(&mut self, world: &World, here: Position, now: f64) -> bool {
        if self.chasers.is_empty() {
            return false;
        }
        if self.sheltered.is_none() {
            if now - self.ran_at > CHASE_SECONDS {
                self.chasers.clear();
                return false;
            }
            (self.sheltered, self.seen_at) = (Some(now), now);
            self.flights.retain(|at| now - at < FLIGHTS_SECONDS);
        }
        // The world remembers creatures that are out of sight.
        let waits = |c: &crate::world::Creature| c.visible && c.pos.z == here.z && c.health_percent > 0;
        if self.chasers.iter().any(|id| world.creatures.get(id).is_some_and(waits)) {
            self.seen_at = now;
            if self.flights.last().is_none_or(|at| Some(*at) < self.sheltered) {
                self.flights.push(now);
            }
        }
        if now - self.seen_at < UNSEEN_SECONDS || self.gives_up(now) {
            return true;
        }
        (self.chasers, self.sheltered) = (Vec::new(), None);
        false
    }

    /// They will not go away while it is here.
    fn gives_up(&self, now: f64) -> bool {
        self.sheltered.is_some_and(|since| self.flights.len() >= FLIGHTS || now - since > SIEGE_SECONDS)
    }
}

impl Reflexes {
    pub fn on_events(&mut self, events: &[Event], rules: &Rules, now: f64) {
        self.dull.settle(now);
        for event in events {
            match event {
                Event::AttackedBy { id } if self.helping != Some(*id) && !self.spares(*id, now) => {
                    // A player's blow that landed counts for longer than this.
                    let at = self.attackers.entry(*id).or_insert(now);
                    *at = at.max(now);
                    *self.struck.entry(*id).or_default() += 1;
                }
                Event::ManaSpent { amount } => self.dull.spent(*amount, now),
                Event::CreatureHealth { id, old, new } if new < old => {
                    if self.target == Some(*id) {
                        // It does find others to fight.
                        self.in_vain_since = self.in_vain_since.map(|_| now);
                    }
                    self.dull.is_wounded(*id, self.target == Some(*id), rules.fights.turn_seconds, now)
                }
                Event::CreatureGone { id } => {
                    self.forget_player(*id);
                    self.dull.is_gone(*id);
                    if self.target == Some(*id) {
                        (self.target, self.aim) = (None, None);
                        self.pace.forget_foes();
                    }
                }
                Event::TargetLost => {
                    self.dull.lost_target(now);
                    (self.target, self.aim) = (None, None);
                    self.pace.forget_foes();
                }
                Event::Died => {
                    self.dull.interrupted(now);
                    self.attackers.clear();
                    self.player_blows.clear();
                    self.clearing = None;
                    // It wakes up with less on it: what it knew of blows is no use.
                    (self.blows_from, self.hardest) = Default::default();
                    (self.target, self.aim) = (None, None);
                    self.fleeing = false;
                    (self.siege, self.brawl) = Default::default();
                }
                Event::Message { class, text } => self.on_message(*class, text, rules, now),
                _ => {}
            }
        }
    }

    /// What the server says about a spell or a potion just tried, in the words
    /// the rules give for it.
    fn on_message(&mut self, class: Notice, text: &str, rules: &Rules, now: f64) {
        // Even a refusal we do not recognise casts doubt on the last attack spell.
        if class == Notice::Small {
            self.dull.interrupted(now);
        }
        let lines = &rules.lines;
        let blow = super::blow(lines, text).filter(|(who, by)| *who == lines.you && !self.return_blow(by, now));
        if let Some((who, by)) = blow {
            let lost = text[who.len()..].split_whitespace().find_map(|word| word.parse::<u32>().ok()).unwrap_or(0);
            let hardest = self.hardest.entry(by.to_lowercase()).or_default();
            *hardest = lost.max(*hardest);
        }
        let tried = self.tried.as_ref().filter(|(_, at)| now - at <= ANSWER_SECONDS).map(|(what, _)| what.clone());
        let Some(what) = tried else {
            let struck = self.struck_with.as_ref().filter(|(_, at)| now - at <= ANSWER_SECONDS);
            let Some(what) = struck.map(|(what, _)| what.clone()).filter(|_| class == Notice::Small) else { return };
            let said = text.to_lowercase();
            if said.contains(lines.too_soon) {
                self.next_strike = self.next_strike.max(now + rules.fights.exhausted_seconds);
            } else if lines.lasting_refusals.iter().any(|phrase| said.contains(phrase)) {
                self.refused.insert(what, now + REFUSED_SECONDS);
            }
            return;
        };
        let said = text.to_lowercase();
        // Only what is about this remedy: the bot also eats, and that reads alike.
        if class == Notice::Look && said.starts_with(lines.using) && said.contains(&what.to_lowercase()) {
            // "Using one of 10 health potions...", "Using the last health potion..."
            let before = said.split_whitespace().find_map(|word| word.parse::<u32>().ok()).unwrap_or(1);
            // What gives mana heals nobody by itself: it is not counted with the others.
            if !self.for_mana {
                self.potions_left = Some(before.saturating_sub(1));
            }
            if before <= 1 {
                self.refused.insert(what, now + REFUSED_SECONDS);
            }
        } else if class == Notice::Status
            && lines.remedy_worked.iter().any(|start| said.starts_with(start))
            && !text.starts_with(lines.healed_by)
        {
            // It worked; whatever the server says next is about something else.
            self.tried = None;
        } else if class == Notice::Small {
            // Other small notices turn up at any time ("Target lost."): only what
            // reads like a refusal of the remedy counts. Too soon passes by itself;
            // the wrong vocation, a missing potion or an unlearnt spell do not.
            if said.contains(lines.too_soon) {
                let clock = if self.drank { &mut self.next_potion } else { &mut self.next_remedy };
                *clock = clock.max(now + rules.fights.exhausted_seconds);
                self.ready_at.remove(&what);
                self.tried = None;
            } else if lines.lasting_refusals.iter().any(|phrase| said.contains(phrase)) {
                self.refused.insert(what.clone(), now + REFUSED_SECONDS);
                self.ready_at.remove(&what);
                self.tried = None;
            }
        }
    }

    pub fn at(pace: Pace) -> Self {
        Self { pace, ..Self::default() }
    }

    /// Whether it has taken in by now what it sees, and can act on it.
    pub fn ready(&mut self, sight: Sight, world: &World, now: f64) -> bool {
        let trouble = self.trouble(world, now);
        self.pace.ready(sight, trouble, now)
    }

    fn trouble(&self, world: &World, now: f64) -> f64 {
        let at_it = self.attackers.values().filter(|at| now - **at < CALM_AFTER_SECONDS).count();
        pace::trouble(health_share(world), at_it)
    }

    /// Whether it needs a remedy and has noticed that. To be asked in every step, also
    /// when its hands are not free: a wound that has closed is not one it knows of.
    pub fn notices_wounds(&mut self, defs: &ReflexDefs, world: &World, me: Me, now: f64) -> bool {
        let Some(heal) = defs.heal.as_ref() else { return false };
        let hurt = health_share(world) < self.heals_below(heal, me);
        let there = !world.dead && world.stats.max_health > 0;
        let mut noticed = false;
        for (sight, is_so) in [(Sight::Wound, hurt), (Sight::Thirst, me.parched)] {
            if there && is_so {
                noticed |= self.ready(sight, world, now);
            } else {
                self.pace.forget(sight);
            }
        }
        // Thirst alone does not have it see to a wound it has not felt yet.
        noticed && (!hurt || self.ready(Sight::Wound, world, now))
    }

    /// One who has just got away, or is about to, casts for smaller wounds too.
    /// So does one that will have to run if it waits any longer.
    fn heals_below(&self, heal: &Heal, me: Me) -> f64 {
        let mending = me.runs || me.stays || self.pressed;
        if mending {
            heal.below.max(MENDING_BELOW)
        } else {
            heal.below
        }
    }

    /// Heals when hurt. Returns what it did, for the debug view.
    pub fn heal(
        &mut self,
        defs: &ReflexDefs,
        around: &Surroundings,
        me: Me,
        rng: &mut Rng,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let heal = defs.heal.as_ref()?;
        let (world, stats) = (around.world, &around.world.stats);
        let unhurt = health_share(world) >= self.heals_below(heal, me);
        let bad = health_share(world) < heal.below;
        let ready = now >= self.next_remedy;
        if !self.notices_wounds(defs, world, me, now) {
            return None;
        }
        self.refused.retain(|_, until| *until > now);
        let known = || {
            let healing = around.knowledge.healing.iter();
            healing
                .filter(|s| s.castable_by(me.vocation, u32::from(stats.level)) && !self.refused.contains_key(&s.words))
        };
        let mage = matches!(me.vocation.to_lowercase().as_str(), "sorcerer" | "druid");
        let strong = known()
            .filter(|s| mage && s.mana >= STRONG_SPELL_MANA && s.mana <= stats.max_mana)
            .max_by_key(|s| (s.level, s.mana));
        let drinks_for_strong = bad && strong.is_some_and(|s| s.mana > stats.mana);
        // In danger it does both, as players do: the server's clock for potions is not the one
        // for spells. A mage's strong spell is worth more, so it drinks for that one first.
        let low = defs.flee.as_ref().is_some_and(|flee| health_share(world) < flee.below);
        let seen = |id| world.inventory.items().chain(me.carried).any(|i| i.id == id);
        let has_mana_potion = heal.mana_potions.iter().any(|p| {
            p.fits(me.vocation, stats.level)
                && !self.refused.contains_key(&p.name)
                && world.item_types().id_of(&p.name).is_some_and(seen)
        });
        let in_danger = bad && (low || self.runs_for_life) && !(drinks_for_strong && has_mana_potion);
        // One answer at a time, or a refusal of the bottle would be taken for one of the spell,
        // also when the danger has just passed. A drink for its mana gets none.
        if (in_danger || self.drank) && !self.for_mana && self.remedy_pending(now) {
            return None;
        }
        // For that it need not wait until it may heal itself again.
        let can_drink = now >= self.next_potion && (ready || drinks_for_strong || in_danger);
        if !ready && !can_drink {
            return None;
        }
        // The best spell it can cast: the one that asks most of its caster.
        let spell = known()
            .filter(|s| ready && !unhurt && s.mana <= stats.mana)
            .filter(|s| self.ready_at.get(&s.words).is_none_or(|at| now >= *at))
            .max_by_key(|s| (s.level, s.mana));
        // One for its mana also helps where a spell fails for want of nothing else.
        let short_of_mana = !known().any(|s| s.mana <= stats.mana) && known().any(|s| s.mana <= stats.max_mana);
        // A spell that heals in a moment is not kept waiting for any other drink.
        let casts_soon = !unhurt && known().any(|s| s.mana <= stats.mana);
        let thirsty = (me.parched && !casts_soon) || drinks_for_strong || (bad && short_of_mana);
        // The book gives no healing amounts. In danger or among many, prefer a bottle to a
        // spell costing less than half what the best ordinary heal costs.
        let weak = |s: &Spell| ordinary_heal(world, known()).is_some_and(|mana| s.mana.saturating_mul(2) < mana);
        let among_many = || {
            alone_on_floor(world)
                && defs.strike.as_ref().is_some_and(|strike| !self.crowd_spells(strike, around, me, now).is_empty())
        };
        let needs_health =
            can_drink && bad && (ready || in_danger) && spell.is_none_or(|s| weak(s) && (in_danger || among_many()));
        let health = heal.potions.iter().filter(|_| needs_health).map(|p| (p, false));
        let mana = heal.mana_potions.iter().filter(|_| can_drink && thirsty).map(|p| (p, true));
        let mut drinks: Vec<_> = health.chain(mana).filter(|(p, _)| p.fits(me.vocation, stats.level)).collect();
        // The server searches every bag. Try visible bottles first, then unseen ordinary ones.
        let urgent = health_share(world) < defs.flee.as_ref().map_or(heal.below, |flee| flee.below);
        drinks.sort_by_key(|(p, mana)| {
            let seen = world.item_types().id_of(&p.name).is_some_and(seen);
            // The list is strongest first. For smaller wounds use the weaker bottles first.
            (!seen, !seen && p.level > 0, *mana, if urgent { 0 } else { p.level })
        });
        for (potion, for_mana) in drinks {
            let name = &potion.name;
            if self.refused.contains_key(name) {
                continue;
            }
            let Some(item_id) = world.item_types().id_of(name) else { continue };
            // Only a bottle in sight is worth putting off a weaker spell for.
            if (spell.is_some() || !ready || (for_mana && casts_soon)) && !seen(item_id) {
                continue;
            }
            if for_mana && self.drank_in_vain(item_id, world) {
                self.refused.insert(name.clone(), now + REFUSED_SECONDS);
                continue;
            }
            let creature_id = world.player_id;
            out.push(Deed::UseOnCreature { from: CARRIED, item_id, creature_id });
            (self.tried, self.for_mana, self.drank) = (Some((name.clone(), now)), for_mana, true);
            let pause = now + rng.range(0.15, 0.7);
            self.next_potion = pause + world.rules.fights.potion_seconds;
            // A drink for its mana, or in danger, must not keep it from casting right after.
            self.next_remedy = if for_mana || in_danger { self.next_remedy.max(pause) } else { self.next_potion };
            return Some(format!("healing: {name}"));
        }
        let spell = spell?;
        out.push(Deed::Say(Speech::Say(spell.words.clone())));
        self.said_heal(world, spell, rng, now);
        if in_danger {
            // One hand after the other.
            self.next_potion = self.next_potion.max(now + rng.range(0.15, 0.7));
        }
        Some(format!("healing: {}", spell.words))
    }

    fn said_heal(&mut self, world: &World, spell: &Spell, rng: &mut Rng, now: f64) {
        (self.tried, self.for_mana, self.drank) = (Some((spell.words.clone(), now)), false, false);
        // The spell's own pause holds back that spell; its group's, all healing.
        self.ready_at.insert(spell.words.clone(), now + world.rules.fights.spell_seconds(spell.cooldown_ms));
        let pause = world.rules.fights.group_seconds(spell.group_cooldown_ms);
        self.next_remedy = now + pause + rng.range(0.15, 0.7);
    }

    pub(super) fn may_aid(
        &self,
        pack: &super::pack::Pack,
        people: &super::temperament::People,
        friend: &Creature,
        bot: bool,
        aid: Aid,
        now: f64,
    ) -> bool {
        if now < self.next_aid || self.remedy_pending(now) || people.in_a_feud(&friend.name, now) {
            return false;
        }
        if friend.health_percent >= 30
            && pack.band.as_ref().is_some_and(|(bands, owner)| bands.borrow().just_helped(*owner, friend.id, aid))
        {
            return false;
        }
        bot || (!hostile_skull(friend.skull)
            && self.attackers.get(&friend.id).is_none_or(|at| now - at >= CALM_AFTER_SECONDS))
    }

    pub(super) fn aided(&mut self, pack: &super::pack::Pack, id: u32, aid: Aid, until: f64) {
        self.next_aid = until;
        if let Some((bands, owner)) = &pack.band {
            bands.borrow_mut().helped(*owner, id, aid);
        }
    }

    /// Keep one good heal for itself. Without a target, check only the mana cost.
    pub(super) fn friend_spell<'a>(
        &self,
        world: &World,
        knowledge: &'a crate::knowledge::Knowledge,
        vocation: &str,
        distance: Option<u32>,
        now: f64,
    ) -> Option<&'a Spell> {
        let stats = &world.stats;
        if stats.mana == 0 {
            return None;
        }
        let known = |s: &&Spell| {
            s.castable_by(vocation, u32::from(stats.level)) && s.magic_level <= u32::from(stats.magic_level)
        };
        let usable =
            |s: &Spell| s.soul <= u32::from(stats.soul) && self.refused.get(&s.words).is_none_or(|until| *until <= now);
        let own = knowledge.healing.iter().filter(known).filter(|s| usable(s) && s.mana <= stats.max_mana);
        let low = (f64::from(stats.max_mana) * HARDLY_ANY_MANA) as u32;
        let keep = own.max_by_key(|s| (s.level, s.mana)).map_or(0, |s| s.mana).max(low);
        knowledge
            .healing_others
            .iter()
            .filter(known)
            .filter(|s| s.mana.saturating_add(keep) <= stats.mana)
            .filter(|s| {
                distance.is_none_or(|tiles| {
                    usable(s)
                        && (s.range == 0 || tiles <= s.range)
                        && self.ready_at.get(&s.words).is_none_or(|at| now >= *at)
                })
            })
            .max_by_key(|s| (s.level, s.mana))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn heal_friend(
        &mut self,
        defs: &ReflexDefs,
        around: &Surroundings,
        me: Me,
        pack: &super::pack::Pack,
        ally: impl Fn(&Self, &Creature) -> bool,
        rng: &mut Rng,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let (world, knowledge) = (around.world, around.knowledge);
        let heal = defs.heal.as_ref()?;
        let here = world.pos?;
        if now < self.next_remedy
            || world.dead
            || knowledge.is_safe(here)
            || self.pressed
            || self.fleeing
            || me.runs
            || me.stays
            || me.leaving
            || me.parched
            || health_share(world) < self.heals_below(heal, me)
            || !self.stands_a_round(defs, world, knowledge, now)
        {
            return None;
        }
        let hurt = world.visible_creatures().filter(|c| {
            c.kind == CreatureKind::Player
                && c.id != world.player_id
                && c.pos.z == here.z
                && c.health_percent > 0
                && f64::from(c.health_percent) < heal.below * 100.0
                && ally(self, c)
                && !knowledge.is_safe(c.pos)
                && world.clear_shot(here, c.pos)
        });
        let (friend, spell) = hurt
            .filter_map(|c| {
                let spell = self.friend_spell(world, knowledge, me.vocation, Some(c.pos.distance(here)), now)?;
                Some((c, spell))
            })
            .min_by_key(|(c, _)| (c.health_percent, c.id))?;
        if !self.ready(Sight::Friend(friend.id), world, now) {
            return Some(format!("about to heal {}", friend.name));
        }
        out.push(Deed::Say(Speech::Say(format!("{} \"{}", spell.words, friend.name))));
        self.said_heal(world, spell, rng, now);
        self.aided(pack, friend.id, Aid::Spell, self.next_remedy);
        Some(format!("healing {} with {}", friend.name, spell.words))
    }

    /// Whether drinking this for its mana has done nothing a few times in a row: it still
    /// has as many of them, and no more mana. If not, this is one more drink.
    fn drank_in_vain(&mut self, item: u16, world: &World) -> bool {
        let bags = world.containers.values().flat_map(|bag| &bag.items);
        let left = world.inventory.items().chain(bags).filter(|i| i.id == item).map(|i| i.count()).sum();
        let mana = world.stats.mana;
        let same = self.sip.take().filter(|sip| (sip.item, sip.left) == (item, left) && mana < sip.mana + A_SIP);
        let times = same.map_or(0, |sip| sip.times);
        if times < SIPS_IN_VAIN {
            self.sip = Some(Sip { item, left, mana, times: times + 1 });
        }
        times >= SIPS_IN_VAIN
    }

    /// Whether it lives through one more round of blows from those at it: so long it has to
    /// do without a health potion after another one.
    pub fn stands_a_round(
        &self,
        defs: &ReflexDefs,
        world: &World,
        knowledge: &crate::knowledge::Knowledge,
        now: f64,
    ) -> bool {
        let foes = self.attackers_now(defs, world, now).into_iter().filter_map(|(id, _)| world.creatures.get(&id));
        let blows = foes.filter_map(|foe| Some(self.worst_blow(&foe.name, knowledge.beast(&foe.name)?.worst_hit)));
        blows.sum::<u32>() < world.stats.health
    }

    pub(super) fn hardest_from(&self, name: &str) -> u32 {
        self.hardest.get(&name.to_lowercase()).copied().unwrap_or(0)
    }

    pub(super) fn supplies(
        &self,
        defs: &ReflexDefs,
        around: &Surroundings,
        pack: &super::pack::Pack,
        mana_left: Option<f64>,
        now: f64,
    ) -> super::duel::Supplies {
        let world = around.world;
        let vocation = pack.vocation();
        let usable = |name: &str| self.refused.get(name).is_none_or(|until| *until <= now);
        let potions = |kinds: &[Potion]| {
            pack.at_hand(world)
                .filter(|item| {
                    let name = world.items().name(item.id);
                    kinds.iter().any(|p| {
                        p.name.eq_ignore_ascii_case(name) && p.fits(vocation, world.stats.level) && usable(&p.name)
                    })
                })
                .map(ot_game::Item::count)
                .sum()
        };
        let mut supplies = super::duel::Supplies { mana_left, ..Default::default() };
        if let Some(heal) = &defs.heal {
            supplies.health = potions(&heal.potions);
            supplies.mana = potions(&heal.mana_potions);
        }
        if let Some(strike) = &defs.strike {
            for rune in &strike.runes {
                let Some(s) = rune.usable(world, &around.knowledge.runes, vocation) else { continue };
                if direct(s) && usable(&s.name) {
                    let items = world.inventory.items().chain(pack.carried(world));
                    supplies.runes += items.filter(|i| i.id == s.rune_id).map(ot_game::Item::count).sum::<u32>();
                }
            }
        }
        supplies
    }

    /// A mark alone never makes an enemy. Without one a blow may count as starting a fight.
    fn may_answer(&self, around: &Surroundings, me: Me, foe: &Creature, now: f64) -> bool {
        let world = around.world;
        let fresh = |(id, at)| id == foe.id && now - at <= LET_GO_SECONDS;
        let hunted = me.skull_target == Some(foe.id);
        (hunted || me.fights == Some(foe.id))
            // It may be the burn that still hurts, and not they.
            && !self.lingers(world.conditions, now)
            && self.catch_off == Some(foe.id)
            && !self.fleeing
            && !me.runs
            && !me.stays
            && !me.leaving
            && !around.knowledge.is_safe(foe.pos)
            && !world.conditions.has(ot_game::Condition::InProtectionZone)
            && (hunted || marked_foe(foe))
            && (hunted || self.helping == Some(foe.id) || self.blows_of_players(world, now).into_iter().any(fresh))
    }

    fn can_hurt(&self, around: &Surroundings, s: &Spell, foe: &Creature, now: f64) -> bool {
        let elements = around.knowledge.elements.get(&foe.name.to_lowercase());
        elements.and_then(|e| e.get(&s.damage)).is_none_or(|&resistance| resistance < 100)
            && !self.dull.spell_in_vain(s, foe, now)
    }

    /// What it can hurt with a spell alone, whether or not it would cast just now.
    fn by_spell(&mut self, defs: &ReflexDefs, around: &Surroundings, me: Me, now: f64) {
        self.dull.by_spell.clear();
        let Some(strike) = &defs.strike else { return };
        let world = around.world;
        if me.harmless || !matches!(super::dull::weapon(world), Some((_, WeaponKind::Wand))) {
            return;
        }
        let stats = &world.stats;
        let reserve = (f64::from(stats.max_mana) * strike.keep_mana) as u32;
        let spare = stats.mana.saturating_sub(reserve);
        self.short_of_mana.retain(|&cost| spare / 2 < cost);
        for foe in world.visible_creatures() {
            if foe.kind != CreatureKind::Monster || !self.dull.does_nothing_to(world, &foe.name, now) {
                continue;
            }
            let strikes = around.knowledge.strikes.iter().filter(|s| {
                s.strikes_one()
                    && s.castable_by(me.vocation, u32::from(stats.level))
                    && self.refused.get(&s.words).is_none_or(|until| now >= *until)
                    && self.can_hurt(around, s, foe, now)
            });
            let Some(cost) = strikes.map(|s| s.mana).min() else { continue };
            if stats.mana < reserve.saturating_add(cost) {
                self.short_of_mana.insert(cost);
            } else if !self.short_of_mana.contains(&cost) {
                self.dull.by_spell.push(foe.id);
            }
        }
    }

    /// Which spells can hit a crowd, even if they are still cooling down.
    fn crowd_spells<'a>(&self, strike: &Strike, around: &Surroundings<'a>, me: Me, now: f64) -> Vec<&'a Spell> {
        let world = around.world;
        let level = u32::from(world.stats.level);
        let known = |s: &&Spell| s.castable_by(me.vocation, level) && !self.refused.contains_key(&s.words);
        let crowd = |s: &&Spell| {
            let foes = monsters_around(world).filter(|c| self.can_hurt(around, s, c, now));
            let foes: Vec<_> = foes.map(|c| (c.id, true)).collect();
            // A handful of rats is no crowd.
            foes.len() >= strike.crowd && !self.hardly_hurt(around, &foes)
        };
        around.knowledge.strikes.iter().filter(|s| s.strikes_around()).filter(known).filter(crowd).collect()
    }

    /// Casts at its target, or shoots a rune. Returns the words or the rune's name.
    ///
    /// What strikes all around the bot it says only among two monsters or more,
    /// and never with another player in sight: it would strike them too.
    pub fn strike(
        &mut self,
        defs: &ReflexDefs,
        around: &Surroundings,
        me: Me,
        rng: &mut Rng,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        self.dull.settle(now);
        let strike = defs.strike.as_ref()?;
        let (world, stats) = (around.world, &around.world.stats);
        let here = world.pos?;
        let foe = world.creatures.get(&self.target?).filter(|c| c.visible)?;
        if world.dead || foe.health_percent == 0 || foe.pos.z != here.z || now < self.next_strike {
            return None;
        }
        let player = match foe.kind {
            CreatureKind::Monster => false,
            CreatureKind::Player if self.may_answer(around, me, foe, now) => true,
            _ => return None,
        };
        let hurt = defs.heal.as_ref().is_some_and(|heal| {
            let below = if player { self.heals_below(heal, me) } else { heal.below };
            health_share(world) < below
        });
        if around.knowledge.is_safe(here) {
            return None;
        }
        self.refused.retain(|_, until| *until > now);
        let reserve = (f64::from(stats.max_mana) * strike.keep_mana) as u32;
        let distance = foe.pos.distance(here);
        let alone = alone_on_floor(world);
        let monsters = monsters_around(world).count();
        let crowd = if !player && alone && monsters >= strike.crowd {
            self.crowd_spells(strike, around, me, now)
        } else {
            Vec::new()
        };
        let saving = crowd.iter().map(|s| s.mana).min();
        if hurt && (saving.is_none() || !self.stands_a_round(defs, world, around.knowledge, now)) {
            return None;
        }
        let among_them = monsters >= 2 && alone && self.ready(Sight::Crowd, world, now);
        let clear = distance <= 1 || world.clear_shot(here, foe.pos);
        let reaches = |s: &Spell| {
            if player && !direct(s) {
                return false;
            }
            if s.rune {
                let (x, y) = if s.far_use { world.rules.fights.rune_range } else { (1, 1) };
                let near = here.x.abs_diff(foe.pos.x) <= x && here.y.abs_diff(foe.pos.y) <= y;
                clear && near && (s.range == 0 || distance <= s.range)
            } else if s.strikes_around() {
                among_them
            } else {
                distance <= s.range.max(1) && clear
            }
        };
        // The crowd around it need not include the one it has targeted.
        let aimed = |s: &Spell| !s.strikes_around() || distance == 1;
        let useful = |s: &&Spell| {
            if !s.strikes_around() || monsters < strike.crowd {
                player || !aimed(s) || !self.dull.spell_in_vain(s, foe, now)
            } else if saving.is_some() {
                crowd.contains(s)
            } else {
                // With the ordinary reserve it may still strike two.
                monsters_around(world).filter(|c| self.can_hurt(around, s, c, now)).count() >= 2
            }
        };
        let level = u32::from(stats.level);
        let known = |s: &&Spell| s.castable_by(me.vocation, level) && !self.refused.contains_key(&s.words);
        let healing = || around.knowledge.healing.iter().filter(known);
        let cornered = self.clearing == Some(foe.id)
            || (self.cutting == Some(foe.id) && self.gets_nowhere(now))
            || (distance == 1 && !ring(here).any(|p| world.standable(p)));
        // To cut its way out it spends down to the cheapest heal on the blocker.
        let minimum = || healing().map(|s| s.mana).fold(reserve, u32::min);
        let (keep_for_one, keep_for_all) = if let Some(mana) = saving {
            let carried = world.inventory.items().chain(me.carried);
            let keep = if hurt && now >= self.next_potion && self.has_health_potion(defs, world, me.vocation, carried) {
                0
            } else if hurt {
                ordinary_heal(world, healing())?
            } else {
                ordinary_heal(world, healing()).unwrap_or(reserve)
            };
            let needed = mana.saturating_add(keep);
            if !hurt && cornered && stats.mana < needed {
                (minimum(), if distance == 1 { minimum() } else { keep })
            } else if !among_them {
                return None;
            } else {
                (needed, keep)
            }
        } else if cornered && !player {
            let keep = minimum();
            (keep, if distance == 1 { keep } else { reserve })
        } else {
            (reserve, reserve)
        };
        let cost = |s: &Spell| s.mana.saturating_add(if s.strikes_around() { keep_for_all } else { keep_for_one });
        let spell = around
            .knowledge
            .strikes
            .iter()
            .filter(known)
            .filter(|s| !hurt || s.strikes_around())
            .filter(|s| cost(s) <= stats.mana && reaches(s))
            .filter(|s| self.ready_at.get(&s.words).is_none_or(|at| now >= *at))
            .filter(useful)
            .max_by_key(|s| (saving.is_some() && s.strikes_around(), s.level, s.mana));
        let rune = || {
            if hurt || now < self.next_potion || me.parched {
                return None;
            }
            if stats.max_health == 0 || health_share(world) < RUNE_HEALTH {
                return None;
            }
            // While hunting, save the next potion for somebody hurt beside it, too.
            let knowledge = around.knowledge;
            let hurt = |c: &crate::world::Creature| {
                c.kind == CreatureKind::Player && c.id != world.player_id && c.health_percent < FRIEND_HURT_PERCENT
            };
            if !self.stands_a_round(defs, world, knowledge, now) || (!player && world.visible_creatures().any(hurt)) {
                return None;
            }
            let usable = |r: &Rune| {
                let s = r.usable(world, &knowledge.runes, me.vocation)?;
                let ready = self.ready_at.get(&s.name).is_none_or(|at| now >= *at);
                let carried = || world.inventory.items().chain(me.carried).any(|i| i.id == s.rune_id);
                (ready && reaches(s) && !self.refused.contains_key(&s.name) && carried()).then_some(s)
            };
            if player {
                // Listed best first. Otherwise try a spell, then the cheaper end of the list.
                if self.pressed || health_share(world) <= 0.75 || foe.health_percent <= 20 {
                    return strike.runes.iter().find_map(usable);
                }
                return if spell.is_none() { strike.runes.iter().rev().find_map(usable) } else { None };
            }
            let health = u64::from(knowledge.beast(&foe.name)?.health) * u64::from(foe.health_percent);
            let elements = knowledge.elements.get(&foe.name.to_lowercase());
            strike.runes.iter().find_map(|r| {
                // Prefer the spare to any spell and a strong rune to a cheap single hit. Otherwise say the spell.
                let better = spell.is_none_or(|s| match r.kind {
                    RuneKind::Spare => true,
                    RuneKind::Strong => s.strikes_one() && s.mana <= 20,
                    RuneKind::Ordinary => false,
                });
                if !better || health < u64::from(r.health) * 100 {
                    return None;
                }
                let s = usable(r)?;
                let resistance = elements.and_then(|e| e.get(&s.damage)).copied().unwrap_or(0);
                (resistance < RESISTANT_PERCENT).then_some(s)
            })
        };
        let (attack, name) = if let Some(s) = rune() {
            out.push(Deed::UseOnCreature { from: CARRIED, item_id: s.rune_id, creature_id: foe.id });
            self.next_potion = now + world.rules.fights.potion_seconds;
            (s, &s.name)
        } else {
            let s = spell?;
            out.push(Deed::Say(Speech::Say(s.words.clone())));
            if !player && aimed(s) {
                self.dull.casts(world, s, foe, alone, now);
            }
            (s, &s.words)
        };
        if player {
            self.struck_player(foe, now);
        }
        self.struck_with = Some((name.clone(), now));
        self.ready_at.insert(name.clone(), now + world.rules.fights.spell_seconds(attack.cooldown_ms));
        let pause = world.rules.fights.group_seconds(attack.group_cooldown_ms);
        // People press the key when they think of it, not when the clock says so.
        self.next_strike = now + pause + rng.range(0.2, 2.5);
        Some(name.clone())
    }

    /// The names of all that are after the bot now, for its log.
    pub fn after_it(&self, defs: &ReflexDefs, world: &World, now: f64) -> String {
        let foes = self.attackers_now(defs, world, now);
        let names = foes.iter().filter_map(|(id, _)| Some(world.creatures.get(id)?.name.to_lowercase()));
        names.collect::<Vec<_>>().join(", ")
    }

    /// This one is an enemy like those that have struck at the bot, for as long as it is
    /// said again. After that only if it has struck.
    pub fn clears(&mut self, id: Option<u32>, defs: &ReflexDefs, mover: &mut Mover, now: f64, out: &mut Vec<Deed>) {
        self.begun = self.target.filter(|target| [self.begun, self.clearing].contains(&Some(*target)));
        self.clearing = id;
        if self.begun.is_some_and(|begun| id != Some(begun) && !self.struck_lately(begun, defs, now)) {
            self.stand_down(mover, out);
        }
    }

    /// Whether this one really struck lately. One that only stands in the way counts among the attackers too.
    pub fn struck_lately(&self, id: u32, defs: &ReflexDefs, now: f64) -> bool {
        self.attackers.get(&id).is_some_and(|at| now - at < calm(defs))
    }

    /// Everyone who struck at the bot lately and is still in sight: (id, monster?).
    pub(super) fn attackers_now(&self, defs: &ReflexDefs, world: &World, now: f64) -> Vec<(u32, bool)> {
        let Some(here) = world.pos else { return Vec::new() };
        let mut found: Vec<(u32, u8, u32, bool)> = world
            .visible_creatures()
            .filter(|c| c.kind != CreatureKind::Npc && c.pos.z == here.z && c.health_percent > 0)
            .filter(|c| self.clearing == Some(c.id) || self.struck_lately(c.id, defs, now))
            .map(|c| (c.pos.distance(here), c.health_percent, c.id, c.kind == CreatureKind::Monster))
            .collect();
        found.sort();
        found.into_iter().map(|(_, _, id, monster)| (id, monster)).collect()
    }

    /// The most one blow of this kind of monster is likely to take: by the book, or
    /// from experience, with something to spare, once there is enough of it.
    fn worst_blow(&self, name: &str, by_the_book: u32) -> u32 {
        let name = name.to_lowercase();
        if self.blows_from.get(&name).is_none_or(|blows| *blows < BLOWS_TO_KNOW) {
            return by_the_book;
        }
        let its = |by: &str| by.strip_suffix(name.as_str()).is_some_and(|rest| rest.is_empty() || rest.ends_with(' '));
        let felt = self.hardest.iter().filter(|(by, _)| its(by)).map(|(_, lost)| *lost).max().unwrap_or(0);
        (felt * 2).max(by_the_book / 5).min(by_the_book)
    }

    pub(super) fn low_health(&self, flee: &Flee, world: &World, brave: f64, careful: bool) -> bool {
        let factor = if careful { CAREFUL_FACTOR } else { 1.0 };
        let mut limit = (flee.below * (1.5 - brave.clamp(0.0, 1.0)) * factor).min(0.9);
        if self.fleeing {
            limit = (limit + TURN_ROUND_MARGIN).min(0.95);
        }
        health_share(world) < limit
    }

    /// Whether to run, and where to.
    fn wants_to_flee(
        &mut self,
        defs: &ReflexDefs,
        around: &Surroundings,
        me: Me,
        attackers: &[(u32, bool)],
        now: f64,
    ) -> bool {
        self.pressed = false;
        self.runs_for_life = false;
        let (Some(flee), Some(here)) = (&defs.flee, around.world.pos) else { return false };
        if around.knowledge.is_safe(here) {
            return false;
        }
        let low = self.low_health(flee, around.world, me.brave, me.careful);
        if attackers.is_empty() {
            let in_sight = |t: &Truce| {
                let foe = t.id.and_then(|id| around.world.creatures.get(&id));
                now < t.until && foe.is_some_and(|c| c.visible && c.pos.z == here.z && c.health_percent > 0)
            };
            self.runs_for_life = low && self.truces.iter().any(in_sight);
            return self.runs_for_life;
        }
        for (id, blows) in std::mem::take(&mut self.struck) {
            if let Some(foe) = around.world.creatures.get(&id).filter(|c| c.kind == CreatureKind::Monster) {
                *self.blows_from.entry(foe.name.to_lowercase()).or_default() += blows;
            }
        }
        // What the attackers could do with one blow each, as far as that is known.
        let foes = || attackers.iter().filter_map(|(id, _)| around.world.creatures.get(id));
        let came_for = |name: &str| me.hunts.iter().any(|(kind, _)| kind.eq_ignore_ascii_case(name));
        let up_to_it = foes().all(|c| c.kind == CreatureKind::Monster && came_for(&c.name));
        let blows = foes().filter_map(|c| {
            let beast = around.knowledge.beast(&c.name)?;
            Some(self.worst_blow(&c.name, if up_to_it { beast.hardest } else { beast.worst_hit }))
        });
        let (sum, hardest) = blows.fold((0, 0), |(sum, hardest): (u32, u32), blow| (sum + blow, hardest.max(blow)));
        // Two such rounds would kill; on the run, three: no turning round on a hair.
        // Whoever went looking for such monsters stays longer. They hardly ever do
        // their worst all together: the hardest blow counts in full, the others half.
        let (at_once, rounds) =
            if up_to_it { (hardest + (sum - hardest) / 2, (1.5 - me.brave).clamp(1.0, 1.5)) } else { (sum, 2.0) };
        let rounds = if self.fleeing { rounds + rounds.min(1.0) } else { rounds };
        let (danger, health) = (f64::from(at_once) * rounds, f64::from(around.world.stats.health));
        let deadly = danger >= health && at_once > 0;
        self.pressed = at_once > 0 && danger * PRESSED >= health;
        // With several of them still after it, one potion is no reason to turn round.
        // Unless there is no way to safety: then it makes a stand once it can.
        let several = attackers.len() > 1 && now >= self.no_way_until;
        let chased = self.fleeing && several;
        // Two that can hardly hurt it are not. More may well get all round it.
        let two_weak_ones = attackers.len() == 2 && self.hardly_hurt(around, attackers);
        let too_many = me.bare && several && !two_weak_ones;
        self.runs_for_life = low || deadly;
        self.runs_for_life || chased || too_many
    }

    /// Whether these can hardly hurt it, as well as it is now: see `HARDLY_HURTS`.
    fn hardly_hurt(&self, around: &Surroundings, attackers: &[(u32, bool)]) -> bool {
        // Of a player, or a monster nobody knows, there is no telling.
        let takes = |(id, _): &(u32, bool)| {
            let foe = around.world.creatures.get(id).filter(|c| c.kind == CreatureKind::Monster)?;
            let beast = around.knowledge.beast(&foe.name)?;
            // The worst by the book: what it has felt so far may have been the least of it.
            Some(f64::from(beast.worst_hit) + beast.damage_per_second * PASSES_SECONDS)
        };
        let taken = attackers.iter().map(takes).sum::<Option<f64>>();
        taken.is_some_and(|taken| taken <= f64::from(around.world.stats.health) * HARDLY_HURTS)
    }

    /// Whether a bot with nothing to fight them with walks on, or hunts on, whatever is at it:
    /// they can hardly hurt it, as well as it is now, have not worn it down on the way, and it
    /// gets on. Once it runs, it runs until it is rid of them.
    fn walks_on(&mut self, around: &Surroundings, me: Me, attackers: &[(u32, bool)], now: f64) -> bool {
        let Some(here) = around.world.pos else { return false };
        // The hunt goes on with others, if there are any, and as long as it can heal itself.
        let puts_up = self.in_vain_since.is_none_or(|since| now - since < PUTS_UP_SECONDS);
        let hunts_on = me.hunting && !me.harmless && !me.bare && puts_up;
        let in_company = me.in_company && !me.bare;
        let may = self.harmless && (me.on_its_way || hunts_on || in_company) && !me.leaving && !self.fleeing;
        if !may || attackers.is_empty() || around.knowledge.is_safe(here) {
            return false;
        }
        let stats = &around.world.stats;
        let lost = self.walked_on_with.get_or_insert(stats.health).saturating_sub(stats.health);
        let worn_down = f64::from(lost) >= f64::from(stats.max_health) * WORN_DOWN;
        if worn_down || !self.hardly_hurt(around, attackers) || !ring(here).any(|p| around.world.standable(p)) {
            return false;
        }
        self.cutting = None;
        // Waiting for a friend or hunting, it may well stand still.
        in_company || hunts_on || self.stuck_for(around.world, here, now) < self.held_up_seconds()
    }

    /// Whether anything it reckons with is after it. Somebody it lets go does not count.
    pub(super) fn is_hunted(&self) -> bool {
        !self.after_it_now.is_empty()
    }

    /// Whether the bot walks out of a fight because there is no end to it.
    pub fn has_had_enough(&self) -> bool {
        self.brawl.over
    }

    /// Whether the bot sits in safety from monsters that will not go away as long
    /// as it is there.
    pub fn besieged(&self, now: f64) -> bool {
        self.siege.gives_up(now)
    }

    /// Whether a reflex wants the body now, and what for.
    pub fn urge(&mut self, defs: &ReflexDefs, around: &Surroundings, me: Me, now: f64) -> Option<Urge> {
        if around.world.conditions.lingers() {
            self.lingered_at = Some(now);
        }
        self.by_spell(defs, around, me, now);
        let attackers = self.attackers_now(defs, around.world, now);
        self.after_it_now = attackers.iter().map(|(id, _)| *id).collect();
        let in_vain = |id: &u32| self.in_vain(around.world, *id, now);
        // Against these alone it has nothing to fight with.
        let all_in_vain = !attackers.is_empty() && self.after_it_now.iter().all(in_vain);
        self.in_vain_since = all_in_vain.then(|| self.in_vain_since.unwrap_or(now));
        self.harmless = me.harmless || all_in_vain;
        if attackers.is_empty() {
            // The next ones find it with its mind made up anew.
            self.no_way_until = now;
            self.walked_on_with = None;
        }
        let home = around.world.pos.and_then(|here| around.knowledge.home(here));
        let leaves = me.runs && around.world.pos.is_some_and(|here| !around.knowledge.is_safe(here));
        // In safety there is no fight to walk out of.
        if around.world.pos.is_some_and(|here| around.knowledge.is_safe(here)) {
            self.brawl = Brawl::default();
        }
        let enough = self.brawl.enough(me.leaving, attackers.iter().any(|(_, monster)| *monster), now);
        let in_danger = self.wants_to_flee(defs, around, me, &attackers, now);
        let walks_on = !in_danger && self.walks_on(around, me, &attackers, now);
        // Nobody boxes with a bow in their hands.
        let outgunned = self.harmless
            && !walks_on
            && !attackers.is_empty()
            && around.world.pos.is_some_and(|here| !around.knowledge.is_safe(here));
        let escape = me.away.or(home);
        self.fleeing = (leaves || outgunned || in_danger || enough) && escape.is_some();
        if let (true, Some(to)) = (self.fleeing, escape) {
            self.siege.runs_from(attackers.iter().filter(|(_, monster)| *monster).map(|(id, _)| *id), now);
            return Some(Urge::Flee { to });
        }
        let refuge = around.world.pos.filter(|here| around.knowledge.is_safe(*here));
        let besieged = match refuge {
            Some(here) => self.siege.stays(around.world, here, now),
            // Out of the refuge, by a teleport for one: nothing to sit out.
            None => {
                self.siege.sheltered = None;
                false
            }
        };
        if me.stays || besieged {
            return Some(Urge::Stay);
        }
        if walks_on {
            return None;
        }
        defs.fight_back.as_ref()?;
        // Nothing can hurt it where it stands: no reason to walk out to them.
        if around.world.pos.is_some_and(|here| around.knowledge.is_safe(here)) {
            return None;
        }
        // Monsters first. A player who attacks is fought only by a bot that has
        // made up its mind to: that is temperament, not reflex.
        // Finish what was started before turning to the next one.
        let player = me.fights.filter(|id| attackers.iter().any(|(attacker, monster)| attacker == id && !monster));
        // One it can hurt before one it cannot, or has got nowhere with.
        let mut monsters: Vec<u32> = attackers.iter().filter(|(_, monster)| *monster).map(|(id, _)| *id).collect();
        let hopeless = |id: u32| self.hopeless(around.world, id, now);
        monsters.sort_by_key(|id| hopeless(*id));
        let mut monsters = monsters.into_iter();
        let Some(first) = monsters.next() else { return player.map(|id| Urge::Fight { id }) };
        let id = self
            .target
            .filter(|t| *t == first || (monsters.any(|id| id == *t) && hopeless(*t) <= hopeless(first)))
            .unwrap_or(first);
        Some(Urge::Fight { id })
    }

    /// Carries the urge out. Returns what the bot is doing, for the debug view.
    pub fn act(
        &mut self,
        urge: &Urge,
        around: &Surroundings,
        mover: &mut Mover,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let here = around.world.pos?;
        match urge {
            Urge::Flee { to } => {
                let shut_out = around.world.conditions.has(ot_game::Condition::ProtectionZoneBlock);
                let closed = |p| shut_out && around.knowledge.is_safe(p);
                if mover.goal().is_some_and(closed) {
                    mover.stop();
                }
                let away = |mover: &Mover| way_aside(around.world, here, |p| mover.may_step(p) && !closed(p));
                // No way out: whoever stands in it has to fall first.
                let stuck = self.stuck_for(around.world, here, now);
                let wait = self.held_up_seconds();
                let waiting = self.pressed && self.cutting.is_none() && mover.step_under_way(here, now);
                let blocked = stuck >= wait && !waiting;
                // It sees that all the while, also while it fights for its way out.
                let sees_it = self.ready(Sight::Danger, around.world, now);
                if self.aside.is_some_and(|(spot, until)| now > until || spot == here || closed(spot)) {
                    self.aside = None;
                    // That was no way either: now it fights, for the whole time.
                    if blocked {
                        self.held_up = Some((here, now - wait, now));
                    }
                }
                if blocked && now >= self.aside_again_at {
                    let spot = away(mover);
                    self.aside = spot.map(|spot| (spot, now + ASIDE_SECONDS));
                    self.aside_again_at = now + ASIDE_AGAIN_SECONDS;
                }
                let held_up = blocked && self.aside.is_none();
                self.cutting = self.in_the_way(around.world, mover, here, held_up, now);
                if let Some(id) = self.cutting {
                    let name = self.engage(id, around, mover, now, out)?;
                    return Some(format!("cornered, fighting back: {name}"));
                }
                // It has to see first that it is time to run. Until then it goes no nearer.
                if !sees_it {
                    if self.target.is_some() {
                        mover.stop();
                    }
                    return Some("about to run".into());
                }
                if let Some(at) = mover.take_refuge() {
                    self.refuge = Some((at, now + REFUGE_HOLDS));
                }
                if self.refuge.is_some_and(|(at, _)| mover.no_way_to(at)) {
                    // No way there after all: the temple, and no looking back for a while.
                    (self.refuge, self.refuge_again_at) = (None, now + REFUGE_HOLDS);
                }
                self.refuge = self.refuge.filter(|(at, until)| {
                    now < *until
                        && !shut_out
                        && at.z == here.z
                        && (!around.world.sees(*at) || around.world.standable(*at))
                });
                if self.refuge.is_none() && !shut_out && now >= self.refuge_again_at {
                    let (safe, roomy) = (|p| around.knowledge.is_safe(p), |p| around.knowledge.standable(p));
                    let found = refuge_in_sight(around.world, here, safe, roomy, |p| mover.may_step(p));
                    self.refuge = found.map(|at| (at, now + REFUGE_HOLDS));
                    self.refuge_again_at = now + REFUGE_SECONDS;
                }
                let near_by = self.refuge.map(|(at, _)| at).filter(|_| self.aside.is_none());
                // Running is not fighting: let go of the monster and of the walk to it.
                if self.target.is_some() {
                    self.stand_down(mover, out);
                }
                mover.hurry();
                // With the temple shut, keep away from the monsters until it opens.
                let to = self.aside.map(|(spot, _)| spot).or(near_by).or_else(|| {
                    if closed(*to) {
                        mover.goal().or_else(|| away(mover))
                    } else {
                        Some(*to)
                    }
                });
                let Some(to) = to else { return Some("nowhere to run".into()) };
                let hunted = self.is_hunted();
                let desperate = health_share(around.world) < BRAVES_FIRE_SHARE || stuck >= BRAVES_FIRE_SECONDS;
                if desperate && hunted {
                    mover.braves_fire();
                }
                if self.aside.is_none() && matches!(mover.state(), MoveState::Failed(_)) {
                    self.no_way_until = now + CUTS_SECONDS;
                }
                let elsewhere = mover.goal().is_some_and(|goal| goal != to);
                if (*mover.state() != MoveState::Moving || elsewhere) && now - self.set_out_at >= SET_OUT_AGAIN_SECONDS
                {
                    // Close to the temple and still not safe: right onto it.
                    let near = u32::from(near_by.is_none() && here.distance(to) > 2);
                    mover.go(to, near, now);
                    self.set_out_at = now;
                }
                let percent = (health_share(around.world) * 100.0).round();
                let safe = around.knowledge.is_safe(to);
                let what = match (safe, near_by) {
                    (true, Some(_)) => "fleeing to the nearest safe place",
                    (true, None) => "fleeing to the temple",
                    (false, _) => "keeping away from them",
                };
                Some(format!("{what}: health {percent}%"))
            }
            Urge::Help { at } => {
                if mover.goal() != Some(*at) || *mover.state() != MoveState::Moving {
                    mover.hurry();
                    mover.go(*at, 1, now);
                }
                Some("going to help a friend".into())
            }
            // The walk to the temple goes on to its end: off the doorstep.
            Urge::Stay => Some("catching its breath in safety".into()),
            Urge::Fight { id } => {
                let name = self.engage(*id, around, mover, now, out)?;
                let beast = around.world.creatures.get(id).is_some_and(|c| c.kind == CreatureKind::Monster);
                if beast && self.target == Some(*id) {
                    self.brawl.goes_on(*id, here, now);
                }
                Some(format!("fighting back: {name}"))
            }
        }
    }

    fn held_up_seconds(&self) -> f64 {
        if self.pressed {
            1.5
        } else {
            HELD_UP_SECONDS
        }
    }

    /// For how long running has got the bot nowhere. Each time one of those in its way has
    /// fallen, it tries to run again first; and now and then anyway, for they do not stand
    /// still either, and some never fall.
    fn stuck_for(&mut self, world: &World, here: Position, now: f64) -> f64 {
        let fallen = self.cutting.is_some_and(|id| world.creatures.get(&id).is_none_or(|foe| foe.health_percent == 0));
        // Another flight, not the one from before: what it had in mind then is over.
        if self.held_up.is_none_or(|(_, _, seen)| now - seen > 1.0) {
            (self.aside, self.refuge, self.refuge_again_at) = (None, None, now);
        }
        let wait = self.held_up_seconds();
        let since = match self.held_up {
            // A few steps towards the one it fights are no getting away.
            Some((at, since, seen)) if (at == here || self.cutting.is_some()) && now - seen < wait && !fallen => since,
            _ => now,
        };
        let long = now - since >= wait + CUTS_SECONDS;
        let since = if long { now - wait + TRIES_AGAIN_SECONDS } else { since };
        self.held_up = Some((here, since, now));
        now - since
    }

    /// Whether running, or walking on, gets it nowhere.
    pub fn gets_nowhere(&self, now: f64) -> bool {
        self.held_up.is_some_and(|(_, since, seen)| now - seen <= 1.0 && now - since >= self.held_up_seconds())
    }

    /// The monster to cut down when there is no tile left to step on, or none that
    /// leads anywhere (`held_up`): the one it is at already, or the weakest. With nobody
    /// beside it, the nearest of those that shoot at it. Whatever its weapon does nothing
    /// to comes last.
    fn in_the_way(&self, world: &World, mover: &Mover, here: Position, held_up: bool, now: f64) -> Option<u32> {
        let burns = |p: Position| mover.may_cross(world, p) && world.creature_at(p).is_none();
        let free = |p: Position| world.standable(p) || burns(p);
        // With nothing to fight with there is no cutting through either.
        if (!held_up || self.harmless) && ring(here).any(free) {
            return None;
        }
        let foes = || {
            world
                .visible_creatures()
                .filter(|c| c.kind == CreatureKind::Monster && c.health_percent > 0 && c.pos.z == here.z)
        };
        let beside = foes().filter(|c| c.pos.distance(here) == 1);
        let in_vain = |c: &&Creature| self.dull.against(world, c, now);
        // It ends what it began, unless that leads nowhere: then it is another one's turn.
        let hopeless = |c: &Creature| self.hopeless(world, c.id, now);
        let beside = beside.min_by_key(|c| (hopeless(c), self.target != Some(c.id), c.health_percent, c.id));
        let walks_there = held_up && !self.harmless;
        let shoots = || {
            let from_afar = foes().filter(|c| walks_there && self.after_it_now.contains(&c.id));
            from_afar.min_by_key(|c| (hopeless(c), self.target != Some(c.id), c.pos.distance(here), c.id))
        };
        let better = || shoots().filter(|c| !in_vain(c));
        beside.filter(|c| !in_vain(c)).or_else(better).or(beside).or_else(shoots).map(|c| c.id)
    }

    pub(super) fn struck_player(&mut self, foe: &Creature, now: f64) {
        self.struck_players.retain(|(id, ..)| *id != foe.id);
        self.struck_players.push((foe.id, foe.name.clone(), now));
    }

    pub(super) fn can_ask_to_attack(&self, id: u32, now: f64) -> bool {
        self.target != Some(id) && now - self.asked_at >= ASK_AGAIN_SECONDS
    }

    /// Fights this creature: asks the server to attack it and keeps next to it,
    /// or as far off as the weapon in hand allows.
    /// Returns its name; `None` when it is no longer there.
    pub fn engage(
        &mut self,
        id: u32,
        around: &Surroundings,
        mover: &mut Mover,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let here = around.world.pos?;
        let Some(foe) = around.world.creatures.get(&id).filter(|c| c.pos.z == here.z && c.health_percent > 0) else {
            if self.target == Some(id) {
                (self.target, self.aim) = (None, None);
            }
            return None;
        };
        if foe.kind == CreatureKind::Player && self.return_blow(&foe.name, now) {
            return None;
        }
        // Nobody is at a new foe the moment it comes into view, or the last one falls.
        if self.target != Some(id) && !self.ready(Sight::Foe(id), around.world, now) {
            return Some(foe.name.clone());
        }
        if self.can_ask_to_attack(id, now) {
            // The client's safety catch is on against hitting players by accident:
            // off for the one fight that is meant, and only as that fight begins.
            if foe.kind == CreatureKind::Player && self.catch_off.replace(id).is_none() {
                out.push(Deed::FightModes { fight: Stance::Balanced, chase: false, secure: false });
            }
            out.push(Deed::Attack(id));
            self.target = Some(id);
            self.asked_at = now;
            self.pace.forget_foes();
            // The other hand is no quicker: no spell in the same moment.
            let trouble = self.trouble(around.world, now);
            self.next_strike = self.next_strike.max(now + self.pace.seconds(trouble));
        }
        if self.wait_for_attack && foe.kind == CreatureKind::Player && self.target != Some(id) {
            return Some(foe.name.clone());
        }
        mover.hurry();
        let reach = fighting_reach(around.world);
        let distance = foe.pos.distance(here);
        // A new foe, or another weapon in hand (the arrows ran out, or are back):
        // the distance is judged afresh.
        let fresh = Aim { target: id, health: foe.health_percent, unchanged_since: now, keep: reach, reach };
        let mut aim = self.aim.filter(|aim| aim.target == id && aim.reach == reach).unwrap_or(fresh);
        let clear = reach == 1 || around.world.clear_shot(here, foe.pos);
        if aim.health != foe.health_percent || distance > aim.keep || !clear {
            (aim.health, aim.unchanged_since) = (foe.health_percent, now);
        } else if now - aim.unchanged_since > NO_EFFECT_SECONDS && aim.keep > 1 {
            (aim.unchanged_since, aim.keep) = (now, aim.keep - 1);
        }
        self.aim = Some(aim);
        if self.target == Some(id) {
            let in_reach = distance <= reach && clear;
            self.dull.strikes(around.world, foe, reach, in_reach, now);
            // The server keeps swinging without another attack request.
            if foe.kind == CreatureKind::Player && in_reach {
                self.struck_player(foe, now);
            }
        }
        let nothing_since = aim.unchanged_since.max(self.asked_at);
        let beast = foe.kind == CreatureKind::Monster && self.target == Some(id);
        if beast && distance <= aim.keep && now - nothing_since > ATTACK_AGAIN_SECONDS {
            out.push(Deed::Attack(id));
            self.asked_at = now;
        }
        // With something in the way of the shot: up to it, round whatever it is.
        let keep = if clear { aim.keep } else { 1 };
        if distance > keep {
            // Close in. The monster moves, so the walk is aimed anew when it has.
            if mover.goal() != Some(foe.pos) || *mover.state() != MoveState::Moving {
                mover.go(foe.pos, keep, now);
            }
        } else if *mover.state() == MoveState::Moving {
            mover.stop();
        }
        Some(foe.name.clone())
    }

    pub(super) fn spare(&mut self, id: u32, name: String, until: f64) {
        self.forget_player(id);
        self.they_stopped(id);
        self.hardest.remove(&name);
        self.truces.push(Truce { id: Some(id), name, until });
    }

    #[cfg(test)]
    pub(super) fn truce_count(&self) -> usize {
        self.truces.len()
    }

    pub(super) fn return_blow(&self, name: &str, at: f64) -> bool {
        self.truces.iter().any(|t| at < t.until && t.name == name.to_lowercase())
    }

    fn spares(&self, id: u32, now: f64) -> bool {
        self.truces.iter().any(|t| now < t.until && t.id == Some(id))
    }

    pub(super) fn update_truces(&mut self, world: &World, now: f64) {
        self.truces.retain(|t| now < t.until);
        for truce in &mut self.truces {
            let player = |c: &&Creature| c.kind == CreatureKind::Player && c.name.to_lowercase() == truce.name;
            truce.id = world.visible_creatures().find(player).map(|c| c.id);
            if let Some(id) = truce.id {
                self.attackers.remove(&id);
                self.player_blows.remove(&id);
                self.last_told.remove(&id);
            }
        }
    }

    /// A player's blow landed on the bot. The server tells only of the blows
    /// that land, so one counts for longer than a monster's.
    pub fn struck_by(&mut self, id: u32, now: f64) -> bool {
        if self.spares(id, now) {
            return false;
        }
        // A change of floor ends the fight, but we remember a persistent attacker for a minute.
        self.player_blows.retain(|_, blows| now - blows.last < 60.0);
        let mut repeated = None;
        if let Some(&PlayerBlows { last, pair }) = self.player_blows.get(&id) {
            if now - last < 0.5 {
                return false; // Several notices of the same blow.
            }
            repeated = if now - last <= LET_GO_SECONDS { Some((last, now)) } else { pair };
        }
        self.player_blows.insert(id, PlayerBlows { last: now, pair: repeated });
        self.attackers.insert(id, now + PLAYER_BLOW_LINGERS_SECONDS);
        true
    }

    pub(super) fn went_on(&self, id: u32) -> bool {
        self.repeated_blows(id).is_some()
    }

    pub(super) fn repeated_blows(&self, id: u32) -> Option<(f64, f64)> {
        self.player_blows.get(&id)?.pair
    }

    pub(super) fn they_stopped(&mut self, id: u32) {
        self.player_blows.remove(&id);
    }

    /// A map change can take a player out of sight without a removal notice.
    pub(super) fn let_go(&mut self, world: &World, knowledge: &crate::knowledge::Knowledge, here: Position) {
        let safe = knowledge.is_safe(here) || world.conditions.has(ot_game::Condition::InProtectionZone);
        self.attackers.retain(|id, _| {
            let Some(c) = world.creatures.get(id) else { return false };
            c.kind != CreatureKind::Player
                || (!safe && c.visible && c.pos.z == here.z && c.health_percent > 0 && !knowledge.is_safe(c.pos))
        });
    }

    fn forget_player(&mut self, id: u32) {
        self.attackers.remove(&id);
        self.last_told.remove(&id);
    }

    /// Whether something goes on hurting it, or did a moment ago: the last of it may be told of late.
    pub(super) fn lingers(&self, conditions: Conditions, now: f64) -> bool {
        conditions.lingers() || self.lingered_at.is_some_and(|at| now - at <= LET_GO_SECONDS)
    }

    pub(super) fn last_landed(&self, id: u32) -> Option<f64> {
        self.player_blows.get(&id).map(|blows| blows.last)
    }

    /// The server tells of a burn or a poison in the words of a blow, long after the one who
    /// brought it has stopped. So while the bot has such a thing, only blows that come
    /// quicker than that one after the other say that somebody still strikes.
    pub fn told_of_blow(&mut self, id: u32, conditions: Conditions, now: f64) -> bool {
        let before = self.last_told.insert(id, now);
        let quick = before.is_some_and(|at| now - at < TICK_SECONDS);
        (!self.lingers(conditions, now) || quick) && self.struck_by(id, now)
    }

    /// Nobody the bot may not fight stays its target, however it came to that
    /// (a plan, a reload that turned the switch off, an answer of the server
    /// taken for another); and the safety catch is on whenever no player is fought.
    /// Returns whether it called off an attack.
    pub fn keep_the_peace(&mut self, world: &World, may_fight: impl Fn(&str) -> bool, out: &mut Vec<Deed>) -> bool {
        let target = self.target.and_then(|id| world.creatures.get(&id));
        let at_a_player = target.is_some_and(|c| c.kind == CreatureKind::Player);
        let forbidden = target.is_some_and(|c| c.kind == CreatureKind::Player && !may_fight(&c.name));
        let at_a_monster = target.is_some_and(|c| c.kind == CreatureKind::Monster);
        if forbidden || (self.catch_off.is_some() && !at_a_player) {
            if !at_a_monster {
                (self.target, self.aim) = (None, None);
                out.push(Deed::Attack(0));
            }
            if self.catch_off.take().is_some() {
                out.push(Deed::FightModes { fight: Stance::Balanced, chase: false, secure: true });
            }
            return !at_a_monster;
        }
        false
    }

    /// The players who struck at the bot lately and are still in sight.
    pub fn players_attacking(&self, world: &World, now: f64) -> Vec<u32> {
        let lately = |id: &u32| self.attackers.get(id).is_some_and(|at| now - at < CALM_AFTER_SECONDS);
        let lately = |id: &u32| world.creatures.get(id).is_some_and(|c| c.health_percent > 0) && lately(id);
        world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && lately(&c.id)).map(|c| c.id).collect()
    }

    /// The same, each with when their last blow landed, the latest first.
    pub fn blows_of_players(&self, world: &World, now: f64) -> Vec<(u32, f64)> {
        let at = |id: u32| self.attackers.get(&id).map_or(0.0, |at| at - PLAYER_BLOW_LINGERS_SECONDS);
        let mut blows: Vec<(u32, f64)> =
            self.players_attacking(world, now).into_iter().map(|id| (id, at(id))).collect();
        blows.sort_by(|a, b| b.1.total_cmp(&a.1));
        blows
    }

    /// When this player last struck, blocked or not. Only a blow that landed is kept beyond its time.
    pub(super) fn last_struck_by(&self, id: u32) -> Option<f64> {
        let at = *self.attackers.get(&id)?;
        let landed = self.last_landed(id);
        Some(landed.filter(|last| last + PLAYER_BLOW_LINGERS_SECONDS == at).unwrap_or(at))
    }

    /// How near the bot keeps to what it fights just now.
    pub fn keeps(&self) -> u32 {
        self.aim.map_or(1, |aim| aim.keep)
    }

    /// The bot has this remedy again: running out of it no longer counts.
    pub fn restocked(&mut self, remedy: &str) {
        self.refused.remove(remedy);
        self.potions_left = None;
    }

    /// The same for what gives mana.
    pub fn drinks_again(&mut self, remedy: &str) {
        self.refused.remove(remedy);
    }

    /// The mana a mage keeps on a hunt by drinking, if it has something to drink among
    /// `has`: what the best healing spell it knows costs.
    pub fn keeps_mana<'a>(
        &self,
        defs: &ReflexDefs,
        around: (&World, &crate::knowledge::Knowledge),
        vocation: &str,
        has: impl Iterator<Item = &'a ot_game::Item>,
        now: f64,
    ) -> Option<u32> {
        let (world, knowledge) = around;
        if !self.has_mana_potion(defs, world, vocation, has, now) {
            return None;
        }
        let good = |remedy: &str| self.refused.get(remedy).is_none_or(|until| *until <= now);
        let spells = knowledge.healing.iter().filter(|s| s.castable_by(vocation, u32::from(world.stats.level)));
        let spells = spells.filter(|s| good(&s.words) && s.mana <= world.stats.max_mana);
        spells.max_by_key(|s| (s.level, s.mana)).map(|s| s.mana)
    }

    pub(super) fn has_mana_potion<'a>(
        &self,
        defs: &ReflexDefs,
        world: &World,
        vocation: &str,
        mut has: impl Iterator<Item = &'a ot_game::Item>,
        now: f64,
    ) -> bool {
        let Some(heal) = &defs.heal else { return false };
        let kinds = heal.mana_potions.iter().filter(|p| {
            p.fits(vocation, world.stats.level) && self.refused.get(&p.name).is_none_or(|until| *until <= now)
        });
        let kinds: Vec<u16> = kinds.filter_map(|p| world.item_types().id_of(&p.name)).collect();
        has.any(|item| kinds.contains(&item.id))
    }

    /// Whether it has drunk its last potion, and has hardly any mana for a spell. Never of
    /// one that had no potion in the first place: that one knows how to do without.
    pub fn has_nothing_left<'a>(
        &self,
        defs: &ReflexDefs,
        world: &World,
        vocation: &str,
        at_hand: impl Iterator<Item = &'a ot_game::Item>,
    ) -> bool {
        let (mana, most) = (f64::from(world.stats.mana), f64::from(world.stats.max_mana));
        mana <= HARDLY_ANY_MANA * most && self.out_of_potions(defs, world, vocation, at_hand)
    }

    /// The server's "last" refers to one kind. Another pile may still serve.
    pub fn out_of_potions<'a>(
        &self,
        defs: &ReflexDefs,
        world: &World,
        vocation: &str,
        at_hand: impl Iterator<Item = &'a ot_game::Item>,
    ) -> bool {
        self.potions_left == Some(0) && !self.has_health_potion(defs, world, vocation, at_hand)
    }

    fn has_health_potion<'a>(
        &self,
        defs: &ReflexDefs,
        world: &World,
        vocation: &str,
        mut at_hand: impl Iterator<Item = &'a ot_game::Item>,
    ) -> bool {
        let potions = defs.heal.as_ref().map_or(&[][..], |heal| &heal.potions);
        at_hand.any(|item| {
            let name = world.items().name(item.id);
            potions.iter().any(|p| {
                p.name.eq_ignore_ascii_case(name)
                    && p.fits(vocation, world.stats.level)
                    && !self.refused.contains_key(&p.name)
            })
        })
    }

    /// Whether a remedy was tried so lately that the server's next small line
    /// is taken for its answer.
    pub fn remedy_pending(&self, now: f64) -> bool {
        self.tried.as_ref().is_some_and(|(_, at)| now - at <= ANSWER_SECONDS)
    }

    // Leave the catch off until keep_the_peace sends the cancellation, even
    // if the server gives the old target's id to somebody else meanwhile.
    pub(super) fn drop_player(&mut self, id: u32) {
        if self.target == Some(id) {
            (self.target, self.aim) = (None, None);
        }
    }

    /// The creature being fought, as far as the server was told.
    pub fn target(&self) -> Option<u32> {
        self.target
    }

    #[cfg(test)]
    pub fn does_nothing_for_tests(&mut self, weapon: u16, name: &str) {
        self.dull.does_nothing_for_tests(weapon, name);
    }

    /// Whether it has given up on this monster or knows no way to hurt it.
    pub fn in_vain(&self, world: &World, id: u32, now: f64) -> bool {
        let foe = world.creatures.get(&id).filter(|c| c.kind == CreatureKind::Monster);
        foe.is_some_and(|foe| self.dull.against(world, foe, now))
    }

    /// Weapon first, then spells alone, then those it cannot hurt even so.
    fn hopeless(&self, world: &World, id: u32, now: f64) -> (bool, bool, u64) {
        (self.in_vain(world, id, now), self.dull.by_spell.contains(&id), self.dull.turn(world, id))
    }

    /// Whose turn it is among those it could fight, the lowest first.
    pub fn turn(&self, world: &World, id: u32, now: f64) -> Option<(bool, u64)> {
        let (in_vain, by_spell, turn) = self.hopeless(world, id, now);
        (!in_vain).then_some((by_spell, turn))
    }

    /// Everything in sight that it would hit in vain.
    pub fn all_in_vain(&self, world: &World, now: f64) -> Vec<u32> {
        world.visible_creatures().filter(|c| self.dull.against(world, c, now)).map(|c| c.id).collect()
    }

    /// It got nowhere with this one: only when there is no way out does it go for it again.
    pub fn lets_be(&mut self, foe: u32, until: f64, now: f64) {
        self.dull.lets_be(foe, until, now);
    }

    /// Whether the one it fights is a player who is hitting it.
    pub fn defends_itself_against_a_player(&self, defs: &ReflexDefs, world: &World, now: f64) -> bool {
        self.target.is_some_and(|target| self.attackers_now(defs, world, now).contains(&(target, false)))
    }

    /// Running gets it nowhere: not to that refuge, then, and aside before straight on. Where
    /// it has only run and not fought (`only_ran`), it makes a stand for a while, whoever it is.
    pub fn runs_another_way(&mut self, only_ran: bool, now: f64) {
        (self.refuge, self.refuge_again_at) = (None, now + REFUGE_HOLDS);
        self.aside_again_at = now;
        if only_ran {
            self.no_way_until = now + STANDS_SECONDS;
            self.dull.lets_nobody_be();
        }
    }

    /// The monsters that are at the bot right now, nearest first.
    pub fn monsters_attacking(&self, defs: &ReflexDefs, world: &World, now: f64) -> Vec<u32> {
        let attackers = self.attackers_now(defs, world, now);
        attackers.into_iter().filter(|(_, monster)| *monster).map(|(id, _)| id).collect()
    }

    /// The alarm is over: let go of the fight.
    pub fn stand_down(&mut self, mover: &mut Mover, out: &mut Vec<Deed>) {
        self.disengage(out);
        mover.stop();
    }

    /// Stops attacking, and leaves the walking to whoever has the body next.
    pub fn disengage(&mut self, out: &mut Vec<Deed>) {
        self.aim = None;
        // With the catch off the server may hold a player the bot no longer
        // knows of as its target (the server's answers are not told apart):
        // then the attack is called off whatever the bot believes.
        let catch_was_off = self.catch_off.take().is_some();
        if catch_was_off {
            out.push(Deed::FightModes { fight: Stance::Balanced, chase: false, secure: true });
        }
        if self.target.take().is_some() || catch_was_off {
            out.push(Deed::Attack(0));
        }
    }
}

/// An attacker that has not struck for so long is forgotten.
fn calm(defs: &ReflexDefs) -> f64 {
    defs.fight_back.as_ref().map_or(CALM_AFTER_SECONDS, |fight_back| fight_back.calm_after_seconds)
}

/// Health as a share of full health; 1 when the server has not said yet.
fn ring(here: Position) -> impl Iterator<Item = Position> {
    (0..9).filter(|i| *i != 4).filter_map(move |i| here.offset(i % 3 - 1, i / 3 - 1))
}

/// The safe place in sight that takes the fewest steps, over dry ground; of two as near the
/// one further from the monsters. In a doorway it stops only if there is no room (`roomy`)
/// a little further on. `may` says what else speaks against a tile.
fn refuge_in_sight(
    world: &World,
    here: Position,
    is_safe: impl Fn(Position) -> bool,
    roomy: impl Fn(Position) -> bool,
    may: impl Fn(Position) -> bool,
) -> Option<Position> {
    let monsters = || world.visible_creatures().filter(|c| c.kind == CreatureKind::Monster && c.pos.z == here.z);
    let calm = |p: &Position| monsters().map(|c| c.pos.distance(*p)).min().unwrap_or(u32::MAX);
    let (mut reached, mut edge) = (HashSet::from([here]), vec![here]);
    let mut doorway: Option<(Position, u32)> = None;
    for steps in 1..=REFUGE_STEPS {
        if doorway.is_some_and(|(_, found)| steps > found + REFUGE_ROOM_STEPS) {
            break;
        }
        let mut further = Vec::new();
        for to in edge.into_iter().flat_map(ring) {
            if world.walkable(to) && may(to) && reached.insert(to) {
                further.push(to);
            }
        }
        let safe = further.iter().copied().filter(|p| is_safe(*p) && world.standable(*p));
        if let Some(best) = safe.max_by_key(|p| (roomy(*p), calm(p), std::cmp::Reverse(*p))) {
            if roomy(best) {
                return Some(best);
            }
            doorway.get_or_insert((best, steps));
        }
        edge = further;
    }
    doorway.map(|(at, _)| at)
}

/// Somewhere near that a bot can get to, further from the monsters than it is, and as far
/// from them as may be: over dry ground if there is such a place, else through fire.
/// `may` says what else speaks against a tile.
fn way_aside(world: &World, here: Position, may: impl Fn(Position) -> bool) -> Option<Position> {
    let others = |kind: CreatureKind| -> Vec<Position> {
        let there = world.visible_creatures().filter(|c| c.id != world.player_id && c.pos.z == here.z);
        there.filter(|c| c.kind == kind && c.health_percent > 0).map(|c| c.pos).collect()
    };
    // With no monster about it is a player it runs from.
    let mut foes = others(CreatureKind::Monster);
    if foes.is_empty() {
        foes = others(CreatureKind::Player);
    }
    let calm = |p: Position| foes.iter().map(|foe| foe.distance(p)).min().unwrap_or(u32::MAX);
    let best = |open: &dyn Fn(Position) -> bool| {
        let (mut reached, mut next) = (vec![here], 0);
        while let Some(at) = reached.get(next).copied() {
            next += 1;
            for to in ring(at) {
                if to.distance(here) <= *ASIDE_TILES.end() && !reached.contains(&to) && may(to) && open(to) {
                    reached.push(to);
                }
            }
        }
        let good =
            |p: &Position| ASIDE_TILES.contains(&p.distance(here)) && world.standable(*p) && calm(*p) > calm(here);
        reached.into_iter().filter(good).max_by_key(|p| (calm(*p), std::cmp::Reverse(*p)))
    };
    best(&|p| world.walkable(p)).or_else(|| best(&|p| world.crossable(p)))
}

pub(crate) fn health_share(world: &World) -> f64 {
    match world.stats.max_health {
        0 => 1.0,
        max => f64::from(world.stats.health) / f64::from(max),
    }
}

/// Nothing that goes on hurting does so more often than this: bleeding every two seconds, burns
/// every three. Who strikes does it quicker.
const TICK_SECONDS: f64 = 1.8;
/// A player's blow is told of only when it lands: it is held to be going on
/// for this much longer than a monster's.
const PLAYER_BLOW_LINGERS_SECONDS: f64 = 8.0;

/// A foe fought from afar: who, its health when last looked at, since when that
/// has not changed, how near the bot keeps to it, and how far its weapon reached
/// when that was settled.
#[derive(Clone, Copy, Debug)]
struct Aim {
    target: u32,
    health: u8,
    unchanged_since: f64,
    keep: u32,
    reach: u32,
}

/// How far off the bot fights with what it holds now, before it tries closing in.
pub fn fighting_reach(world: &World) -> u32 {
    reach(world.item_types(), &world.inventory, super::quiver::open(world)).min(STAND_OFF)
}

/// How far the weapon in the bot's hands reaches: 1 for a blade or bare hands,
/// more for a wand, or for a bow with the right arrows in the belt, or in the
/// quiver where the world has those. A quiver not looked into is held to be full.
pub fn reach(items: &ItemTypes, inventory: &Inventory, quiver: Option<&Container>) -> u32 {
    let in_slot = |slot: Slot| inventory[slot].and_then(|item| items.arms(item.id));
    let loaded = |wanted: &str| {
        let fits = |arms: &Arms| arms.kind == WeaponKind::Ammunition && arms.ammo.as_deref() == Some(wanted);
        if items.has_quivers() {
            let full = |open: &Container| open.items.iter().any(|item| items.arms(item.id).is_some_and(fits));
            return super::quiver::worn(items, inventory).is_some() && quiver.is_none_or(full);
        }
        in_slot(BELT).is_some_and(fits)
    };
    let reach_of = |arms: &Arms| match (arms.kind, &arms.ammo) {
        (WeaponKind::Wand, _) | (WeaponKind::Distance, None) => u32::from(arms.range),
        (WeaponKind::Distance, Some(ammo)) if loaded(ammo) => u32::from(arms.range),
        _ => 1,
    };
    HANDS.iter().filter_map(|slot| in_slot(*slot)).map(reach_of).max().unwrap_or(1).max(1)
}

/// The body's slots for what is held in the hands, and the belt for ammunition.
pub const HANDS: [Slot; 2] = [Slot::RightHand, Slot::LeftHand];
pub const BELT: Slot = Slot::Belt;

impl Brain {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn react_to_danger(
        &mut self,
        world: &World,
        hunt: &Hunt,
        fight: &mut Fight<'_>,
        people: &mut People,
        is_bot: &dyn Fn(&str) -> bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> (Option<Urge>, bool) {
        let Hunt { hunter, own_plans, .. } = *hunt;
        let supplies::Stock { kit, mana, keeps_mana, .. } = hunt.stock;
        let Fight { here, nearby, brave, bare, careful, harmless, walking, .. } = *fight;
        let blows = &nearby.blows;
        self.reflexes.wait_for_attack = self.bored();
        let pursuit = self.follow_skull(world, fight, &hunter, people, now, out);
        let goals = &self.behavior.goals;
        let defs = &self.behavior.reflexes;
        let duel::Response { ref monsters, advice, .. } = fight.response;
        let help = fight.response.help.take();
        let duel::Advice { fights, runs, away, stays, .. } = advice;
        let around = Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        let vocation = self.shared.vocation(world);
        let leaving = self.making_room.is_some();
        let thirsty = (self.reflexes.target().is_some() || !monsters.is_empty())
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
        let me = Me {
            carried: self.pack.carried(world),
            vocation,
            brave,
            careful,
            fights,
            skull_target: None,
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
        self.pack.depot.needs_care = world.conditions.lingers()
            || defs.heal.as_ref().is_some_and(|heal| health_share(world) < self.reflexes.heals_below(heal, me));
        let asked_lately = now - self.pack.last_request() <= ANSWER_SECONDS;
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
            Some(Urge::Fight { id }) if (self.plan_fights || !own_plans || pursuit.is_some()) && monster(&id) => None,
            urge => urge,
        };
        let urge = urge.or_else(|| pursuit.map(|id| Urge::Fight { id }));
        let free = !asked_lately && !self.reflexes.remedy_pending(now);
        if free
            && remedy.is_none()
            && blows.is_empty()
            && fights.is_none()
            && pursuit.is_none()
            && !self.company.is_leaving()
        {
            let with = self.company.with();
            let ally = |r: &Reflexes, c: &crate::world::Creature| {
                let bands = self.shared.bands.borrow();
                let together =
                    company::in_a_party(c.party_shield) || with.is_some_and(|n| n.eq_ignore_ascii_case(&c.name));
                together
                    && !(bands.two_mages(around.owner) && bands.hunts_beside(around.owner, &c.name))
                    && r.may_aid(&self.pack, people, c, is_bot(&c.name), band::Aid::Spell, now)
            };
            remedy = self.reflexes.heal_friend(defs, &around, me, &self.pack, ally, &mut self.rng, now, out);
        }
        if free && remedy.is_none() {
            // Ordinary defence excludes fights we picked. A hunt needs its own fresh permission.
            let lawful =
                |name: &str| !people.picked_on(name, now) && !people.tie(name).good() && !self.hunts_beside(name);
            let fights = fights.filter(|&id| {
                urge == Some(Urge::Fight { id }) && world.creatures.get(&id).is_some_and(|c| lawful(&c.name))
            });
            let skull_target = self.skull_target(world, people, now).filter(|&id| urge == Some(Urge::Fight { id }));
            let caster = Me { fights, skull_target, ..me };
            let attack = self.reflexes.strike(defs, &around, caster, &mut self.rng, now, out);
            if let Some(what) = attack {
                if let Some(foe) = self.target(world).filter(|c| c.kind == CreatureKind::Player) {
                    if skull_target == Some(foe.id) {
                        self.notes.push(Topic::Fight.story(format!("uses {what} against {}", foe.name)));
                    } else {
                        let log = format!("answers {} with {what}", foe.name);
                        self.notes.push(Topic::Fight.story(format!("fights back with {what}")).in_log(log));
                    }
                }
            }
        }
        self.show_remedy_and_eat(world, remedy, now, out);
        self.wait_out_siege(world, now);
        if self.locating() {
            self.search_defence(world, &hunter, &attacking, urge.as_ref());
        }
        self.update_alarm(urge.as_ref(), out);
        let danger = flight::Danger { here, kit, blows, runs, attacking: &attacking };
        let fleeing = matches!(urge, Some(Urge::Flee { .. }));
        if fleeing && pursuit.is_some() {
            // Running waits for the reaction time. Cancelling the attack cannot wait.
            self.end_skull_hunt(super::skull_hunt::FLEEING, false, now, people);
            self.reflexes.stand_down(&mut self.mover, out);
        }
        let sets_out = fleeing && !self.fleeing;
        if sets_out {
            self.start_flight(world, &danger, goes_on, people, now, out);
        }
        self.check_plan_in_flight(fleeing, sets_out, &danger, leaving, now);
        self.update_escape(world, fleeing, urge.as_ref(), now);
        (urge, asked_lately)
    }

    fn show_remedy_and_eat(&mut self, world: &World, remedy: Option<String>, now: f64, out: &mut Vec<Deed>) {
        if let Some(remedy) = remedy {
            self.status.reflex = remedy;
            self.reflex_shown_until = now + 3.0;
        } else if now >= self.reflex_shown_until {
            self.status.reflex.clear();
        }
        // Nor does what the bot carries: the backpack stays open, and it eats.
        if !self.reflexes.remedy_pending(now) {
            if !self.pack.depot.at_booth() {
                self.pack.tick(world, &self.shared.knowledge, now, &mut self.rng, out);
            }
            if let Some(eat) = &self.behavior.pack.eat {
                if let Some(meal) = self.pack.eat(eat, world, &self.shared.knowledge, &mut self.rng, now, out) {
                    self.status.reflex = meal;
                    self.reflex_shown_until = now + 3.0;
                }
            }
        }
    }

    fn wait_out_siege(&mut self, world: &World, now: f64) {
        // What waits outside goes away sooner when nobody is there.
        if self.reflexes.besieged(now)
            && self.break_for.is_none()
            && !tree::held_by_a_fight(world, &self.shared.knowledge)
        {
            self.notes.push("logs off until what waits outside has gone".into());
            self.break_for = Some(self.rng.range(BESIEGED_SECONDS.0, BESIEGED_SECONDS.1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{Beast, Claims, Knowledge};
    use crate::world::tests::{creature, world, CLUB, ME, ROD};
    use ot_game::report::{PlayerStats, Report, Square};
    use ot_game::Item;
    use std::cell::RefCell;

    const RAT: u32 = 0x4000_0001;
    const BEAR: u32 = 0x4000_0002;
    const KNIGHT: Me = Me {
        carried: &[
            Item { id: crate::world::tests::POTION, subtype: None },
            Item { id: crate::world::tests::MANA_POTION, subtype: None },
        ],
        vocation: "knight",
        brave: 0.5,
        careful: false,
        fights: None,
        skull_target: None,
        harmless: false,
        on_its_way: false,
        in_company: false,
        hunting: false,
        runs: false,
        away: None,
        leaving: false,
        stays: false,
        parched: false,
        bare: false,
        hunts: &[],
    };

    struct Setup {
        world: World,
        reflexes: Reflexes,
        mover: Mover,
        defs: ReflexDefs,
        knowledge: Knowledge,
        claims: RefCell<Claims>,
        rng: Rng,
    }

    impl Setup {
        fn new() -> Setup {
            Setup {
                world: world(),
                reflexes: Reflexes::default(),
                mover: Mover::default(),
                defs: ReflexDefs {
                    fight_back: Some(FightBack { calm_after_seconds: 8.0 }),
                    heal: Some(Heal { below: 0.6, potions: vec!["health potion".into()], mana_potions: Vec::new() }),
                    flee: Some(Flee { below: 0.3, careful_minutes: 30.0 }),
                    strike: Some(Strike { keep_mana: 0.5, crowd: 3, runes: Vec::new() }),
                },
                knowledge: Knowledge::default(),
                claims: RefCell::new(Claims::default()),
                rng: Rng::seeded(3),
            }
        }

        /// A town with a temple at the east end; the bot stands at the west end.
        fn with_a_temple() -> Setup {
            let rows = ["................:::::", "................::T::", "................:::::"];
            Setup { knowledge: crate::knowledge::tests::knowledge(&rows), ..Setup::new() }
        }

        fn appears(&mut self, id: u32, name: &str, x: u16, y: u16) {
            let pos = Position::new(x, y, 7);
            let add = Report::TileAdd { pos, stack_pos: 1, thing: creature(id, name, true, 0) };
            self.world.apply(add, 0.0, &mut Vec::new());
        }

        fn server_says(&mut self, msg: Report, now: f64) {
            let mut events = Vec::new();
            self.world.apply(msg, now, &mut events);
            self.reflexes.on_events(&events, self.world.rules, now);
        }

        fn health(&mut self, health: u32, mana: u32, now: f64) {
            let stats =
                PlayerStats { health, max_health: 200, mana, max_mana: 100, level: 8, ..PlayerStats::default() };
            self.server_says(Report::Stats(stats), now);
        }

        fn text(&mut self, class: Notice, text: &str, now: f64) {
            self.server_says(Report::TextMessage { class, text: text.into() }, now);
        }

        fn urge(&mut self, me: Me, now: f64) -> Option<Urge> {
            let around =
                Surroundings { world: &self.world, knowledge: &self.knowledge, claims: &self.claims, owner: ME };
            self.reflexes.urge(&self.defs, &around, me, now)
        }

        fn act(&mut self, now: f64) -> (Option<String>, Vec<Deed>) {
            let urge = self.urge(KNIGHT, now);
            let around =
                Surroundings { world: &self.world, knowledge: &self.knowledge, claims: &self.claims, owner: ME };
            let mut out = Vec::new();
            let doing = urge.and_then(|urge| self.reflexes.act(&urge, &around, &mut self.mover, now, &mut out));
            (doing, out)
        }

        /// Ticks the heal reflex every tenth of a second from `from` to `to`.
        fn heal(&mut self, me: Me, from: f64, to: f64) -> Vec<(f64, Deed)> {
            let mut sent = Vec::new();
            let mut now = from;
            while now <= to {
                let around =
                    Surroundings { world: &self.world, knowledge: &self.knowledge, claims: &self.claims, owner: ME };
                let mut out = Vec::new();
                self.reflexes.heal(&self.defs, &around, me, &mut self.rng, now, &mut out);
                sent.extend(out.into_iter().map(|msg| (now, msg)));
                now += 0.1;
            }
            sent
        }
    }

    /// A spell that gives its caster health back, as the server's files would describe it.
    fn spell(words: &str, level: u32, mana: u32, vocation: &str) -> ot_data::Spell {
        ot_data::Spell {
            words: words.into(),
            group: "healing".into(),
            level,
            mana,
            vocations: vec![vocation.into()],
            self_target: true,
            cooldown_ms: 1000,
            group_cooldown_ms: 1000,
            restores_health: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_wound_is_news_to_one_that_only_felt_thirsty() {
        let mut s = Setup::new();
        s.reflexes.pace = Pace::of(&crate::config::Personality::default(), 5);
        s.health(200, 0, 0.0);
        let thirsty = Me { parched: true, ..KNIGHT };
        assert!(s.heal(thirsty, 0.0, 5.0).is_empty(), "it has no potion for that");
        s.health(50, 0, 5.1);
        let sent = s.heal(thirsty, 5.1, 9.0);
        assert!(sent[0].0 - 5.1 >= 0.2, "{sent:?}");
        // Healed by somebody else while its hands were busy: the next wound is another one.
        s.health(200, 0, 9.1);
        assert!(!s.reflexes.notices_wounds(&s.defs, &s.world, KNIGHT, 9.1));
        s.health(50, 0, 9.2);
        assert!(!s.reflexes.notices_wounds(&s.defs, &s.world, KNIGHT, 9.2));
    }

    #[test]
    fn it_takes_a_moment_to_turn_on_a_foe_on_the_next_one_and_to_run() {
        let mut s = Setup::with_a_temple();
        s.reflexes.pace = Pace::of(&crate::config::Personality::default(), 5);
        // When it does what is wanted, looking ten times a second from `from` on.
        let when = |s: &mut Setup, from: f64, wanted: &dyn Fn(&Setup, &[Deed]) -> bool| {
            let acts = (0..50).map(|i| from + f64::from(i) / 10.0).find(|now| {
                s.world.apply(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, *now, &mut Vec::new());
                let (_, out) = s.act(*now);
                wanted(s, &out)
            });
            acts.expect("it acts") - from
        };
        s.health(200, 0, 1.0);
        s.appears(RAT, "Rat", 101, 100);
        s.appears(BEAR, "Bear", 101, 101);
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        let first = when(&mut s, 1.0, &|_, out| out.contains(&Deed::Attack(RAT)));
        assert!((0.2..2.5).contains(&first), "{first}");
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 5.0);
        s.server_says(Report::CancelTarget, 5.0);
        s.server_says(Report::TileRemove { pos: Position::new(101, 100, 7), stack_pos: 1 }, 5.0);
        let next = when(&mut s, 5.0, &|_, out| out.contains(&Deed::Attack(BEAR)));
        assert!((0.2..2.5).contains(&next), "{next}");
        s.health(20, 0, 9.0);
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 9.0);
        let runs = when(&mut s, 9.0, &|s, _| s.mover.goal().is_some_and(|to| s.knowledge.is_safe(to)));
        assert!((0.2..2.5).contains(&runs), "{runs}");
    }

    #[test]
    fn a_bitten_bot_turns_on_the_one_that_bit_it_and_finishes_it_first() {
        let mut s = Setup::new();
        s.appears(RAT, "Rat", 101, 100);
        s.appears(BEAR, "Bear", 103, 100);
        assert_eq!(s.urge(KNIGHT, 1.0), None, "a monster that only stands there is left alone");
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 1.0);
        assert_eq!(s.urge(KNIGHT, 1.0), Some(Urge::Fight { id: BEAR }));
        let (doing, out) = s.act(1.1);
        assert_eq!(doing.as_deref(), Some("fighting back: Bear"));
        assert_eq!(out, [Deed::Attack(BEAR)]);
        assert_eq!(s.mover.goal(), Some(Position::new(103, 100, 7)), "it closes in");
        // The rat joins in, and is nearer: the bear is finished first all the same.
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 2.0);
        let (doing, out) = s.act(2.1);
        assert_eq!((doing.as_deref(), out.len()), (Some("fighting back: Bear"), 0), "asked once");
        // The bear dies: on to the rat, which is right here, so no more walking.
        s.server_says(Report::CancelTarget, 3.0);
        s.server_says(Report::TileRemove { pos: Position::new(103, 100, 7), stack_pos: 1 }, 3.0);
        let (doing, out) = s.act(3.1);
        assert_eq!(doing.as_deref(), Some("fighting back: Rat"));
        assert_eq!(out, [Deed::Attack(RAT)]);
        assert_ne!(*s.mover.state(), MoveState::Moving);
    }

    #[test]
    fn the_alarm_ends_when_the_attacker_is_gone_or_gives_up() {
        let mut s = Setup::new();
        s.appears(RAT, "Rat", 101, 100);
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        assert!(s.urge(KNIGHT, 5.0).is_some());
        assert_eq!(s.urge(KNIGHT, 9.5), None, "it has not struck for a while");
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 10.0);
        let (_, out) = s.act(10.1);
        assert_eq!(out, [Deed::Attack(RAT)]);
        s.server_says(Report::TileRemove { pos: Position::new(101, 100, 7), stack_pos: 1 }, 11.0);
        assert_eq!(s.urge(KNIGHT, 11.1), None);
        // Standing down tells the server so, once.
        let mut out = Vec::new();
        s.reflexes.target = Some(RAT);
        s.reflexes.stand_down(&mut s.mover, &mut out);
        s.reflexes.stand_down(&mut s.mover, &mut out);
        assert_eq!(out, [Deed::Attack(0)]);
        // A bot told not to fight back does not.
        s.defs.fight_back = None;
        s.appears(BEAR, "Bear", 101, 101);
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 12.0);
        assert_eq!(s.urge(KNIGHT, 12.1), None);
    }

    #[test]
    fn a_player_who_attacks_is_not_fought_by_reflex() {
        let mut s = Setup::new();
        s.appears(0x1000_0077, "Ana", 101, 100);
        s.server_says(Report::CreatureSquare { id: 0x1000_0077, mark: Square::Attacking }, 1.0);
        assert_eq!(s.urge(KNIGHT, 1.1), None);
    }

    #[test]
    fn heals_with_the_best_spell_it_can_cast_after_a_moment() {
        let mut s = Setup::new();
        s.reflexes.pace = Pace::of(&crate::config::Personality::default(), 5);
        s.knowledge.healing = vec![
            spell("exura infir ico", 1, 10, "knight"),
            spell("exura ico", 8, 40, "knight"),
            spell("exura gran ico", 80, 200, "knight"),
            spell("exura", 8, 20, "druid"),
        ];
        s.health(150, 100, 0.0);
        assert!(s.heal(KNIGHT, 0.0, 3.0).is_empty(), "three quarters is healthy enough");
        s.health(100, 100, 10.0);
        let sent = s.heal(KNIGHT, 10.0, 11.0);
        assert_eq!(sent.len(), 1, "one cast, then the spell's pause: {sent:?}");
        assert_eq!(sent[0].1, Deed::Say(Speech::Say("exura ico".into())));
        assert!(sent[0].0 >= 10.3, "nobody reacts at once: {}", sent[0].0);
        // The server took the mana; still hurt, and there is only enough for the small one.
        s.health(113, 30, 11.0);
        let sent = s.heal(KNIGHT, 11.0, 14.0);
        assert_eq!(sent[0].1, Deed::Say(Speech::Say("exura infir ico".into())), "{sent:?}");
        assert!(sent[0].0 >= 11.4, "after the pause: {}", sent[0].0);
        // Healthy again: nothing more.
        s.health(190, 20, 14.0);
        assert!(s.heal(KNIGHT, 14.0, 17.0).is_empty());
    }

    #[test]
    fn saves_the_strongest_usable_bottle_for_a_bad_wound() {
        use crate::world::tests::{MANA_POTION, POTION};
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let defs = crate::brain::data::Behavior::load(&files, &[], crate::profile::rules()).unwrap().reflexes;
        let drink = |vocation: &str, level, health, ids: &[u16]| {
            let mut s = Setup::new();
            s.defs = defs.clone();
            let mut types = s.world.items().clone();
            types.set_name(11, "strong health potion");
            types.set_name(12, "great health potion");
            types.set_name(13, "great spirit potion");
            types.set_name(14, "great mana potion");
            s.world.set_items_for_tests(std::rc::Rc::new(types));
            s.health(health, 0, 0.0);
            s.world.stats.level = level;
            let bottles: Vec<_> = ids.iter().copied().map(Item::new).collect();
            let me = Me { vocation, carried: &bottles, parched: true, ..KNIGHT };
            s.heal(me, 0.0, 1.0).into_iter().find_map(|(_, deed)| match deed {
                Deed::UseOnCreature { item_id, .. } => Some(item_id),
                _ => None,
            })
        };
        let mixed = &[POTION, 11, 12, 13];
        assert_eq!(drink("knight", 80, 110, mixed), Some(POTION));
        assert_eq!(drink("knight", 80, 40, mixed), Some(12));
        assert_eq!(drink("paladin", 80, 40, mixed), Some(13));
        assert_eq!(drink("paladin", 79, 40, mixed), Some(11));
        assert_eq!(drink("knight", 49, 40, &[11, 12, MANA_POTION]), Some(MANA_POTION));
        // Nothing it may drink is in sight: perhaps there is an ordinary one all the same.
        assert_eq!(drink("druid", 80, 40, &[11, 12, 13]), Some(POTION));
        assert_eq!(drink("knight", 80, 40, &[]), Some(POTION));
        assert_eq!(drink("druid", 80, 40, &[MANA_POTION, 14]), Some(14));
        assert_eq!(drink("sorcerer", 80, 200, &[MANA_POTION, 14]), Some(MANA_POTION));
        assert_eq!(drink("sorcerer", 80, 200, &[14]), Some(14));
    }

    #[test]
    fn tries_an_unseen_great_potion_after_the_ordinary_ones_are_refused() {
        let mut s = Setup::new();
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        s.defs = crate::brain::data::Behavior::load(&files, &[], crate::profile::rules()).unwrap().reflexes;
        let mut types = s.world.items().clone();
        types.set_name(11, "strong health potion");
        types.set_name(12, "great health potion");
        s.world.set_items_for_tests(std::rc::Rc::new(types));
        s.health(40, 0, 0.0);
        s.world.stats.level = 80;
        for kind in ["health potion", "small health potion", "mana potion"] {
            s.reflexes.refused.insert(kind.into(), 60.0);
        }
        let sent = s.heal(Me { carried: &[], parched: true, ..KNIGHT }, 0.0, 1.0);
        assert!(matches!(sent.first(), Some((_, Deed::UseOnCreature { item_id: 12, .. }))));
    }

    #[test]
    fn drinks_what_gives_mana_to_pay_for_a_spell_and_when_waiting_brings_none_back() {
        let druid = Me { vocation: "druid", ..KNIGHT };
        let new = || {
            let mut s = Setup::new();
            s.defs.heal.as_mut().unwrap().mana_potions = vec!["mana potion".into()];
            s.knowledge.healing = vec![spell("exura", 8, 20, "druid")];
            s
        };
        let id = |s: &Setup, name: &str| s.world.item_types().id_of(name).expect("a test item");
        let drink = |item_id| Deed::UseOnCreature { from: CARRIED, item_id, creature_id: ME };
        // Badly hurt, no mana, and only what gives mana in the backpack: a druid's
        // first day in the game.
        let mut s = new();
        s.health(52, 0, 0.0);
        let sent = s.heal(druid, 0.0, 1.0);
        assert_eq!(sent.last().map(|(_, deed)| deed.clone()), Some(drink(id(&s, "health potion"))), "what heals first");
        s.text(Notice::Small, "Sorry, not possible.", sent[0].0 + 0.1);
        s.reflexes.refused.insert("health potion".into(), 600.0);
        let sent = s.heal(druid, 3.0, 4.5);
        assert_eq!(sent.first().map(|(_, deed)| deed.clone()), Some(drink(id(&s, "mana potion"))));
        s.text(Notice::Look, "Using one of 10 mana potions...", sent[0].0 + 0.1);
        assert_eq!(s.reflexes.potions_left, None, "nine more of those heal nobody");
        s.health(52, 90, 5.0);
        let sent = s.heal(druid, 6.5, 7.5);
        assert_eq!(sent.first().map(|(_, deed)| deed.clone()), Some(Deed::Say(Speech::Say("exura".into()))));

        // Without mana even for the small spell, let the server look in closed bags too.
        let mut s = new();
        s.health(52, 0, 0.0);
        s.reflexes.refused.insert("health potion".into(), 600.0);
        let sent = s.heal(Me { carried: &[], ..druid }, 0.0, 1.0);
        assert_eq!(sent[0].1, drink(id(&s, "mana potion")));

        // It pays for a spell, so a knight who knows none leaves it alone.
        let mut s = new();
        s.reflexes.refused.insert("health potion".into(), 600.0);
        s.health(52, 0, 0.0);
        assert!(s.heal(KNIGHT, 0.0, 5.0).is_empty());

        // Unhurt, only a mage that has run dry for good drinks one.
        let mut s = new();
        s.health(200, 5, 0.0);
        assert!(s.heal(druid, 0.0, 5.0).is_empty());
        let sent = s.heal(Me { parched: true, ..druid }, 5.0, 6.5);
        assert_eq!(sent.first().map(|(_, deed)| deed.clone()), Some(drink(id(&s, "mana potion"))));
    }

    fn short_of_the_better_spell(vocation: &str) -> Setup {
        let mut s = Setup::new();
        s.defs.heal.as_mut().unwrap().mana_potions = vec!["mana potion".into()];
        s.knowledge.healing = vec![spell("small", 1, 6, vocation), spell("great", 8, 90, vocation)];
        s.health(52, 10, 0.0);
        s
    }

    #[test]
    fn badly_hurt_it_drinks_for_the_better_spell_and_casts_between_drinks() {
        use crate::world::tests::MANA_POTION;
        let drink = Deed::UseOnCreature { from: CARRIED, item_id: MANA_POTION, creature_id: ME };
        for vocation in ["sorcerer", "druid"] {
            let mut s = short_of_the_better_spell(vocation);
            let me = Me { vocation, carried: &[Item::new(MANA_POTION)], ..KNIGHT };
            assert_eq!(s.heal(me, 0.0, 0.0)[0].1, drink);
            s.health(52, 50, 0.1);
            assert_eq!(s.heal(me, 0.1, 0.9)[0].1, Deed::Say(Speech::Say("small".into())));
            let next = s.reflexes.next_potion;
            let spell_ready = s.reflexes.next_remedy;
            s.health(52, 44, next);
            assert_eq!(s.heal(me, next, next)[0].1, drink);
            assert!(s.reflexes.next_remedy >= spell_ready);
            s.health(52, 90, next + 0.1);
            assert_eq!(s.heal(me, next + 0.1, next + 1.0)[0].1, Deed::Say(Speech::Say("great".into())));
        }
    }

    #[test]
    fn without_a_strong_spell_a_health_potion_is_not_kept_waiting_by_one_for_mana() {
        let mut s = Setup::new();
        s.defs.heal.as_mut().unwrap().mana_potions = vec!["mana potion".into()];
        s.knowledge.healing = vec![spell("exura infir", 8, 6, "druid"), spell("exura", 8, 20, "druid")];
        let ids = ["health potion", "mana potion"].map(|name| s.world.item_types().id_of(name).unwrap());
        let both = ids.map(Item::new);
        let me = Me { vocation: "druid", carried: &both, ..KNIGHT };
        // It has just said "exura", and has mana for nothing more.
        s.health(52, 3, 0.0);
        s.reflexes.next_remedy = 1.2;
        let sent = s.heal(me, 0.0, 2.0);
        assert_eq!(sent[0].1, Deed::UseOnCreature { from: CARRIED, item_id: ids[0], creature_id: ME });
        // With the mana for the smaller one it says that, unless it is in danger.
        s.health(70, 10, 9.0);
        assert_eq!(s.heal(me, 9.0, 10.0)[0].1, Deed::Say(Speech::Say("exura infir".into())));
    }

    /// What it does within a second, with the first of it answered at once.
    fn heals_twice(s: &mut Setup, me: Me) -> Vec<(f64, Deed)> {
        let mut sent = s.heal(me, 0.0, 0.0);
        s.text(Notice::Status, "You healed yourself for 1 hitpoint.", 0.05);
        sent.extend(s.heal(me, 0.1, 0.9));
        sent
    }

    #[test]
    fn in_danger_it_drinks_and_casts_side_by_side() {
        let potion = Deed::UseOnCreature { from: CARRIED, item_id: crate::world::tests::POTION, creature_id: ME };
        let says = |words: &str| Deed::Say(Speech::Say(words.into()));
        let heals = |health: u32, mana: u32, runs: bool, carried: &[Item]| {
            let mut s = Setup::new();
            s.knowledge.healing = vec![spell("small", 1, 6, "paladin"), spell("great", 8, 90, "paladin")];
            s.health(health, mana, 0.0);
            s.reflexes.runs_for_life = runs;
            heals_twice(&mut s, Me { vocation: "paladin", carried, ..KNIGHT })
        };
        let order = |sent: Vec<(f64, Deed)>| sent.into_iter().map(|(_, deed)| deed).collect::<Vec<_>>();
        // Its good spell is gone with its mana: the bottle first, and the small one with it.
        assert_eq!(order(heals(52, 10, false, KNIGHT.carried)), [potion.clone(), says("small")]);
        assert_eq!(order(heals(100, 10, true, KNIGHT.carried)), [potion.clone(), says("small")], "on the run");
        let both = heals(52, 95, false, KNIGHT.carried);
        assert!(both[1].0 - both[0].0 >= 0.1, "nobody does both at once: {both:?}");
        assert_eq!(order(both), [says("great"), potion], "the good spell first");
        assert_eq!(order(heals(100, 10, false, KNIGHT.carried)), [says("small")], "no danger, no bottle");
        assert_eq!(order(heals(52, 10, false, &[])), [says("small")], "nothing to drink");
    }

    #[test]
    fn in_danger_the_answer_to_a_drink_is_not_taken_for_the_answer_to_a_spell() {
        // The spell comes how long after the drink, and is it still good for the next time?
        let after = |answer: Option<&str>| {
            let mut s = Setup::new();
            s.knowledge.healing = vec![spell("small", 1, 6, "paladin"), spell("great", 8, 90, "paladin")];
            s.health(52, 10, 0.0);
            let me = Me { vocation: "paladin", ..KNIGHT };
            assert!(matches!(s.heal(me, 0.0, 0.0)[..], [(_, Deed::UseOnCreature { .. })]));
            if let Some(answer) = answer {
                s.text(Notice::Small, answer, 0.1);
            }
            let sent = s.heal(me, 0.1, 1.5);
            assert_eq!(sent[0].1, Deed::Say(Speech::Say("small".into())));
            assert!(!s.reflexes.refused.contains_key("small"));
            (sent[0].0, s.reflexes.refused.contains_key("health potion"), s.reflexes.next_potion)
        };
        assert!(after(None).0 >= ANSWER_SECONDS, "no pause between two hands is as long");
        assert!(after(Some("Only knights may drink this: your vocation is wrong.")).1);
        let (spoke, refused, next) = after(Some("You are exhausted."));
        assert!(!refused && spoke < 0.8 && next >= 1.0, "only the next drink waits: {spoke}, {next}");
    }

    #[test]
    fn a_late_answer_to_a_drink_is_still_its_own_when_the_danger_has_passed() {
        let me = Me { vocation: "paladin", ..KNIGHT };
        let mut s = Setup::new();
        // The server where a friend's help reads almost like one's own.
        s.world.rules = crate::profile::Profile::named("canary-860").unwrap().rules();
        s.knowledge.healing = vec![spell("small", 1, 6, "paladin"), spell("great", 8, 90, "paladin")];
        s.health(100, 10, 0.0);
        s.reflexes.runs_for_life = true;
        assert!(matches!(s.heal(me, 0.0, 0.0)[..], [(_, Deed::UseOnCreature { .. })]));
        s.reflexes.runs_for_life = false;
        s.text(Notice::Status, "You were healed by Ana for 5 hitpoints.", 0.05);
        assert!(s.heal(me, 0.1, 0.9).is_empty());
        s.text(Notice::Small, "Only knights may drink this: your vocation is wrong.", 0.95);
        assert!(s.reflexes.refused.contains_key("health potion") && !s.reflexes.refused.contains_key("small"));
        assert_eq!(s.heal(me, 0.96, 1.5)[0].1, Deed::Say(Speech::Say("small".into())));
        // The other way round: no bottle before the spell has had its second.
        let mut s = Setup::new();
        s.knowledge.healing = vec![spell("great", 8, 90, "paladin")];
        s.health(52, 95, 0.0);
        let sent = s.heal(me, 0.0, 1.5);
        assert_eq!(sent[0].1, Deed::Say(Speech::Say("great".into())));
        assert!(sent[1].0 >= ANSWER_SECONDS && matches!(sent[1].1, Deed::UseOnCreature { .. }));
    }

    #[test]
    fn a_mage_in_danger_with_nothing_for_its_mana_drinks_what_it_has() {
        use crate::world::tests::{MANA_POTION, POTION};
        for (bag, first) in [(&[POTION][..], POTION), (&[POTION, MANA_POTION], MANA_POTION)] {
            let mut s = short_of_the_better_spell("druid");
            let carried: Vec<Item> = bag.iter().map(|id| Item::new(*id)).collect();
            let sent = heals_twice(&mut s, Me { vocation: "druid", carried: &carried, ..KNIGHT });
            assert_eq!(sent[0].1, Deed::UseOnCreature { from: CARRIED, item_id: first, creature_id: ME });
            assert_eq!(sent[1].1, Deed::Say(Speech::Say("small".into())));
        }
    }

    #[test]
    fn it_keeps_the_small_spell_when_a_drink_would_not_help() {
        let new = || short_of_the_better_spell("sorcerer");
        let mage = Me { vocation: "sorcerer", ..KNIGHT };
        let casts = |mut s: Setup, me| {
            // Hurt, but in no danger yet.
            s.defs.flee.as_mut().unwrap().below = 0.2;
            assert_eq!(s.heal(me, 0.0, 1.0), [(0.0, Deed::Say(Speech::Say("small".into())))]);
        };
        casts(new(), Me { carried: &[], ..mage });
        let mut s = new();
        s.reflexes.refused.insert("mana potion".into(), 60.0);
        casts(s, mage);
        let mut s = new();
        s.reflexes.refused.insert("great".into(), 60.0);
        casts(s, mage);
        let mut s = new();
        s.world.stats.max_mana = 80;
        casts(s, mage);
        // On the run it mends smaller wounds too, without spending a potion.
        let mut s = new();
        s.health(140, 10, 0.0);
        casts(s, Me { runs: true, ..mage });
        // A knight's or a paladin's own spells do less than a potion.
        for vocation in ["knight", "paladin"] {
            casts(short_of_the_better_spell(vocation), Me { vocation, ..KNIGHT });
        }
    }

    #[test]
    fn a_drink_for_its_mana_holds_up_no_spell_only_the_next_potion() {
        let druid = Me { vocation: "druid", parched: true, ..KNIGHT };
        let mut s = Setup::new();
        s.defs.heal.as_mut().unwrap().mana_potions = vec!["mana potion".into()];
        s.knowledge.healing = vec![spell("exura", 8, 20, "druid")];
        s.health(122, 50, 0.0);
        let drunk = s.heal(druid, 0.0, 1.0)[0].0;
        // The next blow takes it below six tenths.
        s.health(118, 50, drunk + 0.1);
        let sent = s.heal(druid, drunk + 0.1, drunk + 0.9);
        assert_eq!(sent.first().map(|(_, deed)| deed.clone()), Some(Deed::Say(Speech::Say("exura".into()))));
        // The server has one clock for all potions.
        let mut s = Setup::new();
        s.defs.heal.as_mut().unwrap().mana_potions = vec!["mana potion".into()];
        s.health(122, 0, 0.0);
        let drunk = s.heal(druid, 0.0, 1.0)[0].0;
        s.health(118, 0, drunk + 0.1);
        assert!(s.heal(druid, drunk + 0.1, drunk + 0.9).is_empty());
        assert!(!s.heal(druid, drunk + 0.9, drunk + 2.0).is_empty());
    }

    #[test]
    fn what_it_drinks_for_its_mana_in_vain_is_left_alone_for_a_while() {
        let druid = Me { vocation: "druid", parched: true, ..KNIGHT };
        // How many it drinks in half a minute, if each takes one off the pile, or brings so much mana.
        let drinks = |used: bool, brings: u32| {
            let mut s = Setup::new();
            s.defs.heal.as_mut().unwrap().mana_potions = vec!["mana potion".into()];
            s.knowledge.healing = vec![spell("exura", 8, 20, "druid")];
            let potion = s.world.item_types().id_of("mana potion").unwrap();
            let (mut left, mut sips) = (100, 0);
            for tick in 0..300 {
                let now = f64::from(tick) * 0.1;
                s.world.inventory[Slot::Belt] = Some(ot_game::Item { id: potion, subtype: Some(left) });
                s.health(200, 5 + brings * sips, now);
                let drunk = s.heal(druid, now, now + 0.05).len() as u32;
                sips += drunk;
                left -= if used { drunk as u8 } else { 0 };
            }
            let bag: Vec<_> = s.world.inventory.items().cloned().collect();
            let has = s.reflexes.keeps_mana(&s.defs, (&s.world, &s.knowledge), "druid", bag.iter(), 30.0);
            (sips, has.is_some())
        };
        assert_eq!(drinks(false, 0), (SIPS_IN_VAIN, false), "it has nothing to drink then");
        assert_eq!(drinks(false, 1), (SIPS_IN_VAIN, false), "so much comes back by itself");
        assert!(matches!(drinks(true, 0), (15.., true)));
        assert!(matches!(drinks(false, A_SIP), (5.., _)), "from a pile it does not see");
    }

    #[test]
    fn the_mana_a_mage_keeps_is_what_the_best_healing_spell_it_can_say_costs() {
        let mut s = Setup::new();
        s.defs.heal.as_mut().unwrap().mana_potions = vec!["mana potion".into()];
        s.knowledge.healing = vec![spell("exura", 8, 20, "druid"), spell("exura vita", 8, 90, "druid")];
        s.health(200, 50, 0.0);
        let bag = [ot_game::Item::new(s.world.item_types().id_of("mana potion").unwrap())];
        let keeps = |s: &Setup| s.reflexes.keeps_mana(&s.defs, (&s.world, &s.knowledge), "druid", bag.iter(), 1.0);
        assert_eq!(keeps(&s), Some(90));
        // One it cannot say yet, or never has the mana for, does not count.
        s.reflexes.refused.insert("exura vita".into(), 600.0);
        assert_eq!(keeps(&s), Some(20));
        s.reflexes.refused.clear();
        s.world.stats.max_mana = 80;
        assert_eq!(keeps(&s), Some(20));
    }

    #[test]
    fn one_that_drinks_for_its_mana_heals_its_wounds_first() {
        let druid = Me { vocation: "druid", parched: true, ..KNIGHT };
        let new = |health: u32| {
            let mut s = Setup::new();
            s.defs.heal.as_mut().unwrap().mana_potions = vec!["mana potion".into()];
            let slow = ot_data::Spell { cooldown_ms: 6000, ..spell("exura", 8, 20, "druid") };
            s.knowledge.healing = vec![slow, spell("exura vita", 8, 90, "druid")];
            s.health(health, 50, 0.0);
            s
        };
        let first = |s: &mut Setup, from: f64| s.heal(druid, from, from + 1.0).first().map(|(_, deed)| deed.clone());
        let drink = |s: &Setup, name: &str| {
            let item_id = s.world.item_types().id_of(name).expect("a test item");
            Some(Deed::UseOnCreature { from: CARRIED, item_id, creature_id: ME })
        };
        let mut s = new(190);
        assert_eq!(first(&mut s, 0.0), drink(&s, "mana potion"));
        // Hurt, it says the spell it can afford while it waits for the next drink.
        let mut s = new(100);
        s.reflexes.next_potion = 2.0;
        assert_eq!(first(&mut s, 0.0), Some(Deed::Say(Speech::Say("exura".into()))));
        // While that comes back, a health potion still goes first.
        assert_eq!(first(&mut s, 2.5), drink(&s, "health potion"));
        s.reflexes.refused.insert("health potion".into(), 600.0);
        assert_eq!(first(&mut s, 4.8), drink(&s, "mana potion"));
    }

    #[test]
    fn drinks_a_potion_when_no_spell_will_do_and_learns_from_refusals() {
        let mut s = Setup::new();
        s.reflexes.pace = Pace::of(&crate::config::Personality::default(), 5);
        s.knowledge.healing = vec![spell("exura ico", 8, 40, "knight")];
        // No mana: the potion.
        s.health(90, 5, 0.0);
        let sent = s.heal(KNIGHT, 0.0, 1.0);
        let potion = s.world.item_types().id_of("health potion").expect("the test items have one");
        let drink = Deed::UseOnCreature { from: CARRIED, item_id: potion, creature_id: ME };
        assert_eq!(sent.into_iter().map(|(_, m)| m).collect::<Vec<_>>(), [drink]);
        s.text(Notice::Look, "Using one of 2 health potions...", 1.0);
        assert_eq!(s.reflexes.potions_left, Some(1));
        let sent = s.heal(KNIGHT, 1.0, 3.0);
        assert_eq!(sent.len(), 1, "{sent:?}");
        s.text(Notice::Look, "Using the last health potion...", sent[0].0 + 0.1);
        assert_eq!(s.reflexes.potions_left, Some(0));
        assert!(s.heal(KNIGHT, 3.0, 9.0).is_empty(), "none left, and it knows");
        // Without mana that is the end of it, unless there is another kind in the bag.
        (s.world.stats.mana, s.world.stats.max_mana) = (5, 100);
        assert!(s.reflexes.has_nothing_left(&s.defs, &s.world, "knight", [].iter()));
        let carried = [Item::new(potion)];
        assert!(s.reflexes.has_nothing_left(&s.defs, &s.world, "knight", carried.iter()), "it cannot drink it");
        s.reflexes.refused.clear();
        assert!(!s.reflexes.has_nothing_left(&s.defs, &s.world, "knight", carried.iter()));
        s.world.stats.mana = 60;
        assert!(!s.reflexes.has_nothing_left(&s.defs, &s.world, "knight", [].iter()), "it can still cast");
        s.world.stats.mana = 5;
        s.reflexes.restocked("health potion");
        assert!(!s.reflexes.has_nothing_left(&s.defs, &s.world, "knight", [].iter()), "it has been to the shop");

        // A spell the server refuses for good is not said again and again.
        let mut s = Setup::new();
        s.defs.heal = Some(Heal { below: 0.6, potions: Vec::new(), mana_potions: Vec::new() });
        s.knowledge.healing = vec![spell("exura ico", 8, 40, "knight")];
        s.health(90, 100, 0.0);
        let sent = s.heal(KNIGHT, 0.0, 1.0);
        assert_eq!(sent.len(), 1);
        s.text(Notice::Small, "You have the wrong vocation to cast this spell.", sent[0].0 + 0.1);
        assert!(s.heal(KNIGHT, 1.0, 20.0).is_empty());
        // Other notices that happen to arrive just then are not about the spell.
        let mut s = Setup::new();
        s.knowledge.healing = vec![spell("exura ico", 8, 40, "knight")];
        s.health(90, 100, 0.0);
        let first = s.heal(KNIGHT, 0.0, 1.0)[0].0;
        s.text(Notice::Small, "Target lost.", first + 0.1);
        assert!(s.heal(KNIGHT, 1.0, 5.0).len() >= 2, "it goes on healing");
        // A spell with a long pause of its own does not hold up the others.
        let mut s = Setup::new();
        let mut great = spell("exura gran ico", 8, 60, "knight");
        great.cooldown_ms = 120_000;
        s.knowledge.healing = vec![spell("exura ico", 8, 40, "knight"), great];
        s.health(60, 500, 0.0);
        let said: Vec<Deed> = s.heal(KNIGHT, 0.0, 6.0).into_iter().map(|(_, m)| m).collect();
        assert_eq!(said[0], Deed::Say(Speech::Say("exura gran ico".into())));
        assert!(said.len() >= 3 && said[1..].iter().all(|m| *m == Deed::Say(Speech::Say("exura ico".into()))));
        // "Exhausted" only means: a little later.
        let mut s = Setup::new();
        s.knowledge.healing = vec![spell("exura ico", 8, 40, "knight")];
        s.health(90, 100, 0.0);
        let first = s.heal(KNIGHT, 0.0, 1.0)[0].0;
        s.text(Notice::Small, "You are exhausted.", first + 0.1);
        assert!(s.heal(KNIGHT, 1.0, 5.0).len() >= 2, "it goes on healing");
    }

    #[test]
    fn a_bot_with_a_bow_and_nothing_to_shoot_runs_from_whatever_bites() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        s.appears(RAT, "Rat", 101, 100);
        s.health(200, 0, 0.0);
        assert_eq!(s.urge(Me { harmless: true, ..KNIGHT }, 0.5), None, "nothing is at it");
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        assert_eq!(s.urge(Me { harmless: true, ..KNIGHT }, 1.0), Some(Urge::Flee { to: temple }), "in full health");
        assert_eq!(s.urge(KNIGHT, 1.5), Some(Urge::Fight { id: RAT }), "with arrows it would stand");
    }

    #[test]
    fn with_nothing_to_fight_with_it_walks_on_past_what_can_hardly_hurt_it() {
        let walker = Me { harmless: true, on_its_way: true, ..KNIGHT };
        // Bitten by a bear that can take so much at once, and a quarter of it each second.
        let bitten = |worst_hit: u32, health: u32, me: Me| {
            let mut s = Setup::with_a_temple();
            let damage_per_second = f64::from(worst_hit) / 4.0;
            let bear =
                Beast { health: 80, worst_hit, hardest: worst_hit, damage_per_second, experience: 50, drops: true };
            s.knowledge.add_beast("Bear", bear);
            s.health(health, 0, 0.0);
            s.appears(BEAR, "Bear", 101, 100);
            s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 1.0);
            s.urge(me, 1.0)
        };
        let flees = |urge: Option<Urge>| matches!(urge, Some(Urge::Flee { .. }));
        assert_eq!(bitten(20, 200, walker), None, "a player would just walk on");
        // From what can really hurt it, it runs, and sooner than one that can fight.
        assert!(flees(bitten(60, 200, walker)));
        assert_eq!(bitten(60, 200, KNIGHT), Some(Urge::Fight { id: BEAR }));
        // The same bear is another matter for one that is hurt.
        assert!(flees(bitten(20, 70, walker)));
        assert_eq!(bitten(20, 70, KNIGHT), Some(Urge::Fight { id: BEAR }));
        // One that only stands there has nothing to go on with, and one asked to leave runs.
        assert!(flees(bitten(20, 200, Me { on_its_way: false, ..walker })));
        assert!(flees(bitten(20, 200, Me { leaving: true, ..walker })));
        // Nor does it walk on past a player.
        let mut s = Setup::with_a_temple();
        s.health(200, 0, 0.0);
        s.appears(0x1000_0077, "Ana", 101, 100);
        s.server_says(Report::CreatureSquare { id: 0x1000_0077, mark: Square::Attacking }, 1.0);
        assert!(flees(s.urge(walker, 1.0)));
    }

    #[test]
    fn it_does_not_walk_on_until_it_is_worn_down_and_goes_by_the_worst_in_the_book() {
        let walker = Me { harmless: true, on_its_way: true, ..KNIGHT };
        let bitten = |s: &mut Setup, now: f64| {
            s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, now);
            s.urge(walker, now)
        };
        let beside_a_bear = |worst_hit: u32, damage_per_second: f64| {
            let mut s = Setup::with_a_temple();
            let bear =
                Beast { health: 80, worst_hit, hardest: worst_hit, damage_per_second, experience: 50, drops: true };
            s.knowledge.add_beast("Bear", bear);
            s.health(200, 0, 0.0);
            s.appears(BEAR, "Bear", 101, 101);
            s
        };
        // It comes along and takes five each second. For the next few seconds that is never
        // much, until hardly anything is left.
        let mut s = beside_a_bear(10, 5.0);
        let ran_with = (0..40u32).map(|second| (second, 200 - 5 * second)).find(|(second, health)| {
            s.health(*health, 0, f64::from(*second));
            s.world.pos = Some(Position::new(100, 100 + *second as u16 % 2, 7));
            bitten(&mut s, f64::from(*second)).is_some()
        });
        assert_eq!(ran_with.map(|(_, health)| health), Some(150), "a quarter of its health is gone");

        // Twenty times it was only scratched. That says nothing of what a bear can do.
        let mut s = beside_a_bear(225, 2.5);
        s.reflexes.blows_from.insert("bear".into(), BLOWS_TO_KNOW);
        assert_eq!(s.reflexes.worst_blow("Bear", 225), 45);
        assert!(matches!(bitten(&mut s, 1.0), Some(Urge::Flee { .. })));
    }

    #[test]
    fn it_walks_on_only_as_long_as_it_gets_on() {
        let walker = Me { harmless: true, on_its_way: true, ..KNIGHT };
        let rat = Beast { health: 20, worst_hit: 8, hardest: 8, damage_per_second: 2.0, experience: 5, drops: true };
        let mut s = Setup::with_a_temple();
        s.knowledge.add_beast("Rat", rat);
        s.health(200, 0, 0.0);
        s.appears(RAT, "Rat", 101, 101);
        let bitten = |s: &mut Setup, now: f64| {
            s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, now);
            s.urge(walker, now)
        };
        // A step now and then, and it goes on for as long as it takes.
        for tenth in 10..=90 {
            s.world.pos = Some(Position::new(100, 100 + tenth / 30 % 2, 7));
            assert_eq!(bitten(&mut s, f64::from(tenth) / 10.0), None, "at {tenth}");
        }
        // Held up for long, it runs, and then until it is rid of the rat.
        let ran: Vec<bool> = (91..=160).map(|tenth| bitten(&mut s, f64::from(tenth) / 10.0).is_some()).collect();
        let at = ran.iter().position(|ran| *ran).expect("it does not stand there for ever");
        assert!((30..=42).contains(&at) && ran[at..].iter().all(|ran| *ran), "{at}: {ran:?}");
        // With no tile left to step on, it defends itself at once.
        let mut s = Setup::with_a_temple();
        s.knowledge.add_beast("Rat", rat);
        s.health(200, 0, 0.0);
        let here = s.world.pos.unwrap();
        for (i, p) in ring(here).enumerate() {
            s.appears(RAT + i as u32, "Rat", p.x, p.y);
        }
        assert!(matches!(bitten(&mut s, 1.0), Some(Urge::Flee { .. })));
        assert!(s.reflexes.in_the_way(&s.world, &s.mover, here, false, 1.0).is_some());
    }

    #[test]
    fn with_several_after_it_a_potion_is_no_reason_to_turn_round() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        let bites = |s: &mut Setup, id: u32, at: f64| {
            s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, at);
        };
        let second = RAT + 100;
        s.appears(RAT, "Rat", 101, 100);
        s.appears(second, "Rat", 101, 101);
        s.health(50, 0, 1.0);
        bites(&mut s, RAT, 1.0);
        bites(&mut s, second, 1.0);
        assert_eq!(s.urge(KNIGHT, 1.0), Some(Urge::Flee { to: temple }));
        s.health(170, 0, 2.0);
        assert_eq!(s.urge(KNIGHT, 2.0), Some(Urge::Flee { to: temple }), "both are still after it");
        // With no way to safety it makes a stand, well as it is.
        s.reflexes.no_way_until = 3.5;
        assert!(matches!(s.urge(KNIGHT, 3.0), Some(Urge::Fight { .. })));
        assert!(matches!(s.urge(Me { bare: true, ..KNIGHT }, 3.1), Some(Urge::Fight { .. })), "no to and fro");
        s.health(50, 0, 4.0);
        assert_eq!(s.urge(KNIGHT, 4.0), Some(Urge::Flee { to: temple }));
        s.health(170, 0, 5.0);
        assert_eq!(s.urge(KNIGHT, 5.0), Some(Urge::Flee { to: temple }));
        // One of them has fallen behind: with the other it can deal.
        bites(&mut s, RAT, 11.0);
        assert_eq!(s.urge(KNIGHT, 11.0), Some(Urge::Fight { id: RAT }));
        // Well as it is, it does not run from the two of them to begin with.
        bites(&mut s, second, 12.0);
        assert!(matches!(s.urge(KNIGHT, 12.0), Some(Urge::Fight { .. })));
    }

    #[test]
    fn it_can_run_from_a_player_without_a_known_temple() {
        let mut s = Setup::new();
        let here = s.world.pos.unwrap();
        assert_eq!(s.knowledge.home(here), None);
        s.world.conditions = s.world.conditions.with(ot_game::Condition::ProtectionZoneBlock);
        let to = here.offset(4, 0).unwrap();
        assert_eq!(s.urge(Me { runs: true, away: Some(to), ..KNIGHT }, 1.0), Some(Urge::Flee { to }));
    }

    #[test]
    fn runs_for_the_temple_when_badly_hurt_and_turns_round_when_better() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        s.appears(RAT, "Rat", 101, 100);
        s.health(200, 0, 0.0);
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        assert_eq!(s.urge(KNIGHT, 1.0), Some(Urge::Fight { id: RAT }));
        // Below three tenths: run.
        s.health(50, 0, 2.0);
        assert_eq!(s.urge(KNIGHT, 2.0), Some(Urge::Flee { to: temple }));
        let (doing, _) = s.act(2.1);
        assert_eq!(doing.as_deref(), Some("fleeing to the temple: health 25%"));
        assert_eq!(s.mover.goal(), Some(temple));
        // A little better is not enough to turn round; a lot better is.
        s.health(80, 0, 3.0);
        assert_eq!(s.urge(KNIGHT, 3.0), Some(Urge::Flee { to: temple }), "40% while running");
        s.health(120, 0, 4.0);
        assert_eq!(s.urge(KNIGHT, 4.0), Some(Urge::Fight { id: RAT }));
        // The brave run later, the timid and the lately dead sooner.
        s.health(50, 0, 5.0);
        assert_eq!(s.urge(Me { brave: 1.0, ..KNIGHT }, 5.0), Some(Urge::Fight { id: RAT }));
        s.health(80, 0, 6.0);
        assert_eq!(s.urge(Me { brave: 0.0, ..KNIGHT }, 6.0), Some(Urge::Flee { to: temple }));
        s.health(120, 0, 6.5);
        assert_eq!(s.urge(KNIGHT, 6.5), Some(Urge::Fight { id: RAT }));
        s.health(80, 0, 7.0);
        assert_eq!(s.urge(Me { careful: true, ..KNIGHT }, 7.0), Some(Urge::Flee { to: temple }));
        // Once inside the temple, it does not walk back out to the one that chased it.
        let outside = s.world.pos.replace(temple);
        assert_eq!(s.urge(KNIGHT, 7.5), Some(Urge::Stay), "safe: neither running nor fighting");
        s.world.pos = outside;
        // Nobody attacking: nothing to run from.
        s.health(20, 0, 30.0);
        assert_eq!(s.urge(KNIGHT, 30.0), None);
    }

    #[test]
    fn with_nothing_left_to_heal_with_it_takes_them_on_one_at_a_time_only() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        let (second, bare) = (0x4000_0003, Me { bare: true, ..KNIGHT });
        s.appears(RAT, "Rat", 101, 100);
        s.appears(second, "Rat", 100, 101);
        s.health(130, 0, 0.0);
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        assert_eq!(s.urge(bare, 1.0), Some(Urge::Fight { id: RAT }));
        s.server_says(Report::CreatureSquare { id: second, mark: Square::Attacking }, 1.5);
        assert!(matches!(s.urge(KNIGHT, 1.5), Some(Urge::Fight { .. })), "two rats are nothing much");
        assert_eq!(s.urge(bare, 1.6), Some(Urge::Flee { to: temple }));
        // There is no way there: it stands and fights for a while, before it tries again.
        s.health(170, 0, 1.6);
        s.reflexes.aside_again_at = f64::INFINITY;
        let mut now = 1.6;
        while s.reflexes.no_way_until <= now && now < 5.0 {
            now += 0.1;
            s.mover.fail_for_tests(crate::mover::WalkFailure::NoWay);
            s.act(now);
        }
        let until = s.reflexes.no_way_until;
        assert!((now + 7.9..now + 8.1).contains(&until), "from {now} until {until}");
        s.health(50, 0, now);
        assert_eq!(s.urge(bare, now), Some(Urge::Flee { to: temple }), "about to die, it runs all the same");
        s.health(170, 0, now);
        while now < until + 0.2 {
            for id in [RAT, second] {
                s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, now);
            }
            let fights = matches!(s.urge(bare, now), Some(Urge::Fight { .. }));
            assert_eq!(fights, now < until, "at {now}, until {until}");
            now += 0.1;
        }
        // What was after it has gone: whatever comes next, it looks for a way out first.
        s.reflexes.no_way_until = now + 60.0;
        s.urge(bare, now + 30.0);
        for id in [RAT, second] {
            s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, now + 31.0);
        }
        assert_eq!(s.urge(bare, now + 31.0), Some(Urge::Flee { to: temple }));
    }

    #[test]
    fn with_nothing_left_to_heal_with_two_weak_ones_are_not_too_many() {
        let bare = Me { bare: true, ..KNIGHT };
        // Struck by so many at once that can each take so much.
        let runs = |foes: u32, worst_hit: u32, health: u32| {
            let mut s = Setup::with_a_temple();
            let damage_per_second = f64::from(worst_hit) / 4.0;
            let rat =
                Beast { health: 20, worst_hit, hardest: worst_hit, damage_per_second, experience: 5, drops: true };
            s.knowledge.add_beast("Rat", rat);
            s.health(health, 0, 0.0);
            for (id, p) in (RAT..RAT + foes).zip(ring(s.world.pos.unwrap()).collect::<Vec<_>>()) {
                s.appears(id, "Rat", p.x, p.y);
                s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, 1.0);
            }
            matches!(s.urge(bare, 1.0), Some(Urge::Flee { .. }))
        };
        assert!(!runs(2, 8, 130), "it goes on, and does not forget what it was about");
        assert!(runs(2, 20, 130), "these can hurt it");
        assert!(runs(3, 1, 130), "and with three it may not get away any more");
        assert!(runs(2, 8, 50), "badly hurt it runs from anybody");
    }

    #[test]
    fn does_not_walk_out_to_what_waits_outside() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        let outside = s.world.pos;
        s.appears(RAT, "Rat", 101, 100);
        let flight = |s: &mut Setup, at: f64| {
            s.world.pos = outside;
            s.health(50, 0, at);
            s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, at);
            assert_eq!(s.urge(KNIGHT, at), Some(Urge::Flee { to: temple }));
            s.world.pos = Some(temple);
            assert_eq!(s.urge(KNIGHT, at + 5.0), Some(Urge::Stay));
        };
        flight(&mut s, 10.0);
        // The rat waits in sight: the bot stays, and in the end sees no use in it.
        for at in 16..250 {
            assert_eq!(s.urge(KNIGHT, f64::from(at)), Some(Urge::Stay));
            assert!(!s.reflexes.besieged(f64::from(at)));
        }
        assert!(s.reflexes.besieged(256.0));
        // Another day it is gone from sight, and after a moment so is the bot.
        s.reflexes.siege = Siege::default();
        flight(&mut s, 1000.0);
        let rat = s.world.creatures.remove(&RAT).unwrap();
        assert_eq!(s.urge(KNIGHT, 1010.0), Some(Urge::Stay));
        assert_eq!(s.urge(KNIGHT, 1021.0), None);
        // But it was only round the corner. The third time the bot has had enough.
        for at in [1100.0, 1200.0] {
            assert!(!s.reflexes.besieged(at));
            s.world.creatures.insert(RAT, rat.clone());
            flight(&mut s, at);
            s.world.creatures.remove(&RAT);
        }
        assert!(s.reflexes.besieged(1206.0));
        assert_eq!(s.urge(KNIGHT, 1300.0), Some(Urge::Stay), "until it is out of the game");
    }

    #[test]
    fn nobody_waits_outside_when_none_of_them_came_along() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        let outside = s.world.pos;
        for (id, at) in [(RAT, 10.0), (RAT + 1, 200.0), (RAT + 2, 400.0), (RAT + 3, 500.0)] {
            s.world.pos = outside;
            s.health(50, 0, at);
            s.appears(id, "Rat", 101, 100);
            s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, at);
            assert_eq!(s.urge(KNIGHT, at), Some(Urge::Flee { to: temple }));
            // It gets rid of this one on the way, and is in town long before it.
            s.world.creatures.remove(&id);
            s.world.pos = Some(temple);
            assert_eq!(s.urge(KNIGHT, at + 60.0), Some(Urge::Stay), "a moment, to be sure");
            assert!(!s.reflexes.besieged(at + 60.0), "nothing keeps it from going out again");
            assert_eq!(s.urge(KNIGHT, at + 76.0), None);
        }
        // Then one does, and does not stay: that is the first.
        s.world.pos = outside;
        s.health(50, 0, 590.0);
        s.appears(BEAR, "Bear", 101, 100);
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 590.0);
        assert_eq!(s.urge(KNIGHT, 590.0), Some(Urge::Flee { to: temple }));
        s.world.pos = Some(temple);
        assert_eq!(s.urge(KNIGHT, 595.0), Some(Urge::Stay));
        assert!(!s.reflexes.besieged(595.0));
        s.world.creatures.remove(&BEAR);
        assert_eq!(s.urge(KNIGHT, 615.0), None);
    }

    #[test]
    fn a_siege_ends_out_of_sight_and_out_of_the_refuge() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        let outside = s.world.pos;
        s.appears(RAT, "Rat", 101, 100);
        let flight = |s: &mut Setup, me: Me, at: f64| {
            s.world.pos = outside;
            s.health(50, 0, at);
            s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, at);
            assert_eq!(s.urge(me, at), Some(Urge::Flee { to: temple }));
            s.world.pos = Some(temple);
            assert_eq!(s.urge(me, at + 5.0), Some(Urge::Stay));
        };
        // Remembered where it was last seen, but no longer in view.
        flight(&mut s, KNIGHT, 10.0);
        s.world.creatures.get_mut(&RAT).unwrap().visible = false;
        assert_eq!(s.urge(KNIGHT, 40.0), None);
        s.world.creatures.get_mut(&RAT).unwrap().visible = true;
        // Taken out of the temple by something else: nobody logs off out there.
        flight(&mut s, KNIGHT, 1000.0);
        s.world.pos = outside;
        s.health(200, 0, 1100.0);
        assert_eq!(s.urge(KNIGHT, 1100.0), None);
        assert!(!s.reflexes.besieged(1300.0));
        // In there because of a player as well: the monster is not forgotten.
        let hiding = Me { stays: true, ..KNIGHT };
        flight(&mut s, hiding, 2000.0);
        assert_eq!(s.urge(hiding, 2110.0), Some(Urge::Stay));
        assert_eq!(s.urge(KNIGHT, 2125.0), Some(Urge::Stay));
    }

    #[test]
    fn walks_out_of_a_fight_that_has_no_end() {
        let fight = |me: Me, foes: u32, each: f64| {
            let mut s = Setup::with_a_temple();
            let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
            s.health(200, 0, 0.0);
            let mut now = 0.0;
            for id in RAT..RAT + foes {
                s.appears(id, "Rat", 101, 100);
                let falls = now + each;
                while now < falls {
                    now += 1.0;
                    s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, now);
                    match s.urge(me, now) {
                        Some(Urge::Flee { to }) if to == temple => return Some((s, now)),
                        urge => assert_eq!(urge, Some(Urge::Fight { id })),
                    }
                    s.act(now);
                }
                s.server_says(Report::CreatureHealth { id, percent: 0 }, now);
                s.world.creatures.remove(&id);
            }
            None
        };
        // One that takes long, or a few that fall fast, are seen off.
        assert!(fight(KNIGHT, 1, 200.0).is_none());
        assert!(fight(KNIGHT, 6, 5.0).is_none());
        // One after another without end: away, and not back at the next blow.
        let (mut s, at) = fight(KNIGHT, 20, 20.0).expect("enough of it");
        assert!((60.0..90.0).contains(&at) && s.reflexes.has_had_enough());
        s.world.creatures.clear();
        assert!(matches!(s.urge(KNIGHT, at + 5.0), Some(Urge::Flee { .. })), "on, not only out of reach");
        assert_eq!(s.urge(KNIGHT, at + 30.0), None);
        // The same fights one after the other on its way: it is getting on.
        let mut brawl = Brawl::default();
        for (foe, now) in (0..20).map(|foe| (foe, f64::from(foe) * 10.0)) {
            brawl.goes_on(foe, Position::new(100 + 3 * foe as u16, 100, 7), now);
            assert!(!brawl.enough(false, true, now));
        }
        // Asked to go, it does not wait for that.
        let (_, sooner) = fight(Me { leaving: true, ..KNIGHT }, 20, 8.0).expect("on its way");
        assert!(sooner < 15.0);
    }

    #[test]
    fn attacks_again_when_nothing_comes_of_it() {
        let mut s = Setup::with_a_temple();
        s.health(200, 0, 0.0);
        s.appears(RAT, "Rat", 101, 100);
        let attacks = |s: &mut Setup, at: f64| {
            let around = Surroundings { world: &s.world, knowledge: &s.knowledge, claims: &s.claims, owner: ME };
            let mut out = Vec::new();
            s.reflexes.act(&Urge::Fight { id: RAT }, &around, &mut s.mover, at, &mut out);
            out.contains(&Deed::Attack(RAT))
        };
        assert!(attacks(&mut s, 1.0));
        assert!(!attacks(&mut s, 10.0));
        // A blow that landed counts from there.
        s.server_says(Report::CreatureHealth { id: RAT, percent: 60 }, 10.5);
        assert!(!attacks(&mut s, 10.6) && !attacks(&mut s, 20.0));
        assert!(attacks(&mut s, 21.0), "ten seconds of nothing");
        assert!(!attacks(&mut s, 22.0), "once, not on every look");
    }

    #[test]
    fn what_no_longer_closes_the_way_is_let_go_of_unless_it_has_struck() {
        // It strikes at 3 seconds or never; the way is open from then on.
        let lets_go = |struck: bool, calm_after_seconds: f64, at: f64| {
            let mut s = Setup::with_a_temple();
            s.defs.fight_back = Some(FightBack { calm_after_seconds });
            s.health(200, 0, 0.0);
            s.appears(RAT, "Rat", 101, 100);
            s.reflexes.clears(Some(RAT), &s.defs, &mut s.mover, 1.0, &mut Vec::new());
            for tick in 10..30 {
                s.act(f64::from(tick) * 0.1);
            }
            assert_eq!(s.reflexes.target(), Some(RAT));
            if struck {
                s.reflexes.on_events(&[Event::AttackedBy { id: RAT }], s.world.rules, 3.0);
            }
            let mut out = Vec::new();
            for now in [3.1, at] {
                s.reflexes.clears(None, &s.defs, &mut s.mover, now, &mut out);
            }
            s.reflexes.target().is_none() && out.contains(&Deed::Attack(0))
        };
        assert!(lets_go(false, 8.0, 3.2));
        assert!(!lets_go(true, 8.0, 10.0), "it defends itself");
        assert!(lets_go(true, 8.0, 11.5), "and no longer than that");
        assert!(!lets_go(true, 20.0, 11.5), "how long is written in the files");
    }

    const DRUID: Me = Me { vocation: "druid", in_company: true, ..KNIGHT };
    const LARVA: u32 = RAT;
    const SPIDER: u32 = RAT + 1;

    fn among_spiders(mana: u32) -> Setup {
        let mut s = Setup::with_a_temple();
        s.world.stats =
            PlayerStats { level: 78, health: 535, max_health: 535, mana, max_mana: 2190, ..Default::default() };
        s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        s.knowledge.strikes.push(Spell {
            words: "exori frigo".into(),
            group: "attack".into(),
            damage: "ice".into(),
            mana: 20,
            level: 15,
            vocations: vec!["druid".into()],
            aggressive: true,
            at_the_target: true,
            range: 3,
            ..Default::default()
        });
        s.appears(ANA, "Ana", 100, 101);
        for (name, health) in [("Larva", 70), ("Poison Spider", 26)] {
            let beast =
                Beast { health, worst_hit: 20, hardest: 20, damage_per_second: 5.0, experience: 22, drops: true };
            s.knowledge.add_beast(name, beast);
            s.reflexes.does_nothing_for_tests(ROD, &name.to_lowercase());
        }
        s.appears(LARVA, "Larva", 101, 100);
        s.appears(SPIDER, "Poison Spider", 101, 99);
        s.appears(SPIDER + 1, "Poison Spider", 101, 101);
        for id in [LARVA, SPIDER, SPIDER + 1] {
            s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, 1.0);
        }
        s
    }

    #[test]
    fn beside_a_friend_it_can_fight_with_ice_alone() {
        let mut s = among_spiders(1500);
        assert_eq!(s.urge(DRUID, 1.0), Some(Urge::Fight { id: LARVA }));
        assert!(s.reflexes.all_in_vain(&s.world, 1.0).is_empty());
        assert_eq!(s.reflexes.turn(&s.world, SPIDER, 1.0), Some((true, 0)));
        s.reflexes.target = Some(LARVA);
        assert_eq!(s.attack_as(DRUID, 1.0), [Deed::Say(Speech::Say("exori frigo".into()))]);
        s.world.stats.health = 316; // 59%: it would wait to heal, but it can hurt them.
        assert_eq!(s.urge(DRUID, 1.1), Some(Urge::Fight { id: LARVA }));
        s.world.stats.health = 107;
        assert!(matches!(s.urge(DRUID, 1.2), Some(Urge::Flee { .. })));
    }

    #[test]
    fn a_wound_that_might_be_from_ice_does_not_change_its_mind_about_the_rod() {
        let mut s = among_spiders(1500);
        s.reflexes.target = Some(LARVA);
        let foe = s.world.creatures.get(&LARVA).unwrap();
        s.reflexes.dull.strikes(&s.world, foe, 3, true, 1.0);
        assert_eq!(s.attack_as(DRUID, 1.0), [Deed::Say(Speech::Say("exori frigo".into()))]);
        s.server_says(Report::CreatureHealth { id: LARVA, percent: 60 }, 1.1);
        s.server_says(Report::Stats(PlayerStats { mana: 1480, ..s.world.stats }), 1.2);
        s.reflexes.on_events(&[], s.world.rules, 2.1);
        s.urge(DRUID, 2.1);
        assert!(s.reflexes.dull.by_spell.contains(&LARVA));
        // Too late for the spell, still in time for the rod.
        s.server_says(Report::CreatureHealth { id: LARVA, percent: 40 }, 2.2);
        s.urge(DRUID, 2.2);
        assert!(!s.reflexes.dull.by_spell.contains(&LARVA));
    }

    #[test]
    fn beside_a_friend_it_can_let_them_bite_and_wait_for_two_spells() {
        let mut s = among_spiders(1000);
        assert_eq!(s.urge(DRUID, 1.0), None);
        assert_eq!(s.reflexes.all_in_vain(&s.world, 1.0).len(), 3);
        // Half of 2190 stays for healing. A single strike is enough until it runs short.
        assert_eq!(among_spiders(1115).urge(DRUID, 1.0), Some(Urge::Fight { id: LARVA }));
        s.world.stats.mana = 1100;
        assert_eq!(s.urge(DRUID, 2.0), None);
        s.world.stats.mana = 1115;
        assert_eq!(s.urge(DRUID, 3.0), None);
        // Ten quiet seconds with none in sight, then another spider.
        for y in 99..=101 {
            s.server_says(Report::TileRemove { pos: Position::new(101, y, 7), stack_pos: 1 }, 3.0);
        }
        assert_eq!(s.urge(DRUID, 11.0), None);
        let id = SPIDER + 2;
        s.appears(id, "Poison Spider", 99, 100);
        let steps = [(1134, false), (1135, true), (1115, true), (1114, false), (1115, false)];
        for (second, (mana, fights)) in (13..).zip(steps) {
            let now = f64::from(second);
            s.world.stats.mana = mana;
            s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, now);
            assert_eq!(s.urge(DRUID, now), fights.then_some(Urge::Fight { id }), "{mana}");
            assert_eq!(s.reflexes.turn(&s.world, id, now).is_some(), fights);
        }
    }

    #[test]
    fn it_runs_from_a_strong_monster_that_neither_rod_nor_spell_can_hurt() {
        let mut s = among_spiders(1500);
        let beast =
            Beast { health: 600, worst_hit: 120, hardest: 120, damage_per_second: 50.0, experience: 300, drops: true };
        s.knowledge.add_beast("Giant", beast);
        s.knowledge.elements.insert("giant".into(), HashMap::from([("ice".into(), 100)]));
        s.reflexes.does_nothing_for_tests(ROD, "giant");
        let id = SPIDER + 2;
        s.appears(id, "Giant", 99, 100);
        s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, 12.0);
        assert!(matches!(s.urge(DRUID, 12.0), Some(Urge::Flee { .. })));
        assert!(!s.reflexes.runs_for_life, "two blows alone would not kill it");
    }

    #[test]
    fn a_knight_without_a_weapon_and_a_paladin_without_arrows_still_run() {
        for (vocation, weapon) in [("knight", None), ("paladin", Some(crate::world::tests::BOW))] {
            let mut s = among_spiders(1500);
            s.world.inventory[Slot::LeftHand] = weapon.map(Item::new);
            s.knowledge.strikes[0].vocations.clear();
            let me = Me { vocation, harmless: true, ..KNIGHT };
            assert!(matches!(s.urge(me, 1.0), Some(Urge::Flee { .. })));
            assert!(s.reflexes.all_in_vain(&s.world, 1.0).is_empty());
        }
    }

    #[test]
    fn even_a_knight_with_nothing_to_fight_with_can_wait_beside_a_friend() {
        let mut s = among_spiders(1500);
        s.world.inventory[Slot::LeftHand] = None;
        let me = Me { harmless: true, in_company: true, ..KNIGHT };
        assert_eq!(s.urge(me, 1.0), None);
        assert_eq!(s.urge(me, 7.0), None);
    }

    #[test]
    fn what_its_rod_does_nothing_to_it_leaves_alone() {
        let mut s = Setup::with_a_temple();
        s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        s.health(200, 100, 0.0);
        s.appears(RAT, "Rat", 101, 100);
        s.appears(BEAR, "Bear", 101, 101);
        // Looks ten times a second, bitten by `foes`; gives what it is at in the end.
        let bitten = |s: &mut Setup, foes: &[u32], from: f64, to: f64| {
            let (mut now, mut doing) = (from, None);
            while now < to {
                for id in foes {
                    s.server_says(Report::CreatureSquare { id: *id, mark: Square::Attacking }, now);
                }
                doing = s.act(now).0;
                now += 0.1;
            }
            doing.unwrap()
        };
        assert_eq!(bitten(&mut s, &[RAT], 1.0, 14.0), "fighting back: Rat");
        assert_eq!(bitten(&mut s, &[RAT, BEAR], 14.0, 16.0), "fighting back: Rat", "it ends what it began");
        assert_eq!(bitten(&mut s, &[RAT, BEAR], 16.0, 20.0), "fighting back: Bear", "not a scratch on the rat");
        s.server_says(Report::CreatureHealth { id: BEAR, percent: 0 }, 20.0);
        assert!(bitten(&mut s, &[RAT], 20.0, 21.0).starts_with("fleeing"), "there is no fighting this one");
        // Another weapon starts afresh, also with somebody it has hit in vain before.
        s.world.inventory[Slot::LeftHand] = Some(Item::new(CLUB));
        assert_eq!(bitten(&mut s, &[RAT], 40.0, 60.0), "fighting back: Rat");
        s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        assert!(bitten(&mut s, &[RAT], 60.0, 61.0).starts_with("fleeing"));
        assert_eq!(s.reflexes.all_in_vain(&s.world, 61.0), [RAT]);
        assert!(s.reflexes.all_in_vain(&s.world, 3700.0).is_empty(), "after an hour it tries again");
        // Held up, it takes the one that shoots before the one beside it.
        s.appears(BEAR + 1, "Bear", 103, 100);
        s.reflexes.after_it_now = vec![RAT, BEAR + 1];
        s.reflexes.harmless = false;
        let here = s.world.pos.unwrap();
        assert_eq!(s.reflexes.in_the_way(&s.world, &s.mover, here, true, 61.0), Some(BEAR + 1));
    }

    #[test]
    fn a_hunt_goes_on_with_others_when_its_rod_does_nothing_to_the_one_at_it() {
        let hunter = Me { hunting: true, ..KNIGHT };
        let beast = |worst_hit: u32| {
            let damage_per_second = f64::from(worst_hit) / 4.0;
            Beast { health: 20, worst_hit, hardest: worst_hit, damage_per_second, experience: 5, drops: true }
        };
        // Bitten twice a second by a rat its rod does nothing to, that can take so much at once.
        let beside_a_rat = |worst_hit: u32, health: u32| {
            let mut s = Setup::with_a_temple();
            s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
            s.knowledge.add_beast("Rat", beast(worst_hit));
            s.reflexes.does_nothing_for_tests(ROD, "rat");
            s.health(health, 100, 0.0);
            s.appears(RAT, "Rat", 101, 101);
            s
        };
        let runs_at = |s: &mut Setup, me: Me, until: u32| {
            (2..until * 2).map(|half| f64::from(half) / 2.0).find(|now| {
                s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, *now);
                matches!(s.urge(me, *now), Some(Urge::Flee { .. }))
            })
        };
        // It looks for others, but with nobody else to fight it does not stand there for long.
        let at = runs_at(&mut beside_a_rat(8, 200), hunter, 60).expect("it goes elsewhere");
        assert!((15.0..18.0).contains(&at), "{at}");
        // While it fights another one the rat may bite.
        let mut s = beside_a_rat(8, 200);
        s.appears(BEAR, "Bear", 101, 100);
        s.reflexes.target = Some(BEAR);
        for second in 1..60 {
            let (now, percent) = (f64::from(second), 100 - second as u8);
            s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, now);
            s.server_says(Report::CreatureHealth { id: BEAR, percent }, now);
            assert!(!matches!(s.urge(hunter, now), Some(Urge::Flee { .. })), "at {now}");
        }
        // Until that has cost it a quarter of its health.
        s.health(145, 100, 60.0);
        assert!(runs_at(&mut s, hunter, 2).is_some());
        // To be after others that it never gets to is no fight.
        let mut s = beside_a_rat(8, 200);
        s.appears(BEAR, "Bear", 101, 100);
        s.reflexes.target = Some(BEAR);
        let at = runs_at(&mut s, hunter, 60).expect("it goes elsewhere");
        assert!((15.0..18.0).contains(&at), "{at}");
        // Counted from the beginning, whoever joins them and falls meanwhile.
        let mut s = beside_a_rat(8, 200);
        s.knowledge.add_beast("Bear", beast(8));
        assert_eq!(runs_at(&mut s, hunter, 2), None);
        s.appears(BEAR, "Bear", 101, 100);
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 2.0);
        s.urge(hunter, 2.0);
        s.world.creatures.remove(&BEAR);
        s.health(160, 100, 2.5);
        assert_eq!(s.urge(hunter, 2.5), None);
        s.health(149, 100, 3.0);
        assert!(matches!(s.urge(hunter, 3.0), Some(Urge::Flee { .. })));
        // Not with one that can hurt it, nor hurt and with nothing to heal itself, nor with no
        // tile left to step on, nor when it only stands about.
        assert_eq!(runs_at(&mut beside_a_rat(60, 200), hunter, 60), Some(1.0));
        assert_eq!(runs_at(&mut beside_a_rat(8, 130), Me { bare: true, ..hunter }, 60), Some(1.0));
        let companion = Me { in_company: true, bare: true, ..KNIGHT };
        assert_eq!(runs_at(&mut beside_a_rat(8, 130), companion, 60), Some(1.0));
        let walking = Me { on_its_way: true, ..companion };
        assert_eq!(runs_at(&mut beside_a_rat(8, 130), walking, 60), Some(1.0 + HELD_UP_SECONDS));
        assert_eq!(runs_at(&mut beside_a_rat(8, 200), KNIGHT, 60), Some(1.0));
        let mut s = beside_a_rat(1, 200);
        for (i, p) in ring(s.world.pos.unwrap()).enumerate() {
            s.appears(BEAR + i as u32, "Bear", p.x, p.y);
        }
        assert_eq!(runs_at(&mut s, hunter, 60), Some(1.0));
        // And on its way somewhere it walks on past it.
        let mut s = beside_a_rat(8, 200);
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        assert_eq!(s.urge(Me { on_its_way: true, ..KNIGHT }, 1.0), None);
    }

    #[test]
    fn one_wound_and_it_thinks_better_of_its_rod_and_without_mana_it_learns_nothing() {
        let mut s = Setup::with_a_temple();
        s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        s.appears(RAT, "Rat", 101, 100);
        let hits = |s: &mut Setup, mana: u32, from: u32, to: u32| {
            s.health(200, mana, f64::from(from));
            for tenth in from * 10..to * 10 {
                let foe = s.world.creatures.get(&RAT).unwrap();
                s.reflexes.dull.strikes(&s.world, foe, 3, true, f64::from(tenth) / 10.0);
            }
            s.reflexes.in_vain(&s.world, RAT, f64::from(to))
        };
        assert!(!hits(&mut s, 5, 0, 40), "it had no mana to shoot with");
        assert!(!hits(&mut s, 100, 100, 110));
        s.server_says(Report::CreatureHealth { id: RAT, percent: 95 }, 110.0);
        s.server_says(Report::CreatureHealth { id: RAT, percent: 100 }, 110.0);
        assert!(!hits(&mut s, 100, 110, 120), "healed at once, but it was hurt");
        assert!(hits(&mut s, 100, 120, 130));
        s.server_says(Report::CreatureHealth { id: RAT, percent: 99 }, 131.0);
        assert!(!s.reflexes.in_vain(&s.world, RAT, 131.0));
    }

    #[test]
    fn learns_how_hard_a_monster_hits_it() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        s.knowledge.add_beast(
            "Bear",
            Beast { health: 80, worst_hit: 110, hardest: 110, damage_per_second: 40.0, experience: 50, drops: true },
        );
        s.health(200, 0, 0.0);
        s.appears(BEAR, "Bear", 101, 100);
        let strikes = |s: &mut Setup, times: u32| {
            for _ in 0..times {
                s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 1.0);
            }
        };
        strikes(&mut s, 5);
        s.text(Notice::Status, "You lose 9 hitpoints due to an attack by a bear.", 1.0);
        assert_eq!(s.urge(KNIGHT, 1.0), Some(Urge::Flee { to: temple }), "five blows prove nothing");
        strikes(&mut s, 20);
        assert_eq!(s.reflexes.worst_blow("Bear", 110), 110);
        assert_eq!(s.urge(KNIGHT, 1.1), Some(Urge::Fight { id: BEAR }), "they hardly scratch it");
        assert_eq!(s.reflexes.worst_blow("Bear", 110), 22, "never quite harmless");
        assert_eq!(s.reflexes.worst_blow("Polar Bear", 110), 110);
        s.text(Notice::Status, "You lose 45 hitpoints due to an attack by a bear.", 1.2);
        assert_eq!(s.reflexes.worst_blow("Bear", 110), 90);
        // Dead, and without its armour: by the book again.
        s.reflexes.on_events(&[Event::Died], s.world.rules, 2.0);
        assert_eq!(s.reflexes.worst_blow("Bear", 110), 110);
    }

    impl Setup {
        fn casting(best: &str) -> Self {
            let mut s = Self::with_a_temple();
            let attack = |words: &str, level| Spell {
                words: words.into(),
                group: "attack".into(),
                level,
                mana: 20,
                aggressive: true,
                at_the_target: true,
                range: 3,
                ..Spell::default()
            };
            s.knowledge.strikes = vec![attack("exori vis", 1), attack(best, 2)];
            s.health(200, 100, 0.0);
            s.appears(RAT, "Rat", 101, 100);
            s.reflexes.target = Some(RAT);
            s
        }

        fn with_rune(health: u32) -> Self {
            let mut s = Self::casting("exori mort");
            s.world.stats.mana = 0;
            s.world.inventory[BELT] = Some(Item::new(401));
            let beast = Beast { health, worst_hit: 1, hardest: 1, damage_per_second: 1.0, experience: 1, drops: false };
            s.knowledge.add_beast("Rat", beast);
            s.knowledge.runes.push(Spell {
                rune: true,
                rune_id: 401,
                name: "bolt rune".into(),
                damage: "fire".into(),
                far_use: true,
                cooldown_ms: 2000,
                group_cooldown_ms: 2000,
                ..Spell::default()
            });
            s.defs.strike.as_mut().unwrap().runes.push(Rune {
                name: "bolt rune".into(),
                vocations: vec!["druid".into()],
                count: 20,
                health: 100,
                kind: RuneKind::Ordinary,
            });
            s
        }

        fn attack(&mut self, now: f64) -> Vec<Deed> {
            self.attack_as(Me { vocation: "druid", ..KNIGHT }, now)
        }

        fn attack_as(&mut self, me: Me, now: f64) -> Vec<Deed> {
            let around =
                Surroundings { world: &self.world, knowledge: &self.knowledge, claims: &self.claims, owner: ME };
            let mut out = Vec::new();
            self.reflexes.strike(&self.defs, &around, me, &mut self.rng, now, &mut out);
            out
        }

        fn says(&mut self, now: f64) -> Option<String> {
            let around =
                Surroundings { world: &self.world, knowledge: &self.knowledge, claims: &self.claims, owner: ME };
            self.reflexes.strike(&self.defs, &around, KNIGHT, &mut self.rng, now, &mut Vec::new())
        }

        fn casts(&mut self, words: &str, now: f64) {
            self.health(200, 100, now);
            assert_eq!(self.says(now).as_deref(), Some(words));
            self.health(200, 80, now);
        }
    }

    #[test]
    fn one_rune_or_one_spell_and_a_refusal_pauses_the_rune() {
        let shot = Deed::UseOnCreature { from: CARRIED, item_id: 401, creature_id: RAT };
        let mut s = Setup::with_rune(100);
        assert_eq!(s.attack(1.0), std::slice::from_ref(&shot));
        assert!(s.attack(1.1).is_empty());
        s.text(Notice::Small, "Sorry, not possible.", 1.2);
        assert!(s.attack(10.0).is_empty());
        assert_eq!(s.attack(700.0), std::slice::from_ref(&shot));
        let mut s = Setup::with_rune(100);
        s.world.stats.mana = 100;
        assert_eq!(s.attack(1.0), [Deed::Say(Speech::Say("exori mort".into()))]);
        s.defs.strike.as_mut().unwrap().runes[0].kind = RuneKind::Strong;
        assert_eq!(s.attack(10.0), [shot]);
        s.knowledge.strikes[1].mana = 45;
        assert_eq!(s.attack(20.0), [Deed::Say(Speech::Say("exori mort".into()))]);
    }

    #[test]
    fn saves_runes_on_small_wounded_and_resistant_monsters_and_when_hurt() {
        assert!(Setup::with_rune(99).attack(1.0).is_empty());
        let mut s = Setup::with_rune(200);
        s.world.creatures.get_mut(&RAT).unwrap().health_percent = 49;
        assert!(s.attack(1.0).is_empty());
        s.world.creatures.get_mut(&RAT).unwrap().health_percent = 50;
        s.knowledge.elements.insert("rat".into(), [("fire".into(), 50)].into());
        assert!(s.attack(2.0).is_empty());
        s.knowledge.elements.clear();
        s.world.stats.health = 139;
        assert!(s.attack(3.0).is_empty());
        s.world.stats.health = 140;
        assert_eq!(s.attack(4.0).len(), 1);
    }

    #[test]
    fn no_rune_when_it_or_somebody_beside_it_may_need_the_next_potion() {
        let mut s = Setup::with_rune(100);
        let beast = Beast { health: 100, worst_hit: 300, hardest: 300, ..*s.knowledge.beast("Rat").unwrap() };
        s.knowledge.add_beast("Rat", beast);
        s.reflexes.struck_by(RAT, 1.0);
        assert!(s.attack(1.0).is_empty(), "one more round could kill it");
        let mut s = Setup::with_rune(100);
        let mut friend = s.world.creatures[&RAT].clone();
        (friend.id, friend.kind, friend.health_percent) = (77, CreatureKind::Player, 49);
        s.world.creatures.insert(77, friend);
        assert!(s.attack(1.0).is_empty());
        s.world.creatures.get_mut(&77).unwrap().health_percent = 50;
        assert_eq!(s.attack(2.0).len(), 1);
    }

    #[test]
    fn a_rune_waits_for_a_clear_shot_and_for_mana_potions() {
        let mut s = Setup::with_rune(200);
        let thirsty = Me { vocation: "druid", parched: true, ..KNIGHT };
        assert!(s.attack_as(thirsty, 1.0).is_empty());
        s.knowledge.runes[0].vocations = vec!["paladin".into()];
        assert!(s.attack(2.0).is_empty());
        s.knowledge.runes[0].vocations.clear();
        s.world.creatures.get_mut(&RAT).unwrap().pos.x = 108;
        assert!(s.attack(3.0).is_empty());
        s.world.creatures.get_mut(&RAT).unwrap().pos.x = 102;
        let between = Position::new(101, 100, 7);
        s.world.tiles.remove(&between);
        assert!(s.attack(4.0).is_empty());
        s.world.tiles.insert(between, Vec::new());
        assert_eq!(s.attack(5.0).len(), 1);
    }

    const ANA: u32 = ME + 1;
    const DEFENDING: Me = Me { vocation: "paladin", fights: Some(ANA), ..KNIGHT };
    const SHOT: Deed = Deed::UseOnCreature { from: CARRIED, item_id: 401, creature_id: ANA };

    fn duel(mana: u32) -> Setup {
        let mut s = Setup::with_rune(500);
        s.world.apply(Report::TileRemove { pos: Position::new(101, 100, 7), stack_pos: 1 }, 0.0, &mut Vec::new());
        s.appears(ANA, "Ana", 101, 100);
        s.world.creatures.get_mut(&ANA).unwrap().skull = Skull::White;
        s.world.stats.mana = mana;
        s.reflexes.target = Some(ANA);
        s.reflexes.catch_off = Some(ANA);
        s.reflexes.struck_by(ANA, 1.0);
        // The stronger spell also works in a direction if the target vanishes.
        let spell = &mut s.knowledge.strikes[0];
        spell.words = "exori con".into();
        spell.need_target = true;
        spell.direct_hit = true;
        let rune = &mut s.knowledge.runes[0];
        rune.group = "attack".into();
        rune.aggressive = true;
        rune.at_the_target = true;
        rune.need_target = true;
        rune.direct_hit = true;
        s.defs.strike.as_mut().unwrap().runes[0].vocations = vec!["paladin".into()];
        s
    }

    #[test]
    fn only_usable_direct_runes_and_drinks_count() {
        use crate::world::tests::{MANA_POTION, POTION};
        let mut s = duel(100);
        s.world.inventory[Slot::LeftHand] = Some(Item { id: POTION, subtype: Some(4) });
        s.world.inventory[Slot::RightHand] = Some(Item::new(MANA_POTION));
        s.defs.heal.as_mut().unwrap().mana_potions.push("mana potion".into());
        let count = |s: &Setup, vocation| {
            let around = Surroundings { world: &s.world, knowledge: &s.knowledge, claims: &s.claims, owner: ME };
            let pack = crate::brain::pack::Pack::of(vocation);
            s.reflexes.supplies(&s.defs, &around, &pack, None, 1.0)
        };
        let has = count(&s, "paladin");
        assert_eq!((has.runes, has.health, has.mana), (1, 4, 1));
        assert_eq!(count(&s, "knight").runes, 0);
        s.knowledge.runes[0].direct_hit = false;
        s.defs.heal.as_mut().unwrap().potions[0].level = 80;
        s.world.inventory[Slot::RightHand] = None;
        let has = count(&s, "paladin");
        assert_eq!((has.runes, has.health, has.mana), (0, 0, 0));
    }

    #[test]
    fn helping_allows_only_direct_magic_at_that_one_player_without_inventing_a_blow() {
        for mana in [0, 100] {
            let mut s = duel(mana);
            s.reflexes.attackers.clear();
            s.appears(ANA + 1, "Ben", 101, 101);
            s.reflexes.helping = Some(ANA + 1);
            assert!(s.attack_as(DEFENDING, 1.0).is_empty());
            s.reflexes.helping = Some(ANA);
            s.knowledge.strikes[0].direct_hit = false;
            s.knowledge.runes[0].direct_hit = false;
            assert!(s.attack_as(DEFENDING, 1.0).is_empty());
            s.knowledge.strikes[0].direct_hit = true;
            s.knowledge.runes[0].direct_hit = true;
            let expected = if mana == 0 { SHOT } else { Deed::Say(Speech::Say("exori con".into())) };
            assert_eq!(s.attack_as(DEFENDING, 1.0), [expected]);
            assert!(s.reflexes.blows_of_players(&s.world, 1.0).is_empty());
        }
    }

    #[test]
    fn monster_rules_still_apply_to_the_monster_alone() {
        let mut s = Setup::with_rune(500);
        s.world.stats.mana = 100;
        // A spell that can fall back to a direction is still used on a monster.
        assert_eq!(s.attack(1.0), [Deed::Say(Speech::Say("exori mort".into()))]);
        // Even a player whose name is in the monster book needs a lawful duel.
        s.world.creatures.get_mut(&RAT).unwrap().kind = CreatureKind::Player;
        let me = Me { vocation: "druid", fights: Some(RAT), ..KNIGHT };
        assert!(s.attack_as(me, 10.0).is_empty());
        s.world.stats.mana = 0;
        assert!(s.attack_as(me, 10.0).is_empty());
    }

    #[test]
    fn answers_only_the_attacker_even_with_a_hurt_bystander_beside_them() {
        let mut s = duel(100);
        s.appears(ANA + 1, "Ben", 101, 101);
        s.world.creatures.get_mut(&(ANA + 1)).unwrap().health_percent = 10;
        assert_eq!(s.attack_as(DEFENDING, 1.0), [Deed::Say(Speech::Say("exori con".into()))]);
        s.reflexes.ready_at.insert("exori con".into(), 10.0);
        assert_eq!(s.attack_as(DEFENDING, 6.0), [SHOT]);
        assert_eq!(duel(69).attack_as(DEFENDING, 1.0), [SHOT], "keeps mana for healing");
        let mut s = duel(100);
        s.reflexes.target = Some(ANA + 1);
        s.appears(ANA + 1, "Ben", 101, 101);
        assert!(s.attack_as(DEFENDING, 1.0).is_empty());
    }

    #[test]
    fn a_duel_and_an_open_catch_are_not_enough_without_a_recent_blow() {
        for mana in [0, 100] {
            let mut s = duel(mana);
            s.reflexes.attackers.clear();
            s.reflexes.player_blows.clear();
            assert!(s.attack_as(DEFENDING, 1.0).is_empty());
            s.reflexes.struck_by(ANA, 1.0);
            let end = 1.0 + LET_GO_SECONDS;
            assert_eq!(s.reflexes.players_attacking(&s.world, end + 0.1), [ANA]);
            assert!(s.attack_as(DEFENDING, end + 0.1).is_empty());
            s.reflexes.struck_by(ANA, end + 0.2);
            assert_eq!(s.attack_as(DEFENDING, end + 0.3).len(), 1);
        }
    }

    #[test]
    fn notices_of_one_blow_do_not_count_as_a_second_blow() {
        let mut r = Reflexes::default();
        r.struck_by(ANA, 1.0);
        r.struck_by(ANA, 1.01);
        r.struck_by(ANA, 1.49);
        assert!(!r.went_on(ANA));
        r.struck_by(ANA, 1.5);
        assert!(r.went_on(ANA));
    }

    #[test]
    fn losing_sight_ends_the_fight_but_a_new_blow_within_a_minute_is_no_accident() {
        for gone in [false, true] {
            let mut s = duel(100);
            s.reflexes.struck_by(ANA, 2.0);
            let here = s.world.pos.unwrap();
            if gone {
                s.reflexes.on_events(&[Event::CreatureGone { id: ANA }], s.world.rules, 2.1);
            } else {
                s.world.creatures.get_mut(&ANA).unwrap().pos.z -= 1;
                s.reflexes.let_go(&s.world, &s.knowledge, here);
                s.world.creatures.get_mut(&ANA).unwrap().pos.z = here.z;
            }
            assert!(s.reflexes.blows_of_players(&s.world, 2.2).is_empty());
            s.reflexes.struck_by(ANA, 61.0);
            assert!(s.reflexes.went_on(ANA));
            s.reflexes.struck_by(ANA, 122.0);
            assert!(!s.reflexes.went_on(ANA));
        }
    }

    #[test]
    fn a_burn_that_goes_on_is_not_somebody_who_goes_on_striking() {
        let burning = Conditions::NONE.with(ot_game::Condition::Burning);
        for (every, strikes) in [(3.0, false), (2.0, false), (0.8, true)] {
            let mut s = duel(100);
            let mut now = 1.0;
            // The last of it is told of when the burn is over already.
            for conditions in [burning; 9].into_iter().chain([Conditions::NONE]) {
                now += every;
                s.world.conditions = conditions;
                s.server_says(Report::CreatureSquare { id: ANA, mark: Square::Attacking }, now);
                s.reflexes.told_of_blow(ANA, conditions, now);
                s.urge(DEFENDING, now);
                assert!(s.attack_as(DEFENDING, now).is_empty(), "no spell while it cannot tell");
            }
            let last = s.reflexes.blows_of_players(&s.world, now).first().map_or(0.0, |&(_, at)| at);
            assert_eq!(now - last <= LET_GO_SECONDS, strikes, "every {every} seconds");
            now += LET_GO_SECONDS;
            assert!(s.attack_as(DEFENDING, now + 0.1).is_empty());
            s.reflexes.told_of_blow(ANA, Conditions::NONE, now + 0.2);
            assert_eq!(s.attack_as(DEFENDING, now + 0.3).len(), 1);
        }
    }

    #[test]
    fn neither_spell_nor_rune_without_the_same_lawful_fight() {
        for mana in [0, 100] {
            let mut s = duel(mana);
            for me in [
                Me { fights: None, ..DEFENDING },
                Me { fights: Some(ANA + 1), ..DEFENDING },
                Me { runs: true, ..DEFENDING },
                Me { leaving: true, ..DEFENDING },
            ] {
                assert!(s.attack_as(me, 1.0).is_empty());
            }
            for catch in [None, Some(ANA + 1)] {
                s.reflexes.catch_off = catch;
                assert!(s.attack_as(DEFENDING, 1.0).is_empty());
            }
            s.reflexes.catch_off = Some(ANA);
            s.world.creatures.get_mut(&ANA).unwrap().skull = Skull::None;
            assert!(s.attack_as(DEFENDING, 1.0).is_empty());
            s.world.creatures.get_mut(&ANA).unwrap().skull = Skull::Yellow;
            s.world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member;
            assert!(s.attack_as(DEFENDING, 1.0).is_empty());
            s.world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::None;
            s.world.conditions = s.world.conditions.with(ot_game::Condition::InProtectionZone);
            assert!(s.attack_as(DEFENDING, 1.0).is_empty());
            s.world.conditions = Default::default();
            assert_eq!(s.attack_as(DEFENDING, 1.0).len(), 1);
        }
    }

    #[test]
    fn even_alone_with_the_attacker_it_never_uses_an_indirect_spell_or_rune() {
        let mut s = duel(100);
        s.knowledge.strikes[0].direct_hit = false;
        s.knowledge.runes[0].direct_hit = false;
        assert!(s.attack_as(DEFENDING, 1.0).is_empty());
        s.knowledge.strikes[0].at_the_target = false;
        s.knowledge.strikes[0].around_the_caster = true;
        assert!(s.attack_as(DEFENDING, 1.0).is_empty());
        s.knowledge.runes[0].direct_hit = true;
        assert_eq!(s.attack_as(DEFENDING, 1.0), [SHOT]);
    }

    #[test]
    fn only_in_trouble_or_near_the_end_does_a_rune_come_before_a_spell() {
        let cheap = Deed::UseOnCreature { from: CARRIED, item_id: 402, creature_id: ANA };
        for (health, mana, theirs, expected) in [
            (200, 100, 21, Deed::Say(Speech::Say("exori con".into()))),
            (200, 100, 20, SHOT),
            (150, 100, 100, SHOT),
            (200, 0, 100, cheap),
        ] {
            let mut s = duel(mana);
            s.world.stats.health = health;
            s.world.creatures.get_mut(&ANA).unwrap().health_percent = theirs;
            let runes = &mut s.defs.strike.as_mut().unwrap().runes;
            runes.push(Rune { name: "cheap rune".into(), ..runes[0].clone() });
            runes[0].kind = RuneKind::Spare;
            let spells = &mut s.knowledge.runes;
            spells.push(Spell { name: "cheap rune".into(), rune_id: 402, ..spells[0].clone() });
            s.world.inventory[Slot::RightHand] = Some(Item::new(402));
            assert_eq!(s.attack_as(DEFENDING, 1.0), [expected]);
        }
    }

    #[test]
    fn answering_still_needs_a_clear_shot_and_a_round_to_spare_for_a_rune() {
        let mut s = duel(100);
        s.world.creatures.get_mut(&ANA).unwrap().pos.x = 108;
        assert!(s.attack_as(DEFENDING, 1.0).is_empty());
        s.world.creatures.get_mut(&ANA).unwrap().pos.x = 102;
        let between = Position::new(101, 100, 7);
        let tile = s.world.tiles.remove(&between).unwrap();
        assert!(s.attack_as(DEFENDING, 1.0).is_empty());
        s.world.tiles.insert(between, tile);
        s.world.stats.mana = 0;
        s.world.stats.health = 139;
        assert!(s.attack_as(DEFENDING, 1.0).is_empty());
        s.world.stats.health = 200;
        s.appears(RAT, "Rat", 100, 101);
        let beast = Beast { worst_hit: 200, ..*s.knowledge.beast("Rat").unwrap() };
        s.knowledge.add_beast("Rat", beast);
        s.reflexes.struck_by(RAT, 1.0);
        assert!(s.attack_as(DEFENDING, 1.0).is_empty());
        s.reflexes.attackers.remove(&RAT);
        assert_eq!(s.attack_as(DEFENDING, 1.0), [SHOT]);
    }

    #[test]
    fn a_duel_does_not_take_the_turn_for_a_potion() {
        use crate::world::tests::{MANA_POTION, POTION};
        for (health, parched, item_id) in [(90, false, POTION), (200, true, MANA_POTION)] {
            let mut s = duel(0);
            s.defs.heal.as_mut().unwrap().mana_potions.push("mana potion".into());
            let me = Me { parched, ..DEFENDING };
            s.health(health, 0, 1.0);
            assert!(s.attack_as(me, 1.0).is_empty());
            let drink = Deed::UseOnCreature { from: CARRIED, item_id, creature_id: ME };
            assert_eq!(s.heal(me, 1.0, 1.0), [(1.0, drink)]);
            s.health(200, 0, 1.1);
            assert!(s.attack_as(DEFENDING, 1.1).is_empty());
            // The drink came a moment late, as with people: up to 0.7 seconds.
            assert_eq!(s.attack_as(DEFENDING, 2.8), [SHOT]);
        }
    }

    #[test]
    fn runes_and_potions_wait_for_each_other_but_healing_spells_are_free() {
        let mut s = Setup::with_rune(100);
        assert_eq!(s.attack(1.0).len(), 1);
        s.health(90, 0, 1.1);
        assert!(s.heal(KNIGHT, 1.1, 1.99).is_empty());
        assert_eq!(s.heal(KNIGHT, 2.0, 2.0).len(), 1);
        let mut s = Setup::with_rune(100);
        s.health(90, 0, 0.9);
        assert_eq!(s.heal(KNIGHT, 1.0, 1.0).len(), 1);
        s.health(200, 0, 1.1);
        assert!(s.attack(1.9).is_empty());
        assert_eq!(s.attack(3.0).len(), 1);
        s.knowledge.healing.push(spell("exura", 8, 20, "knight"));
        s.health(90, 50, 3.1);
        assert!(matches!(s.heal(KNIGHT, 3.1, 3.1).as_slice(), [(_, Deed::Say(_))]));
    }

    #[test]
    fn three_casts_without_a_scratch_and_it_tries_another_spell_on_that_kind_of_monster() {
        let mut s = Setup::casting("exori mort");
        s.casts("exori mort", 1.0);
        s.casts("exori mort", 5.0);
        s.casts("exori mort", 9.0);
        s.appears(BEAR, "Bear", 101, 101);
        s.reflexes.target = Some(BEAR);
        s.casts("exori mort", 13.0);
        s.appears(RAT + 2, "RAT", 100, 101);
        s.reflexes.target = Some(RAT + 2);
        s.casts("exori vis", 17.0);
        s.knowledge.strikes.remove(0);
        assert_eq!(s.says(21.0), None);
        s.casts("exori mort", 3700.0);
    }

    #[test]
    fn one_wound_from_the_spell_starts_the_count_anew() {
        let mut s = Setup::casting("exori mort");
        s.casts("exori mort", 1.0);
        s.casts("exori mort", 5.0);
        assert_eq!(s.says(9.0).as_deref(), Some("exori mort"));
        s.server_says(Report::CreatureHealth { id: RAT, percent: 99 }, 9.2);
        s.server_says(Report::CreatureHealth { id: RAT, percent: 100 }, 9.3);
        s.reflexes.on_events(&[Event::TargetLost, Event::CreatureGone { id: RAT }], s.world.rules, 9.3);
        s.health(200, 60, 9.4);
        s.appears(RAT + 2, "Rat", 101, 101);
        s.reflexes.target = Some(RAT + 2);
        s.casts("exori mort", 13.0);
        // Too late to be the spell.
        s.server_says(Report::CreatureHealth { id: RAT + 2, percent: 90 }, 15.0);
        s.casts("exori mort", 17.0);
        s.casts("exori mort", 21.0);
        s.casts("exori vis", 25.0);
    }

    #[test]
    fn a_spell_that_never_left_teaches_nothing() {
        let mut s = Setup::casting("exori mort");
        s.casts("exori mort", 1.0);
        s.casts("exori mort", 5.0);
        s.casts("exori mort", 9.0);
        s.text(Notice::Small, "You are exhausted.", 9.2);
        assert_eq!(s.says(13.0).as_deref(), Some("exori mort"));
        // No mana spent, even though no refusal came either.
        s.casts("exori mort", 17.0);
        s.reflexes.on_events(&[Event::TargetLost], s.world.rules, 17.1);
        s.reflexes.target = Some(RAT);
        s.casts("exori mort", 21.0);
        s.casts("exori vis", 25.0);
    }

    #[test]
    fn a_wound_that_might_be_from_burning_or_somebody_else_takes_one_miss_back() {
        for burning in [true, false] {
            let mut s = Setup::casting("exori mort");
            s.casts("exori mort", 1.0);
            s.casts("exori mort", 5.0);
            if burning {
                s.knowledge.strikes[1].words = "utori vis".into();
                s.casts("utori vis", 9.0);
                s.knowledge.strikes[1].words = "exori mort".into();
            } else {
                s.appears(ME + 1, "Somebody", 102, 100);
            }
            s.casts("exori mort", 13.0);
            s.server_says(Report::CreatureHealth { id: RAT, percent: 99 }, 13.2);
            s.casts("exori mort", 17.0);
            s.casts("exori mort", 21.0);
            s.casts("exori vis", 25.0);
        }
    }

    #[test]
    fn a_stray_now_and_then_among_casts_that_go_with_a_wound_does_not_add_up() {
        let mut s = Setup::casting("exori mort");
        s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        for round in 0..12 {
            let now = 1.0 + 4.0 * f64::from(round);
            s.casts("exori mort", now);
            let foe = s.world.creatures.get(&RAT).unwrap();
            s.reflexes.dull.strikes(&s.world, foe, 3, true, now);
            // Three in four go with a wound, from the rod or from the spell.
            if round % 4 != 0 {
                let percent = 99 - round;
                s.server_says(Report::CreatureHealth { id: RAT, percent }, now + 0.2);
            }
        }
        s.casts("exori mort", 60.0);
    }

    #[test]
    fn only_a_cast_that_went_through_can_explain_a_wound_in_place_of_the_rod() {
        for paid in [true, false] {
            let mut s = Setup::casting("utori flam");
            s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
            for tenth in 0..=170 {
                let foe = s.world.creatures.get(&RAT).unwrap();
                s.reflexes.dull.strikes(&s.world, foe, 3, true, f64::from(tenth) / 10.0);
            }
            assert!(s.reflexes.in_vain(&s.world, RAT, 17.0));
            assert_eq!(s.says(17.0).as_deref(), Some("utori flam"));
            s.server_says(Report::CreatureHealth { id: RAT, percent: 99 }, 17.1);
            if paid {
                s.health(200, 80, 17.2);
            }
            s.reflexes.on_events(&[], s.world.rules, 18.5);
            assert_eq!(s.reflexes.in_vain(&s.world, RAT, 18.5), paid);
        }
    }

    #[test]
    fn burning_leaves_only_the_quiet_turns_to_judge_a_rod_by() {
        for good in [false, true] {
            let mut s = Setup::casting("utori flam");
            s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
            for tenth in 0..=440 {
                let now = f64::from(tenth) / 10.0;
                if tenth % 100 == 0 {
                    s.casts("utori flam", now);
                }
                // Burning every four seconds. A good rod also wounds it every two.
                if tenth % 40 == 10 || (good && tenth % 20 == 10) {
                    let percent = 99 - (tenth / 10) as u8;
                    s.server_says(Report::CreatureHealth { id: RAT, percent }, now);
                }
                let foe = s.world.creatures.get(&RAT).unwrap();
                s.reflexes.dull.strikes(&s.world, foe, 3, true, now);
            }
            assert_eq!(s.reflexes.in_vain(&s.world, RAT, 44.0), !good);
        }
    }

    fn knight_spell(words: &str, level: u32, mana: u32) -> Spell {
        Spell {
            words: words.into(),
            group: "attack".into(),
            damage: "physical".into(),
            level,
            mana,
            vocations: vec!["knight".into()],
            aggressive: true,
            cooldown_ms: 4000,
            group_cooldown_ms: 2000,
            ..Spell::default()
        }
    }

    #[test]
    fn says_attack_spells_with_mana_to_spare_and_none_that_could_hit_a_bystander() {
        let mut s = Setup::with_a_temple();
        s.knowledge.strikes = vec![
            Spell { at_the_target: true, range: 1, ..knight_spell("exori ico", 16, 30) },
            Spell { around_the_caster: true, ..knight_spell("exori", 35, 115) },
        ];
        let here = s.world.pos.unwrap();
        s.health(200, 0, 0.0);
        (s.world.stats.level, s.world.stats.max_mana, s.world.stats.mana) = (40, 400, 400);
        s.appears(RAT, "Rat", here.x + 1, here.y);
        assert_eq!(s.says(1.0), None, "it is not fighting anybody");
        s.reflexes.target = Some(RAT);
        assert_eq!(s.says(1.0).as_deref(), Some("exori ico"), "one monster: the one that strikes one");
        assert_eq!(s.says(1.5), None, "not in one breath");
        s.appears(RAT + 1, "Rat", here.x + 1, here.y + 1);
        assert_eq!(s.says(10.0).as_deref(), Some("exori"), "among two of them");
        s.appears(ME + 1, "Somebody", here.x + 5, here.y);
        assert_eq!(s.world.creatures.get(&(ME + 1)).map(|c| c.kind), Some(CreatureKind::Player));
        assert_eq!(s.says(20.0).as_deref(), Some("exori ico"), "somebody is near");
        s.world.stats.mana = 220;
        assert_eq!(s.says(30.0), None, "the rest is for healing");
        s.world.stats.mana = 400;
        s.reflexes.on_message(Notice::Small, "You are exhausted.", s.world.rules, 30.5);
        assert_eq!(s.says(40.0).as_deref(), Some("exori ico"));
        s.world.stats.health = 90;
        assert_eq!(s.says(50.0), None, "healing comes first");
    }

    fn knight_among(monsters: usize) -> Setup {
        let mut s = Setup::with_a_temple();
        s.health(200, 335, 0.0);
        (s.world.stats.level, s.world.stats.max_mana) = (57, 335);
        s.knowledge.healing = vec![spell("exura infir ico", 1, 10, "knight"), spell("exura ico", 8, 40, "knight")];
        s.knowledge.strikes = vec![
            Spell { at_the_target: true, range: 5, ..knight_spell("exori hur", 15, 40) },
            Spell { around_the_caster: true, ..knight_spell("exori", 35, 115) },
        ];
        let ghoul =
            Beast { health: 100, worst_hit: 5, hardest: 5, damage_per_second: 8.0, experience: 85, drops: true };
        s.knowledge.add_beast("Ghoul", ghoul);
        for (i, p) in ring(s.world.pos.unwrap()).take(monsters).enumerate() {
            let id = RAT + i as u32;
            s.appears(id, "Ghoul", p.x, p.y);
            s.server_says(Report::CreatureSquare { id, mark: Square::Attacking }, 1.0);
        }
        s.reflexes.target = Some(RAT);
        s
    }

    #[test]
    fn it_takes_a_moment_to_notice_the_crowd_before_its_first_spell() {
        use crate::brain::{tests::brain_with, Shared};
        use std::rc::Rc;

        let mut s = knight_among(4);
        s.world.inventory[Slot::RightHand] = Some(Item::new(CLUB));
        let shared = Shared { knowledge: Rc::new(s.knowledge), vocation: "knight".into(), ..Shared::default() };
        let mut brain = brain_with("[plan.main]\nsteps = [{ wait = 100 }]\n", shared);
        Rc::make_mut(&mut brain.behavior).reflexes = s.defs;
        // Already fighting one of them when the others step up.
        brain.reflexes.target = Some(RAT);
        brain.on_events(&s.world, &[Event::AttackedBy { id: RAT }], 2.0);
        for tick in 0..50 {
            let mut out = Vec::new();
            brain.tick(&s.world, 2.0 + f64::from(tick) / 10.0, &mut out);
            for deed in out {
                if let Deed::Say(words) = deed {
                    assert!(tick >= 2);
                    assert_eq!(words.text(), "exori");
                    return;
                }
            }
        }
        panic!("it never struck");
    }

    #[test]
    fn among_four_it_strikes_all_around_again_as_soon_as_it_can() {
        let mut s = knight_among(4);
        s.knowledge.strikes.push(Spell { at_the_target: true, ..knight_spell("utori kor", 50, 30) });
        (s.world.stats.mana, s.world.stats.max_mana) = (295, 295);
        assert_eq!(s.says(1.0).as_deref(), Some("exori"));
        s.world.stats.mana -= 115;
        s.reflexes.next_strike = 3.0;
        assert_eq!(s.says(3.0), None, "180 pays for a single hit and the usual reserve but leaves only 150");
        assert_eq!(s.says(5.0).as_deref(), Some("exori"));
    }

    #[test]
    fn at_full_health_it_strikes_even_if_their_worst_blows_together_would_kill_it() {
        let mut s = knight_among(7);
        s.world.stats.health = 920;
        s.world.stats.max_health = 920;
        let guard =
            Beast { health: 245, worst_hit: 140, hardest: 140, damage_per_second: 50.0, experience: 170, drops: true };
        s.knowledge.add_beast("Dwarf Guard", guard);
        for id in RAT..RAT + 7 {
            s.world.creatures.get_mut(&id).unwrap().name = "Dwarf Guard".into();
        }
        assert!(!s.reflexes.stands_a_round(&s.defs, &s.world, &s.knowledge, 1.0));
        assert_eq!(s.says(1.0).as_deref(), Some("exori"));
    }

    #[test]
    fn boxed_in_without_mana_for_the_crowd_it_still_strikes_the_blocker() {
        let mut s = knight_among(8);
        s.knowledge.strikes.push(Spell { at_the_target: true, ..knight_spell("exori ico", 16, 30) });
        s.world.stats.mana = 40;
        assert_eq!(s.says(1.0).as_deref(), Some("exori ico"));
        let mut s = knight_among(8);
        s.world.stats.mana = 125;
        assert_eq!(s.says(1.0).as_deref(), Some("exori"), "one small heal is left");
    }

    #[test]
    fn eight_ghouls_are_a_crowd_for_a_knight_with_more_health_than_all_of_them() {
        let mut s = knight_among(8);
        (s.world.stats.health, s.world.stats.max_health, s.world.stats.mana) = (920, 920, 155);
        let ghoul =
            Beast { health: 100, worst_hit: 70, hardest: 70, damage_per_second: 18.0, experience: 85, drops: true };
        s.knowledge.add_beast("Ghoul", ghoul);
        // With one free tile beside it: not boxed in.
        s.world.creatures.remove(&(RAT + 7));
        assert_eq!(s.says(1.0).as_deref(), Some("exori"));
    }

    #[test]
    fn ghosts_do_not_make_up_the_numbers_or_keep_it_from_striking_a_ghoul() {
        let mut s = knight_among(4);
        for (id, name) in [(RAT + 2, "Ghost"), (RAT + 3, "Pirate Ghost")] {
            s.world.creatures.get_mut(&id).unwrap().name = name.into();
            s.knowledge.elements.insert(name.to_lowercase(), HashMap::from([("physical".into(), 100)]));
        }
        s.world.stats.mana = 155;
        assert_eq!(s.says(1.0), None);
        s.world.stats.max_mana = 220;
        assert_eq!(s.says(1.1).as_deref(), Some("exori hur"));
    }

    #[test]
    fn it_does_not_save_for_a_spell_that_has_done_nothing_three_times() {
        let mut s = knight_among(4);
        for now in [1.0, 6.0, 11.0] {
            assert_eq!(s.says(now).as_deref(), Some("exori"));
            s.reflexes.on_events(&[Event::ManaSpent { amount: 115 }], s.world.rules, now);
        }
        s.world.stats.max_mana = 220;
        s.world.stats.mana = 155;
        assert_eq!(s.says(16.0).as_deref(), Some("exori hur"));
    }

    #[test]
    fn three_rats_are_no_reason_to_spend_the_reserve() {
        let mut s = knight_among(3);
        let rat = Beast { health: 20, worst_hit: 5, hardest: 5, damage_per_second: 2.0, experience: 5, drops: true };
        s.knowledge.add_beast("Rat", rat);
        for id in RAT..RAT + 3 {
            s.world.creatures.get_mut(&id).unwrap().name = "Rat".into();
        }
        s.world.stats.mana = 155;
        assert_eq!(s.says(1.0), None);
    }

    #[test]
    fn even_boxed_in_it_saves_for_the_next_strike_all_around_and_a_heal() {
        let mut s = knight_among(8);
        s.knowledge.healing.push(Spell { cooldown_ms: 120_000, ..spell("exura gran ico", 57, 200, "knight") });
        s.reflexes.ready_at.insert("exori".into(), 5.0);
        s.world.stats.mana = 194;
        assert_eq!(s.says(1.0), None);
        s.world.stats.mana = 195;
        assert_eq!(s.says(1.1).as_deref(), Some("exori hur"));
    }

    #[test]
    fn hurt_it_can_spend_the_last_of_its_mana_only_with_a_potion_at_hand() {
        let mut s = knight_among(4);
        (s.world.stats.health, s.world.stats.mana) = (90, 115);
        assert!(s.attack_as(Me { carried: &[], ..KNIGHT }, 1.0).is_empty());
        s.reflexes.next_potion = 2.0;
        assert_eq!(s.says(1.5), None);
        s.reflexes.refused.insert("health potion".into(), 2.5);
        assert_eq!(s.says(2.0), None);
        assert_eq!(s.says(2.5).as_deref(), Some("exori"));
        s.world.stats.mana = 0;
        assert!(matches!(s.heal(KNIGHT, 2.6, 2.6).as_slice(), [(_, Deed::UseOnCreature { .. })]));
    }

    #[test]
    fn among_many_it_drinks_before_saying_a_small_heal() {
        for left in [10, 30, 39] {
            let mut s = knight_among(4);
            (s.world.stats.health, s.world.stats.mana) = (90, 115 + left);
            assert_eq!(s.says(1.0).as_deref(), Some("exori"));
            s.world.stats.mana -= 115;
            let drink = Deed::UseOnCreature { from: CARRIED, item_id: crate::world::tests::POTION, creature_id: ME };
            assert_eq!(s.heal(KNIGHT, 1.1, 1.1), [(1.1, drink)]);
        }
    }

    #[test]
    fn it_keeps_the_small_heal_without_a_crowd_a_bottle_or_a_strike_all_around() {
        for (count, carried, knows) in [(2, KNIGHT.carried, true), (4, &[][..], true), (4, KNIGHT.carried, false)] {
            let mut s = knight_among(count);
            if !knows {
                s.knowledge.strikes.retain(|s| !s.strikes_around());
            }
            (s.world.stats.health, s.world.stats.mana) = (90, 30);
            let me = Me { carried, ..KNIGHT };
            assert_eq!(s.heal(me, 1.0, 1.0), [(1.0, Deed::Say(Speech::Say("exura infir ico".into())))]);
        }
    }

    #[test]
    fn without_a_potion_it_needs_one_heal_left_and_time_to_live_through_a_round() {
        let mut s = knight_among(4);
        let me = Me { carried: &[], ..KNIGHT };
        (s.world.stats.health, s.world.stats.mana) = (90, 154);
        assert!(s.attack_as(me, 1.0).is_empty());
        s.world.stats.mana = 155;
        s.world.stats.health = 20;
        assert_eq!(s.says(1.1), None, "four blows of five could kill it even with a potion");
        s.world.stats.health = 90;
        assert_eq!(s.attack_as(me, 1.2), [Deed::Say(Speech::Say("exori".into()))]);
    }

    #[test]
    fn it_spends_the_reserve_only_among_three_or_more_and_alone() {
        let mut s = knight_among(2);
        s.world.stats.mana = 155;
        assert_eq!(s.says(1.0), None);
        s.world.stats.health = 90;
        assert_eq!(s.says(1.1), None);
        let mut s = knight_among(4);
        s.appears(ME + 1, "Somebody", 105, 100);
        assert_eq!(s.says(1.0).as_deref(), Some("exori hur"));
        s.world.stats.health = 90;
        assert_eq!(s.says(6.0), None);
        let mut s = knight_among(3);
        s.world.stats.mana = 155;
        assert_eq!(s.says(1.0).as_deref(), Some("exori"));
    }

    #[test]
    fn boxed_in_on_the_run_it_strikes_all_around_between_heals() {
        let mut s = knight_among(8);
        s.reflexes.target = None;
        s.world.stats.health = 50;
        assert!(matches!(s.urge(KNIGHT, 1.0), Some(Urge::Flee { .. })));
        s.act(1.0);
        assert_eq!(s.reflexes.cutting, Some(RAT));
        assert_eq!(s.reflexes.target(), Some(RAT));
        assert_eq!(s.heal(KNIGHT, 1.1, 1.1).len(), 1);
        s.world.stats.mana -= 40;
        assert!(!s.reflexes.remedy_pending(2.2));
        assert!(matches!(s.heal(KNIGHT, 2.2, 2.2)[..], [(_, Deed::UseOnCreature { .. })]), "a drink meanwhile");
        s.text(Notice::Status, "You healed yourself for 1 hitpoint.", 2.25);
        assert_eq!(s.says(2.3).as_deref(), Some("exori"));
        s.world.stats.mana -= 115;
        assert_eq!(s.heal(KNIGHT, 2.9, 2.9).len(), 1);
    }

    #[test]
    fn penned_in_it_keeps_just_enough_mana_for_one_heal() {
        let mut s = Setup::casting("exori mort");
        s.knowledge.healing = vec![spell("exura", 1, 13, "knight"), spell("exura ico", 8, 40, "knight")];
        s.casts("exori mort", 1.0);
        s.casts("exori mort", 5.0);
        s.casts("exori mort", 9.0);
        s.health(200, 33, 13.0);
        assert_eq!(s.says(13.0), None, "with room to walk it keeps half");
        for (i, p) in ring(s.world.pos.unwrap()).enumerate() {
            if s.world.standable(p) {
                s.appears(BEAR + i as u32, "Bear", p.x, p.y);
            }
        }
        s.health(200, 32, 14.0);
        assert_eq!(s.says(14.0), None, "a strike costs 20 and a heal 13");
        s.health(200, 33, 15.0);
        assert_eq!(s.says(15.0).as_deref(), Some("exori vis"), "the other spell did nothing");
    }

    #[test]
    fn clearing_the_way_it_spends_its_reserve_only_on_the_blocker() {
        let mut s = Setup::casting("exori mort");
        s.knowledge.healing = vec![spell("exura", 1, 13, "knight")];
        s.health(200, 33, 0.0);
        s.appears(BEAR, "Bear", 101, 101);
        s.reflexes.clears(Some(BEAR), &s.defs, &mut s.mover, 1.0, &mut Vec::new());
        assert_eq!(s.says(1.0), None, "it is fighting the rat");
        s.reflexes.clears(Some(RAT), &s.defs, &mut s.mover, 2.0, &mut Vec::new());
        assert_eq!(s.says(2.0).as_deref(), Some("exori mort"));
    }

    #[test]
    fn when_running_gets_it_nowhere_it_spends_its_reserve_even_with_a_free_tile() {
        let mut s = Setup::casting("exori mort");
        s.knowledge.healing = vec![spell("exura", 1, 13, "knight")];
        s.reflexes.aside_again_at = f64::INFINITY;
        s.health(50, 33, 0.0);
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        for second in 1..=5 {
            s.act(f64::from(second));
        }
        assert_eq!(s.reflexes.target(), Some(RAT));
        assert_eq!(s.says(5.0), None, "healing still comes first");
        s.health(200, 33, 5.1);
        assert_eq!(s.says(5.1).as_deref(), Some("exori mort"));
    }

    #[test]
    fn cornered_it_fights_its_way_out() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        let here = s.world.pos.unwrap();
        s.health(50, 0, 0.0);
        let ring: Vec<Position> =
            (0..9).filter(|i| *i != 4).filter_map(|i| here.offset(i % 3 - 1, i / 3 - 1)).collect();
        let free: Vec<Position> = ring.into_iter().filter(|p| s.world.standable(*p)).collect();
        for (i, p) in free.iter().enumerate().skip(1) {
            s.appears(RAT + i as u32, "Rat", p.x, p.y);
        }
        s.server_says(Report::CreatureSquare { id: RAT + 2, mark: Square::Attacking }, 1.0);
        s.server_says(Report::CreatureHealth { id: RAT + 1, percent: 40 }, 1.0);
        assert_eq!(s.urge(KNIGHT, 1.0), Some(Urge::Flee { to: temple }));
        assert_eq!(s.act(1.1).0.as_deref(), Some("fleeing to the temple: health 25%"), "there is a gap");
        s.appears(RAT, "Rat", free[0].x, free[0].y);
        assert_eq!(s.urge(KNIGHT, 1.5), Some(Urge::Flee { to: temple }));
        assert_eq!(s.act(1.6).0.as_deref(), Some("cornered, fighting back: Rat"));
        assert_eq!(s.reflexes.target(), Some(RAT + 1), "the weakest of them");
    }

    #[test]
    fn cornered_without_mana_it_tries_another_one_when_it_gets_nowhere() {
        let mut s = Setup::with_a_temple();
        let here = s.world.pos.unwrap();
        s.reflexes.aside_again_at = f64::INFINITY;
        s.world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        // Too little mana to learn anything about the rod.
        s.health(50, 5, 0.0);
        let ring = (0..9).filter(|i| *i != 4).filter_map(|i| here.offset(i % 3 - 1, i / 3 - 1));
        let free: Vec<Position> = ring.filter(|p| s.world.standable(*p)).collect();
        for (i, p) in free.iter().enumerate() {
            s.appears(RAT + i as u32, "Rat", p.x, p.y);
        }
        let mut at: Vec<(u32, f64)> = Vec::new();
        for tenth in 10..=1800 {
            let now = f64::from(tenth) / 10.0;
            s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, now);
            s.act(now);
            if let Some(id) = s.reflexes.target().filter(|id| at.last().is_none_or(|(last, _)| last != id)) {
                at.push((id, now));
            }
        }
        let first: std::collections::HashSet<u32> = at.iter().take(free.len()).map(|(id, _)| *id).collect();
        assert_eq!(first.len(), free.len(), "everybody has a turn before anybody has a second: {at:?}");
        assert!(at.windows(2).all(|two| two[1].1 - two[0].1 > 15.0), "and a fair one: {at:?}");
        assert!(at.len() > free.len(), "then it starts over: {at:?}");
        assert!(s.reflexes.all_in_vain(&s.world, 180.0).is_empty(), "nothing is wrong with the rod");
    }

    #[test]
    fn with_bare_hands_or_no_way_there_it_gets_nowhere_either() {
        let mut s = Setup::with_a_temple();
        s.appears(RAT, "Rat", 101, 100);
        let turn = |s: &mut Setup, at_it: bool, from: u32, to: u32| {
            for tenth in from * 10..to * 10 {
                let foe = s.world.creatures.get(&RAT).unwrap();
                s.reflexes.dull.strikes(&s.world, foe, 1, at_it, f64::from(tenth) / 10.0);
            }
            s.reflexes.turn(&s.world, RAT, f64::from(to)).expect("it may well hurt it").1
        };
        assert_eq!(turn(&mut s, true, 0, 39), 0, "a fist misses, too");
        let bare = turn(&mut s, true, 39, 42);
        assert!(bare > 0);
        // Another weapon is another beginning.
        s.world.inventory[Slot::LeftHand] = Some(Item::new(CLUB));
        assert_eq!(s.reflexes.turn(&s.world, RAT, 42.0), Some((false, 0)), "at once");
        assert_eq!(turn(&mut s, false, 42, 80), 0);
        assert!(turn(&mut s, false, 80, 84) > bare, "it does not get there");
        s.reflexes.target = Some(RAT);
        let hurt = |s: &mut Setup, percent: u8, now: f64| {
            s.server_says(Report::CreatureHealth { id: RAT, percent }, now);
            s.reflexes.turn(&s.world, RAT, now).unwrap().1
        };
        assert!(hurt(&mut s, 90, 84.0) > 0, "that was somebody else: it could not reach it");
        turn(&mut s, true, 84, 85);
        s.reflexes.target = None;
        assert!(hurt(&mut s, 80, 85.0) > 0, "it is at another one by now");
        s.reflexes.target = Some(RAT);
        assert_eq!(hurt(&mut s, 70, 85.0), 0, "a wound at last");
    }

    fn running_from_a_rat(worst_hit: u32) -> Setup {
        let mut s = Setup { knowledge: crate::knowledge::tests::knowledge(&[".....T::"]), ..Setup::new() };
        let rat =
            Beast { health: 20, worst_hit, hardest: worst_hit, damage_per_second: 2.0, experience: 5, drops: true };
        s.knowledge.add_beast("Rat", rat);
        s.health(50, 0, 0.0);
        s.appears(RAT, "Rat", 99, 100);
        s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        s
    }

    #[test]
    fn before_crossing_fire_it_looks_for_a_dry_way_to_safety_beyond_sight() {
        use crate::knowledge::tests::knowledge;
        use ot_game::Direction;
        let runs = |end: &str| {
            let mut s = running_from_a_rat(8);
            let rows = [".....T::", ".", ".", ".", ".", ".", ".", ".", ".", end];
            s.knowledge = knowledge(&rows);
            s.mover = Mover::new(std::rc::Rc::new(knowledge(&rows)));
            let fire = Position::new(101, 100, 7);
            let thing = ot_game::Thing::Item(Item { id: crate::world::tests::FIRE, subtype: None });
            s.server_says(Report::TileAdd { pos: fire, stack_pos: 1, thing }, 1.0);
            s.act(1.0);
            let mut out = Vec::new();
            s.mover.tick(&s.world, 1.0, &mut s.rng, &mut out);
            s.act(2.0);
            (out, s.mover.goal())
        };
        assert_eq!(runs(":L"), (vec![Deed::Walk(Direction::South)], Some(Position::new(100, 109, 7))));
        assert_eq!(runs(".."), (vec![Deed::Walk(Direction::East)], Some(Position::new(105, 100, 7))));
    }

    #[test]
    fn it_stops_on_the_way_to_a_temple_that_will_no_longer_let_it_in() {
        let mut s = running_from_a_rat(8);
        s.world.tiles.retain(|p, _| p.y == 100 && (99..=102).contains(&p.x));
        let temple = s.knowledge.home(s.world.pos.unwrap()).unwrap();
        s.act(1.0);
        assert_eq!(s.mover.goal(), Some(temple));
        s.world.conditions = ot_game::Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
        s.act(1.1);
        assert_eq!(s.mover.goal(), None, "no other way out");
        s.world.conditions = ot_game::Conditions::NONE;
        s.act(2.0);
        assert_eq!(s.mover.goal(), Some(temple));
    }

    #[test]
    fn pressed_in_a_dead_end_it_fights_sooner() {
        for (hit, wait) in [(30, 15), (8, 40)] {
            let mut s = running_from_a_rat(hit);
            // One free tile, and nowhere to go from there.
            s.world.tiles.retain(|p, _| p.y == 100 && (99..=101).contains(&p.x));
            for tenth in 0..=wait {
                let now = 1.0 + f64::from(tenth) / 10.0;
                let (_, out) = s.act(now);
                assert_eq!(s.reflexes.pressed, hit == 30);
                assert_eq!(out.contains(&Deed::Attack(RAT)), tenth == wait, "hit {hit} at {now}");
                assert_eq!(s.reflexes.gets_nowhere(now), tenth == wait);
            }
        }
    }

    #[test]
    fn pressed_it_tries_another_way_as_soon_as_the_slow_step_is_refused() {
        let mut s = running_from_a_rat(30);
        s.act(1.0);
        s.mover.tick(&s.world, 1.0, &mut s.rng, &mut Vec::new());
        for now in [2.0, 2.5] {
            s.act(now);
            assert!(s.reflexes.aside.is_none());
        }
        s.mover.on_event(&Event::WalkRefused, 2.6, &mut s.rng);
        s.act(2.6);
        assert!(s.reflexes.aside.is_some());
    }

    #[test]
    fn pressed_it_waits_for_a_slow_first_step_and_keeps_running() {
        let mut s = running_from_a_rat(30);
        s.reflexes.aside_again_at = f64::INFINITY;
        s.act(1.0);
        let mut out = Vec::new();
        s.mover.tick(&s.world, 1.0, &mut s.rng, &mut out);
        for now in [2.0, 2.5, 2.7] {
            assert!(s.act(now).0.unwrap().starts_with("fleeing"));
        }
        for now in [2.8, 3.8, 4.8, 5.8] {
            let [Deed::Walk(dir)] = out.as_slice() else { panic!("{out:?}") };
            s.world.pos = s.world.pos.unwrap().step(*dir);
            assert!(s.act(now).0.unwrap().starts_with("fleeing"));
            assert!(!s.reflexes.gets_nowhere(now));
            out.clear();
            s.mover.tick(&s.world, now, &mut s.rng, &mut out);
        }
    }

    #[test]
    fn held_up_on_the_run_it_fights_although_a_tile_is_free() {
        let mut s = Setup::with_a_temple();
        s.reflexes.aside_again_at = f64::INFINITY;
        let here = s.world.pos.unwrap();
        s.health(50, 0, 0.0);
        let ring = (0..9).filter(|i| *i != 4).filter_map(|i| here.offset(i % 3 - 1, i / 3 - 1));
        let free: Vec<Position> = ring.filter(|p| s.world.standable(*p)).collect();
        for (i, p) in free.iter().enumerate().skip(1) {
            s.appears(RAT + i as u32, "Rat", p.x, p.y);
        }
        s.server_says(Report::CreatureHealth { id: RAT + 1, percent: 40 }, 0.5);
        let doing = |s: &mut Setup, now: f64| {
            s.server_says(Report::CreatureSquare { id: RAT + 2, mark: Square::Attacking }, now);
            s.act(now).0.unwrap()
        };
        for tenth in 10..=49 {
            assert!(doing(&mut s, f64::from(tenth) / 10.0).starts_with("fleeing"), "it may still get away");
        }
        assert_eq!(doing(&mut s, 5.1), "cornered, fighting back: Rat");
        assert_eq!(s.reflexes.target(), Some(RAT + 1));
        // One down: perhaps the way is free now.
        s.server_says(Report::CreatureHealth { id: RAT + 1, percent: 0 }, 5.5);
        assert!(doing(&mut s, 5.6).starts_with("fleeing"));
        // The next one does not fall, but the others move about: now and then it runs again.
        let mut ran = Vec::new();
        for tenth in 57..=250 {
            let now = f64::from(tenth) / 10.0;
            if doing(&mut s, now).starts_with("fleeing") {
                ran.push(now);
            }
        }
        let between = |from: f64, to: f64| ran.iter().filter(|now| (from..to).contains(*now)).count();
        assert!(between(5.6, 9.5) > 35 && between(9.8, 17.4) == 0, "four seconds, then eight of fighting: {ran:?}");
        assert!((8..=22).contains(&between(17.4, 20.0)) && between(20.0, 25.0) == 0, "two more, and so on: {ran:?}");
    }

    #[test]
    fn held_up_with_nobody_beside_it_it_goes_for_the_one_that_shoots() {
        let mut s = Setup::with_a_temple();
        let here = s.world.pos.unwrap();
        s.appears(RAT, "Rat", here.x + 3, here.y);
        s.appears(RAT + 1, "Rat", here.x + 2, here.y);
        let shot = |s: &mut Setup| s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, 1.0);
        let stands_in_the_way = |s: &mut Setup, held_up: bool, me: Me, now: f64| {
            s.urge(me, now);
            s.reflexes.in_the_way(&s.world, &s.mover, here, held_up, now)
        };
        assert_eq!(stands_in_the_way(&mut s, true, KNIGHT, 0.5), None, "neither has done anything to it");
        shot(&mut s);
        assert_eq!(stands_in_the_way(&mut s, true, KNIGHT, 1.5), Some(RAT), "not the one that leaves it alone");
        assert_eq!(stands_in_the_way(&mut s, false, KNIGHT, 1.5), None, "it can still run");
        let harmless = Me { harmless: true, ..KNIGHT };
        assert_eq!(stands_in_the_way(&mut s, true, harmless, 1.5), None, "with an empty bow it stays away");
        s.appears(RAT + 2, "Rat", here.x + 1, here.y);
        assert_eq!(stands_in_the_way(&mut s, true, harmless, 1.5), None, "and there is a free tile to run to");
        assert_eq!(stands_in_the_way(&mut s, true, KNIGHT, 1.5), Some(RAT + 2), "one beside it comes first");
        s.world.creatures.remove(&(RAT + 2));
        assert_eq!(stands_in_the_way(&mut s, true, KNIGHT, 30.0), None, "that was long ago");
    }

    #[test]
    fn with_the_straight_way_closed_it_tries_another_direction_and_only_once() {
        let mut s = Setup::with_a_temple();
        s.health(50, 0, 0.0);
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        s.appears(RAT, "Rat", 101, 100);
        let spot = way_aside(&s.world, Position::new(100, 100, 7), |p| s.mover.may_step(p)).expect("somewhere to go");
        let (mut goals, mut fought) = (Vec::new(), Vec::new());
        for tenth in 10..=300 {
            let now = f64::from(tenth) / 10.0;
            s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, now);
            let doing = s.act(now).0.unwrap();
            if doing.starts_with("cornered") {
                fought.push(now);
            }
            let goal = s.mover.goal().filter(|_| doing.starts_with("fleeing") || doing.starts_with("keeping away"));
            if goals.last() != Some(&goal) {
                goals.push(goal);
            }
        }
        let asides = goals.iter().filter(|goal| **goal == Some(spot)).count();
        assert_eq!((asides, goals.contains(&Some(temple))), (1, true), "{goals:?}");
        // Four seconds, three the other way, and then eight of fighting, all of them.
        assert!((7.9..8.4).contains(&fought[0]), "{fought:?}");
        let first = fought.iter().filter(|now| **now < fought[0] + 8.5).count();
        assert!((78..=83).contains(&first), "{first}: {fought:?}");
    }

    #[test]
    fn it_runs_to_the_nearest_safe_place_in_sight_before_the_temple() {
        let mut s = Setup::with_a_temple();
        // A depot here and one there.
        let row = "................:::::";
        let rows = [row, "................::T::", row, ".....:...............", ":...................."];
        s.knowledge = crate::knowledge::tests::knowledge(&rows);
        let (here, depot) = (Position::new(100, 100, 7), Position::new(105, 103, 7));
        let temple = s.knowledge.home(here).expect("a temple");
        s.appears(RAT, "Rat", 100, 101);
        s.health(50, 0, 1.0);
        let runs_to = |s: &mut Setup, from: f64| {
            for tenth in 0..15 {
                let now = from + f64::from(tenth) / 10.0;
                s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, now);
                assert_eq!(s.urge(KNIGHT, now), Some(Urge::Flee { to: temple }));
                s.act(now);
            }
            s.mover.goal()
        };
        s.world.pos = Some(Position::new(103, 101, 7));
        assert_eq!(runs_to(&mut s, 1.0), Some(depot));
        let all = |_: Position| true;
        // The way there leads past the other one: it keeps to the one it has chosen.
        let (past, other) = (Position::new(101, 102, 7), Position::new(100, 104, 7));
        assert_eq!(refuge_in_sight(&s.world, past, |p| s.knowledge.is_safe(p), all, all), Some(other));
        s.world.pos = Some(past);
        assert_eq!(runs_to(&mut s, 2.5), Some(depot));
        // There is no way after all: the temple then, and not back again at once.
        s.mover.fail_for_tests(crate::mover::WalkFailure::NoWay);
        assert_eq!(runs_to(&mut s, 4.0), Some(temple));
        s.reflexes.refuge_again_at = 0.0;
        s.reflexes.held_up = None;
        assert!(runs_to(&mut s, 5.5).is_some_and(|goal| goal == other));
        // It does not let anybody in who has just fought with a player.
        s.world.conditions = ot_game::Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
        let away = runs_to(&mut s, 7.0).expect("a way away from the rat");
        assert!(!s.knowledge.is_safe(away) && away.distance(s.world.creatures[&RAT].pos) > 1);
        s.world.conditions = ot_game::Conditions::NONE;
        let safe = |p: Position| p == depot;
        assert_eq!(refuge_in_sight(&s.world, here, safe, all, all), Some(depot));
        assert_eq!(refuge_in_sight(&s.world, here, |_| false, all, all), None);
        assert_eq!(refuge_in_sight(&s.world, here, safe, all, |p| p.y <= 100), None, "there is no way");
        // One as near on either side of it: the rat is south.
        let (north, south) = (Position::new(98, 98, 7), Position::new(98, 102, 7));
        assert_eq!(refuge_in_sight(&s.world, here, |p| p == north || p == south, all, all), Some(north));
        s.appears(RAT + 1, "Rat", depot.x, depot.y);
        assert_eq!(refuge_in_sight(&s.world, here, safe, all, all), None, "somebody stands there");
    }

    #[test]
    fn it_does_not_stop_in_the_doorway_of_a_safe_place_when_there_is_room_behind_it() {
        let mut s = Setup::with_a_temple();
        let here = Position::new(100, 100, 7);
        s.world.pos = Some(here);
        let (door, room) = (Position::new(103, 100, 7), Position::new(105, 100, 7));
        let all = |_: Position| true;
        let roomy = |p: Position| p.x >= room.x;
        let house = |p: Position| p.y == 100 && p.x >= door.x;
        assert_eq!(refuge_in_sight(&s.world, here, house, roomy, all), Some(room));
        assert_eq!(refuge_in_sight(&s.world, here, |p| p == door, roomy, all), Some(door), "better than none");
        let early = Position::new(102, 100, 7);
        let far = |p: Position| p == early || p == room;
        assert_eq!(refuge_in_sight(&s.world, here, far, roomy, all), Some(early), "that is too far on");
    }

    #[test]
    fn a_new_flight_looks_for_a_safe_place_anew_and_another_failed_walk_says_nothing_of_it() {
        let mut s = Setup::with_a_temple();
        let rows = [
            "................:::::",
            "................::T::",
            "................:::::",
            ".....:...............",
            ":....................",
        ];
        s.knowledge = crate::knowledge::tests::knowledge(&rows);
        let (east, west) = (Position::new(105, 103, 7), Position::new(100, 104, 7));
        s.appears(RAT, "Rat", 100, 101);
        s.health(50, 0, 1.0);
        let runs = |s: &mut Setup, from: f64| {
            for tenth in 0..15 {
                let now = from + f64::from(tenth) / 10.0;
                s.server_says(Report::CreatureSquare { id: RAT, mark: Square::Attacking }, now);
                s.urge(KNIGHT, now);
                s.act(now);
            }
            s.mover.goal()
        };
        s.world.pos = Some(Position::new(103, 101, 7));
        assert_eq!(runs(&mut s, 1.0), Some(east));
        // A walk to somewhere else fails: it still keeps to the one it has chosen.
        s.mover.go(Position::new(101, 101, 7), 0, 2.4);
        s.mover.fail_for_tests(crate::mover::WalkFailure::NoWay);
        assert_eq!(runs(&mut s, 2.5), Some(east));
        // Seconds later it has to run again, from somewhere else.
        s.world.pos = Some(Position::new(101, 102, 7));
        assert_eq!(runs(&mut s, 7.0), Some(west));
    }

    #[test]
    fn the_other_direction_leads_away_from_them_and_over_dry_ground_first() {
        let mut s = Setup::new();
        let here = Position::new(100, 100, 7);
        s.appears(RAT, "Rat", 101, 100);
        let row = |p: Position| p.y == 100;
        assert_eq!(way_aside(&s.world, here, |p| row(p) && p.x >= 96), Some(Position::new(96, 100, 7)));
        assert_eq!(way_aside(&s.world, here, |p| row(p) && p.x >= 98), None, "a dead end two steps long");
        assert_eq!(way_aside(&s.world, here, |p| row(p) && p.x != 98), None, "no way past what is closed");
        assert_eq!(way_aside(&s.world, here, |p| row(p) && p.x > 100), None, "not past the rat");
        // A fire on the long way west, and a shorter dry one north.
        let fire = Position::new(98, 100, 7);
        let thing = ot_game::Thing::Item(Item { id: crate::world::tests::FIRE, subtype: None });
        s.world.apply(Report::TileAdd { pos: fire, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        let north = |p: Position| p.x == 100 && (97..=100).contains(&p.y);
        assert_eq!(way_aside(&s.world, here, |p| row(p) || north(p)), Some(Position::new(100, 97, 7)));
        assert_eq!(way_aside(&s.world, here, row), Some(Position::new(95, 100, 7)), "through it, if need be");
        // From a player it runs like that too.
        let mut s = Setup::new();
        s.appears(0x1000_0010, "Ana", 101, 100);
        assert_eq!(way_aside(&s.world, here, row), Some(Position::new(95, 100, 7)));
    }

    #[test]
    fn on_a_hunt_it_is_up_to_it_stands_more_but_not_everything() {
        let mut s = Setup::with_a_temple();
        s.knowledge.add_beast(
            "Bear",
            Beast { health: 800, worst_hit: 180, hardest: 80, damage_per_second: 40.0, experience: 500, drops: true },
        );
        s.health(200, 0, 0.0);
        s.appears(BEAR, "Bear", 101, 100);
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 1.0);
        let bears = [("Bear".to_string(), 3)];
        let hunting = Me { hunts: &bears, ..KNIGHT };
        let flees = |urge: Option<Urge>| matches!(urge, Some(Urge::Flee { .. }));
        assert!(!flees(s.urge(hunting, 1.0)), "this is what it came for");
        let rats = [("Rat".to_string(), 3)];
        assert!(flees(s.urge(Me { hunts: &rats, ..KNIGHT }, 1.0)), "it did not come for bears");
        let mut s = Setup::with_a_temple();
        s.knowledge.add_beast(
            "Bear",
            Beast { health: 800, worst_hit: 180, hardest: 80, damage_per_second: 40.0, experience: 500, drops: true },
        );
        s.appears(BEAR, "Bear", 101, 100);
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 1.0);
        s.health(90, 0, 1.1);
        assert!(!flees(s.urge(hunting, 1.1)), "one more blow is not the end");
        assert!(s.reflexes.pressed, "two more would be: time to heal");
        s.health(185, 0, 1.1);
        s.urge(hunting, 1.1);
        assert!(!s.reflexes.pressed);
        s.health(90, 0, 1.1);
        assert!(flees(s.urge(Me { brave: 0.0, ..hunting }, 1.1)), "the timid run sooner");
        let mut s = Setup::with_a_temple();
        s.knowledge.add_beast(
            "Bear",
            Beast { health: 800, worst_hit: 180, hardest: 80, damage_per_second: 40.0, experience: 500, drops: true },
        );
        s.health(78, 0, 0.0);
        s.appears(BEAR, "Bear", 101, 100);
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 1.0);
        assert!(flees(s.urge(Me { brave: 1.0, ..hunting }, 1.0)), "the next blow may be the last, for the brave too");
    }

    #[test]
    fn runs_at_once_from_what_could_kill_it_in_two_blows_and_from_players_too() {
        let mut s = Setup::with_a_temple();
        let temple = s.knowledge.home(s.world.pos.unwrap()).expect("a temple");
        s.knowledge.add_beast(
            "Bear",
            Beast { health: 800, worst_hit: 110, hardest: 110, damage_per_second: 40.0, experience: 500, drops: true },
        );
        s.health(200, 0, 0.0);
        s.appears(BEAR, "Bear", 101, 100);
        s.server_says(Report::CreatureSquare { id: BEAR, mark: Square::Attacking }, 1.0);
        assert_eq!(s.urge(KNIGHT, 1.0), Some(Urge::Flee { to: temple }), "in full health");
        // A player who attacks is not fought by reflex, but run from when it hurts.
        let mut s = Setup::with_a_temple();
        s.appears(0x1000_0077, "Ana", 101, 100);
        s.health(40, 0, 0.0);
        s.server_says(Report::CreatureSquare { id: 0x1000_0077, mark: Square::Attacking }, 1.0);
        assert_eq!(s.urge(KNIGHT, 1.0), Some(Urge::Flee { to: temple }));
        // In good health it stands there, unless it has made up its mind to fight
        // that player; and then with the safety catch off, and on again after.
        s.health(200, 0, 2.0);
        assert_eq!(s.urge(KNIGHT, 2.0), None);
        let angry = Me { fights: Some(0x1000_0077), ..KNIGHT };
        assert_eq!(s.urge(angry, 2.0), Some(Urge::Fight { id: 0x1000_0077 }));
        assert_eq!(s.urge(Me { fights: Some(0x1000_0099), ..KNIGHT }, 2.0), None, "not somebody who did nothing");
        let around = Surroundings { world: &s.world, knowledge: &s.knowledge, claims: &s.claims, owner: ME };
        let mut sent = Vec::new();
        s.reflexes.act(&Urge::Fight { id: 0x1000_0077 }, &around, &mut s.mover, 2.1, &mut sent);
        let catch = |secure| Deed::FightModes { fight: Stance::Balanced, chase: false, secure };
        assert_eq!(sent[..2], [catch(false), Deed::Attack(0x1000_0077)], "{sent:?}");
        let mut out = Vec::new();
        s.reflexes.disengage(&mut out);
        assert_eq!(out, [catch(true), Deed::Attack(0)]);
        // A target it may not fight is dropped at once, and the catch put back
        // on, though nothing else has ended the fight.
        s.reflexes.act(&Urge::Fight { id: 0x1000_0077 }, &around, &mut s.mover, 4.0, &mut Vec::new());
        assert_eq!(s.reflexes.target(), Some(0x1000_0077));
        let mut out = Vec::new();
        s.reflexes.keep_the_peace(&s.world, |_| true, &mut out);
        assert_eq!((s.reflexes.target(), out.len()), (Some(0x1000_0077), 0), "a fight that is allowed goes on");
        s.reflexes.keep_the_peace(&s.world, |_| false, &mut out);
        assert_eq!((s.reflexes.target(), &out[..]), (None, &[Deed::Attack(0), catch(true)][..]));
        // The server's answer to something else made it forget its target while
        // the catch is off: the attack is called off all the same.
        s.reflexes.act(&Urge::Fight { id: 0x1000_0077 }, &around, &mut s.mover, 8.0, &mut Vec::new());
        s.reflexes.on_events(&[Event::TargetLost], s.world.rules, 8.1);
        let mut out = Vec::new();
        s.reflexes.keep_the_peace(&s.world, |_| true, &mut out);
        assert_eq!(out, [Deed::Attack(0), catch(true)]);
    }

    #[test]
    fn a_wand_or_a_loaded_bow_reaches_far() {
        let mut items = ItemTypes::from_types((1..=5).map(|id| ot_data::ItemType { id, ..Default::default() }));
        for (id, name) in (1..).zip(["sword", "wand", "bow", "arrow", "bolt"]) {
            items.set_name(id, name);
        }
        let arms = |kind, range, ammo: Option<&str>| Arms {
            kind,
            range,
            ammo: ammo.map(str::to_string),
            two_handed: false,
            level: 0,
            attack: 0,
            elemental: 0,
        };
        items.set_arms(1, arms(WeaponKind::Melee, 0, None));
        items.set_arms(2, arms(WeaponKind::Wand, 3, None));
        items.set_arms(3, arms(WeaponKind::Distance, 6, Some("arrow")));
        items.set_arms(4, arms(WeaponKind::Ammunition, 0, Some("arrow")));
        items.set_arms(5, arms(WeaponKind::Ammunition, 0, Some("bolt")));
        let holding = |hand: u16, belt: Option<u16>| {
            let mut inventory = Inventory::default();
            inventory[Slot::LeftHand] = Some(Item::new(hand));
            inventory[BELT] = belt.map(Item::new);
            reach(&items, &inventory, None)
        };
        assert_eq!(reach(&items, &Inventory::default(), None), 1, "bare hands");
        assert_eq!(holding(1, None), 1);
        assert_eq!(holding(2, None), 3);
        assert_eq!(holding(3, Some(4)), 6);
        assert_eq!(holding(3, None), 1, "a bow without arrows is a stick");
        assert_eq!(holding(3, Some(5)), 1, "bolts do not go on a bow");
    }
}
