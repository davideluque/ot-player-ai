//! `otbot story`: what the bots have lived through, in plain words, out of the
//! file they write it down in. It only reads, and may run beside them.

use crate::brain::relations::RelationDefs;
use crate::memory::left_of;
use crate::wardrobe::today;
use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OpenFlags};
use std::path::Path;

const DAY: i64 = 24 * 3600;
/// Entries told of the whole world, and of one bot.
const OF_ALL: usize = 30;
const OF_ONE: usize = 60;

struct Entry {
    name: String,
    at: i64,
    what: String,
    area: Option<String>,
}

/// One bot's life: how it was doing first and last.
struct Life {
    name: String,
    first_level: i64,
    level: i64,
    money: i64,
    hours: i64,
    deaths: i64,
}

/// What there is to tell of this world, or of one bot in it. `lines` say who is a
/// friend and who a rival.
pub fn tell(file: &Path, world: &str, bot: Option<&str>, lines: &RelationDefs) -> Result<String> {
    if !file.exists() {
        return Ok("nothing has been written down yet".into());
    }
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("cannot open {}", file.display()))?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version < 2 {
        bail!("the file is from before the bots kept a diary; start the bots once");
    }
    let bot = bot.map(str::to_lowercase);
    let lives = lives(&db, world, bot.as_deref(), version)?;
    let mut entries = entries(&db, world, bot.as_deref())?;
    if lives.is_empty() && entries.is_empty() {
        return Ok(match bot {
            Some(bot) => format!("nothing has been written down about \"{bot}\" yet"),
            None => "nothing has been written down yet".into(),
        });
    }
    entries.reverse();
    let mut out = String::new();
    for life in &lives {
        out += &format!("{}: {}\n", life.name, in_words(life));
    }
    if bot.is_some() {
        for line in days(&db, world, bot.as_deref())? {
            out += &format!("  {line}\n");
        }
        for line in company(&db, world, bot.as_deref(), lines)? {
            out += &format!("  {line}\n");
        }
    }
    let mut day = None;
    for entry in &entries {
        if day != Some(entry.at / DAY) {
            day = Some(entry.at / DAY);
            out += &format!("\n{}\n", date(entry.at / DAY));
        }
        let minute = entry.at % DAY / 60;
        let area = entry.area.as_deref().map_or(String::new(), |area| format!(" ({area})"));
        out += &format!("  {:02}:{:02}  {} {}{area}\n", minute / 60, minute % 60, entry.name, entry.what);
    }
    Ok(out)
}

fn in_words(life: &Life) -> String {
    let level = match life.level - life.first_level {
        0 => format!("level {}", life.level),
        _ => format!("level {} (was {})", life.level, life.first_level),
    };
    let deaths = match life.deaths {
        0 => "never died".to_string(),
        1 => "died once".to_string(),
        n => format!("died {n} times"),
    };
    let hours = if life.hours == 1 { "1 hour".to_string() } else { format!("{} hours", life.hours) };
    format!("{level}, {} gold to its name, {deaths}; seen playing in {hours}", life.money)
}

fn lives(db: &Connection, world: &str, bot: Option<&str>, version: i64) -> rusqlite::Result<Vec<Life>> {
    let deaths = if version >= 4 {
        "last.deaths"
    } else {
        "(SELECT COUNT(*) FROM diary WHERE diary.world = ?1 AND diary.bot = span.bot AND diary.what = 'died')"
    };
    // The first and the last line of each bot, and how many there are.
    let mut all = db.prepare(&format!(
        "SELECT last.name, first.level, last.level, last.gold + COALESCE(last.bank, 0), span.hours, {deaths}
         FROM (SELECT bot, MIN(hour) AS began, MAX(hour) AS ended, COUNT(*) AS hours
               FROM lives WHERE world = ?1 AND hour >= 0 GROUP BY bot) AS span
         JOIN lives AS first ON first.world = ?1 AND first.bot = span.bot AND first.hour = span.began
         JOIN lives AS last ON last.world = ?1 AND last.bot = span.bot AND last.hour = span.ended
         WHERE ?2 IS NULL OR span.bot = ?2
         ORDER BY last.level DESC, last.name",
    ))?;
    let rows = all.query_map(params![world, bot], |row| {
        Ok(Life {
            name: row.get(0)?,
            first_level: row.get(1)?,
            level: row.get(2)?,
            money: row.get(3)?,
            hours: row.get(4)?,
            deaths: row.get(5)?,
        })
    })?;
    rows.collect()
}

/// The latest entries, newest first.
fn entries(db: &Connection, world: &str, bot: Option<&str>) -> rusqlite::Result<Vec<Entry>> {
    let mut all = db.prepare(
        "SELECT name, at, what, area FROM diary WHERE world = ?1 AND (?2 IS NULL OR bot = ?2)
         ORDER BY at DESC, id DESC LIMIT ?3",
    )?;
    let most = if bot.is_some() { OF_ONE } else { OF_ALL } as i64;
    let rows = all.query_map(params![world, bot, most], |row| {
        Ok(Entry { name: row.get(0)?, at: row.get(1)?, what: row.get(2)?, area: row.get(3)? })
    })?;
    rows.collect()
}

/// How each of its days ended.
fn days(db: &Connection, world: &str, bot: Option<&str>) -> rusqlite::Result<Vec<String>> {
    let mut all = db.prepare(
        "SELECT hour / 24, level, gold + COALESCE(bank, 0) FROM lives WHERE world = ?1 AND bot = ?2 AND hour >= 0
         AND hour IN (SELECT MAX(hour) FROM lives WHERE world = ?1 AND bot = ?2 GROUP BY hour / 24) ORDER BY hour",
    )?;
    let rows = all.query_map(params![world, bot], |row| {
        let (day, level, money): (i64, i64, i64) = (row.get(0)?, row.get(1)?, row.get(2)?);
        Ok(format!("{}: level {level}, {money} gold", date(day)))
    })?;
    rows.collect()
}

/// How it stands with others.
fn company(db: &Connection, world: &str, bot: Option<&str>, lines: &RelationDefs) -> rusqlite::Result<Vec<String>> {
    let now = today();
    let mut all = db.prepare(
        "SELECT name, score, helped, hurt, stole, killed, hunted.times, hunted.lately, scored_at
         FROM bonds LEFT JOIN (SELECT who AS whom, COUNT(*) AS times, SUM(at >= ?3) AS lately
                               FROM moments WHERE world = ?1 AND bot = ?2 AND what = 'hunted' GROUP BY who) AS hunted
         ON hunted.whom = bonds.who
         WHERE world = ?1 AND bot = ?2 ORDER BY score DESC, name",
    )?;
    let rows = all.query_map(params![world, bot, lines.lately(now) as i64], |row| {
        let (name, score): (String, f64) = (row.get(0)?, row.get(1)?);
        let score = left_of(score, row.get::<_, i64>(8)? as u64, now);
        let lately = row.get::<_, Option<u32>>(7)?.unwrap_or(0);
        let tie = lines.tie(score, lately);
        let tie = tie.known().map_or(String::new(), |_| format!(", {}", tie.in_words()));
        let did = ["helped it", "attacked it", "stole from it", "killed it", "hunted with it"];
        let mut why = Vec::new();
        for (i, what) in did.iter().enumerate() {
            match row.get::<_, Option<i64>>(i + 2)?.unwrap_or(0) {
                0 => {}
                1 => why.push(format!("{what} once")),
                n => why.push(format!("{what} {n} times")),
            }
        }
        let how = if score > 0.0 { "likes" } else { "is wary of" };
        let why = if why.is_empty() { String::new() } else { format!(", who {}", why.join(" and ")) };
        Ok(format!("{how} {name}{tie}{why}"))
    })?;
    rows.collect()
}

/// "2026-12-25" for a day counted from 1970, in UTC.
fn date(day: i64) -> String {
    // Years that begin in March end with the leap day.
    let day = day + 719_468;
    let era = day.div_euclid(146_097);
    let of_era = day.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let (d, m) = (of_year - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    format!("{:04}-{m:02}-{d:02}", era * 400 + year + i64::from(m <= 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{Bond, Memory, Moment, Standing, What};

    #[test]
    fn dates_are_right_around_leap_days() {
        assert_eq!([0, 11_016, 11_017, 20_812].map(date), ["1970-01-01", "2000-02-29", "2000-03-01", "2026-12-25"]);
    }

    #[test]
    fn tells_a_life_and_the_latest_stories_of_its_own_world_only() {
        let dir = std::env::temp_dir().join(format!("otbot-story-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("memory.sqlite");
        let nothing = super::tell(&file, "here", None, &RelationDefs::default()).unwrap();
        assert_eq!(nothing, "nothing has been written down yet");
        {
            let memory = Memory::open(&file, "here").unwrap();
            let mira = memory.diary("Mira Tallow");
            mira.standing(Standing { level: 40, experience: 1000, gold: 20, bank: Some(300) });
            mira.note("sets out with Bram Oakes", Some("Thais"));
            mira.note("died", None);
            memory.diary("Bram Oakes").note("reached level 9", None);
            let mut bond = Bond::default();
            bond.note(What::Helped, 0);
            let moment = Moment { what: What::Helped, name: "Bram Oakes".into(), at: 0, place: None };
            memory.of("Mira Tallow").1.unwrap().write(&moment, Some(bond));
            // Three hunts with Edda within a few days.
            let (mut bond, pen) = (Bond::default(), memory.of("Mira Tallow").1.unwrap());
            for day in 0..3 {
                let at = today() - day * DAY as u64;
                bond.note(What::Hunted, today());
                pen.write(&Moment { what: What::Hunted, name: "Edda Stone".into(), at, place: None }, Some(bond));
            }
        }
        let lines = RelationDefs::default();
        let tell = |file: &Path, world: &str, bot: Option<&str>| super::tell(file, world, bot, &lines);
        let all = tell(&file, "here", None).unwrap();
        assert!(all.starts_with("Mira Tallow: level 40, 320 gold to its name, died once; seen playing in 1 hour\n"));
        assert!(all.contains("Mira Tallow sets out with Bram Oakes (Thais)\n") && all.contains("Bram Oakes reached"));
        let one = tell(&file, "here", Some("mira tallow")).unwrap();
        assert!(one.contains("likes Bram Oakes, who helped it once\n"), "{one}");
        assert!(one.contains("likes Edda Stone, a regular hunting partner, who hunted with it 3 times\n"), "{one}");
        assert!(!one.contains("reached level 9"));
        assert_eq!(tell(&file, "there", None).unwrap(), "nothing has been written down yet");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
