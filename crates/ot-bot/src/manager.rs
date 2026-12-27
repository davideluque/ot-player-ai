//! Runs all the bots: brings them online slowly, one at a time, keeps them online,
//! answers the control socket, and logs everyone out when asked to stop.

use crate::api::watch::Watches;
use crate::bot::{self, SessionEnd, Setup};
use crate::brain::data::Behavior;
use crate::brain::hunting;
use crate::brain::temperament::People;
use crate::config::{BotEntry, Config};
use crate::control::{self, Command};
use crate::danger;
use crate::knowledge::Knowledge;
use crate::learning::record::Recorder;
use crate::log;
use crate::memory::Memory;
use crate::net::WaitList;
use crate::rng::Rng;
use crate::roster::{self, Roster};
use crate::status::BotStatus;
use crate::wardrobe::Wardrobe;
use anyhow::{anyhow, bail, Context, Result};
use ot_data::{GameData, Source};
use ot_game::Rules;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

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
/// A bot that lost the connection after this long has really been in the game: what went
/// wrong before that no longer counts. A server that drops everybody sooner than this
/// is asked less and less often.
const PLAYED_SECONDS: f64 = 60.0;
/// Nobody is called back from a break before so many seconds, however many bots
/// are asked for.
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

/// The wait after so many failures in a row: twice as long each time.
fn growing(first: f64, failures: u32) -> f64 {
    (first * f64::from(1u32 << failures.saturating_sub(1).min(8))).min(MAX_RETRY_SECONDS)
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
    let setup = Setup {
        address: config.game_address(),
        profile,
        server_key: config.server.rsa_modulus.clone(),
        items: Rc::new(items),
        blocked_words,
        knowledge: Rc::new(knowledge),
        claims: Rc::default(),
        bands: Rc::default(),
        bots: Rc::new(RefCell::new(config.load_bots()?.iter().map(|b| b.name.to_lowercase()).collect())),
        online: Rc::default(),
        wardrobe: Rc::new(RefCell::new(Wardrobe::load(&config.paths.runtime.join("wardrobe.txt")))),
        roster: Rc::new(Roster::new(
            roster::remembered(&config.paths.runtime, config.bots.play()).min(config.bots.max_online),
        )),
        hours_ahead_of_utc: config.bots.hours_ahead_of_utc,
        looks: Rc::new(looks),
        map_id,
        memory: Memory::default(),
        watches: Watches::default(),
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

/// Hands out login times so that bots arrive one at a time.
struct LoginGate {
    next: Cell<Instant>,
    interval: Duration,
}

impl LoginGate {
    /// The next free moment. Nobody arrives on the dot: each interval is up to
    /// half as long again.
    fn take_slot(&self, rng: &mut Rng) -> Instant {
        let slot = self.next.get().max(Instant::now());
        self.next.set(slot + self.interval.mul_f64(rng.range(1.0, 1.5)));
        slot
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
    called: impl Fn(f64) -> bool,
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
    // When it last left the game without the server saying so.
    let mut hung_up: Option<Instant> = None;
    // Whether the server let it out just now, at the end, and the log does not say so yet.
    let mut let_out = false;
    // Whom the bot remembers: kept from one session to the next.
    let (remembered, pen) = setup.memory.of(&name);
    // What it has in the bank, as far as it knows: likewise. Without it a bot far
    // from home would think it cannot pay the way back.
    let savings = Rc::new(std::cell::Cell::new(remembered.bank));
    let people = Rc::new(RefCell::new(People::remember(remembered, pen)));
    // After the server's waiting list the bot asks again when told to, not in turn.
    let mut in_queue = false;
    // Whoever asks for a number of bots gets that number: with a place free and
    // nobody waiting for it, a break ends early. Hours that the settings give a bot
    // are kept whatever happens.
    let called = |away: f64| away >= SHORTEST_BREAK && entry.plays.is_none() && setup.roster.is_short();
    // Whether the bot holds one of the places for bots in the game.
    let mut has_place = false;
    loop {
        if !has_place {
            let wanted = setup.roster.wanted();
            let why = if setup.roster.is_resting() {
                "waiting until everybody may come back".to_string()
            } else {
                format!("waiting for a free place ({} may be online)", wanted.min(setup.roster.limit()))
            };
            status.borrow_mut().set("offline", why);
            if !setup.roster.take_place(&name, &mut stop).await {
                break;
            }
            has_place = true;
        }
        if !std::mem::take(&mut in_queue) {
            let slot = gate.take_slot(&mut rng);
            status.borrow_mut().set("waiting", "its turn to log in");
            if sleep_or_stop(slot.saturating_duration_since(Instant::now()), &mut stop).await {
                break;
            }
        }
        // While it waited for its turn, everybody was told to leave.
        if setup.roster.asked_to_leave(&name) {
            setup.roster.give_up_place(&name);
            has_place = false;
            continue;
        }
        let began = Instant::now();
        let logins = status.borrow().logins;
        let outcome = bot::run_session(&setup, &entry, &mut behavior, &status, (&people, &savings), &mut stop).await;
        let was_online = status.borrow().logins > logins;
        if was_online {
            let doubtful = matches!(
                &outcome,
                Err(_) | Ok(SessionEnd::Unconfirmed | SessionEnd::BreakUnconfirmed(_) | SessionEnd::ConnectionLost)
            );
            hung_up = doubtful.then(Instant::now);
        }
        let lost_line = was_online && matches!(&outcome, Err(_) | Ok(SessionEnd::ConnectionLost));
        if was_online {
            let in_a_fight = status.borrow().in_a_fight;
            first_wait = if lost_line { wait_after_a_lost_line(rules, in_a_fight) } else { min_retry };
        }
        setup.watches.of(&name, |watch| watch.away(&status.borrow(), &entry.vocation));
        if began.elapsed() > Duration::from_secs_f64(if lost_line { PLAYED_SECONDS } else { 300.0 }) {
            failures = 0;
        }
        // Out of the game, however it went: the place is free for whoever waits.
        // On the server's own waiting list the bot is still on its way in, and so is
        // one that tries again in a moment, unless everybody or it was told to leave.
        let on_its_way = outcome.as_ref().is_err_and(|error| error.downcast_ref::<WaitList>().is_some())
            || (lost_line && rules.fights.hands_over && failures == 0 && !setup.roster.asked_to_leave(&name));
        if !on_its_way || *stop.borrow() {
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
            // Away of its own accord: no failure, and back when it said.
            Ok(SessionEnd::Break(seconds)) => {
                failures = 0;
                log::line(&name, "logged out");
                if away_unless(seconds, "taking a break", &status, &mut stop, called).await {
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
                if sleep_or_stop(Duration::from_secs(u64::from(seconds)), &mut stop).await {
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
            Err(error) if bot::is_permanent_refusal(&error, rules) && logins > 0 => {
                let note = format!("{error:#}");
                log::line(&name, format!("{note}; trying again in an hour"));
                if away(REFUSED_RETRY_SECONDS * rng.range(1.0, 1.2), &note, &status, &mut stop).await {
                    break;
                }
                continue;
            }
            Err(error) if bot::is_permanent_refusal(&error, rules) => {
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
        let wait = growing(wait, failures) * rng.range(1.0, 1.3);
        log::line(&name, format!("{note}; trying again in {wait:.0} s"));
        if away(wait, &format!("{note}; trying again"), &status, &mut stop).await {
            break;
        }
    }
    if has_place {
        setup.roster.give_up_place(&name);
    }
    // It lost the connection a moment ago: its character may stand there still.
    if farewell == Farewell::Out && hung_up.is_some_and(|at| at.elapsed() < Duration::from_secs_f64(min_retry)) {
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
    let (mut setup, behavior) = load_setup(&config)?;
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
    let setup = Rc::new(setup);
    let roster = Rc::clone(&setup.roster);
    log::line(
        "otbot",
        format!(
            "{} bot(s) for {}, {} may be online at once, one login every {} s or so",
            entries.len(),
            setup.address,
            roster.wanted(),
            config.bots.login_interval_seconds
        ),
    );

    if let Some(address) = opened {
        log::line("otbot", format!("the API answers on http://{address}/v1, to this machine only"));
    }

    let (stop_tx, stop_rx) = watch::channel(false);
    let (behavior_tx, behavior_rx) = watch::channel(behavior);
    let gate = Rc::new(LoginGate {
        next: Cell::new(Instant::now()),
        interval: Duration::from_secs_f64(config.bots.login_interval_seconds),
    });
    let mut statuses: Vec<Rc<RefCell<BotStatus>>> = Vec::new();
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(String, Farewell)>();
    let mut names: Vec<String> = Vec::new();
    let mut farewells: Vec<(String, Farewell)> = Vec::new();
    // Starts a bot's life in the program: it waits its turn for a place by itself.
    let start = |entry: BotEntry| -> Rc<RefCell<BotStatus>> {
        let name = entry.name.clone();
        let status =
            Rc::new(RefCell::new(BotStatus { name: name.clone(), state: "waiting".into(), ..Default::default() }));
        setup.watches.of(&name, |watch| watch.is(entry.gender));
        setup.watches.of(&name, |watch| watch.away(&status.borrow(), &entry.vocation));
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
        status
    };
    for entry in entries {
        names.push(entry.name.clone());
        statuses.push(start(entry));
    }
    let mut rng = Rng::from_entropy();
    // When the next bot may be asked to make room: one at a time.
    let mut next_farewell = Instant::now();
    let mut look = tokio::time::interval(Duration::from_secs(2));
    let watching = tokio::task::spawn_local(crate::pressure::watch(config.limits.clone(), Rc::clone(&roster)));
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
                    let why: Vec<String> = statuses.iter().map(|s| format!("{}: {}", s.borrow().name, s.borrow().detail)).collect();
                    result = Err(NobodyGetsIn(why.join("; ")).into());
                }
                break;
            }
            _ = tokio::time::sleep(patience), if stopping_since.is_some() => {
                // Leaving this function drops the connections of whoever is left.
                break;
            }
            _ = clock.tick() => {
                for status in &statuses {
                    let mut status = status.borrow_mut();
                    if !matches!(status.state.as_str(), "online" | "leaving") {
                        status.day.add("offline", OUT_OF_THE_GAME_TICK.as_secs_f64());
                        setup.watches.of(&status.name, |watch| watch.away(&status, ""));
                    }
                }
            }
            // More are in the game than may be: one of them is asked to make room.
            _ = look.tick(), if stopping_since.is_none() => {
                let everybody_out = roster.holders().is_empty();
                if stops_at.is_some_and(|at| everybody_out || Instant::now() >= at) {
                    if !everybody_out {
                        log::line("otbot", "that took long enough: whoever is left logs out where they are");
                    }
                    stopping_since = Some(Instant::now());
                    stop_tx.send_replace(true);
                    continue;
                }
                if stops_at.is_none() && roster.wake() {
                    log::line("otbot", "the rest is over: the bots come back, one at a time");
                }
                if roster.too_many() > 0 && Instant::now() >= next_farewell {
                    if let Some(name) = who_makes_room(&roster, &statuses) {
                        log::line("otbot", format!("{name} is asked to make room"));
                        roster.ask_to_leave(&name);
                        let pause = config.bots.login_interval_seconds * rng.range(1.5, 4.0);
                        next_farewell = Instant::now() + Duration::from_secs_f64(pause);
                    }
                }
            }
            Some(request) = control.next() => match request.command {
                Command::Status => {
                    let all: Vec<BotStatus> = statuses.iter().map(|s| s.borrow().clone()).collect();
                    request.reply(serde_json::to_string(&all).context("status")?);
                }
                Command::Reload => match load_behavior(&config, &setup.blocked_words, rules) {
                    Ok(new) => {
                        let moved = new.home != home;
                        behavior_tx.send_replace(Rc::new(new));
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
                                statuses.push(start(entry));
                            }
                        }
                        Err(error) => {
                            request.reply(format!("error: {error:#}; nothing was changed"));
                            continue;
                        }
                    }
                    let before = roster.wanted();
                    if let Err(error) = roster::remember(&config.paths.runtime, wanted, config.bots.play()) {
                        log::line("otbot", format!("cannot write {}: {error}", roster::file(&config.paths.runtime).display()));
                    }
                    roster.set_wanted(wanted);
                    log::line("otbot", format!("{wanted} may be online now (it was {before})"));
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
    log::line("otbot", "stopped");
    result
}

/// The bot to ask when fewer may be online: one that is in the game and has
/// not been asked yet; rather one standing about in town than one out hunting,
/// and of those the one that has been in the game longest.
fn who_makes_room(roster: &Roster, statuses: &[Rc<RefCell<BotStatus>>]) -> Option<String> {
    let holders = roster.holders();
    let candidates = statuses.iter().map(|status| status.borrow()).filter(|status| {
        status.state == "online" && holders.contains(&status.name) && !roster.asked_to_leave(&status.name)
    });
    let best = candidates.max_by_key(|status| (status.mind.doing != "hunting", status.online_seconds));
    best.map(|status| status.name.clone())
}

fn online_count(statuses: &[Rc<RefCell<BotStatus>>]) -> usize {
    statuses.iter().filter(|status| matches!(status.borrow().state.as_str(), "online" | "leaving")).count()
}

/// The answer to `otbot online`.
fn online_now(config: &Config, roster: &Roster, statuses: &[Rc<RefCell<BotStatus>>]) -> String {
    let (online, bots) = (online_count(statuses), statuses.len());
    format!(
        "ok: {} may be online at once; {} in the game now. {} in {}; the config file allows up to {} (max_online).",
        roster.wanted(),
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
    let mut answer = if wanted == before {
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
        let waits = |first| (1..=10).map(|failures| growing(first, failures)).collect::<Vec<_>>();
        assert_eq!(waits(8.0), [8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0, 900.0, 900.0, 900.0]);
        assert_eq!(waits(70.0)[..5], [70.0, 140.0, 280.0, 560.0, 900.0], "as it always was");
    }

    /// A folder with the settings of these characters, who stand about and do nothing else.
    fn install(sim: &Sim, accounts: &[Account]) -> (std::path::PathBuf, Config) {
        let dir = std::env::temp_dir().join(format!("otbot-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        ot_sim::write_data_dir(&dir.join("data")).unwrap();
        std::fs::create_dir_all(dir.join("behavior")).unwrap();
        let stand = "[goal.stand]\nplan = \"stand\"\nscore = [{ input = \"always\" }]\n[plan.stand]\nsteps = [{ idle = [5, 5] }]\n";
        std::fs::write(dir.join("behavior/test.toml"), stand).unwrap();
        let settings = format!(
            "[server]\ngame_port = {}\ndata_dir = \"data\"\nrsa_modulus = \"{}\"\n[paths]\nbehavior = \"behavior\"\n",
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
        (dir, config)
    }

    /// Cuts the lines of `names` and tells who came back in which order, each after how long.
    async fn cut(sim: &Sim, names: &[&str]) -> Vec<(String, f64)> {
        let back = |events: &[SimEvent]| -> Vec<String> {
            let mut names = Vec::new();
            for event in events {
                if let SimEvent::TakenOver(name) = event {
                    names.push(name.clone());
                }
            }
            names
        };
        let (before, at) = (back(&sim.events()).len(), Instant::now());
        names.iter().for_each(|name| sim.cut_line(name));
        let mut order = Vec::new();
        for came in 1..=names.len() {
            sim.wait_for("a bot to come back", Duration::from_secs(60), |e| back(e).len() >= before + came).await;
            order.push((back(&sim.events())[before + came - 1].clone(), at.elapsed().as_secs_f64()));
        }
        // The server has it a moment before the program has its first packets.
        tokio::time::sleep(Duration::from_secs(1)).await;
        order
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bot_that_lost_the_line_is_back_within_seconds_and_first_if_it_was_in_a_fight() {
        let first = crate::profile::rules();
        // The rules of the simulated server, but for the one thing.
        let rules: &'static Rules =
            Box::leak(Box::new(Rules { fights: Fights { hands_over: true, ..first.fights }, ..*first }));
        let accounts: Vec<Account> = (1..=4u16)
            .map(|n| Account::new(&format!("a{n}"), "secret", &format!("Bot {n}"), Position::new(1000 + n, 1000, 7)))
            .collect();
        let sim = Sim::start(SimConfig { accounts: accounts.clone(), hands_over: true, ..SimConfig::default() }).await;
        let (dir, config) = install(&sim, &accounts);
        let (mut setup, behavior) = load_setup(&config).unwrap();
        setup.profile = setup.profile.by(rules);
        // The fourth waits for a place: it must not get that of one who is back in a moment.
        setup.roster.set_wanted(3);
        let setup = Rc::new(setup);
        let gate = Rc::new(LoginGate { next: Cell::new(Instant::now()), interval: Duration::from_millis(500) });
        let (_behavior, behavior) = watch::channel(Rc::new(behavior));
        let (stop, stopping) = watch::channel(false);
        let swords = Conditions::NONE.with(Condition::InAFight);
        let farewells = tokio::task::LocalSet::new()
            .run_until(async {
                let bots: Vec<_> = (load_entries(&config).unwrap().into_iter())
                    .map(|entry| {
                        let status =
                            Rc::new(RefCell::new(BotStatus { name: entry.name.clone(), ..Default::default() }));
                        let (setup, gate) = (Rc::clone(&setup), Rc::clone(&gate));
                        tokio::task::spawn_local(supervise(
                            setup,
                            entry,
                            gate,
                            behavior.clone(),
                            status,
                            stopping.clone(),
                        ))
                    })
                    .collect();
                let logins = |e: &[SimEvent]| e.iter().filter(|e| matches!(e, SimEvent::Login(_))).count();
                sim.wait_for("three logins", Duration::from_secs(20), |e| logins(e) == 3).await;
                tokio::time::sleep(Duration::from_secs(1)).await;

                sim.show_conditions("Bot 3", swords);
                tokio::time::sleep(Duration::from_millis(500)).await;
                let order = cut(&sim, &["Bot 1", "Bot 2", "Bot 3"]).await;
                assert_eq!(order[0].0, "Bot 3", "the one in a fight first: {order:?}");
                assert!(order[0].1 < 8.0 && order[2].1 < 15.0, "within seconds: {order:?}");
                assert_eq!(logins(&sim.events()), 3, "their places were kept for them");
                setup.roster.set_wanted(4);
                sim.wait_for("the fourth", Duration::from_secs(10), |e| logins(e) == 4).await;

                // Dropped again right after it got in: it waits longer.
                let again = cut(&sim, &["Bot 1"]).await;
                assert!(again[0].1 > 15.0, "not at once again and again: {again:?}");

                // After a minute in the game that is forgotten.
                tokio::time::sleep(Duration::from_secs_f64(PLAYED_SECONDS)).await;
                let later = cut(&sim, &["Bot 1"]).await;
                assert!(later[0].1 < 12.0, "as after the first time: {later:?}");

                // Told to stop while its character stands there without it.
                sim.cut_line("Bot 2");
                tokio::time::sleep(Duration::from_secs(1)).await;
                stop.send_replace(true);
                let mut farewells = Vec::new();
                for bot in bots {
                    farewells.push(bot.await.unwrap());
                }
                farewells
            })
            .await;
        let _ = std::fs::remove_dir_all(dir);
        let out: Vec<bool> = farewells.iter().map(|farewell| *farewell == Farewell::Out).collect();
        assert_eq!(out, [true, false, true, true], "nobody can say that the second is out: {farewells:?}");
    }
}
