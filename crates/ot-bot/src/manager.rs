//! Runs all the bots: brings them online slowly, one at a time, keeps them online,
//! answers the control socket, and logs everyone out when asked to stop.

use crate::api::watch::Watches;
use crate::bot::{self, SessionEnd, Setup};
use crate::brain::data::Behavior;
use crate::brain::hours::Night;
use crate::brain::hunting;
use crate::brain::temperament::People;
use crate::config::{BotEntry, Config};
use crate::control::{self, Command};
use crate::danger;
use crate::day::{self, Day, Fact, Fault};
use crate::knowledge::Knowledge;
use crate::learning::record::Recorder;
use crate::log;
use crate::memory::Memory;
use crate::net::WaitList;
use crate::pressure;
use crate::rng::Rng;
use crate::roster::Roster;
use crate::status::BotStatus;
use crate::visitors::{self, Whereabouts};
use crate::wardrobe::{today, Wardrobe};
use anyhow::{anyhow, bail, Context, Result};
use ot_data::{GameData, Source};
use ot_game::{Position, Rules};
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch, Mutex};

/// Closing a connection without a logout keeps the character in the game for a
/// while (the rules say how long). A bot waits this much longer than that before it
/// tries again, unless it lost the connection and the server hands characters over.
const RETRY_MARGIN_SECONDS: f64 = 10.0;
const MAX_RETRY_SECONDS: f64 = 900.0;
/// After a lost connection a bot clicks "login" again about this soon, where the server
/// hands characters over. Those in a fight go first: the others wait longer than they do,
/// and whoever comes first to the gate is let in first.
const BACK_TO_A_FIGHT_SECONDS: f64 = 5.0;
const BACK_SECONDS: f64 = 8.0;
/// A bot that lost the connection after this long in the game has really been there: what
/// went wrong before that no longer counts. A server that drops everybody sooner than
/// this is asked less and less often.
const PLAYED_SECONDS: u64 = 60;
/// Where characters are not handed over, and after any other end, it takes a session of
/// this long, logging in and all.
const LONG_SESSION: Duration = Duration::from_secs(300);
/// Cut off in a fight, a character may stand in the game until the server throws out
/// whoever has done nothing for about 16 minutes.
const LEFT_IN_A_FIGHT_SECONDS: f64 = 1000.0;
/// Until then it asks at least this often whether it may come back.
const STANDING_RETRY_SECONDS: f64 = 20.0;
/// A call by name or a higher number can end a break this soon. A quiet
/// evening has to last a few more minutes.
const SHORTEST_BREAK: f64 = 300.0;
/// A bot that has played before is refused for good: more likely the server has
/// trouble than the bot has a wrong password. So seldom, trying again harms nobody.
const REFUSED_RETRY_SECONDS: f64 = 3600.0;
/// How often the time bots spend out of the game is added up.
const OUT_OF_THE_GAME_TICK: Duration = Duration::from_secs(2);
/// How long to wait for every bot to log out before giving up on a clean stop: as long
/// as a bot may take to walk out of a fight and ask, and this much longer, for one that
/// is just coming in.
const STOP_MARGIN_SECONDS: f64 = 30.0;

/// The shortest wait before a bot that may still stand in the game logs in again.
fn min_retry_seconds(rules: &Rules) -> f64 {
    rules.fights.dropped_seconds + RETRY_MARGIN_SECONDS
}

/// The first wait after a lost connection; if that try fails, the waits grow from there.
fn wait_after_a_lost_line(rules: &Rules, in_a_fight: bool) -> f64 {
    match (rules.fights.hands_over, in_a_fight) {
        (false, _) => min_retry_seconds(rules),
        (true, true) => BACK_TO_A_FIGHT_SECONDS,
        (true, false) => BACK_SECONDS,
    }
}

/// Whether what went wrong before a session no longer counts after it.
fn forgotten(back_soon: bool, online_seconds: u64, session: Duration) -> bool {
    session > LONG_SESSION || (back_soon && online_seconds >= PLAYED_SECONDS)
}

/// For how long a character whose connection is gone may still be in the game.
fn may_stand_for(rules: &Rules, in_a_fight: bool) -> Duration {
    Duration::from_secs_f64(if in_a_fight { LEFT_IN_A_FIGHT_SECONDS } else { min_retry_seconds(rules) })
}

/// The wait after so many failures in a row: twice as long each time. While its character
/// `stands` in the game without help, never long.
fn growing(first: f64, failures: u32, stands: bool) -> f64 {
    let most = if stands { STANDING_RETRY_SECONDS } else { MAX_RETRY_SECONDS };
    (first * f64::from(1u32 << failures.saturating_sub(1).min(8))).min(most)
}

/// How long a clean stop is waited for.
fn stop_patience(rules: &Rules) -> Duration {
    Duration::from_secs_f64(bot::longest_goodbye(rules) + STOP_MARGIN_SECONDS)
}

/// Everything a run needs, and the behavior files as they are now. The land the bots
/// live in is taken from those files once, here.
fn load_setup(config: &Config) -> Result<(Setup, Behavior)> {
    let dir = &config.server.data_dir;
    if dir.as_os_str().is_empty() {
        bail!("server.data_dir is not set: point it at the server's data folder (it is only read)");
    }
    let profile = crate::profile::Profile::named(&config.server.profile)?;
    if !profile.knows_key(&config.server.rsa_modulus) {
        bail!("server.rsa_modulus is not a 1024-bit hex number");
    }
    let mut data = profile.reader().read(&Source { dir, map_file: &config.server.map_file })?;
    let behavior = load_behavior(config, &data.blocked_words, profile.rules())?;
    let mut knowledge = Knowledge::from_data(&mut data, profile.rules());
    if let Some(home) = &behavior.home {
        knowledge
            .live_in(&home.towns, home.reach, home.hunt_floors, home.hunt_reach)
            .map_err(|e| anyhow!("home: {e}"))?;
    }
    let least = behavior.pack.loot.as_ref().and_then(|loot| loot.worth);
    knowledge.price_grounds(&data.monsters, &data.items, least);
    // The map is big, and all the bots need of it is in what they now know: only
    // the items and the chat filter are kept.
    let GameData { items, blocked_words, looks, map_id, .. } = data;
    let mut roster = Roster::new(config.bots.play());
    if config.life_around_players.enabled {
        roster = roster.with_players(config.bots.fewest());
    }
    let setup = Setup {
        address: config.game_address(),
        profile,
        server_key: config.server.rsa_modulus.clone(),
        items: Rc::new(items),
        blocked_words,
        knowledge: Rc::new(knowledge),
        claims: Rc::default(),
        bands: Rc::default(),
        partners: Rc::default(),
        bots: Rc::new(RefCell::new(config.load_bots()?.iter().map(|b| b.name.to_lowercase()).collect())),
        online: Rc::default(),
        wardrobe: Rc::new(RefCell::new(Wardrobe::load(&config.paths.runtime.join("wardrobe.txt")))),
        roster: Rc::new(roster),
        pace: crate::pace::Pace::default(),
        hours_ahead_of_utc: config.bots.hours_ahead_of_utc,
        looks: Rc::new(looks),
        map_id,
        memory: Memory::default(),
        watches: Watches::default(),
        day: Rc::default(),
        recorder: Recorder::default(),
    };
    Ok((setup, behavior))
}

/// The behavior files, with what the settings file says over them.
fn load_behavior(config: &Config, blocked_words: &[String], rules: &Rules) -> Result<Behavior> {
    let mut behavior = Behavior::load(&config.paths.behavior, blocked_words, rules)?;
    if let Some(switch) = config.bots.real_players()? {
        behavior.temperaments.real_players = switch;
    }
    behavior.temperaments.steal_from_real_players = config.bots.steal_from_real_players;
    Ok(behavior)
}

fn load_entries(config: &Config) -> Result<Vec<BotEntry>> {
    let entries = config.load_bots()?;
    if entries.is_empty() {
        bail!("no bots: list them in the settings file as [[bot]], or in {}", config.bots.file.display());
    }
    Ok(entries)
}

/// Every bot's home must be a place the bots know.
fn check_homes(setup: &Setup, entries: &[BotEntry]) -> Result<()> {
    let cities = setup.knowledge.cities();
    for (entry, home) in entries.iter().filter_map(|entry| Some((entry, entry.home.as_ref()?))) {
        if !cities.is_empty() && !cities.iter().any(|city| city.name.eq_ignore_ascii_case(home)) {
            let known: Vec<&str> = cities.iter().map(|city| city.name.as_str()).collect();
            bail!(
                "the home of {}, \"{home}\", is not one of the cities bots live in: {}",
                entry.name,
                known.join(", ")
            );
        }
    }
    Ok(())
}

/// How a bot's time in the game ended.
#[derive(Debug, PartialEq)]
pub enum Farewell {
    /// Out of the game for certain: logged out, or never got in.
    Out,
    /// The connection is closed but the server did not confirm the logout: the
    /// character may still be standing in the game.
    Unconfirmed(String),
}

/// What the bots know about the map: its places and how many spots each has.
pub fn knowledge(config: &Config) -> Result<String> {
    let (setup, _) = load_setup(config)?;
    Ok(setup.knowledge.summary() + &hunting::prospects(&setup.knowledge))
}

/// Every hunting place around the cities, and how strong one must be for it; with
/// a level, only those a character of that level might think of.
pub fn dangers(config: &Config, level: Option<usize>) -> Result<String> {
    let (setup, _) = load_setup(config)?;
    let level = level.map(|level| u32::try_from(level).unwrap_or(u32::MAX));
    Ok(danger::map(&setup.knowledge, level))
}

/// The five best hunts for usual characters starting from each city.
pub fn hunts(config: &Config) -> Result<String> {
    let (setup, behavior) = load_setup(config)?;
    Ok(hunting::hunts(&setup.knowledge, behavior.courage, behavior.hunt_minutes))
}

/// Checks everything `run` would load, without connecting anywhere.
pub fn check(config: &Config) -> Result<String> {
    let (setup, behavior) = load_setup(config)?;
    let bots = load_entries(config)?;
    check_homes(&setup, &bots)?;
    Ok(format!(
        "ok: {} item types, {} places on the map, {} blocked chat fragments, {} goals, {} plans, {} bot(s) for {}",
        setup.items.len(),
        setup.knowledge.places.len(),
        setup.blocked_words.len(),
        behavior.goals.len(),
        behavior.plans.len(),
        bots.len(),
        setup.address
    ))
}

/// The server refuses every bot for a reason that trying again will not change.
/// Whoever runs the program should not start it again by itself.
#[derive(Debug)]
pub struct NobodyGetsIn(String);

impl std::fmt::Display for NobodyGetsIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no bot can log in ({})", self.0)
    }
}

impl std::error::Error for NobodyGetsIn {}

/// Those coming back to a character still in the game wait only a second or so
/// between tries. New arrivals wait their turn among themselves as well.
struct LoginGate {
    next: Mutex<Instant>,
    arrivals: Mutex<()>,
    next_arrival: watch::Sender<Instant>,
    interval: Duration,
}

impl LoginGate {
    fn new(interval: Duration) -> Self {
        let now = Instant::now();
        Self { next: Mutex::new(now), arrivals: Mutex::new(()), next_arrival: watch::channel(now).0, interval }
    }

    /// Only somebody coming back holds the gate while waiting. A new arrival
    /// steps aside and looks again when it is time, or a login failed. It gets
    /// the end of its own pause back in case it too fails to get in.
    async fn take_slot(&self, back: bool, rng: &mut Rng) -> Option<Instant> {
        if back {
            let mut next = self.next.lock().await;
            tokio::time::sleep_until((*next).into()).await;
            *next = Instant::now() + Duration::from_secs_f64(rng.range(1.0, 1.5));
            return None;
        }
        let _first = self.arrivals.lock().await;
        let mut arrival = self.next_arrival.subscribe();
        loop {
            let mut next = self.next.lock().await;
            let at = (*next).max(*arrival.borrow_and_update());
            let now = Instant::now();
            if now >= at {
                let factor = rng.range(1.0, 1.5);
                *next = now + Duration::from_secs_f64(factor);
                let until = now + self.interval.mul_f64(factor);
                self.next_arrival.send_replace(until);
                return Some(until);
            }
            drop(next);
            tokio::select! {
                _ = tokio::time::sleep_until(at.into()) => {}
                _ = arrival.changed() => {}
            }
        }
    }

    /// A slow refusal must not undo the pause for a later arrival.
    fn failed(&self, until: Instant) {
        if *self.next_arrival.borrow() == until {
            self.next_arrival.send_replace(Instant::now());
        }
    }
}

/// Stays out of the game for `seconds`, showing how long is left. Returns true
/// when stopping.
async fn away(seconds: f64, why: &str, status: &Rc<RefCell<BotStatus>>, stop: &mut watch::Receiver<bool>) -> bool {
    away_unless(seconds, why, status, stop, |_| false).await
}

/// The same, but it comes back sooner when `called` says so, which is told how
/// long it has been away.
async fn away_unless(
    seconds: f64,
    why: &str,
    status: &Rc<RefCell<BotStatus>>,
    stop: &mut watch::Receiver<bool>,
    mut called: impl FnMut(f64) -> bool,
) -> bool {
    let mut left = seconds.max(0.0);
    while left > 0.0 && !called(seconds - left) {
        let back = if left >= 90.0 { format!("{:.0} min", left / 60.0) } else { format!("{left:.0} s") };
        status.borrow_mut().set("offline", format!("{why}; back in {back}"));
        let slice = left.min(5.0);
        if sleep_or_stop(Duration::from_secs_f64(slice), stop).await {
            return true;
        }
        left -= slice;
    }
    false
}

/// Sleeps, unless a stop is requested first. Returns true when stopping.
async fn sleep_or_stop(duration: Duration, stop: &mut watch::Receiver<bool>) -> bool {
    if *stop.borrow() {
        return true;
    }
    let stopped = async {
        let _ = stop.wait_for(|s| *s).await;
    };
    tokio::select! {
        _ = tokio::time::sleep(duration) => false,
        _ = stopped => true,
    }
}

/// Lets a bot that holds a place, but is not in the game, wait for something. `None` as
/// soon as there is no room for it any more: then it has to give its place up.
async fn while_there_is_room<T>(roster: &Roster, name: &str, wait: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        () = roster.no_room_for(name) => None,
        done = wait => Some(done),
    }
}

async fn supervise(
    setup: Rc<Setup>,
    entry: BotEntry,
    gate: Rc<LoginGate>,
    mut behavior: watch::Receiver<Rc<Behavior>>,
    status: Rc<RefCell<BotStatus>>,
    mut stop: watch::Receiver<bool>,
) -> Farewell {
    let name = entry.name.clone();
    let rules = setup.profile.rules();
    let min_retry = min_retry_seconds(rules);
    let mut rng = Rng::from_entropy();
    let mut failures = 0u32;
    // What the waits before the next logins grow from.
    let mut first_wait = min_retry;
    let mut farewell = Farewell::Out;
    // A failed login says nothing about the character left in the game last time.
    let mut standing_until = None;
    let mut coming_back = false;
    // Whether the server let it out just now, at the end, and the log does not say so yet.
    let mut let_out = false;
    // Whom the bot remembers: kept from one session to the next.
    let (remembered, pen) = setup.memory.of(&name);
    // What it has in the bank, as far as it knows: likewise. Without it a bot far
    // from home would think it cannot pay the way back.
    let savings = Rc::new(std::cell::Cell::new(remembered.bank));
    let sales = Rc::default();
    let people = Rc::new(RefCell::new(People::remember(remembered, pen)));
    // After the server's waiting list the bot asks again when told to, not in turn.
    let mut in_queue = false;
    // Hours that the settings give a bot are kept whatever happens.
    let keeps_hours = entry.plays.is_some();
    // Whether the bot holds one of the places for bots in the game.
    let mut has_place = false;
    loop {
        if has_place && !setup.roster.has_room_for(&name) {
            setup.roster.give_up_place(&name);
            has_place = false;
            // The server's waiting list will have forgotten it: later it comes in turn.
            in_queue = false;
        }
        if !has_place {
            let why = if setup.roster.is_resting() {
                "waiting until everybody may come back".to_string()
            } else if setup.roster.players_enabled() {
                // The number may change many times while this bot waits.
                "waiting for a free place".to_string()
            } else {
                format!("waiting for a free place ({} may be online)", setup.roster.room())
            };
            status.borrow_mut().set("offline", why);
            if !setup.roster.take_place(&name, &mut stop).await {
                break;
            }
            has_place = true;
        }
        let arrival = if std::mem::take(&mut in_queue) {
            None
        } else {
            let until = standing_until.unwrap_or_else(Instant::now);
            let back = coming_back && Instant::now() < until;
            status.borrow_mut().set("waiting", "its turn to log in");
            tokio::select! {
                biased;
                _ = stop.wait_for(|s| *s) => break,
                _ = setup.roster.no_room_for(&name) => continue,
                _ = tokio::time::sleep_until(until.into()), if back => {
                    setup.roster.give_up_place(&name);
                    has_place = false;
                    continue;
                }
                slot = gate.take_slot(back, &mut rng) => slot,
            }
        };
        // While it waited for its turn, everybody was told to leave, or fewer may play.
        if !setup.roster.has_room_for(&name) {
            continue;
        }
        let began = Instant::now();
        let logins = status.borrow().logins;
        let memory = (&people, &savings);
        let outcome =
            bot::run_session(&setup, &entry, &mut behavior, &status, memory, Rc::clone(&sales), &mut stop).await;
        let was_online = status.borrow().logins > logins;
        let lost_line = was_online && matches!(&outcome, Err(_) | Ok(SessionEnd::ConnectionLost));
        let back_soon = lost_line && rules.fights.hands_over;
        if was_online {
            let mut day = setup.day.borrow_mut();
            if lost_line {
                let at = status.borrow().pos.map(|(x, y, z)| Position::new(x, y, z));
                day.record(today(), &name, at, Fact::Fault(Fault::Lost));
                day.finish(today(), &name, crate::brain::duel::End::LostConnection);
            } else {
                day.finish(today(), &name, crate::brain::duel::End::LoggedOut);
            }
            let in_a_fight = status.borrow().in_a_fight;
            let doubtful = matches!(
                &outcome,
                Err(_) | Ok(SessionEnd::Unconfirmed | SessionEnd::BreakUnconfirmed(_) | SessionEnd::ConnectionLost)
            );
            let stands = doubtful.then(|| may_stand_for(rules, in_a_fight));
            standing_until = stands.map(|time| Instant::now() + time);
            coming_back = back_soon;
            setup.roster.left_the_game(&name, stands);
            first_wait = if lost_line { wait_after_a_lost_line(rules, in_a_fight) } else { min_retry };
        } else if let Some(until) = arrival {
            gate.failed(until);
        }
        setup.watches.of(&name, |watch| watch.away(&status.borrow()));
        if forgotten(back_soon, status.borrow().online_seconds, began.elapsed()) {
            failures = 0;
        }
        // A bot on the server's waiting list keeps its place. So does one coming
        // back to a character that may still stand there, even after failed tries.
        let permanent = outcome.as_ref().is_err_and(|error| bot::is_permanent_refusal(error, rules));
        let keep_until = standing_until
            .filter(|&until| coming_back && !permanent && Instant::now() < until && setup.roster.has_room_for(&name));
        let on_list = outcome.as_ref().is_err_and(|error| error.downcast_ref::<WaitList>().is_some());
        if (keep_until.is_none() && !on_list) || *stop.borrow() {
            setup.roster.give_up_place(&name);
            has_place = false;
        }
        if *stop.borrow() && was_online {
            let_out = matches!(&outcome, Ok(SessionEnd::LoggedOut | SessionEnd::Break(_) | SessionEnd::MadeRoom));
            if let Ok(SessionEnd::Kicked(reason)) = &outcome {
                log::line(&name, format!("the server ended the session: {}", reason.replace('\n', " ")));
            }
            // Asked to stop while in the game: only a logout the server confirmed,
            // or the server ending the session itself, counts as being out.
            farewell = match &outcome {
                Ok(
                    SessionEnd::LoggedOut
                    | SessionEnd::Died
                    | SessionEnd::Kicked(_)
                    | SessionEnd::Break(_)
                    | SessionEnd::MadeRoom,
                ) => Farewell::Out,
                Ok(SessionEnd::Unconfirmed | SessionEnd::BreakUnconfirmed(_)) => {
                    Farewell::Unconfirmed("the server kept refusing the logout".into())
                }
                Ok(SessionEnd::ConnectionLost) => {
                    Farewell::Unconfirmed("lost the connection before logging out".into())
                }
                Err(error) => Farewell::Unconfirmed(format!("{error:#}")),
            };
            break;
        }
        let since = tokio::time::Instant::now();
        let called =
            |away: f64| away >= SHORTEST_BREAK && !keeps_hours && setup.roster.come_back(&name, since, &mut rng);
        let (note, wait) = match outcome {
            Ok(SessionEnd::LoggedOut) => {
                let_out = true;
                break;
            }
            // Fewer may be online: out, and back in the line for a place.
            Ok(SessionEnd::MadeRoom) => {
                failures = 0;
                log::line(&name, "logged out");
                continue;
            }
            // Away of its own accord, usually for as long as it said.
            Ok(SessionEnd::Break(seconds)) => {
                failures = 0;
                log::line(&name, "logged out");
                if !keeps_hours {
                    setup.roster.takes_a_break(&name);
                }
                let stopped = away_unless(seconds, "taking a break", &status, &mut stop, called).await;
                setup.roster.break_is_over(&name);
                if stopped {
                    break;
                }
                continue;
            }
            Ok(SessionEnd::BreakUnconfirmed(seconds)) => {
                failures = 0;
                // The server takes a character whose connection is gone out of the
                // game itself, but not at once: until then nobody can say it is out.
                let seconds = seconds.max(min_retry);
                if away_unless(seconds, "taking a break", &status, &mut stop, called).await {
                    break;
                }
                continue;
            }
            Ok(SessionEnd::Unconfirmed) => ("hung up without a confirmed logout".to_string(), min_retry),
            Err(error) if error.downcast_ref::<WaitList>().is_some() => {
                let seconds = error.downcast_ref::<WaitList>().map_or(5, |w| w.retry_seconds).clamp(1, 60);
                status.borrow_mut().set("waiting", format!("{error:#}; asking again in {seconds} s"));
                let asked_again = sleep_or_stop(Duration::from_secs(u64::from(seconds)), &mut stop);
                if while_there_is_room(&setup.roster, &name, asked_again).await == Some(true) {
                    break;
                }
                in_queue = true;
                continue;
            }
            Ok(SessionEnd::Died) => ("died; back in a while".to_string(), rng.range(60.0, 180.0)),
            Ok(SessionEnd::Kicked(reason)) => {
                (format!("the server ended the session: {}", reason.replace('\n', " ")), min_retry)
            }
            Ok(SessionEnd::ConnectionLost) => ("lost the connection".to_string(), first_wait),
            Err(error) if permanent && logins > 0 => {
                let note = format!("{error:#}");
                log::line(&name, format!("{note}; trying again in an hour"));
                if away(REFUSED_RETRY_SECONDS * rng.range(1.0, 1.2), &note, &status, &mut stop).await {
                    break;
                }
                continue;
            }
            Err(error) if permanent => {
                log::line(&name, format!("{error:#}; not trying again"));
                status.borrow_mut().set("failed", format!("{error:#}"));
                // Keep the reason on show; the program goes on with the other bots.
                return Farewell::Out;
            }
            Err(error) => (format!("{error:#}"), first_wait),
        };
        if *stop.borrow() {
            break;
        }
        failures += 1;
        let wait = growing(wait, failures, keep_until.is_some()) * rng.range(1.0, 1.3);
        log::line(&name, format!("{note}; trying again in {wait:.0} s"));
        let why = format!("{note}; trying again");
        let waited = away(wait, &why, &status, &mut stop);
        let stopped = if let Some(until) = keep_until {
            tokio::pin!(waited);
            tokio::select! {
                biased;
                _ = tokio::time::sleep_until(until.into()) => {
                    // The place is free, but the rest of the wait still counts.
                    setup.roster.give_up_place(&name);
                    has_place = false;
                    waited.await
                }
                _ = setup.roster.no_room_for(&name) => false,
                stopped = &mut waited => stopped,
            }
        } else {
            waited.await
        };
        if stopped {
            break;
        }
    }
    if has_place {
        setup.roster.give_up_place(&name);
    }
    // It lost the connection a while ago: its character may stand there still.
    if farewell == Farewell::Out && standing_until.is_some_and(|until| Instant::now() < until) {
        farewell = Farewell::Unconfirmed("the connection was gone before the server said it was out".into());
    }
    match &farewell {
        Farewell::Out => {
            status.borrow_mut().set("offline", "");
            if let_out {
                log::line(&name, "logged out");
            }
        }
        Farewell::Unconfirmed(why) => {
            status.borrow_mut().set("offline", format!("logout not confirmed: {why}"));
            log::line(&name, format!("logout not confirmed: {why}"));
        }
    }
    farewell
}

/// Runs until `shutdown` completes or a `stop` command arrives, then logs every bot
/// out. Must be called inside a `tokio::task::LocalSet`.
pub async fn run(config: Config, shutdown: impl Future<Output = ()>) -> Result<()> {
    let (setup, behavior) = load_setup(&config)?;
    run_with(config, setup, behavior, shutdown).await
}

async fn run_with(
    config: Config,
    mut setup: Setup,
    behavior: Behavior,
    shutdown: impl Future<Output = ()>,
) -> Result<()> {
    let (rules, home) = (setup.profile.rules(), behavior.home.clone());
    let behavior = Rc::new(behavior);
    let entries = load_entries(&config)?;
    check_homes(&setup, &entries)?;
    let mut control = control::Server::bind(&config.paths.runtime).await?;
    let renamed: Vec<(String, String)> =
        entries.iter().filter_map(|e| Some((e.was.clone()?, e.name.clone()))).collect();
    for name in crate::memory::rename(&config.paths.runtime.join("memory.sqlite"), &config.world(), &renamed)? {
        log::line("otbot", format!("what {} remembers is now under its new name", name));
    }
    setup.wardrobe.borrow_mut().rename(&renamed);
    setup.memory = Memory::open(&config.paths.runtime.join("memory.sqlite"), &config.world())?;
    log::line("otbot", format!("{} bot(s) remember somebody in this world", setup.memory.len()));
    setup.recorder = Recorder::open(&config.learning, &config.paths.runtime)?;
    if config.learning.record {
        log::line("otbot", "how the bots play is recorded, in \"recordings\" in the runtime folder");
    }
    let mut opened = None;
    if config.api.enabled {
        let (feed, address) = crate::api::open(config.api.port, Some(config.paths.runtime.join("events.jsonl")))?;
        setup.watches = Watches::new(feed);
        setup.watches.world(&setup.knowledge, &setup.map_id);
        opened = Some(address);
    }
    let started = today();
    setup.day.replace(Day::load(&config.paths.runtime, started, Rc::clone(&setup.bots)));
    let setup = Rc::new(setup);
    let roster = Rc::clone(&setup.roster);
    log::line(
        "otbot",
        format!(
            "{} bot(s) for {}, {} may be online at once, one login every {} s or so",
            entries.len(),
            setup.address,
            roster.room(),
            config.bots.login_interval_seconds
        ),
    );

    if let Some(address) = opened {
        log::line("otbot", format!("the API answers on http://{address}/v1, to this machine only"));
    }

    let (stop_tx, stop_rx) = watch::channel(false);
    let (behavior_tx, behavior_rx) = watch::channel(behavior);
    let gate = Rc::new(LoginGate::new(Duration::from_secs_f64(config.bots.login_interval_seconds)));
    let mut statuses: Vec<Rc<RefCell<BotStatus>>> = Vec::new();
    // Those whose hours the settings say come and go by those alone.
    let keep_hours = RefCell::new(HashMap::new());
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(String, Farewell)>();
    let mut names: Vec<String> = Vec::new();
    let mut farewells: Vec<(String, Farewell)> = Vec::new();
    // Starts a bot's life in the program: it waits its turn for a place by itself.
    let start = |entry: BotEntry| -> Result<Rc<RefCell<BotStatus>>> {
        let name = entry.name.clone();
        if let Some(night) = entry.night(setup.hours_ahead_of_utc)? {
            keep_hours.borrow_mut().insert(name.clone(), night);
        }
        roster.join(&name);
        let status =
            Rc::new(RefCell::new(BotStatus { name: name.clone(), state: "waiting".into(), ..Default::default() }));
        setup.watches.of(&name, |watch| watch.is(entry.gender, &entry.vocation));
        setup.watches.of(&name, |watch| watch.away(&status.borrow()));
        let task = supervise(
            Rc::clone(&setup),
            entry,
            Rc::clone(&gate),
            behavior_rx.clone(),
            Rc::clone(&status),
            stop_rx.clone(),
        );
        let done = done_tx.clone();
        tokio::task::spawn_local(async move {
            let farewell = task.await;
            let _ = done.send((name, farewell));
        });
        Ok(status)
    };
    // A new name can change the others' places in the list, and with them their nights.
    let set_nights = |names: &[String]| {
        let mut nights = keep_hours.borrow().clone();
        if let Some(def) = behavior_rx.borrow().sleep {
            let bots = setup.bots.borrow();
            for name in names {
                nights.entry(name.clone()).or_insert_with(|| Night::among(&bots, name, def));
            }
        }
        roster.set_nights(nights);
    };
    for entry in entries {
        names.push(entry.name.clone());
        statuses.push(start(entry)?);
    }
    set_nights(&names);
    let mut rng = Rng::from_entropy();
    // When the next bot may be asked to make room: one at a time.
    let mut next_farewell = tokio::time::Instant::now();
    let mut look = tokio::time::interval(Duration::from_secs(2));
    let day = Rc::clone(&setup.day);
    day.borrow_mut().count(started, &statuses);
    let health = !config.limits.server_health.is_empty();
    let reports = day::Writer::new(config.paths.runtime.clone(), Rc::clone(&day), started, health);
    let period = Duration::from_secs(day::EVERY);
    let mut report = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    report.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut judge = pressure::Judge::default();
    let (seen, mut readings) = mpsc::unbounded_channel();
    let watching = tokio::task::spawn_local(pressure::watch(config.limits.clone(), seen));
    let mut people = Vec::new();
    let first_answer_due = tokio::time::Instant::now() + visitors::LOOK_EVERY;
    let (people_tx, mut people_rx) = mpsc::unbounded_channel();
    let mut looking = config.life_around_players.enabled.then(|| {
        let cities = setup.knowledge.cities().iter().map(|city| city.name.clone()).collect();
        let attendance = visitors::Attendance::new(config.bots.play(), config.bots.fewest());
        let (settings, bots) = (config.life_around_players.clone(), Rc::clone(&setup.bots));
        tokio::task::spawn_local(visitors::watch(settings, bots, cities, attendance, people_tx))
    });
    // Told to stop: until this moment everybody may finish and go somewhere safe.
    let mut stops_at: Option<Instant> = None;

    // Time out of the game is counted here, by the clock, whatever the reason
    // for it: a break, a wait for its turn, a server that is away.
    let mut clock = tokio::time::interval(OUT_OF_THE_GAME_TICK);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tokio::pin!(shutdown);
    let mut stopping_since: Option<Instant> = None;
    let stop_patience = stop_patience(rules);
    let mut result = Ok(());
    loop {
        let patience = stopping_since.map_or(Duration::MAX, |since| stop_patience.saturating_sub(since.elapsed()));
        tokio::select! {
            _ = &mut shutdown, if stopping_since.is_none() => {
                log::line("otbot", "stopping: logging every bot out");
                stopping_since = Some(Instant::now());
                stop_tx.send_replace(true);
            }
            // Every bot's life in the program has ended when all have said farewell.
            farewell = done_rx.recv() => {
                farewells.extend(farewell);
                if farewells.len() < names.len() {
                    continue;
                }
                if stopping_since.is_none() {
                    // Nobody asked to stop: every bot gave up.
                    day.borrow_mut().nobody(today());
                    let why: Vec<String> = statuses.iter().map(|s| format!("{}: {}", s.borrow().name, s.borrow().detail)).collect();
                    result = Err(NobodyGetsIn(why.join("; ")).into());
                }
                break;
            }
            _ = tokio::time::sleep(patience), if stopping_since.is_some() => {
                // Leaving this function drops the connections of whoever is left.
                break;
            }
            _ = report.tick() => {
                day.borrow_mut().count(today(), &statuses);
                reports.write();
            }
            _ = clock.tick() => {
                if let Some(told) = setup.pace.news() {
                    log::line("otbot", told);
                }
                for status in &statuses {
                    let mut status = status.borrow_mut();
                    if !matches!(status.state.as_str(), "online" | "leaving") {
                        status.day.add("offline", OUT_OF_THE_GAME_TICK.as_secs_f64());
                        setup.watches.of(&status.name, |watch| watch.away(&status));
                    }
                }
                day.borrow_mut().count(today(), &statuses);
            }
            Some(seen) = readings.recv() => {
                day.borrow_mut().look(today(), setup.online.borrow().len(), seen);
                let before = roster.limit();
                if judge.look(seen, &config.limits, &roster) && stopping_since.is_none() {
                    make_room(&roster, &statuses, &setup.knowledge, &people, roster.too_many());
                }
                // A new pressure cut need not wait for a departure for people.
                if roster.limit() < before {
                    next_farewell = tokio::time::Instant::now();
                }
            }
            // More are in the game than may be: one of them is asked to make room.
            _ = look.tick(), if stopping_since.is_none() => {
                roster.forget_the_gone();
                let everybody_out = roster.holding() == 0;
                if stops_at.is_some_and(|at| everybody_out || Instant::now() >= at) {
                    if !everybody_out {
                        log::line("otbot", "that took long enough: whoever is left logs out where they are");
                    }
                    stopping_since = Some(Instant::now());
                    stop_tx.send_replace(true);
                    continue;
                }
                if stops_at.is_none() && roster.wake() {
                    judge = pressure::Judge::default();
                    log::line("otbot", "the rest is over: the bots come back, one at a time");
                }
                if tokio::time::Instant::now() >= next_farewell
                    && make_room(&roster, &statuses, &setup.knowledge, &people, 1)
                {
                    let pause = if roster.making_room_for_people() {
                        visitors::ONE_PLACE
                    } else {
                        Duration::from_secs_f64(config.bots.login_interval_seconds * rng.range(1.5, 4.0))
                    };
                    next_farewell = tokio::time::Instant::now() + pause;
                }
            }
            _ = tokio::time::sleep_until(first_answer_due), if roster.waiting_for_people() => {
                roster.count_people(0, roster.wanted());
            }
            Some((seen, places)) = people_rx.recv(),
                if looking.is_some() && stopping_since.is_none() && stops_at.is_none() => {
                roster.count_people(seen.count, places);
                people = seen.near;
                let keeps_to_its_hours = |name: &str| keep_hours.borrow().contains_key(name) || roster.asleep(name);
                call_off(&people, &setup.knowledge, &roster, &statuses, keeps_to_its_hours);
                let (play, rest) = whereabouts(&setup.knowledge, &roster, &statuses, keeps_to_its_hours);
                if let Some(name) = visitors::who_comes(&people, &play, &rest, &mut rng) {
                    roster.call(name);
                }
            }
            Some(request) = control.next() => match request.command {
                Command::Status | Command::StatusText => {
                    let all: Vec<BotStatus> = statuses.iter().map(|s| s.borrow().clone()).collect();
                    let answer = if request.command == Command::StatusText {
                        let summary = format!("{} in the game, {}", online_count(&statuses), roster.allowance());
                        serde_json::to_string(&format!("{summary}\n{}", crate::status::render(&all)))
                    } else {
                        serde_json::to_string(&all)
                    };
                    request.reply(answer.context("status")?);
                }
                Command::Reload => match load_behavior(&config, &setup.blocked_words, rules) {
                    Ok(new) => {
                        let moved = new.home != home;
                        behavior_tx.send_replace(Rc::new(new));
                        set_nights(&names);
                        log::line("otbot", "behavior files reloaded");
                        let answer = if moved { "ok: reloaded, but [home] only counts after a restart" } else { "ok: reloaded" };
                        request.reply(answer.into());
                    }
                    // The bots keep the files they had.
                    Err(error) => request.reply(format!("error: {error:#}")),
                },
                Command::Online(None) => request.reply(online_now(&config, &roster, &statuses)),
                Command::Online(Some(wanted)) => {
                    if wanted > config.bots.max_online {
                        request.reply(too_many_for_the_config(&config, wanted));
                        continue;
                    }
                    // Bots added to the bots file since the start join the others.
                    let mut joined = Vec::new();
                    match config.load_bots().and_then(|entries| check_homes(&setup, &entries).map(|()| entries)) {
                        Ok(entries) => {
                            for entry in entries {
                                if names.contains(&entry.name) {
                                    continue;
                                }
                                setup.bots.borrow_mut().insert(entry.name.to_lowercase());
                                names.push(entry.name.clone());
                                joined.push(entry.name.clone());
                                statuses.push(start(entry)?);
                            }
                        }
                        Err(error) => {
                            request.reply(format!("error: {error:#}; nothing was changed"));
                            continue;
                        }
                    }
                    if !joined.is_empty() {
                        set_nights(&names);
                    }
                    let before = roster.target();
                    if let Some(task) = looking.take() {
                        task.abort();
                        people.clear();
                        next_farewell = tokio::time::Instant::now();
                    }
                    roster.set_wanted(wanted);
                    if roster.room() < wanted {
                        log::line("otbot", format!("asked for {wanted} (it was {before}), {}", roster.allowance()));
                    } else {
                        log::line("otbot", format!("{wanted} may be online now (it was {before})"));
                    }
                    for name in &joined {
                        log::line("otbot", format!("{name} is new in the list and joins"));
                    }
                    request.reply(online_changed(&config, &roster, &statuses, before, &joined));
                }
                Command::Stop if stopping_since.is_none() && config.bots.stop_minutes > 0.0 => {
                    if stops_at.is_none() {
                        let patience = Duration::from_secs_f64(config.bots.stop_minutes * 60.0);
                        log::line("otbot", "stop requested: everybody goes somewhere safe and logs out");
                        stops_at = Some(Instant::now() + patience);
                        // Nobody comes back in: the program ends before this is over.
                        roster.rest(patience * 2);
                    }
                    control.hold_until_exit(request);
                }
                Command::Stop | Command::StopNow => {
                    if stopping_since.is_none() {
                        log::line("otbot", "stop requested: logging every bot out");
                        stopping_since = Some(Instant::now());
                        stop_tx.send_replace(true);
                    }
                    // The answer is the socket closing when everyone is out.
                    control.hold_until_exit(request);
                }
            },
        }
    }
    watching.abort();
    day.borrow_mut().count(today(), &statuses);
    reports.stop().await;
    if let Some(looking) = looking {
        looking.abort();
    }
    // Say plainly who is certainly out of the game and who may not be.
    let mut doubts: Vec<String> = Vec::new();
    for name in &names {
        match farewells.iter().find(|(n, _)| n == name) {
            Some((_, Farewell::Out)) => {}
            Some((_, Farewell::Unconfirmed(why))) => doubts.push(format!("{name} ({why})")),
            None => doubts.push(format!("{name} (did not log out in time)")),
        }
    }
    if result.is_ok() && !doubts.is_empty() {
        result = Err(anyhow!(
            "not every logout was confirmed: {}. Those connections are closed, but the server may keep the characters in the game for a minute, or longer where logging out is not allowed",
            doubts.join(", ")
        ));
    }
    match &result {
        Ok(()) => control.close("ok: every bot is logged out"),
        Err(error) => control.close(&format!("error: {error:#}")),
    }
    if let Some(told) = setup.pace.so_far() {
        log::line("otbot", told);
    }
    log::line("otbot", "stopped");
    result
}

/// Near which city a bot is or was last, and at which level.
fn place_of(knowledge: &Knowledge, status: &BotStatus) -> Option<Whereabouts> {
    let (x, y, z) = status.pos?;
    let city = knowledge.city_index(Position::new(x, y, z))?;
    Some(Whereabouts { city, level: u32::from(status.level) })
}

/// Where the bots are that play, and where those left the game that could come back.
/// Those that keep to their hours do not.
fn whereabouts(
    knowledge: &Knowledge,
    roster: &Roster,
    statuses: &[Rc<RefCell<BotStatus>>],
    keeps_hours: impl Fn(&str) -> bool,
) -> (Vec<Whereabouts>, Vec<(String, Whereabouts)>) {
    let may_come = roster.may_be_called();
    let (mut play, mut rest) = (Vec::new(), Vec::new());
    for status in statuses.iter().map(|status| status.borrow()) {
        let Some(there) = place_of(knowledge, &status) else { continue };
        if status.state == "online" {
            play.push(there);
        } else if may_come.contains(&status.name) && !keeps_hours(&status.name) {
            rest.push((status.name.clone(), there));
        }
    }
    (play, rest)
}

/// Ends the calls of bots that have not logged in yet, where none of the `people` is there
/// any more that they were called for, or their night has begun.
fn call_off(
    people: &[Whereabouts],
    knowledge: &Knowledge,
    roster: &Roster,
    statuses: &[Rc<RefCell<BotStatus>>],
    keeps_hours: impl Fn(&str) -> bool,
) {
    for status in statuses.iter().map(|status| status.borrow()) {
        if !roster.is_called(&status.name) || !matches!(status.state.as_str(), "offline" | "waiting") {
            continue;
        }
        let there = place_of(knowledge, &status);
        let wanted = there.is_some_and(|there| people.iter().any(|one| one.suits(&there)));
        if !wanted || keeps_hours(&status.name) {
            roster.call_off();
        }
    }
}

/// Ask up to `many` bots to finish and leave. For people, skip fighters.
/// For pressure or a fixed number, ask them last. They still finish safely.
fn make_room(
    roster: &Roster,
    statuses: &[Rc<RefCell<BotStatus>>],
    knowledge: &Knowledge,
    people: &[Whereabouts],
    many: usize,
) -> bool {
    let count = many.min(roster.too_many());
    if count == 0 {
        return false;
    }
    let holders = roster.holders();
    let for_people = roster.making_room_for_people();
    let busy = |status: &BotStatus| status.in_a_fight || status.fighting_or_fleeing;
    let mut candidates: Vec<_> = statuses
        .iter()
        .map(|status| status.borrow())
        .filter(|status| {
            matches!(status.state.as_str(), "online" | "offline" | "waiting")
                && (!for_people || !busy(status))
                && holders.contains(&status.name)
                && !roster.asked_to_leave(&status.name)
        })
        .collect();
    candidates.sort_by_cached_key(|status| {
        let far = !people.is_empty()
            && place_of(knowledge, status).is_some_and(|at| people.iter().all(|one| one.city != at.city));
        let quiet = status.mind.doing != "hunting";
        let resting = roster.players_enabled() && (status.mind.doing == "idle" || (quiet && !status.near_monsters));
        (!busy(status), status.state != "online", far, resting, quiet, status.online_seconds)
    });
    let asked = !candidates.is_empty();
    for status in candidates.into_iter().rev().take(count) {
        log::line("otbot", format!("{} is asked to make room", status.name));
        roster.ask_to_leave(&status.name);
    }
    asked
}

fn online_count(statuses: &[Rc<RefCell<BotStatus>>]) -> usize {
    statuses.iter().filter(|status| matches!(status.borrow().state.as_str(), "online" | "leaving")).count()
}

/// The answer to `otbot online`.
fn online_now(config: &Config, roster: &Roster, statuses: &[Rc<RefCell<BotStatus>>]) -> String {
    let (online, bots) = (online_count(statuses), statuses.len());
    format!(
        "ok: {} may be online at once; {} in the game now. {} in {}; the config file allows up to {} (max_online).",
        roster.room(),
        if online == 1 { "1 is".to_string() } else { format!("{online} are") },
        if bots == 1 { "1 bot is".to_string() } else { format!("{bots} bots are") },
        config.where_the_bots_are().display(),
        config.bots.max_online,
    )
}

/// The answer to `otbot online N` for a number the config does not allow.
fn too_many_for_the_config(config: &Config, wanted: usize) -> String {
    format!(
        "error: the config file allows at most {} online (max_online under [bots]); {wanted} is more than that, so \
         nothing was changed. To allow more, raise max_online there, then `otbot stop` and `otbot start`",
        config.bots.max_online,
    )
}

/// The answer to `otbot online N`: what changes now, and what to do when there
/// are not enough bots for the number.
fn online_changed(
    config: &Config,
    roster: &Roster,
    statuses: &[Rc<RefCell<BotStatus>>],
    before: usize,
    joined: &[String],
) -> String {
    let (wanted, bots, online) = (roster.wanted(), statuses.len(), online_count(statuses));
    let mut answer = if roster.room() < wanted {
        format!("ok: {wanted} for this run, {}.", roster.allowance())
    } else if wanted == before {
        format!("ok: {wanted} may be online at once, as before.")
    } else {
        format!("ok: {wanted} may be online at once now (it was {before}).")
    };
    if !joined.is_empty() {
        answer.push_str(&format!(" New in the list: {}.", joined.join(", ")));
    }
    let leaving = roster.too_many() + roster.holders().iter().filter(|name| roster.asked_to_leave(name)).count();
    if leaving > 0 {
        answer.push_str(&format!(
            " {leaving} will log off, one at a time, each when it has finished what it is doing: that takes some minutes."
        ));
    } else if online < wanted.min(bots) {
        answer.push_str(" Those who are not in the game come in one at a time; some may be taking a break just now.");
    }
    if wanted > bots {
        answer.push_str(&format!(
            " There are only {bots} bots in {file}, so {bots} is the most that will be online. For more: create an \
             account with a character on the server for each new bot (with whatever tool your server has for \
             that), add a [[bot]] entry for each to {file}, and run `otbot online {wanted}` again. No restart is needed.",
            file = config.where_the_bots_are().display(),
        ));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use ot_game::rules::Fights;
    use ot_game::{Condition, Conditions, Position};
    use ot_sim::{Account, Sim, SimConfig, SimEvent};

    #[test]
    fn the_waits_follow_from_the_rules_and_nobody_is_cut_off_on_the_way_out() {
        let rules = crate::profile::rules();
        assert_eq!(min_retry_seconds(rules), 70.0);
        assert_eq!(stop_patience(rules), Duration::from_secs(177));
        assert!(stop_patience(rules).as_secs_f64() > bot::longest_goodbye(rules));
    }

    #[test]
    fn after_a_lost_line_the_first_wait_is_short_only_where_the_server_hands_characters_over() {
        let first = |name: &str, in_a_fight| {
            wait_after_a_lost_line(crate::profile::Profile::named(name).unwrap().rules(), in_a_fight)
        };
        assert_eq!((first("tfs-860", true), first("tfs-860", false)), (70.0, 70.0));
        let (fighter, other) = (first("canary-860", true), first("canary-860", false));
        assert!(other < 10.0 && fighter * 1.3 < other, "whoever was in a fight is at the gate before the others");
        // A server that is down is asked less and less often.
        let waits = |first| (1..=10).map(|failures| growing(first, failures, false)).collect::<Vec<_>>();
        assert_eq!(waits(8.0), [8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0, 900.0, 900.0, 900.0]);
        assert_eq!(waits(70.0)[..5], [70.0, 140.0, 280.0, 560.0, 900.0], "as it always was");
        // While the character stands there without help it goes on asking.
        assert_eq!([1, 2, 3, 9].map(|failures| growing(8.0, failures, true)), [8.0, 16.0, 20.0, 20.0]);
    }

    #[test]
    fn only_time_in_the_game_makes_it_forget_what_went_wrong_before() {
        let seconds = Duration::from_secs;
        assert!(forgotten(true, 60, seconds(61)));
        assert!(!forgotten(true, 47, seconds(61)), "the rest went on logging in");
        // Any other end, and any at all where characters are not handed over.
        assert!(!forgotten(false, 299, seconds(300)) && forgotten(false, 300, seconds(301)));
    }

    #[test]
    fn a_character_left_in_a_fight_is_not_said_to_be_out_after_a_minute() {
        let stands = |in_a_fight, gone| Duration::from_secs(gone) < may_stand_for(crate::profile::rules(), in_a_fight);
        assert!(stands(false, 69) && !stands(false, 70));
        assert!(stands(true, 70) && stands(true, 900) && !stands(true, 1000));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn after_a_failed_try_those_coming_back_go_first_but_still_one_at_a_time() {
        let gate = &LoginGate::new(Duration::from_secs(90));
        let turn = |back| async move {
            let until = gate.take_slot(back, &mut Rng::seeded(7)).await;
            (Instant::now(), until)
        };
        let (start, first) = turn(false).await;
        gate.failed(first.unwrap());
        // The newcomer is there first, but the other two are ready before the gate opens.
        let tries = async { tokio::join!(biased; turn(false), turn(true), turn(true)) };
        let ((new, until), (one, _), (two, _)) = tokio::time::timeout(Duration::from_secs(15), tries).await.unwrap();
        let pause = Duration::from_millis(950);
        assert!(one >= start + pause && two >= one + pause && new >= two + pause);
        let until = until.unwrap();
        assert!(until >= new + Duration::from_secs(89), "new arrivals still wait the long interval");
        gate.failed(first.unwrap());
        assert_eq!(*gate.next_arrival.borrow(), until, "a late failure cannot shorten a later pause");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn whoever_is_not_in_the_game_makes_room_before_the_others() {
        let roster = Roster::new(3);
        let (_stop, mut stop) = watch::channel(false);
        let mut statuses = Vec::new();
        for (name, state) in [("Ana", "online"), ("Ben", "offline"), ("Cyd", "online")] {
            assert!(roster.take_place(name, &mut stop).await);
            let status = BotStatus { name: name.into(), state: state.into(), ..Default::default() };
            statuses.push(Rc::new(RefCell::new(status)));
        }
        statuses[0].borrow_mut().online_seconds = 500;
        let land = crate::knowledge::tests::islands();
        roster.set_wanted(1);
        assert!(make_room(&roster, &statuses, &land, &[], 1));
        assert!(roster.asked_to_leave("Ben") && !roster.asked_to_leave("Ana"));
        roster.give_up_place("Ben");
        assert!(make_room(&roster, &statuses, &land, &[], 1));
        assert!(roster.asked_to_leave("Ana"), "Ben holds no place any more");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn leave_people_company_and_ask_fighters_only_for_pressure_or_a_fixed_number() {
        let land = crate::knowledge::tests::islands();
        let roster = Roster::new(4).with_players(1);
        roster.count_people(0, 4);
        let (_stop, mut stop) = watch::channel(false);
        let mut statuses = Vec::new();
        for (name, x) in [("Near", 102), ("Far", 128), ("Fighting", 128), ("Running", 128)] {
            assert!(roster.take_place(name, &mut stop).await);
            let status = BotStatus {
                name: name.into(),
                state: "online".into(),
                pos: Some((x, 102, 7)),
                online_seconds: if name == "Near" { 500 } else { 10 },
                in_a_fight: name == "Fighting",
                fighting_or_fleeing: name == "Running",
                ..Default::default()
            };
            statuses.push(Rc::new(RefCell::new(status)));
        }
        statuses[2].borrow_mut().mind.doing = "hunting".into();
        statuses[3].borrow_mut().mind.doing = "hunting".into();
        let people = [Whereabouts { city: 0, level: 100 }];
        roster.count_people(1, 3);
        assert!(make_room(&roster, &statuses, &land, &people, 1));
        assert!(roster.asked_to_leave("Far") && !roster.asked_to_leave("Near"));
        roster.count_people(0, 4);
        assert!(!roster.asked_to_leave("Far"));
        roster.count_people(3, 1);
        assert!(make_room(&roster, &statuses, &land, &people, roster.too_many()));
        assert!(roster.asked_to_leave("Far") && roster.asked_to_leave("Near"));
        assert!(!roster.asked_to_leave("Fighting") && !roster.asked_to_leave("Running"));
        assert!(!make_room(&roster, &statuses, &land, &people, 1));
        roster.set_limit(2, "only 150 MB of memory are free");
        assert!(!make_room(&roster, &statuses, &land, &people, 1), "two are already leaving");
        roster.set_limit(1, "only 100 MB of memory are free");
        assert!(make_room(&roster, &statuses, &land, &people, 1), "pressure wins a tie");
        assert!(roster.asked_to_leave("Fighting") || roster.asked_to_leave("Running"));
        assert_eq!(roster.too_many(), 0);

        roster.count_people(0, 4);
        roster.set_limit(usize::MAX, "all is well");
        roster.set_wanted(0);
        assert!(make_room(&roster, &statuses, &land, &[], 2));
        assert!(roster.asked_to_leave("Near") && roster.asked_to_leave("Far"), "fighters last");
        assert!(make_room(&roster, &statuses, &land, &[], 2));
        assert!(roster.asked_to_leave("Fighting") && roster.asked_to_leave("Running"));
        assert_eq!(roster.too_many(), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn without_the_players_page_a_fighter_can_still_be_asked_to_leave() {
        let roster = Roster::new(1);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await);
        let status = BotStatus { name: "Ana".into(), state: "online".into(), in_a_fight: true, ..Default::default() };
        roster.set_wanted(0);
        let land = crate::knowledge::tests::islands();
        assert!(make_room(&roster, &[Rc::new(RefCell::new(status))], &land, &[], 1));
        assert!(roster.asked_to_leave("Ana"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_call_ends_with_its_reason_and_nobody_is_called_out_of_bed() {
        let mut land = crate::knowledge::tests::knowledge(&[
            "###########",
            "#.........#",
            "#.........#",
            "#...:::::.#",
            "#...::T::.#",
            "###########",
        ]);
        land.live_in(&["Testville".into()], 50, 0, 50).unwrap();
        let roster = Roster::new(2).with_players(2);
        let (_stop, mut stop) = watch::channel(false);
        assert!(roster.take_place("Ana", &mut stop).await);
        let mut statuses = Vec::new();
        for (name, state) in [("Ana", "online"), ("Ben", "offline"), ("Cyd", "offline")] {
            let status = BotStatus {
                name: name.into(),
                state: state.into(),
                pos: Some((101, 101, 7)),
                level: 30,
                ..Default::default()
            };
            statuses.push(Rc::new(RefCell::new(status)));
        }
        roster.takes_a_break("Ben");
        roster.takes_a_break("Cyd");
        let somebody = |level| Whereabouts { city: 0, level };
        let (play, rest) = whereabouts(&land, &roster, &statuses, |name| name == "Ben");
        assert_eq!((play, rest), (vec![somebody(30)], vec![("Cyd".to_string(), somebody(30))]), "Ben sleeps");

        let look = |people: &[Whereabouts], asleep: &str| {
            call_off(people, &land, &roster, &statuses, |name| name == asleep);
            roster.is_called("Cyd")
        };
        assert!(roster.call("Cyd") && look(&[somebody(300), somebody(25)], ""));
        assert!(!look(&[somebody(300)], ""), "nobody near its level is there any more");
        assert!(roster.call("Cyd") && !look(&[], ""), "nor anybody at all");
        assert!(roster.call("Cyd") && !look(&[somebody(25)], "Cyd"), "its night has begun");
        // A call ends when the bot takes a regular place. It keeps it even
        // when the people it came for have gone.
        assert!(roster.call("Cyd"));
        roster.break_is_over("Cyd");
        assert!(roster.take_place("Cyd", &mut stop).await);
        statuses[2].borrow_mut().state = "waiting".into();
        assert!(!look(&[], "") && roster.has_room_for("Cyd"));
    }

    /// The simulated server with these many characters, which hands them over; and a folder
    /// with the settings of the bots, who stand about and do nothing else.
    async fn install(test: &str, bots: u16, login_interval: u32) -> (Sim, std::path::PathBuf, Config) {
        let accounts: Vec<Account> = (1..=bots)
            .map(|n| Account::new(&format!("a{n}"), "secret", &format!("Bot {n}"), Position::new(1000 + n, 1000, 7)))
            .collect();
        let sim = Sim::start(SimConfig { accounts: accounts.clone(), hands_over: true, ..SimConfig::default() }).await;
        let dir = std::env::temp_dir().join(format!("otbot-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        ot_sim::write_data_dir(&dir.join("data")).unwrap();
        std::fs::create_dir_all(dir.join("behavior")).unwrap();
        let stand = "[goal.stand]\nplan = \"stand\"\nscore = [{ input = \"always\" }]\n[plan.stand]\nsteps = [{ idle = [5, 5] }]\n";
        std::fs::write(dir.join("behavior/test.toml"), stand).unwrap();
        let settings = format!(
            "[server]\ngame_port = {}\ndata_dir = \"data\"\nrsa_modulus = \"{}\"\n[bots]\nlogin_interval_seconds = {login_interval}\n[paths]\nbehavior = \"behavior\"\n",
            sim.port(),
            Sim::rsa_modulus()
        );
        std::fs::write(dir.join("config.toml"), settings).unwrap();
        let bot = |a: &Account| {
            format!(
                "[[bot]]\nname = \"{}\"\naccount = \"{}\"\npassword = \"{}\"\ngender = \"male\"\nvocation = \"knight\"\n",
                a.character, a.account, a.password
            )
        };
        std::fs::write(dir.join("bots.toml"), accounts.iter().map(bot).collect::<String>()).unwrap();
        let config = Config::load(&dir.join("config.toml")).unwrap();
        (sim, dir, config)
    }

    /// Let each bot log off in turn. Hold it at the login gate when it takes a place again.
    async fn hour_off(test: &str, bots: u16, play: usize) -> (Rc<Roster>, watch::Sender<bool>) {
        let (_sim, dir, mut config) = install(test, bots, 1).await;
        config.bots.play = Some(play);
        let file = config.paths.behavior.join("test.toml");
        let plan = std::fs::read_to_string(&file).unwrap().replace("idle = [5, 5]", "offline = [60, 60]");
        std::fs::write(file, plan).unwrap();
        let (setup, behavior) = load_setup(&config).unwrap();
        let setup = Rc::new(setup);
        let (_behavior, behavior) = watch::channel(Rc::new(behavior));
        let (stop, stopping) = watch::channel(false);
        for entry in load_entries(&config).unwrap() {
            let name = entry.name.clone();
            let gate = Rc::new(LoginGate::new(Duration::from_secs(7200)));
            let status = Rc::new(RefCell::new(BotStatus { name: name.clone(), ..Default::default() }));
            let life = supervise(Rc::clone(&setup), entry, gate, behavior.clone(), status, stopping.clone());
            tokio::task::spawn_local(life);
            until("taking a break", || setup.roster.may_be_called().contains(&name)).await;
        }
        let _ = std::fs::remove_dir_all(dir);
        tokio::time::pause();
        (Rc::clone(&setup.roster), stop)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn with_two_of_three_playing_an_hour_off_lasts_an_hour() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (roster, stop) = hour_off("hour-off", 1, 3).await;
                for name in ["Ana", "Ben"] {
                    assert!(roster.take_place(name, &mut stop.subscribe()).await);
                }
                tokio::time::sleep(Duration::from_secs(59 * 60)).await;
                assert_eq!(roster.holders(), ["Ana", "Ben"]);
                tokio::time::sleep(Duration::from_secs(120)).await;
                assert_eq!(roster.holders(), ["Ana", "Ben", "Bot 1"]);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn after_some_quiet_minutes_the_longest_away_come_back_one_at_a_time() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (roster, _stop) = hour_off("quiet", 3, 3).await;
                roster.set_limit(0, "test");
                tokio::time::sleep(Duration::from_secs(600)).await;
                roster.set_limit(3, "test");
                tokio::time::sleep(Duration::from_secs(120)).await;
                assert!(roster.holders().is_empty(), "time under the limit does not count");
                let mut first = None;
                for tick in 1..=240 {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    match roster.holders().len() {
                        0 => continue,
                        1 => {
                            assert_eq!(roster.holders(), ["Bot 1"]);
                            first.get_or_insert(tick);
                        }
                        _ => {
                            assert!(tick - first.unwrap() >= 6, "at least half a minute apart");
                            break;
                        }
                    }
                }
                assert_eq!(roster.holders(), ["Bot 1", "Bot 2"]);
                tokio::time::sleep(Duration::from_secs(900)).await;
                assert_eq!(roster.holders().len(), 2, "enough now");
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn raising_the_number_calls_somebody_back_soon() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (roster, stop) = hour_off("raise", 2, 2).await;
                assert!(roster.take_place("Ana", &mut stop.subscribe()).await);
                assert!(roster.take_place("Ben", &mut stop.subscribe()).await);
                tokio::time::sleep(Duration::from_secs(600)).await;
                roster.set_wanted(3);
                tokio::time::sleep(Duration::from_secs(15)).await;
                assert_eq!(roster.holders().len(), 3);
                roster.give_up_place("Ana");
                tokio::time::sleep(Duration::from_secs(600)).await;
                assert_eq!(roster.holders().len(), 2, "the request was met already");
                // The same number again is a request too, and a slow machine only puts it off.
                roster.set_limit(2, "test");
                roster.set_wanted(3);
                tokio::time::sleep(Duration::from_secs(15)).await;
                assert_eq!(roster.holders().len(), 2);
                roster.set_limit(3, "test");
                tokio::time::sleep(Duration::from_secs(15)).await;
                assert_eq!(roster.holders().len(), 3);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_call_by_name_still_brings_that_bot_back_after_five_minutes() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (roster, stop) = hour_off("by-name", 2, 2).await;
                assert!(roster.take_place("Ana", &mut stop.subscribe()).await);
                assert!(roster.call("Bot 2"));
                tokio::time::sleep(Duration::from_secs(280)).await;
                assert!(roster.is_called("Bot 2"));
                tokio::time::sleep(Duration::from_secs(40)).await;
                assert_eq!(roster.holders(), ["Ana", "Bot 2"]);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_report_survives_an_early_refusal_with_the_api_off() {
        let (_sim, dir, mut config) = install("report-refusal", 1, 1).await;
        config.api.enabled = false;
        let runtime = config.paths.runtime.clone();
        let file = &config.bots.file;
        let bots = std::fs::read_to_string(file).unwrap();
        std::fs::write(file, bots.replace("Bot 1", "Bot 2")).unwrap();
        let result = tokio::task::LocalSet::new().run_until(run(config, std::future::pending())).await;
        assert!(result.unwrap_err().is::<NobodyGetsIn>());
        let report = std::fs::read_to_string(runtime.join("report.txt")).unwrap();
        assert!(report.contains("nobody gets in 1"));
        assert!(report.contains("Refused by the server in this time 1  Bot 2"));
        assert!(runtime.join("report.json").is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_start_uses_play_even_with_a_number_left_from_an_earlier_run() {
        let (_sim, dir, mut config) = install("start-number", 4, 1).await;
        config.bots.play = Some(3);
        std::fs::create_dir_all(&config.paths.runtime).unwrap();
        let old = config.paths.runtime.join("online.txt");
        std::fs::write(&old, "15 3\n").unwrap();

        let (setup, _) = load_setup(&config).unwrap();
        assert_eq!(setup.roster.wanted(), 3);
        assert_eq!(std::fs::read_to_string(old).unwrap(), "15 3\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_first_login_respects_the_hours_in_the_settings() {
        let (sim, dir, mut config) = install("first-awake", 2, 1).await;
        config.bots.play = Some(1);
        // Noon on the clock the hours are written in. The first bot plays in the evening.
        config.bots.hours_ahead_of_utc = 12.0 - (crate::wardrobe::today() % 86400) as f64 / 3600.0;
        let file = &config.bots.file;
        let bots = std::fs::read_to_string(file).unwrap();
        std::fs::write(file, bots.replacen("[[bot]]", "[[bot]]\nplays = \"16:00-20:00\"", 1)).unwrap();
        let login = sim.wait_for("the first login", Duration::from_secs(30), |events| logins(events) == 1);
        tokio::task::LocalSet::new().run_until(run(config, login)).await.unwrap();
        let first = sim.events().into_iter().find(|event| matches!(event, SimEvent::Login(_)));
        assert_eq!(first, Some(SimEvent::Login("Bot 2".into())));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What a run needs, by the rules of the simulated server but for the one thing.
    fn setup_that_hands_over(config: &Config) -> (Setup, Behavior) {
        let (mut setup, behavior) = load_setup(config).unwrap();
        let first = crate::profile::rules();
        let rules = Rules { fights: Fights { hands_over: true, ..first.fights }, ..*first };
        setup.profile = setup.profile.by(Box::leak(Box::new(rules)));
        (setup, behavior)
    }

    fn logins(events: &[SimEvent]) -> usize {
        events.iter().filter(|event| matches!(event, SimEvent::Login(_))).count()
    }

    /// Who came back to a character that still stood there, in order.
    fn back(events: &[SimEvent]) -> Vec<String> {
        let name = |event: &SimEvent| match event {
            SimEvent::TakenOver(name) => Some(name.clone()),
            _ => None,
        };
        events.iter().filter_map(name).collect()
    }

    /// Waits until `seen` holds: as long as a slow machine may take.
    async fn until(what: &str, mut seen: impl FnMut() -> bool) {
        let began = Instant::now();
        while !seen() {
            assert!(began.elapsed() < Duration::from_secs(60), "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_that_lost_the_line_is_back_within_seconds_and_first_if_it_was_in_a_fight() {
        let (sim, dir, config) = install("back", 4, 1).await;
        let (setup, behavior) = setup_that_hands_over(&config);
        // The fourth waits for a place: it must not get that of one who is back in a moment.
        setup.roster.set_wanted(3);
        let setup = Rc::new(setup);
        let gate = Rc::new(LoginGate::new(Duration::from_millis(500)));
        let (_behavior, behavior) = watch::channel(Rc::new(behavior));
        let (stop, stopping) = watch::channel(false);
        let mut statuses: Vec<Rc<RefCell<BotStatus>>> = Vec::new();
        let test = async {
            let mut bots = Vec::new();
            for entry in load_entries(&config).unwrap() {
                let status = Rc::new(RefCell::new(BotStatus { name: entry.name.clone(), ..Default::default() }));
                statuses.push(Rc::clone(&status));
                let (setup, gate) = (Rc::clone(&setup), Rc::clone(&gate));
                let life = supervise(setup, entry, gate, behavior.clone(), status, stopping.clone());
                bots.push(tokio::task::spawn_local(life));
            }
            let online = |count: usize| statuses.iter().filter(|s| s.borrow().state == "online").count() == count;
            until("three in the game", || online(3)).await;
            let fighter = &statuses[2];
            sim.show_conditions("Bot 3", Conditions::NONE.with(Condition::InAFight));
            until("the fight to be seen", || fighter.borrow().in_a_fight).await;

            let cut = Instant::now();
            ["Bot 1", "Bot 2", "Bot 3"].iter().for_each(|name| sim.cut_line(name));
            sim.wait_for("all three to come back", Duration::from_secs(60), |e| back(e).len() == 3).await;
            assert!(cut.elapsed() < Duration::from_secs(45), "well before the 70 seconds of old: {:?}", cut.elapsed());
            assert_eq!(back(&sim.events())[0], "Bot 3", "the one in a fight first");
            assert_eq!(logins(&sim.events()), 3, "their places were kept for them");
            // Now there is a place for everybody.
            setup.roster.set_wanted(4);
            until("all four in the game", || online(4)).await;
            assert!(!fighter.borrow().in_a_fight, "that was the last session's");

            // Dropped again right after it got in: it waits longer, twice 5 seconds at least.
            sim.show_conditions("Bot 3", Conditions::NONE.with(Condition::InAFight));
            until("the fight to be seen again", || fighter.borrow().in_a_fight).await;
            let cut = Instant::now();
            sim.cut_line("Bot 3");
            sim.wait_for("it to come back", Duration::from_secs(60), |e| back(e).len() == 4).await;
            assert!(cut.elapsed() > Duration::from_secs(9), "not at once again and again: {:?}", cut.elapsed());

            stop.send_replace(true);
            for bot in bots {
                assert_eq!(bot.await.unwrap(), Farewell::Out);
            }
        };
        tokio::task::LocalSet::new().run_until(test).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Waits until `otbot status` says this of one bot.
    async fn status_says(runtime: &std::path::Path, words: &str) {
        let began = Instant::now();
        loop {
            let answer = control::send(runtime, Command::Status).await.unwrap().unwrap_or_default();
            if answer.contains(words) {
                return;
            }
            assert!(began.elapsed() < Duration::from_secs(60), "never \"{words}\": {answer}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// One local page answers both questions. Once all four bots are in,
    /// advance the manager's clock while the bots still take real time to leave.
    async fn with_four_bots(test: &str, check: impl AsyncFnOnce(&Sim, &Roster, &std::cell::Cell<&'static str>)) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (sim, dir, mut config) = install(test, 4, 1).await;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/page", server.local_addr().unwrap());
        config.life_around_players.enabled = true;
        config.life_around_players.players_page = url.clone();
        config.bots.play = Some(4);
        config.limits.server_health = url;
        config.limits.min_free_memory_mb = 0;
        config.limits.max_load_per_processor = f64::MAX;
        let (setup, behavior) = load_setup(&config).unwrap();
        let roster = Rc::clone(&setup.roster);
        let online = Rc::clone(&setup.online);
        assert_eq!(roster.room(), 2, "only the fewest until the page answers");

        let test = async {
            let page = Rc::new(std::cell::Cell::new(r#"{"players":[],"longest_pause_ms":0}"#));
            let body = Rc::clone(&page);
            let serving = tokio::task::spawn_local(async move {
                loop {
                    let (mut stream, _) = server.accept().await.unwrap();
                    let mut request = [0; 512];
                    assert!(stream.read(&mut request).await.unwrap() > 0);
                    let reply = format!("HTTP/1.0 200 OK\r\n\r\n{}", body.get());
                    stream.write_all(reply.as_bytes()).await.unwrap();
                }
            });
            let shutdown = async {
                until("four bots in the game", || online.borrow().len() == 4).await;
                tokio::time::pause();
                check(&sim, &roster, &page).await;
                tokio::time::resume();
            };
            run_with(config, setup, behavior, shutdown).await.unwrap();
            serving.abort();
        };
        tokio::task::LocalSet::new().run_until(test).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_silent_page_holds_logins_at_fewest_for_only_the_first_minute() {
        let (_sim, dir, mut config) = install("silent-page", 1, 1).await;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        config.bots.play = Some(3);
        config.life_around_players.enabled = true;
        config.life_around_players.players_page = format!("http://{}/players", server.local_addr().unwrap());
        let (setup, behavior) = load_setup(&config).unwrap();
        let roster = Rc::clone(&setup.roster);
        let online = Rc::clone(&setup.online);
        let shutdown = async {
            until("the first login", || online.borrow().len() == 1).await;
            tokio::time::pause();
            tokio::time::sleep(Duration::from_secs(40)).await;
            assert_eq!(roster.room(), 1);
            tokio::time::sleep(Duration::from_secs(25)).await;
            assert_eq!(roster.room(), 3);
            tokio::time::resume();
        };
        tokio::task::LocalSet::new().run_until(run_with(config, setup, behavior, shutdown)).await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_manager_asks_half_at_once_on_the_third_severe_look() {
        with_four_bots("quick-cut", async |_, roster, page| {
            page.set(r#"{"players":[],"longest_pause_ms":640}"#);
            let since = tokio::time::Instant::now();
            let cut = until("the third bad look", || roster.room() == 2);
            tokio::time::timeout(Duration::from_secs(100), cut).await.unwrap();
            assert!(since.elapsed() >= Duration::from_secs(59), "the first two looks may be the same save");
            assert_eq!(roster.holding(), 4);
            assert_eq!(roster.too_many(), 0, "both must already have been asked");
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_manager_spaces_departures_two_minutes_apart_even_after_waiting_for_a_fight() {
        with_four_bots("slow-cut", async |sim, roster, page| {
            for name in roster.holders() {
                sim.show_conditions(&name, Conditions::NONE.with(Condition::InAFight));
            }
            page.set(r#"{"players":[{"name":"Visitor"},{"name":"Another"}]}"#);
            tokio::time::sleep(Duration::from_secs(330)).await;
            assert_eq!((roster.room(), roster.too_many()), (2, 2), "both places are needed but everybody fights");
            for name in roster.holders() {
                sim.show_conditions(&name, Conditions::NONE);
            }
            let first = until("one asked to go", || roster.too_many() == 1);
            tokio::time::timeout(Duration::from_secs(10), first).await.unwrap();
            tokio::time::sleep(Duration::from_secs(119)).await;
            assert_eq!(roster.too_many(), 1, "the second still plays");
            tokio::time::sleep(Duration::from_secs(4)).await;
            assert_eq!(roster.too_many(), 0, "the second has been asked too");
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn status_counts_people_without_a_known_city_and_a_fixed_number_ignores_them() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (_sim, dir, mut config) = install("people", 1, 1).await;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        config.bots.play = Some(3);
        config.life_around_players.enabled = true;
        config.life_around_players.players_page = format!("http://{}/players", server.local_addr().unwrap());
        let runtime = config.paths.runtime.clone();
        let test = async {
            let running = tokio::task::spawn_local(run(config, std::future::pending()));
            let (mut stream, _) = server.accept().await.unwrap();
            let mut request = [0; 512];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            let page = r#"{"players":[{"name":"Bot 1"},{"name":"Visitor"}]}"#;
            stream.write_all(format!("HTTP/1.0 200 OK\r\n\r\n{page}").as_bytes()).await.unwrap();
            drop(stream);
            status_says(&runtime, "\"state\":\"online\"").await;
            let status = || async {
                let answer = control::send(&runtime, Command::StatusText).await.unwrap().unwrap();
                serde_json::from_str::<String>(&answer).unwrap()
            };
            let mut text = status().await;
            while !text.contains("1 person online") {
                tokio::time::sleep(Duration::from_millis(20)).await;
                text = status().await;
            }
            assert_eq!(text.lines().next(), Some("1 in the game, 2 allowed: 3 to play, 1 person online"));
            assert!(!text.contains("Visitor"));
            control::send(&runtime, Command::Online(Some(3))).await.unwrap();
            assert_eq!(status().await.lines().next(), Some("1 in the game, 3 allowed: 3 for this run"));
            control::send(&runtime, Command::StopNow).await.unwrap();
            running.await.unwrap().unwrap();
        };
        tokio::time::timeout(Duration::from_secs(60), tokio::task::LocalSet::new().run_until(test)).await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_that_lost_the_line_keeps_its_place_after_a_failed_try() {
        let (sim, dir, config) = install("back-again", 2, 1).await;
        let (setup, behavior) = setup_that_hands_over(&config);
        setup.roster.set_wanted(1);
        let runtime = config.paths.runtime.clone();
        let test = async {
            let running = tokio::task::spawn_local(run_with(config, setup, behavior, std::future::pending()));
            status_says(&runtime, "\"state\":\"online\"").await;
            status_says(&runtime, "waiting for a free place").await;
            sim.refuse_next_login();
            sim.cut_line("Bot 1");
            let soon = Duration::from_secs(60);
            sim.wait_for("the first try to fail", soon, |e| {
                e.iter().any(|event| matches!(event, SimEvent::LoginRefused { character, .. } if character == "Bot 1"))
            })
            .await;
            sim.wait_for("somebody to get in", soon, |e| logins(e) > 1 || !back(e).is_empty()).await;
            assert_eq!(logins(&sim.events()), 1, "the second bot took the first one's place");
            assert_eq!(back(&sim.events()), ["Bot 1"]);
            status_says(&runtime, "\"state\":\"online\"").await;
            let answer = control::send(&runtime, Command::StopNow).await.unwrap();
            assert_eq!(answer.as_deref(), Some("ok: every bot is logged out"));
            running.await.unwrap().unwrap();
        };
        tokio::task::LocalSet::new().run_until(test).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_refusal_costs_no_long_wait_and_a_bot_that_lost_the_line_passes_one_waiting_to_play() {
        let (sim, dir, config) = install("back-first", 3, 90).await;
        let file = &config.bots.file;
        let bots = std::fs::read_to_string(file).unwrap();
        // The server does not know the first character.
        std::fs::write(file, bots.replacen("Bot 1", "Bot 4", 1)).unwrap();
        let (setup, behavior) = setup_that_hands_over(&config);
        let runtime = config.paths.runtime.clone();
        let test = async {
            let running = tokio::task::spawn_local(run_with(config, setup, behavior, std::future::pending()));
            let soon = Duration::from_secs(30);
            sim.wait_for("the first to be refused", soon, |e| {
                e.iter().any(|event| matches!(event, SimEvent::LoginRefused { .. }))
            })
            .await;
            sim.wait_for("the second to get in", soon, |e| logins(e) == 1).await;
            status_says(&runtime, "\"state\":\"online\"").await;
            sim.cut_line("Bot 2");
            sim.wait_for("the second to come back", soon, |e| back(e) == ["Bot 2"]).await;
            assert_eq!(logins(&sim.events()), 1, "the third still waits the full interval");
            status_says(&runtime, "\"state\":\"online\"").await;
            let answer = control::send(&runtime, Command::StopNow).await.unwrap();
            assert_eq!(answer.as_deref(), Some("ok: every bot is logged out"));
            running.await.unwrap().unwrap();
        };
        tokio::task::LocalSet::new().run_until(test).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_stop_while_a_bot_waits_to_come_back_is_quick_and_does_not_say_that_it_is_out() {
        let (sim, dir, config) = install("cut-stop", 1, 90).await;
        let (setup, behavior) = setup_that_hands_over(&config);
        let runtime = config.paths.runtime.clone();
        let test = async {
            let running = tokio::task::spawn_local(run_with(config, setup, behavior, std::future::pending()));
            sim.wait_for("the login", Duration::from_secs(30), |e| logins(e) == 1).await;
            status_says(&runtime, "\"state\":\"online\"").await;
            sim.cut_line("Bot 1");
            status_says(&runtime, "; trying again").await;
            let asked = Instant::now();
            let answer = control::send(&runtime, Command::Stop).await.unwrap().unwrap_or_default();
            assert!(answer.starts_with("error: not every logout was confirmed: Bot 1"), "{answer}");
            assert!(asked.elapsed() < Duration::from_secs(40), "at once: {:?}", asked.elapsed());
            assert!(running.await.unwrap().is_err());
        };
        tokio::task::LocalSet::new().run_until(test).await;
        assert!(back(&sim.events()).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_that_waits_to_come_back_stays_out_when_nobody_may_play_any_more() {
        let (sim, dir, config) = install("cut-none", 1, 1).await;
        let (setup, behavior) = setup_that_hands_over(&config);
        let runtime = config.paths.runtime.clone();
        let test = async {
            let running = tokio::task::spawn_local(run_with(config, setup, behavior, std::future::pending()));
            sim.wait_for("the login", Duration::from_secs(30), |e| logins(e) == 1).await;
            status_says(&runtime, "\"state\":\"online\"").await;
            sim.cut_line("Bot 1");
            status_says(&runtime, "; trying again").await;
            let answer = control::send(&runtime, Command::Online(Some(0))).await.unwrap().unwrap_or_default();
            assert!(answer.starts_with("ok"), "{answer}");
            assert!(!runtime.join("online.txt").exists());
            status_says(&runtime, "waiting for a free place (0 may be online)").await;
            // Longer than it would have waited.
            tokio::time::sleep(Duration::from_secs_f64(BACK_SECONDS * 1.3 + 2.0)).await;
            assert!(back(&sim.events()).is_empty(), "it went in although nobody may");
            control::send(&runtime, Command::Online(Some(1))).await.unwrap();
            sim.wait_for("it to come back", Duration::from_secs(60), |e| back(e).len() == 1).await;
            status_says(&runtime, "\"state\":\"online\"").await;
            let answer = control::send(&runtime, Command::StopNow).await.unwrap();
            assert_eq!(answer.as_deref(), Some("ok: every bot is logged out"));
            running.await.unwrap().unwrap();
        };
        tokio::task::LocalSet::new().run_until(test).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// One bot, whose sessions the test begins and ends itself.
    struct Life {
        sim: Sim,
        dir: std::path::PathBuf,
        setup: Setup,
        entry: BotEntry,
        behavior: Rc<Behavior>,
        status: Rc<RefCell<BotStatus>>,
        people: Rc<RefCell<People>>,
        stop: watch::Sender<bool>,
    }

    /// Far from the temple.
    const AFIELD: Position = ot_sim::TELEPORT_TO;

    impl Life {
        async fn new(test: &str) -> Life {
            let (sim, dir, config) = install(test, 1, 1).await;
            let (mut setup, behavior) = setup_that_hands_over(&config);
            setup.memory = Memory::open(&dir.join("memory.sqlite"), "here").unwrap();
            let entry = load_entries(&config).unwrap().remove(0);
            let (status, people) = Default::default();
            Life { sim, dir, setup, entry, behavior: Rc::new(behavior), status, people, stop: watch::channel(false).0 }
        }

        /// A session in which this happens as soon as the bot is in the game.
        async fn session(&self, happens: impl Future<Output = ()>) -> Result<SessionEnd> {
            let (_behavior, mut behavior) = watch::channel(Rc::clone(&self.behavior));
            self.stop.send_replace(false);
            let (mut stop, savings) = (self.stop.subscribe(), Rc::default());
            let logins = self.status.borrow().logins;
            let memory = (&self.people, &savings);
            let session = bot::run_session(
                &self.setup,
                &self.entry,
                &mut behavior,
                &self.status,
                memory,
                Rc::default(),
                &mut stop,
            );
            let happens = async {
                until("the bot in the game", || self.status.borrow().logins > logins).await;
                happens.await;
            };
            tokio::join!(session, happens).0
        }

        async fn goes_afield(&self) {
            self.sim.carry("Bot 1", AFIELD);
            until("it to be there", || self.status.borrow().pos == Some((AFIELD.x, AFIELD.y, AFIELD.z))).await;
        }

        /// Loses the connection far from the temple, just after Ana has struck it.
        async fn is_cut_off(&self) {
            let end = self.session(async {
                let began = Instant::now();
                self.goes_afield().await;
                self.people.borrow_mut().hurt("Ana", began.elapsed().as_secs_f64());
                self.sim.cut_line("Bot 1");
            });
            assert!(matches!(end.await, Err(_) | Ok(SessionEnd::ConnectionLost)));
        }

        /// Logs in, looks about and logs out again. Returns how often it has died by then.
        async fn looks_in(&self) -> u32 {
            let end = self.session(async { _ = self.stop.send_replace(true) }).await;
            assert_eq!(end.unwrap(), SessionEnd::LoggedOut);
            assert!(self.status.borrow().seen.is_none(), "what comes after a logout is no matter of an absence");
            self.status.borrow().deaths
        }

        /// How many deaths the diary tells of, once the bot's life in the program is over.
        fn deaths_in_the_diary(self) -> usize {
            let Life { dir, setup, .. } = self;
            drop(setup);
            let story = crate::story::tell(&dir.join("memory.sqlite"), "here", None, &Default::default()).unwrap();
            let _ = std::fs::remove_dir_all(dir);
            story.matches("Bot 1 died (Simville)").count()
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_whose_character_was_killed_while_it_was_away_knows_it_when_it_is_back() {
        let life = Life::new("killed-away").await;
        life.is_cut_off().await;
        life.sim.kill("Bot 1");
        assert_eq!(life.looks_in().await, 1);
        assert_eq!(life.status.borrow().died_where, Some((AFIELD.x, AFIELD.y, AFIELD.z)));
        assert!(life.status.borrow().died_at.is_some());
        // Ana struck it, and that is all it knows.
        let ana = life.people.borrow().standing("Ana");
        assert_eq!((ana.hurt, ana.killed), (1, 0));
        assert_eq!(life.looks_in().await, 1, "once is enough");
        assert_eq!(life.deaths_in_the_diary(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_that_comes_back_to_an_unharmed_character_says_nothing() {
        for carried in [false, true] {
            let life = Life::new(&format!("unharmed-{carried}")).await;
            life.is_cut_off().await;
            if carried {
                life.sim.carry("Bot 1", ot_sim::TEMPLE);
            }
            assert_eq!(life.looks_in().await, 0, "carried to the temple: {carried}");
            assert_eq!(life.deaths_in_the_diary(), 0);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_that_the_server_did_not_let_out_before_the_line_was_gone_may_have_died() {
        let life = Life::new("refused").await;
        let end = life.session(async {
            life.goes_afield().await;
            life.sim.refuse_logouts("Bot 1");
            life.sim.show_conditions("Bot 1", Conditions::NONE.with(Condition::InAFight));
            until("the fight to be seen", || life.status.borrow().in_a_fight).await;
            life.stop.send_replace(true);
            let refused = |e: &[SimEvent]| e.iter().any(|event| matches!(event, SimEvent::LogoutRefused(_)));
            life.sim.wait_for("a refusal", Duration::from_secs(30), refused).await;
            life.sim.cut_line("Bot 1");
        });
        let _ = end.await;
        life.sim.kill("Bot 1");
        assert_eq!(life.looks_in().await, 1);
        assert_eq!(life.deaths_in_the_diary(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_death_that_the_bot_saw_does_not_count_again_when_it_is_back() {
        let life = Life::new("seen").await;
        let end = life.session(async {
            life.goes_afield().await;
            life.sim.kill("Bot 1");
        });
        assert_eq!(end.await.unwrap(), SessionEnd::Died);
        assert_eq!(life.status.borrow().deaths, 1);
        assert_eq!(life.looks_in().await, 1);
        assert_eq!(life.deaths_in_the_diary(), 1);
    }
}
