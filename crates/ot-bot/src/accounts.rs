//! Accounts for the bots on a new server. The program cannot make them: that is
//! the server's business. It writes the list of the characters it needs, and
//! takes what the server's own tool made of it, passwords included, into the
//! private accounts file.

use crate::config::{AccountsFile, BotEntry, Config};
use crate::profile::Profile;
use anyhow::{bail, Context, Result};
use ot_data::Sex;
use ot_game::rules::NO_VOCATION;
use serde::Deserialize;
use std::io::Write;
use std::path::Path;

/// The level a character begins with when its bot does not say.
const FIRST_LEVEL: u32 = 8;
/// An account's name is at most this long.
const LONGEST_LOGIN: usize = 20;

/// One line for each bot without an account: account, character, sex, vocation, town
/// and level, with tabs between them. No password is in it.
pub fn list(config: &Config) -> Result<String> {
    let mut bots = config.who()?;
    if bots.is_empty() {
        bail!("no bots are listed in the settings file ([[bot]])");
    }
    if let Some((_, there)) = config.accounts_there()? {
        bots.retain(|bot| there.of(&bot.name).is_none());
        if bots.is_empty() {
            bail!("every bot of the settings file has its account");
        }
        if let Some(bot) = bots.iter().find(|bot| there.has_login(&login(bot))) {
            bail!(
                "\"{}\" would get the account \"{}\", which another bot has: choose another name",
                bot.name,
                login(bot)
            );
        }
    }
    let beginners = Profile::named(&config.server.profile)?.rules().beginners;
    let mut logins = std::collections::HashSet::new();
    let mut text = String::new();
    for bot in &bots {
        let login = login(bot);
        if !logins.insert(login.clone()) {
            bail!("two bots would get the account \"{login}\": their names are too much alike");
        }
        let (vocation, home, level) = match (bot.level, beginners) {
            (Some(level), Some(start)) if level < u32::from(start.level) => (NO_VOCATION, start.town, 1),
            _ => {
                let Some(home) = bot.home.as_deref() else {
                    bail!("\"{}\" needs a `home`, the town its character begins in", bot.name)
                };
                if bot.vocation.is_empty() {
                    bail!("\"{}\" needs a `vocation`", bot.name);
                }
                (bot.vocation.as_str(), home, bot.level.unwrap_or(FIRST_LEVEL))
            }
        };
        let sex = if bot.gender == Sex::Female { "female" } else { "male" };
        text.push_str(&format!("{login}\t{}\t{sex}\t{vocation}\t{home}\t{level}\n", bot.name));
    }
    Ok(text)
}

/// The account of a bot: its name in small letters, without the spaces.
fn login(bot: &BotEntry) -> String {
    let letters = bot.name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase());
    letters.take(LONGEST_LOGIN).collect()
}

/// What the server's tool wrote for one character.
#[derive(Deserialize)]
struct Made {
    account: String,
    password: String,
    character: String,
}

/// Puts what the server's tool made into the accounts file. What is in there already
/// stays word for word: an account it holds is never replaced.
pub fn take(config: &Config, made: &Path) -> Result<String> {
    let text = if made == Path::new("-") {
        std::io::read_to_string(std::io::stdin()).context("cannot read standard input")?
    } else {
        std::fs::read_to_string(made).with_context(|| format!("cannot read {}", made.display()))?
    };
    // A parser's own message could quote a password.
    let made_here: Vec<Made> = serde_json::from_str(&text)
        .map_err(|_| anyhow::anyhow!("{} is not a list of account, password and character", made.display()))?;
    let path = &config.bots.accounts;
    let there = config.accounts_there()?;
    if let Some((_, there)) = &there {
        for one in &made_here {
            if there.of(&one.character).is_some() || there.has_login(&one.account) {
                bail!("{} has an account for \"{}\" already; nothing was changed", path.display(), one.character);
            }
        }
    }
    for bot in config.who()? {
        let known = there.as_ref().is_some_and(|(_, there)| there.of(&bot.name).is_some());
        if bot.enabled && !known && !made_here.iter().any(|one| one.character.eq_ignore_ascii_case(&bot.name)) {
            bail!("{} has no account for \"{}\"", made.display(), bot.name);
        }
    }
    let quoted = |text: &str| toml::Value::String(text.to_string()).to_string();
    let mut accounts = match there {
        Some((text, _)) => text.trim_end().to_string() + "\n",
        None => String::from("# The bots' accounts. Private: never in git, never shown to anybody.\n"),
    };
    for one in &made_here {
        accounts.push_str(&format!(
            "\n[account.{}]\nlogin = {}\npassword = {}\n",
            quoted(&one.character),
            quoted(&one.account),
            quoted(&one.password)
        ));
    }
    if !AccountsFile::is_valid(&accounts) {
        bail!("{} names a character twice; nothing was changed", made.display());
    }
    // Beside it first: whatever goes wrong, the old file is whole.
    let mut half = path.clone().into_os_string();
    half.push(".new");
    let half = Path::new(&half);
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(half)
        .with_context(|| format!("cannot make {} (left from an earlier try? delete it)", half.display()))?;
    let written =
        file.write_all(accounts.as_bytes()).and_then(|()| file.sync_all()).and_then(|()| std::fs::rename(half, path));
    if written.is_err() {
        let _ = std::fs::remove_file(half);
    }
    written.with_context(|| format!("cannot write {}", path.display()))?;
    Ok(format!("{} accounts were added to {}; the file they came from can be deleted", made_here.len(), path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn bot(name: &str, more: &str) -> String {
        format!("[[bot]]\nname = \"{name}\"\ngender = \"male\"\n{more}\n")
    }

    #[test]
    fn beginners_start_at_level_one_without_a_vocation() {
        let settings = |text: &str| toml::from_str::<Config>(text).unwrap();
        let mainland = "vocation = \"knight\"\nhome = \"Thais\"";
        let mover = bot("Bo", "level = 1\nvocation = \"knight\"");
        let stayer = bot("Old Brannoc", "level = 1\nhome = \"Rookgaard\"");
        let seven = bot("Seven", &format!("{mainland}\nlevel = 7"));
        let eight = bot("Eight", &format!("{mainland}\nlevel = 8"));
        let config = settings(&format!("[server]\nprofile = \"canary-860\"\n{mover}{stayer}{seven}{eight}"));
        assert_eq!(
            list(&config).unwrap(),
            "bo\tBo\tmale\tnone\tRookgaard\t1\n\
             oldbrannoc\tOld Brannoc\tmale\tnone\tRookgaard\t1\n\
             seven\tSeven\tmale\tnone\tRookgaard\t1\n\
             eight\tEight\tmale\tknight\tThais\t8\n"
        );
        // The default profile has no beginners' town.
        assert_eq!(list(&settings(&seven)).unwrap(), "seven\tSeven\tmale\tknight\tThais\t7\n");
        assert!(list(&settings(&mover)).unwrap_err().to_string().contains("home"));
    }

    #[test]
    fn from_the_settings_to_a_list_and_from_what_was_made_to_the_accounts_file() {
        let dir = std::env::temp_dir().join(format!("otbot-accounts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = |text: String| {
            std::fs::write(dir.join("config.toml"), text).unwrap();
            Config::load(&dir.join("config.toml")).unwrap()
        };
        let whole = "vocation = \"knight\"\nhome = \"Ab'Dendriel\"";
        let config = settings(bot("Old Brannoc", whole) + &bot("Bo", &format!("{whole}\nlevel = 20")));
        assert_eq!(
            list(&config).unwrap(),
            "oldbrannoc\tOld Brannoc\tmale\tknight\tAb'Dendriel\t8\nbo\tBo\tmale\tknight\tAb'Dendriel\t20\n"
        );
        assert!(list(&settings(bot("Bo", "vocation = \"knight\""))).unwrap_err().to_string().contains("home"));
        let twins = settings(bot("Al Bo", whole) + &bot("Alb O", whole));
        assert!(list(&twins).unwrap_err().to_string().contains("too much alike"));

        let config = settings(bot("Old Brannoc", whole) + &bot("Bo", whole));
        let made = dir.join("made.json");
        let one = |character: &str, password: &str| {
            format!("{{\"account\": \"x\", \"password\": {password}, \"character\": \"{character}\"}}")
        };
        std::fs::write(&made, format!("[{}]", one("Bo", "\"p\""))).unwrap();
        assert!(take(&config, &made).unwrap_err().to_string().contains("Old Brannoc"));
        std::fs::write(&made, format!("[{}]", one("Bo", "1234567"))).unwrap();
        assert!(!format!("{:#}", take(&config, &made).unwrap_err()).contains("1234567"));
        // A password may hold anything.
        std::fs::write(&made, format!("[{}, {}]", one("Old Brannoc", "\"a\\\"b\\\\c'd\""), one("Bo", "\"p\"")))
            .unwrap();
        take(&config, &made).unwrap();
        let bots = config.load_bots().unwrap();
        assert_eq!((bots[0].password.as_str(), bots[1].password.as_str()), ("a\"b\\c'd", "p"));
        let mode = std::fs::metadata(dir.join("accounts.toml")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Two of the three are there already. The third comes along, and nothing else changes.
        let before = std::fs::read_to_string(dir.join("accounts.toml")).unwrap();
        assert!(list(&config).unwrap_err().to_string().contains("has its account"));
        let config = settings(bot("Old Brannoc", whole) + &bot("Bo", whole) + &bot("Cy", whole));
        assert_eq!(list(&config).unwrap(), "cy\tCy\tmale\tknight\tAb'Dendriel\t8\n");
        assert!(take(&config, &made).unwrap_err().to_string().contains("already"), "never another password");
        let alike = settings(bot("Old Brannoc", whole) + &bot("Bo", whole) + &bot("X", whole));
        assert!(list(&alike).unwrap_err().to_string().contains("another bot has"), "Bo has the account x");
        let config = settings(bot("Old Brannoc", whole) + &bot("Bo", whole) + &bot("Cy", whole));
        let third = |account: &str, character: &str| {
            format!("[{{\"account\": \"{account}\", \"password\": \"q\", \"character\": \"{character}\"}}]")
        };
        for (account, character) in [("X", "Cy"), ("cy", "bo"), ("cy", "Dee")] {
            std::fs::write(&made, third(account, character)).unwrap();
            assert!(take(&config, &made).is_err(), "{account} {character}");
            assert_eq!(std::fs::read_to_string(dir.join("accounts.toml")).unwrap(), before);
        }
        let twice = third("cy", "Cy").replace(']', &third("cz", "Cy").replacen('[', ",", 1));
        std::fs::write(&made, twice).unwrap();
        assert!(take(&config, &made).unwrap_err().to_string().contains("twice"));
        std::fs::write(&made, third("cy", "Cy")).unwrap();
        take(&config, &made).unwrap();
        assert!(std::fs::read_to_string(dir.join("accounts.toml")).unwrap().starts_with(&before));
        let bots = config.load_bots().unwrap();
        assert_eq!((bots[0].password.as_str(), bots[2].password.as_str()), ("a\"b\\c'd", "q"));
        let mode = std::fs::metadata(dir.join("accounts.toml")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!dir.join("accounts.toml.new").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
