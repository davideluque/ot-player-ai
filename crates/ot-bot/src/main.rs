//! `otbot`: simulated players for Open Tibia servers.

use anyhow::{anyhow, bail, Context, Result};
use ot_bot::config::Config;
use ot_bot::control::{self, Command};
use ot_bot::status::{self, BotStatus};
use ot_bot::{log, manager};
use std::path::{Path, PathBuf};
use std::time::Duration;

const USAGE: &str = "\
otbot: simulated players for Open Tibia servers

usage: otbot [--config FILE] COMMAND

  start [--detach]   log the bots in, one at a time; --detach runs in the background
  stop               log every bot out and end the program
  status [--watch]   what each bot is doing and why (--json for the raw data)
  online [N]         how many bots may be online at once; with N, change it now
                     (no restart; it is remembered; bots come and go one at a time)
  reload             re-read the behavior files without stopping
  check              check the config and behavior files without connecting
  knowledge          what the bots know about the map: places and spots to stand on
  story [BOT]        what the bots have lived through lately; with a name, that one's life
  learn FILE...      what recordings of how somebody plays come to: habits and routes, as
                     TOML; needs no config and no server (see [learning] for recording)
  fake [PORT]        the HTTP API with invented bots, for building a dashboard: needs
                     no config, no server and no accounts (port 7373 unless given)

FILE defaults to config.toml in the current folder.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(error) = run(args) {
        eprintln!("otbot: {error:#}");
        std::process::exit(1);
    }
}

fn run(mut args: Vec<String>) -> Result<()> {
    let mut config_path = PathBuf::from("config.toml");
    if let Some(i) = args.iter().position(|a| a == "--config") {
        if i + 1 >= args.len() {
            bail!("--config needs a file name");
        }
        config_path = PathBuf::from(args.remove(i + 1));
        args.remove(i);
    }
    let flag =
        |args: &mut Vec<String>, name: &str| args.iter().position(|a| a == name).map(|i| args.remove(i)).is_some();
    let Some(command) = args.first().cloned() else {
        println!("{USAGE}");
        return Ok(());
    };
    args.remove(0);
    let (detach, watch, json) = (flag(&mut args, "--detach"), flag(&mut args, "--watch"), flag(&mut args, "--json"));
    if command == "fake" {
        let port = match args.first() {
            Some(port) => port.parse().map_err(|_| anyhow!("`otbot fake` takes a port, such as `otbot fake 7373`"))?,
            None => 7373,
        };
        return ot_bot::api::fake::run(port);
    }
    if command == "learn" {
        if args.is_empty() {
            bail!("`otbot learn` takes the recordings to learn from, such as `otbot learn var/recordings/*.jsonl`");
        }
        let (learned, complaints) = ot_bot::learning::read::learn(&args)?;
        complaints.iter().for_each(|complaint| eprintln!("otbot: passed over: {complaint}"));
        return say(learned.trim_end());
    }
    // `online` takes a number, or nothing.
    let wanted = match (command.as_str(), args.first()) {
        ("online", Some(number)) => {
            let wanted: usize =
                number.parse().map_err(|_| anyhow!("`otbot online` takes a whole number, such as `otbot online 8`"))?;
            args.remove(0);
            Some(wanted)
        }
        _ => None,
    };
    let of_whom = (command == "story" && !args.is_empty()).then(|| std::mem::take(&mut args).join(" "));
    if let Some(extra) = args.first() {
        bail!("unexpected \"{extra}\"\n\n{USAGE}");
    }
    if matches!(command.as_str(), "help" | "--help" | "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let config = Config::load(&config_path)?;
    let runtime =
        tokio::runtime::Builder::new_current_thread().enable_all().build().context("cannot start the runtime")?;
    let local = tokio::task::LocalSet::new();
    match command.as_str() {
        "start" if detach => start_detached(&config, &config_path, &runtime),
        "start" => local.block_on(&runtime, manager::run(config, signals())),
        "stop" => runtime.block_on(stop(&config.paths.runtime)),
        "status" => runtime.block_on(show_status(&config.paths.runtime, watch, json)),
        "reload" => match runtime.block_on(control::send(&config.paths.runtime, Command::Reload))? {
            Some(answer) if answer.starts_with("ok") => say("reloaded"),
            Some(answer) => Err(anyhow!("{}; the bots keep the files they had", answer.trim_start_matches("error: "))),
            None => Err(anyhow!("otbot is not running")),
        },
        "online" => match runtime.block_on(control::send(&config.paths.runtime, Command::Online(wanted)))? {
            Some(answer) if answer.starts_with("ok: ") => say(answer.trim_start_matches("ok: ")),
            Some(answer) => Err(anyhow!("{}", answer.trim_start_matches("error: "))),
            None => online_while_stopped(&config, wanted),
        },
        "story" => {
            let file = config.paths.runtime.join("memory.sqlite");
            say(ot_bot::story::tell(&file, &config.world(), of_whom.as_deref())?.trim_end())
        }
        "check" => say(&manager::check(&config)?),
        "knowledge" => say(manager::knowledge(&config)?.trim_end()),
        other => bail!("unknown command \"{other}\"\n\n{USAGE}"),
    }
}

/// `otbot online` with the program not running: the number is kept in its file,
/// so it can be read and changed all the same.
fn online_while_stopped(config: &Config, wanted: Option<usize>) -> Result<()> {
    let most = config.bots.max_online;
    let Some(wanted) = wanted else {
        let kept = ot_bot::roster::remembered(&config.paths.runtime, most);
        return say(&format!(
            "otbot is not running. When it starts, {kept} may be online at once (the config file allows up to {most})."
        ));
    };
    if wanted > most {
        bail!(
            "the config file allows at most {most} online (max_online under [bots]); {wanted} is more than that, so nothing was changed"
        );
    }
    ot_bot::roster::remember(&config.paths.runtime, wanted).context("cannot remember the number")?;
    say(&format!("otbot is not running. When it starts, {wanted} may be online at once."))
}

fn say(line: &str) -> Result<()> {
    println!("{line}");
    Ok(())
}

/// Completes on Ctrl-C, a terminate signal or a closed terminal: each means "log out".
async fn signals() {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut int), Ok(mut term), Ok(mut hup)) =
        (signal(SignalKind::interrupt()), signal(SignalKind::terminate()), signal(SignalKind::hangup()))
    else {
        log::line("otbot", "cannot listen for signals; use `otbot stop`");
        return std::future::pending().await;
    };
    tokio::select! {
        _ = int.recv() => {}
        _ = term.recv() => {}
        _ = hup.recv() => {}
    }
}

fn start_detached(config: &Config, config_path: &Path, runtime: &tokio::runtime::Runtime) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let dir = &config.paths.runtime;
    if runtime.block_on(control::send(dir, Command::Status))?.is_some() {
        bail!("otbot is already running here (stop it with `otbot stop`)");
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let log_path = dir.join("otbot.log");
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| format!("cannot open {}", log_path.display()))?;
    let mut child = std::process::Command::new(std::env::current_exe().context("cannot find the otbot program")?)
        .arg("--config")
        .arg(config_path)
        .arg("start")
        .stdin(std::process::Stdio::null())
        .stdout(log_file.try_clone()?)
        .stderr(log_file)
        // Its own process group: Ctrl-C in this terminal does not reach it.
        .process_group(0)
        .spawn()
        .context("cannot start otbot in the background")?;
    // Reading a large world takes a good while before the program answers.
    let deadline = std::time::Instant::now() + Duration::from_secs(90);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(code) = child.try_wait()? {
            bail!("otbot stopped right away ({code}); see {}", log_path.display());
        }
        if matches!(runtime.block_on(control::send(dir, Command::Status)), Ok(Some(_))) {
            println!("started in the background (pid {}); log: {}", child.id(), log_path.display());
            return Ok(());
        }
    }
    // Do not leave a half-started program behind: ask it to stop as Ctrl-C would, so
    // that a bot that did get in logs out, and only then insist.
    let _ = std::process::Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
    let patience = std::time::Instant::now() + Duration::from_secs(100);
    while child.try_wait()?.is_none() {
        if std::time::Instant::now() > patience {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!("otbot did not come up and was stopped again; see {}", log_path.display())
}

async fn stop(runtime: &Path) -> Result<()> {
    match control::send(runtime, Command::Stop).await? {
        // The answer arrives when the program is done stopping, and says how it went.
        Some(answer) if answer.starts_with("ok") => say("stopped: every bot is logged out"),
        Some(answer) => Err(anyhow!("stopped, but {}", answer.trim_start_matches("error: "))),
        None => say("otbot is not running"),
    }
}

async fn show_status(runtime: &Path, watch: bool, json: bool) -> Result<()> {
    loop {
        let Some(answer) = control::send(runtime, Command::Status).await? else {
            println!("otbot is not running");
            return Ok(());
        };
        if json {
            println!("{answer}");
        } else {
            let bots: Vec<BotStatus> = serde_json::from_str(&answer).context("cannot read the status")?;
            if watch {
                // Clear the screen and go to the top.
                print!("\x1b[2J\x1b[H");
            }
            print!("{}", status::render(&bots));
        }
        if !watch {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
