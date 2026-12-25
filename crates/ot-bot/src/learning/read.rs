//! Reads recordings, whoever wrote them, and sums up what can be learned.

use super::habits::{Habits, Observed};
use super::routes::{Route, Routes};
use super::{Header, Line, VERSION};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// No recording is longer than this: a line that says so is broken.
pub const LONGEST_MS: u64 = 7 * 24 * 3600 * 1000;

/// One file, read.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub header: Header,
    pub lines: Vec<Line>,
    /// Lines that were passed over: of a kind this program does not know, or broken.
    pub passed_over: usize,
}

impl Recording {
    pub fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        Self::read(BufReader::new(file)).with_context(|| format!("cannot read {}", path.display()))
    }

    pub fn read(from: impl BufRead) -> Result<Self> {
        let mut texts = from.split(b'\n');
        let first = texts.next().context("the file is empty")??;
        // Another version may have another header: only the version counts at first.
        let first: serde_json::Value = serde_json::from_slice(&first).context("the first line is no header")?;
        match first["learning"].as_u64() {
            Some(version) if version == u64::from(VERSION) => {}
            Some(version) => bail!("it has version {version} of the format, and this program knows version {VERSION}"),
            None => bail!("the first line does not say which version of the format this is"),
        }
        let header = serde_json::from_value(first).context("the first line is no header")?;
        let (mut lines, mut passed_over, mut last) = (Vec::new(), 0, 0);
        for text in texts {
            let text = text?;
            if text.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match serde_json::from_slice::<Line>(&text) {
                Ok(line) if (last..=LONGEST_MS).contains(&line.t) => {
                    last = line.t;
                    lines.push(line);
                }
                _ => passed_over += 1,
            }
        }
        Ok(Self { header, lines, passed_over })
    }

    /// How long it is, in milliseconds.
    pub fn length(&self) -> u64 {
        self.lines.last().map_or(0, |line| line.t)
    }
}

/// What came out of some recordings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Learned {
    pub learning: u32,
    pub files: usize,
    pub lines: usize,
    pub lines_passed_over: usize,
    pub habits: Habits,
    #[serde(rename = "route")]
    pub routes: Vec<Route>,
}

/// Takes in one recording after the other, so that only one at a time is in memory.
#[derive(Default)]
pub struct Learner {
    files: usize,
    lines: usize,
    passed_over: usize,
    observed: Observed,
    routes: Routes,
}

impl Learner {
    pub fn take(&mut self, recording: &Recording) {
        self.files += 1;
        self.lines += recording.lines.len();
        self.passed_over += recording.passed_over;
        let travels = super::routes::travels(recording);
        self.observed.take(recording, &travels.stays);
        for walk in travels.walks {
            self.routes.take(walk);
        }
    }

    pub fn learned(self) -> Learned {
        Learned {
            learning: VERSION,
            files: self.files,
            lines: self.lines,
            lines_passed_over: self.passed_over,
            habits: self.observed.habits(),
            routes: self.routes.most_taken(),
        }
    }
}

const ABOUT: &str = "\
# What `otbot learn` found in recordings; docs/learning-format.md says what it means.
# Of each measure: how often it was seen, and what a tenth of all cases are below,
# what half are below, and what a tenth are above.
";

/// What `otbot learn` prints, and what it complains about: a file that cannot be
/// read is passed over, as long as there is another.
pub fn learn(files: &[impl AsRef<Path>]) -> Result<(String, Vec<String>)> {
    let (mut learner, mut complaints) = (Learner::default(), Vec::new());
    for file in files {
        match Recording::open(file.as_ref()) {
            Ok(recording) => learner.take(&recording),
            Err(error) => complaints.push(format!("{error:#}")),
        }
    }
    if learner.files == 0 {
        bail!("nothing to learn from: {}", complaints.join("; "));
    }
    Ok((format!("{ABOUT}{}", toml::to_string(&learner.learned())?), complaints))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learning::{Saw, What};

    fn read(text: &str) -> Result<Recording> {
        Recording::read(text.as_bytes())
    }

    #[test]
    fn what_is_not_known_is_passed_over_and_a_line_cut_off_is_no_harm() {
        let text = r#"{"learning":1,"began":5,"colour":"green"}
{"t":1,"saw":"died","why":"a new field"}
{"t":2,"saw":"a_new_kind","n":3}
{"t":3,"did":"dance"}
{"t":0,"saw":"gap"}
{"t":99999999999999,"saw":"gap"}

{"t":4,"saw":"gap"}
{"t":5,"saw":"ste"#;
        let recording = read(text).unwrap();
        let what: Vec<&What> = recording.lines.iter().map(|line| &line.what).collect();
        assert_eq!(what, [&What::Saw(Saw::Died), &What::Saw(Saw::Gap)]);
        assert_eq!((recording.passed_over, recording.length()), (5, 4));
    }

    #[test]
    fn another_version_and_another_kind_of_file_are_refused() {
        let error = |text: &str| format!("{:#}", read(text).unwrap_err());
        assert!(error("{\"learning\":2,\"start\":5}").contains("version 2"));
        for text in ["", "hello", "{\"t\":1}", "{\"learning\":1}"] {
            assert!(read(text).is_err(), "{text}");
        }
    }
}
