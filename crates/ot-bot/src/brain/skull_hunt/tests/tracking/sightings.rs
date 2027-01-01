use super::*;

fn like(brain: &Brain, name: &str) {
    let mut people = brain.shared.people.borrow_mut();
    for at in [-6000.0, -4000.0, -2000.0] {
        people.helped(name, at);
    }
    assert!(people.tie(name).good());
}

fn friends(reach: u32) -> (Brain, World, Brain, World) {
    let (mut ben, mut home) = ready("Ana");
    let (mut cam, mut camp) = ready("Other");
    let street = format!("T{}r..........", ".".repeat(39));
    let mut map = crate::knowledge::tests::knowledge(&[&street, &".".repeat(51), ":"]);
    map.live_in(&["Testville".into()], 15, 0, reach).unwrap();
    map.learn_spells(&healing_spells());
    ben.shared.knowledge = Rc::new(map);
    cam.shared.knowledge = Rc::clone(&ben.shared.knowledge);
    ben.mover = crate::mover::Mover::new(Rc::clone(&ben.shared.knowledge));
    ben.shared.name = "Ben".into();
    cam.shared.name = "Cam".into();
    cam.shared.owner = 2;
    cam.shared.bands = Rc::clone(&ben.shared.bands);
    cam.shared.online = Rc::clone(&ben.shared.online);
    ben.shared.online.borrow_mut().extend(["ben".into(), "cam".into()]);
    ben.shared.bots = Rc::clone(&ben.shared.online);
    cam.shared.bots = Rc::clone(&ben.shared.online);
    like(&cam, "Ben");
    like(&ben, "Cam");
    Rc::make_mut(&mut cam.behavior).temperaments.lines.seen = vec!["saw {name}{place}, just now".into()];
    stand_at(&mut home, Position::new(115, 100, 7));
    home.creatures.get_mut(&ME).unwrap().speed = home.rules.walking.speed_at(40);
    home.creatures.remove(&ANA);
    report(&mut ben, &mut home, Report::VipState { guid: 7, name: "Ana".into(), online: true }, 0.0);
    stand_at(&mut camp, Position::new(139, 100, 7));
    camp.creatures.remove(&ANA);
    appears(&mut camp, ANA, "Ana", Position::new(140, 100, 7));
    camp.creatures.get_mut(&ME).unwrap().speed = camp.rules.walking.speed_at(40);
    camp.creatures.get_mut(&ANA).unwrap().speed = camp.rules.walking.speed_at(25);
    turn(&mut cam, &camp, 0.0);
    turn(&mut ben, &home, 0.0);
    (ben, home, cam, camp)
}

fn tell(cam: &mut Brain, camp: &World, now: f64) -> Vec<Deed> {
    cam.rng = willing();
    let mut out = Vec::new();
    for second in 0..=14 {
        cam.tell_friends(camp, now + f64::from(second), &mut out);
        if second < 3 {
            assert!(out.is_empty());
        }
    }
    out
}

fn message(cam: &mut Brain, camp: &World) -> Event {
    let out = tell(cam, camp, 1.0);
    let [Deed::Say(Speech::Private { to, text })] = out.as_slice() else { panic!("{out:?}") };
    assert_eq!(to, "Ben");
    assert_eq!(text, "saw Ana at the rat camp, just now");
    assert!(cam.news().contains(&"tells Ben about Ana".to_string()));
    Event::Heard { speaker: "Cam".into(), class: ot_game::Voice::Private, text: text.clone(), pos: None, channel: None }
}

#[test]
fn one_friend_even_when_two_want_to_know_and_the_pauses_outlast_a_meeting() {
    let (ben, _, mut cam, camp) = friends(60);
    let (mut dan, mut home) = ready("Ana");
    dan.shared.name = "Dan".into();
    dan.shared.owner = 3;
    dan.shared.bands = Rc::clone(&ben.shared.bands);
    dan.shared.online = Rc::clone(&ben.shared.online);
    dan.shared.online.borrow_mut().insert("dan".into());
    like(&cam, "Dan");
    like(&dan, "Cam");
    report(&mut dan, &mut home, Report::VipState { guid: 7, name: "Ana".into(), online: true }, 0.0);
    turn(&mut dan, &home, 0.0);
    message(&mut cam, &camp);
    assert!(tell(&mut cam, &camp, 20.0).is_empty());
    cam.clock = || 103_599.0;
    cam.meet_skulls(&camp, camp.pos.unwrap(), 3600.0);
    assert!(tell(&mut cam, &camp, 3600.0).is_empty());
    cam.clock = || 103_600.0;
    cam.meet_skulls(&camp, camp.pos.unwrap(), 3900.0);
    assert_eq!(tell(&mut cam, &camp, 3900.0).len(), 1);
}

#[test]
fn a_second_witness_cannot_send_the_same_news_for_ten_minutes() {
    let (mut ben, home, mut cam, camp) = friends(60);
    let (_, _, mut dan, _) = friends(60);
    dan.shared.name = "Dan".into();
    dan.shared.owner = 3;
    dan.shared.bands = Rc::clone(&ben.shared.bands);
    dan.shared.online = Rc::clone(&ben.shared.online);
    dan.shared.online.borrow_mut().insert("dan".into());
    like(&ben, "Dan");
    turn(&mut ben, &home, 1.0);
    message(&mut cam, &camp);
    dan.clock = || 100_599.0;
    assert!(tell(&mut dan, &camp, 1.0).is_empty());
    dan.clock = || 100_600.0;
    dan.meet_skulls(&camp, camp.pos.unwrap(), 601.0);
    assert_eq!(tell(&mut dan, &camp, 601.0).len(), 1);
}

#[test]
fn a_no_is_for_the_whole_meeting() {
    let (_ben, _, mut cam, camp) = friends(60);
    let seed = (0..100).find(|&seed| Rng::seeded(seed).unit() >= 0.5).unwrap();
    cam.rng = Rng::seeded(seed);
    cam.tell_friends(&camp, 1.0, &mut Vec::new());
    assert!(tell(&mut cam, &camp, 2.0).is_empty());
}

#[test]
fn nobody_tells_a_stranger_a_busy_friend_or_someone_who_left() {
    for case in [
        "sender",
        "a friend of the sender",
        "friend",
        "gone",
        "offline",
        "settled",
        "near",
        "safe",
        "fight",
        "foe",
        "trade",
        "hunter",
        "floor",
        "temple",
        "island",
        "invisible",
        "busy",
        "dead",
        "off",
    ] {
        let (mut ben, mut home, mut cam, mut camp) = friends(60);
        match case {
            "sender" => cam.shared.people = Default::default(),
            "a friend of the sender" => like(&cam, "Ana"),
            "friend" => {
                ben.shared.people = Default::default();
                ben.shared.people.borrow_mut().wronged_by("Ana");
            }
            "gone" => {
                drop(ben);
                assert!(tell(&mut cam, &camp, 1.0).is_empty());
                continue;
            }
            "offline" => ben.shared.online.borrow_mut().clear(),
            "settled" => ben.shared.people.borrow_mut().avenged("Ana"),
            "near" => home.pos = camp.pos,
            "island" => on_beginners_island(&mut cam, &mut camp),
            "invisible" => camp.creatures.get_mut(&ANA).unwrap().visible = false,
            "busy" => home.conditions = Conditions::NONE.with(Condition::InAFight),
            "dead" => {
                ben.on_events(&home, &[Event::Died], 1.0);
                assert!(tell(&mut cam, &camp, 2.0).is_empty());
                continue;
            }
            "safe" => camp.conditions = Conditions::NONE.with(Condition::InProtectionZone),
            "fight" => camp.conditions = Conditions::NONE.with(Condition::InAFight),
            "foe" => {
                let lines = &camp.rules.lines;
                let blow = format!("A rat{} 9 hitpoints{}Ana.", lines.other_lost, lines.blow_by[0]);
                cam.on_blow(&camp, &blow, 1.0);
            }
            "trade" => home.trading = true,
            "hunter" => cam.choose_skull(&camp, &[(ANA, Choice::Roll(1.0))], false),
            "floor" => camp.creatures.get_mut(&ANA).unwrap().pos.z -= 1,
            "temple" => camp.creatures.get_mut(&ANA).unwrap().pos.x = 114,
            "off" => Rc::make_mut(&mut cam.behavior).hunts.tracks = 0.0,
            _ => unreachable!(),
        }
        turn(&mut ben, &home, 1.0);
        if case == "foe" {
            cam.rng = willing();
            cam.tell_friends(&camp, 1.0, &mut Vec::new());
            assert!(cam.skull_hunt.tracking.writing.is_none());
        } else {
            assert!(tell(&mut cam, &camp, 2.0).is_empty(), "{case}");
        }
    }
}

#[test]
fn losing_the_friend_while_typing_keeps_the_message_back() {
    let (ben, _, mut cam, camp) = friends(60);
    cam.rng = willing();
    cam.tell_friends(&camp, 1.0, &mut Vec::new());
    assert!(cam.skull_hunt.tracking.writing.is_some());
    drop(ben);
    assert!(tell(&mut cam, &camp, 2.0).is_empty());
}

#[test]
fn only_the_private_line_from_the_witness_carries_the_news() {
    for case in ["player", "aloud", "channel", "different", "nothing", "off"] {
        let (mut ben, home, mut cam, camp) = friends(60);
        let mut line = message(&mut cam, &camp);
        let Event::Heard { speaker, class, text, .. } = &mut line else { unreachable!() };
        match case {
            "player" => *speaker = "Other".into(),
            "aloud" => *class = ot_game::Voice::Say,
            "channel" => *class = ot_game::Voice::Channel,
            "different" => text.push('!'),
            "off" => Rc::make_mut(&mut ben.behavior).hunts.tracks = 0.0,
            _ => {}
        }
        if case != "nothing" {
            ben.on_events(&home, &[line], 15.0);
        }
        ben.rng = willing();
        turn(&mut ben, &home, 105.0);
        assert!(!ben.locating(), "{case}");
    }
}

#[test]
fn the_friend_walks_to_a_known_ground_or_the_nearest_crossing_then_casts() {
    for visited in [false, true] {
        let (mut ben, mut home, mut cam, camp) = friends(60);
        let from = home.pos.unwrap();
        if visited {
            for x in [135, 142] {
                ben.on_events(&home, &[Event::SelfMoved { from, to: Position::new(x, 100, 7) }], 1.0);
            }
        }
        let line = message(&mut cam, &camp);
        ben.on_events(&home, std::slice::from_ref(&line), 15.0);
        turn(&mut ben, &home, 34.9);
        assert!(!ben.locating());
        ben.rng = willing();
        let out = turn(&mut ben, &home, 105.0);
        assert!(ben.locating());
        assert!(!out.contains(&cast(&home, "Ana")));
        let to = Position::new(if visited { 142 } else { 140 }, 100, 7);
        assert_eq!(ben.mover.goal(), Some(to));
        home.pos = Some(to);
        ben.on_events(&home, &[Event::SelfMoved { from, to }], 110.0);
        assert!(turn(&mut ben, &home, 110.0).contains(&cast(&home, "Ana")));
        turn(&mut ben, &home, 116.0);
        assert!(!ben.locating());
        ben.on_events(&home, &[line], 117.0);
        ben.rng = willing();
        turn(&mut ben, &home, 207.0);
        assert!(!ben.locating());
    }
}

#[test]
fn the_report_respects_strength_the_daily_limit_and_the_boundary() {
    for case in ["far", "strong", "weak", "read", "own", "today", "settled", "missed", "logout", "relog"] {
        let (mut ben, mut home, mut cam, mut camp) = friends(30);
        match case {
            "strong" => camp.creatures.get_mut(&ANA).unwrap().speed = camp.rules.walking.speed_at(50),
            "weak" => camp.creatures.get_mut(&ANA).unwrap().speed = camp.rules.walking.speed_at(10),
            "own" => {
                let mut foe = camp.creatures[&ANA].clone();
                foe.visible = false;
                foe.speed = home.rules.walking.speed_at(50);
                home.creatures.insert(ANA, foe);
            }
            "read" => {
                // It once looked at her. The server has long since forgotten to tell where she is.
                home.rules = crate::brain::looks::tests::with_looks(&home);
                let text = "You see Ana (Level 50). She is a druid.".into();
                home.apply(Report::TextMessage { class: Notice::Look, text }, 0.0, &mut Vec::new());
            }
            "today" => {
                ben.shared.bands.borrow_mut().skull_hunts.set_out.insert("ana".into(), 99_999);
            }
            _ => {}
        }
        let line = message(&mut cam, &camp);
        if case == "relog" {
            report(&mut ben, &mut home, Report::VipLogout(7), 14.0);
            report(&mut ben, &mut home, Report::VipLogin(7), 14.5);
        }
        ben.on_events(&home, &[line], 15.0);
        match case {
            "settled" => ben.shared.people.borrow_mut().avenged("Ana"),
            "missed" => Rc::make_mut(&mut ben.behavior).hunts.tracks = 1e-12,
            "logout" => report(&mut ben, &mut home, Report::VipLogout(7), 16.0),
            _ => {}
        }
        ben.rng = willing();
        let out = turn(&mut ben, &home, 105.0);
        assert_eq!(out.contains(&cast(&home, "Ana")), case == "far", "{case}");
        assert_eq!(ben.locating(), case == "far", "{case}");
        assert!(!out.contains(&Deed::Attack(ANA)));
    }
}

#[test]
fn without_a_place_the_line_gives_no_directions() {
    let (mut ben, home, mut cam, camp) = friends(60);
    cam.shared.knowledge = Rc::new(crate::knowledge::tests::knowledge(&[&".".repeat(51)]));
    let out = tell(&mut cam, &camp, 1.0);
    let [Deed::Say(Speech::Private { to, text })] = out.as_slice() else { panic!("{out:?}") };
    assert_eq!((to.as_str(), text.as_str()), ("Ben", "saw Ana, just now"));
    let line = Event::Heard {
        speaker: "Cam".into(),
        class: ot_game::Voice::Private,
        text: text.clone(),
        pos: None,
        channel: None,
    };
    ben.on_events(&home, &[line], 15.0);
    ben.rng = willing();
    assert!(turn(&mut ben, &home, 105.0).contains(&cast(&home, "Ana")));
}

#[test]
fn on_meeting_the_friend_checks_the_level_again() {
    let (mut ben, mut home, mut cam, camp) = friends(60);
    ben.on_events(&home, &[message(&mut cam, &camp)], 15.0);
    ben.rng = willing();
    turn(&mut ben, &home, 105.0);
    assert!(ben.locating());
    appears(&mut home, ANA, "Ana", Position::new(116, 100, 7));
    home.creatures.get_mut(&ANA).unwrap().speed = home.rules.walking.speed_at(10);
    passage(&mut home, HOLE);
    ben.last_step = 106.0;
    for now in [106.0, 107.0, 108.0] {
        assert!(!turn(&mut ben, &home, now).contains(&Deed::Attack(ANA)));
    }
    assert!(!ben.left_in_peace("Ana"));
    assert!(ben.skull_hunt.meetings["ana"].decided);
    assert!(!ben.locating());
}

#[test]
fn with_tracking_off_a_friends_grudge_changes_no_turn_or_draw() {
    let (_ben, _, mut cam, camp) = friends(60);
    let (other, _, mut alone, here) = friends(60);
    drop(other);
    for brain in [&mut cam, &mut alone] {
        Rc::make_mut(&mut brain.behavior).hunts.tracks = 0.0;
        brain.rng = willing();
    }
    for now in [1.0, 5.0, 12.0, 30.0] {
        assert_eq!(turn(&mut cam, &camp, now), turn(&mut alone, &here, now));
        assert_eq!(cam.news(), alone.news());
        assert_eq!(cam.rng.clone().next_u64(), alone.rng.clone().next_u64());
    }
}

#[test]
fn a_missed_chance_on_a_friends_word_does_not_leave_a_login_roll() {
    let (mut ben, mut home, mut cam, camp) = friends(60);
    report(&mut ben, &mut home, Report::VipLogout(7), 1.0);
    report(&mut ben, &mut home, Report::VipLogin(7), 2.0);
    let mut foe = camp.creatures[&ANA].clone();
    foe.visible = false;
    home.creatures.insert(ANA, foe);
    ben.on_events(&home, &[message(&mut cam, &camp)], 15.0);
    Rc::make_mut(&mut ben.behavior).hunts.tracks = 1e-12;
    ben.rng = Rng::seeded(10);
    turn(&mut ben, &home, 105.0);
    assert!(!ben.locating());
    Rc::make_mut(&mut ben.behavior).hunts.tracks = 1.0;
    ben.rng = willing();
    turn(&mut ben, &home, 902.0);
    assert!(!ben.locating());
}

#[test]
fn a_former_companion_of_theirs_does_not_take_the_news_from_another_friend() {
    let (mut ben, home, mut cam, camp) = friends(60);
    ben.shared.people.borrow_mut().hunts_with("Ana", 0.0);
    turn(&mut ben, &home, 1.0);
    assert!(tell(&mut cam, &camp, 2.0).is_empty());
}

#[test]
fn the_news_is_no_answer_to_an_open_invitation() {
    let (mut ben, home, mut cam, camp) = friends(60);
    let line = message(&mut cam, &camp);
    ben.shared.bands.borrow_mut().begin(2, home.pos.unwrap(), vec![1]);
    assert!(ben.shared.bands.borrow().question(1).is_some());
    ben.on_events(&home, &[line], 15.0);
    turn(&mut ben, &home, 19.0);
    assert!(ben.shared.bands.borrow().question(1).is_some() && ben.company.with().is_none());
}

#[test]
fn a_friends_word_can_bring_them_together_before_the_first_crossing() {
    let (mut ben, home, mut cam, mut camp) = friends(60);
    camp.creatures.get_mut(&ANA).unwrap().speed = camp.rules.walking.speed_at(39);
    Rc::make_mut(&mut ben.behavior).temperaments.lines.lets_get = vec!["lets get {name}".into()];
    ben.on_events(&home, &[message(&mut cam, &camp)], 15.0);
    cam.can_hunt = true;
    turn(&mut cam, &camp, 16.0);
    ben.rng = willing();
    let out = turn(&mut ben, &home, 105.0);
    assert!(!out.contains(&cast(&home, "Ana")) && ben.mover.goal().is_none());
    assert_eq!(ben.shared.bands.borrow().question(2), Some(("Ben".into(), home.pos.unwrap())));
}
