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

fn unknown_level(world: &mut World) -> Position {
    world.rules = crate::brain::looks::tests::with_looks(world);
    let pos = world.creatures.remove(&ANA).unwrap().pos;
    world.tiles.get_mut(&pos).unwrap().retain(|e| !matches!(e, Entry::Creature(ANA)));
    pos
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

fn gather(ben: &mut Brain, world: &mut World, cam: &mut Brain, view: &World) {
    assert!(!attempt(ben, world).contains(&cast(world, "Ana")));
    assert_eq!(ben.shared.bands.borrow().question(2), Some(("Ben".into(), world.pos.unwrap())));
    cam.on_events(view, &[asked(ben, world, "Cam", 906.0)], 906.0);
    turn(cam, view, 909.0);
    assert_eq!(cam.company.with(), Some("Ben"));
    let out = turn(cam, view, 912.0);
    assert!(out.contains(&Deed::Say(Speech::Private { to: "Ben".into(), text: "omw".into() })), "{out:?}");
    assert!(!turn(ben, world, 912.0).contains(&cast(world, "Ana")));
}

fn gathering() -> ((Brain, World), (Brain, World)) {
    let (mut ben, mut world) = leader();
    let (mut cam, view) = friend(&ben, 2, "Cam");
    gather(&mut ben, &mut world, &mut cam, &view);
    appears(&mut world, FRIEND, "Cam", Position::new(117, 100, 7));
    ((ben, world), (cam, view))
}

fn together() -> ((Brain, World), (Brain, World)) {
    let ((mut ben, mut world), (mut cam, mut view)) = gathering();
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
        "no question",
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
            "no question" => Rc::make_mut(&mut ben.behavior).temperaments.lines.lets_get.clear(),
            _ => {}
        }
        turn(&mut cam, &view, 892.0);
        assert!(!attempt(&mut ben, &mut world).contains(&cast(&world, "Ana")));
        if matches!(case, "no" | "silent") {
            let question = asked(&mut ben, &world, "Cam", 906.0);
            if case == "no" {
                cam.spent = true;
                cam.on_events(&view, &[question], 906.0);
                turn(&mut cam, &view, 909.0);
                assert!(cam.company.with().is_none() && ben.shared.bands.borrow().question(2).is_none());
                assert!(!turn(&mut ben, &world, 910.0).contains(&cast(&world, "Ana")));
            } else {
                turn(&mut ben, &world, 999.0);
                assert!(ben.locating());
                assert!(!turn(&mut ben, &world, 1001.0).contains(&cast(&world, "Ana")));
            }
        }
        let bands = ben.shared.bands.borrow();
        assert!(!ben.locating() && !bands.leads(1) && bands.sent_against("Ana") == 0, "{case}");
        assert!(ben.voice.is_idle());
    }
}

fn willing_to_ask(ask: bool) -> Rng {
    let seed = (0..1000).find(|&seed| {
        let mut rng = Rng::seeded(seed);
        rng.unit() < 0.2 && rng.chance(1.0 / 3.0) == ask
    });
    Rng::seeded(seed.unwrap())
}

#[test]
fn one_in_three_even_when_strong_enough_and_no_second_roll_after_a_no() {
    for ask in [true, false] {
        let (mut ben, mut world) = leader();
        let _cam = friend(&ben, 2, "Cam");
        world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(25);
        report(&mut ben, &mut world, Report::VipLogin(7), 0.0);
        ben.rng = willing_to_ask(ask);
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
    for case in ["gone", "upstairs", "fallen", "hurt", "unarmed", "too weak", "visitor"] {
        let ((mut ben, mut world), (mut cam, mut view)) = together();
        match case {
            "gone" => world.creatures.get_mut(&FRIEND).unwrap().visible = false,
            "upstairs" => world.creatures.get_mut(&FRIEND).unwrap().pos.z -= 1,
            "fallen" => world.creatures.get_mut(&FRIEND).unwrap().health_percent = 0,
            "hurt" => world.creatures.get_mut(&FRIEND).unwrap().health_percent = 80,
            "unarmed" => {
                view.inventory[Slot::LeftHand] = None;
                turn(&mut cam, &view, 915.5);
            }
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
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        no_blow(&turn(&mut ben, &world, 916.0));
        no_blow(&turn(&mut ben, &world, 917.0));
        assert!(!ben.locating() && !ben.shared.bands.borrow().leads(1), "{case}");
    }
}

fn thinking() -> ((Brain, World), (Brain, World)) {
    let ((mut ben, mut world), (mut cam, mut view)) = together();
    view.creatures.get_mut(&ANA).unwrap().visible = true;
    assert!(cam.shared.people.borrow().grudge("Ana").is_none());
    no_blow(&turn(&mut cam, &view, 915.5));
    no_blow(&turn(&mut cam, &view, 916.5));
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    no_blow(&turn(&mut ben, &world, 917.0));
    assert!(turn(&mut ben, &world, 918.0).contains(&Deed::Attack(ANA)));
    report(&mut cam, &mut view, Report::CreatureSkull { id: FRIEND, skull: Skull::White }, 918.0);
    no_blow(&turn(&mut cam, &view, 918.0));
    assert_eq!(cam.skull_hunt.thinking("ana"), Some(919.0));
    ((ben, world), (cam, view))
}

fn fighting() -> ((Brain, World), (Brain, World)) {
    let ((ben, world), (mut cam, view)) = thinking();
    cam.rng = willing();
    assert!(turn(&mut cam, &view, 919.0).contains(&Deed::Attack(ANA)));
    ((ben, world), (cam, view))
}

#[test]
fn a_hunt_over_an_old_score_excuses_a_minute_from_the_end_for_both_hunters() {
    let ((mut ben, _), (mut cam, _)) = fighting();
    for hunter in [&mut ben, &mut cam] {
        hunter.finish_skull_hunt(OVER, 920.0);
        let people = hunter.shared.people.borrow();
        assert!(people.picked_on("Ana", 979.0));
        assert!(!people.picked_on("Ana", 980.0));
    }
}

#[test]
fn a_follower_who_missed_the_ending_has_the_same_minute() {
    let ((mut ben, _), (cam, _)) = thinking();
    let shared = cam.shared.clone();
    drop(cam);
    ben.finish_skull_hunt(OVER, 920.0);
    let people = shared.people.borrow();
    assert!(people.picked_on("Ana", 979.0));
    assert!(!people.picked_on("Ana", 980.0));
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
    for ((hunter, view), (name, now)) in friends.iter_mut().zip([("Cam", 906.0), ("Dan", 912.0)]) {
        hunter.on_events(view, &[asked(&mut ben, &world, name, now)], now);
        turn(hunter, view, now + 3.0);
        assert_eq!(hunter.company.with(), Some("Ben"));
        view.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
        if name == "Cam" {
            // Cam sees a fellow member before the leader's invitation changes to a shield.
            appears(view, OTHER, "Dan", Position::new(118, 100, 7));
            view.creatures.get_mut(&OTHER).unwrap().party_shield = PartyMark::Member;
            view.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Inviting;
        } else {
            view.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Leader;
        }
        hunter.on_events(view, &[], now + 3.5);
    }
    assert!(ben.shared.bands.borrow().question(4).is_none());
    for (who, name, x) in [(FRIEND, "Cam", 117), (OTHER, "Dan", 118)] {
        appears(&mut world, who, name, Position::new(x, 100, 7));
        world.creatures.get_mut(&who).unwrap().party_shield = PartyMark::Member;
    }
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Leader;
    assert!(!turn(&mut ben, &world, 915.6).contains(&cast(&world, "Ana")));
    assert!(ben.shared.bands.borrow().meeting(2).is_some());
    let (cam, view) = &mut friends[0];
    view.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Leader;
    cam.on_events(view, &[], 915.8);
    assert!(turn(&mut ben, &world, 916.0).contains(&cast(&world, "Ana")));
    world.creatures.get_mut(&ANA).unwrap().visible = true;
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
        view.creatures.get_mut(&FRIEND).unwrap().skull = Skull::White;
        turn(hunter, view, 918.0);
        hunter.rng = willing();
        assert!(turn(hunter, view, 919.0).contains(&Deed::Attack(ANA)));
    }
    assert_eq!(ben.shared.bands.borrow().sent_against("Ana"), 3);
    // A new name is free of the restriction on joining somebody else's grudge.
    assert!(!ben.shared.bands.borrow_mut().skull_hunts.take("Finn", 4, false));
    for id in [FRIEND, OTHER] {
        world.creatures.get_mut(&id).unwrap().skull = Skull::White;
    }
    turn(&mut ben, &world, 920.0);
    assert!(!ben.skull_hunt.crowded && ben.skull_hunt.target() == Some(ANA));
    ben.finish_skull_hunt(OVER, 921.0);
    assert!(ben.shared.bands.borrow_mut().skull_hunts.take("Finn", 4, false));
}

#[test]
fn with_joining_off_only_a_solo_search_gets_a_roll() {
    for level in [Some(25), Some(39), None] {
        let bot = |tracks| {
            let (mut ben, mut world) = leader();
            let rules = Rc::make_mut(&mut ben.behavior);
            (rules.hunts.joins, rules.hunts.tracks) = (0.0, tracks);
            if let Some(level) = level {
                world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(level);
            } else {
                unknown_level(&mut world);
            }
            (ben, world)
        };
        let (mut ben, mut world) = bot(1.0);
        let goes = level == Some(25);
        assert_eq!(attempt(&mut ben, &mut world).contains(&cast(&world, "Ana")), goes);
        report(&mut ben, &mut world, Report::VipLogin(7), 901.0);
        assert_eq!(ben.locating(), goes);
        // Whoever stays goes on with its plan, and draws just what it would without any search.
        let mut expected = willing();
        if goes {
            expected.unit();
        } else {
            let (mut other, mut its_world) = bot(0.0);
            attempt(&mut other, &mut its_world);
            expected = other.rng.clone();
        }
        assert_eq!(ben.rng.clone().next_u64(), expected.next_u64(), "{level:?}");
    }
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
fn a_friend_must_still_be_able_to_join_at_the_first_and_the_next_blow() {
    for fighting_already in [false, true] {
        for case in ["level", "mana", "healing"] {
            let ((mut ben, mut world), (mut cam, mut view)) = together();
            world.creatures.get_mut(&ANA).unwrap().visible = true;
            if fighting_already {
                turn(&mut ben, &world, 917.0);
                assert!(turn(&mut ben, &world, 918.0).contains(&Deed::Attack(ANA)));
            }
            match case {
                "level" => {
                    // They set out for a level 39. At 55 neither level 40 can join the other.
                    world.rules = crate::brain::looks::tests::with_looks(&world);
                    let text = "You see Ana (Level 55). She is a druid.".into();
                    report(&mut ben, &mut world, Report::TextMessage { class: Notice::Look, text }, 919.5);
                    assert_eq!(world.level("Ana"), Some(55));
                }
                "mana" => view.stats.mana = view.stats.max_mana / 2,
                "healing" => Rc::make_mut(&mut cam.behavior).reflexes.heal = None,
                _ => unreachable!(),
            }
            if case != "level" {
                turn(&mut cam, &view, 919.5);
            }
            if fighting_already {
                assert_eq!(ben.check_chase(&world, &ben.shared.people.borrow(), 920.0), Err(TOO_STRONG), "{case}");
            }
            no_blow(&turn(&mut ben, &world, 920.0));
            no_blow(&turn(&mut ben, &world, 921.0));
            assert!(!ben.locating() && ben.skull_hunt.target().is_none(), "{case}");
        }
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

#[test]
fn a_place_in_the_party_does_not_replace_friendship_over_an_old_score() {
    let ((_ben, _), (cam, view)) = thinking();
    assert!(cam.shared.bands.borrow().joins_score(cam.shared.owner, "ana"));
    assert_eq!(friend_hunting(&cam.shared, &view, &People::default(), "ana"), None);
    assert_eq!(friend_hunting(&cam.shared, &view, &cam.shared.people.borrow(), "ana"), Some(FRIEND));
}

#[test]
fn a_white_skull_needs_both_a_claim_and_a_place_in_this_band() {
    let ((mut ben, mut world), (mut cam, mut view)) = thinking();
    // Cam has a place, but has yet to join the attack.
    world.creatures.get_mut(&FRIEND).unwrap().skull = Skull::White;
    assert_eq!(ben.check_chase(&world, &ben.shared.people.borrow(), 918.5), Err(ANOTHER_SKULL));
    cam.rng = willing();
    assert!(turn(&mut cam, &view, 919.0).contains(&Deed::Attack(ANA)));
    assert_eq!(ben.check_chase(&world, &ben.shared.people.borrow(), 919.0), Ok(ANA));
    ben.shared.online.borrow_mut().remove("cam");
    assert_eq!(ben.check_chase(&world, &ben.shared.people.borrow(), 919.1), Err(ANOTHER_SKULL));
    ben.shared.online.borrow_mut().insert("cam".into());
    appears(&mut view, OTHER, "Dan", Position::new(120, 100, 7));
    view.creatures.get_mut(&OTHER).unwrap().skull = Skull::White;
    assert_eq!(cam.check_chase(&view, &cam.shared.people.borrow(), 920.0), Err(ANOTHER_SKULL));
    no_blow(&turn(&mut cam, &view, 920.0));
    assert!(cam.skull_hunt.target().is_none());
    no_blow(&turn(&mut ben, &world, 921.0));
}

#[test]
fn a_missing_shield_can_wait_only_until_departure_and_a_player_cannot_wait() {
    for visitor in [false, true] {
        let ((mut ben, mut world), (mut cam, mut view)) = gathering();
        world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Leader;
        world.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Member;
        view.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
        assert!(!turn(&mut cam, &view, 914.0).contains(&Deed::PartyLeave));
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        let out = turn(&mut ben, &world, 915.0);
        no_blow(&out);
        assert!(ben.locating() && !out.contains(&cast(&world, "Ana")));
        no_blow(&turn(&mut ben, &world, 916.0));
        assert!(ben.locating());
        assert!(ben.shared.bands.borrow().meeting(2).is_some());
        if visitor {
            appears(&mut view, OTHER, "Dan", Position::new(118, 100, 7));
            view.creatures.get_mut(&OTHER).unwrap().party_shield = PartyMark::Member;
            cam.on_events(&view, &[], 916.5);
        }
        let out = turn(&mut ben, &world, if visitor { 917.0 } else { 1000.0 });
        no_blow(&out);
        assert!(!ben.locating() && !out.contains(&cast(&world, "Ana")));
        assert_eq!(ben.shared.bands.borrow().sent_against("Ana"), 0);
    }
}

#[test]
fn neither_a_new_invitation_at_the_deadline_nor_a_late_join() {
    for invited in [false, true] {
        let ((mut ben, world), (mut cam, mut view)) = gathering();
        if invited {
            assert!(turn(&mut ben, &world, 913.0).contains(&Deed::PartyInvite(FRIEND)));
        }
        assert!(!turn(&mut ben, &world, 1000.0).contains(&Deed::PartyInvite(FRIEND)));
        assert!(!ben.locating() && !ben.shared.bands.borrow().follows(2));
        view.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Inviting;
        assert!(!turn(&mut cam, &view, 1001.0).contains(&Deed::PartyJoin(FRIEND)));
        assert!(cam.company.with().is_none());
    }
}

#[test]
fn putting_off_an_ordinary_gathering_keeps_the_new_question() {
    let (mut ben, mut world) = leader();
    let mut map = crate::knowledge::tests::knowledge(&["T....................................L", ":", ":"]);
    map.learn_spells(&healing_spells());
    // Without its spells it would not go after anybody.
    (map.strikes, map.runes) = (ben.shared.knowledge.strikes.clone(), ben.shared.knowledge.runes.clone());
    ben.shared.knowledge = Rc::new(map);
    ben.mover = crate::mover::Mover::new(Rc::clone(&ben.shared.knowledge));
    let rules = Rc::make_mut(&mut ben.behavior);
    rules.company.tongues.push(company::Tongue::default());
    rules.plans.get_mut("main").unwrap().steps[0].action = crate::brain::data::Action::Gather { minutes: 4.0 };
    ben.plans[0] = tree::Node::build(rules, "main");
    report(&mut ben, &mut world, Report::VipLogin(7), 0.0);
    // Start the old plan before the login is due.
    turn(&mut ben, &world, 1.0);
    assert!(ben.status.activity.contains("looking for company"));
    let _cam = friend(&ben, 2, "Cam");
    ben.rng = willing();
    let mut said = turn(&mut ben, &world, 900.0);
    let question = ben.shared.bands.borrow().question(2);
    let state = (ben.status.activity.clone(), ben.news(), ben.shared.bands.borrow().members(1));
    assert!(question.is_some(), "{said:?} {state:?}");
    for now in 901..=912 {
        said.extend(turn(&mut ben, &world, f64::from(now)));
    }
    let text = "lets get Ana".to_string();
    let lost = format!("{said:?} {state:?} idle {}", ben.voice.is_idle());
    assert!(said.contains(&Deed::Say(Speech::Private { to: "Cam".into(), text })), "{lost}");
}

#[test]
fn an_unknown_player_at_the_edge_has_time_to_step_into_look_range() {
    for nearer in [false, true] {
        let (mut ben, mut world) = leader();
        let to = unknown_level(&mut world);
        assert!(attempt(&mut ben, &mut world).contains(&cast(&world, "Ana")));
        let from = world.pos.unwrap().offset(8, 0).unwrap();
        for dx in 6..=8 {
            world.tiles.insert(world.pos.unwrap().offset(dx, 0).unwrap(), world.tiles[&to].clone());
        }
        appears(&mut world, ANA, "Ana", from);
        for now in [901.0, 914.0] {
            let out = turn(&mut ben, &world, now);
            no_blow(&out);
            assert!(ben.locating() && !out.iter().any(|d| matches!(d, Deed::LookAt { .. })));
        }
        if nearer {
            report(&mut ben, &mut world, Report::CreatureMove { from, stack_pos: 1, to }, 919.1);
            no_blow(&turn(&mut ben, &world, 919.2));
            let out = turn(&mut ben, &world, 920.2);
            no_blow(&out);
            assert!(out.iter().any(|d| matches!(d, Deed::LookAt { .. })));
            let text = "You see Ana (Level 25). She is a druid.".into();
            report(&mut ben, &mut world, Report::TextMessage { class: Notice::Look, text }, 920.3);
            assert!(turn(&mut ben, &world, 920.5).contains(&Deed::Attack(ANA)));
        } else {
            no_blow(&turn(&mut ben, &world, 921.0));
        }
        assert!(!ben.locating());
    }
}

#[test]
fn an_unknown_level_needs_a_look_before_any_blow_and_invites_nobody() {
    for level in [Some(25), Some(10), Some(39), None] {
        let (mut ben, mut world) = leader();
        let _cam = friend(&ben, 2, "Cam");
        let pos = unknown_level(&mut world);
        report(&mut ben, &mut world, Report::VipLogin(7), 0.0);
        ben.rng = willing_to_ask(true);
        assert!(turn(&mut ben, &world, 900.0).contains(&cast(&world, "Ana")));
        assert!(ben.shared.bands.borrow().question(2).is_none());
        appears(&mut world, ANA, "Ana", pos);
        // Even a misleadingly slow walk must wait for the answer.
        let speed = if level == Some(25) { 10 } else { 25 };
        world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(speed);
        no_blow(&turn(&mut ben, &world, 901.0));
        let out = turn(&mut ben, &world, 902.0);
        no_blow(&out);
        assert!(out.iter().any(|d| matches!(d, Deed::LookAt { .. })));
        if let Some(level) = level {
            let text = format!("You see Ana (Level {level}). She is a druid.");
            report(&mut ben, &mut world, Report::TextMessage { class: Notice::Look, text }, 902.1);
        }
        let out = turn(&mut ben, &world, 905.1);
        if level == Some(25) {
            assert!(out.contains(&Deed::Attack(ANA)));
        } else {
            no_blow(&out);
            no_blow(&turn(&mut ben, &world, 910.0));
        }
        assert!(!ben.locating());
    }
}

#[test]
fn the_players_replies_are_no_wrong_even_to_a_follower_who_never_struck() {
    use crate::brain::talk::channel::Kind as News;
    for declined in [false, true] {
        for fatal in [false, true] {
            let ((mut ben, _world), (mut cam, mut view)) = thinking();
            with_world_chat(&mut view);
            if declined {
                Rc::make_mut(&mut cam.behavior).hunts.joins = 1e-12;
                cam.rng = Rng::seeded(35);
                no_blow(&turn(&mut cam, &view, 919.0));
                assert!(cam.skull_hunt.meetings["ana"].declined);
            }
            assert!(cam.skull_hunt.target().is_none());
            let first = if declined { 919.1 } else { 918.1 };
            for now in [first, first + 1.0] {
                ana_strikes(&mut cam, &view, now);
                assert!(cam.reflexes.players_attacking(&view, now).contains(&ANA));
                assert_ne!(
                    cam.shared.people.borrow_mut().take_news(now).map(|(story, _)| story.kind()),
                    Some(News::Hit)
                );
                // Give self-defence a yes on the second blow, after the claim is gone.
                cam.temper.fights_back = 1.0;
                cam.rng = willing();
                turn(&mut cam, &view, now);
                assert!(cam.shared.bands.borrow().calls.is_empty());
                if now == first {
                    ben.finish_skull_hunt(OVER, now + 0.1);
                    assert_eq!(cam.shared.bands.borrow().sent_against("Ana"), 0);
                }
            }
            assert!(cam.reflexes.went_on(ANA) && cam.duels.needs_help().is_some());
            if fatal {
                cam.on_events(&view, &[Event::Died], first + 1.1);
            }
            let mut people = cam.shared.people.borrow_mut();
            assert_eq!(people.standing("Ana").hurt, 0);
            assert!(people.grudge("Ana").is_none());
            assert!(!matches!(
                people.take_news(first + 1.2).map(|(story, _)| story.kind()),
                Some(News::Hit | News::Fell)
            ));
            assert!(cam.shared.bands.borrow().calls.is_empty());
        }
    }
}

/// Armour stops the blow: the bot sees only the black square, and no damage.
fn a_blocked_reply_is_no_wrong(brain: &mut Brain, world: &World, now: f64) {
    let before = brain.shared.people.borrow().standing("Ana");
    brain.on_events(world, &[Event::AttackedBy { id: ANA }], now);
    assert!(brain.reflexes.players_attacking(world, now).contains(&ANA));
    turn(brain, world, now + 0.1);
    brain.on_events(world, &[Event::Died], now + 0.2);
    let after = brain.shared.people.borrow().standing("Ana");
    assert_eq!((after.hurt, after.killed), (before.hurt, before.killed));
}

#[test]
fn a_blocked_reply_is_no_wrong_to_leader_follower_or_hunter() {
    let ((mut ben, world), (mut cam, view)) = thinking();
    // The friend has not struck, and has no reason of its own to dislike Ana.
    a_blocked_reply_is_no_wrong(&mut cam, &view, 918.5);
    assert!(cam.shared.people.borrow().grudge("Ana").is_none());
    a_blocked_reply_is_no_wrong(&mut ben, &world, 919.0);

    let (mut brain, world) = meeting(Skull::Red);
    Rc::make_mut(&mut brain.behavior).hunts.joins = 0.0;
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    a_blocked_reply_is_no_wrong(&mut brain, &world, 12.0);
}

#[test]
fn a_blow_while_gathering_is_the_players_own_doing() {
    let ((mut ben, mut world), (mut cam, mut view)) = gathering();
    with_world_chat(&mut view);
    world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Leader;
    world.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Member;
    view.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member;
    view.creatures.get_mut(&FRIEND).unwrap().party_shield = PartyMark::Leader;
    view.creatures.get_mut(&ANA).unwrap().visible = true;
    ana_strikes(&mut cam, &view, 913.0);
    let news = cam.shared.people.borrow_mut().take_news(913.0).unwrap().0;
    assert_eq!(news.kind(), crate::brain::talk::channel::Kind::Hit);
    // Ben sets out between the blow and Cam's turn.
    assert!(turn(&mut ben, &world, 914.0).contains(&cast(&world, "Ana")));
    turn(&mut cam, &view, 915.0);
    let people = cam.shared.people.borrow();
    assert!(!people.picked_on("Ana", 913.0));
    assert!(people.picked_on("Ana", 915.0));
    assert!(people.standing("Ana").hurt > 0);
}

#[test]
fn the_leader_is_not_yet_provoking_anyone_while_gathering() {
    let ((mut ben, mut world), _cam) = gathering();
    with_world_chat(&mut world);
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    ana_strikes(&mut ben, &world, 913.0);
    let mut people = ben.shared.people.borrow_mut();
    assert!(!people.picked_on("Ana", 913.0));
    assert_eq!(people.take_news(913.0).unwrap().0.kind(), crate::brain::talk::channel::Kind::Hit);
}

#[test]
fn a_follower_can_first_see_the_player_after_the_fight_ends() {
    for ending in ["death", "disconnect", "break off", "expired", "never struck"] {
        let ((mut ben, mut world), (mut cam, mut view)) = together();
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        turn(&mut ben, &world, 917.0);
        if ending != "never struck" {
            assert!(turn(&mut ben, &world, 918.0).contains(&Deed::Attack(ANA)));
        }
        match ending {
            "death" => ben.on_events(&world, &[Event::Died], 918.5),
            "disconnect" => drop(ben),
            "never struck" => ben.end_search(OVER),
            _ => ben.finish_skull_hunt(OVER, 918.5),
        }
        assert!(!cam.shared.bands.borrow().follows(2));
        let ended = if ending == "disconnect" { 918.0 } else { 918.5 };
        let at = ended + LAST_BLOWS - if ending == "expired" { 0.0 } else { 1.0 };
        with_world_chat(&mut view);
        view.creatures.get_mut(&ANA).unwrap().visible = true;
        ana_strikes(&mut cam, &view, at);
        let reply = !matches!(ending, "expired" | "never struck");
        assert_eq!(cam.shared.people.borrow_mut().take_news(at).is_none(), reply, "{ending}");
        turn(&mut cam, &view, at + 1.0);
        assert_eq!(cam.shared.people.borrow().standing("Ana").hurt == 0, reply, "{ending}");
    }
}

#[test]
fn a_follower_recognises_every_player_of_the_last_hunts() {
    let ((mut ben, mut world), (mut cam, mut view)) = together();
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    turn(&mut ben, &world, 917.0);
    assert!(turn(&mut ben, &world, 918.0).contains(&Deed::Attack(ANA)));
    ben.finish_skull_hunt(OVER, 918.5);
    {
        // An earlier hunt with another leader.
        let claims = &mut ben.shared.bands.borrow_mut().skull_hunts;
        claims.start_replies("dan", 910.0);
        claims.replies.get_mut("dan").unwrap().followers.push(2);
        claims.end_replies("dan", 918.0, false);
    }
    with_world_chat(&mut view);
    view.creatures.get_mut(&ANA).unwrap().visible = true;
    appears(&mut view, OTHER, "Dan", Position::new(118, 100, 7));
    ana_strikes(&mut cam, &view, 925.0);
    let mut people = cam.shared.people.borrow_mut();
    assert!(people.picked_on("Ana", 925.0) && people.picked_on("Dan", 925.0));
    assert!(people.take_news(925.0).is_none());
}

#[test]
fn a_reply_in_the_first_frame_is_excused_once() {
    let ((mut ben, mut world), (mut cam, mut view)) = together();
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    turn(&mut ben, &world, 917.0);
    assert!(turn(&mut ben, &world, 918.0).contains(&Deed::Attack(ANA)));
    with_world_chat(&mut view);
    view.creatures.get_mut(&ANA).unwrap().visible = true;
    ana_strikes(&mut cam, &view, 919.0);
    assert!(cam.shared.people.borrow_mut().take_news(919.0).is_none());
    turn(&mut cam, &view, 920.0);
    ben.finish_skull_hunt(OVER, 921.0);
    let people = cam.shared.people.borrow();
    assert_eq!(people.standing("Ana").hurt, 0);
    assert!(people.picked_on("Ana", 920.0));
    assert!(!people.picked_on("Ana", 921.0 + LAST_BLOWS));
}

#[test]
fn waiting_for_a_straggler_does_not_time_out_the_walk() {
    let ((mut ben, mut world), (_cam, _view)) = together();
    // A distant answer leaves time for a walk before the next cast.
    ben.on_events(&world, &[answer(&world, "Ana", true)], 916.0);
    let goal = world.pos.unwrap().offset(1, 0).unwrap();
    report(&mut ben, &mut world, Report::TileRemove { pos: goal, stack_pos: 1 }, 916.0);
    ben.mover.go(goal, 0, 916.0);
    world.creatures.get_mut(&FRIEND).unwrap().visible = false;
    for now in [916.0, 946.0] {
        let out = turn(&mut ben, &world, now);
        assert!(!out.iter().any(|d| matches!(d, Deed::Walk(_))));
        assert!(ben.mover.pauses(now) && ben.mover.goal() == Some(goal));
    }
    world.creatures.get_mut(&FRIEND).unwrap().visible = true;
    assert!(turn(&mut ben, &world, 947.0).iter().any(|d| matches!(d, Deed::Walk(_))));
    assert!(ben.locating());
}

fn frame(brain: &mut Brain, world: &mut World, now: f64, reports: impl IntoIterator<Item = Report>) {
    let mut events = Vec::new();
    brain.begin_frame(world);
    for msg in reports {
        world.apply(msg, now, &mut events);
    }
    world.end_frame(&mut events);
    brain.on_events(world, &events, now);
}

// Apply the server's acknowledgement to the walker and the same step to the other bot.
fn walk(brain: &mut Brain, world: &mut World, other: &mut Brain, view: &mut World, now: f64) -> bool {
    let out = turn(brain, world, now);
    no_blow(&out);
    let Some(dir) = out.iter().find_map(|d| if let Deed::Walk(dir) = d { Some(*dir) } else { None }) else {
        return false;
    };
    let from = world.pos.unwrap();
    let to = from.step(dir).unwrap();
    let step = || Report::CreatureMove { from, stack_pos: 1, to };
    frame(brain, world, now, [step(), Report::MapStrip { center: to, tiles: Vec::new() }]);
    frame(other, view, now, [step()]);
    assert_eq!(world.me().unwrap().pos, to);
    assert_eq!(view.creatures[&FRIEND].pos, to);
    true
}

#[test]
fn from_login_to_two_blows_and_back_to_their_own_plans() {
    let (mut ben, mut world) = leader();
    let (mut cam, mut view) = friend(&ben, 2, "Cam");
    know_road(&mut ben, &mut world, 60, &[122]);
    cam.shared.knowledge = Rc::clone(&ben.shared.knowledge);
    cam.mover = crate::mover::Mover::new(Rc::clone(&cam.shared.knowledge));
    stand_at(&mut view, Position::new(115, 101, 7));
    view.creatures.get_mut(&ME).unwrap().speed = view.rules.walking.speed_at(40);
    appears(&mut view, FRIEND, "Ben", world.pos.unwrap());
    for bot in [&mut ben, &mut cam] {
        Rc::make_mut(&mut bot.behavior).company.skull_seconds = company::CompanyDefs::default().skull_seconds;
        bot.reflexes.pace = pace::Pace::of(&bot.personality, u64::from(bot.shared.owner));
    }
    gather(&mut ben, &mut world, &mut cam, &view);
    appears(&mut world, FRIEND, "Cam", view.pos.unwrap());
    assert!(turn(&mut ben, &world, 913.0).contains(&Deed::PartyInvite(FRIEND)));
    let shield = |id, shield| Report::CreatureShield { id, shield };
    frame(&mut cam, &mut view, 914.0, [shield(FRIEND, PartyMark::Inviting)]);
    assert!(turn(&mut cam, &view, 914.0).contains(&Deed::PartyJoin(FRIEND)));
    frame(&mut ben, &mut world, 914.5, [shield(FRIEND, PartyMark::Invited)]);
    frame(&mut ben, &mut world, 915.0, [shield(ME, PartyMark::Leader)]);
    assert!(!turn(&mut ben, &world, 915.0).contains(&cast(&world, "Ana")));
    frame(&mut cam, &mut view, 915.5, [shield(ME, PartyMark::Member)]);
    turn(&mut cam, &view, 915.5);
    frame(&mut ben, &mut world, 916.0, [shield(FRIEND, PartyMark::Member)]);
    assert!(!turn(&mut ben, &world, 916.0).contains(&cast(&world, "Ana")));
    assert!(ben.locating() && ben.shared.bands.borrow().meeting(2).is_some());
    frame(&mut cam, &mut view, 916.5, [shield(FRIEND, PartyMark::Leader)]);
    turn(&mut cam, &view, 916.5);
    assert!(turn(&mut ben, &world, 917.0).contains(&cast(&world, "Ana")));
    let Event::Message { class, text } = answer(&world, "Ana", false) else { unreachable!() };
    frame(&mut ben, &mut world, 917.5, [Report::TextMessage { class, text }]);
    // The next stretch of the road, which these small worlds do not show by themselves.
    for (bot, w) in [(&mut ben, &mut world), (&mut cam, &mut view)] {
        let road = (121..=123).flat_map(|x| [100, 101].map(|y| Position::new(x, y, 7)));
        let things = || vec![ot_game::Thing::Item(ot_game::Item::new(crate::world::tests::GROUND))];
        let tiles = road.map(|pos| ot_game::report::TileData { pos, things: things() }).collect();
        let center = w.pos.unwrap();
        frame(bot, w, 917.5, [Report::MapStrip { center, tiles }]);
    }
    let mut steps = 0;
    for second in 918..927 {
        let now = f64::from(second);
        let moved = walk(&mut ben, &mut world, &mut cam, &mut view, now);
        let way = (world.pos, view.pos, ben.mover.goal(), ben.mover.state());
        assert_eq!(moved, second < 925, "{second}: {way:?}");
        steps += usize::from(walk(&mut cam, &mut view, &mut ben, &mut world, now + 0.5));
    }
    assert_eq!(world.pos, Some(Position::new(122, 100, 7)));
    assert!(steps >= 3 && world.pos.unwrap().distance(view.pos.unwrap()) <= 2);
    // Plain view, no passage. Only Ben has witnessed the login.
    for w in [&mut world, &mut view] {
        appears(w, ANA, "Ana", Position::new(121, 100, 7));
        w.creatures.get_mut(&ANA).unwrap().speed = w.rules.walking.speed_at(39);
    }
    let mut began = None;
    let mut joined = false;
    for half in 0..=62 {
        let now = 928.0 + f64::from(half) / 2.0;
        if turn(&mut ben, &world, now).contains(&Deed::Attack(ANA)) {
            assert!((929.5..=933.0).contains(&now));
            began = Some(now);
            frame(&mut ben, &mut world, now, [Report::CreatureSkull { id: ME, skull: Skull::White }]);
            frame(&mut cam, &mut view, now, [Report::CreatureSkull { id: FRIEND, skull: Skull::White }]);
        }
        if now == 958.0 {
            cam.rng = willing();
        }
        let out = turn(&mut cam, &view, now);
        if out.contains(&Deed::Attack(ANA)) {
            assert!(now >= 958.0 && now >= began.unwrap() + 1.5);
            joined = true;
            break;
        }
        no_blow(&out);
    }
    assert!(joined);
    assert_eq!(ben.shared.bands.borrow().sent_against("Ana"), 2);
    world.creatures.get_mut(&ANA).unwrap().visible = false;
    let mut left = [false; 2];
    for second in 960..=966 {
        for (i, (bot, w)) in [(&mut ben, &mut world), (&mut cam, &mut view)].into_iter().enumerate() {
            let out = turn(bot, w, f64::from(second));
            no_blow(&out);
            if out.contains(&Deed::PartyLeave) {
                left[i] = true;
                frame(bot, w, f64::from(second), [shield(ME, PartyMark::None), shield(FRIEND, PartyMark::None)]);
            }
        }
    }
    assert_eq!(left, [true, true]);
    for bot in [&ben, &cam] {
        assert!(bot.company.with().is_none() && bot.skull_hunt.target().is_none() && !bot.locating());
        assert_eq!(bot.chooser.current, Some(0));
        assert!(bot.status.activity.contains("wait"), "{}", bot.status.activity);
    }
    let bands = ben.shared.bands.borrow();
    assert!(!bands.leads(1) && !bands.follows(2));
    assert_eq!(bands.sent_against("Ana"), 0);
    assert!(bands.skull_hunts.leading.is_none() && !bands.skull_hunts.exclusive("Ana"));
}
