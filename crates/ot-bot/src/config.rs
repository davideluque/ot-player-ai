//! `config.toml` (where the server is) and `bots.toml` (who the bots are).
//! Both stay out of git.

use anyhow::{bail, Context, Result};
use ot_data::Sex;
use serde::Deserialize;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub server: Server,
    #[serde(default)]
    pub bots: Bots,
    #[serde(default)]
    pub paths: Paths,
    #[serde(default)]
    pub api: Api,
    #[serde(default)]
    pub learning: Learning,
}

/// Recordings of how the bots play, for `otbot learn`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Learning {
    pub record: bool,
    /// A file that is this large, in megabytes, is closed and the next one begun.
    pub file_mb: usize,
    /// So many files are kept, those of all bots together; the oldest go first.
    pub keep_files: usize,
}

impl Default for Learning {
    fn default() -> Self {
        Self { record: false, file_mb: 5, keep_files: 40 }
    }
}

/// The read-only HTTP API for a dashboard on this machine.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Api {
    pub enabled: bool,
    /// Always on 127.0.0.1: there is no setting for another address.
    pub port: u16,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Server {
    /// Which game the bots play: the version of the wire the server speaks and
    /// the reader of its data files. See `profile.rs` for the ones there are.
    pub profile: String,
    /// The only address bots ever connect to.
    pub host: String,
    /// What the bots call this world. They remember its people under this name:
    /// keep it when the server moves to another address, and choose a new one
    /// when the world starts afresh. Empty for the address.
    pub world: String,
    pub game_port: u16,
    pub login_port: u16,
    /// The server's `data` folder, read only: items, map, monsters, NPCs.
    pub data_dir: PathBuf,
    /// The map file, absolute or inside `data_dir`. Empty for the only `.otbm` file
    /// in the data folder's `world` folder.
    pub map_file: PathBuf,
    /// Hex modulus of the server's RSA key; empty for the stock Open Tibia key.
    pub rsa_modulus: String,
    /// Must be true to use a host that is not this machine: bots are only for servers
    /// whose owner wants them.
    pub i_have_the_owners_permission: bool,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            world: String::new(),
            game_port: 7172,
            login_port: 7171,
            data_dir: PathBuf::new(),
            map_file: PathBuf::new(),
            rsa_modulus: String::new(),
            profile: crate::profile::DEFAULT.to_string(),
            i_have_the_owners_permission: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Bots {
    /// Never more than this many bots online.
    pub max_online: usize,
    /// Seconds between two logins: bots arrive one at a time.
    pub login_interval_seconds: f64,
    pub file: PathBuf,
}

impl Default for Bots {
    fn default() -> Self {
        Self { max_online: 5, login_interval_seconds: 12.0, file: "bots.toml".into() }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Paths {
    /// Behavior data files (goals, plans, needs).
    pub behavior: PathBuf,
    /// Runtime state: control socket, pid file, log, generated knowledge.
    pub runtime: PathBuf,
}

impl Default for Paths {
    fn default() -> Self {
        Self { behavior: "behavior".into(), runtime: "var".into() }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotsFile {
    #[serde(default, rename = "bot")]
    pub bots: Vec<BotEntry>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotEntry {
    /// The character's name.
    pub name: String,
    /// The name it had before, for a character that was renamed on the server:
    /// it stays who it was, with its memories, its friends and its looks.
    #[serde(default)]
    pub was: Option<String>,
    pub account: String,
    pub password: String,
    /// "female" or "male": who the bot is, and so which outfits it wears.
    #[serde(deserialize_with = "gender")]
    pub gender: Sex,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub vocation: String,
    /// One of the temperaments of the behavior files, for a bot that is to
    /// have that one whatever its name would draw.
    #[serde(default)]
    pub temperament: Option<String>,
    /// The city it lives in, one of those under [home.cities]; without it, one
    /// is drawn from its name.
    #[serde(default)]
    pub home: Option<String>,
    #[serde(default)]
    pub personality: Personality,
}

impl BotEntry {
    /// The name its character is drawn from: the one it began with.
    pub fn born(&self) -> &str {
        self.was.as_deref().unwrap_or(&self.name)
    }
}

// Hand-written so a password can never end up in a log line.
impl std::fmt::Debug for BotEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BotEntry").field("name", &self.name).field("enabled", &self.enabled).finish_non_exhaustive()
    }
}

fn gender<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Sex, D::Error> {
    let name = String::deserialize(from)?;
    Sex::parse(&name).ok_or_else(|| serde::de::Error::custom("gender is \"female\" or \"male\""))
}

fn yes() -> bool {
    true
}

/// Each from 0 to 1. They shift goal scores and delays; they never decide alone.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Personality {
    pub brave: f64,
    pub greedy: f64,
    pub social: f64,
    pub lazy: f64,
    pub patient: f64,
}

impl Default for Personality {
    fn default() -> Self {
        Self { brave: 0.5, greedy: 0.5, social: 0.5, lazy: 0.5, patient: 0.5 }
    }
}

impl Config {
    /// Reads `path`; relative paths inside it are relative to its folder.
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        let mut config: Config = toml::from_str(&text).with_context(|| format!("{} is not valid", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        for p in
            [&mut config.server.data_dir, &mut config.bots.file, &mut config.paths.behavior, &mut config.paths.runtime]
        {
            if !p.as_os_str().is_empty() && p.is_relative() {
                *p = base.join(&*p);
            }
        }
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<()> {
        if !self.is_local_host() && !self.server.i_have_the_owners_permission {
            bail!(
                "server.host is \"{}\", which is not this machine. Bots are only for servers whose owner wants them: \
                 set server.i_have_the_owners_permission = true if that is the case.",
                self.server.host
            );
        }
        if self.bots.max_online == 0 {
            bail!("bots.max_online is 0: no bot could log in");
        }
        if !(1.0..=86400.0).contains(&self.bots.login_interval_seconds) {
            bail!("bots.login_interval_seconds must be between 1 and 86400: bots log in slowly, one at a time");
        }
        if !(1..=1000).contains(&self.learning.file_mb) || !(1..=10_000).contains(&self.learning.keep_files) {
            bail!("learning.file_mb must be between 1 and 1000, and learning.keep_files between 1 and 10000");
        }
        Ok(())
    }

    pub fn is_local_host(&self) -> bool {
        let host = self.server.host.as_str();
        host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }

    pub fn game_address(&self) -> String {
        // "localhost" is passed on as the loopback address itself, so that no name
        // lookup can ever point it somewhere else.
        let host = if self.server.host == "localhost" { "127.0.0.1" } else { self.server.host.as_str() };
        format!("{host}:{}", self.server.game_port)
    }

    /// The name the bots know this world by.
    pub fn world(&self) -> String {
        let name = self.server.world.trim();
        if name.is_empty() {
            self.game_address()
        } else {
            name.to_string()
        }
    }

    pub fn load_bots(&self) -> Result<Vec<BotEntry>> {
        let path = &self.bots.file;
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        // The file holds passwords, and a parser's message can quote the value it
        // tripped over. So only the place of the mistake is reported.
        let file: BotsFile = toml::from_str(&text).map_err(|e| {
            let line = e.span().map_or(0, |span| text[..span.start.min(text.len())].matches('\n').count() + 1);
            anyhow::anyhow!(
                "{} is not valid near line {line}: each [[bot]] takes name, account, password and gender (\"female\" or \"male\"), all in quotes, and optionally was, enabled, vocation, temperament and [bot.personality]",
                path.display()
            )
        })?;
        let mut seen = std::collections::HashSet::new();
        for bot in &file.bots {
            if bot.name.trim().is_empty() || bot.account.is_empty() {
                bail!("{}: every bot needs a name and an account", path.display());
            }
            if !seen.insert(bot.name.to_lowercase()) {
                bail!("{}: the bot \"{}\" is listed twice", path.display(), bot.name);
            }
            let p = bot.personality;
            if [p.brave, p.greedy, p.social, p.lazy, p.patient].iter().any(|v| !(0.0..=1.0).contains(v)) {
                bail!("{}: personality values of \"{}\" must be between 0 and 1", path.display(), bot.name);
            }
        }
        for bot in &file.bots {
            let Some(was) = bot.was.as_deref() else { continue };
            // Two bots must not end up with one memory. `was` with other capitals
            // is still the bot itself.
            let taken = !was.eq_ignore_ascii_case(&bot.name) && !seen.insert(was.to_lowercase());
            if was.trim().is_empty() || taken {
                bail!("{}: `was` of \"{}\" must be a name no other bot has or had", path.display(), bot.name);
            }
        }
        Ok(file.bots.into_iter().filter(|b| b.enabled).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Config> {
        let config: Config = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    #[test]
    fn defaults_are_local_and_small() {
        let config = parse("").unwrap();
        assert_eq!(config.server.host, "127.0.0.1");
        assert_eq!(config.bots.max_online, 5);
        assert!(config.is_local_host() && !config.learning.record);
        assert_eq!(config.game_address(), "127.0.0.1:7172");
    }

    #[test]
    fn a_remote_host_needs_the_owner_flag() {
        let err = parse("[server]\nhost = \"203.0.113.7\"").unwrap_err().to_string();
        assert!(err.contains("owner"), "{err}");
        assert!(parse("[server]\nhost = \"203.0.113.7\"\ni_have_the_owners_permission = true").is_ok());
        assert!(parse("[server]\nhost = \"localhost\"").is_ok());
        assert!(parse("[server]\nhost = \"::1\"").is_ok());
        assert!(parse("[server]\nhost = \"example.org\"").is_err());
    }

    #[test]
    fn unknown_keys_and_bad_values_are_rejected() {
        assert!(parse("[server]\nhots = \"127.0.0.1\"").is_err());
        assert!(parse("[bots]\nmax_online = 0").is_err());
        assert!(parse("[bots]\nlogin_interval_seconds = 0.1").is_err());
        assert!(parse("[bots]\nlogin_interval_seconds = nan").is_err());
        assert!(parse("[bots]\nlogin_interval_seconds = inf").is_err());
        assert!(parse("[learning]\nfile_mb = 0").is_err() && parse("[learning]\nkeep_files = 0").is_err());
        assert_eq!(parse("[server]\nhost = \"localhost\"\ngame_port = 7").unwrap().game_address(), "127.0.0.1:7");
    }

    #[test]
    fn bots_file_is_checked_and_passwords_stay_out_of_debug_output() {
        let dir = std::env::temp_dir().join(format!("otbot-config-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |text: &str| std::fs::write(dir.join("bots.toml"), text).unwrap();
        let config = Config {
            server: Server::default(),
            bots: Bots { file: dir.join("bots.toml"), ..Bots::default() },
            paths: Paths::default(),
            api: Api::default(),
            learning: Learning::default(),
        };

        write("[[bot]]\nname = \"Ana\"\naccount = \"a1\"\npassword = \"hunter2\"\ngender = \"female\"\n[bot.personality]\nbrave = 0.9\n\n[[bot]]\nname = \"Off\"\naccount = \"a2\"\npassword = \"x\"\ngender = \"female\"\nenabled = false\n");
        let bots = config.load_bots().unwrap();
        assert_eq!(bots.len(), 1);
        assert_eq!(bots[0].personality.brave, 0.9);
        assert_eq!(bots[0].personality.social, 0.5);
        assert!(!format!("{:?}", bots[0]).contains("hunter2"));

        write("[[bot]]\nname = \"Ana\"\naccount = \"a\"\npassword = \"p\"\ngender = \"female\"\n[[bot]]\nname = \"ana\"\naccount = \"b\"\npassword = \"p\"\ngender = \"female\"\n");
        assert!(config.load_bots().unwrap_err().to_string().contains("twice"));
        let two = |was: &str| {
            write(&format!(
                "[[bot]]\nname = \"Ana\"\nwas = \"{was}\"\naccount = \"a\"\npassword = \"p\"\ngender = \"female\"\n\
                 [[bot]]\nname = \"Bo\"\naccount = \"b\"\npassword = \"p\"\ngender = \"male\"\n"
            ));
            config.load_bots()
        };
        let bots = two("Bot One").unwrap();
        assert_eq!((bots[0].born(), bots[1].born()), ("Bot One", "Bo"));
        assert!(two("bo").is_err() && two(" ").is_err());
        write("[[bot]]\nname = \"Ana\"\naccount = \"a\"\npassword = \"p\"\ngender = \"female\"\n[bot.personality]\nlazy = 3\n");
        assert!(config.load_bots().is_err());
        write("[[bot]]\nname = \"Ana\"\naccount = \"a\"\npassword = \"topsecret\"\ngender = \"female\"\noops = 1\n");
        assert!(!config.load_bots().unwrap_err().to_string().contains("topsecret"));
        // A password without quotes is a number to the parser, which would quote it back.
        write("[[bot]]\nname = \"Ana\"\naccount = \"a\"\npassword = 31337666\ngender = \"female\"\n");
        let message = config.load_bots().unwrap_err().to_string();
        assert!(!message.contains("31337666") && message.contains("line 4"), "{message}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
