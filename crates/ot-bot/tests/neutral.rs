//! The bots are not tied to one version of the game: what they sense, know and
//! decide is written in the words of `ot-game`. Only the profile names versions.
//!
//! Nor are they tied to one server's files: what they learn from them comes in the
//! words of `ot-data`. Only the profile names the reader that understands them.
//!
//! Nor to one server's rules and words: those come as a `Rules` value. Only the
//! profile writes one out.

use std::path::{Path, PathBuf};

/// The crates that belong to one version of the wire.
const VERSIONS: &[&str] = &["ot_protocol"];
/// The readers of one kind of server's data files, as code names them.
const READERS: &[&str] = &["ot_data::tfs", "tfs::", "ot_data::canary", "canary::"];
/// The one file of the program that may name them.
const PROFILE: &str = "profile.rs";
/// A handful of the lines a server writes and the words it understands, which
/// the bots once had written into their code: enough to notice one coming back.
const SERVER_WORDS: &[&str] = &[
    "due to an attack by",
    "account balance is",
    "You have deposited",
    "You were healed by",
    "You are full.",
    "platinum coin",
    "remains of ",
    "only clients with protocol",
    "Server is ",
];

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// The lines under `src` that `named` finds fault with, in the files `checked` lets in.
fn offenders(src: &Path, checked: impl Fn(&Path) -> bool, named: impl Fn(&Path, &str) -> bool) -> Vec<String> {
    let mut files = Vec::new();
    sources(src, &mut files);
    let mut offenders = Vec::new();
    for file in files.iter().filter(|file| checked(file)) {
        let text = std::fs::read_to_string(file).unwrap();
        for (number, line) in text.lines().enumerate() {
            if named(file, line) {
                offenders.push(format!(
                    "{}:{}: {}",
                    file.strip_prefix(src).unwrap().display(),
                    number + 1,
                    line.trim()
                ));
            }
        }
    }
    offenders
}

#[test]
fn only_the_profile_knows_a_version_of_the_game_by_name() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(src.join("brain/mod.rs").is_file(), "the brain is where it was looked for");
    let offenders = offenders(
        &src,
        |file| !file.ends_with(PROFILE),
        |_, line| VERSIONS.iter().any(|version| line.contains(version)),
    );
    assert!(offenders.is_empty(), "a version of the game is named outside the profile:\n{}", offenders.join("\n"));
}

#[test]
fn only_the_profile_knows_a_reader_of_data_files_by_name() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(src.join("knowledge.rs").is_file(), "the knowledge is where it was looked for");
    let offenders =
        offenders(&src, |file| !file.ends_with(PROFILE), |_, line| READERS.iter().any(|reader| line.contains(reader)));
    assert!(offenders.is_empty(), "a reader of data files is named outside the profile:\n{}", offenders.join("\n"));
}

#[test]
fn the_neutral_picture_of_the_data_names_no_reader() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ot-data/src");
    let readers = ["tfs", "canary"];
    for reader in readers {
        assert!(src.join(reader).join("mod.rs").is_file(), "the reader {reader} is where it was looked for");
    }
    assert!(src.join("items.rs").is_file(), "the picture is where it was looked for");
    // The only lines that may: where the crate says the readers' modules are there.
    let declared = |file: &Path, line: &str| {
        file.ends_with("src/lib.rs") && readers.iter().any(|reader| line.trim() == format!("pub mod {reader};"))
    };
    let offenders = offenders(
        &src,
        |file| !readers.iter().any(|reader| file.starts_with(src.join(reader))),
        |file, line| readers.iter().any(|reader| line.to_lowercase().contains(reader)) && !declared(file, line),
    );
    assert!(offenders.is_empty(), "the neutral part of ot-data speaks of a reader:\n{}", offenders.join("\n"));
}

#[test]
fn the_neutral_crate_depends_on_no_version() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ot-game/Cargo.toml");
    let text = std::fs::read_to_string(manifest).unwrap();
    let dependencies = text.split("[dependencies]").nth(1).unwrap_or("");
    assert!(!dependencies.contains("ot-protocol"), "ot-game must not depend on a version of the wire");
}

/// The part of a source file that is the program itself: what comes before its
/// tests, which stand at the end of a file or in a folder of their own.
fn before_the_tests(text: &str) -> &str {
    let tests = ["#[cfg(test)]\nmod tests", "#[cfg(test)]\npub(crate) mod tests"];
    let end = tests.iter().filter_map(|start| text.find(start)).min().unwrap_or(text.len());
    &text[..end]
}

#[test]
fn only_the_profile_writes_out_a_servers_own_lines_and_words() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let profile = std::fs::read_to_string(src.join(PROFILE)).unwrap();
    let mut files = Vec::new();
    sources(&src, &mut files);
    let mut offenders = Vec::new();
    let tests = src.join("brain/tests");
    assert!(tests.is_dir(), "the brain's tests are where they were looked for");
    for file in files.iter().filter(|file| !file.ends_with(PROFILE) && !file.starts_with(&tests)) {
        let text = std::fs::read_to_string(file).unwrap();
        // What a comment quotes to explain itself is no text the program acts on.
        let code = before_the_tests(&text).lines().enumerate().filter(|(_, line)| !line.trim_start().starts_with("//"));
        for (number, line) in code {
            if SERVER_WORDS.iter().any(|words| line.contains(words)) {
                let name = file.strip_prefix(&src).unwrap().display();
                offenders.push(format!("{name}:{}: {}", number + 1, line.trim()));
            }
        }
    }
    assert!(offenders.is_empty(), "a server's own words are written outside the profile:\n{}", offenders.join("\n"));
    // And the scan looks for what is really there to be found.
    for words in SERVER_WORDS {
        assert!(before_the_tests(&profile).contains(words), "the profile no longer has {words}: the scan is stale");
    }
}

/// What nobody but the profile may ask about: which server this is, or which of
/// its cities.
#[test]
fn neither_the_mind_nor_the_shipped_behavior_names_a_server_or_a_city() {
    let bot = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src = bot.join("src");
    let rules = ot_bot::profile::Profile::named("canary-860").unwrap().rules();
    assert!(rules.cities.len() > 5, "the profile has the cities");
    let mut names: Vec<String> = rules.cities.iter().map(|city| city.to_lowercase()).collect();
    names.extend(["canary".into(), "tfs".into()]);
    let mut files = Vec::new();
    sources(&src, &mut files);
    sources(&bot.join("../ot-game/src"), &mut files);
    let mut texts: Vec<(PathBuf, String)> = Vec::new();
    for file in files.into_iter().filter(|file| !file.ends_with(PROFILE)) {
        let text = std::fs::read_to_string(&file).unwrap();
        texts.push((file, before_the_tests(&text).to_string()));
    }
    let shipped = std::fs::read_dir(bot.join("../../behavior")).unwrap().map(|file| file.unwrap().path());
    let before = texts.len();
    texts.extend(shipped.map(|file| (file.clone(), std::fs::read_to_string(&file).unwrap())));
    assert!(before > 20 && texts.len() > before + 3, "the files are where they were looked for");
    let mut offenders = Vec::new();
    for (file, text) in &texts {
        let comment = |line: &str| line.trim_start().starts_with("//") || line.trim_start().starts_with('#');
        for (number, line) in text.lines().enumerate().filter(|(_, line)| !comment(line)) {
            let line = line.to_lowercase();
            if names.iter().any(|name| line.contains(name.as_str())) {
                offenders.push(format!("{}:{}: {}", file.display(), number + 1, line.trim()));
            }
        }
    }
    assert!(offenders.is_empty(), "a server or a city is named outside the profile:\n{}", offenders.join("\n"));
}
