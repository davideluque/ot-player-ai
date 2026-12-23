//! The voice channel: the only place that sends speech. It types at a human pace, keeps
//! well under the server's mute limit and refuses to pile up lines.

use crate::rng::Rng;
use ot_protocol::game::client::Speech;
use ot_protocol::game::ClientMsg;
use std::collections::VecDeque;

/// The server mutes a player who sends more than 4 messages faster than one per 1.5 s.
/// Staying at one line per this many seconds never comes near that.
const MIN_GAP_SECONDS: f64 = 3.0;
const MAX_QUEUED: usize = 2;
/// The server drops text longer than this.
pub const MAX_TEXT_LENGTH: usize = 255;

pub struct Voice {
    queue: VecDeque<(Speech, f64)>,
    last_sent: f64,
    /// Lower-case fragments the server's word filter blocks.
    banned: Vec<String>,
}

impl Voice {
    pub fn new(banned_fragments: Vec<String>) -> Self {
        Self {
            queue: VecDeque::new(),
            last_sent: f64::NEG_INFINITY,
            banned: banned_fragments.into_iter().map(|w| w.to_lowercase()).collect(),
        }
    }

    /// Whether the server would let `text` through unchanged.
    pub fn allowed(&self, text: &str) -> bool {
        let lower = ot_data::chat_filter::normalize(text);
        !text.trim().is_empty()
            && text.chars().count() <= MAX_TEXT_LENGTH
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
        let after = self.queue.back().map_or(now, |(_, due)| *due);
        self.queue.push_back((speech, after.max(now) + typing));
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
        self.queue.push_back((speech, now));
        true
    }

    /// Drops lines not said yet: the plan that wanted them was abandoned.
    pub fn cancel_queued(&mut self) {
        self.queue.clear();
    }

    pub fn is_idle(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn tick(&mut self, now: f64, out: &mut Vec<ClientMsg>) {
        if let Some((_, due)) = self.queue.front() {
            if now >= *due && now - self.last_sent >= MIN_GAP_SECONDS {
                let (speech, _) = self.queue.pop_front().unwrap();
                out.push(ClientMsg::Say(speech));
                self.last_sent = now;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(text: &str) -> Speech {
        Speech::Say(text.into())
    }

    #[test]
    fn lines_take_time_to_type_and_keep_their_distance() {
        let mut rng = Rng::seeded(1);
        let mut voice = Voice::new(vec![]);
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
        assert_eq!(out, vec![ClientMsg::Say(say("hi")), ClientMsg::Say(say("how are you?"))]);
        assert!(sent_at[0] >= 0.5 && sent_at[1] - sent_at[0] >= MIN_GAP_SECONDS - 1e-9);
        assert!(voice.is_idle());
    }

    #[test]
    fn the_servers_word_filter_is_respected() {
        let mut rng = Rng::seeded(1);
        let mut voice = Voice::new(vec!["com".into(), "BR".into()]);
        assert!(!voice.say(say("Welcome!"), 0.0, &mut rng));
        assert!(!voice.say(say("fresh bread"), 0.0, &mut rng));
        assert!(!voice.say(say("   "), 0.0, &mut rng));
        assert!(!voice.say(say(&"x".repeat(256)), 0.0, &mut rng));
        assert!(voice.say(say("hello there"), 0.0, &mut rng));
    }
}
