//! Milestone 2 against the simulated server: five bots live in a small town. They
//! walk to the depot, the shop and the temple by routes longer than their screen,
//! each to a spot of its own, greet a visitor without a chorus, and do not loiter
//! in the only gap of the wall.
//!
//! The behavior file here is the shipped one in miniature, with seconds where the
//! real one has minutes.

mod common;

use common::{account, count, said_by_the_bot, sim_in_a_hurry, with_manager, Install};
use ot_bot::control::{self, Command};
use ot_bot::status::BotStatus;
use ot_protocol::Position;
use ot_sim::{SimEvent, FLOOR, GAP, LOCKERS, NPC_AT};
use std::collections::HashMap;
use std::time::Duration;

const FAST_TOWN: &str = r#"
[need.restless]
rise_per_minute = 6
fall_per_minute = 6

[need.errands]
rise_per_minute = 8

[goal.wander]
plan = "stroll"
weight = 0.5
score = [{ input = "need.restless" }]

[goal.depot]
plan = "visit_depot"
min_seconds = 15
cooldown_seconds = 6
satisfies = { errands = 0.5 }
score = [{ input = "need.errands" }]

[goal.shop]
plan = "visit_shop"
min_seconds = 15
cooldown_seconds = 6
satisfies = { errands = 0.5 }
score = [{ input = "need.errands" }]

[goal.temple]
plan = "visit_temple"
min_seconds = 15
cooldown_seconds = 8
weight = 0.6
score = [{ input = "always" }]

[plan.stroll]
steps = [{ walk_to = "random_spot", radius = 5 }, { wait = [0.5, 1.5] }]

[plan.visit_depot]
steps = [{ walk_to = "depot" }, { wait = [2, 4] }]

[plan.visit_shop]
steps = [{ walk_to = "shop" }, { wait = [1, 3] }]

[plan.visit_temple]
steps = [{ walk_to = "temple" }, { wait = [1, 3] }, { turn = "random" }]

[reaction.greet]
on = "player_near"
within = 4
chance = 1
chance_for_bots = 0
cooldown_seconds = 30
again_after_minutes = 60
delay = [0.5, 1.5]
say = ["hi", "hey {name}"]
"#;

#[tokio::test(flavor = "current_thread")]
async fn five_bots_live_in_town() {
    let accounts: Vec<_> = (1..=5).map(|n| account(n, 992 + 2 * n as u16, 1005)).collect();
    let sim = sim_in_a_hurry(&accounts).await;
    let install = Install::new("m2-town", &sim, &accounts, "");
    install.use_behavior(FAST_TOWN);
    let runtime = install.config().paths.runtime.clone();
    // A player who stands near the depot the whole time.
    let visitor_at = Position::new(1014, 994, FLOOR);
    sim.add_puppet("Visitor", visitor_at);

    let depot_spots: Vec<Position> = LOCKERS.iter().map(|l| Position::new(l.x, l.y + 1, FLOOR)).collect();
    let stepped_to = |e: &[SimEvent], wanted: &dyn Fn(Position) -> bool| {
        count(e, |e| matches!(e, SimEvent::Step { who, to } if who.starts_with("Bot") && wanted(*to)))
    };

    let result = with_manager(&install, async {
        // How long each bot has been standing in the gap of the wall, sampled.
        let mut in_gap: HashMap<String, u32> = HashMap::new();
        let mut worst_in_gap = 0;
        let mut seen = (false, false, false);
        for _ in 0..360 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            for n in 1..=5 {
                let name = format!("Bot {n}");
                let samples = in_gap.entry(name.clone()).or_default();
                *samples = if sim.position_of(&name) == Some(GAP) { *samples + 1 } else { 0 };
                worst_in_gap = worst_in_gap.max(*samples);
            }
            let events = sim.events();
            seen = (
                stepped_to(&events, &|to| depot_spots.contains(&to)) > 0,
                stepped_to(&events, &|to| to.distance(NPC_AT) <= 3) > 0,
                stepped_to(&events, &|to| ot_sim::is_safe(to)) > 0,
            );
            let greeted = count(&events, said_by_the_bot) > 0;
            let walked = stepped_to(&events, &|_| true) > 100;
            if seen == (true, true, true) && greeted && walked {
                break;
            }
        }
        assert_eq!(seen, (true, true, true), "bots reached the depot, the shop and the temple");
        // Waiting a few seconds for someone to get out of the way is not loitering;
        // staying longer than manners allow is.
        assert!(worst_in_gap <= 36, "nobody stands in the gap: {worst_in_gap} samples in a row");

        let answer = control::send(&runtime, Command::Status).await.unwrap().expect("the manager answers");
        let bots: Vec<BotStatus> = serde_json::from_str(&answer).unwrap();
        assert_eq!(bots.len(), 5);
        for bot in &bots {
            assert_eq!((bot.state.as_str(), bot.unread_frames, bot.desyncs), ("online", 0, 0), "{}", bot.name);
        }
    })
    .await;
    result.unwrap();

    let events = sim.events();
    assert_eq!(sim.online(), vec!["Visitor".to_string()], "every bot logged out");
    // Each bot greets the visitor at most once.
    let mut lines: HashMap<&str, usize> = HashMap::new();
    for event in &events {
        if let SimEvent::Said { who, text } = event {
            if who.starts_with("Bot") {
                assert!(text == "hi" || text == "hey Visitor", "{text}");
                *lines.entry(who.as_str()).or_default() += 1;
            }
        }
    }
    assert!(!lines.is_empty() && lines.values().all(|n| *n == 1), "{lines:?}");
    // Walking with knowledge of the map: few steps are refused.
    let steps = count(&events, |e| matches!(e, SimEvent::Step { who, .. } if who.starts_with("Bot")));
    let refused = count(&events, |e| matches!(e, SimEvent::StepRefused { .. }));
    assert!(steps > 100 && refused * 10 <= steps, "{steps} steps, {refused} refused");
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Teleported(_))), 0, "nobody walked into the teleport");
}
