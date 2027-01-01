use super::*;
use crate::brain::skull_hunt::tests::joining::{befriend, no_blow};
use ot_game::PartyMark;

const FRIEND: u32 = ANA + 1;
const OTHER: u32 = ANA + 2;

fn leader() -> (Brain, World) {
    let (mut ben, mut world) = ready("Ana");
    ben.shared.name = "Ben".into();
    ben.shared.online.borrow_mut().insert("ben".into());
    ben.shared.bots = Rc::clone(&ben.shared.online);
    Rc::make_mut(&mut ben.behavior).temperaments.lines.lets_get = vec!["lets get {name}".into()];
    world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(39);
    (ben, world)
}

fn friend(ben: &Brain, id: u32, name: &str) -> (Brain, World) {
    let (mut cam, mut view) = ready("Other");
    cam.shared.name = name.into();
    cam.shared.owner = id;
    cam.shared.bands = Rc::clone(&ben.shared.bands);
    cam.shared.online = Rc::clone(&ben.shared.online);
    cam.shared.online.borrow_mut().insert(name.to_lowercase());
    cam.shared.bots = Rc::clone(&ben.shared.bots);
    befriend(&cam, "Ben");
    befriend(ben, name);
    cam.can_hunt = true;
    let rules = Rc::make_mut(&mut cam.behavior);
    rules.company.tongues.push(company::Tongue { yes: vec!["omw".into()], ..Default::default() });
    let foe = view.creatures.get_mut(&ANA).unwrap();
    foe.name = "Ana".into();
    foe.speed = view.rules.walking.speed_at(39);
    appears(&mut view, FRIEND, "Ben", Position::new(117, 100, 7));
    turn(&mut cam, &view, 890.0);
    (cam, view)
}

fn asked(ben: &mut Brain, world: &World, name: &str, now: f64) -> Event {
    let out = turn(ben, world, now);
    assert!(!out.contains(&cast(world, "Ana")));
    let text = "lets get Ana".to_string();
    assert!(out.contains(&Deed::Say(Speech::Private { to: name.into(), text: text.clone() })), "{out:?}");
    Event::Heard { speaker: "Ben".into(), class: ot_game::Voice::Private, text, pos: None, channel: None }
}

fn together() -> ((Brain, World), (Brain, World)) {
    let (mut ben, mut world) = leader();
    let (mut cam, mut view) = friend(&ben, 2, "Cam");
    assert!(!attempt(&mut ben, &mut world).contains(&cast(&world, "Ana")));
    assert_eq!(ben.shared.bands.borrow().question(2), Some(("Ben".into(), world.pos.unwrap())));
    cam.on_events(&view, &[asked(&mut ben, &world, "Cam", 906.0)], 906.0);
    turn(&mut cam, &view, 909.0);
    assert_eq!(cam.company.with(), Some("Ben"));
    let out = turn(&mut cam, &view, 912.0);
    assert!(out.contains(&Deed::Say(Speech::Private { to: "Ben".into(), text: "omw".into() })), "{out:?}");
    assert!(!turn(&mut ben, &world, 912.0).contains(&cast(&world, "Ana")));
    appears(&mut world, FRIEND, "Cam", Position::new(117, 100, 7));
    assert!(turn(&mut ben, &world, 913.0).contains(&Deed::PartyInvite(FRIEND)));
    view.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Inviting;
    assert!(turn(&mut cam, &view, 914.0).contains(&Deed::PartyJoin(FRIEND)));
    view.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
    view.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Leader;
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Leader;
    world.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Member;
    assert!(!turn(&mut cam, &view, 915.0).contains(&cast(&view, "Ana")));
    assert!(turn(&mut ben, &world, 915.0).contains(&cast(&world, "Ana")));
    let bands = ben.shared.bands.borrow();
    assert!(bands.follows(2) && bands.meeting(2).is_none());
    assert_eq!(bands.skull_hunts.on("Ana"), 1);
    assert_eq!(bands.skull_hunts.travelling.len(), 1);
    drop(bands);
    ((ben, world), (cam, view))
}

#[test]
fn no_friend_or_no_answer_is_no_search_for_an_outmatched_bot() {
    for case in [
        "friend",
        "hunted",
        "stranger",
        "offline",
        "busy",
        "hurt",
        "low",
        "floor",
        "asked away",
        "party",
        "no",
        "silent",
    ] {
        let (mut ben, mut world) = leader();
        let (mut cam, mut view) = friend(&ben, 2, "Cam");
        match case {
            "friend" => befriend(&cam, "Ana"),
            "hunted" => cam.shared.people.borrow_mut().hunts_with("Ana", 891.0),
            "stranger" => cam.shared.people = Default::default(),
            "offline" => {
                ben.shared.online.borrow_mut().remove("cam");
            }
            "busy" => view.trading = true,
            "hurt" => view.stats.health -= 1,
            "low" => view.stats.level = 30,
            "floor" => view.pos.as_mut().unwrap().z -= 1,
            "asked away" => cam.company.give_way(view.pos.unwrap(), 891.0),
            "party" => world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member,
            _ => {}
        }
        turn(&mut cam, &view, 892.0);
        assert!(!attempt(&mut ben, &mut world).contains(&cast(&world, "Ana")));
        if matches!(case, "no" | "silent") {
            asked(&mut ben, &world, "Cam", 906.0);
            if case == "no" {
                ben.shared.bands.borrow_mut().answer(2, false);
            }
            assert!(!turn(&mut ben, &world, 1001.0).contains(&cast(&world, "Ana")));
        }
        let bands = ben.shared.bands.borrow();
        assert!(!ben.locating() && !bands.leads(1) && bands.sent_against("Ana") == 0, "{case}");
        assert!(ben.voice.is_idle());
    }
}

#[test]
fn one_in_three_even_when_strong_enough_and_no_second_roll_after_a_no() {
    for ask in [true, false] {
        let (mut ben, mut world) = leader();
        let _cam = friend(&ben, 2, "Cam");
        world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(25);
        report(&mut ben, &mut world, Report::VipLogin(7), 0.0);
        ben.rng = Rng::seeded(
            (0..1000)
                .find(|&seed| {
                    let mut rng = Rng::seeded(seed);
                    rng.unit() < 0.2 && rng.chance(1.0 / 3.0) == ask
                })
                .unwrap(),
        );
        let out = turn(&mut ben, &world, 900.0);
        assert_eq!(ben.shared.bands.borrow().leads(1), ask);
        if ask {
            asked(&mut ben, &world, "Cam", 906.0);
            ben.shared.bands.borrow_mut().answer(2, false);
            Rc::make_mut(&mut ben.behavior).hunts.tracks = 1e-12;
            assert!(turn(&mut ben, &world, 910.0).contains(&cast(&world, "Ana")));
        } else {
            assert!(out.contains(&cast(&world, "Ana")));
        }
    }
}

#[test]
fn only_friends_actually_there_count_and_the_strongest_sets_the_floor() {
    for case in ["gone", "upstairs", "fallen", "too weak", "visitor"] {
        let ((mut ben, mut world), (mut cam, mut view)) = together();
        match case {
            "gone" => world.creatures.get_mut(&FRIEND).unwrap().visible = false,
            "upstairs" => world.creatures.get_mut(&FRIEND).unwrap().pos.z -= 1,
            "fallen" => world.creatures.get_mut(&FRIEND).unwrap().health_percent = 0,
            "too weak" => {
                view.stats.level = 50;
                turn(&mut cam, &view, 915.5);
                world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(22);
            }
            "visitor" => {
                appears(&mut view, OTHER, "Dan", Position::new(118, 100, 7));
                view.creatures.get_mut(&OTHER).unwrap().party_shield = PartyMark::Member;
                cam.on_events(&view, &[], 915.5);
            }
            _ => unreachable!(),
        }
        ben.last_step = 916.0;
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        no_blow(&turn(&mut ben, &world, 916.0));
        no_blow(&turn(&mut ben, &world, 917.0));
        assert!(!ben.locating() && !ben.shared.bands.borrow().leads(1), "{case}");
    }
}

fn fighting() -> ((Brain, World), (Brain, World)) {
    let ((mut ben, mut world), (mut cam, mut view)) = together();
    view.creatures.get_mut(&ANA).unwrap().visible = true;
    assert!(cam.shared.people.borrow().grudge("Ana").is_none());
    cam.last_step = 915.0;
    no_blow(&turn(&mut cam, &view, 915.5));
    no_blow(&turn(&mut cam, &view, 916.5));
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    ben.last_step = 917.0;
    no_blow(&turn(&mut ben, &world, 917.0));
    assert!(turn(&mut ben, &world, 918.0).contains(&Deed::Attack(ANA)));
    cam.last_step = 918.0;
    no_blow(&turn(&mut cam, &view, 918.0));
    cam.rng = willing();
    assert!(turn(&mut cam, &view, 919.0).contains(&Deed::Attack(ANA)));
    ((ben, world), (cam, view))
}

#[test]
fn a_followers_permission_ends_with_the_leader_or_a_change_of_target() {
    for case in ["death", "logout", "another", "friend", "peace", "off", "witness", "safety"] {
        let ((mut ben, world), (mut cam, mut view)) = fighting();
        match case {
            "death" => ben.on_events(&world, &[Event::Died], 919.1),
            "logout" => drop(ben),
            "another" => view.creatures.get_mut(&ANA).unwrap().name = "Dan".into(),
            "friend" => befriend(&cam, "Ana"),
            "peace" => ben.leave_in_peace("Ana", true),
            "off" => Rc::make_mut(&mut cam.behavior).hunts.tracks = 0.0,
            "witness" => appears(&mut view, OTHER, "Dan", Position::new(118, 100, 7)),
            "safety" => view.creatures.get_mut(&ANA).unwrap().pos.x = 114,
            _ => unreachable!(),
        }
        let out = turn(&mut cam, &view, 920.0);
        no_blow(&out);
        assert!(out.contains(&Deed::Attack(0)) && cam.skull_hunt.target().is_none(), "{case} {out:?}");
    }
}

#[test]
fn death_settles_the_leaders_score_and_everybody_observes_the_peace() {
    for follower_first in [true, false] {
        let ((mut ben, mut world), (mut cam, mut view)) = fighting();
        if follower_first {
            view.creatures.get_mut(&ANA).unwrap().health_percent = 0;
            no_blow(&turn(&mut cam, &view, 919.5));
        } else {
            world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        }
        turn(&mut ben, &world, 920.0);
        assert!(ben.shared.people.borrow().grudge("Ana").is_none());
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        turn(&mut ben, &world, 920.5);
        let people = ben.shared.people.borrow();
        assert_eq!(people.moments_with("Ana").filter(|m| m.what == crate::memory::What::Avenged).count(), 1);
        no_blow(&turn(&mut cam, &view, 921.0));
        let bands = cam.shared.bands.borrow();
        assert!(!bands.follows(2) && bands.peace.holds("ANA", 359_199));
        assert_eq!(bands.sent_against("Ana"), 0);
    }
}

#[test]
fn two_friends_and_no_bystander_even_if_they_see_a_skull() {
    let (mut ben, mut world) = leader();
    let mut friends = [friend(&ben, 2, "Cam"), friend(&ben, 3, "Dan")];
    let (mut fourth, mut outside) = friend(&ben, 4, "Eve");
    attempt(&mut ben, &mut world);
    asked(&mut ben, &world, "Cam", 906.0);
    asked(&mut ben, &world, "Dan", 912.0);
    assert!(ben.shared.bands.borrow().question(4).is_none());
    for (id, who, name, x) in [(2, FRIEND, "Cam", 117), (3, OTHER, "Dan", 118)] {
        assert!(ben.shared.bands.borrow_mut().answer(id, true));
        appears(&mut world, who, name, Position::new(x, 100, 7));
        world.creatures.get_mut(&who).unwrap().party_shield = PartyMark::Member;
    }
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Leader;
    assert!(turn(&mut ben, &world, 916.0).contains(&cast(&world, "Ana")));
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    ben.last_step = 917.0;
    turn(&mut ben, &world, 917.0);
    assert!(turn(&mut ben, &world, 918.0).contains(&Deed::Attack(ANA)));
    Rc::make_mut(&mut fourth.behavior).hunts.skulls = true;
    let foe = outside.creatures.get_mut(&ANA).unwrap();
    foe.skull = Skull::Red;
    foe.visible = true;
    fourth.last_step = 918.0;
    turn(&mut fourth, &outside, 918.0);
    fourth.rng = willing();
    no_blow(&turn(&mut fourth, &outside, 919.0));
    assert!(fourth.skull_hunt.meetings["ana"].joining.is_none());
    for (hunter, view) in &mut friends {
        view.creatures.get_mut(&ANA).unwrap().visible = true;
        view.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
        view.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Leader;
        hunter.last_step = 918.0;
        turn(hunter, view, 918.0);
        hunter.rng = willing();
        assert!(turn(hunter, view, 919.0).contains(&Deed::Attack(ANA)));
    }
    assert_eq!(ben.shared.bands.borrow().sent_against("Ana"), 3);
    assert!(!ben.shared.bands.borrow_mut().skull_hunts.take("Ana", 4, true));
}

#[test]
fn off_even_a_willing_friend_changes_no_message_or_draw() {
    let (mut first, mut a) = leader();
    let (mut second, mut b) = leader();
    let _cam = friend(&first, 2, "Cam");
    let _other = friend(&second, 2, "Cam");
    Rc::make_mut(&mut first.behavior).hunts.tracks = 0.0;
    Rc::make_mut(&mut second.behavior).hunts.tracks = 0.0;
    Rc::make_mut(&mut second.behavior).temperaments.lines.lets_get.clear();
    report(&mut first, &mut a, Report::VipLogin(7), 0.0);
    report(&mut second, &mut b, Report::VipLogin(7), 0.0);
    for now in [900.0, 906.0, 912.0, 1001.0] {
        assert_eq!(turn(&mut first, &a, now), turn(&mut second, &b, now));
        assert_eq!(first.news(), second.news());
        assert_eq!(first.rng.clone().next_u64(), second.rng.clone().next_u64());
        assert!(!first.locating() && !first.shared.bands.borrow().leads(1));
    }
}

#[test]
fn the_leader_cannot_keep_fighting_on_the_strength_of_someone_it_lost() {
    let ((mut ben, mut world), (mut cam, view)) = fighting();
    world.creatures.get_mut(&FRIEND).unwrap().visible = false;
    no_blow(&turn(&mut ben, &world, 920.0));
    no_blow(&turn(&mut cam, &view, 920.0));
    assert!(ben.skull_hunt.target().is_none() && cam.skull_hunt.target().is_none());
}

#[test]
fn a_friend_who_left_while_the_question_was_being_typed_gets_no_line() {
    let (mut ben, mut world) = leader();
    let _cam = friend(&ben, 2, "Cam");
    attempt(&mut ben, &mut world);
    assert!(ben.shared.bands.borrow().question(2).is_some());
    ben.shared.online.borrow_mut().remove("cam");
    assert!(!turn(&mut ben, &world, 906.0).iter().any(|d| matches!(d, Deed::Say(_))));
}

#[test]
fn even_another_friends_skull_hunt_cannot_change_the_name() {
    let ((_ben, _world), (mut cam, mut view)) = together();
    befriend(&cam, "Eve");
    cam.shared.online.borrow_mut().insert("eve".into());
    {
        let mut bands = cam.shared.bands.borrow_mut();
        bands.report(3, crate::brain::band::tests::mate("Eve", 40, false, true));
        assert!(bands.skull_hunts.take("Dan", 3, false));
    }
    appears(&mut view, OTHER, "Eve", Position::new(118, 100, 7));
    let foe = view.creatures.get_mut(&ANA).unwrap();
    foe.name = "Dan".into();
    foe.visible = true;
    foe.skull = Skull::Red;
    Rc::make_mut(&mut cam.behavior).hunts.skulls = true;
    cam.last_step = 916.0;
    no_blow(&turn(&mut cam, &view, 916.0));
    cam.rng = willing();
    no_blow(&turn(&mut cam, &view, 917.0));
    assert_eq!(cam.refusals(), ["lets Dan be: in a group"]);
}
