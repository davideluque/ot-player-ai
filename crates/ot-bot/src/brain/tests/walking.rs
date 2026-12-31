use super::helpers::*;
use crate::brain::*;
use crate::knowledge::Beast;
use crate::world::tests::world;

#[test]
fn it_walks_all_the_way_to_a_free_hangout() {
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
    let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
    for plan in ["stand_somewhere", "stay_in_town", "find_a_place"] {
        let walk = &behavior.plans[plan].steps[0].action;
        assert!(matches!(walk, data::Action::WalkTo { place: pieces::Place::Hangout, near: 0 }), "{plan}");
    }
}

#[test]
fn it_stands_beside_an_occupied_hangout() {
    use crate::mover::{MoveState, WalkFailure};
    use crate::world::tests::stand_at;

    // There is just one booth. Ana takes it while the bot is on its way.
    let stays = |rows: &[&str], x: u16, health| {
        let knowledge = Rc::new(crate::knowledge::tests::knowledge(rows));
        let shared = Shared { knowledge, ..Shared::default() };
        let mut brain = brain_with("[plan.main]\nsteps = [{ walk_to = \"hangout\" }]\n", shared);
        let mut world = world();
        has(&mut world, health, 100);
        let spot = Position::new(103, 100, 7);
        stand_at(&mut world, Position::new(x - 1, 100, 7));
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.mover.errand(), Some((spot, 0)));
        stand_at(&mut world, Position::new(x, 100, 7));
        appears(&mut world, ANA, "Ana", spot);
        brain.tick(&world, 1.1, &mut Vec::new());
        assert_eq!(*brain.mover.state(), MoveState::Failed(WalkFailure::Occupied));
        brain.tick(&world, 1.2, &mut Vec::new());
        brain.status.plans_done == 1
    };
    assert!(stays(&["....L", "...##"], 102, 160));
    assert!(stays(&["....L", "...##"], 101, 160), "two tiles away is near enough");
    assert!(!stays(&["....L"], 102, 200), "in the way");
    assert!(!stays(&["..:.L", "...##"], 102, 160), "hurt and still inside");
    assert!(stays(&["..:.L", "...##"], 102, 200));
}

#[test]
fn a_failed_walk_reports_the_goal_and_obstacle_without_the_activity() {
    use crate::mover::WalkFailure;

    let mut facts = Vec::new();
    for why in [WalkFailure::Doorway, WalkFailure::Circles] {
        let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n", 8);
        brain.was_at = "private words from the last step".into();
        brain.mover.fail_for_tests(why);
        brain.tick(&world, 1.1, &mut Vec::new());
        facts.append(&mut brain.shared.people.borrow_mut().facts);
    }
    let report = crate::day::from_facts(facts);
    assert!(report.contains("gave up go (doorway blocked) 1"), "{report}");
    assert!(report.contains("gave up go (going in circles) 1"), "{report}");
    assert!(!report.contains("private words"));
}

#[test]
fn at_the_end_of_its_walk_it_is_not_on_its_way_any_more() {
    let there = "[plan.main]\nsteps = [{ walk_to = \"random_spot\", radius = 1 }, { idle = [60, 240] }]\n";
    let (mut brain, mut world) = in_the_street(there, 8);
    world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::ROD));
    has(&mut world, 200, 0);
    world.pos = brain.mover.goal();
    brain.mover.arrive_for_tests();
    brain.tick(&world, 1.1, &mut Vec::new());
    let bitten = |brain: &mut Brain, now: f64| {
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], now);
        brain.tick(&world, now, &mut Vec::new());
    };
    bitten(&mut brain, 1.2);
    assert!(!brain.fleeing, "it has only just run out of mana: a moment to turn to something else");
    bitten(&mut brain, 1.2 + SETS_OUT_SECONDS);
    assert!(brain.fleeing, "it does not stand there to be bitten");
    assert_eq!(brain.chooser.current, None, "nor does it come back to stand there");
}

#[test]
fn it_makes_way_in_the_only_way_out_unless_somebody_is_at_it() {
    let rows = ["################", "#.......#::::::#", "#........::::T:#", "#.......#::::::#", "################"];
    const WOLF: u32 = RAT + 1;
    let steps_aside = |bitten_by: Option<u32>, health: u32| {
        let mut town = crate::knowledge::tests::knowledge(&rows);
        let tame =
            Beast { health: 20, worst_hit: 0, hardest: 0, damage_per_second: 0.0, experience: 0, drops: false };
        town.add_beast("Cat", tame);
        town.add_beast("Wolf", Beast { worst_hit: 60, hardest: 60, damage_per_second: 15.0, ..tame });
        let shared = Shared { knowledge: Rc::new(town), ..Shared::default() };
        let mut brain = brain_with(&format!("[plan.main]\nsteps = [{{ walk_to = \"temple\" }}]\n{RUNS}"), shared);
        brain.in_the_game_since = Some(-100.0);
        let mut world = world();
        crate::world::tests::stand_at(&mut world, Position::new(107, 102, 7));
        has(&mut world, health, 100);
        appears(&mut world, RAT, "Cat", Position::new(108, 102, 7));
        appears(&mut world, WOLF, "Wolf", Position::new(103, 101, 7));
        appears(&mut world, ANA, "Ana", Position::new(106, 103, 7));
        let mut furthest = 0;
        for second in 1..14 {
            if let Some(id) = bitten_by {
                brain.on_events(&world, &[Event::AttackedBy { id }], f64::from(second));
            }
            does(&mut brain, &mut world, second..second + 1);
            furthest = furthest.max(108 - world.pos.unwrap().x);
        }
        let says = brain.notes.iter().any(|note| note.log == "steps aside, somebody stands in the only way (cat)");
        assert!(!says || furthest == 3, "it says so, and went {furthest}");
        says
    };
    assert!(steps_aside(None, 200));
    assert!(!steps_aside(Some(RAT), 200), "first things first");
    assert!(!steps_aside(Some(WOLF), 40), "it runs");
    assert!(!steps_aside(Some(ANA), 200), "she has just struck it");
}
