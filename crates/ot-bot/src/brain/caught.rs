//! A thief that is caught: somebody near complains about the body it has just emptied.
//! It knows well that it stole. By its nature it says sorry and lets it be for a good
//! while, runs off, or gets cheeky and goes on. Asked again, even the cheeky ones go.

use crate::brain::company::{meant, without_name, words_of};
use crate::config::Personality;
use crate::day::talks::{Line, Outcome, Reply as Answer};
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

/// Something it took that was not its own.
#[derive(Debug)]
struct Theft {
    /// Which body that was.
    body: u64,
    at: f64,
    /// Who got a cheeky answer about it, by lower-case name.
    cheeky_to: Option<String>,
    /// There is nothing more to say about it.
    settled: bool,
}

#[derive(Debug)]
struct Pending {
    body: u64,
    name: String,
    reply: Reply,
    due: f64,
    answer: Option<Answer>,
}

#[derive(Debug, Default)]
pub struct Caught {
    /// It is no thief: it took the body for left behind, and is sorry.
    pub honest: bool,
    /// What it took last.
    theft: Option<Theft>,
    /// Who has complained, by lower-case name, and when.
    complaints: Vec<(String, f64)>,
    /// What it is about to answer: about which body, to whom, and when.
    replies: Vec<Pending>,
}

/// Whether somebody calls it a thief, in the words of the data files. `said` is without
/// the bot's own name. A phrase with "=" before it counts only when nothing else is said:
/// "my loot!" is a complaint, "what is my loot worth" is none.
pub fn complains(said: &[String], lines: &Lines) -> bool {
    let (alone, others): (Vec<_>, Vec<_>) = lines.complaints.iter().cloned().partition(|line| line.starts_with('='));
    alone.iter().any(|line| words_of(line) == said) || meant(said, &others).is_some()
}

/// The words without the bot's name; none if they are for somebody else in sight: "give
/// that back, Bruno" is Bruno's business, and with a Bruno Silva about his full name is
/// not taken for another Bruno's.
pub fn said_to(text: &str, speaker: &str, me: &str, others: &[String]) -> Option<Vec<String>> {
    let said = words_of(text);
    // How many words of the name are in there, if all of them are.
    let full = |name: &str| {
        let name = words_of(name);
        let there = !name.is_empty() && said.windows(name.len()).any(|w| w == name.as_slice());
        if there {
            name.len()
        } else {
            0
        }
    };
    let (rest, _) = without_name(&said, me, others);
    let is_meant = |other: &String| {
        !other.eq_ignore_ascii_case(speaker) && (full(other) > full(me) || without_name(&rest, other, &[]).1)
    };
    (!others.iter().any(is_meant)).then_some(rest)
}

impl Caught {
    /// It has its hand in this body, or has taken something out of it. As long as it is the
    /// same body, that is one theft.
    pub fn has_taken(&mut self, body: u64, now: f64) {
        match &mut self.theft {
            Some(theft) if theft.body == body => theft.at = now,
            _ => self.theft = Some(Theft { body, at: now, cheeky_to: None, settled: false }),
        }
    }

    /// Whether a complaint heard now would be about what it did.
    pub fn is_guilty(&self, now: f64) -> bool {
        self.theft.as_ref().is_some_and(|theft| now - theft.at <= ABOUT_IT_SECONDS)
    }

    /// Somebody near has complained. One theft gets one answer; only whoever got a cheeky
    /// one and complains again gets another. What is still to be said about the theft before
    /// has nothing to do with it.
    pub fn hears(&mut self, name: &str, personality: &Personality, rng: &mut Rng, now: f64) {
        self.complaint(name, personality, rng, now, None);
    }

    pub(super) fn complaint(
        &mut self,
        name: &str,
        personality: &Personality,
        rng: &mut Rng,
        now: f64,
        line: Option<&Line>,
    ) {
        if let Some(line) = line {
            line.reason(Outcome::Order);
        }
        let who = name.to_lowercase();
        let waits = |body: u64| self.replies.iter().any(|p| p.body == body);
        let open = |theft: &&Theft| {
            !theft.settled && theft.cheeky_to.as_ref().is_none_or(|to| *to == who) && !waits(theft.body)
        };
        let Some(body) = self.theft.as_ref().filter(open).map(|theft| theft.body).filter(|_| self.is_guilty(now))
        else {
            return;
        };
        self.complaints.retain(|(_, at)| now - at < AGAIN_SECONDS);
        let before = self.complaints.iter().filter(|(other, _)| *other == who).count();
        self.complaints.push((who, now));
        let reply = if self.honest { Reply::GivesIn } else { decide(personality, before, rng) };
        let due = now + rng.range(THINKS_SECONDS.0, THINKS_SECONDS.1);
        let answer = line.map(|line| line.expecting(false));
        self.replies.push(Pending { body, name: name.into(), reply, due, answer });
    }

    /// It was asked to leave, and goes: that is its answer to everything.
    pub fn goes(&mut self) {
        self.replies.clear();
        if let Some(theft) = &mut self.theft {
            theft.settled = true;
        }
    }

    /// What it does about a complaint, once it has thought about it.
    pub fn answers(&mut self, now: f64) -> Option<(String, Reply)> {
        self.answer_to(now).map(|(name, reply, _)| (name, reply))
    }

    pub(super) fn answer_to(&mut self, now: f64) -> Option<(String, Reply, Option<Answer>)> {
        let due = self.replies.iter().position(|p| now >= p.due)?;
        let Pending { body, name, reply, answer, .. } = self.replies.remove(due);
        if let Some(theft) = self.theft.as_mut().filter(|theft| theft.body == body) {
            // Answered for, unless they insist.
            if reply == Reply::Cheeky && theft.cheeky_to.is_none() {
                theft.cheeky_to = Some(name.to_lowercase());
            } else {
                theft.settled = true;
            }
        }
        Some((name, reply, answer))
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
        let (me, mut cheeky) = (Personality::default(), 0);
        for seed in 0..40 {
            let (mut caught, mut rng) = (Caught::default(), Rng::seeded(seed));
            caught.hears("Ana", &me, &mut rng, 5.0);
            assert_eq!(caught.answers(60.0), None, "it has done nothing");
            caught.has_taken(1, 100.0);
            caught.hears("Ana", &me, &mut rng, 110.0);
            caught.hears("Bruno", &me, &mut rng, 110.2);
            assert_eq!(caught.answers(110.5), None, "nobody answers in the same moment");
            let (name, reply) = caught.answers(113.0).unwrap();
            assert_eq!(name, "Ana");
            // The body is still open, and that is no new theft.
            caught.has_taken(1, 113.5);
            assert!(caught.is_guilty(114.0), "it knows what the talk is about");
            caught.hears("Bruno", &me, &mut rng, 114.0);
            assert_eq!(caught.answers(120.0), None, "it has answered for that one");
            // Only a cheeky answer lets them ask again, and that once.
            caught.hears("Ana", &me, &mut rng, 121.0);
            assert_eq!(caught.answers(125.0).is_some(), reply == Reply::Cheeky);
            cheeky += usize::from(reply == Reply::Cheeky);
            caught.has_taken(1, 125.5);
            caught.hears("Ana", &me, &mut rng, 126.0);
            assert_eq!(caught.answers(130.0), None, "that is settled");
            // The next body is another matter.
            caught.has_taken(2, 200.0);
            caught.hears("Bruno", &me, &mut rng, 201.0);
            assert_eq!(caught.answers(205.0).unwrap().0, "Bruno");
            caught.has_taken(3, 300.0);
            caught.hears("Ana", &me, &mut rng, 300.0 + ABOUT_IT_SECONDS + 1.0);
            assert_eq!(caught.answers(400.0), None, "too long ago");
        }
        assert!((1..40).contains(&cheeky), "{cheeky}");
        // An honest one had thought that nobody wanted it.
        for seed in 0..30 {
            let bold = Personality { brave: 1.0, patient: 0.0, ..me };
            let mut caught = Caught { honest: true, ..Caught::default() };
            caught.has_taken(1, 400.0);
            caught.hears("Ana", &bold, &mut Rng::seeded(seed), 401.0);
            assert_eq!(caught.answers(410.0).unwrap().1, Reply::GivesIn);
        }
    }

    #[test]
    fn an_answer_that_waits_is_about_its_own_theft() {
        for seed in 0..20 {
            let (me, mut caught, mut rng) = (Personality::default(), Caught::default(), Rng::seeded(seed));
            caught.has_taken(1, 100.0);
            caught.hears("Ana", &me, &mut rng, 101.0);
            // Before it has said a word it is at the next body, and that was Bruno's.
            caught.has_taken(2, 101.2);
            caught.hears("Bruno", &me, &mut rng, 101.4);
            caught.hears("Bruno", &me, &mut rng, 101.5);
            let mut answered: Vec<String> =
                (0..4).filter_map(|_| caught.answers(110.0)).map(|(name, _)| name).collect();
            answered.sort();
            assert_eq!(answered, ["Ana", "Bruno"]);
        }
    }

    #[test]
    fn whoever_goes_when_asked_to_says_no_more_about_the_theft() {
        let (me, mut caught, mut rng) = (Personality::default(), Caught::default(), Rng::seeded(1));
        caught.has_taken(1, 100.0);
        caught.hears("Ana", &me, &mut rng, 101.0);
        caught.goes();
        assert_eq!(caught.answers(110.0), None);
        caught.hears("Ana", &me, &mut rng, 111.0);
        assert_eq!(caught.answers(120.0), None);
    }

    #[test]
    fn what_is_said_to_somebody_else_is_their_business() {
        let others = |names: &[&str]| -> Vec<String> { names.iter().map(|name| name.to_string()).collect() };
        let to = |text: &str, me: &str, names: &[&str]| said_to(text, "Ana", me, &others(names)).is_some();
        assert!(to("give that back", "Bruno", &["Ana", "Carla"]));
        assert!(to("Bruno, give that back", "Bruno", &["Ana", "Carla"]));
        assert!(!to("Carla, give that back", "Bruno", &["Ana", "Carla"]));
        // Two who share a first name.
        assert!(!to("Bruno Silva, give that back", "Bruno", &["Ana", "Bruno Silva"]));
        assert!(to("Bruno, give that back", "Bruno", &["Ana", "Bruno Silva"]));
        assert!(to("Bruno Silva, give that back", "Bruno Silva", &["Ana", "Bruno"]));
        assert!(!to("Bruno, give that back", "Bruno Silva", &["Ana", "Bruno Costa"]), "either of them");
        assert!(to("give that back to Ana", "Bruno", &["Ana"]), "the speaker's own name");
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
            "you thief!",
            "mi loot!",
            "eres un ladrón",
            "don't touch my loot",
        ] {
            assert!(heard(text), "{text}");
        }
        for text in [
            "hi",
            "nice loot",
            "what level are you",
            "good luck",
            "where can I sell my loot?",
            "what is my loot worth",
            "how much was my loot worth?",
            "hey, my loot is full",
            "¿dónde vendo mi loot?",
            "I'm a thief",
            "are you a thief?",
            "i don't steal",
            "soy un ladrón",
        ] {
            assert!(!heard(text), "{text}");
        }
        assert!(bots.thief.iter().all(|line| heard(&line.replace("{name}", ""))), "what the bots say themselves");
        assert!(!lines.sorry.is_empty() && !lines.cheeky.is_empty());
    }
}
