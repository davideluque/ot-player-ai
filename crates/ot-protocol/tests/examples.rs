//! The example messages in `messages/8.60` and, for what Canary writes
//! differently, `messages/8.60-canary`: each a small JSON file with the
//! version, the bytes as hex and what they mean in the words of `ot-game`.
//! Read here in both directions: the bytes must mean what the file says, and
//! what the file says must be written as those bytes.
//!
//! The files are plain so that other programs can test against them too. They
//! hold invented names and numbers only: nothing from a real server.
//!
//! To write them again after adding one to `examples()`:
//!
//!     cargo test -p ot-protocol --test examples -- --ignored

use ot_game::report::{
    ChoiceWindow, Condition, Conditions, Notice, PlayerStats, ShopOffer, Skill, SkillLevel, Speak, TileChange, Voice,
};
use ot_game::{
    CreatureBlock, CreatureIntro, CreatureKind, Deed, Direction, Item, Outfit, PartyMark, Place, Position, Report,
    Skull, Slot, Speech, Stance, Thing,
};
use ot_protocol::game::{ClientMsg, ClientWire, Dialect, GameParser, ServerWire};
use ot_protocol::v860::{VERSION, VERSION_CANARY};
use ot_protocol::wire::Writer;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Every folder: its version, how that version writes, and what is in it.
fn folders() -> Vec<(&'static str, Dialect, Vec<Listed>)> {
    vec![(VERSION, Dialect::Tfs, examples()), (VERSION_CANARY, Dialect::Canary, canary_examples())]
}

/// The file's name, a line about it, and what it means.
type Listed = (&'static str, &'static str, Meaning);

/// One file of the folder.
#[derive(Serialize, Deserialize)]
struct Example {
    version: String,
    /// "server" for what a server reports, "player" for what a player does.
    from: String,
    about: String,
    /// One message as it travels inside a frame, before any encryption.
    bytes: String,
    /// The same in the words of `ot-game`: a `Report` or a `Deed`.
    meaning: serde_json::Value,
    /// Items that are followed by a count on this wire. Which ones are is not
    /// in the message; a reader has to know it from the server's item file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    items_with_a_count: Vec<u16>,
}

fn folder(version: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../messages").join(version)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

fn unhex(text: &str) -> Vec<u8> {
    text.split_whitespace().map(|b| u8::from_str_radix(b, 16).expect("two hex digits")).collect()
}

fn written(report: &Report, dialect: Dialect) -> Vec<u8> {
    let mut w = Writer::new().of(dialect);
    report.encode(&mut w);
    w.into_bytes()
}

/// In the examples these item ids carry a count.
const COUNTED: [u16; 2] = [2001, 2002];
const COIN: u16 = 2001;
const ARROW: u16 = 2002;
const SWORD: u16 = 3001;
const BAG: u16 = 3002;
const HAM: u16 = 3003;

const ANA: u32 = 0x1000_0007;
const WOLF: u32 = 0x4000_0021;

fn at(x: u16, y: u16) -> Position {
    Position::new(x, y, 7)
}

fn clothes() -> Outfit {
    Outfit { look_type: 130, head: 78, body: 69, legs: 58, feet: 76, addons: 1, look_item: 0, mount: 0 }
}

fn wolf() -> CreatureBlock {
    CreatureBlock {
        id: WOLF,
        kind: CreatureKind::Monster,
        intro: Some(CreatureIntro { forget_id: 0, name: "Grey Wolf".into(), guild_emblem: 0 }),
        health_percent: 80,
        facing: Some(Direction::West),
        outfit: Outfit { look_type: 27, head: 0, body: 0, legs: 0, feet: 0, addons: 0, look_item: 0, mount: 0 },
        light_level: 0,
        light_color: 0,
        speed: 180,
        skull: Skull::None,
        party_shield: PartyMark::None,
        blocks_path: true,
    }
}

fn says(speaker: &str, level: u16, class: Voice, pos: Option<Position>, text: &str) -> Report {
    Report::Speak(Speak {
        statement_id: 0,
        speaker: speaker.into(),
        level,
        class,
        pos,
        channel: None,
        text: text.into(),
    })
}

enum Meaning {
    Server(Report),
    Player(Deed),
}

/// Every example: the file's name, a line about it, and what it means.
fn examples() -> Vec<Listed> {
    use Meaning::{Player, Server};
    let coins = |count| Item { id: COIN, subtype: Some(count) };
    let plain = |id| Item { id, subtype: None };
    vec![
        // What a server reports.
        ("server-ping", "The server asks whether the player is still there.", Server(Report::Ping)),
        (
            "server-queue",
            "The world is full: the player waits in a queue and may ask again in a while.",
            Server(Report::WaitList {
                message: "Too many players online. You are at place 3.".into(),
                retry_seconds: 5,
            }),
        ),
        (
            "server-you-are-here",
            "The first thing after logging in: the player's own id.",
            Server(Report::SelfAppear { player_id: ANA, can_report_bugs: false }),
        ),
        (
            "server-creature-appears",
            "A creature the player has not met before comes into view, with its name and looks.",
            Server(Report::TileAdd { pos: at(105, 98), stack_pos: 1, thing: Thing::Creature(wolf()) }),
        ),
        (
            "server-creature-steps",
            "A creature takes a step to the east.",
            Server(Report::CreatureMove { from: at(105, 98), stack_pos: 1, to: at(106, 98) }),
        ),
        (
            "server-creature-turns",
            "A creature turns to face south.",
            Server(Report::TileChange {
                pos: at(106, 98),
                stack_pos: 1,
                change: TileChange::Turn { creature_id: WOLF, facing: Some(Direction::South) },
            }),
        ),
        (
            "server-creature-health",
            "A creature is down to two fifths of its health.",
            Server(Report::CreatureHealth { id: WOLF, percent: 40 }),
        ),
        (
            "server-creature-skull",
            "A player has attacked somebody and wears a white skull for it.",
            Server(Report::CreatureSkull { id: ANA, skull: Skull::White }),
        ),
        (
            "server-creature-party",
            "A player is the leader of the party the viewer is in.",
            Server(Report::CreatureShield { id: ANA, shield: PartyMark::Leader }),
        ),
        (
            "server-creature-outfit",
            "A player has changed clothes.",
            Server(Report::CreatureOutfit { id: ANA, outfit: clothes() }),
        ),
        (
            "server-item-appears",
            "Twelve coins land on a tile.",
            Server(Report::TileAdd { pos: at(100, 100), stack_pos: 1, thing: Thing::Item(coins(12)) }),
        ),
        ("server-thing-gone", "The thing second from the top of a tile is gone.", {
            Server(Report::TileRemove { pos: at(100, 100), stack_pos: 1 })
        }),
        (
            "server-bag-opens",
            "A bag opens: room for eight things, two inside.",
            Server(Report::ContainerOpen {
                id: 0,
                item: plain(BAG),
                name: "bag".into(),
                capacity: 8,
                has_parent: false,
                items: vec![coins(40), plain(HAM)],
            }),
        ),
        (
            "server-sword-in-hand",
            "The player now holds a sword in the left hand.",
            Server(Report::InventorySet { slot: Slot::LeftHand, item: plain(SWORD) }),
        ),
        ("server-belt-empty", "The player's belt is empty now.", Server(Report::InventoryClear(Slot::Belt))),
        (
            "server-somebody-says",
            "A player near by says something aloud.",
            Server(says("Ana Lind", 23, Voice::Say, Some(at(101, 100)), "hi all")),
        ),
        (
            "server-npc-answers",
            "An NPC answers the player; only the player hears it.",
            Server(says("Old Tom", 0, Voice::FromNpc, Some(at(98, 97)), "Welcome, Ana Lind! Say {trade}.")),
        ),
        (
            "server-line-on-screen",
            "A line in the middle of the screen: the answer to looking at something.",
            Server(Report::TextMessage { class: Notice::Look, text: "You see a wooden sword.".into() }),
        ),
        (
            "server-small-line",
            "The small white line at the bottom of the screen.",
            Server(Report::TextMessage { class: Notice::Small, text: "Sorry, not possible.".into() }),
        ),
        (
            "server-conditions",
            "The player is in a fight and has been poisoned.",
            Server(Report::Conditions([Condition::Poisoned, Condition::InAFight].into_iter().collect::<Conditions>())),
        ),
        (
            "server-stats",
            "The player's health, mana, level and the rest.",
            Server(Report::Stats(PlayerStats {
                health: 185,
                max_health: 240,
                free_capacity: 41_000,
                experience: 15_300,
                level: 12,
                level_percent: 40,
                mana: 60,
                max_mana: 90,
                magic_level: 3,
                magic_level_percent: 15,
                soul: 100,
                stamina_minutes: 2520,
            })),
        ),
        (
            "server-skills",
            "The player's skills, each with how far it is towards the next level.",
            Server(Report::Skills(
                Skill::ALL
                    .iter()
                    .zip([10u8, 12, 31, 10, 14, 28, 11])
                    .map(|(&skill, level)| SkillLevel { skill, level, percent: 50 })
                    .collect(),
            )),
        ),
        (
            "server-shop-opens",
            "An NPC shows what it trades in: it sells ham and buys swords.",
            Server(Report::ShopOpen(vec![
                ShopOffer { item_id: HAM, subtype: 0, name: "ham".into(), weight: 3000, buy_price: 8, sell_price: 0 },
                ShopOffer {
                    item_id: SWORD,
                    subtype: 0,
                    name: "wooden sword".into(),
                    weight: 3500,
                    buy_price: 0,
                    sell_price: 25,
                },
            ])),
        ),
        (
            "server-shop-money",
            "With the shop open: the money the player can spend, and what it could sell.",
            Server(Report::ShopGoods { money: 312, sellable: vec![(SWORD, 1)] }),
        ),
        ("server-target-lost", "What the player attacked is gone or out of reach.", Server(Report::CancelTarget)),
        (
            "server-step-refused",
            "The step the player asked for did not happen; the player still faces north.",
            Server(Report::CancelWalk { facing: Some(Direction::North) }),
        ),
        ("server-you-died", "The player has died.", Server(Report::Death)),
        // What a player does.
        ("player-ping", "The answer to the server's ping.", Player(Deed::Ping)),
        ("player-logout", "The player asks to leave the game.", Player(Deed::Logout)),
        ("player-step", "One step to the north.", Player(Deed::Walk(Direction::North))),
        (
            "player-walk",
            "A walk of several steps, as a click on the map makes it.",
            Player(Deed::AutoWalk(vec![Direction::East, Direction::East, Direction::SouthEast, Direction::South])),
        ),
        ("player-turn", "The player turns to face west without stepping.", Player(Deed::Turn(Direction::West))),
        ("player-say", "Said aloud.", Player(Deed::Say(Speech::Say("hi".into())))),
        ("player-to-npc", "Said to the NPCs near by, where only they hear it.", {
            Player(Deed::Say(Speech::ToNpc("trade".into())))
        }),
        (
            "player-private",
            "A private message to another player.",
            Player(Deed::Say(Speech::Private { to: "Bo Marsh".into(), text: "are you there?".into() })),
        ),
        ("player-attack", "The player attacks a creature.", Player(Deed::Attack(WOLF))),
        ("player-stop-attack", "The player stops attacking.", Player(Deed::Attack(0))),
        ("player-follow", "The player follows a creature.", Player(Deed::Follow(ANA))),
        (
            "player-fight-modes",
            "Balanced, standing still, and unable to attack players by mistake.",
            Player(Deed::FightModes { fight: Stance::Balanced, chase: false, secure: true }),
        ),
        (
            "player-pick-up",
            "Twelve coins from the ground into the fourth place of the first open bag.",
            Player(Deed::MoveThing {
                from: Place::Ground { pos: at(100, 100), stack: 1 },
                item_id: COIN,
                to: Place::Held { container: 0, index: 3 },
                count: 12,
            }),
        ),
        (
            "player-put-on",
            "A sword from the bag into the left hand.",
            Player(Deed::MoveThing {
                from: Place::Held { container: 0, index: 1 },
                item_id: SWORD,
                to: Place::Worn(Slot::LeftHand),
                count: 1,
            }),
        ),
        (
            "player-drop",
            "Twenty arrows from the belt onto the ground.",
            Player(Deed::MoveThing {
                from: Place::Worn(Slot::Belt),
                item_id: ARROW,
                to: Place::tile(at(101, 100)),
                count: 20,
            }),
        ),
        (
            "player-look",
            "The player looks at what lies on a tile.",
            Player(Deed::LookAt { at: Place::Ground { pos: at(100, 100), stack: 1 }, item_id: SWORD }),
        ),
        (
            "player-eat",
            "The player uses a ham, wherever it carries one: as a hotkey does.",
            Player(Deed::UseItem { at: Place::Anywhere, item_id: HAM, index: 0 }),
        ),
        (
            "player-open-bag",
            "The player opens the bag on its back as its first open container.",
            Player(Deed::UseItem { at: Place::Worn(Slot::Back), item_id: BAG, index: 0 }),
        ),
        (
            "player-use-on-creature",
            "The player uses something it carries on a creature: a potion on itself, say.",
            Player(Deed::UseOnCreature { from: Place::Anywhere, item_id: HAM, creature_id: ANA }),
        ),
        (
            "player-buy",
            "In an open shop: five hams, not more than the player can carry.",
            Player(Deed::ShopBuy { item_id: HAM, subtype: 0, amount: 5, ignore_capacity: false, with_backpack: false }),
        ),
        (
            "player-sell",
            "In an open shop: one sword, but never the one in the hand.",
            Player(Deed::ShopSell { item_id: SWORD, subtype: 0, amount: 1, ignore_equipped: true }),
        ),
        ("player-close-shop", "The player closes the shop window.", Player(Deed::ShopClose)),
        ("player-set-outfit", "The player chooses clothes.", Player(Deed::SetOutfit(clothes()))),
        ("player-party-invite", "The player invites somebody to a party.", Player(Deed::PartyInvite(ANA))),
        ("player-party-join", "The player accepts the invitation of a party's leader.", Player(Deed::PartyJoin(ANA))),
        ("player-party-leave", "The player leaves the party.", Player(Deed::PartyLeave)),
    ]
}

/// What Canary writes in another way. Everything else is as in `examples`.
fn canary_examples() -> Vec<Listed> {
    use Meaning::Server;
    let clothes = || Outfit { mount: 0, ..clothes() };
    vec![
        (
            "server-stats",
            "Health and mana have 2 bytes each.",
            Server(Report::Stats(PlayerStats {
                health: 185,
                max_health: 210,
                free_capacity: 41_300,
                experience: 4_200,
                level: 9,
                level_percent: 0,
                mana: 35,
                max_mana: 60,
                magic_level: 2,
                magic_level_percent: 40,
                soul: 100,
                stamina_minutes: 2520,
            })),
        ),
        (
            "server-creature-appears",
            "The outfit of a creature ends with the addons: no mount.",
            Server(Report::TileAdd { pos: at(101, 100), stack_pos: 1, thing: Thing::Creature(wolf()) }),
        ),
        (
            "server-creature-outfit",
            "The same when somebody changes clothes.",
            Server(Report::CreatureOutfit { id: ANA, outfit: clothes() }),
        ),
        (
            "server-outfit-window",
            "The count of outfits has 1 byte; mounts follow.",
            Server(Report::OutfitWindow {
                current: clothes(),
                outfits: vec![(128, "Citizen".into(), 0), (129, "Hunter".into(), 1)],
                mounts: vec![(368, "Grey Mare".into())],
            }),
        ),
        (
            "server-shop-money",
            "The money has 8 bytes and counts what is in the bank.",
            Server(Report::ShopGoods { money: 5_000_000_000, sellable: vec![(SWORD, 1)] }),
        ),
        (
            "server-text-window",
            "What the text stands on is written like any other item, with its count if it has one.",
            Server(Report::TextWindow {
                window_id: 1,
                item: Item { id: COIN, subtype: Some(1) },
                max_length: 40,
                text: "Mind the wolf".into(),
                writer: "Ana".into(),
                date: String::new(),
            }),
        ),
        (
            "server-choice-window",
            "A question with buttons and a list: each has a text and a number.",
            Server(Report::ChoiceWindow(ChoiceWindow {
                window_id: 7,
                title: "The ferry".into(),
                text: "Where to?".into(),
                buttons: vec![("Go".into(), 1), ("Stay".into(), 2)],
                choices: vec![("North shore".into(), 1), ("South shore".into(), 2)],
                escape_button: 2,
                enter_button: 1,
                priority: 0,
            })),
        ),
        (
            "player-answer-choice",
            "The answer to such a question: the window, the button and the line of the list.",
            Meaning::Player(Deed::AnswerChoice { window_id: 7, button: 1, choice: 2 }),
        ),
    ]
}

fn example(version: &str, dialect: Dialect, about: &str, meaning: &Meaning) -> Example {
    let (from, bytes, meaning) = match meaning {
        Meaning::Server(report) => ("server", written(report, dialect), serde_json::to_value(report)),
        Meaning::Player(deed) => ("player", ClientWire::encode(deed), serde_json::to_value(deed)),
    };
    let text = serde_json::to_string(&meaning.as_ref().expect("a meaning that can be written as JSON")).unwrap();
    // Only the examples that hold such an item need to say so.
    let items_with_a_count = COUNTED.iter().copied().filter(|id| text.contains(&id.to_string())).collect();
    Example {
        version: version.into(),
        from: from.into(),
        about: about.into(),
        bytes: hex(&bytes),
        meaning: meaning.unwrap(),
        items_with_a_count,
    }
}

#[test]
#[ignore = "writes the example files; run it after adding an example"]
fn write_the_example_messages() {
    for (version, dialect, listed) in folders() {
        let folder = folder(version);
        std::fs::create_dir_all(&folder).unwrap();
        for (name, about, meaning) in listed {
            let text = serde_json::to_string_pretty(&example(version, dialect, about, &meaning)).unwrap();
            std::fs::write(folder.join(format!("{name}.json")), text + "\n").unwrap();
        }
    }
}

fn files(version: &str) -> Vec<(String, Example)> {
    let mut files: Vec<_> = std::fs::read_dir(folder(version))
        .expect("the folder of example messages")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            let example = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            (name, example)
        })
        .collect()
}

#[test]
fn every_example_message_means_what_it_says_and_is_written_as_it_reads() {
    for (version, dialect, _) in folders() {
        for (name, example) in files(version) {
            assert_eq!(example.version, version, "{name}");
            let bytes = unhex(&example.bytes);
            match example.from.as_str() {
                "server" => {
                    let report: Report =
                        serde_json::from_value(example.meaning).unwrap_or_else(|e| panic!("{name}: {e}"));
                    let counted = example.items_with_a_count;
                    let read = GameParser::of(dialect).parse(&bytes, &|id: u16| counted.contains(&id));
                    assert!(read.error.is_none(), "{name}: {:?}", read.error);
                    assert_eq!(read.msgs, vec![report.clone()], "{name}: the bytes mean something else");
                    assert_eq!(hex(&written(&report, dialect)), example.bytes, "{name}: written otherwise");
                }
                "player" => {
                    let deed: Deed = serde_json::from_value(example.meaning).unwrap_or_else(|e| panic!("{name}: {e}"));
                    assert_eq!(hex(&ClientWire::encode(&deed)), example.bytes, "{name}: the deed is written otherwise");
                    let read = <ClientMsg as ClientWire>::decode(&bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"));
                    assert_eq!(read, deed, "{name}: the bytes mean something else");
                }
                other => panic!("{name}: from {other:?}, which is neither server nor player"),
            }
        }
    }
}

#[test]
fn the_folders_hold_exactly_the_examples_listed_here() {
    for (version, dialect, mut listed) in folders() {
        listed.sort_by_key(|(name, _, _)| *name);
        let names: Vec<String> = listed.iter().map(|(name, _, _)| format!("{name}.json")).collect();
        let files = files(version);
        let found: Vec<String> = files.iter().map(|(name, _)| name.clone()).collect();
        assert_eq!(found, names, "{version}: run the ignored test that writes the examples");
        for ((name, about, meaning), (_, file)) in listed.iter().zip(files) {
            let fresh = example(version, dialect, about, meaning);
            assert_eq!(file.bytes, fresh.bytes, "{version}/{name}: the file is out of date");
            assert_eq!(file.meaning, fresh.meaning, "{version}/{name}: the file is out of date");
        }
    }
}

/// Whether these bytes read to their end and are written the same. They are the
/// recorded examples from the documentation of the Canary server's branch.
fn canary_sent(bytes: &str) -> Report {
    let read = GameParser::of(Dialect::Canary).parse(&unhex(bytes), &|_| false);
    assert!(read.error.is_none(), "{:?} in {bytes}", read.error);
    let [report] = &read.msgs[..] else { panic!("not one message: {:?}", read.msgs) };
    assert_eq!(hex(&written(report, Dialect::Canary)), bytes);
    report.clone()
}

#[test]
fn what_a_canary_server_sent_is_read_to_the_last_byte() {
    let Report::Stats(stats) =
        canary_sent("a0 4f 03 c5 03 84 ca 01 00 80 b8 31 00 3c 00 01 5e 01 5e 01 06 00 64 d8 09")
    else {
        panic!("no stats")
    };
    assert_eq!((stats.health, stats.max_health, stats.mana, stats.max_mana), (847, 965, 350, 350));
    assert_eq!((stats.level, stats.free_capacity, stats.stamina_minutes), (60, 117_380, 2520));
    let Report::ShopGoods { money: 38_100, .. } = canary_sent("7b d4 94 00 00 00 00 00 00 00") else {
        panic!("other money")
    };
    let Report::TextWindow { item, text, .. } =
        canary_sent("96 01 00 00 00 ff 0a 0b 00 0b 00 48 65 6c 6c 6f 20 74 68 65 72 65 00 00 00 00")
    else {
        panic!("no text")
    };
    assert_eq!((item.id, text.as_str()), (2815, "Hello there"));
    canary_sent("8e 0b 00 00 10 82 00 01 02 03 04 03");
    canary_sent("8e 0b 00 00 10 00 00 26 0b");
    canary_sent(concat!(
        "fa 07 00 00 00 05 00 54 69 74 6c 65 04 00 54 65 78 74 02 02 00 4f 6b 01 02 00 4e 6f 02 ",
        "02 03 00 4f 6e 65 01 03 00 54 77 6f 02 02 01 00"
    ));
}

#[test]
fn an_unknown_message_costs_its_own_frame_only_and_is_named_with_the_one_before() {
    let mut parser = GameParser::of(Dialect::Canary);
    // A quest log nobody asked for is skipped; 0xEE nobody knows.
    let read = parser.parse(&unhex("1e f0 01 00 07 00 02 00 48 69 00 b5 02 ee 01 02"), &|_| false);
    assert_eq!(read.msgs, vec![Report::Ping, Report::CancelWalk { facing: Some(Direction::South) }]);
    assert!(read.error.unwrap().to_string().contains("0xEE"));
    assert_eq!(read.before, Some(0xB5));
    assert_eq!(parser.parse(&[0x1E], &|_| false).msgs, vec![Report::Ping]);
}
