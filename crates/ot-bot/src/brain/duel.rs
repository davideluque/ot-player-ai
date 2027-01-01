//! A player attacks the bot: what now? A person sizes the other one up, and then
//! warns them, walks off, runs or hits back. So does a bot, by what it can see:
//! how fast somebody walks tells about how high they are, the bar over their
//! head how hurt they are. It misjudges now and then, like anybody.
//!
//! Nothing here begins a fight. It answers one, and lets go as soon as the
//! other stops or leaves.

use super::temperament::{People, Temperament};
use super::{
    nature, pace, pack, pieces, reflexes, supplies, tree, Brain, Fight, Hunt, Nearby, RealPlayers, Stance, MANA_OUT,
};
use crate::api::stories::Story;
use crate::day::Fact;
use crate::knowledge::Knowledge;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Creature, World};
use ot_game::deed::Speech;
use ot_game::{Condition, CreatureKind, Deed, Position};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;

/// Below this share of the attacker's strength there is no point in fighting.
pub(super) const HOPELESS: f64 = 0.65;
/// With this much in hand even a friendly player usually answers a second blow.
const CLEAR_EDGE: f64 = 1.4;
/// A player who can take this share of full health in one blow is at least a match.
const HARD_BLOW: f64 = 0.2;
/// A fight that has come to this is lost: time to run after all.
const GOING_BADLY: f64 = 0.45;
/// Who has not landed a blow for this long has let go, and is let go of. Blows
/// that miss are not told of, so now and then this ends a fight too early: if
/// they strike again the bot is back at once. The other way round it would go on
/// hitting somebody who has stopped.
pub const LET_GO_SECONDS: f64 = 6.0;
/// A bot on the run whose attacker is out of sight goes on for this long.
const RUN_ON_SECONDS: f64 = 12.0;
/// How long a bot remembers having warned someone.
const KNOWN_SECONDS: f64 = 600.0;
/// In safety a bot catches its breath for at least the first many seconds, and
/// until it is well and they are gone, but no longer than the second.
const BREATHER_SECONDS: (f64, f64) = (15.0, 120.0);
/// Well enough to go out again: this share of its health.
const WELL: f64 = 0.8;
/// How far off a bot looks for a way out that may not enter a safe place.
const WAY_OUT_TILES: u32 = 14;
/// It thinks the way out over after this long.
const WAY_OUT_SECONDS: f64 = 4.0;
/// Somebody who thinks well of the bot counts for so much of its own strength.
const FRIEND_COUNTS: f64 = 0.6;

/// What bots say, from the behavior files. `{name}` is the attacker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub warn: Vec<String>,
    pub help: Vec<String>,
    pub coming: Vec<String>,
    pub seen: Vec<String>,
    pub lets_get: Vec<String>,
    pub why: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    Warn,
    WalkAway,
    Run,
    FightBack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum End {
    TheyDied,
    Safe,
    Escaped,
    TheyStopped,
    Stopped,
    Died,
    LostConnection,
    LoggedOut,
    Unknown,
}

impl End {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::TheyDied => "they are dead",
            Self::Safe => "safe from them",
            Self::Escaped => "got away",
            Self::TheyStopped => "they let go",
            Self::Stopped => "bot stopped",
            Self::Died => "bot died",
            Self::LostConnection => "connection lost",
            Self::LoggedOut => "logged out",
            Self::Unknown => "unknown",
        }
    }
}

/// Enough for the next few turns matters more than a full backpack.
#[derive(Clone, Copy, Debug, Default)]
pub struct Supplies {
    pub runes: u32,
    pub health: u32,
    pub mana: u32,
    /// Only for those who fight with magic.
    pub mana_left: Option<f64>,
}

/// Two sides, as the bot sees them.
#[derive(Clone, Copy, Debug)]
pub struct Odds {
    pub my_level: f64,
    pub my_health: f64,
    pub their_level: f64,
    pub their_health: f64,
    /// Others who strike at the bot as well.
    pub others: u32,
    pub friends: u32,
    /// Whether it has something to fight with, and something to heal with.
    pub armed: bool,
    pub heals: bool,
    pub supplies: Supplies,
    /// The hardest blow felt from this player, as a share of full health.
    pub blow: f64,
    /// Steps to where nobody can be attacked.
    pub to_safety: Option<u32>,
    /// It struck a player, and no safe place lets it in for now.
    pub shut_out: bool,
}

impl Odds {
    /// Speed can lie. Insist on a level lead and a known, light blow as well.
    pub(super) fn clear_edge(&self) -> bool {
        self.my_level >= 1.25 * self.their_level
            && self.blow > 0.0
            && self.blow < HARD_BLOW
            && self.ratio() >= CLEAR_EDGE
    }

    /// The bot's strength against theirs: 1 is an even fight.
    pub fn ratio(&self) -> f64 {
        self.with_help(f64::from(self.friends) * self.my_level)
    }

    /// When friends answer a call they can say how strong they really are.
    pub(super) fn with_help(&self, levels: f64) -> f64 {
        let strength = |level: f64, health: f64| level.max(1.0) * (0.3 + 0.7 * health);
        let mut mine = strength(self.my_level, self.my_health);
        mine *= if self.heals { 1.15 } else { 0.9 };
        mine *= if self.armed { 1.0 } else { 0.4 };
        let supplies = self.supplies;
        let few = |count: u32| f64::from(count.min(5)) / 5.0;
        mine *= 1.0 + 0.12 * few(supplies.runes) + 0.08 * few(supplies.health) + 0.05 * few(supplies.mana);
        if let Some(left) = supplies.mana_left {
            // A drink can make up for a nearly empty bar.
            mine *= 0.6 + 0.4 * (left + 0.5 * few(supplies.mana)).min(1.0);
        }
        // A hit for a quarter of full health makes them a quarter more dangerous.
        mine /= 1.0 + self.blow;
        mine += levels * FRIEND_COUNTS;
        mine / (strength(self.their_level, self.their_health) * (1.0 + 0.6 * f64::from(self.others)))
    }

    pub fn in_words(&self) -> String {
        let percent = |share: f64| (share * 100.0).round();
        let mut words = format!(
            "level {:.0} against about {:.0}, health {}% against {}%",
            self.my_level,
            self.their_level,
            percent(self.my_health),
            percent(self.their_health)
        );
        if self.others > 0 {
            words += &format!(", {} more at them", self.others);
        }
        if self.friends > 0 {
            words += &format!(", {} friend(s) near", self.friends);
        }
        if !self.armed {
            words += ", nothing to fight with";
        }
        if !self.heals {
            words += ", nothing to heal with";
        }
        if self.shut_out {
            words += ", not let into a safe place yet";
        }
        match self.to_safety {
            Some(steps) => words + &format!(", {steps} steps to safety"),
            None => words + ", no safe place known",
        }
    }
}

/// What kind of person decides.
#[derive(Clone, Copy, Debug)]
pub struct Nature {
    /// 0 to 1.
    pub brave: f64,
    /// How likely it hits back, from its temperament.
    pub fights_back: f64,
    /// Whether this player may be fought at all.
    pub may_fight: bool,
}

/// Makes up its mind. `misjudged` is how far off the bot is about the odds: 1 is
/// right. `warned`: it has asked them to stop already.
pub fn decide(
    odds: &Odds,
    nature: Nature,
    warned: bool,
    went_on: bool,
    misjudged: f64,
    rng: &mut Rng,
) -> (Choice, &'static str) {
    // A clear advantage is easy to see. Courage shades nine in ten by up to one in ten.
    if nature.may_fight && odds.clear_edge() {
        // The second blow often lands before it has said a word.
        if !went_on || !warned {
            return (Choice::Warn, "maybe they stop when asked");
        }
        return if rng.chance(0.8 + 0.2 * nature.brave) {
            (Choice::FightBack, "much stronger")
        } else {
            (Choice::WalkAway, "not worth a fight")
        };
    }
    let ratio = odds.ratio() * misjudged;
    if ratio < HOPELESS {
        return (Choice::Run, "no chance against them");
    }
    if !went_on || (!warned && !rng.chance(nature.fights_back * 0.8)) {
        return (Choice::Warn, "maybe they stop when asked");
    }
    // Braver ones hit back sooner, and everybody does when it looks easy.
    let willing = nature.fights_back * (0.6 + 0.8 * nature.brave) * ratio.clamp(0.7, 1.6);
    match (nature.may_fight, rng.chance(willing.min(1.0))) {
        (true, true) => (Choice::FightBack, "can take them on"),
        (true, false) => (Choice::WalkAway, "not worth a fight"),
        (false, _) => (Choice::WalkAway, "does not fight real players"),
    }
}

#[derive(Debug)]
struct Duel {
    id: u32,
    name: String,
    choice: Choice,
    /// Nobody decides within a tenth of a second.
    acts_at: f64,
    decided: bool,
    warned_at: Option<f64>,
    misjudged: f64,
    seen_at: f64,
    /// Where it runs while no safe place lets it in, and since when.
    way_out: Option<(Position, f64)>,
}

/// What there has been with somebody before.
#[derive(Clone, Copy, Debug, Default)]
struct Past {
    at: f64,
    warned: bool,
    asked_why: bool,
}

/// It got away to where nobody can be attacked.
#[derive(Clone, Copy, Debug)]
struct Refuge {
    from: u32,
    since: f64,
}

/// Everything the bot looks at to judge.
pub struct Eye<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    /// Players who struck at the bot lately, with when they last did.
    pub attackers: &'a [(u32, f64)],
    /// Monsters that are at it too.
    pub monsters: u32,
    pub armed: bool,
    pub heals: bool,
    pub supplies: Supplies,
    pub reflexes: &'a super::reflexes::Reflexes,
    pub brave: f64,
    /// Whoever is patient gives a warning longer to work.
    pub patient: f64,
    /// How long it would take to see what is going on.
    pub reaction: f64,
    /// Its health has it running already.
    pub fleeing: bool,
    pub hunted: Option<u32>,
    /// The latest attacker came to the aid of somebody we went for.
    pub aiding_victim: bool,
    pub temper: &'a Temperament,
    pub lines: &'a Lines,
}

/// What the body is to do about it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Advice {
    pub fights: Option<u32>,
    /// Their next blow counts as the first again.
    pub stopped: Option<u32>,
    pub runs: bool,
    /// Where to, when it is not to safety.
    pub away: Option<Position>,
    /// It stays in the safe place it is in.
    pub stays: bool,
}

#[derive(Debug, Default)]
pub struct Duels {
    current: Option<Duel>,
    refuge: Option<Refuge>,
    past: HashMap<String, Past>,
}

impl Duels {
    /// Who it is that it could do with help against, and whether it runs for its life.
    pub(super) fn needs_help(&self) -> Option<(u32, bool)> {
        let duel = self.current.as_ref().filter(|duel| duel.decided && duel.choice != Choice::Warn)?;
        Some((duel.id, duel.choice == Choice::Run))
    }

    pub fn tick(
        &mut self,
        eye: &Eye,
        may_fight: impl Fn(&str) -> bool,
        people: &mut People,
        (voice, out): (&mut Voice, &mut Vec<ot_game::Deed>),
        rng: &mut Rng,
        now: f64,
    ) -> Advice {
        let world = eye.world;
        let Some(here) = world.pos else { return Advice::default() };
        let safe = eye.knowledge.is_safe(here) || world.conditions.has(Condition::InProtectionZone);
        self.past.retain(|_, past| now - past.at < KNOWN_SECONDS);
        if let Some(refuge) = self.refuge.filter(|_| self.current.is_none() && safe) {
            let gone = world.creatures.get(&refuge.from).is_none_or(|c| !c.visible || c.pos.z != here.z);
            let well = super::reflexes::health_share(world) >= WELL;
            let (least, most) = BREATHER_SECONDS;
            let been = now - refuge.since;
            if been < least || (been < most && !(well && gone)) {
                return Advice { stays: true, ..Advice::default() };
            }
        }
        self.refuge = None;
        if self.current.is_none() {
            let fresh = |(_, at): &&(u32, f64)| !safe && now - at <= LET_GO_SECONDS;
            let Some((id, _)) = eye.attackers.first().filter(fresh) else { return Advice::default() };
            let Some(foe) = world.creatures.get(id) else { return Advice::default() };
            if !foe.visible || foe.pos.z != here.z || eye.knowledge.is_safe(foe.pos) || foe.health_percent == 0 {
                return Advice::default();
            }
            let hunted = eye.hunted == Some(*id);
            let reply = eye.aiding_victim || people.answers_mood(&foe.name);
            if hunted && !eye.fleeing && odds(eye, foe, people).ratio() >= GOING_BADLY {
                // Answer only within the original fight, never as a new duel.
                return Advice { fights: reply.then_some(*id), ..Advice::default() };
            }
            let losing = hunted || reply;
            if !losing {
                people.facts.push(Fact::Attacked(foe.name.clone()));
            }
            self.current = Some(Duel {
                id: *id,
                name: foe.name.clone(),
                choice: if losing { Choice::Run } else { Choice::Warn },
                way_out: None,
                acts_at: if losing { now } else { now + eye.reaction + rng.range(0.2, 0.6) },
                decided: losing,
                // Asked to stop once already: that was the warning.
                warned_at: self.past.get(&foe.name).filter(|past| past.warned).map(|past| past.at),
                misjudged: rng.range(0.8, 1.25),
                seen_at: now,
            });
        }
        let Some(duel) = self.current.as_mut() else { return Advice::default() };
        let foe = world.creatures.get(&duel.id).filter(|c| c.visible && c.pos.z == here.z);
        let struck_at = eye.attackers.iter().find(|(id, _)| *id == duel.id).map(|(_, at)| *at);
        if foe.is_some() {
            duel.seen_at = now;
        }
        let past = self.past.entry(duel.name.clone()).or_default();
        past.at = now;
        // What was still to be said is out of date by now.
        let mut say = |lines: &[String], name: &str, rng: &mut Rng| {
            voice.cancel_queued();
            if let Some(line) = rng.pick(lines) {
                voice.say(Speech::Say(line.replace("{name}", name)), now, rng);
            }
            // When it is out: until then nobody has heard it.
            voice.done_at().unwrap_or(now)
        };
        // How it ends.
        let away = matches!(duel.choice, Choice::Run | Choice::WalkAway) && duel.decided;
        let over = if world.dead {
            Some(End::Died)
        } else if world.dead_creature(duel.id).is_some() {
            Some(End::TheyDied)
        } else if safe {
            Some(End::Safe)
        } else if foe.is_some_and(|c| eye.knowledge.is_safe(c.pos)) || (!away && foe.is_none()) {
            Some(End::Escaped)
        } else if away {
            match struck_at {
                _ if now - duel.seen_at > RUN_ON_SECONDS => Some(End::Escaped),
                // Still about, but no blow for a good while.
                None if foe.is_some() => Some(End::TheyStopped),
                _ => None,
            }
        } else {
            struck_at.is_none_or(|at| now - at > LET_GO_SECONDS).then_some(End::TheyStopped)
        };
        if let Some(how) = over {
            people.facts.push(Fact::Over(duel.name.clone(), how));
            if duel.decided {
                people.tell_for_good(format!("is done with {}: {}", duel.name, how.words()), now);
                let asks = !people.answers_mood(&duel.name)
                    && safe
                    && foe.is_some()
                    && !std::mem::replace(&mut past.asked_why, true);
                say(if asks { &eye.lines.why } else { &[] }, &duel.name, rng);
                if safe {
                    self.refuge = Some(Refuge { from: duel.id, since: now });
                }
            }
            let stopped = (how == End::TheyStopped).then_some(duel.id);
            self.current = None;
            return Advice { stopped, stays: self.refuge.is_some(), ..Advice::default() };
        }
        if now < duel.acts_at {
            return Advice::default();
        }
        if let Some(foe) = foe {
            let odds = odds(eye, foe, people);
            let allowed = may_fight(&duel.name);
            let went_on = eye.reflexes.went_on(duel.id);
            let waits = nature::warning_seconds(eye.patient);
            let fresh = match duel.choice {
                _ if !duel.decided => true,
                Choice::Warn if allowed && went_on && odds.clear_edge() => duel.warned_at.is_some_and(|at| now >= at),
                // They were asked to stop, and went on.
                Choice::Warn => duel
                    .warned_at
                    .is_some_and(|at| now - at > waits && struck_at.is_some_and(|blow| blow > at + waits / 2.0)),
                _ => false,
            };
            let decision = if duel.decided && duel.choice == Choice::FightBack && !allowed {
                Some((Choice::WalkAway, "does not fight real players"))
            } else if duel.decided
                && matches!(duel.choice, Choice::Warn | Choice::FightBack)
                && (eye.fleeing || odds.ratio() * duel.misjudged < GOING_BADLY)
            {
                Some((Choice::Run, "it goes badly"))
            } else if fresh {
                let nature = Nature { brave: eye.brave, fights_back: eye.temper.fights_back, may_fight: allowed };
                Some(decide(&odds, nature, duel.warned_at.is_some(), went_on, duel.misjudged, rng))
            } else {
                None
            };
            if let Some((choice, why)) = decision {
                let does = match choice {
                    Choice::Warn => "warns",
                    Choice::WalkAway => "walks away from",
                    Choice::Run => "runs from",
                    Choice::FightBack => "fights back against",
                };
                let text = format!("{does} {}: {why}", duel.name);
                people.facts.push(Fact::Defence(duel.name.clone(), choice));
                people.tell_for_good(Story::defence(text, &odds.in_words()), now);
                match choice {
                    Choice::Warn => {
                        duel.warned_at = Some(say(&eye.lines.warn, &duel.name, rng));
                        past.warned = true;
                    }
                    _ => {
                        // The voice normally speaks at the end of the turn. Let the warning out before the attack.
                        if choice == Choice::FightBack && duel.decided && duel.choice == Choice::Warn {
                            voice.tick(now, out);
                        }
                        voice.cancel_queued();
                    }
                }
                (duel.choice, duel.decided) = (choice, true);
            }
        }
        match duel.choice {
            _ if !duel.decided => Advice::default(),
            Choice::Warn => Advice::default(),
            Choice::FightBack => Advice { fights: Some(duel.id), ..Advice::default() },
            Choice::Run | Choice::WalkAway => {
                if !shut_out(world) {
                    duel.way_out = None;
                } else if let Some(foe) = foe {
                    let stale = duel.way_out.is_none_or(|(to, since)| {
                        to.distance(here) <= 1 || now - since > WAY_OUT_SECONDS || to.z != here.z
                    });
                    if stale {
                        duel.way_out = way_out(eye.knowledge, here, foe.pos, rng).map(|to| (to, now));
                    }
                }
                Advice { runs: true, away: duel.way_out.map(|(to, _)| to), ..Advice::default() }
            }
        }
    }
}

/// Whether it struck a player a moment ago, and is let into no safe place.
fn shut_out(world: &World) -> bool {
    world.conditions.has(Condition::ProtectionZoneBlock)
}

/// Somewhere away from `foe`, and not past them.
pub fn way_out(knowledge: &Knowledge, here: Position, foe: Position, rng: &mut Rng) -> Option<Position> {
    let spots: Vec<Position> = (0..12).filter_map(|_| knowledge.roam_point(here, WAY_OUT_TILES, rng)).collect();
    let good = |p: &&Position| p.distance(foe) > p.distance(here) && !knowledge.is_wild(**p);
    let farthest = |p: &&Position| p.distance(foe);
    let calm = spots.iter().filter(good).max_by_key(farthest);
    calm.or_else(|| spots.iter().max_by_key(farthest)).copied()
}

/// Known from a look, or else guessed from how fast they are. Our own haste or boots can
/// exaggerate the gap. Use the higher estimate from our speed and a new character's.
/// Below that speed assume a slow spell. Slowed itself, the bot sees everybody race by.
pub(super) fn level_of(world: &World, foe: &Creature, blow: f64) -> f64 {
    if let Some(level) = world.level(&foe.name) {
        return f64::from(level);
    }
    let mine = f64::from(world.stats.level);
    let walking = &world.rules.walking;
    let usual = walking.speed_at(u32::from(world.stats.level));
    let my_speed = match world.me() {
        Some(me) if !world.conditions.has(Condition::Paralysed) => me.speed,
        _ => usual,
    };
    let usual = 1.0 + walking.speeds.levels_between(walking.usual_speed, foe.speed);
    let least = if foe.speed < walking.usual_speed || blow >= HARD_BLOW { mine } else { 1.0 };
    usual.max(mine + walking.speeds.levels_between(my_speed, foe.speed)).max(least)
}

pub fn odds(eye: &Eye, foe: &Creature, people: &People) -> Odds {
    let world = eye.world;
    let friend = |c: &&Creature| {
        c.kind == CreatureKind::Player
            && c.id != world.player_id
            && c.id != foe.id
            && !eye.attackers.iter().any(|(id, _)| *id == c.id)
            && people.standing(&c.name).score > 0.0
    };
    Odds {
        others: eye.monsters + eye.attackers.iter().filter(|(id, _)| *id != foe.id).count() as u32,
        friends: world.visible_creatures().filter(friend).count() as u32,
        ..alone(eye, Opponent::seen(world, foe))
    }
}

/// A friend's estimate can start a walk. Only our own eyes can start a fight.
#[derive(Clone, Copy)]
pub(super) struct Opponent<'a> {
    pub name: &'a str,
    /// Unknown only before the first sighting on a search.
    pub level: Option<f64>,
    pub seen: Option<&'a Creature>,
}

impl<'a> Opponent<'a> {
    pub(super) fn seen(world: &World, foe: &'a Creature) -> Self {
        Self { name: &foe.name, level: Some(level_of(world, foe, 0.0)), seen: Some(foe) }
    }

    /// Whoever hits hard is taken for no weaker than the bot, unless it has read their level.
    pub(super) fn after(&self, world: &World, blow: f64) -> f64 {
        let mine = f64::from(world.stats.level);
        let Some(level) = self.level else { return mine };
        match blow >= HARD_BLOW && world.level(self.name).is_none() {
            true => level.max(mine),
            false => level,
        }
    }
}

pub(super) fn alone(eye: &Eye, foe: Opponent) -> Odds {
    let world = eye.world;
    let here = world.pos.unwrap_or_default();
    let blow = match world.stats.max_health {
        0 => 0.0,
        max => f64::from(eye.reflexes.hardest_from(foe.name)) / f64::from(max),
    };
    Odds {
        my_level: f64::from(world.stats.level),
        my_health: super::reflexes::health_share(world),
        their_level: foe.after(world, blow),
        their_health: foe.seen.map_or(1.0, |c| f64::from(c.health_percent) / 100.0),
        others: 0,
        friends: 0,
        armed: eye.armed,
        heals: eye.heals,
        supplies: eye.supplies,
        blow,
        to_safety: eye.knowledge.home(here).map(|home| home.distance(here)),
        shut_out: shut_out(world),
    }
}

pub(super) struct Encounter<'a> {
    pub(super) here: Position,
    nearby: &'a Nearby,
    pub(super) harmless: bool,
    pub(super) careful: bool,
    pub(super) with: Option<ot_game::rules::FightsWith>,
}

pub(super) struct Response {
    pub(super) monsters: Vec<u32>,
    pub(super) at_it: usize,
    pub(super) armed: bool,
    pub(super) advice: Advice,
    pub(super) help: Option<reflexes::Urge>,
    pub(super) begins: bool,
    pub(super) easy: Vec<u32>,
    pub(super) hides: bool,
}

impl Brain {
    /// Whether the bot may fight this player at all: another bot that this
    /// program has in the game, or anybody once the switch for real players is on.
    pub(super) fn may_fight(&self, name: &str) -> bool {
        let online = self.shared.online.borrow();
        self.behavior.temperaments.real_players == RealPlayers::Full || online.contains(&name.to_lowercase())
    }

    /// The peace after a death is for real players. Among themselves the bots go on as ever,
    /// but for the skull hunt.
    pub(super) fn left_in_peace(&self, name: &str) -> bool {
        self.shared.bands.borrow().peace.holds(name, (self.clock)() as u64)
            && !self.shared.bots.borrow().contains(&name.to_lowercase())
    }

    fn names_of_attackers(&self, world: &World, now: f64) -> Vec<String> {
        let name = |id: u32| world.creatures.get(&id).map(|c| c.name.clone());
        let blows = self.reflexes.blows_of_players(world, now).into_iter();
        blows.filter(|(_, at)| now - at <= LET_GO_SECONDS).filter_map(|(id, _)| name(id)).collect()
    }

    /// Drops any target the bot may not fight, whatever led to it.
    pub(super) fn keep_the_peace(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        self.saw_player_fall(world, &[], now);
        self.remember_skull_mark(world);
        self.check_mood(world, now);
        if self.bored() || self.mood_over() {
            let may = |foe: &Creature| self.mood_allows(world, foe, &self.shared.people.borrow(), now);
            let allowed = self.target(world).is_some_and(may);
            if self.bored() && self.prowl.following().is_some_and(|id| !world.creatures.get(&id).is_some_and(may)) {
                self.prowl.forget(&mut self.mover);
            }
            if self.bored() || !allowed {
                if self.reflexes.keep_the_peace(world, |_| allowed, out) {
                    self.mover.stop();
                }
                return;
            }
        }
        // Even under "full", and even for another bot, the hunt needs fresh permission.
        if self.skull_hunt.target().is_some() {
            let allowed = self.guard_skull_hunt(world, now);
            self.reflexes.keep_the_peace(world, |_| allowed, out);
            return;
        }
        // One who attacks may be fought off, and nobody a moment longer than they do.
        let defends = self.behavior.temperaments.real_players == RealPlayers::Defend;
        let waiting = self.waiting_for_hunters();
        let players = &self.behavior.temperaments;
        let attackers = self.names_of_attackers(world, now);
        let helping = self.reflexes.helping.and_then(|id| world.creatures.get(&id));
        let may_fight = |name: &str| {
            let defence = attackers.iter().any(|at| at == name) || helping.is_some_and(|c| c.name == name);
            let allowed = self.may_fight(name);
            !self.shared.people.borrow().answers_mood(name)
                && !self.reflexes.return_blow(name, now)
                && ((defence && (defends || allowed))
                    || (!waiting && allowed && players.may_hunt(name) && !self.left_in_peace(name)))
        };
        let may_fight: Vec<String> = world
            .visible_creatures()
            .filter(|c| c.kind == CreatureKind::Player && may_fight(&c.name))
            .map(|c| c.name.clone())
            .collect();
        let may_fight = |name: &str| may_fight.iter().any(|may| may == name);
        self.reflexes.keep_the_peace(world, may_fight, out);
    }

    pub(super) fn set_fight_modes(&mut self, out: &mut Vec<Deed>) {
        // Balanced, and standing its ground: the bot does its own walking in a fight.
        if !std::mem::replace(&mut self.fight_modes_sent, true) {
            out.push(Deed::FightModes { fight: Stance::Balanced, chase: false, secure: true });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn assess_threats<'a>(
        &mut self,
        world: &World,
        here: Position,
        nearby: &'a Nearby,
        hunt: &Hunt,
        walking: bool,
        people: &mut People,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Fight<'a> {
        let Hunt { hunter, with, careful, .. } = *hunt;
        for &(id, last) in &nearby.blows {
            if let Some(attacker) = world.creatures.get(&id) {
                // An answer to our own attack is no wrong, so it matters when it came.
                let at = self.reflexes.last_struck_by(id).unwrap_or(last);
                // A blocked blow comes without a message, so it is excused here.
                if self.had_it_coming(world, &attacker.name) && !people.picked_on(&attacker.name, at) {
                    people.excuse_replies(&attacker.name, at, LET_GO_SECONDS);
                }
                people.hurt(&attacker.name, at);
            }
        }
        let brave = self.personality.brave;
        let bare = self.bare;
        let harmless = self.is_harmless(hunter, &hunt.stock, now);
        let careful = careful || bare;
        let encounter = Encounter { here, nearby, harmless, careful, with };
        let (response, watching) = self.face_players(world, encounter, &hunt.stock, people, now, out);
        let careful = careful || watching;
        Fight { here, nearby, brave, bare, careful, harmless, walking, response }
    }

    pub(super) fn duel_supplies(
        &self,
        around: &pieces::Surroundings,
        mana: f64,
        by_wand: bool,
        with: Option<ot_game::rules::FightsWith>,
        now: f64,
    ) -> Supplies {
        let magic = by_wand || with == Some(ot_game::rules::FightsWith::Wand);
        self.reflexes.supplies(&self.behavior.reflexes, around, &self.pack, magic.then_some(mana), now)
    }

    fn face_players(
        &mut self,
        world: &World,
        encounter: Encounter,
        stock: &supplies::Stock,
        people: &mut People,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> (Response, bool) {
        let Encounter { here, nearby, harmless, careful, with } = encounter;
        let blows = nearby.blows.as_slice();
        self.look_at_strangers(world, here, blows, people, now, out);
        let supplies::Stock { kit, mana, by_wand, .. } = *stock;
        let brave = self.personality.brave;
        let defs = &self.behavior.reflexes;
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        let attackers = self.reflexes.attackers_now(defs, world, now);
        let attacked = !attackers.is_empty();
        let monsters: Vec<_> = attackers.into_iter().filter_map(|(id, monster)| monster.then_some(id)).collect();
        let at_it = blows.len() + monsters.len();
        let reaction = self.reflexes.pace.seconds(pace::trouble(reflexes::health_share(world), at_it));
        // A player at it: sized up, and then warned, left, run from or fought.
        let bored = self.bored();
        let over = self.mood_over();
        // What has waited too long goes in any mood.
        let due = self.skull_hunt.due_search(now).filter(|_| !bored && !over);
        let searching = self.locating();
        let supplies = if searching
            || due.is_some()
            || world.visible_creatures().any(|c| c.kind == CreatureKind::Player && c.id != world.player_id)
        {
            self.duel_supplies(&around, mana, by_wand, with, now)
        } else {
            Supplies::default()
        };
        let vocation = self.pack.vocation();
        let heals = mana > MANA_OUT || !self.reflexes.out_of_potions(defs, world, vocation, self.pack.at_hand(world));
        let hunted = self
            .skull_hunt
            .target()
            .or_else(|| self.mood_fight.as_ref().map(|fight| fight.id))
            .filter(|&id| matches!(blows, [(who, _)] if *who == id));
        let low = |flee: &reflexes::Flee| self.reflexes.low_health(flee, world, brave, careful);
        let eye = Eye {
            world,
            knowledge: &self.shared.knowledge,
            attackers: blows,
            monsters: monsters.len() as u32,
            armed: !harmless,
            heals,
            supplies,
            reflexes: &self.reflexes,
            brave,
            patient: self.personality.patient,
            reaction,
            fleeing: self.fleeing || (hunted.is_some() && defs.flee.as_ref().is_some_and(low)),
            hunted,
            aiding_victim: (bored || over)
                && blows.first().is_some_and(|&(id, at)| {
                    let at = self.reflexes.last_struck_by(id).unwrap_or(at);
                    world.creatures.get(&id).is_some_and(|foe| {
                        !self.shared.bots.borrow().contains(&foe.name.to_lowercase()) && people.picked_on(&foe.name, at)
                    })
                }),
            temper: &self.temper,
            lines: &self.behavior.temperaments.lines,
        };
        // A blow at the bot is enough for its own defence.
        let may_defend = !bored && self.behavior.temperaments.real_players != RealPlayers::Off;
        let online = Rc::clone(&self.shared.online);
        let mood = &self.mood;
        let may_fight =
            |name: &str| !(over && mood.victim(name)) && (may_defend || online.borrow().contains(&name.to_lowercase()));
        let advice = self.duels.tick(&eye, may_fight, people, (&mut self.voice, out), &mut self.rng, now);
        let Advice { fights, stopped, runs, stays, .. } = advice;
        let begins = self.quarrels.weigh_quarrels(&eye, people, nearby.gives_way, self.clock, now)
            && !over
            && (!bored || self.fit_to_hunt(world, supplies, now));
        let easy = if eye.temper.attacks && begins {
            let suits = |c: &&Creature| {
                if c.kind != CreatureKind::Player || c.id == world.player_id {
                    return false;
                }
                if bored {
                    if !self.mood_allows(world, c, people, now) {
                        return false;
                    }
                    // For a real player the gate already compared full health and known levels.
                    if !online.borrow().contains(&c.name.to_lowercase()) {
                        return true;
                    }
                }
                super::quarrel::looks_easy(&odds(&eye, c, people), brave)
            };
            world.visible_creatures().filter(suits).map(|c| c.id).collect()
        } else {
            Vec::new()
        };
        let blocked = world.conditions.has(Condition::ProtectionZoneBlock);
        // On the road it just walks on: the block is soon over.
        let after_hunt = blocked && self.skull_hunt.struck && self.trip.is_some();
        // While it still hunts, it has no wish to hide.
        let cautious = world.me().is_some_and(|me| tree::has_a_mark(me.skull)) || blocked;
        let marked = self.skull_hunt.target().is_none() && (after_hunt || ((self.temper.attacks || over) && cautious));
        let hides = self.prowl.hides(marked, &self.temper, people, &mut self.rng, now);
        // Somebody goes on taking what is its own: words first, and then it depends.
        for name in self.quarrels.open() {
            let mood = self.mood_for(&name, &eye, people, begins, &easy);
            let (lines, voice) = (&self.behavior.temperaments.quarrel_lines, &mut self.voice);
            self.quarrels.answer(&name, &mood, lines, people, voice, &mut self.rng, now);
        }
        let armed = kit.armed == pack::Armed::Ready;
        let busy = world.dead
            || runs
            || stays
            || !blows.is_empty()
            || harmless
            || !armed
            || self.skull_hunt.target().is_some()
            || self.rescuer.whom().is_some();
        // Monsters come first, for whoever helps as for whoever is struck.
        let held_up =
            !monsters.is_empty() || self.reflexes.target().is_some_and(|id| self.reflexes.helping != Some(id));
        let occupied = busy || held_up || self.reflexes.helping.is_some();
        let short = self.behavior.pack.eat.is_some() && kit.food == 0;
        let can_watch = nearby.watching.is_none() && self.can_watch_skulls(&eye, people, armed, now);
        let choice = |&id: &u32| {
            (id, self.skull_choice(&eye, people, Opponent::seen(world, &world.creatures[&id]), armed, occupied, now))
        };
        let waiting = nearby.waiting_for_hunters;
        let choices: Vec<_> =
            if waiting || bored { Vec::new() } else { self.skull_hunt.due().iter().map(choice).collect() };
        // A pending login has no say in the ordinary meetings above.
        if let Some(index) = due {
            self.skull_hunt.tracking.consider(index, now);
        }
        let search = (searching || due.is_some()).then(|| {
            let interrupted = if self.searching_alone() {
                // The last monster can still be our target until the alarm clears this turn.
                let other_fight = self
                    .reflexes
                    .target()
                    .is_some_and(|id| world.creatures.get(&id).is_none_or(|c| c.kind != CreatureKind::Monster));
                busy || self.reflexes.helping.is_some() || other_fight
            } else {
                // Before departure the last monster may have fallen since the previous turn.
                let under_attack = if searching { self.reflexes.is_hunted() } else { attacked };
                occupied || under_attack
            };
            self.search_choice(&eye, people, armed, interrupted || short, now)
        });
        let request = self.request_for_help(world, &eye, here, may_fight, people, now);
        if let Some(id) = stopped {
            self.reflexes.they_stopped(id);
        }
        let help = self.friends(world, people, request, busy || waiting || bored, now, out).filter(|_| !held_up);
        let helping = match help {
            Some(reflexes::Urge::Fight { id }) => Some(id),
            _ => None,
        };
        if self.reflexes.helping.is_some() && self.reflexes.helping != helping {
            self.reflexes.stand_down(&mut self.mover, out);
        }
        self.reflexes.helping = helping;
        if let Some(choice) = search {
            let choice = if help.is_some() && choice.is_ok() { Err(super::skull_hunt::OTHER_THINGS) } else { choice };
            self.decide_search(world, people, choice, out);
        }
        if !searching && !self.locating() {
            self.choose_skull(world, &choices, help.is_some());
        }
        let fights = fights.or(helping).filter(|id| {
            world.creatures.get(id).is_some_and(|foe| {
                (!bored
                    || online.borrow().contains(&foe.name.to_lowercase())
                    || self.mood_fight.as_ref().is_some_and(|fight| fight.id == *id))
                    && self.mood_allows(world, foe, people, now)
            })
        });
        let watching = nearby.watching.unwrap_or_else(|| self.sees_skulls(world, here, blows, people, now, can_watch));
        (Response { monsters, at_it, armed, advice: Advice { fights, ..advice }, help, begins, easy, hides }, watching)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVEN: Odds = Odds {
        my_level: 50.0,
        my_health: 1.0,
        their_level: 50.0,
        their_health: 1.0,
        others: 0,
        friends: 0,
        armed: true,
        heals: true,
        supplies: crate::brain::duel::Supplies { runes: 0, health: 0, mana: 0, mana_left: None },
        blow: 0.0,
        to_safety: Some(20),
        shut_out: false,
    };
    const CALM: Nature = Nature { brave: 0.5, fights_back: 0.3, may_fight: true };

    /// How often of a thousand each choice is made: warn, walk away, run, fight.
    fn choices(odds: Odds, nature: Nature, warned: bool) -> [u32; 4] {
        let mut rng = Rng::seeded(5);
        let mut counts = [0; 4];
        for _ in 0..1000 {
            let misjudged = rng.range(0.8, 1.25);
            counts[decide(&odds, nature, warned, true, misjudged, &mut rng).0 as usize] += 1;
        }
        counts
    }

    #[test]
    fn with_a_clear_edge_even_the_friendly_usually_fight_a_repeated_attacker() {
        let friendly = Nature { fights_back: 0.2, ..CALM };
        for level in [63.0, 100.0] {
            let odds = Odds { my_level: level, blow: 0.02, ..EVEN };
            assert_eq!(choices(odds, friendly, false)[0], 1000, "first a word");
            let [warn, _, run, fight] = choices(odds, friendly, true);
            assert_eq!((warn, run), (0, 0));
            assert!((860..940).contains(&fight), "{fight}");
            assert_eq!(choices(odds, Nature { brave: 1.0, ..friendly }, true)[3], 1000);
        }
    }

    #[test]
    fn supplies_cannot_make_up_a_level_lead_nor_can_speed_alone_prove_one() {
        let odds = Odds { my_level: 60.0, their_level: 40.0, blow: 0.06, ..EVEN };
        assert!(odds.clear_edge());
        let supplies = Supplies { runes: 5, health: 5, mana: 5, mana_left: None };
        let equal = Odds { their_level: 60.0, supplies, blow: 0.01, ..odds };
        assert!(equal.ratio() > CLEAR_EDGE);
        assert!(!equal.clear_edge());
        assert!(!Odds { their_level: 49.0, ..equal }.clear_edge());
        for blow in [0.0, 0.3] {
            assert!(!Odds { their_level: 1.0, blow, ..odds }.clear_edge());
        }
    }

    #[test]
    fn haste_a_slow_spell_or_a_hard_hit_can_give_the_wrong_impression() {
        let mut world = Scene::new(1.0).world;
        world.stats.level = 60;
        let me = world.player_id;
        world.creatures.get_mut(&me).unwrap().speed = 438;
        world.creatures.get_mut(&ANA).unwrap().speed = 338;
        assert_eq!(level_of(&world, &world.creatures[&ANA], 0.05), 60.0);
        world.creatures.get_mut(&ANA).unwrap().speed = 220;
        assert_eq!(level_of(&world, &world.creatures[&ANA], 0.2), 60.0);
        world.creatures.get_mut(&ANA).unwrap().speed = 100;
        assert_eq!(level_of(&world, &world.creatures[&ANA], 0.05), 60.0);
    }

    #[test]
    fn it_counts_what_it_can_spend_and_how_hard_they_hit() {
        let ratio = |supplies| Odds { supplies, ..EVEN }.ratio();
        for supplies in [
            Supplies { runes: 3, ..Default::default() },
            Supplies { health: 3, ..Default::default() },
            Supplies { mana: 3, ..Default::default() },
        ] {
            assert!(ratio(supplies) > EVEN.ratio());
        }
        assert!(ratio(Supplies { mana_left: Some(0.1), ..Default::default() }) < EVEN.ratio());
        assert!(Odds { blow: 0.4, ..EVEN }.ratio() < EVEN.ratio());
    }

    #[test]
    fn against_somebody_much_stronger_everybody_runs() {
        let odds = Odds { their_level: 120.0, ..EVEN };
        let killer = Nature { brave: 1.0, fights_back: 1.0, may_fight: true };
        assert_eq!(choices(odds, killer, false), [0, 0, 1000, 0]);
        // With no weapon even a weaker one is too much.
        assert_eq!(choices(Odds { armed: false, their_level: 45.0, ..EVEN }, killer, true)[2], 1000);
    }

    #[test]
    fn even_a_hothead_warns_after_one_blow_from_an_equal() {
        let hothead = Nature { brave: 1.0, fights_back: 1.0, may_fight: true };
        let mut rng = Rng::seeded(5);
        for warned in [false, true] {
            assert_eq!(decide(&EVEN, hothead, warned, false, 1.0, &mut rng).0, Choice::Warn);
        }
    }

    #[test]
    fn against_an_equal_most_warn_first_and_not_all_decide_alike() {
        let [warn, away, run, fight] = choices(EVEN, CALM, false);
        assert!(warn > 600 && run == 0 && away > 50 && fight > 30, "{warn} {away} {run} {fight}");
        let [warn, away, _, fight] = choices(EVEN, CALM, true);
        assert!(warn == 0 && away > fight && fight > 200, "{away} {fight}");
        let brave = Nature { brave: 1.0, fights_back: 0.9, may_fight: true };
        assert!(choices(EVEN, brave, true)[3] > 900);
    }

    #[test]
    fn who_may_not_be_fought_never_is() {
        for warned in [false, true] {
            let nature = Nature { brave: 1.0, fights_back: 1.0, may_fight: false };
            assert_eq!(choices(Odds { their_level: 5.0, ..EVEN }, nature, warned)[3], 0);
        }
    }

    #[test]
    fn friends_help_the_odds_and_more_attackers_spoil_them() {
        let even = EVEN.ratio();
        assert!(Odds { friends: 1, ..EVEN }.ratio() > even * 1.4);
        assert!(Odds { others: 1, ..EVEN }.ratio() < even * 0.7);
        assert!(Odds { my_health: 0.3, ..EVEN }.ratio() < HOPELESS);
    }

    const ANA: u32 = 0x1000_0010;

    /// The bot stands at (100, 100) with Ana next to it; the temple is east.
    struct Scene {
        world: World,
        knowledge: Knowledge,
        temper: Temperament,
        duels: Duels,
        reflexes: super::super::reflexes::Reflexes,
        people: People,
        voice: Voice,
        rng: Rng,
        now: f64,
        said: Vec<String>,
        warning: &'static str,
        patient: f64,
    }

    impl Scene {
        fn new(fights_back: f64) -> Scene {
            use crate::world::tests::{creature, world};
            use ot_game::report::PlayerStats;
            use ot_game::Report;
            let mut world = world();
            let thing = creature(ANA, "Ana", true, 0);
            world.apply(Report::TileAdd { pos: Position::new(101, 100, 7), stack_pos: 1, thing }, 0.0, &mut Vec::new());
            let stats = PlayerStats { health: 100, max_health: 100, level: 20, ..PlayerStats::default() };
            world.apply(Report::Stats(stats), 0.0, &mut Vec::new());
            let rows = ["................:::::", "................::T::", "................:::::"];
            Scene {
                world,
                knowledge: crate::knowledge::tests::knowledge(&rows),
                temper: Temperament { fights_back, ..Temperament::neutral() },
                duels: Duels::default(),
                reflexes: Default::default(),
                people: People::default(),
                voice: Voice::new(Vec::new(), &crate::profile::rules().talk),
                rng: Rng::seeded(4),
                now: 0.0,
                said: Vec::new(),
                warning: "stop {name}",
                patient: 0.5,
            }
        }

        /// Lets the time pass, with or without blows; the last advice.
        fn pass(&mut self, seconds: f64, blows: bool) -> Advice {
            let lines = Lines { warn: vec![self.warning.into()], why: vec!["why {name}".into()], ..Default::default() };
            let mut advice = Advice::default();
            for _ in 0..(seconds * 10.0) as u32 {
                self.now += 0.1;
                if blows {
                    self.reflexes.struck_by(ANA, self.now);
                }
                let attackers = self.reflexes.blows_of_players(&self.world, self.now);
                let eye = Eye {
                    world: &self.world,
                    knowledge: &self.knowledge,
                    attackers: &attackers,
                    monsters: 0,
                    armed: true,
                    heals: true,
                    supplies: Supplies::default(),
                    reflexes: &self.reflexes,
                    brave: 1.0,
                    patient: self.patient,
                    reaction: 0.4,
                    fleeing: false,
                    hunted: None,
                    aiding_victim: false,
                    temper: &self.temper,
                    lines: &lines,
                };
                let mut out = Vec::new();
                let speech = (&mut self.voice, &mut out);
                advice = self.duels.tick(&eye, |_| true, &mut self.people, speech, &mut self.rng, self.now);
                if let Some(id) = advice.stopped {
                    self.reflexes.they_stopped(id);
                }
                self.voice.tick(self.now, &mut out);
                self.said.extend(out.into_iter().filter_map(|deed| match deed {
                    ot_game::Deed::Say(speech) => Some(speech.text().to_string()),
                    _ => None,
                }));
            }
            advice
        }
    }

    #[test]
    fn the_report_follows_a_warning_a_flight_and_a_fight_back_to_the_end() {
        let mut warning = Scene::new(0.0);
        warning.pass(3.0, true);
        warning.pass(8.0, false);
        let report = crate::day::from_facts(warning.people.facts);
        assert!(report.contains("other began  warned  they let go"), "{report}");
        assert!(!report.contains("stop "));

        let mut flight = Scene::new(0.0);
        flight.world.stats.health = 1;
        flight.pass(3.0, true);
        flight.world.pos = Some(Position::new(117, 100, 7));
        flight.pass(1.0, false);
        let report = crate::day::from_facts(flight.people.facts);
        assert!(report.contains("other began  fled  safe from them"), "{report}");

        let mut back = Scene::new(1.0);
        back.pass(20.0, true);
        back.pass(7.0, false);
        let report = crate::day::from_facts(back.people.facts);
        assert!(report.contains("other began") && report.contains("fought back  they let go"), "{report}");
        assert_eq!(report.matches(" vs ").count(), 1);
    }

    #[test]
    fn it_warns_once_leaves_and_catches_its_breath_in_safety() {
        let mut s = Scene::new(0.0);
        assert_eq!(s.pass(5.0, true), Advice::default(), "a warning first");
        assert_eq!(s.said, ["stop Ana"]);
        assert_eq!(s.pass(10.0, true), Advice { runs: true, ..Advice::default() });
        // In the temple, with Ana still about: it asks why, and stays.
        s.world.pos = Some(Position::new(117, 100, 7));
        assert!(s.pass(10.0, false).stays);
        assert_eq!(s.said, ["stop Ana", "why Ana"]);
        assert!(s.pass(60.0, false).stays, "she waits outside");
        assert!(!s.pass(60.0, false).stays, "but not for ever");
        // At it again: she knows already, and hears no second warning.
        s.world.pos = Some(Position::new(100, 100, 7));
        assert!(s.pass(3.0, true).runs);
        assert_eq!(s.said.len(), 2, "{:?}", s.said);
    }

    #[test]
    fn a_warning_is_said_first_and_then_the_patient_wait_longer_than_the_impatient() {
        // About three seconds, and about nine.
        let both = [(0.0, 2.8..3.3), (1.0, 8.8..9.3)];
        for (seed, (patient, waits)) in (0..10).flat_map(|seed| both.clone().map(|who| (seed, who))) {
            let mut s = Scene::new(0.0);
            (s.rng, s.patient, s.warning) = (Rng::seeded(seed), patient, "what are you doing there {name}");
            while s.said.is_empty() && s.now < 20.0 {
                assert_eq!(s.pass(0.1, true), Advice::default(), "it is still typing");
            }
            assert_eq!(s.said, ["what are you doing there Ana"]);
            let said_at = s.now;
            while !s.pass(0.1, true).runs && s.now - said_at < 20.0 {}
            assert!(waits.contains(&(s.now - said_at)), "{patient}: {}", s.now - said_at);
        }
    }

    #[test]
    fn only_zero_health_before_removal_means_the_attacker_died() {
        use ot_game::Report;

        for end in [End::TheyDied, End::Escaped] {
            let mut s = Scene::new(1.0);
            assert_eq!(s.pass(8.0, true).fights, Some(ANA));
            let pos = s.world.creatures[&ANA].pos;
            let mut events = Vec::new();
            s.world.begin_frame();
            if end == End::TheyDied {
                s.world.apply(Report::CreatureHealth { id: ANA, percent: 0 }, s.now, &mut events);
            }
            s.world.apply(Report::TileRemove { pos, stack_pos: 1 }, s.now, &mut events);
            s.world.end_frame(&mut events);
            s.reflexes.on_events(&events, s.world.rules, s.now);
            s.pass(0.1, false);
            assert!(matches!(s.people.facts.last(), Some(Fact::Over(_, how)) if *how == end));
            assert!(s.people.lasting().last().unwrap().ends_with(end.words()));
        }
    }

    #[test]
    fn it_strikes_back_only_while_the_other_goes_on() {
        let mut s = Scene::new(1.0);
        assert_eq!(s.pass(20.0, true).fights, Some(ANA));
        assert_eq!(s.pass(5.0, false).fights, Some(ANA), "a blow may miss");
        assert_eq!(s.pass(1.5, false), Advice::default(), "she has stopped: so does the bot");
        assert_eq!(s.pass(3.0, false), Advice::default());
    }

    #[test]
    fn it_does_not_roll_again_but_runs_when_the_odds_collapse() {
        let mut s = Scene::new(1.0);
        assert_eq!(s.pass(8.0, true).fights, Some(ANA));
        s.temper.fights_back = 0.0;
        assert_eq!(s.pass(30.0, true).fights, Some(ANA));
        s.world.stats.health = 1;
        assert!(s.pass(0.1, true).runs);
    }

    #[test]
    fn whom_no_safe_place_lets_in_keeps_away_until_one_does() {
        let mut s = Scene::new(0.0);
        s.pass(12.0, true);
        s.world.conditions = s.world.conditions.with(Condition::ProtectionZoneBlock);
        let advice = s.pass(0.2, true);
        let to = advice.away.expect("somewhere to run");
        assert!(advice.runs && !s.knowledge.is_safe(to), "{to:?}");
        s.world.conditions = ot_game::Conditions::NONE;
        assert_eq!(s.pass(0.2, true), Advice { runs: true, ..Advice::default() }, "home after all");
    }
}
