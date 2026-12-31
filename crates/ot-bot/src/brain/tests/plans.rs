use super::helpers::*;
use crate::brain::*;
use crate::world::tests::world;
use ot_game::Conditions;

#[test]
fn a_fight_ends_when_a_reload_takes_away_the_plan_that_fought_it() {
    let mut brain = brain("[plan.main]\nsteps = [{ wait = [500, 600] }]\n");
    let mut world = world();
    let ana = 0x1000_0010;
    let thing = crate::world::tests::creature(ana, "Ana", true, 0);
    let pos = Position::new(101, 100, 7);
    world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
    brain.shared.online.borrow_mut().insert("ana".into());
    let mut now = 0.0;
    while brain.reflexes.target().is_none() && now < 20.0 {
        now += 0.1;
        let around = pieces::Surroundings {
            world: &world,
            knowledge: &brain.shared.knowledge,
            claims: &brain.shared.claims,
            owner: 0,
        };
        brain.reflexes.engage(ana, &around, &mut brain.mover, now, &mut Vec::new());
    }
    assert_eq!(brain.reflexes.target(), Some(ana));
    brain.plan_fights = true;
    // Its only goal is one it has no wish for.
    let text = "[need.restless]\nrise_per_minute = 1\nfall_per_minute = 1\n[goal.go]\nplan = \"main\"\n\
                score = [{ input = \"journey\" }]\n[plan.main]\nsteps = [{ wait = [500, 600] }]\n";
    let sources = [("test.toml".to_string(), text.to_string())];
    let nothing = Behavior::from_sources(&sources, &[], crate::profile::rules()).unwrap();
    brain.set_behavior(Rc::new(nothing));
    let mut out = Vec::new();
    brain.tick(&world, now + 0.1, &mut out);
    assert_eq!(brain.reflexes.target(), None);
    assert!(out.iter().any(|deed| matches!(deed, Deed::Attack(0))), "{out:?}");
}

fn turns(out: &[Deed]) -> usize {
    out.iter().filter(|m| matches!(m, Deed::Turn(_))).count()
}

#[test]
fn a_skipped_step_lets_first_of_try_the_next_one() {
    let mut brain =
        brain("[plan.main]\nkind = \"first_of\"\nsteps = [{ say = [\"hi\"], chance = 0 }, { turn = \"north\" }]\n");
    let mut out = Vec::new();
    brain.tick(&world(), 1.0, &mut out);
    assert_eq!(turns(&out), 1, "{out:?}");
}

/// Ticks the brain every 100 ms from `from` for `seconds`: how often it turned.
fn live(brain: &mut Brain, from: f64, seconds: f64) -> usize {
    let world = world();
    let mut out = Vec::new();
    for tick in 0..(seconds * 10.0) as u32 {
        brain.tick(&world, from + f64::from(tick) * 0.1, &mut out);
    }
    turns(&out)
}

#[test]
fn an_idle_bot_stands_for_minutes_and_only_looks_about_now_and_then() {
    let mut brain = brain("[plan.main]\nsteps = [{ idle = [600, 600] }, { offline = [30, 30] }]\n");
    let turned = live(&mut brain, 1.0, 590.0);
    assert!(turned <= 8, "{turned} turns in ten minutes of standing");
    assert_eq!(brain.status.doing, "idle");
    assert_eq!((brain.status.plans_done, brain.status.changes_of_mind), (0, 0));
    assert_eq!(brain.wants_a_break(), None);
    // The stand over, it is time to log off: for half an hour, as written.
    live(&mut brain, 591.0, 20.0);
    assert_eq!(brain.wants_a_break(), Some(1800.0));
}

#[test]
fn nobody_stands_stock_still_for_a_quarter_of_an_hour() {
    // Whether it stands about, where a coin decides if it looks another way,
    // or waits for something, where nothing does.
    for step in ["{ idle = [7200, 7200] }", "{ wait = [3600, 3600] }"] {
        let mut brain = brain(&format!("[plan.main]\nsteps = [{step}]\n"));
        let world = world();
        let (mut last, mut longest) = (0.0, 0.0_f64);
        for second in 1..40 * 3600 {
            let mut out = Vec::new();
            brain.tick(&world, f64::from(second), &mut out);
            if turns(&out) > 0 {
                longest = longest.max(f64::from(second) - last);
                last = f64::from(second);
            }
        }
        assert!(longest > 0.0 && longest < 660.0, "{step}: {longest} seconds without a sign of life");
    }
}

#[test]
fn nobody_logs_off_in_a_fight_and_the_files_say_so_when_a_break_is_misplaced() {
    let mut brain = brain("[plan.main]\nsteps = [{ offline = [30, 30] }]\n");
    let mut world = world();
    world.conditions = Conditions::NONE.with(tree::IN_A_FIGHT);
    let mut out = Vec::new();
    for tick in 0..50 {
        brain.tick(&world, 1.0 + f64::from(tick) * 0.1, &mut out);
    }
    assert_eq!(brain.wants_a_break(), None, "the crossed swords are still up");
    world.conditions = Conditions::NONE;
    brain.tick(&world, 7.0, &mut out);
    assert_eq!(brain.wants_a_break(), Some(1800.0));
    // Steps after a break would never be done; a turn takes no time to stretch.
    let goal = "[goal.go]\nplan = \"main\"\nscore = [{ input = \"always\" }]\n";
    for (plan, complaint) in [
        ("steps = [{ offline = [5, 5] }, { turn = \"north\" }]", "last step"),
        ("steps = [{ turn = \"north\", longer_for = \"personality.lazy\" }]", "takes its time"),
        ("steps = [{ idle = [5, 5], longer_for = \"need.hunt\" }]", "side of the personality"),
        ("steps = [{ offline = [0, 5] }]", "in minutes"),
    ] {
        let text = format!("{goal}[plan.main]\n{plan}\n");
        let error =
            Behavior::from_sources(&[("test.toml".to_string(), text)], &[], crate::profile::rules()).unwrap_err();
        assert!(format!("{error:#}").contains(complaint), "{plan}: {error:#}");
    }
}

#[test]
fn who_wants_to_go_while_a_fight_still_counts_logs_off_in_a_protection_zone() {
    let town = crate::knowledge::tests::knowledge(&[
        "###########",
        "#.........#",
        "#.........#",
        "#...:::::.#",
        "#...::T::.#",
        "###########",
    ]);
    let town = Rc::new(town);
    let (street, temple) = (Position::new(101, 101, 7), Position::new(106, 104, 7));
    assert!(!town.is_safe(street) && town.is_safe(temple));
    let mut world = world();
    world.pos = Some(street);
    // Poison keeps the crossed swords up for minutes.
    world.conditions = Conditions::NONE.with(tree::IN_A_FIGHT);
    // On its own account, and because it was asked to.
    for asked in [false, true] {
        let step = if asked { "{ wait = [3600, 3600] }" } else { "{ offline = [30, 30] }" };
        let mut brain = brain(&format!("[plan.main]\nsteps = [{step}]\n"));
        brain.shared.knowledge = Rc::clone(&town);
        // Where it sets out for meanwhile.
        let pass = |brain: &mut Brain, world: &World, from: u32| {
            let mut to = None;
            for second in from..from + 60 {
                if asked {
                    brain.make_room(world, f64::from(second));
                }
                brain.tick(world, f64::from(second), &mut Vec::new());
                to = to.or(brain.mover.goal());
            }
            to
        };
        world.pos = Some(street);
        let to = pass(&mut brain, &world, 1).expect("it sets out");
        assert_eq!(brain.wants_a_break(), None, "asked: {asked}");
        assert!(town.is_safe(to), "asked: {asked}, to {to:?}");
        world.pos = Some(temple);
        pass(&mut brain, &world, 100);
        assert!(brain.wants_a_break().is_some() && brain.mover.goal().is_none(), "asked: {asked}");
        // Pushed out again while it waits for the server: back in.
        brain.leave(&mut Vec::new());
        world.pos = Some(street);
        assert!(!brain.walks_out(&world));
        brain.survive(&world, 200.0, &mut Vec::new());
        assert!(brain.mover.goal().is_some_and(|to| town.is_safe(to)), "asked: {asked}");
        assert!(brain.walks_out(&world), "it gets the time for that");
    }
    // Shut out everywhere, it goes on with what it was about, and tries again later.
    let mut lost = brain("[plan.main]\nsteps = [{ wait = [3600, 3600] }]\n");
    lost.shared.knowledge = town.clone();
    world.pos = Some(street);
    lost.making_room = Some((0.0, Some(0.0)));
    lost.make_room(&world, 1.0);
    assert!(lost.to_shelter);
    let mut tried = Vec::new();
    while let Some(to) = lost.mover.goal() {
        assert!(!tried.contains(&to), "{to:?} twice");
        tried.push(to);
        lost.mover.fail_for_tests(crate::mover::WalkFailure::NoWay);
        lost.make_room(&world, 1.0);
    }
    assert!(tried.len() > 1, "{tried:?}");
    for second in 2..11 {
        lost.make_room(&world, f64::from(second));
        assert!(!lost.to_shelter && lost.mover.goal().is_none() && lost.wants_a_break().is_none());
    }
    lost.plan_fights = true;
    lost.make_room(&world, 13.0);
    assert!(lost.to_shelter && !lost.plan_fights, "it looks again, and fights back by itself");
    // Let off, it has its plans back.
    lost.may_stay();
    assert!(!lost.to_shelter);
    // In the middle of a deal it stays until that is done.
    let mut brain = brain("[plan.main]\nsteps = [{ wait = [3600, 3600] }]\n");
    brain.shared.knowledge = town;
    world.conditions = Conditions::NONE;
    brain.at_a_counter = true;
    for second in 1..100 {
        brain.make_room(&world, f64::from(second));
    }
    assert_eq!(brain.wants_a_break(), None);
    brain.at_a_counter = false;
    brain.make_room(&world, 101.0);
    assert!(brain.wants_a_break().is_some());
}

#[test]
fn a_bot_goes_to_bed_by_its_own_hours_and_no_break_ends_in_its_night() {
    // The first of the bots goes to bed at midnight or a little later.
    let hours = "[sleep.night]\nhours = [7, 7]\n";
    let goals = "[goal.bed]\nplan = \"bed\"\nweight = 2\nscore = [{ input = \"night\" }]\n\
                 [plan.bed]\nsteps = [{ offline = \"night\" }]\n";
    let day = |brain: &mut Brain, clock| {
        brain.clock = clock;
        live(brain, 1.0, 5.0);
        brain.wants_a_break()
    };
    let plans = format!("{hours}{goals}[plan.main]\nsteps = [{{ wait = 60 }}]\n");
    let (mut awake, mut sleepy) = (brain(&plans), brain(&plans));
    assert_eq!(day(&mut awake, || 1000.0 * 86400.0 + 12.0 * 3600.0), None);
    let left = day(&mut sleepy, || 1000.0 * 86400.0 + 3.0 * 3600.0).unwrap();
    assert!((4.0 * 3600.0..5.0 * 3600.0).contains(&left), "{left}");
    let mut needed = brain(&plans);
    needed.stay_up(true);
    assert_eq!(day(&mut needed, || 1000.0 * 86400.0 + 3.0 * 3600.0), None, "nobody could take its place");
    // Off for an hour just before midnight: back in the morning.
    let mut tired = brain(&format!("{hours}[plan.main]\nsteps = [{{ offline = [90, 90] }}]\n"));
    let left = day(&mut tired, || 1000.0 * 86400.0 - 1800.0).unwrap();
    assert!((7.0 * 3600.0..9.0 * 3600.0).contains(&left), "{left}");
}

#[test]
fn times_are_longer_for_those_it_is_in_their_nature() {
    let plans = "[plan.main]\nsteps = [{ offline = [100, 100], longer_for = \"personality.lazy\" }]\n";
    let text = format!("[goal.go]\nplan = \"main\"\nscore = [{{ input = \"always\" }}]\n{plans}");
    let behavior =
        Rc::new(Behavior::from_sources(&[("test.toml".to_string(), text)], &[], crate::profile::rules()).unwrap());
    let away = |lazy: f64| {
        let personality = Personality { lazy, ..Personality::default() };
        let mut brain =
            Brain::new(Rc::clone(&behavior), personality, Vec::new(), Rng::seeded(7), Shared::default());
        live(&mut brain, 1.0, 1.0);
        brain.wants_a_break().unwrap() / 60.0
    };
    assert_eq!((away(0.0).round(), away(0.5).round(), away(1.0).round()), (60.0, 100.0, 140.0));
}

#[test]
fn a_plan_sends_one_thing_per_tick() {
    let steps = vec!["{ turn = \"north\" }"; 30].join(", ");
    let mut brain = brain(&format!("[plan.main]\nsteps = [{steps}]\n"));
    let world = world();
    let mut total = 0;
    for tick in 0..30 {
        let mut out = Vec::new();
        brain.tick(&world, 1.0 + f64::from(tick) * 0.1, &mut out);
        assert!(turns(&out) <= 1, "tick {tick}: {out:?}");
        total += turns(&out);
    }
    assert_eq!(total, 30);
}

#[test]
fn an_abandoned_plan_takes_its_unsaid_line_back_and_a_reload_keeps_cooldowns() {
    let plans = "[plan.main]\nsteps = [{ say = [\"hello there\"] }, { wait = 60 }]\n";
    let mut brain = brain(plans);
    let world = world();
    let mut out = Vec::new();
    brain.tick(&world, 1.0, &mut out);
    assert!(!brain.voice.is_idle(), "the line is being typed");
    // A reload while typing: the old plan is dropped, and its line with it.
    let text = "[need.restless]\nrise_per_minute = 1\nfall_per_minute = 1\n[goal.go]\nplan = \"main\"\ncooldown_seconds = 600\nscore = [{ input = \"always\" }]\n[plan.main]\nsteps = [{ turn = \"north\" }]\n".to_string();
    let reloaded =
        Rc::new(Behavior::from_sources(&[("test.toml".to_string(), text)], &[], crate::profile::rules()).unwrap());
    brain.set_behavior(Rc::clone(&reloaded));
    assert!(brain.voice.is_idle());
    for tick in 0..100 {
        brain.tick(&world, 2.0 + f64::from(tick) * 0.1, &mut out);
    }
    assert!(!out.iter().any(|m| matches!(m, Deed::Say(_))), "{out:?}");
    assert_eq!(turns(&out), 1, "the goal ran once and now rests");
    // Reloading again does not wake the resting goal.
    brain.set_behavior(reloaded);
    for tick in 0..100 {
        brain.tick(&world, 20.0 + f64::from(tick) * 0.1, &mut out);
    }
    assert_eq!(turns(&out), 1);
}
