//! The good and the bad sides of players. Each bot has one temperament, drawn
//! once from its name, so it is the same bot every day: most are friendly or
//! mind their own business, a few push in on others or steal, and one in many
//! picks fights. What each temperament does, and how likely it is, stands in
//! `behavior/temperament.toml`, with the one switch that keeps real players
//! from ever being attacked.
//!
//! A bot also remembers who helped it, who hurt it and whom it hunted with, from
//! one run of the program to the next (see `memory`), and what that makes them to
//! it (see `relations`).

use super::mood::Mood;
use super::relations::{RelationDefs, Tie};
use super::skull_hunt::Replies;
use super::talk::channel::{Kind as News, Story as ChannelStory, WARNING_SECONDS};
use super::{Brain, World};
use crate::api::stories::{Story, Topic};
use crate::memory::{Bond, Hunts, Moment, Pen, Promotion, Remembered, Voyage, What};
use crate::rng::Rng;
use crate::wardrobe::today;
use ot_game::{CreatureKind, Position};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct Temperament {
    pub name: String,
    /// How many bots are like this, against the other temperaments.
    pub chance: f64,
    /// How likely it joins in when it sees a player in trouble with a monster.
    pub helps: f64,
    /// Hunts where others hunt already and goes for monsters others are at.
    pub takes_monsters: bool,
    /// Opens the bodies of what others killed.
    pub steals: bool,
    /// How likely it fights a player who attacks it, instead of only running.
    pub fights_back: f64,
    /// Attacks players of its own accord.
    pub attacks: bool,
    /// How likely it comes to blows with somebody who goes on taking what is its own
    /// after it has asked them to stop.
    pub quarrels: f64,
    /// For about how many minutes it follows somebody who is not alone, before it lets
    /// them go: only of one that attacks.
    pub follows: f64,
    /// How likely such a one hunts on with the server's mark on it, instead of hiding.
    pub hunts_marked: f64,
    /// How likely, on any one day, it gets naughty late in the day, after hours of hunting,
    /// and goes for others like a killer.
    pub late: f64,
}

impl Temperament {
    /// Minds its own business.
    pub fn neutral() -> Self {
        Self {
            name: "neutral".into(),
            chance: 1.0,
            helps: 0.0,
            takes_monsters: false,
            steals: false,
            fights_back: 0.0,
            attacks: false,
            quarrels: 0.0,
            follows: 0.0,
            hunts_marked: 0.0,
            late: 0.0,
        }
    }
}

/// What bots may do to real players.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RealPlayers {
    /// Never strike at one, not even at one who attacks.
    #[default]
    Off,
    /// Defend themselves and friends while the attacker keeps fighting.
    Defend,
    /// Treat them as bots treat each other.
    Full,
}

impl RealPlayers {
    pub const NAMES: &'static str = "\"off\", \"defend\" or \"full\"";

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "off" => Some(Self::Off),
            "defend" => Some(Self::Defend),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

/// A number between 0 and 1 that is always the same for the same words.
pub(super) fn lot(words: &str) -> f64 {
    // FNV-1a.
    let hash =
        words.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
    // Names that differ by a letter must not land side by side: stirred once more.
    let mut mixed = hash;
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^= mixed >> 31;
    (mixed >> 11) as f64 / (1u64 << 53) as f64
}

/// One that gets naughty does so this many hours before the daily restart, and after so
/// many hours of hunting that day: the least and the most, by bot and day.
const LATE_HOURS: (f64, f64) = (1.5, 4.0);
const ENOUGH_HOURS: (f64, f64) = (2.5, 5.0);
/// For about so many minutes it follows somebody then.
const LATE_FOLLOWS: f64 = 2.0;

/// The server's day, as a bot has spent it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Today {
    /// The number of the day.
    pub day: i64,
    /// Seconds of hunting in it.
    pub hunted: f64,
    /// Seconds until the restart that ends it.
    pub left: f64,
}

impl Temperament {
    /// Whether this one is naughty now: it leans that way, this is its day for it, it is
    /// late, and it has hunted for hours.
    pub fn is_late_and_naughty(&self, bot: &str, today: &Today) -> bool {
        let lot = |what: &str| lot(&format!("{} {what} {}", bot.to_lowercase(), today.day));
        let hours = |(least, most): (f64, f64), what: &str| (least + (most - least) * lot(what)) * 3600.0;
        !self.attacks
            && self.late > 0.0
            && today.left <= hours(LATE_HOURS, "late")
            && today.hunted >= hours(ENOUGH_HOURS, "enough")
            && lot("naughty") < self.late
    }

    /// What becomes of it then.
    pub fn turned_naughty(&self) -> Temperament {
        Temperament { attacks: true, follows: self.follows.max(LATE_FOLLOWS), ..self.clone() }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Temperaments {
    /// The one switch for real players. Bots still fight each other.
    pub real_players: RealPlayers,
    pub never_hunted: Vec<String>,
    /// Whether thieves take from real players' kills too, or only from other bots'.
    pub steal_from_real_players: bool,
    pub lines: super::duel::Lines,
    pub quarrel_lines: super::quarrel::Lines,
    pub thief_lines: super::caught::Lines,
    pub kinds: Vec<Temperament>,
}

impl Temperaments {
    pub(crate) fn may_hunt(&self, name: &str) -> bool {
        !name.is_empty() && (self.never_hunted.is_empty() || !self.never_hunted.contains(&name.to_lowercase()))
    }

    /// The temperament of the bot of this name: always the same for the same
    /// name and the same chances. `forced` names one outright (the bots file).
    pub fn of(&self, bot: &str, forced: Option<&str>) -> Temperament {
        if let Some(kind) = forced.and_then(|name| self.kinds.iter().find(|k| k.name.eq_ignore_ascii_case(name))) {
            return kind.clone();
        }
        let total: f64 = self.kinds.iter().map(|k| k.chance).sum();
        if total <= 0.0 {
            return Temperament::neutral();
        }
        let mut at = lot(&bot.to_lowercase()) * total;
        for kind in &self.kinds {
            if at < kind.chance {
                return kind.clone();
            }
            at -= kind.chance;
        }
        self.kinds.last().cloned().unwrap_or_else(Temperament::neutral)
    }
}

/// How the bot stands with somebody at this moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Standing {
    /// Above zero: a friend. Below: somebody to be wary of.
    pub score: f64,
    pub helped: u32,
    pub hurt: u32,
    pub stole: u32,
    pub killed: u32,
    /// How often they hunted side by side, as far back as the bot remembers.
    pub hunted: u32,
    /// What all that makes them to the bot.
    pub tie: Tie,
}

/// The same thing is not noted twice within this time.
const NOTE_AGAIN_SECONDS: f64 = 120.0;
/// One long hunt together is one, whatever interrupts it.
const HUNT_AGAIN_SECONDS: f64 = 1800.0;
/// A fight involving a real player is left alone for this long after the last blow.
const FEUD_SECONDS: f64 = 15.0;
/// A choice made about somebody holds this long.
const CHOICE_HOLDS_SECONDS: f64 = 600.0;
/// That the bot went for somebody first is held in mind this long: what they
/// do to it in that time is not held against them.
pub(super) const PICKED_ON_SECONDS: f64 = 3600.0;
/// Whoever was still at the bot this shortly before it died has killed it.
pub(super) const KILLED_WITHIN_SECONDS: f64 = 3.0;
/// After this long, what somebody did hurts half as much.
const SORE_HALF_SECONDS: f64 = 12.0 * 3600.0;
/// So many of the things somebody did are kept in mind, the latest ones.
const MOMENTS: usize = 200;
const OWN_DOING_SECONDS: u64 = 3600;

#[derive(Clone, Debug)]
enum Until {
    Fixed(f64),
    Hunt { replies: Rc<Replies>, offset: f64 },
}

impl Until {
    fn end(&self) -> f64 {
        match self {
            Self::Fixed(at) => *at,
            Self::Hunt { replies, offset } => replies.until.get() - offset,
        }
    }
}

/// Who the bot has met, by lower-case name, and what it decided about them
/// lately. It outlives a session: a bot that died and came back is the same
/// bot. Every time given to it is the session's; it keeps its own clock.
#[derive(Clone, Debug, Default)]
pub struct People {
    known: HashMap<String, Bond>,
    /// What they did, oldest first.
    moments: Vec<Moment>,
    grudges_since: u64,
    /// Keep the latest even when a busy week pushes it out of the last 200 entries.
    pub(super) last_avenged: Option<u64>,
    /// When it hunted with whom, oldest first, in seconds since 1970.
    hunts: HashMap<String, Vec<u64>>,
    /// Where the lines between friend, rival and the rest are.
    defs: RelationDefs,
    /// Who was in a fight involving a real player, and when.
    feuds: HashMap<String, f64>,
    /// Where it has sailed, oldest first.
    voyages: Vec<Voyage>,
    pub(super) promotion: Promotion,
    pub(super) depot: Option<crate::memory::Depot>,
    last_equipment: Option<f64>,
    grounds: HashMap<Position, Hunts>,
    /// What this visit brought in, before averaging it with older ones.
    pub(super) last_gain: Option<(Position, bool)>,
    /// The visit ended in death, even if the ground wasn't to blame.
    pub(super) fatal_visit: Option<Position>,
    pub recent_prey: super::hunting::Recent,
    /// When each thing was last noted, by name and what it was.
    noted: HashMap<(String, &'static str), f64>,
    /// Who was at the bot last, and when.
    at_it: HashMap<String, f64>,
    /// Where the bot is, for the memory of what happens there.
    pub here: Option<Position>,
    /// Writes down what is to outlive the program.
    pen: Option<Pen>,
    /// The same names as they are written.
    names: HashMap<String, String>,
    choices: HashMap<(String, &'static str), (bool, f64)>,
    /// When the bot last went for somebody of its own accord, and for whom.
    picked_at: Option<f64>,
    /// The server's day by its number, and how many seconds of it the bot has hunted.
    hunted: (i64, f64),
    /// Count even a second fall of the same player, but never seek one.
    pub(super) fallen_today: Vec<String>,
    fallen_day: i64,
    // These outlast a login and the ordinary hour for answering a fight.
    pub(super) mood_victim: Option<String>,
    pub(super) asked_today: std::collections::HashSet<String>,
    /// Until when a thief has had enough of what real players leave behind.
    content_until: f64,
    /// Until when a thief that was told off keeps its hands off what others killed.
    hands_off_until: f64,
    /// A blow from before we set out is still an attack when we hear about it later.
    picked_on: Vec<(String, f64, Until)>,
    /// Whose return blows count as self-defence after we helped a friend, and until when.
    helped_against: HashMap<String, f64>,
    /// What happened between the bot and others, in plain words, for the log;
    /// and when each thing was last told, so nothing is told over and over.
    news: Vec<Story>,
    own_skull: Option<&'static str>,
    /// The highest level seen across logins, including remembered hunting trips.
    pub(super) highest_level: u16,
    /// Still worth mentioning when asked, even after the story went out.
    pub(super) last_find: Option<String>,
    /// One recent thing to tell. A death has to wait for the next login.
    to_tell: Option<(ChannelStory, f64)>,
    /// Count even what was told too recently to go in the log again.
    pub(crate) facts: Vec<crate::day::Fact>,
    /// Those of them that belong in the bot's diary.
    lasting: Vec<String>,
    told: HashMap<String, f64>,
    /// Login notices are throttled across reconnects, and never written to memory.
    last_online: HashMap<String, f64>,
    /// When this memory began, and how long after that the session did.
    born: Option<std::time::Instant>,
    session_began: f64,
}

impl People {
    /// Whom the bot knew when the program last ended, and the pen for what is to come.
    pub fn remember(remembered: Remembered, pen: Option<Pen>) -> Self {
        let now = today();
        let mut people = Self { pen, grudges_since: remembered.grudges_since.unwrap_or(now), ..Self::default() };
        for (name, bond) in remembered.bonds {
            people.names.insert(name.to_lowercase(), name.clone());
            people.known.insert(name.to_lowercase(), bond);
        }
        for moment in remembered.moments.iter().filter(|moment| moment.what == What::Hunted) {
            people.hunts.entry(moment.name.to_lowercase()).or_default().push(moment.at);
        }
        // Its clock starts at zero now: what was before lies below that.
        for moment in remembered.moments.iter().filter(|moment| moment.what == What::PickedOn) {
            let at = -(now.saturating_sub(moment.at) as f64);
            people.picked_at = Some(at);
            people.picked_on.push((moment.name.to_lowercase(), at, Until::Fixed(at + PICKED_ON_SECONDS)));
        }
        people.last_avenged = remembered.moments.iter().filter(|m| m.what == What::Avenged).map(|m| m.at).max();
        people.moments = remembered.moments;
        people.voyages = remembered.voyages;
        people.highest_level = remembered.grounds.values().map(|h| h.died_level.max(h.ran_level)).max().unwrap_or(0);
        people.promotion = remembered.promotion;
        people.depot = remembered.depot;
        people.grounds = remembered.grounds;
        people
    }

    pub fn grounds(&self) -> &HashMap<Position, Hunts> {
        &self.grounds
    }

    pub fn hunted_at(&mut self, center: Position, note: impl FnOnce(&mut Hunts)) {
        self.fatal_visit = None;
        let hunts = self.grounds.entry(center).or_default();
        note(hunts);
        if let Some(pen) = &self.pen {
            pen.hunted(center, *hunts);
        }
    }

    /// Where the lines are, from the behavior files.
    pub fn draw_the_lines(&mut self, defs: &RelationDefs) {
        self.defs.clone_from(defs);
    }

    pub(super) fn remember_depot(&mut self, contents: &crate::memory::Depot) {
        if let Some(pen) = &self.pen {
            pen.depot(contents);
        }
        self.depot = Some(contents.clone());
    }

    pub(super) fn depot_move(&mut self, line: String, equipment: bool, now: f64) {
        let at = now + self.session_began;
        if equipment && self.last_equipment.is_none_or(|last| at - last >= 3600.0) {
            self.last_equipment = Some(at);
            self.lasting.push(line.clone());
        }
        self.news.push(line.into());
    }

    pub(super) fn remember_promotion(&mut self, state: Promotion) {
        self.promotion = state;
        if let Some(pen) = &self.pen {
            pen.promotion(state);
        }
    }

    /// The bot came ashore in another city.
    pub fn sailed(&mut self, voyage: Voyage) {
        if let Some(pen) = &self.pen {
            pen.sailed(&voyage);
        }
        self.voyages.push(voyage);
    }

    pub fn voyages(&self) -> &[Voyage] {
        &self.voyages
    }

    /// A new session begins: its clock starts at zero, this one goes on.
    pub fn begin_session(&mut self) {
        let born = *self.born.get_or_insert_with(std::time::Instant::now);
        self.session_began = born.elapsed().as_secs_f64();
        self.feuds.clear();
    }

    pub(super) fn note_login(&mut self, name: &str, now: f64) -> bool {
        let at = self.session_began + now;
        self.last_online.retain(|_, last| at - *last < 3600.0);
        if let std::collections::hash_map::Entry::Vacant(slot) = self.last_online.entry(name.to_lowercase()) {
            slot.insert(at);
            return true;
        }
        false
    }

    pub(super) fn happened(&mut self, kind: News, what: String, now: f64) {
        if kind == News::Found && super::talk::channel::name_ok(&what) {
            self.last_find = Some(what.to_lowercase());
        }
        self.offer_news(ChannelStory::Plain(kind, what), now);
    }

    pub(super) fn offer_news(&mut self, story: ChannelStory, now: f64) {
        let at = self.session_began + now;
        let replace = |(old, since): &(ChannelStory, f64)| {
            story.kind().replaces(old.kind()) || (old.kind() == News::Killer && at - since >= WARNING_SECONDS)
        };
        if self.to_tell.as_ref().is_none_or(replace) {
            self.to_tell = Some((story, at));
        }
    }

    /// Only warn about a player if that very blow was theirs to answer for.
    pub(super) fn death_news(&mut self, last: Option<&(f64, CreatureKind, String)>, now: f64) {
        let hit = |name: &str, at: f64| {
            matches!(&self.to_tell, Some((ChannelStory::Plain(News::Hit, who), when))
                if who == name && *when == self.session_began + at)
        };
        let (kind, what) = match last {
            Some((_, CreatureKind::Monster, name)) => (News::Lost, name.clone()),
            Some((at, CreatureKind::Player, name)) if hit(name, *at) => (News::Fell, name.clone()),
            _ => (News::Died, String::new()),
        };
        self.happened(kind, what, now);
    }

    pub(super) fn take_news(&mut self, now: f64) -> Option<(ChannelStory, f64)> {
        let (story, at) = self.to_tell.take()?;
        Some((story, self.session_began + now - at))
    }

    /// Somebody came to the bot's help.
    pub fn helped(&mut self, name: &str, now: f64) {
        self.befell(name, What::Helped, Story::helped(name), now);
    }

    /// Somebody gave the bot a potion, or cast a healing spell on it.
    pub fn healed(&mut self, name: &str, now: f64) {
        self.befell(
            name,
            What::Healed,
            Topic::Help.story(format!("is healed by {name}")).in_log(format!("was healed by {name}")),
            now,
        );
    }

    /// Somebody gave the bot something to keep.
    pub fn given(&mut self, name: &str, what: &str, now: f64) {
        self.befell(
            name,
            What::Gave,
            Topic::Help.story(format!("gets {what} from {name}")).in_log(format!("got {what} from {name}")),
            now,
        );
    }

    /// They are out hunting side by side.
    pub fn hunts_with(&mut self, name: &str, now: f64) {
        self.befell(name, What::Hunted, Topic::Hunt.story(format!("hunts side by side with {name}")), now);
    }

    /// Notes it, tells it, and says so when it makes them somebody else to the bot.
    fn befell(&mut self, name: &str, what: What, story: Story, now: f64) {
        let before = self.standing(name).tie;
        if !self.note(name, what, now) {
            return;
        }
        self.tell_for_good(story, now);
        let tie = self.standing(name).tie;
        if tie != before && tie != Tie::Stranger {
            self.tell_for_good(format!("now thinks of {name} as {}", tie.in_words()), now);
        }
    }

    /// It has hunted for so many more seconds of this day. Returns how many it is by now.
    pub fn hunted_today(&mut self, day: i64, seconds: f64) -> f64 {
        if self.hunted.0 != day {
            self.hunted = (day, 0.0);
        }
        self.hunted.1 += seconds;
        self.hunted.1
    }

    pub(super) fn count_falls_on(&mut self, day: i64) {
        if self.fallen_day != day {
            self.fallen_day = day;
            self.fallen_today.clear();
            self.mood_victim = None;
            self.asked_today.clear();
        }
    }

    /// The bot goes for somebody of its own accord.
    pub fn picks_on(&mut self, name: &str, now: f64) {
        self.excuse_replies(name, now, PICKED_ON_SECONDS);
        self.record_pick(name, now);
    }

    pub(super) fn record_pick(&mut self, name: &str, now: f64) {
        self.facts.push(crate::day::Fact::Picked(name.into()));
        self.picked_at = Some(now + self.session_began);
        self.keep(name, What::PickedOn, None);
    }

    pub(super) fn excuse_replies(&mut self, name: &str, now: f64, seconds: f64) {
        self.excuse(name, now, Until::Fixed(now + self.session_began + seconds));
    }

    /// Keep the first sighting, even when we join the attack later.
    pub(super) fn excuse_hunt(&mut self, name: &str, now: f64, session: f64, replies: &Rc<Replies>) {
        if self
            .picked_on
            .iter()
            .any(|(_, _, end)| matches!(end, Until::Hunt { replies: r, .. } if Rc::ptr_eq(r, replies)))
        {
            return;
        }
        let offset = session - self.session_began;
        self.excuse(name, now, Until::Hunt { replies: Rc::clone(replies), offset });
    }

    fn excuse(&mut self, name: &str, now: f64, until: Until) {
        let at = now + self.session_began;
        // A blow is remembered for a minute, and what excused it just as long.
        self.picked_on.retain(|(_, _, when)| at < when.end() + 60.0);
        self.picked_on.push((name.to_lowercase(), at, until));
    }

    pub(super) fn answered_hunt(&self, name: &str, now: f64) {
        let at = now + self.session_began;
        for (who, since, until) in &self.picked_on {
            if let Until::Hunt { replies, offset } = until {
                if at >= *since && who.eq_ignore_ascii_case(name) {
                    replies.answered(at + offset);
                }
            }
        }
    }

    /// How long ago the bot last went for somebody of its own accord.
    pub fn seconds_since_pick(&self, now: f64) -> Option<f64> {
        self.picked_at.map(|at| now + self.session_began - at)
    }

    /// The bot has an eye on a body of a real player's hunt, and leaves them in peace for so
    /// many seconds. That holds when it comes back into the game, too.
    pub fn robs(&mut self, content_for: f64, now: f64) {
        self.content_until = now + self.session_began + content_for;
    }

    pub fn is_content(&self, now: f64) -> bool {
        now + self.session_began < self.content_until
    }

    /// It was told off for stealing, and lets it be for so many seconds. That, too, holds
    /// when it comes back into the game.
    pub fn told_off(&mut self, for_seconds: f64, now: f64) {
        self.hands_off_until = now + self.session_began + for_seconds;
    }

    pub fn keeps_hands_off(&self, now: f64) -> bool {
        now + self.session_began < self.hands_off_until
    }

    pub(super) fn answers_mood(&self, name: &str) -> bool {
        self.mood_victim.as_ref().is_some_and(|who| who.eq_ignore_ascii_case(name))
    }

    pub(super) fn picked_on(&self, name: &str, now: f64) -> bool {
        let (at, name_lower) = (now + self.session_began, name.to_lowercase());
        self.answers_mood(name)
            || self.picked_on.iter().any(|(who, since, until)| *who == name_lower && *since <= at && at < until.end())
    }

    pub(super) fn recently_excused(&self, name: &str, now: f64) -> bool {
        let (at, key) = (now + self.session_began, name.to_lowercase());
        self.picked_on.iter().any(|(who, _, until)| *who == key && (0.0..30.0).contains(&(at - until.end())))
    }

    pub(super) fn helps_against(&mut self, name: &str, now: f64) {
        let at = now + self.session_began;
        self.helped_against.retain(|_, until| at < *until);
        self.helped_against.insert(name.to_lowercase(), at + 600.0);
    }

    pub(super) fn helped_against(&self, name: &str, now: f64) -> bool {
        self.helped_against.get(&name.to_lowercase()).is_some_and(|until| now + self.session_began < *until)
    }

    /// Somebody attacked the bot. Not held against those it went for first, nor against anybody
    /// while it helps a friend: they may be helping theirs.
    pub fn hurt(&mut self, name: &str, now: f64) {
        let helping = self.helped_against.values().any(|until| now + self.session_began < *until);
        if helping || self.picked_on(name, now) {
            return;
        }
        self.at_it.insert(name.to_string(), now + self.session_began);
        self.befell(
            name,
            What::Attacked,
            Topic::Fight.story(format!("is attacked by {name}")).in_log(format!("{name} attacked them")),
            now,
        );
    }

    /// Whether this player did the bot a wrong in the last half minute of this life, and nothing
    /// has excused their blows since.
    pub(super) fn hurt_lately(&self, name: &str, now: f64) -> bool {
        let (at, key) = (now + self.session_began, name.to_lowercase());
        self.at_it.get(name).is_some_and(|&hurt| {
            at - hurt < 30.0 && !self.picked_on.iter().any(|(who, _, until)| *who == key && until.end() > hurt)
        })
    }

    /// Each death counts, even when two fights end a few minutes apart.
    pub(super) fn avenged(&mut self, name: &str) {
        let now = today();
        self.last_avenged = Some(now);
        let grudge = self.known.get_mut(&name.to_lowercase()).filter(|b| b.score(now) < 0.0);
        let bond = grudge.map(|bond| {
            bond.note(What::Avenged, now);
            *bond
        });
        self.keep(name, What::Avenged, bond);
        let line = if bond.is_some() {
            format!("bears less of a grudge after {name} fell in the fight")
        } else {
            format!("fought until {name} fell")
        };
        self.lasting.push(line);
    }

    /// Somebody took something out of the body of what the bot had killed.
    pub fn stole(&mut self, name: &str, now: f64) {
        self.lost_loot(name, true, now);
    }

    pub(super) fn lost_loot(&mut self, name: &str, certain: bool, now: f64) {
        // Losing loot can itself cost a friendship. Check the tie first.
        let theft = certain && !self.hunted_with_or_friend(name);
        self.befell(
            name,
            if theft { What::Stole } else { What::TookLoot },
            Story::from(format!("loses loot to {name}")).in_log(format!("{name} stole from what they killed")),
            now,
        );
    }

    /// The bot died. Only the player who struck last killed it: a blow shortly before a
    /// monster's may have been meant for the monster.
    pub fn died(&mut self, last_blow_by: Option<&str>, now: f64) {
        let at = now + self.session_began;
        let at_it = std::mem::take(&mut self.at_it);
        let killer = last_blow_by.filter(|name| !self.answers_mood(name)).and_then(|name| at_it.get_key_value(name));
        if let Some((name, _)) = killer.filter(|(_, last)| at - **last < KILLED_WITHIN_SECONDS) {
            self.befell(
                name,
                What::Killed,
                Topic::Fight.story(format!("is killed by {name}")).in_log(format!("{name} killed them")),
                now,
            );
        }
    }

    pub(super) fn sees_own_skull(&mut self, world: &World) {
        let Some(me) = world.me() else { return };
        let mark = super::skull_hunt::colour(me.skull);
        if self.own_skull != mark {
            self.own_skull = mark;
            self.skull_story(mark.map_or_else(|| "the skull is gone".into(), |c| format!("has a {c} skull now")));
        }
    }

    // Already once per change. Keep the whole fight in order, even between two reads of the log.
    pub(super) fn skull_story(&mut self, line: String) {
        self.lasting.push(line.clone());
        self.news.push(Topic::Fight.story(line));
    }

    /// Something for the log, once in a while at most.
    pub fn tell(&mut self, what: impl Into<Story>, now: f64) {
        let what = what.into();
        let at = now + self.session_began;
        self.told.retain(|_, told| at - *told < NOTE_AGAIN_SECONDS);
        if !self.told.contains_key(&what.log) {
            self.told.insert(what.log.clone(), at);
            self.news.push(what);
        }
    }

    /// The same, for what the bot will still know in a month: it goes into its diary.
    pub fn tell_for_good(&mut self, what: impl Into<Story>, now: f64) {
        let before = self.news.len();
        self.tell(what, now);
        self.lasting.extend(self.news[before..].iter().map(|story| story.log.clone()));
    }

    /// What there is for the diary since the last time this was asked.
    pub fn lasting(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lasting)
    }

    /// What there is to tell since the last time this was asked.
    pub fn news(&mut self) -> Vec<String> {
        self.stories().into_iter().map(|story| story.log).collect()
    }

    pub(crate) fn stories(&mut self) -> Vec<Story> {
        std::mem::take(&mut self.news)
    }

    /// Whether this was new, and counted.
    fn note(&mut self, name: &str, what: What, now: f64) -> bool {
        let at = now + self.session_began;
        let key = (name.to_lowercase(), what.name());
        let again = if what == What::Hunted { HUNT_AGAIN_SECONDS } else { NOTE_AGAIN_SECONDS };
        if self.noted.get(&key).is_some_and(|last| at - last < again) {
            // The pack counts each body once. Two bodies in quick succession
            // still count separately, even when standing and the story wait.
            if what == What::Stole {
                self.keep(name, what, None);
            }
            return false;
        }
        self.noted.insert(key, at);
        self.names.insert(name.to_lowercase(), name.to_string());
        let bond = self.known.entry(name.to_lowercase()).or_default();
        bond.note(what, today());
        let bond = *bond;
        if what == What::Hunted {
            self.hunts.entry(name.to_lowercase()).or_default().push(today());
        }
        self.keep(name, what, Some(bond));
        true
    }

    /// Into the memory, and onto paper.
    fn keep(&mut self, name: &str, what: What, bond: Option<Bond>) {
        let moment = Moment { what, name: name.to_string(), at: today(), place: self.here };
        if let Some(pen) = &self.pen {
            pen.write(&moment, bond);
        }
        self.moments.push(moment);
        let spare = self.moments.len().saturating_sub(MOMENTS);
        self.moments.drain(..spare);
    }

    pub fn standing(&self, name: &str) -> Standing {
        let name = name.to_lowercase();
        self.known.get(&name).map(|bond| self.stands(&name, bond)).unwrap_or_default()
    }

    /// How the bot stands with the one of this lower-case name.
    fn stands(&self, name: &str, bond: &Bond) -> Standing {
        let (now, hunts) = (today(), self.hunts.get(name).map_or(&[][..], Vec::as_slice));
        let (score, since) = (bond.score(now), self.defs.lately(now));
        let lately = hunts.iter().filter(|at| **at >= since).count() as u32;
        let Bond { helped, hurt, stole, killed, .. } = *bond;
        let tie = self.defs.tie(score, lately);
        Standing { score, helped, hurt, stole, killed, hunted: hunts.len() as u32, tie }
    }

    pub fn tie(&self, name: &str) -> Tie {
        self.standing(name).tie
    }

    /// Four points make a grudge. Its age runs from the last wrong. Leave out
    /// the hour after the bot went for anybody, since those who strike it
    /// may be defending themselves or a friend.
    pub(super) fn grudge(&self, name: &str) -> Option<(Tie, u64)> {
        let tie = self.tie(name);
        if !tie.grudge() {
            return None;
        }
        // Of what a full diary has dropped nobody knows any more whether the bot began.
        let dropped = self.moments.first().filter(|_| self.moments.len() >= MOMENTS);
        let mut own_doing_until = dropped.map_or(0, |oldest| oldest.at + OWN_DOING_SECONDS);
        let (mut wrongs, mut last) = (0, None);
        for moment in &self.moments {
            let weight = match moment.what {
                What::PickedOn => {
                    own_doing_until = moment.at + OWN_DOING_SECONDS;
                    continue;
                }
                // That settled it. Only what came afterwards counts.
                What::Avenged if moment.name.eq_ignore_ascii_case(name) => {
                    (wrongs, last) = (0, None);
                    continue;
                }
                What::Stole => 1,
                What::Attacked => 2,
                What::Killed => 4,
                _ => continue,
            };
            if moment.at >= self.grudges_since && moment.at >= own_doing_until && moment.name.eq_ignore_ascii_case(name)
            {
                wrongs += weight;
                last = Some(moment.at);
            }
        }
        Some((tie, today().checked_sub(last.filter(|_| wrongs >= 4)?)?))
    }

    #[cfg(test)]
    pub(super) fn wronged_by(&mut self, name: &str) {
        self.hurt(name, -500.0);
        self.keep(name, What::Attacked, None);
    }

    /// See [`RelationDefs::stand_with_friends`].
    pub fn stands_with_friends(&self) -> f64 {
        self.defs.stand_with_friends
    }

    /// How likely the bot comes to somebody's help, being one who helps a stranger
    /// so often: never for one it holds a grudge against, nearly always for a friend.
    pub fn helps(&self, name: &str, a_stranger: f64) -> f64 {
        match self.tie(name) {
            tie if tie.grudge() => 0.0,
            tie if tie.good() => self.defs.help_friends.max(a_stranger),
            _ => a_stranger,
        }
    }

    /// This player struck a real player or was struck by one.
    pub fn saw_a_feud(&mut self, name: &str, now: f64) {
        self.feuds.retain(|_, at| now - *at < FEUD_SECONDS);
        self.feuds.insert(name.to_lowercase(), now);
    }

    /// Whether they are still in that fight.
    pub fn in_a_feud(&self, name: &str, now: f64) -> bool {
        self.feuds.get(&name.to_lowercase()).is_some_and(|at| now - at < FEUD_SECONDS)
    }

    /// How fresh the worst is that this one did to the bot, 0 to 1: half of it is gone
    /// after half a day.
    pub fn sore_about(&self, name: &str) -> f64 {
        let now = today();
        let weighs = |moment: &Moment| {
            let worst = match moment.what {
                What::Killed => 1.0,
                What::Attacked => 0.6,
                What::Stole | What::TookLoot => 0.4,
                _ => return 0.0,
            };
            worst * 0.5f64.powf(now.saturating_sub(moment.at) as f64 / SORE_HALF_SECONDS)
        };
        self.moments_with(name).map(weighs).fold(0.0, f64::max)
    }

    /// The last things there were with somebody, the latest first.
    pub fn moments_with<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Moment> {
        self.moments.iter().rev().filter(move |moment| moment.name.eq_ignore_ascii_case(name))
    }

    /// Decides once, by chance, whether to do `what` about this person, and
    /// stands by it for a while: nobody helps and turns away by turns.
    pub fn chooses(&mut self, name: &str, what: &'static str, chance: f64, rng: &mut Rng, now: f64) -> bool {
        let at = now + self.session_began;
        let key = (name.to_lowercase(), what);
        match self.choices.get(&key) {
            Some((choice, until)) if at < *until => *choice,
            _ => {
                self.choices.retain(|_, (_, until)| at < *until);
                let choice = chance > 0.0 && rng.range(0.0, 1.0) < chance;
                self.choices.insert(key, (choice, at + CHOICE_HOLDS_SECONDS));
                choice
            }
        }
    }

    /// The chances changed (the files were read again): every choice is made anew.
    pub fn forget_choices(&mut self) {
        self.choices.clear();
    }

    /// Everybody the bot remembers, friends first, by the name as it is written.
    pub fn known(&self) -> Vec<(&str, Standing)> {
        let one = |(key, bond)| (self.names.get(key).unwrap_or(key).as_str(), self.stands(key, bond));
        let mut all: Vec<(&str, Standing)> = self.known.iter().map(one).collect();
        all.sort_by(|a, b| b.1.score.total_cmp(&a.1.score).then(a.0.cmp(b.0)));
        all
    }

    /// For the debug view: "ana +2, a friend (helped 2, hurt 0)", friends first.
    pub fn summary(&self) -> Vec<String> {
        let line = |(name, s): (&str, Standing)| {
            let more = |count: u32, what: &str| if count > 0 { format!(", {what} {count}") } else { String::new() };
            let did = [more(s.stole, "stole"), more(s.killed, "killed"), more(s.hunted, "hunted together")].concat();
            let tie = s.tie.known().map_or(String::new(), |_| format!(", {}", s.tie.in_words()));
            format!("{} {:+.0}{tie} (helped {}, hurt {}{did})", name.to_lowercase(), s.score, s.helped, s.hurt)
        };
        self.known().into_iter().map(line).collect()
    }
}

impl Brain {
    /// Late in the server's day, after hours of hunting, some get naughty.
    pub(super) fn feels_the_hour(&mut self, world: &World, now: f64) {
        // Once a second is often enough for that.
        if self.counted_to.is_some_and(|at| now - at < 1.0) {
            return;
        }
        let since = self.counted_to.replace(now).unwrap_or(now);
        let clock = (self.clock)();
        let (Some(day), Some(left)) = (world.rules.day(clock), world.rules.restarts_after(clock)) else { return };
        let hunting = if self.status.doing == "hunting" { (now - since).clamp(0.0, 5.0) } else { 0.0 };
        let hunted = self.shared.people.borrow_mut().hunted_today(day, hunting);
        let today = Today { day, hunted, left };
        match self.mood {
            Mood::Bored { .. } => return,
            Mood::Over { day: d, .. } if day == d => return,
            Mood::Over { .. } => self.mood = Mood::Usual,
            Mood::Usual | Mood::Late => {}
        }
        if self.mood == Mood::Usual && self.try_mood(world, today, now, clock) {
            return;
        }
        let nature = || self.behavior.temperaments.of(&self.shared.born, self.shared.temperament.as_deref());
        let nature = if self.mood == Mood::Late { nature() } else { self.temper.clone() };
        let naughty = nature.is_late_and_naughty(&self.shared.born, &today);
        if naughty != (self.mood == Mood::Late) {
            self.mood = if naughty { Mood::Late } else { Mood::Usual };
            self.temper = if naughty { nature.turned_naughty() } else { nature };
            self.notes.push(if naughty {
                format!("feels like trouble: it is late, and they have hunted for {:.0} hours", hunted / 3600.0).into()
            } else {
                "is their old self again".into()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds() -> Temperaments {
        let kind = |name: &str, chance: f64| Temperament { name: name.into(), chance, ..Temperament::neutral() };
        Temperaments {
            real_players: RealPlayers::Off,
            never_hunted: Vec::new(),
            steal_from_real_players: false,
            lines: Default::default(),
            quarrel_lines: Default::default(),
            thief_lines: Default::default(),
            kinds: vec![kind("friendly", 0.4), kind("neutral", 0.4), kind("thief", 0.15), kind("killer", 0.05)],
        }
    }

    #[test]
    fn some_get_naughty_late_in_a_long_day_and_on_few_days() {
        let pushy = Temperament { late: 0.1, ..Temperament::neutral() };
        let late = Today { day: 0, hunted: 6.0 * 3600.0, left: 3600.0 };
        let days = |of: &Temperament, today: Today| {
            (0..1000).filter(|day| of.is_late_and_naughty("Tobrin Moss", &Today { day: *day, ..today })).count()
        };
        assert!((60..140).contains(&days(&pushy, late)), "{}", days(&pushy, late));
        // However often it is asked, a day is such a day or it is not.
        let on = |day: i64| pushy.is_late_and_naughty("Tobrin Moss", &Today { day, ..late });
        assert!((0..1000).all(|day| on(day) == on(day)));
        assert_eq!(days(&pushy, Today { hunted: 2.0 * 3600.0, ..late }), 0, "it has hardly hunted");
        assert_eq!(days(&pushy, Today { left: 5.0 * 3600.0, ..late }), 0, "the day is young");
        assert_eq!(days(&Temperament::neutral(), late), 0, "not in its nature");
        let naughty = pushy.turned_naughty();
        assert!(naughty.attacks && naughty.follows > 0.0);
        assert_eq!(days(&naughty, late), 0, "it is that already");
        // A new day begins with nothing.
        let mut people = People::default();
        assert_eq!((people.hunted_today(1, 60.0), people.hunted_today(1, 60.0)), (60.0, 120.0));
        assert_eq!(people.hunted_today(2, 10.0), 10.0);
    }

    #[test]
    fn shipped_lines_pass_the_filter_and_a_friendly_bot_stays_friendly_at_any_hour() {
        let shipped = include_str!("../../../../behavior/temperament.toml").to_string();
        let small = "[goal.rest]\nplan = \"rest\"\nscore = [{ input = \"always\" }]\n[plan.rest]\nsteps = [{ wait = [1, 2] }]\n";
        let sources = [("temperament.toml".into(), shipped), ("rest.toml".into(), small.into())];
        let blocked = ["com".into(), "www".into()];
        let behavior = crate::brain::data::Behavior::from_sources(&sources, &blocked, crate::profile::rules()).unwrap();
        let late = |name: &str| behavior.temperaments.kinds.iter().find(|kind| kind.name == name).unwrap().late;
        assert_eq!(late("friendly"), 0.0);
        assert!(late("neutral") < late("thief") && late("thief") <= late("pushy") && late("pushy") <= 0.1);
    }

    #[test]
    fn a_thief_that_had_its_share_is_content_in_its_next_session_too() {
        let mut people = People::default();
        assert!(!people.is_content(0.0));
        people.robs(600.0, 50.0);
        people.told_off(600.0, 50.0);
        assert!(people.is_content(649.0) && !people.is_content(651.0));
        // It comes back a hundred seconds later, and its clock starts again.
        people.session_began = 150.0;
        assert!(people.is_content(0.0) && people.is_content(499.0) && !people.is_content(501.0));
        assert!(people.keeps_hands_off(499.0) && !people.keeps_hands_off(501.0));
    }

    #[test]
    fn a_bot_keeps_its_temperament_and_the_rare_ones_stay_rare() {
        let kinds = kinds();
        assert_eq!(kinds.of("Mira Tallow", None), kinds.of("mira tallow", None), "the same bot every day");
        assert_eq!(kinds.of("Mira Tallow", Some("Killer")).name, "killer", "the bots file may say");
        assert_eq!(kinds.of("Mira Tallow", Some("no such thing")), kinds.of("Mira Tallow", None));
        let mut counts: HashMap<String, u32> = HashMap::new();
        for i in 0..2000 {
            *counts.entry(kinds.of(&format!("Bot Number {i}"), None).name).or_default() += 1;
        }
        let share = |name: &str| f64::from(counts.get(name).copied().unwrap_or(0)) / 2000.0;
        assert!((share("friendly") - 0.4).abs() < 0.05, "{counts:?}");
        assert!((share("thief") - 0.15).abs() < 0.04, "{counts:?}");
        assert!((share("killer") - 0.05).abs() < 0.03, "{counts:?}");
        // With nothing in the file, everybody minds their own business.
        assert_eq!(Temperaments::default().of("Anyone", None), Temperament::neutral());
    }

    #[test]
    fn it_remembers_who_helped_and_who_hurt_and_stands_by_a_choice() {
        let mut people = People::default();
        people.helped("Ana", 10.0);
        people.helped("ana", 20.0);
        assert_eq!(people.standing("ANA").helped, 1, "one rescue is one rescue");
        people.helped("Ana", 500.0);
        people.hurt("Bruno", 30.0);
        assert_eq!((people.standing("Ana").score, people.standing("Bruno").score), (2.0, -3.0));
        assert_eq!(people.moments_with("ana").count(), 2);
        assert_eq!(people.standing("Nobody"), Standing::default());
        // Whoever it went for first did it no wrong by hitting back.
        people.picks_on("Carla", 40.0);
        people.hurt("carla", 45.0);
        assert_eq!((people.standing("Carla"), people.seconds_since_pick(100.0)), (Standing::default(), Some(60.0)));
        // An hour on, it is not the bot's doing any more.
        people.hurt("Carla", 40.0 + PICKED_ON_SECONDS + 1.0);
        assert_eq!(people.standing("Carla").hurt, 1);
        // A new session starts its clock again; the memory's own goes on.
        people.session_began = 10_000.0;
        assert_eq!(people.seconds_since_pick(5.0), Some(10_000.0 + 5.0 - 40.0));
        assert_eq!(people.standing("Ana").helped, 2);
        assert_eq!(people.summary()[0], "ana +2, a friend (helped 2, hurt 0)");
        let news = [
            "Ana came to their help",
            "Ana came to their help",
            "now thinks of Ana as a friend",
            "Bruno attacked them",
            "now thinks of Bruno as a rival",
            "Carla attacked them",
            "now thinks of Carla as a rival",
        ];
        assert_eq!(people.news(), news);
        assert!(people.news().is_empty(), "told once");
        let mut rng = Rng::seeded(3);
        let first = people.chooses("Ana", "help", 0.5, &mut rng, 0.0);
        assert!((0..50).all(|i| people.chooses("Ana", "help", 0.5, &mut rng, f64::from(i)) == first));
        assert!(!people.chooses("Ana", "rob", 0.0, &mut rng, 0.0));
        assert!(people.chooses("Ana", "greet", 1.0, &mut rng, 0.0));
        // When the chances change, yesterday's choice does not stand.
        people.forget_choices();
        assert!(!people.chooses("Ana", "greet", 0.0, &mut rng, 1.0));
    }

    #[test]
    fn whoever_struck_last_when_it_died_killed_it() {
        let mut people = People { here: Some(Position::new(5, 6, 7)), ..People::default() };
        people.hurt("Ana", 10.0);
        people.hurt("Bruno", 20.0);
        people.died(Some("Bruno"), 21.0);
        assert_eq!((people.standing("Ana").killed, people.standing("Bruno").killed), (0, 1));
        assert_eq!(people.standing("Bruno").score, -9.0);
        let last = people.moments_with("bruno").next().unwrap();
        assert_eq!((last.what, last.place), (What::Killed, Some(Position::new(5, 6, 7))));
        // The same death counts once, and the next life begins without them.
        people.died(Some("Bruno"), 22.0);
        assert_eq!(people.standing("Bruno").killed, 1);
        // A monster struck last.
        people.hurt("Carla", 30.0);
        people.died(None, 31.0);
        assert_eq!((people.standing("Carla").hurt, people.standing("Carla").killed), (1, 0));
    }

    #[test]
    fn it_takes_up_where_it_left_off() {
        let mut before = People::default();
        before.helped("Ana Rook", 0.0);
        before.stole("Bo", 0.0);
        before.picks_on("Carla", 0.0);
        let bonds = before.known.iter().map(|(key, bond)| (before.names[key].clone(), *bond)).collect();
        let after =
            People::remember(Remembered { bonds, moments: before.moments.clone(), ..Remembered::default() }, None);
        assert_eq!(after.known(), before.known());
        assert_eq!(after.moments, before.moments);
        // It rests as long as before, and Carla may still strike back.
        assert!(after.seconds_since_pick(1.0).is_some_and(|since| since < 5.0));
        assert_eq!(after.picked_on.len(), 1);
    }

    #[test]
    fn what_there_was_between_two_makes_them_friends_partners_and_enemies() {
        let mut people = People::default();
        // Three hunts on three days make a partner; one hunt with a pause is one.
        for day in 0..3 {
            people.hunts_with("Ana", f64::from(day) * 86_400.0);
            people.hunts_with("Ana", f64::from(day) * 86_400.0 + 600.0);
        }
        assert_eq!((people.standing("ana").hunted, people.tie("Ana")), (3, Tie::Partner));
        assert_eq!(people.summary()[0], "ana +2, a regular hunting partner (helped 0, hurt 0, hunted together 3)");
        // It is still so after a restart, and long ago is long ago.
        let bonds = vec![("Ana".to_string(), people.known["ana"])];
        let mut moments = people.moments.clone();
        let again = |moments: &[Moment]| {
            let (bonds, moments) = (bonds.clone(), moments.to_vec());
            People::remember(Remembered { bonds, moments, ..Remembered::default() }, None)
        };
        assert_eq!(again(&moments).tie("Ana"), Tie::Partner);
        moments.iter_mut().for_each(|moment| moment.at -= 20 * 86_400);
        assert_eq!((again(&moments).tie("Ana"), again(&moments).standing("Ana").hunted), (Tie::Stranger, 3));
        // She turns on it: a partner no more, and in the end an enemy.
        people.hurt("Ana", 300_000.0);
        assert_eq!(people.tie("Ana"), Tie::Stranger);
        people.hurt("Ana", 300_200.0);
        assert_eq!(people.tie("Ana"), Tie::Rival);
        people.stole("Ana", 300_300.0);
        assert_eq!(people.tie("Ana"), Tie::Enemy);
        assert_eq!(people.lasting().last().unwrap(), "now thinks of Ana as an enemy");
    }

    #[test]
    fn friends_are_helped_by_anybody_and_rivals_by_nobody() {
        let mut people = People::default();
        people.healed("Ana", 0.0);
        people.given("Ana", "4 ham", 0.0);
        people.hurt("Bruno", 0.0);
        assert_eq!(
            (people.helps("Ana", 0.0), people.helps("Bruno", 0.8), people.helps("Carla", 0.8)),
            (0.95, 0.0, 0.8)
        );
        // What a real player began is no business of the bot's, for a while.
        people.saw_a_feud("Ana", 10.0);
        assert!(people.in_a_feud("ana", 20.0) && !people.in_a_feud("Ana", 30.0));
    }
}
