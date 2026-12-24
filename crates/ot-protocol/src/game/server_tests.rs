use super::*;
use ot_game::{Direction, PartyMark, Skull, Slot, Square};
use std::collections::HashMap;

/// Item ids below 100 carry a count byte in these tests.
fn layout(id: u16) -> bool {
    id < 100
}

fn creature(id: u32, name: Option<&str>) -> Thing {
    Thing::Creature(CreatureBlock {
        id,
        kind: kind_of(id),
        intro: name.map(|n| CreatureIntro { forget_id: 0, name: n.into(), guild_emblem: 0 }),
        health_percent: 100,
        facing: Some(Direction::South),
        outfit: Outfit { look_type: 128, head: 1, body: 2, legs: 3, feet: 4, addons: 0, look_item: 0, mount: 0 },
        light_level: 0,
        light_color: 0,
        speed: 220,
        skull: Skull::None,
        party_shield: PartyMark::None,
        blocks_path: true,
    })
}

/// A deterministic patchy world: most tiles exist, with holes and long empty runs.
struct World {
    extra: HashMap<Position, Vec<Thing>>,
}

impl World {
    fn new() -> Self {
        Self { extra: HashMap::new() }
    }
}

impl TileSource for World {
    fn tile(&self, pos: Position) -> Option<Vec<Thing>> {
        if let Some(things) = self.extra.get(&pos) {
            return Some(things.clone());
        }
        let h = u32::from(pos.x)
            .wrapping_mul(31)
            .wrapping_add(u32::from(pos.y).wrapping_mul(17))
            .wrapping_add(u32::from(pos.z).wrapping_mul(101));
        match pos.z {
            // Floors far from the ground are almost empty: exercises long skips (over 255).
            0..=4 | 11..=15 => (h % 97 == 0).then(|| vec![Thing::Item(Item::new(4000 + u16::from(pos.z)))]),
            _ if h % 7 == 0 => None,
            _ => {
                let mut things = vec![Thing::Item(Item::new(100 + (h % 400) as u16))];
                if h % 5 == 0 {
                    things.push(Thing::Item(Item { id: 10 + (h % 50) as u16, subtype: Some((h % 100) as u8 + 1) }));
                }
                Some(things)
            }
        }
    }
}

fn expected(world: &World, center: Position) -> HashMap<Position, Vec<Thing>> {
    let mut out = HashMap::new();
    for z in visible_floors(center.z) {
        for x in center.x - 20..=center.x + 20 {
            for y in center.y - 20..=center.y + 20 {
                let pos = Position { x, y, z };
                if can_see(center, pos) {
                    if let Some(things) = world.tile(pos) {
                        out.insert(pos, things);
                    }
                }
            }
        }
    }
    out
}

/// Applies map messages the way a client does and returns what it knows.
#[derive(Default)]
struct View {
    tiles: HashMap<Position, Vec<Thing>>,
    center: Option<Position>,
}

impl View {
    fn apply(&mut self, msgs: Vec<ServerMsg>) {
        for msg in msgs {
            match msg {
                ServerMsg::MapDescription { center, tiles } => {
                    self.tiles.clear();
                    self.center = Some(center);
                    self.tiles.extend(tiles.into_iter().map(|t| (t.pos, t.things)));
                }
                ServerMsg::MapStrip { center, tiles } | ServerMsg::FloorChange { center, tiles } => {
                    self.center = Some(center);
                    self.tiles.retain(|pos, _| can_see(center, *pos));
                    self.tiles.extend(tiles.into_iter().map(|t| (t.pos, t.things)));
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}

fn parse_all(parser: &mut GameParser, bytes: &[u8]) -> Vec<ServerMsg> {
    let parsed = parser.parse(bytes, &layout);
    assert_eq!(parsed.error, None);
    parsed.msgs
}

#[test]
fn map_description_round_trips_on_every_kind_of_floor() {
    let world = World::new();
    for z in [0, 5, 7, 8, 9, 12, 14, 15] {
        let center = Position::new(1000, 1000, z);
        let mut w = Writer::new();
        write_map_description(&mut w, &world, center);
        let mut parser = GameParser::new();
        let mut view = View::default();
        view.apply(parse_all(&mut parser, w.as_slice()));
        assert_eq!(parser.center(), Some(center));
        assert_eq!(view.tiles, expected(&world, center), "floor {z}");
    }
}

#[test]
fn walking_keeps_the_view_exact() {
    let world = World::new();
    for z in [7, 9] {
        let mut pos = Position::new(500, 500, z);
        let mut w = Writer::new();
        write_map_description(&mut w, &world, pos);
        let mut parser = GameParser::new();
        let mut view = View::default();
        view.apply(parse_all(&mut parser, w.as_slice()));
        let walk = [
            Direction::North,
            Direction::NorthEast,
            Direction::East,
            Direction::SouthEast,
            Direction::South,
            Direction::SouthWest,
            Direction::West,
            Direction::NorthWest,
        ];
        for dir in walk.into_iter().cycle().take(40) {
            let next = pos.step(dir).unwrap();
            let mut w = Writer::new();
            write_step_strips(&mut w, &world, pos, next);
            view.apply(parse_all(&mut parser, w.as_slice()));
            pos = next;
            assert_eq!(parser.center(), Some(pos));
            assert_eq!(view.tiles, expected(&world, pos), "after stepping {dir:?} to {pos}");
        }
    }
}

#[test]
fn floor_changes_keep_the_view_exact() {
    let world = World::new();
    // Down from the surface to the deepest floor and back up to the sky, with a sideways
    // step on every change, as stairs do.
    let mut zs: Vec<u8> = (8..=15).collect();
    zs.extend((0..=14).rev());
    let mut pos = Position::new(800, 800, 7);
    let mut w = Writer::new();
    write_map_description(&mut w, &world, pos);
    let mut parser = GameParser::new();
    let mut view = View::default();
    view.apply(parse_all(&mut parser, w.as_slice()));
    for (i, z) in zs.into_iter().enumerate() {
        let dir = Direction::ALL[i % 8];
        let mut next = pos.step(dir).unwrap();
        next.z = z;
        let mut w = Writer::new();
        write_floor_change(&mut w, &world, pos, next);
        write_step_strips(&mut w, &world, pos, next);
        view.apply(parse_all(&mut parser, w.as_slice()));
        pos = next;
        assert_eq!(parser.center(), Some(pos), "center after moving to floor {z}");
        assert_eq!(view.tiles, expected(&world, pos), "view after moving to floor {z}");
    }
}

#[test]
fn creatures_in_tiles_are_parsed() {
    let mut world = World::new();
    let center = Position::new(300, 300, 7);
    let here = vec![
        Thing::Item(Item::new(106)),
        creature(0x1000_0001, Some("Tester")),
        creature(0x4000_0002, None),
        Thing::Item(Item { id: 31, subtype: Some(100) }),
    ];
    world.extra.insert(center, here.clone());
    let mut w = Writer::new();
    write_map_description(&mut w, &world, center);
    let msgs = parse_all(&mut GameParser::new(), w.as_slice());
    let ServerMsg::MapDescription { tiles, .. } = &msgs[0] else { panic!() };
    assert_eq!(tiles.iter().find(|t| t.pos == center).unwrap().things, here);
}

#[test]
fn every_simple_message_round_trips_in_one_frame() {
    let p = Position::new(100, 200, 7);
    let q = Position::new(101, 200, 7);
    let outfit = Outfit { look_type: 0, look_item: 3031, mount: 5, ..Outfit::default() };
    let msgs = vec![
        ServerMsg::SelfAppear { player_id: 0x1000_0001, can_report_bugs: false },
        ServerMsg::Disconnect("bye".into()),
        ServerMsg::InfoBox("fyi".into()),
        ServerMsg::WaitList { message: "full".into(), retry_seconds: 5 },
        ServerMsg::Ping,
        ServerMsg::Death,
        ServerMsg::TileReplace { pos: p, things: Some(vec![Thing::Item(Item::new(106)), creature(7, Some("Rat"))]) },
        ServerMsg::TileReplace { pos: p, things: None },
        ServerMsg::TileReplace { pos: p, things: Some(vec![]) },
        ServerMsg::TileAdd { pos: p, stack_pos: 1, thing: Thing::Item(Item { id: 31, subtype: Some(2) }) },
        ServerMsg::TileAdd { pos: p, stack_pos: 2, thing: creature(8, None) },
        ServerMsg::TileChange { pos: p, stack_pos: 1, change: TileChange::Thing(Thing::Item(Item::new(1234))) },
        ServerMsg::TileChange { pos: p, stack_pos: 1, change: TileChange::Thing(creature(9, Some("Bob"))) },
        ServerMsg::TileChange {
            pos: p,
            stack_pos: 1,
            change: TileChange::Turn { creature_id: 9, facing: Some(Direction::West) },
        },
        ServerMsg::TileRemove { pos: p, stack_pos: 1 },
        ServerMsg::CreatureMove { from: p, stack_pos: 1, to: q },
        ServerMsg::ContainerOpen {
            id: 0,
            item: Item::new(1988),
            name: "backpack".into(),
            capacity: 20,
            has_parent: false,
            items: vec![Item::new(2120), Item { id: 31, subtype: Some(77) }],
        },
        ServerMsg::ContainerClose(0),
        ServerMsg::ContainerAdd { id: 0, item: Item { id: 31, subtype: Some(1) } },
        ServerMsg::ContainerUpdate { id: 0, slot: 3, item: Item::new(2000) },
        ServerMsg::ContainerRemove { id: 0, slot: 3 },
        ServerMsg::InventorySet { slot: Slot::Back, item: Item::new(1988) },
        ServerMsg::InventoryClear(Slot::Armor),
        ServerMsg::ShopOpen(vec![ShopOffer {
            item_id: 2666,
            subtype: 0,
            name: "meat".into(),
            weight: 1300,
            buy_price: 5,
            sell_price: 0,
        }]),
        ServerMsg::ShopGoods { money: 12345, sellable: vec![(2666, 3)] },
        ServerMsg::ShopClose,
        ServerMsg::TradeOffer { counter_offer: false, name: "Bob".into(), items: vec![Item::new(2000)] },
        ServerMsg::TradeOffer { counter_offer: true, name: "Bob".into(), items: vec![] },
        ServerMsg::TradeClose,
        ServerMsg::WorldLight { level: 250, color: 215 },
        ServerMsg::MagicEffect { pos: p, effect: 300 },
        ServerMsg::AnimatedText { pos: p, color: 180, text: "12".into() },
        ServerMsg::DistanceShot { from: p, to: q, missile: 4 },
        ServerMsg::CreatureSquare { id: 9, mark: Square::Attacking },
        ServerMsg::CreatureHealth { id: 9, percent: 50 },
        ServerMsg::CreatureLight { id: 9, level: 7, color: 215 },
        ServerMsg::CreatureOutfit { id: 9, outfit },
        ServerMsg::CreatureSpeed { id: 9, speed: 300 },
        ServerMsg::CreatureSkull { id: 9, skull: Skull::White },
        ServerMsg::CreatureShield { id: 9, shield: PartyMark::Leader },
        ServerMsg::CreaturePassable { id: 9, blocks_path: false },
        ServerMsg::TextWindow {
            window_id: 1,
            item: Item { id: 1950, subtype: None },
            max_length: 100,
            text: "hello".into(),
            writer: "Bob".into(),
            date: "".into(),
        },
        ServerMsg::HouseWindow { door: 0, window_id: 2, text: "guests".into() },
        ServerMsg::Stats(PlayerStats {
            health: 185,
            max_health: 185,
            free_capacity: 47000,
            experience: 4200,
            level: 8,
            level_percent: 0,
            mana: 90,
            max_mana: 90,
            magic_level: 0,
            magic_level_percent: 0,
            soul: 100,
            stamina_minutes: 2520,
        }),
        ServerMsg::Skills(Skill::ALL.map(|skill| SkillLevel { skill, level: 10, percent: 0 }).to_vec()),
        ServerMsg::Conditions(Conditions::NONE.with(Condition::InProtectionZone)),
        ServerMsg::CancelTarget,
        ServerMsg::Speak(Speak {
            statement_id: 0,
            speaker: "Bob".into(),
            level: 8,
            class: Voice::Say,
            pos: Some(p),
            channel: None,
            text: "hi".into(),
        }),
        ServerMsg::Speak(Speak {
            statement_id: 5,
            speaker: "Bob".into(),
            level: 8,
            class: Voice::Channel,
            pos: None,
            channel: Some(3),
            text: "hi all".into(),
        }),
        ServerMsg::Speak(Speak {
            statement_id: 6,
            speaker: "Bob".into(),
            level: 8,
            class: Voice::Private,
            pos: None,
            channel: None,
            text: "psst".into(),
        }),
        ServerMsg::Speak(Speak {
            statement_id: 0,
            speaker: "Sam".into(),
            level: 0,
            class: Voice::FromNpc,
            pos: Some(q),
            channel: None,
            text: "Welcome!".into(),
        }),
        ServerMsg::ChannelList(vec![(3, "World Chat".into()), (9, "Help".into())]),
        ServerMsg::ChannelOpen { id: 10, name: "Loot".into() },
        ServerMsg::PrivateChannelOpen("Bob".into()),
        ServerMsg::OwnChannelCreated { id: 0xFFFF, name: "Bob's Channel".into() },
        ServerMsg::ChannelClose(10),
        ServerMsg::TextMessage { class: Notice::Small, text: "Sorry, not possible.".into() },
        ServerMsg::CancelWalk { facing: Some(Direction::South) },
        ServerMsg::OutfitWindow {
            current: Outfit { look_type: 128, mount: 0, ..Outfit::default() },
            outfits: vec![(128, "Citizen".into(), 0), (129, "Hunter".into(), 3)],
            mounts: vec![(368, "Widow Queen".into())],
        },
        ServerMsg::VipState { guid: 3, name: "Bob".into(), online: true },
        ServerMsg::VipLogin(3),
        ServerMsg::VipLogout(3),
        ServerMsg::Tutorial(1),
        ServerMsg::MinimapMark { pos: p, icon: 4, text: "temple".into() },
        ServerMsg::PreyTimeLeft { slot: 0, seconds: 7200 },
    ];
    let mut w = Writer::new();
    msgs.iter().for_each(|m| m.encode(&mut w));
    let parsed = GameParser::new().parse(w.as_slice(), &layout);
    assert_eq!(parsed.error, None);
    assert_eq!(parsed.msgs, msgs);
}

#[test]
fn an_unknown_opcode_keeps_what_came_before() {
    let mut w = Writer::new();
    ServerMsg::Ping.encode(&mut w);
    let poisoned = ServerMsg::Conditions(Conditions::NONE.with(Condition::Poisoned));
    poisoned.encode(&mut w);
    w.u8(0x9F).u8(1).u8(2);
    let parsed = GameParser::new().parse(w.as_slice(), &layout);
    assert_eq!(parsed.msgs, vec![ServerMsg::Ping, poisoned]);
    assert_eq!(parsed.error, Some(WireError::UnknownOpcode { opcode: 0x9F, offset: 4 }));
}

#[test]
fn truncated_and_misplaced_packets_are_errors_not_panics() {
    let world = World::new();
    let mut w = Writer::new();
    write_map_description(&mut w, &world, Position::new(1000, 1000, 7));
    let bytes = w.into_bytes();
    for cut in [1, 3, 6, 50, bytes.len() - 1] {
        let parsed = GameParser::new().parse(&bytes[..cut], &layout);
        assert!(parsed.error.is_some(), "cut at {cut}");
    }
    // A message that fails to parse must not move the map center.
    let mut parser = GameParser::new();
    assert_eq!(parser.parse(&bytes, &layout).error, None);
    let mut strip = Writer::new();
    write_step_strips(&mut strip, &world, Position::new(1000, 1000, 7), Position::new(1001, 1000, 7));
    let strip = strip.into_bytes();
    assert!(parser.parse(&strip[..strip.len() - 1], &layout).error.is_some());
    assert_eq!(parser.center(), Some(Position::new(1000, 1000, 7)));
    assert_eq!(parser.parse(&strip, &layout).error, None);
    assert_eq!(parser.center(), Some(Position::new(1001, 1000, 7)));
    assert!(GameParser::new().parse(&bytes[..bytes.len() - 1], &layout).msgs.is_empty());
    // A strip or floor change with no map yet.
    for op in [0x65u8, 0xBE] {
        let parsed = GameParser::new().parse(&[op, 0, 0xFF], &layout);
        assert!(matches!(parsed.error, Some(WireError::Invalid(_))));
    }
    // Every single byte as a whole frame: must never panic.
    for op in 0..=255u8 {
        let _ = GameParser::new().parse(&[op], &layout);
        let _ = GameParser::new().parse(&[op, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], &layout);
    }
}

#[test]
fn visibility_matches_the_described_area() {
    let c = Position::new(100, 100, 7);
    assert!(can_see(c, Position::new(92, 94, 7)));
    assert!(can_see(c, Position::new(109, 107, 7)));
    assert!(!can_see(c, Position::new(91, 100, 7)));
    assert!(!can_see(c, Position::new(110, 100, 7)));
    assert!(!can_see(c, Position::new(100, 100, 8)));
    // Higher floors are seen shifted towards the south-east.
    assert!(can_see(c, Position::new(111, 100, 5)));
    let deep = Position::new(100, 100, 10);
    assert!(can_see(deep, Position::new(100, 100, 12)));
    assert!(!can_see(deep, Position::new(100, 100, 13)));
    assert!(!can_see(deep, Position::new(100, 100, 7)));
}

fn bytes_of(msg: &ServerMsg) -> Vec<u8> {
    let mut w = Writer::new();
    msg.encode(&mut w);
    w.into_bytes()
}

#[test]
fn the_games_words_are_written_with_the_numbers_of_this_wire() {
    assert_eq!(bytes_of(&ServerMsg::InventorySet { slot: Slot::Back, item: Item::new(1988) }), [0x78, 3, 0xC4, 0x07]);
    assert_eq!(bytes_of(&ServerMsg::InventoryClear(Slot::Belt)), [0x79, 10]);
    assert_eq!(bytes_of(&ServerMsg::CreatureSkull { id: 9, skull: Skull::White }), [0x90, 9, 0, 0, 0, 3]);
    assert_eq!(bytes_of(&ServerMsg::CreatureShield { id: 9, shield: PartyMark::Leader }), [0x91, 9, 0, 0, 0, 4]);
    assert_eq!(
        bytes_of(&ServerMsg::TextMessage { class: Notice::Small, text: "no".into() }),
        [0xB4, 26, 2, 0, b'n', b'o']
    );
    assert_eq!(bytes_of(&ServerMsg::TextMessage { class: Notice::Look, text: String::new() }), [0xB4, 25, 0, 0]);
    assert_eq!(bytes_of(&ServerMsg::CancelWalk { facing: Some(Direction::South) }), [0xB5, 2]);
    assert_eq!(bytes_of(&ServerMsg::CancelWalk { facing: Some(Direction::NorthEast) }), [0xB5, 7]);
    let in_a_fight = Conditions::NONE.with(Condition::InAFight).with(Condition::InProtectionZone);
    assert_eq!(bytes_of(&ServerMsg::Conditions(in_a_fight)), [0xA2, 0x80, 0x40]);
    let turn = TileChange::Turn { creature_id: 9, facing: Some(Direction::West) };
    let turned = ServerMsg::TileChange { pos: Position::new(1, 2, 7), stack_pos: 1, change: turn };
    assert_eq!(bytes_of(&turned), [0x6B, 1, 0, 2, 0, 7, 1, 0x63, 0, 9, 0, 0, 0, 3]);
    // The skills go out in the wire's order, whatever order the list has them in.
    let mut skills: Vec<SkillLevel> = Skill::ALL
        .into_iter()
        .zip(1..)
        .map(|(skill, level)| SkillLevel { skill, level, percent: level * 10 })
        .collect();
    let in_order = [0xA1, 1, 10, 2, 20, 3, 30, 4, 40, 5, 50, 6, 60, 7, 70];
    assert_eq!(bytes_of(&ServerMsg::Skills(skills.clone())), in_order);
    skills.reverse();
    assert_eq!(bytes_of(&ServerMsg::Skills(skills)), in_order);
    assert_eq!(bytes_of(&ServerMsg::Skills(Vec::new())), [0xA1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let said = Speak {
        statement_id: 0,
        speaker: "Sam".into(),
        level: 0,
        class: Voice::FromNpc,
        pos: Some(Position::new(1, 2, 7)),
        channel: None,
        text: "hi".into(),
    };
    let heard = [0xAA, 0, 0, 0, 0, 3, 0, b'S', b'a', b'm', 0, 0, 5, 1, 0, 2, 0, 7, 2, 0, b'h', b'i'];
    assert_eq!(bytes_of(&ServerMsg::Speak(said)), heard);
}

#[test]
fn a_creature_is_written_with_the_numbers_of_this_wire_and_its_kind_is_read_off_its_id() {
    let Thing::Creature(mut rat) = creature(0x4000_0002, None) else { panic!() };
    (rat.facing, rat.skull, rat.party_shield) = (Some(Direction::SouthWest), Skull::Red, PartyMark::MemberSharing);
    let mut w = Writer::new();
    write_thing(&mut w, &Thing::Creature(rat.clone()));
    let expected = [0x62, 0, 2, 0, 0, 0x40, 100, 4, 128, 0, 1, 2, 3, 4, 0, 0, 0, 0, 0, 220, 0, 4, 5, 1];
    assert_eq!(w.as_slice(), expected);
    let read = read_thing(&mut Reader::new(w.as_slice()), &layout).unwrap();
    assert_eq!(read, Thing::Creature(rat.clone()));
    assert_eq!(rat.kind, ot_game::CreatureKind::Monster);
    // Whatever a sender says it is, the id decides here.
    let mislabelled = CreatureBlock { kind: ot_game::CreatureKind::Npc, ..rat.clone() };
    let mut w = Writer::new();
    write_thing(&mut w, &Thing::Creature(mislabelled));
    assert_eq!(w.as_slice(), expected);
    assert_eq!(read_thing(&mut Reader::new(w.as_slice()), &layout).unwrap(), Thing::Creature(rat));
}

#[test]
fn numbers_the_game_has_no_word_for_survive_the_round_trip() {
    let Thing::Creature(mut odd) = creature(7, None) else { panic!() };
    (odd.skull, odd.party_shield) = (Skull::Other(9), PartyMark::Other(200));
    let msgs = vec![
        ServerMsg::TileAdd { pos: Position::new(1, 2, 7), stack_pos: 1, thing: Thing::Creature(odd) },
        ServerMsg::CreatureSkull { id: 9, skull: Skull::Other(6) },
        ServerMsg::CreatureShield { id: 9, shield: PartyMark::Other(11) },
        ServerMsg::TextMessage { class: Notice::Other(17), text: "?".into() },
        ServerMsg::Speak(Speak {
            statement_id: 0,
            speaker: "Bob".into(),
            level: 8,
            class: Voice::Other(16),
            pos: None,
            channel: None,
            text: "hm".into(),
        }),
    ];
    let mut w = Writer::new();
    msgs.iter().for_each(|m| m.encode(&mut w));
    let bytes = w.into_bytes();
    // The speech comes last, its class as it came.
    let speech = [0xAA, 0, 0, 0, 0, 3, 0, b'B', b'o', b'b', 8, 0, 16, 2, 0, b'h', b'm'];
    assert!(bytes.ends_with(&speech), "{bytes:02x?}");
    let parsed = GameParser::new().parse(&bytes, &layout);
    assert_eq!(parsed.error, None);
    assert_eq!(parsed.msgs, msgs);
}

#[test]
fn a_slot_nobody_has_is_read_past_and_what_follows_is_still_good() {
    let mut w = Writer::new();
    w.u8(0x78).u8(11).u16(1988);
    w.u8(0x78).u8(0).u16(31).u8(5);
    w.u8(0x79).u8(11);
    ServerMsg::InventoryClear(Slot::Head).encode(&mut w);
    let parsed = GameParser::new().parse(w.as_slice(), &layout);
    assert_eq!(parsed.error, None);
    assert_eq!(parsed.msgs, vec![ServerMsg::InventoryClear(Slot::Head)]);
}

#[test]
fn a_facing_the_game_does_not_have_is_no_facing() {
    let parsed = GameParser::new().parse(&[0xB5, 9], &layout);
    assert_eq!((parsed.error, parsed.msgs), (None, vec![ServerMsg::CancelWalk { facing: None }]));
}
