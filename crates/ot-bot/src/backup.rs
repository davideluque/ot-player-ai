//! A copy of everything that cannot be made again: the settings, the accounts
//! and the bots' memories. In the copy each has a fixed name; where it belongs is
//! written in the settings.

use crate::config::Config;
use anyhow::{bail, Context, Result};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const SETTINGS: &str = "config.toml";
const MEMORY: &str = "memory.sqlite";

/// What there is to keep beside the settings: its name in the copy, and its place.
fn things(config: &Config) -> [(&'static str, PathBuf); 4] {
    let own = |name: &str| config.paths.runtime.join(name);
    [
        ("accounts.toml", config.bots.accounts.clone()),
        ("bots.toml", config.bots.file.clone()),
        (MEMORY, own(MEMORY)),
        ("wardrobe.txt", own("wardrobe.txt")),
    ]
}

/// Makes the copy, in a folder that is not there yet.
pub fn make(config: &Config, folder: &Path) -> Result<String> {
    let cannot = || format!("cannot make {}", folder.display());
    std::fs::DirBuilder::new().mode(0o700).create(folder).with_context(cannot)?;
    copy(&config.source, &folder.join(SETTINGS))?;
    let mut kept = vec![SETTINGS];
    for (name, place) in things(config) {
        if !place.exists() {
            continue;
        }
        if name == MEMORY {
            crate::memory::copy(&place, &folder.join(name))?;
        } else {
            copy(&place, &folder.join(name))?;
        }
        kept.push(name);
    }
    Ok(format!("copied {} to {}", kept.join(", "), folder.display()))
}

/// Puts a copy back: everything is as it was then, and what was not there then
/// is gone. The bots must not be running.
pub fn restore(settings: &Path, folder: &Path) -> Result<String> {
    // A copy that cannot be read whole changes nothing.
    Config::load(&folder.join(SETTINGS)).context("this is no copy of the bots")?;
    let memory = folder.join(MEMORY);
    if memory.exists() {
        crate::memory::check(&memory)?;
    }
    copy(&folder.join(SETTINGS), settings)?;
    let config = Config::load(settings)?;
    std::fs::create_dir_all(&config.paths.runtime)
        .with_context(|| format!("cannot make {}", config.paths.runtime.display()))?;
    for (name, place) in things(&config) {
        if name == MEMORY {
            // What had not been written into the old file yet belongs to it alone.
            for beside in ["memory.sqlite-wal", "memory.sqlite-shm"] {
                remove(&config.paths.runtime.join(beside))?;
            }
        }
        let kept = folder.join(name);
        if kept.exists() {
            copy(&kept, &place)?;
        } else {
            remove(&place)?;
        }
    }
    Ok(format!("everything is as it was in {}", folder.display()))
}

fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            bail!("cannot remove {}: {error}", path.display())
        }
        _ => Ok(()),
    }
}

/// Copies a file so that nobody else can read it, and never leaves half of one.
fn copy(from: &Path, to: &Path) -> Result<()> {
    let what = std::fs::read(from).with_context(|| format!("cannot read {}", from.display()))?;
    let mut half = to.as_os_str().to_owned();
    half.push(".half");
    let half = PathBuf::from(half);
    remove(&half)?;
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&half)?;
        std::io::Write::write_all(&mut file, &what)?;
        file.sync_all()?;
        std::fs::rename(&half, to)
    };
    write().with_context(|| format!("cannot write {}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_is_again_wherever_the_settings_keep_it() {
        let dir = std::env::temp_dir().join(format!("otbot-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("private")).unwrap();
        let settings = dir.join("config.toml");
        let text = "[bots]\naccounts = \"private/logins.toml\"\n[paths]\nruntime = \"run\"\n";
        std::fs::write(&settings, text).unwrap();
        std::fs::write(dir.join("private/logins.toml"), "# secret").unwrap();
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let old = dir.join("run/online.txt");
        std::fs::write(&old, "15 3").unwrap();
        drop(crate::memory::Memory::open(&dir.join("run/memory.sqlite"), "w").unwrap());
        let config = Config::load(&settings).unwrap();
        let kept = dir.join("kept");
        make(&config, &kept).unwrap();
        assert!(!kept.join("online.txt").exists());
        assert!(make(&config, &kept).is_err(), "one copy is not written over another");
        assert_eq!(std::fs::read_to_string(kept.join("accounts.toml")).unwrap(), "# secret");

        // The settings and memories are lost, and the wardrobe was added since.
        std::fs::remove_file(dir.join("private/logins.toml")).unwrap();
        std::fs::remove_file(dir.join("run/memory.sqlite")).unwrap();
        std::fs::write(&settings, "broken").unwrap();
        std::fs::write(dir.join("run/wardrobe.txt"), "new").unwrap();
        restore(&settings, &kept).unwrap();
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), text);
        assert_eq!(std::fs::read_to_string(dir.join("private/logins.toml")).unwrap(), "# secret");
        assert!(dir.join("run/memory.sqlite").exists() && !dir.join("run/wardrobe.txt").exists());
        assert_eq!(std::fs::read_to_string(old).unwrap(), "15 3");

        // What is no copy changes nothing.
        std::fs::write(kept.join("memory.sqlite"), "no database").unwrap();
        std::fs::write(&settings, "[bots]\nplay = 3\n").unwrap();
        assert!(restore(&settings, &kept).is_err() && restore(&settings, &dir.join("run")).is_err());
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "[bots]\nplay = 3\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
