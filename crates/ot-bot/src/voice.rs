//! The voice channel: the only place that sends speech. It types at a human pace, keeps
//! well under the server's mute limit and refuses to pile up lines.

use crate::day::talks::Reply;
use crate::rng::Rng;
use ot_game::deed::Speech;
use ot_game::rules::Talk;
use ot_game::Deed;
use std::collections::VecDeque;

/// The server mutes a player who says too many lines too quickly (the rules say
/// how many and how quickly). Staying at one line per this many seconds never
/// comes near that.
const MIN_GAP_SECONDS: f64 = 3.0;
const MAX_QUEUED: usize = 2;

struct Queued {
    speech: Speech,
    due: f64,
    replies: Vec<Reply>,
}

impl Queued {
    fn new(speech: Speech, due: f64) -> Self {
        Self { speech, due, replies: Vec::new() }
    }
}

pub struct Voice {
    queue: VecDeque<Queued>,
    last_sent: f64,
    /// Lower-case fragments the server's word filter blocks.
    banned: Vec<String>,
    /// The server drops text longer than this.
    longest_line: usize,
    /// How likely a line has a slip of the finger in it, and how likely that is
    /// then set right.
    slips: (f64, f64),
}

impl Voice {
    pub fn new(banned_fragments: Vec<String>, talk: &Talk) -> Self {
        Self {
            queue: VecDeque::new(),
            last_sent: f64::NEG_INFINITY,
            banned: banned_fragments.into_iter().map(|w| w.to_lowercase()).collect(),
            longest_line: talk.longest_line,
            slips: (0.0, 0.0),
        }
    }

    pub fn slipping(mut self, slips: (f64, f64)) -> Self {
        self.slips(slips);
        self
    }

    pub fn slips(&mut self, slips: (f64, f64)) {
        self.slips = slips;
    }

    /// Whether the server would let `text` through unchanged.
    pub fn allowed(&self, text: &str) -> bool {
        let lower = ot_data::chat_filter::normalize(text);
        !text.trim().is_empty()
            && text.chars().count() <= self.longest_line
            && !self.banned.iter().any(|w| lower.contains(w.as_str()))
    }

    /// Queues a line. Returns false when it was dropped (queue full, or the server would block it).
    pub fn say(&mut self, speech: Speech, now: f64, rng: &mut Rng) -> bool {
        let text = match &speech {
            Speech::Say(t) | Speech::Whisper(t) | Speech::Yell(t) | Speech::ToNpc(t) => t,
            Speech::Private { text, .. } | Speech::Channel { text, .. } => text,
        };
        if self.queue.len() >= MAX_QUEUED || !self.allowed(text) {
            return false;
        }
        let typing = Self::typing_seconds(text, rng);
        let due = self.queue.back().map_or(now, |line| line.due).max(now) + typing;
        let slip = match &speech {
            // An NPC would not make it out.
            Speech::Say(text) if rng.chance(self.slips.0) => slip(text, rng).filter(|(line, _)| self.allowed(line)),
            _ => None,
        };
        let Some((line, word)) = slip else {
            self.queue.push_back(Queued::new(speech, due));
            return true;
        };
        self.queue.push_back(Queued::new(Speech::Say(line), due));
        let right = format!("*{word}");
        if self.queue.len() < MAX_QUEUED && rng.chance(self.slips.1) && self.allowed(&right) {
            self.queue.push_back(Queued::new(Speech::Say(right), due + rng.range(1.0, 2.5)));
        }
        true
    }

    /// Thinking, then typing: about five characters a second.
    pub fn typing_seconds(text: &str, rng: &mut Rng) -> f64 {
        rng.range(0.5, 1.2) + text.chars().count() as f64 * rng.range(0.14, 0.24)
    }

    /// Queues a line whose typing time the caller has already waited out. The pause
    /// between two lines still holds.
    pub fn say_typed(&mut self, speech: Speech, now: f64) -> bool {
        if self.queue.len() >= MAX_QUEUED || !self.allowed(speech.text()) {
            return false;
        }
        self.queue.push_back(Queued::new(speech, now));
        true
    }

    /// Tie the hearing to the first line actually queued by this handler.
    /// A spelling correction is never a second answer. Cancelling the queue
    /// drops the link without marking the answer as sent.
    pub(crate) fn answering<T>(
        &mut self,
        replies: impl IntoIterator<Item = Reply>,
        say: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let next = self.queue.len();
        let result = say(self);
        if let Some(line) = self.queue.get_mut(next) {
            line.replies.extend(replies);
        }
        result
    }

    /// A friend may leave the game while a private question is being typed.
    pub(crate) fn keep_private_for(&mut self, still_here: impl Fn(&str) -> bool) {
        self.queue.retain(|q| !matches!(&q.speech, Speech::Private { to, .. } if !still_here(to)));
    }

    /// Drops lines not said yet: the plan that wanted them was abandoned.
    pub fn cancel_queued(&mut self) {
        self.queue.clear();
    }

    /// When the last line it is typing will have been said, with the pauses between lines.
    pub fn done_at(&self) -> Option<f64> {
        let said_at = |last: f64, line: &Queued| line.due.max(last + MIN_GAP_SECONDS);
        (!self.queue.is_empty()).then(|| self.queue.iter().fold(self.last_sent, said_at))
    }

    pub fn is_idle(&self) -> bool {
        self.queue.is_empty()
    }

    pub(crate) fn can_say_now(&self, now: f64) -> bool {
        self.is_idle() && now - self.last_sent >= MIN_GAP_SECONDS
    }

    pub fn tick(&mut self, now: f64, out: &mut Vec<Deed>) {
        let gap = now - self.last_sent >= MIN_GAP_SECONDS;
        if let Some(Queued { speech, replies, .. }) = self.queue.pop_front_if(|line| gap && now >= line.due) {
            for reply in replies {
                reply.sent(now);
            }
            out.push(Deed::Say(speech));
            self.last_sent = now;
        }
    }
}

/// The line with two letters of a longer word the wrong way round, and that word
/// as it should be. `None` when no word is long enough. Names stay as they are.
fn slip(line: &str, rng: &mut Rng) -> Option<(String, String)> {
    let plain = |word: &&str| word.chars().count() >= 4 && word.chars().all(|c| c.is_ascii_lowercase());
    let word = *rng.pick(&line.split(' ').filter(plain).collect::<Vec<_>>())?;
    // The first letter is nearly always right.
    let at = rng.index(word.len() - 2) + 1;
    let mut letters: Vec<char> = word.chars().collect();
    letters.swap(at, at + 1);
    let wrong: String = letters.into_iter().collect();
    let slipped = line.split(' ').map(|w| if w == word { wrong.as_str() } else { w }).collect::<Vec<_>>().join(" ");
    (wrong != word).then(|| (slipped, word.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(text: &str) -> Speech {
        Speech::Say(text.into())
    }

    /// A voice under the rules of the default profile.
    fn voice(banned: &[&str]) -> Voice {
        Voice::new(banned.iter().map(|word| word.to_string()).collect(), &crate::profile::rules().talk)
    }

    #[test]
    fn the_pause_between_lines_is_longer_than_what_the_server_calls_quick() {
        assert!(MIN_GAP_SECONDS > crate::profile::rules().talk.quick_seconds);
    }

    #[test]
    fn lines_take_time_to_type_and_keep_their_distance() {
        let mut rng = Rng::seeded(1);
        let mut voice = voice(&[]);
        let mut out = Vec::new();
        assert!(voice.say(say("hi"), 0.0, &mut rng));
        assert!(voice.say(say("how are you?"), 0.0, &mut rng));
        assert!(!voice.say(say("third line is dropped"), 0.0, &mut rng));
        voice.tick(0.1, &mut out);
        assert!(out.is_empty(), "nobody types that quickly");
        let mut sent_at = Vec::new();
        let mut now = 0.0;
        while now < 30.0 {
            let before = out.len();
            voice.tick(now, &mut out);
            if out.len() > before {
                sent_at.push(now);
            }
            now += 0.1;
        }
        assert_eq!(out, vec![Deed::Say(say("hi")), Deed::Say(say("how are you?"))]);
        assert!(sent_at[0] >= 0.5 && sent_at[1] - sent_at[0] >= MIN_GAP_SECONDS - 1e-9);
        assert!(voice.is_idle());
    }

    #[test]
    fn it_knows_when_a_line_will_be_said_that_has_to_wait_for_the_last_one() {
        let (mut rng, mut voice, mut out) = (Rng::seeded(1), voice(&[]), Vec::new());
        assert_eq!(voice.done_at(), None);
        assert!(voice.say_typed(say("hi"), 10.0));
        voice.tick(10.0, &mut out);
        assert!(voice.say(say("no"), 10.0, &mut rng));
        assert_eq!(voice.done_at(), Some(10.0 + MIN_GAP_SECONDS), "typed sooner, but not said");
        assert!(voice.say_typed(say("go"), 10.0));
        assert_eq!(voice.done_at(), Some(10.0 + 2.0 * MIN_GAP_SECONDS));
    }

    #[test]
    fn fingers_slip_now_and_then_but_never_before_an_npc() {
        let mut rng = Rng::seeded(4);
        let mut voice = voice(&[]).slipping((1.0, 1.0));
        let mut out = Vec::new();
        assert!(voice.say(say("Ana, that was good"), 0.0, &mut rng));
        voice.tick(20.0, &mut out);
        voice.tick(40.0, &mut out);
        let said: Vec<&str> =
            out.iter().map(|deed| if let Deed::Say(speech) = deed { speech.text() } else { "" }).collect();
        assert!(["Ana, taht was good", "Ana, thta was good", "Ana, that was godo"].contains(&said[0]), "{said:?}");
        assert!(["*that", "*good"].contains(&said[1]));
        assert!(voice.say(Speech::ToNpc("deposit all".into()), 50.0, &mut rng));
        voice.tick(80.0, &mut out);
        assert_eq!(out.last(), Some(&Deed::Say(Speech::ToNpc("deposit all".into()))));
        assert_eq!(slip("hi Ana :)", &mut rng), None);
    }

    #[test]
    fn the_servers_word_filter_is_respected() {
        let mut rng = Rng::seeded(1);
        let mut voice = voice(&["com", "BR"]);
        assert!(!voice.say(say("Welcome!"), 0.0, &mut rng));
        assert!(!voice.say(say("fresh bread"), 0.0, &mut rng));
        assert!(!voice.say(say("   "), 0.0, &mut rng));
        assert!(!voice.say(say(&"x".repeat(256)), 0.0, &mut rng));
        assert!(voice.say(say("hello there"), 0.0, &mut rng));
    }
}
