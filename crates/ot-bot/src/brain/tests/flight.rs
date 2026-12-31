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
    // Shut out after a fight with a player, it does not stand and wait for that to end:
    // its plans go on, and it sets out once it may.
    world.conditions = Conditions::NONE.with(ot_game::Condition::ProtectionZoneBlock);
    let mut shut = after(true);
    assert!(!walks_out(&mut shut, &world, 1..40) && shut.gets_out.is_some());
    world.conditions = Conditions::NONE;
    assert!(walks_out(&mut shut, &world, 40..120));
}
