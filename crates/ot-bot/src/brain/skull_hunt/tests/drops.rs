use super::*;
use crate::brain::pack::Loot;
use crate::world::tests::{DEAD_HUMAN, NUGGET, OLD_SHOE};
use crate::world::Container;
use ot_game::Place;

fn bag(brain: &mut Brain, world: &mut World) {
    Rc::make_mut(&mut brain.behavior).pack.loot =
        Some(Loot { take: vec!["gold nugget".into()], free_ounces: 10, food: 0, worth: None, keep: vec![] });
    brain.pack.bag = Some(0);
    world.inventory[Slot::Back] = Some(Item::new(1));
    world.containers.insert(0, Container { capacity: 10, ..Default::default() });
    world.stats.free_capacity = 10_000;
}

fn fall(world: &mut World) -> Position {
    world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock);
    let ana = world.creatures.get_mut(&ANA).unwrap();
    ana.health_percent = 0;
    ana.visible = false;
    let tile = world.tiles.get_mut(&ana.pos).unwrap();
    tile.retain(|entry| *entry != Entry::Creature(ANA));
    tile.push(Entry::Item(Item::new(DEAD_HUMAN)));
    ana.pos
}

// The server opens the body, accepts the nugget and leaves the shoe.
fn step(brain: &mut Brain, world: &mut World, now: f64) -> Vec<Deed> {
    let out = turn(brain, world, now);
    assert!(!out.contains(&Deed::Attack(ANA)) && !spell(&out) && !rune(&out), "{out:?}");
    for deed in &out {
        match *deed {
            Deed::UseItem { at: Place::Ground { pos, .. }, item_id, index } => {
                assert_eq!((pos, item_id), (world.creatures[&ANA].pos, DEAD_HUMAN));
                let items = vec![Item::new(OLD_SHOE), Item::new(NUGGET)];
                world
                    .containers
                    .insert(index, Container { item: Some(Item::new(item_id)), items, ..Default::default() });
            }
            Deed::MoveThing { from: Place::Held { container, index }, item_id, to, .. } => {
                assert_eq!(to, Place::Worn(Slot::Back));
                assert_ne!(item_id, OLD_SHOE);
                let item = world.containers.get_mut(&container).unwrap().items.remove(usize::from(index));
                world.containers.get_mut(&0).unwrap().items.push(item);
            }
            Deed::CloseContainer(number) => {
                assert_eq!(world.containers.remove(&number).unwrap().items, [Item::new(OLD_SHOE)]);
            }
            _ => {}
        }
    }
    out
}

fn opened(out: &[Deed]) -> bool {
    out.iter().any(|d| matches!(d, Deed::UseItem { item_id: DEAD_HUMAN, .. }))
}

fn took(brain: &Brain, world: &World) -> bool {
    brain.pack.carried(world).contains(&Item::new(NUGGET))
}

/// Everybody who sees it hears of the death.
fn dies(brain: &mut Brain, world: &World, now: f64) {
    brain.on_events(world, &[Event::CreatureHealth { id: ANA, old: 5, new: 0 }], now);
}

#[test]
fn out_hunting_and_on_the_road_it_goes_for_the_drop_before_hiding() {
    for road in [false, true] {
        let (mut brain, mut world) = if road { meeting(Skull::Red) } else { hunter() };
        brain.temper.hunts_marked = 0.0;
        bag(&mut brain, &mut world);
        // The very first blow may be the last.
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        if road {
            world.creatures.get_mut(&ANA).unwrap().pos.x += 2;
            turn(&mut brain, &world, 11.2);
            assert!(brain.skull_hunt.target().is_some());
        }
        let at = fall(&mut world);
        dies(&mut brain, &world, 11.5);
        let out = step(&mut brain, &mut world, 12.0);
        assert!(catch(&out, true) && brain.skull_hunt.target().is_none());
        assert_eq!(brain.status.activity, "looting");
        if road {
            assert_eq!(brain.mover.goal(), Some(at));
            world.pos = at.offset(-1, 0);
        }
        for now in 13..=19 {
            step(&mut brain, &mut world, f64::from(now));
        }
        assert!(took(&brain, &world) && !brain.pack.has_prey());
        assert_eq!(brain.status.activity.contains("keeping out of sight"), !road);
    }
}

#[test]
fn a_friend_who_joined_leaves_the_body_to_the_first() {
    let (mut first, mut world) = joining::leader();
    let (mut second, mut other) = joining::joined(&first, 2);
    bag(&mut first, &mut world);
    bag(&mut second, &mut other);
    // Not even one that takes from real players helps itself here.
    Rc::make_mut(&mut second.behavior).temperaments.steal_from_real_players = true;
    turn(&mut second, &other, 11.5);
    fall(&mut other);
    fall(&mut world);
    dies(&mut second, &other, 11.6);
    dies(&mut first, &world, 11.7);
    for now in 12..=20 {
        assert!(!opened(&step(&mut second, &mut other, f64::from(now))));
        step(&mut first, &mut world, f64::from(now));
    }
    assert!(took(&first, &world) && !took(&second, &other));
}

#[test]
fn nothing_is_its_own_that_falls_after_the_hunt_or_is_somebody_elses() {
    for skull_gone in [true, false] {
        let (mut brain, mut world) = joining::leader();
        bag(&mut brain, &mut world);
        let ana = world.creatures.get_mut(&ANA).unwrap();
        if skull_gone {
            ana.skull = Skull::None;
        } else {
            ana.name = "Eve".into();
        }
        // The hunt and the life end one right after the other, with no turn between.
        brain.on_events(&world, &[], 11.5);
        fall(&mut world);
        dies(&mut brain, &world, 11.6);
        assert!(!brain.pack.has_prey());
        for now in 12..=20 {
            assert!(!opened(&step(&mut brain, &mut world, f64::from(now))));
        }
    }
}

/// Its prey has fallen with a snake at it, and its plan has begun the walk to the ground again.
fn held_up_by_a_snake() -> (Brain, World) {
    let (mut brain, mut world) = hunter();
    let plan = r#"[plan.main]
steps = [{ walk_to = "hunting_ground" }, { hunt = [10, 10] }]"#;
    brain.plans[0] = brain_with(plan, Shared::default()).plans.remove(0);
    bag(&mut brain, &mut world);
    world.creatures.get_mut(&ANA).unwrap().visible = false;
    turn(&mut brain, &world, 8.0);
    turn(&mut brain, &world, 9.0);
    assert!(brain.plan_fights);

    world.creatures.get_mut(&ANA).unwrap().visible = true;
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    assert!(brain.plan_fights);
    snakes_attack(&mut brain, &mut world, 1, 11.2);
    fall(&mut world);
    dies(&mut brain, &world, 11.5);
    assert!(brain.pack.has_prey());

    let out = step(&mut brain, &mut world, 12.0);
    assert!(!brain.plan_fights && brain.status.activity.contains("walk to the hunting ground"));
    assert!(brain.pack.has_prey());
    assert!(!opened(&out) && !took(&brain, &world));
    (brain, world)
}

fn snake_goes(brain: &mut Brain, world: &mut World, now: f64) {
    world.creatures.get_mut(&RAT).unwrap().visible = false;
    brain.on_events(world, &[Event::CreatureGone { id: RAT }], now);
}

#[test]
fn restarting_the_walk_keeps_the_prey_until_the_monster_is_gone() {
    let (mut brain, mut world) = held_up_by_a_snake();
    for now in [13.0, 14.0] {
        assert!(!opened(&step(&mut brain, &mut world, now)) && !took(&brain, &world));
    }
    snake_goes(&mut brain, &mut world, 14.5);
    for now in 15..=22 {
        step(&mut brain, &mut world, f64::from(now));
    }
    assert!(took(&brain, &world) && !brain.pack.has_prey());
}

#[test]
fn after_the_prey_the_plan_sets_out_for_its_ground_again() {
    let (mut brain, mut world) = held_up_by_a_snake();
    let (ground, at) = (world.pos.unwrap(), world.creatures[&ANA].pos);
    assert_eq!(brain.mover.goal(), Some(ground));
    world.pos = at.offset(-6, 0);
    // Another one comes while it is on its way to the prey.
    for now in [12.2, 13.2] {
        snake_goes(&mut brain, &mut world, now);
        step(&mut brain, &mut world, now + 0.3);
        assert_eq!(brain.mover.goal(), Some(at));
        if now < 13.0 {
            brain.plan_fights = true;
            snakes_attack(&mut brain, &mut world, 1, 12.7);
            step(&mut brain, &mut world, 13.0);
            assert_eq!(brain.mover.goal(), Some(ground));
        }
    }
    brain.pack.leave_prey(&mut Vec::new());
    step(&mut brain, &mut world, 14.0);
    assert_eq!(brain.mover.goal(), Some(ground));
    assert!(brain.trip.is_some());
}

#[test]
fn it_leaves_the_prey_beyond_eight_tiles_or_on_another_floor() {
    for walking in [false, true] {
        for (tiles, floor) in [(9, 7), (1, 8)] {
            let (mut brain, mut world) = joining::leader();
            bag(&mut brain, &mut world);
            let at = fall(&mut world);
            dies(&mut brain, &world, 11.5);
            assert!(brain.pack.has_prey());
            if walking {
                world.pos = at.offset(-8, 0);
                step(&mut brain, &mut world, 12.0);
                assert_eq!(brain.mover.goal(), Some(at));
            }
            world.pos = Some(Position::new(at.x - tiles, at.y, floor));
            assert!(!opened(&step(&mut brain, &mut world, 13.0)));
            assert!(!brain.pack.has_prey());
            assert_ne!(brain.mover.goal(), Some(at));
        }
    }
}

#[test]
fn with_something_at_it_the_body_waits_and_with_hunts_off_it_is_let_go() {
    for off in [false, true] {
        let (mut brain, mut world) = joining::leader();
        bag(&mut brain, &mut world);
        fall(&mut world);
        dies(&mut brain, &world, 11.5);
        appears(&mut world, RAT, "Rat", Position::new(114, 100, 7));
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 11.9);
        turn(&mut brain, &world, 12.0);
        assert!(brain.status.activity != "looting" && brain.pack.has_prey());
        // The owner's word counts in the middle of the fight too.
        Rc::make_mut(&mut brain.behavior).hunts.skulls = !off;
        turn(&mut brain, &world, 12.1);
        assert_eq!(brain.pack.has_prey(), !off);
        world.creatures.get_mut(&RAT).unwrap().visible = false;
        brain.on_events(&world, &[Event::CreatureGone { id: RAT }], 12.2);
        for now in 13..=30 {
            step(&mut brain, &mut world, f64::from(now));
        }
        assert_eq!(took(&brain, &world), !off);
        assert!(!brain.pack.has_prey());
    }
}

#[test]
fn ordinary_defence_with_a_body_takes_the_same_turns_and_draws_with_hunts_off() {
    for (may_steal, far) in [(false, false), (true, false), (true, true)] {
        let (mut on, mut world) = meeting(Skull::Yellow);
        let (mut off, _) = meeting(Skull::Yellow);
        Rc::make_mut(&mut off.behavior).hunts.skulls = false;
        for brain in [&mut on, &mut off] {
            bag(brain, &mut world);
            Rc::make_mut(&mut brain.behavior).temperaments.steal_from_real_players = may_steal;
        }
        let mut fought = false;
        let mut looked = false;
        for second in 10..29 {
            let now = f64::from(second);
            if second < 20 {
                for brain in [&mut on, &mut off] {
                    ana_strikes(brain, &world, now);
                }
                // Too far to reach: on the road that is not worth a step.
                world.creatures.get_mut(&ANA).unwrap().pos.x = if far && second > 14 { 118 } else { 116 };
            } else if second == 20 {
                fall(&mut world);
                dies(&mut on, &world, now);
                dies(&mut off, &world, now);
            }
            let out = turn(&mut off, &world, now);
            assert_eq!(out, turn(&mut on, &world, now));
            assert_eq!(on.news(), off.news());
            assert_eq!(on.status.activity, off.status.activity);
            let sample = |mut rng: Rng| [(); 4].map(|_| rng.next_u64());
            assert_eq!(sample(on.rng.clone()), sample(off.rng.clone()));
            assert_eq!(on.reflexes.pace.clone().seconds(0.0), off.reflexes.pace.clone().seconds(0.0));
            fought |= out.contains(&Deed::Attack(ANA));
            looked |= opened(&out);
        }
        assert!(fought);
        assert_eq!(looked, may_steal && !far);
    }
}

const PACK: u16 = 51;
const BAG: u16 = 52;
const CRYSTAL: u16 = 53;
const GEM: u16 = 54;

fn at_the_body() -> (Brain, World) {
    let (mut brain, mut world) = joining::leader();
    bag(&mut brain, &mut world);
    let mut types = world.items().clone();
    for id in [PACK, BAG] {
        types.add(ot_data::ItemType { id, group: ot_data::items::ItemGroup::Container, ..Default::default() });
    }
    types.set_name(PACK, "backpack");
    types.set_name(BAG, "bag");
    types.set_name(CRYSTAL, "crystal coin");
    types.set_name(GEM, "ruby");
    world.set_items_for_tests(Rc::new(types));
    fall(&mut world);
    dies(&mut brain, &world, 11.5);
    turn(&mut brain, &world, 12.0);
    assert!(opened(&turn(&mut brain, &world, 13.0)));
    world.containers.insert(1, window(DEAD_HUMAN, &[OLD_SHOE, PACK]));
    turn(&mut brain, &world, 14.0);
    (brain, world)
}

fn window(id: u16, contents: &[u16]) -> Container {
    let items = contents.iter().copied().map(Item::new).collect();
    Container { item: Some(Item::new(id)), has_parent: id != DEAD_HUMAN, items, ..Default::default() }
}

#[test]
fn the_fighting_step_leaves_an_ordinary_body_but_keeps_the_prey_it_has_open() {
    let (mut brain, world) = at_the_body();
    let mut pack = std::mem::take(&mut brain.pack).with_a_body(world.pos.unwrap(), true);
    let mut out = Vec::new();
    pack.leave_all_but_prey(&mut out);
    assert!(pack.at_prey() && out.is_empty());
    pack.leave_prey(&mut out);
    assert_eq!(out, [Deed::CloseContainer(1)]);
    assert!(!pack.has_bodies());
}

#[test]
fn drawn_away_and_back_it_tries_the_only_backpack_again() {
    let (mut brain, mut world) = at_the_body();
    let asks = Deed::UseItem { at: Place::Held { container: 1, index: 1 }, item_id: PACK, index: 2 };
    assert!(turn(&mut brain, &world, 15.0).contains(&asks));
    world.containers.insert(2, window(PACK, &[NUGGET]));
    turn(&mut brain, &world, 16.0);
    let here = world.pos.unwrap();
    let away = here.offset(-2, 0).unwrap();
    brain.pack.on_events(&[Event::SelfMoved { from: here, to: away }], world.rules, 16.5);
    let body = world.containers.remove(&1).unwrap();
    assert!(turn(&mut brain, &world, 17.0).contains(&Deed::CloseContainer(2)));
    world.containers.remove(&2);
    assert!(opened(&turn(&mut brain, &world, 18.0)));
    world.containers.insert(1, body);
    turn(&mut brain, &world, 19.0);
    assert!(turn(&mut brain, &world, 20.0).contains(&asks));
}

#[test]
fn a_window_answered_just_as_a_fight_starts_is_closed_after_a_long_fight() {
    let (mut brain, mut world) = at_the_body();
    turn(&mut brain, &world, 15.0);
    world.containers.insert(2, window(PACK, &[NUGGET]));
    // During the fight the pack ticks, but looting waits until the job has expired.
    let mut out = Vec::new();
    for now in [16.0, 53.0, 54.0] {
        brain.pack.tick(&world, &brain.shared.knowledge, now, &mut brain.rng, &mut out);
    }
    assert_eq!(out, [Deed::CloseContainer(1), Deed::CloseContainer(2)]);
}

#[test]
fn the_backpack_and_its_bags_are_searched_once_and_only_two_deep() {
    use crate::world::tests::{MANA_POTION, POTION};
    for capacity in [1, 10] {
        let (mut brain, mut world) = at_the_body();
        world.containers.get_mut(&0).unwrap().capacity = capacity;
        let mut town = crate::knowledge::tests::knowledge(&["T....N...........................", ":", ":"]);
        town.runes.clone_from(&brain.shared.knowledge.runes);
        let shop = town.places_of(crate::knowledge::PlaceKind::Shop, world.pos.unwrap())[0].name.clone();
        town.learn_wares(&shop, vec![ot_data::npcs::Ware { item: GEM, charges: 0, pays: 200 }]);
        brain.shared.knowledge = Rc::new(town);
        let defs = Rc::make_mut(&mut brain.behavior);
        let loot = defs.pack.loot.as_mut().unwrap();
        loot.worth = Some(20);
        loot.take.push("crystal coin".into());
        loot.take.push("bag".into());
        if capacity > 1 {
            world.containers.get_mut(&1).unwrap().items.insert(0, Item::new(NUGGET));
        }
        defs.reflexes.heal.as_mut().unwrap().potions = vec!["health potion".into()];
        let mut opened = Vec::new();
        let mut closed = Vec::new();
        for now in 15..=40 {
            for deed in turn(&mut brain, &world, f64::from(now)) {
                match deed {
                    Deed::UseItem { at: Place::Held { container, index }, item_id, index: number } => {
                        assert_eq!(world.containers[&container].items[usize::from(index)].id, item_id);
                        opened.push((container, index));
                        let contents = match (container, index, item_id) {
                            (1, 1, PACK) => window(PACK, &[POTION, MANA_POTION, GEM, CRYSTAL, BAG, BAG]),
                            (2, _, BAG) => window(BAG, &[BAG, 401]),
                            _ => panic!("opened too far"),
                        };
                        assert!(world.containers.insert(number, contents).is_none());
                    }
                    Deed::MoveThing { from: Place::Held { container, index }, item_id, to, .. } => {
                        assert_eq!(to, Place::Worn(Slot::Back));
                        let item = world.containers.get_mut(&container).unwrap().items.remove(usize::from(index));
                        assert_eq!(item.id, item_id);
                        world.containers.get_mut(&0).unwrap().items.push(item);
                    }
                    Deed::CloseContainer(number) => {
                        closed.push(world.containers.remove(&number).unwrap().item.unwrap().id)
                    }
                    _ => {}
                }
            }
            if !brain.pack.has_prey() {
                break;
            }
        }
        let taken: Vec<_> = brain.pack.carried(&world).iter().map(|it| it.id).collect();
        if capacity == 1 {
            assert_eq!(taken, [CRYSTAL]);
        } else {
            assert_eq!(taken, [NUGGET, CRYSTAL, GEM, POTION, 401, 401]);
            assert_eq!(brain.pack.shops.for_sale(GEM), 1);
            assert_eq!(opened, [(1, 1), (2, 1), (2, 2)]);
            assert_eq!(closed, [BAG, BAG, PACK, DEAD_HUMAN]);
        }
        assert_eq!(world.containers.len(), 1);
        let finds: Vec<_> = brain.lasting().into_iter().filter(|s| s.contains("on a fallen player")).collect();
        assert_eq!(finds, ["finds crystal coin on a fallen player"]);
    }
}

#[test]
fn a_missing_or_wrong_answer_leaves_the_other_window_alone() {
    let worn = Container { has_parent: false, ..window(PACK, &[NUGGET]) };
    for wrong in [None, Some(window(BAG, &[NUGGET])), Some(worn)] {
        let (mut brain, mut world) = at_the_body();
        world.inventory[Slot::Back] = Some(Item::new(PACK));
        let out = turn(&mut brain, &world, 15.0);
        assert!(out.iter().any(|d| matches!(d, Deed::UseItem { item_id: PACK, index: 2, .. })));
        let missing = wrong.is_none();
        if let Some(other) = wrong {
            world.containers.insert(2, other);
        }
        let mut closed = Vec::new();
        for now in 16..=20 {
            for deed in turn(&mut brain, &world, f64::from(now)) {
                match deed {
                    Deed::CloseContainer(n) => closed.push(n),
                    Deed::MoveThing { .. } | Deed::UseItem { .. } => panic!("{deed:?}"),
                    _ => {}
                }
            }
            if !brain.pack.has_prey() {
                break;
            }
        }
        assert!(!brain.pack.has_prey());
        assert_eq!(closed, [1]);
        if missing {
            world.containers.insert(2, window(PACK, &[NUGGET]));
            assert!(turn(&mut brain, &world, 21.0).contains(&Deed::CloseContainer(2)));
        }
    }
}

#[test]
fn the_whole_search_has_one_deadline_and_one_capacity_limit() {
    for heavy in [false, true] {
        let (mut brain, mut world) = at_the_body();
        turn(&mut brain, &world, 15.0);
        world.containers.insert(2, window(PACK, &[BAG]));
        turn(&mut brain, &world, 16.0);
        turn(&mut brain, &world, 17.0);
        world.containers.insert(3, window(BAG, &[NUGGET]));
        turn(&mut brain, &world, 18.0);
        if heavy {
            world.stats.free_capacity = 0;
        }
        let out = turn(&mut brain, &world, if heavy { 19.0 } else { 53.0 });
        let closed: Vec<_> = out
            .iter()
            .filter_map(|d| match d {
                Deed::CloseContainer(n) => Some(*n),
                _ => None,
            })
            .collect();
        assert_eq!(closed, [3, 2, 1]);
        assert!(!brain.pack.has_prey());
        assert!(!out.iter().any(|d| matches!(d, Deed::MoveThing { .. })));
    }
}

#[test]
fn a_blow_interrupts_the_search_and_switching_off_closes_both_windows() {
    let (mut brain, mut world) = at_the_body();
    turn(&mut brain, &world, 15.0);
    world.containers.insert(2, window(PACK, &[NUGGET]));
    turn(&mut brain, &world, 16.0);
    appears(&mut world, RAT, "Rat", Position::new(114, 100, 7));
    brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 16.9);
    let out = turn(&mut brain, &world, 17.0);
    assert!(!out.iter().any(|d| matches!(d, Deed::MoveThing { .. })));
    Rc::make_mut(&mut brain.behavior).hunts.skulls = false;
    let out = turn(&mut brain, &world, 17.1);
    assert!(out.contains(&Deed::CloseContainer(2)) && out.contains(&Deed::CloseContainer(1)));
    assert!(!brain.pack.has_prey());
}
