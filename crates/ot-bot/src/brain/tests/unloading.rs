use super::helpers::*;
use crate::brain::*;

fn with_gold_to_deposit() -> (Brain, World) {
    use crate::knowledge::{Place, PlaceKind};
    use pack::tests::{items, COIN, SWORD};

    let (mut brain, mut world) = beside_a_shop(SWORD, true, 0, &[]);
    brain.mover = Mover::default();
    let town = Rc::get_mut(&mut brain.shared.knowledge).unwrap();
    let shop = town.places.iter().find(|p| p.kind == PlaceKind::Shop).unwrap().clone();
    town.learn_wares(&shop.name, vec![ot_data::npcs::Ware { item: SWORD, charges: 0, pays: 20 }]);
    town.places.push(Place { kind: PlaceKind::Bank, ..shop });
    brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
    world.set_items_for_tests(Rc::new(items()));
    world.containers.get_mut(&0).unwrap().items = vec![ot_game::Item { id: COIN, subtype: Some(100) }; 3];
    has(&mut world, 200, 100);
    world.stats.free_capacity = 2999;
    (brain, world)
}

fn finish_visit(brain: &mut Brain, now: f64) {
    assert!(brain.at_a_counter);
    let goal = brain.chooser.current.unwrap();
    brain.plans[goal].reset(&mut brain.mover, &mut brain.voice);
    brain.chooser.finished(&brain.behavior.goals, false, now);
    brain.at_a_counter = false;
}

#[test]
fn a_full_backpack_breaks_off_the_hunt_even_with_ounces_to_spare() {
    let (mut brain, mut world) = with_gold_to_deposit();
    world.stats.free_capacity = 100_000;
    world.containers.get_mut(&0).unwrap().capacity = 3;
    brain.chooser.current = brain.behavior.goals.iter().position(|g| g.name == "hunt");
    brain.trip = Some(0);
    brain.plan_fights = true;
    brain.tick(&world, 1.0, &mut Vec::new());
    assert_eq!(brain.status.goal.as_deref(), Some("bank"));
    assert!(brain.trip.is_none() && !brain.plan_fights);
}

#[test]
fn it_remembers_what_it_is_taking_before_it_goes_to_unload() {
    use pack::tests::SWORD;

    let (mut brain, mut world) = with_gold_to_deposit();
    world
        .containers
        .insert(1, crate::world::Container { items: vec![ot_game::Item::new(SWORD)], ..Default::default() });
    brain.chooser.current = brain.behavior.goals.iter().position(|g| g.name == "hunt");
    brain.trip = Some(0);
    brain.plan_fights = true;
    brain.pack.takes_since(world.pos.unwrap(), SWORD, 1.0);
    brain.tick(&world, 1.0, &mut Vec::new());
    assert!(!brain.unload);
}

#[test]
fn short_of_room_it_banks_then_sells_before_hunting() {
    use pack::tests::SWORD;

    let (mut brain, mut world) = with_gold_to_deposit();
    world.containers.get_mut(&0).unwrap().items.push(ot_game::Item::new(SWORD));
    brain.pack.shops.took_to_sell(SWORD, 1);
    let shop = brain.behavior.goals.iter().position(|g| g.name == "shop").unwrap();
    brain.chooser.rests(shop, 3.0);
    brain.tick(&world, 1.0, &mut Vec::new());
    assert_eq!(brain.status.goal.as_deref(), Some("bank"));

    // The gold is handed over before the goodbye, and the shop is not ready yet.
    world.containers.get_mut(&0).unwrap().items.drain(..2);
    world.stats.free_capacity = 5000;
    brain.tick(&world, 2.0, &mut Vec::new());
    assert!(brain.unload);
    assert_eq!(brain.status.goal.as_deref(), Some("bank"));
    finish_visit(&mut brain, 2.0);
    brain.tick(&world, 3.0, &mut Vec::new());
    assert_eq!(brain.status.goal.as_deref(), Some("shop"));

    world.containers.get_mut(&0).unwrap().items.truncate(1);
    finish_visit(&mut brain, 3.0);
    brain.tick(&world, 4.0, &mut Vec::new());
    assert!(hunts(&brain));
}

#[test]
fn short_of_room_again_it_hunts_on_for_twenty_minutes() {
    use pack::tests::SWORD;

    let goes = |after| {
        let (mut brain, mut world) = with_gold_to_deposit();
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.status.goal.as_deref(), Some("bank"));
        world.containers.get_mut(&0).unwrap().items.truncate(1);
        world.stats.free_capacity = 5000;
        finish_visit(&mut brain, 1.0);
        let back = 2.0;
        brain.tick(&world, back, &mut Vec::new());
        assert!(hunts(&brain));

        // The shop would take the new loot at once.
        world.containers.get_mut(&0).unwrap().items.push(ot_game::Item::new(SWORD));
        brain.pack.shops.took_to_sell(SWORD, 1);
        world.stats.free_capacity = 2999;
        brain.tick(&world, back + after, &mut Vec::new());
        brain.status.goal.take().unwrap()
    };
    assert_eq!(goes(60.0), "hunt");
    assert_eq!(goes(1199.0), "hunt");
    assert_eq!(goes(1200.0), "shop");
}

#[test]
fn settling_in_does_not_end_an_unloading_trip() {
    let (mut brain, world) = with_gold_to_deposit();
    brain.in_the_game_since = None;
    brain.unload = true;
    brain.tick(&world, 1.0, &mut Vec::new());
    assert!(brain.unload);
}
