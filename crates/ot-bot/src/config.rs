//! `config.toml`, the one settings file: where the server is, how many bots
//! play and who they are. Their accounts and passwords are in a file of their
//! own, so that the settings can be shown to anybody. Both stay out of git.
//! (A bots file with everything about the bots, passwords too, still works.)

use crate::brain::hours::Night;
use crate::brain::temperament::RealPlayers;
use anyhow::{bail, Context, Result};
use ot_data::Sex;
use serde::Deserialize;
use std::collections::BTreeMap;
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
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub life_around_players: LifeAroundPlayers,
    /// Who the bots are. Their accounts are in the accounts file. Empty where a
    /// bots file has it all.
    #[serde(default, rename = "bot")]
    pub list: Vec<BotEntry>,
    /// Where this was read from: the list is read again when the number of
    /// bots changes.
    #[serde(skip)]
    pub source: PathBuf,
}

/// Where people play, a bot near their level that is resting there comes back a little
/// sooner (see `visitors.rs`). A known limit: it appears where it logged out, and that may
/// be in sight of the very player it comes for, as the page does not say where they stand.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LifeAroundPlayers {
    pub enabled: bool,
    /// The server's page on this machine that says who is online.
    pub players_page: String,
    /// So many bots may be in the game for this at once, beside the number that plays
    /// anyway. `bots.max_online` holds for all of them together.
    pub places: usize,
}

impl Default for LifeAroundPlayers {
    fn default() -> Self {
        Self { enabled: false, players_page: String::new(), places: 5 }
    }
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

/// When the machine or the server gets slow, fewer bots play: the people who
/// play come first. See `pressure.rs`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// Fewer bots when more than this many programs per processor want to run.
    pub max_load_per_processor: f64,
    /// Fewer bots when less memory than this is free.
    pub min_free_memory_mb: u64,
    /// An address on this machine that answers with JSON on how the server is;
    /// empty for none.
    pub server_health: String,
    /// The number in that answer that says for how many thousandths of a second
    /// the game stood still, and the most it may be.
    pub server_pause_field: String,
    pub max_server_pause_ms: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_load_per_processor: 4.0,
            min_free_memory_mb: 500,
            server_health: String::new(),
            server_pause_field: "longest_pause_ms".into(),
            max_server_pause_ms: 300.0,
        }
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
    /// How many play at each start unless given a number. Without this setting,
    /// ten, or as many as `max_online` allows.
    pub play: Option<usize>,
    /// Never more than this many bots online.
    pub max_online: usize,
    /// "off", "defend" or "full": what bots may do to real players. Without it
    /// the behavior files say.
    pub on_real_players: Option<String>,
    /// Players no bot may pick a fight with.
    pub never_hunted: Vec<String>,
    /// Whether the thieves among the bots may take from what real players killed.
    pub steal_from_real_players: bool,
    /// The hours under `plays` are this many hours ahead of UTC.
    pub hours_ahead_of_utc: f64,
    /// Told to stop, the bots have this many minutes to finish and go somewhere
    /// safe; then they log out where they are.
    pub stop_minutes: f64,
    /// Seconds between two logins: bots arrive one at a time.
    pub login_interval_seconds: f64,
    /// Names, accounts and passwords of the bots, all in one file; read when no
    /// bots are listed in the settings file itself.
    pub file: PathBuf,
    /// The accounts and passwords of the bots listed in the settings file.
    pub accounts: PathBuf,
}

impl Default for Bots {
    fn default() -> Self {
        Self {
            play: None,
            max_online: 20,
            on_real_players: None,
            never_hunted: Vec::new(),
            steal_from_real_players: false,
            hours_ahead_of_utc: 0.0,
            stop_minutes: 3.0,
            login_interval_seconds: 12.0,
            file: "bots.toml".into(),
            accounts: "accounts.toml".into(),
        }
    }
}

/// The longest a stop may wait for everybody to finish: the service that runs the
/// program waits a little longer than that (deploy/otbots.service).
pub const MOST_STOP_MINUTES: f64 = 5.0;
/// How many bots play when nothing is said about it.
const USUALLY_PLAY: usize = 10;

impl Bots {
    /// How many play at once by the settings.
    pub fn play(&self) -> usize {
        self.play.unwrap_or(USUALLY_PLAY).min(self.max_online)
    }

    /// What bots may do to real players, if the settings say.
    pub fn real_players(&self) -> Result<Option<RealPlayers>> {
        let Some(wanted) = self.on_real_players.as_deref() else { return Ok(None) };
        match RealPlayers::parse(wanted) {
            Some(switch) => Ok(Some(switch)),
            None => bail!("bots.on_real_players is one of: {}", RealPlayers::NAMES),
        }
    }
}

/// The accounts file: `[account."Name of the bot"]`, with `login` and `password`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccountsFile {
    #[serde(default)]
    account: BTreeMap<String, Account>,
}

impl AccountsFile {
    pub fn of(&self, bot: &str) -> Option<&Account> {
        self.account.iter().find(|(name, _)| name.eq_ignore_ascii_case(bot)).map(|(_, own)| own)
    }

    pub fn has_login(&self, login: &str) -> bool {
        self.account.values().any(|own| own.login.eq_ignore_ascii_case(login))
    }

    pub fn is_valid(text: &str) -> bool {
        toml::from_str::<Self>(text).is_ok()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Account {
    login: String,
    password: String,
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
    #[serde(default)]
    pub account: String,
    #[serde(default)]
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
    /// The hours it plays, such as "15:00-01:30"; it sleeps the rest of the day.
    /// Without it, its hours are drawn, and it stays up when nobody can take its place.
    #[serde(default)]
    pub plays: Option<String>,
    /// The level its character begins with, for the list a new server's
    /// characters are made from; the program itself does not use it.
    #[serde(default)]
    pub level: Option<u32>,
    #[serde(default)]
    pub personality: Personality,
}

impl BotEntry {
    /// The name its character is drawn from: the one it began with.
    pub fn born(&self) -> &str {
        self.was.as_deref().unwrap_or(&self.name)
    }

    /// Its night, if its hours are written down.
    pub fn night(&self, hours_ahead_of_utc: f64) -> Result<Option<Night>> {
        let Some(plays) = self.plays.as_deref() else { return Ok(None) };
        match Night::outside(plays, hours_ahead_of_utc) {
            Some(night) => Ok(Some(night)),
            None => bail!("`plays` of \"{}\" is two times of the day, such as \"15:00-01:30\"", self.name),
        }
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
        // The parser's own message shows the line, and somebody may have written a
        // password there by mistake.
        let mut config: Config = toml::from_str(&text).map_err(|e| {
            let telling = ["unknown field", "missing field", "duplicate key"];
            let what =
                if telling.iter().any(|start| e.message().starts_with(start)) { e.message() } else { "look there" };
            anyhow::anyhow!("{} is not valid near line {}: {what}", path.display(), line_of(&text, &e))
        })?;
        let base = path.parent().unwrap_or(Path::new("."));
        config.source = path.to_path_buf();
        for p in [
            &mut config.server.data_dir,
            &mut config.bots.file,
            &mut config.bots.accounts,
            &mut config.paths.behavior,
            &mut config.paths.runtime,
        ] {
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
        if let Some(play) = self.bots.play.filter(|play| *play > self.bots.max_online) {
            bail!("bots.play is {play}, more than bots.max_online allows ({})", self.bots.max_online);
        }
        self.bots.real_players()?;
        if self.bots.never_hunted.iter().any(|name| name.trim().is_empty()) {
            bail!("bots.never_hunted needs non-empty names");
        }
        if !(-12.0..=14.0).contains(&self.bots.hours_ahead_of_utc) {
            bail!("bots.hours_ahead_of_utc must be between -12 and 14");
        }
        if !(0.0..=MOST_STOP_MINUTES).contains(&self.bots.stop_minutes) {
            bail!("bots.stop_minutes must be between 0 and {MOST_STOP_MINUTES}");
        }
        if !(self.limits.max_load_per_processor > 0.0 && self.limits.max_server_pause_ms > 0.0) {
            bail!("limits: the most there may be of something must be more than 0");
        }
        if !self.limits.server_health.is_empty() && crate::pressure::address(&self.limits.server_health).is_none() {
            bail!(
                "limits.server_health must be an http address on this machine, such as http://127.0.0.1:7180/v1/health"
            );
        }
        let around = &self.life_around_players;
        if around.enabled && crate::pressure::address(&around.players_page).is_none() {
            bail!("life_around_players.players_page must be an http address on this machine");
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

    /// The bots of the settings file, each with its account, or those of the
    /// bots file. Read from the disk each time: somebody may have added one.
    pub fn load_bots(&self) -> Result<Vec<BotEntry>> {
        let listed = !self.list.is_empty();
        let bots = if listed { self.listed()? } else { self.of_the_bots_file()? };
        let path = if listed { &self.source } else { &self.bots.file };
        self.check_bots(&bots, path)?;
        Ok(bots.into_iter().filter(|b| b.enabled).collect())
    }

    /// The file that lists the bots.
    pub fn where_the_bots_are(&self) -> &Path {
        if self.list.is_empty() {
            &self.bots.file
        } else {
            &self.source
        }
    }

    /// Who the bots are, by the settings file as it is on the disk now, without
    /// their accounts.
    pub fn who(&self) -> Result<Vec<BotEntry>> {
        if self.source.as_os_str().is_empty() {
            return Ok(self.list.clone());
        }
        Ok(Config::load(&self.source)?.list)
    }

    /// The accounts file as it stands on the disk, and what is in it; nothing if there is none.
    pub(crate) fn accounts_there(&self) -> Result<Option<(String, AccountsFile)>> {
        let path = &self.bots.accounts;
        let text = match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => {
                read.with_context(|| format!("cannot read {}, the file with the bots' accounts", path.display()))?
            }
        };
        // As below: only the place of a mistake, never the words around it.
        let accounts: AccountsFile = toml::from_str(&text).map_err(|e| {
            anyhow::anyhow!(
                "{} is not valid near line {}: each [account.\"Name\"] takes login and password, both in quotes",
                path.display(),
                line_of(&text, &e)
            )
        })?;
        Ok(Some((text, accounts)))
    }

    fn listed(&self) -> Result<Vec<BotEntry>> {
        let mut bots = self.who()?;
        let path = &self.bots.accounts;
        let Some((_, accounts)) = self.accounts_there()? else {
            bail!("cannot read {}, the file with the bots' accounts: there is none", path.display())
        };
        for bot in &mut bots {
            if !bot.account.is_empty() || !bot.password.is_empty() {
                bail!(
                    "{}: \"{}\" has an account or a password there; those belong in {}",
                    self.source.display(),
                    bot.name,
                    path.display()
                );
            }
            match accounts.of(&bot.name) {
                Some(own) => (bot.account, bot.password) = (own.login.clone(), own.password.clone()),
                None if bot.enabled => bail!("{} has no account for \"{}\"", path.display(), bot.name),
                None => {}
            }
        }
        Ok(bots)
    }

    fn of_the_bots_file(&self) -> Result<Vec<BotEntry>> {
        let path = &self.bots.file;
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        // The file holds passwords, and a parser's message can quote the value it
        // tripped over. So only the place of the mistake is reported.
        let file: BotsFile = toml::from_str(&text).map_err(|e| {
            let line = line_of(&text, &e);
            anyhow::anyhow!(
                "{} is not valid near line {line}: each [[bot]] takes name, account, password and gender (\"female\" or \"male\"), all in quotes, and optionally was, enabled, vocation, temperament, home, plays and [bot.personality]",
                path.display()
            )
        })?;
        Ok(file.bots)
    }

    fn check_bots(&self, bots: &[BotEntry], path: &Path) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for bot in bots {
            if bot.name.trim().is_empty() || (bot.enabled && bot.account.is_empty()) {
                bail!("{}: every bot needs a name and an account", path.display());
            }
            if !seen.insert(bot.name.to_lowercase()) {
                bail!("{}: the bot \"{}\" is listed twice", path.display(), bot.name);
            }
            let p = bot.personality;
            if [p.brave, p.greedy, p.social, p.lazy, p.patient].iter().any(|v| !(0.0..=1.0).contains(v)) {
                bail!("{}: personality values of \"{}\" must be between 0 and 1", path.display(), bot.name);
            }
            bot.night(self.bots.hours_ahead_of_utc).with_context(|| path.display().to_string())?;
        }
        for bot in bots {
            let Some(was) = bot.was.as_deref() else { continue };
            // Two bots must not end up with one memory. `was` with other capitals
            // is still the bot itself.
            let taken = !was.eq_ignore_ascii_case(&bot.name) && !seen.insert(was.to_lowercase());
            if was.trim().is_empty() || taken {
                bail!("{}: `was` of \"{}\" must be a name no other bot has or had", path.display(), bot.name);
            }
        }
        Ok(())
    }
}

/// The line a parser's error is about.
fn line_of(text: &str, error: &toml::de::Error) -> usize {
    error.span().map_or(0, |span| text[..span.start.min(text.len())].matches('\n').count() + 1)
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
        assert_eq!((config.bots.play(), config.bots.max_online), (10, 20));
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
            limits: Limits::default(),
            life_around_players: LifeAroundPlayers::default(),
            list: Vec::new(),
            source: PathBuf::new(),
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

    #[test]
    fn the_settings_say_who_and_the_accounts_file_how_they_log_in() {
        let dir = std::env::temp_dir().join(format!("otbot-settings-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = |text: &str| {
            std::fs::write(dir.join("config.toml"), text).unwrap();
            Config::load(&dir.join("config.toml"))
        };
        let accounts = |text: &str| std::fs::write(dir.join("accounts.toml"), text).unwrap();
        let two = "[bots]\nplay = 1\nhours_ahead_of_utc = 1\non_real_players = \"defend\"\n\
                   [[bot]]\nname = \"Ana\"\ngender = \"female\"\nplays = \"15:00-01:30\"\n\
                   [[bot]]\nname = \"Bo\"\ngender = \"male\"\nlevel = 20\n";
        let config = settings(two).unwrap();
        assert_eq!((config.bots.play(), config.bots.real_players().unwrap()), (1, Some(RealPlayers::Defend)));
        assert!(!config.bots.steal_from_real_players, "nobody has said so");
        assert!(config.load_bots().unwrap_err().to_string().contains("accounts.toml"));
        accounts("[account.\"Ana\"]\nlogin = \"a1\"\npassword = \"hunter2\"\n");
        let error = config.load_bots().unwrap_err().to_string();
        assert!(error.contains("no account for \"Bo\""), "{error}");
        accounts("[account.\"Ana\"]\nlogin = \"a1\"\npassword = \"hunter2\"\n[account.bo]\nlogin = \"b1\"\npassword = \"x\"\n");
        let bots = config.load_bots().unwrap();
        assert_eq!((bots[0].account.as_str(), bots[1].account.as_str()), ("a1", "b1"));
        assert!(bots[0].night(1.0).unwrap().is_some() && bots[1].night(1.0).unwrap().is_none());
        // A bot added while the program runs is found the next time it looks.
        std::fs::write(dir.join("config.toml"), format!("{two}[[bot]]\nname = \"Cy\"\ngender = \"male\"\n")).unwrap();
        assert!(config.load_bots().unwrap_err().to_string().contains("\"Cy\""));
        // No secret in the settings, and none in a message.
        let leaky = settings("[[bot]]\nname = \"Ana\"\ngender = \"female\"\npassword = \"topsecret\"\n").unwrap();
        let error = leaky.load_bots().unwrap_err().to_string();
        assert!(error.contains("belong in") && !error.contains("topsecret"), "{error}");
        accounts("[account.\"Ana\"]\nlogin = \"a1\"\npassword = topsecret\n");
        assert!(!format!("{:#}", config.load_bots().unwrap_err()).contains("topsecret"));
        // Nor when it is not even a word in quotes.
        let error = settings("[[bot]]\nname = \"Ana\"\ngender = \"female\"\npassword = 12345678\n").unwrap_err();
        assert!(!format!("{error:#}").contains("12345678") && error.to_string().contains("line 4"), "{error:#}");
        assert!(settings("[server]\nhots = 1\n").unwrap_err().to_string().contains("hots"));
        // Numbers and words that cannot be.
        assert!(settings("[bots]\nplay = 21\n").is_err());
        assert!(settings("[bots]\nnever_hunted = [\"  \"]\n").is_err());
        assert!(settings("[bots]\nnever_hunted = [1]\n").is_err());
        assert!(settings("[bots]\non_real_players = \"sometimes\"\n").is_err());
        assert!(settings("[limits]\nserver_health = \"http://203.0.113.7/health\"\n").is_err());
        let around = |lines: &str| settings(&format!("[life_around_players]\n{lines}"));
        assert!(!settings("").unwrap().life_around_players.enabled, "nobody has asked for it");
        assert!(around("enabled = true\n").is_err(), "it must know where to look");
        assert!(around("enabled = true\nplayers_page = \"http://203.0.113.7/players\"\n").is_err());
        assert!(around("enabled = true\nplayers_page = \"http://127.0.0.1:7180/v1/players?online=1\"\n").is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_example_is_twenty_bots_that_defend_themselves_and_holds_no_secret() {
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config.example.toml");
        let config = Config::load(&example).unwrap();
        assert_eq!((config.bots.play(), config.bots.max_online, config.list.len()), (10, 20, 20));
        assert_eq!(config.bots.real_players().unwrap(), Some(RealPlayers::Defend));
        assert!(!config.bots.steal_from_real_players);
        assert!(config.is_local_host() && config.api.enabled);
        assert!(!config.life_around_players.enabled, "as shipped nobody is called into the game");
        let cities = crate::profile::Profile::named(&config.server.profile).unwrap().rules().cities;
        for bot in &config.list {
            assert!(bot.account.is_empty() && bot.password.is_empty());
            assert!(cities.contains(&bot.home.as_deref().unwrap()), "{} lives nowhere", bot.name);
            bot.night(0.0).unwrap();
        }
        assert_eq!(crate::accounts::list(&config).unwrap().lines().count(), 20);
    }
}
