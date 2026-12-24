//! What a player does: walk, say, attack, use, buy.

use crate::things::{Direction, Outfit, Position};

/// Speak classes (server `SpeakClasses`).
pub mod speak {
    pub const SAY: u8 = 1;
    pub const WHISPER: u8 = 2;
    pub const YELL: u8 = 3;
    pub const PRIVATE_TO_NPC: u8 = 4;
    pub const PRIVATE_FROM_NPC: u8 = 5;
    pub const PRIVATE: u8 = 6;
    pub const CHANNEL_YELLOW: u8 = 7;
    pub const CHANNEL_WHITE: u8 = 8;
    pub const RVR_CHANNEL: u8 = 9;
    pub const BROADCAST: u8 = 12;
    pub const CHANNEL_RED: u8 = 13;
    pub const PRIVATE_RED: u8 = 14;
    pub const CHANNEL_ORANGE: u8 = 15;
    pub const CHANNEL_RED_ANONYMOUS: u8 = 17;
    pub const MONSTER_SAY: u8 = 19;
    pub const MONSTER_YELL: u8 = 20;
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, PartialEq, Eq)]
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
    MoveThing {
        from: Position,
        item_id: u16,
        stack_pos: u8,
        to: Position,
        count: u8,
    },
    LookAt {
        pos: Position,
        item_id: u16,
        stack_pos: u8,
    },
    UseItem {
        pos: Position,
        item_id: u16,
        stack_pos: u8,
        index: u8,
    },
    UseItemWith {
        from: Position,
        from_item_id: u16,
        from_stack_pos: u8,
        to: Position,
        to_item_id: u16,
        to_stack_pos: u8,
    },
    UseOnCreature {
        from: Position,
        item_id: u16,
        stack_pos: u8,
        creature_id: u32,
    },
    CloseContainer(u8),
    ContainerUp(u8),
    Say(Speech),
    RequestChannels,
    OpenChannel(u16),
    CloseChannel(u16),
    /// `fight`: 1 offensive, 2 balanced, 3 defensive.
    FightModes {
        fight: u8,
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
}
