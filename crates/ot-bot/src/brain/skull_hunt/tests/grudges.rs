use super::*;
use crate::brain::data::Hunts;
use crate::memory::{Bond, Moment, Remembered, What};
use crate::wardrobe::today;

fn moment(what: What, days: u64) -> Moment {
    Moment { what, name: "Ana".into(), at: today() - days * 86_400, place: None }
}

fn remember(brain: &Brain, wrongs: &[What], moments: Vec<Moment>) {
    let mut bond = Bond::default();
    for &wrong in wrongs {
        bond.note(wrong, today());
    }
    let bonds = vec![("Ana".into(), bond)];
    let memory = Remembered { bonds, moments, grudges_since: Some(0), ..Default::default() };
    *brain.shared.people.borrow_mut() = People::remember(memory, None);
}

#[test]
fn without_a_file_old_notes_cannot_supply_a_grudge() {
    let mut bond = Bond::default();
    bond.note(What::Killed, today() - 86_400);
    let memory =
        Remembered { bonds: vec![("Ana".into(), bond)], moments: vec![moment(What::Killed, 1)], ..Default::default() };
    let mut people = People::remember(memory, None);
    assert!(people.tie("Ana").grudge() && people.grudge("Ana").is_none());
    people.hurt("Ana", 0.0);
    assert!(people.grudge("Ana").is_none());
    people.hurt("Ana", 200.0);
    assert!(people.grudge("Ana").is_some());
}

#[test]
fn old_wrongs_still_count_for_standing_but_cannot_supply_even_one_attack_for_a_hunt() {
    let since = today() - 60;
    let mut bond = Bond::default();
    bond.note(What::Killed, since - 1);
    let mut memory = Remembered { bonds: vec![("Foe".into(), bond)], grudges_since: Some(since), ..Default::default() };
    for (what, at, enough) in [
        (What::Killed, since - 1, false),
        (What::Attacked, since - 1, false),
        (What::Attacked, since, false),
        (What::Attacked, since + 1, true),
    ] {
        memory.moments.push(Moment { what, name: "Foe".into(), at, place: None });
        let people = People::remember(memory.clone(), None);
        assert!(people.tie("Foe").grudge());
        assert_eq!(people.grudge("Foe").is_some(), enough);
    }
}

#[test]
fn an_attack_and_two_thefts_count_only_from_the_cutoff() {
    let since = today() - 60;
    let mut bond = Bond::default();
    bond.note(What::Attacked, since);
    let mut memory = Remembered { bonds: vec![("Foe".into(), bond)], grudges_since: Some(since), ..Default::default() };
    for (what, at, enough) in [
        (What::Stole, since - 1, false),
        (What::Attacked, since, false),
        (What::Stole, since + 1, false),
        (What::Stole, since + 2, true),
        (What::Avenged, since + 3, false),
    ] {
        memory.moments.push(Moment { what, name: "Foe".into(), at, place: None });
        assert_eq!(People::remember(memory.clone(), None).grudge("Foe").is_some(), enough);
    }
}

#[test]
fn only_sure_thefts_count_even_when_four_bodies_fall_in_quick_succession() {
    for (enabled, certain, counts) in [(true, true, true), (true, false, false), (false, true, false)] {
        let (mut brain, _) = meeting(Skull::None);
        Rc::make_mut(&mut brain.behavior).hunts.grudges = enabled;
        for n in 1..=4 {
            brain.pack.robbed_by = Some(("Visitor".into(), certain));
            brain.remember_theft(f64::from(n) * 10.0);
            let people = brain.shared.people.borrow();
            assert_eq!(people.standing("Visitor").stole, 1);
            assert_eq!(people.grudge("Visitor").is_some(), counts && n == 4);
        }
    }
}

#[test]
fn losing_a_friendship_over_loot_does_not_make_that_loss_a_theft() {
    let mut people = People::default();
    people.helped("Visitor", 0.0);
    people.helped("Visitor", 200.0);
    assert_eq!(people.tie("Visitor"), Tie::Friend);
    people.stole("Visitor", 400.0);
    assert_eq!(people.tie("Visitor"), Tie::Stranger);
    for n in 1..=3 {
        people.stole("Visitor", 400.0 + f64::from(n) * 200.0);
    }
    assert!(people.tie("Visitor").grudge());
    assert!(people.grudge("Visitor").is_none());
}

#[test]
fn taking_loot_while_hunting_together_never_supplies_a_grudge() {
    use crate::brain::band::tests::mate;

    let (mut brain, world) = meeting(Skull::None);
    Rc::make_mut(&mut brain.behavior).hunts.grudges = true;
    {
        let mut bands = brain.shared.bands.borrow_mut();
        bands.report(2, mate("Companion", 40, false, true));
        bands.begin(brain.shared.owner, world.pos.unwrap(), vec![2]);
        assert!(bands.answer(2, true));
    }
    assert!(brain.goes_along_with("Companion"));
    for n in 1..=4 {
        brain.pack.robbed_by = Some(("Companion".into(), true));
        brain.remember_theft(f64::from(n) * 200.0);
    }
    brain.shared.bands.borrow_mut().dissolve(brain.shared.owner);
    assert!(!brain.goes_along_with("Companion"));
    let people = brain.shared.people.borrow();
    assert!(people.tie("Companion").grudge());
    assert!(people.grudge("Companion").is_none());
}

#[test]
fn the_bot_needs_its_own_dated_wrong_and_a_grudge_that_still_stands() {
    for (what, times, attacks) in [
        (What::Attacked, 0, false),
        (What::Attacked, 1, false),
        (What::Attacked, 2, true),
        (What::Killed, 1, true),
        (What::Stole, 3, false),
        (What::Stole, 4, true),
        (What::TookLoot, 9, false),
    ] {
        let (mut brain, world) = gate_meeting(Skull::None);
        remember(&brain, &vec![what; times], vec![moment(what, 0); times]);
        assert_eq!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), attacks, "{what:?} {times}");
    }
    for moments in [
        vec![],
        vec![moment(What::Helped, 0)],
        vec![Moment { name: "Ben".into(), ..moment(What::Killed, 0) }],
        vec![Moment { at: today() + 86_400, ..moment(What::Killed, 0) }],
    ] {
        let (mut brain, world) = gate_meeting(Skull::None);
        remember(&brain, &[What::Attacked], moments);
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    }
}

#[test]
fn an_unavenged_kill_can_be_settled_on_orange_but_yellow_is_for_the_duel() {
    for mark in [Skull::Orange, Skull::Yellow, Skull::Green, Skull::Other(7)] {
        let (mut brain, mut world) = gate_meeting(Skull::None);
        remember(&brain, &[What::Killed], vec![moment(What::Killed, 0)]);
        world.creatures.get_mut(&ANA).unwrap().skull = mark;
        let out = decide(&mut brain, &world);
        if mark != Skull::Orange {
            joining::no_blow(&out);
            continue;
        }
        assert!(out.contains(&Deed::Attack(ANA)));
        assert!(brain.news().contains(&"goes for Ana, over an old score".into()));
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        brain.on_events(&world, &[], 12.0);
        let people = brain.shared.people.borrow();
        assert!(people.moments_with("Ana").any(|m| m.what == What::Avenged));
        assert!(people.grudge("Ana").is_none());
    }
}

#[test]
fn with_orange_of_its_own_it_still_hunts_red_and_black() {
    for mark in [Skull::Red, Skull::Black, Skull::White, Skull::None] {
        let (mut brain, mut world) = gate_meeting(mark);
        world.creatures.get_mut(&ME).unwrap().skull = Skull::Orange;
        let out = decide(&mut brain, &world);
        assert_eq!(out.contains(&Deed::Attack(ANA)), matches!(mark, Skull::Red | Skull::Black), "{mark:?}");
    }
    let (mut brain, mut world) = gate_meeting(Skull::None);
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    world.creatures.get_mut(&ME).unwrap().skull = Skull::Orange;
    world.creatures.get_mut(&ANA).unwrap().skull = Skull::Red;
    let out = turn(&mut brain, &world, 12.0);
    joining::no_blow(&out);
    assert!(out.contains(&Deed::Attack(0)));
}

#[test]
fn whoever_defends_themselves_or_a_friend_against_the_bot_did_it_no_wrong() {
    let then = today() - 86_400;
    let after = |what, name: &str, seconds| Moment { name: name.into(), at: then + seconds, ..moment(what, 1) };
    for (hunted, seconds, yes) in [("Ana", 7, false), ("Ben", 7, false), ("Ben", 3598, false), ("Ben", 3601, true)] {
        let (mut brain, world) = gate_meeting(Skull::None);
        let moments = vec![
            after(What::PickedOn, hunted, 0),
            after(What::Attacked, "Ana", seconds),
            after(What::Killed, "Ana", seconds + 1),
        ];
        remember(&brain, &[What::Attacked, What::Killed], moments);
        assert!(brain.shared.people.borrow().tie("Ana").grudge());
        assert_eq!(brain.shared.people.borrow().grudge("Ana").is_some(), yes, "{hunted} {seconds}");
        assert_eq!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), yes, "{hunted} {seconds}");
    }
}

#[test]
fn whoever_strikes_it_while_it_helps_a_friend_did_it_no_wrong() {
    let mut people = People::default();
    people.helps_against("Ben", 0.0);
    people.hurt("Ana", 5.0);
    people.died(Some("Ana"), 6.0);
    assert_eq!((people.standing("Ana").hurt, people.standing("Ana").killed), (0, 0));
    people.hurt("Ana", 601.0);
    assert_eq!(people.standing("Ana").hurt, 1);
}

#[test]
fn a_settled_score_needs_new_wrongs() {
    for (after, yes) in [(1, false), (2, true)] {
        let (brain, _) = gate_meeting(Skull::None);
        let mut moments = vec![moment(What::Attacked, 40), moment(What::Attacked, 40), moment(What::Avenged, 30)];
        moments.resize_with(3 + after, || moment(What::Attacked, 1));
        remember(&brain, &[What::Attacked, What::Attacked, What::Attacked], moments);
        assert_eq!(brain.shared.people.borrow().grudge("Ana").is_some(), yes, "{after}");
    }
}

#[test]
fn grudges_alone_need_permission_and_get_one_roll() {
    for (mode, weight, attacks) in
        [(RealPlayers::Defend, 1.0, true), (RealPlayers::Off, 1.0, false), (RealPlayers::Defend, 0.0, false)]
    {
        let (mut brain, world) = gate_meeting(Skull::None);
        let behavior = Rc::make_mut(&mut brain.behavior);
        behavior.hunts.skulls = false;
        behavior.hunts.unmarked.rival = weight;
        behavior.temperaments.real_players = mode;
        assert_eq!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), attacks);
        if !attacks {
            Rc::make_mut(&mut brain.behavior).hunts.unmarked.rival = 1.0;
            brain.rng = willing();
            assert!(!turn(&mut brain, &world, 12.0).contains(&Deed::Attack(ANA)));
        }
    }
}

#[test]
fn with_grudges_alone_fear_waits_for_the_hunt_even_when_a_monster_delays_it() {
    let (mut brain, mut world) = gate_meeting(Skull::None);
    world.creatures.get_mut(&ANA).unwrap().skull = Skull::Red;
    brain.personality.brave = 0.2;
    Rc::make_mut(&mut brain.behavior).hunts.skulls = false;
    turn(&mut brain, &world, 10.0);
    let near = world.pos.unwrap().offset(1, 0).unwrap();
    appears(&mut world, RAT, "Snake", near);
    for now in [11.0, 13.0, 15.0] {
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], now);
        turn(&mut brain, &world, now);
        assert!(!brain.skull_hunt.meetings["ana"].decided);
        assert!(brain.gets_out.is_none(), "{now}");
    }
}

#[test]
fn a_new_wrong_waits_for_another_meeting() {
    let (mut brain, mut world) = meeting(Skull::None);
    Rc::make_mut(&mut brain.behavior).hunts.grudges = true;
    turn(&mut brain, &world, 9.0);
    brain.shared.people.borrow_mut().wronged_by("Ana");
    assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    world.creatures.get_mut(&ANA).unwrap().visible = false;
    turn(&mut brain, &world, 192.0);
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    brain.last_step = 193.0;
    turn(&mut brain, &world, 193.0);
    brain.next_evaluation = 200.0;
    brain.rng = willing();
    assert!(turn(&mut brain, &world, 194.0).contains(&Deed::Attack(ANA)));
}

#[test]
fn the_last_wrong_sets_the_age_and_each_week_halves_the_chance_before_the_cap() {
    let mut rules = Hunts::default();
    for (days, expected) in [(0, 0.4), (7, 0.2), (60, 0.0010514845254940284)] {
        let age = days * 86_400;
        assert!((rules.grudge_chance(Tie::Enemy, age, 0.5) - expected).abs() < 1e-12);
        assert!((rules.grudge_chance(Tie::Rival, age, 0.5) - expected * 0.375).abs() < 1e-12);
    }
    assert_eq!(rules.grudge_chance(Tie::Rival, 0, 0.0), 0.075);
    rules.unmarked.enemy = 1.0;
    assert_eq!(rules.grudge_chance(Tie::Enemy, 0, 1.0), 0.95);
    assert_eq!(rules.grudge_chance(Tie::Enemy, WEEK, 1.0), 0.75);
    let (brain, _) = meeting(Skull::None);
    let moments = vec![moment(What::Killed, 60), moment(What::Attacked, 7), moment(What::Gave, 0)];
    remember(&brain, &[What::Killed, What::Attacked, What::Gave], moments);
    let (tie, age) = brain.shared.people.borrow().grudge("ANA").unwrap();
    assert_eq!(tie, Tie::Enemy);
    assert!((WEEK..WEEK + 5).contains(&age));
}

#[test]
fn making_amends_mid_hunt_stops_the_next_blow_with_one_truce_and_one_peace() {
    let (mut brain, world) = gate_meeting(Skull::None);
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    assert!(spell(&turn(&mut brain, &world, 12.0)));
    {
        let mut people = brain.shared.people.borrow_mut();
        people.helped("Ana", 13.0);
        assert_eq!(people.tie("Ana"), Tie::Rival);
        people.given("Ana", "bread", 14.0);
        assert_eq!(people.tie("Ana"), Tie::Stranger);
    }
    for now in [16.0, 17.0] {
        let out = turn(&mut brain, &world, now);
        assert!(!spell(&out) && !rune(&out) && !out.contains(&Deed::Attack(ANA)));
        assert_eq!(brain.reflexes.target(), None);
        assert_eq!(brain.reflexes.truce_count(), 1);
    }
    assert!(brain.reflexes.return_blow("Ana", 21.99) && !brain.reflexes.return_blow("Ana", 22.0));
    let news = brain.news();
    assert_eq!(news.iter().filter(|s| s.contains("lets Ana go")).count(), 1);
    assert_eq!(news.iter().filter(|s| *s == "leaves Ana in peace for 60 minutes").count(), 1);
    let bands = brain.shared.bands.borrow();
    assert!(bands.peace.holds("Ana", 103_599) && !bands.peace.holds("Ana", 103_600));
    assert!(bands.skull_hunts.grudge.is_none());
}

#[test]
fn a_mark_or_a_recent_kill_of_anyone_blocks_only_the_start() {
    for mark in [Skull::White, Skull::Red, Skull::Black] {
        let (mut brain, mut world) = gate_meeting(Skull::None);
        world.creatures.get_mut(&ME).unwrap().skull = mark;
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    }
    for days in [6, 8] {
        let (mut brain, world) = gate_meeting(Skull::None);
        let kill = Moment { name: "Ben".into(), ..moment(What::Avenged, days) };
        remember(&brain, &[What::Attacked], vec![kill, moment(What::Killed, 0)]);
        assert_eq!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), days == 8);
    }
    let (busy, _) = meeting(Skull::None);
    {
        let mut people = busy.shared.people.borrow_mut();
        people.avenged("Ben");
        for i in 0..201 {
            people.helped("Cam", f64::from(i) * 200.0);
        }
        assert!(people.moments_with("Ben").next().is_none() && people.last_avenged.is_some());
        // Whether the bot began is no longer in the diary either.
        people.wronged_by("Ana");
        assert!(people.tie("Ana").grudge() && people.grudge("Ana").is_none());
    }
    let (mut brain, mut world) = gate_meeting(Skull::None);
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
    brain.on_events(&world, &[], 12.0);
    assert!(spell(&turn(&mut brain, &world, 12.0)));
    assert!(rune(&turn(&mut brain, &world, 16.0)));
    world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
    turn(&mut brain, &world, 17.0);
    let people = brain.shared.people.borrow();
    assert_eq!(people.standing("Ana").score, 0.0);
    assert_eq!(people.moments_with("Ana").filter(|m| m.what == What::Avenged).count(), 1);
    assert!(people.last_avenged.is_some());
    let bands = brain.shared.bands.borrow();
    assert!(bands.peace.holds("Ana", 359_199) && !bands.peace.holds("Ana", 359_200));
}

#[test]
fn a_death_during_the_hunt_is_its_doing_even_if_nobody_saw_it_strike() {
    let (mut brain, mut world) = gate_meeting(Skull::None);
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    brain.reflexes.struck_players.clear();
    world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
    brain.on_events(&world, &[], 12.0);
    let people = brain.shared.people.borrow();
    assert_eq!(people.moments_with("Ana").filter(|m| m.what == What::Avenged).count(), 1);
    assert!(people.last_avenged.is_some());
    assert!(brain.shared.bands.borrow().peace.holds("Ana", 359_199));
}

#[test]
fn the_reason_is_fixed_even_when_the_skull_changes() {
    for skulls in [false, true] {
        let (mut brain, mut world) = gate_meeting(Skull::None);
        Rc::make_mut(&mut brain.behavior).hunts.skulls = skulls;
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::Red;
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        let reason = if skulls { "who has a red skull" } else { "over an old score" };
        assert!(brain.news().contains(&format!("goes for Ana, {reason}")));
        white::report(&mut brain, &mut world, &[Skull::None], 12.0);
        assert_eq!(spell(&turn(&mut brain, &world, 12.0)), !skulls);
        assert_eq!(brain.skull_hunt.target().is_some(), !skulls);
    }
}

#[test]
fn a_reply_never_adds_a_wrong_or_calls_for_help_even_when_the_player_gets_a_skull() {
    let (mut brain, mut world) = gate_meeting(Skull::None);
    brain.temper.fights_back = 1.0;
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    white::report(&mut brain, &mut world, &[Skull::White], 12.0);
    let lines = &world.rules.lines;
    let blow = format!("{}{} 2 hitpoints{}Ana.", lines.you, lines.blow_lost, lines.blow_by[0]);
    for now in 12..25 {
        let now = f64::from(now);
        brain.on_blow(&world, &blow, now);
        turn(&mut brain, &world, now);
        assert!(brain.alarmed);
        assert_eq!(brain.skull_hunt.target(), Some(ANA));
        assert!(brain.shared.bands.borrow().calls.is_empty());
    }
    world.stats.health = 20;
    brain.on_blow(&world, &blow, 25.0);
    turn(&mut brain, &world, 25.0);
    assert!(brain.fleeing && brain.shared.bands.borrow().calls.is_empty());
    brain.on_events(&world, &[Event::Died], 25.5);
    let people = brain.shared.people.borrow();
    let s = people.standing("Ana");
    assert_eq!((s.hurt, s.killed), (1, 0));
    assert!(!people.facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(_))));
}

#[test]
fn no_joiner_even_with_a_skull_and_no_second_grudge_here_or_elsewhere() {
    let (mut late, other) = gate_meeting(Skull::None);
    late.shared.bands.borrow_mut().sends_helpers("Ana", 1);
    assert!(!decide(&mut late, &other).contains(&Deed::Attack(ANA)));
    let (mut first, world) = gate_meeting(Skull::None);
    first.shared.name = "Ben".into();
    assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
    for (name, mark) in [("Ana", Skull::Red), ("Ana", Skull::None), ("Cam", Skull::None)] {
        let (mut second, mut other) = joining::beside(&first, 2, Tie::Friend);
        let foe = other.creatures.get_mut(&ANA).unwrap();
        foe.name = name.into();
        foe.skull = mark;
        Rc::make_mut(&mut second.behavior).hunts.grudges = true;
        second.shared.people.borrow_mut().wronged_by(name);
        assert!(!decide(&mut second, &other).contains(&Deed::Attack(ANA)));
        assert!(second.skull_hunt.meetings[&name.to_lowercase()].joining.is_none());
    }
    assert_eq!(first.shared.bands.borrow().skull_hunts.on("Ana"), 1);
}

#[test]
fn two_skulls_and_one_old_score_fill_all_three_places() {
    let (first, _) = joining::leader();
    let hunt = |owner, name: &str, mark| {
        let (mut brain, mut world) = gate_meeting(mark);
        brain.shared.owner = owner;
        brain.shared.bands = Rc::clone(&first.shared.bands);
        world.creatures.get_mut(&ANA).unwrap().name = name.into();
        brain.shared.people.borrow_mut().wronged_by(name);
        let attacks = decide(&mut brain, &world).contains(&Deed::Attack(ANA));
        (brain, attacks)
    };
    let (_second, yes) = hunt(2, "Cam", Skull::White);
    assert!(yes);
    let (third, yes) = hunt(3, "Dan", Skull::None);
    assert!(yes);
    assert!(!hunt(4, "Eve", Skull::Red).1);
    drop(third);
    assert!(hunt(4, "Eve", Skull::None).1);
}

#[test]
fn bots_keep_only_their_ordinary_quarrels() {
    let (mut brain, world) = gate_meeting(Skull::None);
    brain.shared.bots.borrow_mut().insert("ana".into());
    assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    for bot in [true, false] {
        let (mut brain, mut world) = prowler(Skull::None, bot);
        Rc::make_mut(&mut brain.behavior).hunts.grudges = true;
        brain.shared.people.borrow_mut().wronged_by("Ana");
        brain.personality.brave = 1.0;
        world.creatures.get_mut(&ANA).unwrap().health_percent = 20;
        brain.temper.attacks = false;
        brain.temper.quarrels = 1.0;
        brain.quarrels.has_beside("Ana", 1.0, 1.0);
        let mut out = turn(&mut brain, &world, 1.0);
        out.extend(turn(&mut brain, &world, 2.0));
        assert_eq!(out.contains(&Deed::Attack(ANA)), bot);
        assert_eq!(brain.news().iter().any(|s| s.contains("settles an old score")), bot);
    }
}

#[test]
fn missing_and_disabled_preserve_whole_turns_and_both_random_streams() {
    for skulls in [false, true] {
        for mark in [Skull::None, Skull::Red] {
            let (mut before, world) = meeting(mark);
            let (mut after, other) = meeting(mark);
            let explicit =
                PLAN.replace("skulls = true", "skulls = true\ngrudges = false\nunmarked = { rival = 1, enemy = 1 }");
            Rc::make_mut(&mut after.behavior).hunts = brain_with(&explicit, Shared::default()).behavior.hunts.clone();
            for brain in [&mut before, &mut after] {
                let behavior = Rc::make_mut(&mut brain.behavior);
                assert!(!behavior.hunts.grudges);
                behavior.hunts.skulls = skulls;
                behavior.company.skull_seconds = (1.0, 3.0);
                brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
            }
            // With a skull, the same tie must use the same skull weights. Without it
            // even learning of the wrong must cost no extra reaction or random draw.
            if mark != Skull::None {
                before.shared.people.borrow_mut().wronged_by("Ana");
            }
            after.shared.people.borrow_mut().wronged_by("Ana");
            before.news();
            after.news();
            for now in [10.0, 11.0, 12.0, 13.0, 14.0, 17.0] {
                before.last_step = now;
                after.last_step = now;
                let deeds = turn(&mut before, &world, now);
                assert_eq!(deeds, turn(&mut after, &other, now));
                if mark == Skull::None {
                    assert!(!deeds.contains(&Deed::Attack(ANA)));
                    assert!(after.skull_hunt.meetings.values().all(|m| m.decide_at.is_none()));
                }
                assert_eq!(before.news(), after.news());
                assert_eq!(before.status.activity, after.status.activity);
                let sample = |mut rng: Rng| [(); 4].map(|_| rng.next_u64());
                assert_eq!(sample(before.rng.clone()), sample(after.rng.clone()));
                assert_eq!(before.reflexes.pace.clone().seconds(0.0), after.reflexes.pace.clone().seconds(0.0));
            }
        }
    }
}
