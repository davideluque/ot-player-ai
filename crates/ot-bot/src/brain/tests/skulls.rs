use super::helpers::*;
use crate::brain::*;
use ot_game::{Conditions, Skull};

#[test]
fn a_killers_skull_even_on_somebody_already_there_makes_the_careful_leave_quietly() {
    for (mark, colour) in [(Skull::White, "white"), (Skull::Red, "red"), (Skull::Black, "black")] {
        let (mut brain, mut world) = beside_ana(0.1);
        let mut out = Vec::new();
        brain.tick(&world, 1.0, &mut out);
        brain.tick(&world, 7.0, &mut out);
        skull(&mut world, mark);
        brain.tick(&world, 8.0, &mut out);
        brain.tick(&world, 9.4, &mut out);
        assert!(brain.plan_fights && !gave_up(&brain, &world));
        brain.tick(&world, 13.0, &mut out);
        assert!(gave_up(&brain, &world) && !brain.plan_fights);
        assert!(brain.lasting().contains(&format!("leaves because of a player with a {colour} skull")));
        assert!(!out.iter().any(|d| matches!(d, Deed::Attack(_) | Deed::Say(_))));
    }
}

#[test]
fn only_a_nearby_stranger_with_a_public_skull_counts_outside_safety() {
    let marks = [Skull::None, Skull::Yellow, Skull::Green, Skull::Orange, Skull::Other(7)];
    let others = ["safe", "friend", "partner", "party", "bot", "far", "upstairs"];
    for (mark, why) in marks.map(|mark| (mark, "mark")).into_iter().chain(others.map(|why| (Skull::Red, why))) {
        let (mut brain, mut world) = beside_ana(0.1);
        skull(&mut world, mark);
        let ana = world.creatures.get_mut(&ANA).unwrap();
        match why {
            "safe" => world.conditions = Conditions::NONE.with(ot_game::Condition::InProtectionZone),
            "friend" | "partner" => {
                for at in [0.0, 2000.0, 4000.0] {
                    if why == "friend" {
                        brain.shared.people.borrow_mut().helped("Ana", at);
                    } else {
                        brain.shared.people.borrow_mut().hunts_with("Ana", at);
                    }
                }
                assert!(brain.goes_along_with("Ana"));
            }
            "party" => ana.party_shield = ot_game::PartyMark::MemberSharing,
            "bot" => {
                brain.shared.bots.borrow_mut().insert("ana".into());
            }
            "far" => ana.pos = world.pos.unwrap().offset(-8, 0).unwrap(),
            "upstairs" => ana.pos.z -= 1,
            _ => {}
        }
        let mut out = Vec::new();
        for now in [1.0, 7.0] {
            brain.tick(&world, now, &mut out);
        }
        assert!(brain.plan_fights && !gave_up(&brain, &world), "{why}");
        assert!(!out.iter().any(|d| matches!(d, Deed::Attack(_))), "{why}");
    }
}

#[test]
fn a_brave_hunter_stays_unless_hurt_or_outnumbered() {
    for why in ["fit", "hurt", "two"] {
        let (mut brain, mut world) = beside_ana(1.0);
        Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Full;
        brain.temper.attacks = true;
        skull(&mut world, Skull::Red);
        if why == "two" {
            let near = world.pos.unwrap().offset(-3, 0).unwrap();
            appears(&mut world, ANA + 1, "Bea", near);
            world.creatures.get_mut(&(ANA + 1)).unwrap().skull = Skull::White;
        }
        let mut out = Vec::new();
        brain.tick(&world, 1.0, &mut out);
        if why == "hurt" {
            has(&mut world, 60, 100);
        }
        brain.tick(&world, 6.0, &mut out);
        assert_eq!(gave_up(&brain, &world), why != "fit", "{why}");
        assert_eq!(brain.gets_out.is_some(), why == "hurt", "{why}");
        assert_eq!(brain.plan_fights, why == "fit", "{why}");
        assert!(!out.iter().any(|d| matches!(d, Deed::Attack(_) | Deed::Say(_))));
    }
}

#[test]
fn it_finishes_its_monster_and_leaves_the_skulled_player_alone() {
    let (mut brain, mut world) = beside_ana(0.1);
    let near = world.pos.unwrap().offset(1, 0).unwrap();
    appears(&mut world, RAT, "Snake", near);
    skull(&mut world, Skull::White);
    let mut out = Vec::new();
    brain.tick(&world, 1.0, &mut out);
    assert_eq!(brain.reflexes.target(), Some(RAT));
    brain.tick(&world, 6.0, &mut out);
    assert!(gave_up(&brain, &world));
    assert_eq!(brain.reflexes.target(), Some(RAT));
    assert!(!out.contains(&Deed::Attack(ANA)));
}

#[test]
fn the_brave_decide_once_and_run_sooner_only_while_they_see_the_player() {
    for gone in [false, true] {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = 500 }]\n", 8);
        world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::CLUB));
        brain.personality.brave = 1.0;
        skull(&mut world, Skull::Black);
        let mut out = Vec::new();
        brain.tick(&world, 2.0, &mut out);
        brain.tick(&world, 7.0, &mut out);
        // At 30% it would leave if it decided again. A rat makes it run below
        // 25% as usual, or 37.5% when it is on its guard.
        has(&mut world, 60, 100);
        world.creatures.get_mut(&ANA).unwrap().visible = !gone;
        brain.tick(&world, 8.0, &mut out);
        assert!(brain.gets_out.is_none());
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 8.1);
        brain.tick(&world, 8.1, &mut out);
        assert_eq!(brain.fleeing, !gone);
        assert!(!out.contains(&Deed::Attack(ANA)));
    }
}

#[test]
fn a_skull_inside_the_depot_scares_nobody_in_the_street() {
    let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = 500 }]\n", 8);
    brain.personality.brave = 0.1;
    let street = world.creatures[&ANA].pos;
    let depot = Position::new(104, 103, 7);
    assert!(brain.shared.knowledge.is_safe(depot) && !brain.shared.knowledge.is_safe(street));
    skull(&mut world, Skull::Red);
    let mut out = Vec::new();
    for (pos, from, leaves) in [(depot, 2.0, false), (street, 8.0, true)] {
        world.creatures.get_mut(&ANA).unwrap().pos = pos;
        brain.tick(&world, from, &mut out);
        brain.tick(&world, from + 5.1, &mut out);
        assert_eq!(brain.gets_out.is_some(), leaves);
    }
}

#[test]
fn in_town_one_player_cannot_send_it_back_to_safety_twice() {
    let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = 500 }]\n", 8);
    brain.personality.brave = 0.1;
    let street = world.pos;
    let mut out = Vec::new();
    skull(&mut world, Skull::White);
    brain.tick(&world, 2.0, &mut out);
    brain.tick(&world, 7.0, &mut out);
    let shelter = brain.mover.goal().unwrap();
    assert!(brain.shared.knowledge.is_safe(shelter));
    world.pos = Some(shelter);
    world.creatures.get_mut(&ANA).unwrap().visible = false;
    brain.tick(&world, 8.0, &mut out);
    world.pos = street;
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    skull(&mut world, Skull::Red);
    brain.tick(&world, 9.0, &mut out);
    brain.tick(&world, 14.0, &mut out);
    assert!(brain.gets_out.is_none());
    world.creatures.get_mut(&ANA).unwrap().name = "Bea".into();
    brain.tick(&world, 15.0, &mut out);
    brain.tick(&world, 20.0, &mut out);
    assert!(brain.gets_out.is_some(), "another player gets a decision of their own");
    assert!(!out.iter().any(|d| matches!(d, Deed::Attack(_) | Deed::Say(_))));
}
