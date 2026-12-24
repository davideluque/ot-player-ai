//! Client → server game packets: what a player can do.

use crate::types::{Direction, Outfit, Position};
use crate::wire::{Reader, WireError, WireResult, Writer};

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
pub enum ClientMsg {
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

const WALK_OPS: [(Direction, u8); 8] = [
    (Direction::North, 0x65),
    (Direction::East, 0x66),
    (Direction::South, 0x67),
    (Direction::West, 0x68),
    (Direction::NorthEast, 0x6A),
    (Direction::SouthEast, 0x6B),
    (Direction::SouthWest, 0x6C),
    (Direction::NorthWest, 0x6D),
];

const AUTOWALK_BYTES: [(Direction, u8); 8] = [
    (Direction::East, 1),
    (Direction::NorthEast, 2),
    (Direction::North, 3),
    (Direction::NorthWest, 4),
    (Direction::West, 5),
    (Direction::SouthWest, 6),
    (Direction::South, 7),
    (Direction::SouthEast, 8),
];

const TURN_OPS: [(Direction, u8); 4] =
    [(Direction::North, 0x6F), (Direction::East, 0x70), (Direction::South, 0x71), (Direction::West, 0x72)];

fn lookup<A: Copy + PartialEq, B: Copy>(table: &[(A, B)], key: A) -> Option<B> {
    table.iter().find(|(a, _)| *a == key).map(|(_, b)| *b)
}

fn reverse<A: Copy, B: Copy + PartialEq>(table: &[(A, B)], key: B) -> Option<A> {
    table.iter().find(|(_, b)| *b == key).map(|(a, _)| *a)
}

impl ClientMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            ClientMsg::Logout => {
                w.u8(0x14);
            }
            ClientMsg::Ping => {
                w.u8(0x1E);
            }
            ClientMsg::AutoWalk(path) => {
                let steps = &path[..path.len().min(255)];
                w.u8(0x64).u8(steps.len() as u8);
                for dir in steps {
                    w.u8(lookup(&AUTOWALK_BYTES, *dir).unwrap());
                }
            }
            ClientMsg::Walk(dir) => {
                w.u8(lookup(&WALK_OPS, *dir).unwrap());
            }
            ClientMsg::StopWalk => {
                w.u8(0x69);
            }
            ClientMsg::Turn(dir) => {
                // A diagonal has no turn packet; face its east/west part, as the client does.
                let cardinal = match dir {
                    Direction::NorthEast | Direction::SouthEast => Direction::East,
                    Direction::NorthWest | Direction::SouthWest => Direction::West,
                    other => *other,
                };
                w.u8(lookup(&TURN_OPS, cardinal).unwrap());
            }
            ClientMsg::MoveThing { from, item_id, stack_pos, to, count } => {
                w.u8(0x78).position(*from).u16(*item_id).u8(*stack_pos).position(*to).u8(*count);
            }
            ClientMsg::LookAt { pos, item_id, stack_pos } => {
                w.u8(0x8C).position(*pos).u16(*item_id).u8(*stack_pos);
            }
            ClientMsg::UseItem { pos, item_id, stack_pos, index } => {
                w.u8(0x82).position(*pos).u16(*item_id).u8(*stack_pos).u8(*index);
            }
            ClientMsg::UseItemWith { from, from_item_id, from_stack_pos, to, to_item_id, to_stack_pos } => {
                w.u8(0x83).position(*from).u16(*from_item_id).u8(*from_stack_pos);
                w.position(*to).u16(*to_item_id).u8(*to_stack_pos);
            }
            ClientMsg::UseOnCreature { from, item_id, stack_pos, creature_id } => {
                w.u8(0x84).position(*from).u16(*item_id).u8(*stack_pos).u32(*creature_id);
            }
            ClientMsg::CloseContainer(id) => {
                w.u8(0x87).u8(*id);
            }
            ClientMsg::ContainerUp(id) => {
                w.u8(0x88).u8(*id);
            }
            ClientMsg::Say(speech) => {
                w.u8(0x96);
                match speech {
                    Speech::Say(text) => w.u8(speak::SAY).string(text),
                    Speech::Whisper(text) => w.u8(speak::WHISPER).string(text),
                    Speech::Yell(text) => w.u8(speak::YELL).string(text),
                    Speech::ToNpc(text) => w.u8(speak::PRIVATE_TO_NPC).string(text),
                    Speech::Private { to, text } => w.u8(speak::PRIVATE).string(to).string(text),
                    Speech::Channel { channel, text } => w.u8(speak::CHANNEL_YELLOW).u16(*channel).string(text),
                };
            }
            ClientMsg::RequestChannels => {
                w.u8(0x97);
            }
            ClientMsg::OpenChannel(id) => {
                w.u8(0x98).u16(*id);
            }
            ClientMsg::CloseChannel(id) => {
                w.u8(0x99).u16(*id);
            }
            ClientMsg::FightModes { fight, chase, secure } => {
                w.u8(0xA0).u8(*fight).u8(u8::from(*chase)).u8(u8::from(*secure));
            }
            ClientMsg::Attack(id) => {
                w.u8(0xA1).u32(*id);
            }
            ClientMsg::RequestOutfit => {
                w.u8(0xD2);
            }
            ClientMsg::SetOutfit(o) => {
                w.u8(0xD3).u16(o.look_type).u8(o.head).u8(o.body).u8(o.legs).u8(o.feet).u8(o.addons).u16(o.mount);
            }
            ClientMsg::Follow(id) => {
                w.u8(0xA2).u32(*id);
            }
            ClientMsg::PartyInvite(id) => {
                w.u8(0xA3).u32(*id);
            }
            ClientMsg::PartyJoin(id) => {
                w.u8(0xA4).u32(*id);
            }
            ClientMsg::PartyRevoke(id) => {
                w.u8(0xA5).u32(*id);
            }
            ClientMsg::PartyPassLeadership(id) => {
                w.u8(0xA6).u32(*id);
            }
            ClientMsg::PartyLeave => {
                w.u8(0xA7);
            }
            ClientMsg::PartySharedExperience(on) => {
                w.u8(0xA8).u8(u8::from(*on));
            }
            ClientMsg::CancelMove => {
                w.u8(0xBE);
            }
            ClientMsg::ShopBuy { item_id, subtype, amount, ignore_capacity, with_backpack } => {
                w.u8(0x7A)
                    .u16(*item_id)
                    .u8(*subtype)
                    .u8(*amount)
                    .u8(u8::from(*ignore_capacity))
                    .u8(u8::from(*with_backpack));
            }
            ClientMsg::ShopSell { item_id, subtype, amount, ignore_equipped } => {
                w.u8(0x7B).u16(*item_id).u8(*subtype).u8(*amount).u8(u8::from(*ignore_equipped));
            }
            ClientMsg::ShopClose => {
                w.u8(0x7C);
            }
            ClientMsg::RefreshContainer(id) => {
                w.u8(0xCA).u8(*id);
            }
        }
        w.into_bytes()
    }

    /// Server side of `encode`. One packet holds one message.
    pub fn decode(payload: &[u8]) -> WireResult<Self> {
        let mut r = Reader::new(payload);
        let opcode = r.u8()?;
        let msg = match opcode {
            0x14 => ClientMsg::Logout,
            0x1E => ClientMsg::Ping,
            0x64 => {
                let count = r.u8()?;
                let mut path = Vec::with_capacity(count.into());
                for _ in 0..count {
                    path.push(reverse(&AUTOWALK_BYTES, r.u8()?).ok_or(WireError::Invalid("bad autowalk direction"))?);
                }
                ClientMsg::AutoWalk(path)
            }
            0x65..=0x68 | 0x6A..=0x6D => ClientMsg::Walk(reverse(&WALK_OPS, opcode).unwrap()),
            0x69 => ClientMsg::StopWalk,
            0x6F..=0x72 => ClientMsg::Turn(reverse(&TURN_OPS, opcode).unwrap()),
            0x78 => ClientMsg::MoveThing {
                from: r.position()?,
                item_id: r.u16()?,
                stack_pos: r.u8()?,
                to: r.position()?,
                count: r.u8()?,
            },
            0x7A => ClientMsg::ShopBuy {
                item_id: r.u16()?,
                subtype: r.u8()?,
                amount: r.u8()?,
                ignore_capacity: r.u8()? != 0,
                with_backpack: r.u8()? != 0,
            },
            0x7B => ClientMsg::ShopSell {
                item_id: r.u16()?,
                subtype: r.u8()?,
                amount: r.u8()?,
                ignore_equipped: r.u8()? != 0,
            },
            0x7C => ClientMsg::ShopClose,
            0x82 => ClientMsg::UseItem { pos: r.position()?, item_id: r.u16()?, stack_pos: r.u8()?, index: r.u8()? },
            0x83 => ClientMsg::UseItemWith {
                from: r.position()?,
                from_item_id: r.u16()?,
                from_stack_pos: r.u8()?,
                to: r.position()?,
                to_item_id: r.u16()?,
                to_stack_pos: r.u8()?,
            },
            0x84 => ClientMsg::UseOnCreature {
                from: r.position()?,
                item_id: r.u16()?,
                stack_pos: r.u8()?,
                creature_id: r.u32()?,
            },
            0x87 => ClientMsg::CloseContainer(r.u8()?),
            0x88 => ClientMsg::ContainerUp(r.u8()?),
            0x8C => ClientMsg::LookAt { pos: r.position()?, item_id: r.u16()?, stack_pos: r.u8()? },
            0x96 => ClientMsg::Say(match r.u8()? {
                speak::SAY => Speech::Say(r.string()?),
                speak::WHISPER => Speech::Whisper(r.string()?),
                speak::YELL => Speech::Yell(r.string()?),
                speak::PRIVATE_TO_NPC => Speech::ToNpc(r.string()?),
                speak::PRIVATE => Speech::Private { to: r.string()?, text: r.string()? },
                speak::CHANNEL_YELLOW => Speech::Channel { channel: r.u16()?, text: r.string()? },
                _ => return Err(WireError::Invalid("unsupported speak class")),
            }),
            0x97 => ClientMsg::RequestChannels,
            0x98 => ClientMsg::OpenChannel(r.u16()?),
            0x99 => ClientMsg::CloseChannel(r.u16()?),
            0xA0 => ClientMsg::FightModes { fight: r.u8()?, chase: r.u8()? != 0, secure: r.u8()? != 0 },
            0xA1 => ClientMsg::Attack(r.u32()?),
            0xA2 => ClientMsg::Follow(r.u32()?),
            0xA3 => ClientMsg::PartyInvite(r.u32()?),
            0xA4 => ClientMsg::PartyJoin(r.u32()?),
            0xA5 => ClientMsg::PartyRevoke(r.u32()?),
            0xA6 => ClientMsg::PartyPassLeadership(r.u32()?),
            0xA7 => ClientMsg::PartyLeave,
            0xA8 => ClientMsg::PartySharedExperience(r.u8()? != 0),
            0xBE => ClientMsg::CancelMove,
            0xD2 => ClientMsg::RequestOutfit,
            0xD3 => {
                let look_type = r.u16()?;
                let (head, body, legs, feet, addons) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?);
                let mount = r.u16()?;
                ClientMsg::SetOutfit(Outfit { look_type, head, body, legs, feet, addons, look_item: 0, mount })
            }
            0xCA => ClientMsg::RefreshContainer(r.u8()?),
            opcode => return Err(WireError::UnknownOpcode { opcode, offset: 0 }),
        };
        Ok(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_round_trips() {
        let p = Position::new(1000, 1001, 7);
        let q = Position::new(0xFFFF, 0x40, 3);
        let mut msgs = vec![
            ClientMsg::Logout,
            ClientMsg::Ping,
            ClientMsg::AutoWalk(Direction::ALL.to_vec()),
            ClientMsg::StopWalk,
            ClientMsg::MoveThing { from: p, item_id: 3031, stack_pos: 2, to: q, count: 50 },
            ClientMsg::LookAt { pos: p, item_id: 100, stack_pos: 1 },
            ClientMsg::UseItem { pos: p, item_id: 100, stack_pos: 1, index: 3 },
            ClientMsg::UseItemWith {
                from: q,
                from_item_id: 2120,
                from_stack_pos: 0,
                to: p,
                to_item_id: 384,
                to_stack_pos: 0,
            },
            ClientMsg::UseOnCreature { from: q, item_id: 2268, stack_pos: 0, creature_id: 0x4000_0001 },
            ClientMsg::CloseContainer(1),
            ClientMsg::ContainerUp(2),
            ClientMsg::Say(Speech::Say("hi".into())),
            ClientMsg::Say(Speech::Whisper("psst".into())),
            ClientMsg::Say(Speech::Yell("HEY".into())),
            ClientMsg::Say(Speech::ToNpc("trade".into())),
            ClientMsg::Say(Speech::Private { to: "Bob".into(), text: "hello".into() }),
            ClientMsg::Say(Speech::Channel { channel: 3, text: "hello world".into() }),
            ClientMsg::RequestChannels,
            ClientMsg::OpenChannel(3),
            ClientMsg::CloseChannel(3),
            ClientMsg::FightModes { fight: 2, chase: true, secure: true },
            ClientMsg::Attack(7),
            ClientMsg::Follow(8),
            ClientMsg::CancelMove,
            ClientMsg::PartyInvite(1),
            ClientMsg::PartyJoin(2),
            ClientMsg::PartyRevoke(3),
            ClientMsg::PartyPassLeadership(4),
            ClientMsg::PartyLeave,
            ClientMsg::PartySharedExperience(true),
            ClientMsg::ShopBuy { item_id: 2666, subtype: 1, amount: 10, ignore_capacity: false, with_backpack: true },
            ClientMsg::ShopSell { item_id: 2666, subtype: 1, amount: 10, ignore_equipped: true },
            ClientMsg::ShopClose,
            ClientMsg::RefreshContainer(0),
        ];
        msgs.extend(Direction::ALL.map(ClientMsg::Walk));
        msgs.extend(Direction::CARDINAL.map(ClientMsg::Turn));
        for msg in msgs {
            assert_eq!(ClientMsg::decode(&msg.encode()).unwrap(), msg, "{msg:?}");
        }
    }

    #[test]
    fn known_layouts() {
        assert_eq!(ClientMsg::Say(Speech::Say("hi".into())).encode(), [0x96, 1, 2, 0, b'h', b'i']);
        assert_eq!(ClientMsg::Walk(Direction::NorthEast).encode(), [0x6A]);
        assert_eq!(ClientMsg::Turn(Direction::SouthWest).encode(), [0x72]);
        assert_eq!(ClientMsg::AutoWalk(vec![Direction::North, Direction::East]).encode(), [0x64, 2, 3, 1]);
        assert_eq!(ClientMsg::Attack(0x4000_0001).encode(), [0xA1, 1, 0, 0, 0x40]);
        assert_eq!(ClientMsg::RequestOutfit.encode(), [0xD2]);
        let outfit = Outfit { look_type: 131, head: 1, body: 2, legs: 3, feet: 4, addons: 3, look_item: 0, mount: 0 };
        assert_eq!(ClientMsg::SetOutfit(outfit).encode(), [0xD3, 131, 0, 1, 2, 3, 4, 3, 0, 0]);
        assert!(matches!(ClientMsg::decode(&[0x02]), Err(WireError::UnknownOpcode { opcode: 2, .. })));
    }
}
