//! Milestone 4 against the simulated server: a player asks a bot along, in words
//! or with an invitation to a party, and the bot follows, fights what is at them,
//! waits when told to and leaves politely.

mod common;

use common::{account, count, shipped_behavior, with_manager, Install};
use ot_game::{Direction, Position};
use ot_sim::{Sim, SimConfig, SimEvent, FLOOR};
use std::time::Duration;

const KEEPS_TO_ITSELF: &str = r#"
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
"#;

/// The shipped words; how likely a yes is, is up to the test.
fn behavior(sociable: &str) -> String {
    let shipped = std::fs::read_to_string(shipped_behavior().join("company.toml")).unwrap();
    let line = shipped.lines().find(|line| line.starts_with("sociable")).unwrap();
    format!("{KEEPS_TO_ITSELF}\n{}", shipped.replace(line, &format!("sociable = {sociable}")))
}

async fn start(test: &str, sociable: &str) -> (Sim, Install) {
    let accounts = [account(1, 1004, 1004)];
    let step_time = Duration::from_millis(160);
    let sim = Sim::start(SimConfig { accounts: accounts.to_vec(), step_time, ..SimConfig::default() }).await;
    let install = Install::new(test, &sim, &accounts, "");
    install.use_behavior(&behavior(sociable));
    (sim, install)
}

fn lines(events: &[SimEvent]) -> Vec<&str> {
    let mut said = Vec::new();
    for event in events {
        if let SimEvent::Said { who, text } = event {
            if who == "Bot 1" {
                said.push(text.as_str());
            }
        }
    }
    said
}

async fn walk(sim: &Sim, id: u32, dir: Direction, steps: u32) {
    for _ in 0..steps {
        sim.puppet_step(id, dir);
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

fn apart(sim: &Sim) -> u32 {
    sim.position_of("Bot 1").unwrap().distance(sim.position_of("Ana").unwrap())
}

#[tokio::test(flavor = "current_thread")]
async fn a_bot_goes_along_fights_waits_and_says_goodbye() {
    let (sim, install) = start("m4-along", "[1.0, 1.0]").await;
    let ana = sim.add_puppet("Ana", Position::new(1005, 1005, FLOOR));
    let secs = Duration::from_secs;
    let result = with_manager(&install, async {
        sim.wait_for("the bot", secs(20), |e| count(e, |e| matches!(e, SimEvent::Login(_))) == 1).await;
        tokio::time::sleep(secs(2)).await;
        // Nothing that is not meant for it.
        sim.puppet_say(ana, "where do you come from");
        tokio::time::sleep(secs(4)).await;
        assert!(lines(&sim.events()).is_empty(), "{:?}", lines(&sim.events()));
        sim.puppet_say(ana, "Come with me!");
        sim.wait_for("a yes", secs(12), |e| lines(e).len() == 1).await;
        // Down to the south wall and along it: the bot stays close.
        walk(&sim, ana, Direction::South, 3).await;
        walk(&sim, ana, Direction::West, 8).await;
        tokio::time::sleep(secs(2)).await;
        assert!(apart(&sim) <= 2, "it followed: {} apart", apart(&sim));
        // Something comes at them: the bot is asked nothing, and fights it.
        let at = sim.position_of("Ana").unwrap();
        sim.add_monster("Rat", Position::new(at.x - 1, at.y, FLOOR), 40, 3);
        let dead = |e: &[SimEvent]| count(e, |e| matches!(e, SimEvent::Killed { by, .. } if by == "Bot 1"));
        sim.wait_for("a dead rat", secs(40), |e| dead(e) == 1).await;
        // An invitation from the one it is with needs no words.
        sim.puppet_invite(ana, "Bot 1");
        sim.wait_for("the party", secs(5), |e| count(e, |e| matches!(e, SimEvent::JoinedParty(_))) == 1).await;
        // Told to wait, in Spanish, it stays where it is.
        sim.puppet_say(ana, "espera aquí");
        sim.wait_for("an ok", secs(12), |e| lines(e).len() == 2).await;
        let waits_at = sim.position_of("Bot 1").unwrap();
        walk(&sim, ana, Direction::East, 6).await;
        assert_eq!(sim.position_of("Bot 1"), Some(waits_at));
        sim.puppet_say(ana, "sígueme");
        tokio::time::sleep(secs(6)).await;
        assert!(apart(&sim) <= 2, "it followed again: {} apart", apart(&sim));
        // Begged to stay, it stays; sent away, it says goodbye and leaves the party.
        sim.puppet_say(ana, "no te vayas, vete no");
        tokio::time::sleep(secs(3)).await;
        assert_eq!(count(&sim.events(), |e| matches!(e, SimEvent::LeftParty(_))), 0);
        let said = lines(&sim.events()).len();
        sim.puppet_say(ana, "puedes irte");
        sim.wait_for("goodbye", secs(12), |e| lines(e).len() > said).await;
        sim.wait_for("out of the party", secs(12), |e| count(e, |e| matches!(e, SimEvent::LeftParty(_))) == 1).await;
        let stays_at = sim.position_of("Bot 1").unwrap();
        walk(&sim, ana, Direction::North, 5).await;
        assert_eq!(sim.position_of("Bot 1"), Some(stays_at), "it does not follow any more");
    })
    .await;
    result.unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn a_bot_may_say_no_and_an_invitation_is_a_question() {
    let secs = Duration::from_secs;
    let shy = async {
        let (sim, install) = start("m4-no", "[0.0, 0.0]").await;
        let ana = sim.add_puppet("Ana", Position::new(1005, 1005, FLOOR));
        let result = with_manager(&install, async {
            sim.wait_for("the bot", secs(20), |e| count(e, |e| matches!(e, SimEvent::Login(_))) == 1).await;
            tokio::time::sleep(secs(2)).await;
            let stood = sim.position_of("Bot 1");
            sim.puppet_say(ana, "vamos a cazar?");
            sim.wait_for("a no", secs(12), |e| lines(e).len() == 1).await;
            walk(&sim, ana, Direction::South, 5).await;
            assert_eq!(sim.position_of("Bot 1"), stood);
        });
        result.await.unwrap();
    };
    let invited = async {
        let (sim, install) = start("m4-invited", "[1.0, 1.0]").await;
        let ana = sim.add_puppet("Ana", Position::new(1005, 1005, FLOOR));
        let result = with_manager(&install, async {
            sim.wait_for("the bot", secs(20), |e| count(e, |e| matches!(e, SimEvent::Login(_))) == 1).await;
            tokio::time::sleep(secs(2)).await;
            sim.puppet_invite(ana, "Bot 1");
            sim.wait_for("the party", secs(12), |e| count(e, |e| matches!(e, SimEvent::JoinedParty(_))) == 1).await;
            sim.wait_for("a yes", secs(12), |e| lines(e).len() == 1).await;
            walk(&sim, ana, Direction::South, 5).await;
            tokio::time::sleep(secs(2)).await;
            assert!(apart(&sim) <= 2);
        });
        result.await.unwrap();
    };
    tokio::join!(shy, invited);
}
