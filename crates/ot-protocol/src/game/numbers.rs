//! The numbers 8.60 gives to what the game has words for: slots, skulls, ways
//! of talking, kinds of line on the screen. They live here and nowhere else;
//! whoever speaks of these things does it in the words of `ot-game`.

use crate::wire::{WireError, WireResult};
use ot_game::{
    Condition, Conditions, CreatureKind, Direction, Notice, PartyMark, Place, Position, Skill, Skull, Slot, Square,
    Stance, Voice,
};

pub(crate) fn lookup<A: Copy + PartialEq, B: Copy>(table: &[(A, B)], key: A) -> Option<B> {
    table.iter().find(|(a, _)| *a == key).map(|(_, b)| *b)
}

pub(crate) fn reverse<A: Copy, B: Copy + PartialEq>(table: &[(A, B)], key: B) -> Option<A> {
    table.iter().find(|(_, b)| *b == key).map(|(a, _)| *a)
}

/// The server hands out ids by kind: players from 0x10000000, monsters from
/// 0x40000000, NPCs from 0x80000000. Nothing else on this wire says what a
/// creature is.
pub fn kind_of(id: u32) -> CreatureKind {
    match id >> 28 {
        0..=3 => CreatureKind::Player,
        4..=7 => CreatureKind::Monster,
        _ => CreatureKind::Npc,
    }
}

/// The facing byte in creature blocks and turn packets (server `Direction` enum).
const FACINGS: [(Direction, u8); 8] = [
    (Direction::North, 0),
    (Direction::East, 1),
    (Direction::South, 2),
    (Direction::West, 3),
    (Direction::SouthWest, 4),
    (Direction::SouthEast, 5),
    (Direction::NorthWest, 6),
    (Direction::NorthEast, 7),
];

pub(crate) fn facing_of(byte: u8) -> Option<Direction> {
    reverse(&FACINGS, byte)
}

/// A creature always faces somewhere on this wire: one that faces nowhere
/// the game knows is written facing north.
pub(crate) fn facing_byte(facing: Option<Direction>) -> u8 {
    facing.and_then(|dir| lookup(&FACINGS, dir)).unwrap_or(0)
}

/// The body's slots (server `slots_t`).
const SLOTS: [(Slot, u8); 10] = [
    (Slot::Head, 1),
    (Slot::Necklace, 2),
    (Slot::Back, 3),
    (Slot::Armor, 4),
    (Slot::RightHand, 5),
    (Slot::LeftHand, 6),
    (Slot::Legs, 7),
    (Slot::Feet, 8),
    (Slot::Ring, 9),
    (Slot::Belt, 10),
];

pub(crate) fn slot_byte(slot: Slot) -> u8 {
    lookup(&SLOTS, slot).expect("every slot has its number")
}

pub(crate) fn slot_of(byte: u8) -> Option<Slot> {
    reverse(&SLOTS, byte)
}

/// A thing that is not on the map is addressed with this for x: then y says
/// where on the player it is, and z where in a container.
const ON_THE_PLAYER: u16 = 0xFFFF;
/// With this bit, y names an open container (in its low four bits); without
/// it, a slot of the body, or 0 for "wherever the player has one".
const IN_A_CONTAINER: u16 = 0x40;

/// A place as this wire addresses it: a position, and the byte for the place
/// in the stack that goes with it where the packet has one.
pub(crate) fn address(place: Place) -> (Position, u8) {
    match place {
        Place::Ground { pos, stack } => (pos, stack),
        Place::Worn(slot) => (Position::new(ON_THE_PLAYER, slot_byte(slot).into(), 0), 0),
        // The client says the place in the container twice.
        Place::Held { container, index } => {
            (Position::new(ON_THE_PLAYER, IN_A_CONTAINER | u16::from(container), index), index)
        }
        Place::Anywhere => (Position::new(ON_THE_PLAYER, 0, 0), 0),
    }
}

/// The place an address means, read as the server reads it.
pub(crate) fn place(pos: Position, stack: u8) -> WireResult<Place> {
    if pos.x != ON_THE_PLAYER {
        return Ok(Place::Ground { pos, stack });
    }
    if pos.y & IN_A_CONTAINER != 0 {
        return Ok(Place::Held { container: (pos.y & 0x0F) as u8, index: pos.z });
    }
    if pos.y == 0 {
        return Ok(Place::Anywhere);
    }
    let slot = u8::try_from(pos.y).ok().and_then(slot_of);
    slot.map(Place::Worn).ok_or(WireError::Invalid("no such place on a player"))
}

/// Skulls (server `Skulls_t`).
const SKULLS: [(Skull, u8); 7] = [
    (Skull::None, 0),
    (Skull::Yellow, 1),
    (Skull::Green, 2),
    (Skull::White, 3),
    (Skull::Red, 4),
    (Skull::Black, 5),
    (Skull::Orange, 6),
];

pub(crate) fn skull_of(byte: u8) -> Skull {
    reverse(&SKULLS, byte).unwrap_or(Skull::Other(byte))
}

pub(crate) fn skull_byte(skull: Skull) -> u8 {
    match skull {
        Skull::Other(byte) => byte,
        named => lookup(&SKULLS, named).expect("every skull has its number"),
    }
}

/// Party shields (server `PartyShields_t`).
const PARTY_MARKS: [(PartyMark, u8); 11] = [
    (PartyMark::None, 0),
    (PartyMark::Inviting, 1),
    (PartyMark::Invited, 2),
    (PartyMark::Member, 3),
    (PartyMark::Leader, 4),
    (PartyMark::MemberSharing, 5),
    (PartyMark::LeaderSharing, 6),
    (PartyMark::MemberSharingBlocked, 7),
    (PartyMark::LeaderSharingBlocked, 8),
    (PartyMark::MemberNotSharing, 9),
    (PartyMark::LeaderNotSharing, 10),
];

pub(crate) fn party_mark_of(byte: u8) -> PartyMark {
    reverse(&PARTY_MARKS, byte).unwrap_or(PartyMark::Other(byte))
}

pub(crate) fn party_mark_byte(mark: PartyMark) -> u8 {
    match mark {
        PartyMark::Other(byte) => byte,
        named => lookup(&PARTY_MARKS, named).expect("every party mark has its number"),
    }
}

/// The colour of the square the server draws around whoever attacks the player:
/// black. Any other colour is a square of some other meaning.
const SQUARE_OF_AN_ATTACKER: u8 = 0;

pub(crate) fn square_of(byte: u8) -> Square {
    match byte {
        SQUARE_OF_AN_ATTACKER => Square::Attacking,
        other => Square::Other(other),
    }
}

pub(crate) fn square_byte(square: Square) -> u8 {
    match square {
        Square::Attacking => SQUARE_OF_AN_ATTACKER,
        Square::Other(byte) => byte,
    }
}

/// Speak classes (server `SpeakClasses`).
pub(crate) mod speak {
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

const VOICES: [(Voice, u8); 16] = [
    (Voice::Say, speak::SAY),
    (Voice::Whisper, speak::WHISPER),
    (Voice::Yell, speak::YELL),
    (Voice::ToNpc, speak::PRIVATE_TO_NPC),
    (Voice::FromNpc, speak::PRIVATE_FROM_NPC),
    (Voice::Private, speak::PRIVATE),
    (Voice::Channel, speak::CHANNEL_YELLOW),
    (Voice::ChannelWhite, speak::CHANNEL_WHITE),
    (Voice::RuleViolation, speak::RVR_CHANNEL),
    (Voice::Broadcast, speak::BROADCAST),
    (Voice::ChannelRed, speak::CHANNEL_RED),
    (Voice::PrivateRed, speak::PRIVATE_RED),
    (Voice::ChannelOrange, speak::CHANNEL_ORANGE),
    (Voice::ChannelAnonymous, speak::CHANNEL_RED_ANONYMOUS),
    (Voice::MonsterSay, speak::MONSTER_SAY),
    (Voice::MonsterYell, speak::MONSTER_YELL),
];

pub(crate) fn voice_of(byte: u8) -> Voice {
    reverse(&VOICES, byte).unwrap_or(Voice::Other(byte))
}

pub(crate) fn voice_byte(voice: Voice) -> u8 {
    match voice {
        Voice::Other(byte) => byte,
        named => lookup(&VOICES, named).expect("every voice has its number"),
    }
}

/// The kinds of line a server writes on the screen (server `MessageClasses`).
const NOTICES: [(Notice, u8); 10] = [
    (Notice::ConsoleRed, 18),
    (Notice::EventOrange, 19),
    (Notice::ConsoleOrange, 20),
    (Notice::Warning, 21),
    (Notice::Advance, 22),
    (Notice::Event, 23),
    (Notice::Status, 24),
    (Notice::Look, 25),
    (Notice::Small, 26),
    (Notice::ConsoleBlue, 27),
];

pub(crate) fn notice_of(byte: u8) -> Notice {
    reverse(&NOTICES, byte).unwrap_or(Notice::Other(byte))
}

pub(crate) fn notice_byte(notice: Notice) -> u8 {
    match notice {
        Notice::Other(byte) => byte,
        named => lookup(&NOTICES, named).expect("every notice has its number"),
    }
}

/// The bits of the icons under the health bar (server `Icons_t`).
const CONDITION_BITS: [(Condition, u16); 16] = [
    (Condition::Poisoned, 1 << 0),
    (Condition::Burning, 1 << 1),
    (Condition::Electrified, 1 << 2),
    (Condition::Drunk, 1 << 3),
    (Condition::MagicShield, 1 << 4),
    (Condition::Paralysed, 1 << 5),
    (Condition::Hasted, 1 << 6),
    (Condition::InAFight, 1 << 7),
    (Condition::Drowning, 1 << 8),
    (Condition::Freezing, 1 << 9),
    (Condition::Dazzled, 1 << 10),
    (Condition::Cursed, 1 << 11),
    (Condition::Strengthened, 1 << 12),
    (Condition::ProtectionZoneBlock, 1 << 13),
    (Condition::InProtectionZone, 1 << 14),
    // Not in the client of 8.60, but a newer server sends it all the same.
    (Condition::Bleeding, 1 << 15),
];

/// A bit that stands for nothing here (there is one, the highest) is dropped.
pub(crate) fn conditions_of(mask: u16) -> Conditions {
    CONDITION_BITS.iter().filter(|(_, bit)| mask & bit != 0).map(|(condition, _)| *condition).collect()
}

pub(crate) fn conditions_mask(conditions: Conditions) -> u16 {
    CONDITION_BITS.iter().filter(|(condition, _)| conditions.has(*condition)).fold(0, |mask, (_, bit)| mask | bit)
}

/// Fight modes (server `fightMode_t`).
const STANCES: [(Stance, u8); 3] = [(Stance::Offensive, 1), (Stance::Balanced, 2), (Stance::Defensive, 3)];

pub(crate) fn stance_byte(stance: Stance) -> u8 {
    lookup(&STANCES, stance).expect("every stance has its number")
}

/// Anything the server does not know it takes for defensive.
pub(crate) fn stance_of(byte: u8) -> Stance {
    reverse(&STANCES, byte).unwrap_or(Stance::Defensive)
}

/// The skills in the order the skills packet has them (server `skills_t`).
pub(crate) const SKILLS: [Skill; 7] =
    [Skill::Fist, Skill::Club, Skill::Sword, Skill::Axe, Skill::Distance, Skill::Shielding, Skill::Fishing];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creature_kinds() {
        assert_eq!(kind_of(0x1000_0001), CreatureKind::Player);
        assert_eq!(kind_of(0x4000_0001), CreatureKind::Monster);
        assert_eq!(kind_of(0x8000_0001), CreatureKind::Npc);
    }

    #[test]
    fn every_slot_has_the_number_the_server_knows_it_by() {
        let numbers: Vec<u8> = Slot::ALL.into_iter().map(slot_byte).collect();
        assert_eq!(numbers, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        for slot in Slot::ALL {
            assert_eq!(slot_of(slot_byte(slot)), Some(slot));
        }
        assert_eq!((slot_byte(Slot::Back), slot_byte(Slot::RightHand), slot_byte(Slot::LeftHand)), (3, 5, 6));
        assert_eq!(slot_byte(Slot::Belt), 10);
        assert_eq!((slot_of(0), slot_of(11)), (None, None));
    }

    #[test]
    fn every_form_of_place_is_addressed_as_the_client_addresses_it() {
        let tile = Position::new(1000, 1001, 7);
        assert_eq!(address(Place::Ground { pos: tile, stack: 2 }), (tile, 2));
        assert_eq!(address(Place::tile(tile)), (tile, 0));
        assert_eq!(address(Place::Worn(Slot::Back)), (Position::new(0xFFFF, 3, 0), 0));
        assert_eq!(address(Place::Worn(Slot::Belt)), (Position::new(0xFFFF, 10, 0), 0));
        assert_eq!(address(Place::Held { container: 3, index: 1 }), (Position::new(0xFFFF, 0x43, 1), 1));
        assert_eq!(address(Place::Anywhere), (Position::new(0xFFFF, 0, 0), 0));
        let mut places = vec![Place::Ground { pos: tile, stack: 2 }, Place::Anywhere];
        places.extend(Slot::ALL.map(Place::Worn));
        places.extend((0..16).map(|container| Place::Held { container, index: 19 }));
        for known in places {
            let (pos, stack) = address(known);
            assert_eq!(place(pos, stack), Ok(known));
        }
    }

    #[test]
    fn an_address_is_read_as_the_server_reads_it() {
        // The place in a container is the one in z, whatever the stack byte says.
        assert_eq!(place(Position::new(0xFFFF, 0x40, 3), 0), Ok(Place::Held { container: 0, index: 3 }));
        assert_eq!(place(Position::new(0xFFFF, 0x4F, 0), 9), Ok(Place::Held { container: 15, index: 0 }));
        for no_slot in [11, 0x3F, 0x80, 0x100] {
            assert!(place(Position::new(0xFFFF, no_slot, 0), 0).is_err(), "{no_slot}");
        }
    }

    #[test]
    fn facings_are_the_servers_and_none_is_written_north() {
        let all: Vec<Option<Direction>> = (0..=8).map(facing_of).collect();
        let expected = [
            Some(Direction::North),
            Some(Direction::East),
            Some(Direction::South),
            Some(Direction::West),
            Some(Direction::SouthWest),
            Some(Direction::SouthEast),
            Some(Direction::NorthWest),
            Some(Direction::NorthEast),
            None,
        ];
        assert_eq!(all, expected);
        for byte in 0..8 {
            assert_eq!(facing_byte(facing_of(byte)), byte);
        }
        assert_eq!(facing_byte(None), 0);
    }

    #[test]
    fn skulls_and_party_marks_keep_their_numbers_and_an_unknown_one_survives() {
        let skulls = [Skull::None, Skull::Yellow, Skull::Green, Skull::White, Skull::Red, Skull::Black, Skull::Orange];
        assert_eq!(skulls.map(skull_byte), [0, 1, 2, 3, 4, 5, 6]);
        let marks = [
            PartyMark::None,
            PartyMark::Inviting,
            PartyMark::Invited,
            PartyMark::Member,
            PartyMark::Leader,
            PartyMark::MemberSharing,
            PartyMark::LeaderSharing,
            PartyMark::MemberSharingBlocked,
            PartyMark::LeaderSharingBlocked,
            PartyMark::MemberNotSharing,
            PartyMark::LeaderNotSharing,
        ];
        assert_eq!(marks.map(party_mark_byte), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(skull_of(6), Skull::Orange);
        assert_eq!((skull_of(7), party_mark_of(11)), (Skull::Other(7), PartyMark::Other(11)));
        for byte in 0..=255 {
            assert_eq!(skull_byte(skull_of(byte)), byte);
            assert_eq!(party_mark_byte(party_mark_of(byte)), byte);
            assert_eq!(matches!(skull_of(byte), Skull::Other(_)), byte > 6);
            assert_eq!(matches!(party_mark_of(byte), PartyMark::Other(_)), byte > 10);
        }
    }

    #[test]
    fn the_square_around_an_attacker_is_the_black_one_and_any_other_keeps_its_colour() {
        assert_eq!((square_of(0), square_byte(Square::Attacking)), (Square::Attacking, 0));
        assert_eq!(square_of(180), Square::Other(180));
        for byte in 0..=255 {
            assert_eq!(square_byte(square_of(byte)), byte);
            assert_eq!(square_of(byte) == Square::Attacking, byte == 0);
        }
    }

    #[test]
    fn voices_and_notices_keep_their_numbers_and_an_unknown_one_survives() {
        let voices = [
            (Voice::Say, 1),
            (Voice::Whisper, 2),
            (Voice::Yell, 3),
            (Voice::ToNpc, 4),
            (Voice::FromNpc, 5),
            (Voice::Private, 6),
            (Voice::Channel, 7),
            (Voice::ChannelWhite, 8),
            (Voice::RuleViolation, 9),
            (Voice::Broadcast, 12),
            (Voice::ChannelRed, 13),
            (Voice::PrivateRed, 14),
            (Voice::ChannelOrange, 15),
            (Voice::ChannelAnonymous, 17),
            (Voice::MonsterSay, 19),
            (Voice::MonsterYell, 20),
        ];
        for (voice, byte) in voices {
            assert_eq!((voice_byte(voice), voice_of(byte)), (byte, voice));
        }
        let notices = [
            (Notice::ConsoleRed, 18),
            (Notice::EventOrange, 19),
            (Notice::ConsoleOrange, 20),
            (Notice::Warning, 21),
            (Notice::Advance, 22),
            (Notice::Event, 23),
            (Notice::Status, 24),
            (Notice::Look, 25),
            (Notice::Small, 26),
            (Notice::ConsoleBlue, 27),
        ];
        for (notice, byte) in notices {
            assert_eq!((notice_byte(notice), notice_of(byte)), (byte, notice));
        }
        assert_eq!((voice_of(10), notice_of(17)), (Voice::Other(10), Notice::Other(17)));
        for byte in 0..=255 {
            assert_eq!(voice_byte(voice_of(byte)), byte);
            assert_eq!(notice_byte(notice_of(byte)), byte);
            assert_eq!(matches!(voice_of(byte), Voice::Other(_)), !voices.iter().any(|(_, known)| *known == byte));
            assert_eq!(matches!(notice_of(byte), Notice::Other(_)), !(18..=27).contains(&byte));
        }
    }

    #[test]
    fn every_condition_has_the_bit_of_its_icon() {
        let bits: Vec<u16> = Condition::ALL.into_iter().map(|c| conditions_mask(Conditions::NONE.with(c))).collect();
        assert_eq!(bits, (0..16).map(|bit| 1 << bit).collect::<Vec<u16>>());
        assert_eq!(conditions_mask(Conditions::NONE.with(Condition::InAFight)), 1 << 7);
        assert_eq!(conditions_mask(Conditions::NONE.with(Condition::InProtectionZone)), 0x4000);
        for mask in [0, 1, 0x80, 0x4000, 0x2081, 0x7FFF, 0xFFFF] {
            assert_eq!(conditions_mask(conditions_of(mask)), mask, "{mask:#x}");
        }
        let some = conditions_of(0x2081);
        let named = [Condition::Poisoned, Condition::InAFight, Condition::ProtectionZoneBlock];
        assert_eq!(some.iter().collect::<Vec<_>>(), named);
        assert!(some.has(Condition::InAFight) && !some.has(Condition::Burning));
    }

    #[test]
    fn stances_and_skills_are_in_the_servers_order() {
        assert_eq!([Stance::Offensive, Stance::Balanced, Stance::Defensive].map(stance_byte), [1, 2, 3]);
        assert_eq!([1, 2, 3].map(stance_of), [Stance::Offensive, Stance::Balanced, Stance::Defensive]);
        assert_eq!((stance_of(0), stance_of(9)), (Stance::Defensive, Stance::Defensive));
        assert_eq!(SKILLS, Skill::ALL);
    }
}
