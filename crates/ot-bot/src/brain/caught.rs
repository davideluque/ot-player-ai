//! A thief that is caught: somebody near complains about the body it has just emptied.
//! It knows well that it stole. By its nature it says sorry and lets it be for a good
//! while, runs off, or gets cheeky and goes on. Asked again, even the cheeky ones go.

use crate::brain::company::{meant, words_of};
use crate::config::Personality;
use crate::rng::Rng;

/// A complaint so long after it took something is about that.
const ABOUT_IT_SECONDS: f64 = 60.0;
/// Who complains again within this time has done so before.
const AGAIN_SECONDS: f64 = 900.0;
/// How long it takes to answer: least and most.
const THINKS_SECONDS: (f64, f64) = (0.8, 2.5);
/// How long one that is sorry leaves the bodies of others alone: least and most.
const SORRY_SECONDS: (f64, f64) = (2400.0, 7200.0);
/// ... and one that has run off.
const LIES_LOW_SECONDS: (f64, f64) = (300.0, 1200.0);

/// What people say to a thief, and what it says to them. `{name}` is the other one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub complaints: Vec<String>,
    pub sorry: Vec<String>,
    pub cheeky: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    GivesIn,
    RunsOff,
    Cheeky,
}

impl Reply {
    /// For how long it keeps its hands off what others killed, after this answer.
    pub fn hands_off(self, rng: &mut Rng) -> Option<f64> {
        let (least, most) = match self {
            Self::GivesIn => SORRY_SECONDS,
            Self::RunsOff => LIES_LOW_SECONDS,
            Self::Cheeky => return None,
        };
        Some(rng.range(least, most))
    }
}

#[derive(Debug, Default)]
pub struct Caught {
    /// When it last took something that was not its own.
    took_at: Option<f64>,
    /// Who has complained, by lower-case name, and when.
    complaints: Vec<(String, f64)>,
    /// What it is about to answer, to whom, and when.
    reply: Option<(String, Reply, f64)>,
}

/// Whether somebody calls it a thief, in the words of the data files. `said` is without
/// the bot's own name. A phrase with "=" before it counts only when nothing else is said:
/// "my loot!" is a complaint, "what is my loot worth" is none.
pub fn complains(said: &[String], lines: &Lines) -> bool {
    let (alone, others): (Vec<_>, Vec<_>) = lines.complaints.iter().cloned().partition(|line| line.starts_with('='));
    alone.iter().any(|line| words_of(line) == said) || meant(said, &others).is_some()
}

impl Caught {
    pub fn has_taken(&mut self, now: f64) {
        self.took_at = Some(now);
    }

    /// Whether a complaint heard now would be about what it did.
    pub fn is_guilty(&self, now: f64) -> bool {
        self.took_at.is_some_and(|at| now - at <= ABOUT_IT_SECONDS)
    }

    /// Somebody near has complained.
    ///
    /// Who is no `thief` took it for left behind, and is sorry.
    pub fn hears(&mut self, name: &str, thief: bool, personality: &Personality, rng: &mut Rng, now: f64) {
        if !self.is_guilty(now) || self.reply.is_some() {
            return;
        }
        let who = name.to_lowercase();
        self.complaints.retain(|(_, at)| now - at < AGAIN_SECONDS);
        let before = self.complaints.iter().filter(|(other, _)| *other == who).count();
        self.complaints.push((who, now));
        let reply = if thief { decide(personality, before, rng) } else { Reply::GivesIn };
        self.reply = Some((name.to_string(), reply, now + rng.range(THINKS_SECONDS.0, THINKS_SECONDS.1)));
    }

    /// What it does about a complaint, once it has thought about it.
    pub fn answers(&mut self, now: f64) -> Option<(String, Reply)> {
        let (name, reply, _) = self.reply.take_if(|(_, _, at)| now >= *at)?;
        // This theft is answered for.
        self.took_at = None;
        Some((name, reply))
    }
}

/// `before`: how often the same one has complained lately.
fn decide(personality: &Personality, before: usize, rng: &mut Rng) -> Reply {
    let again = before as f64;
    let cheeky = (0.1 + 0.6 * personality.brave) / (1.0 + 2.0 * again);
    let gives_in = 0.2 + 0.5 * personality.patient;
    let runs = 0.2 + 0.6 * (1.0 - personality.brave) + 0.4 * again;
    let lot = rng.range(0.0, cheeky + gives_in + runs);
    match lot {
        lot if lot < cheeky => Reply::Cheeky,
        lot if lot < cheeky + gives_in => Reply::GivesIn,
        _ => Reply::RunsOff,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How a thousand of one kind answer: give in, run off, get cheeky.
    fn answers(brave: f64, before: usize) -> [usize; 3] {
        let (mut rng, mut counts) = (Rng::seeded(5), [0; 3]);
        for _ in 0..1000 {
            counts[decide(&Personality { brave, ..Personality::default() }, before, &mut rng) as usize] += 1;
        }
        counts
    }

    #[test]
    fn the_bold_get_cheeky_the_timid_run_and_asked_again_most_go() {
        let (timid, bold) = (answers(0.0, 0), answers(1.0, 0));
        assert!(bold[2] > 3 * timid[2] && timid[1] > 2 * bold[1], "{timid:?} {bold:?}");
        assert!(timid.iter().chain(&bold).all(|n| *n > 20), "nobody is always the same: {timid:?} {bold:?}");
        let asked_again = answers(1.0, 2);
        assert!(asked_again[2] * 2 < bold[2] && asked_again[1] > 500, "{asked_again:?}");
    }

    #[test]
    fn it_answers_once_after_a_moment_and_only_for_what_it_did() {
        let (mut caught, mut rng, me) = (Caught::default(), Rng::seeded(1), Personality::default());
        caught.hears("Ana", true, &me, &mut rng, 5.0);
        assert_eq!(caught.answers(60.0), None, "it has done nothing");
        caught.has_taken(100.0);
        caught.hears("Ana", true, &me, &mut rng, 110.0);
        caught.hears("Bruno", true, &me, &mut rng, 110.2);
        assert_eq!(caught.answers(110.5), None, "nobody answers in the same moment");
        assert_eq!(caught.answers(113.0).unwrap().0, "Ana");
        caught.hears("Ana", true, &me, &mut rng, 114.0);
        assert_eq!(caught.answers(120.0), None, "that is settled");
        caught.has_taken(200.0);
        caught.hears("Ana", true, &me, &mut rng, 200.0 + ABOUT_IT_SECONDS + 1.0);
        assert_eq!(caught.answers(300.0), None, "too long ago");
        // An honest one had thought that nobody wanted it.
        for seed in 0..30 {
            let bold = Personality { brave: 1.0, patient: 0.0, ..me };
            caught.has_taken(400.0);
            caught.hears("Ana", false, &bold, &mut Rng::seeded(seed), 401.0);
            assert_eq!(caught.answers(410.0).unwrap().1, Reply::GivesIn);
        }
    }

    #[test]
    fn whoever_gives_in_keeps_its_hands_off_for_a_good_while() {
        let mut rng = Rng::seeded(3);
        for _ in 0..50 {
            let (sorry, low) =
                (Reply::GivesIn.hands_off(&mut rng).unwrap(), Reply::RunsOff.hands_off(&mut rng).unwrap());
            assert!((2400.0..=7200.0).contains(&sorry) && (300.0..=1200.0).contains(&low));
        }
        assert_eq!(Reply::Cheeky.hands_off(&mut rng), None);
    }

    #[test]
    fn the_shipped_words_are_understood_and_small_talk_is_not() {
        let shipped = include_str!("../../../../behavior/temperament.toml").to_string();
        let rest = "[goal.rest]\nplan = \"rest\"\nscore = [{ input = \"always\" }]\n[plan.rest]\nsteps = [{ wait = [1, 2] }]\n";
        let sources = [("temperament.toml".into(), shipped), ("rest.toml".into(), rest.into())];
        let behavior = crate::brain::data::Behavior::from_sources(&sources, &[], crate::profile::rules()).unwrap();
        let (lines, bots) = (&behavior.temperaments.thief_lines, &behavior.temperaments.quarrel_lines);
        let heard = |text: &str| complains(&words_of(text), lines);
        for text in [
            "my loot!",
            "hey, that's my loot!",
            "thief",
            "give it back",
            "stop stealing pls",
            "ladrón",
            "ese loot es mio",
        ] {
            assert!(heard(text), "{text}");
        }
        for text in
            ["hi", "nice loot", "what level are you", "good luck", "where can I sell my loot?", "what is my loot worth"]
        {
            assert!(!heard(text), "{text}");
        }
        assert!(bots.thief.iter().all(|line| heard(&line.replace("{name}", ""))), "what the bots say themselves");
        assert!(!lines.sorry.is_empty() && !lines.cheeky.is_empty());
    }
}
