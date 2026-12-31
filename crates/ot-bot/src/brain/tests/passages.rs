use super::helpers::*;
use crate::brain::*;

fn moves(world: &mut World, from: (u16, u16), to: (u16, u16)) {
    let (from, to) = (Position::new(from.0, from.1, 7), Position::new(to.0, to.1, 7));
    world.apply(ot_game::Report::CreatureMove { from, stack_pos: 1, to }, 0.0, &mut Vec::new());
}

#[test]
fn what_stands_in_the_only_way_to_the_hunt_is_fought_unless_it_never_bites() {
    let fights = |foes: &[(&str, u16)], passage: char| {
        let (mut brain, mut world) = on_the_way_past(foes, passage);
        does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT))
    };
    assert!(fights(&[("Snake", 109)], '.'), "there is no other way to where it is going");
    assert!(!fights(&[("Rat", 109)], '.'), "a town's cat has done nobody any harm");
    assert!(!fights(&[("Snake", 109)], ':'), "nothing can be done to it in there");
    let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
    let fire = ot_game::Thing::Item(ot_game::Item::new(crate::world::tests::FIRE));
    let pos = Position::new(109, 102, 7);
    world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing: fire }, 0.0, &mut Vec::new());
    let does = does(&mut brain, &mut world, 1..7);
    assert!(!does.contains(&Deed::Attack(RAT)), "the fire would still be there");
    assert!(!fights(&[("Snake", 109), ("Mystery Beast", 111)], '.'), "it would have both of them at it");
    assert!(fights(&[("Snake", 109), ("Rat", 111)], '.'), "the other one does not count");
}

#[test]
fn on_the_way_home_it_clears_the_passage_unless_the_monster_is_somebody_elses() {
    let fights = |name: &str, player: bool| {
        let (mut brain, mut world) = on_the_way_past(&[], '.');
        crate::world::tests::stand_at(&mut world, Position::new(110, 102, 7));
        brain.trip_over = true;
        brain.gets_out = Some(0.0);
        brain.mover.go(Position::new(105, 102, 7), 0, 0.0);
        appears(&mut world, RAT, name, Position::new(109, 102, 7));
        if player {
            appears(&mut world, ANA, "Ana", Position::new(110, 101, 7));
            world.creatures.get_mut(&RAT).unwrap().health_percent = 60;
        }
        does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT))
    };
    assert!(fights("Snake", false));
    assert!(!fights("Mystery Beast", false), "it is too strong");
    assert!(!fights("Snake", true), "she is fighting it");
}

#[test]
fn what_stands_in_the_only_way_is_left_to_any_player_in_sight() {
    let fights = |x: u16, health: u8| {
        let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
        appears(&mut world, ANA, "Ana", Position::new(x, 101, 7));
        world.creatures.get_mut(&RAT).unwrap().health_percent = health;
        does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT))
    };
    assert!(!fights(110, 100), "she is at that one");
    assert!(!fights(111, 60), "she shoots at it");
    assert!(!fights(111, 100), "it may be hers");
    // She comes when the fight has begun.
    let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
    assert!(does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT)));
    appears(&mut world, ANA, "Ana", Position::new(111, 101, 7));
    does(&mut brain, &mut world, 7..8);
    assert_eq!(brain.reflexes.target(), None);
    // Unless she goes along with the bot.
    let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
    appears(&mut world, ANA, "Ana", Position::new(111, 101, 7));
    does(&mut brain, &mut world, 1..5);
    let hunter = hunting::Hunter { courage: brain.behavior.courage, ..hunting::tests::novice() };
    let (knowledge, mover) = (&brain.shared.knowledge, &brain.mover);
    let eye = clearing::Eye { world: &world, knowledge, mover, hunter: &hunter, now: 5.0 };
    assert_eq!(clearing::Clearing::default().tick(&eye, |name| name == "Ana"), Some(RAT));
}

#[test]
fn it_fights_for_the_way_or_makes_way_and_never_both() {
    let does = |who: &str, player_beside_it: bool| {
        let (mut brain, mut world) = on_the_way_past(&[(who, 109)], '.');
        if player_beside_it {
            appears(&mut world, ANA, "Ana", Position::new(110, 101, 7));
        }
        let fights = does(&mut brain, &mut world, 1..14).contains(&Deed::Attack(RAT));
        (fights, brain.notes.iter().any(|note| note.log.starts_with("steps aside")))
    };
    assert_eq!(does("Snake", false), (true, false));
    assert_eq!(does("Snake", true), (false, true));
    assert_eq!(does("Rat", false), (false, true));
    // Nor while it is after one that strikes from behind a cat.
    let (mut brain, mut world) = on_the_way_past(&[("Rat", 109), ("Snake", 112)], '.');
    for second in 1..20 {
        brain.on_events(&world, &[Event::AttackedBy { id: RAT + 1 }], f64::from(second));
        self::does(&mut brain, &mut world, second..second + 1);
    }
    assert_eq!(brain.reflexes.target(), Some(RAT + 1));
    assert!(!brain.notes.iter().any(|note| note.log.starts_with("steps aside")), "{:?}", brain.notes);
}

#[test]
fn what_never_bites_is_fought_too_when_it_shuts_the_bot_in() {
    // One before it and one behind it: no room to make way.
    let fights = |player: bool, seconds: std::ops::Range<u32>| {
        let (mut brain, mut world) = on_the_way_past(&[], '.');
        crate::world::tests::stand_at(&mut world, Position::new(108, 102, 7));
        appears(&mut world, RAT, "Rat", Position::new(109, 102, 7));
        appears(&mut world, RAT + 1, "Rat", Position::new(107, 102, 7));
        if player {
            appears(&mut world, ANA, "Ana", Position::new(111, 101, 7));
        }
        // Whichever is in the way to where it wants to go by then.
        let does = does(&mut brain, &mut world, seconds);
        let fights = [RAT, RAT + 1].iter().any(|id| does.contains(&Deed::Attack(*id)));
        (fights, format!("{:?}, {does:?}", brain.notes))
    };
    assert!(!fights(false, 1..6).0, "first it waits whether they go");
    let (fought, what) = fights(false, 1..60);
    assert!(fought, "{what}");
    assert!(!fights(true, 1..60).0, "it may be hers");
}

#[test]
fn a_fight_for_the_way_ends_when_the_way_is_open() {
    let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
    assert!(does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT)));
    moves(&mut world, (109, 102), (111, 101));
    let after = does(&mut brain, &mut world, 7..11);
    assert_eq!(brain.reflexes.target(), None);
    assert!(after.contains(&Deed::Attack(0)) && !after.contains(&Deed::Attack(RAT)), "{after:?}");
    assert!(after.iter().any(|deed| matches!(deed, Deed::Walk(_))), "on it goes: {after:?}");
    // One that has struck is another matter.
    let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
    does(&mut brain, &mut world, 1..7);
    moves(&mut world, (109, 102), (111, 101));
    brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 7.0);
    does(&mut brain, &mut world, 7..11);
    assert_eq!(brain.reflexes.target(), Some(RAT));
}

#[test]
fn it_fights_for_one_way_for_two_minutes_in_all_whoever_closes_it() {
    let (brain, mut world) = on_the_way_past(&[], '.');
    let hunter = hunting::Hunter { courage: brain.behavior.courage, ..hunting::tests::novice() };
    let (knowledge, mut mover) = (&brain.shared.knowledge, Mover::new(Rc::clone(&brain.shared.knowledge)));
    let mut clearing = clearing::Clearing::default();
    let mut fights = Vec::new();
    for second in 0..900_u32 {
        // Two of them take turns every five seconds, and one or the other is hurt now and then.
        crate::world::tests::stand_at(&mut world, Position::new(108, 102, 7));
        let id = RAT + second / 5 % 2;
        appears(&mut world, id, "Snake", Position::new(109, 102, 7));
        world.creatures.get_mut(&id).unwrap().health_percent = 100 - (second % 7) as u8;
        if second == 0 {
            mover.go(Position::new(111, 102, 7), 0, 0.0);
            for tick in 0..15 {
                mover.tick(&world, f64::from(tick) * 0.1, &mut Rng::seeded(5), &mut Vec::new());
            }
        }
        let now = f64::from(second);
        let eye = clearing::Eye { world: &world, knowledge, mover: &mover, hunter: &hunter, now };
        if clearing.tick(&eye, |_| false).is_some() {
            fights.push(second);
        }
    }
    assert_eq!(fights, (0..120).chain(719..839).collect::<Vec<u32>>());
}

#[test]
fn a_fight_for_the_way_is_over_when_it_leaves_the_game_or_runs() {
    let begun = || {
        let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
        assert!(does(&mut brain, &mut world, 1..7).contains(&Deed::Attack(RAT)));
        appears(&mut world, ANA, "Ana", Position::new(111, 101, 7));
        (brain, world)
    };
    let (mut brain, world) = begun();
    let mut out = Vec::new();
    brain.leave(&mut out);
    for tick in 0..100 {
        brain.survive(&world, 7.0 + f64::from(tick) * 0.1, &mut out);
    }
    assert!(!out.contains(&Deed::Attack(RAT)), "it may be hers: {out:?}");
    // Dead, it has no enemies left either.
    let (mut brain, world) = begun();
    brain.reflexes.on_events(&[Event::Died], world.rules, 7.0);
    assert!(brain.reflexes.monsters_attacking(&brain.behavior.reflexes, &world, 7.0).is_empty());
    // On the run it is after nobody for the sake of the way.
    let (mut brain, mut world) = on_the_way_past(&[("Snake", 109)], '.');
    does(&mut brain, &mut world, 1..7);
    brain.fleeing = true;
    brain.tick(&world, 7.0, &mut Vec::new());
    assert_eq!(brain.reflexes.target(), None);
}
