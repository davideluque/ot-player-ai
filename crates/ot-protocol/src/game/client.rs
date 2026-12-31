//! Client → server game packets: what a player can do.

use super::numbers::{address, lookup, place, reverse, speak, stance_byte, stance_of};
use crate::wire::{Reader, WireError, WireResult, Writer};
pub use ot_game::deed::{Speech, Stance};
pub use ot_game::Deed as ClientMsg;
use ot_game::{Direction, Outfit, Place};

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

/// Writes where a thing is, with its place in the stack: the thing a player
/// points at.
fn write_thing_at(w: &mut Writer, place: Place, item_id: u16) {
    let (pos, stack) = address(place);
    w.position(pos).u16(item_id).u8(stack);
}

fn read_thing_at(r: &mut Reader) -> WireResult<(Place, u16)> {
    let (pos, item_id, stack) = (r.position()?, r.u16()?, r.u8()?);
    Ok((place(pos, stack)?, item_id))
}

/// A player's action on the 8.60 wire, both ways.
pub trait ClientWire: Sized {
    fn encode(&self) -> Vec<u8>;
    /// Server side of `encode`. One packet holds one message.
    fn decode(payload: &[u8]) -> WireResult<Self>;
}

impl ClientWire for ClientMsg {
    fn encode(&self) -> Vec<u8> {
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
            ClientMsg::MoveThing { from, item_id, to, count } => {
                w.u8(0x78);
                write_thing_at(&mut w, *from, *item_id);
                // Where it goes has no place in a stack: on the ground it lands on top.
                w.position(address(*to).0).u8(*count);
            }
            ClientMsg::LookAt { at, item_id } => {
                w.u8(0x8C);
                write_thing_at(&mut w, *at, *item_id);
            }
            ClientMsg::UseItem { at, item_id, index } => {
                w.u8(0x82);
                write_thing_at(&mut w, *at, *item_id);
                w.u8(*index);
            }
            ClientMsg::UseItemWith { from, from_item_id, to, to_item_id } => {
                w.u8(0x83);
                write_thing_at(&mut w, *from, *from_item_id);
                write_thing_at(&mut w, *to, *to_item_id);
            }
            ClientMsg::UseOnCreature { from, item_id, creature_id } => {
                w.u8(0x84);
                write_thing_at(&mut w, *from, *item_id);
                w.u32(*creature_id);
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
                w.u8(0xA0).u8(stance_byte(*fight)).u8(u8::from(*chase)).u8(u8::from(*secure));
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
            ClientMsg::Watch(name) => {
                w.u8(0xDC).string(name);
            }
            ClientMsg::StopWatching(guid) => {
                w.u8(0xDD).u32(*guid);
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
            ClientMsg::AnswerChoice { window_id, button, choice } => {
                w.u8(0xF9).u32(*window_id).u8(*button).u8(*choice);
            }
            ClientMsg::RefreshContainer(id) => {
                w.u8(0xCA).u8(*id);
            }
        }
        w.into_bytes()
    }

    fn decode(payload: &[u8]) -> WireResult<Self> {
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
            0x78 => {
                let (from, item_id) = read_thing_at(&mut r)?;
                ClientMsg::MoveThing { from, item_id, to: place(r.position()?, 0)?, count: r.u8()? }
            }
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
            0x82 => {
                let (at, item_id) = read_thing_at(&mut r)?;
                ClientMsg::UseItem { at, item_id, index: r.u8()? }
            }
            0x83 => {
                let (from, from_item_id) = read_thing_at(&mut r)?;
                let (to, to_item_id) = read_thing_at(&mut r)?;
                ClientMsg::UseItemWith { from, from_item_id, to, to_item_id }
            }
            0x84 => {
                let (from, item_id) = read_thing_at(&mut r)?;
                ClientMsg::UseOnCreature { from, item_id, creature_id: r.u32()? }
            }
            0x87 => ClientMsg::CloseContainer(r.u8()?),
            0x88 => ClientMsg::ContainerUp(r.u8()?),
            0x8C => {
                let (at, item_id) = read_thing_at(&mut r)?;
                ClientMsg::LookAt { at, item_id }
            }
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
            0xA0 => ClientMsg::FightModes { fight: stance_of(r.u8()?), chase: r.u8()? != 0, secure: r.u8()? != 0 },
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
            0xDC => ClientMsg::Watch(r.string()?),
            0xDD => ClientMsg::StopWatching(r.u32()?),
            0xF9 => ClientMsg::AnswerChoice { window_id: r.u32()?, button: r.u8()?, choice: r.u8()? },
            opcode => return Err(WireError::UnknownOpcode { opcode, offset: 0 }),
        };
        Ok(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ot_game::{Position, Slot};

    #[test]
    fn every_message_round_trips() {
        let p_pos = Position::new(1000, 1001, 7);
        let p = Place::Ground { pos: p_pos, stack: 1 };
        let q = Place::Held { container: 0, index: 3 };
        let mut msgs = vec![
            ClientMsg::Logout,
            ClientMsg::Ping,
            ClientMsg::AutoWalk(Direction::ALL.to_vec()),
            ClientMsg::StopWalk,
            ClientMsg::MoveThing { from: p, item_id: 3031, to: q, count: 50 },
            ClientMsg::MoveThing { from: q, item_id: 3031, to: Place::Worn(Slot::Belt), count: 50 },
            ClientMsg::MoveThing { from: Place::Worn(Slot::LeftHand), item_id: 3031, to: Place::tile(p_pos), count: 1 },
            ClientMsg::LookAt { at: p, item_id: 100 },
            ClientMsg::UseItem { at: p, item_id: 100, index: 3 },
            ClientMsg::UseItem { at: Place::Worn(Slot::Back), item_id: 1988, index: 0 },
            ClientMsg::UseItem { at: Place::Anywhere, item_id: 2666, index: 0 },
            ClientMsg::UseItemWith { from: q, from_item_id: 2120, to: p, to_item_id: 384 },
            ClientMsg::UseOnCreature { from: q, item_id: 2268, creature_id: 0x4000_0001 },
            ClientMsg::UseOnCreature { from: Place::Anywhere, item_id: 2268, creature_id: 0x4000_0001 },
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
            ClientMsg::Watch("Ana".into()),
            ClientMsg::StopWatching(0x1234_5678),
            ClientMsg::FightModes { fight: Stance::Balanced, chase: true, secure: true },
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
            ClientMsg::AnswerChoice { window_id: 7, button: 2, choice: 1 },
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
        assert_eq!(ClientMsg::Watch("Ana".into()).encode(), [0xDC, 3, 0, b'A', b'n', b'a']);
        assert_eq!(ClientMsg::StopWatching(0x1234_5678).encode(), [0xDD, 0x78, 0x56, 0x34, 0x12]);
        let outfit = Outfit { look_type: 131, head: 1, body: 2, legs: 3, feet: 4, addons: 3, look_item: 0, mount: 0 };
        assert_eq!(ClientMsg::SetOutfit(outfit).encode(), [0xD3, 131, 0, 1, 2, 3, 4, 3, 0, 0]);
        assert!(matches!(ClientMsg::decode(&[0x02]), Err(WireError::UnknownOpcode { opcode: 2, .. })));
        let modes = ClientMsg::FightModes { fight: Stance::Balanced, chase: false, secure: true };
        assert_eq!(modes.encode(), [0xA0, 2, 0, 1]);
    }

    #[test]
    fn things_are_pointed_at_with_the_bytes_the_client_sends() {
        let tile = Position::new(1000, 1001, 7);
        let (lo, hi) = (0xE8, 0x03);
        // Off the floor into the backpack worn.
        let pick_up = ClientMsg::MoveThing {
            from: Place::Ground { pos: tile, stack: 2 },
            item_id: 3031,
            to: Place::Worn(Slot::Back),
            count: 50,
        };
        assert_eq!(pick_up.encode(), [0x78, lo, hi, 0xE9, 0x03, 7, 0xD7, 0x0B, 2, 0xFF, 0xFF, 3, 0, 0, 50]);
        // Out of the second place in container 3 into the belt.
        let refill = ClientMsg::MoveThing {
            from: Place::Held { container: 3, index: 1 },
            item_id: 3031,
            to: Place::Worn(Slot::Belt),
            count: 7,
        };
        assert_eq!(refill.encode(), [0x78, 0xFF, 0xFF, 0x43, 0, 1, 0xD7, 0x0B, 1, 0xFF, 0xFF, 10, 0, 0, 7]);
        // Out of a hand into a place of an open container, and onto the ground.
        let stow = |to| ClientMsg::MoveThing { from: Place::Worn(Slot::LeftHand), item_id: 3031, to, count: 1 };
        assert_eq!(
            stow(Place::Held { container: 2, index: 5 }).encode(),
            [0x78, 0xFF, 0xFF, 6, 0, 0, 0xD7, 0x0B, 0, 0xFF, 0xFF, 0x42, 0, 5, 1]
        );
        let on_the_ground = [0x78, 0xFF, 0xFF, 6, 0, 0, 0xD7, 0x0B, 0, lo, hi, 0xE9, 0x03, 7, 1];
        assert_eq!(stow(Place::tile(tile)).encode(), on_the_ground);
        assert_eq!(stow(Place::Ground { pos: tile, stack: 4 }).encode(), on_the_ground, "no stack where it lands");
        // The backpack worn, opened as container 1; a meal by hotkey; a potion on oneself.
        let open = ClientMsg::UseItem { at: Place::Worn(Slot::Back), item_id: 1988, index: 1 };
        assert_eq!(open.encode(), [0x82, 0xFF, 0xFF, 3, 0, 0, 0xC4, 0x07, 0, 1]);
        let eat = ClientMsg::UseItem { at: Place::Anywhere, item_id: 2666, index: 0 };
        assert_eq!(eat.encode(), [0x82, 0xFF, 0xFF, 0, 0, 0, 0x6A, 0x0A, 0, 0]);
        let drink = ClientMsg::UseOnCreature { from: Place::Anywhere, item_id: 2666, creature_id: 0x1000_0001 };
        assert_eq!(drink.encode(), [0x84, 0xFF, 0xFF, 0, 0, 0, 0x6A, 0x0A, 0, 1, 0, 0, 0x10]);
        let look = ClientMsg::LookAt { at: Place::Ground { pos: tile, stack: 1 }, item_id: 100 };
        assert_eq!(look.encode(), [0x8C, lo, hi, 0xE9, 0x03, 7, 100, 0, 1]);
        let rope = ClientMsg::UseItemWith {
            from: Place::Held { container: 0, index: 3 },
            from_item_id: 2120,
            to: Place::Ground { pos: tile, stack: 0 },
            to_item_id: 384,
        };
        assert_eq!(rope.encode(), [0x83, 0xFF, 0xFF, 0x40, 0, 3, 0x48, 0x08, 3, lo, hi, 0xE9, 0x03, 7, 0x80, 0x01, 0]);
    }

    #[test]
    fn a_slot_nobody_has_is_no_place() {
        let worn_in = |slot: u8| [0x82, 0xFF, 0xFF, slot, 0, 0, 0xC4, 0x07, 0, 1];
        assert!(ClientMsg::decode(&worn_in(10)).is_ok());
        assert!(matches!(ClientMsg::decode(&worn_in(11)), Err(WireError::Invalid(_))));
    }
}
