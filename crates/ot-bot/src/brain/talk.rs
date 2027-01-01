//! Small talk: a short answer to a simple question, and now and then a word to
//! somebody the bot knows, about what they have been through together or about its
//! own day. The lines are data (`behavior/talk.toml`); no model writes them.
//!
//! A line may hold facts, such as `{level}` or `{city}`. One that needs a fact the
//! bot does not have at that moment is not said. Nobody talks for ever: after a
//! few answers to the same person the bot leaves it at that for a while.

pub mod channel;

use super::company::{first_name, meant, without_name, words_of};
use super::temperament::People;
use super::{reactions, tree, Brain, Deed, STANDING_SECONDS};
use crate::day::talks::{Line, Outcome, Reply};
use crate::knowledge::Knowledge;
use crate::memory::What;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Creature, Event, World};
use anyhow::{bail, Result};
use ot_game::deed::Speech;
use ot_game::CreatureKind;
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// So long after the last word between them, a line without a name is still meant
/// for the other one.
const STILL_TALKING_SECONDS: f64 = 45.0;
/// Every bot near a player hears the same question within this time.
pub(crate) const SAME_QUESTION_SECONDS: u64 = 3;
/// After this long, a talk that went on for too many lines may begin again.
const FORGET_TALK_SECONDS: f64 = 600.0;
/// An answer that is so much overdue is not given any more.
const TOO_LATE_SECONDS: f64 = 5.0;
/// How far the bot looks for somebody else the speaker might mean.
const ALONE_TILES: u32 = 7;
const DAY_SECONDS: u64 = 86_400;

/// The numbers: who is talked to, how often, and how well the bot types.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TalkDefs {
    pub channel: channel::Limits,
    /// It looks round for somebody to talk to this often, in seconds.
    pub look_seconds: (f64, f64),
    pub within: u32,
    /// How likely it then says something, for a bot of average sociability: to a
    /// friend or partner, to anybody else, and how much less to another bot.
    pub friends: f64,
    pub strangers: f64,
    pub bots: f64,
    /// It does not begin with the same person again for this long.
    pub again_minutes: f64,
    /// So many answers to one person, then it is quiet for a while.
    pub answers: u32,
    pub answers_to_bots: u32,
    /// How likely a line about their shared past goes before any other.
    pub shared_past: f64,
    /// Seconds before it begins to type an answer.
    pub delay: (f64, f64),
    /// How likely a line has a slip of the finger in it, and how likely the bot
    /// then sets it right.
    pub slips: f64,
    pub corrects: f64,
    /// How likely it has a word for a remark it cannot make out.
    pub nods: f64,
    /// The languages, the usual one first.
    #[serde(default, rename = "language")]
    pub tongues: Vec<Tongue>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tongue {
    #[serde(default)]
    pub news: HashMap<channel::Kind, Vec<String>>,
    pub name: String,
    /// What to call today, yesterday, some days ago, and longer: `{ago}`.
    pub ago: [String; 4],
    /// What the bot is at, by its goal: `{doing}`.
    #[serde(default)]
    pub doing: HashMap<String, String>,
    /// To a question, by name or in the middle of a talk, that it cannot make out.
    #[serde(default)]
    pub unsure: Vec<String>,
    /// How a question begins. Few players type the question mark.
    #[serde(default)]
    pub asks: Vec<String>,
    /// A word that may stand before that: "so where is it".
    #[serde(default)]
    pub leads: Vec<String>,
    /// To any other line of that kind it cannot make out.
    #[serde(default)]
    pub nods: Vec<String>,
    #[serde(default, rename = "answer")]
    pub answers: Vec<Answer>,
    #[serde(default, rename = "word")]
    pub openers: Vec<Opener>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub hear: Vec<String>,
    /// One of these words anywhere, and no other answer will do.
    #[serde(default)]
    pub decides: Vec<String>,
    /// Advice a player can ask for in a crowd.
    #[serde(default)]
    pub game: bool,
    /// Needs a name or conversation, except for an exact public question.
    #[serde(default)]
    pub personal: bool,
    /// A short response to news, even without the teller's name.
    #[serde(default)]
    pub reaction: bool,
    /// Only on the beginners' island, where it wins a tie.
    #[serde(default)]
    pub beginners: bool,
    /// Only to somebody the bot remembers something of (`true`), or nothing
    /// (`false`). Without it to anybody.
    #[serde(default)]
    pub remembered: Option<bool>,
    pub say: Vec<String>,
    /// When none of the lines above have all their facts.
    #[serde(default)]
    pub fallback: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Opener {
    /// What they went through together, by its name in the memory ("hunted",
    /// "helped", ...). Without it the line is for anybody.
    #[serde(default)]
    pub about: Option<String>,
    pub say: Vec<String>,
}

impl TalkDefs {
    pub fn check(&self, longest: usize) -> Result<()> {
        let ordered = |(low, high): (f64, f64)| low >= 0.0 && high >= low && high <= 86_400.0;
        if !ordered(self.look_seconds) || !ordered(self.delay) || self.look_seconds.0 < 1.0 {
            bail!("`look_seconds` and `delay` are [least, most] in seconds");
        }
        let chances = [self.friends, self.strangers, self.bots, self.shared_past, self.slips, self.corrects, self.nods];
        if chances.iter().any(|chance| !(0.0..=1.0).contains(chance)) {
            bail!("chances are between 0 and 1");
        }
        if !(1.0..=1e6).contains(&self.again_minutes) {
            bail!("`again_minutes` is at least 1");
        }
        let c = &self.channel;
        let intervals =
            [c.join_seconds, c.fresh_seconds, c.between_minutes, c.gap_seconds, c.answer_seconds, c.quiet_seconds];
        if intervals.iter().any(|n| !(1..=DAY_SECONDS).contains(n)) || !(0.0..=1.0).contains(&c.react) {
            bail!("channel intervals must be positive and react between 0 and 1");
        }
        for tongue in &self.tongues {
            for (kind, lines) in &tongue.news {
                for line in lines {
                    if line.trim().is_empty()
                        || line.chars().count() > longest
                        || !kind.valid_line(line)
                        || line.chars().any(char::is_control)
                    {
                        bail!("{}: invalid news line {line:?}", tongue.name);
                    }
                }
            }
            let said =
                tongue.answers.iter().flat_map(|a| [&a.say, &a.fallback]).chain(tongue.openers.iter().map(|o| &o.say));
            for line in said.chain([&tongue.unsure, &tongue.nods]).flatten() {
                if line.trim().is_empty() || line.chars().count() > longest {
                    bail!("{}: a line must have between 1 and {longest} characters", tongue.name);
                }
                let mut rest = line.as_str();
                while let Some((_, after)) = rest.split_once('{') {
                    let Some((fact, more)) = after.split_once('}') else {
                        bail!("{}: \"{line}\" has a brace too many", tongue.name)
                    };
                    if !FACTS.contains(&fact) {
                        bail!("{}: \"{line}\": no such fact (known: {})", tongue.name, FACTS.join(", "));
                    }
                    rest = more;
                }
            }
            for about in tongue.openers.iter().filter_map(|o| o.about.as_deref()) {
                if What::parse(about).is_none() {
                    bail!("{}: nothing in the memory is called \"{about}\"", tongue.name);
                }
            }
            let mut phrases = tongue.answers.iter().flat_map(|a| &a.hear).chain(&tongue.asks);
            if phrases.any(|phrase| words_of(phrase).is_empty()) {
                bail!("{}: a phrase to listen for has no letters", tongue.name);
            }
        }
        Ok(())
    }
}

const FACTS: &[&str] = &[
    "name", "ago", "doing", "level", "vocation", "city", "home", "from", "hunting", "earned", "quiet", "ran", "died",
    "nearby", "find",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hunt {
    Hunting,
    Earned,
    Quiet,
    Ran,
    Died,
}

/// What the bot can say of itself right now.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub level: u32,
    pub on_island: bool,
    pub vocation: Option<String>,
    pub city: Option<String>,
    pub home: Option<String>,
    /// Where it came from by boat, today.
    pub from: Option<String>,
    /// Its goal, by name.
    pub goal: Option<String>,
    pub(super) hunt: Option<(Hunt, String)>,
    pub(super) nearby: Option<String>,
    pub(super) find: Option<String>,
}

pub struct Scene<'a> {
    pub world: &'a World,
    pub defs: &'a TalkDefs,
    /// Lower-case names of this program's own bots.
    pub bots: &'a HashSet<String>,
    pub people: &'a People,
    pub partners: &'a RefCell<Partners>,
    /// Hellos are not for small talk.
    pub reactions: &'a [super::reactions::ReactionDef],
    pub facts: &'a Facts,
    /// 0 to 1.
    pub social: f64,
    /// It stands about in town, with nothing under way.
    pub still: bool,
    /// Free to take a question to everyone in the channel.
    pub can_chat: bool,
    pub now: f64,
    /// Seconds since 1970.
    pub clock: u64,
}

/// Which of this program's bots last talked with a real player before everybody, and
/// when, by the player's lower-case name: that one goes on, so that not all answer.
#[derive(Default)]
pub struct Partners {
    room: channel::Room,
    last: HashMap<String, (String, u64)>,
    /// Who took on the question a player has just asked, and until when nobody else does:
    /// two bots near them may be out of each other's sight.
    takes: HashMap<String, (String, u64)>,
}

impl Partners {
    fn talks(&mut self, bot: &str, player: String, clock: u64) {
        self.last.retain(|_, (_, at)| clock < *at + STILL_TALKING_SECONDS as u64);
        self.last.insert(player, (bot.to_string(), clock));
    }

    fn of(&self, player: &str, clock: u64) -> Option<&str> {
        let (bot, at) = self.last.get(player)?;
        (clock < at + STILL_TALKING_SECONDS as u64).then_some(bot)
    }

    fn takes(&mut self, bot: &str, player: String, clock: u64, until_said: f64) {
        self.takes.retain(|_, (_, until)| clock < *until);
        let until = clock + SAME_QUESTION_SECONDS.max(until_said.ceil() as u64);
        self.takes.insert(player, (bot.to_string(), until));
    }

    fn taken_by_another(&self, bot: &str, player: &str, clock: u64) -> bool {
        self.takes.get(player).is_some_and(|(by, until)| by != bot && clock < *until)
    }
}

/// A hello, answered, opens a talk with a player: what they say next is meant for the bot.
/// Without its name in the hello, only if they talk with nobody else and nobody else is there.
pub(super) fn said_hello(
    partners: &RefCell<Partners>,
    world: &World,
    bots: &HashSet<String>,
    (to, named): (&str, bool),
    clock: u64,
) {
    let to = to.to_lowercase();
    let (Some(me), Some(here)) = (world.me(), world.pos) else { return };
    let somebody_else = |c: &crate::world::Creature| {
        let name = c.name.to_lowercase();
        c.kind == CreatureKind::Player
            && c.id != me.id
            && name != to
            && !bots.contains(&name)
            && c.pos.z == here.z
            && c.pos.distance(here) <= ALONE_TILES
    };
    let mut partners = partners.borrow_mut();
    let taken = partners.of(&to, clock).is_some_and(|bot| bot != me.name);
    if !bots.contains(&to) && (named || !(taken || world.visible_creatures().any(somebody_else))) {
        partners.talks(&me.name, to, clock);
    }
}

/// Keep the original event index throughout all the handlers, including
/// when two identical messages arrive together.
pub(crate) type Hearings = BTreeMap<usize, Line>;

/// Only the exact counter words belong to an NPC. A longer question
/// about trading, for instance, can still be a topic for a bot.
fn to_npc(world: &World, at: ot_game::Position, text: &str) -> bool {
    let words = &world.rules.words;
    let text = text.trim();
    let command = [words.greeting, words.trade, words.farewell, words.balance, words.deposit, words.yes]
        .iter()
        .any(|word| text.eq_ignore_ascii_case(word));
    let deposit = text
        .split_once(' ')
        .is_some_and(|(verb, amount)| verb.eq_ignore_ascii_case(words.deposit) && amount.trim().parse::<u32>().is_ok());
    (command || deposit)
        && world
            .visible_creatures()
            .any(|c| c.kind == CreatureKind::Npc && c.pos.z == at.z && c.pos.distance(at) <= world.rules.talk.npc_hears)
}

/// Whether the words are a spell. A parameter follows a space, never just a prefix of a word.
pub(super) fn is_cast(text: &str, knowledge: &Knowledge) -> bool {
    let words = text.trim();
    knowledge.is_spell(words) || words.match_indices(' ').any(|(end, _)| knowledge.is_spell(&words[..end]))
}

pub(crate) fn listen(
    events: &[Event],
    world: &World,
    knowledge: &Knowledge,
    bots: &HashSet<String>,
    within: u32,
    now: f64,
) -> Hearings {
    let mut hearings = Hearings::new();
    let me = world.me();
    for (i, event) in events.iter().enumerate() {
        let Event::Heard { speaker, class, text, pos, channel } = event else { continue };
        let public_chat = *class == ot_game::Voice::Channel;
        if public_chat && !channel::hears(world, *channel, speaker, text) {
            continue;
        }
        if speaker.is_empty()
            || me.is_some_and(|c| speaker.eq_ignore_ascii_case(&c.name))
            || bots.contains(&speaker.to_lowercase())
        {
            continue;
        }
        let private = *class == ot_game::Voice::Private;
        let mut direct = private;
        let mut npc = false;
        if public_chat {
            direct = me.is_some_and(|c| without_name(&words_of(text), &c.name, &[]).1);
        } else if !private {
            let (Some(me), Some(here), Some(at)) = (me, world.pos, *pos) else { continue };
            if *class != ot_game::Voice::Say || at.z != here.z || at.distance(here) > within {
                continue;
            }
            if is_cast(text, knowledge) {
                continue;
            }
            let players = || world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.id != me.id);
            let others: Vec<_> = players().map(|c| c.name.clone()).collect();
            if !others.iter().any(|name| name.eq_ignore_ascii_case(speaker)) {
                continue;
            }
            let (said, named) = without_name(&words_of(text), &me.name, &others);
            let another = others.iter().any(|n| !n.eq_ignore_ascii_case(speaker) && without_name(&said, n, &[]).1);
            let alone = !players().any(|c| {
                !c.name.eq_ignore_ascii_case(speaker)
                    && !bots.contains(&c.name.to_lowercase())
                    && c.pos.z == here.z
                    && c.pos.distance(here) <= ALONE_TILES
            });
            npc = !named && to_npc(world, at, text);
            direct = named || (alone && !another);
        }
        // The server may give a statement number of zero. Compare public
        // deliveries briefly without sending the words to the report.
        let public = (!private).then(|| {
            let mut key = DefaultHasher::new();
            (class, channel, pos, text).hash(&mut key);
            key.finish()
        });
        let mut line = Line::new(speaker, public, direct, now);
        if npc {
            line.no_reply_expected();
        }
        hearings.insert(i, line);
    }
    hearings
}

struct Talk {
    tongue: usize,
    answers: u32,
    last: f64,
}

struct Pending<T> {
    reply: Option<Reply>,
    to: String,
    privately: bool,
    named: bool,
    public_help: bool,
    words: T,
    due: f64,
    expires: f64,
}

struct ChannelLines {
    tongue: usize,
    say: Vec<String>,
    fallback: Vec<String>,
    hide_town: bool,
}

impl ChannelLines {
    fn choose(&self, scene: &Scene, to: &str, rng: &mut Rng) -> Option<String> {
        let language = scene.defs.tongues.get(self.tongue)?;
        // A public question gives no clue where the player is.
        let away = self.hide_town.then(|| Facts { city: None, home: None, ..scene.facts.clone() });
        let facts = away.as_ref().unwrap_or(scene.facts);
        let mut choose = |lines: &[String]| pick(lines, language, to, None, facts, rng);
        choose(&self.say).or_else(|| choose(&self.fallback))
    }
}

#[derive(Default)]
pub struct Talker {
    /// A whisper does not begin a talk before everybody.
    talks: HashMap<(String, ot_game::Voice), Talk>,
    channel: channel::Channel,
    /// When it last began with whom.
    began: HashMap<String, f64>,
    pending: Option<Pending<String>>,
    next_look: Option<f64>,
}

impl Talker {
    pub(super) fn channel_answer_due(&self, now: f64) -> bool {
        self.channel.answer.as_ref().is_some_and(|p| p.due <= now && now <= p.expires)
    }

    pub fn forget_pending(&mut self) {
        self.pending = None;
        self.channel.forget_pending();
    }

    /// Somebody says something. `is_order` tells what others of the bot's senses
    /// see to: an order or an invitation is no small talk.
    pub fn on_events(
        &mut self,
        events: &[Event],
        scene: &Scene,
        is_order: &dyn Fn(&str, &[String]) -> bool,
        rng: &mut Rng,
    ) {
        self.listening(events.iter().enumerate(), scene, is_order, rng, &mut Hearings::new());
    }

    pub(super) fn listening<'a>(
        &mut self,
        events: impl Iterator<Item = (usize, &'a Event)>,
        scene: &Scene,
        is_order: &dyn Fn(&str, &[String]) -> bool,
        rng: &mut Rng,
        hearings: &mut Hearings,
    ) {
        for (i, event) in events {
            let Event::Heard { speaker, class, text, pos, channel } = event else { continue };
            if *class == ot_game::Voice::Channel {
                if !self.channel.joined || !channel::hears(scene.world, *channel, speaker, text) {
                    continue;
                }
            } else if !matches!(class, ot_game::Voice::Private | ot_game::Voice::Say) {
                continue;
            }
            self.hears(speaker, text, *pos, *class, scene, is_order, rng, hearings.get_mut(&i));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn hears(
        &mut self,
        speaker: &str,
        text: &str,
        pos: Option<ot_game::Position>,
        class: ot_game::Voice,
        scene: &Scene,
        is_order: &dyn Fn(&str, &[String]) -> bool,
        rng: &mut Rng,
        mut line: Option<&mut Line>,
    ) {
        let (world, defs, now) = (scene.world, scene.defs, scene.now);
        let (Some(me), Some(here)) = (world.me(), world.pos) else { return };
        if speaker.eq_ignore_ascii_case(&me.name) {
            return;
        }
        let privately = class == ot_game::Voice::Private;
        let channel = class == ot_game::Voice::Channel;
        let near = pos.is_some_and(|at| at.z == here.z && at.distance(here) <= defs.within);
        let key = speaker.to_lowercase();
        let a_bot = scene.bots.contains(&key);
        // An NPC talks as well, and is no company.
        let somebody = |c: &&crate::world::Creature| c.kind == CreatureKind::Player && c.id != me.id;
        let others: Vec<String> = if channel {
            if a_bot {
                self.heard_bot(scene, speaker, text, rng);
                return;
            }
            scene.partners.borrow_mut().room.heard(&key, scene.clock, defs.channel.quiet_seconds);
            if !self.joined(world) {
                return;
            }
            self.channel.answer.take_if(|p| now > p.expires);
            if self.channel.answer.as_ref().is_some_and(|p| p.public_help && !p.to.eq_ignore_ascii_case(speaker)) {
                if let Some(reply) = self.channel.answer.take().and_then(|p| p.reply) {
                    reply.missed(Outcome::Elsewhere);
                }
            }
            scene.bots.iter().filter(|n| !n.eq_ignore_ascii_case(&me.name)).cloned().collect()
        } else {
            world.visible_creatures().filter(somebody).map(|c| c.name.clone()).collect()
        };
        if !privately && !channel && !(near && others.iter().any(|name| name.eq_ignore_ascii_case(speaker))) {
            return;
        }
        let (mut said, named) = without_name(&words_of(text), &me.name, &others);
        // A roll call can be longer than the question. Only a bot on the list can take it.
        let mut group = false;
        if channel && named {
            for other in &others {
                let (rest, called) = without_name(&said, other, &[]);
                if called {
                    group = true;
                    said = rest;
                }
            }
        }
        let key = (key, class);
        // The language they used before goes first: some words mean something in both.
        let before = self.talks.get(&key).map_or(0, |talk| talk.tongue);
        let order = std::iter::once(before).chain((0..defs.tongues.len()).filter(|i| *i != before));
        let known = scene.people.moments_with(speaker).next().is_some();
        let on_island = scene.facts.on_island && (!channel || named);
        let fits = order.filter_map(|i| {
            let (words, answer) = closest(&defs.tongues.get(i)?.answers, &said, known, on_island)?;
            Some((words, i, answer))
        });
        let heard = longest(fits, |(words, _, answer)| (*words, answer.beginners)).map(|(_, i, answer)| (i, answer));
        if let (Some(line), Some((_, answer))) = (line.as_deref_mut(), heard) {
            line.matched(answer);
        }
        let for_another = |name: &String| !name.eq_ignore_ascii_case(speaker) && without_name(&said, name, &[]).1;
        let addressed_elsewhere = !named && !privately && others.iter().any(for_another);
        let mut talking = self.talks.get(&key).is_some_and(|talk| now - talk.last < STILL_TALKING_SECONDS);
        let mut for_another_bot = false;
        let mut detail = None;
        if channel {
            let partners = scene.partners.borrow();
            let room = &partners.room;
            if defs.channel.killers && !scene.facts.on_island && !named && scene.can_chat {
                detail = room.detail(&me.name, &said, scene.clock);
            }
            talking =
                detail.is_some() || heard.is_some_and(|(_, a)| room.talking(&me.name, &key.0, scene.clock, a.reaction));
        } else if !a_bot && !privately {
            // Whichever bot they talked with last goes on, as long as it is there to do so.
            let partners = scene.partners.borrow();
            let partner = partners.of(&key.0, scene.clock);
            talking = partner == Some(me.name.as_str());
            let there = |c: &crate::world::Creature| {
                Some(c.name.as_str()) == partner
                    && pos.is_some_and(|p| c.pos.z == p.z && c.pos.distance(p) <= defs.within)
            };
            for_another_bot = !talking && world.visible_creatures().filter(somebody).any(there);
        }
        if talking && !addressed_elsewhere {
            if let Some(line) = line.as_deref_mut() {
                line.in_conversation();
            }
        }
        let reason = |why| {
            if let Some(line) = &line {
                line.reason(why);
            }
        };
        // Until the bot speaks, another player may answer the question. "lol" is no answer.
        let answers =
            !channel && !privately && !a_bot && !text.contains('?') && text.split_whitespace().nth(1).is_some();
        if answers && self.pending.as_ref().is_some_and(|p| p.public_help && !p.to.eq_ignore_ascii_case(speaker)) {
            if let Some(reply) = self.pending.take().and_then(|p| p.reply) {
                reply.missed(Outcome::Elsewhere);
            }
            return reason(Outcome::Elsewhere);
        }
        // A "sure" to the line before would now read as the answer to this one.
        if heard.is_some_and(|(_, answer)| said.iter().any(|word| answer.decides.contains(word))) {
            let local = self.pending.take_if(|p| p.to.eq_ignore_ascii_case(speaker)).and_then(|p| p.reply);
            let public = self.channel.answer.take_if(|p| p.to.eq_ignore_ascii_case(speaker)).and_then(|p| p.reply);
            for reply in local.into_iter().chain(public) {
                reply.missed(Outcome::Busy);
            }
        }
        if group && (!scene.can_chat || scene.clock < scene.partners.borrow().room.group_until) {
            return reason(Outcome::Elsewhere);
        }
        // A named channel reply can wait alongside local talk and takes priority
        // over an answer to the room. Keep just one channel reply.
        let busy = if channel && named {
            self.channel.answer.as_ref().is_some_and(|p| p.named)
        } else {
            self.pending.is_some() || (channel && self.channel.answer.is_some())
        };
        if busy {
            return reason(Outcome::Busy);
        }
        if scene.people.tie(speaker).grudge() {
            return reason(Outcome::Grudge);
        }
        if addressed_elsewhere {
            return reason(Outcome::Elsewhere);
        }
        if is_order(speaker, &said) {
            return reason(Outcome::Order);
        }
        if let Some((_, answer)) = heard.filter(|(_, a)| a.personal && !named && !privately) {
            let addressed = |phrase: &String| {
                let words = words_of(phrase);
                (talking && said.starts_with(&words)) || (answer.game && said == words)
            };
            if !answer.hear.iter().any(addressed) {
                return reason(Outcome::Elsewhere);
            }
        }
        let public_help =
            !(a_bot || named || privately || (channel && talking)) && heard.is_some_and(|(_, answer)| answer.game);
        let for_me = || {
            if channel {
                let partners = scene.partners.borrow();
                let room = &partners.room;
                let asks = |t: &Tongue| t.asks.iter().any(|begin| said.starts_with(&words_of(begin)));
                let question = text.contains('?') || defs.tongues.iter().any(asks);
                return scene.can_chat && public_help && question && scene.clock >= room.claimed.max(room.answer_at);
            }
            let Some(at) = pos.filter(|_| !for_another_bot) else { return false };
            let mut players = world.visible_creatures().filter(somebody).filter(|c| c.pos.z == here.z);
            if a_bot {
                return players.filter(|c| c.pos.distance(here) <= ALONE_TILES).count() == 1;
            }
            // Among our own bots only the nearest to the speaker answers.
            let mine = (here.distance(at), me.id);
            players.all(|c| {
                if scene.bots.contains(&c.name.to_lowercase()) {
                    mine < (c.pos.distance(at), c.id)
                } else {
                    public_help || c.name.eq_ignore_ascii_case(speaker) || c.pos.distance(here) > ALONE_TILES
                }
            })
        };
        if !(named || privately || talking || for_me()) {
            return reason(Outcome::Elsewhere);
        }
        if !(named || privately || a_bot || channel)
            && scene.partners.borrow().taken_by_another(&me.name, &key.0, scene.clock)
        {
            return reason(Outcome::Elsewhere);
        }
        let greeting = if channel && named {
            super::reactions::greeting(scene.reactions, &said, scene.people.tie(speaker))
        } else {
            None
        };
        let (tongue, lines) = match (detail.as_ref(), heard, greeting) {
            (Some(lines), _, _) => (0, lines),
            (_, Some((tongue, answer)), _) => (tongue, &answer.say),
            (_, None, Some(def)) => (before, &def.lines),
            // Only a person is told that the bot did not get it.
            (_, None, _) if !a_bot && (named || privately || talking) => {
                let asks = |tongue: &Tongue| {
                    let said = match said.split_first() {
                        Some((first, rest)) if tongue.leads.contains(first) => rest,
                        _ => &said[..],
                    };
                    tongue.asks.iter().any(|begin| said.starts_with(&words_of(begin)))
                };
                let mut order = std::iter::once(before).chain(0..defs.tongues.len());
                let begun = order.find(|i| defs.tongues.get(*i).is_some_and(asks));
                if !channel && begun.is_none() && super::reactions::greets(scene.reactions, text) {
                    return;
                }
                let marked = text.contains('?');
                let asked = begun.or(marked.then_some(before));
                let Some(tongue) = defs.tongues.get(asked.unwrap_or(before)) else { return };
                // Without the question mark it may be meant for somebody beside them. To an NPC
                // one says keywords, no questions.
                let beside = |c: &crate::world::Creature| match c.kind {
                    CreatureKind::Npc => {
                        asked.is_none()
                            && pos.is_some_and(|at| c.pos.z == at.z && c.pos.distance(at) <= world.rules.talk.npc_hears)
                    }
                    _ => {
                        somebody(&c)
                            && !c.name.eq_ignore_ascii_case(speaker)
                            && !scene.bots.contains(&c.name.to_lowercase())
                    }
                };
                if !(marked || named || privately || channel) && world.visible_creatures().any(beside) {
                    return reason(Outcome::Elsewhere);
                }
                if asked.is_none() {
                    // These words leave room for real answers.
                    let talk = self.talks.get(&key).filter(|talk| now - talk.last <= FORGET_TALK_SECONDS);
                    if talk.is_some_and(|talk| talk.answers * 2 >= defs.answers) || !rng.chance(defs.nods) {
                        return;
                    }
                }
                (asked.unwrap_or(before), if asked.is_some() { &tongue.unsure } else { &tongue.nods })
            }
            _ => return,
        };
        let talk = self.talks.entry(key).or_insert(Talk { tongue, answers: 0, last: now });
        if now - talk.last > FORGET_TALK_SECONDS {
            talk.answers = 0;
        }
        (talk.tongue, talk.last) = (tongue, now);
        if talk.answers >= if a_bot { defs.answers_to_bots } else { defs.answers } {
            return reason(Outcome::Enough);
        }
        let Some(language) = defs.tongues.get(tongue) else { return };
        let channel_lines = channel.then(|| ChannelLines {
            tongue,
            say: lines.clone(),
            fallback: heard.map_or_else(Vec::new, |(_, answer)| answer.fallback.clone()),
            hide_town: !named && heard.is_some_and(|(_, answer)| answer.game),
        });
        let text = if let Some(words) = &channel_lines {
            // Only claim a public question we can answer. Otherwise a template
            // is enough to estimate typing time.
            if public_help {
                words.choose(scene, speaker, rng)
            } else {
                rng.pick(lines).cloned()
            }
        } else {
            let mut choose = |lines: &[String]| pick(lines, language, speaker, None, scene.facts, rng);
            choose(lines).or_else(|| choose(&heard?.1.fallback))
        };
        if let Some(text) = text {
            let mut due = now + rng.range(defs.delay.0, defs.delay.1);
            if channel || public_help {
                // Keep listening while typing. A reply never given starts no talk.
                due += Voice::typing_seconds(&text, rng);
            }
            let reply = line.map(|line| line.expecting(heard.is_none() && detail.is_none()));
            let expires = if channel && named { now + 90.0 } else { due + TOO_LATE_SECONDS };
            let to = speaker.into();
            if let Some(words) = channel_lines {
                if group {
                    scene.partners.borrow_mut().room.group_until = scene.clock + SAME_QUESTION_SECONDS;
                } else if public_help {
                    let hold = SAME_QUESTION_SECONDS.max((due - now).ceil() as u64);
                    scene.partners.borrow_mut().room.claimed = scene.clock + hold;
                }
                self.channel.answer = Some(Pending { reply, to, privately, named, public_help, words, due, expires });
                return;
            }
            if !public_help {
                talk.answers += 1;
                if !a_bot && !privately {
                    scene.partners.borrow_mut().talks(&me.name, speaker.to_lowercase(), scene.clock);
                }
            }
            if !a_bot && !privately {
                // Asked twice before the answer is there, it is still the same question.
                scene.partners.borrow_mut().takes(&me.name, speaker.to_lowercase(), scene.clock, due - now);
            }
            self.pending = Some(Pending { reply, to, privately, named, public_help, words: text, due, expires });
        } else if heard.is_some() {
            reason(Outcome::Silent);
        }
    }

    /// Says what is due, and now and then begins a talk. Returns until when the bot
    /// should stand still: nobody walks off in the middle of an answer.
    pub fn tick(&mut self, scene: &Scene, voice: &mut Voice, rng: &mut Rng) -> Option<f64> {
        self.tick_avoiding(scene, &|_| false, voice, rng)
    }

    fn tick_avoiding(
        &mut self,
        scene: &Scene,
        avoids: &dyn Fn(&Creature) -> bool,
        voice: &mut Voice,
        rng: &mut Rng,
    ) -> Option<f64> {
        let (now, defs) = (scene.now, scene.defs);
        if let Some(pending) = self.pending.take_if(|pending| pending.due <= now) {
            let there = |c: &Creature| c.name.eq_ignore_ascii_case(&pending.to);
            // A fight came between, or they walked off: too late for an answer.
            let too_late = now > pending.expires || !pending.privately && !scene.world.visible_creatures().any(there);
            let text = pending.words;
            if !too_late && pending.public_help {
                if voice.answering(pending.reply, |v| v.say_typed(Speech::Say(text), now)) {
                    let key = pending.to.to_lowercase();
                    if let Some(talk) = self.talks.get_mut(&(key.clone(), ot_game::Voice::Say)) {
                        talk.answers += 1;
                    }
                    if let Some(me) = scene.world.me() {
                        scene.partners.borrow_mut().talks(&me.name, key, scene.clock);
                    }
                    return voice.done_at();
                }
            } else if !too_late && pending.privately {
                voice.answering(pending.reply, |v| v.say(Speech::Private { to: pending.to, text }, now, rng));
            } else if !too_late && voice.answering(pending.reply, |v| v.say(Speech::Say(text), now, rng)) {
                return voice.done_at();
            }
        }
        if let Some(pending) = &self.pending {
            return (!pending.privately).then_some(pending.due + 0.5);
        }
        let next = *self.next_look.get_or_insert_with(|| now + rng.range(defs.look_seconds.0, defs.look_seconds.1));
        if now >= next {
            self.next_look = None;
            self.talks.retain(|_, talk| now - talk.last < FORGET_TALK_SECONDS);
            self.began.retain(|_, at| now - *at < defs.again_minutes * 60.0);
            if scene.still && voice.is_idle() {
                self.begin(scene, avoids, voice, rng);
            }
        }
        None
    }

    fn begin(&mut self, scene: &Scene, avoids: &dyn Fn(&Creature) -> bool, voice: &mut Voice, rng: &mut Rng) {
        let (world, defs, now) = (scene.world, scene.defs, scene.now);
        let Some(here) = world.pos else { return };
        let mut near: Vec<_> = world
            .visible_creatures()
            .filter(|c| c.kind == CreatureKind::Player && c.id != world.player_id)
            .filter(|c| c.pos.z == here.z && c.pos.distance(here) <= defs.within)
            .filter(|c| !self.began.contains_key(&c.name.to_lowercase()) && !avoids(c))
            .filter(|c| {
                let tie = scene.people.tie(&c.name);
                !tie.grudge() && super::company::can_approach(c, tie)
            })
            .collect();
        near.sort_by_key(|c| (!scene.people.tie(&c.name).good(), c.pos.distance(here), c.id));
        let Some(them) = near.first() else { return };
        let key = them.name.to_lowercase();
        let chance = if scene.people.tie(&them.name).good() { defs.friends } else { defs.strangers };
        let chance = chance * if scene.bots.contains(&key) { defs.bots } else { 1.0 };
        if !rng.chance((chance * (0.4 + 1.2 * scene.social)).clamp(0.0, 1.0)) {
            return;
        }
        let talk = [ot_game::Voice::Say, ot_game::Voice::Private]
            .iter()
            .find_map(|class| self.talks.get(&(key.clone(), *class)));
        let tongue = talk.map_or(0, |talk| talk.tongue);
        let Some(lines) = defs.tongues.get(tongue) else { return };
        // What they went through together, the latest first.
        let shared = scene.people.moments_with(&them.name).find_map(|moment| {
            let of = |opener: &&Opener| opener.about.as_deref() == Some(moment.what.name());
            Some((lines.openers.iter().find(of)?, moment.at))
        });
        let shared = shared.filter(|_| rng.chance(defs.shared_past));
        let text = match shared {
            Some((opener, at)) => {
                let days = (scene.clock / DAY_SECONDS).saturating_sub(at / DAY_SECONDS);
                let ago = &lines.ago[[1, 2, 14].iter().filter(|least| days >= **least).count()];
                pick(&opener.say, lines, &them.name, Some(ago), scene.facts, rng)
            }
            None => {
                let any = lines.openers.iter().filter(|o| o.about.is_none()).flat_map(|o| o.say.iter().cloned());
                pick(&any.collect::<Vec<_>>(), lines, &them.name, None, scene.facts, rng)
            }
        };
        let Some(text) = text else { return };
        if voice.say(Speech::Say(text), now, rng) {
            self.began.insert(key.clone(), now);
            if let Some(me) = world.me().filter(|_| !scene.bots.contains(&key)) {
                scene.partners.borrow_mut().talks(&me.name, key.clone(), scene.clock);
            }
            self.talks.entry((key, ot_game::Voice::Say)).or_insert(Talk { tongue, answers: 0, last: now }).last = now;
        }
    }
}

/// The answer to what was said: "good to see you" is no goodbye, whatever "see you"
/// alone would be, so the longest phrase counts.
fn closest<'a>(answers: &'a [Answer], said: &[String], known: bool, on_island: bool) -> Option<(usize, &'a Answer)> {
    let for_them = answers.iter().filter(|answer| {
        (!answer.beginners || on_island) && answer.remembered.is_none_or(|remembered| remembered == known)
    });
    let fits = for_them.filter_map(|answer| {
        let words = meant(said, &answer.hear);
        if said.iter().any(|word| answer.decides.contains(word)) {
            return Some((said.len() + 1 + words.unwrap_or(0), answer));
        }
        Some((words?, answer))
    });
    longest(fits, |(words, answer)| (*words, answer.beginners))
}

/// Most words first, then an answer for beginners. Of equals the first.
fn longest<T>(fits: impl Iterator<Item = T>, rank: impl Fn(&T) -> (usize, bool)) -> Option<T> {
    fits.reduce(|best, next| if rank(&next) > rank(&best) { next } else { best })
}

/// One of the lines for which the bot has all the facts, with them filled in.
fn pick(
    lines: &[String],
    tongue: &Tongue,
    to: &str,
    ago: Option<&str>,
    facts: &Facts,
    rng: &mut Rng,
) -> Option<String> {
    let hunt = |how| facts.hunt.as_ref().filter(|(result, _)| *result == how).map(|(_, place)| place.clone());
    let known = [
        ("{name}", Some(first_name(to).to_string())),
        ("{ago}", ago.map(str::to_string)),
        ("{doing}", facts.goal.as_ref().and_then(|goal| tongue.doing.get(goal)).cloned()),
        ("{level}", (facts.level > 0).then(|| facts.level.to_string())),
        ("{vocation}", facts.vocation.clone()),
        ("{city}", facts.city.clone()),
        ("{home}", facts.home.clone()),
        ("{from}", facts.from.clone()),
        ("{hunting}", hunt(Hunt::Hunting).map(|place| if place.is_empty() { place } else { format!(" {place}") })),
        ("{earned}", hunt(Hunt::Earned)),
        ("{quiet}", hunt(Hunt::Quiet)),
        ("{ran}", hunt(Hunt::Ran)),
        ("{died}", hunt(Hunt::Died)),
        ("{nearby}", facts.nearby.clone()),
        ("{find}", facts.find.clone()),
    ];
    let fill = |line: &String| {
        known.iter().try_fold(line.clone(), |line, (fact, value)| match value {
            Some(value) => Some(line.replace(fact, value)),
            None => (!line.contains(fact)).then_some(line),
        })
    };
    rng.pick(&lines.iter().filter_map(fill).collect::<Vec<_>>()).cloned()
}

/// How often the bots' fingers slip, as the files say.
pub fn slips(behavior: &super::data::Behavior) -> (f64, f64) {
    behavior.talk.as_ref().map_or((0.0, 0.0), |talk| (talk.slips, talk.corrects))
}

impl Brain {
    pub(super) fn can_chat(&self, world: &World) -> bool {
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

    /// What the bot could tell of itself.
    pub(super) fn facts(&self, world: &World) -> Facts {
        let cities = self.shared.knowledge.cities();
        let name = |city: usize| cities[city].name.clone();
        let city = world.pos.and_then(|at| self.shared.knowledge.city_index(at)).map(name);
        let today = (self.clock)() as u64;
        let people = self.shared.people.borrow();
        let sailed = people.voyages().last().filter(|v| today.saturating_sub(v.at) < 86_400 / 2);
        let sailed = sailed.filter(|v| self.shared.knowledge.beginners().is_none_or(|i| cities[i].name != v.from));
        Facts {
            level: u32::from(world.stats.level),
            on_island: self.shared.on_island(world),
            vocation: Some(self.vocation(world).to_string()).filter(|v| !v.is_empty()),
            from: sailed.filter(|v| city.as_ref() == Some(&v.to)).map(|v| v.from.clone()),
            city,
            home: self.home_city().map(name),
            goal: self.chooser.current.map(|goal| self.behavior.goals[goal].name.clone()),
            ..Facts::default()
        }
    }

    pub(super) fn add_hunt_facts(&self, facts: &mut Facts, world: &World, now: f64) {
        facts.hunt = self.hunt_to_tell(world, now);
        if !matches!(facts.hunt, Some((Hunt::Hunting, _))) {
            let area = world.pos.and_then(|at| self.shared.knowledge.area(at));
            facts.nearby = area.or(facts.city.as_deref()).map(str::to_lowercase);
        }
        facts.find.clone_from(&self.shared.people.borrow().last_find);
    }

    /// In town with nothing under way: neither a trip nor a deal nor somebody to
    /// go along with.
    pub(super) fn at_leisure(&self, own_plans: bool) -> bool {
        own_plans && self.trip.is_none() && !self.trip_over && !self.at_a_counter && self.making_room.is_none()
    }

    /// The same, and standing still.
    pub(super) fn stands_about(&self, world: &World, now: f64) -> bool {
        let still = now - self.last_step > STANDING_SECONDS && *self.mover.state() != crate::mover::MoveState::Moving;
        let calm = !self.plan_fights && !self.alarmed && self.rescuer.whom().is_none();
        let wild = world.pos.is_none_or(|here| self.shared.knowledge.is_wild(here));
        self.at_leisure(self.company.with().is_none()) && still && calm && !wild
    }

    pub(super) fn chat(
        &mut self,
        world: &World,
        bots: &HashSet<String>,
        before: usize,
        at_it: usize,
        now: f64,
        out: &mut Vec<Deed>,
    ) {
        let can_answer = self.can_answer(world)
            && at_it == 0
            && !out[before..].iter().any(|d| matches!(d, Deed::Say(_) | Deed::Logout | Deed::Attack(_)));
        let can_chat = can_answer && self.can_chat(world);
        let news = if can_chat { self.channel_news(world, now) } else { None };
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
            // A hunt or the decision to leave can outlast the visible skull.
            let against = self.shared.bands.borrow().against(self.shared.owner).map(str::to_owned);
            let avoids = |other: &Creature| {
                self.skull_hunt.target() == Some(other.id)
                    || self.skull_hunt.tracking.after(&other.name)
                    || self.reflexes.target() == Some(other.id)
                    || against.as_ref().is_some_and(|name| name.eq_ignore_ascii_case(&other.name))
                    || matches!(
                        self.skulls.get(&other.name.to_lowercase()),
                        Some(super::skulls::Decision::Left { until, .. }) if now < *until
                    )
            };
            let clock = (self.clock)() as u64;
            let met = |name: &str, named| said_hello(&self.shared.partners, world, bots, (name, named), clock);
            let scene = reactions::Scene { world, personality: &self.personality, bots, tie: &tie, met: &met, now };
            let greets = self.reactions.tick_avoiding(
                &self.behavior.reactions,
                &scene,
                &avoids,
                &mut self.voice,
                &mut self.rng,
                out,
            );
            let talks = self.behavior.talk.as_ref().zip(about_me.as_ref()).and_then(|(defs, (facts, still))| {
                let (social, people) = (self.personality.social, &*people);
                let scene = Scene {
                    world,
                    defs,
                    bots,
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
                let pause = self.talker.tick_avoiding(&scene, &avoids, &mut self.voice, &mut self.rng);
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::data::Behavior;
    use crate::memory::Moment;
    use ot_game::{Deed, Position, Report};

    const NOW: u64 = 1_800_000_000;

    struct Setup {
        world: World,
        defs: TalkDefs,
        talker: Talker,
        voice: Voice,
        rng: Rng,
        bots: HashSet<String>,
        people: People,
        partners: RefCell<Partners>,
        facts: Facts,
        still: bool,
        now: f64,
    }

    impl Setup {
        /// The bot, called Me, and Ana, with the lines as they are shipped, and sure fingers.
        fn new() -> Self {
            let rules = crate::profile::rules();
            let text = include_str!("../../../../behavior/talk.toml").to_string();
            let rest = include_str!("../../../../behavior/town.toml").to_string();
            let home = include_str!("../../../../behavior/home.toml").to_string();
            let sources = [("talk.toml".into(), text), ("town.toml".into(), rest), ("home.toml".into(), home)];
            let defs = Behavior::from_sources(&sources, &[], rules).unwrap().talk.unwrap();
            let mut world = crate::world::tests::world();
            let pos = Position::new(101, 100, 7);
            let ana = crate::world::tests::creature(20, "Ana Lind", true, 0);
            world.apply(Report::TileAdd { pos, stack_pos: 1, thing: ana }, 0.0, &mut Vec::new());
            Setup {
                world,
                defs,
                talker: Talker::default(),
                voice: Voice::new(Vec::new(), &rules.talk),
                rng: Rng::seeded(3),
                bots: HashSet::new(),
                people: People::default(),
                partners: RefCell::default(),
                facts: Facts { level: 28, city: Some("Thais".into()), ..Facts::default() },
                still: false,
                now: 0.0,
            }
        }

        fn another_player(&mut self) {
            let pos = Position::new(100, 101, 7);
            let thing = crate::world::tests::creature(22, "Other", true, 0);
            self.world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, self.now, &mut Vec::new());
        }

        fn hears(&mut self, text: &str) {
            self.hears_from("Ana Lind", text);
        }

        fn hears_from(&mut self, speaker: &str, text: &str) {
            let _ = self.listen_to(speaker, text, false);
        }

        fn listen_to(&mut self, speaker: &str, text: &str, report: bool) -> Vec<crate::day::Fact> {
            let pos = self.world.visible_creatures().find(|c| c.name == speaker).map(|c| c.pos);
            let class = ot_game::Voice::Say;
            let event = Event::Heard { speaker: speaker.into(), class, text: text.into(), pos, channel: None };
            let order = |_: &str, said: &[String]| meant(said, &["join us".into()]).is_some();
            let scene = scene(
                &self.world,
                &self.defs,
                &self.bots,
                &self.people,
                &self.partners,
                &self.facts,
                self.still,
                self.now,
            );
            if !report {
                self.talker.on_events(&[event], &scene, &order, &mut self.rng);
                return Vec::new();
            }
            let events = [event];
            let mut lines = listen(&events, &self.world, &Knowledge::default(), &self.bots, self.defs.within, self.now);
            self.talker.listening(events.iter().enumerate(), &scene, &order, &mut self.rng, &mut lines);
            lines.into_values().map(crate::day::Fact::Talk).collect()
        }

        /// What it says within so many seconds.
        fn says(&mut self, seconds: f64) -> Vec<String> {
            let (mut out, until) = (Vec::new(), self.now + seconds);
            while self.now < until {
                self.now += 0.1;
                let scene = scene(
                    &self.world,
                    &self.defs,
                    &self.bots,
                    &self.people,
                    &self.partners,
                    &self.facts,
                    self.still,
                    self.now,
                );
                self.talker.tick(&scene, &mut self.voice, &mut self.rng);
                self.voice.tick(self.now, &mut out);
            }
            let said = |deed: Deed| if let Deed::Say(speech) = deed { Some(speech.text().to_string()) } else { None };
            out.into_iter().filter_map(said).collect()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn scene<'a>(
        world: &'a World,
        defs: &'a TalkDefs,
        bots: &'a HashSet<String>,
        people: &'a People,
        partners: &'a RefCell<Partners>,
        facts: &'a Facts,
        still: bool,
        now: f64,
    ) -> Scene<'a> {
        Scene {
            world,
            defs,
            bots,
            people,
            partners,
            reactions: &[],
            facts,
            social: 0.5,
            still,
            can_chat: true,
            now,
            clock: NOW + now as u64,
        }
    }

    #[test]
    fn saying_what_it_is_doing_never_doubles_a_word() {
        for tongue in Setup::new().defs.tongues {
            let said = tongue.answers.iter().map(|a| &a.say).chain(tongue.openers.iter().map(|o| &o.say));
            for line in said.chain([&tongue.unsure, &tongue.nods]).flatten().filter(|line| line.contains("{doing}")) {
                for doing in tongue.doing.values() {
                    let text = line.replace("{doing}", doing);
                    let words: Vec<_> = text.split_whitespace().collect();
                    assert!(words.windows(2).all(|pair| !pair[0].eq_ignore_ascii_case(pair[1])), "{text}");
                }
            }
        }
    }

    #[test]
    fn a_question_is_answered_in_its_language_with_what_is_true() {
        let mut s = Setup::new();
        s.hears("what level are you?");
        let said = s.says(12.0);
        assert!(said.len() == 1 && said[0].contains("28"), "{said:?}");
        // The vocation is not known here: no line that needs it is ever said.
        assert!(!said[0].contains('{'));
        s.hears("que nivel eres?");
        let said = s.says(12.0);
        assert!(said.len() == 1 && said[0].contains("28"), "{said:?}");
        // From here on Spanish it is, also when it did not understand.
        s.hears("cuantos dragones caben en una casa?");
        let said = s.says(12.0);
        assert!(said.len() == 1 && s.defs.tongues[1].unsure.contains(&said[0].replace("Ana", "{name}")), "{said:?}");
    }

    #[test]
    fn a_person_who_talks_to_it_gets_a_word_also_for_what_it_cannot_make_out() {
        let mut s = Setup::new();
        (s.defs.nods, s.defs.answers) = (1.0, 40);
        let (english, spanish) = (s.defs.tongues[0].clone(), s.defs.tongues[1].clone());
        s.hears("i found a dragon shield yesterday");
        assert!(s.says(12.0).is_empty(), "nobody has talked to it yet");
        s.hears("what level?");
        assert_eq!(s.says(12.0).len(), 1);
        for (text, lines) in [
            ("i found a dragon shield yesterday", &english.nods),
            ("what do you think of that", &english.unsure),
            ("so where is my old shield", &english.unsure),
            ("i could use a better sword", &english.nods),
            ("Me it was huge", &english.nods),
            ("cuantos dragones caben en una casa", &spanish.unsure),
            ("creo que si", &spanish.nods),
        ] {
            s.hears(text);
            let said = s.says(12.0);
            assert!(said.len() == 1 && lines.contains(&said[0].replace("Ana", "{name}")), "{text}: {said:?}");
        }
        // With another player there it may be meant for them.
        s.another_player();
        s.hears("it was huge");
        assert!(s.says(12.0).is_empty());
        s.hears("Me it was huge");
        assert_eq!(s.says(12.0).len(), 1);
    }

    #[test]
    fn words_for_what_it_cannot_make_out_leave_room_for_real_answers() {
        let mut s = Setup::new();
        s.defs.nods = 1.0;
        let mut said = 0;
        for _ in 0..20 {
            s.hears("Me it was huge");
            said += s.says(12.0).len();
        }
        assert_eq!(said, s.defs.answers as usize / 2);
        s.hears("what level?");
        assert_eq!(s.says(12.0).len(), 1);
    }

    #[test]
    fn what_is_said_beside_an_npc_gets_no_word() {
        let mut s = Setup::new();
        s.defs.nods = 1.0;
        s.hears("what level?");
        assert_eq!(s.says(12.0).len(), 1);
        let mut npc = s.world.creatures[&20].clone();
        (npc.id, npc.name, npc.kind) = (0x8000_0001, "Naji".into(), CreatureKind::Npc);
        s.world.creatures.insert(npc.id, npc);
        s.hears("deposit all");
        assert!(s.says(12.0).is_empty());
        s.hears("what do you think of that");
        assert_eq!(s.says(12.0).len(), 1);
        s.hears("what level?");
        assert_eq!(s.says(12.0).len(), 1);
    }

    #[test]
    fn one_reason_for_each_line_and_only_a_sent_question_counts_as_asked_back() {
        let mut s = Setup::new();
        let mut facts = Vec::new();
        let mut hear = |s: &mut Setup, words| facts.extend(s.listen_to("Ana Lind", words, true));
        hear(&mut s, "unfamiliarprivatephrase");
        hear(&mut s, "join us");
        hear(&mut s, "what level?");
        hear(&mut s, "what level?");
        assert_eq!(s.says(12.0).len(), 1);
        hear(&mut s, "Me unfamiliarprivatephrase?");
        assert_eq!(s.says(12.0).len(), 1);
        hear(&mut s, "what level?");
        s.now += 60.0;
        assert!(s.says(1.0).is_empty());
        s.defs.answers = 0;
        hear(&mut s, "what level?");
        s.another_player();
        hear(&mut s, "what level Other?");
        s.people.hurt("Ana Lind", s.now);
        hear(&mut s, "what level Me?");
        let report = crate::day::from_facts(facts);
        assert!(report.contains("heard 9  answered 2  no reply 7"), "{report}");
        for reason in [
            "grudge",
            "busy answering something else",
            "meant for somebody else",
            "not understood",
            "asked back, or only a word",
            "talked enough",
            "answer planned but not said",
            "order or request without a reply",
        ] {
            assert!(report.lines().any(|line| line == format!("{reason} 1")), "{reason}: {report}");
        }
        assert!(report.contains("topic what level 5"), "{report}");
        assert!(!report.contains("unfamiliar"));
    }

    #[test]
    fn public_spells_and_voices_the_bots_ignore_do_not_enter_the_report() {
        use ot_game::Voice::{Private, Say, Whisper, Yell};
        let s = Setup::new();
        let mut spells = ot_data::Spells::default();
        for words in ["exura", "exani hur", "exura sio"] {
            spells.add(ot_data::Spell { words: words.into(), ..Default::default() });
        }
        let mut knowledge = Knowledge::default();
        knowledge.learn_spells(&spells);
        let counts = |class, text: &str| {
            let event =
                Event::Heard { speaker: "Ana Lind".into(), class, text: text.into(), pos: s.world.pos, channel: None };
            !listen(&[event], &s.world, &knowledge, &s.bots, 5, 0.0).is_empty()
        };
        assert!(!counts(Say, " EXURA ") && !counts(Say, "exani hur up") && !counts(Say, "exura sio \"Ana"));
        assert!(counts(Say, "exani hurry") && counts(Private, "exura"));
        assert!(!counts(Whisper, "hi") && !counts(Yell, "hi"));
    }

    #[test]
    fn one_question_to_two_bots_counts_once_whether_the_nearest_answers_or_not() {
        for answers in [0, 1] {
            let hear = |near| {
                let mut s = Setup::new();
                s.another_player();
                s.bots.insert("other".into());
                s.defs.answers = answers;
                let (here, other) = if near { (100, 104) } else { (104, 100) };
                s.world.pos = Some(Position::new(here, 100, 7));
                s.world.creatures.get_mut(&22).unwrap().pos = Position::new(other, 100, 7);
                let facts = s.listen_to("Ana Lind", "what level?", true);
                assert_eq!(s.says(12.0).len(), usize::from(near && answers == 1));
                facts
            };
            let report = crate::day::from_bots([("Far", hear(false)), ("Near", hear(true))]);
            let missed = 1 - answers;
            assert!(
                report.contains(&format!("Lines meant for a bot 1  no bot answered within 15 seconds {missed}")),
                "{report}"
            );
            assert!(report.contains("Outcomes per bot  heard 2"));
            assert!(report.contains("topic what level 1"));
            assert!(report.contains(&format!("player \"Ana Lind\"  lines 1  meant for a bot 1  answered {answers}")));
        }
    }

    #[test]
    fn bystanders_distinguish_a_conversation_from_a_line_to_someone_else() {
        let mut s = Setup::new();
        s.another_player();
        let mut facts = s.listen_to("Ana Lind", "what level?", true);
        facts.extend(s.listen_to("Ana Lind", "Me what level?", true));
        assert_eq!(s.says(12.0).len(), 1);
        facts.extend(s.listen_to("Ana Lind", "unfamiliarprivatephrase", true));
        let report = crate::day::from_facts(facts);
        assert!(report.contains("Lines meant for a bot 2  no bot answered within 15 seconds 1"), "{report}");
        assert!(report.contains("meant for somebody else 2"));
    }

    #[test]
    fn a_full_queue_and_a_missing_fact_are_different_reasons() {
        let mut s = Setup::new();
        let mut facts = s.listen_to("Ana Lind", "what vocation?", true);
        for _ in 0..2 {
            assert!(s.voice.say_typed(Speech::Say("busy".into()), 30.0));
        }
        facts.extend(s.listen_to("Ana Lind", "lvl unprintablesentinel?", true));
        assert!(s.says(12.0).is_empty());
        let report = crate::day::from_facts(facts);
        assert!(report.contains("chose not to answer 1"), "{report}");
        assert!(report.contains("answer planned but not said 1"));
        assert!(report.contains("topic what level 1") && !report.contains("unprint"));
    }

    #[test]
    fn an_unnamed_greeting_and_shop_words_belong_to_the_nearby_npc() {
        let mut s = Setup::new();
        let thing = crate::world::tests::creature(0x8000_0001, "Seller", true, 0);
        let pos = Position::new(102, 100, 7);
        s.world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        let words = &s.world.rules.words;
        let mut facts = Vec::new();
        for text in [words.greeting, words.trade, words.yes, words.farewell, "hi Me", "what level?"] {
            facts.extend(s.listen_to("Ana Lind", text, true));
        }
        let report = crate::day::from_facts(facts);
        assert!(report.contains("Lines meant for a bot 2 "), "{report}");
        assert!(report.contains("heard 6 "));
    }

    #[test]
    fn observing_talk_draws_no_dice_and_does_not_change_the_answers() {
        let (mut original, mut observed) = (Setup::new(), Setup::new());
        for text in ["what level?", "how are you?", "Me something unfamiliar?", "where can i hunt?"] {
            original.hears(text);
            let facts = observed.listen_to("Ana Lind", text, true);
            assert_eq!(original.says(20.0), observed.says(20.0));
            assert_eq!(original.rng.next_u64(), observed.rng.next_u64());
            assert_eq!(facts.len(), 1);
        }
    }

    #[test]
    fn what_is_not_meant_for_it_and_orders_are_let_be() {
        let mut s = Setup::new();
        s.hears("join us, how are you?");
        assert!(s.says(12.0).is_empty(), "company sees to that");
        let bruno = crate::world::tests::creature(21, "Bruno", true, 0);
        let add = Report::TileAdd { pos: Position::new(102, 100, 7), stack_pos: 1, thing: bruno };
        s.world.apply(add, 0.0, &mut Vec::new());
        s.hears("how are you Bruno?");
        s.hears("how are you?");
        assert!(s.says(12.0).is_empty(), "with others about it takes a name");
        s.hears("how are you Me?");
        assert_eq!(s.says(12.0).len(), 1);
        s.hears("what level?");
        assert_eq!(s.says(12.0).len(), 1, "in the middle of a talk it does not");
        s.hears("good to see you Me");
        let said = s.says(12.0);
        assert!(said.len() == 1 && !said[0].contains("bye") && !said[0].contains("cya"), "{said:?}");
        // More words count for more in any language: "bot" is an English word as well.
        s.hears("eres un bot Me?");
        let said = s.says(12.0);
        assert!(said.len() == 1 && s.defs.tongues[1].answers.iter().any(|a| a.say.contains(&said[0])), "{said:?}");
        for _ in 0..5 {
            s.people.hurt("Ana Lind", s.now);
            s.now += 700.0;
        }
        s.hears("how are you Me?");
        assert!(s.says(12.0).is_empty(), "not with one it holds a grudge against");
    }

    #[test]
    fn among_players_it_offers_directions_but_keeps_out_of_personal_talk() {
        let mut s = Setup::new();
        s.another_player();
        for line in ["how are you?", "what level are you?", "lol", "where can i hunt here Other?"] {
            s.hears(line);
            assert!(s.says(12.0).is_empty(), "{line}");
        }
        s.hears("where can i hunt here?");
        assert_eq!(s.says(40.0).len(), 1);
        s.hears("what level are you?");
        assert_eq!(s.says(12.0).len(), 1, "they are talking now");

        let mut s = Setup::new();
        s.another_player();
        s.facts.on_island = true;
        s.hears("¿dónde está el banco?");
        assert_eq!(s.says(40.0).len(), 1);
    }

    #[test]
    fn a_hello_does_not_take_somebody_out_of_a_talk_with_another_bot() {
        let s = Setup::new();
        let hello = |named| said_hello(&s.partners, &s.world, &s.bots, ("Ana Lind", named), NOW);
        let with = || s.partners.borrow().of("ana lind", NOW).map(str::to_string);
        s.partners.borrow_mut().talks("Bruno", "ana lind".into(), NOW);
        hello(false);
        assert_eq!(with().as_deref(), Some("Bruno"));
        hello(true);
        assert_eq!(with().as_deref(), Some("Me"), "called by name");
    }

    #[test]
    fn another_player_can_answer_first_even_while_the_bot_types() {
        for after in [0.0, 3.0] {
            let mut s = Setup::new();
            s.another_player();
            s.facts.on_island = true;
            s.hears("where can i hunt here?");
            assert!(s.says(after).is_empty());
            assert!(s.talker.pending.is_some(), "it was going to answer");
            s.hears_from("Other", "try the caves");
            assert!(s.says(40.0).is_empty());
            s.hears("how are you?");
            assert!(s.says(12.0).is_empty(), "the bot never joined the talk");
        }
    }

    #[test]
    fn only_words_after_the_question_answer_it() {
        let mut s = Setup::new();
        s.another_player();
        s.facts.on_island = true;
        s.hears_from("Other", "i go to the shop");
        s.hears("where can i hunt here?");
        s.hears_from("Other", "lol");
        assert_eq!(s.says(40.0).len(), 1);

        let mut s = Setup::new();
        s.another_player();
        s.facts.on_island = true;
        s.hears("where can i hunt here Me?");
        s.hears_from("Other", "just outside");
        assert_eq!(s.says(40.0).len(), 1, "it was asked by name");
    }

    #[test]
    fn only_the_nearest_bot_answers_a_player() {
        use crate::world::tests::{creature, ME};

        // Me stands at 100, the speaker at 101. At 102 the other bot wins by id.
        for (x, winner) in [(103, ME), (102, 21)] {
            for id in [ME, 21] {
                let mut s = Setup::new();
                s.facts.on_island = true;
                let pos = Position::new(x, 100, 7);
                let thing = creature(21, "Bruno", true, 0);
                s.world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
                s.bots = HashSet::from(["me".into(), "bruno".into()]);
                s.world.player_id = id;
                s.world.pos = Some(s.world.me().unwrap().pos);
                s.hears("where can i hunt here?");
                assert_eq!(s.says(40.0).len(), usize::from(id == winner), "{x}, {id}");

                s.now += STILL_TALKING_SECONDS;
                s.another_player();
                s.hears("where can i hunt here?");
                assert_eq!(s.says(40.0).len(), usize::from(id == winner), "with another player, {x}, {id}");
            }
        }
    }

    #[test]
    fn whoever_talked_with_a_player_last_goes_on_and_the_others_keep_out_of_it() {
        // Ana stands at 101, Me at 100. Bruno, another bot, is nearer by his number at 102.
        let with_bruno = |x: u16| {
            let mut s = Setup::new();
            let thing = crate::world::tests::creature(21, "Bruno", true, 0);
            s.world.apply(Report::TileAdd { pos: Position::new(x, 100, 7), stack_pos: 1, thing }, 0.0, &mut Vec::new());
            s.bots = HashSet::from(["me".into(), "bruno".into()]);
            s.facts.on_island = true;
            s
        };
        let mut s = with_bruno(102);
        s.hears("where is the bank?");
        assert!(s.says(40.0).is_empty(), "nobody has talked with her, and Bruno is nearer");
        s.hears("where is the bank Me?");
        assert_eq!(s.says(40.0).len(), 1, "asked by name");
        s.hears("where can i hunt here?");
        assert_eq!(s.says(40.0).len(), 1, "she talks with Me now");

        let mut s = with_bruno(103);
        s.hears("where is the bank?");
        assert_eq!(s.says(40.0).len(), 1, "Me is nearer");
        s.partners.borrow_mut().talks("Bruno", "ana lind".into(), NOW + s.now as u64);
        s.hears("where can i hunt here?");
        assert!(s.says(40.0).is_empty(), "Me has talked with her too, but Bruno did last");
        s.hears("where can i hunt here Me?");
        assert_eq!(s.says(40.0).len(), 1, "asked by name");

        let mut s = with_bruno(103);
        s.partners.borrow_mut().talks("Carla", "ana lind".into(), NOW);
        s.hears("where is the bank?");
        assert_eq!(s.says(40.0).len(), 1, "Carla is not there any more");
        s.partners.borrow_mut().talks("Bruno", "ana lind".into(), NOW + s.now as u64);
        s.now += STILL_TALKING_SECONDS + 1.0;
        s.hears("how do i leave the island?");
        assert_eq!(s.says(40.0).len(), 1, "that was a while ago");
    }

    #[test]
    fn of_two_bots_out_of_each_others_sight_one_answers() {
        let mut s = Setup::new();
        s.facts.on_island = true;
        s.partners.borrow_mut().takes("Bruno", "ana lind".into(), NOW, 0.0);
        s.hears("where is the bank?");
        assert!(s.says(40.0).is_empty(), "Bruno has just taken that on");
        s.hears("where is the bank?");
        assert!(s.partners.borrow().taken_by_another("Bruno", "ana lind", NOW + s.now as u64));
        assert_eq!(s.says(40.0).len(), 1, "that is another question");
        s.partners.borrow_mut().takes("Bruno", "ana lind".into(), NOW + s.now as u64, 6.5);
        assert!(s.partners.borrow().taken_by_another("Me", "ana lind", NOW + s.now as u64 + 6), "not said yet");
        s.hears("where is the bank Me?");
        assert_eq!(s.says(40.0).len(), 1, "asked by name");
    }

    #[test]
    fn a_bot_asking_still_needs_a_name_in_a_crowd() {
        let mut s = Setup::new();
        let pos = Position::new(103, 100, 7);
        let thing = crate::world::tests::creature(21, "Bruno", true, 0);
        s.world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
        s.bots = HashSet::from(["ana lind".into(), "bruno".into()]);
        s.hears("where can i hunt here?");
        assert!(s.says(20.0).is_empty(), "a bot asked");
    }

    #[test]
    fn a_channel_question_to_everyone_gives_no_clue_where_the_player_is() {
        let mut s = Setup::new();
        s.world.rules = crate::profile::PROFILES.iter().map(|p| p.rules()).find(|r| r.talk.public.is_some()).unwrap();
        s.talker.channel.joined = true;
        s.world.stats.level = 8;
        s.facts.on_island = true;
        for answer in s.defs.tongues.iter_mut().flat_map(|t| &mut t.answers).filter(|a| a.game && !a.beginners) {
            answer.say.retain(|line| line.contains("{city}"));
        }
        let scene = scene(&s.world, &s.defs, &s.bots, &s.people, &s.partners, &s.facts, false, 1.0);
        for text in ["bank?", "where can i hunt?", "Me where can i hunt?"] {
            let question = Event::Heard {
                speaker: "Visitor".into(),
                class: ot_game::Voice::Channel,
                text: text.into(),
                pos: None,
                channel: Some(s.world.rules.talk.public.unwrap().0),
            };
            s.talker.on_events(&[question], &scene, &|_, _| false, &mut s.rng);
            assert_eq!(s.talker.channel.answer.is_some(), text.starts_with("Me"));
        }
    }

    #[test]
    fn away_from_the_island_only_ordinary_answers_fit() {
        let mut s = Setup::new();
        s.hears("where is the bank?");
        assert!(s.says(40.0).is_empty());
        s.hears("where can i hunt here?");
        let said = s.says(40.0);
        assert!(said.len() == 1 && !said[0].contains("rats"), "{said:?}");
    }

    #[test]
    fn on_the_island_directions_win_a_tie_in_either_language() {
        let mut s = Setup::new();
        s.facts.on_island = true;
        for (question, word) in [
            ("where can i hunt here?", "rats"),
            ("¿dónde puedo cazar?", "ratas"),
            ("how do i get a vocation?", "oracle"),
            ("como salgo de la isla?", "oraculo"),
            ("bank? gracias", "paulie"), // Even with a match of the same length in the previous language.
            ("donde esta el banco?", "paulie"),
            ("where can i sell my armor?", "trade"),
            ("donde compro armas?", "trade"),
            ("i'm new", "rats"),
            ("soy nuevo", "ratas"),
            ("any quests here?", "vascalir"),
            ("hay misiones?", "vascalir"),
        ] {
            s.hears(question);
            let said = s.says(40.0);
            assert!(said.len() == 1 && said[0].contains(word), "{question}: {said:?}");
        }
    }

    #[test]
    fn an_answer_that_comes_too_late_is_not_given() {
        let mut s = Setup::new();
        s.hears("how are you?");
        s.now += 60.0; // a fight
        assert!(s.says(12.0).is_empty());
        s.hears("how are you?");
        s.world.apply(Report::TileRemove { pos: Position::new(101, 100, 7), stack_pos: 1 }, s.now, &mut Vec::new());
        assert!(s.says(12.0).is_empty(), "they walked off");
    }

    #[test]
    fn it_remembers_only_whom_it_knows() {
        let mut s = Setup::new();
        let answers = |s: &Setup, known: bool| {
            let said = words_of("do you remember me");
            closest(&s.defs.tongues[0].answers, &said, known, s.facts.on_island).unwrap().1.say.clone()
        };
        s.hears("do you remember me?");
        let said = s.says(12.0)[0].replace("Ana", "{name}");
        assert!(answers(&s, false).contains(&said) && !answers(&s, true).contains(&said), "{said}");
    }

    #[test]
    fn two_bots_do_not_talk_for_ever() {
        let mut s = Setup::new();
        s.bots.insert("ana lind".into());
        let mut said = 0;
        for _ in 0..20 {
            s.hears("how are you Me?");
            said += s.says(12.0).len();
        }
        assert_eq!(said, 2);
        s.hears("how many dragons fit in a house Me?");
        assert!(s.says(12.0).is_empty());
    }

    #[test]
    fn small_talk_skips_the_nearest_stranger_with_a_skull() {
        let mut s = Setup::new();
        s.still = true;
        s.defs.strangers = 1.0;
        s.world.creatures.get_mut(&20).unwrap().skull = ot_game::Skull::Red;
        s.another_player();
        let said = s.says(300.0);
        assert_eq!(said.len(), 1);
        assert!(s.talker.began.contains_key("other"));
    }

    #[test]
    fn a_friend_hears_about_yesterday() {
        let mut s = Setup::new();
        let moment = |what, days: u64| Moment { what, name: "Ana Lind".into(), at: NOW - days * 86_400, place: None };
        s.people = People::remember(
            crate::memory::Remembered { moments: vec![moment(What::Hunted, 1)], ..Default::default() },
            None,
        );
        (s.defs.strangers, s.defs.friends, s.defs.shared_past) = (1.0, 1.0, 1.0);
        assert!(s.says(300.0).is_empty(), "not while it is busy");
        s.still = true;
        let said = s.says(600.0);
        assert!(said.len() == 1 && said[0].contains("yesterday") && said[0].contains("Ana"), "once: {said:?}");
        s.now += s.defs.again_minutes * 60.0;
        assert_eq!(s.says(300.0).len(), 1);
    }

    #[test]
    fn a_file_with_a_wrong_line_is_refused() {
        let check = |change: &dyn Fn(&mut TalkDefs)| {
            let mut defs = Setup::new().defs;
            change(&mut defs);
            defs.check(200).is_err()
        };
        assert!(!check(&|_| ()));
        assert!(check(&|defs| defs.tongues[0].unsure.push("i have {gold}".into())));
        assert!(check(&|defs| defs.tongues[0].openers[0].about = Some("danced".into())));
        assert!(check(&|defs| defs.slips = 2.0));
    }
}
