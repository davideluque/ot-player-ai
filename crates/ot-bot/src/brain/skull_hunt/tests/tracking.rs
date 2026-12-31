use super::*;
use ot_game::Report;

fn report(brain: &mut Brain, world: &mut World, msg: Report, now: f64) {
    let _ = brain.watch_log(world, &msg, now);
    world.apply(msg, now, &mut Vec::new());
}

fn ready(name: &str) -> (Brain, World) {
    let (mut brain, mut world) = meeting(Skull::None);
    let locate = crate::profile::PROFILES.iter().find_map(|p| p.rules().locate).unwrap();
    world.rules = Box::leak(Box::new(ot_game::Rules { locate: Some(locate), ..*world.rules }));
    let rules = Rc::make_mut(&mut brain.behavior);
    rules.watchlist = Some(20);
    rules.hunts.skulls = false;
    rules.hunts.grudges = true;
    rules.hunts.tracks = 1.0;
    rules.hunts.unmarked.rival = 1.0;
    brain.shared.people.borrow_mut().wronged_by(name);
    let foe = world.creatures.get_mut(&ANA).unwrap();
    foe.name = name.to_string();
    foe.visible = false;
    brain.chooser.current = Some(0);
    brain.next_evaluation = 5000.0;
    report(&mut brain, &mut world, Report::VipState { guid: 7, name: name.into(), online: false }, 0.0);
    (brain, world)
}

fn cast(world: &World, name: &str) -> Deed {
    Deed::Say(Speech::Say(format!("{} \"{name}\"", world.rules.locate.unwrap().words)))
}

fn attempt(brain: &mut Brain, world: &mut World) -> Vec<Deed> {
    report(brain, world, Report::VipLogin(7), 0.0);
    brain.rng = willing();
    turn(brain, world, 900.0)
}

fn searching() -> (Brain, World) {
    let (mut brain, mut world) = ready("Ana");
    assert!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")));
    assert!(brain.news().contains(&"goes looking for Ana".into()));
    (brain, world)
}

#[test]
fn the_initial_list_duplicates_and_a_lost_chance_do_not_buy_rolls() {
    let (mut brain, mut world) = ready("Ana");
    report(&mut brain, &mut world, Report::VipState { guid: 7, name: "Ana".into(), online: true }, 0.0);
    assert!(!attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")));
    report(&mut brain, &mut world, Report::VipLogout(7), 901.0);
    report(&mut brain, &mut world, Report::VipLogin(7), 902.0);
    assert!(!turn(&mut brain, &world, 1021.9).contains(&cast(&world, "Ana")));
    Rc::make_mut(&mut brain.behavior).hunts.tracks = 1e-12;
    brain.rng = Rng::seeded(10);
    turn(&mut brain, &world, 1802.0);
    assert!(!brain.locating());
    Rc::make_mut(&mut brain.behavior).hunts.tracks = 1.0;
    report(&mut brain, &mut world, Report::VipLogin(7), 1803.0);
    brain.rng = willing();
    turn(&mut brain, &world, 2703.0);
    assert!(!brain.locating());
    report(&mut brain, &mut world, Report::VipLogout(7), 2704.0);
    report(&mut brain, &mut world, Report::VipLogin(7), 2705.0);
    brain.rng = willing();
    assert!(turn(&mut brain, &world, 3605.0).contains(&cast(&world, "Ana")));
}

#[test]
fn the_departure_is_a_solo_claim_and_counts_towards_three() {
    let (first, _) = searching();
    let bands = Rc::clone(&first.shared.bands);
    let another = |owner, name: &str| {
        let (mut brain, mut world) = ready(name);
        brain.shared.bands = Rc::clone(&bands);
        brain.shared.owner = owner;
        attempt(&mut brain, &mut world);
        brain
    };
    assert!(!another(2, "ANA").locating());
    let second = another(3, "Ben");
    assert!(second.locating());
    assert!(!another(4, "Cam").locating());
    assert!(!bands.borrow_mut().skull_hunts.take("Ana", 5, true));
    assert!(bands.borrow_mut().skull_hunts.take("Don", 5, false));
    assert!(!bands.borrow_mut().skull_hunts.take("Eva", 6, false));
    drop(first);
    drop(second);
    assert!(bands.borrow().skull_hunts.travelling.is_empty());
    assert_eq!(bands.borrow().skull_hunts.on("Ana"), 0);
    let (mut fresh, mut world) = ready("Ana");
    fresh.shared.bands = bands;
    report(&mut fresh, &mut world, Report::VipState { guid: 7, name: "Ana".into(), online: true }, 1.0);
    turn(&mut fresh, &world, 1500.0);
    assert!(!fresh.locating());
}

#[test]
fn a_missed_departure_is_never_retried() {
    for case in
        ["weak", "strong", "unknown", "trade", "trip", "peace", "avenged", "exempt", "bot", "settled", "off", "low"]
    {
        let (mut brain, mut world) = ready("Ana");
        match case {
            "weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(10),
            "strong" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(39),
            "unknown" => {
                world.creatures.remove(&ANA);
            }
            "trade" => world.trading = true,
            "trip" => brain.trip = Some(0),
            "peace" => brain.leave_in_peace("Ana", false),
            "avenged" => brain.shared.people.borrow_mut().last_avenged = Some(crate::wardrobe::today()),
            "exempt" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into()),
            "bot" => {
                brain.shared.bots.borrow_mut().insert("ana".into());
            }
            "settled" => brain.shared.people.borrow_mut().avenged("Ana"),
            "off" => Rc::make_mut(&mut brain.behavior).hunts.grudges = false,
            "low" => world.stats.mana = 10,
            _ => unreachable!(),
        }
        assert!(!attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")), "{case}");
        world.trading = false;
        world.stats.mana = 100;
        brain.trip = None;
        turn(&mut brain, &world, 902.0);
        assert!(!brain.locating(), "{case}");
    }
}

#[test]
fn switching_off_and_back_on_cancels_a_delay_too() {
    let (mut brain, mut world) = ready("Ana");
    report(&mut brain, &mut world, Report::VipLogin(7), 0.0);
    let enabled = Rc::clone(&brain.behavior);
    let mut disabled = (*enabled).clone();
    disabled.hunts.tracks = 0.0;
    brain.set_behavior(Rc::new(disabled));
    brain.set_behavior(enabled);
    brain.rng = willing();
    assert!(!turn(&mut brain, &world, 900.0).contains(&cast(&world, "Ana")));
    assert!(!brain.locating());
}

#[test]
fn time_logout_blows_and_low_supplies_release_the_slot() {
    for why in ["time", "logout", "blow", "player", "hurt", "low", "off", "silence"] {
        let (mut brain, mut world) = searching();
        match why {
            "logout" => report(&mut brain, &mut world, Report::VipLogout(7), 901.0),
            "player" => ana_strikes(&mut brain, &world, 901.0),
            "blow" => brain.on_events(&world, &[Event::AttackedBy { id: ANA }], 901.0),
            "hurt" => brain.on_events(&world, &[Event::HealthChanged { old: 200, new: 199 }], 901.0),
            "low" => world.stats.mana = 10,
            "off" => Rc::make_mut(&mut brain.behavior).hunts.tracks = 0.0,
            _ => {}
        }
        turn(
            &mut brain,
            &world,
            match why {
                "time" => 2700.0,
                "silence" => 905.1,
                _ => 901.0,
            },
        );
        assert!(!brain.locating(), "{why}");
        assert_eq!(brain.shared.bands.borrow().skull_hunts.on("Ana"), 0);
        let news = brain.news();
        let line = news.iter().find(|line| line.starts_with("gives up looking for Ana: ")).unwrap();
        if why == "time" {
            assert!(line.ends_with(SEARCHED_LONG.0));
        }
        if why == "silence" {
            assert!(line.ends_with(NO_ANSWER.0));
        }
    }
}

fn answer(world: &World, name: &str, far: bool) -> Event {
    let spell = world.rules.locate.unwrap();
    let prefix = spell.answers[if far { 7 } else { 3 }].0;
    let text = format!("{name}{prefix}{}.", spell.directions[1]);
    Event::Message { class: Notice::Look, text }
}

#[test]
fn two_distant_answers_and_only_from_the_right_player() {
    let (mut brain, world) = searching();
    brain.on_events(&world, &[answer(&world, "Ann", false), answer(&world, "Ana", true)], 901.0);
    turn(&mut brain, &world, 901.0);
    assert!(!turn(&mut brain, &world, 944.9).contains(&cast(&world, "Ana")));
    assert!(turn(&mut brain, &world, 1020.0).contains(&cast(&world, "Ana")));
    brain.on_events(&world, &[answer(&world, "Ana", true)], 1021.0);
    turn(&mut brain, &world, 1021.0);
    assert!(brain.news().iter().any(|line| line.ends_with(TOO_FAR.0)));
    assert!(!brain.locating());
}

#[test]
fn a_bearing_is_never_a_destination_or_permission_to_read_the_hidden_position() {
    let (mut brain, mut world) = searching();
    world.creatures.get_mut(&ANA).unwrap().pos = Position::new(128, 100, 7);
    brain.on_events(&world, &[answer(&world, "Ana", false)], 901.0);
    assert!(!turn(&mut brain, &world, 901.0).iter().any(|d| matches!(d, Deed::Walk(_))));
    assert_eq!(brain.mover.goal(), None);
    assert!(!brain.locating());
}

#[test]
fn the_walk_targets_a_crossing_the_bot_has_used_and_casts_again_on_arrival() {
    let (mut brain, mut world) = ready("Ana");
    let mut knowledge = crate::knowledge::tests::knowledge(&["T........................", "........................."]);
    knowledge.learn_spells(&healing_spells());
    brain.shared.knowledge = Rc::new(knowledge);
    brain.mover = crate::mover::Mover::new(Rc::clone(&brain.shared.knowledge));
    let crossing = Position::new(120, 100, 7);
    let home = world.pos.unwrap();
    stand_at(&mut world, crossing);
    brain.on_events(&world, &[Event::SelfMoved { from: crossing.offset(1, 0).unwrap(), to: crossing }], 0.0);
    stand_at(&mut world, home);
    world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
    assert!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")));
    brain.on_events(&world, &[answer(&world, "Ana", false)], 901.0);
    let out = turn(&mut brain, &world, 901.0);
    assert!(out.contains(&Deed::Walk(ot_game::Direction::East)), "{out:?}");
    assert_eq!(brain.mover.goal(), Some(crossing));
    world.pos = Some(crossing);
    brain.on_events(&world, &[Event::SelfMoved { from: home, to: crossing }], 904.0);
    turn(&mut brain, &world, 904.0);
    assert!(turn(&mut brain, &world, 904.5).contains(&cast(&world, "Ana")));
}

#[test]
fn meeting_uses_the_login_roll_but_every_refusal_starts_peace() {
    for case in [
        "go",
        "friend",
        "settled",
        "green",
        "asked",
        "safety",
        "no heal",
        "another skull",
        "weak",
        "strong",
        "new",
        "close",
        "party",
        "crowd",
        "peace",
        "exempt",
        "equipment",
        "floor",
        "hurt",
        "off",
    ] {
        let (mut brain, mut world) = searching();
        brain.last_step = 901.0;
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        match case {
            "weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(15),
            "strong" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(50),
            "new" => {
                world.tiles.get_mut(&Position::new(116, 101, 7)).unwrap().pop();
            }
            "close" => world.creatures.get_mut(&ANA).unwrap().pos.x = 114,
            "party" => world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member,
            "crowd" => appears(&mut world, ANA + 1, "Ben", Position::new(117, 100, 7)),
            "peace" => brain.leave_in_peace("Ana", true),
            "exempt" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into()),
            "equipment" => world.inventory[Slot::LeftHand] = None,
            "floor" => world.creatures.get_mut(&ANA).unwrap().pos.z -= 1,
            "hurt" => world.stats.health -= 1,
            "off" => Rc::make_mut(&mut brain.behavior).hunts.tracks = 0.0,
            "friend" => {
                for at in [-6000.0, -4000.0, -2000.0, 0.0] {
                    brain.shared.people.borrow_mut().helped("Ana", at);
                }
            }
            "settled" => brain.shared.people.borrow_mut().avenged("Ana"),
            "green" => world.creatures.get_mut(&ANA).unwrap().skull = Skull::Green,
            "asked" => brain.company.give_way(world.pos.unwrap(), 900.5),
            "safety" => world.conditions = Conditions::NONE.with(Condition::InProtectionZone),
            "no heal" => Rc::make_mut(&mut brain.behavior).reflexes.heal = None,
            "another skull" => {
                appears(&mut world, ANA + 1, "Ben", Position::new(120, 100, 7));
                world.creatures.get_mut(&(ANA + 1)).unwrap().skull = Skull::White;
            }
            _ => {}
        }
        assert!(!turn(&mut brain, &world, 901.0).contains(&Deed::Attack(ANA)));
        Rc::make_mut(&mut brain.behavior).hunts.unmarked.rival = 1e-12;
        brain.rng = Rng::seeded(35);
        assert_eq!(turn(&mut brain, &world, 902.0).contains(&Deed::Attack(ANA)), case == "go", "{case}");
        assert_eq!(brain.left_in_peace("Ana"), case != "go", "{case}");
        assert!(brain.shared.bands.borrow().skull_hunts.travelling.is_empty());
    }
}

#[test]
fn disabled_and_unsupported_keep_whole_turns_and_the_random_streams() {
    let (mut first, mut a) = ready("Ana");
    let (mut second, mut b) = ready("Ana");
    Rc::make_mut(&mut first.behavior).hunts.tracks = 0.0;
    b.rules = crate::profile::rules();
    for (brain, world) in [(&mut first, &mut a), (&mut second, &mut b)] {
        report(brain, world, Report::VipLogin(7), 3.0);
    }
    for now in [4.0, 100.0, 155.0, 903.0, 1000.0] {
        assert_eq!(turn(&mut first, &a, now), turn(&mut second, &b, now));
        assert_eq!(first.news(), second.news());
        assert_eq!(first.status.activity, second.status.activity);
        assert_eq!(first.rng.clone().next_u64(), second.rng.clone().next_u64());
        assert_eq!(first.channel_rng.clone().next_u64(), second.channel_rng.clone().next_u64());
        assert_eq!(first.reflexes.pace.clone().seconds(0.0), second.reflexes.pace.clone().seconds(0.0));
    }
}
