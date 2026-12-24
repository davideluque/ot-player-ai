//! What `otbot status` shows: one record per bot, shared between the bot and the
//! control socket.

use crate::brain::MindStatus;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BotStatus {
    pub name: String,
    /// waiting, connecting, online, leaving, offline, failed.
    pub state: String,
    /// Why it is in this state, when there is something to say.
    pub detail: String,
    pub pos: Option<(u16, u16, u8)>,
    pub hp: u32,
    pub max_hp: u32,
    pub level: u16,
    pub online_seconds: u64,
    pub logins: u32,
    pub mind: MindStatus,
    /// Packets the bot could not read, and references to things it had not seen.
    pub unread_frames: u64,
    pub desyncs: u64,
    pub last_unread: String,
    /// Plain counts since the program started, for judging how the bot comes across.
    #[serde(default)]
    pub steps: u64,
    #[serde(default)]
    pub refused_steps: u64,
    #[serde(default)]
    pub lines_said: u64,
    /// Standing where monsters live.
    #[serde(default)]
    pub near_monsters: bool,
    #[serde(default)]
    pub deaths: u32,
    /// When it last died, for as long as the program runs.
    #[serde(skip)]
    pub died_at: Option<std::time::Instant>,
    #[serde(default)]
    pub died_where: Option<(u16, u16, u8)>,
    /// Spells cast and potions drunk.
    #[serde(default)]
    pub remedies: u64,
    /// Meals eaten.
    #[serde(default)]
    pub meals: u64,
    /// Things taken out of bodies: stacks, not single coins.
    #[serde(default)]
    pub taken: u64,
    /// Sales and purchases at shops.
    #[serde(default)]
    pub deals: u64,
}

impl BotStatus {
    pub fn set(&mut self, state: &str, detail: impl Into<String>) {
        self.state = state.into();
        self.detail = detail.into();
    }
}

/// The debug view as text.
pub fn render(bots: &[BotStatus]) -> String {
    let mut out = String::new();
    for bot in bots {
        let place = bot.pos.map_or("-".into(), |(x, y, z)| format!("{x},{y},{z}"));
        out.push_str(&format!("{}  [{}]", bot.name, bot.state));
        if bot.state == "online" || bot.state == "leaving" {
            out.push_str(&format!(
                "  level {}  hp {}/{}  at {}  online {}",
                bot.level,
                bot.hp,
                bot.max_hp,
                place,
                minutes(bot.online_seconds)
            ));
        }
        out.push('\n');
        if !bot.detail.is_empty() {
            out.push_str(&format!("  note:   {}\n", bot.detail));
        }
        if bot.state == "online" {
            out.push_str(&format!("  goal:   {}\n", bot.mind.goal.as_deref().unwrap_or("none")));
            if !bot.mind.reason.is_empty() {
                out.push_str(&format!("  why:    {}\n", bot.mind.reason));
            }
            if !bot.mind.activity.is_empty() {
                out.push_str(&format!("  doing:  {}\n", bot.mind.activity));
            }
            if !bot.mind.reflex.is_empty() {
                out.push_str(&format!("  reflex: {}\n", bot.mind.reflex));
            }
            for line in &bot.mind.scores {
                let factors: Vec<String> = line.factors.iter().map(|(k, v)| format!("{k} {v:.2}")).collect();
                let detail = if line.note.is_empty() { factors.join(" × ") } else { line.note.clone() };
                out.push_str(&format!(
                    "  score:  {:<12} {:>5.2}  {:<9}  {}\n",
                    line.goal, line.score, line.band, detail
                ));
            }
            if !bot.mind.needs.is_empty() {
                let needs: Vec<String> = bot.mind.needs.iter().map(|(k, v)| format!("{k} {v:.2}")).collect();
                out.push_str(&format!("  needs:  {}\n", needs.join(", ")));
            }
            if !bot.mind.kit.is_empty() {
                out.push_str(&format!("  lacks:  {}\n", bot.mind.kit));
            }
            if !bot.mind.temperament.is_empty() {
                out.push_str(&format!("  temper: {}\n", bot.mind.temperament));
            }
            for line in bot.mind.people.iter().take(6) {
                out.push_str(&format!("  knows:  {line}\n"));
            }
        }
        if bot.steps > 0 || bot.lines_said > 0 {
            out.push_str(&format!(
                "  so far: {} steps ({} refused), {} line(s) said\n",
                bot.steps, bot.refused_steps, bot.lines_said
            ));
        }
        if bot.unread_frames > 0 || bot.desyncs > 0 {
            out.push_str(&format!(
                "  senses: {} unread packet(s), {} mismatch(es){}\n",
                bot.unread_frames,
                bot.desyncs,
                if bot.last_unread.is_empty() { String::new() } else { format!("; last: {}", bot.last_unread) }
            ));
        }
    }
    if bots.is_empty() {
        out.push_str("no bots\n");
    }
    out
}

fn minutes(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
