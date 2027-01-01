//! Somebody takes what is the bot's: hits the monster it is fighting, again and again, or
//! empties the body of what it killed. A person puts up with some of that, then says
//! something, and says it once more. What comes after is a matter of temperament: most
//! let it be or go somewhere else, and a few come to blows.
//!
//! Or it hunts, and somebody it holds a grudge against stands there. To be an enemy is a
//! feeling and no order to attack: mostly each goes on for themselves, or one of them
//! leaves. An old score is settled seldom, while it is fresh, and by those who are that way.
//!
//! Nothing here strikes. It says whom the bot would go for, and why; the hunting step
//! does it, if the switch for real players and the server's marks allow it.

use super::duel::{self, Odds};
use super::temperament::{People, Temperament};
use super::{company, tree, Brain};
use crate::api::stories::{Story, Topic};
use crate::rng::Rng;
use crate::voice::Voice;
use ot_game::deed::Speech;
use ot_game::{CreatureKind, Skull};
use std::collections::HashMap;

/// Hits at the same monster within this long are one and the same annoyance.
const SAME_SECONDS: f64 = 8.0;
/// A body emptied counts for so many monsters.
const THEFT_COUNTS: f64 = 2.5;
/// After so long without another one it has calmed down.
const CALMS_SECONDS: f64 = 420.0;
/// How long words are given to work: least and most.
const WORDS_SECONDS: (f64, f64) = (6.0, 14.0);
/// What it made up its mind to holds this long.
const HOLDS_SECONDS: f64 = 180.0;
/// Whoever struck a monster this shortly before the bot went for it was there first.
const BEFORE_SECONDS: f64 = 10.0;
/// What it made up its mind to about an enemy beside it holds this long: longer than
/// any hunt, as long as they do nothing.
const PEACE_SECONDS: (f64, f64) = (7200.0, 14400.0);
/// Against somebody this much stronger nobody begins a fight.
const FAIR: f64 = 0.85;
/// A hunt that has stood still for longer than this was broken off.
const BROKEN_OFF_SECONDS: f64 = 5.0;

/// So long before the daily restart nobody begins a fight. A mark can last a quarter of
/// an hour, nobody with one can log out, and the server sends everybody home some
/// minutes ahead.
const PEACE_BEFORE_RESTART_SECONDS: f64 = 25.0 * 60.0;

/// Whether it is too close to the daily restart to begin a fight.
pub fn is_too_late(rules: &ot_game::Rules, clock: f64) -> bool {
    rules.restarts_after(clock).is_some_and(|left| left <= PEACE_BEFORE_RESTART_SECONDS)
}

/// Whether one that goes for others for the sake of it believes it can beat this one.
/// The bold ask for less of an edge.
pub fn looks_easy(odds: &Odds, brave: f64) -> bool {
    odds.ratio() >= 1.35 - 0.4 * brave
}

/// What a bot says about it. `{name}` is the other one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub mine: Vec<String>,
    pub thief: Vec<String>,
    pub enough: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    TookMonster,
    Stole,
    /// Nothing just now: there has been something between them before.
    Before,
}

impl Wrong {
    fn in_words(self) -> &'static str {
        match self {
            Wrong::TookMonster => "kept taking its monsters",
            Wrong::Stole => "took what it had killed",
            Wrong::Before => "is no friend",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    LetsBe,
    Leaves,
    Fights,
}

impl Answer {
    fn story(self, text: String, why: &str) -> Story {
        match self {
            Self::Fights => Story::attack(text, why),
            _ => Topic::Fight.story(format!("{text}: {why}")),
        }
    }
}

#[derive(Debug)]
struct Quarrel {
    name: String,
    /// How much there has been, and what it was last.
    anger: f64,
    wrong: Wrong,
    last: f64,
    /// How much this bot puts up with from this one.
    patience: f64,
    /// How often it has said something, and until when that is given to work.
    said: u32,
    waits_until: f64,
    answer: Option<(Answer, f64)>,
    /// How fresh an old score is, 0 to 1.
    sore: f64,
}

/// What the bot goes by when words were not enough.
pub struct Mood<'a> {
    pub temper: &'a Temperament,
    pub brave: f64,
    /// 0 to 1.
    pub patient: f64,
    /// The two sides, if the other one is in sight.
    pub odds: Option<Odds>,
    /// Whether the bot may strike at this one at all, and it would be no folly: no mark
    /// from the last fight, not too soon after it.
    pub may_fight: bool,
}

#[derive(Debug, Default)]
pub struct Quarrels {
    with: HashMap<String, Quarrel>,
    /// The monsters in sight that are a real player's: about those there is no quarrel.
    pub theirs: Vec<u32>,
    /// Who struck which monster lately, by lower-case names: (monster, player, when).
    blows: Vec<(String, String, f64)>,
    /// The monster it is fighting, and who has as good a right to it: they were at it
    /// first, or came to the bot's help.
    fight: Option<(u32, Vec<String>)>,
    /// The hunting ground it is on, by its number.
    ground: Option<usize>,
    /// When it last hunted.
    hunted_at: f64,
}

impl Brain {
    pub(super) fn remember_theft(&mut self, now: f64) {
        if let Some(thief) = self.pack.robbed_by.take() {
            self.shared.people.borrow_mut().stole(&thief, now);
            if !self.goes_along_with(&thief) {
                let patient = self.personality.patient;
                self.quarrels.wronged(&thief, Wrong::Stole, patient, &mut self.rng, now);
            }
        }
    }

    pub(super) fn mood_for<'a>(
        &self,
        name: &str,
        eye: &duel::Eye<'a>,
        people: &People,
        begins: bool,
        easy: &[u32],
    ) -> Mood<'a> {
        // One that attacks for the sake of it goes only for those it can beat easily.
        let foe = company::by_name(eye.world, name);
        let winnable = !eye.temper.attacks || foe.is_some_and(|foe| easy.contains(&foe.id));
        Mood {
            temper: eye.temper,
            brave: eye.brave,
            patient: eye.patient,
            odds: foe.map(|foe| duel::odds(eye, foe, people)),
            may_fight: begins
                && winnable
                && self.behavior.temperaments.may_hunt(name)
                && self.may_fight(name)
                && !(self.behavior.hunts.grudges
                    && people.tie(name).grudge()
                    && !self.shared.bots.borrow().contains(&name.to_lowercase()))
                && !self.left_in_peace(name),
        }
    }
}

impl Quarrels {
    pub(super) fn weigh_quarrels(
        &mut self,
        eye: &duel::Eye,
        people: &mut People,
        gives_way: bool,
        clock: fn() -> f64,
        now: f64,
    ) -> (bool, Vec<u32>) {
        let (world, brave) = (eye.world, eye.brave);
        // What it is fighting, and who was at that before it.
        let monster = |c: &&crate::world::Creature| c.kind == CreatureKind::Monster;
        let target = eye.reflexes.target().and_then(|id| world.creatures.get(&id)).filter(monster);
        let beside = || {
            let near = |c: &&crate::world::Creature| {
                let at = target.map_or(c.pos, |target| target.pos);
                c.kind == CreatureKind::Player && c.id != world.player_id && c.pos.z == at.z && c.pos.distance(at) <= 1
            };
            world.visible_creatures().filter(near).map(|c| c.name.clone()).collect()
        };
        self.is_at(target.map(|c| (c.id, c.name.as_str())), beside, now);
        let odds_with = |name: &str| company::by_name(world, name).map(|foe| duel::odds(eye, foe, people));
        for name in self.thinks_again(odds_with, now) {
            people.tell_for_good(format!("leaves {name} in peace after all: no chance against them"), now);
        }
        // Whether it may begin a fight with anybody just now.
        let begins = {
            let rested = people.seconds_since_pick(now).is_none_or(|since| since > tree::PICK_A_FIGHT_AGAIN_SECONDS);
            // Not while the server has it marked for the last one: that way lies the red skull.
            // Nor does it pick a fight after a request to leave, whatever the answer.
            let too_late = is_too_late(world.rules, clock());
            // And not out of a party, where its own skull is green.
            let plain = eye.world.me().is_none_or(|me| me.skull == Skull::None);
            rested && !gives_way && plain && !too_late
        };
        let easy: Vec<u32> = if eye.temper.attacks && begins {
            let players = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player);
            let others = players.filter(|c| c.id != world.player_id);
            others.filter(|c| looks_easy(&duel::odds(eye, c, people), brave)).map(|c| c.id).collect()
        } else {
            Vec::new()
        };
        (begins, easy)
    }

    /// Somebody did that to the bot just now.
    pub fn wronged(&mut self, name: &str, wrong: Wrong, patient: f64, rng: &mut Rng, now: f64) {
        self.with.retain(|_, quarrel| quarrel.goes_on(now));
        let fresh = || Quarrel {
            name: name.to_string(),
            anger: 0.0,
            wrong,
            last: f64::NEG_INFINITY,
            patience: 1.0 + 2.5 * patient * rng.range(0.6, 1.4) + rng.range(0.0, 1.0),
            said: 0,
            waits_until: now,
            answer: None,
            sore: 0.0,
        };
        // Peace with an enemy lasts until they do something.
        if self.with.get(&name.to_lowercase()).is_some_and(|quarrel| quarrel.wrong == Wrong::Before) {
            self.is_over(name);
        }
        let quarrel = self.with.entry(name.to_lowercase()).or_insert_with(fresh);
        // What it once decided has worn off, and it begins again: they have been asked.
        if quarrel.answer.is_some_and(|(_, until)| now >= until) {
            (quarrel.answer, quarrel.anger, quarrel.said) = (None, 0.0, 1);
        }
        if wrong == Wrong::TookMonster && now - quarrel.last < SAME_SECONDS {
            return;
        }
        // While its words are still sinking in, it does not count.
        if now >= quarrel.waits_until {
            quarrel.anger += if wrong == Wrong::Stole { THEFT_COUNTS } else { 1.0 };
        }
        (quarrel.wrong, quarrel.last) = (wrong, now);
    }

    /// Somebody it holds a grudge against has been beside it for a while, and nothing has
    /// happened today. `sore`: how fresh it is, 0 to 1. What now?
    pub fn has_beside(&mut self, name: &str, sore: f64, now: f64) {
        self.with.retain(|_, quarrel| quarrel.goes_on(now));
        self.with.entry(name.to_lowercase()).or_insert_with(|| Quarrel {
            name: name.to_string(),
            anger: 1.0,
            wrong: Wrong::Before,
            last: now,
            patience: 1.0,
            said: 0,
            waits_until: now,
            answer: None,
            sore,
        });
    }

    /// It makes off: the place is theirs.
    pub fn runs_from(&mut self, name: &str, now: f64) {
        self.is_over(name);
        self.has_beside(name, 0.0, now);
        if let Some(quarrel) = self.with.get_mut(&name.to_lowercase()) {
            quarrel.answer = Some((Answer::Leaves, now + HOLDS_SECONDS));
        }
    }

    /// Somebody struck a monster of this name.
    pub fn saw_a_blow(&mut self, monster: &str, by: &str, now: f64) {
        self.blows.retain(|(_, _, at)| now - at < BEFORE_SECONDS);
        self.blows.push((monster.to_lowercase(), by.to_lowercase(), now));
    }

    /// What it is fighting now. When that is a new one, those who are at it already have
    /// as good a right to it: `beside` are the players next to it.
    pub fn is_at(&mut self, target: Option<(u32, &str)>, beside: impl FnOnce() -> Vec<String>, now: f64) {
        let Some((id, monster)) = target else {
            self.fight = None;
            return;
        };
        if self.fight.as_ref().is_some_and(|(current, _)| *current == id) {
            return;
        }
        let struck =
            self.blows.iter().filter(|(whom, _, at)| now - at < BEFORE_SECONDS && whom.eq_ignore_ascii_case(monster));
        let mut rightful: Vec<String> = struck.map(|(_, by, _)| by.clone()).collect();
        rightful.extend(beside().into_iter().map(|name| name.to_lowercase()));
        self.fight = Some((id, rightful));
    }

    /// They came to the bot's help: this fight is theirs as well.
    pub fn is_welcome(&mut self, name: &str) {
        if let Some((_, rightful)) = &mut self.fight {
            rightful.push(name.to_lowercase());
        }
    }

    /// Whether this monster is the bot's own, against this player.
    pub fn is_its_own(&self, monster: u32, against: &str) -> bool {
        let rightful = |names: &Vec<String>| names.iter().any(|name| name.eq_ignore_ascii_case(against));
        let begun = self.fight.as_ref().is_some_and(|(id, names)| *id == monster && !rightful(names));
        begun && !self.theirs.contains(&monster)
    }

    /// Whether there is something between them at the moment.
    pub fn is_about(&self, name: &str, now: f64) -> bool {
        self.with.get(&name.to_lowercase()).is_some_and(|quarrel| quarrel.goes_on(now))
    }

    /// Those it has something to say to, or to make up its mind about: the names.
    pub fn open(&self) -> Vec<String> {
        let open = |quarrel: &&Quarrel| quarrel.answer.is_none() && quarrel.anger >= quarrel.patience;
        self.with.values().filter(open).map(|quarrel| quarrel.name.clone()).collect()
    }

    /// Says something, or decides once that has been of no use.
    #[allow(clippy::too_many_arguments)]
    pub fn answer(
        &mut self,
        name: &str,
        mood: &Mood,
        lines: &Lines,
        people: &mut People,
        voice: &mut Voice,
        rng: &mut Rng,
        now: f64,
    ) {
        let Some(quarrel) = self.with.get_mut(&name.to_lowercase()) else { return };
        if quarrel.answer.is_some() || quarrel.anger < quarrel.patience || now < quarrel.waits_until {
            return;
        }
        if quarrel.wrong == Wrong::Before {
            // Gone before it could think about it: there is nothing to decide.
            let Some(odds) = mood.odds else { return self.is_over(name) };
            let (answer, why) = beside_an_enemy(mood, odds, quarrel.sore, rng);
            quarrel.answer = Some((answer, now + rng.range(PEACE_SECONDS.0, PEACE_SECONDS.1)));
            let does = match answer {
                Answer::LetsBe => format!("leaves {name} in peace, though they are no friends"),
                Answer::Leaves => format!("leaves the place to {name}, who is no friend"),
                Answer::Fights => format!("settles an old score with {name}"),
            };
            people.tell_for_good(answer.story(does, &why), now);
            return;
        }
        // Once, and mostly a second time.
        if quarrel.said == 0 || (quarrel.said == 1 && rng.chance(0.4 + 0.5 * mood.patient)) {
            let lines = match (quarrel.said, quarrel.wrong) {
                (0, Wrong::TookMonster) => &lines.mine,
                (0, _) => &lines.thief,
                _ => &lines.enough,
            };
            // Nobody comes to blows over something they never said.
            let Some(line) = rng.pick(lines) else {
                quarrel.answer = Some((Answer::LetsBe, now + HOLDS_SECONDS));
                return;
            };
            if !voice.say(Speech::Say(line.replace("{name}", name)), now, rng) {
                quarrel.waits_until = now + 2.0;
                return;
            }
            people.tell_for_good(format!("asks {name} to stop: {}", quarrel.wrong.in_words()), now);
            quarrel.said += 1;
            let heard = voice.done_at().unwrap_or(now);
            quarrel.waits_until = heard + rng.range(WORDS_SECONDS.0, WORDS_SECONDS.1);
            // The next one is enough.
            quarrel.anger = quarrel.patience - 0.5;
            return;
        }
        let (answer, why) = decide(mood, rng);
        quarrel.answer = Some((answer, now + HOLDS_SECONDS));
        let does = match answer {
            Answer::LetsBe => "lets it be with",
            Answer::Leaves => "leaves the place to",
            Answer::Fights => "has had enough of",
        };
        let text = format!("{does} {name}, who {}", quarrel.wrong.in_words());
        people.tell_for_good(answer.story(text, &why), now);
    }

    /// Whom it has made up its mind to go for, among those who are `there`. That holds for
    /// minutes, for an old score too: nobody strikes hours later at one they have made
    /// room for in between.
    pub fn fights(&self, now: f64, there: impl Fn(&str) -> bool) -> Option<&str> {
        let still = |name: &str| self.with.get(&name.to_lowercase()).is_some_and(|quarrel| quarrel.is_hot(now));
        self.with(Answer::Fights, now, |name| still(name) && there(name))
    }

    /// Whom it leaves the place to.
    pub fn leaves(&self, now: f64, there: impl Fn(&str) -> bool) -> Option<&str> {
        self.with(Answer::Leaves, now, there)
    }

    fn with(&self, wanted: Answer, now: f64, there: impl Fn(&str) -> bool) -> Option<&str> {
        let so = |quarrel: &&Quarrel| quarrel.answer.is_some_and(|(answer, until)| answer == wanted && now < until);
        self.with.values().filter(so).map(|quarrel| quarrel.name.as_str()).find(|name| there(name))
    }

    /// Before the first blow it looks once more: they may have got well meanwhile.
    /// Whom it now leaves in peace.
    pub fn thinks_again(&mut self, odds_with: impl Fn(&str) -> Option<Odds>, now: f64) -> Vec<String> {
        let mut spared = Vec::new();
        for quarrel in self.with.values_mut().filter(|quarrel| quarrel.is_hot(now)) {
            // An old score is never settled with somebody stronger.
            let least = if quarrel.wrong == Wrong::Before { 1.0 } else { FAIR * 0.9 };
            if let Some((answer @ Answer::Fights, _)) = &mut quarrel.answer {
                if odds_with(&quarrel.name).is_some_and(|odds| odds.ratio() < least) {
                    *answer = Answer::LetsBe;
                    spared.push(quarrel.name.clone());
                }
            }
        }
        spared
    }

    fn is_over(&mut self, name: &str) {
        self.with.remove(&name.to_lowercase());
    }

    /// Which ground it hunts on: to be called on every step of a hunt. What it left another
    /// one for stays behind there. So does what it meant to leave this one for, when the
    /// hunt was broken off: it had something else to do, and was gone.
    pub fn hunts_on(&mut self, ground: Option<usize>, rng: &mut Rng, now: f64) {
        let broken_off = now - std::mem::replace(&mut self.hunted_at, now) > BROKEN_OFF_SECONDS;
        if std::mem::replace(&mut self.ground, ground) != ground || broken_off {
            self.has_left(rng, now);
        }
    }

    /// It is gone from where it was, on to another place or home: whoever it made room for
    /// has got it.
    pub fn has_left(&mut self, rng: &mut Rng, now: f64) {
        let leaves = |quarrel: &&Quarrel| matches!(quarrel.answer, Some((Answer::Leaves, _)));
        let names: Vec<String> = self.with.values().filter(leaves).map(|quarrel| quarrel.name.clone()).collect();
        for name in names {
            self.has_acted(&name, rng, now);
        }
    }

    /// It has gone for them, or left the place to them: with that it is settled, and it
    /// does not think about the same one again, until they do something.
    pub fn has_acted(&mut self, name: &str, rng: &mut Rng, now: f64) {
        self.is_over(name);
        self.has_beside(name, 0.0, now);
        if let Some(quarrel) = self.with.get_mut(&name.to_lowercase()) {
            quarrel.answer = Some((Answer::LetsBe, now + rng.range(PEACE_SECONDS.0, PEACE_SECONDS.1)));
        }
    }
}

impl Quarrel {
    /// Whether a decision to fight still holds: an old score cools down as fast as the rest.
    fn is_hot(&self, now: f64) -> bool {
        self.wrong != Wrong::Before || now - self.last < HOLDS_SECONDS
    }

    /// Whether it is still on their mind.
    fn goes_on(&self, now: f64) -> bool {
        let settled = self.wrong == Wrong::Before && self.answer.is_some_and(|(_, until)| now < until);
        settled || now - self.last < CALMS_SECONDS
    }
}

/// An enemy hunts beside it and has done nothing today.
fn beside_an_enemy(mood: &Mood, odds: Odds, sore: f64, rng: &mut Rng) -> (Answer, String) {
    let ratio = odds.ratio() * rng.range(0.8, 1.25);
    // It may think less of its chances than they are, but not more.
    let sure = ratio.min(odds.ratio());
    let willing = mood.temper.quarrels * (0.5 + mood.brave) * sore * sure.min(1.5);
    if mood.may_fight && sure >= 1.0 && rng.chance(willing.min(1.0)) {
        return (Answer::Fights, odds.in_words());
    }
    if ratio < FAIR && rng.chance(0.8 - 0.5 * mood.brave) {
        return (Answer::Leaves, "does not feel safe beside them".into());
    }
    if rng.chance(0.5 + 0.4 * mood.patient - 0.3 * sore) {
        let why = match () {
            _ if !mood.may_fight => "each hunts on their own, and this is no time for a fight",
            _ if ratio < FAIR => "they are stronger, and do nothing",
            _ => "they do nothing, and it came to hunt",
        };
        return (Answer::LetsBe, why.into());
    }
    (Answer::Leaves, "does not want them near".into())
}

/// Words were not enough. What now?
fn decide(mood: &Mood, rng: &mut Rng) -> (Answer, String) {
    let ratio = mood.odds.map(|odds| odds.ratio() * rng.range(0.8, 1.25));
    let willing = mood.temper.quarrels * (0.5 + mood.brave);
    if let (Some(ratio), Some(odds)) = (ratio, mood.odds) {
        if mood.may_fight && ratio >= FAIR && rng.chance((willing * ratio.min(1.5)).min(1.0)) {
            return (Answer::Fights, odds.in_words());
        }
    }
    // The patient stay and grumble, the others look for a better place.
    if rng.chance(0.25 + 0.5 * mood.patient) {
        (Answer::LetsBe, "not worth a fight".into())
    } else if ratio.is_some_and(|ratio| ratio < FAIR) {
        (Answer::Leaves, "no chance against them".into())
    } else {
        (Answer::Leaves, "rather hunts in peace".into())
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

    struct Scene {
        quarrels: Quarrels,
        temper: Temperament,
        people: People,
        voice: Voice,
        rng: Rng,
        now: f64,
        said: Vec<String>,
    }

    impl Scene {
        fn new(quarrels: f64, seed: u64) -> Self {
            Scene {
                quarrels: Quarrels::default(),
                temper: Temperament { quarrels, ..Temperament::neutral() },
                people: People::default(),
                voice: Voice::new(Vec::new(), &crate::profile::rules().talk),
                rng: Rng::seeded(seed),
                now: 0.0,
                said: Vec::new(),
            }
        }

        /// Ana takes a monster every fifteen seconds for so many seconds.
        fn pass(&mut self, seconds: u32, wrong: Option<Wrong>, odds: Odds, may_fight: bool) {
            let list = |line: &str| vec![line.to_string()];
            let lines =
                Lines { mine: list("mine {name}"), thief: list("give it back"), enough: list("last time {name}") };
            for second in 0..seconds {
                self.now += 1.0;
                if let Some(wrong) = wrong.filter(|_| second % 15 == 0) {
                    self.quarrels.wronged("Ana", wrong, 0.5, &mut self.rng, self.now);
                }
                for name in self.quarrels.open() {
                    let mood = Mood { temper: &self.temper, brave: 0.5, patient: 0.5, odds: Some(odds), may_fight };
                    let (people, voice) = (&mut self.people, &mut self.voice);
                    self.quarrels.answer(&name, &mood, &lines, people, voice, &mut self.rng, self.now);
                }
                let mut out = Vec::new();
                self.voice.tick(self.now, &mut out);
                self.said.extend(out.into_iter().filter_map(|deed| match deed {
                    ot_game::Deed::Say(speech) => Some(speech.text().to_string()),
                    _ => None,
                }));
            }
        }
    }

    #[test]
    fn a_killer_picks_those_it_can_beat_and_the_bold_pick_more_of_them() {
        assert!(looks_easy(&Odds { their_level: 30.0, ..EVEN }, 0.0));
        assert!(looks_easy(&EVEN, 1.0) && !looks_easy(&EVEN, 0.0));
        assert!(!looks_easy(&Odds { their_level: 80.0, ..EVEN }, 1.0));
        assert!(!looks_easy(&Odds { my_health: 0.4, ..EVEN }, 1.0), "not when it is hurt itself");
    }

    #[test]
    fn nobody_begins_a_fight_shortly_before_the_restart() {
        let rules = crate::profile::Profile::named("canary-860").unwrap().rules();
        let at = |hour: f64, minute: f64| hour * 3600.0 + minute * 60.0;
        assert!(!is_too_late(rules, at(5.0, 40.0) - 1.0) && is_too_late(rules, at(5.0, 40.0)));
        assert!(is_too_late(rules, at(6.0, 4.0)) && !is_too_late(rules, at(6.0, 6.0)));
    }

    #[test]
    fn once_is_nothing_and_words_come_before_blows() {
        let mut s = Scene::new(1.0, 3);
        s.pass(15, Some(Wrong::TookMonster), EVEN, true);
        s.pass(400, None, EVEN, true);
        assert!(s.said.is_empty() && s.quarrels.fights(s.now, |_| true).is_none(), "{:?}", s.said);
        for _ in 0..40 {
            if s.quarrels.fights(s.now, |_| true).is_some() {
                break;
            }
            s.pass(15, Some(Wrong::TookMonster), EVEN, true);
        }
        assert_eq!(s.quarrels.fights(s.now, |_| true), Some("Ana"));
        assert_eq!(s.said[0], "mine Ana", "{:?}", s.said);
        assert!(s.people.news().iter().any(|line| line.contains("has had enough of Ana")));
        s.quarrels.is_over("Ana");
        assert_eq!(s.quarrels.fights(s.now, |_| true), None);
    }

    #[test]
    fn whoever_stops_when_asked_hears_no_more_of_it() {
        let mut s = Scene::new(1.0, 5);
        while s.said.is_empty() {
            s.pass(15, Some(Wrong::Stole), EVEN, true);
        }
        assert_eq!(s.said, ["give it back"]);
        s.pass(600, None, EVEN, true);
        assert_eq!(s.said.len(), 1);
        assert_eq!((s.quarrels.fights(s.now, |_| true), s.quarrels.leaves(s.now, |_| true)), (None, None));
    }

    /// A quarrel that has come to the point of blows.
    fn at_the_point_of_blows() -> Scene {
        let mut s = Scene::new(1.0, 3);
        while s.quarrels.fights(s.now, |_| true).is_none() {
            s.pass(15, Some(Wrong::TookMonster), EVEN, true);
        }
        s
    }

    /// What a thousand bots of one kind do beside an enemy: how many let them be, leave, fight.
    fn beside(quarrels: f64, sore: f64, odds: Odds, may_fight: bool) -> [usize; 3] {
        let (mut rng, temper) = (Rng::seeded(4), Temperament { quarrels, ..Temperament::neutral() });
        let mood = Mood { temper: &temper, brave: 0.5, patient: 0.5, odds: Some(odds), may_fight };
        let mut counts = [0; 3];
        for _ in 0..1000 {
            counts[beside_an_enemy(&mood, odds, sore, &mut rng).0 as usize] += 1;
        }
        counts
    }

    #[test]
    fn an_enemy_who_does_nothing_is_mostly_left_in_peace() {
        let [peace, leaves, fights] = beside(0.05, 0.5, EVEN, true);
        assert!(peace > 400 && leaves > 100 && fights < 60, "{peace} {leaves} {fights}");
        assert_eq!(beside(1.0, 0.0, EVEN, true)[2], 0, "long forgotten: no reason to fight");
        assert_eq!(beside(1.0, 1.0, EVEN, false)[2], 0, "not while it may not");
        assert_eq!(beside(1.0, 1.0, Odds { their_level: 90.0, ..EVEN }, true)[2], 0, "nor against the stronger");
        let a_little_stronger = Odds { their_level: 60.0, ..EVEN };
        assert!((0.9..1.0).contains(&a_little_stronger.ratio()));
        assert_eq!(beside(1.0, 1.0, a_little_stronger, true)[2], 0, "however it looks to the bot");
        assert!(beside(0.6, 1.0, EVEN, true)[2] > beside(0.05, 1.0, EVEN, true)[2], "by temperament");
    }

    #[test]
    fn peace_with_an_enemy_lasts_until_they_do_something() {
        // Beside Ana, as one that leaves her in peace.
        let at_peace = |seed: u64| {
            let mut s = Scene::new(0.0, seed);
            s.quarrels.has_beside("Ana", 0.2, s.now);
            s.pass(1, None, EVEN, true);
            matches!(s.quarrels.with["ana"].answer, Some((Answer::LetsBe, _))).then_some(s)
        };
        let mut s = (0..20).find_map(at_peace).unwrap();
        let told = s.people.news();
        assert!(told.len() == 1 && told[0].contains("leaves Ana in peace"), "{told:?}");
        // It does not think about it again, all through a long hunt.
        for _ in 0..100 {
            s.quarrels.has_beside("Ana", 0.2, s.now);
            s.pass(60, None, EVEN, true);
        }
        assert!(s.people.news().is_empty() && s.said.is_empty() && s.quarrels.is_about("Ana", s.now));
        assert_eq!((s.quarrels.fights(s.now, |_| true), s.quarrels.leaves(s.now, |_| true)), (None, None));
        // Then she takes its loot, and hears about it at once.
        s.pass(120, Some(Wrong::Stole), EVEN, true);
        assert_eq!(s.said[0], "give it back");
    }

    #[test]
    fn an_old_score_is_settled_within_minutes_or_let_be() {
        let settles = |seed: u64| {
            let mut s = Scene::new(1.0, seed);
            s.quarrels.has_beside("Ana", 1.0, s.now);
            s.pass(1, None, EVEN, true);
            s.quarrels.fights(s.now, |_| true).is_some().then_some(s)
        };
        let mut s = (0..20).find_map(settles).unwrap();
        s.people.news();
        s.pass(HOLDS_SECONDS as u32 - 10, None, EVEN, true);
        assert_eq!(s.quarrels.fights(s.now, |_| true), Some("Ana"));
        // It did not get round to it, and does not think about it again on this hunt.
        for _ in 0..60 {
            s.pass(60, None, EVEN, true);
            s.quarrels.has_beside("Ana", 1.0, s.now);
            assert_eq!((s.quarrels.fights(s.now, |_| true), s.quarrels.leaves(s.now, |_| true)), (None, None));
        }
        assert!(s.quarrels.thinks_again(|_| Some(Odds { their_level: 90.0, ..EVEN }), s.now).is_empty());
        assert!(s.people.news().is_empty());
    }

    #[test]
    fn whoever_has_left_a_place_to_an_enemy_does_not_leave_the_next_one_too() {
        let leaves = |seed: u64| {
            let mut s = Scene::new(0.0, seed);
            s.quarrels.hunts_on(Some(1), &mut s.rng, s.now);
            s.quarrels.has_beside("Ana", 1.0, s.now);
            s.pass(1, None, EVEN, true);
            s.quarrels.leaves(s.now, |_| true).is_some().then_some(s)
        };
        let mut s = (0..20).find_map(leaves).unwrap();
        // As long as it is there it means to go; on the next ground that is done.
        s.quarrels.hunts_on(Some(1), &mut s.rng, s.now);
        assert_eq!(s.quarrels.leaves(s.now, |_| true), Some("Ana"));
        s.quarrels.hunts_on(Some(2), &mut s.rng, s.now);
        s.people.news();
        for _ in 0..100 {
            s.quarrels.has_beside("Ana", 1.0, s.now);
            s.pass(10, None, EVEN, true);
            assert_eq!(s.quarrels.leaves(s.now, |_| true), None);
        }
        assert!(s.people.news().is_empty());
    }

    #[test]
    fn whoever_makes_off_leaves_the_place_to_them_once() {
        let mut s = Scene::new(0.0, 3);
        s.quarrels.runs_from("Ana", s.now);
        s.pass(5, None, EVEN, true);
        assert_eq!(s.quarrels.leaves(s.now, |_| true), Some("Ana"));
        s.quarrels.has_acted("Ana", &mut s.rng, s.now);
        assert_eq!((s.quarrels.leaves(s.now, |_| true), s.people.news().len()), (None, 0));
    }

    #[test]
    fn a_hunt_that_is_broken_off_ends_the_decision_to_leave_as_well() {
        let leaves = |seed: u64| {
            let mut s = Scene::new(0.0, seed);
            s.quarrels.hunts_on(Some(1), &mut s.rng, s.now);
            s.quarrels.has_beside("Ana", 1.0, s.now);
            s.pass(1, None, EVEN, true);
            s.quarrels.leaves(s.now, |_| true).is_some().then_some(s)
        };
        for (away, still_leaves) in [(1.0, true), (BROKEN_OFF_SECONDS + 1.0, false)] {
            let mut s = (0..20).find_map(leaves).unwrap();
            s.now += away;
            s.quarrels.hunts_on(Some(1), &mut s.rng, s.now);
            assert_eq!(s.quarrels.leaves(s.now, |_| true).is_some(), still_leaves);
        }
    }

    #[test]
    fn an_enemy_who_was_gone_at_once_is_forgotten() {
        let mut s = Scene::new(1.0, 3);
        s.quarrels.has_beside("Ana", 1.0, s.now);
        let mood = Mood { temper: &s.temper, brave: 1.0, patient: 0.5, odds: None, may_fight: true };
        s.quarrels.answer("Ana", &mood, &Lines::default(), &mut s.people, &mut s.voice, &mut s.rng, s.now);
        assert!(s.quarrels.open().is_empty() && s.people.news().is_empty() && !s.quarrels.is_about("Ana", s.now));
    }

    #[test]
    fn before_the_first_blow_it_looks_again_at_who_is_there_and_how_strong() {
        let mut s = at_the_point_of_blows();
        assert_eq!(s.quarrels.fights(s.now, |name| name != "Ana"), None, "she is not there");
        assert!(s.quarrels.thinks_again(|_| Some(EVEN), s.now).is_empty());
        assert_eq!(s.quarrels.thinks_again(|_| Some(Odds { their_level: 90.0, ..EVEN }), s.now), ["Ana"]);
        assert_eq!(s.quarrels.fights(s.now, |_| true), None);
    }

    #[test]
    fn what_it_decided_wears_off_and_so_does_the_quarrel() {
        let mut s = at_the_point_of_blows();
        s.pass(200, None, EVEN, true);
        assert_eq!(s.quarrels.fights(s.now, |_| true), None);
        for _ in 0..40 {
            s.pass(15, Some(Wrong::TookMonster), EVEN, true);
        }
        assert!(s.quarrels.with["ana"].answer.is_some(), "she went on, and it decides again");
        assert!(s.quarrels.is_about("Ana", s.now));
        assert!(!s.quarrels.is_about("Ana", s.now + CALMS_SECONDS));
    }

    #[test]
    fn nobody_fights_over_what_they_never_said() {
        let mut s = Scene::new(1.0, 3);
        for _ in 0..600 {
            s.now += 1.0;
            s.quarrels.wronged("Ana", Wrong::Stole, 0.5, &mut s.rng, s.now);
            for name in s.quarrels.open() {
                let mood = Mood { temper: &s.temper, brave: 1.0, patient: 0.5, odds: Some(EVEN), may_fight: true };
                let (people, voice) = (&mut s.people, &mut s.voice);
                s.quarrels.answer(&name, &mood, &Lines::default(), people, voice, &mut s.rng, s.now);
            }
            assert_eq!(s.quarrels.fights(s.now, |_| true), None);
        }
    }

    #[test]
    fn a_monster_is_its_own_only_against_those_who_came_later_and_not_to_help() {
        let mut quarrels = Quarrels::default();
        quarrels.saw_a_blow("Rat", "Ana", 100.0);
        quarrels.is_at(Some((7, "Rat")), || vec!["Bob".into()], 105.0);
        assert!(!quarrels.is_its_own(7, "ana"), "she had struck it before");
        assert!(!quarrels.is_its_own(7, "Bob"), "he stood at it before");
        assert!(quarrels.is_its_own(7, "Cid"));
        assert!(!quarrels.is_its_own(8, "Cid"), "another monster");
        quarrels.is_welcome("Cid");
        assert!(!quarrels.is_its_own(7, "Cid"), "came to its help");
        quarrels.is_at(Some((8, "Rat")), Vec::new, 200.0);
        assert!(quarrels.is_its_own(8, "Ana"), "a new monster, long after");
        quarrels.theirs = vec![8];
        assert!(!quarrels.is_its_own(8, "Ana"), "a real player's");
    }

    /// How a hundred quarrels end: let be, left, fought.
    fn ends(quarrels: f64, odds: Odds, may_fight: bool) -> [u32; 3] {
        let mut ends = [0; 3];
        for seed in 0..100 {
            let mut s = Scene::new(quarrels, seed);
            while s.quarrels.with.values().all(|quarrel| quarrel.answer.is_none()) {
                s.pass(15, Some(Wrong::TookMonster), odds, may_fight);
            }
            let (answer, _) = s.quarrels.with["ana"].answer.unwrap();
            ends[answer as usize] += 1;
        }
        ends
    }

    #[test]
    fn most_let_it_be_and_nobody_begins_what_it_must_not_or_cannot_win() {
        let [be, left, fought] = ends(0.05, EVEN, true);
        assert!(be > 25 && left > 25 && fought < 15, "{be} {left} {fought}");
        assert!(ends(0.7, EVEN, true)[2] > 45);
        assert_eq!(ends(1.0, EVEN, false)[2], 0, "the switch, or a mark from the last one");
        assert_eq!(ends(1.0, Odds { their_level: 120.0, ..EVEN }, true)[2], 0, "much stronger");
    }
}
