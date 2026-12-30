//! Milestone 3 against the simulated server, as far as it goes: monsters that bite,
//! and a bot that bites back, heals itself, and runs when it has to.

mod common;

use common::{account, count, with_manager, Install};
use ot_bot::control::{self, Command};
use ot_bot::status::BotStatus;
use ot_game::{Item, Position};
use ot_sim::{Sim, SimConfig, SimEvent, FLOOR};
use std::time::Duration;

const STROLLER: &str = r#"
[need.restless]
rise_per_minute = 6
fall_per_minute = 6

[goal.wander]
plan = "stroll"
score = [{ input = "always" }]

[plan.stroll]
steps = [{ walk_to = "random_spot", radius = 3 }, { wait = [0.3, 0.8] }]

[reflex.fight_back]
calm_after_seconds = 4
"#;

#[tokio::test(flavor = "current_thread")]
async fn a_bitten_bot_fights_back_and_then_carries_on() {
    let accounts = [account(1, 1004, 1004)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        fight_turn: Duration::from_millis(300),
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new("m3-fight", &sim, &accounts, "");
    install.use_behavior(STROLLER);
    let runtime = install.config().paths.runtime.clone();
    let killed = |e: &[SimEvent]| e.iter().position(|e| matches!(e, SimEvent::Killed { .. }));
    let bot_steps = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Step { who, .. } if who == "Bot 1"));

    let result = with_manager(&install, async {
        sim.wait_for("some strolling", Duration::from_secs(20), |e| bot_steps(e) >= 3).await;
        // A rat turns up a few tiles away, sees the bot and goes for it.
        let near = sim.position_of("Bot 1").unwrap();
        let rat_at = [(3, 0), (-3, 0), (0, 3), (0, -3), (3, 3), (-3, -3)]
            .into_iter()
            .map(|(dx, dy)| Position::new((near.x as i32 + dx) as u16, (near.y as i32 + dy) as u16, FLOOR))
            .find(|p| !ot_sim::is_wall(*p) && !ot_sim::is_safe(*p) && Some(*p) != sim.position_of("Rashid"))
            .expect("room for a rat");
        sim.add_monster("Rat", rat_at, 40, 3);
        sim.wait_for("the first bite", Duration::from_secs(20), |e| {
            count(e, |e| matches!(e, SimEvent::Hurt { .. })) >= 1
        })
        .await;
        // The debug view says what has the bot's attention.
        let mut seen_fighting = false;
        for _ in 0..200 {
            let answer = control::send(&runtime, Command::Status).await.unwrap().expect("the manager answers");
            let bots: Vec<BotStatus> = serde_json::from_str(&answer).unwrap();
            seen_fighting |= bots[0].mind.activity == "fighting back: Rat";
            if seen_fighting || killed(&sim.events()).is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            seen_fighting,
            "the status shows the fight: {:#?}",
            sim.events().iter().rev().take(12).collect::<Vec<_>>()
        );
        sim.wait_for("the rat's end", Duration::from_secs(30), |e| killed(e).is_some()).await;
        // And life goes on.
        let steps_then = bot_steps(&sim.events());
        sim.wait_for("more strolling", Duration::from_secs(20), |e| bot_steps(e) >= steps_then + 3).await;
    })
    .await;
    result.unwrap();

    let events = sim.events();
    assert!(events.contains(&SimEvent::Killed { monster: "Rat".into(), by: "Bot 1".into() }), "{events:#?}");
    // One target asked for, once: the server does the rest.
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Attack { .. })), 1, "{events:#?}");
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Died(_))), 0);
    assert!(sim.online().is_empty(), "logged out: {:?}", sim.online());
}

/// A stroller with the given reflexes, a monster set on it, and the status asked
/// for now and then. `body` runs while the manager does.
async fn bot_with_reflexes(test: &str, reflexes: &str, config: SimConfig) -> (Sim, Install) {
    let sim = Sim::start(config).await;
    let install = Install::new(test, &sim, &[account(1, 1004, 1004)], "");
    let strolling = STROLLER.split("[reflex.fight_back]").next().unwrap();
    install.use_behavior(&format!("{strolling}{reflexes}"));
    (sim, install)
}

fn quick_fights(mana: u32, potions: u32) -> SimConfig {
    SimConfig {
        accounts: vec![account(1, 1004, 1004)],
        step_time: Duration::from_millis(160),
        fight_turn: Duration::from_millis(400),
        mana,
        potions,
        ..SimConfig::default()
    }
}

/// Somewhere free, outside the temple, three tiles from the bot.
fn beside_the_bot(sim: &Sim) -> Position {
    let near = sim.position_of("Bot 1").unwrap();
    [(3, 0), (-3, 0), (0, 3), (0, -3), (3, 3), (-3, -3)]
        .into_iter()
        .map(|(dx, dy)| Position::new((near.x as i32 + dx) as u16, (near.y as i32 + dy) as u16, FLOOR))
        .find(|p| !ot_sim::is_wall(*p) && !ot_sim::is_safe(*p) && Some(*p) != sim.position_of("Rashid"))
        .expect("room for a monster")
}

#[tokio::test(flavor = "current_thread")]
async fn an_attack_spell_names_the_monster_without_counting_as_healing() {
    let reflexes = "[reflex.fight_back]\n[reflex.strike]\nkeep_mana = 0.5\nrunes = []";
    let (sim, install) = bot_with_reflexes("m3-strike", reflexes, quick_fights(90, 0)).await;
    let spell = r#"local spell = Spell("instant")
spell:words("exori vis")
spell:group("attack")
spell:needTarget(true)
spell:mana(20)
spell:register()
"#;
    std::fs::write(install.dir.join("data/scripts/spells/strike.lua"), spell).unwrap();
    let config = install.config();
    let runtime = &config.paths.runtime;
    std::fs::create_dir_all(runtime).unwrap();
    let log = runtime.join("otbot.log");
    ot_bot::log::open(&log).unwrap();
    with_manager(&install, async {
        sim.wait_for("the bot", Duration::from_secs(20), |events| {
            events.iter().any(|e| matches!(e, SimEvent::Step { .. }))
        })
        .await;
        sim.add_monster("Dragon", beside_the_bot(&sim), 200, 3);
        // The sim only recognises its healing spell, so these words arrive as speech.
        sim.wait_for("the attack spell", Duration::from_secs(20), |events| {
            events.iter().any(|e| matches!(e, SimEvent::Said { text, .. } if text == "exori vis"))
        })
        .await;
        let answer = control::send(runtime, Command::Status).await.unwrap().unwrap();
        let bots: Vec<BotStatus> = serde_json::from_str(&answer).unwrap();
        assert_eq!((bots[0].remedies, bots[0].lines_said), (0, 0));
    })
    .await
    .unwrap();
    let lines = std::fs::read_to_string(log).unwrap();
    assert!(lines.lines().any(|line| line.ends_with("Bot 1: strikes: exori vis at Dragon")), "{lines}");
    assert!(!ot_bot::report::tell(&config, None).unwrap().contains("exori vis"));
}

#[tokio::test(flavor = "current_thread")]
async fn a_hurt_bot_heals_itself_with_a_spell_and_then_with_potions() {
    let reflexes = r#"
[reflex.fight_back]
calm_after_seconds = 4

[reflex.heal]
below = 0.8
potions = [{ name = "health potion", level = 0, vocations = [] }]
"#;
    // Mana for one spell; after that, potions.
    let (sim, install) = bot_with_reflexes("m3-heal", reflexes, quick_fights(50, 5)).await;
    // A wolf that lasts: how hard it bites is left to chance, and a fight that
    // ends early would end before the first potion.
    let drank = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Drank(_))) > 0;
    let result = with_manager(&install, async {
        sim.wait_for("the bot", Duration::from_secs(20), |e| count(e, |e| matches!(e, SimEvent::Step { .. })) >= 1)
            .await;
        sim.add_monster("Wolf", beside_the_bot(&sim), 400, 22);
        sim.wait_for("the first potion", Duration::from_secs(40), drank).await;
    })
    .await;
    result.unwrap();

    let events = sim.events();
    let casts =
        count(&events, |e| matches!(e, SimEvent::Cast { who, words } if who == "Bot 1" && words == "exura ico"));
    let drunk = count(&events, |e| matches!(e, SimEvent::Drank(who) if who == "Bot 1"));
    let hurt: u32 = events.iter().map(|e| if let SimEvent::Hurt { damage, .. } = e { *damage } else { 0 }).sum();
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Died(_))), 0, "{events:#?}");
    assert_eq!(casts, 1, "one spell is all the mana it had (it lost {hurt} health): {events:#?}");
    assert!(drunk >= 1, "then potions (it lost {hurt} health): {events:#?}");
    // A spell's words are not talk, and healing is not done in a frenzy.
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Said { .. })), 0);
    assert!(casts + drunk <= 1 + hurt as usize / 25, "{casts} casts and {drunk} potions for {hurt} lost health");
}

#[tokio::test(flavor = "current_thread")]
async fn a_badly_hurt_bot_runs_for_the_temple_and_lives() {
    let reflexes = r#"
[reflex.fight_back]
calm_after_seconds = 4

[reflex.flee]
below = 0.5
"#;
    let (sim, install) = bot_with_reflexes("m3-flee", reflexes, quick_fights(0, 0)).await;
    let runtime = install.config().paths.runtime.clone();
    let result = with_manager(&install, async {
        sim.wait_for("the bot", Duration::from_secs(20), |e| count(e, |e| matches!(e, SimEvent::Step { .. })) >= 1)
            .await;
        // Far too strong to kill: the only way out is the temple, where it cannot follow.
        sim.add_monster("Bear", beside_the_bot(&sim), 100_000, 18);
        let (mut fought, mut fled, mut safe) = (false, false, false);
        for _ in 0..600 {
            let answer = control::send(&runtime, Command::Status).await.unwrap().expect("the manager answers");
            let bots: Vec<BotStatus> = serde_json::from_str(&answer).unwrap();
            fought |= bots[0].mind.activity == "fighting back: Bear";
            fled |= bots[0].mind.activity.starts_with("fleeing to the");
            safe = fled && sim.position_of("Bot 1").is_some_and(ot_sim::is_safe);
            if safe || sim.position_of("Bot 1").is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(fought, "it stood its ground at first");
        assert!(fled, "then it ran");
        assert!(safe, "and reached the temple: {:?}", sim.position_of("Bot 1"));
    })
    .await;
    result.unwrap();

    let events = sim.events();
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Died(_))), 0, "{events:#?}");
    let health = events.iter().map(|e| if let SimEvent::Hurt { damage, .. } = e { *damage } else { 0 }).sum::<u32>();
    assert!(health >= 185 / 2, "it ran when it was down to half, not before: lost {health}");
    assert!(sim.online().is_empty(), "logged out: {:?}", sim.online());
}

const HUNTER: &str = r#"
[need.restless]
rise_per_minute = 6
fall_per_minute = 6

[need.hunt]
rise_per_minute = 60

[goal.wander]
plan = "stroll"
weight = 0.2
score = [{ input = "always" }]

[goal.hunt]
plan = "go_hunting"
min_seconds = 300
cooldown_seconds = 600
satisfies = { hunt = 1.0 }
score = [{ input = "need.hunt" }, { input = "can_hunt" }]

[plan.stroll]
steps = [{ walk_to = "random_spot", radius = 3 }, { wait = [0.3, 0.8] }]

[plan.go_hunting]
steps = [
  { walk_to = "hunting_ground" },
  { hunt = [0.4, 0.5] },
  { walk_to = "temple" },
  { shop = ["sell", "food"] },
  { wait = [30, 30] },
]

[pack.loot]
take = ["gold coin"]
food = 12
worth = 1

[pack.eat]
every_seconds = [5, 8]

[pack.supplies]
food = 6
spend = 1.0

[reflex.fight_back]
calm_after_seconds = 4
"#;

#[tokio::test(flavor = "current_thread")]
async fn a_bot_goes_out_to_hunt_and_comes_home() {
    // The rats mind their own business: every fight is one the bot went looking for.
    // Each carries three coins, a piece of cheese and its pelt.
    let loot = vec![
        Item { id: ot_sim::COINS, subtype: Some(3) },
        Item { id: ot_sim::CHEESE, subtype: Some(1) },
        Item::new(ot_sim::PELT),
    ];
    // Full of mana, so that only a wound makes it hungry.
    let config = SimConfig { wildlife: true, tame: true, loot, ..quick_fights(90, 0) };
    let sim = Sim::start(config).await;
    let install = Install::new("m3-hunt", &sim, &[account(1, 1004, 1004)], "");
    install.use_behavior(HUNTER);
    let runtime = install.config().paths.runtime.clone();
    let kills = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Killed { by, .. } if by == "Bot 1"));

    let result = with_manager(&install, async {
        sim.wait_for("three dead rats", Duration::from_secs(150), |e| kills(e) >= ot_sim::RATS.len()).await;
        let out_there = sim.position_of("Bot 1").expect("the bot is in the game");
        assert!(out_there.x >= ot_sim::WILDS_WEST - 6, "it hunts on the field, not at the gate: {out_there:?}");
        // Nothing is left; after a look around it goes home. On the road a rat
        // that does bite comes at it: it sees that one off and goes on home. It
        // does not take the bite for a reason to go hunting all over again.
        let on_the_road = |p: Position| p.x > ot_sim::GATE.x + 4 && p.x < ot_sim::WILDS_WEST - 8;
        let (mut home, mut met, mut furthest_out) = (false, false, None);
        for _ in 0..1200 {
            let at = sim.position_of("Bot 1").expect("the bot is in the game");
            if !met && on_the_road(at) {
                // Unhurt so far, it has had no reason to eat.
                assert_eq!(count(&sim.events(), |e| matches!(e, SimEvent::Ate(_))), 0);
                sim.add_monster("Rat", Position::new(at.x - 2, at.y, at.z), 40, 6);
                met = true;
            }
            if met && kills(&sim.events()) > ot_sim::RATS.len() {
                let turned_back = furthest_out.get_or_insert(at.x + 3);
                assert!(at.x <= *turned_back, "it went back out after the fight on the road: {at:?}");
            }
            home = ot_sim::is_safe(at);
            if home {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(met, "it came home by the road");
        assert_eq!(kills(&sim.events()), ot_sim::RATS.len() + 1, "the rat on the road");
        // Bitten on the road, it eats some of the cheese it found.
        sim.wait_for("a meal", Duration::from_secs(30), |e| count(e, |e| matches!(e, SimEvent::Ate(_))) > 0).await;
        // From the temple it goes to the shopkeeper, sells the pelts and buys cheese
        // with the money, in one visit, and closes the window behind it. The rat on the road
        // had a pelt too.
        let sold = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Sold { item: ot_sim::PELT, count: 4, .. }));
        let bought = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Bought { item: ot_sim::CHEESE, .. }));
        let closed = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::ShopClosed(who) if who == "Bot 1"));
        sim.wait_for("the pelts sold", Duration::from_secs(60), |e| sold(e) == 1).await;
        sim.wait_for("cheese bought", Duration::from_secs(20), |e| bought(e) == 1).await;
        sim.wait_for("the shop closed", Duration::from_secs(20), |e| closed(e) == 1).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        let answer = control::send(&runtime, Command::Status).await.unwrap().expect("the manager answers");
        let bots: Vec<BotStatus> = serde_json::from_str(&answer).unwrap();
        assert!(home, "back at the temple: {:?} {:?}", sim.position_of("Bot 1"), bots[0].mind);
        assert_eq!(bots[0].mind.goal.as_deref(), Some("hunt"), "{:?}", bots[0].mind);
    })
    .await;
    result.unwrap();

    let events = sim.events();
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Died(_))), 0, "{events:#?}");
    // It took the coins, the cheese and the pelt, each stack once, out of the three bodies
    // of its hunt and out of the one it met on the road.
    let mut bodies: std::collections::HashMap<Position, Vec<(u16, u32)>> = Default::default();
    for event in &events {
        if let SimEvent::Looted { at, item, count, .. } = event {
            bodies.entry(*at).or_default().push((*item, *count));
        }
    }
    let all = [(ot_sim::COINS, 3), (ot_sim::CHEESE, 1), (ot_sim::PELT, 1)];
    let emptied = |took: &Vec<(u16, u32)>| took.len() == all.len() && all.iter().all(|one| took.contains(one));
    assert!(bodies.len() == 4 && bodies.values().all(emptied), "{bodies:?}");
    assert!(ot_sim::RATS.iter().all(|rat| bodies.contains_key(rat)), "{bodies:?}");
    // One greeting for the whole visit, and nothing sold or bought twice.
    let greetings = count(&events, |e| matches!(e, SimEvent::Said { who, text } if who == "Bot 1" && text == "hi"));
    assert_eq!(greetings, 1, "{events:#?}");
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Sold { .. } | SimEvent::Bought { .. })), 2, "{events:#?}");
    // The sale came first and paid for the cheese: the nine coins from the rats
    // buy one piece, the twenty-one after the sale as many as it was short of.
    let place = |wanted: fn(&SimEvent) -> bool| events.iter().position(wanted).expect("it happened");
    let sale = place(|e| matches!(e, SimEvent::Sold { .. }));
    let purchase = place(|e| matches!(e, SimEvent::Bought { .. }));
    let closing = place(|e| matches!(e, SimEvent::ShopClosed(_)));
    assert!(sale < purchase && purchase < closing, "{events:#?}");
    // Four pieces came from the rats. How many it has eaten goes by how often it was bitten.
    let SimEvent::Bought { count: pieces, .. } = &events[purchase] else { unreachable!() };
    let eaten = count(&events[..purchase], |e| matches!(e, SimEvent::Ate(_))) as u32;
    assert_eq!(4 + pieces - eaten, 6, "{pieces} bought, {eaten} eaten: {events:#?}");
    assert_eq!(count(&events, |e| matches!(e, SimEvent::ShopClosed(_))), 1, "{events:#?}");
    // One request per rat: the server does the rest.
    let asked = count(&events, |e| matches!(e, SimEvent::Attack { .. }));
    assert_eq!(asked, ot_sim::RATS.len() + 1, "{events:#?}");
    assert!(sim.online().is_empty(), "logged out: {:?}", sim.online());
}

/// A shop window that shuts in the middle of a visit: the bot asks again, like
/// anybody would, and gets what it came for.
#[tokio::test(flavor = "current_thread")]
async fn a_bot_asks_again_when_the_shop_window_shuts_on_it() {
    let config =
        SimConfig { accounts: vec![account(1, 1013, 1006)], coins: 60, windows_that_shut: 1, ..quick_fights(0, 0) };
    let sim = Sim::start(config).await;
    let install = Install::new("m3-window", &sim, &[account(1, 1013, 1006)], "");
    let to_the_shop = r#"steps = [{ shop = ["food"] }, { wait = [30, 30] }]"#;
    install.use_behavior(
        &HUNTER
            .replace(
                "score = [{ input = \"need.hunt\" }, { input = \"can_hunt\" }]",
                "score = [{ input = \"always\" }]",
            )
            .replace(
                &HUNTER[HUNTER.find("[plan.go_hunting]").unwrap()..HUNTER.find("[pack.loot]").unwrap()],
                &format!("[plan.go_hunting]\n{to_the_shop}\n\n"),
            ),
    );
    let bought = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Bought { item: ot_sim::CHEESE, .. }));
    let closed = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::ShopClosed(_)));
    with_manager(&install, async {
        sim.wait_for("cheese bought", Duration::from_secs(60), |e| bought(e) == 1).await;
        sim.wait_for("the shop closed", Duration::from_secs(20), |e| closed(e) == 2).await;
    })
    .await
    .unwrap();
    let greetings = count(&sim.events(), |e| matches!(e, SimEvent::Said { text, .. } if text == "hi"));
    assert_eq!(greetings, 2, "{:#?}", sim.events());
}

/// A real player has come: the bot hunts on, as another player would.
#[tokio::test(flavor = "current_thread")]
async fn a_bot_hunts_on_beside_a_real_player() {
    let accounts = [account(1, 1005, 1005)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        fight_turn: Duration::from_millis(400),
        armed: true,
        wildlife: true,
        tame: true,
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new("hunts-on", &sim, &accounts, "");
    install.use_behavior(&HUNTER.replace("{ hunt = [0.4, 0.5] }", "{ hunt = [5, 5] }"));
    // They mind their own business, so that every fight is one the bot went for.
    let field = ot_sim::RATS[0];
    for (dx, dy) in [(4, 4), (4, 2), (4, 0), (4, -2), (4, -4), (3, 3), (3, 1), (3, -1), (3, -3)] {
        let at = Position::new(field.x - dx, (i32::from(field.y) + dy) as u16, field.z);
        sim.add_monster("Rat", at, 100, 0);
    }

    with_manager(&install, async {
        let at = || sim.position_of("Bot 1").expect("it is alive and in the game").x;
        let kills = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Killed { .. }));
        let attacks = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Attack { .. }));
        let killed = || kills(&sim.events());
        sim.wait_for("the second fight", Duration::from_secs(120), |e| kills(e) >= 1 && attacks(e) >= 2).await;
        // In the middle of the rats, while the bot is at one: that one stays its own.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let (before, begun) = (killed(), attacks(&sim.events()));
        sim.add_puppet("Visitor", Position::new(field.x - 2, field.y, field.z));
        sim.wait_for("the end of that fight", Duration::from_secs(15), |e| kills(e) > before).await;
        assert_eq!(attacks(&sim.events()), begun, "it did not let go of its rat");
        for _ in 0..300 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(at() >= ot_sim::WILDS_WEST - 1, "it stays: at {}", at());
        }
        assert!(killed() >= before + 2, "and hunts on: {before} and then {}", killed());
    })
    .await
    .unwrap();
}

/// Asked to go, with plenty left to fight, a bot answers, goes and stays away.
#[tokio::test(flavor = "current_thread")]
async fn a_bot_leaves_its_hunting_place_when_a_real_player_asks() {
    let accounts = [account(1, 1005, 1005)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        fight_turn: Duration::from_millis(400),
        armed: true,
        wildlife: true,
        tame: true,
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new("asked-away", &sim, &accounts, "");
    let hunter = HUNTER.replace("{ hunt = [0.4, 0.5] }", "{ hunt = [5, 5] }");
    let words = std::fs::read_to_string(common::shipped_behavior().join("company.toml")).unwrap();
    install.use_behavior(&format!("{hunter}\n{words}"));
    let field = ot_sim::RATS[0];
    for (dx, dy) in [(4, 4), (4, 2), (4, 0), (4, -2), (4, -4), (3, 3), (3, 1), (3, -1), (3, -3)] {
        let at = Position::new(field.x - dx, (i32::from(field.y) + dy) as u16, field.z);
        sim.add_monster("Rat", at, 200, 0);
    }

    with_manager(&install, async {
        let at = || sim.position_of("Bot 1").expect("it is alive and in the game").x;
        let kills = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Killed { .. }));
        let lines = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Said { who, .. } if who == "Bot 1"));
        sim.wait_for("the hunt", Duration::from_secs(120), |e| kills(e) >= 1).await;
        let ana = sim.add_puppet("Ana", Position::new(field.x - 10, field.y, field.z));
        // This asks nobody to leave.
        sim.puppet_say(ana, "please go left");
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(at() >= ot_sim::WILDS_WEST - 1, "it stays: at {}", at());
        }
        let said = lines(&sim.events());
        sim.puppet_say(ana, "Hey, this is my spot, can you leave please?");
        // Up to seven seconds to think, then time to type.
        sim.wait_for("an answer", Duration::from_secs(19), |e| lines(e) > said).await;
        let mut gone = false;
        for _ in 0..300 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            gone |= at() < field.x - 20;
            assert!(!gone || at() < field.x - 12, "it came back: at {}", at());
        }
        assert_eq!(lines(&sim.events()), said + 1, "it says so once");
        assert!(gone && kills(&sim.events()) < 9, "at {} after {} kills", at(), kills(&sim.events()));
    })
    .await
    .unwrap();
}
