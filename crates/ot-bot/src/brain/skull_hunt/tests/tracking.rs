use super::*;
use ot_game::{Direction, Report};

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
fn a_login_due_on_sight_leaves_the_look_and_roll_to_the_meeting() {
    for answered in [true, false] {
        let (mut brain, mut world) = ready("Ana");
        world.rules = crate::brain::looks::tests::with_looks(&world);
        let due = login(&mut brain, &mut world);
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        brain.last_step = due;
        assert!(!turn(&mut brain, &world, due).contains(&cast(&world, "Ana")));
        let out = turn(&mut brain, &world, due + 1.0);
        assert!(out.iter().any(|d| matches!(d, Deed::LookAt { .. })));
        if answered {
            let text = "You see Ana (Level 25). She is a druid.".into();
            report(&mut brain, &mut world, Report::TextMessage { class: Notice::Look, text }, due + 1.1);
            Rc::make_mut(&mut brain.behavior).hunts.unmarked.rival = 1e-12;
            brain.rng = Rng::seeded(10);
            assert!(!turn(&mut brain, &world, due + 1.2).contains(&Deed::Attack(ANA)));
            assert!(brain.refusals().contains(&"lets Ana be: not today".to_string()));
        } else {
            world.creatures.get_mut(&ANA).unwrap().visible = false;
            turn(&mut brain, &world, due + 5.0);
            brain.shared.people.borrow_mut().wronged_by("Cam");
            report(&mut brain, &mut world, Report::VipState { guid: 8, name: "Cam".into(), online: false }, due + 6.0);
            report(&mut brain, &mut world, Report::VipLogin(8), due + 7.0);
            brain.rng = willing();
            assert!(turn(&mut brain, &world, due + 907.0).contains(&cast(&world, "Cam")));
        }
    }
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
fn giving_up_does_not_buy_another_departure_that_day() {
    let (mut first, mut a) = searching();
    let (mut second, mut b) = ready("ANA");
    second.shared.owner = 2;
    second.shared.bands = Rc::clone(&first.shared.bands);
    report(&mut second, &mut b, Report::VipLogin(7), 10.0);
    first.clock = || 100_006.0;
    turn(&mut first, &a, 906.0);
    assert!(!first.locating());
    second.clock = || 100_010.0;
    second.rng = willing();
    turn(&mut second, &b, 910.0);
    assert!(!second.locating());
    for (brain, world) in [(&mut first, &mut a), (&mut second, &mut b)] {
        brain.clock = || 186_399.0;
        report(brain, world, Report::VipLogout(7), 911.0);
        report(brain, world, Report::VipLogin(7), 912.0);
        brain.rng = willing();
        turn(brain, world, 1812.0);
        assert!(!brain.locating());
    }
    second.clock = || 186_400.0;
    report(&mut second, &mut b, Report::VipLogout(7), 1813.0);
    report(&mut second, &mut b, Report::VipLogin(7), 1814.0);
    second.rng = willing();
    assert!(turn(&mut second, &b, 2714.0).contains(&cast(&b, "ANA")));
}

#[test]
fn going_off_the_list_costs_the_pending_login() {
    let (mut brain, mut world) = ready("Ana");
    report(&mut brain, &mut world, Report::VipLogin(7), 0.0);
    assert_eq!(brain.stop_watching(&mut world, 7).as_deref(), Some("Ana"));
    report(&mut brain, &mut world, Report::VipState { guid: 7, name: "Ana".into(), online: false }, 820.0);
    report(&mut brain, &mut world, Report::VipLogin(7), 840.0);
    brain.rng = willing();
    turn(&mut brain, &world, 900.0);
    assert!(!brain.locating());
    brain.rng = willing();
    assert!(turn(&mut brain, &world, 1740.0).contains(&cast(&world, "Ana")));
}

#[test]
fn a_no_of_the_last_hour_is_no_reason_to_set_out() {
    for declined in [false, true] {
        let (mut brain, mut world) = ready("Ana");
        let meeting = brain.skull_hunt.meetings.entry("ana".into()).or_default();
        (meeting.old_score, meeting.decided, meeting.declined) = (true, declined, declined);
        assert_eq!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")), !declined);
    }
}

#[test]
fn a_refusal_is_final() {
    for case in ["weak", "strong", "no looks", "peace", "avenged", "exempt", "bot", "settled", "off"] {
        let (mut brain, mut world) = ready("Ana");
        report(&mut brain, &mut world, Report::VipLogin(7), 0.0);
        match case {
            "weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(10),
            "strong" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(39),
            "no looks" => {
                world.creatures.remove(&ANA);
                assert!(world.rules.looks.is_none());
            }
            "peace" => brain.leave_in_peace("Ana", false),
            "avenged" => brain.shared.people.borrow_mut().last_avenged = Some(crate::wardrobe::today()),
            "exempt" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into()),
            "bot" => {
                brain.shared.bots.borrow_mut().insert("ana".into());
            }
            "settled" => {
                let mut people = brain.shared.people.borrow_mut();
                people.avenged("Ana");
                people.last_avenged = None;
            }
            "off" => Rc::make_mut(&mut brain.behavior).hunts.grudges = false,
            _ => unreachable!(),
        }
        brain.rng = willing();
        assert!(!turn(&mut brain, &world, 900.0).contains(&cast(&world, "Ana")), "{case}");
        let lines = brain.refusals();
        assert_eq!(lines.len(), usize::from(case != "off"), "{case}");
        assert!(lines.iter().all(|l| l.starts_with("does not go looking for Ana: ")));
        assert!(brain.skull_hunt.due_search(960.0).is_none(), "{case}");
        assert!(!brain.locating(), "{case}");
    }
}

#[test]
fn a_login_waits_for_trade_mana_room_and_the_end_of_an_errand() {
    for case in ["trade", "low", "unload", "counter", "hurt"] {
        let (mut brain, mut world) = ready("Ana");
        match case {
            "trade" => world.trading = true,
            "low" => world.stats.mana = 10,
            "hurt" => world.stats.health -= 1,
            "unload" => brain.unload = true,
            _ => brain.at_a_counter = true,
        }
        assert!(!attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")), "{case}");
        assert!(!brain.locating() && brain.refusals().is_empty(), "{case}");
        world.trading = false;
        world.stats.mana = 100;
        world.stats.health = world.stats.max_health;
        brain.unload = false;
        brain.at_a_counter = false;
        brain.rng = willing();
        assert!(turn(&mut brain, &world, 960.0).contains(&cast(&world, "Ana")), "{case}");
    }
}

fn login(brain: &mut Brain, world: &mut World) -> f64 {
    let at = brain.rng.clone().range(120.0, 900.0);
    report(brain, world, Report::VipLogin(7), 0.0);
    at
}

#[test]
fn it_finishes_the_monster_then_rolls_once() {
    let (mut brain, mut world) = ready("Ana");
    let (mut without_login, _) = ready("Ana");
    Rc::make_mut(&mut brain.behavior).hunts.joins = 0.0;
    without_login.behavior = Rc::clone(&brain.behavior);
    let at = login(&mut brain, &mut world);
    without_login.rng = brain.rng.clone();
    appears(&mut world, RAT, "Rat", Position::new(114, 100, 7));
    for bot in [&mut brain, &mut without_login] {
        bot.on_events(&world, &[Event::AttackedBy { id: RAT }], at);
        assert!(turn(bot, &world, at).contains(&Deed::Attack(RAT)));
    }
    assert_eq!(brain.rng.clone().next_u64(), without_login.rng.next_u64());
    assert!(!brain.locating() && brain.refusals().is_empty());
    world.creatures.get_mut(&RAT).unwrap().visible = false;
    brain.on_events(&world, &[Event::CreatureGone { id: RAT }], at + 60.0);
    brain.rng = willing();
    let mut expected = brain.rng.clone();
    expected.unit();
    assert!(turn(&mut brain, &world, at + 60.0).contains(&cast(&world, "Ana")));
    assert_eq!(brain.rng.clone().next_u64(), expected.next_u64());
}

#[test]
fn waiting_ends_once_at_the_deadline_or_at_logout() {
    for logout in [false, true] {
        let (mut brain, mut world) = ready("Ana");
        let at = login(&mut brain, &mut world);
        world.trading = true;
        for now in [at, at + 60.0, at + 899.0] {
            turn(&mut brain, &world, now);
            assert!(!brain.locating() && brain.refusals().is_empty());
        }
        if logout {
            report(&mut brain, &mut world, Report::VipLogout(7), at + 899.5);
        } else {
            turn(&mut brain, &world, at + 900.0);
        }
        let why = if logout { OFFLINE } else { OTHER_THINGS };
        assert_eq!(brain.refusals(), [format!("does not go looking for Ana: {}", why.0)]);
        assert!(!brain.news().iter().any(|l| l.contains("looking for")));
        world.trading = false;
        brain.rng = willing();
        turn(&mut brain, &world, at + 910.0);
        assert!(!brain.locating() && brain.refusals().is_empty());
        assert_eq!(brain.shared.bands.borrow().sent_against("Ana"), 0);
    }
}

#[test]
fn a_mood_does_not_keep_an_old_login() {
    let (mut brain, mut world) = ready("Ana");
    world.rules = Box::leak(Box::new(ot_game::Rules { daily_restart: Some((0, 0)), ..*world.rules }));
    let at = login(&mut brain, &mut world);
    let day = world.rules.day((brain.clock)()).unwrap();
    brain.mood = crate::brain::mood::Mood::Over { day, victims: Vec::new() };
    turn(&mut brain, &world, at + 1.0);
    assert!(brain.mood_over() && !brain.locating() && brain.refusals().is_empty());
    turn(&mut brain, &world, at + 900.0);
    assert_eq!(brain.refusals(), ["does not go looking for Ana: other things came first"]);
}

#[test]
fn it_finishes_its_sentence_before_the_first_cast() {
    let (mut brain, mut world) = ready("Ana");
    Rc::make_mut(&mut brain.behavior).hunts.joins = 0.0;
    report(&mut brain, &mut world, Report::VipLogin(7), 0.0);
    assert!(brain.voice.say(Speech::Say("nice day".into()), 899.5, &mut brain.rng));
    brain.rng = willing();
    let mut out = turn(&mut brain, &world, 900.0);
    assert!(brain.locating() && !out.contains(&cast(&world, "Ana")));
    for now in 901..=915 {
        out.extend(turn(&mut brain, &world, f64::from(now)));
    }
    let said = out.iter().position(|d| matches!(d, Deed::Say(_))).unwrap();
    assert_ne!(out[said], cast(&world, "Ana"), "its own sentence comes first");
    assert!(out.contains(&cast(&world, "Ana")), "{out:?}");
}

#[test]
fn only_a_won_roll_gives_back_the_hunting_ground() {
    for goes in [false, true] {
        let (mut brain, mut world) = ready("Ana");
        let here = world.pos.unwrap();
        let mut map = crate::knowledge::tests::knowledge(&["T..............r................", ":", ":"]);
        map.learn_spells(&healing_spells());
        brain.shared.knowledge = Rc::new(map);
        brain.mover = crate::mover::Mover::new(Rc::clone(&brain.shared.knowledge));
        brain.trip = Some(0);
        assert_eq!(brain.hunting_ground().unwrap().center, here);
        brain.plan_fights = true;
        let claims = Rc::clone(&brain.shared.claims);
        claims.borrow_mut().hunts_at(here, 1, 1, pieces::CLAIM_HOLD);
        assert!(claims.borrow_mut().claim(here, 1, pieces::CLAIM_HOLD));
        if !goes {
            Rc::make_mut(&mut brain.behavior).hunts.tracks = 1e-12;
        }
        assert_eq!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")), goes);
        assert_eq!(claims.borrow().held_by(1).is_none(), goes);
        assert_eq!(claims.borrow().hunts_where(1).is_none(), goes);
        assert_eq!(brain.trip.is_none(), goes);
        if goes {
            assert!(!brain.trip_over && !brain.plan_fights && brain.chooser.current.is_none());
            turn(&mut brain, &world, 906.0);
            assert!(!brain.locating());
            turn(&mut brain, &world, 907.0);
            assert_eq!(brain.chooser.since(), 907.0);
        } else {
            assert_eq!(brain.refusals(), ["does not go looking for Ana: not today"]);
            Rc::make_mut(&mut brain.behavior).hunts.tracks = 1.0;
            brain.rng = willing();
            turn(&mut brain, &world, 960.0);
            assert!(!brain.locating() && brain.refusals().is_empty());
        }
    }
}

#[test]
fn a_due_retry_does_not_take_the_turn_of_a_skulled_player() {
    let (mut brain, mut world) = ready("Ana");
    Rc::make_mut(&mut brain.behavior).hunts.skulls = true;
    world.trading = true;
    attempt(&mut brain, &mut world);
    appears(&mut world, ANA + 1, "Bob", Position::new(117, 100, 7));
    let other = world.creatures.get_mut(&(ANA + 1)).unwrap();
    other.skull = Skull::Red;
    other.speed = world.rules.walking.speed_at(25);
    turn(&mut brain, &world, 904.0);
    assert!(!brain.skull_hunt.meetings["bob"].decided);
    turn(&mut brain, &world, 905.0);
    assert!(brain.skull_hunt.meetings["bob"].decided);
    assert_eq!(brain.refusals(), [format!("lets Bob be: {}", EXEMPT.0)]);
    assert!(!brain.locating());
}

#[test]
fn an_unanswered_cast_puts_the_walk_off_without_failing_it() {
    let (mut brain, mut world) = ready("Ana");
    let rules = Rc::make_mut(&mut brain.behavior);
    rules.plans.get_mut("main").unwrap().steps[0].action =
        crate::brain::data::Action::WalkTo { place: pieces::Place::Hangout, near: 0 };
    brain.plans[0] = tree::Node::build(rules, "main");
    turn(&mut brain, &world, 0.0);
    let errand = brain.mover.errand().unwrap();
    assert!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")));
    assert_eq!(brain.mover.errand(), None);
    turn(&mut brain, &world, 906.0);
    assert_eq!(brain.mover.errand(), Some(errand));
    assert!(!brain.shared.people.borrow().facts.iter().any(|f| matches!(f, crate::day::Fact::GaveUp(..))));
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
    for why in ["time", "logout", "blow", "player", "unknown", "hurt", "low", "off", "silence"] {
        let (mut brain, mut world) = searching();
        match why {
            "logout" => report(&mut brain, &mut world, Report::VipLogout(7), 901.0),
            "player" => ana_strikes(&mut brain, &world, 901.0),
            "blow" => brain.on_events(&world, &[Event::AttackedBy { id: ANA }], 901.0),
            "unknown" => brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 901.0),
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

#[test]
fn it_fights_the_wolf_then_walks_on_at_seventy_percent() {
    use crate::knowledge::{tests, Knowledge};
    let (mut brain, mut world) = ready("Ana");
    let from = world.pos.unwrap();
    stand_at(&mut world, from);
    world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
    let (map, mut spawns) = tests::town(&[&format!("T{}s", ".".repeat(80)), ":", ":"]);
    spawns[0].name = "Wolf".into();
    let mut beasts = hunting::tests::bestiary();
    let mut wolf = beasts.get("Snake").unwrap().clone();
    wolf.name = "Wolf".into();
    beasts.add(wolf);
    let mut knowledge =
        Knowledge::build(map, &tests::item_types(), &spawns, &beasts, &tests::passages(), world.rules, |_| None);
    knowledge.live_in(&["Testville".into()], 15, 0, 60).unwrap();
    knowledge.learn_spells(&healing_spells());
    brain.shared.knowledge = Rc::new(knowledge);
    brain.mover = crate::mover::Mover::new(Rc::clone(&brain.shared.knowledge));
    Rc::make_mut(&mut brain.behavior).courage = Some(COURAGE);
    assert!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")));
    brain.on_events(&world, &[answer(&world, "Ana", false)], 901.0);
    assert!(turn(&mut brain, &world, 901.0).contains(&Deed::Walk(Direction::East)));
    let goal = brain.mover.goal().unwrap();
    let to = from.step(Direction::East).unwrap();
    stand_at(&mut world, to);
    world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
    brain.on_events(&world, &[Event::SelfMoved { from, to }], 901.5);
    appears(&mut world, RAT, "Wolf", from);
    world.stats.health = 196;
    let bite = Event::Message { class: Notice::Event, text: "You lose 4 hitpoints due to an attack by a wolf.".into() };
    brain.on_events(&world, &[Event::HealthChanged { old: 200, new: 196 }, bite, Event::AttackedBy { id: RAT }], 902.0);
    let out = turn(&mut brain, &world, 902.0);
    assert!(out.contains(&Deed::Attack(RAT)));
    assert!(!out.iter().any(|d| matches!(d, Deed::Walk(_))) && !out.contains(&cast(&world, "Ana")));
    // The health report for another blow arrives separately from the attacking square.
    brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 902.5);
    world.stats.health = 140;
    brain.on_events(&world, &[Event::HealthChanged { old: 196, new: 140 }], 903.0);
    turn(&mut brain, &world, 903.0);
    assert!(brain.locating());
    assert_eq!(brain.shared.bands.borrow().skull_hunts.on("Ana"), 1);
    world.creatures.get_mut(&RAT).unwrap().visible = false;
    brain.on_events(&world, &[Event::CreatureGone { id: RAT }], 904.0);
    assert!(turn(&mut brain, &world, 904.0).contains(&Deed::Walk(Direction::East)));
    assert_eq!(brain.mover.goal(), Some(goal));
    assert!(brain.locating());
}

#[test]
fn a_player_among_the_monsters_ends_the_search_at_once() {
    let bite = |by: &str| Event::Message {
        class: Notice::Event,
        text: format!("You lose 12 hitpoints due to an attack by {by}."),
    };
    // The one called Wolf has gone again before the frame ended, and so has a dead wolf.
    for (by, seen, goes_on) in
        [("a wolf", false, true), ("Wolf", false, false), ("wolf", false, false), ("Ben", true, false)]
    {
        for player_first in [true, false] {
            let (mut brain, mut world) = searching();
            let here = world.pos.unwrap();
            appears(&mut world, RAT, "Wolf", here.offset(0, 1).unwrap());
            if seen {
                appears(&mut world, ANA + 1, "Ben", here.offset(-1, 0).unwrap());
            }
            let mut events = vec![bite(by), Event::AttackedBy { id: RAT }, bite("a wolf")];
            if !player_first {
                events.reverse();
            }
            brain.on_events(&world, &events, 901.0);
            assert_eq!(brain.locating(), goes_on, "{by}, {player_first}");
            assert_eq!(brain.shared.bands.borrow().skull_hunts.on("Ana"), usize::from(goes_on));
        }
    }
}

#[test]
fn only_monsters_it_can_handle_may_hold_up_a_search() {
    for case in ["hurt", "unknown beast", "four", "flee", "player", "supplies", "time"] {
        let (mut brain, mut world) = searching();
        knows_monsters(&mut brain);
        Rc::make_mut(&mut brain.behavior).courage = Some(COURAGE);
        let now = if case == "time" { 2699.0 } else { 901.0 };
        if case == "time" {
            brain.on_events(&world, &[answer(&world, "Ana", true)], 901.0);
            turn(&mut brain, &world, 901.0);
        }
        snakes_attack(&mut brain, &mut world, if case == "four" { 4 } else { 1 }, now);
        match case {
            "hurt" => world.stats.health = 139,
            "unknown beast" => world.creatures.get_mut(&RAT).unwrap().name = "Unknown".into(),
            "flee" => {
                brain.personality.brave = 0.0;
                world.stats.health = 144;
            }
            "player" => ana_strikes(&mut brain, &world, now),
            "supplies" => world.stats.mana = 10,
            _ => {}
        }
        let out = turn(&mut brain, &world, now);
        if case == "time" {
            assert!(brain.locating() && out.contains(&Deed::Attack(RAT)));
            assert!(!out.contains(&cast(&world, "Ana")));
            turn(&mut brain, &world, 2700.0);
            assert!(brain.news().iter().any(|line| line.ends_with(SEARCHED_LONG.0)));
        }
        if case == "flee" {
            assert!(brain.fleeing);
        }
        assert!(!brain.locating(), "{case}");
        assert_eq!(brain.shared.bands.borrow().skull_hunts.on("Ana"), 0);
    }
}

fn answer(world: &World, name: &str, far: bool) -> Event {
    clue(world, name, if far { 7 } else { 3 }, Direction::East)
}

fn clue(world: &World, name: &str, band: usize, direction: Direction) -> Event {
    let spell = world.rules.locate.unwrap();
    let text = format!("{name}{}{}.", spell.answers[band].0, spell.directions[direction as usize]);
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
fn the_finding_spell_divides_the_compass_into_eighths() {
    use crate::brain::skull_hunt::tracking::compass;
    let here = Position::new(100, 100, 7);
    for dir in Direction::ALL {
        let (x, y) = dir.delta();
        assert_eq!(compass(here, here.offset(x, y).unwrap()), Some(dir));
    }
    for (dy, dir) in [
        (4141, Direction::East),
        (4142, Direction::SouthEast),
        (24141, Direction::SouthEast),
        (24142, Direction::South),
    ] {
        assert_eq!(compass(here, here.offset(10_000, dy).unwrap()), Some(dir));
    }
}

#[test]
fn west_on_an_unvisited_road_follows_the_answer_without_reading_the_hidden_position() {
    for x in [120, 130] {
        let (mut brain, mut world) = ready("Ana");
        stand_at(&mut world, Position::new(170, 100, 7));
        know_road(&mut brain, &mut world, 80, &[]);
        assert!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")));
        world.creatures.get_mut(&ANA).unwrap().pos = Position::new(x, 100, 7);
        brain.on_events(&world, &[clue(&world, "Ana", 3, Direction::West)], 901.0);
        assert!(turn(&mut brain, &world, 901.0).contains(&Deed::Walk(Direction::West)));
        assert_eq!(brain.mover.goal(), Some(Position::new(140, 100, 7)));
    }
}

fn know_map(brain: &mut Brain, reach: u32, rows: &[&str]) {
    let mut knowledge = crate::knowledge::tests::knowledge(rows);
    knowledge.live_in(&["Testville".into()], 15, 0, reach).unwrap();
    knowledge.learn_spells(&healing_spells());
    brain.shared.knowledge = Rc::new(knowledge);
    brain.mover = crate::mover::Mover::new(Rc::clone(&brain.shared.knowledge));
}

fn know_road(brain: &mut Brain, world: &mut World, reach: u32, crossings: &[u16]) {
    let street = ".".repeat(120);
    know_map(brain, reach, &[&format!("T{street}"), &street, ":"]);
    let home = world.pos.unwrap();
    for &x in crossings {
        let to = Position::new(x, 100, 7);
        stand_at(world, to);
        brain.on_events(world, &[Event::SelfMoved { from: to.offset(1, 0).unwrap(), to }], 0.0);
    }
    stand_at(world, home);
    world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
}

fn road(reach: u32, crossings: &[u16]) -> (Brain, World) {
    let (mut brain, mut world) = ready("Ana");
    know_road(&mut brain, &mut world, reach, crossings);
    assert!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")));
    (brain, world)
}

#[test]
fn west_includes_a_crossing_three_rows_north_but_not_one_to_the_north_west() {
    let (mut brain, mut world) = ready("Ana");
    let row = ".".repeat(80);
    know_map(&mut brain, 80, &[&format!("T{row}"), &row, &format!(":{row}"), &row, &row, &row]);
    let here = Position::new(170, 105, 7);
    let west = here.offset(-10, -3).unwrap();
    let north_west = here.offset(-11, -5).unwrap();
    for to in [west, north_west] {
        brain.on_events(&world, &[Event::SelfMoved { from: to.offset(1, 0).unwrap(), to }], 0.0);
    }
    stand_at(&mut world, here);
    world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
    assert!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")));
    brain.on_events(&world, &[clue(&world, "Ana", 3, Direction::West)], 901.0);
    turn(&mut brain, &world, 901.0);
    assert_eq!(brain.mover.goal(), Some(west));
}

#[test]
fn a_far_answer_needs_room_for_the_start_of_its_band() {
    for reach in [115, 116] {
        let (mut brain, world) = road(reach, &[]);
        brain.on_events(&world, &[clue(&world, "Ana", 6, Direction::East)], 901.0);
        turn(&mut brain, &world, 901.0);
        // The road starts at the temple and the bot is already fifteen tiles east of it.
        assert_eq!(brain.mover.goal(), (reach == 116).then_some(Position::new(216, 100, 7)));
    }
}

#[test]
fn the_whole_way_to_a_crossing_or_a_new_stop_must_be_safe() {
    for case in ["fear", "safety", "floor", "region", "reach"] {
        let (mut brain, mut world) = ready("Ana");
        let barrier = if case == "region" { '#' } else { '.' };
        let shelter = if case == "safety" { ':' } else { '.' };
        // The crossing is beyond the barrier. A shelter, if present, cuts off the rest of the road.
        let street = format!("T................{barrier}.............{shelter}{}", ".".repeat(36));
        let reach = if case == "reach" { 19 } else { 70 };
        know_map(&mut brain, reach, &[&street, ":####################...", ":"]);
        let here = world.pos.unwrap();
        let to = here.offset(7, 0).unwrap();
        brain.on_events(&world, &[Event::SelfMoved { from: to.offset(1, 0).unwrap(), to }], 0.0);
        assert!(attempt(&mut brain, &mut world).contains(&cast(&world, "Ana")), "{case}");
        if case == "fear" {
            brain.mover.fear(vec![(here.offset(2, 0).unwrap(), 0)]);
        }
        let band = if case == "floor" { 4 } else { 3 };
        brain.on_events(&world, &[clue(&world, "Ana", band, Direction::East)], 901.0);
        let mut out = Vec::new();
        assert_eq!(brain.seek(&world, 901.0, &mut out), Err(UNREACHABLE), "{case}");
        assert!(out.is_empty() && brain.mover.goal().is_none(), "{case}");
    }
}

#[test]
fn the_walk_prefers_thirty_tiles_and_even_arrival_waits_twenty_seconds() {
    let (mut brain, mut world) = road(60, &[125, 145]);
    let crossing = Position::new(145, 100, 7);
    let home = world.pos.unwrap();
    brain.on_events(&world, &[answer(&world, "Ana", false)], 901.0);
    let out = turn(&mut brain, &world, 901.0);
    assert!(out.contains(&Deed::Walk(ot_game::Direction::East)), "{out:?}");
    assert_eq!(brain.mover.goal(), Some(crossing));
    world.pos = Some(crossing);
    brain.on_events(&world, &[Event::SelfMoved { from: home, to: crossing }], 904.0);
    turn(&mut brain, &world, 904.0);
    assert!(!turn(&mut brain, &world, 919.9).contains(&cast(&world, "Ana")));
    assert!(turn(&mut brain, &world, 920.0).contains(&cast(&world, "Ana")));
}

#[test]
fn the_nearest_to_thirty_must_be_inside_the_boundary() {
    let (mut brain, world) = road(44, &[144, 145]);
    brain.on_events(&world, &[answer(&world, "Ana", false)], 901.0);
    turn(&mut brain, &world, 901.0);
    assert_eq!(brain.mover.goal(), Some(Position::new(144, 100, 7)));
}

#[test]
fn a_second_cast_does_not_move_the_hunting_boundary() {
    let (mut brain, mut world) = road(45, &[145, 150]);
    brain.on_events(&world, &[answer(&world, "Ana", false)], 901.0);
    turn(&mut brain, &world, 901.0);
    let edge = Position::new(145, 100, 7);
    assert_eq!(brain.mover.goal(), Some(edge));
    world.pos = Some(edge);
    turn(&mut brain, &world, 919.0);
    assert!(turn(&mut brain, &world, 920.0).contains(&cast(&world, "Ana")));
    brain.on_events(&world, &[answer(&world, "Ana", false)], 921.0);
    turn(&mut brain, &world, 921.0);
    assert!(!brain.locating());
    assert_eq!(brain.mover.goal(), None);
}

#[test]
fn even_a_single_step_past_the_boundary_is_withheld() {
    let (mut brain, mut world) = road(45, &[145]);
    brain.on_events(&world, &[answer(&world, "Ana", false)], 901.0);
    turn(&mut brain, &world, 901.0);
    let edge = Position::new(145, 100, 7);
    stand_at(&mut world, edge);
    // Ask the mover for a step that is walkable but beyond the temple's reach.
    brain.mover.go(edge.offset(1, 0).unwrap(), 0, 902.0);
    let mut out = Vec::new();
    assert_eq!(brain.seek(&world, 902.0, &mut out), Err(UNREACHABLE));
    assert!(out.is_empty());
    brain.end_search(UNREACHABLE);
    assert!(!brain.mover.step_under_way(edge, 902.0));
    brain.mover.go(edge.offset(-1, 0).unwrap(), 0, 902.0);
    brain.mover.tick(&world, 902.0, &mut brain.rng, &mut out);
    assert_eq!(out, [Deed::Walk(ot_game::Direction::West)]);
}

#[test]
fn a_search_never_aims_at_the_same_crossing_twice() {
    let (mut brain, mut world) = road(60, &[125, 150]);
    for (time, x, direction) in [(900.0, 150, Direction::East), (920.0, 125, Direction::West)] {
        brain.on_events(&world, &[clue(&world, "Ana", 3, direction)], time + 1.0);
        turn(&mut brain, &world, time + 1.0);
        let goal = Position::new(x, 100, 7);
        assert_eq!(brain.mover.goal(), Some(goal));
        stand_at(&mut world, goal);
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
        turn(&mut brain, &world, time + 19.0);
        assert!(turn(&mut brain, &world, time + 20.0).contains(&cast(&world, "Ana")));
    }
    brain.on_events(&world, &[answer(&world, "Ana", false)], 941.0);
    turn(&mut brain, &world, 941.0);
    let goal = brain.mover.goal().unwrap();
    assert!(brain.locating() && goal.x > 125 && goal != Position::new(150, 100, 7));
}

#[test]
fn it_goes_to_the_edge_and_round_what_it_fears() {
    for (reach, fear, crossings, goal) in [(25, None, &[][..], 122), (60, Some(130), &[125, 145][..], 125)] {
        let (mut brain, world) = road(reach, crossings);
        if let Some(x) = fear {
            brain.mover.fear(vec![(Position::new(x, 100, 7), 1)]);
        }
        brain.on_events(&world, &[answer(&world, "Ana", false)], 901.0);
        turn(&mut brain, &world, 901.0);
        assert_eq!(brain.mover.goal(), Some(Position::new(goal, 100, 7)));
    }
}

#[test]
fn answers_from_both_sides_do_not_send_it_to_and_fro_for_ever() {
    let (mut brain, mut world) = road(60, &[]);
    let mut stops = vec![world.pos.unwrap()];
    let mut now = 900.0;
    for direction in [Direction::East, Direction::West].into_iter().cycle().take(20) {
        brain.on_events(&world, &[clue(&world, "Ana", 3, direction)], now + 1.0);
        turn(&mut brain, &world, now + 1.0);
        if !brain.locating() {
            break;
        }
        let goal = brain.mover.goal().unwrap();
        assert!(stops.iter().all(|stop| stop.distance(goal) > 6), "{goal} after {stops:?}");
        // Every tile of the road becomes one it has walked over.
        while let Some(from) = world.pos.filter(|&p| p != goal) {
            let to = Position::new(if goal.x > from.x { from.x + 1 } else { from.x - 1 }, goal.y, goal.z);
            brain.on_events(&world, &[Event::SelfMoved { from, to }], now + 2.0);
            world.pos = Some(to);
        }
        stand_at(&mut world, goal);
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
        stops.push(goal);
        turn(&mut brain, &world, now + 19.0);
        now += 20.0;
        assert!(turn(&mut brain, &world, now).contains(&cast(&world, "Ana")));
    }
    assert!(stops.len() > 3 && !brain.locating(), "{stops:?}");
}

#[test]
fn three_more_casts_without_a_closer_band_or_reaching_a_new_crossing_are_enough() {
    let (mut brain, world) = road(70, &[125, 135, 145, 155]);
    for now in [900.0, 1020.0, 1140.0, 1260.0] {
        if now > 900.0 {
            assert!(turn(&mut brain, &world, now).contains(&cast(&world, "Ana")));
        }
        brain.on_events(&world, &[answer(&world, "Ana", false)], now + 1.0);
        turn(&mut brain, &world, now + 1.0);
        assert_eq!(brain.locating(), now < 1260.0);
    }
}

#[test]
fn blows_from_the_person_found_do_not_renew_the_wrong() {
    let (mut brain, mut world) = searching();
    let wrongs = |people: &People| {
        people.moments_with("Ana").filter(|m| m.what == crate::memory::What::Attacked).map(|m| m.at).collect::<Vec<_>>()
    };
    let before = wrongs(&brain.shared.people.borrow());
    assert_eq!(before.len(), 2);
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    // The first blow can be in the very frame that brings Ana into sight.
    for now in [901.0, 940.0] {
        ana_strikes(&mut brain, &world, now);
        turn(&mut brain, &world, now);
        let people = brain.shared.people.borrow();
        assert_eq!(wrongs(&people), before);
        assert!(people.picked_on("Ana", now));
    }
    assert!(!brain.locating());
    let people = brain.shared.people.borrow();
    assert!(people.picked_on("Ana", 960.99));
    assert!(!people.picked_on("Ana", 961.0));
}

#[test]
fn only_the_first_attack_goes_in_the_daily_report() {
    let picks = |people: &People| {
        people.facts.iter().filter(|f| matches!(f, crate::day::Fact::Picked(name) if name == "Ana")).count()
    };
    for near_safety in [true, false] {
        let (mut brain, mut world) = searching();
        brain.last_step = 901.0;
        let ana = world.creatures.get_mut(&ANA).unwrap();
        ana.visible = true;
        if near_safety {
            ana.pos.x = 114;
            passage(&mut world, HOLE);
        }
        turn(&mut brain, &world, 901.0);
        assert!(brain.shared.people.borrow().picked_on("Ana", 901.0));
        assert_eq!(picks(&brain.shared.people.borrow()), 0);
        assert_eq!(turn(&mut brain, &world, 902.0).contains(&Deed::Attack(ANA)), !near_safety);
        assert_eq!(picks(&brain.shared.people.borrow()), usize::from(!near_safety));
        turn(&mut brain, &world, 903.0);
        assert_eq!(picks(&brain.shared.people.borrow()), usize::from(!near_safety));
    }
}

#[test]
fn interrupting_the_reaction_decides_only_this_meeting() {
    for why in ["damage", "reload", "logout", "gone"] {
        let (mut brain, mut world) = searching();
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        turn(&mut brain, &world, 901.0);
        assert!(brain.locating());
        match why {
            "damage" => brain.on_events(&world, &[Event::HealthChanged { old: 200, new: 199 }], 901.5),
            "reload" => {
                let mut rules = (*brain.behavior).clone();
                rules.hunts.tracks = 0.0;
                brain.set_behavior(Rc::new(rules));
            }
            "logout" => report(&mut brain, &mut world, Report::VipLogout(7), 901.5),
            _ => {
                world.creatures.get_mut(&ANA).unwrap().visible = false;
                turn(&mut brain, &world, 901.5);
            }
        }
        assert!(!brain.locating() && !brain.left_in_peace("Ana"), "{why}");
        assert!(brain.skull_hunt.meetings["ana"].decided, "{why}");
        assert_eq!(brain.shared.bands.borrow().skull_hunts.on("Ana"), 0);
        let until = if why == "reload" { 961.0 } else { 961.5 };
        let people = brain.shared.people.borrow();
        assert!(people.picked_on("Ana", until - 0.01), "{why}");
        assert!(!people.picked_on("Ana", until), "{why}");
    }
}

#[test]
fn an_excluded_white_skull_ends_even_a_pending_reaction() {
    for delayed in [false, true] {
        let (mut brain, mut world) = searching();
        let rules = &mut Rc::make_mut(&mut brain.behavior).hunts;
        rules.skulls = true;
        rules.white = Default::default();
        if delayed {
            brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
        }
        brain.last_step = 901.0;
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        turn(&mut brain, &world, 901.0);
        assert!(brain.locating());
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::White;
        assert!(!turn(&mut brain, &world, 902.0).contains(&Deed::Attack(ANA)));
        assert!(!brain.locating() && !brain.left_in_peace("Ana"));
        assert!(brain.skull_hunt.meetings["ana"].decided);
    }
}

#[test]
fn finding_a_rival_respects_their_current_skull_without_another_roll() {
    for skull in [Skull::White, Skull::Red, Skull::Black] {
        for chance in [0.0, 1e-12] {
            let (mut brain, mut world) = searching();
            let rules = &mut Rc::make_mut(&mut brain.behavior).hunts;
            rules.skulls = true;
            let weights = if skull == Skull::White { &mut rules.white } else { &mut rules.red };
            weights.rival = chance;
            assert!(weights.enemy > 0.0);
            brain.last_step = 901.0;
            world.creatures.get_mut(&ANA).unwrap().visible = true;
            turn(&mut brain, &world, 901.0);
            assert!(brain.locating());
            world.creatures.get_mut(&ANA).unwrap().skull = skull;
            assert_eq!(turn(&mut brain, &world, 902.0).contains(&Deed::Attack(ANA)), chance > 0.0);
            if chance == 0.0 {
                assert!(brain.news().iter().any(|line| line.ends_with(NOT_TODAY.0)));
                assert!(!brain.left_in_peace("Ana"));
            }
        }
    }
}

#[test]
fn the_search_waits_for_the_attack_cooldown_without_rolling_again() {
    let (mut brain, mut world) = ready("Ana");
    Rc::make_mut(&mut brain.behavior).company.skull_seconds = (0.25, 0.25);
    report(&mut brain, &mut world, Report::VipLogin(7), 0.0);
    attack_rat(&mut brain, &mut world, 899.9);
    brain.rng = willing();
    assert!(turn(&mut brain, &world, 900.0).contains(&cast(&world, "Ana")));
    brain.last_step = 900.1;
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    turn(&mut brain, &world, 900.1);
    assert!(brain.locating());
    assert!(!turn(&mut brain, &world, 900.5).contains(&Deed::Attack(ANA)));
    assert!(brain.locating());
    assert!(!brain.skull_hunt.meetings["ana"].decided);
    assert!(brain.shared.bands.borrow().skull_hunts.travelling.contains("ana"));
    assert!(!brain.news().iter().any(|line| line.starts_with("goes for ") || line.starts_with("gives up looking")));
    assert!(!brain.shared.people.borrow().facts.iter().any(|f| matches!(f, crate::day::Fact::Picked(_))));
    assert!(!brain.left_in_peace("Ana"));
    Rc::make_mut(&mut brain.behavior).hunts.unmarked.rival = 1e-12;
    assert!(turn(&mut brain, &world, 901.0).contains(&Deed::Attack(ANA)));
    assert!(!brain.locating());
    assert!(!turn(&mut brain, &world, 902.0).contains(&Deed::Attack(ANA)));
    assert_eq!(brain.news().iter().filter(|line| line.starts_with("goes for ")).count(), 1);
}

#[test]
fn meeting_uses_the_login_roll_and_refusal_preserves_only_existing_peace() {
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
        "close",
        "party",
        "crowd",
        "peace",
        "exempt",
        "equipment",
        "floor",
        "hurt",
        "scratched",
        "off",
    ] {
        let (mut brain, mut world) = searching();
        brain.last_step = 901.0;
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        match case {
            "weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(15),
            "strong" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(50),
            "close" => world.creatures.get_mut(&ANA).unwrap().pos.x = 114,
            "party" => world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member,
            "crowd" => appears(&mut world, ANA + 1, "Ben", Position::new(117, 100, 7)),
            "peace" => brain.leave_in_peace("Ana", true),
            "exempt" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into()),
            "equipment" => world.inventory[Slot::LeftHand] = None,
            "floor" => world.creatures.get_mut(&ANA).unwrap().pos.z -= 1,
            "hurt" => world.stats.health = 160,
            "scratched" => world.stats.health = 161,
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
        let goes = matches!(case, "go" | "scratched");
        assert_eq!(turn(&mut brain, &world, 902.0).contains(&Deed::Attack(ANA)), goes, "{case}");
        assert_eq!(brain.left_in_peace("Ana"), case == "peace", "{case}");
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
        brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
        report(brain, world, Report::VipLogin(7), 3.0);
    }
    for now in [4.0, 100.0, 155.0, 903.0, 1000.0, 1001.0] {
        for world in [&mut a, &mut b] {
            world.creatures.get_mut(&ANA).unwrap().visible = now >= 1000.0;
        }
        assert_eq!(turn(&mut first, &a, now), turn(&mut second, &b, now));
        assert_eq!(first.news(), second.news());
        assert_eq!(first.status.activity, second.status.activity);
        assert_eq!(first.rng.clone().next_u64(), second.rng.clone().next_u64());
        assert_eq!(first.channel_rng.clone().next_u64(), second.channel_rng.clone().next_u64());
        assert_eq!(first.reflexes.pace.clone().seconds(0.0), second.reflexes.pace.clone().seconds(0.0));
    }
}

#[test]
fn only_the_player_watched_online_long_enough_has_already_waited() {
    for (login, again) in [(Some(0.0), false), (Some(0.0), true), (Some(880.0), false), (None, false)] {
        let (mut brain, mut world) = ready("Ana");
        if let Some(at) = login {
            report(&mut brain, &mut world, Report::VipLogin(7), at);
        } else {
            report(&mut brain, &mut world, Report::VipState { guid: 7, name: "Ana".into(), online: true }, 0.0);
        }
        if again {
            report(&mut brain, &mut world, Report::VipLogin(7), 880.0);
        }
        // A friend's word can bring the search forward, even just after login.
        let news = crate::brain::skull_hunt::sightings::News { level: 25.0, place: None };
        brain.skull_hunt.tracking.heard("Ana", 900.0, 960.0, news);
        brain.rng = willing();
        assert!(turn(&mut brain, &world, 900.0).contains(&cast(&world, "Ana")));
        world.tiles.get_mut(&Position::new(116, 101, 7)).unwrap().pop();
        world.creatures.get_mut(&ANA).unwrap().visible = true;
        appears(&mut world, ANA + 1, "Dan", Position::new(121, 100, 7));
        assert!(!turn(&mut brain, &world, 901.0).contains(&Deed::Attack(ANA)));
        assert!(brain.skull_hunt.meetings["dan"].wait_until > 901.0);
        let waited = login == Some(0.0) && !again;
        assert_eq!(brain.skull_hunt.meetings["ana"].wait_until <= 901.0, waited);
        assert_eq!(turn(&mut brain, &world, 902.0).contains(&Deed::Attack(ANA)), waited);
    }
}

#[test]
fn a_fresh_login_ends_the_search_even_before_the_next_turn() {
    let (mut brain, mut world) = searching();
    report(&mut brain, &mut world, Report::VipLogin(7), 901.0);
    assert!(!brain.locating());
    assert_eq!(brain.shared.bands.borrow().sent_against("Ana"), 0);
}

#[test]
fn a_search_waits_for_a_late_level_instead_of_trusting_speed() {
    let (mut brain, mut world) = searching();
    world.rules = crate::brain::looks::tests::with_looks(&world);
    brain.last_step = 901.0;
    world.creatures.get_mut(&ANA).unwrap().visible = true;
    for now in [901.0, 902.0, 904.0] {
        assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(ANA)));
        assert!(brain.locating(), "{now}");
    }
    brain.last_step = 905.0;
    assert!(!turn(&mut brain, &world, 905.1).contains(&Deed::Attack(ANA)));
    let text = "You see Ana (Level 25). She is a druid.".into();
    report(&mut brain, &mut world, Report::TextMessage { class: Notice::Look, text }, 905.2);
    assert!(turn(&mut brain, &world, 905.3).contains(&Deed::Attack(ANA)));
}

#[test]
fn nobody_goes_looking_from_within_a_group() {
    for (leader, follower) in [(1, 2), (2, 1)] {
        for under_way in [false, true] {
            let (mut brain, mut world) = if under_way { searching() } else { ready("Ana") };
            report(&mut brain, &mut world, Report::VipLogin(7), 0.0);
            {
                let mut bands = brain.shared.bands.borrow_mut();
                bands.begin(leader, world.pos.unwrap(), vec![follower]);
                assert!(bands.answer(follower, true));
            }
            brain.rng = willing();
            let out = turn(&mut brain, &world, if under_way { 921.0 } else { 900.0 });
            assert!(!out.contains(&cast(&world, "Ana")) && !brain.locating());
            let bands = brain.shared.bands.borrow();
            assert!(bands.leads(1) || bands.follows(1));
        }
    }
}

#[test]
fn a_warning_from_company_ends_a_search_under_way() {
    let (mut brain, world) = searching();
    brain.shared.bands.borrow_mut().skull_hunts.warn(|owner| owner == 1, |_| Some(IN_GROUP));
    turn(&mut brain, &world, 921.0);
    assert!(!brain.locating());
}

mod sightings;
mod together;
