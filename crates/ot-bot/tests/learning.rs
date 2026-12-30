//! Milestone 8 against the simulated server: a bot is recorded while it goes out
//! to hunt and comes home, and `otbot learn` makes habits and a route of it.

mod common;

use common::{account, count, with_manager, Install};
use ot_bot::knowledge::Knowledge;
use ot_bot::learning::read::{Learner, Recording};
use ot_bot::learning::{Did, Saw, What};
use ot_bot::profile::Profile;
use ot_data::Source;
use ot_game::{CreatureKind, Direction, Item, Position};
use ot_sim::{Sim, SimConfig, SimEvent, FLOOR};
use std::path::PathBuf;
use std::time::Duration;

/// A long stand, a hunt, the way home, and another long stand.
const COMMUTER: &str = r#"
[need.hunt]
rise_per_minute = 60

[goal.hunt]
plan = "go_hunting"
min_seconds = 300
cooldown_seconds = 600
satisfies = { hunt = 1.0 }
score = [{ input = "always" }]

[plan.go_hunting]
steps = [
  { wait = [11, 11.5] },
  { walk_to = "hunting_ground" },
  { hunt = [0.5, 0.5] },
  { walk_to = "temple" },
  { wait = [60, 60] },
]

[pack.loot]
take = ["gold coin"]

[reflex.fight_back]
calm_after_seconds = 4

[reflex.heal]
below = 0.95
potions = [{ name = "health potion", level = 0, vocations = [] }]
"#;

fn recordings(install: &Install) -> Vec<PathBuf> {
    let folder = std::fs::read_dir(install.config().paths.runtime.join("recordings"));
    folder.map(|all| all.map(|entry| entry.unwrap().path()).collect()).unwrap_or_default()
}

/// The recording without its clock: some time in milliseconds has the same digits as
/// the server's port now and then.
fn without_times(text: &str) -> String {
    let line = |line: &str| {
        let mut line: serde_json::Value = serde_json::from_str(line).unwrap();
        let fields = line.as_object_mut().unwrap();
        fields.retain(|name, _| !["t", "began", "session"].contains(&name.as_str()));
        line.to_string() + "\n"
    };
    text.lines().map(line).collect()
}

#[tokio::test(flavor = "current_thread")]
async fn a_recorded_hunt_turns_into_habits_and_a_route_home() {
    let accounts = [account(1, 1005, 1005)];
    let config = SimConfig {
        accounts: accounts.to_vec(),
        step_time: Duration::from_millis(160),
        fight_turn: Duration::from_millis(400),
        mana: 90,
        potions: 3,
        wildlife: true,
        tame: true,
        loot: vec![Item { id: ot_sim::COINS, subtype: Some(3) }],
        ..SimConfig::default()
    };
    let sim = Sim::start(config).await;
    let install = Install::new("learning", &sim, &accounts, "[learning]\nrecord = true");
    install.use_behavior(COMMUTER);
    let visitor = sim.add_puppet("Visitor", Position::new(1007, 1005, FLOOR));
    // Among the tame rats of the field a big one, no less tame: bites are a matter of
    // luck, and with bad luck the bot would go home hurt.
    let big = Position::new(ot_sim::RATS[0].x, ot_sim::RATS[0].y + 2, FLOOR);
    sim.add_monster("Rat", big, 60, 0);
    let bodies = ot_sim::RATS.len() + 1;
    let looted = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Looted { .. }));

    with_manager(&install, async {
        sim.wait_for("the bot", Duration::from_secs(20), |e| e.contains(&SimEvent::Login("Bot 1".into()))).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        sim.puppet_say(visitor, "meet me at the mill, Bot 1");
        sim.puppet_step(visitor, Direction::South);
        // A wound to heal, on the hunt.
        sim.wait_for("a body looted", Duration::from_secs(150), |e| looted(e) >= 1).await;
        sim.set_health("Bot 1", 165);
        sim.wait_for("four bodies looted", Duration::from_secs(150), |e| looted(e) >= bodies).await;
        let mut home_since = None;
        for _ in 0..1200 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let home = sim.position_of("Bot 1").is_some_and(ot_sim::is_safe);
            home_since = home.then(|| home_since.unwrap_or_else(std::time::Instant::now));
            // Standing in the temple for longer than makes it a place.
            if home_since.is_some_and(|since: std::time::Instant| since.elapsed() > Duration::from_secs(14)) {
                break;
            }
        }
        assert!(home_since.is_some(), "it came home");
    })
    .await
    .unwrap();

    let files = recordings(&install);
    assert_eq!(files.len(), 1, "{files:?}");
    let text = std::fs::read_to_string(&files[0]).unwrap();
    // Nothing that is somebody's own: accounts, passwords, names, words, addresses.
    for private in ["acc1", "secret1", "Bot 1", "Visitor", "meet me", "mill", "127.0.0.1", "password", "account"] {
        assert!(!text.to_lowercase().contains(&private.to_lowercase()), "\"{private}\" is in the recording");
    }
    let port = sim.port().to_string();
    assert!(!without_times(&text).contains(&port), "the port {port} is in the recording");
    // Nor the numbers one version has for things and creatures.
    assert!(!text.contains("item_id") && !text.contains(&visitor.to_string()));

    let recording = Recording::open(&files[0]).unwrap();
    assert_eq!(recording.passed_over, 0);
    let seen = |wanted: &dyn Fn(&What) -> bool| recording.lines.iter().filter(|line| wanted(&line.what)).count();
    assert_eq!(seen(&|what| matches!(what, What::Saw(Saw::Gap))), 0, "nothing was lost");
    let of_players = |what: &What| match what {
        What::Saw(Saw::Creature { kind: Some(CreatureKind::Player), id, name, .. }) => Some((*id, name.clone())),
        _ => None,
    };
    let (number, name) = recording.lines.iter().find_map(|line| of_players(&line.what)).expect("the visitor was seen");
    assert_eq!(name, None, "a player has a number and no name");
    assert_eq!(seen(&|what| *what == What::Saw(Saw::Spoke { id: Some(number) })), 1);
    let coins = |what: &What| matches!(what, What::Did(Did::Take { item, count: 3, .. }) if item == "gold coin");
    assert_eq!(seen(&coins), bodies);
    // Every step the server carried out is there, one for one.
    let steps = count(&sim.events(), |e| matches!(e, SimEvent::Step { who, .. } if who == "Bot 1"));
    assert_eq!(seen(&|what| matches!(what, What::Saw(Saw::Step { .. }))), steps);

    let mut learner = Learner::default();
    learner.take(&recording);
    let learned = learner.learned();
    let habits = &learned.habits;
    assert_eq!(habits.kills, bodies);
    let loot = habits.seconds_from_kill_to_loot.expect("it looted");
    assert!((1..=bodies).contains(&loot.seen) && loot.high < 30.0, "{loot:?}");
    let heals = habits.heals_at_health.expect("it healed itself");
    assert!(heals.low > 0.0 && heals.high <= 0.95, "{heals:?}");
    let stands = habits.stands_for_seconds.expect("it stood about");
    assert!(stands.seen >= 2 && stands.low >= 10.0, "{stands:?}");
    assert!(habits.pause_seconds.is_some() && habits.session_minutes.is_some_and(|s| s.seen == 1));

    // The way out to the hunt and home again, which a bot can walk leg by leg. In one,
    // or in several when it stood about on the empty field for a while.
    let routes = &learned.routes;
    let (out, home) = (routes.first().expect("a route"), routes.last().expect("a route"));
    let (first, last) = (out.points[0], home.points[home.points.len() - 1]);
    assert_eq!(first, Position::new(1005, 1005, FLOOR));
    assert!(ot_sim::is_safe(last), "{routes:?}");
    assert!(out.points.iter().any(|p| p.x >= ot_sim::WILDS_WEST - 6), "by way of the wilds: {routes:?}");
    assert!(out.points.len() * 2 < out.steps, "a few points, not every tile: {routes:?}");
    let config = install.config();
    let profile = Profile::named(&config.server.profile).unwrap();
    let source = Source { dir: &config.server.data_dir, map_file: &config.server.map_file };
    let knowledge = Knowledge::from_data(&mut profile.reader().read(&source).unwrap(), profile.rules());
    assert!(routes.iter().all(|route| route.blocked(&knowledge).is_none()), "{routes:?}");

    // And the command says the same, without a config.
    let command = std::process::Command::new(env!("CARGO_BIN_EXE_otbot")).arg("learn").args(&files).output().unwrap();
    let printed = String::from_utf8(command.stdout).unwrap();
    assert!(command.status.success() && command.stderr.is_empty());
    println!("{printed}");
    let summary: toml::Table = printed.parse().unwrap();
    assert_eq!(summary["habits"]["kills"].as_integer(), Some(4));
    assert_eq!(summary["route"][0]["points"].as_array().map(Vec::len), Some(out.points.len()));
}
