#![allow(dead_code)] // each test file uses a different part
//! Shared by the integration tests: a temporary folder set up like a real install,
//! pointing at the simulated server.

use ot_bot::config::Config;
use ot_sim::{Account, Sim, SimConfig};
use std::path::{Path, PathBuf};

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
        std::fs::create_dir_all(dir.join("data/items")).unwrap();
        std::fs::write(dir.join("data/items/items.otb"), ot_data::items::write_otb(&ot_sim::item_types())).unwrap();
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
                    "[[bot]]\nname = \"{}\"\naccount = \"{}\"\npassword = \"{}\"\n",
                    a.character, a.account, a.password
                )
            })
            .collect();
        std::fs::write(dir.join("bots.toml"), bots).unwrap();
        Install { dir }
    }

    pub fn config(&self) -> Config {
        Config::load(&self.dir.join("config.toml")).unwrap()
    }
}

pub async fn sim_with(accounts: &[Account], logout_refusals: u32) -> Sim {
    Sim::start(SimConfig { accounts: accounts.to_vec(), logout_refusals, ..SimConfig::default() }).await
}
