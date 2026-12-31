use super::helpers::*;
use crate::brain::*;
use crate::world::tests::world;
use ot_game::report::PlayerStats;

#[test]
fn only_at_home_on_the_island_does_it_tire_of_hunting_alone_or_in_company() {
    use ot_game::{PartyMark, Report};
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
    let mut behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
    behavior.company.sociable = (1.0, 1.0);
    behavior.pack.savings = None; // or it asks at the bank first
    let behavior = Rc::new(behavior);
    let hunts = |lives_there: bool, island, level| {
        let (mut brain, mut world) = among_snakes(island);
        let knowledge = &brain.shared.knowledge;
        let home = if lives_there { knowledge.beginners().unwrap() } else { 0 };
        brain.shared.home = Some(knowledge.cities()[home].name.clone());
        brain.set_behavior(Rc::clone(&behavior));
        brain.in_the_game_since = Some(-100.0);
        brain.stay_up(true);
        brain.needs.set(needs::Need::Hunt, 0.8);
        let here = world.pos.unwrap();
        world.stats.level = level;
        appears(&mut world, ANA, "Visitor", here.offset(-2, 0).unwrap());
        world.apply(Report::CreatureShield { id: ANA, shield: PartyMark::Inviting }, 0.0, &mut Vec::new());
        let mut out = Vec::new();
        brain.tick(&world, 1.0, &mut out);
        let hunt = brain.status.scores.iter().find(|line| line.goal == "hunt").unwrap();
        let wish = hunt.factors.iter().find(|(name, _)| name == "need.hunt").unwrap().1;
        brain.tick(&world, 4.0, &mut out);
        let fit = brain.shared.bands.borrow().mate(brain.shared.owner).unwrap().fit;
        if brain.company.with().is_some() && island {
            appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
            brain.tick(&world, 5.0, &mut out);
            assert_eq!(brain.reflexes.target(), None, "it leaves even its companion's snake alone");
            brain.tick(&world, 25.0, &mut out);
            assert!(brain.company.with().is_none());
        }
        (wish, fit, out.contains(&Deed::PartyJoin(ANA)))
    };
    assert_eq!(hunts(true, true, 1), (0.8, true, true));
    assert_eq!(hunts(true, true, 10), (0.4, true, true));
    assert_eq!(hunts(true, true, 20), (0.8 * 0.47, true, true));
    assert_eq!(hunts(true, true, 21), (0.8 * 0.47, true, true));
    assert_eq!(hunts(true, true, 100), (0.8 * 0.47, true, true));
    assert_eq!(hunts(false, true, 20), (0.8, true, true));
    assert_eq!(hunts(true, false, 20), (0.8, true, true));
}

#[test]
fn an_older_villager_hunts_briefly_and_wants_to_go_back_slowly() {
    let (mut brain, mut world) = among_snakes(true);
    let knowledge = &brain.shared.knowledge;
    brain.shared.home = Some(knowledge.cities()[knowledge.beginners().unwrap()].name.clone());
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
    let rates = Behavior::load(&files, &[], crate::profile::rules()).unwrap().needs;
    Rc::make_mut(&mut brain.behavior).needs = rates;
    world.stats.level = 20;
    brain.needs.set(needs::Need::Hunt, 0.1);
    let mut out = Vec::new();
    brain.tick(&world, 1.0, &mut out);
    brain.tick(&world, 6.0, &mut out);
    let rise = brain.needs.get(needs::Need::Hunt) - 0.1;
    assert!((0.001..0.002).contains(&rise), "in five seconds: {rise}");
    assert!(brain.plan_fights);
    // The ten minutes among the snakes have become three.
    brain.tick(&world, 182.0, &mut out);
    assert!(!brain.plan_fights);
}

#[test]
fn beside_a_beginner_it_only_defends_itself_or_finishes_its_fight() {
    for (island, bot) in [(true, false), (true, true), (false, false)] {
        let (mut brain, mut world) = among_snakes(island);
        let here = world.pos.unwrap();
        appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
        appears(&mut world, ANA, "Visitor", here.offset(-5, 0).unwrap());
        if bot {
            brain.shared.bots.borrow_mut().insert("visitor".into());
        }
        brain.tick(&world, 1.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), (bot || !island).then_some(RAT));
        brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 2.0);
        brain.tick(&world, 2.0, &mut Vec::new());
        assert_eq!(brain.reflexes.target(), Some(RAT));
    }
    let (mut brain, mut world) = among_snakes(true);
    let here = world.pos.unwrap();
    appears(&mut world, RAT, "Snake", here.offset(-1, 0).unwrap());
    brain.tick(&world, 1.0, &mut Vec::new());
    appears(&mut world, ANA, "Visitor", here.offset(-5, 0).unwrap());
    brain.tick(&world, 2.0, &mut Vec::new());
    assert_eq!(brain.reflexes.target(), Some(RAT), "it finishes what it began");
}

#[test]
fn it_leaves_the_only_ground_to_a_beginner_who_stays_and_goes_home() {
    let (mut brain, mut world) = among_snakes(true);
    let here = world.pos.unwrap();
    let mut out = Vec::new();
    let visitor = here.offset(-5, 0).unwrap();
    appears(&mut world, ANA, "Visitor", visitor);
    brain.tick(&world, 1.0, &mut out);
    // Back after more than a minute, she counts anew; after a few seconds she does not.
    brain.tick(&world, 70.0, &mut out);
    crate::world::tests::stand_at(&mut world, here);
    brain.tick(&world, 80.0, &mut out);
    appears(&mut world, ANA, "Visitor", visitor);
    for now in [81.0, 89.0] {
        brain.tick(&world, now, &mut out);
        assert!(brain.plan_fights);
    }
    brain.tick(&world, 90.0, &mut out);
    assert!(!brain.plan_fights);
    assert!(brain.shared.claims.borrow().keeps_away_from(here, 0, brain.shared.owner));
    assert_eq!(brain.mover.goal(), brain.shared.knowledge.home(here));
    assert!(!out.iter().any(|deed| matches!(deed, Deed::Say(_))));
}

#[test]
fn a_druid_cannot_heal_by_its_vocation_until_it_leaves_the_island() {
    let mut knowledge = crate::knowledge::tests::with_beginners();
    knowledge.healing.push(ot_data::Spell {
        words: "exura".into(),
        vocations: vec!["druid".into()],
        mana: 10,
        ..Default::default()
    });
    let knowledge = Rc::new(knowledge);
    let shared = Shared { knowledge: Rc::clone(&knowledge), vocation: "druid".into(), ..Shared::default() };
    let mut brain = brain_with("[reflex.heal]\nbelow = 0.6\n[plan.main]\nsteps = [{ wait = 100 }]\n", shared);
    let mut world = world();
    has(&mut world, 100, 100);
    let mut heals = |city: usize, since: f64| {
        crate::world::tests::stand_at(&mut world, knowledge.cities()[city].temple);
        let mut out = Vec::new();
        for tick in 0..50 {
            brain.tick(&world, since + f64::from(tick) * 0.1, &mut out);
        }
        out.iter().any(|deed| matches!(deed, Deed::Say(speech) if speech.text() == "exura"))
    };
    assert!(!heals(3, 0.0));
    assert!(heals(0, 5.0));
}

#[test]
fn the_hunt_that_makes_a_beginner_old_enough_is_its_last_on_the_island() {
    let knowledge = Rc::new(crate::knowledge::tests::with_beginners());
    let boats = "[travel.boats]\nkeep_gold = 100\nstay_hours = [2, 7]\nhome_hours = [3, 12]\n\
                 think_minutes = [5, 20]\nfriend_score = 1.0\n[plan.main]\nsteps = [{ wait = 100 }]\n";
    let ends = |level: u16, home: &str, vocation: &str, thought_at: f64| {
        let (home, vocation) = (Some(home.to_string()), vocation.to_string());
        let mut brain =
            brain_with(boats, Shared { knowledge: Rc::clone(&knowledge), home, vocation, ..Shared::default() });
        let mut world = world();
        crate::world::tests::stand_at(&mut world, knowledge.cities()[3].temple);
        let stats = PlayerStats { health: 200, max_health: 200, level, ..PlayerStats::default() };
        world.apply(ot_game::Report::Stats(stats), 0.0, &mut Vec::new());
        (brain.trip, brain.next_travel_thought) = (Some(0), thought_at);
        brain.think_of_travelling(&world, &hunting::tests::novice(), 10.0);
        brain.trip_over
    };
    assert!(!ends(7, "Eastport", "druid", 0.0) && ends(8, "Eastport", "druid", 0.0));
    assert!(!ends(8, "Littleport", "druid", 0.0) && !ends(8, "Eastport", "", 0.0), "these stay");
    assert!(!ends(8, "Eastport", "druid", 5.0), "it has been to the guide in vain and hunts on");
}
