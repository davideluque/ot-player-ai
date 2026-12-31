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
