//! Bots that hunt together, against the simulated server: one whole trip, from
//! asking each other in town to saying goodbye at home.

mod common;

use common::{account, count, shipped_behavior, with_manager, Install};
use ot_game::Item;
use ot_sim::{Sim, SimConfig, SimEvent};
use std::time::Duration;

const TOGETHER: &str = r#"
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
  { wait = [18, 20] },
  { gather = 1 },
  { walk_to = "hunting_ground" },
  { hunt = [0.7, 0.8] },
  { part = "at_the_depot" },
  { wait = [60, 60] },
]

[pack.loot]
take = ["gold coin"]
food = true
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
async fn two_bots_meet_hunt_share_and_part() {
    let accounts = [account(1, 1004, 1004), account(2, 1006, 1006)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        fight_turn: Duration::from_millis(400),
        wildlife: true,
        tame: true,
        armed: true,
        loot: vec![Item { id: ot_sim::COINS, subtype: Some(3) }],
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new("band", &sim, &accounts, "");
    // The shipped words; nobody says no.
    let words = std::fs::read_to_string(shipped_behavior().join("company.toml")).unwrap();
    let line = words.lines().find(|line| line.starts_with("sociable")).unwrap();
    install.use_behavior(&format!("{TOGETHER}\n{}", words.replace(line, "sociable = [1.0, 1.0]")));

    let secs = Duration::from_secs;
    let result = with_manager(&install, async {
        let joined = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::JoinedParty(_)));
        sim.wait_for("a party", secs(90), |e| joined(e) == 1).await;
        let set_out = sim.events().len();
        // Asked first, answered then, and in a party after that.
        let said: Vec<String> = sim
            .events()
            .iter()
            .filter_map(|e| if let SimEvent::Whispered { who, .. } = e { Some(who.clone()) } else { None })
            .collect();
        assert!(!said.is_empty(), "nobody asked");
        if let [asks, answers, ..] = &said[..] {
            assert_ne!(asks, answers);
        }
        let kills = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Killed { .. }));
        sim.wait_for("three dead rats", secs(120), |e| kills(e) >= ot_sim::RATS.len()).await;
        // Out there they are together.
        let (one, two) = (sim.position_of("Bot 1").unwrap(), sim.position_of("Bot 2").unwrap());
        assert!(one.distance(two) <= 8, "{one:?} and {two:?}");
        // Three bodies between two: neither goes without.
        for who in ["Bot 1", "Bot 2"] {
            let loot = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Looted { who: w, .. } if w == who));
            sim.wait_for("a share for each", secs(30), |e| loot(e) >= 1).await;
        }
        sim.wait_for("the end of the party", secs(90), |e| count(e, |e| matches!(e, SimEvent::LeftParty(_))) == 1)
            .await;
        let home = sim.position_of("Bot 1").unwrap();
        assert!(home.x < ot_sim::WILDS_WEST - 8, "they part at home, not out there: {home:?}");
        let goodbye = |e: &[SimEvent]| {
            count(&e[set_out..], |e| matches!(e, SimEvent::Said { who, .. } if who.starts_with("Bot")))
        };
        sim.wait_for("a goodbye", secs(10), |e| goodbye(e) >= 1).await;
    })
    .await;
    for event in sim.events().iter().filter(|e| !matches!(e, SimEvent::Step { .. } | SimEvent::Turn { .. })) {
        println!("{event:?}");
    }
    result.unwrap();
}
