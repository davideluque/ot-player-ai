use super::helpers::*;
use crate::brain::*;
use crate::world::tests::world;
use ot_game::Conditions;

#[test]
fn only_out_hunting_it_puts_up_with_what_its_rod_does_nothing_to() {
    use crate::world::tests::ROD;
    let runs = |hunting: bool, poor: bool, mana: u32| {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", 8);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(ROD));
        brain.reflexes.does_nothing_for_tests(ROD, "rat");
        brain.tick(&world, 1.1, &mut Vec::new());
        brain.plan_fights = hunting;
        // With nothing to eat, and no money for food.
        (brain.wont_mend, brain.next_evaluation) = (poor, f64::INFINITY);
        has(&mut world, 200, mana);
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 9.0);
        brain.tick(&world, 9.0, &mut Vec::new());
        brain.fleeing
    };
    assert!(runs(false, false, 100) && !runs(true, false, 100));
    assert!(!runs(true, true, 50));
    assert!(runs(true, true, 2), "it has no mana for others either, and none will come back");
}

#[test]
fn a_flight_ends_a_hunt_but_not_the_way_to_a_shop() {
    let walk = "[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n";
    let bitten = |brain: &mut Brain, world: &mut World, from: u32, now: f64| {
        has(world, 40, 100);
        brain.on_events(world, &[Event::AttackedBy { id: from }], now);
        brain.tick(world, now, &mut Vec::new());
        assert!(brain.fleeing);
        brain.chooser.current == Some(0)
    };
    // Whether anything is left of its plan when it runs, badly hurt, from whoever it is.
    let goes_on = |plans: &str, leaving: bool, from: u32| {
        let (mut brain, mut world) = in_the_street(plans, 8);
        brain.making_room = leaving.then_some((0.0, None));
        bitten(&mut brain, &mut world, from, 1.1)
    };
    assert!(goes_on(walk, false, RAT));
    assert!(!goes_on("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", false, RAT));
    let hunt = format!("satisfies = {{ hunt = 1.0 }}\n[need.hunt]\nrise_per_minute = 1\n{walk}");
    assert!(!goes_on(&hunt, false, RAT), "out hunting");
    // Nothing new for whoever is asked to leave, or runs from a player.
    assert!(!goes_on(walk, true, RAT));
    assert!(!goes_on(walk, false, ANA));

    // The way home waits through the whole flight, even if the mark lifts first.
    let (mut brain, mut world) = in_the_street(walk, 8);
    brain.shared.bots.borrow_mut().insert("ana".into());
    brain.shared.online.borrow_mut().insert("ana".into());
    world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
    assert!(bitten(&mut brain, &mut world, ANA, 1.1));
    world.conditions = Conditions::NONE;
    assert!(bitten(&mut brain, &mut world, ANA, 1.3));

    let on_the_run = || {
        let (mut brain, mut world) = in_the_street(walk, 8);
        assert!(bitten(&mut brain, &mut world, RAT, 1.1));
        (brain, world)
    };
    // Nor when that comes only while it runs from the rat.
    let (mut brain, mut world) = on_the_run();
    assert!(!bitten(&mut brain, &mut world, ANA, 1.3), "a player joins in");
    let (mut brain, world) = on_the_run();
    brain.making_room = Some((1.2, None));
    brain.tick(&world, 1.3, &mut Vec::new());
    assert_eq!((brain.fleeing, brain.chooser.current), (true, None), "asked to leave");

    // Even if it loses the rat at once, the resumed walk already knows where it ran from.
    let (mut brain, mut world) = on_the_run();
    world.creatures.get_mut(&RAT).unwrap().visible = false;
    brain.tick(&world, 1.2, &mut Vec::new());
    assert!(!brain.fleeing && hunting::feared(brain.mover.fears(), world.pos.unwrap()));

    // Rid of the rat, it goes on.
    let rid_of_it = || {
        let (mut brain, mut world) = on_the_run();
        has(&mut world, 200, 100);
        brain.tick(&world, 9.0, &mut Vec::new());
        assert!(!brain.fleeing && brain.mover.goal().is_some());
        assert!(brain.status.activity.starts_with("go > main"), "{}", brain.status.activity);
        assert_eq!(brain.status.flights, 0, "no plan has ended by it");
        (brain, world)
    };
    // But not again and again to where the rat is waiting.
    let (mut brain, mut world) = rid_of_it();
    assert!(!bitten(&mut brain, &mut world, RAT, 20.0));
    assert_eq!(brain.status.flights, 1);
    let (mut brain, mut world) = rid_of_it();
    assert!(bitten(&mut brain, &mut world, RAT, 9.0 + RAN_BEFORE_SECONDS), "that was another one");
}

#[test]
fn it_goes_round_where_it_ran_for_its_life_while_there_is_another_way() {
    use crate::world::tests::{creature, stand_at};
    let (home, danger, to) = (Position::new(102, 100, 7), Position::new(112, 100, 7), Position::new(123, 100, 7));
    let after = |streets: usize| {
        let mut rows = ["..#####################.."; 10];
        rows[0] = "::T:.....................";
        rows[9] = ".........................";
        let knowledge = Rc::new(crate::knowledge::tests::knowledge(&rows[..streets]));
        let plan = format!("[plan.main]\nsteps = [{{ wait = [500, 600] }}]\n{RUNS}");
        let mut brain = brain_with(&plan, Shared { knowledge, ..Shared::default() });
        let mut world = world();
        stand_at(&mut world, danger);
        has(&mut world, 200, 100);
        brain.tick(&world, 1.0, &mut Vec::new());
        let (pos, thing) = (Position::new(113, 100, 7), creature(RAT, "Rat", true, 0));
        world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 1.1, &mut Vec::new());
        has(&mut world, 40, 100);
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 1.1);
        brain.tick(&world, 1.1, &mut Vec::new());
        assert!(brain.fleeing);
        stand_at(&mut world, home);
        brain.tick(&world, 3.0, &mut Vec::new());
        brain.tick(&world, 20.0, &mut Vec::new());
        assert!(!brain.alarmed);
        assert!(brain.mover.fears().contains(&(danger, CROWDED_REACH)));
        (brain, world)
    };
    let way = |brain: &Brain| {
        let route = brain.shared.knowledge.route_fearing(home, to, 0, 0, brain.mover.fears()).unwrap();
        assert_eq!(route.last(), Some(&to));
        route
    };
    let (mut brain, world) = after(10);
    assert!(way(&brain).iter().all(|p| p.distance(danger) > CROWDED_REACH));
    assert!(way(&after(1).0).contains(&danger), "the only way through");
    brain.tick(&world, 299.0, &mut Vec::new());
    assert!(!way(&brain).contains(&danger));
    brain.tick(&world, 302.0, &mut Vec::new());
    assert!(way(&brain).contains(&danger), "the straight way is back");
}

#[test]
fn in_full_health_it_only_goes_round_what_can_hurt_it_badly() {
    let avoids = |worst_hit| {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", worst_hit);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::ROD));
        has(&mut world, 200, 0);
        brain.tick(&world, 1.1, &mut Vec::new());
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 9.0);
        brain.tick(&world, 9.0, &mut Vec::new());
        assert!(brain.fleeing);
        !brain.crowded.is_empty()
    };
    assert!(!avoids(8));
    assert!(avoids(110));
}

#[test]
fn time_away_counts_towards_going_round_where_it_died() {
    let place = Position::new(112, 100, 7);
    let shared = Shared { death_place: Some(place), seconds_since_death: Some(120.0), ..Shared::default() };
    let mut brain = brain_with("[plan.main]\nsteps = [{ wait = [500, 600] }]\n", shared);
    let world = world();
    brain.tick(&world, 1.0, &mut Vec::new());
    assert!(hunting::feared(brain.mover.fears(), place));
    brain.tick(&world, 181.0, &mut Vec::new());
    assert!(!hunting::feared(brain.mover.fears(), place));
}

#[test]
fn with_no_plan_left_after_a_flight_it_walks_to_safety_before_it_rests() {
    let town = Rc::new(crate::knowledge::tests::knowledge(&[
        "###########",
        "#.........#",
        "#.........#",
        "#...:::::.#",
        "#...::T::.#",
        "###########",
    ]));
    let (street, temple) = (Position::new(101, 101, 7), Position::new(106, 104, 7));
    // Its plan fails at once: there is no hangout anywhere.
    let mut world = world();
    // Whether it is on its way out of there in any of these seconds.
    let walks_out = |brain: &mut Brain, world: &World, seconds: std::ops::Range<u32>| {
        let mut out_of_here = false;
        for second in seconds {
            brain.tick(world, f64::from(second), &mut Vec::new());
            out_of_here |= brain.status.activity == "getting out of here";
        }
        out_of_here
    };
    let after = |fled: bool| {
        let mut brain = brain("[plan.main]\nsteps = [{ walk_to = \"hangout\" }]\n");
        brain.shared.knowledge = Rc::clone(&town);
        brain.fled_at = fled.then_some(0.0);
        brain
    };
    world.pos = Some(street);
    let mut fled = after(true);
    assert!(walks_out(&mut fled, &world, 1..40) && fled.gets_out.is_some());
    // There, it makes plans again.
    world.pos = Some(temple);
    assert!(!walks_out(&mut fled, &world, 41..42) && fled.gets_out.is_none());
    // Out again, a plan that comes to nothing has nothing to do with that flight.
    world.pos = Some(street);
    assert!(!walks_out(&mut fled, &world, 43..280), "that is over");
    assert!(!walks_out(&mut after(false), &world, 1..40), "nothing was after it");
    // Shut out after a fight with a player, it sets out only once it may.
    world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
    let mut shut = after(true);
    assert!(!walks_out(&mut shut, &world, 1..40) && shut.gets_out.is_some());
    world.conditions = Conditions::NONE;
    assert!(walks_out(&mut shut, &world, 40..120));
}

#[test]
fn the_mark_holds_up_a_shop_visit_without_costing_a_try() {
    let (mut brain, mut world) = beside_a_shop(crate::world::tests::CLUB, true, 200, &[(HAM, HAM_PRICE)]);
    crate::world::tests::stand_at(&mut world, Position::new(106, 102, 7));
    appears(&mut world, 0x8000_0001, "Rashid", Position::new(108, 102, 7));
    has(&mut world, 200, 100);
    world.stats.free_capacity = 100_000;
    let shop = brain.behavior.goals.iter().position(|g| g.name == "shop").unwrap();
    brain.chooser.turned_for_tests(shop, 1.0);
    brain.tick(&world, 1.0, &mut Vec::new());
    assert_eq!(brain.status.goal.as_deref(), Some("shop"));
    assert!(brain.at_a_counter);
    let before = brain.status.changes_of_mind;
    world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
    for second in 2..902 {
        let mut out = Vec::new();
        brain.tick(&world, f64::from(second), &mut out);
        assert!(brain.mover.goal().is_none() && !brain.at_a_counter);
        assert_eq!(brain.chooser.current, Some(shop));
        assert!(brain.status.stuck.is_empty() && brain.wants_a_break().is_none());
    }
    assert_eq!(brain.status.changes_of_mind, before);
    world.conditions = Conditions::NONE;
    brain.tick(&world, 902.0, &mut Vec::new());
    assert_eq!(brain.chooser.current, Some(shop));
    assert!(brain.at_a_counter, "{}", brain.status.activity);
}

#[test]
fn even_without_crossed_swords_the_mark_delays_a_planned_break() {
    let mut brain = brain("[plan.main]\nsteps = [{ wait = 5 }, { offline = [30, 30] }]\n");
    let mut world = world();
    world.conditions = Conditions::NONE.with(tree::IN_A_FIGHT);
    brain.tick(&world, 1.0, &mut Vec::new());
    brain.tick(&world, 7.0, &mut Vec::new());
    world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
    brain.tick(&world, 8.0, &mut Vec::new());
    assert_eq!(brain.wants_a_break(), None);
    world.conditions = Conditions::NONE;
    brain.tick(&world, 9.0, &mut Vec::new());
    assert_eq!(brain.wants_a_break(), Some(1800.0));
}

#[test]
fn only_the_rare_hunter_goes_on_with_a_mark() {
    for hunts in [false, true] {
        let (mut brain, mut world) = among_snakes(false);
        brain.temper.hunts_marked = if hunts { 1.0 } else { 0.0 };
        let beside = world.pos.unwrap().offset(-1, 0).unwrap();
        appears(&mut world, RAT, "Snake", beside);
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(RAT));
        world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
        brain.tick(&world, 2.0, &mut Vec::new());
        assert_eq!(brain.hiding, !hunts);
        assert_eq!(brain.reflexes.target(), hunts.then_some(RAT));
    }
}

#[test]
fn marked_it_takes_the_ladder_before_the_pursuer_gets_there() {
    use crate::knowledge::tests::{on, storeys, HOUSE, LADDER};
    let knowledge = Rc::new(storeys(&HOUSE));
    let mut brain = brain_with("[plan.main]\nsteps = [{ wait = 500 }]\n", Shared { knowledge, ..Shared::default() });
    let mut world = world();
    crate::world::tests::stand_at(&mut world, on(1, 4, 7));
    let thing = ot_game::Thing::Item(ot_game::Item::new(LADDER));
    world.apply(ot_game::Report::TileAdd { pos: on(2, 4, 7), stack_pos: 1, thing }, 0.0, &mut Vec::new());
    appears(&mut world, ANA, "Ana", on(5, 4, 7));
    brain.shared.bots.borrow_mut().insert("ana".into());
    brain.shared.online.borrow_mut().insert("ana".into());
    brain.temper.attacks = false;
    world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
    let mut out = Vec::new();
    brain.tick(&world, 1.0, &mut out);
    assert!(out.iter().any(|d| matches!(d, Deed::UseItem { item_id: LADDER, .. })), "{out:?}");
    crate::world::tests::stand_at(&mut world, on(2, 5, 6));
    brain.tick(&world, 2.0, &mut Vec::new());
    assert_eq!(brain.mover.goal(), None);
    // Somebody else comes by, long after the fight.
    appears(&mut world, ANA + 1, "Ben", on(1, 5, 6));
    let mut out = Vec::new();
    brain.tick(&world, 890.0, &mut out);
    assert!(out.iter().any(|d| matches!(d, Deed::Walk(_))), "{out:?}");
}

#[test]
fn a_losing_bot_runs_away_until_the_temple_opens() {
    use crate::world::tests::stand_at;
    let street = [".......::T::", ".......:::::", ".......:::::"];
    let start = Position::new(105, 101, 7);
    let pursuer = Position::new(106, 101, 7);
    for marked in [false, true] {
        let knowledge = Rc::new(crate::knowledge::tests::knowledge(&street));
        let plan = format!("[plan.main]\nsteps = [{{ wait = 500 }}]\n{RUNS}");
        let mut brain = brain_with(&plan, Shared { knowledge, ..Shared::default() });
        brain.reflexes.pace = Default::default();
        let mut world = world();
        stand_at(&mut world, start);
        appears(&mut world, ANA, "Ana", pursuer);
        has(&mut world, 20, 100);
        if marked {
            world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
        }
        brain.on_events(&world, &[Event::AttackedBy { id: ANA }], 1.0);
        let out = does(&mut brain, &mut world, 1..2);
        assert!(out.iter().any(|d| matches!(d, Deed::Walk(_))), "{out:?}");
        if !marked {
            assert!(
                brain.knowledge().is_safe(world.pos.unwrap())
                    || brain.mover.goal().is_some_and(|p| brain.knowledge().is_safe(p))
            );
            continue;
        }
        let mut at = start;
        assert!(brain.fleeing);
        for deed in out {
            if let Deed::Walk(dir) = deed {
                at = at.step(dir).unwrap();
                assert!(!brain.knowledge().is_safe(at));
            }
        }
        assert!(at.distance(pursuer) > start.distance(pursuer));
        world.conditions = Conditions::NONE;
        brain.on_events(&world, &[Event::AttackedBy { id: ANA }], 3.0);
        brain.tick(&world, 3.0, &mut Vec::new());
        assert!(brain.mover.goal().is_some_and(|p| brain.knowledge().is_safe(p)));
    }
}

#[test]
fn boxed_in_by_walls_and_the_temple_it_holds_its_ground() {
    use crate::world::tests::stand_at;
    let knowledge = Rc::new(crate::knowledge::tests::knowledge(&["#####", "#..T:", "###::"]));
    let plan = format!("[plan.main]\nsteps = [{{ walk_to = \"temple\" }}]\n{RUNS}");
    let mut brain = brain_with(&plan, Shared { knowledge, ..Shared::default() });
    let mut world = world();
    stand_at(&mut world, Position::new(102, 101, 7));
    appears(&mut world, ANA, "Ana", Position::new(101, 101, 7));
    world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
    has(&mut world, 20, 100);
    for second in 1..=30 {
        let now = f64::from(second);
        brain.on_events(&world, &[Event::AttackedBy { id: ANA }], now);
        let mut out = Vec::new();
        brain.tick(&world, now, &mut out);
        assert!(!out.iter().any(|d| matches!(d, Deed::Walk(_))), "{out:?}");
        assert_eq!(brain.mover.goal(), None);
    }
}

#[test]
fn being_called_out_of_the_game_still_waits_for_the_fight() {
    let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = 500 }]\n", 8);
    world.conditions = Conditions::NONE.with(tree::IN_A_FIGHT).with(ot_game::Condition::ProtectionZoneBlock);
    brain.making_room = Some((0.0, Some(0.0)));
    brain.make_room(&world, 1.0);
    assert!(!brain.to_shelter && brain.wants_a_break().is_none());
    world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
    brain.make_room(&world, 2.0);
    assert_eq!(brain.wants_a_break(), Some(0.0));

    // A stop already asks for logout. While the server refuses, it still takes cover once allowed.
    brain.leave(&mut Vec::new());
    world.conditions = world.conditions.with(tree::IN_A_FIGHT);
    brain.survive(&world, 3.0, &mut Vec::new());
    assert!(!brain.walks_out(&world));
    world.conditions = Conditions::NONE.with(tree::IN_A_FIGHT);
    brain.survive(&world, 4.0, &mut Vec::new());
    assert!(brain.walks_out(&world));
}
