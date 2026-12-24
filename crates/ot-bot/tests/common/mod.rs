#![allow(dead_code)] // each test file uses a different part
//! Shared by the integration tests: a temporary folder set up like a real install,
//! pointing at the simulated server.

use ot_bot::config::Config;
use ot_bot::manager;
use ot_game::Position;
use ot_sim::{Account, Sim, SimConfig, SimEvent};
use std::path::{Path, PathBuf};
use tokio::sync::oneshot;

pub struct Install {
    pub dir: PathBuf,
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The repository's own behavior files: the tests run what ships.
pub fn shipped_behavior() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior")
}

impl Install {
    /// Writes a server data folder, `config.toml` and `bots.toml` for `accounts`.
    pub fn new(test: &str, sim: &Sim, accounts: &[Account], extra_config: &str) -> Install {
        let dir = std::env::temp_dir().join(format!("otbot-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        ot_sim::write_data_dir(&dir.join("data")).unwrap();
        std::fs::write(dir.join("data/anti_advertising.lua"), "x.blockedWords = { \"com\", \"www\" }\n").unwrap();
        let config = format!(
            "[server]\ngame_port = {}\ndata_dir = \"data\"\nrsa_modulus = \"{}\"\n[bots]\nlogin_interval_seconds = 1\n{extra_config}\n[paths]\nbehavior = \"{}\"\n",
            sim.port(),
            Sim::rsa_modulus(),
            shipped_behavior().display()
        );
        std::fs::write(dir.join("config.toml"), config).unwrap();
        let bots: String = accounts
            .iter()
            .map(|a| {
                format!(
                    "[[bot]]\nname = \"{}\"\naccount = \"{}\"\npassword = \"{}\"\ngender = \"male\"\nvocation = \"knight\"\n",
                    a.character, a.account, a.password
                )
            })
            .collect();
        std::fs::write(dir.join("bots.toml"), bots).unwrap();
        Install { dir }
    }

    /// Replaces the shipped behavior files with `text`, for tests that need things
    /// to happen in seconds instead of minutes.
    pub fn use_behavior(&self, text: &str) {
        let folder = self.dir.join("behavior");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("test.toml"), text).unwrap();
        let path = self.dir.join("config.toml");
        let config = std::fs::read_to_string(&path).unwrap();
        let shipped = format!("behavior = \"{}\"", shipped_behavior().display());
        assert!(config.contains(&shipped));
        std::fs::write(path, config.replace(&shipped, "behavior = \"behavior\"")).unwrap();
    }

    pub fn config(&self) -> Config {
        Config::load(&self.dir.join("config.toml")).unwrap()
    }
}

/// A town where everybody walks about four times as fast as on a real server, for
/// tests that need a lot of walking.
pub async fn sim_in_a_hurry(accounts: &[Account]) -> Sim {
    let step_time = std::time::Duration::from_millis(160);
    Sim::start(SimConfig { accounts: accounts.to_vec(), step_time, ..SimConfig::default() }).await
}

pub async fn sim_with(accounts: &[Account], logout_refusals: u32) -> Sim {
    Sim::start(SimConfig { accounts: accounts.to_vec(), logout_refusals, ..SimConfig::default() }).await
}

pub fn account(n: u32, x: u16, y: u16) -> Account {
    Account::new(&format!("acc{n}"), &format!("secret{n}"), &format!("Bot {n}"), Position::new(x, y, ot_sim::FLOOR))
}

pub fn said_by_the_bot(event: &SimEvent) -> bool {
    matches!(event, SimEvent::Said { who, .. } if who.starts_with("Bot"))
}

pub fn count(events: &[SimEvent], f: impl Fn(&SimEvent) -> bool) -> usize {
    events.iter().filter(|e| f(e)).count()
}

/// Runs the manager on a local task set until `body` is done, then stops it through
/// `stop` and returns the manager's result.
pub async fn with_manager<F: std::future::Future<Output = ()>>(install: &Install, body: F) -> anyhow::Result<()> {
    let local = tokio::task::LocalSet::new();
    let config = install.config();
    local
        .run_until(async move {
            let (stop_tx, stop_rx) = oneshot::channel::<()>();
            let running = tokio::task::spawn_local(manager::run(config, async {
                let _ = stop_rx.await;
            }));
            body.await;
            let _ = stop_tx.send(());
            running.await.unwrap()
        })
        .await
}
