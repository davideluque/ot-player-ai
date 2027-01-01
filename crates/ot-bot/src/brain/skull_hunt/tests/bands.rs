use super::joining::{befriend, no_blow};
use super::*;
use crate::brain::band::tests::mate;
use ot_game::PartyMark;

const MATE: u32 = ANA + 1;
const VISITOR: u32 = ANA + 2;

fn band(tie: Tie) -> ((Brain, World), (Brain, World)) {
    band_after(tie, |_, _| {})
}

fn band_after(tie: Tie, before: impl FnOnce(&mut Brain, &mut World)) -> ((Brain, World), (Brain, World)) {
    let (mut first, mut world) = meeting(Skull::Red);
    first.on_events(&world, &[], 0.0);
    first.shared.name = "Ben".into();
    let (mut second, mut other) = joining::beside(&first, 2, tie);
    before(&mut second, &mut other);
    let at = world.pos.unwrap();
    appears(&mut world, MATE, "Hunter 2", at.offset(0, 1).unwrap());
    first.shared.bots.borrow_mut().insert("hunter 2".into());
    first.shared.online.borrow_mut().insert("hunter 2".into());
    second.shared.online.borrow_mut().insert("ben".into());
    {
        let mut bands = first.shared.bands.borrow_mut();
        bands.report(1, mate("Ben", 40, false, true));
        bands.begin(1, at, vec![2]);
    }
    let rules = &mut Rc::make_mut(&mut second.behavior).company;
    rules.sociable = (1.0, 1.0);
    rules.tongues.push(company::Tongue::default());
    other.creatures.get_mut(&ANA).unwrap().visible = false;
    let ask = Event::Heard {
        speaker: "Ben".into(),
        class: ot_game::Voice::Private,
        text: "hunt together?".into(),
        pos: None,
        channel: None,
    };
    second.on_events(&other, &[ask], 0.0);
    turn(&mut second, &other, 3.0);
    assert_eq!(second.company.with(), Some("Ben"));
    other.creatures.get_mut(&ANA).unwrap().visible = true;
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Leader;
    world.creatures.get_mut(&MATE).unwrap().party_shield = PartyMark::Member;
    other.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
    other.creatures.get_mut(&MATE).unwrap().party_shield = PartyMark::Leader;
    for seen in [&mut world, &mut other] {
        for id in [ME, MATE] {
            seen.creatures.get_mut(&id).unwrap().skull = Skull::Green;
        }
    }
    first.on_events(&world, &[], 4.0);
    second.on_events(&other, &[], 4.0);
    first.shared.bands.borrow_mut().set_out(1);
    ((first, world), (second, other))
}

fn visitor(world: &mut World, mark: PartyMark) {
    appears(world, VISITOR, "Cam", Position::new(120, 100, 7));
    world.creatures.get_mut(&VISITOR).unwrap().party_shield = mark;
}

#[test]
fn arriving_in_a_party_even_beside_a_bot_blocks_hunting_until_the_shield_goes() {
    for leaves in [false, true] {
        let (mut brain, mut world) = meeting(Skull::Red);
        visitor(&mut world, PartyMark::Leader);
        brain.shared.online.borrow_mut().insert("cam".into());
        world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
        brain.on_events(&world, &[Event::EnteredGame], 0.0);
        if leaves {
            for id in [ME, VISITOR] {
                world.creatures.get_mut(&id).unwrap().party_shield = PartyMark::None;
            }
        }
        assert_eq!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), leaves);
    }
}

#[test]
fn a_players_invitation_outlasts_sight_and_predates_the_band() {
    for mark in [PartyMark::Inviting, PartyMark::Invited] {
        for withdrawn in [false, true] {
            let ((mut first, world), (_second, _)) = band_after(Tie::Friend, |brain, view| {
                visitor(view, mark);
                brain.on_events(view, &[], 0.0);
                view.creatures.get_mut(&VISITOR).unwrap().visible = false;
                brain.on_events(view, &[], 0.0);
                if withdrawn {
                    appears(view, VISITOR + 1, "CAM", Position::new(119, 100, 7));
                    brain.on_events(view, &[], 0.0);
                }
            });
            assert_eq!(decide(&mut first, &world).contains(&Deed::Attack(ANA)), withdrawn);
        }
    }
}

fn shield_report(brain: &mut Brain, world: &mut World, shield: PartyMark, now: f64) {
    let mut events = Vec::new();
    world.begin_frame();
    world.apply(ot_game::Report::CreatureShield { id: VISITOR, shield }, now, &mut events);
    world.end_frame(&mut events);
    brain.on_events(world, &events, now);
}

#[test]
fn a_player_in_the_party_stops_the_whole_band_even_if_only_one_bot_sees_them() {
    for (member, skull) in [(ANA, Skull::Green), (VISITOR, Skull::Green), (ANA, Skull::Orange)] {
        let ((mut first, world), (mut second, mut other)) = band(Tie::Friend);
        assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
        assert!(decide(&mut second, &other).contains(&Deed::Attack(ANA)));
        if member == VISITOR {
            visitor(&mut other, PartyMark::Member);
        }
        let player = other.creatures.get_mut(&member).unwrap();
        player.party_shield = PartyMark::Member;
        player.skull = skull;
        second.on_events(&other, &[], 11.5);
        for (hunter, view) in [(&mut first, &world), (&mut second, &other)] {
            let out = turn(hunter, view, 12.0);
            no_blow(&out);
            assert!(!out.contains(&Deed::Attack(member)));
            assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
            assert_eq!(hunter.skull_hunt.target(), None);
        }
    }
}

#[test]
fn even_an_unknown_creatures_shield_or_invitation_ends_the_hunt() {
    for mark in [PartyMark::Member, PartyMark::Inviting, PartyMark::Invited] {
        let ((mut first, world), (mut mate, mut view)) = band(Tie::Friend);
        assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
        shield_report(&mut mate, &mut view, mark, 11.5);
        let out = turn(&mut first, &world, 12.0);
        no_blow(&out);
        assert!(out.contains(&Deed::Attack(0)));
    }
}

#[test]
fn an_unresolved_invitation_survives_the_frame_even_before_a_band_exists() {
    for cleared in [false, true] {
        let (mut brain, mut world) = meeting(Skull::Red);
        shield_report(&mut brain, &mut world, PartyMark::Inviting, 1.0);
        if cleared {
            shield_report(&mut brain, &mut world, PartyMark::None, 2.0);
        }
        world.begin_frame();
        brain.on_events(&world, &[], 3.0);
        assert_eq!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), cleared);
    }
}

#[test]
fn a_visitors_own_party_does_not_stop_the_leader() {
    let ((mut first, world), (mut mate, mut view)) = band(Tie::Friend);
    let gray = PartyMark::Other(11);
    shield_report(&mut mate, &mut view, gray, 5.0);
    let mut visitor = crate::world::tests::creature(VISITOR, "Cam", true, 0);
    let ot_game::Thing::Creature(block) = &mut visitor else { unreachable!() };
    block.party_shield = gray;
    view.begin_frame();
    let add = ot_game::Report::TileAdd { pos: Position::new(120, 100, 7), stack_pos: 1, thing: visitor };
    let mut events = Vec::new();
    view.apply(add, 6.0, &mut events);
    view.end_frame(&mut events);
    mate.on_events(&view, &events, 6.0);
    shield_report(&mut mate, &mut view, gray, 7.0);
    assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
}

#[test]
fn the_leader_judges_the_fight_alone_and_a_companion_can_join_like_a_friend() {
    for (tie, joins) in [(Tie::Friend, 1.0), (Tie::Stranger, 1.0), (Tie::Stranger, 0.0)] {
        let ((mut first, world), (mut second, other)) = band(tie);
        Rc::make_mut(&mut second.behavior).hunts.joins = joins;
        no_blow(&decide(&mut second, &other));
        assert_eq!(second.refusals(), ["lets Ana be: in a group"]);
        assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
        second.last_step = 12.0;
        no_blow(&turn(&mut second, &other, 12.0));
        second.rng = willing();
        assert_eq!(turn(&mut second, &other, 13.0).contains(&Deed::Attack(ANA)), joins > 0.0);
        assert_eq!(first.shared.bands.borrow().skull_hunts.on("Ana"), if joins > 0.0 { 2 } else { 1 });
    }
    let ((mut first, mut world), (_second, _)) = band(Tie::Friend);
    befriend(&first, "Hunter 2");
    world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(36);
    no_blow(&decide(&mut first, &world));
    assert!(first.refusals()[0].contains("no easy win"));
}

#[test]
fn only_friends_can_join_when_either_party_shield_is_gone() {
    use PartyMark::{Leader, Member, None};

    for tie in [Tie::Stranger, Tie::Friend] {
        let ((mut first, world), (second, mut other)) = band(tie);
        assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
        for (mine, theirs) in [(None, Leader), (Member, None), (None, None)] {
            other.creatures.get_mut(&ME).unwrap().party_shield = mine;
            other.creatures.get_mut(&MATE).unwrap().party_shield = theirs;
            let hunter = friend_hunting(&second.shared, &other, &second.shared.people.borrow(), "ana");
            assert_eq!(hunter, (tie == Tie::Friend).then_some(MATE));
        }
    }
}

#[test]
fn nobody_forgets_the_player_when_the_witness_or_the_player_goes() {
    for mark in [PartyMark::Member, PartyMark::Invited, PartyMark::Inviting] {
        for gone in ["out of sight", "left", "died", "logged out"] {
            let ((mut first, mut world), (mut second, mut other)) = band(Tie::Friend);
            visitor(&mut other, mark);
            if gone == "died" {
                second.on_events(&other, &[Event::Died], 5.0);
            } else {
                second.on_events(&other, &[], 5.0);
                other.creatures.get_mut(&VISITOR).unwrap().visible = false;
                other.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::None;
                second.on_events(&other, &[], 6.0);
                match gone {
                    "left" => first.shared.bands.borrow_mut().leave(2),
                    "logged out" => drop(second),
                    _ => no_blow(&decide(&mut second, &other)),
                }
            }
            // Even the server's party is gone. Only the band remembers.
            world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::None;
            world.creatures.get_mut(&MATE).unwrap().party_shield = PartyMark::None;
            no_blow(&decide(&mut first, &world));
            assert_eq!(first.refusals(), ["lets Ana be: in a group"], "{mark:?} {gone}");
        }
    }
}

#[test]
fn an_invitation_withdrawn_in_one_frame_stops_even_the_joiner_who_moves_first() {
    let ((mut first, world), (mut second, mut other)) = band(Tie::Friend);
    assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
    let (mut third, view) = joining::joined(&first, 3);
    visitor(&mut other, PartyMark::None);
    let mut events = Vec::new();
    other.begin_frame();
    for shield in [PartyMark::Inviting, PartyMark::None] {
        other.apply(ot_game::Report::CreatureShield { id: VISITOR, shield }, 11.5, &mut events);
    }
    other.end_frame(&mut events);
    second.on_events(&other, &events, 11.5);
    for (hunter, view) in [(&mut third, &view), (&mut first, &world)] {
        let out = turn(hunter, view, 12.0);
        no_blow(&out);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
    }
    assert!(first.shared.bands.borrow().peace.holds("Ana", 103_599));
}

#[test]
fn a_companions_friend_old_hunting_partner_or_request_to_leave_stops_everybody() {
    for why in ["friend", "once", "giving way", "place"] {
        for started in [false, true] {
            let ((mut first, world), (mut second, other)) = band(Tie::Friend);
            if started {
                assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
                assert!(decide(&mut second, &other).contains(&Deed::Attack(ANA)));
            }
            let at = other.pos.unwrap();
            match why {
                "friend" => befriend(&second, "Ana"),
                "once" => second.shared.people.borrow_mut().hunts_with("aNA", 0.0),
                "giving way" => second.company.give_way(at, 10.0),
                _ => first.shared.claims.borrow_mut().keep_away_from(at, 2, std::time::Duration::from_secs(60)),
            }
            second.on_events(&other, &[], if started { 11.5 } else { 10.0 });
            if started {
                for (hunter, view) in [(&mut first, &world), (&mut second, &other)] {
                    let out = turn(hunter, view, 12.0);
                    no_blow(&out);
                    assert!(out.contains(&Deed::Attack(0)), "{why} {out:?}");
                }
            } else {
                no_blow(&decide(&mut first, &world));
                let reason = if matches!(why, "friend" | "once") { FRIEND } else { GIVING_WAY };
                assert_eq!(first.refusals(), [format!("lets Ana be: {}", reason.0)]);
            }
        }
    }
}

#[test]
fn even_alone_one_hunt_together_is_enough() {
    for mark in [Skull::None, Skull::Red] {
        let (mut brain, world) = gate_meeting(mark);
        brain.shared.people.borrow_mut().hunts_with("Ana", 0.0);
        let standing = brain.shared.people.borrow().standing("Ana");
        assert_eq!(standing.hunted, 1);
        assert!(!standing.tie.good());
        no_blow(&decide(&mut brain, &world));
    }
}

#[test]
fn grudges_are_solo_even_when_skulls_are_off() {
    for player in [false, true] {
        let ((mut first, mut world), (mut second, mut other)) = band(Tie::Friend);
        if player {
            visitor(&mut other, PartyMark::Member);
        }
        for (brain, view) in [(&mut second, &mut other), (&mut first, &mut world)] {
            let rules = &mut Rc::make_mut(&mut brain.behavior).hunts;
            rules.skulls = false;
            rules.grudges = true;
            brain.shared.people.borrow_mut().wronged_by("Ana");
            view.creatures.get_mut(&ANA).unwrap().skull = Skull::None;
            no_blow(&decide(brain, view));
            assert_eq!(brain.refusals(), ["lets Ana be: in a group"]);
        }
    }
}

#[test]
fn the_follower_gets_time_to_find_the_leader_again_after_a_fight() {
    let ((mut first, world), (mut second, mut other)) = band(Tie::Friend);
    Rc::make_mut(&mut second.behavior).company.wait_for_seconds = 1.0;
    assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
    assert!(decide(&mut second, &other).contains(&Deed::Attack(ANA)));
    assert!(spell(&turn(&mut second, &other, 13.0)));
    other.creatures.get_mut(&MATE).unwrap().visible = false;
    other.creatures.get_mut(&ANA).unwrap().skull = Skull::None;
    no_blow(&turn(&mut second, &other, 14.0));
    assert_eq!(second.company.with(), Some("Ben"));
    assert!(first.shared.bands.borrow().follows(2));
    no_blow(&turn(&mut first, &world, 14.1));
    other.creatures.get_mut(&MATE).unwrap().visible = true;
    turn(&mut second, &other, 14.5);
    assert_eq!(second.company.with(), Some("Ben"));
}

fn follower_hunts(first: &Brain, name: &str) {
    let mut bands = first.shared.bands.borrow_mut();
    assert!(bands.skull_hunts.take(name, 3, false));
    assert!(bands.skull_hunts.take(name, 2, true));
}

#[test]
fn a_waiting_leader_neither_starts_nor_joins_a_hunt() {
    for joins in [false, true] {
        let ((mut first, mut world), (_second, _)) = band(Tie::Friend);
        follower_hunts(&first, if joins { "Ana" } else { "Cam" });
        if joins {
            first.shared.bands.borrow_mut().report(3, mate("Hunter 3", 40, false, true));
            appears(&mut world, VISITOR, "Hunter 3", Position::new(117, 100, 7));
            befriend(&first, "Hunter 3");
        }
        no_blow(&decide(&mut first, &world));
        assert!(!first.shared.bands.borrow().skull_hunts.busy(1));
        assert!(first.refusals().is_empty());
    }
}

#[test]
fn a_careful_leader_walks_to_safety_instead_of_waiting() {
    let ((mut first, mut world), (_second, _)) = band(Tie::Friend);
    follower_hunts(&first, "Cam");
    first.personality.brave = 0.2;
    world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(60);
    no_blow(&decide(&mut first, &world));
    assert!(first.walks_out);
    assert!(first.mover.goal().is_some_and(|at| first.shared.knowledge.is_safe(at)));
    assert!(!first.mover.pauses(11.0));
}

fn start_trip(first: &mut Brain, world: &mut World, minutes: u32) {
    world.creatures.get_mut(&ANA).unwrap().visible = false;
    let mut knowledge = crate::knowledge::Knowledge::default();
    knowledge.grounds.push(crate::brain::hunting::tests::ground(115, 1, 1.0, 1));
    knowledge.learn_foods(&[ot_data::foods::Food { item: 400, filling: 30 }]);
    first.shared.knowledge = Rc::new(knowledge);
    let plan = format!("[plan.main]\nsteps = [{{ hunt = [{minutes}, {minutes}] }}]");
    first.plans[0] = brain_with(&plan, Shared::default()).plans.remove(0);
    first.trip = Some(0);
    turn(first, world, 5.0);
    assert!(first.plan_fights);
}

#[test]
fn the_leader_waits_past_the_usual_timeout_eats_and_goes_on_when_the_hunt_ends() {
    let ((mut first, mut world), (_second, _)) = band(Tie::Friend);
    Rc::make_mut(&mut first.behavior).pack.eat = Some(crate::brain::pack::Eat { every: (5.0, 5.0) });
    world.creatures.get_mut(&MATE).unwrap().visible = false;
    start_trip(&mut first, &mut world, 10);
    assert!(first.looking_back.waiting());
    follower_hunts(&first, "Cam");
    world.inventory[Slot::Belt] = Some(Item::new(400));
    world.stats.mana -= 1;
    let out = turn(&mut first, &world, 70.0);
    assert!(out.iter().any(|d| matches!(d, Deed::UseItem { item_id: 400, .. })));
    assert!(first.mover.pauses(70.0));
    let bands = Rc::clone(&first.shared.bands);
    assert!(bands.borrow_mut().skull_hunts.release("Cam", 3, true));
    turn(&mut first, &world, 71.0);
    assert!(bands.borrow().follows(2));
    world.creatures.get_mut(&MATE).unwrap().visible = true;
    turn(&mut first, &world, 73.0);
    assert!(!first.mover.pauses(73.0));
    assert!(first.next_evaluation > 73.0);
    assert!(first.status.activity.starts_with("go > main"), "{}", first.status.activity);
}

#[test]
fn the_trip_can_end_while_the_follower_is_still_hunting() {
    let ((mut first, mut world), (_second, _)) = band(Tie::Friend);
    start_trip(&mut first, &mut world, 1);
    follower_hunts(&first, "Cam");
    turn(&mut first, &world, 6.0);
    assert!(first.mover.pauses(6.0));
    turn(&mut first, &world, 150.0);
    assert!(first.trip.is_none());
    assert!(!first.shared.bands.borrow().leads(1));
}

#[test]
fn the_leftover_bot_party_can_hunt_and_keeps_trying_to_leave_after_combat() {
    for player in [false, true] {
        let ((mut first, mut world), (mut second, mut other)) = band(Tie::Friend);
        world.creatures.get_mut(&ANA).unwrap().visible = false;
        if player {
            visitor(&mut other, PartyMark::Member);
            second.on_events(&other, &[], 4.5);
        }
        turn(&mut first, &world, 5.0);
        assert!(first.shared.bands.borrow_mut().dissolve(1));
        world.creatures.get_mut(&MATE).unwrap().visible = false;
        world.conditions = Conditions::NONE.with(Condition::InAFight);
        turn(&mut first, &world, 6.0);
        assert!(!turn(&mut first, &world, 9.0).contains(&Deed::PartyLeave));
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        assert_eq!(decide(&mut first, &world).contains(&Deed::Attack(ANA)), !player);
        world.creatures.get_mut(&ANA).unwrap().visible = false;
        assert!(!turn(&mut first, &world, 170.0).contains(&Deed::PartyLeave));
        world.conditions = Conditions::NONE;
        for (now, leaves) in [(171.0, true), (172.0, false), (200.9, false), (201.0, true)] {
            assert_eq!(turn(&mut first, &world, now).contains(&Deed::PartyLeave), leaves);
        }
        world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::None;
        assert!(!turn(&mut first, &world, 232.0).contains(&Deed::PartyLeave));
    }
}

#[test]
fn new_company_waits_for_the_old_shield_to_go_before_joining() {
    let ((_first, _), (mut bot, mut world)) = band(Tie::Friend);
    Rc::make_mut(&mut bot.behavior).hunts.skulls = false;
    Rc::make_mut(&mut bot.behavior).company.tongues[0].come.push("come along".into());
    world.creatures.get_mut(&ANA).unwrap().visible = false;
    world.conditions = Conditions::NONE.with(Condition::InAFight);
    bot.shared.bands.borrow_mut().dissolve(1);
    turn(&mut bot, &world, 5.0);
    assert!(bot.company.with().is_none());
    visitor(&mut world, PartyMark::None);
    let ask = Event::Heard {
        speaker: "Cam".into(),
        class: ot_game::Voice::Private,
        text: "come along".into(),
        pos: None,
        channel: None,
    };
    bot.on_events(&world, &[ask], 6.0);
    assert!(!turn(&mut bot, &world, 9.0).contains(&Deed::PartyLeave));
    assert_eq!(bot.company.with(), Some("Cam"));
    world.creatures.get_mut(&VISITOR).unwrap().party_shield = PartyMark::Inviting;
    world.conditions = Conditions::NONE;
    let out = turn(&mut bot, &world, 12.0);
    assert!(out.contains(&Deed::PartyLeave) && !out.contains(&Deed::PartyJoin(VISITOR)));
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::None;
    assert!(turn(&mut bot, &world, 13.0).contains(&Deed::PartyJoin(VISITOR)));
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
    world.creatures.get_mut(&VISITOR).unwrap().party_shield = PartyMark::Leader;
    assert!(!turn(&mut bot, &world, 45.0).contains(&Deed::PartyLeave));
}

#[test]
fn the_request_counts_before_the_answer_even_when_the_bot_will_stay() {
    let ((mut first, world), (mut second, other)) = band(Tie::Friend);
    let mut knowledge = crate::knowledge::Knowledge::default();
    knowledge.grounds.push(crate::brain::hunting::tests::ground(115, 1, 1.0, 1));
    second.shared.knowledge = Rc::new(knowledge);
    second.shared.bands.borrow_mut().heads_for(1, Some(0));
    let rules = &mut Rc::make_mut(&mut second.behavior).company;
    rules.tongues[0].go_away.push("go away".into());
    rules.stays = 1.0;
    rules.thinks_seconds = (5.0, 5.0);
    let request = Event::Heard {
        speaker: "Cam".into(),
        class: ot_game::Voice::Private,
        text: "go away".into(),
        pos: None,
        channel: None,
    };
    second.on_events(&other, &[request], 9.0);
    assert!(second.company.gives_way(9.0, 20.0));
    no_blow(&decide(&mut first, &world));
    assert_eq!(first.refusals(), ["lets Ana be: giving way"]);
}

#[test]
fn a_follower_cannot_join_through_a_friend_of_the_first_hunter() {
    let ((mut first, world), (mut second, mut other)) = band(Tie::Stranger);
    assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
    let (_third, _) = joining::joined(&first, 3);
    other.creatures.get_mut(&MATE).unwrap().visible = false;
    befriend(&second, "Hunter 3");
    appears(&mut other, VISITOR, "Hunter 3", Position::new(115, 101, 7));
    second.shared.bots.borrow_mut().insert("hunter 3".into());
    no_blow(&decide(&mut second, &other));
    assert_eq!(second.refusals(), ["lets Ana be: in a group"]);
}

#[test]
fn a_shield_by_itself_is_no_proof_and_a_grudge_ends_even_in_a_bot_party() {
    let (mut brain, mut world) = meeting(Skull::Red);
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
    no_blow(&decide(&mut brain, &world));
    assert_eq!(brain.refusals(), ["lets Ana be: in a group"]);

    let (mut brain, mut world) = gate_meeting(Skull::None);
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    visitor(&mut world, PartyMark::Leader);
    brain.shared.online.borrow_mut().insert("cam".into());
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
    let out = turn(&mut brain, &world, 12.0);
    no_blow(&out);
    assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
}

#[test]
fn with_hunts_off_only_warned_and_unwarned_bands_are_compared() {
    let ((mut first, world), (_mate, _)) = band(Tie::Friend);
    let ((mut warned, view), (mut witness, mut other)) = band(Tie::Friend);
    for brain in [&mut first, &mut warned, &mut witness] {
        let rules = &mut Rc::make_mut(&mut brain.behavior).hunts;
        rules.skulls = false;
        rules.grudges = false;
        brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
    }
    visitor(&mut other, PartyMark::Member);
    witness.on_events(&other, &[], 9.0);
    for now in [10.0, 11.0, 12.0, 14.0, 17.0] {
        assert_eq!(turn(&mut first, &world, now), turn(&mut warned, &view, now));
        assert_eq!(first.news(), warned.news());
        assert_eq!(first.status.activity, warned.status.activity);
        assert_eq!(first.rng.clone().next_u64(), warned.rng.clone().next_u64());
        assert_eq!(first.reflexes.pace.clone().seconds(0.0), warned.reflexes.pace.clone().seconds(0.0));
    }
}
