use super::helpers::*;
use crate::brain::*;

#[test]
fn the_careful_and_everyone_on_the_island_go_only_after_answering() {
    for (island, brave) in [(false, 0.1), (false, 0.5), (true, 1.0)] {
        let (mut brain, world) = among_snakes(island);
        let here = world.pos.unwrap();
        brain.personality.brave = brave;
        brain.rng = Rng::seeded(2);
        Rc::make_mut(&mut brain.behavior).company.thinks_seconds = (5.0, 5.0);
        let mut out = Vec::new();
        asks_for_place(&mut brain, &world, "Visitor", "please go", 1.0);
        asks_for_place(&mut brain, &world, "Another", "vete", 4.0);
        let gone = |brain: &Brain| brain.shared.claims.borrow().keeps_away_from(here, 0, brain.shared.owner);
        brain.tick(&world, 5.9, &mut out);
        assert!(brain.voice.is_idle() && brain.plan_fights && !gone(&brain));
        brain.tick(&world, 6.0, &mut out);
        let said = brain.voice.done_at().expect("it is typing");
        assert!(said > 6.0);
        brain.tick(&world, said - 0.1, &mut out);
        assert!(brain.plan_fights && !gone(&brain));
        assert!(!out.iter().any(|deed| matches!(deed, Deed::Say(_))));
        brain.tick(&world, said, &mut out);
        assert!(gone(&brain) && !brain.plan_fights);
        assert!(brain.voice.is_idle(), "only one answer");
        let goes = &brain.behavior.company.tongues[0].goes;
        assert!(out.iter().any(|d| matches!(d, Deed::Say(s) if goes.iter().any(|line| line == s.text()))));
        assert!(brain.news().iter().any(|line| line == "was asked by Visitor to leave the place, and goes"));
    }
}

#[test]
fn it_ignores_another_bot_but_keeps_its_word_in_a_fight_even_when_the_line_is_dropped() {
    let (mut brain, mut world) = among_snakes(false);
    let here = world.pos.unwrap();
    brain.shared.bots.borrow_mut().insert("bot two".into());
    asks_for_place(&mut brain, &world, "Bot Two", "please go", 1.0);
    assert!(!brain.company.gives_way(1.0, 20.0));
    appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
    let mut out = Vec::new();
    brain.tick(&world, 1.0, &mut out);
    assert_eq!(brain.reflexes.target(), Some(RAT));
    asks_for_place(&mut brain, &world, "Visitor", "please go", 2.0);
    for line in ["hi", "yes"] {
        assert!(brain.voice.say_typed(ot_game::Speech::Say(line.into()), 9.0));
    }
    brain.tick(&world, 9.0, &mut out);
    assert!(brain.shared.claims.borrow().keeps_away_from(here, 0, brain.shared.owner));
    assert_eq!(brain.reflexes.target(), Some(RAT), "it finishes its fight");
}

#[test]
fn halfway_from_careful_to_bravest_it_stays_half_as_often() {
    let stays = |brave, seed| {
        let (mut brain, world) = among_snakes(false);
        brain.personality.brave = brave;
        brain.rng = Rng::seeded(seed);
        asks_for_place(&mut brain, &world, "Visitor", "please go", 1.0);
        brain.news().iter().any(|line| line.ends_with("and stays"))
    };
    // The first draws are about 0.26, 0.70 and 0.82. The chances are 0.4 and 0.8.
    assert!(stays(0.75, 4) && !stays(0.75, 1));
    assert!(stays(1.0, 1) && !stays(1.0, 8));
}

#[test]
fn a_brave_one_stays_hunts_on_and_gives_the_same_answer_to_somebody_else() {
    let (mut brain, mut world) = among_snakes(false);
    let (here, trip) = (world.pos.unwrap(), brain.trip);
    brain.personality.brave = 1.0;
    brain.rng = Rng::seeded(1);
    let mut out = Vec::new();
    asks_for_place(&mut brain, &world, "Visitor", "please go", 1.0);
    brain.tick(&world, 8.0, &mut out);
    brain.tick(&world, 18.0, &mut out);
    assert!(brain.news().iter().any(|line| line == "was asked by Visitor to leave the place, and stays"));
    appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
    brain.tick(&world, 19.0, &mut out);
    assert_eq!((brain.trip, brain.reflexes.target()), (trip, Some(RAT)));
    assert!(!brain.shared.claims.borrow().keeps_away_from(here, 0, brain.shared.owner));
    // A fresh decision would go the other way.
    brain.personality.brave = 0.0;
    asks_for_place(&mut brain, &world, "Another", "vete", 20.0);
    brain.tick(&world, 40.0, &mut out);
    assert_eq!(out.iter().filter(|d| matches!(d, Deed::Say(_))).count(), 1);
    asks_for_place(&mut brain, &world, "Another", "vete", 80.0);
    assert!(brain.voice.is_idle());
    brain.tick(&world, 87.0, &mut out);
    brain.tick(&world, 97.0, &mut out);
    let said: Vec<_> =
        out.iter().filter_map(|d| if let Deed::Say(s) = d { Some(s.text()) } else { None }).collect();
    assert_eq!(said.len(), 2);
    for (tongue, text) in brain.behavior.company.tongues.iter().zip(said) {
        assert!(tongue.stays.iter().any(|line| line == text), "{text}");
    }
    assert!(!brain.company.gives_way(1219.0, 20.0));
    asks_for_place(&mut brain, &world, "Another", "vete", 1219.0);
    assert!(brain.news().iter().any(|line| line == "was asked by Another to leave the place, and goes"));
}

#[test]
fn even_a_killer_and_thief_neither_attacks_nor_takes_the_players_kill_while_thinking_or_staying() {
    for asked in [false, true] {
        let (mut brain, mut world) = among_snakes(false);
        let here = world.pos.unwrap();
        appears(&mut world, ANA, "Visitor", here.offset(-2, 0).unwrap());
        appears(&mut world, RAT, "Rat", here.offset(-3, 0).unwrap());
        let rules = &mut Rc::make_mut(&mut brain.behavior).temperaments;
        rules.real_players = RealPlayers::Full;
        rules.steal_from_real_players = true;
        brain.temper.attacks = true;
        brain.temper.steals = true;
        brain.personality.brave = 1.0;
        brain.rng = Rng::seeded(2);
        if asked {
            asks_for_place(&mut brain, &world, "Visitor", "please go", 1.0);
        }
        let mut out = Vec::new();
        brain.tick(&world, 1.0, &mut out);
        world.apply(ot_game::Report::CreatureHealth { id: RAT, percent: 0 }, 2.0, &mut Vec::new());
        brain.tick(&world, 2.0, &mut out);
        assert_eq!(brain.pack.has_bodies(), !asked);
        if !asked {
            // Even a body it had already marked is left alone at once.
            asks_for_place(&mut brain, &world, "Visitor", "please go", 3.0);
            brain.tick(&world, 3.0, &mut out);
            assert!(!brain.pack.has_bodies());
        } else {
            brain.tick(&world, 8.0, &mut out);
            brain.tick(&world, 19.0, &mut out);
            assert!(brain.plan_fights);
            appears(&mut world, RAT + 1, "Rat", here.offset(-3, 0).unwrap());
            brain.tick(&world, 20.0, &mut out);
            world.apply(ot_game::Report::CreatureHealth { id: RAT + 1, percent: 0 }, 21.0, &mut Vec::new());
            brain.tick(&world, 21.0, &mut out);
            assert!(!brain.pack.has_bodies());
        }
        assert_eq!(out.contains(&Deed::Attack(ANA)), !asked);
    }
}

fn helps_a_friend(brain: &mut Brain, world: &World, now: f64) -> bool {
    let (people, novice) = (Rc::clone(&brain.shared.people), hunting::tests::novice());
    let mut people = people.borrow_mut();
    brain.help_a_friend(&novice, false, true, &mut people, world, now, &mut Vec::new())
}

/// In which of 200 seconds the bot helps Ana on its hunting ground, when Bruno asks it to
/// leave at one of them.
fn helps_ana_when_asked_to_leave(asked_at: Option<u32>) -> Vec<u32> {
    let (mut brain, world) = beside_ana_in_trouble(100);
    let mut helps = Vec::new();
    let mut now = 5000.0;
    for second in 0..200 {
        if asked_at == Some(second) {
            asks_for_place(&mut brain, &world, "Bruno", "please go", now);
            // Count its thirty seconds from the answer, after thinking and typing.
            brain.answer_place(now + 7.0, &mut Vec::new());
            now += 15.0;
            brain.answer_place(now, &mut Vec::new());
        }
        if helps_a_friend(&mut brain, &world, now) {
            helps.push(second);
        }
        now += 1.0;
    }
    helps
}

#[test]
fn asked_to_leave_a_place_it_begins_no_rescue_there_and_ends_one_in_time() {
    let helps = helps_ana_when_asked_to_leave(None);
    assert!(helps.contains(&0) && helps.iter().any(|second| *second > 100), "again and again: {helps:?}");
    assert!(helps_ana_when_asked_to_leave(Some(0)).is_empty(), "it has gone, or is about to");
    // In the middle of one it has its thirty seconds, and does not begin anew.
    let helps = helps_ana_when_asked_to_leave(Some(5));
    assert_eq!((helps.first(), helps.last()), (Some(&0), Some(&35)), "{helps:?}");
}

#[test]
fn it_runs_after_no_monster_to_where_it_was_asked_to_leave() {
    // The rat runs off to the edge of the hunting ground in the east.
    let runs_after_it = |asked_away: bool| {
        let (mut brain, mut world) = beside_ana_in_trouble(120);
        if asked_away {
            let (there, hour) = (Position::new(120, 100, 7), std::time::Duration::from_secs(3600));
            brain.shared.claims.borrow_mut().keep_away_from(there, brain.shared.owner, hour);
        }
        assert!(helps_a_friend(&mut brain, &world, 5000.0), "where Ana stands nobody minds it");
        world.creatures.get_mut(&0x4000_0001).unwrap().pos = Position::new(109, 100, 7);
        helps_a_friend(&mut brain, &world, 5001.0)
    };
    assert!(runs_after_it(false) && !runs_after_it(true));
}
