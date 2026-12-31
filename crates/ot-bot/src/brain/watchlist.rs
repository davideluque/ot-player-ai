//! Keep the strongest ties on the server's list. Only a fresh login can start a search.

use super::{Brain, Deed, Rng, World};
use ot_game::Report;
use std::collections::{HashMap, HashSet};

/// A fresh brain on each connection gives refused names another chance.
#[derive(Default)]
pub(super) struct Watchlist {
    /// Timing a change should not affect any other choice the bot makes.
    rng: Option<Rng>,
    next: Option<f64>,
    pending: Option<(String, f64)>,
    refused: HashSet<String>,
}

/// The server keeps so many names for an account.
const LIST_HOLDS: usize = 100;

fn can_be_listed(name: &str) -> bool {
    (2..=25).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphabetic() || " '-.".contains(c))
}

impl Brain {
    /// Before applying the report, distinguish an answer from the initial list
    /// and an actual login from another report of somebody already online.
    pub(crate) fn watch_log(&mut self, world: &World, report: &Report, now: f64) -> Option<String> {
        self.watch_change(world, report, now);
        self.behavior.watchlist.filter(|_| world.rules.watchlist)?;
        match report {
            Report::VipState { name, .. } => {
                // Also when the answer comes late.
                let key = name.to_lowercase();
                let asked = self.watchlist.pending.as_ref().is_some_and(|(asked, _)| *asked == key);
                ((asked || self.watchlist.refused.contains(&key)) && world.watching(name).is_none())
                    .then(|| format!("puts {name} on the list"))
            }
            Report::VipLogin(guid) => {
                let entry = world.watchlist().get(guid)?;
                (!entry.online && self.shared.people.borrow_mut().note_login(&entry.name, now))
                    .then(|| format!("sees {} come online", entry.name))
            }
            _ => None,
        }
    }

    pub(super) fn tend_watchlist(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        let Some(most) = self.behavior.watchlist.filter(|_| world.rules.watchlist) else { return };
        let list = &mut self.watchlist;
        // Check the time of the report even if the turn came late.
        if let Some((key, until)) = list.pending.take_if(|(_, until)| now > *until) {
            if world.watching(&key).is_none_or(|entry| entry.reported_at > until) {
                list.refused.insert(key);
            }
        }
        if world.pos.is_none() || world.dead {
            return;
        }
        let rng = list.rng.get_or_insert_with(|| self.rng.clone());
        let next = list.next.get_or_insert_with(|| world.logged_in_at + rng.range(60.0, 90.0));
        if now < *next
            || self.reflexes.is_hunted()
            || self.reflexes.target().is_some()
            || self.fleeing
            || self.at_a_counter
            || self.journey.is_some()
            || world.trading
            || world.shop.is_some()
            || !self.voice.is_idle()
            || out.iter().any(|d| matches!(d, Deed::Say(_)))
        {
            return;
        }

        let current: HashMap<_, _> = world.watchlist().iter().map(|(&id, e)| (e.name.to_lowercase(), id)).collect();
        let people = self.shared.people.borrow();
        let me = world.me().map(|me| me.name.as_str());
        let is_me = |name: &str| me.is_some_and(|me| me.eq_ignore_ascii_case(name));
        let (mut wanted, mut known) = (Vec::new(), HashSet::new());
        for (name, standing) in people.known() {
            let key = name.to_lowercase();
            known.insert(key.clone());
            if !can_be_listed(name) || is_me(name) || standing.tie.known().is_none() {
                continue;
            }
            let guid = current.get(&key).copied();
            if guid.is_some() || !list.refused.contains(&key) {
                wanted.push((name, standing.score.abs(), guid));
            }
        }
        // An equally strong tie need not displace anyone already on the list.
        wanted.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.is_some().cmp(&a.2.is_some())));
        wanted.truncate(most);

        // Names it knows nothing of were put there by somebody else, and stay.
        let mut listed = current.iter().filter(|(key, _)| known.contains(*key)).map(|(_, &id)| id);
        if let Some(guid) = listed.find(|&id| !wanted.iter().any(|tie| tie.2 == Some(id))) {
            out.push(Deed::StopWatching(guid));
        } else if let Some((name, ..)) = wanted.into_iter().find(|tie| tie.2.is_none() && current.len() < LIST_HOLDS) {
            list.pending = Some((name.to_lowercase(), now + 10.0));
            out.push(Deed::Watch(name.to_owned()));
        } else {
            *next = now + 10.0;
            return;
        }
        *next = now + rng.range(60.0, 90.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::tests::{brain, has, in_the_street, RAT};
    use crate::brain::{temperament::People, Event};
    use crate::memory::{Bond, Remembered, What};
    use crate::world::tests::world;

    const PLAN: &str = "[plan.main]\nsteps = [{ wait = 600 }]\n";
    const ON: &str = "[players.watchlist]\non = true\nmost = 20\n";

    fn setup() -> (Brain, World) {
        let mut world = world();
        has(&mut world, 200, 100);
        let mut brain = brain(&format!("{PLAN}{ON}"));
        brain.watchlist.next = Some(45.0);
        (brain, world)
    }

    fn turn(brain: &mut Brain, world: &World, now: f64) -> Vec<Deed> {
        let mut out = Vec::new();
        brain.tick(world, now, &mut out);
        out
    }

    fn changes(brain: &mut Brain, world: &World, now: f64) -> Vec<Deed> {
        let mut out = Vec::new();
        brain.tend_watchlist(world, now, &mut out);
        out
    }

    fn entry(guid: u32, name: &str) -> Report {
        Report::VipState { guid, name: name.into(), online: false }
    }

    fn player(n: u32) -> String {
        format!("Player {}", (b'A' + n as u8) as char)
    }

    fn friend(people: &mut People, name: &str) {
        people.helped(name, -500.0);
        people.helped(name, -200.0);
    }

    #[test]
    fn watches_both_kinds_of_player_and_both_kinds_of_tie_at_human_intervals() {
        let (mut brain, mut world) = setup();
        brain.watchlist.next = None;
        brain.shared.bots.borrow_mut().insert("ana".into());
        {
            let mut people = brain.shared.people.borrow_mut();
            friend(&mut people, "Ana");
            people.hurt("Ben", -500.0);
            people.hurt("Ben", -200.0);
            people.hurt("Cat", -200.0);
            people.helped("Dan", -200.0);
            for now in [-5000.0, -3000.0, -1000.0] {
                people.hunts_with("Eva", now);
            }
        }
        let mut added = Vec::new();
        let mut last: Option<f64> = None;
        for second in 0..=460 {
            let now = f64::from(second);
            for deed in turn(&mut brain, &world, now) {
                assert!(!matches!(deed, Deed::StopWatching(_)));
                if let Deed::Watch(name) = deed {
                    assert!(now >= 60.0 && last.is_none_or(|at| now - at >= 60.0));
                    last = Some(now);
                    let report = entry(second, &name);
                    assert_eq!(brain.watch_log(&world, &report, now), Some(format!("puts {name} on the list")));
                    world.apply(report, now, &mut Vec::new());
                    added.push(name);
                }
            }
        }
        assert_eq!(added, ["Ben", "Cat", "Ana", "Eva"]);
    }

    #[test]
    fn a_stronger_tie_displaces_the_weakest_before_joining_the_twenty() {
        let (mut brain, mut world) = setup();
        for n in 1..=21 {
            let name = player(n);
            for i in 1..=n {
                brain.shared.people.borrow_mut().hurt(&name, f64::from(i) * 200.0);
            }
            if n <= 20 {
                world.apply(entry(n, &name), 0.0, &mut Vec::new());
            }
        }
        assert_eq!(changes(&mut brain, &world, 50.0), [Deed::StopWatching(1)]);
        assert_eq!(world.stop_watching(1).as_deref(), Some(player(1).as_str()));
        assert!(changes(&mut brain, &world, 109.9).is_empty());
        assert_eq!(changes(&mut brain, &world, 140.0), [Deed::Watch(player(21))]);
        world.apply(entry(21, &player(21)), 141.0, &mut Vec::new());
        assert!(changes(&mut brain, &world, 240.0).is_empty());
        assert!(world.watchlist().keys().copied().eq(2..=21));
    }

    #[test]
    fn a_smaller_list_keeps_the_incumbent_on_a_tie() {
        let (mut bot, mut world) = setup();
        std::rc::Rc::make_mut(&mut bot.behavior).watchlist = Some(1);
        for name in ["Ana", "Ben"] {
            friend(&mut bot.shared.people.borrow_mut(), name);
        }
        world.apply(entry(3, "Ben"), 1.0, &mut Vec::new());
        assert!(changes(&mut bot, &world, 45.0).is_empty());
        bot.shared.people.borrow_mut().helped("Ana", 50.0);
        assert_eq!(changes(&mut bot, &world, 60.0), [Deed::StopWatching(3)]);
    }

    #[test]
    fn a_tie_that_faded_while_away_comes_off_the_list() {
        let (mut brain, mut world) = setup();
        let mut old = Bond::default();
        old.note(What::Killed, crate::wardrobe::today() - 180 * 86400);
        let memory = Remembered { bonds: vec![("Ana".into(), old)], ..Remembered::default() };
        *brain.shared.people.borrow_mut() = People::remember(memory, None);
        world.apply(entry(81, "Ana"), 0.0, &mut Vec::new());
        assert_eq!(changes(&mut brain, &world, 45.0), [Deed::StopWatching(81)]);
    }

    #[test]
    fn names_it_does_not_know_stay_and_a_full_list_takes_no_more() {
        let (mut brain, mut world) = setup();
        friend(&mut brain.shared.people.borrow_mut(), "Ana");
        for n in 0..100 {
            world.apply(entry(n, &format!("Alt {n}")), 0.0, &mut Vec::new());
        }
        assert!(changes(&mut brain, &world, 60.0).is_empty());
        world.stop_watching(3);
        assert_eq!(changes(&mut brain, &world, 80.0), [Deed::Watch("Ana".into())]);
    }

    #[test]
    fn neither_itself_nor_a_name_the_game_does_not_allow_is_sent() {
        let (mut brain, world) = setup();
        let me = world.me().unwrap().name.clone();
        for name in [me.as_str(), "Ana!", "\u{c5}se", "A", "Abcdefghijklmnopqrstuvwxyz"] {
            friend(&mut brain.shared.people.borrow_mut(), name);
        }
        assert!(changes(&mut brain, &world, 60.0).is_empty());
        friend(&mut brain.shared.people.borrow_mut(), "Ana O'Neil");
        assert_eq!(changes(&mut brain, &world, 80.0), [Deed::Watch("Ana O'Neil".into())]);
    }

    #[test]
    fn a_refusal_is_final_for_this_session_but_does_not_block_the_next_name() {
        let (mut brain, mut world) = setup();
        brain.shared.people.borrow_mut().hurt("Gone", 0.0);
        friend(&mut brain.shared.people.borrow_mut(), "Ana");
        assert_eq!(changes(&mut brain, &world, 45.0), [Deed::Watch("Gone".into())]);
        assert!(changes(&mut brain, &world, 55.1).is_empty());
        assert!(brain.watchlist.refused.contains("gone"));
        assert_eq!(changes(&mut brain, &world, 135.0), [Deed::Watch("Ana".into())]);
        world.apply(entry(8, "ANA"), 145.0, &mut Vec::new());
        for now in [225.0, 330.0, 440.0] {
            assert!(changes(&mut brain, &world, now).is_empty());
        }
        assert!(!brain.watchlist.refused.contains("ana"));
    }

    #[test]
    fn waits_out_attacks_trades_and_npc_talk() {
        let (mut bot, world) = in_the_street(&format!("{PLAN}{ON}"), 8);
        friend(&mut bot.shared.people.borrow_mut(), "Ben");
        bot.on_events(&world, &[Event::AttackedBy { id: RAT }], 60.0);
        assert!(!turn(&mut bot, &world, 60.0).contains(&Deed::Watch("Ben".into())));
        assert!(bot.reflexes.is_hunted());

        let (mut bot, mut world) = setup();
        friend(&mut bot.shared.people.borrow_mut(), "Ben");
        let offer = Report::TradeOffer { counter_offer: false, name: "Cat".into(), items: vec![] };
        world.apply(offer, 50.0, &mut Vec::new());
        assert!(changes(&mut bot, &world, 60.0).is_empty());
        world.apply(Report::TradeClose, 61.0, &mut Vec::new());
        world.apply(Report::ShopOpen(vec![]), 62.0, &mut Vec::new());
        assert!(changes(&mut bot, &world, 63.0).is_empty());
        world.apply(Report::ShopClose, 64.0, &mut Vec::new());
        bot.at_a_counter = true;
        assert!(changes(&mut bot, &world, 65.0).is_empty());
        bot.at_a_counter = false;
        assert_eq!(changes(&mut bot, &world, 66.0), [Deed::Watch("Ben".into())]);
    }

    #[test]
    fn login_notices_are_local_once_per_person_per_hour() {
        let (mut brain, mut world) = setup();
        let names = [(7, "Ana"), (8, "Ben")];
        for (guid, name) in names {
            let state = entry(guid, name);
            assert_eq!(brain.watch_log(&world, &state, 0.0), None);
            world.apply(state, 0.0, &mut Vec::new());
        }
        for (now, logged) in [(1.0, true), (3600.0, false), (3601.0, true)] {
            for (guid, name) in names {
                let login = Report::VipLogin(guid);
                let line = brain.watch_log(&world, &login, now);
                assert_eq!(line, logged.then(|| format!("sees {name} come online")));
                world.apply(login, now, &mut Vec::new());
                assert_eq!(brain.watch_log(&world, &Report::VipLogin(guid), now), None);
                world.apply(Report::VipLogout(guid), now, &mut Vec::new());
            }
        }
        assert!(brain.stories().is_empty() && brain.lasting().is_empty());
    }

    #[test]
    fn off_and_unsupported_preserve_whole_turns_and_random_state() {
        for unsupported in [false, true] {
            let (mut before, mut plain) = (brain(PLAN), world());
            let (mut after, mut other) = setup();
            has(&mut plain, 200, 100);
            if unsupported {
                other.rules = Box::leak(Box::new(ot_game::Rules { watchlist: false, ..*other.rules }));
            } else {
                after = brain(&format!("{PLAN}{}", ON.replace("true", "false")));
            }
            for bot in [&mut before, &mut after] {
                friend(&mut bot.shared.people.borrow_mut(), "Ana");
            }
            other.apply(entry(1, "Ben"), 0.0, &mut Vec::new());
            let login = Report::VipLogin(1);
            assert_eq!(after.watch_log(&other, &login, 5.0), None);
            other.apply(login, 5.0, &mut Vec::new());
            let sample = |mut rng: Rng| [(); 4].map(|_| rng.next_u64());
            for now in [6.0, 30.0, 60.0, 150.0, 250.0] {
                let drawn = sample(after.rng.clone());
                assert!(changes(&mut after, &other, now).is_empty());
                assert_eq!(sample(after.rng.clone()), drawn);
                let out = turn(&mut after, &other, now);
                assert_eq!(out, turn(&mut before, &plain, now));
                assert!(!out.iter().any(|d| matches!(d, Deed::Watch(_) | Deed::StopWatching(_))));
                assert_eq!(before.news(), after.news());
                assert_eq!(before.status.activity, after.status.activity);
                assert!(after.watchlist.rng.is_none());
                assert_eq!(sample(before.rng.clone()), sample(after.rng.clone()));
                assert_eq!(sample(before.channel_rng.clone()), sample(after.channel_rng.clone()));
                assert_eq!(before.reflexes.pace.clone().seconds(0.0), after.reflexes.pace.clone().seconds(0.0));
            }
        }
    }
}
