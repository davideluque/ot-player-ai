use super::helpers::*;
use crate::brain::*;
use crate::world::tests::world;
use ot_game::report::PlayerStats;

fn short_of_gold(vocation: &str, weapon: u16) -> (Brain, World) {
    use crate::world::tests::{ARROW, MANA_POTION, POTION};
    use ot_data::npcs::Ware;
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
    let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
    let mut town = hunting::tests::road_to_a_snake();
    town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
    let prices = [(HAM, HAM_PRICE), (POTION, POTION_PRICE), (MANA_POTION, POTION_PRICE), (ARROW, 3)];
    town.learn_wares("Rashid", prices.map(|(item, charges)| Ware { item, charges, pays: 0 }).into());
    let shared = Shared {
        knowledge: Rc::new(town),
        vocation: vocation.into(),
        temperament: Some("friendly".into()),
        ..Shared::default()
    };
    shared.savings.set(Some(0));
    let personality = Personality { brave: 0.3, greedy: 0.3, social: 0.8, lazy: 0.6, patient: 0.7 };
    let mut brain = Brain::new(Rc::new(behavior), personality, Vec::new(), Rng::seeded(7), shared);
    brain.in_the_game_since = Some(-100.0);
    brain.stay_up(true);
    brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
    brain.needs.set(needs::Need::Hunt, 0.97);
    let mut world = world();
    crate::world::tests::stand_at(&mut world, Position::new(102, 102, 7));
    world.stats = PlayerStats {
        level: 16,
        health: 225,
        max_health: 225,
        mana: 330,
        max_mana: 330,
        free_capacity: 100_000,
        ..PlayerStats::default()
    };
    world.inventory[ot_game::Slot::Back] = Some(ot_game::Item::new(pack::tests::BACKPACK));
    world.containers.insert(0, crate::world::Container { capacity: 20, ..Default::default() });
    world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(weapon));
    world.inventory[ot_game::Slot::Belt] = Some(ot_game::Item { id: HAM, subtype: Some(4) });
    (brain, world)
}

#[test]
fn a_well_supplied_druid_hunts_even_when_it_can_only_afford_ham() {
    use crate::world::tests::{MANA_POTION, ROD};
    for coins in [22, 43] {
        let (mut brain, mut world) = short_of_gold("druid", ROD);
        let mut items = world.items().clone();
        items.set_name(pack::tests::COIN, "gold coin");
        world.set_items_for_tests(Rc::new(items));
        let bag = &mut world.containers.get_mut(&0).unwrap().items;
        bag.push(ot_game::Item { id: pack::tests::COIN, subtype: Some(coins) });
        bag.push(ot_game::Item { id: MANA_POTION, subtype: Some(10) });
        brain.tick(&world, 1.0, &mut Vec::new());
        assert!(brain.errand && !brain.needy, "four ham is half a supply");
        assert!(hunts(&brain), "{:?}", brain.status.scores);
    }
}

#[test]
fn a_knight_hunts_without_potions_but_not_badly_hurt() {
    for health in [30, 225] {
        let (mut brain, mut world) = short_of_gold("knight", crate::world::tests::CLUB);
        world.stats.health = health;
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(hunts(&brain), health == 225);
    }
}

#[test]
fn a_mage_hunts_without_mana_potions_but_not_without_mana() {
    for mana in [0, 330] {
        let (mut brain, mut world) = short_of_gold("sorcerer", crate::world::tests::ROD);
        world.stats.mana = mana;
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(hunts(&brain), mana > 0);
    }
}

#[test]
fn a_penniless_paladin_can_hunt_the_snake_after_putting_the_empty_bow_away() {
    use crate::world::tests::BOW;
    let (mut brain, mut world) = short_of_gold("paladin", BOW);
    let mut out = Vec::new();
    assert_eq!(brain.pack.kit(&world, &brain.shared.knowledge).armed, pack::Armed::Empty);
    brain.pack.tick(&world, &brain.shared.knowledge, 1.0, &mut brain.rng, &mut out);
    let stow = out.iter().find(|d| matches!(d, Deed::MoveThing { item_id: BOW, .. })).unwrap();
    pack::tests::carry_out(stow, &mut world.inventory, &mut world.containers.get_mut(&0).unwrap().items);
    assert_eq!(brain.pack.kit(&world, &brain.shared.knowledge).armed, pack::Armed::Not);
    brain.tick(&world, 3.0, &mut Vec::new());
    assert!(hunts(&brain), "{:?}", brain.status.scores);
}

#[test]
fn after_starting_up_it_counts_the_armour_in_the_bag_once() {
    use crate::knowledge::PlaceKind;
    use ot_data::npcs::Ware;
    use ot_game::{Item, Slot};

    let (chain, rope) = (21, 22);
    let mut world = world();
    let mut items = world.items().clone();
    items.set_name(chain, "chain armor");
    items.set_name(rope, "rope");
    let potion = items.id_of("mana potion").unwrap();
    world.set_items_for_tests(Rc::new(items));
    let here = Position::new(102, 102, 7);
    crate::world::tests::stand_at(&mut world, here);
    let mut town = crate::knowledge::tests::knowledge(&["#######", "#..T..#", "#.....#", "#..N..#", "#######"]);
    let dealer = town.places_of(PlaceKind::Shop, here)[0].name.clone();
    town.learn_wares(&dealer, [chain, rope, potion].map(|item| Ware { item, charges: 0, pays: 20 }).into());
    let shared = Shared { knowledge: Rc::new(town), ..Shared::default() };
    let plan = "[plan.main]\nsteps = [{ wait = 600 }]\n[pack.loot]\nworth = 20\nkeep = [\"rope\"]\n\
                [reflex.heal]\nbelow = 0.5\nmana_potions = [{ name = \"mana potion\", level = 0, vocations = [] }]";
    let mut brain = brain_with(plan, shared.clone());
    has(&mut world, 200, 100);
    world.inventory[Slot::Back] = Some(Item::new(crate::world::tests::OLD_SHOE));
    let items = [chain, rope, chain, potion].map(Item::new).into();
    world.containers.insert(0, crate::world::Container { capacity: 20, items, ..Default::default() });
    brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
    brain.tick(&world, 1.0, &mut Vec::new());
    assert_eq!(brain.pack.shops.for_sale(chain), 0);
    brain.tick(&world, 1.0 + SETTLE_IN_SECONDS, &mut Vec::new());
    assert_eq!([chain, rope, potion].map(|item| brain.pack.shops.for_sale(item)), [2, 0, 0]);
    brain.pack.shops.no_longer_for_sale(chain);
    brain.tick(&world, 20.0, &mut Vec::new());
    assert_eq!(brain.pack.shops.for_sale(chain), 1);
    // A new connection in the same run keeps the count.
    drop(brain);
    let mut back = brain_with(plan, shared);
    back.pack = std::mem::take(&mut back.pack).with_open_bag(0);
    back.in_the_game_since = Some(-100.0);
    back.tick(&world, 1.0, &mut Vec::new());
    assert_eq!(back.pack.shops.for_sale(chain), 1);
}

#[test]
fn short_of_room_it_breaks_off_a_hunt_only_for_gold_it_can_deposit() {
    use crate::knowledge::PlaceKind;
    use pack::tests::{items, COIN, SWORD};

    let goes = |free, coins, banker| {
        let (mut brain, mut world) = beside_a_shop(SWORD, true, 0, &[]);
        if banker {
            brain.mover = Mover::default();
            let town = Rc::get_mut(&mut brain.shared.knowledge).unwrap();
            let shop = town.places.iter_mut().find(|p| p.kind == PlaceKind::Shop).unwrap();
            shop.kind = PlaceKind::Bank;
            brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
        }
        world.set_items_for_tests(Rc::new(items()));
        let pile = |count| ot_game::Item { id: COIN, subtype: Some(count) };
        world.containers.get_mut(&0).unwrap().items = vec![pile(100), pile(100), pile(coins)];
        has(&mut world, 200, 100);
        world.stats.free_capacity = free;
        brain.chooser.current = brain.behavior.goals.iter().position(|g| g.name == "hunt");
        brain.trip = Some(0);
        brain.plan_fights = true;
        brain.tick(&world, 1.0, &mut Vec::new());
        if brain.status.goal.as_deref() == Some("bank") {
            assert!(brain.trip.is_none() && !brain.plan_fights);
            assert!(brain.at_a_counter);
            // A little more room on the way does not send it straight back.
            world.stats.free_capacity = 3000;
            brain.tick(&world, 2.0, &mut Vec::new());
            assert_eq!(brain.status.goal.as_deref(), Some("bank"));
        }
        brain.status.goal.take().unwrap()
    };
    assert_eq!(goes(2999, 51, true), "bank");
    assert_eq!(goes(3000, 51, true), "hunt");
    assert_eq!(goes(2999, 50, true), "hunt", "the bank would take nothing");
    assert_eq!(goes(2999, 51, false), "hunt", "no banker");
}

#[test]
fn short_of_room_it_sets_out_unless_a_shop_can_take_something_off_it() {
    use crate::world::tests::{CLUB, NUGGET};
    use ot_data::npcs::Ware;

    let goes = |pays, resting| {
        let (mut brain, mut world) = beside_a_shop(CLUB, true, 200, &[]);
        brain.mover = Mover::default();
        let town = Rc::get_mut(&mut brain.shared.knowledge).unwrap();
        let food = Ware { item: HAM, charges: HAM_PRICE, pays: 0 };
        town.learn_wares("Rashid", vec![food, Ware { item: NUGGET, charges: 0, pays }]);
        brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
        world.containers.get_mut(&0).unwrap().items.push(ot_game::Item::new(NUGGET));
        brain.pack.shops.took_to_sell(NUGGET, 1);
        has(&mut world, 200, 100);
        world.stats.free_capacity = 50;
        if resting {
            let shop = brain.behavior.goals.iter().position(|g| g.name == "shop").unwrap();
            brain.chooser.rests(shop, 60.0);
        }
        brain.tick(&world, 1.0, &mut Vec::new());
        assert!(brain.errand, "it can at least buy food");
        if brain.status.goal.as_deref() == Some("shop") {
            assert!(brain.at_a_counter);
            brain.tick(&world, 2.0, &mut Vec::new());
            let bands = brain.shared.bands.borrow();
            assert!(!bands.mate(brain.shared.owner).unwrap().fit, "no invitation to another hunt");
        }
        brain.status.goal.take().unwrap()
    };
    assert_eq!(goes(20, false), "shop");
    assert_eq!(goes(0, false), "hunt", "buying alone would only make it heavier");
    assert_eq!(goes(20, true), "hunt", "it has just been to the shop");
}
