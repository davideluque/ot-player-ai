//! Milestone 1 against the simulated server: a bot logs in, stays online, walks,
//! says something and logs out cleanly, driven by the shipped behavior files.

mod common;

use common::{sim_with, Install};
use ot_bot::control::{self, Command};
use ot_bot::manager;
use ot_bot::status::BotStatus;
use ot_protocol::Position;
use ot_sim::{Account, SimEvent};
use std::time::Duration;
use tokio::sync::oneshot;

fn account(n: u32, x: u16, y: u16) -> Account {
    Account::new(&format!("acc{n}"), &format!("secret{n}"), &format!("Bot {n}"), Position::new(x, y, ot_sim::FLOOR))
}

fn count(events: &[SimEvent], f: impl Fn(&SimEvent) -> bool) -> usize {
    events.iter().filter(|e| f(e)).count()
}

/// Runs the manager on a local task set until `body` is done, then stops it through
/// `stop` and returns the manager's result.
async fn with_manager<F: std::future::Future<Output = ()>>(install: &Install, body: F) -> anyhow::Result<()> {
    let local = tokio::task::LocalSet::new();
    let config = install.config();
    local
        .run_until(async move {
            let (stop_tx, stop_rx) = oneshot::channel::<()>();
            let running = tokio::task::spawn_local(manager::run(config, async {
                let _ = stop_rx.await;
            }));
            body.await;
            let _ = stop_tx.send(());
            running.await.unwrap()
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn one_bot_logs_in_walks_talks_and_logs_out() {
    let accounts = [account(1, 1000, 1001)];
    let sim = sim_with(&accounts, 2).await;
    let install = Install::new("m1-one", &sim, &accounts, "");
    let runtime = install.config().paths.runtime.clone();

    let result = with_manager(&install, async {
        sim.wait_for("the greeting", Duration::from_secs(40), |e| {
            count(e, |e| matches!(e, SimEvent::Said { .. })) >= 1
        })
        .await;
        sim.wait_for("some walking", Duration::from_secs(60), |e| {
            count(e, |e| matches!(e, SimEvent::Step { .. })) >= 8
        })
        .await;
        sim.wait_for("ping answers", Duration::from_secs(10), |e| count(e, |e| matches!(e, SimEvent::Pong(_))) >= 3)
            .await;

        // The debug view says what the bot is doing and why.
        let answer = control::send(&runtime, Command::Status).await.unwrap().expect("the manager answers");
        let bots: Vec<BotStatus> = serde_json::from_str(&answer).unwrap();
        assert_eq!(bots.len(), 1);
        assert_eq!((bots[0].name.as_str(), bots[0].state.as_str()), ("Bot 1", "online"));
        assert_eq!(bots[0].level, 8);
        assert_eq!(bots[0].mind.scores.len(), 3, "hello, rest and wander are scored");
        assert!(bots[0].mind.reason.contains("chose"), "{:?}", bots[0].mind);
        assert_eq!((bots[0].unread_frames, bots[0].desyncs), (0, 0), "the bot read everything the server sent");
        // Where the bot thinks it is, is where the server has it.
        let pos = sim.position_of("Bot 1").unwrap();
        let believed = bots[0].pos.unwrap();
        assert!(Position::new(believed.0, believed.1, believed.2).distance(pos) <= 1, "{believed:?} vs {pos}");

        // A reload keeps the bot online.
        assert_eq!(control::send(&runtime, Command::Reload).await.unwrap().as_deref(), Some("ok: reloaded"));
    })
    .await;
    result.unwrap();

    let events = sim.events();
    assert!(sim.online().is_empty());
    assert_eq!(events.first(), Some(&SimEvent::Login("Bot 1".into())));
    assert_eq!(events.last(), Some(&SimEvent::Logout("Bot 1".into())), "a clean logout, not a dropped connection");
    assert_eq!(
        count(&events, |e| matches!(e, SimEvent::LogoutRefused(_))),
        2,
        "it kept asking while the server refused"
    );
    assert_eq!(
        count(&events, |e| matches!(e, SimEvent::Dropped(_) | SimEvent::Other { .. } | SimEvent::LoginRefused { .. })),
        0,
        "{events:#?}"
    );
    // No chat spam: one greeting in this short life.
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Said { .. })), 1);
    // It never walked into a wall: the path finder only uses what it sees.
    assert_eq!(count(&events, |e| matches!(e, SimEvent::StepRefused { .. })), 0, "{events:#?}");
    // It wandered right next to a teleport and never stepped on it.
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Teleported(_))), 0);
    // Nothing is left behind.
    assert!(!control::socket_path(&runtime).exists() && !control::pid_path(&runtime).exists());
}

#[tokio::test(flavor = "current_thread")]
async fn several_bots_arrive_one_at_a_time_and_stop_together() {
    let accounts = [account(1, 1000, 1001), account(2, 1001, 1005), account(3, 1005, 1003), account(4, 1002, 1007)];
    let sim = sim_with(&accounts, 0).await;
    // Four are configured; only three may be online.
    let install = Install::new("m1-many", &sim, &accounts, "max_online = 3");
    let runtime = install.config().paths.runtime.clone();

    let result = with_manager(&install, async {
        let started = std::time::Instant::now();
        sim.wait_for("three logins", Duration::from_secs(20), |e| count(e, |e| matches!(e, SimEvent::Login(_))) >= 3)
            .await;
        assert!(started.elapsed() >= Duration::from_millis(1900), "logins are spaced by the configured interval");
        sim.wait_for("everyone moving", Duration::from_secs(90), |e| {
            ["Bot 1", "Bot 2", "Bot 3"]
                .iter()
                .all(|name| e.iter().any(|e| matches!(e, SimEvent::Step { who, .. } if who == name)))
        })
        .await;
        // A second program in the same folder is refused.
        assert!(control::Server::bind(&runtime).await.is_err());
        // The stop command logs everyone out and answers when it is done.
        assert_eq!(
            control::send(&runtime, Command::Stop).await.unwrap().as_deref(),
            Some("ok: every bot is logged out")
        );
    })
    .await;
    result.unwrap();

    let events = sim.events();
    assert!(sim.online().is_empty());
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Login(_))), 3);
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Logout(_))), 3);
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Dropped(_))), 0);
    assert!(!events.iter().any(|e| matches!(e, SimEvent::Login(name) if name == "Bot 4")));
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Teleported(_))), 0);
    // Bots bump into each other now and then, but a refused step is never repeated blindly.
    let refused = count(&events, |e| matches!(e, SimEvent::StepRefused { .. }));
    let steps = count(&events, |e| matches!(e, SimEvent::Step { .. }));
    assert!(refused * 10 <= steps.max(10), "{refused} refused steps against {steps} steps");
}

#[tokio::test(flavor = "current_thread")]
async fn a_wrong_password_is_not_retried() {
    let good = account(1, 1000, 1001);
    let wrong = Account { password: "not it".into(), ..account(2, 1001, 1005) };
    let sim = sim_with(&[good.clone(), account(2, 1001, 1005)], 0).await;
    let install = Install::new("m1-wrong", &sim, &[good, wrong], "");
    let runtime = install.config().paths.runtime.clone();

    let result = with_manager(&install, async {
        sim.wait_for("the refusal", Duration::from_secs(10), |e| {
            count(e, |e| matches!(e, SimEvent::LoginRefused { .. })) >= 1
        })
        .await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let answer = control::send(&runtime, Command::Status).await.unwrap().unwrap();
        let bots: Vec<BotStatus> = serde_json::from_str(&answer).unwrap();
        // The other bot is not affected.
        assert_eq!((bots[0].name.as_str(), bots[0].state.as_str()), ("Bot 1", "online"));
        assert_eq!(bots[1].state, "failed");
        assert!(bots[1].detail.contains("not correct"), "{}", bots[1].detail);
        assert!(!answer.contains("not it") && !answer.contains("secret"), "no password in the status");
    })
    .await;
    result.unwrap();
    // Trying a wrong password again would only get the account locked.
    assert_eq!(count(&sim.events(), |e| matches!(e, SimEvent::LoginRefused { .. })), 1, "one attempt only");
}

#[tokio::test(flavor = "current_thread")]
async fn the_program_ends_when_no_bot_can_log_in() {
    let wrong = Account { password: "not it".into(), ..account(1, 1000, 1001) };
    let sim = sim_with(&[account(1, 1000, 1001)], 0).await;
    let install = Install::new("m1-none", &sim, &[wrong], "");
    let error = with_manager(&install, async {
        sim.wait_for("the refusal", Duration::from_secs(10), |e| {
            count(e, |e| matches!(e, SimEvent::LoginRefused { .. })) >= 1
        })
        .await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    })
    .await
    .unwrap_err();
    assert!(format!("{error:#}").contains("not correct"), "{error:#}");
}
