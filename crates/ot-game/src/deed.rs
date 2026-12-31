//! What a player does: walk, say, attack, use, buy.

use crate::things::{Direction, Outfit, Place};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speech {
    Say(String),
    Whisper(String),
    Yell(String),
    /// To NPCs only: nearby players do not see it.
    ToNpc(String),
    Private {
        to: String,
        text: String,
    },
    Channel {
        channel: u16,
        text: String,
    },
}

impl Speech {
    /// The words, whatever the way of saying them.
    pub fn text(&self) -> &str {
        match self {
            Speech::Say(t) | Speech::Whisper(t) | Speech::Yell(t) | Speech::ToNpc(t) => t,
            Speech::Private { text, .. } | Speech::Channel { text, .. } => text,
        }
    }
}

/// How a character fights: how much of its skill goes into striking and how
/// much into not being struck.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stance {
    Offensive,
    Balanced,
    Defensive,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Deed {
    Logout,
    /// Also the answer to the server's ping: it expects the same byte back.
    Ping,
    /// Up to 255 steps; the server walks them at the character's speed.
    AutoWalk(Vec<Direction>),
    Walk(Direction),
    StopWalk,
    /// Cardinal directions only.
    Turn(Direction),
    /// When `to` is on the ground only the tile counts: the thing lands on
    /// top of what lies there.
    MoveThing {
        from: Place,
        item_id: u16,
        to: Place,
        count: u8,
    },
    LookAt {
        at: Place,
        item_id: u16,
    },
    /// `index` is the number a container opens under, when the thing is one.
    UseItem {
        at: Place,
        item_id: u16,
        index: u8,
    },
    UseItemWith {
        from: Place,
        from_item_id: u16,
        to: Place,
        to_item_id: u16,
    },
    UseOnCreature {
        from: Place,
        item_id: u16,
        creature_id: u32,
    },
    CloseContainer(u8),
    ContainerUp(u8),
    Say(Speech),
    RequestChannels,
    OpenChannel(u16),
    CloseChannel(u16),
    Watch(String),
    StopWatching(u32),
    FightModes {
        fight: Stance,
        chase: bool,
        secure: bool,
    },
    /// 0 stops attacking.
    Attack(u32),
    /// 0 stops following.
    Follow(u32),
    CancelMove,
    /// Asks for the outfit window: what the character wears and may wear.
    RequestOutfit,
    /// The choice made in the outfit window. No mount is ever asked for.
    SetOutfit(Outfit),
    PartyInvite(u32),
    PartyJoin(u32),
    PartyRevoke(u32),
    PartyPassLeadership(u32),
    PartyLeave,
    PartySharedExperience(bool),
    ShopBuy {
        item_id: u16,
        subtype: u8,
        amount: u8,
        ignore_capacity: bool,
        with_backpack: bool,
    },
    ShopSell {
        item_id: u16,
        subtype: u8,
        amount: u8,
        ignore_equipped: bool,
    },
    ShopClose,
    /// Ask the server to resend one open container.
    RefreshContainer(u8),
    /// Presses a button of a choice window, with this line of its list chosen.
    AnswerChoice {
        window_id: u32,
        button: u8,
        choice: u8,
    },
}
