//! `otbot`: simulated players for Open Tibia servers.

use anyhow::{anyhow, bail, Context, Result};
use ot_bot::config::Config;
use ot_bot::control::{self, Command};
use ot_bot::{log, manager};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Prints like the standard one, but whoever stops reading early (`otbot story | head`)
/// is no reason to fall over, nor to leave undone what was asked.
macro_rules! print {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = write!(std::io::stdout(), $($text)*);
    }};
}
macro_rules! println {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($text)*);
    }};
}

const USAGE: &str = "\
otbot: simulated players for Open Tibia servers

usage: otbot [--config FILE] [--behavior FOLDER] COMMAND

  start [N] [--detach]
                     log the bots in one at a time, up to bots.play
                     or N for this run. --detach runs in the background
  stop [--now]       every bot goes somewhere safe and logs out, then the program
                     ends: some minutes; --now logs them out where they are
  status [--watch]   how many may play and why, then each bot (--json for the bots)
  online [N]         how many bots may be online at once. With N, change it
                     for this run only. Server limits still apply.
  reload             re-read the behavior files without stopping
  check              check the config and behavior files without connecting
  knowledge          what the bots know about the map: places and spots to stand on
  dangers [LEVEL]    the hunting places of every city: what lives there, from which level
                     one is up to it, the way there; with a level, what is near it
  hunts              five best hunts from each city by vocation and level, with exp and gold per minute
  story [BOT]        what the bots have lived through lately; with a name, that one's life
  report [HOURS]     log without players' names or words (1 to 168 hours, default 12)
  learn FILE...      what recordings of how somebody plays come to: habits and routes, as
                     TOML; needs no config and no server (see [learning] for recording)
  backup FOLDER      a copy of the settings, accounts and memories in a new folder,
                     also while the bots run; passwords are in it
  restore FOLDER     put such a copy back, while they do not run
  accounts list      the bots of the settings file as the list a new server's
                     characters are made from
  accounts take FILE put the accounts and passwords made there (JSON) into the
                     accounts file
  fake [PORT]        the HTTP API with invented bots, for building a dashboard: needs
                     no config, no server and no accounts (port 7373 unless given)

FILE defaults to config.toml in the current folder. FOLDER, if given, holds the
behavior files, whatever the config says.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(error) = run(args) {
        eprintln!("otbot: {error:#}");
        // 3: nobody gets in, and trying again will not help (deploy/otbots.service).
        std::process::exit(if error.is::<manager::NobodyGetsIn>() { 3 } else { 1 });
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
    let mut behavior = None;
    if let Some(i) = args.iter().position(|a| a == "--behavior") {
        if i + 1 >= args.len() {
            bail!("--behavior needs a folder");
        }
        behavior = Some(PathBuf::from(args.remove(i + 1)));
        args.remove(i);
    }
    let flag =
        |args: &mut Vec<String>, name: &str| args.iter().position(|a| a == name).map(|i| args.remove(i)).is_some();
    let Some(command) = args.first().cloned() else {
        println!("{USAGE}");
        return Ok(());
    };
    args.remove(0);
    let now = flag(&mut args, "--now");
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
    // These take a number, or nothing.
    let wanted = match (command.as_str(), args.first()) {
        ("online" | "start" | "dangers" | "report", Some(number)) => {
            let wanted: usize = number
                .parse()
                .map_err(|_| anyhow!("`otbot {command}` takes a whole number, such as `otbot {command} 8`"))?;
            args.remove(0);
            Some(wanted)
        }
        _ => None,
    };
    let of_whom = (command == "story" && !args.is_empty()).then(|| std::mem::take(&mut args).join(" "));
    let rest = matches!(command.as_str(), "accounts" | "backup" | "restore").then(|| std::mem::take(&mut args));
    if let Some(extra) = args.first() {
        bail!("unexpected \"{extra}\"\n\n{USAGE}");
    }
    if matches!(command.as_str(), "help" | "--help" | "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    if command == "restore" {
        // The settings that are there may be broken, or gone.
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let running = Config::load(&config_path).ok().map(|config| config.paths.runtime);
        if let Some(dir) = running {
            if runtime.block_on(control::send(&dir, Command::Status))?.is_some() {
                bail!("the bots are running: stop them first");
            }
        }
        return match rest.unwrap_or_default().as_slice() {
            [folder] => say(&ot_bot::backup::restore(&config_path, Path::new(folder))?),
            _ => bail!("`otbot restore FOLDER`"),
        };
    }
    let mut config = Config::load(&config_path)?;
    let runtime =
        tokio::runtime::Builder::new_current_thread().enable_all().build().context("cannot start the runtime")?;
    let local = tokio::task::LocalSet::new();
    if let (Some(wanted), "start") = (wanted, command.as_str()) {
        if runtime.block_on(control::send(&config.paths.runtime, Command::Status))?.is_some() {
            bail!("otbot is already running here; to change the number: `otbot online {wanted}`");
        }
        start_with(&mut config, wanted)?;
    }
    if command == "start" && detach {
        let args = start_args(&config_path, behavior.as_deref(), wanted);
        return start_detached(&config.paths.runtime, args, &runtime);
    }
    if let Some(folder) = behavior {
        config.paths.behavior = folder;
    }
    match command.as_str() {
        "start" => {
            let dir = &config.paths.runtime;
            std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
            let file = dir.join("otbot.log");
            log::open(&file).with_context(|| format!("cannot open {}", file.display()))?;
            let result = local.block_on(&runtime, manager::run(config, signals()));
            // Dropping the runtime would wait again for a timed-out disk write.
            runtime.shutdown_background();
            result
        }
        "stop" => runtime.block_on(stop(&config.paths.runtime, now)),
        "backup" => match rest.unwrap_or_default().as_slice() {
            [folder] => say(&ot_bot::backup::make(&config, Path::new(folder))?),
            _ => bail!("`otbot backup FOLDER`"),
        },
        "accounts" => match rest.unwrap_or_default().as_slice() {
            [what] if what == "list" => {
                print!("{}", ot_bot::accounts::list(&config)?);
                Ok(())
            }
            [what, file] if what == "take" => say(&ot_bot::accounts::take(&config, Path::new(file))?),
            _ => bail!("`otbot accounts list`, or `otbot accounts take FILE` (- for standard input)"),
        },
        "status" => runtime.block_on(show_status(&config.paths.runtime, watch, json)),
        "reload" => match runtime.block_on(control::send(&config.paths.runtime, Command::Reload))? {
            Some(answer) if answer.starts_with("ok") => say("reloaded"),
            Some(answer) => Err(anyhow!("{}; the bots keep the files they had", answer.trim_start_matches("error: "))),
            None => Err(anyhow!("otbot is not running")),
        },
        "online" => match runtime.block_on(control::send(&config.paths.runtime, Command::Online(wanted)))? {
            Some(answer) if answer.starts_with("ok: ") => say(answer.trim_start_matches("ok: ")),
            Some(answer) => Err(anyhow!("{}", answer.trim_start_matches("error: "))),
            None => say(&online_while_stopped(&config, wanted)?),
        },
        "story" => {
            let file = config.paths.runtime.join("memory.sqlite");
            let lines = ot_bot::brain::data::Behavior::relations(&config.paths.behavior)?;
            say(ot_bot::story::tell(&file, &config.world(), of_whom.as_deref(), &lines)?.trim_end())
        }
        "report" => say(&ot_bot::report::tell(&config, wanted)?),
        "check" => say(&manager::check(&config)?),
        "knowledge" => say(manager::knowledge(&config)?.trim_end()),
        "dangers" => say(manager::dangers(&config, wanted)?.trim_end()),
        "hunts" => say(manager::hunts(&config)?.trim_end()),
        other => bail!("unknown command \"{other}\"\n\n{USAGE}"),
    }
}

fn online_while_stopped(config: &Config, wanted: Option<usize>) -> Result<String> {
    if wanted.is_some() {
        bail!("otbot is not running. Nothing was changed. Set bots.play in the config file for the next start.");
    }
    Ok(format!("otbot is not running. The config file says {} may play at once.", config.bots.play()))
}

fn start_with(config: &mut Config, wanted: usize) -> Result<()> {
    let most = config.bots.max_online;
    if wanted > most {
        bail!(
            "the config file allows at most {most} online (max_online under [bots]); {wanted} is more than that, so nothing was changed"
        );
    }
    config.bots.play = Some(wanted);
    config.bots.fewest = config.bots.fewest.map(|fewest| fewest.min(wanted));
    Ok(())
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

/// The child starts in the same folder, so relative paths mean the same thing.
fn start_args(config: &Path, behavior: Option<&Path>, wanted: Option<usize>) -> Vec<OsString> {
    let mut args = vec![OsString::from("--config"), config.as_os_str().to_owned()];
    if let Some(folder) = behavior {
        args.push("--behavior".into());
        args.push(folder.as_os_str().to_owned());
    }
    args.push("start".into());
    if let Some(number) = wanted {
        args.push(number.to_string().into());
    }
    args
}

fn start_detached(dir: &Path, args: Vec<OsString>, runtime: &tokio::runtime::Runtime) -> Result<()> {
    use std::os::unix::process::CommandExt;
    if runtime.block_on(control::send(dir, Command::Status))?.is_some() {
        bail!("otbot is already running here (stop it with `otbot stop`)");
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let log_path = dir.join("otbot.log");
    // The program writes its log itself; here goes what it says when it cannot.
    let last_words = dir.join("last-words.txt");
    let words_file =
        std::fs::File::create(&last_words).with_context(|| format!("cannot open {}", last_words.display()))?;
    let mut child = std::process::Command::new(std::env::current_exe().context("cannot find the otbot program")?)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(words_file.try_clone()?)
        .stderr(words_file)
        // Its own process group: Ctrl-C in this terminal does not reach it.
        .process_group(0)
        .spawn()
        .context("cannot start otbot in the background")?;
    // Reading a large world takes a good while before the program answers.
    let deadline = std::time::Instant::now() + Duration::from_secs(90);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(code) = child.try_wait()? {
            let words = std::fs::read_to_string(&last_words).unwrap_or_default();
            bail!("otbot stopped right away ({code}): {}", words.trim());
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

async fn stop(runtime: &Path, now: bool) -> Result<()> {
    if !now && control::send(runtime, Command::Status).await?.is_some() {
        println!("the bots go somewhere safe and log out; that takes some minutes (`otbot stop --now` does not wait)");
    }
    match control::send(runtime, if now { Command::StopNow } else { Command::Stop }).await? {
        // The answer arrives when the program is done stopping, and says how it went.
        Some(answer) if answer.starts_with("ok") => say("stopped: every bot is logged out"),
        Some(answer) => Err(anyhow!("stopped, but {}", answer.trim_start_matches("error: "))),
        None => say("otbot is not running"),
    }
}

async fn show_status(runtime: &Path, watch: bool, json: bool) -> Result<()> {
    let command = if json { Command::Status } else { Command::StatusText };
    loop {
        let Some(answer) = control::send(runtime, command).await? else {
            println!("otbot is not running");
            return Ok(());
        };
        if json {
            println!("{answer}");
        } else {
            let status: String = serde_json::from_str(&answer).context("cannot read the status")?;
            if watch {
                // Clear the screen and go to the top.
                print!("\x1b[2J\x1b[H");
            }
            print!("{status}");
        }
        // Nobody is watching any more.
        let gone = std::io::Write::flush(&mut std::io::stdout()).is_err();
        if !watch || gone {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn while_stopped_online_reports_the_setting_and_refuses_a_change() {
        let config: Config = toml::from_str("[bots]\nplay = 3\n").unwrap();
        let answer = online_while_stopped(&config, None).unwrap();
        assert!(answer.contains("not running") && answer.contains("3 may play"), "{answer}");
        let error = online_while_stopped(&config, Some(2)).unwrap_err().to_string();
        assert!(error.contains("not running") && error.contains("bots.play"), "{error}");
        assert!(error.contains("Nothing was changed"), "{error}");
    }

    #[test]
    fn a_number_at_start_changes_only_this_run_and_keeps_to_the_limit() {
        let mut config: Config = toml::from_str("[bots]\nplay = 3\nfewest = 3\nmax_online = 4\n").unwrap();
        start_with(&mut config, 2).unwrap();
        assert_eq!(config.bots.play(), 2);
        assert_eq!(config.bots.fewest(), 2);
        assert!(start_with(&mut config, 5).is_err());
        assert_eq!(config.bots.play(), 2);
    }

    #[test]
    fn the_background_program_gets_the_same_paths_and_number() {
        let config = Path::new("settings/config.toml");
        let args = start_args(config, Some(Path::new("my behavior")), Some(3));
        let expected = ["--config", "settings/config.toml", "--behavior", "my behavior", "start", "3"];
        assert_eq!(args, expected.map(OsString::from));
        assert_eq!(start_args(config, None, None), ["--config", "settings/config.toml", "start"].map(OsString::from));
    }
}
