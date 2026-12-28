//! Plain log lines: when, who, what. Never credentials.
//!
//! They go to the terminal, and once a file is opened to that file. It is cut
//! into parts of a limited size, of which a few are kept, so that a program that
//! runs for months does not fill the disk.

use std::cell::RefCell;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

/// A part of the log is at most about this long.
const PART: u64 = 10 * 1024 * 1024;
/// So many full parts are kept beside the one being written: `otbot.log.1` is
/// the newest of them.
pub(crate) const PARTS: u32 = 5;

struct File {
    path: PathBuf,
    file: std::fs::File,
    length: u64,
    part: u64,
}

thread_local! {
    static FILE: RefCell<Option<File>> = const { RefCell::new(None) };
}

/// From now on the lines go to this file, and to the terminal only if there is one.
pub fn open(path: &Path) -> std::io::Result<()> {
    let file = File::open(path, PART)?;
    FILE.with(|slot| *slot.borrow_mut() = Some(file));
    Ok(())
}

pub fn line(who: &str, what: impl std::fmt::Display) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let line = entry(now, who, what);
    let filed = FILE.with(|slot| slot.borrow_mut().as_mut().is_some_and(|file| file.write(&line).is_ok()));
    if !filed || std::io::stderr().is_terminal() {
        eprint!("{line}");
    }
}

fn entry(now: u64, who: &str, what: impl std::fmt::Display) -> String {
    // A second line of speech must never look like a new entry to `report`.
    let mut line = format!("{} {who}: {what}", moment(now));
    if line.contains(['\n', '\r']) {
        line = line.replace(['\n', '\r'], " ");
    }
    line.push('\n');
    line
}

impl File {
    fn open(path: &Path, part: u64) -> std::io::Result<File> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
        let length = file.metadata()?.len();
        Ok(File { path: path.to_path_buf(), file, length, part })
    }

    fn write(&mut self, line: &str) -> std::io::Result<()> {
        if self.length > 0 && self.length + line.len() as u64 > self.part {
            self.turn_over()?;
        }
        self.file.write_all(line.as_bytes())?;
        self.length += line.len() as u64;
        Ok(())
    }

    /// Every part becomes one older, and the oldest is written over.
    fn turn_over(&mut self) -> std::io::Result<()> {
        let part = |n: u32| {
            let mut name = self.path.clone().into_os_string();
            if n > 0 {
                name.push(format!(".{n}"));
            }
            PathBuf::from(name)
        };
        for n in (0..PARTS).rev() {
            if part(n).exists() {
                std::fs::rename(part(n), part(n + 1))?;
            }
        }
        *self = File::open(&self.path, self.part)?;
        Ok(())
    }
}

/// A moment in seconds since 1970 as "2026-12-25 13:05:09Z".
pub(crate) fn moment(seconds: u64) -> String {
    let (h, m, s) = ((seconds / 3600) % 24, (seconds / 60) % 60, seconds % 60);
    // Days to a date, counting years from March so that the leap day comes last.
    let days = seconds / 86400 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = era * 400 + year + u64::from(month <= 2);
    format!("{year}-{month:02}-{date:02} {h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_cannot_start_another_log_entry() {
        let line = entry(0, "Bot", "hears X: hello\r\n1970-01-01 00:00:00Z Bot: takes: 1 sword");
        assert_eq!(line, "1970-01-01 00:00:00Z Bot: hears X: hello  1970-01-01 00:00:00Z Bot: takes: 1 sword\n");
    }

    #[test]
    fn moments_have_their_date() {
        assert_eq!(moment(0), "1970-01-01 00:00:00Z");
        assert_eq!(moment(951_782_400), "2000-02-29 00:00:00Z");
        assert_eq!(moment(1_798_203_909), "2026-12-25 13:05:09Z");
        assert_eq!(moment(1_798_761_599), "2026-12-31 23:59:59Z");
    }

    #[test]
    fn the_log_never_grows_beyond_its_parts() {
        let dir = std::env::temp_dir().join(format!("otbot-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut file = File::open(&dir.join("otbot.log"), 100).unwrap();
        for n in 0..200 {
            file.write(&format!("line number {n}\n")).unwrap();
        }
        let mut parts: Vec<(String, u64)> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| (entry.file_name().into_string().unwrap(), entry.metadata().unwrap().len()))
            .collect();
        parts.sort();
        assert_eq!(parts.len(), 1 + PARTS as usize, "{parts:?}");
        assert!(parts.iter().all(|(_, length)| *length <= 100), "{parts:?}");
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        assert!(read("otbot.log").ends_with("line number 199\n"));
        assert!(read("otbot.log.1") < read("otbot.log"), "the newest full part is .1");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
