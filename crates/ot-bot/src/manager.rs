//! Runs all the bots: brings them online slowly, one at a time, keeps them online,
//! answers the control socket, and logs everyone out when asked to stop.

use crate::bot::{self, SessionEnd, Setup};
use crate::brain::data::Behavior;
use crate::config::{BotEntry, Config};
use crate::control::{self, Command};
use crate::knowledge::Knowledge;
use crate::log;
use crate::net::WaitList;
use crate::rng::Rng;
use crate::status::BotStatus;
use crate::wardrobe::Wardrobe;
use anyhow::{anyhow, bail, Context, Result};
use ot_data::ItemTypes;
use ot_protocol::rsa::RsaPublicKey;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

/// Closing a connection without a logout keeps the character in the game for about a
/// minute; logging in again sooner fails.
const MIN_RETRY_SECONDS: f64 = 70.0;
const MAX_RETRY_SECONDS: f64 = 900.0;
/// How often the time bots spend out of the game is added up.
const OUT_OF_THE_GAME_TICK: Duration = Duration::from_secs(2);
/// How long to wait for every bot to log out before giving up on a clean stop.
const STOP_PATIENCE: Duration = Duration::from_secs(90);

fn load_setup(config: &Config) -> Result<Setup> {
    let data = &config.server.data_dir;
    if data.as_os_str().is_empty() {
        bail!("server.data_dir is not set: point it at the server's data folder (it is only read)");
    }
    let otb = data.join("items").join("items.otb");
    let items = ItemTypes::load(&otb).map_err(|e| anyhow!("cannot load {}: {e}", otb.display()))?;
    // A server without the filter file has no filter.
    let blocked_words = std::fs::read(data.join("anti_advertising.lua"))
        .map(|b| ot_data::chat_filter::blocked_words(&String::from_utf8_lossy(&b)))
        .unwrap_or_default();
    let rsa = match config.server.rsa_modulus.as_str() {
        "" => RsaPublicKey::otserv(),
        hex => RsaPublicKey::from_hex(hex).ok_or_else(|| anyhow!("server.rsa_modulus is not a 1024-bit hex number"))?,
    };
    let knowledge = Knowledge::load(data, &config.server.map_file, &items)?;
    Ok(Setup {
        address: config.game_address(),
        rsa,
        items: Rc::new(items),
        blocked_words,
        knowledge: Rc::new(knowledge),
        claims: Rc::default(),
        bots: Rc::new(config.load_bots()?.iter().map(|b| b.name.to_lowercase()).collect()),
        online: Rc::default(),
        wardrobe: Rc::new(RefCell::new(Wardrobe::load(&config.paths.runtime.join("wardrobe.txt")))),
    })
}

fn load_entries(config: &Config) -> Result<Vec<BotEntry>> {
    let entries = config.load_bots()?;
    if entries.is_empty() {
        bail!("{} has no enabled bots", config.bots.file.display());
    }
    Ok(entries)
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
    Ok(load_setup(config)?.knowledge.summary())
}

/// Checks everything `run` would load, without connecting anywhere.
pub fn check(config: &Config) -> Result<String> {
    let setup = load_setup(config)?;
    let behavior = Behavior::load(&config.paths.behavior, &setup.blocked_words)?;
    let bots = load_entries(config)?;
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

/// Hands out login times so that bots arrive one at a time.
struct LoginGate {
    next: Cell<Instant>,
    interval: Duration,
}

impl LoginGate {
    fn take_slot(&self) -> Instant {
        let slot = self.next.get().max(Instant::now());
        self.next.set(slot + self.interval);
        slot
    }
}

/// Stays out of the game for `seconds`, showing how long is left. Returns true
/// when stopping.
async fn away(seconds: f64, why: &str, status: &Rc<RefCell<BotStatus>>, stop: &mut watch::Receiver<bool>) -> bool {
    let mut left = seconds.max(0.0);
    while left > 0.0 {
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
    let mut rng = Rng::from_entropy();
    let mut failures = 0u32;
    let mut farewell = Farewell::Out;
    // Whom the bot remembers: kept from one session to the next.
    let people = Rc::default();
    // What it has in the bank, as far as it knows: likewise.
    let savings = Rc::default();
    // After the server's waiting list the bot asks again when told to, not in turn.
    let mut in_queue = false;
    loop {
        if !std::mem::take(&mut in_queue) {
            let slot = gate.take_slot();
            status.borrow_mut().set("waiting", "its turn to log in");
            if sleep_or_stop(slot.saturating_duration_since(Instant::now()), &mut stop).await {
                break;
            }
        }
        let began = Instant::now();
        let logins = status.borrow().logins;
        let outcome = bot::run_session(&setup, &entry, &mut behavior, &status, (&people, &savings), &mut stop).await;
        let was_online = status.borrow().logins > logins;
        if began.elapsed() > Duration::from_secs(300) {
            failures = 0;
        }
        if *stop.borrow() && was_online {
            // Asked to stop while in the game: only a logout the server confirmed,
            // or the server ending the session itself, counts as being out.
            farewell = match &outcome {
                Ok(SessionEnd::LoggedOut | SessionEnd::Died | SessionEnd::Kicked(_) | SessionEnd::Break(_)) => {
                    Farewell::Out
                }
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
            Ok(SessionEnd::LoggedOut) => break,
            // Away of its own accord: no failure, and back when it said.
            Ok(SessionEnd::Break(seconds)) => {
                failures = 0;
                log::line(&name, "logged out");
                if away(seconds, "taking a break", &status, &mut stop).await {
                    break;
                }
                continue;
            }
            Ok(SessionEnd::BreakUnconfirmed(seconds)) => {
                failures = 0;
                // The server takes a character whose connection is gone out of the
                // game itself, but not at once: until then nobody can say it is out.
                let hung_up = Instant::now();
                let seconds = seconds.max(MIN_RETRY_SECONDS);
                if away(seconds, "taking a break", &status, &mut stop).await {
                    if hung_up.elapsed() < Duration::from_secs_f64(MIN_RETRY_SECONDS) {
                        farewell = Farewell::Unconfirmed("the server kept refusing the logout".into());
                    }
                    break;
                }
                continue;
            }
            Ok(SessionEnd::Unconfirmed) => ("hung up without a confirmed logout".to_string(), MIN_RETRY_SECONDS),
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
                (format!("the server ended the session: {}", reason.replace('\n', " ")), MIN_RETRY_SECONDS)
            }
            Ok(SessionEnd::ConnectionLost) => ("lost the connection".to_string(), MIN_RETRY_SECONDS),
            Err(error) if bot::is_permanent_refusal(&error) => {
                log::line(&name, format!("{error:#}; not trying again"));
                status.borrow_mut().set("failed", format!("{error:#}"));
                // Keep the reason on show; the program goes on with the other bots.
                return Farewell::Out;
            }
            Err(error) => (format!("{error:#}"), MIN_RETRY_SECONDS),
        };
        if *stop.borrow() {
            break;
        }
        failures += 1;
        let wait = (wait * f64::from(1u32 << (failures - 1).min(4))).min(MAX_RETRY_SECONDS) * rng.range(1.0, 1.3);
        log::line(&name, format!("{note}; trying again in {wait:.0} s"));
        if away(wait, &format!("{note}; trying again"), &status, &mut stop).await {
            break;
        }
    }
    match &farewell {
        Farewell::Out => {
            status.borrow_mut().set("offline", "");
            log::line(&name, "logged out");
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
    let setup = Rc::new(load_setup(&config)?);
    let behavior = Rc::new(Behavior::load(&config.paths.behavior, &setup.blocked_words)?);
    let mut entries = load_entries(&config)?;
    if entries.len() > config.bots.max_online {
        log::line(
            "otbot",
            format!(
                "{} bots are enabled but bots.max_online is {}: the rest stay offline",
                entries.len(),
                config.bots.max_online
            ),
        );
        entries.truncate(config.bots.max_online);
    }
    let mut control = control::Server::bind(&config.paths.runtime).await?;
    log::line(
        "otbot",
        format!(
            "{} bot(s) for {}, one login every {} s",
            entries.len(),
            setup.address,
            config.bots.login_interval_seconds
        ),
    );

    let (stop_tx, stop_rx) = watch::channel(false);
    let (behavior_tx, behavior_rx) = watch::channel(behavior);
    let gate = Rc::new(LoginGate {
        next: Cell::new(Instant::now()),
        interval: Duration::from_secs_f64(config.bots.login_interval_seconds),
    });
    let statuses: Vec<Rc<RefCell<BotStatus>>> = entries
        .iter()
        .map(|e| {
            Rc::new(RefCell::new(BotStatus { name: e.name.clone(), state: "waiting".into(), ..BotStatus::default() }))
        })
        .collect();
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(String, Farewell)>();
    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    let mut farewells: Vec<(String, Farewell)> = Vec::new();
    for (entry, status) in entries.into_iter().zip(&statuses) {
        let task = supervise(
            Rc::clone(&setup),
            entry,
            Rc::clone(&gate),
            behavior_rx.clone(),
            Rc::clone(status),
            stop_rx.clone(),
        );
        let done = done_tx.clone();
        let name = entry_name(status);
        tokio::task::spawn_local(async move {
            let farewell = task.await;
            let _ = done.send((name, farewell));
        });
    }
    drop(done_tx);
    drop(behavior_rx);

    // Time out of the game is counted here, by the clock, whatever the reason
    // for it: a break, a wait for its turn, a server that is away.
    let mut clock = tokio::time::interval(OUT_OF_THE_GAME_TICK);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tokio::pin!(shutdown);
    let mut stopping_since: Option<Instant> = None;
    let mut result = Ok(());
    loop {
        let patience = stopping_since.map_or(Duration::MAX, |since| STOP_PATIENCE.saturating_sub(since.elapsed()));
        tokio::select! {
            _ = &mut shutdown, if stopping_since.is_none() => {
                log::line("otbot", "stopping: logging every bot out");
                stopping_since = Some(Instant::now());
                stop_tx.send_replace(true);
            }
            // Every supervisor has finished when the channel closes.
            farewell = done_rx.recv() => {
                if let Some(farewell) = farewell {
                    farewells.push(farewell);
                    continue;
                }
                if stopping_since.is_none() {
                    // Nobody asked to stop: every bot gave up.
                    let why: Vec<String> = statuses.iter().map(|s| format!("{}: {}", s.borrow().name, s.borrow().detail)).collect();
                    result = Err(anyhow!("no bot can log in ({})", why.join("; ")));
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
                    }
                }
            }
            Some(request) = control.next() => match request.command {
                Command::Status => {
                    let all: Vec<BotStatus> = statuses.iter().map(|s| s.borrow().clone()).collect();
                    request.reply(serde_json::to_string(&all).context("status")?);
                }
                Command::Reload => match Behavior::load(&config.paths.behavior, &setup.blocked_words) {
                    Ok(new) => {
                        behavior_tx.send_replace(Rc::new(new));
                        log::line("otbot", "behavior files reloaded");
                        request.reply("ok: reloaded".into());
                    }
                    // The bots keep the files they had.
                    Err(error) => request.reply(format!("error: {error:#}")),
                },
                Command::Stop => {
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

fn entry_name(status: &Rc<RefCell<BotStatus>>) -> String {
    status.borrow().name.clone()
}
