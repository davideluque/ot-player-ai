//! A log to send away. Only the settings and the log are at hand, so no
//! speaker can be vouched for as an NPC, nor a creature as a known monster.

use crate::brain::skull_hunt::{ENDS_WITHIN, FALL_WITHIN, REASONS};
use crate::config::Config;
use crate::log;
use crate::profile::Profile;
use anyhow::{bail, Result};
use ot_game::rules::Words;
use std::collections::{BTreeSet, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn tell(config: &Config, hours: Option<usize>) -> Result<String> {
    read(config, hours.unwrap_or(12), SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn read(config: &Config, hours: usize, now: u64) -> Result<String> {
    if !(1..=168).contains(&hours) {
        bail!("otbot report takes 1 to 168 hours");
    }
    let from = now.saturating_sub(hours as u64 * 3600);
    // At most eight UTC dates. Use the log's own calendar even across midnight.
    let dates: HashMap<_, _> =
        (from / 86400..=now / 86400).map(|day| (log::moment(day * 86400)[..10].to_owned(), day * 86400)).collect();
    let bots: Vec<&str> = config.list.iter().map(|bot| bot.name.as_str()).collect();
    let words = &Profile::named(&config.server.profile)?.rules().words;
    let version = env!("CARGO_PKG_VERSION");
    let mut out = format!("otbot {version}, last {hours} hours, {} bot(s) in the settings\n", bots.len());
    out.push_str("Real players' names and words are left out.\n");
    let mut omitted = 0;
    let mut channel = 0;
    let (mut begun, mut joined, mut fallen, mut deaths, mut red, mut black) = (0, 0, 0, 0, 0, 0);
    let mut grudges = 0;
    let mut moods = 0;
    let mut hunters = HashMap::new();
    let mut targets = HashMap::new();
    let mut kinds = BTreeSet::new();
    for n in (0..=log::PARTS).rev() {
        let file = if n == 0 { "otbot.log".into() } else { format!("otbot.log.{n}") };
        let part = match std::fs::read_to_string(config.paths.runtime.join(file)) {
            Ok(part) => part,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for line in part.lines() {
            let Some((at, rest)) = line.split_at_checked(20) else { continue };
            let Some(time) = timestamp(at, &dates).filter(|t| (from..=now).contains(t)) else { continue };
            let Some((who, text)) = rest.strip_prefix(' ').and_then(|s| s.split_once(": ")) else {
                omitted += 1;
                continue;
            };
            if who == "otbot" || (bots.contains(&who) && name(who)) {
                if text.starts_with("says in the channel: ") {
                    channel += 1;
                    continue;
                }
                if let Some(safe) = clean(text, &bots, words) {
                    moods += usize::from(who != "otbot" && text == "is bored and in a mood for trouble");
                    if let Some((friend, target, skull)) = pursuit(text).filter(|_| who != "otbot") {
                        begun += usize::from(friend.is_none() && skull.is_some());
                        grudges += usize::from(skull.is_none());
                        joined += usize::from(friend.is_some());
                        hunters.insert(who.to_owned(), time..=time + 60);
                        targets.insert(target.to_lowercase(), time..=time + FALL_WITHIN);
                    } else if let Some((target, _)) = released(text) {
                        // What happens to them long after that has nothing to do with the hunt.
                        if let Some(window) = targets.get_mut(&target.to_lowercase()) {
                            *window = *window.start()..=time + ENDS_WITHIN;
                        }
                    } else if let Some((target, _)) = peace(text).filter(|(_, s)| s.contains(" day")) {
                        // Defenders announce this even with hunts off. Leave unrelated falls out as before.
                        if !targets.remove(&target.to_lowercase()).is_some_and(|w| w.contains(&time)) {
                            omitted += 1;
                            continue;
                        }
                        fallen += 1;
                    } else if matches!(text, "died" | "died while the connection was gone") {
                        deaths += usize::from(hunters.remove(who).is_some_and(|w| w.contains(&time)));
                    } else if who != "otbot" && text == "has a red skull now" {
                        red += 1;
                    } else if who != "otbot" && text == "has a black skull now" {
                        black += 1;
                    }
                    out += &format!("{at} {who}: {safe}\n");
                    continue;
                }
                // Never copy the first word of an unfamiliar line: it may itself be a name.
                let known = ["cannot", "could", "gets", "gives", "logout", "the", "thinking", "wants", "while"];
                let first = text.split_whitespace().next();
                if let Some(kind) = known.into_iter().find(|&word| Some(word) == first) {
                    kinds.insert(kind);
                }
            }
            omitted += 1;
        }
    }
    if channel > 0 {
        out += &format!("Lines said in the channel: {channel}\n");
    }
    out += &format!("{omitted} lines of other kinds were left out");
    if !kinds.is_empty() {
        out += &format!(" ({})", kinds.into_iter().collect::<Vec<_>>().join(", "));
    }
    if moods > 0 {
        out += &format!("\nMoods for trouble: {moods}");
    }
    if begun + joined + grudges > 0 {
        let players = if fallen == 1 { "player" } else { "players" };
        let bots = if deaths == 1 { "bot" } else { "bots" };
        if grudges > 0 {
            out += &format!("\nHunts: {begun} for a skull, {joined} joined, {grudges} over an old score, ");
        } else {
            out += &format!("\nHunts for a skull: {begun} begun, {joined} joined, ");
        }
        out += &format!("{fallen} {players} fell, ");
        out += &format!("{deaths} {bots} died within a minute of one");
        for (n, colour) in [(red, "red"), (black, "black")] {
            if n == 1 {
                out += &format!(", a bot got a {colour} skull");
            } else if n > 1 {
                out += &format!(", bots got {n} {colour} skulls");
            }
        }
    }
    Ok(out)
}

fn timestamp(at: &str, dates: &HashMap<String, u64>) -> Option<u64> {
    let day = *dates.get(at.get(..10)?)?;
    let clock = at.get(10..)?.strip_prefix(' ')?.strip_suffix('Z')?;
    let (hour, rest) = clock.split_once(':')?;
    let (minute, second) = rest.split_once(':')?;
    let part = |s: &str| s.parse::<u64>().ok().filter(|_| s.len() == 2 && s.bytes().all(|c| c.is_ascii_digit()));
    let (h, m, s) = (part(hour)?, part(minute)?, part(second)?);
    (h < 24 && m < 60 && s < 60).then_some(day + h * 3600 + m * 60 + s)
}

// Only item and spell names from the game files follow these beginnings.
// "takes back what ... left lying" is a different matter.
const GOODS: &[&str] = &[
    "takes: # ",
    "eats: ",
    "casts: ",
    "uses: ",
    "puts on: # ",
    "puts away: # ",
    "puts on better equipment: ",
    "picks up: # ",
    "buys: # ",
    "sells: # ",
];

const PLAIN: &[&str] = &[
    "logged in",
    "logged out",
    "logs off to make room",
    "logs off until what waits outside has gone",
    "logs off for # minutes",
    "died",
    "died while the connection was gone",
    "died; back in a while; trying again in # s",
    "lost the connection; trying again in # s",
    "the server restarts in # minutes: everybody goes home",
    "behavior files reloaded",
    "closes the shop's window",
    "puts on their own outfit again",
    "goes hunting alone after all",
    "leaves the others behind",
    "leaves the place to a real player",
    "leaves because of a player with a white skull",
    "leaves because of a player with a red skull",
    "leaves because of a player with a black skull",
    "has a white skull now",
    "has a red skull now",
    "has a black skull now",
    "the skull is gone",
    "is bored and in a mood for trouble",
    "is no longer in a mood for trouble",
    "moves on to another hunting ground",
    "has an eye on a body that is not their own",
    "has a look at a body that somebody left behind",
    "comes out again: the mark is gone",
    "keeps out of sight with the mark of a fight on them",
    "hunts on with the mark of a fight on them",
    "is stuck at #, #, #: # things in a row have led to nothing",
    "walks away at #% of their health: the monsters keep coming",
    "runs for it at #% of their health",
    "runs for it at #% of their health, with little left to fight with",
    "runs for it at #% of their health, with nothing to fight with",
    "stopping: logging every bot out",
    "stop requested: everybody goes somewhere safe and logs out",
    "stop requested: logging every bot out",
    "stopped",
];

// after_it lists players and monsters together, all in lower case.
const GROUPS: &[(&str, &str)] = &[
    ("sets out with ", "a player"),
    ("asks along: ", "a player"),
    ("runs for it at #% of their health, from ", "somebody"),
    ("runs for it at #% of their health, with little left to fight with, from ", "somebody"),
    ("runs for it at #% of their health, with nothing to fight with, from ", "somebody"),
];

// Each @ stands for one whole name. Both ends must fit, including the reason.
const NAMED: &[&str] = &[
    "@ attacked them",
    "@ killed them",
    "@ stole from what they killed",
    "@ came to their help",
    "was healed by @",
    "helps @",
    "gives @ a potion",
    "takes back what @ left lying",
    "was asked by @ to leave the place, and goes",
    "was asked by @ to leave the place, and stays",
    "hunts side by side with @",
    "died in the company of @",
    "waits for @",
    "follows @ again",
    "finds no way to where @ went",
    "joins the party of @",
    "goes along with @",
    "goes and stands with @",
    "goes on without @",
    "does not go along with @",
    "does not go along with @: there is a grudge between them",
    "leaves @: they attacked",
    "leaves @: was told they can go",
    "leaves @: the hunt together is over",
    "leaves @: was asked to keep away from there",
    "leaves @: lost sight of them",
    "leaves @: has nothing left to go on with",
    "leaves @: has to go",
    "leaves @: is leaving the place",
    "now thinks of @ as a friend",
    "now thinks of @ as a regular hunting partner",
    "now thinks of @ as a rival",
    "now thinks of @ as an enemy",
    "caught stealing by @: runs off",
    "caught stealing by @: does not care",
    "caught stealing by @: is sorry, and leaves the bodies of others alone for now",
    "picks a fight: attacking @",
    "is done with @: they are dead",
    "is done with @: safe from them",
    "is done with @: got away",
    "is done with @: they let go",
    "keeps an eye on @, who is not alone",
    "lets @ go: other things came first",
    "lets @ go: they are dead",
    "lets @ go: they are safe",
    "lets @ go: no easy win any more",
    "lets @ go: lost sight of them",
    "lets @ go: they are never alone",
    "asks @ to stop: kept taking its monsters",
    "asks @ to stop: took what it had killed",
    "leaves @ in peace after all: no chance against them",
    "leaves @ in peace, though they are no friends: each hunts on their own, and this is no time for a fight",
    "leaves @ in peace, though they are no friends: they are stronger, and do nothing",
    "leaves @ in peace, though they are no friends: they do nothing, and it came to hunt",
    "leaves the place to @, who is no friend: does not feel safe beside them",
    "leaves the place to @, who is no friend: does not want them near",
    "lets it be with @, who kept taking its monsters: not worth a fight",
    "lets it be with @, who took what it had killed: not worth a fight",
    "leaves the place to @, who kept taking its monsters: no chance against them",
    "leaves the place to @, who took what it had killed: no chance against them",
    "leaves the place to @, who kept taking its monsters: rather hunts in peace",
    "leaves the place to @, who took what it had killed: rather hunts in peace",
];

const DEFENCE: &[&str] = &[
    "warns @: maybe they stop when asked",
    "walks away from @: not worth a fight",
    "walks away from @: does not fight real players",
    "runs from @: no chance against them",
    "runs from @: it goes badly",
    "fights back against @: can take them on",
];

const ATTACK: &[&str] = &[
    "settles an old score with @",
    "has had enough of @, who kept taking its monsters",
    "has had enough of @, who took what it had killed",
];

fn name(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && s.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\''))
}

fn pursuit(text: &str) -> Option<(Option<&str>, &str, Option<&str>)> {
    if let Some(target) = text.strip_prefix("goes for ").and_then(|s| s.strip_suffix(", over an old score")) {
        return name(target).then_some((None, target, None));
    }
    let (who, skull) = text.split_once(", who has a ")?;
    if !matches!(skull, "white skull" | "red skull" | "black skull") {
        return None;
    }
    if let Some(target) = who.strip_prefix("goes for ") {
        return name(target).then_some((None, target, Some(skull)));
    }
    let (friend, target) = who.strip_prefix("joins ")?.split_once(" against ")?;
    (name(friend) && name(target)).then_some((Some(friend), target, Some(skull)))
}

fn released(text: &str) -> Option<(&str, &str)> {
    let (who, why) = text.strip_prefix("lets ")?.split_once(" go: ")?;
    (name(who) && REASONS.contains(&why)).then_some((who, why))
}

fn peace(text: &str) -> Option<(&str, &str)> {
    let (who, length) = text.strip_prefix("leaves ")?.rsplit_once(" in peace for ")?;
    let unit = after(length, "# ")?;
    (name(who) && matches!(unit, "minute" | "minutes" | "day" | "days")).then_some((who, length))
}

fn clean(text: &str, bots: &[&str], words: &Words) -> Option<String> {
    for start in ["gives up looking for ", "does not go looking for "] {
        if let Some((who, why)) = text.strip_prefix(start).and_then(|s| s.split_once(": ")) {
            return (name(who) && REASONS.contains(&why)).then(|| format!("{start}a player: {why}"));
        }
    }
    if let Some((friend, foe)) = text.strip_prefix("tells ").and_then(|s| s.split_once(" about ")) {
        return (name(friend) && name(foe)).then(|| "tells a friend about a player".into());
    }
    // Hide every name on the list, even if it is in the bot settings.
    for (start, end) in
        [("puts ", " on the list"), ("takes ", " off the list"), ("sees ", " come online"), ("goes looking for ", "")]
    {
        if text.strip_prefix(start).and_then(|s| s.strip_suffix(end)).is_some_and(name) {
            return Some(format!("{start}a player{end}"));
        }
    }
    if let Some(heard) = text.strip_prefix("hears ") {
        let (who, _) = heard.split_once(": ")?;
        return Some(if bots.contains(&who) { "hears a bot" } else { "hears a player" }.into());
    }
    if let Some(said) = text.strip_prefix("says: ") {
        let business = [words.greeting, words.trade, words.farewell, words.yes, words.balance];
        let all = format!("{} all", words.deposit);
        return Some(if business.contains(&said) || said == all { text } else { "says something" }.into());
    }
    // The chooser writes only goals and scores. The hunt ends for one of
    // tree's own reasons, sometimes with a count of the mana left.
    if GOODS.iter().any(|start| after(text, start).is_some_and(name))
        || PLAIN.iter().any(|pattern| after(text, pattern) == Some(""))
        || (text.starts_with("turns to: ") && text.ends_with(')'))
        || after(text, "ends the hunt after # minutes: ").is_some()
    {
        return Some(text.into());
    }
    // Shops and banks are data of the server, and so is what lives at a hunting ground.
    if text.strip_prefix("gets nowhere with ").and_then(|s| s.split_once(": ")).is_some()
        || after(text, "chooses the hunting ground at #, #, # (").is_some()
    {
        return Some(text.into());
    }
    // The step it was at may name somebody it was on its way to; the walk only says why not.
    if let Some((goal, step)) = text.strip_prefix("gives up on ").and_then(|s| s.split_once(" (at: ")) {
        let walk = step.rsplit_once("; the walk: ").map_or(String::new(), |(_, why)| format!(" (the walk: {why}"));
        return goal.chars().all(|c| c.is_ascii_lowercase() || c == '_').then(|| format!("gives up on {goal}{walk}"));
    }
    if let Some((nowhere, _)) = text.split_once(" and gives up: ").filter(|(s, _)| s.starts_with("gets nowhere for ")) {
        return Some(format!("{nowhere} and gives up"));
    }
    let bot = |who: &str| bots.iter().copied().find(|bot| bot.eq_ignore_ascii_case(who));
    let player = |who: &str| bot(who).unwrap_or("a player");
    if let Some((friend, target, skull)) = pursuit(text) {
        let Some(skull) = skull else { return Some("goes for a player, over an old score".into()) };
        // Where the friend's name ends can no longer be told.
        if friend.is_some() && text.matches(" against").count() > 1 {
            return Some(format!("joins a player against a player, who has a {skull}"));
        }
        let target = player(target);
        return Some(match friend {
            None => format!("goes for {target}, who has a {skull}"),
            Some("a friend") => format!("joins a friend against {target}, who has a {skull}"),
            Some(f) => format!("joins {} against {target}, who has a {skull}", player(f)),
        });
    }
    if let Some((who, length)) = peace(text) {
        return Some(format!("leaves {} in peace for {length}", player(who)));
    }
    if let Some((who, why)) = text.strip_prefix("lets ").and_then(|line| line.split_once(" be: ")) {
        // The log adds the two levels to one of them.
        let why = why.split(" (").next().unwrap_or_default();
        return (name(who) && REASONS.contains(&why)).then(|| format!("lets a player be: {why}"));
    }
    if let Some((who, why)) = released(text) {
        return Some(format!("lets {} go: {why}", player(who)));
    }
    for &(pattern, other) in GROUPS {
        if let Some(list) = after(text, pattern) {
            let mut names = Vec::new();
            for who in list.split(", ") {
                if !name(who) {
                    return None;
                }
                names.push(bot(who).unwrap_or(other));
            }
            return Some(format!("{}{}", &text[..text.len() - list.len()], names.join(", ")));
        }
    }
    let ways = ["steps aside, somebody stands in the doorway (", "steps aside, somebody stands in the only way ("];
    for start in ways {
        if let Some(who) = text.strip_prefix(start).and_then(|s| s.strip_suffix(')')).filter(|s| name(s)) {
            let who = if who == "a player" { who } else { bot(who).unwrap_or("somebody") };
            return Some(format!("{start}{who})"));
        }
    }
    let (note, patterns) = if let Some((note, details)) = text.split_once(" (level ") {
        odds(details.strip_suffix(')')?)?;
        (note, DEFENCE)
    } else if let Some((note, details)) = text.split_once(": level ") {
        odds(details)?;
        (note, ATTACK)
    } else {
        (text, NAMED)
    };
    patterns.iter().find_map(|pattern| {
        let (before, after) = pattern.split_once('@')?;
        let who = note.strip_prefix(before)?.strip_suffix(after)?;
        name(who).then(|| format!("{before}{}{after}{}", player(who), &text[note.len()..]))
    })
}

// In a pattern a # stands for a whole number.
fn after<'a>(mut text: &'a str, pattern: &str) -> Option<&'a str> {
    let mut parts = pattern.split('#');
    text = text.strip_prefix(parts.next()?)?;
    for part in parts {
        let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest == text {
            return None;
        }
        text = rest.strip_prefix(part)?;
    }
    Some(text)
}

// The rest of duel::Odds::in_words after "level ".
fn odds(text: &str) -> Option<()> {
    let mut rest = after(text, "# against about #, health #% against #%")?;
    for extra in [
        ", # more at them",
        ", # friend(s) near",
        ", nothing to fight with",
        ", nothing to heal with",
        ", not let into a safe place yet",
    ] {
        rest = after(rest, extra).unwrap_or(rest);
    }
    (rest == ", no safe place known" || after(rest, ", # steps to safety") == Some("")).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(text: &str) -> Option<String> {
        clean(text, &["Thorvik Grim"], &crate::profile::rules().words)
    }

    #[test]
    fn only_the_moods_own_ending_is_reported() {
        let end = "is no longer in a mood for trouble";
        assert_eq!(report(end).as_deref(), Some(end));
        assert_eq!(report("picks a fight: attacking Ember").as_deref(), Some("picks a fight: attacking a player"));
        assert_eq!(report("is their old self again"), None);
    }

    #[test]
    fn nobody_on_the_watchlist_is_named() {
        for who in ["Ana Rose", "Thorvik Grim"] {
            for line in ["puts @ on the list", "takes @ off the list", "sees @ come online"] {
                assert_eq!(report(&line.replace('@', who)), Some(line.replace('@', "a player")));
            }
        }
    }

    #[test]
    fn skull_hunts_keep_only_whole_bot_names_and_known_reasons() {
        let check = |line: String| {
            let safe = line.replace("Thorvik Grim Junior", "a player").replace("Golden Rat", "a player");
            assert_eq!(report(&line), Some(safe), "{line}");
        };
        for colour in ["white", "red", "black"] {
            check(format!("goes for Thorvik Grim Junior, who has a {colour} skull"));
            for friend in ["Thorvik Grim", "Golden Rat", "a friend"] {
                check(format!("joins {friend} against Thorvik Grim Junior, who has a {colour} skull"));
            }
            check(format!("has a {colour} skull now"));
        }
        for who in ["Thorvik Grim against Golden Rat against Ana", "Golden Rat against against Thorvik Grim"] {
            assert_eq!(
                report(&format!("joins {who}, who has a white skull")),
                Some("joins a player against a player, who has a white skull".into())
            );
        }
        check("the skull is gone".into());
        check("goes for Thorvik Grim Junior, over an old score".into());
        check("goes looking for Golden Rat".into());
        assert_eq!(report("tells Thorvik Grim about Golden Rat").as_deref(), Some("tells a friend about a player"));
        check("gives up looking for Golden Rat: out of reach".into());
        check("does not go looking for Golden Rat: not today".into());
        for why in REASONS {
            check(format!("lets Golden Rat go: {why}"));
            check(format!("lets Golden Rat be: {why}"));
            let levels = format!("lets Golden Rat be: {why} (level 87 against about 70)");
            assert_eq!(report(&levels), Some(format!("lets a player be: {why}")));
        }
        for duration in ["1 minute", "60 minutes", "1 day", "3 days"] {
            check(format!("leaves Golden Rat in peace for {duration}"));
        }
        for line in [
            "lets Golden Rat go: saw Ana",
            "gives up looking for Golden Rat: saw Ana",
            "does not go looking for Golden Rat: saw Ana",
            "lets Golden Rat be: saw Ana",
            "goes for Ana, who has a Golden Rat skull",
            "goes for Ana, over an old score with Golden Rat",
            "joins Ben against Golden Rat, over an old score",
            "joins Golden Rat against Ana, who has a red skull, with Ben",
            "leaves Golden Rat in peace for 3 days with Ana",
        ] {
            assert_eq!(report(line), None);
        }
    }

    #[test]
    fn only_hunts_in_these_hours_count_across_midnight_and_log_rotation() {
        let dir = std::env::temp_dir().join(format!("otbot-hunts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut config: Config =
            toml::from_str("[[bot]]\nname = 'Thorvik Grim'\ngender = 'male'\n[[bot]]\nname = 'Ben'\ngender = 'male'")
                .unwrap();
        config.paths.runtime = dir.clone();
        let now = 20_000 * 86400 + 1800;
        let entry = |ago: u64, text: &str| format!("{} {text}\n", log::moment(now - ago));
        let start = "Thorvik Grim: goes for Golden Rat, who has a white skull";
        let older = entry(3601, start)
            + &entry(3600, "Thorvik Grim: goes for Ana, who has a red skull")
            + &entry(3599, "Thorvik Grim: leaves Ana in peace for 1 day")
            // Killed in a fight of their own making, a while after the hunt.
            + &entry(2500, "Ben: goes for Cara, who has a red skull")
            + &entry(2499, "Ben: lets Cara go: lost sight of them")
            + &entry(2488, "Ben: leaves Cara in peace for 3 days")
            + &entry(1830, start)
            + &entry(1829, "Ben: joins Thorvik Grim against Golden Rat, who has a white skull");
        std::fs::write(dir.join("otbot.log.1"), older).unwrap();
        let newer = entry(1799, "Ben: leaves Golden Rat in peace for 3 days")
            + &entry(1798, "Thorvik Grim: lets Golden Rat go: they died")
            + &entry(1797, "Ben: leaves Stranger in peace for 3 days")
            + &entry(1770, "Thorvik Grim: died")
            + &entry(1769, "Thorvik Grim: died; back in a while; trying again in 120 s")
            + &entry(1768, "Ben: died")
            + &entry(121, "Ben: is bored and in a mood for trouble")
            + &entry(120, "Ben: has a white skull now")
            + &entry(119, "Ben: has a red skull now")
            + &entry(118, "Ben: has a black skull now")
            + &entry(117, "Ben: the skull is gone")
            + &entry(0, "Ben: leaves Ana in peace for 60 minutes");
        std::fs::write(dir.join("otbot.log"), newer).unwrap();
        let out = read(&config, 1, now).unwrap();
        assert!(out.contains("Moods for trouble: 1"));
        let counts = "Hunts for a skull: 3 begun, 1 joined, 2 players fell, 1 bot died within a minute of one";
        assert!(out.ends_with(&format!("{counts}, a bot got a red skull, a bot got a black skull")), "{out}");
        assert!(["Golden", "Ana", "Cara", "Stranger"].iter().all(|name| !out.contains(name)));
        let quiet = read(&config, 1, now + 1800).unwrap();
        assert!(quiet.contains("has a red skull now") && quiet.contains("the skull is gone"));
        assert!(!quiet.contains("in peace for 3 days"));
        assert!(!quiet.contains("Hunts for a skull"));
        let joined = read(&config, 1, now + 1771).unwrap();
        assert!(joined.contains("0 begun, 1 joined, 1 player fell, 0 bots died within a minute of one"), "{joined}");
        let scores = entry(90, "Ben: goes for Ana, over an old score")
            + &entry(88, "Ben: leaves Ana in peace for 3 days")
            + &entry(60, "Thorvik Grim: goes for Golden Rat, over an old score");
        std::fs::write(dir.join("otbot.log"), scores).unwrap();
        let mixed = read(&config, 1, now).unwrap();
        assert!(mixed.contains("3 for a skull, 1 joined, 2 over an old score, 2 players fell"), "{mixed}");
        let alone = read(&config, 1, now + 1800).unwrap();
        assert_eq!(alone.matches("goes for a player, over an old score").count(), 2);
        assert!(alone.contains("2 over an old score, 1 player fell"), "{alone}");
        assert!(!alone.contains("Ana") && !alone.contains("Golden"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stories_keep_steps_coordinates_and_scores_out_of_the_text() {
        use crate::api::stories::{assert_plain, Story};
        let lines = [
            "goes hunting alone after all",
            "is home with the others, who go their own ways",
            "leaves the others behind",
            "moves on to another hunting ground",
            "has an eye on a body that is not their own",
            "has a look at a body that somebody left behind",
            "comes out again: the mark is gone",
            "keeps out of sight with the mark of a fight on them",
            "hunts on with the mark of a fight on them",
            "puts on their own outfit again",
            "chooses an outfit: Citizen",
            "changes its outfit: Hunter",
            "finds no female outfit in the outfit window, and changes nothing",
            "puts on better equipment: sword instead of its axe",
            "steps aside, somebody stands in the doorway (a player)",
            "steps aside, somebody stands in the only way (cat)",
            "wants to go to town to see Ana",
            "gets no passage from Sam: it took too long",
            "sails from town to port to see Ana",
            "leaves the beginners' island for town as a druid",
            "asks Sam again: the window closed",
            "gets nowhere with Sam: there is no way",
            "learns that Sam keeps no account for them",
            "gives Ana 2 apples",
            "sets out for something far too strong: 3 dragon, 1 snake",
            "ends the hunt after 20 minutes: out of mana (2 of 100)",
            "logs off until what waits outside has gone",
            "feels like trouble: it is late, and they have hunted for 3 hours",
            "is their old self again",
            "walks away at 60% of their health: the monsters keep coming",
            "runs for it at 34% of their health",
        ];
        let groups = GROUPS.iter().map(|(start, _)| start.replace('#', "34") + "Ana, Bea");
        let named = NAMED.iter().map(|pattern| pattern.replace('@', "Ana"));
        for line in lines.into_iter().map(String::from).chain(groups).chain(named) {
            let story = Story::from(line).at(None);
            assert_plain(&story.text);
            assert!(story.detail.is_none());
        }
        let odds = "level 12 against about 9, health 80% against 90%, 2 friend(s) near, 15 steps to safety";
        for pattern in DEFENCE.iter().chain(ATTACK) {
            let text = pattern.replace('@', "Thorvik Grim");
            let story = if DEFENCE.contains(pattern) {
                Story::defence(text.clone(), odds)
            } else {
                Story::attack(text.clone(), odds)
            };
            assert_eq!(report(&story.log).as_deref(), Some(story.log.as_str()));
            let event = story.at(None);
            assert_eq!(event.text, text);
            assert_plain(&event.text);
            assert!(event.detail.unwrap().contains(odds));
        }
    }

    #[test]
    fn only_a_whole_bot_name_survives_in_every_place_a_player_can_be_named() {
        let odds = "level 12 against about 9, health 80% against 90%, 2 friend(s) near, 15 steps to safety";
        let cases = [(NAMED, String::new()), (DEFENCE, format!(" ({odds})")), (ATTACK, format!(": {odds}"))];
        for (patterns, tail) in cases {
            for pattern in patterns {
                let note = |who| pattern.replace('@', who) + &tail;
                for player in ["Golden Rat", "Thorvik", "Thorvik Grim Junior"] {
                    assert_eq!(report(&note(player)), Some(note("a player")), "{pattern}");
                }
                assert_eq!(report(&note("Thorvik Grim")), Some(note("Thorvik Grim")), "{pattern}");
            }
        }
        assert_eq!(report("Golden Rat attacked them").unwrap(), "a player attacked them");
        assert_eq!(report("sets out with Thorvik Grim, Golden Rat").unwrap(), "sets out with Thorvik Grim, a player");
        let way = "steps aside, somebody stands in the doorway";
        assert_eq!(report(&format!("{way} (Golden Rat)")).unwrap(), format!("{way} (somebody)"));
        let runs = "runs for it at 34% of their health, from";
        let foes = report(&format!("{runs} golden rat, thorvik grim, rat")).unwrap();
        assert_eq!(foes, format!("{runs} somebody, Thorvik Grim, somebody"));
        assert_eq!(report("is done with Golden Rat: got away, says hello"), None);
        assert_eq!(report(&format!("runs from Golden Rat: it goes badly ({odds}, hello)")), None);
        assert_eq!(report("was asked by Golden Rat to leave the place, and goes: hello"), None);
    }

    #[test]
    fn speech_cannot_supply_a_name_a_word_or_a_log_line() {
        let forged = "hears X: 2026-12-28 10:00:00Z Thorvik Grim: takes: 1 sword";
        assert_eq!(report(forged).unwrap(), "hears a player");
        assert_eq!(report("hears Golden Rat: hi").unwrap(), "hears a player");
        assert_eq!(report("hears Thorvik Grim: Golden Rat").unwrap(), "hears a bot");
        assert_eq!(report("says: hi Golden Rat").unwrap(), "says something");
        assert_eq!(report("says: deposit all please").unwrap(), "says something");
        for said in ["hi", "trade", "yes", "bye", "balance", "deposit all"] {
            let text = format!("says: {said}");
            assert_eq!(report(&text), Some(text));
        }
    }

    #[test]
    fn no_free_text_from_travel_gifts_errors_or_an_unfamiliar_entry() {
        for text in [
            "wants to go to town to see Golden Rat",
            "sailed from town to port to see Golden Rat",
            "got 2 apples from Golden Rat",
            "gives Golden Rat 2 apples",
            "while taking something: Golden Rat says hello",
            "the server refused the login: private account",
            "logged out: private password",
            "could not write private/file",
            "Golden Rat saw somebody",
        ] {
            assert_eq!(report(text), None, "{text}");
        }
    }

    #[test]
    fn giving_up_says_why_and_not_whom_it_was_for() {
        let nowhere = "gets nowhere for 1.0 minutes at 1, 2, 3 and gives up";
        assert_eq!(report(&format!("{nowhere}: helping Golden Rat")).unwrap(), nowhere);
        assert_eq!(
            report("gives up on travel (at: sail > to Thais, to see Golden Rat)").unwrap(),
            "gives up on travel"
        );
        let walk = "the walk: there is no way: from 1, 2, 7 to 3, 4, 7)";
        let gives_up = format!("gives up on meet_people (at: beside Golden Rat; {walk}");
        assert_eq!(report(&gives_up).unwrap(), format!("gives up on meet_people ({walk}"));
        assert_eq!(report("gives up on Golden Rat (at: idle)"), None);
    }

    #[test]
    fn ordinary_deeds_are_unchanged() {
        for deed in [
            "leaves because of a player with a white skull",
            "leaves because of a player with a red skull",
            "leaves because of a player with a black skull",
            "takes: 1 sword",
            "uses: health potion",
            "eats: bread",
            "casts: exura",
            "puts on: 1 hat",
            "puts away: 2 arrows",
            "picks up: 1 coin",
            "buys: 3 apples",
            "sells: 4 spears",
            "logs off for 30 minutes",
            "turns to: nothing (nothing is worth doing right now)",
            "ends the hunt after 20 minutes: time to go",
            "gets nowhere with Cornelia: there is no way",
            "chooses the hunting ground at 1, 2, 7 (ghoul)",
            "chooses the hunting ground at 1, 2, 7 (ghoul), tired of giant rat",
        ] {
            assert_eq!(report(deed).as_deref(), Some(deed));
        }
    }

    #[test]
    fn only_the_hours_asked_for_across_log_parts_oldest_first() {
        let dir = std::env::temp_dir().join(format!("otbot-report-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut config: Config = toml::from_str("[[bot]]\nname = 'Thorvik Grim'\ngender = 'male'").unwrap();
        config.paths.runtime = dir.clone();
        let now = 1_798_203_909;
        let entry = |at, text: &str| format!("{} {text}\n", log::moment(at));
        let first = entry(now - 3600, "Thorvik Grim: logged in");
        let last = entry(now, "Thorvik Grim: logged out");
        std::fs::write(dir.join("otbot.log.5"), entry(now - 3601, "otbot: stopped") + &first).unwrap();
        let middle = entry(now - 60, "otbot: behavior files reloaded");
        std::fs::write(dir.join("otbot.log.1"), &middle).unwrap();
        let hidden = entry(now, "Golden Rat: takes: 1 sword")
            + &entry(now, "Thorvik: logged in")
            + &entry(now, "Golden Rat")
            + &entry(now, "Thorvik Grim: Golden Rat whispers hello")
            + &entry(now, "otbot: cannot write private/file")
            + &entry(now, "otbot: the API answers on a private address");
        std::fs::write(dir.join("otbot.log"), hidden + &last + &entry(now + 1, "otbot: stopped")).unwrap();
        let out = read(&config, 1, now).unwrap();
        assert!(out.ends_with(&(first + &middle + &last + "6 lines of other kinds were left out (cannot, the)")));
        assert!(!out.contains("Golden") && !out.contains("private") && !out.contains("hello"), "{out}");
        let chat = entry(now, "Thorvik Grim: says in the channel: watch out, Golden Rat hit me");
        std::fs::write(dir.join("otbot.log.2"), chat.repeat(2)).unwrap();
        let out = read(&config, 1, now).unwrap();
        assert!(out.contains("Lines said in the channel: 2") && !out.contains("Golden Rat"));
        assert!(tell(&config, None).unwrap().contains("last 12 hours, 1 bot(s)"));
        assert!(read(&config, 168, now).unwrap().contains("otbot: stopped"));
        assert!(tell(&config, Some(169)).is_err() && tell(&config, Some(0)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
