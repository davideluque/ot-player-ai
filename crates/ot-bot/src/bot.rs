//! One bot's life: log in, sense, think, act, and log out when asked.

use crate::api::view::Happening;
use crate::brain::absence::Seen;
use crate::brain::data::Behavior;
use crate::brain::temperament::People;
use crate::brain::{tree, Brain, Shared};
use crate::config::BotEntry;
use crate::day::{Day, Fact, Fault};
use crate::knowledge::{Claims, Knowledge};
use crate::log;
use crate::net::{Connection, Credentials, Layout, Refused};
use crate::rng::Rng;
use crate::status::BotStatus;
use crate::wardrobe::today;
use crate::world::{Event, World};
use anyhow::Result;
use ot_data::ItemTypes;
use ot_game::report::{Notice, Report, Voice};
use ot_game::{Deed, Place, Position, Rules, Slot};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// How often a bot thinks.
pub const TICK: Duration = Duration::from_millis(100);
/// How it is doing is written down this often: an hour's last line stays.
const STANDING_SECONDS: f64 = 120.0;
/// The server refuses a logout during or right after a fight; keep asking for as
/// long as a fight lasts by the rules, and this much longer.
const LOGOUT_MARGIN: f64 = 15.0;
/// A bot still on its way to where the server lets it out gets up to this much longer:
/// hung up on in a fight, its character would stand there for a quarter of an hour.
const LOGOUT_WALK_SECONDS: f64 = 60.0;
const LOGOUT_RETRY: f64 = 4.0;
/// How long after the moment it named a server is back from its restart.
const AFTER_A_RESTART: Duration = Duration::from_secs(75);

/// How long a bot keeps asking to be let out of the game.
fn logout_patience(rules: &Rules) -> f64 {
    rules.fights.lasts_seconds + LOGOUT_MARGIN
}

/// The longest a bot takes to leave, from the first time it asks.
pub fn longest_goodbye(rules: &Rules) -> f64 {
    gives_up_at(0.0, logout_patience(rules), f64::INFINITY)
}

/// When it stops asking: after its `patience`, or once it has got to where it was walking
/// last and has asked there too, however late it got there.
fn gives_up_at(since: f64, patience: f64, walked_at: f64) -> f64 {
    let until = since + patience;
    until.max(walked_at.min(until + LOGOUT_WALK_SECONDS) + 3.0 * LOGOUT_RETRY)
}

/// Everything a bot needs that it shares with the other bots.
pub struct Setup {
    pub address: String,
    /// Which game the bots play: the version of the wire, for one.
    pub profile: crate::profile::Profile,
    /// The server's public key from the config; empty for the usual one.
    pub server_key: String,
    pub items: Rc<ItemTypes>,
    /// Fragments the server's chat filter rejects.
    pub blocked_words: Vec<String>,
    /// What every bot knows about the map and its places.
    pub knowledge: Rc<Knowledge>,
    /// Which bot of this program stands on which spot.
    pub claims: Rc<RefCell<Claims>>,
    /// Which bots of this program hunt together.
    pub bands: Rc<RefCell<crate::brain::band::Bands>>,
    /// Which of them talks with which real player.
    pub partners: Rc<RefCell<crate::brain::talk::Partners>>,
    /// Lower-case names of all the bots this program runs.
    pub bots: Rc<RefCell<std::collections::HashSet<String>>>,
    /// Those of them that are in the game right now, by this program's hand.
    pub online: Rc<RefCell<std::collections::HashSet<String>>>,
    /// What each bot wears, from one run of the program to the next.
    pub wardrobe: Rc<RefCell<crate::wardrobe::Wardrobe>>,
    /// How many may be online, and whose turn it is.
    pub roster: Rc<crate::roster::Roster>,
    /// How long their thoughts take.
    pub pace: crate::pace::Pace,
    /// The clock the bots' hours are written in.
    pub hours_ahead_of_utc: f64,
    /// What the bots remember of others from the last run of the program.
    pub memory: crate::memory::Memory,
    /// An id of the server's map file.
    pub map_id: String,
    /// Whose looks are whose.
    pub looks: Rc<std::collections::HashMap<u16, ot_data::Sex>>,
    /// Where what the bots do and see is told, for the API.
    pub watches: crate::api::watch::Watches,
    /// The daily report also works without the API.
    pub(crate) day: Rc<RefCell<Day>>,
    /// Where how the bots play is recorded, if it is at all.
    pub recorder: crate::learning::record::Recorder,
}

/// Marks a bot as in the game for as long as its session lasts, however it ends.
struct InTheGame<'a>(&'a RefCell<std::collections::HashSet<String>>, String);

impl Drop for InTheGame<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().remove(&self.1);
    }
}

#[derive(Debug, PartialEq)]
pub enum SessionEnd {
    /// The bot asked to leave and the server closed the connection.
    LoggedOut,
    /// The bot asked to leave, the server kept refusing, and the bot hung up. The
    /// character may stay in the game for a while.
    Unconfirmed,
    Died,
    /// The server ended the session and said why.
    Kicked(String),
    ConnectionLost,
    /// The bot logged out of its own accord, to be away for this many seconds.
    Break(f64),
    /// The same, but the server never confirmed the logout: the connection is
    /// closed, and the character may stand in the game a while longer.
    BreakUnconfirmed(f64),
    /// The bot logged out because fewer may be online now.
    MadeRoom,
}

/// Runs one session, from login to the end of the connection.
/// `stop` turning true makes the bot log out; a new value in `behavior` is a reload.
pub async fn run_session(
    setup: &Setup,
    entry: &BotEntry,
    behavior: &mut watch::Receiver<Rc<Behavior>>,
    status: &Rc<RefCell<BotStatus>>,
    (people, savings): (&Rc<RefCell<People>>, &Rc<std::cell::Cell<Option<u32>>>),
    sales: Rc<RefCell<crate::brain::shopping::Sales>>,
    stop: &mut watch::Receiver<bool>,
) -> Result<SessionEnd> {
    let name = entry.name.as_str();
    status.borrow_mut().set("connecting", "");
    let credentials = Credentials { account: &entry.account, character: name, password: &entry.password };
    let mut conn = Connection::login(&setup.address, &credentials, setup.profile.wire(), &setup.server_key).await?;
    log::line(name, "logged in");
    setup.online.borrow_mut().insert(name.to_lowercase());
    setup.day.borrow_mut().logged_in();
    let _in_the_game = InTheGame(&setup.online, name.to_lowercase());

    let rules = setup.profile.rules();
    let logout_patience = logout_patience(rules);
    let mut world = World::new(Rc::clone(&setup.items), rules);
    let current = Rc::clone(&behavior.borrow_and_update());
    // A number for this bot that the others do not have: its first name, hashed.
    let owner = entry.born().bytes().fold(2166136261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619));
    let shared = Shared {
        knowledge: Rc::clone(&setup.knowledge),
        claims: Rc::clone(&setup.claims),
        bands: Rc::clone(&setup.bands),
        partners: Rc::clone(&setup.partners),
        bots: Rc::clone(&setup.bots),
        online: Rc::clone(&setup.online),
        people: Rc::clone(people),
        savings: Rc::clone(savings),
        sales,
        wardrobe: Rc::clone(&setup.wardrobe),
        figure: crate::wardrobe::Figure { sex: Some(entry.gender), looks: Rc::clone(&setup.looks) },
        owner,
        vocation: entry.vocation.clone(),
        name: entry.name.clone(),
        born: entry.born().to_string(),
        temperament: entry.temperament.clone(),
        home: entry.home.clone(),
        night: entry.night(setup.hours_ahead_of_utc)?,
        seconds_since_death: status.borrow().died_at.map(|at| at.elapsed().as_secs_f64()),
        death_place: status.borrow().died_where.map(|(x, y, z)| Position::new(x, y, z)),
    };
    let mut brain = Brain::new(current, entry.personality, setup.blocked_words.clone(), Rng::from_entropy(), shared);
    let started = Instant::now();
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut out: Vec<Deed> = Vec::new();
    let mut events: Vec<Event> = Vec::new();
    // When the bot started leaving, and when it last asked to log out.
    let mut leaving: Option<(f64, f64)> = None;
    let mut walked_out_at = f64::NEG_INFINITY;
    let mut died = false;
    // Whether it has looked how its character is since it logged in.
    let mut looked = false;
    let mut reloadable = true;
    // A break the bot's own plan asked for, and what of its counters is already in the tally.
    let mut away: Option<f64> = None;
    let (mut counted, mut tallied_at) = ((0u32, 0u32, 0u32), 0.0f64);
    {
        let mut s = status.borrow_mut();
        s.set("online", "");
        s.logins += 1;
        // What the last session left there says nothing about this one.
        (s.online_seconds, s.in_a_fight) = (0, false);
    }

    let tell = |what: Happening| setup.watches.of(name, |watch| watch.happened(what));
    tell(Happening::new("login", "logged in", None));
    let diary = setup.memory.diary(name);
    let area = |world: &World| world.pos.and_then(|pos| setup.knowledge.area(pos));
    // Every death is written down in this one way, whenever the bot learns of it.
    let write_down_a_death = |at: Instant, pos: Option<Position>| {
        tell(Happening::new("death", "died", pos));
        diary.note("died", pos.and_then(|pos| setup.knowledge.area(pos)));
        let mut s = status.borrow_mut();
        s.deaths += 1;
        s.died_at = Some(at);
        s.died_where = pos.map(|p| (p.x, p.y, p.z));
        s.seen = None;
    };
    let mut standing_at = 0.0f64;
    let mut next_look = 0.0;
    let mut recording = setup.recorder.of(name);

    let layout = Layout(&setup.items);
    loop {
        let stopping = *stop.borrow();
        let mut spell_target = None;
        tokio::select! {
            reports = conn.recv(&layout) => {
                let now = started.elapsed().as_secs_f64();
                let Some(heard) = reports? else {
                    let made_room = setup.roster.asked_to_leave(name);
                    // This is how the server confirms a logout, but in a fight it grants none:
                    // then the connection was lost, and the character stands there still.
                    if leaving.is_some() && !status.borrow().in_a_fight {
                        status.borrow_mut().seen = None;
                    }
                    return Ok(match (died, leaving.is_some(), away) {
                        (true, _, _) => SessionEnd::Died,
                        (_, true, Some(_)) if made_room && !*stop.borrow() => SessionEnd::MadeRoom,
                        (_, true, Some(seconds)) if !*stop.borrow() => SessionEnd::Break(seconds),
                        (_, true, _) => SessionEnd::LoggedOut,
                        _ => SessionEnd::ConnectionLost,
                    });
                };
                let began = Instant::now();
                brain.begin_frame(&mut world);
                for msg in heard.reports {
                    // The server expects its ping byte back.
                    if msg == Report::Ping {
                        out.push(Deed::Ping);
                    }
                    if let Some(line) = brain.watch_log(&world, &msg, now) {
                        log::line(name, line);
                    }
                    world.apply(msg, now, &mut events);
                }
                world.end_frame(&mut events);
                // Not at the next tick: the connection may be gone before that.
                status.borrow_mut().in_a_fight = tree::held_by_a_fight(&world, &setup.knowledge);
                if let Some(error) = heard.fault {
                    world.unread = true;
                    let mut s = status.borrow_mut();
                    s.unread_frames += 1;
                    s.last_unread = error.to_string();
                    if s.unread_frames <= 5 {
                        log::line(name, format!("could not read a packet: {error}"));
                    }
                }
                for event in &events {
                    match event {
                        Event::SelfMoved { from, to } if from.distance(*to) == 1 => status.borrow_mut().steps += 1,
                        Event::WalkRefused => status.borrow_mut().refused_steps += 1,
                        Event::Kicked { reason } => {
                            setup.pace.listened(began.elapsed());
                            return Ok(SessionEnd::Kicked(reason.clone()));
                        }
                        Event::Died => {
                            // Nothing but a logout is accepted after death.
                            died = true;
                            log::line(name, "died");
                            write_down_a_death(Instant::now(), world.pos);
                            out.push(Deed::Logout);
                        }
                        // What an NPC says to the bot alone: the other half of its deals.
                        Event::Heard { class: Voice::FromNpc, text, speaker, .. } => {
                            log::line(name, format!("hears {speaker}: {text}"));
                        }
                        Event::LevelChanged { old, new } => {
                            let how = if new > old { "reached" } else { "fell back to" };
                            tell(Happening::new("level", format!("{how} level {new}"), world.pos));
                            diary.note(&format!("{how} level {new}"), area(&world));
                        }
                        // It says so some minutes ahead, to everybody: the first bot
                        // that hears it sends all of them home.
                        Event::Message { text, .. } if !setup.roster.is_resting() && rules.lines.restarts_in(text).is_some() => {
                            let minutes = rules.lines.restarts_in(text).unwrap_or_default();
                            log::line("otbot", format!("the server restarts in {minutes} minutes: everybody goes home"));
                            setup.roster.rest(Duration::from_secs(60 * u64::from(minutes)) + AFTER_A_RESTART);
                        }
                        Event::Message { class: Notice::Small, text } if leaving.is_some() => {
                            status.borrow_mut().detail = format!("waiting to log out: {text}");
                        }
                        // Why nothing came out of the body: "too heavy", say. Now and then it is about a spell.
                        Event::Message { class: Notice::Small, text } if brain.is_taking() => {
                            log::line(name, format!("while taking something: {text}"));
                        }
                        _ => {}
                    }
                }
                if let Some(seen) = Seen::of(&world).filter(|_| !died) {
                    let last = status.borrow().seen.filter(|_| !looked);
                    looked = true;
                    if let Some(last) = last.filter(|last| last.died_before(&seen, &setup.knowledge)) {
                        log::line(name, "died while the connection was gone");
                        write_down_a_death(last.at, Some(last.pos));
                        setup.day.borrow_mut().record(today(), name, Some(last.pos), Fact::Died(None));
                        brain.died_unseen(&last, now);
                    }
                    status.borrow_mut().seen = Some(seen);
                }
                setup.watches.of(name, |watch| watch.saw(&world, &events));
                recording.saw(&world, &events);
                brain.on_events(&world, &events, now);
                events.clear();
                setup.pace.listened(began.elapsed());
            }
            due = tick.tick() => {
                setup.pace.turn_came(due.elapsed());
                let now = started.elapsed().as_secs_f64();
                // What bots may do to real players may just have changed: not one more
                // thought by the old rules.
                if reloadable && behavior.has_changed().unwrap_or(false) {
                    brain.set_behavior(Rc::clone(&behavior.borrow_and_update()));
                    log::line(name, "behavior files reloaded");
                }
                let began = Instant::now();
                match &mut leaving {
                    None if !died => {
                        // It can change targets later in the same tick, after saying the spell.
                        spell_target = brain.target(&world).map(|foe| foe.id);
                        brain.tick(&world, now, &mut out);
                        let doing = Some(brain.status.doing.as_str()).filter(|doing| !doing.is_empty());
                        setup.pace.thought(name, doing.unwrap_or("arriving"), began.elapsed());
                    }
                    Some((since, asked)) => {
                        if brain.walks_out(&world) {
                            walked_out_at = now;
                        }
                        if now > gives_up_at(*since, logout_patience, walked_out_at) {
                            log::line(name, "the server never confirmed the logout; closing the connection");
                            // A break is a break, however the bot got out.
                            if let Some(seconds) = away.filter(|_| !*stop.borrow()) {
                                // Whichever way it meant to go, nobody can say it is out.
                                return Ok(SessionEnd::BreakUnconfirmed(seconds));
                            }
                            return Ok(SessionEnd::Unconfirmed);
                        }
                        if now - *asked >= LOGOUT_RETRY {
                            *asked = now;
                            out.push(Deed::Logout);
                        }
                        // The server lets nobody leave in a fight: stay alive meanwhile.
                        if !died {
                            brain.survive(&world, now, &mut out);
                            setup.pace.thought(name, "leaving", began.elapsed());
                        }
                    }
                    None => {}
                }
                update_status(status, &world, &brain, started);
                if now >= next_look && world.stats.level > 0 && !died {
                    next_look = now + 1.0;
                    let mut day = setup.day.borrow_mut();
                    let at = today();
                    day.kit(at, name, brain.kit_for_report(&world));
                    day.target(at, name, brain.target(&world));
                }
                // Not before it has looked into its backpack.
                if now >= standing_at + STANDING_SECONDS && world.stats.level > 0 {
                    standing_at = now;
                    diary.standing(brain.standing(&world));
                }
                // The day's tally: what this stretch of time went on.
                let mut s = status.borrow_mut();
                let doing = if leaving.is_some() { "idle" } else { brain.status.doing.as_str() };
                s.day.add(doing, (now - tallied_at).clamp(0.0, 5.0));
                tallied_at = now;
                let seen = (brain.status.changes_of_mind, brain.status.plans_done, brain.status.flights);
                s.day.changes_of_mind += seen.0 - counted.0;
                s.day.plans_done += seen.1 - counted.1;
                s.day.flights += seen.2 - counted.2;
                counted = seen;
                setup.watches.of(name, |watch| watch.looks(&world, &brain, &s));
            }
            _ = stop.changed(), if !stopping => {}
            changed = behavior.changed(), if reloadable => {
                // An error means nobody can reload any more.
                reloadable = changed.is_ok();
                if reloadable {
                    brain.set_behavior(Rc::clone(&behavior.borrow_and_update()));
                    log::line(name, "behavior files reloaded");
                }
            }
        }
        let stopping = *stop.borrow();
        brain.stay_up(setup.roster.needs_everybody());
        // Fewer may be online, and this bot is the one asked to go.
        if setup.roster.asked_to_leave(name) && !died {
            brain.make_room(&world, started.elapsed().as_secs_f64());
        } else if leaving.is_none() {
            brain.may_stay();
        }
        if (stopping || brain.wants_a_break().is_some()) && leaving.is_none() && !died {
            let now = started.elapsed().as_secs_f64();
            leaving = Some((now, now));
            away = brain.wants_a_break().filter(|_| !stopping);
            // The plan that ends in a break is carried through when the break begins.
            let made_room = setup.roster.asked_to_leave(name);
            status.borrow_mut().day.plans_done += u32::from(away.is_some() && !made_room);
            brain.finish_visit(&world, now);
            brain.leave(&mut out);
            out.push(Deed::Logout);
            match away {
                Some(_) if setup.roster.asked_to_leave(name) => {
                    log::line(name, "logs off to make room");
                    status.borrow_mut().set("leaving", "making room");
                }
                Some(seconds) => {
                    log::line(name, format!("logs off for {:.0} minutes", seconds / 60.0));
                    status.borrow_mut().set("leaving", "taking a break");
                }
                None => status.borrow_mut().set("leaving", ""),
            }
        }
        if std::mem::take(&mut brain.mover.went_in_circles) {
            people.borrow_mut().facts.push(Fact::Fault(Fault::Circles));
        }
        for fact in std::mem::take(&mut people.borrow_mut().facts) {
            setup.day.borrow_mut().record(today(), name, world.pos, fact);
        }
        for what in brain.lasting() {
            diary.note(&what, area(&world));
        }
        for line in brain.refusals() {
            log::line(name, line);
        }
        for story in brain.stories() {
            log::line(name, &story.log);
            tell(story.at(world.pos));
        }
        for msg in out.drain(..) {
            recording.did(&msg, &world, &setup.knowledge);
            match &msg {
                Deed::Say(ot_game::Speech::Channel { text, .. }) => {
                    log::line(name, format!("says in the channel: {text}"));
                    status.borrow_mut().lines_said += 1;
                }
                Deed::Say(ot_game::Speech::Say(text))
                    if brain.locating() && rules.locate.is_some_and(|s| text.starts_with(s.words)) => {}
                // A spell's words are not talk. One line in the log for each, and nothing in the diary.
                Deed::Say(speech) if setup.knowledge.is_strike(speech.text()) => {
                    if let Some(foe) = spell_target.and_then(|id| world.creatures.get(&id)) {
                        let words = speech.text();
                        let mut line = format!("strikes: {words} at {}", foe.name);
                        let all_around =
                            |s: &ot_data::Spell| s.strikes_around() && s.words.eq_ignore_ascii_case(words.trim());
                        if setup.knowledge.strikes.iter().any(all_around) {
                            let count = crate::brain::reflexes::monsters_around(&world).count();
                            line += &format!(", {count} around it");
                        }
                        log::line(name, line);
                    }
                }
                Deed::Say(speech) => {
                    if let Some(words) = setup.knowledge.cast_words(speech.text()) {
                        log::line(name, format!("casts: {words}"));
                        tell(Happening::new("remedy", format!("casts {words}"), world.pos));
                        status.borrow_mut().remedies += 1;
                    } else {
                        log::line(name, format!("says: {}", speech.text()));
                        status.borrow_mut().lines_said += 1;
                    }
                }
                Deed::ShopClose => log::line(name, "closes the shop's window"),
                Deed::UseOnCreature { item_id, creature_id, .. }
                    if setup.knowledge.runes.iter().any(|s| s.rune_id == *item_id) =>
                {
                    let foe = world.creatures.get(creature_id).map_or("nothing", |c| c.name.as_str());
                    log::line(name, format!("shoots: {} at {foe}", setup.items.name(*item_id)));
                }
                Deed::UseOnCreature { item_id, .. } => {
                    let item = setup.items.name(*item_id);
                    log::line(name, format!("uses: {item}"));
                    tell(Happening::new("remedy", format!("uses {item}"), world.pos).with(item, 1));
                    status.borrow_mut().remedies += 1;
                }
                // Something carried, used as with a hotkey: here that is a meal.
                Deed::UseItem { at: Place::Anywhere, item_id, .. } => {
                    let item = setup.items.name(*item_id);
                    log::line(name, format!("eats: {item}"));
                    tell(Happening::new("meal", format!("eats {item}"), world.pos).with(item, 1));
                    status.borrow_mut().meals += 1;
                }
                Deed::ShopSell { item_id, amount, .. } => {
                    let item = setup.items.name(*item_id);
                    log::line(name, format!("sells: {amount} {item}"));
                    tell(
                        Happening::new("trade", format!("sells {amount} {item}"), world.pos)
                            .with(item, u32::from(*amount)),
                    );
                    status.borrow_mut().deals += 1;
                }
                Deed::ShopBuy { item_id, amount, .. } => {
                    let item = setup.items.name(*item_id);
                    log::line(name, format!("buys: {amount} {item}"));
                    tell(
                        Happening::new("trade", format!("buys {amount} {item}"), world.pos)
                            .with(item, u32::from(*amount)),
                    );
                    status.borrow_mut().deals += 1;
                }
                // Off the floor.
                Deed::MoveThing { from, to, item_id, count } if from.on_the_ground() && !to.on_the_ground() => {
                    let item = setup.items.name(*item_id);
                    log::line(name, format!("picks up: {count} {item}"));
                    tell(
                        Happening::new("loot", format!("picks up {count} {item}"), world.pos)
                            .with(item, u32::from(*count)),
                    );
                    status.borrow_mut().taken += 1;
                }
                // Depot moves are reported once both windows show them.
                Deed::MoveThing {
                    from: Place::Held { container: from, .. },
                    to: Place::Held { container: to, .. },
                    ..
                } if world.rules.depot.is_some_and(|d| {
                    [from, to].iter().any(|&number| {
                        world.containers.get(number).and_then(|c| c.item).is_some_and(|it| it.id == d.windows[2])
                    })
                }) => {}
                // Onto the body: a weapon or its ammunition. Off it: out of the way.
                Deed::MoveThing { from, to, item_id, count } if !from.on_the_ground() && !to.on_the_ground() => {
                    let item = setup.items.name(*item_id);
                    let what = format!("{count} {item}");
                    let told = |kind, verb: &str| {
                        tell(Happening::new(kind, format!("{verb} {what}"), world.pos).with(item, u32::from(*count)));
                    };
                    match (matches!(from, Place::Held { .. }), *to == Place::Worn(Slot::Back)) {
                        (true, true) => {
                            log::line(name, format!("takes: {what}"));
                            told("loot", "takes");
                            status.borrow_mut().taken += 1;
                        }
                        (true, false) => {
                            log::line(name, format!("puts on: {what}"));
                            told("gear", "puts on");
                        }
                        (false, _) => {
                            log::line(name, format!("puts away: {what}"));
                            told("gear", "puts away");
                        }
                    }
                }
                _ => {}
            }
            conn.send(&msg).await?;
            if let Deed::StopWatching(guid) = msg {
                if let Some(who) = brain.stop_watching(&mut world, guid) {
                    log::line(name, format!("takes {who} off the list"));
                }
            }
        }
    }
}

fn update_status(status: &Rc<RefCell<BotStatus>>, world: &World, brain: &Brain, started: Instant) {
    let mut s = status.borrow_mut();
    s.pos = world.pos.map(|p| (p.x, p.y, p.z));
    s.near_monsters = world.pos.is_some_and(|p| brain.knowledge().is_wild(p));
    s.hp = world.stats.health;
    s.max_hp = world.stats.max_health;
    s.level = world.stats.level;
    (s.mana, s.max_mana) = (world.stats.mana, world.stats.max_mana);
    // Hands first, then the belt, where the arrows are.
    let held = [Slot::LeftHand, Slot::RightHand, Slot::Belt].into_iter().filter_map(|slot| world.inventory[slot]);
    let in_words = |item: ot_game::Item| match item.count() {
        1 => world.items().name(item.id).to_string(),
        count => format!("{count} {}", world.items().name(item.id)),
    };
    s.holds = held.map(in_words).collect::<Vec<_>>().join(", ");
    s.online_seconds = started.elapsed().as_secs();
    s.desyncs = world.desyncs;
    s.mind = brain.status.clone();
}

/// Whether a refused login can never succeed by trying again, going by the
/// words the rules have for such refusals. Retrying a wrong password would get
/// the account blocked by the server's own limit.
pub fn is_permanent_refusal(error: &anyhow::Error, rules: &Rules) -> bool {
    error.downcast_ref::<Refused>().is_some_and(|r| {
        let text = r.0.to_lowercase();
        rules.lines.final_refusals.iter().any(|phrase| text.contains(phrase))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bot_asks_to_be_let_out_for_a_quarter_of_a_minute_longer_than_a_fight_lasts() {
        assert_eq!(logout_patience(crate::profile::rules()), 75.0);
        // Not walking, or there long ago; there just now; and never there.
        assert_eq!(gives_up_at(100.0, 75.0, f64::NEG_INFINITY), 175.0);
        assert_eq!(gives_up_at(100.0, 75.0, 120.0), 175.0);
        assert_eq!(gives_up_at(100.0, 75.0, 190.0), 202.0);
        assert_eq!(gives_up_at(100.0, 75.0, 234.0), 246.0, "there at the last moment, it still asks twice");
        assert_eq!(gives_up_at(100.0, 75.0, 900.0), 247.0);
    }
}
