//! Runs all the bots: brings them online slowly, one at a time, keeps them online,
//! answers the control socket, and logs everyone out when asked to stop.

use crate::bot::{self, SessionEnd, Setup};
use crate::brain::data::Behavior;
use crate::config::{BotEntry, Config};
use crate::control::{self, Command};
use crate::log;
use crate::rng::Rng;
use crate::status::BotStatus;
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
    Ok(Setup { address: config.game_address(), rsa, items: Rc::new(items), blocked_words })
}

/// Checks everything `run` would load, without connecting anywhere.
pub fn check(config: &Config) -> Result<String> {
    let setup = load_setup(config)?;
    let behavior = Behavior::load(&config.paths.behavior, &setup.blocked_words)?;
    let bots = config.load_bots()?;
    Ok(format!(
        "ok: {} item types, {} blocked chat fragments, {} goals, {} plans, {} bot(s) for {}",
        setup.items.len(),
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
) {
    let name = entry.name.clone();
    let mut rng = Rng::from_entropy();
    let mut failures = 0u32;
    loop {
        let slot = gate.take_slot();
        status.borrow_mut().set("waiting", "its turn to log in");
        if sleep_or_stop(slot.saturating_duration_since(Instant::now()), &mut stop).await {
            break;
        }
        let began = Instant::now();
        let outcome = bot::run_session(&setup, &entry, &mut behavior, &status, &mut stop).await;
        if began.elapsed() > Duration::from_secs(300) {
            failures = 0;
        }
        let (note, wait) = match outcome {
            Ok(SessionEnd::LoggedOut) => break,
            Ok(SessionEnd::Died) => ("died; back in a while".to_string(), rng.range(60.0, 180.0)),
            Ok(SessionEnd::Kicked(reason)) => {
                (format!("the server ended the session: {}", reason.replace('\n', " ")), MIN_RETRY_SECONDS)
            }
            Ok(SessionEnd::ConnectionLost) => ("lost the connection".to_string(), MIN_RETRY_SECONDS),
            Err(error) if bot::is_permanent_refusal(&error) => {
                log::line(&name, format!("{error:#}; not trying again"));
                status.borrow_mut().set("failed", format!("{error:#}"));
                // Keep the reason on show; the program goes on with the other bots.
                return;
            }
            Err(error) => (format!("{error:#}"), MIN_RETRY_SECONDS),
        };
        if *stop.borrow() {
            break;
        }
        failures += 1;
        let wait = (wait * f64::from(1u32 << (failures - 1).min(4))).min(MAX_RETRY_SECONDS) * rng.range(1.0, 1.3);
        log::line(&name, format!("{note}; trying again in {wait:.0} s"));
        status.borrow_mut().set("offline", format!("{note}; trying again in {wait:.0} s"));
        if sleep_or_stop(Duration::from_secs_f64(wait), &mut stop).await {
            break;
        }
    }
    status.borrow_mut().set("offline", "");
    log::line(&name, "logged out");
}

/// Runs until `shutdown` completes or a `stop` command arrives, then logs every bot
/// out. Must be called inside a `tokio::task::LocalSet`.
pub async fn run(config: Config, shutdown: impl Future<Output = ()>) -> Result<()> {
    let setup = Rc::new(load_setup(&config)?);
    let behavior = Rc::new(Behavior::load(&config.paths.behavior, &setup.blocked_words)?);
    let mut entries = config.load_bots()?;
    if entries.is_empty() {
        bail!("{} has no enabled bots", config.bots.file.display());
    }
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
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<()>();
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
        tokio::task::spawn_local(async move {
            task.await;
            drop(done);
        });
    }
    drop(done_tx);
    drop(behavior_rx);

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
            _ = done_rx.recv() => {
                if stopping_since.is_none() {
                    // Nobody asked to stop: every bot gave up.
                    let why: Vec<String> = statuses.iter().map(|s| format!("{}: {}", s.borrow().name, s.borrow().detail)).collect();
                    result = Err(anyhow!("no bot can log in ({})", why.join("; ")));
                }
                break;
            }
            _ = tokio::time::sleep(patience), if stopping_since.is_some() => {
                result = Err(anyhow!("some bots did not log out in time; closing their connections"));
                break;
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
    control.close();
    log::line("otbot", "stopped");
    result
}
