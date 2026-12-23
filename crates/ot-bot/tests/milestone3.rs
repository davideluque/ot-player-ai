//! Milestone 3 against the simulated server, as far as it goes: monsters that bite,
//! and a bot that bites back.

mod common;

use common::{account, count, with_manager, Install};
use ot_bot::control::{self, Command};
use ot_bot::status::BotStatus;
use ot_protocol::Position;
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
