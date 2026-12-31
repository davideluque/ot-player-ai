use crate::brain::*;
use crate::knowledge::Beast;
use crate::world::tests::world;
use ot_game::report::PlayerStats;
use ot_game::Skull;

pub(in crate::brain) fn healing_spells() -> ot_data::Spells {
    let mut spells = ot_data::Spells::default();
    let spell = |words: &str, mana, friend: bool| ot_data::Spell {
        words: words.into(),
        group: "healing".into(),
        mana,
        vocations: vec!["druid".into()],
        restores_health: true,
        self_target: !friend,
        has_params: friend,
        player_name: friend,
        cooldown_ms: 1000,
        group_cooldown_ms: 1000,
        ..Default::default()
    };
    spells.add(spell("exura", 20, false));
    spells.add(spell("exura sio", 60, true));
    spells
}

pub(in crate::brain) fn druid(owner: u32, bands: Rc<RefCell<band::Bands>>) -> Brain {
    let mut knowledge = Knowledge::default();
    knowledge.learn_spells(&healing_spells());
    let knowledge = Rc::new(knowledge);
    let shared = Shared { owner, bands, vocation: "druid".into(), knowledge, ..Default::default() };
    let plan = "[plan.main]\nsteps = [{ wait = [300, 300] }]\n[reflex.heal]\nbelow = 0.6";
    let mut brain = brain_with(&format!("{plan}\n[reflex.fight_back]\ncalm_after_seconds = 4"), shared);
    brain.reflexes.pace = Default::default();
    brain
}

pub(in crate::brain) fn brain(plans: &str) -> Brain {
    brain_with(plans, Shared::default())
}

pub(in crate::brain) fn brain_with(plans: &str, shared: Shared) -> Brain {
    let text = format!("[need.restless]\nrise_per_minute = 1\nfall_per_minute = 1\n[goal.go]\nplan = \"main\"\nscore = [{{ input = \"always\" }}]\n{plans}");
    let behavior = Behavior::from_sources(&[("test.toml".to_string(), text)], &[], crate::profile::rules()).unwrap();
    Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared)
}

pub(super) const RUNS: &str = "[reflex.fight_back]\ncalm_after_seconds = 4\n[reflex.flee]\nbelow = 0.5\n";

/// In a street some way from the temple, with a rat beside it that can take so much at
/// once, and a player. The plan has begun, and nothing has happened yet.
pub(in crate::brain) fn in_the_street(plans: &str, worst_hit: u32) -> (Brain, World) {
    let rows = ["###########", "#.........#", "#.........#", "#...:::::.#", "#...::T::.#", "###########"];
    let mut town = crate::knowledge::tests::knowledge(&rows);
    let damage_per_second = f64::from(worst_hit) / 4.0;
    let rat = Beast { health: 20, worst_hit, hardest: worst_hit, damage_per_second, experience: 5, drops: true };
    town.add_beast("Rat", rat);
    let mut brain = brain_with(&format!("{plans}{RUNS}"), Shared { knowledge: Rc::new(town), ..Shared::default() });
    let mut world = world();
    world.pos = Some(Position::new(101, 101, 7));
    for (id, name, x) in [(RAT, "Rat", 102), (ANA, "Ana", 103)] {
        let thing = crate::world::tests::creature(id, name, true, 0);
        let pos = Position::new(x, 101, 7);
        world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
    }
    has(&mut world, 200, 100);
    // It has long since seen what it has on it.
    brain.in_the_game_since = Some(-100.0);
    brain.tick(&world, 1.0, &mut Vec::new());
    assert_eq!(brain.chooser.current, Some(0));
    (brain, world)
}

pub(in crate::brain) const RAT: u32 = 0x4000_0001;
pub(super) const ANA: u32 = 0x1000_0010;

pub(in crate::brain) fn has(world: &mut World, health: u32, mana: u32) {
    let stats = PlayerStats { health, max_health: 200, mana, max_mana: 100, level: 8, ..PlayerStats::default() };
    world.apply(ot_game::Report::Stats(stats), 0.0, &mut Vec::new());
}

pub(in crate::brain) fn among_snakes(island: bool) -> (Brain, World) {
    let knowledge = Rc::new(crate::knowledge::tests::with_beginners());
    let city = if island { knowledge.beginners().unwrap() } else { 0 };
    let ground = knowledge.grounds.iter().position(|g| knowledge.city_index(g.center) == Some(city)).unwrap();
    let shared = Shared { knowledge: Rc::clone(&knowledge), ..Shared::default() };
    let words = include_str!("../../../../../behavior/company.toml");
    let mut brain = brain_with(&format!("[plan.main]\nsteps = [{{ hunt = [10, 10] }}]\n{words}"), shared);
    brain.trip = Some(ground);
    brain.reflexes.pace = Default::default();
    let mut world = world();
    crate::world::tests::stand_at(&mut world, knowledge.grounds[ground].center);
    has(&mut world, 200, 100);
    world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(crate::world::tests::CLUB));
    (brain, world)
}

/// With the behaviour files as they are: an archer has come to its hunting ground, and sees
/// nothing there. Also gives the time.
pub(in crate::brain) fn out_hunting() -> (Brain, World, f64) {
    out_hunting_after(|_| ())
}

pub(super) fn out_hunting_after(prepare: impl Fn(&mut Brain)) -> (Brain, World, f64) {
    use crate::world::tests::{stand_at, ARROW, BOW};
    use ot_game::{Item, Slot};
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
    let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
    let hunt = behavior.goals.iter().position(|goal| goal.name == "hunt");
    let shared = Shared { knowledge: Rc::new(crate::knowledge::tests::islands()), ..Shared::default() };
    let mut brain = Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared);
    brain.in_the_game_since = Some(-100.0);
    // Whatever the hour is.
    brain.stay_up(true);
    brain.needs.set(needs::Need::Hunt, 1.0);
    brain.chooser.current = hunt;
    prepare(&mut brain);
    let mut world = world();
    stand_at(&mut world, Position::new(102, 102, 7));
    has(&mut world, 200, 100);
    world.inventory[Slot::LeftHand] = Some(Item::new(BOW));
    world.inventory[Slot::Belt] = Some(Item { id: ARROW, subtype: Some(50) });
    let now = comes_to_its_ground(&mut brain, &mut world, 1.0);
    assert_eq!(brain.chooser.current, hunt);
    (brain, world, now)
}

/// It sets out to hunt and gets there. Gives the time.
pub(super) fn comes_to_its_ground(brain: &mut Brain, world: &mut World, mut now: f64) -> f64 {
    let end = now + 60.0;
    while !brain.plan_fights && now < end {
        brain.tick(world, now, &mut Vec::new());
        if let Some(to) = brain.mover.goal().filter(|_| brain.trip.is_some()) {
            crate::world::tests::stand_at(world, to);
        }
        now += 0.5;
    }
    assert!(brain.plan_fights, "it hunts: {}", brain.status.activity);
    now
}

pub(in crate::brain) fn appears(world: &mut World, id: u32, name: &str, pos: Position) {
    let thing = crate::world::tests::creature(id, name, true, 0);
    world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
}

/// The bot at 100,100, out for the hunting ground there or further east, and near it Ana,
/// a friend with a rat at her.
pub(super) fn beside_ana_in_trouble(ground_at: u16) -> (Brain, World) {
    use hunting::tests::{ground, scene, ANA};
    let mut brain = brain(&format!(
        "[plan.main]\nsteps = [{{ wait = [500, 600] }}]\n[relations.standing]\nfriend = 2.0\n\
         [relations.help]\nfriends = 1.0\n{}",
        include_str!("../../../../../behavior/company.toml")
    ));
    let (world, mut knowledge) = scene(&[(ANA, "Ana", 103, 100, 30), (0x4000_0001, "Rat", 104, 100, 100)]);
    knowledge.grounds = vec![ground(ground_at, 8, 2.0, 5)];
    brain.shared.knowledge = Rc::new(knowledge);
    brain.trip = Some(0);
    for at in 0..4 {
        brain.shared.people.borrow_mut().helped("Ana", f64::from(at) * 1000.0);
    }
    (brain, world)
}

pub(super) fn skull(world: &mut World, mark: Skull) {
    world.apply(ot_game::Report::CreatureSkull { id: ANA, skull: mark }, 0.0, &mut Vec::new());
}

pub(super) fn beside_ana(brave: f64) -> (Brain, World) {
    let (mut brain, mut world) = among_snakes(false);
    brain.personality.brave = brave;
    let near = world.pos.unwrap().offset(-2, 0).unwrap();
    appears(&mut world, ANA, "Ana", near);
    (brain, world)
}

pub(super) fn gave_up(brain: &Brain, world: &World) -> bool {
    brain.shared.claims.borrow().keeps_away_from(world.pos.unwrap(), 0, brain.shared.owner)
}

pub(super) fn asks_for_place(brain: &mut Brain, world: &World, speaker: &str, text: &str, now: f64) {
    let request = Event::Heard {
        speaker: speaker.into(),
        class: ot_game::Voice::Say,
        text: text.into(),
        pos: world.pos.unwrap().offset(-1, 0),
        channel: None,
    };
    brain.on_events(world, &[request], now);
}

/// A bot on its way to the snakes, with these in sight, of whom the first stands in the
/// passage one tile wide that is the only way there. None of them has struck.
pub(super) fn on_the_way_past(foes: &[(&str, u16)], passage: char) -> (Brain, World) {
    use ot_data::monsters::{Attack, Monster, Monsters};
    let middle = format!("#T::::...{passage}{}s.s.s{}x.r.#", ".".repeat(26), ".".repeat(30));
    let side = format!("#:::::####{}#", ".".repeat(65));
    let rows: [&str; 5] = [&"#".repeat(76), &side, &middle, &side, &"#".repeat(48)];
    let mut monsters = Monsters::default();
    for (name, health, max_damage) in [("Snake", 15, 8), ("Rat", 15, 0), ("Mystery Beast", 400, 60)] {
        let bite = Attack { name: "melee".into(), interval_ms: 2000, chance: 100, max_damage, ..Attack::default() };
        let (name, attacks) = (name.to_string(), vec![bite]);
        monsters.add(Monster { name, health, experience: 10, attacks, ..Monster::default() });
    }
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
    let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
    let hunt = behavior.goals.iter().position(|goal| goal.name == "hunt");
    let mut knowledge = crate::knowledge::tests::knowledge_with(&rows, &monsters);
    let spell = |words: &str, level: u32, mana: u32| ot_data::Spell {
        words: words.into(),
        vocations: vec!["druid".into()],
        restores_health: true,
        self_target: true,
        level,
        mana,
        ..Default::default()
    };
    knowledge.healing = vec![spell("exura", 1, 10), spell("exura gran", 8, 30), spell("exura vita", 30, 80)];
    knowledge.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
    let knowledge = Rc::new(knowledge);
    let snakes = knowledge.grounds.iter().position(|g| g.monsters.iter().any(|(name, _)| name == "Snake"));
    let shared = Shared { knowledge, ..Shared::default() };
    let mut brain = Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared);
    brain.in_the_game_since = Some(-100.0);
    brain.stay_up(true);
    brain.needs.set(needs::Need::Hunt, 1.0);
    (brain.chooser.current, brain.trip) = (hunt, snakes);
    let mut world = world();
    crate::world::tests::stand_at(&mut world, Position::new(106, 102, 7));
    has(&mut world, 200, 100);
    let club = ot_game::Item::new(crate::world::tests::CLUB);
    world.inventory[ot_game::Slot::LeftHand] = Some(club);
    for (i, (name, x)) in foes.iter().enumerate() {
        appears(&mut world, RAT + i as u32, name, Position::new(*x, 102, 7));
    }
    (brain, world)
}

/// What it does in these seconds. It gets where it steps.
pub(super) fn does(brain: &mut Brain, world: &mut World, seconds: std::ops::Range<u32>) -> Vec<Deed> {
    let mut all = Vec::new();
    for quarter in seconds.start * 4..seconds.end * 4 {
        let (now, mut out, mut events) = (f64::from(quarter) * 0.25, Vec::new(), Vec::new());
        brain.tick(world, now, &mut out);
        let steps = out.iter().filter_map(|deed| if let Deed::Walk(dir) = deed { Some(*dir) } else { None });
        for dir in steps {
            let from = world.pos.unwrap();
            let to = from.step(dir).unwrap();
            world.begin_frame();
            world.apply(ot_game::Report::CreatureMove { from, stack_pos: 1, to }, now, &mut events);
            world.pos = Some(to);
            world.end_frame(&mut events);
        }
        brain.on_events(world, &events, now);
        all.extend(out);
    }
    all
}

pub(super) const HAM: u16 = 3582;

/// A bot that got away with some mana left, where something to eat is known, with the
/// behaviour files as they are and more wish to hunt than for anything else.
pub(super) fn back_from_a_flight(arms: u16, food: bool) -> (Brain, World) {
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
    let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
    let mut knowledge = crate::knowledge::tests::islands();
    knowledge.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
    let shared = Shared { knowledge: Rc::new(knowledge), ..Shared::default() };
    let mut brain = Brain::new(Rc::new(behavior), Personality::default(), Vec::new(), Rng::seeded(7), shared);
    brain.in_the_game_since = Some(-100.0);
    brain.stay_up(true);
    brain.needs.set(needs::Need::Hunt, 1.0);
    // It never was down to its last.
    brain.drained = false;
    let mut world = world();
    crate::world::tests::stand_at(&mut world, Position::new(102, 102, 7));
    world.inventory[ot_game::Slot::LeftHand] = Some(ot_game::Item::new(arms));
    world.inventory[ot_game::Slot::Belt] = food.then(|| ot_game::Item::new(HAM));
    (brain, world)
}

pub(super) fn hunts(brain: &Brain) -> bool {
    brain.chooser.current.is_some_and(|goal| brain.behavior.goals[goal].name == "hunt")
}

pub(super) const HAM_PRICE: u32 = 8;
pub(super) const POTION_PRICE: u32 = 56;

/// A bot in a town whose one shop sells these things for so much, with this in its hand
/// and so much gold in the bank. Its last mana potion is just gone.
pub(super) fn beside_a_shop(arms: u16, bag: bool, gold: u32, wares: &[(u16, u32)]) -> (Brain, World) {
    use ot_data::monsters::{Attack, Monster, Monsters};
    let rows = [
        "##############################",
        "#:::::.......................#",
        "#:T:::..N............s..s..s.#",
        "#:::::.......................#",
        "##############################",
    ];
    let bite = Attack { name: "melee".into(), interval_ms: 2000, chance: 100, max_damage: 8, ..Attack::default() };
    let snake = Monster { name: "Snake".into(), health: 15, experience: 10, attacks: vec![bite], ..Monster::default() };
    let mut monsters = Monsters::default();
    monsters.add(snake);
    let mut town = crate::knowledge::tests::knowledge_with(&rows, &monsters);
    town.learn_foods(&[ot_data::foods::Food { item: HAM, filling: 30 }]);
    let wares = wares.iter().map(|&(item, charges)| ot_data::npcs::Ware { item, charges, pays: 0 });
    town.learn_wares("Rashid", wares.collect());
    let (mut brain, mut world) = back_from_a_flight(arms, false);
    if arms == crate::world::tests::ROD {
        brain.shared.vocation = "druid".into();
        brain.pack.set_vocation("druid");
    }
    brain.shared.knowledge = Rc::new(town);
    brain.mover = Mover::new(Rc::clone(&brain.shared.knowledge));
    brain.pack.shops.learn_balance(gold, 0.0);
    brain.reflexes.refused.insert("mana potion".into(), 1e9);
    if bag {
        brain.pack = std::mem::take(&mut brain.pack).with_open_bag(0);
        world.inventory[ot_game::Slot::Back] = Some(ot_game::Item::new(crate::world::tests::OLD_SHOE));
        world.containers.insert(0, crate::world::Container { capacity: 20, ..Default::default() });
    }
    world.stats.free_capacity = 100_000;
    (brain, world)
}
