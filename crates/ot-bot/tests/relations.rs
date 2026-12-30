//! Friends and rivals against the simulated server: what the bots remember of
//! somebody from other days decides whom they help and whom they give something.

mod common;

use common::{account, count, shipped_behavior, with_manager, Install};
use ot_bot::brain::relations::RelationDefs;
use ot_bot::memory::{Bond, Memory, Moment, What};
use ot_game::{Item, Position};
use ot_sim::{Sim, SimConfig, SimEvent, CHEESE, FLOOR, POTION};
use std::time::Duration;

/// Bots that stand where they are, unless somebody means something to them.
const STANDS_ABOUT: &str = r#"
[need.restless]
rise_per_minute = 1
fall_per_minute = 1

[goal.rest]
plan = "rest"
score = [{ input = "always" }]

[plan.rest]
steps = [{ wait = [20, 30] }]

[reflex.fight_back]
calm_after_seconds = 4

[reflex.heal]
below = 0.6
potions = [{ name = "health potion", level = 0, vocations = [] }]

[pack.supplies]
food = 10
spend = 1.0

[pack.eat]
every_seconds = [5, 8]
"#;

/// What the shipped files say about friends, with nothing left to chance.
fn use_shipped_relations(install: &Install) {
    let shipped = |file: &str| std::fs::read_to_string(shipped_behavior().join(file)).unwrap();
    let relations = shipped("relations.toml").replace("friends = 0.95", "friends = 1.0");
    let relations = relations.replace("chance = 0.7", "chance = 1.0");
    install.use_behavior(&format!("{STANDS_ABOUT}\n{}\n{relations}", shipped("company.toml")));
}

/// Writes into the bots' memory that yesterday `who` did this to `bot`, so often.
fn remembers(install: &Install, bot: &str, who: &str, what: What, times: u32) {
    remembers_from(ot_bot::wardrobe::today() - 86_400, install, bot, who, what, times);
}

fn remembers_from(at: u64, install: &Install, bot: &str, who: &str, what: What, times: u32) {
    let config = install.config();
    std::fs::create_dir_all(&config.paths.runtime).unwrap();
    let memory = Memory::open(&config.paths.runtime.join("memory.sqlite"), &config.world()).unwrap();
    let pen = memory.of(bot).1.unwrap();
    let mut bond = Bond::default();
    for _ in 0..times {
        bond.note(what, at);
        pen.write(&Moment { what, name: who.into(), at, place: None }, Some(bond));
    }
}

const HURT: u32 = 60;

/// Ana is in trouble with a rat not far from a bot in town that has something in
/// its memory about her. Returns what happened within `seconds`.
async fn ana_in_trouble(test: &str, past: Option<What>, potions: usize, seconds: u64) -> Vec<SimEvent> {
    let accounts = [account(1, 1005, 1005)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        fight_turn: Duration::from_millis(1000),
        armed: true,
        potions: potions as u32,
        bags: vec![("Bot 1".into(), vec![Item::new(POTION); potions])],
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new(test, &sim, &accounts, "");
    use_shipped_relations(&install);
    if let Some(what) = past {
        remembers(&install, "Bot 1", "Ana", what, 3);
    }
    sim.add_puppet("Ana", Position::new(1008, 1006, FLOOR));
    let result = with_manager(&install, async {
        let secs = Duration::from_secs;
        sim.wait_for("the bot", secs(20), |e| count(e, |e| matches!(e, SimEvent::Login(_))) == 1).await;
        tokio::time::sleep(secs(6)).await;
        sim.set_health("Ana", HURT);
        sim.add_monster("Rat", Position::new(1009, 1007, FLOOR), 30, 1);
        for _ in 0..seconds * 4 {
            if count(&sim.events(), killed_by_the_bot) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });
    result.await.unwrap();
    sim.events()
}

fn killed_by_the_bot(event: &SimEvent) -> bool {
    matches!(event, SimEvent::Killed { by, .. } if by == "Bot 1")
}

fn attacked(event: &SimEvent) -> bool {
    matches!(event, SimEvent::Attack { .. })
}

#[tokio::test(flavor = "current_thread")]
async fn a_bot_in_town_comes_to_the_help_of_a_friend() {
    let events = ana_in_trouble("rel-friend", Some(What::Helped), 0, 40).await;
    assert_eq!(count(&events, killed_by_the_bot), 1, "{events:#?}");
    // It never lays a hand on a player.
    assert!(events.iter().all(|e| !matches!(e, SimEvent::Attack { target, .. } if target != "Rat")));
}

#[tokio::test(flavor = "current_thread")]
async fn a_friend_is_given_a_potion_as_well() {
    let events = ana_in_trouble("rel-potion", Some(What::Healed), 6, 40).await;
    let healed = |e: &SimEvent| matches!(e, SimEvent::Healed { who, whom } if who == "Bot 1" && whom == "Ana");
    assert!(count(&events, healed) >= 1, "{events:#?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_bot_in_town_leaves_strangers_and_rivals_to_themselves() {
    let nobody = ana_in_trouble("rel-stranger", None, 6, 12);
    let rival = ana_in_trouble("rel-rival", Some(What::Attacked), 6, 12);
    let (nobody, rival) = tokio::join!(nobody, rival);
    for events in [nobody, rival] {
        assert_eq!(count(&events, attacked), 0, "{events:#?}");
        assert_eq!(count(&events, |e| matches!(e, SimEvent::Healed { .. })), 0, "{events:#?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_bot_shares_its_food_with_a_friend_when_no_player_looks_on() {
    let accounts = [account(1, 1005, 1005), account(2, 1007, 1005)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        bags: vec![("Bot 1".into(), vec![Item { id: CHEESE, subtype: Some(20) }])],
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new("rel-gift", &sim, &accounts, "");
    use_shipped_relations(&install);
    remembers(&install, "Bot 1", "Bot 2", What::Helped, 3);
    let ana = sim.add_puppet("Ana", Position::new(1003, 1007, FLOOR));
    let secs = Duration::from_secs;
    let threw = |e: &SimEvent| matches!(e, SimEvent::Threw { .. });
    let took = |e: &SimEvent| matches!(e, SimEvent::PickedUp { .. });
    let result = with_manager(&install, async {
        sim.wait_for("both bots", secs(20), |e| count(e, |e| matches!(e, SimEvent::Login(_))) == 2).await;
        tokio::time::sleep(secs(20)).await;
        assert_eq!(count(&sim.events(), threw), 0, "not under the eyes of a real player");
        sim.remove_puppet(ana);
        sim.wait_for("a present", secs(30), |e| count(e, threw) == 1).await;
        sim.wait_for("somebody to take it", secs(20), |e| count(e, took) == 1).await;
        // One present is enough for today, and nothing has come of nothing.
        tokio::time::sleep(secs(12)).await;
    });
    result.await.unwrap();
    let events = sim.events();
    assert_eq!((count(&events, threw), count(&events, took)), (1, 1), "{events:#?}");
    let given = SimEvent::Threw { who: "Bot 1".into(), item: CHEESE, count: 5, at: Position::new(1007, 1005, FLOOR) };
    assert!(events.contains(&given), "{events:#?}");
    assert!(events.contains(&SimEvent::PickedUp { who: "Bot 2".into(), item: CHEESE, count: 5 }), "{events:#?}");
    // Both will know it tomorrow.
    let config = install.config();
    let file = config.paths.runtime.join("memory.sqlite");
    let story = |bot| ot_bot::story::tell(&file, &config.world(), Some(bot), &RelationDefs::default()).unwrap();
    assert!(story("Bot 1").contains("likes Bot 2, a friend, who helped it 3 times"), "{}", story("Bot 1"));
    assert!(story("Bot 2").contains("likes Bot 1, who helped it once"), "{}", story("Bot 2"));
    assert!(story("Bot 2").contains("got 5 cheese from Bot 1"), "{}", story("Bot 2"));
}

#[tokio::test(flavor = "current_thread")]
async fn a_stranger_who_is_hurt_hungry_and_penniless_gets_food() {
    let accounts = [account(1, 1005, 1005), account(2, 1007, 1005)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        bags: vec![("Bot 1".into(), vec![Item { id: CHEESE, subtype: Some(20) }])],
        mana: 0,
        potions: 0,
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new("rel-need", &sim, &accounts, "");
    use_shipped_relations(&install);
    let secs = Duration::from_secs;
    let threw = |e: &SimEvent| matches!(e, SimEvent::Threw { .. });
    let result = with_manager(&install, async {
        sim.wait_for("both bots", secs(20), |e| count(e, |e| matches!(e, SimEvent::Login(_))) == 2).await;
        tokio::time::sleep(secs(20)).await;
        assert_eq!(count(&sim.events(), threw), 0, "they mean nothing to each other");
        sim.set_health("Bot 2", HURT);
        sim.wait_for("some food", secs(40), |e| {
            count(e, |e| matches!(e, SimEvent::PickedUp { who, item: CHEESE, .. } if who == "Bot 2")) == 1
        })
        .await;
        tokio::time::sleep(secs(15)).await;
        assert!(sim.health_of("Bot 2").unwrap() > HURT, "it eats, and mends: {:#?}", sim.events());
    });
    result.await.unwrap();
}

/// Out to the rats at once, for some minutes, and home.
const GOES_HUNTING: &str = r#"
[need.hunt]
rise_per_minute = 60

[goal.hunt]
plan = "go_hunting"
min_seconds = 300
cooldown_seconds = 600
satisfies = { hunt = 1.0 }
score = [{ input = "need.hunt" }, { input = "can_hunt" }]

[plan.go_hunting]
steps = [
  { walk_to = "hunting_ground" },
  { hunt = [3, 3] },
  { walk_to = "random_spot", radius = 3 },
  { wait = [60, 60] },
]
"#;

#[tokio::test(flavor = "current_thread")]
async fn a_bot_beside_an_enemy_hunts_in_peace_or_leaves_and_says_why() {
    let accounts = [account(1, 1018, 1000)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        fight_turn: Duration::from_millis(400),
        wildlife: true,
        tame: true,
        armed: true,
        potions: 3,
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new("rel-beside", &sim, &accounts, "");
    // It rests only as long as it does not feel like hunting at all.
    let rests_little = STANDS_ABOUT.replace("plan = \"rest\"", "plan = \"rest\"\nweight = 0.1");
    let and_home = GOES_HUNTING.replace("\"random_spot\", radius = 3", "\"temple\"");
    // One that would settle its scores, had it to do with a bot.
    let hothead = "[temperament.hothead]\nchance = 1.0\nquarrels = 1.0\n";
    install.use_behavior(&format!("{rests_little}\n{and_home}\n{hothead}"));
    remembers_from(ot_bot::wardrobe::today(), &install, "Bot 1", "Bruno", What::Killed, 3);
    // Bruno was there first, in the middle of the only ground there is, and right beside
    // none of the rats: those would be his.
    let there = Position::new(1053, 1000, FLOOR);
    assert!(ot_sim::RATS.iter().all(|rat| rat.distance(there) > 1));
    sim.add_puppet("Bruno", there);
    let world = install.config();
    let story = || {
        let file = world.paths.runtime.join("memory.sqlite");
        ot_bot::story::tell(&file, &world.world(), Some("Bot 1"), &RelationDefs::default()).unwrap()
    };
    let in_peace = || story().contains("leaves Bruno in peace");
    let makes_room = || story().contains("leaves the place to Bruno");
    let beside_them = || sim.position_of("Bot 1").is_some_and(|at| at.distance(there) <= 8);
    let killed = || count(&sim.events(), killed_by_the_bot);
    let result = with_manager(&install, async {
        // It takes a while to get there, and a moment to make up its mind.
        for _ in 0..90 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if in_peace() || makes_room() {
                break;
            }
        }
        assert!(in_peace() != makes_room(), "one or the other: {}", story());
        if makes_room() {
            for _ in 0..40 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if !beside_them() {
                    break;
                }
            }
            assert!(!beside_them(), "it says so and stays: {}", story());
        } else {
            // It may have killed all there were by now. Two more, and they are not his either.
            let before = killed();
            for at in [Position::new(1050, 1000, FLOOR), Position::new(1051, 1003, FLOOR)] {
                assert!(at.distance(there) > 1);
                sim.add_monster("Rat", at, 30, 0);
            }
            for _ in 0..40 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if killed() > before {
                    break;
                }
            }
            assert!(killed() > before && beside_them(), "it hunts on beside them: {}", story());
        }
    });
    result.await.unwrap();
    assert!(story().contains("is wary of Bruno, an enemy"), "{}", story());
    // To be an enemy is no order to attack, and a real player is not attacked at all.
    assert!(sim.events().iter().all(|e| !matches!(e, SimEvent::Attack { target, .. } if target == "Bruno")));
}
