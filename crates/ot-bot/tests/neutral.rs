//! The bots are not tied to one version of the game: what they sense, know and
//! decide is written in the words of `ot-game`. Only the profile names versions.

use std::path::{Path, PathBuf};

/// The crates that belong to one version of the wire.
const VERSIONS: &[&str] = &["ot_protocol"];
/// The one file of the program that may name them.
const PROFILE: &str = "profile.rs";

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

#[test]
fn only_the_profile_knows_a_version_of_the_game_by_name() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    assert!(files.iter().any(|file| file.ends_with("brain/mod.rs")), "the brain is where it was looked for");
    let mut offenders = Vec::new();
    for file in files.iter().filter(|file| !file.ends_with(PROFILE)) {
        let text = std::fs::read_to_string(file).unwrap();
        for (number, line) in text.lines().enumerate() {
            if VERSIONS.iter().any(|version| line.contains(version)) {
                offenders.push(format!(
                    "{}:{}: {}",
                    file.strip_prefix(&src).unwrap().display(),
                    number + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(offenders.is_empty(), "a version of the game is named outside the profile:\n{}", offenders.join("\n"));
}

#[test]
fn the_neutral_crate_depends_on_no_version() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ot-game/Cargo.toml");
    let text = std::fs::read_to_string(manifest).unwrap();
    let dependencies = text.split("[dependencies]").nth(1).unwrap_or("");
    assert!(!dependencies.contains("ot-protocol"), "ot-game must not depend on a version of the wire");
}
