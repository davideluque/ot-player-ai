//! `otbot online N` against the simulated server: the number of bots in the
//! game follows the number asked for, one bot at a time, without a restart,
//! and the number is still there for the next start. Before the server restarts
//! everybody leaves by themselves.

mod common;

use common::{account, count, sim_with, with_manager, Install};
use ot_bot::control::{self, Command};
use ot_bot::roster;
use ot_sim::SimEvent;
use std::time::Duration;

#[tokio::test(flavor = "current_thread")]
async fn the_number_online_follows_what_is_asked_for_one_bot_at_a_time() {
    let accounts = [account(1, 1000, 1001), account(2, 1001, 1005), account(3, 1005, 1003), account(4, 1002, 1007)];
    let sim = sim_with(&accounts, 0).await;
    let install = Install::new("online", &sim, &accounts, "max_online = 4");
    let runtime = install.config().paths.runtime.clone();
    let logins = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Login(_)));
    let logouts = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Logout(_)));
    let ask = |command: Command| {
        let runtime = runtime.clone();
        async move { control::send(&runtime, command).await.unwrap().unwrap_or_default() }
    };

    let result = with_manager(&install, async {
        sim.wait_for("four logins", Duration::from_secs(30), |e| logins(e) >= 4).await;
        // The server has the fourth a moment before the program has its first packets.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let answer = ask(Command::Online(None)).await;
        assert!(answer.contains("4 may be online at once; 4 are in the game now"), "{answer}");

        // Fewer: two are asked to go, not both at the same moment, and nobody is cut off.
        let answer = ask(Command::Online(Some(2))).await;
        assert!(answer.starts_with("ok") && answer.contains('2'), "{answer}");
        sim.wait_for("the first goes", Duration::from_secs(90), |e| logouts(e) >= 1).await;
        assert_eq!(sim.online().len(), 3, "one at a time");
        sim.wait_for("the second goes", Duration::from_secs(120), |e| logouts(e) >= 2).await;
        tokio::time::sleep(Duration::from_secs(8)).await;
        assert_eq!(sim.online().len(), 2, "and no more than were asked to");
        assert_eq!(roster::remembered(&runtime, 4), 2, "kept for the next start");

        // More: one of those waiting comes back in.
        let answer = ask(Command::Online(Some(3))).await;
        assert!(answer.starts_with("ok"), "{answer}");
        sim.wait_for("one comes back", Duration::from_secs(60), |e| logins(e) >= 5).await;
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(sim.online().len(), 3);

        // More than the config file allows is refused, and says where the limit is.
        let answer = ask(Command::Online(Some(9))).await;
        assert!(answer.starts_with("error") && answer.contains("max_online"), "{answer}");
        // More than there are bots: as many as there are come in, and it says what to do.
        assert_eq!(roster::remembered(&runtime, 4), 3);

        assert_eq!(ask(Command::Stop).await, "ok: every bot is logged out");
    })
    .await;
    result.unwrap();

    let events = sim.events();
    assert!(sim.online().is_empty());
    assert_eq!(count(&events, |e| matches!(e, SimEvent::Dropped(_))), 0, "nobody was cut off");
    assert_eq!(logins(&events), logouts(&events));
}

#[tokio::test(flavor = "current_thread")]
async fn everybody_leaves_when_the_server_says_that_it_restarts() {
    let accounts = [account(1, 1000, 1001), account(2, 1001, 1005), account(3, 1005, 1003)];
    let sim = sim_with(&accounts, 0).await;
    let install = Install::new("restart", &sim, &accounts, "");
    let runtime = install.config().paths.runtime.clone();
    let logins = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Login(_)));
    let logouts = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Logout(_)));

    let result = with_manager(&install, async {
        sim.wait_for("three logins", Duration::from_secs(30), |e| logins(e) >= 3).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        sim.announce("Server is saving game in 5 minute(s). Please logout.");
        // All of them at once, not one after another as for a smaller number.
        sim.wait_for("all are out", Duration::from_secs(75), |e| logouts(e) >= 3).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(sim.online().is_empty(), "nobody comes back before the restart is over");
        let answer = control::send(&runtime, Command::Status).await.unwrap().unwrap();
        assert!(answer.contains("waiting until everybody may come back"), "{answer}");
        // A stop has nobody to wait for.
        let stopped = tokio::time::timeout(Duration::from_secs(10), control::send(&runtime, Command::Stop)).await;
        assert_eq!(stopped.unwrap().unwrap().as_deref(), Some("ok: every bot is logged out"));
    })
    .await;
    result.unwrap();
    assert_eq!(logins(&sim.events()), 3);
}
