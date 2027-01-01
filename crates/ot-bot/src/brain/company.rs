//! Going along with a player: somebody asks, the bot says yes or no, and then it
//! follows, fights what they fight, helps when they are hurt, waits when told to,
//! and leaves politely. The words are data (`behavior/company.toml`).
//!
//! It walks only ways the map knows, and the map's ways all lead back as well: it
//! never follows anybody into a place it could not leave on foot.

use super::band::{Aid, Bands};
use super::nature;
use super::pace::Sight;
use super::pack::Pack;
use super::pieces::Surroundings;
use super::reflexes::Reflexes;
use super::relations::Tie;
use super::talk::Hearings;
use super::temperament::People;
use super::{band, pack, Brain, Fight, Hunt};
use crate::api::stories::{Story, Topic};
use crate::day::talks::{Line, Outcome, Reply};
use crate::knowledge::Knowledge;
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Creature, Event, World};
use ot_game::deed::Speech;
use ot_game::{CreatureKind, Deed, PartyMark, Place, Position};
use std::cell::RefCell;
use std::collections::HashSet;

/// It keeps this close: near enough to help, not in the way.
const KEEP_TILES: u32 = 2;
const LET_THROUGH_SECONDS: f64 = 1.5;
/// Somebody who asks without a name means the only one this close to them.
const MEANT_TILES: u32 = 4;
/// What is said is heard this far.
pub(super) const HEARS_TILES: u32 = 7;
/// A beginner who only walks past need not have the whole ground.
const STAYS_SECONDS: f64 = 20.0;
/// Out of sight for less than this, they are still about.
const GONE_AFTER_SECONDS: f64 = 60.0;
/// It does not repeat its answer within this time, whoever asks.
const SAYS_IT_GOES_AGAIN_SECONDS: f64 = 60.0;
/// It does not chase monsters further than this from the one it goes along with.
pub(super) const FIGHT_TILES: u32 = 6;
/// A blow of theirs says for this long what they are fighting.
const THEIR_FIGHT_SECONDS: f64 = 5.0;
/// Out of sight for this long, it asks where they are.
const ASK_WHERE_SECONDS: f64 = 15.0;
/// How long somebody it asked to wait a moment is kept waiting at most.
const LATER_SECONDS: f64 = 90.0;
/// Badly hurt: what bites them comes first. For the sociable that begins sooner.
const HURT_SHARE: f64 = 0.5;
/// Potions it keeps for itself.
const OWN_POTIONS: u32 = 3;
pub(super) const POTION_PAUSE_SECONDS: f64 = 2.5;
/// A server may refuse to let somebody out of a party in a fight.
const LEAVE_PARTY_EVERY: f64 = 30.0;
/// A line may hold this many words more than the phrase that is looked for.
const SPARE_WORDS: usize = 6;
/// And only this many when the phrase is a single word: "where do you come from"
/// asks nobody along.
const SPARE_WORDS_BESIDE_ONE: usize = 2;
/// Told to help, it goes for whatever is near them for this long.
const HELP_SECONDS: f64 = 10.0;
/// After a walk to them that came to nothing it thinks again this much later.
const WALK_AGAIN_SECONDS: f64 = 2.0;
/// After so many in a row there is no way, and it says so.
const WALKS_TO_GIVE_UP: u32 = 3;
/// The way across town to those it is to hunt with.
const MEET_SECONDS: f64 = 90.0;

/// One language: what to listen for, and what to say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tongue {
    pub come: Vec<String>,
    pub wait: Vec<String>,
    pub follow: Vec<String>,
    pub help: Vec<String>,
    pub leave: Vec<String>,
    /// Turns "leave me" and "come with me" into their opposite.
    pub not: Vec<String>,
    /// Said in friendship, whatever order the words would be alone: "see you" in
    /// "good to see you" sends nobody away.
    pub friendly: Vec<String>,
    pub yes: Vec<String>,
    pub no: Vec<String>,
    pub later: Vec<String>,
    pub taken: Vec<String>,
    pub ok: Vec<String>,
    pub lost: Vec<String>,
    pub no_way: Vec<String>,
    pub bye: Vec<String>,
    pub must_go: Vec<String>,
    /// To one it holds a grudge against, instead of `no`. May be empty.
    pub never: Vec<String>,
    /// To another bot: whether it wants to hunt together.
    pub ask: Vec<String>,
    /// Asks a bot to leave a hunting place, the words that may stand around that, and
    /// what it answers. With "=" before it a line counts only when nothing else is said.
    pub go_away: Vec<String>,
    /// Right before such a line: then it is not the bot that is to go. May be empty.
    pub not_you: Vec<String>,
    pub polite: Vec<String>,
    /// What else an angry one says beside it. May be empty.
    pub angry: Vec<String>,
    pub goes: Vec<String>,
    pub stays: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompanyDefs {
    /// How likely the shyest and the most outgoing go along with a stranger.
    pub sociable: (f64, f64),
    pub stay_minutes: (f64, f64),
    pub wait_for_seconds: f64,
    pub heal_below: f64,
    /// How many bots hunt together at most.
    pub band_most: usize,
    /// How likely the bravest stays, how long it thinks, and how long the answer holds.
    pub stays: f64,
    pub thinks_seconds: (f64, f64),
    pub skull_seconds: (f64, f64),
    pub stay_away_minutes: f64,
    /// None: the bots go along with nobody.
    pub tongues: Vec<Tongue>,
    /// From the talk file. "Join me. Are you a bot?" is no invitation: its "sure" would
    /// sound like an answer to the question.
    pub about_bots: Vec<String>,
}

impl CompanyDefs {
    fn speaks_of_bots(&self, said: &[String]) -> bool {
        said.iter().any(|word| self.about_bots.contains(word))
    }
}

impl Default for CompanyDefs {
    fn default() -> Self {
        CompanyDefs {
            sociable: (0.5, 1.0),
            stay_minutes: (60.0, 120.0),
            wait_for_seconds: 120.0,
            heal_below: 0.4,
            band_most: 4,
            stays: 0.8,
            thinks_seconds: (2.0, 7.0),
            skull_seconds: (1.5, 5.0),
            stay_away_minutes: 20.0,
            tongues: Vec::new(),
            about_bots: Vec::new(),
        }
    }
}

/// What the bot may know when it makes up its mind about company.
pub struct Scene<'a> {
    pub around: Surroundings<'a>,
    pub defs: &'a CompanyDefs,
    /// Lower-case names of this program's own bots.
    pub bots: &'a HashSet<String>,
    /// Which of them hunt together.
    pub bands: &'a RefCell<Bands>,
    /// 0 to 1 each.
    pub social: f64,
    pub patient: f64,
    pub lazy: f64,
    /// In the middle of a deal, or running for its life: not this moment.
    pub busy: bool,
    /// It has nothing left to go on with.
    pub spent: bool,
    /// It has nothing to fight with.
    pub harmless: bool,
    /// It is about to log off.
    pub must_leave: bool,
    /// The ground it came for, if it is there.
    pub ground: Option<Position>,
    pub brave: f64,
    /// The monsters that are at the bot itself.
    pub at_me: &'a [u32],
    /// It has bodies of its own to loot.
    pub bodies_left: bool,
    /// The healing potions it knows how to use, by name.
    pub potions: &'a [super::reflexes::Potion],
    pub now: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Come,
    Wait,
    Follow,
    Help,
    Leave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Yes,
    No,
    Taken,
}

#[derive(Clone, Debug)]
struct Asked {
    replies: Vec<Reply>,
    name: String,
    /// The one whose party to join, if that is how they asked.
    party: Option<u32>,
    /// Another bot, that wants to hunt together: where to meet.
    meet: Option<Position>,
    tongue: usize,
    privately: bool,
    verdict: Verdict,
    /// It would not go along with them whatever they said.
    grudge: bool,
    answer_at: f64,
    asked_at: f64,
    said_later: bool,
}

#[derive(Clone, Debug)]
struct Friend {
    name: String,
    /// The leader of a band of bots.
    band: bool,
    tongue: usize,
    until: f64,
    /// Told to wait: where.
    waits_at: Option<Position>,
    /// Where they were seen last.
    seen: Position,
    seen_at: f64,
    asked_where: bool,
    said_no_way: bool,
    /// They have fought something together: this is a hunt.
    hunted: bool,
    /// Walks to them that came to nothing, one after the other.
    failed: u32,
    /// Where to look until they come back into sight.
    went: Option<Position>,
    walk_again_at: f64,
    /// The walk under way is one to them, not a step aside.
    walks: bool,
    help_until: f64,
    /// What they struck last, and when.
    strikes: Option<(String, f64)>,
    waiting_since: Option<f64>,
}

/// One answer for the whole hunting place, whoever asks.
struct Decision {
    hearing: Option<Reply>,
    place: Position,
    stays: bool,
    reply: Option<Speech>,
    answer_at: f64,
    /// Set once it has answered.
    until: Option<f64>,
}

#[derive(Default)]
pub struct Company {
    asked: Option<Asked>,
    friend: Option<Friend>,
    /// Until the shield is gone, when to ask next.
    leave_party_after: f64,
    /// It just parted from somebody: the walk and the fight that were theirs end.
    parted: bool,
    /// Invitations already thought about, by who sent them.
    considered: HashSet<u32>,
    /// Where it has just agreed to give way.
    asked_away: Option<Position>,
    /// The place where a beginner is about, since when, and when one was last in sight.
    beginner: Option<(Position, f64, f64)>,
    /// When it last agreed to leave a place.
    gave_way_at: Option<f64>,
    decision: Option<Decision>,
    /// Since when it is about to leave the bots it hunts with, because it was asked to.
    goes_since: Option<f64>,
    /// Which fights are the bot's own, and which monsters are other real players'.
    own_fights: super::hunting::OwnFights,
    theirs: Vec<u32>,
    /// A monster just ran up to this bot, before its first bite.
    closing: Option<(u32, f64)>,
    next_retreat: f64,
}

/// Lower case without accents, letters and digits only, as words.
pub(super) fn words_of(text: &str) -> Vec<String> {
    let plain = |c: char| match c {
        'á' | 'à' | 'â' => 'a',
        'é' | 'è' | 'ê' => 'e',
        'í' | 'ì' => 'i',
        'ó' | 'ò' | 'ô' => 'o',
        'ú' | 'ù' | 'ü' => 'u',
        'ñ' => 'n',
        other => other,
    };
    let text: String = text.to_lowercase().chars().map(plain).collect();
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// The words without the bot's name, and whether the name was among them. A first
/// name will do, unless somebody else in sight has the same.
pub(super) fn without_name(said: &[String], me: &str, others: &[String]) -> (Vec<String>, bool) {
    let mine = words_of(me);
    let find = |part: &[String]| {
        (!part.is_empty())
            .then(|| said.windows(part.len()).position(|w| w == part))
            .flatten()
            .map(|at| (at, part.len()))
    };
    let called = words_of(first_name(me));
    let shared = others.iter().any(|other| words_of(first_name(other)) == called);
    let found = find(&mine).or_else(|| if shared { None } else { find(&called) });
    match found {
        Some((at, n)) => (said[..at].iter().chain(&said[at + n..]).cloned().collect(), true),
        None => (said.to_vec(), false),
    }
}

/// What was said without the friendly phrases in it: an order may still follow.
fn without_kindness(said: &[String], defs: &CompanyDefs) -> Vec<String> {
    without(said, defs.tongues.iter().flat_map(|tongue| &tongue.friendly))
}

/// And without the angry ones: "leave my loot" and "stop stealing" are no orders.
fn without_anger(said: &[String], defs: &CompanyDefs) -> Vec<String> {
    without(said, defs.tongues.iter().flat_map(|tongue| &tongue.angry))
}

/// What was said without these phrases, the longest first: "my loot" is in "leave my loot".
fn without<'a>(said: &[String], phrases: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut left = said.to_vec();
    let mut phrases: Vec<Vec<String>> = phrases.map(|phrase| words_of(phrase)).collect();
    phrases.sort_by_key(|phrase| std::cmp::Reverse(phrase.len()));
    for phrase in phrases {
        while let Some(at) = left.windows(phrase.len().max(1)).position(|w| w == phrase.as_slice()) {
            left.drain(at..at + phrase.len());
        }
    }
    left
}

/// Whether one of the phrases is in what was said, and little else.
fn means(said: &[String], phrases: &[String]) -> bool {
    meant(said, phrases).is_some()
}

/// How many words the longest of the phrases has that `means` finds in there.
pub(super) fn meant(said: &[String], phrases: &[String]) -> Option<usize> {
    let found = phrases.iter().map(|phrase| words_of(phrase)).filter(|phrase| {
        let spare = if phrase.len() == 1 { SPARE_WORDS_BESIDE_ONE } else { SPARE_WORDS };
        !phrase.is_empty()
            && said.len() <= phrase.len() + spare
            && said.windows(phrase.len()).any(|w| w == phrase.as_slice())
    });
    found.map(|phrase| phrase.len()).max()
}

/// Whether somebody asks the bot to leave the place, and in which language. A clear request
/// does wherever it stands: "leave my loot alone and go away", but not "lets go away". The
/// rest, those with "=", only when that is all they say, but for polite words and angry ones:
/// "please go" does, "please go left" does not, and "this is my spot, can you leave please"
/// says it twice. The longer phrase counts: "leave my loot" is about the loot. The angry
/// words may be in another language than the rest.
fn asks_to_go(said: &[String], tongues: &[Tongue]) -> Option<usize> {
    let starts = |rest: &[String], phrases: &[String]| -> Vec<usize> {
        let phrases = phrases.iter().map(|phrase| words_of(phrase));
        phrases.filter(|phrase| !phrase.is_empty() && rest.starts_with(phrase)).map(|phrase| phrase.len()).collect()
    };
    let angry_at = |at: usize| tongues.iter().flat_map(move |tongue| starts(&said[at..], &tongue.angry));
    let clearly = |tongue: &Tongue| {
        let clear: Vec<String> = tongue.go_away.iter().filter(|line| !line.starts_with('=')).cloned().collect();
        let not_you: Vec<Vec<String>> = tongue.not_you.iter().map(|words| words_of(words)).collect();
        let somebody_else = |at: usize| not_you.iter().any(|words| !words.is_empty() && said[..at].ends_with(words));
        (0..said.len()).any(|at| !starts(&said[at..], &clear).is_empty() && !somebody_else(at))
    };
    tongues.iter().position(|tongue| {
        if clearly(tongue) {
            return true;
        }
        // How far one gets with such phrases alone: without having asked, and having asked.
        let mut reached = vec![(false, false); said.len() + 1];
        reached[0].0 = true;
        for at in 0..said.len() {
            let (plain, asked) = reached[at];
            if !(plain || asked) {
                continue;
            }
            let longest = angry_at(at).max().unwrap_or(0);
            for len in starts(&said[at..], &tongue.go_away).into_iter().filter(|len| *len >= longest) {
                reached[at + len].1 = true;
            }
            for len in starts(&said[at..], &tongue.polite).into_iter().chain(angry_at(at)) {
                reached[at + len].0 |= plain;
                reached[at + len].1 |= asked;
            }
        }
        reached[said.len()].1
    })
}

/// Whether this line asks the bot to leave: no hello, whatever it begins with.
pub fn sends_away(text: &str, me: &str, defs: &CompanyDefs) -> bool {
    let (said, _) = without_name(&words_of(text), me, &[]);
    asks_to_go(&without_kindness(&said, defs), &defs.tongues).is_some()
}

pub fn in_a_party(mark: PartyMark) -> bool {
    !matches!(mark, PartyMark::None | PartyMark::Inviting | PartyMark::Invited | PartyMark::Other(_))
}

pub fn by_name<'a>(world: &'a World, name: &str) -> Option<&'a Creature> {
    world.visible_creatures().find(|c| c.kind == CreatureKind::Player && c.name.eq_ignore_ascii_case(name))
}

/// A public skull puts off a first word or invitation. Answers are still welcome.
pub(super) fn can_approach(other: &Creature, tie: Tie) -> bool {
    tie.good() || super::skull_hunt::colour(other.skull).is_none()
}

/// What stands before a name and is none itself.
const TITLES: [&str; 12] =
    ["lady", "sir", "old", "lord", "king", "queen", "master", "elder", "young", "the", "don", "dona"];

/// What one calls somebody: the first name, without a title before it.
pub(super) fn first_name(name: &str) -> &str {
    let mut words = name.split_whitespace();
    let first = words.next().unwrap_or(name);
    words.next().filter(|_| TITLES.contains(&first.to_lowercase().as_str())).unwrap_or(first)
}

impl Company {
    /// It has said that it leaves this place, and is about to.
    pub fn is_leaving(&self) -> bool {
        self.goes_since.is_some()
    }

    /// Whom the bot goes along with right now.
    pub fn with(&self) -> Option<&str> {
        self.friend.as_ref().map(|friend| friend.name.as_str())
    }

    pub(super) fn with_player(&self) -> bool {
        self.friend.as_ref().is_some_and(|friend| !friend.band)
    }

    pub(super) fn fought_with_band(&mut self, now: f64) {
        if let Some(friend) = self.friend.as_mut().filter(|f| f.band) {
            friend.seen_at = friend.seen_at.max(now);
        }
    }

    /// Whether this is an order or an invitation, which `on_events` sees to.
    pub fn is_order(&self, speaker: &str, said: &[String], defs: &CompanyDefs) -> bool {
        let friend = self.with().is_some_and(|name| name.eq_ignore_ascii_case(speaker));
        let said = &without_kindness(said, defs);
        if asks_to_go(said, &defs.tongues).is_some() {
            return true;
        }
        let said = &without_anger(said, defs);
        let open = !defs.speaks_of_bots(said);
        defs.tongues.iter().any(|tongue| {
            let orders = [
                (&tongue.come, open),
                (&tongue.follow, open),
                (&tongue.help, true),
                (&tongue.wait, friend && open),
                (&tongue.leave, friend),
            ];
            orders.into_iter().any(|(phrases, counts)| counts && means(said, phrases))
        })
    }

    /// The place it has just agreed to leave, told once.
    pub fn asked_away(&mut self) -> Option<Position> {
        self.asked_away.take()
    }

    /// Even in a fight, or if the player has gone, it acts on its answer.
    pub fn answer_place(&mut self, voice: &mut Voice, rng: &mut Rng, minutes: f64, now: f64, out: &mut Vec<Deed>) {
        let Some(choice) = &mut self.decision else { return };
        if now < choice.answer_at {
            return;
        }
        if let Some(reply) = choice.reply.take() {
            if voice.answering(choice.hearing.take(), |v| v.say(reply, now, rng)) {
                choice.answer_at = voice.done_at().unwrap_or(now);
                return;
            }
        } else if choice.until.is_none() {
            // A late tick may only have sent the line ahead of this one.
            voice.tick(now, out);
            if !voice.is_idle() {
                return;
            }
        }
        // Repeating the answer gives it no more time.
        if choice.until.is_some() {
            return;
        }
        choice.answer_at = now;
        choice.until = Some(now + minutes * 60.0);
        if !choice.stays {
            let place = choice.place;
            self.give_way(place, now);
        }
    }

    /// On the island a player who stays need not ask.
    pub fn sees_beginner(&mut self, place: Option<Position>, now: f64) {
        let Some(place) = place else { return };
        let about = self.beginner.filter(|(at, _, seen)| *at == place && now - seen < GONE_AFTER_SECONDS);
        let since = about.map_or(now, |(_, since, _)| since);
        self.beginner = Some((place, since, now));
        let thinking = self.decision.as_ref().is_some_and(|choice| choice.until.is_none());
        if !thinking && now - since >= STAYS_SECONDS && self.gave_way_at.is_none_or(|at| at < since) {
            self.give_way(place, now);
        }
    }

    pub(super) fn give_way(&mut self, place: Position, now: f64) {
        self.gave_way_at = Some(now);
        self.leaves(place, now);
    }

    /// Goes without having been asked by anybody.
    pub(super) fn leaves(&mut self, place: Position, now: f64) {
        self.asked_away = Some(place);
        if self.friend.is_some() {
            self.goes_since.get_or_insert(now);
        }
    }

    /// From the moment it is asked, neither a fight nor a theft, even if it stays.
    pub fn gives_way(&self, now: f64, minutes: f64) -> bool {
        self.gave_way_at.is_some_and(|at| now - at < minutes * 60.0)
            || self.decision.as_ref().is_some_and(|choice| choice.until.is_none_or(|until| now < until))
    }

    /// Whether this monster is another real player's: its body is not the bot's.
    pub fn is_theirs(&self, id: u32) -> bool {
        self.theirs.contains(&id)
    }

    /// Whether the bot is about to say yes to somebody.
    pub fn begins(&self, now: f64) -> bool {
        self.asked.as_ref().is_some_and(|asked| asked.verdict == Verdict::Yes && now >= asked.answer_at)
    }

    /// Somebody struck a monster: worth knowing when it is the one the bot is with.
    pub fn struck(&mut self, by: &str, whom: &str, now: f64) {
        if let Some(friend) = self.friend.as_mut().filter(|friend| friend.name.eq_ignore_ascii_case(by)) {
            friend.strikes = Some((whom.to_lowercase(), now));
        }
    }

    pub fn on_events(
        &mut self,
        events: &[Event],
        scene: &Scene,
        people: &mut People,
        voice: &mut Voice,
        rng: &mut Rng,
    ) {
        self.listening(events.iter().enumerate(), scene, people, voice, rng, &mut Hearings::new());
    }

    pub(super) fn listening<'a>(
        &mut self,
        events: impl Iterator<Item = (usize, &'a Event)>,
        scene: &Scene,
        people: &mut People,
        voice: &mut Voice,
        rng: &mut Rng,
        hearings: &mut Hearings,
    ) -> bool {
        let mut asked_to_leave = false;
        for (i, event) in events {
            if let Event::CreatureMoved { id, from, to } = event {
                let world = scene.around.world;
                if world.pos.is_some_and(|here| to.is_adjacent(here) && from.z == here.z && from.distance(here) > 1)
                    && world.creatures.get(id).is_some_and(|c| c.kind == CreatureKind::Monster)
                {
                    self.closing = Some((*id, scene.now));
                }
            }
            if let Event::Heard { speaker, class, text, pos, .. } = event {
                let line = hearings.get_mut(&i);
                voice.answering(line.as_deref().map(Line::link), |voice| {
                    self.hear(speaker, *class, text, *pos, scene, people, voice, rng, line, &mut asked_to_leave);
                });
            }
            if matches!(event, Event::Died) {
                if let Some(friend) = self.friend.take() {
                    let with = format!("in the company of {}", friend.name);
                    people.tell_for_good(Story::from(format!("dies {with}")).in_log(format!("died {with}")), scene.now);
                }
                self.asked = None;
            }
        }
        asked_to_leave
    }

    #[allow(clippy::too_many_arguments)]
    fn hear(
        &mut self,
        speaker: &str,
        class: ot_game::Voice,
        text: &str,
        pos: Option<Position>,
        scene: &Scene,
        people: &mut People,
        voice: &mut Voice,
        rng: &mut Rng,
        mut line: Option<&mut Line>,
        asked_to_leave: &mut bool,
    ) {
        use ot_game::Voice as Way;
        let world = scene.around.world;
        let Some(me) = world.me() else { return };
        if !matches!(class, Way::Private | Way::Say | Way::Yell) {
            return;
        }
        // Another bot wants to hunt together: this is the question.
        let question = scene.bands.borrow().question(scene.around.owner);
        if let Some((_, meet)) = question.filter(|(by, _)| class == Way::Private && by.eq_ignore_ascii_case(speaker)) {
            self.consider(speaker, None, Some(meet), 0, true, scene, people, rng);
            return;
        }
        // Bots do not send each other about.
        if speaker.eq_ignore_ascii_case(&me.name) || scene.bots.contains(&speaker.to_lowercase()) {
            return;
        }
        let friend = self.friend.as_ref().is_some_and(|friend| friend.name.eq_ignore_ascii_case(speaker));
        let privately = class == Way::Private;
        let players = || world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.id != me.id);
        let others: Vec<String> = players().map(|c| c.name.clone()).collect();
        let (said, named) = without_name(&words_of(text), &me.name, &others);
        let said = without_kindness(&said, scene.defs);
        // Meant for somebody else by name.
        let others_name = |other: &String| !other.eq_ignore_ascii_case(speaker) && without_name(&said, other, &[]).1;
        if !named && !privately && others.iter().any(others_name) {
            return;
        }
        // With no name each bot that hears the request decides for itself, even when
        // the player is just out of sight.
        let known = by_name(world, speaker);
        let player = known.is_some() || !world.visible_creatures().any(|c| c.name.eq_ignore_ascii_case(speaker));
        let from = pos.or(known.map(|c| c.pos));
        let hears = from.is_some_and(|at| at.z == me.pos.z && at.distance(me.pos) <= HEARS_TILES);
        let asks = asks_to_go(&said, &scene.defs.tongues).filter(|_| player && (named || privately || friend || hears));
        if asks.is_some() {
            *asked_to_leave = true;
            if world.rules.daily_restart.is_some() {
                people.asked_today.insert(speaker.to_lowercase());
            }
        }
        if let (Some(_), Some(line)) = (asks, line.as_deref_mut()) {
            line.request("asks to leave");
        }
        if let Some(tongue) = asks.filter(|_| friend || scene.ground.is_some()) {
            let lines = &scene.defs.tongues[tongue];
            let place = scene.ground.unwrap_or(me.pos);
            if friend {
                self.decision = None;
                people.tell(Story::asked_to_leave(speaker, "goes"), scene.now);
                self.give_way(place, scene.now);
                self.part(&lines.bye, "was told they can go", scene, people, voice, rng);
                return;
            }
            let before = self
                .decision
                .as_ref()
                .filter(|choice| choice.until.is_none_or(|until| choice.place == place && scene.now < until));
            let (stays, until) = if let Some(choice) = before {
                if choice.until.is_none() || scene.now - choice.answer_at < SAYS_IT_GOES_AGAIN_SECONDS {
                    if let Some(line) = line {
                        line.reason(if choice.until.is_none() { Outcome::Busy } else { Outcome::Silent });
                    }
                    return;
                }
                (choice.stays, choice.until)
            } else {
                let chance = scene.defs.stays * (2.0 * scene.brave - 1.0).max(0.0);
                let stays = chance > 0.0 && rng.chance(chance);
                let does = if stays { "stays" } else { "goes" };
                people.tell(Story::asked_to_leave(speaker, does), scene.now);
                (stays, None)
            };
            let words = if stays { &lines.stays } else { &lines.goes };
            let (least, most) = scene.defs.thinks_seconds;
            let answer_at = scene.now + rng.range(least, most);
            let reply = reply(words, speaker, privately, voice, rng);
            let hearing = line.and_then(|line| {
                if reply.is_some() {
                    Some(line.expecting(false))
                } else {
                    line.reason(Outcome::Silent);
                    None
                }
            });
            self.decision = Some(Decision { hearing, place, stays, reply, answer_at, until });
            return;
        }
        let said = without_anger(&said, scene.defs);
        let open = !scene.defs.speaks_of_bots(&said);
        let order = |tongue: &Tongue| {
            let orders = [
                (Order::Leave, &tongue.leave, friend),
                (Order::Wait, &tongue.wait, friend && open),
                (Order::Follow, &tongue.follow, friend && open),
                (Order::Help, &tongue.help, friend),
                (Order::Come, &tongue.come, !friend && open),
                // "Follow me" asks a stranger along as well. (One server's filter
                // blocks every line with "come" in it.)
                (Order::Come, &tongue.follow, !friend && open),
            ];
            let order =
                orders.into_iter().find(|(_, phrases, open)| *open && means(&said, phrases)).map(|(o, ..)| o)?;
            // "Don't leave me" is no order to leave.
            let denied =
                tongue.not.iter().map(|not| words_of(not)).any(|not| said.windows(not.len().max(1)).any(|w| w == not));
            (!(denied && matches!(order, Order::Leave | Order::Come))).then_some(order)
        };
        // The language they used before goes first: some words mean something in both.
        let before = self.friend.as_ref().filter(|_| friend).map_or(0, |friend| friend.tongue);
        let tongues = &scene.defs.tongues;
        let first = tongues.get(before).and_then(|tongue| Some((before, order(tongue)?)));
        let any = || tongues.iter().enumerate().find_map(|(i, tongue)| Some((i, order(tongue)?)));
        let Some((tongue, order)) = first.or_else(any) else { return };
        if let Some(line) = line.as_deref_mut() {
            match order {
                Order::Come => line.request("asks to hunt together"),
                Order::Leave => line.request("ends the company"),
                _ => line.reason(Outcome::Order),
            }
        }
        if order == Order::Come {
            let there = by_name(world, speaker);
            // Without a name it must be clear who is meant.
            let alone = there.is_some_and(|them| {
                let near = |at: Position| at.z == them.pos.z && at.distance(them.pos) <= MEANT_TILES;
                near(me.pos) && players().filter(|c| c.id != them.id && near(c.pos)).count() == 0
            });
            if named || privately || alone {
                self.consider(speaker, None, None, tongue, privately, scene, people, rng);
                if let (Some(line), Some(asked)) = (line, &mut self.asked) {
                    if asked.name.eq_ignore_ascii_case(speaker) {
                        asked.replies.push(line.expecting(false));
                    } else {
                        line.reason(Outcome::Busy);
                    }
                }
            } else if let Some(line) = line {
                line.reason(Outcome::Elsewhere);
            }
            return;
        }
        let Some(friend) = self.friend.as_mut() else { return };
        friend.tongue = tongue;
        let lines = &tongues[tongue];
        match order {
            Order::Leave => self.part(&lines.bye, "was told they can go", scene, people, voice, rng),
            Order::Wait => {
                friend.waits_at = world.pos;
                people.tell(format!("waits for {speaker}"), scene.now);
                say(&lines.ok, speaker, privately, voice, rng, scene.now);
            }
            Order::Follow => {
                if friend.waits_at.take().is_some() {
                    people.tell(format!("follows {speaker} again"), scene.now);
                    say(&lines.ok, speaker, privately, voice, rng, scene.now);
                }
            }
            Order::Help => (friend.waits_at, friend.help_until) = (None, scene.now + HELP_SECONDS),
            Order::Come => {}
        }
    }

    /// Somebody asked the bot along: yes or no, decided once, said after a moment.
    #[allow(clippy::too_many_arguments)]
    fn consider(
        &mut self,
        name: &str,
        party: Option<u32>,
        meet: Option<Position>,
        tongue: usize,
        privately: bool,
        scene: &Scene,
        people: &mut People,
        rng: &mut Rng,
    ) {
        if let Some(asked) = self.asked.as_mut() {
            // They ask twice, or say it and invite as well.
            if asked.name.eq_ignore_ascii_case(name) {
                asked.party = asked.party.or(party);
            }
            return;
        }
        let standing = people.standing(name);
        let (shy, outgoing) = scene.defs.sociable;
        // Yesterday counts: whoever wronged the bot goes alone, and a friend or a
        // regular partner always hears a yes.
        let grudge = standing.tie.grudge();
        let chance = if grudge || standing.hurt > standing.helped {
            0.0
        } else if standing.tie.good() || standing.helped > 0 {
            1.0
        } else {
            shy + (outgoing - shy) * scene.social.clamp(0.0, 1.0)
        };
        let verdict = if self.friend.is_some() {
            Verdict::Taken
        } else if !scene.spent && chance > 0.0 && people.chooses(name, "go along", chance, rng, scene.now) {
            Verdict::Yes
        } else {
            Verdict::No
        };
        self.asked = Some(Asked {
            replies: Vec::new(),
            name: name.to_string(),
            party,
            meet,
            tongue,
            privately,
            verdict,
            grudge,
            answer_at: scene.now + rng.range(0.8, 2.5),
            asked_at: scene.now,
            said_later: false,
        });
    }

    fn part(
        &mut self,
        lines: &[String],
        why: &str,
        scene: &Scene,
        people: &mut People,
        voice: &mut Voice,
        rng: &mut Rng,
    ) {
        self.goes_since = None;
        let Some(friend) = self.friend.take() else { return };
        // Out of earshot it is said in private.
        let here = scene.around.world.pos;
        let near = by_name(scene.around.world, &friend.name)
            .is_some_and(|c| here.is_some_and(|here| here.z == c.pos.z && here.distance(c.pos) <= 7));
        say(lines, &friend.name, !near, voice, rng, scene.now);
        people.tell_for_good(format!("leaves {}: {why}", friend.name), scene.now);
        scene.bands.borrow_mut().leave(scene.around.owner);
        self.parted = true;
    }

    /// Answers, follows, fights and leaves. Returns what the bot is doing when it
    /// goes along with somebody; `None` leaves the body to its own plans.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        scene: &Scene,
        people: &mut People,
        voice: &mut Voice,
        reflexes: &mut Reflexes,
        mover: &mut Mover,
        pack: &Pack,
        rng: &mut Rng,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let world = scene.around.world;
        let (now, here, me) = (scene.now, world.pos?, world.me()?);
        if std::mem::take(&mut self.parted) {
            reflexes.stand_down(mover, out);
        }
        self.see_invitations(scene, people, rng, out);
        self.leave_the_party(scene, me.party_shield, out);
        self.answer(scene, people, voice, rng, out);
        self.friend.as_ref()?;
        let friend = self.friend.as_mut()?;
        let lines = scene.defs.tongues.get(friend.tongue).cloned().unwrap_or_default();
        let them = by_name(world, &friend.name);
        if let Some(them) = them {
            (friend.seen, friend.seen_at) = (them.pos, now);
            friend.asked_where = false;
            friend.went = (them.pos.z != here.z).then_some(them.pos);
            if reflexes.players_attacking(world, now).contains(&them.id) {
                self.part(&[], "they attacked", scene, people, voice, rng);
                return None;
            }
        }
        if friend.band && !scene.bands.borrow().follows(scene.around.owner) {
            self.part(&lines.bye, "the hunt together is over", scene, people, voice, rng);
            return None;
        }
        // It does not come along to where a real player has just asked it to leave.
        let leads_to = scene.bands.borrow().goes_with(scene.around.owner).and_then(|(ground, _)| ground);
        let leads_to = leads_to.and_then(|i| scene.around.knowledge.grounds.get(i));
        let kept_out = leads_to.is_some_and(|ground| {
            scene.around.claims.borrow().keeps_away_from(ground.center, ground.radius, scene.around.owner)
        });
        if friend.band && kept_out && self.goes_since.is_none() {
            self.part(&lines.bye, "was asked to keep away from there", scene, people, voice, rng);
            return None;
        }
        let gone_for = now - friend.seen_at;
        let quiet = scene.at_me.is_empty();
        if gone_for > scene.defs.wait_for_seconds {
            self.part(&lines.bye, "lost sight of them", scene, people, voice, rng);
            return None;
        }
        if (quiet && (now > friend.until || scene.spent)) || scene.must_leave {
            let why = if scene.spent { "has nothing left to go on with" } else { "has to go" };
            self.part(&lines.must_go, why, scene, people, voice, rng);
            return None;
        }
        let name = friend.name.clone();
        let them = them.filter(|c| c.pos.z == here.z);
        if let Some(them) = them {
            // Theirs may be the health that matters more.
            let below = nature::sees_need_below(scene.defs.heal_below, scene.social);
            let hurt = f64::from(them.health_percent) < below * 100.0;
            if hurt
                && them.health_percent > 0
                && them.pos.distance(here) <= 1
                && reflexes.may_aid(pack, people, them, scene.bots.contains(&name.to_lowercase()), Aid::Potion, now)
            {
                let potion = spare_potion(world, scene.potions, pack);
                if let Some(potion) = potion.filter(|_| reflexes.ready(Sight::Friend(them.id), world, now)) {
                    out.push(Deed::UseOnCreature { from: Place::Anywhere, item_id: potion, creature_id: them.id });
                    reflexes.aided(pack, them.id, Aid::Potion, now + POTION_PAUSE_SECONDS);
                    people.tell_for_good(Topic::Help.story(format!("gives {name} a potion")), now);
                }
            }
        }
        // What other real players fight is left to them here too. Whom the bot goes along
        // with it helps, of course.
        let others = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.pos.z == here.z);
        let strangers = others.filter(|c| c.id != me.id && !c.name.eq_ignore_ascii_case(&name));
        let real = strangers.filter(|c| !scene.bots.contains(&c.name.to_lowercase()));
        let real: Vec<Position> = real.map(|c| c.pos).collect();
        self.theirs = self.own_fights.theirs(world, &real, reflexes.target());
        // Asked to leave, it ends its fight, takes what is its own and goes.
        let ends = |id: &u32| Some(*id) == reflexes.target() || scene.at_me.contains(id);
        let in_sight = self.beginner.is_some_and(|(.., seen)| seen == now);
        let turn = |id| reflexes.turn(world, id, now).filter(|_| !in_sight || ends(&id));
        let foe = foe(scene, friend, them, here, reflexes.target(), &self.theirs, &turn);
        let foe = foe.filter(|id| self.goes_since.is_none() || ends(id));
        if let Some(since) = self.goes_since {
            if now - since > nature::goes_within_seconds(scene.lazy) || (foe.is_none() && !pack.has_bodies()) {
                self.part(&[], "is leaving the place", scene, people, voice, rng);
                return None;
            }
        }
        let front = them.filter(|c| {
            friend.band
                && self.goes_since.is_none()
                && c.health_percent > 0
                && c.pos.distance(here) <= FIGHT_TILES
                && scene.bands.borrow().behind_a_knight(scene.around.owner)
                && super::reflexes::fighting_reach(world) > 1
        });
        let aim = foe.and_then(|id| world.creatures.get(&id));
        let close = front.and_then(|_| {
            let bands = scene.bands.borrow();
            let mate = bands.mate(scene.around.owner)?;
            let rush = self.closing.filter(|(_, at)| now - at < 1.0).map(|(id, _)| id);
            super::reflexes::monsters_around(world).find(|c| {
                let runs_at_me =
                    Some(c.id) == rush && scene.around.knowledge.beast(&c.name).is_some_and(|b| b.worst_hit > 0);
                !self.theirs.contains(&c.id) && (mate.bitten_by.contains(&c.id) || runs_at_me)
            })
        });
        let wait = quiet
            && close.is_none()
            && reflexes.target().is_none()
            && front.zip(aim).is_some_and(|(leader, beast)| leader.pos.distance(beast.pos) > 1);
        if !wait {
            friend.waiting_since = None;
        } else if now - *friend.waiting_since.get_or_insert(now) < LET_THROUGH_SECONDS {
            mover.stop();
            return Some(format!("letting {name} go first"));
        }
        let fighting = foe.and_then(|id| reflexes.engage(id, &scene.around, mover, now, out));
        if fighting.is_none() && reflexes.target().is_some() {
            reflexes.stand_down(mover, out);
        }
        let target = reflexes.target().and_then(|id| world.creatures.get(&id)).or(aim);
        let clear = target.is_some_and(|c| super::hunting::can_hit(world, here)(c.pos));
        let retreat = now >= self.next_retreat && (!clear || !quiet);
        let step = front.zip(close).filter(|_| retreat).and_then(|(leader, threat)| {
            behind(world, mover, here, leader.pos, threat.pos, target.unwrap_or(threat).pos)
        });
        if let Some(to) = step {
            mover.go(to, 0, now);
            self.next_retreat = now + 3.0;
        }
        if let Some(what) = fighting {
            let begun = foe.filter(|id| reflexes.target() == Some(*id));
            if let Some(id) = begun.filter(|id| !self.theirs.contains(id)) {
                self.own_fights.begin(id);
            }
            if them.is_some() && begun.is_some() && !std::mem::replace(&mut friend.hunted, true) {
                people.hunts_with(&name, now);
            }
            return Some(format!("with {name}: {what}"));
        }
        if step.is_some() {
            return Some(format!("stepping back behind {name}"));
        }
        if self.goes_since.is_some() {
            return Some(format!("with {name}: taking what is its own"));
        }
        if friend.waits_at.is_some() {
            // Waiting for somebody means that they may be gone for a while.
            friend.seen_at = friend.seen_at.max(now - scene.defs.wait_for_seconds / 2.0);
            if std::mem::take(&mut friend.walks) {
                mover.stop();
            }
            return Some(format!("with {name}: waiting where they said"));
        }
        // While it can walk back for its share, following would keep restarting that walk.
        let close_enough = if friend.band && quiet && scene.bodies_left { band::BEHIND_TILES } else { KEEP_TILES };
        // Where to: up to them; or, when they are gone, to where they were last
        // seen, or through the passage by which they left.
        let meeting = scene.bands.borrow().meeting(scene.around.owner);
        let (to, near) = match (them, meeting) {
            (Some(them), _) if them.pos.distance(here) <= close_enough => {
                (friend.said_no_way, friend.failed) = (false, 0);
                if std::mem::take(&mut friend.walks) {
                    mover.stop();
                }
                return Some(format!("with {name}: at their side"));
            }
            (Some(them), _) => (them.pos, KEEP_TILES),
            (None, Some(meet)) => (meet, KEEP_TILES),
            (None, _) => {
                // Keep the exit as the destination after crossing. Turning straight
                // back would put the two on opposite floors again.
                let seen = friend.seen;
                let to = *friend.went.get_or_insert_with(|| {
                    if here.z == seen.z {
                        passage(scene.around.knowledge, seen).unwrap_or(seen)
                    } else {
                        seen
                    }
                });
                (to, if to == seen && to.z != here.z { KEEP_TILES } else { 0 })
            }
        };
        if gone_for > ASK_WHERE_SECONDS && !std::mem::replace(&mut friend.asked_where, true) {
            say(&lines.lost, &name, true, voice, rng, now);
        }
        if friend.walks && matches!(mover.state(), MoveState::Failed(_)) {
            friend.walk_again_at = now + WALK_AGAIN_SECONDS;
            mover.stop();
            friend.failed += 1;
            // Once or twice, somebody was only in the way.
            if friend.failed >= WALKS_TO_GIVE_UP && !std::mem::replace(&mut friend.said_no_way, true) {
                say(&lines.no_way, &name, true, voice, rng, now);
                people.tell(format!("finds no way to where {name} went"), now);
                if meeting.is_some() {
                    self.part(&[], "cannot reach the meeting", scene, people, voice, rng);
                    return None;
                }
            }
        }
        let there = here.z == to.z && here.distance(to) <= near;
        let bound = mover.goal().is_some_and(|goal| goal.z == to.z && goal.distance(to) <= u32::from(near > 0));
        if !there && !bound && now >= friend.walk_again_at {
            mover.go(to, near, now);
            friend.walks = true;
        }
        Some(format!("with {name}: {}", if them.is_some() { "following" } else { "looking for them" }))
    }

    /// An invitation to a party is a question too, or its answer to a yes.
    fn see_invitations(&mut self, scene: &Scene, people: &mut People, rng: &mut Rng, out: &mut Vec<Deed>) {
        let world = scene.around.world;
        if scene.defs.tongues.is_empty() {
            return;
        }
        let inviting: Vec<(u32, String)> = world
            .visible_creatures()
            .filter(|c| c.kind == CreatureKind::Player && c.party_shield == PartyMark::Inviting)
            .map(|c| (c.id, c.name.clone()))
            .collect();
        self.considered.retain(|id| inviting.iter().any(|(inviting, _)| inviting == id));
        for (id, name) in inviting {
            let with_them = self.with().is_some_and(|with| with.eq_ignore_ascii_case(&name));
            if scene.bots.contains(&name.to_lowercase())
                && (!with_them || !scene.bands.borrow().follows_leader(scene.around.owner, &name))
            {
                continue;
            }
            // Do not spend the new companion's invitation on the old party.
            if with_them && world.me().is_some_and(|me| in_a_party(me.party_shield)) {
                self.considered.remove(&id);
                continue;
            }
            if !self.considered.insert(id) {
                continue;
            }
            if with_them {
                out.push(Deed::PartyJoin(id));
                people.tell(format!("joins the party of {name}"), scene.now);
            } else {
                self.consider(&name, Some(id), None, 0, false, scene, people, rng);
            }
        }
    }

    fn leave_the_party(&mut self, scene: &Scene, mark: PartyMark, out: &mut Vec<Deed>) {
        let owner = scene.around.owner;
        let bands = scene.bands.borrow();
        let world = scene.around.world;
        // A companion who has gone out of sight keeps the last shield we saw.
        let together = |name: &str, inviting: bool| {
            by_name(world, name)
                .or_else(|| {
                    world
                        .creatures
                        .values()
                        .find(|c| c.kind == CreatureKind::Player && c.name.eq_ignore_ascii_case(name))
                })
                .is_some_and(|c| in_a_party(c.party_shield) || (inviting && c.party_shield == PartyMark::Invited))
        };
        if !in_a_party(mark)
            || (bands.meeting(owner).is_some() && bands.against(owner).is_some())
            || self.with().is_some_and(|name| together(name, false))
            || (bands.leads(owner) && bands.members(owner).iter().any(|(_, name)| together(name, true)))
        {
            self.leave_party_after = self.leave_party_after.max(scene.now + 2.0);
            return;
        }
        if scene.now >= self.leave_party_after && !world.conditions.has(ot_game::Condition::InAFight) {
            out.push(Deed::PartyLeave);
            self.leave_party_after = scene.now + LEAVE_PARTY_EVERY;
        }
    }

    fn answer(&mut self, scene: &Scene, people: &mut People, voice: &mut Voice, rng: &mut Rng, out: &mut Vec<Deed>) {
        let now = scene.now;
        let Some(asked) = self.asked.as_mut().filter(|asked| now >= asked.answer_at) else { return };
        let lines = scene.defs.tongues.get(asked.tongue).cloned().unwrap_or_default();
        let (name, privately) = (asked.name.clone(), asked.privately);
        if asked.verdict == Verdict::Yes && scene.busy {
            // What it is in the middle of comes first, but not for ever.
            if !std::mem::replace(&mut asked.said_later, true) {
                voice.answering(asked.replies.clone(), |v| say(&lines.later, &name, privately, v, rng, now));
            }
            if now - asked.asked_at > LATER_SECONDS {
                if asked.meet.is_some() {
                    scene.bands.borrow_mut().answer(scene.around.owner, false);
                }
                self.asked = None;
            }
            return;
        }
        let Some(asked) = self.asked.take() else { return };
        if asked.meet.is_some() {
            let yes = asked.verdict == Verdict::Yes;
            // Too late: they have gone without it.
            if !scene.bands.borrow_mut().answer(scene.around.owner, yes) && yes {
                return;
            }
        }
        let respond = |words: &[String], private| {
            if words.is_empty() {
                for reply in &asked.replies {
                    reply.missed(if asked.grudge { Outcome::Grudge } else { Outcome::Silent });
                }
            }
            voice.answering(asked.replies, |v| say(words, &name, private, v, rng, now));
        };
        match asked.verdict {
            Verdict::Taken => {
                let with = self.with().map(first_name).unwrap_or("somebody").to_string();
                let lines: Vec<String> = lines.taken.iter().map(|line| line.replace("{name}", &with)).collect();
                respond(&lines, privately);
            }
            Verdict::No => {
                let cold = asked.grudge && !lines.never.is_empty();
                respond(if cold { &lines.never } else { &lines.no }, privately);
                let why = if asked.grudge { ": there is a grudge between them" } else { "" };
                people.tell(format!("does not go along with {name}{why}"), now);
            }
            Verdict::Yes => {
                let there = by_name(scene.around.world, &name).map(|them| them.pos).or(asked.meet);
                let Some(there) = there else {
                    // Asked from afar: it cannot know where they are.
                    respond(&lines.lost, true);
                    return;
                };
                respond(&lines.yes, privately);
                if let Some(id) = asked.party {
                    if scene.around.world.me().is_some_and(|me| in_a_party(me.party_shield)) {
                        self.considered.remove(&id);
                    } else {
                        out.push(Deed::PartyJoin(id));
                    }
                }
                let (short, long) = scene.defs.stay_minutes;
                let stays = (short + (long - short) * scene.patient.clamp(0.0, 1.0)) * rng.range(0.9, 1.1);
                people.tell_for_good(format!("goes along with {name}"), now);
                self.friend = Some(Friend {
                    name,
                    band: asked.meet.is_some(),
                    tongue: asked.tongue,
                    // A hunt together ends when its leader says so.
                    until: if asked.meet.is_some() { f64::INFINITY } else { now + stays * 60.0 },
                    waits_at: None,
                    seen: there,
                    // The walk to where they meet takes its time.
                    seen_at: if asked.meet.is_some() { now + MEET_SECONDS } else { now },
                    asked_where: false,
                    said_no_way: false,
                    hunted: false,
                    failed: 0,
                    went: None,
                    walk_again_at: 0.0,
                    walks: false,
                    help_until: 0.0,
                    strikes: None,
                    waiting_since: None,
                });
            }
        }
    }
}

/// Picks one of the lines and says it, to everybody around or to one alone.
/// Whether there was something to say, and the bot is about to say it.
pub fn say(lines: &[String], to: &str, privately: bool, voice: &mut Voice, rng: &mut Rng, now: f64) -> bool {
    reply(lines, to, privately, voice, rng).is_some_and(|speech| voice.say(speech, now, rng))
}

fn reply(lines: &[String], to: &str, privately: bool, voice: &Voice, rng: &mut Rng) -> Option<Speech> {
    let lines: Vec<String> = lines.iter().map(|line| line.replace("{name}", first_name(to))).collect();
    let lines: Vec<String> = lines.into_iter().filter(|line| voice.allowed(line)).collect();
    let text = rng.pick(&lines).cloned()?;
    Some(if privately { Speech::Private { to: to.to_string(), text } } else { Speech::Say(text) })
}

/// The passage somebody seen last at `at` must have taken: where it comes out.
fn passage(knowledge: &Knowledge, at: Position) -> Option<Position> {
    let near = knowledge.links().filter(|link| link.at.z == at.z && link.at.distance(at) <= 1);
    near.min_by_key(|link| link.at.distance(at)).map(|link| link.to)
}

/// One step towards a clear shot from behind the fighter.
fn behind(
    world: &World,
    mover: &Mover,
    here: Position,
    front: Position,
    beast: Position,
    target: Position,
) -> Option<Position> {
    let reach = super::reflexes::fighting_reach(world);
    if !here.is_adjacent(beast) {
        return None;
    }
    let back = reach.saturating_sub(1).min(KEEP_TILES) as i32;
    let away = |a: u16, b: u16| (i32::from(a) - i32::from(b)).signum() * back;
    let best = front.offset(away(front.x, beast.x), away(front.y, beast.y))?;
    ot_game::Direction::ALL
        .into_iter()
        .filter_map(|dir| here.step(dir))
        .filter(|p| mover.may_step(*p) && world.standable(*p))
        .filter(|p| !super::hunting::feared(mover.fears(), *p) || super::hunting::feared(mover.fears(), here))
        .filter(|p| !world.visible_creatures().any(|c| c.kind == CreatureKind::Monster && c.pos.is_adjacent(*p)))
        .filter(|p| p.distance(target) <= reach && world.clear_shot(*p, target))
        .min_by_key(|p| (p.distance(best), p.distance(front).abs_diff(KEEP_TILES)))
}

/// What to fight: what bites them first when they are badly hurt; else what they
/// fight, what is at them, and what is at the bot itself. Those whose `turn` it is
/// come first; nothing that has none.
fn foe(
    scene: &Scene,
    friend: &Friend,
    them: Option<&Creature>,
    here: Position,
    target: Option<u32>,
    theirs: &[u32],
    turn: &dyn Fn(u32) -> Option<(bool, u64)>,
) -> Option<u32> {
    if scene.harmless {
        return None;
    }
    let (world, knowledge, now) = (scene.around.world, scene.around.knowledge, scene.now);
    let monsters = || {
        let there = world.visible_creatures().filter(|c| c.pos.z == here.z && !knowledge.is_safe(c.pos));
        there.filter(|c| c.kind == CreatureKind::Monster && c.health_percent > 0 && turn(c.id).is_some())
    };
    let at_me =
        || monsters().filter(|c| scene.at_me.contains(&c.id)).min_by_key(|c| (turn(c.id), Some(c.id) != target, c.id));
    let Some(them) = them.filter(|them| them.pos.distance(here) <= FIGHT_TILES) else {
        return at_me().map(|c| c.id);
    };
    // Against what is at the bot it defends itself, whosever it is.
    let free = || monsters().filter(|c| !theirs.contains(&c.id));
    let near_them = || free().filter(|c| c.pos.distance(them.pos) <= FIGHT_TILES);
    let bites = |c: &&Creature| knowledge.beast(&c.name).is_none_or(|beast| beast.worst_hit > 0);
    let at_them = || {
        let biting = free().filter(|c| c.pos.distance(them.pos) <= 1).filter(bites);
        biting.min_by_key(|c| (turn(c.id), Some(c.id) != target, c.health_percent, c.id))
    };
    let below = nature::sees_need_below(HURT_SHARE, scene.social) * 100.0;
    let badly_hurt = || at_them().filter(|_| f64::from(them.health_percent) <= below);
    // One thing at a time, as long as it stays about and is not struck at for nothing.
    let current = || near_them().find(|c| Some(c.id) == target && matches!(turn(c.id), Some((_, 0))));
    let lately = friend.strikes.as_ref().filter(|(_, at)| now - at <= THEIR_FIGHT_SECONDS);
    let struck = || {
        let (what, _) = lately?;
        let struck = near_them().filter(|c| c.health_percent < 100 && what.ends_with(&c.name.to_lowercase()));
        struck.min_by_key(|c| (turn(c.id), c.pos.distance(them.pos), c.id))
    };
    let told = || {
        near_them()
            .filter(|_| now < friend.help_until)
            .filter(bites)
            .min_by_key(|c| (turn(c.id), c.pos.distance(them.pos), c.id))
    };
    // In this order. Whom it has been at for nothing comes after all the others.
    let candidates = [badly_hurt(), current(), struck(), at_them(), at_me(), told()];
    candidates.into_iter().flatten().min_by_key(|c| turn(c.id)).map(|c| c.id)
}

/// The helper uses the potion. Keep a reserve across all kinds it can use.
pub fn spare_potion(world: &World, kinds: &[super::reflexes::Potion], pack: &Pack) -> Option<u16> {
    let mut total = 0;
    let mut weakest = None;
    for potion in kinds.iter().filter(|p| p.fits(pack.vocation(), world.stats.level)) {
        let Some(id) = world.item_types().id_of(&potion.name) else { continue };
        let count: u32 = pack.at_hand(world).filter(|item| item.id == id).map(ot_game::Item::count).sum();
        if count > 0 {
            total += count;
            weakest = Some(id); // strongest first in the list
        }
    }
    weakest.filter(|_| total > OWN_POTIONS)
}

impl Brain {
    pub(super) fn answer_place(&mut self, now: f64, out: &mut Vec<Deed>) {
        let minutes = self.behavior.company.stay_away_minutes;
        self.company.answer_place(&mut self.voice, &mut self.rng, minutes, now, out);
        if let Some(place) = self.company.asked_away() {
            self.leave_place(place, now);
        }
    }

    pub(super) fn leave_place(&mut self, place: Position, now: f64) {
        let hold = std::time::Duration::from_secs_f64(self.behavior.company.stay_away_minutes * 60.0);
        self.shared.claims.borrow_mut().keep_away_from(place, self.shared.owner, hold);
        self.caught.goes();
        self.rescuer.was_asked_away(now);
    }

    pub(super) fn join_company(
        &mut self,
        world: &World,
        hunt: &Hunt,
        fight: &Fight<'_>,
        people: &mut People,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let Hunt { hunt_share, .. } = *hunt;
        let kit = hunt.stock.kit;
        let Fight { here, brave, harmless, .. } = *fight;
        let around = Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        let defs = &self.behavior.reflexes;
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
            let scene = Scene {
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
                bodies_left: self.behavior.pack.loot.is_some() && self.pack.has_bodies_of_its_own(),
                potions: defs.heal.as_ref().map_or(&[], |heal| heal.potions.as_slice()),
                now,
            };
            let (voice, mover, reflexes) = (&mut self.voice, &mut self.mover, &mut self.reflexes);
            self.company.tick(&scene, people, voice, reflexes, mover, &self.pack, &mut self.rng, out)
        };
        if leaves && self.company.with().is_none() {
            // Its time is up: whatever still lies here stays here.
            self.pack.leave_the_bodies(out);
        }
        match &self.behavior.pack.loot {
            // Between fights, and between blows, its share of the bodies.
            Some(loot) if company.is_some() && self.shared.bands.borrow().follows(self.shared.owner) => {
                let (knowledge, target) = (&self.shared.knowledge, self.reflexes.target());
                let hold = self.reflexes.remedy_pending(now);
                self.pack.watch(world, knowledge, target.filter(|id| !self.company.is_theirs(*id)), now);
                let (mover, rng) = (&mut self.mover, &mut self.rng);
                let beside = self.company.with().and_then(|name| by_name(world, name));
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
        }
    }

    pub(super) fn go_with_company(&mut self, doing: String, now: f64, out: &mut Vec<Deed>) {
        let goals = &self.behavior.goals;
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phrases(list: &[&str]) -> Vec<String> {
        list.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn a_shooter_steps_back_out_of_reach_with_a_clear_shot() {
        use crate::world::tests::ROD;
        let (mut world, _) = super::super::hunting::tests::scene(&[
            (0x1000_0002, "A", 101, 100, 100),
            (0x4000_0001, "Rat", 101, 101, 100),
        ]);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(ROD));
        let front = Position::new(101, 100, 7);
        let beast = Position::new(101, 101, 7);
        let mover = Mover::default();
        let step = behind(&world, &mover, world.pos.unwrap(), front, beast, beast).unwrap();
        assert!(step.y < front.y && step.distance(beast) > 1 && world.clear_shot(step, beast));
        let back = Position::new(99, 100, 7);
        assert_eq!(behind(&world, &mover, back, front, beast, beast), None);
        // Every step out of the bite would lose the shot at the other monster.
        let target = Position::new(103, 103, 7);
        assert_eq!(behind(&world, &mover, world.pos.unwrap(), front, beast, target), None);
        // The only free step is in range, but a corner would block the shot.
        let here = world.pos.unwrap();
        let target = Position::new(102, 100, 7);
        let corner = Position::new(99, 99, 7);
        world.tiles.retain(|p, _| !here.is_adjacent(*p) || [corner, beast, front].contains(p));
        assert!(world.clear_shot(here, target) && !world.clear_shot(corner, target));
        assert_eq!(behind(&world, &mover, here, front, beast, target), None);
    }

    #[test]
    fn a_knight_helps_with_great_potions_but_spends_a_weaker_one_first() {
        use crate::world::tests::{world, POTION};
        use ot_game::{Item, Slot};
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let defs = crate::brain::data::Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let potions = &defs.reflexes.heal.unwrap().potions;
        let mut world = world();
        let mut items = world.items().clone();
        items.set_name(11, "great health potion");
        world.set_items_for_tests(std::rc::Rc::new(items));
        world.stats.level = 80;
        let knight = Pack::of("knight");
        world.inventory[Slot::Belt] = Some(Item { id: 11, subtype: Some(4) });
        assert_eq!(spare_potion(&world, potions, &knight), Some(11));
        assert_eq!(spare_potion(&world, potions, &Pack::of("paladin")), None);
        world.inventory[Slot::Belt] = Some(Item { id: 11, subtype: Some(3) });
        assert_eq!(spare_potion(&world, potions, &knight), None);
        world.inventory[Slot::LeftHand] = Some(Item::new(POTION));
        assert_eq!(spare_potion(&world, potions, &knight), Some(POTION));
    }

    #[test]
    fn beside_its_leader_a_bot_leaves_alone_what_a_real_player_fights() {
        use crate::world::tests::{creature, world};
        use ot_game::Report;
        const LEADER: u32 = 0x1000_0002;
        const RAT: u32 = 0x4000_0001;
        let mut world = world();
        let all = [(LEADER, "Bot 2", 102, 100), (RAT, "Rat", 103, 50), (RAT + 1, "Rat", 99, 100)];
        for (id, name, x, percent) in all {
            let pos = Position::new(x, 100, 7);
            let add = Report::TileAdd { pos, stack_pos: 1, thing: creature(id, name, true, 0) };
            world.apply(add, 0.0, &mut Vec::new());
            world.apply(Report::CreatureHealth { id, percent }, 0.0, &mut Vec::new());
        }
        let here = world.pos.unwrap();
        let knowledge = crate::knowledge::Knowledge::default();
        let claims = RefCell::default();
        let around = Surroundings { world: &world, knowledge: &knowledge, claims: &claims, owner: 1 };
        let (defs, bots, bands) = (CompanyDefs::default(), HashSet::new(), RefCell::default());
        let friend = Friend {
            name: "Bot 2".into(),
            band: true,
            tongue: 0,
            until: 1000.0,
            waits_at: None,
            seen: here,
            seen_at: 0.0,
            asked_where: false,
            said_no_way: false,
            hunted: false,
            failed: 0,
            went: None,
            walk_again_at: 0.0,
            walks: false,
            help_until: 0.0,
            strikes: Some(("a rat".into(), 0.0)),
            waiting_since: None,
        };
        let chooses =
            |at_me: &[u32], theirs: &[u32], target: Option<u32>, turn: &dyn Fn(u32) -> Option<(bool, u64)>| {
                let scene = Scene {
                    around,
                    defs: &defs,
                    bots: &bots,
                    bands: &bands,
                    social: 0.5,
                    patient: 0.5,
                    lazy: 0.5,
                    busy: false,
                    spent: false,
                    harmless: false,
                    must_leave: false,
                    ground: Some(here),
                    brave: 0.5,
                    at_me,
                    bodies_left: false,
                    potions: &[],
                    now: 1.0,
                };
                let pick = |scene: &Scene| foe(scene, &friend, by_name(&world, "Bot 2"), here, target, theirs, turn);
                assert_eq!(pick(&Scene { harmless: true, ..scene }), None, "with nothing to fight with");
                pick(&scene)
            };
        let goes_for = |at_me: &[u32], theirs: &[u32]| chooses(at_me, theirs, None, &|_| Some((false, 0)));
        assert_eq!(goes_for(&[], &[]), Some(RAT), "it helps its leader");
        assert_eq!(goes_for(&[], &[RAT]), None, "a real player is at that one");
        assert_eq!(goes_for(&[RAT], &[RAT]), Some(RAT), "it defends itself all the same");
        // Two of them at the bot: it ends what it began, unless that leads nowhere.
        let after = |tried: u32| {
            let turn = move |id: u32| Some((false, u64::from(id == tried)));
            chooses(&[RAT, RAT + 1], &[RAT, RAT + 1], Some(RAT), &turn)
        };
        assert_eq!((after(RAT + 1), after(RAT)), (Some(RAT), Some(RAT + 1)));
        // The one beside its leader has had its turn, and there is one at the bot.
        let turn = |id: u32| Some((false, if id == RAT { 5 } else { 0 }));
        assert_eq!(chooses(&[RAT + 1], &[RAT + 1], Some(RAT), &turn), Some(RAT + 1));
        assert_eq!(chooses(&[], &[RAT + 1], Some(RAT), &turn), Some(RAT), "nobody else: on it goes");
        let ice = |id| Some((id == RAT, 0));
        assert_eq!(chooses(&[RAT + 1], &[RAT + 1], Some(RAT), &ice), Some(RAT + 1), "the rod first");
        assert_eq!(chooses(&[RAT], &[RAT], Some(RAT), &|_| None), None, "nor at one its weapon does nothing to");
    }

    #[test]
    fn whoever_has_agreed_to_leave_picks_no_fight_for_as_long_as_it_stays_away() {
        let mut company = Company::default();
        assert!(!company.gives_way(5.0, 20.0));
        company.gave_way_at = Some(10.0);
        assert!(company.gives_way(10.0, 20.0) && company.gives_way(1200.0, 20.0));
        assert!(!company.gives_way(1211.0, 20.0));
    }

    #[test]
    fn a_title_is_no_name() {
        assert_eq!([first_name("Lady Orwenna"), first_name("Ana Lind"), first_name("Old")], ["Orwenna", "Ana", "Old"]);
        let named = |text: &str| without_name(&words_of(text), "Old Brannoc", &["Old Tom".into()]).1;
        assert!(named("hi Brannoc") && named("old brannoc, come") && !named("an old man"));
    }

    #[test]
    fn a_phrase_counts_with_a_few_words_around_it_and_not_in_a_long_sentence() {
        let come = phrases(&["come", "come with me", "acompañame"]);
        let means = |text| means(&words_of(text), &come);
        assert!(means("come!") && means("Come here please") && means("hey, will you come with me to the cave"));
        assert!(means("acompáñame") && means("ACOMPANAME"), "accents or not");
        assert!(!means("where do you come from"));
        assert!(!means("welcome"), "whole words only");
    }

    #[test]
    fn a_first_name_will_do_unless_two_have_it() {
        let said = words_of("Aldric, come");
        assert_eq!(without_name(&said, "Aldric Vane", &[]), (words_of("come"), true));
        assert_eq!(without_name(&said, "Aldric Vane", &phrases(&["Aldric Poe"])), (said.clone(), false));
        let full = words_of("aldric vane come");
        assert_eq!(without_name(&full, "Aldric Vane", &phrases(&["Aldric Poe"])), (words_of("come"), true));
        assert!(!without_name(&said, "Mira Tallow", &[]).1);
    }

    #[test]
    fn the_shipped_words_are_told_apart_and_none_of_the_lines_is_filtered() {
        let text = include_str!("../../../../behavior/company.toml").to_string();
        let small = "[goal.rest]\nplan = \"rest\"\nscore = [{ input = \"always\" }]\n[plan.rest]\nsteps = [{ wait = [1, 2] }]\n";
        let blocked = phrases(&["com", "www"]);
        let behavior = crate::brain::data::Behavior::from_sources(
            &[("company.toml".into(), text), ("rest.toml".into(), small.into())],
            &blocked,
            crate::profile::rules(),
        )
        .unwrap();
        assert_eq!(behavior.company.tongues.len(), 2);
        assert_eq!(behavior.company.stays, 0.8);
        assert_eq!(behavior.company.thinks_seconds, (2.0, 7.0));
        assert_eq!(behavior.company.skull_seconds, (1.5, 5.0));
        let left = |text: &str| without_kindness(&words_of(text), &behavior.company);
        assert_eq!(left("good to see you"), Vec::<String>::new(), "no order to leave");
        assert_eq!(left("nice to see you, come with me"), words_of("come with me"));
        assert_eq!(left("see you"), words_of("see you"));
        let company = Company::default();
        let order = |text: &str| company.is_order("Player", &words_of(text), &behavior.company);
        assert!(!order("help me start") && !order("help me get started") && !order("ayudame a empezar"));
        assert!(order("help me") && order("ayudame"));
        for tongue in &behavior.company.tongues {
            assert_eq!(tongue.stays.len(), 6);
            for line in &tongue.stays {
                let said = left(line);
                assert_eq!(asks_to_go(&said, &behavior.company.tongues), None, "{line}");
                assert!(behavior.company.tongues.iter().all(|other| !means(&said, &other.leave)), "{line}");
            }
            for line in &tongue.leave {
                let said = words_of(line);
                assert!(!means(&said, &tongue.wait) && !means(&said, &tongue.follow), "{line}");
            }
            assert!(tongue.wait.iter().all(|line| !means(&words_of(line), &tongue.leave)));
        }
        let asks = |text: &str| asks_to_go(&words_of(text), &behavior.company.tongues);
        let english = [
            "can you leave",
            "could you leave please?",
            "please go",
            "leave pls",
            "this is my spot",
            "it's my spot!",
            "hey, this is my spot, can you leave please?",
            "leave me alone",
            "I'm hunting here",
            "go away",
            "sorry, i was here first",
            "can you hunt somewhere else?",
            "please go away",
            "can you go away?",
            "could you go somewhere else?",
            "can you go",
            "thief, please leave!",
            "leave, you thief",
            "that's my loot, go away!",
            "stop stealing and leave this spot please",
            "my loot! get out of here",
            "ladrón, please leave",
            "leave my loot alone and go away",
            "leave my loot alone and leave please",
            "what are you doing here, go away",
            "go away before I get angry",
            "I told you to go away",
            "get out of here you dirty thief",
        ];
        for line in english {
            assert_eq!(asks(line), Some(0), "{line}");
        }
        let spanish = [
            "puedes irte",
            "¿te puedes ir, por favor?",
            "me dejas este sitio",
            "este es mi sitio",
            "vete de aquí",
            "hola, estoy cazando aquí, ¿puedes irte?",
            "déjame solo",
            "busca otro sitio porfa",
            "ladrón, vete por favor",
            "¡vete, ladrón!",
            "deja de robar y vete de aquí",
            "ese loot es mío, ¿puedes irte?",
            "thief, vete por favor",
            "vete, that's my loot",
            "deja mi loot en paz y vete",
            "qué haces, vete de aquí ahora mismo",
        ];
        for line in spanish {
            assert_eq!(asks(line), Some(1), "{line}");
        }
        let others = [
            "lets go",
            "let's go!",
            "go left",
            "please go left",
            "go",
            "can you go left please",
            "dont leave",
            "please don't go",
            "i have to leave now",
            "can i leave?",
            "leave the loot",
            "leave my loot",
            "leave my loot alone",
            "lets go somewhere else",
            "we should hunt somewhere else",
            "don't leave me alone",
            "i want to get out of here",
            "did you leave this spot",
            "thief, leave my loot!",
            "please leave my body",
            "thief",
            "ladrón",
            "deja mi loot",
            "ladrón, leave my loot",
            "did he leave",
            "is this my spot?",
            "leave some for me",
            "what a nice spot",
            "can you help me",
            "please",
            "hi",
            "thanks",
            "when do you leave",
            "vamos",
            "no te vayas",
            "puedes irte a la izquierda",
            "ve a la izquierda",
            "me voy",
            "por favor",
            "donde estas cazando",
            "por que me dejas solo",
            "¿por qué puedes irte?",
            "que buen sitio",
        ];
        for line in others {
            assert_eq!(asks(line), None, "{line}");
        }
        // Nor is what one shouts at a thief an order to whoever goes along with them.
        let orders = |text: &str| {
            let said = without_anger(&words_of(text), &behavior.company);
            let any = |tongue: &Tongue| means(&said, &tongue.leave) || means(&said, &tongue.wait);
            behavior.company.tongues.iter().any(any)
        };
        for line in ["leave my loot", "leave my loot alone", "leave the loot!", "stop stealing", "deja mi loot"] {
            assert!(!orders(line), "{line}");
        }
        assert!(orders("you can go") && orders("thief, wait here") && orders("that was mine, bye"));
    }
}
