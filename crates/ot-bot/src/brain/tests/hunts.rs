use super::helpers::*;
use crate::brain::*;
use ot_game::report::PlayerStats;

#[test]
fn only_its_own_prey_counts_when_several_monsters_fall() {
    let (mut brain, mut world) = among_snakes(false);
    Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
    let here = world.pos.unwrap();
    appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
    brain.tick(&world, 1.0, &mut Vec::new());
    assert_eq!(brain.reflexes.target(), Some(RAT));
    appears(&mut world, RAT + 1, "Worm", here.offset(-2, 0).unwrap());
    let mut events = Vec::new();
    for id in [RAT, RAT + 1] {
        world.apply(ot_game::Report::CreatureHealth { id, percent: 0 }, 2.0, &mut events);
    }
    brain.on_events(&world, &events, 2.0);
    assert_eq!(brain.trip_prey, HashSet::from(["snake".into()]));
}

#[test]
fn a_short_fight_counts_even_without_a_kill_but_an_empty_cave_does_not() {
    let (mut brain, mut world) = among_snakes(false);
    Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
    let ground = brain.trip.unwrap();
    let pull = |b: &Brain| b.shared.people.borrow().recent_prey.pull(&b.shared.knowledge.grounds[ground]);
    brain.track_hunt(&world, 0.0);
    brain.trip_over = true;
    brain.track_hunt(&world, 300.0);
    assert_eq!(pull(&brain), 1.0);

    brain.trip_over = false;
    let here = world.pos.unwrap();
    appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
    brain.tick(&world, 301.0, &mut Vec::new());
    assert_eq!(brain.reflexes.target(), Some(RAT));
    let mut events = Vec::new();
    world.apply(ot_game::Report::CreatureHealth { id: RAT, percent: 80 }, 302.0, &mut events);
    brain.on_events(&world, &events, 302.0);
    brain.trip_over = true;
    brain.track_hunt(&world, 303.0);
    assert_eq!(pull(&brain), 0.875);
}

#[test]
fn it_counts_only_what_it_earns_on_each_ground() {
    use pack::tests::{items, COIN};
    let (mut brain, mut world) = among_snakes(false);
    Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
    world.set_items_for_tests(Rc::new(items()));
    let purse = |gold| Some(ot_game::Item { id: COIN, subtype: Some(gold) });
    let first = world.pos.unwrap();
    world.inventory[ot_game::Slot::Belt] = purse(5);
    world.stats.experience = 200;
    brain.track_hunt(&world, 1.0);
    world.stats.experience += 300;
    world.inventory[ot_game::Slot::Belt] = purse(55);
    let k = &brain.shared.knowledge;
    let next = k.grounds.iter().position(|g| k.city_index(g.center) == Some(1)).unwrap();
    let second = k.grounds[next].center;
    brain.trip = Some(next);
    brain.track_hunt(&world, 601.0);
    world.stats.experience += 100;
    crate::world::tests::stand_at(&mut world, second);
    brain.track_hunt(&world, 661.0);
    world.stats.experience += 40;
    brain.trip_over = true;
    brain.track_hunt(&world, 961.0);
    let people = brain.shared.people.borrow();
    let hunts = people.grounds();
    assert_eq!((hunts[&first].experience, hunts[&first].gold), (30.0, 5.0));
    assert_eq!((hunts[&second].experience, hunts[&second].gold), (8.0, 0.0));
    assert_eq!(people.recent_prey.pull(&brain.shared.knowledge.grounds[next]), 0.875, "two visits on one trip");
}

#[test]
fn a_death_does_not_take_away_what_the_hunt_earned() {
    use pack::tests::{items, COIN, SWORD};
    for (ticks, experience) in [(1, 3900), (3, 4100)] {
        let (mut brain, mut world) = among_snakes(false);
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
        world.set_items_for_tests(Rc::new(items()));
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(SWORD));
        let purse = |gold| Some(ot_game::Item { id: COIN, subtype: Some(gold) });
        world.inventory[ot_game::Slot::Belt] = purse(5);
        world.stats.experience = 4000;
        brain.track_hunt(&world, 0.0);
        world.stats.experience += 600;
        world.stats.level = 9;
        brain.track_hunt(&world, 290.0);
        world.inventory[ot_game::Slot::Belt] = purse(55);
        brain.on_events(&world, &[], 295.0);

        // The server takes its share before it tells the bot it died.
        let loss = PlayerStats { experience, level: 8, ..world.stats };
        let mut events = Vec::new();
        world.apply(ot_game::Report::Stats(loss), 296.0, &mut events);
        world.inventory[ot_game::Slot::Belt] = None;
        brain.on_events(&world, &events, 296.0);
        for tick in (1..=ticks).rev() {
            brain.tick(&world, 300.0 - f64::from(tick), &mut Vec::new());
        }
        brain.on_events(&world, &[Event::Died], 300.0);
        let hunts = brain.shared.people.borrow().grounds()[&world.pos.unwrap()];
        assert_eq!((hunts.experience, hunts.gold, hunts.died_level), (120.0, 10.0, 9));
    }
}

#[test]
fn a_short_hunt_on_the_mainland_counts_for_boredom_and_death_but_not_earnings() {
    for island in [false, true] {
        let (mut brain, mut world) = among_snakes(island);
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
        brain.track_hunt(&world, 1.0);
        world.stats.experience += 300;
        brain.on_events(&world, &[Event::Died], 121.0);
        let people = brain.shared.people.borrow();
        assert_eq!(people.recent_prey.pull(&brain.shared.knowledge.grounds[0]), if island { 1.0 } else { 0.875 });
        if island {
            assert!(people.grounds().is_empty());
        } else {
            let hunts = people.grounds()[&world.pos.unwrap()];
            assert_eq!(hunts.died_level, 8);
            assert!(hunts.died_at > 0);
            assert_eq!((hunts.earned_at, hunts.experience, hunts.gold), (0, 0.0, 0.0));
        }
    }
}

#[test]
fn a_death_while_disconnected_does_not_count_against_the_ground() {
    let (mut brain, world) = among_snakes(false);
    Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
    let last = absence::Seen::of(&world).unwrap();
    assert_eq!(brain.ground_at(last.pos), Some(last.pos));
    brain.died_unseen(&last, 1.0);
    assert!(brain.shared.people.borrow().grounds().is_empty());
    assert_eq!(brain.shared.death_place, Some(last.pos));
}

#[test]
fn running_from_a_player_does_not_count_against_the_ground() {
    let (mut brain, mut world, now) = out_hunting();
    let here = world.pos.unwrap();
    has(&mut world, 20, 100);
    appears(&mut world, ANA, "Ana", here.offset(-1, 0).unwrap());
    brain.on_events(&world, &[Event::AttackedBy { id: ANA }], now);
    brain.tick(&world, now, &mut Vec::new());
    assert!(brain.fleeing && brain.reflexes.runs_for_life);
    assert!(brain.shared.people.borrow().grounds().is_empty());
}

#[test]
fn it_remembers_running_for_its_life_but_not_for_lack_of_mana_or_arrows() {
    use crate::world::tests::ROD;
    use ot_game::{Item, Slot};
    for (health, wand) in [(20, false), (200, true), (200, false)] {
        let (mut brain, mut world, now) = out_hunting();
        let here = world.pos.unwrap();
        let center = brain.hunting_ground().unwrap().center;
        if wand {
            world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        }
        if health == 200 {
            world.inventory[Slot::Belt] = None;
        }
        has(&mut world, health, if wand { 0 } else { 100 });
        appears(&mut world, RAT, "Dragon", here.offset(-1, 0).unwrap());
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], now);
        brain.tick(&world, now, &mut Vec::new());
        assert!(brain.fleeing, "health {health}, wand {wand}");
        let hunts = brain.shared.people.borrow().grounds().get(&center).copied().unwrap_or_default();
        assert_eq!(hunts.ran_at > 0, health == 20);
        assert_eq!(hunts.ran_level, if health == 20 { 8 } else { 0 });
        let long_ago = Position::new(1, 1, 7);
        brain.ran_from.push((long_ago, now));
        brain.tick(&world, now + 0.1, &mut Vec::new());
        let mate = brain.shared.bands.borrow().mate(brain.shared.owner).unwrap().clone();
        let shuns = if health == 20 { vec![(center, hunts.ran_at)] } else { Vec::new() };
        assert_eq!(mate.shuns, shuns, "the others know");
        assert!(mate.ran_from.contains(&here) && !mate.ran_from.contains(&long_ago), "{:?}", mate.ran_from);
    }
}

#[test]
fn a_ground_that_soon_drains_a_mage_counts_like_one_it_ran_from() {
    let drained_after = |seconds: f64| {
        let (mut brain, mut world) = back_from_a_flight(crate::world::tests::ROD, false);
        has(&mut world, 200, 100);
        let now = comes_to_its_ground(&mut brain, &mut world, 1.0) + seconds;
        let middle = brain.trip.map(|i| brain.shared.knowledge.grounds[i].center);
        has(&mut world, 200, 10);
        let long_ago = (Position::new(1, 1, 7), now - 1.0);
        brain.ran_from.push(long_ago);
        brain.tick(&world, now, &mut Vec::new());
        assert!(brain.trip_over, "{}", brain.status.activity);
        assert!(brain.ran_from == [long_ago] || !brain.ran_from.contains(&long_ago), "it piles up");
        brain.ran_from.iter().any(|(place, until)| Some(*place) == middle && *until > now)
    };
    assert!(drained_after(90.0));
    assert!(!drained_after(900.0), "a hunt like any other");
}

#[test]
fn a_hunt_that_is_too_much_for_it_says_nothing_about_its_mana() {
    let (mut brain, mut world) = back_from_a_flight(crate::world::tests::ROD, false);
    has(&mut world, 200, 100);
    let now = comes_to_its_ground(&mut brain, &mut world, 1.0) + 90.0;
    // Out of mana, and at the same moment too weak for the place.
    has(&mut world, 10, 10);
    (world.stats.max_health, world.stats.level) = (10, 0);
    brain.next_evaluation = f64::INFINITY;
    brain.tick(&world, now, &mut Vec::new());
    let news = brain.news().join("; ");
    assert!(news.contains("not up to this place any more"), "{news}");
    assert!(brain.trip_over && brain.ran_from.is_empty(), "{:?}", brain.ran_from);
}

#[test]
fn the_other_half_of_a_cave_is_no_way_out_of_it() {
    let last_resort = |tiles: u16| {
        let (mut brain, _, _) = out_hunting_after(|brain| {
            let knowledge = Rc::clone(&brain.shared.knowledge);
            brain.ran_from = knowledge.grounds.iter().map(|ground| (ground.center, 9999.0)).collect();
            brain.ran_from.iter_mut().for_each(|(place, _)| place.y += tiles);
        });
        brain.news().iter().any(|line| line.ends_with(", with nowhere else to go"))
    };
    // Two grounds of one cave on the same floor.
    assert!(last_resort(15));
    assert!(!last_resort(60));
}

#[test]
fn who_leads_goes_where_a_companion_had_a_bad_time_only_with_nowhere_else() {
    use band::Mate;
    let last_resort = |mate: fn(Vec<Position>) -> Mate, says_yes: bool| {
        let (mut brain, _, _) = out_hunting_after(|brain| {
            let grounds = brain.shared.knowledge.grounds.iter().map(|ground| ground.center).collect();
            let (owner, mut bands) = (brain.shared.owner, brain.shared.bands.borrow_mut());
            bands.report(owner + 1, mate(grounds));
            bands.begin(owner, Position::new(102, 102, 7), vec![owner + 1]);
            bands.answer(owner + 1, says_yes);
        });
        brain.news().iter().any(|line| line.ends_with(", with nowhere else to go"))
    };
    let nothing = |_| band::tests::mate("Cat", 200, false, true);
    let shuns = |grounds: Vec<Position>| {
        let shuns = grounds.into_iter().map(|center| (center, 5)).collect();
        Mate { shuns, ..band::tests::mate("Cat", 200, false, true) }
    };
    let ran_from = |ran_from| Mate { ran_from, ..band::tests::mate("Cat", 200, false, true) };
    assert!(!last_resort(nothing, true));
    assert!(last_resort(shuns, true) && last_resort(ran_from, true));
    assert!(!last_resort(shuns, false) && !last_resort(ran_from, false), "it stays at home");
}

#[test]
fn it_says_where_it_goes_hunting_and_when_it_has_no_choice() {
    let told = |prepare: fn(&mut Brain)| {
        let (mut brain, _, _) = out_hunting_after(prepare);
        let ground = brain.shared.knowledge.grounds[brain.trip.unwrap()].center;
        let first = format!("chooses the hunting ground at {}, {}, {} (snake)", ground.x, ground.y, ground.z);
        let story = brain.stories().into_iter().find(|story| story.log.starts_with(first.as_str())).expect("the hunt");
        let why = story.log[first.len()..].to_string();
        let town = brain.shared.knowledge.area(ground).unwrap();
        let event = story.at(None);
        assert_eq!(event.text, format!("hunts snake near {town}{why}"));
        assert_eq!(event.detail, Some(format!("{first}{why}")));
        why
    };
    assert_eq!(told(|_| ()), "");
    let ran_from_all = |brain: &mut Brain| {
        let knowledge = Rc::clone(&brain.shared.knowledge);
        brain.ran_from = knowledge.grounds.iter().map(|ground| (ground.center, 9999.0)).collect();
    };
    assert_eq!(told(ran_from_all), ", with nowhere else to go");
    let went_well = |brain: &mut Brain| {
        let mut people = brain.shared.people.borrow_mut();
        let now = crate::wardrobe::today();
        for ground in &brain.shared.knowledge.grounds {
            let gain = if ground.center.x < 126 { 100.0 } else { 10.0 };
            people.hunted_at(ground.center, |h| h.earned(gain, gain, 0.25, now));
        }
    };
    assert_eq!(told(went_well), ", went well there last time");
}

/// The last arrow is shot, and the bot looks every second at what else there is to do.
#[test]
fn the_way_home_from_a_hunt_outlives_the_last_arrow_and_a_flight() {
    use crate::world::tests::creature;
    let (mut brain, mut world, mut now) = out_hunting();
    let hunt = brain.chooser.current;
    world.inventory[ot_game::Slot::Belt] = None;
    brain.next_evaluation = 0.0;
    for _ in 0..8 {
        brain.tick(&world, now, &mut Vec::new());
        assert!(brain.trip_over && brain.chooser.current == hunt, "at {now}: {}", brain.status.reason);
        now += 1.0;
    }
    // Something nobody knows comes along: it runs, and then goes on home.
    let beside = world.pos.and_then(|here| here.step(ot_game::Direction::East)).unwrap();
    let thing = creature(RAT, "Dragon", true, 0);
    world.apply(ot_game::Report::TileAdd { pos: beside, stack_pos: 1, thing }, now, &mut Vec::new());
    brain.on_events(&world, &[Event::AttackedBy { id: RAT }], now);
    brain.tick(&world, now, &mut Vec::new());
    assert!(brain.fleeing);
    while brain.fleeing && now < 120.0 {
        assert!(brain.trip_over && brain.chooser.current == hunt, "at {now}: {}", brain.status.reason);
        now += 1.0;
        brain.tick(&world, now, &mut Vec::new());
    }
    assert!(!brain.fleeing && brain.trip_over && brain.chooser.current == hunt, "{}", brain.status.reason);
    assert_eq!(brain.status.flights, 0);
}
