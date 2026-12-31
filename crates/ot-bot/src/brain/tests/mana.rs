use super::helpers::*;
use crate::brain::*;
use crate::world::tests::world;

#[test]
fn a_mage_goes_home_with_its_last_mana_and_stays_until_it_is_as_good_as_back() {
    // Plenty left, and a little less than plenty: it hunts on.
    assert!(!spent(false, true, 1.0));
    assert!(!spent(false, true, 0.2));
    // Down to its last: the hunt is over.
    assert!(spent(false, true, 0.1));
    // Half of it back is no reason to go out again: that hunt is over in minutes.
    assert!(spent(true, true, 0.5));
    assert!(!spent(true, true, 0.9));
    // Whoever fights with a blade or a bow does not live by its mana.
    assert!(!spent(false, false, 0.0));
    assert!(!spent(true, false, 0.0));
}

#[test]
fn a_mage_without_mana_walks_on_past_a_rat_and_runs_from_what_can_hurt_it() {
    let bitten = |worst_hit: u32| {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n", worst_hit);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::ROD));
        has(&mut world, 200, 0);
        let to = brain.mover.goal();
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 1.1);
        brain.tick(&world, 1.1, &mut Vec::new());
        assert_eq!(brain.chooser.current, Some(0), "it still wants to get there");
        (brain.fleeing, brain.alarmed, to.is_some() && brain.mover.goal() == to)
    };
    assert_eq!(bitten(8), (false, false, true));
    assert!(bitten(60).0);
}

#[test]
fn a_mage_that_ran_dry_does_not_stop_to_fight_for_every_drop() {
    let street = || {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ walk_to = \"temple\" }]\n", 8);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::ROD));
        has(&mut world, 200, 1);
        brain.tick(&world, 1.1, &mut Vec::new());
        (brain, world)
    };
    let bitten = |brain: &mut Brain, world: &mut World, mana: u32, now: f64| {
        has(world, 200, mana);
        brain.on_events(world, &[Event::AttackedBy { id: RAT }], now);
        brain.tick(world, now, &mut Vec::new());
        brain.status.activity.starts_with("fighting back")
    };
    let (mut brain, mut world) = street();
    assert!(!bitten(&mut brain, &mut world, 4, 1.2), "one shot more, and it would be dry again");
    assert!(!brain.fleeing && brain.mover.goal().is_some(), "it walks on");
    assert!(!bitten(&mut brain, &mut world, 14, 1.3));
    assert!(bitten(&mut brain, &mut world, 15, 1.4));
    assert!(bitten(&mut brain, &mut world, 4, 1.5), "down to the last of it");
    assert!(!bitten(&mut brain, &mut world, 2, 1.6));
    // Where it gets no further it fights with what it has, and sticks to that.
    let (mut brain, mut world) = street();
    let mut fights = Vec::new();
    for tenth in 12..90 {
        fights.push(bitten(&mut brain, &mut world, 4, f64::from(tenth) / 10.0));
        assert!(!brain.fleeing, "nor does it run for a moment first");
    }
    let at = fights.iter().position(|fights| *fights).expect("it does not just stand there");
    assert!((38..46).contains(&at) && fights[at..].iter().all(|fights| *fights), "{at}: {fights:?}");
}

#[test]
fn a_mage_sets_out_with_its_mana_back_and_hunts_on_with_less() {
    use crate::world::tests::{CLUB, ROD};
    let goes = |arms: u16, hunting: bool, mana: u32| {
        let (mut brain, mut world) = back_from_a_flight(arms, true);
        let hunt = brain.behavior.goals.iter().position(|goal| goal.name == "hunt");
        brain.chooser.current = hunt.filter(|_| hunting);
        has(&mut world, 200, mana);
        brain.tick(&world, 1.0, &mut Vec::new());
        hunts(&brain)
    };
    assert!(goes(ROD, false, 95), "as good as back");
    assert!(!goes(ROD, false, 60), "that hunt would be over in minutes");
    assert!(goes(ROD, true, 60), "one that has begun goes on");
    assert!(goes(CLUB, false, 60), "a blade needs no mana");
}

/// For how many minutes a mage with 60 of 100 mana stays in a town with a shop before it
/// hunts, with so much ham on it and so much gold in the bank, and how often it has
/// eaten by then. Its mana comes back only for a while after a meal, and what it buys
/// it pays for. `None`: not within an hour.
fn waits_for_its_mana(bag: bool, ham: u8, gold: u32) -> Option<(f64, u32)> {
    in_town(crate::world::tests::ROD, bag, ham, gold).0
}

/// The same for a bot with this in its hand, and how many mana potions it has bought.
fn in_town(arms: u16, bag: bool, mut ham: u8, mut gold: u32) -> (Option<(f64, u32)>, u32) {
    use ot_game::report::{ShopOffer, Speak, Voice};
    const RASHID: u32 = 0x8000_0001;
    let potion = world().item_types().id_of("mana potion").unwrap();
    let (mut brain, mut world) = beside_a_shop(arms, bag, gold, &[(HAM, HAM_PRICE), (potion, POTION_PRICE)]);
    let (mut mana, mut fed_until, mut meals, mut potions) = (60.0, 0.0, 0, 0);
    let mut here = Position::new(105, 102, 7);
    let mut moved = true;
    for tick in 0..14_400 {
        let now = 1.0 + f64::from(tick) * 0.25;
        let mut events = Vec::new();
        if std::mem::take(&mut moved) {
            world.begin_frame();
            crate::world::tests::stand_at(&mut world, here);
            let (pos, thing) =
                (Position::new(108, 102, 7), crate::world::tests::creature(RASHID, "Rashid", true, 0));
            world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, now, &mut events);
            world.end_frame(&mut events);
        }
        mana = f64::min(mana + if now < fed_until { 0.1 } else { 0.0 }, 100.0);
        has(&mut world, 200, mana as u32);
        world.stats.free_capacity = 100_000;
        world.inventory[ot_game::Slot::Belt] = (ham > 0).then_some(ot_game::Item { id: HAM, subtype: Some(ham) });
        brain.on_events(&world, &events, now);
        brain.needs.set(needs::Need::Hunt, 1.0);
        let mut out = Vec::new();
        brain.tick(&world, now, &mut out);
        if hunts(&brain) {
            let drinks_again = !brain.reflexes.refused.contains_key("mana potion");
            assert_eq!(drinks_again, potions > 0);
            return (Some((now / 60.0, meals)), potions);
        }
        let mut reports = Vec::new();
        for deed in out {
            match deed {
                Deed::Walk(dir) => (here, moved) = (here.step(dir).unwrap(), true),
                Deed::UseItem { item_id: HAM, .. } if ham > 0 => {
                    (ham, meals, fed_until) = (ham - 1, meals + 1, f64::max(fed_until, now) + 360.0);
                }
                Deed::Say(speech) if speech.text() == world.rules.words.trade => {
                    let offer = |item_id, name: &str, buy_price| ShopOffer {
                        item_id,
                        subtype: 0,
                        name: name.into(),
                        weight: 100,
                        buy_price,
                        sell_price: 0,
                    };
                    let wares = vec![offer(HAM, "ham", HAM_PRICE), offer(potion, "mana potion", POTION_PRICE)];
                    reports.push(ot_game::Report::ShopOpen(wares));
                    reports.push(ot_game::Report::ShopGoods { money: gold.into(), sellable: Vec::new() });
                }
                Deed::Say(speech) => {
                    if speech.text() == world.rules.words.farewell {
                        reports.push(ot_game::Report::ShopClose);
                    }
                    let (speaker, text) = ("Rashid".to_string(), "Hello.".to_string());
                    let class = Voice::FromNpc;
                    let (statement_id, level, pos, channel) = (0, 0, None, None);
                    reports.push(ot_game::Report::Speak(Speak {
                        statement_id,
                        speaker,
                        level,
                        class,
                        pos,
                        channel,
                        text,
                    }));
                }
                Deed::ShopBuy { item_id: HAM, amount, .. } => {
                    (ham, gold) = (ham + amount, gold.checked_sub(HAM_PRICE * u32::from(amount)).unwrap());
                    reports.push(ot_game::Report::ShopGoods { money: gold.into(), sellable: Vec::new() });
                }
                Deed::ShopBuy { item_id, amount, .. } if item_id == potion => {
                    let amount = u32::from(amount);
                    (potions, gold) = (potions + amount, gold.checked_sub(POTION_PRICE * amount).unwrap());
                    let bag = &mut world.containers.get_mut(&0).unwrap().items;
                    bag.extend((0..amount).map(|_| ot_game::Item::new(potion)));
                    reports.push(ot_game::Report::ShopGoods { money: gold.into(), sellable: Vec::new() });
                }
                _ => {}
            }
        }
        // The answers are there before the next look.
        let (mut events, soon) = (Vec::new(), now + 0.1);
        for report in reports {
            world.apply(report, soon, &mut events);
        }
        brain.on_events(&world, &events, soon);
    }
    (None, potions)
}

/// Between half of its mana and nearly all of it, food does not press yet.
#[test]
fn a_mage_waits_for_its_mana_only_while_that_comes_back() {
    let (minutes, meals) = waits_for_its_mana(true, 5, 0).expect("it has eaten");
    assert!(minutes > 1.0 && meals > 0, "it set out after {minutes} minutes and {meals} meals");
    let (minutes, meals) = waits_for_its_mana(true, 0, 200).expect("there is a shop");
    assert!(minutes < 15.0 && meals > 0, "it set out after {minutes} minutes and {meals} meals");
    let (minutes, _) = waits_for_its_mana(true, 0, 0).expect("it hunts for the gold that feeds it");
    assert!(minutes < 1.0, "it set out after {minutes} minutes");
    // Without a backpack it buys nothing.
    assert!(waits_for_its_mana(false, 0, 200).is_some(), "nobody waits for what never comes");
}

#[test]
fn a_mage_buys_mana_potions_for_the_hunt_from_what_it_may_spend() {
    use crate::world::tests::{CLUB, ROD};
    let buys = |arms: u16, ham: u8, gold: u32| in_town(arms, true, ham, gold).1;
    assert_eq!(buys(ROD, 8, 2000), 10);
    assert_eq!(buys(ROD, 8, 300), 3, "six tenths of its money are 180 gold");
    assert_eq!(buys(ROD, 8, 90), 0, "a poor one does without");
    // Hungry, with 54 gold to spend after a meal of eight: food comes first.
    assert_eq!(buys(ROD, 0, 196), 0);
    // What only sells mana potions is no way to go for one with a blade.
    let goes = |arms: u16| {
        let potion = world().item_types().id_of("mana potion").unwrap();
        let (brain, mut world) = beside_a_shop(arms, true, 2000, &[(potion, POTION_PRICE)]);
        world.inventory[ot_game::Slot::Belt] = Some(ot_game::Item { id: HAM, subtype: Some(8) });
        let (knowledge, defs) = (&brain.shared.knowledge, &brain.behavior);
        shopping::worth_a_visit(&world, knowledge, &brain.pack, &defs.pack, &defs.reflexes, 1.0)
    };
    assert_eq!((goes(ROD), goes(CLUB)), (true, false));
    // Wherever the files have it buy the one kind, it buys the other.
    for file in ["hunting.toml", "town.toml"] {
        let text = std::fs::read_to_string(format!("{}/../../behavior/{file}", env!("CARGO_MANIFEST_DIR")));
        let text = text.unwrap();
        let mut shops = text.lines().filter(|line| line.contains("shop = [") && line.contains("\"potions\""));
        assert!(shops.all(|line| line.contains("\"mana\"")), "{file}");
    }
}

/// A mage at the snakes, with one of them beside it that strikes, so much mana of 100, and
/// so many mana potions. Its best healing spell costs 30 mana.
fn at_the_snakes(mana: u32, potions: usize) -> (Brain, World) {
    use crate::world::tests::{OLD_SHOE, ROD};
    let (mut brain, mut world) = on_the_way_past(&[], '.');
    brain.shared.vocation = "druid".into();
    // It set out with its mana back, and has something to eat.
    brain.drained = false;
    world.inventory[ot_game::Slot::Belt] = Some(ot_game::Item::new(HAM));
    brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
    crate::world::tests::stand_at(&mut world, Position::new(140, 102, 7));
    world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(ROD));
    world.inventory[ot_game::Slot::Back] = Some(ot_game::Item::new(OLD_SHOE));
    let potion = ot_game::Item::new(world.item_types().id_of("mana potion").unwrap());
    let items = vec![potion; potions];
    world.containers.insert(0, crate::world::Container { capacity: 20, items, ..Default::default() });
    has(&mut world, 200, mana);
    appears(&mut world, RAT, "Snake", Position::new(141, 102, 7));
    (brain, world)
}

fn drinks(brain: &mut Brain, world: &mut World, strikes: bool) -> bool {
    let potion = world.item_types().id_of("mana potion").unwrap();
    (1..6).any(|second| {
        if strikes {
            brain.on_events(world, &[Event::AttackedBy { id: RAT }], f64::from(second));
        }
        let does = does(brain, world, second..second + 1);
        does.iter().any(|deed| matches!(deed, Deed::UseOnCreature { item_id, .. } if *item_id == potion))
    })
}

#[test]
fn a_mage_in_a_fight_on_a_hunt_drinks_when_its_mana_no_longer_pays_for_its_best_healing_spell() {
    let at = |mana: u32| at_the_snakes(mana, 5);
    let (mut brain, mut world) = at(29);
    assert!(drinks(&mut brain, &mut world, true));
    let (mut brain, mut world) = at(30);
    assert!(!drinks(&mut brain, &mut world, true), "not sooner");
    // With nobody at it, it rests.
    let (mut brain, mut world) = at(29);
    world.creatures.remove(&RAT);
    world
        .tiles
        .get_mut(&Position::new(141, 102, 7))
        .unwrap()
        .retain(|e| !matches!(e, crate::world::Entry::Creature(_)));
    assert!(!drinks(&mut brain, &mut world, false));
    // The hunt is over, and it is on its way home.
    let (mut brain, mut world) = at(29);
    brain.trip_over = true;
    assert!(!drinks(&mut brain, &mut world, true));
    // With a blade it has no use for mana.
    let (mut brain, mut world) = at(29);
    world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::CLUB));
    assert!(!drinks(&mut brain, &mut world, true));
    // Nor in the safety of a town.
    let (mut brain, mut world) = at(29);
    crate::world::tests::stand_at(&mut world, Position::new(102, 102, 7));
    appears(&mut world, RAT, "Snake", Position::new(103, 102, 7));
    assert!(!drinks(&mut brain, &mut world, true));
}

#[test]
fn a_mage_drinks_for_its_mana_only_with_the_health_for_another_round_of_blows() {
    // Two snakes at it that take up to 8 each, and no mana for any spell.
    let drinks_with = |health: u32| {
        let (mut brain, mut world) = at_the_snakes(5, 5);
        (world.stats.health, world.stats.max_health) = (health, 20);
        appears(&mut world, RAT + 1, "Snake", Position::new(140, 101, 7));
        brain.on_events(&world, &[0, 1].map(|i| Event::AttackedBy { id: RAT + i }), 1.0);
        drinks(&mut brain, &mut world, false)
    };
    assert!(drinks_with(17));
    assert!(!drinks_with(16), "it may need a health potion next");
}

#[test]
fn a_mage_is_out_of_mana_when_it_has_nothing_left_to_drink() {
    let spent = |potions: usize, refused: bool| {
        let (mut brain, mut world) = at_the_snakes(10, potions);
        if refused {
            brain.reflexes.refused.insert("mana potion".into(), 600.0);
        }
        drinks(&mut brain, &mut world, true);
        brain.spent
    };
    assert!(!spent(5, false), "it hunts on with what it drinks");
    assert!(spent(0, false));
    assert!(spent(5, true), "the server will not let it have them");
}

#[test]
fn a_mage_that_waits_for_its_mana_is_not_asked_along_to_a_hunt() {
    let fit = |mana: u32| {
        let (mut brain, mut world) = back_from_a_flight(crate::world::tests::ROD, true);
        brain.needs.set(needs::Need::Hunt, 0.0);
        brain.can_hunt = true;
        has(&mut world, 200, mana);
        for tick in 0..10 {
            brain.tick(&world, 1.0 + f64::from(tick), &mut Vec::new());
        }
        let bands = brain.shared.bands.borrow();
        bands.mate(brain.shared.owner).expect("the others know of it").fit
    };
    assert!(fit(95));
    assert!(!fit(60));
}
