use super::helpers::*;
use crate::brain::*;
use crate::world::tests::{DEAD_HUMAN, HOLE, ME, POTION};
use ot_game::{Condition, Item, PartyMark, Skull, Slot};

fn ready(island: bool, hunted: f64) -> (Brain, World) {
    let (mut brain, mut world) = among_snakes(island);
    world.rules = Box::leak(Box::new(ot_game::Rules { daily_restart: Some((0, 0)), ..*world.rules }));
    brain.in_the_game_since = Some(-100.0);
    world.inventory[Slot::Belt] = Some(Item::new(POTION));
    brain.clock = || 100_000.0;
    brain.shared.name = "Wisp".into();
    brain.shared.born = "Spark".into();
    brain.shared.people.borrow_mut().hunted_today(1, hunted);
    brain.personality.brave = 1.0;
    brain.rng = Rng::seeded(2);
    let behavior = Rc::make_mut(&mut brain.behavior);
    behavior.reflexes.heal =
        Some(reflexes::Heal { below: 0.6, potions: vec!["health potion".into()], mana_potions: vec![] });
    behavior.mood = Some(data::MoodDef { players: false, days: 7, hours: (1.0, 1.0), now: "wisp".into() });
    behavior.temperaments.real_players = RealPlayers::Full;
    behavior.hunts.far_from_safety = 2;
    (brain, world)
}

fn turn(brain: &mut Brain, world: &World, now: f64) -> Vec<Deed> {
    let mut out = Vec::new();
    brain.tick(world, now, &mut out);
    out
}

#[test]
fn even_named_outright_it_has_to_be_fit_for_it() {
    for why in [
        "friendly", "killer", "skull", "marked", "fighting", "band", "party", "island", "short", "late", "other",
        "asked", "orange",
    ] {
        let (mut brain, mut world) = ready(why == "island", if why == "short" { 7199.0 } else { 7200.0 });
        match why {
            "friendly" => brain.temper.name = "friendly".into(),
            "killer" => brain.temper.attacks = true,
            "skull" => world.creatures.get_mut(&ME).unwrap().skull = Skull::White,
            "orange" => world.creatures.get_mut(&ME).unwrap().skull = Skull::Orange,
            "marked" => world.conditions = world.conditions.with(Condition::ProtectionZoneBlock),
            "fighting" => world.conditions = world.conditions.with(Condition::InAFight),
            "band" => brain.shared.bands.borrow_mut().begin(brain.shared.owner, world.pos.unwrap(), vec![2]),
            "party" => world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Member,
            "late" => brain.clock = || 169_200.0,
            "other" => brain.shared.name = "Ember".into(),
            "asked" => asks_for_place(&mut brain, &world, "Visitor", "please go", 0.0),
            _ => {}
        }
        brain.feels_the_hour(&world, 1.0);
        assert!(!brain.bored(), "{why}");
        assert_eq!(brain.shared.bands.borrow().mood_day, None, "{why}");
    }
}

#[test]
fn it_must_be_ready_both_to_take_the_mood_and_to_pick_a_fight() {
    for why in ["hurt", "nothing left", "healing off", "low mana", "just in"] {
        for already_bored in [false, true] {
            let (mut brain, mut world) = encounter(true);
            if already_bored {
                brain.feels_the_hour(&world, 0.0);
                assert!(brain.bored());
            }
            match why {
                "hurt" => world.stats.health = 160,
                "nothing left" => world.inventory[Slot::Belt] = None,
                "low mana" => {
                    world.inventory[Slot::LeftHand] = Some(Item::new(crate::world::tests::ROD));
                    world.stats.mana = 60;
                }
                "healing off" => Rc::make_mut(&mut brain.behavior).reflexes.heal = None,
                _ => brain.in_the_game_since = Some(0.0),
            }
            assert!(!strike(&mut brain, &world), "{why}");
            assert_eq!(brain.bored(), already_bored, "{why}");
            assert_eq!(brain.shared.bands.borrow().mood_day.is_some(), already_bored, "{why}");
        }
    }
}

#[test]
fn asked_to_leave_even_off_the_ground() {
    let (mut brain, mut world) = encounter(true);
    brain.trip = None;
    brain.feels_the_hour(&world, 1.0);
    assert!(brain.bored() && brain.hunting_ground().is_none());
    world.creatures.get_mut(&ME).unwrap().name = "Wisp".into();
    asks_for_place(&mut brain, &world, "Visitor", "Ember please go", 1.1);
    assert!(brain.bored());
    asks_for_place(&mut brain, &world, "Visitor", "Wisp please go", 1.2);
    assert!(brain.mood_over() && !brain.giving_way(1.2));
}

#[test]
fn only_one_even_if_it_dies_or_goes_home_or_is_called_off() {
    for end in ["time", "death", "logout", "red", "black", "orange", "request", "off", "disconnect"] {
        let (mut brain, mut world) = ready(false, 7200.0);
        let (mut other, elsewhere) = ready(false, 7200.0);
        other.shared.owner = 2;
        other.shared.name = "Ember".into();
        Rc::make_mut(&mut other.behavior).mood.as_mut().unwrap().now = "Ember".into();
        other.shared.bands = Rc::clone(&brain.shared.bands);
        turn(&mut brain, &world, 1.0);
        assert!(brain.bored() && brain.temper.attacks);
        assert!(brain.lasting().contains(&"is bored and in a mood for trouble".to_string()));
        other.feels_the_hour(&elsewhere, 1.0);
        assert!(!other.bored());
        match end {
            "time" => brain.clock = || 103_600.0,
            "death" => brain.on_events(&world, &[Event::Died], 1.2),
            "logout" => brain.leave(&mut Vec::new()),
            "red" => world.creatures.get_mut(&ME).unwrap().skull = Skull::Red,
            "black" => world.creatures.get_mut(&ME).unwrap().skull = Skull::Black,
            "orange" => world.creatures.get_mut(&ME).unwrap().skull = Skull::Orange,
            "request" => {
                Rc::make_mut(&mut brain.behavior).company.stays = 1.0;
                asks_for_place(&mut brain, &world, "Visitor", "please go", 1.2);
                assert!(brain.news().iter().any(|s| s.ends_with("to leave the place, and goes")));
            }
            "off" => {
                let mut rules = (*brain.behavior).clone();
                rules.mood = None;
                brain.set_behavior(Rc::new(rules));
            }
            _ => {}
        }
        if end != "disconnect" {
            turn(&mut brain, &world, 1.5);
            assert!(!brain.bored() && !brain.temper.attacks, "{end}");
            if matches!(end, "red" | "black" | "orange") {
                assert_eq!(brain.had_it_coming(&world, "Visitor"), end != "orange");
            }
            assert!(brain.lasting().contains(&"is no longer in a mood for trouble".to_string()), "{end}");
        }
        drop(brain);
        other.feels_the_hour(&elsewhere, 3.0);
        assert!(!other.bored(), "{end}");
        other.clock = || 186_400.0;
        other.shared.people.borrow_mut().hunted_today(2, 7200.0);
        other.feels_the_hour(&elsewhere, 5.0);
        assert!(other.bored(), "{end}");
    }
}

fn encounter(passage: bool) -> (Brain, World) {
    encounter_at(passage, -1)
}

fn encounter_at(passage: bool, dx: i32) -> (Brain, World) {
    let (brain, mut world) = ready(false, 7200.0);
    let at = world.pos.unwrap().offset(dx, 0).unwrap();
    appears(&mut world, ANA, "Ember", at);
    world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(8);
    let foe = world.creatures.get_mut(&ANA).unwrap();
    foe.health_percent = 20;
    foe.speed = world.rules.walking.speed_at(7);
    if passage {
        let beside = at.offset(0, 1).unwrap();
        world.tiles.entry(beside).or_default().push(crate::world::Entry::Item(Item::new(HOLE)));
    }
    brain.shared.bots.borrow_mut().insert("ember".into());
    brain.shared.online.borrow_mut().insert("ember".into());
    (brain, world)
}

fn strike(brain: &mut Brain, world: &World) -> bool {
    [1.0, 2.0, 3.0].into_iter().any(|at| turn(brain, world, at).contains(&Deed::Attack(ANA)))
}

#[test]
fn the_same_gate_before_the_first_blow_and_the_next_even_under_full() {
    for why in [
        "real",
        "offline",
        "unknown",
        "unread",
        "friend",
        "partner",
        "weak",
        "safety",
        "listed",
        "peace",
        "just in",
        "bystander",
        "another skull",
    ] {
        for started in [false, true] {
            let (mut brain, mut world) = encounter(started || why != "just in");
            if started {
                assert!(strike(&mut brain, &world));
            }
            match why {
                "real" => {
                    brain.shared.bots.borrow_mut().clear();
                    brain.shared.online.borrow_mut().clear();
                }
                "bystander" | "another skull" => {
                    let at = world.pos.unwrap().offset(if why == "bystander" { 1 } else { 4 }, 0).unwrap();
                    appears(&mut world, ANA + 1, "Visitor", at);
                    if why == "another skull" {
                        world.creatures.get_mut(&(ANA + 1)).unwrap().skull = Skull::White;
                    }
                }
                "unknown" => brain.shared.bots.borrow_mut().clear(),
                "unread" => world.unread = true,
                "offline" => brain.shared.online.borrow_mut().clear(),
                "friend" => {
                    for at in [0.0, 2000.0, 4000.0] {
                        brain.shared.people.borrow_mut().helped("Ember", at);
                    }
                }
                "partner" => brain.shared.people.borrow_mut().hunts_with("Ember", 0.0),
                "weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(1),
                "safety" => Rc::make_mut(&mut brain.behavior).hunts.far_from_safety = 50,
                "listed" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ember".into()),
                "peace" => {
                    brain.shared.bands.borrow_mut().peace.begin("Ember", 100_000, 3600, true);
                }
                _ if started => {
                    world.tiles.get_mut(&world.creatures[&ANA].pos.offset(0, 1).unwrap()).unwrap().pop();
                    brain.on_events(&world, &[Event::CreatureGone { id: ANA }], 3.5);
                }
                _ => {}
            }
            if started {
                assert!(turn(&mut brain, &world, 4.0).contains(&Deed::Attack(0)), "{why}");
            } else {
                assert!(!strike(&mut brain, &world), "{why}");
            }
            assert!(brain.bored() && brain.reflexes.target().is_none(), "{why}");
            assert!(!brain.mood_allows(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), 4.0), "{why}");
        }
    }
}

#[test]
fn even_a_real_friend_beside_the_victim_stops_the_attack() {
    let (mut brain, mut world) = encounter(true);
    assert!(strike(&mut brain, &world));
    for at in [0.0, 2000.0, 4000.0] {
        brain.shared.people.borrow_mut().helped("Visitor", at);
    }
    assert!(brain.shared.people.borrow().tie("Visitor").good());
    let at = world.creatures[&ANA].pos.offset(3, 0).unwrap();
    appears(&mut world, ANA + 1, "Visitor", at);
    assert!(turn(&mut brain, &world, 4.0).contains(&Deed::Attack(0)));
}

#[test]
fn with_players_off_full_still_takes_the_first_quarrel_before_testing_easy() {
    let (mut brain, mut world) = encounter(true);
    let at = world.pos.unwrap().offset(0, 1).unwrap();
    appears(&mut world, ANA + 1, "Spark", at);
    brain.shared.bots.borrow_mut().insert("spark".into());
    brain.shared.online.borrow_mut().insert("spark".into());
    let other = world.creatures.get_mut(&(ANA + 1)).unwrap();
    other.health_percent = 20;
    other.speed = world.rules.walking.speed_at(7);
    brain.temper.quarrels = 1.0;
    for name in ["Ember", "Spark"] {
        brain.quarrels.has_beside(name, 1.0, 0.0);
    }
    turn(&mut brain, &world, 0.5);
    assert!(brain.bored() && !brain.mood_players());
    assert_eq!(brain.behavior.temperaments.real_players, RealPlayers::Full);
    // Both are present and fair game on main. Whichever comes first is now too weak.
    let first = brain.quarrels.fights(1.0, |_| true).unwrap();
    let second = brain.quarrels.fights(1.0, |name| name != first).unwrap();
    let id = |name| hunting::opponent(&world, &brain.shared.knowledge, world.pos.unwrap(), name).unwrap();
    let (first, second) = (id(first), id(second));
    world.creatures.get_mut(&first).unwrap().speed = world.rules.walking.speed_at(1);
    let main = hunting::goes_for(true, true, &[second], Some(first), None);
    for at in [1.0, 2.0, 3.0] {
        turn(&mut brain, &world, at);
        assert_eq!(brain.reflexes.target(), main);
    }
    assert!(brain.mood_allows(&world, &world.creatures[&second], &brain.shared.people.borrow(), 3.0));
}

#[test]
fn only_in_a_mood_does_a_quarrel_wait_for_the_attack_order_before_walking() {
    for mood in [false, true] {
        let (mut brain, world) = encounter_at(true, -4);
        brain.temper.attacks = !mood;
        brain.temper.quarrels = 1.0;
        brain.quarrels.has_beside("Ember", 1.0, 0.0);
        // The first second has the same cooldown as the second after another attack.
        let out = turn(&mut brain, &world, 0.5);
        assert_eq!(brain.bored(), mood);
        assert_eq!(brain.quarrels.fights(0.5, |_| true), Some("Ember"));
        assert_eq!(brain.prowl.following(), None);
        assert!(!out.contains(&Deed::Attack(ANA)));
        assert_eq!(brain.mover.goal(), (!mood).then_some(world.creatures[&ANA].pos));
        if mood {
            assert!(!out.iter().any(|d| matches!(d, Deed::Walk(_) | Deed::AutoWalk(_))));
            brain.shared.online.borrow_mut().clear();
            brain.keep_the_peace(&world, 0.6, &mut Vec::new());
            assert_eq!(brain.mover.goal(), None);
        }
    }
}

#[test]
fn the_walk_ends_with_permission_even_before_the_first_blow() {
    for why in ["offline", "over", "gone"] {
        let (mut brain, mut world) = encounter_at(true, -4);
        let at = world.creatures[&ANA].pos;
        assert!(strike(&mut brain, &world));
        assert_eq!(brain.mover.goal(), Some(at));
        match why {
            "offline" => brain.shared.online.borrow_mut().clear(),
            "over" => brain.end_mood(),
            _ => {
                world.creatures.get_mut(&ANA).unwrap().visible = false;
                brain.on_events(&world, &[Event::CreatureGone { id: ANA }], 3.5);
            }
        }
        let mut out = Vec::new();
        brain.keep_the_peace(&world, 4.0, &mut out);
        assert!(out.contains(&Deed::Attack(0)), "{why}");
        assert_eq!(brain.mover.goal(), None, "{why}");
    }
}

#[test]
fn it_does_not_follow_an_unseen_player_in_a_mood() {
    let (mut brain, mut world) = encounter_at(true, -6);
    let at = world.pos.unwrap().offset(2, 0).unwrap();
    appears(&mut world, ANA + 1, "Visitor", at);
    assert!(!strike(&mut brain, &world));
    assert_eq!(brain.prowl.following(), Some(ANA));
    assert_eq!(brain.mover.goal(), None);
    world.creatures.get_mut(&ANA).unwrap().visible = false;
    turn(&mut brain, &world, 4.0);
    assert_eq!(brain.prowl.following(), None);
}

#[test]
fn it_puts_the_catch_back_on_and_hides_when_time_runs_out_mid_fight() {
    let (mut brain, mut world) = encounter(true);
    assert!(strike(&mut brain, &world));
    world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
    brain.clock = || 103_610.0;
    assert!(!brain.shared.people.borrow().picked_on("Ember", 3610.0));
    let out = turn(&mut brain, &world, 3610.0);
    assert!(out.contains(&Deed::Attack(0)));
    assert!(out.iter().any(|d| matches!(d, Deed::FightModes { secure: true, .. })));
    assert!(!brain.bored() && brain.prowl.lies_in_wait());
}

#[test]
fn even_after_an_hour_it_can_run_from_its_victim_but_cannot_fight_or_call_friends() {
    let (mut brain, mut world) = encounter(true);
    Rc::make_mut(&mut brain.behavior).reflexes.fight_back = Some(reflexes::FightBack { calm_after_seconds: 4.0 });
    assert!(strike(&mut brain, &world));
    brain.temper.fights_back = 1.0;
    for now in 4..=16 {
        let now = f64::from(now);
        assert!(brain.reflexes.struck_by(ANA, now));
        turn(&mut brain, &world, now);
    }
    assert_eq!(brain.duels.needs_help(), Some((ANA, false)));
    brain.clock = || 103_610.0;
    world.creatures.get_mut(&ANA).unwrap().name = "EMBER".into();
    assert!(!brain.shared.people.borrow().picked_on("Ember", 3610.0));
    for now in [3610.0, 3611.0, 3612.0] {
        assert!(brain.reflexes.struck_by(ANA, now));
        let out = turn(&mut brain, &world, now);
        assert!(brain.mood_over());
        assert!(!out.contains(&Deed::Attack(ANA)));
        assert_eq!(brain.reflexes.target(), None);
        assert!(brain.shared.bands.borrow().calls.is_empty());
    }
    assert!(brain.fleeing);
}

#[test]
fn a_kill_keeps_the_peace_even_if_the_victim_breaks_it_and_two_end_the_mood() {
    let (mut brain, mut world) = encounter(true);
    assert!(strike(&mut brain, &world));
    let fell = Event::CreatureHealth { id: ANA, old: 20, new: 0 };
    brain.on_events(&world, &[fell], 3.5);
    assert!(brain.shared.bands.borrow().peace.holds("Ember", 100_001));
    brain.shared.bands.borrow_mut().peace.end("Ember", 100_010);
    assert!(turn(&mut brain, &world, 4.0).contains(&Deed::Attack(0)));
    assert!(brain.bored());
    assert!(!brain.mood_allows(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), 4.0));
    let at = world.pos.unwrap().offset(1, 0).unwrap();
    appears(&mut world, ANA + 1, "Spark", at);
    brain.reflexes.struck_player(&world.creatures[&(ANA + 1)], 5.0);
    brain.on_events(&world, &[Event::CreatureHealth { id: ANA + 1, old: 100, new: 0 }], 5.1);
    assert!(!brain.bored());
}

#[test]
fn a_witnessed_death_between_turns_counts_once_even_from_out_of_reach() {
    for dx in [-1, -4] {
        let (mut brain, world) = encounter_at(true, dx);
        assert!(strike(&mut brain, &world));
        assert_eq!(brain.reflexes.struck_players.is_empty(), dx == -4);
        brain.on_events(&world, &[Event::CreatureHealth { id: ANA, old: 20, new: 0 }], 3.5);
        assert!(brain.shared.bands.borrow().peace.holds("Ember", 100_001));
        assert_eq!(brain.shared.people.borrow().fallen_today, ["ember"]);
    }
}

#[test]
fn a_fight_given_up_for_lack_of_progress_leaves_no_claim_on_the_body() {
    let (mut brain, mut world) = encounter(true);
    assert!(strike(&mut brain, &world));
    turn(&mut brain, &world, 4.0);
    assert_eq!(brain.reflexes.target(), Some(ANA));
    assert!(turn(&mut brain, &world, 50.0).contains(&Deed::Attack(0)));
    assert_eq!(brain.reflexes.target(), None);
    let at = world.creatures.remove(&ANA).unwrap().pos;
    let tile = world.tiles.get_mut(&at).unwrap();
    tile.retain(|entry| *entry != crate::world::Entry::Creature(ANA));
    tile.push(crate::world::Entry::Item(Item::new(DEAD_HUMAN)));
    turn(&mut brain, &world, 51.0);
    assert!(!brain.pack.has_bodies());
}

#[test]
fn only_a_death_it_saw_gives_it_the_body_of_its_prey() {
    for died in [true, false] {
        let (mut brain, mut world) = encounter(true);
        assert!(strike(&mut brain, &world));
        let at = world.creatures[&ANA].pos;
        let tile = world.tiles.get_mut(&at).unwrap();
        tile.retain(|entry| *entry != crate::world::Entry::Creature(ANA));
        tile.push(crate::world::Entry::Item(Item::new(DEAD_HUMAN)));
        if died {
            let foe = world.creatures.get_mut(&ANA).unwrap();
            foe.health_percent = 0;
            foe.visible = false;
        } else {
            world.creatures.remove(&ANA);
        }
        brain.on_events(&world, &[Event::CreatureGone { id: ANA }], 3.5);
        turn(&mut brain, &world, 4.0);
        assert_eq!(brain.pack.has_prey(), died);
        assert_eq!(brain.pack.has_bodies(), died);
    }
}

#[test]
fn a_death_with_the_mood_off_does_not_count_towards_it() {
    let (mut brain, world) = encounter(true);
    Rc::make_mut(&mut brain.behavior).mood = None;
    brain.temper.attacks = true;
    assert!(strike(&mut brain, &world));
    brain.on_events(&world, &[Event::CreatureHealth { id: ANA, old: 20, new: 0 }], 3.5);
    assert!(brain.shared.bands.borrow().peace.holds("Ember", 100_001));
    assert!(brain.shared.people.borrow().fallen_today.is_empty());
    brain.shared.people.borrow_mut().fallen_today.push("earlier".into());
    brain.clock = || 186_400.0;
    brain.feels_the_hour(&world, 5.0);
    assert_eq!(brain.shared.people.borrow().fallen_today, ["earlier"]);
}

#[test]
fn off_takes_the_same_turns_and_draws_as_an_old_file() {
    let plan = "[plan.main]\nsteps = [{ wait = 5 }]\n";
    let plain = brain(plan);
    let disabled = brain(&format!("{plan}[players.mood]\non = false\nnow = 'Wisp'"));
    for killer in [false, true] {
        let (mut old, world) = encounter(true);
        let (mut off, _) = encounter(true);
        Rc::make_mut(&mut old.behavior).mood.clone_from(&plain.behavior.mood);
        Rc::make_mut(&mut off.behavior).mood.clone_from(&disabled.behavior.mood);
        for bot in [&mut old, &mut off] {
            bot.temper.attacks = killer;
            bot.shared.bots.borrow_mut().clear();
            bot.shared.online.borrow_mut().clear();
        }
        let mut attacked = false;
        for at in [1.0, 2.0, 3.0, 4.0] {
            let deeds = turn(&mut old, &world, at);
            attacked |= deeds.contains(&Deed::Attack(ANA));
            assert_eq!(deeds, turn(&mut off, &world, at));
            assert_eq!(old.rng.clone().next_u64(), off.rng.clone().next_u64());
        }
        assert_eq!(attacked, killer);
    }
}

#[test]
fn it_waits_out_a_possible_login_and_a_witness() {
    let (mut brain, mut world) = encounter(false);
    assert!(!strike(&mut brain, &world));
    let at = world.pos.unwrap().offset(1, 0).unwrap();
    appears(&mut world, ANA + 1, "Visitor", at);
    assert!(!turn(&mut brain, &world, 32.0).contains(&Deed::Attack(ANA)));
    world.creatures.get_mut(&(ANA + 1)).unwrap().visible = false;
    assert!([33.0, 34.0, 35.0].into_iter().any(|at| turn(&mut brain, &world, at).contains(&Deed::Attack(ANA))));
}

#[test]
fn it_can_pick_a_fight_with_a_bot_under_each_setting_for_real_players() {
    for setting in [RealPlayers::Off, RealPlayers::Defend, RealPlayers::Full] {
        let (mut brain, world) = encounter(true);
        Rc::make_mut(&mut brain.behavior).temperaments.real_players = setting;
        assert!(strike(&mut brain, &world));
        assert!(brain.bored());
    }
}

#[test]
fn the_late_hour_cannot_take_over_when_the_mood_ends() {
    let (mut brain, world) = ready(false, 6.0 * 3600.0);
    brain.clock = || 168_800.0;
    brain.temper.late = 1.0;
    Rc::make_mut(&mut brain.behavior).temperaments.kinds.push(temperament::Temperament {
        chance: 1.0,
        late: 1.0,
        ..temperament::Temperament::neutral()
    });
    brain.feels_the_hour(&world, 1.0);
    assert!(brain.bored());
    brain.clock = || 172_400.0;
    turn(&mut brain, &world, 2.0);
    assert!(!brain.bored() && !brain.temper.attacks);
}

fn visitor(level: Option<u16>) -> (Brain, World) {
    let (mut brain, mut world) = encounter(true);
    brain.shared.bots.borrow_mut().clear();
    brain.shared.online.borrow_mut().clear();
    let rules = Rc::make_mut(&mut brain.behavior);
    rules.mood.as_mut().unwrap().players = true;
    rules.temperaments.real_players = RealPlayers::Defend;
    rules.reflexes.fight_back = Some(reflexes::FightBack { calm_after_seconds: 4.0 });
    world.rules = looks::tests::with_looks(&world);
    let foe = world.creatures.get_mut(&ANA).unwrap();
    foe.health_percent = 100;
    foe.speed = world.rules.walking.speed_at(6);
    if let Some(level) = level {
        answer(&mut world, level);
    }
    (brain, world)
}

fn answer(world: &mut World, level: u16) {
    let text = format!("You see Ember (Level {level}). She is a druid.");
    world.apply(ot_game::Report::TextMessage { class: ot_game::Notice::Look, text }, 0.0, &mut Vec::new());
    assert_eq!(world.level("Ember"), Some(level));
}

#[test]
fn the_mood_needs_its_own_switch_even_under_full_and_a_real_answer_even_after_waiting() {
    for mode in [RealPlayers::Off, RealPlayers::Defend, RealPlayers::Full] {
        for enabled in [false, true] {
            let (mut brain, mut world) = visitor(None);
            let rules = Rc::make_mut(&mut brain.behavior);
            rules.temperaments.real_players = mode;
            rules.mood.as_mut().unwrap().players = enabled;
            let allowed = enabled && mode != RealPlayers::Off;
            let mut looks = 0;
            for now in [1.0, 2.0, 3.0, 6.0] {
                let deeds = turn(&mut brain, &world, now);
                assert!(!deeds.contains(&Deed::Attack(ANA)));
                looks += deeds.iter().filter(|d| matches!(d, Deed::LookAt { .. })).count();
            }
            assert_eq!(looks, usize::from(allowed));
            assert!(brain.bored());
            // The speed would now rule it out, the answer alone counts.
            world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(60);
            answer(&mut world, 6);
            let hit = [7.0, 8.0, 9.0].into_iter().any(|at| turn(&mut brain, &world, at).contains(&Deed::Attack(ANA)));
            assert_eq!(hit, allowed);
        }
    }
}

#[test]
fn an_unanswered_look_expires_and_the_hunt_goes_on() {
    let (mut brain, mut world) = visitor(None);
    let mut looked = false;
    for now in [1.0, 2.0, 3.0] {
        let out = turn(&mut brain, &world, now);
        looked |= out.iter().any(|d| matches!(d, Deed::LookAt { .. }));
        assert!(!out.contains(&Deed::Attack(ANA)));
    }
    assert!(looked && brain.looks.waits_for(&world, "Ember", 3.0));
    assert!(!brain.looks.waits_for(&world, "Ember", 7.0));
    let at = world.pos.unwrap().offset(1, 0).unwrap();
    appears(&mut world, RAT, "Snake", at);
    let mut hunted = false;
    for now in [7.0, 8.0, 9.0] {
        let out = turn(&mut brain, &world, now);
        assert!(!out.contains(&Deed::Attack(ANA)));
        hunted |= out.contains(&Deed::Attack(RAT));
    }
    assert!(hunted && brain.bored());
}

#[test]
fn an_old_level_needs_a_fresh_answer() {
    let (mut brain, mut world) = visitor(Some(6));
    let mut looked = false;
    for now in [701.0, 702.0, 703.0] {
        let out = turn(&mut brain, &world, now);
        looked |= out.iter().any(|d| matches!(d, Deed::LookAt { .. }));
        assert!(!out.contains(&Deed::Attack(ANA)));
    }
    assert!(looked);
    let text = "You see Ember (Level 6). She is a druid.".into();
    world.apply(ot_game::Report::TextMessage { class: ot_game::Notice::Look, text }, 704.0, &mut Vec::new());
    assert!([704.0, 705.0, 706.0].into_iter().any(|at| turn(&mut brain, &world, at).contains(&Deed::Attack(ANA))));
}

#[test]
fn only_the_first_blow_requires_a_healthy_player() {
    let (mut brain, mut world) = visitor(Some(6));
    world.creatures.get_mut(&ANA).unwrap().health_percent = 80;
    assert!(!strike(&mut brain, &world));
    let (mut brain, mut world) = visitor(Some(6));
    assert!(strike(&mut brain, &world));
    world.creatures.get_mut(&ANA).unwrap().health_percent = 35;
    let loss = Event::CreatureHealth { id: ANA, old: 100, new: 35 };
    brain.on_events(&world, &[loss], 4.0);
    turn(&mut brain, &world, 4.0);
    assert_eq!(brain.reflexes.target(), Some(ANA));
}

#[test]
fn redrawing_a_visible_player_can_reveal_a_fight() {
    for enabled in [false, true] {
        let (mut brain, mut world) = visitor(Some(6));
        Rc::make_mut(&mut brain.behavior).mood.as_mut().unwrap().players = enabled;
        let pos = world.creatures[&ANA].pos;
        let mut redraw = |world: &mut World, percent| {
            let mut thing = crate::world::tests::creature(ANA, "Ember", true, 0);
            let ot_game::Thing::Creature(block) = &mut thing else { unreachable!() };
            block.health_percent = percent;
            let mut events = Vec::new();
            brain.begin_frame(world);
            world.apply(ot_game::Report::TileReplace { pos, things: Some(vec![thing]) }, 0.5, &mut events);
            world.end_frame(&mut events);
            brain.on_events(world, &events, 0.5);
            events
        };
        let loss = Event::CreatureHealth { id: ANA, old: 100, new: 95 };
        assert_eq!(redraw(&mut world, 95).contains(&loss), enabled);
        assert!(redraw(&mut world, 95).is_empty());
        assert!(redraw(&mut world, 100).is_empty());
        world.apply(ot_game::Report::TileRemove { pos, stack_pos: 0 }, 0.5, &mut Vec::new());
        assert_eq!(redraw(&mut world, 95), [Event::CreatureAppeared { id: ANA }]);
        assert_eq!(brain.skull_hunt.fighting.contains_key("ember"), enabled);
    }
}

#[test]
fn even_a_small_unexplained_loss_counts_through_a_reload() {
    for logged in [false, true] {
        let (mut brain, mut world) = visitor(Some(6));
        brain.feels_the_hour(&world, 0.0);
        assert!(brain.bored() && !brain.tracks_players());
        world.creatures.get_mut(&ANA).unwrap().health_percent = 95;
        if logged {
            brain.on_blow(&world, "Ember loses 5 hitpoints due to an attack by a snake.", 0.5);
        } else {
            brain.on_events(&world, &[Event::CreatureHealth { id: ANA, old: 100, new: 95 }], 0.5);
        }
        brain.set_behavior(Rc::clone(&brain.behavior));
        brain.meet_skulls(&world, world.pos.unwrap(), 1.0);
        let allowed = |now| brain.mood_allows(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), now);
        assert!(!allowed(1.0));
        assert!(allowed(1.0 + duel::LET_GO_SECONDS));
    }
}

#[test]
fn only_monsters_within_three_tiles_of_the_player_count() {
    let (mut brain, mut world) = visitor(Some(6));
    brain.feels_the_hour(&world, 0.0);
    brain.meet_skulls(&world, world.pos.unwrap(), 1.0);
    let at = world.creatures[&ANA].pos;
    appears(&mut world, RAT, "Snake", at.offset(4, 0).unwrap());
    assert!(brain.mood_allows(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), 1.0));
    world.creatures.get_mut(&RAT).unwrap().visible = false;
    assert!(strike(&mut brain, &world));
    world.creatures.get_mut(&RAT).unwrap().visible = true;
    brain.check_mood(&world, 4.0);
    assert!(brain.bored());
    world.creatures.get_mut(&RAT).unwrap().pos = at.offset(3, 0).unwrap();
    brain.check_mood(&world, 5.0);
    assert!(brain.mood_over());
}

#[test]
fn real_players_have_the_same_protection_on_every_turn() {
    for why in [
        "switch",
        "off",
        "no looks",
        "no level",
        "only online",
        "only roster",
        "unread",
        "friend",
        "hunted together",
        "party",
        "our party",
        "listed",
        "peace",
        "asked",
        "monster",
        "fighting",
        "beginners",
        "weak",
        "not easy",
        "safety",
        "protection zone",
        "gone",
        "friend nearby",
        "helper",
        "new login",
        "another skull",
    ] {
        for started in [false, true] {
            let (mut brain, mut world) = visitor(Some(6));
            Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Full;
            brain.feels_the_hour(&world, 0.0);
            assert!(brain.bored());
            if started {
                assert!(strike(&mut brain, &world), "{why}");
            }
            let at = world.creatures[&ANA].pos.offset(0, -1).unwrap();
            match why {
                "switch" => Rc::make_mut(&mut brain.behavior).mood.as_mut().unwrap().players = false,
                "off" => Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Off,
                "no level" => {
                    let login = ot_game::Report::SelfAppear { player_id: ME, can_report_bugs: false };
                    world.apply(login, 0.1, &mut Vec::new());
                    assert!(world.level("Ember").is_none());
                }
                "no looks" => world.rules = Box::leak(Box::new(ot_game::Rules { looks: None, ..*world.rules })),
                "only online" => {
                    brain.shared.online.borrow_mut().insert("ember".into());
                }
                "only roster" => {
                    brain.shared.bots.borrow_mut().insert("ember".into());
                }
                "unread" => world.unread = true,
                "friend" | "friend nearby" => {
                    let name = if why == "friend" { "Ember" } else { "Spark" };
                    for at in [0.0, 2000.0, 4000.0] {
                        brain.shared.people.borrow_mut().helped(name, at);
                    }
                    if why == "friend nearby" {
                        appears(&mut world, ANA + 1, name, at);
                    }
                }
                "hunted together" => brain.shared.people.borrow_mut().hunts_with("Ember", 0.0),
                "party" => world.creatures.get_mut(&ANA).unwrap().party_shield = PartyMark::Member,
                "our party" => world.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Leader,
                "listed" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ember".into()),
                "peace" => {
                    brain.shared.bands.borrow_mut().peace.begin("EMBER", 100_000, 900, false);
                }
                "asked" => {
                    brain.shared.people.borrow_mut().asked_today.insert("ember".into());
                }
                "monster" => appears(&mut world, RAT, "Snake", at),
                "fighting" => brain.on_blow(&world, "A snake loses 5 hitpoints due to an attack by Ember.", 0.5),
                "beginners" => {
                    let (_, island) = ready(true, 7200.0);
                    world.creatures.get_mut(&ANA).unwrap().pos = island.pos.unwrap();
                }
                "weak" => answer(&mut world, 3),
                "not easy" => {
                    world.creatures.get_mut(&ANA).unwrap().health_percent = 81;
                    answer(&mut world, 8);
                }
                "safety" => Rc::make_mut(&mut brain.behavior).hunts.far_from_safety = 50,
                "protection zone" => world.conditions = world.conditions.with(Condition::InProtectionZone),
                "gone" => world.creatures.get_mut(&ANA).unwrap().visible = false,
                "helper" => brain.shared.bands.borrow_mut().sends_helpers("EMBER", 1),
                "new login" => {
                    world.tiles.get_mut(&world.creatures[&ANA].pos.offset(0, 1).unwrap()).unwrap().pop();
                    brain.on_events(&world, &[Event::CreatureGone { id: ANA }], if started { 3.5 } else { 0.1 });
                }
                _ => {
                    let far = world.pos.unwrap().offset(4, 0).unwrap();
                    appears(&mut world, ANA + 1, "Spark", far);
                    world.creatures.get_mut(&(ANA + 1)).unwrap().skull = Skull::White;
                }
            }
            if started {
                let out = turn(&mut brain, &world, 4.0);
                assert!(out.contains(&Deed::Attack(0)) && !out.contains(&Deed::Attack(ANA)), "{why}");
                assert!(brain.mood_over() && brain.mood_fight.is_none(), "{why}");
                assert!(brain.shared.bands.borrow().peace.holds("Ember", 100_001), "{why}");
            } else {
                assert!(!strike(&mut brain, &world), "{why}");
            }
            assert_ne!(brain.reflexes.target(), Some(ANA), "{why}");
        }
    }
}

#[test]
fn no_look_for_a_refused_player_even_after_coming_back_from_a_request_to_leave() {
    let (mut brain, world) = visitor(None);
    Rc::make_mut(&mut brain.behavior).company.stays = 1.0;
    asks_for_place(&mut brain, &world, "Ember", "please go", 0.0);
    assert!(brain.news().iter().any(|s| s.ends_with("to leave the place, and stays")));
    let people = Rc::clone(&brain.shared.people);
    drop(brain);
    let (mut back, mut world) = visitor(None);
    back.shared.people = people;
    for now in [1.0, 2.0, 3.0] {
        let deeds = turn(&mut back, &world, now);
        assert!(back.bored());
        assert!(!deeds.iter().any(|d| matches!(d, Deed::LookAt { .. })));
    }
    answer(&mut world, 6);
    assert!(!turn(&mut back, &world, 5.0).contains(&Deed::Attack(ANA)));
}

#[test]
fn a_companion_or_party_member_of_another_bot_is_left_alone() {
    for party in [false, true] {
        for started in [false, true] {
            let (mut brain, world) = visitor(Some(6));
            brain.feels_the_hour(&world, 0.0);
            if started {
                assert!(strike(&mut brain, &world));
            }
            let (mut other, mut seen) = visitor(None);
            other.shared.owner = 2;
            other.shared.name = "Frost".into();
            other.shared.bands = Rc::clone(&brain.shared.bands);
            if party {
                seen.creatures.get_mut(&ANA).unwrap().party_shield = PartyMark::Member;
                other.on_events(&seen, &[], 0.0);
            } else {
                Rc::make_mut(&mut other.behavior).company.sociable = (1.0, 1.0);
                let ask = Event::Heard {
                    speaker: "Ember".into(),
                    class: ot_game::Voice::Private,
                    text: "come".into(),
                    pos: None,
                    channel: None,
                };
                other.on_events(&seen, &[ask], 0.0);
                turn(&mut other, &seen, 3.0);
                assert_eq!(other.company.with(), Some("Ember"));
            }
            if started {
                assert!(turn(&mut brain, &world, 4.0).contains(&Deed::Attack(0)));
                assert!(brain.mood_over());
            } else {
                assert!(!strike(&mut brain, &world));
            }
            if party {
                seen.creatures.get_mut(&ME).unwrap().party_shield = PartyMark::Leader;
                other.on_events(&seen, &[], 4.1);
                assert!(brain.shared.bands.borrow().may_be_with_us("ember"));
            }
        }
    }
}

#[test]
fn a_members_shield_outlasts_sight_while_the_leaders_is_on_its_way() {
    let (mut brain, world) = visitor(Some(6));
    let (mut frost, mut seen) = visitor(None);
    frost.shared.name = "Frost".into();
    frost.shared.owner = 2;
    frost.shared.bands = Rc::clone(&brain.shared.bands);
    let frame = |frost: &mut Brain, seen: &mut World, report| {
        let mut events = Vec::new();
        frost.begin_frame(seen);
        seen.apply(report, 0.5, &mut events);
        seen.end_frame(&mut events);
        frost.on_events(seen, &events, 0.5);
        events
    };
    let shield = |id, shield| ot_game::Report::CreatureShield { id, shield };
    for mark in [PartyMark::Invited, PartyMark::Member] {
        frame(&mut frost, &mut seen, shield(ANA, mark));
    }
    let pos = world.creatures[&ANA].pos;
    let gone = frame(&mut frost, &mut seen, ot_game::Report::TileRemove { pos, stack_pos: 1 });
    assert!(gone.contains(&Event::CreatureGone { id: ANA }));
    assert!(!strike(&mut brain, &world));
    frame(&mut frost, &mut seen, shield(ME, PartyMark::Leader));
    assert!(brain.shared.bands.borrow().may_be_with_us("ember"));
    // The party is over. A minute later nothing of it is left.
    frame(&mut frost, &mut seen, shield(ME, PartyMark::None));
    assert!(brain.shared.bands.borrow().may_be_with_us("ember"));
    frost.clock = || 100_061.0;
    frost.see_party(&seen, false);
    assert!(!brain.shared.bands.borrow().may_be_with_us("ember"));
}

#[test]
fn the_claim_excludes_a_hunt_in_either_order_and_counts_towards_three() {
    for first in ["hunter", "three", "mood"] {
        let (mut brain, world) = visitor(Some(6));
        let bands = Rc::clone(&brain.shared.bands);
        let take = |name, owner, joining| bands.borrow_mut().skull_hunts.take(name, owner, joining);
        match first {
            "hunter" => assert!(take("EMBER", 11, false)),
            "three" => {
                for id in 11..14 {
                    assert!(take("Spark", id, id > 11));
                }
            }
            _ => {}
        }
        assert_eq!(strike(&mut brain, &world), first == "mood");
        if first == "mood" {
            assert_eq!(bands.borrow().sent_against("EMBER"), 1);
            assert!(!take("Ember", 11, true) && !take("Ember", 11, false));
            assert!(take("Spark", 11, false) && take("Spark", 12, true));
            assert!(!take("Spark", 13, true));
            drop(brain);
            assert_eq!(bands.borrow().sent_against("Ember"), 0);
            assert!(bands.borrow().peace.holds("Ember", 103_599));
        }
    }
}

const REPLY: &str = "You lose 2 hitpoints due to an attack by Ember.";

#[test]
fn tracking_does_not_mistake_the_moods_own_blows_for_another_fight() {
    let (mut brain, world) = visitor(Some(6));
    let rules = Rc::make_mut(&mut brain.behavior);
    rules.watchlist = Some(20);
    rules.hunts.grudges = true;
    rules.hunts.tracks = 1.0;
    assert!(brain.tracks_players());
    assert!(strike(&mut brain, &world));
    for line in [
        "Ember loses 2 hitpoints due to an attack by you.",
        "Ember loses 2 hitpoints due to an attack by Wisp.",
        REPLY,
        "Wisp loses 2 hitpoints due to an attack by Ember.",
    ] {
        brain.on_blow(&world, line, 3.5);
    }
    turn(&mut brain, &world, 4.0);
    assert_eq!(brain.reflexes.target(), Some(ANA));
    brain.on_blow(&world, "Ember loses 2 hitpoints due to an attack by a snake.", 4.5);
    assert!(turn(&mut brain, &world, 5.0).contains(&Deed::Attack(0)));
}

#[test]
fn a_fresh_program_can_still_take_the_mood_but_not_try_another_player_today() {
    let (mut brain, world) = visitor(Some(6));
    assert!(strike(&mut brain, &world));
    let mut peace = std::mem::take(&mut brain.shared.bands.borrow_mut().peace);
    assert!(peace.holds("Ember", 103_599));
    peace.limit(|_| 3600);
    assert!(peace.holds("*mood*", 172_799));
    assert!(!peace.holds("*mood*", 172_800));
    let (mut next, world) = visitor(Some(6));
    next.clock = || 104_000.0;
    next.shared.bands.borrow_mut().peace = peace;
    assert!(!strike(&mut next, &world));
    assert!(next.bored());
    let (mut bot, world) = encounter(true);
    bot.clock = next.clock;
    bot.shared.bands.borrow_mut().peace = std::mem::take(&mut next.shared.bands.borrow_mut().peace);
    assert!(strike(&mut bot, &world));
}

#[test]
fn the_victims_hour_starts_again_at_the_end() {
    let (mut brain, world) = visitor(Some(6));
    assert!(strike(&mut brain, &world));
    assert!(brain.shared.bands.borrow().peace.holds("Ember", 103_599));
    brain.clock = || 100_030.0;
    brain.end_mood();
    let bands = brain.shared.bands.borrow();
    assert!(bands.peace.holds("Ember", 103_629));
    assert!(!bands.peace.holds("Ember", 103_630));
}

#[test]
fn hitting_back_cannot_extend_the_ninety_seconds() {
    let (mut brain, world) = visitor(Some(6));
    assert!(strike(&mut brain, &world));
    let began = brain.mood_fight.as_ref().unwrap().began;
    for second in 1..=100 {
        let at = began + f64::from(second);
        brain.on_blow(&world, "Ember loses 2 hitpoints due to an attack by you.", at);
        brain.on_blow(&world, REPLY, at);
        let out = turn(&mut brain, &world, at);
        assert_eq!(brain.reflexes.target() == Some(ANA), second < 90, "{second}");
        assert_eq!(brain.mood_over(), second >= 90);
        if second == 90 {
            assert!(out.contains(&Deed::Attack(0)));
            assert!(out.iter().any(|d| matches!(d, Deed::FightModes { secure: true, .. })));
        }
        assert!(!out.contains(&Deed::Attack(ANA)));
        assert!(brain.shared.bands.borrow().calls.is_empty());
    }
    assert!(brain.fleeing);
}

#[test]
fn no_second_try_and_a_late_fall_extends_the_peace() {
    for why in ["lost", "reload", "logout", "killed", "fell"] {
        let (mut brain, world) = visitor(Some(6));
        assert!(strike(&mut brain, &world));
        let fell = Event::CreatureHealth { id: ANA, old: 100, new: 0 };
        match why {
            "lost" => brain.on_events(&world, &[Event::TargetLost], 4.0),
            "reload" => brain.set_behavior(Rc::clone(&brain.behavior)),
            "logout" => brain.leave(&mut Vec::new()),
            "killed" => brain.on_events(&world, &[Event::Died], 4.0),
            _ => brain.on_events(&world, std::slice::from_ref(&fell), 4.0),
        }
        assert!(brain.mood_over(), "{why}");
        assert_eq!(brain.shared.bands.borrow().sent_against("Ember"), 0);
        let out = turn(&mut brain, &world, 4.1);
        assert!(!out.contains(&Deed::Attack(ANA)));
        if why == "reload" {
            assert!(out.contains(&Deed::Attack(0)));
        }
        assert!(brain.shared.bands.borrow().peace.holds("Ember", 103_599));
        assert_eq!(brain.shared.bands.borrow().peace.holds("Ember", 103_600), why == "fell");
        brain.on_events(&world, &[fell], 5.0);
        let bands = brain.shared.bands.borrow();
        assert!(bands.peace.holds("Ember", 359_199) && !bands.peace.holds("Ember", 359_200));
        assert_eq!(brain.shared.people.borrow().fallen_today, ["ember"]);
    }
}

fn visitor_with_chat() -> (Brain, World) {
    let (brain, mut world) = visitor(Some(6));
    let talk = crate::profile::PROFILES.iter().map(|p| p.rules().talk).find(|t| t.public.is_some()).unwrap();
    world.rules = Box::leak(Box::new(ot_game::Rules { talk, ..*world.rules }));
    (brain, world)
}

#[test]
fn a_fatal_answer_needs_neither_a_visible_player_nor_the_last_message_in_the_frame() {
    for gone in [false, true] {
        let (mut brain, mut world) = visitor_with_chat();
        assert!(strike(&mut brain, &world));
        let mut events = vec![Event::Message { class: ot_game::Notice::Event, text: REPLY.into() }, Event::Died];
        if gone {
            world.creatures.remove(&ANA);
        } else {
            events.push(Event::Message { class: ot_game::Notice::Event, text: "You lose 2 hitpoints.".into() });
        }
        brain.on_events(&world, &events, 4.0);
        assert!(brain.shared.people.borrow_mut().take_news(4.0).is_none());
    }
}

#[test]
fn a_player_coming_to_the_victims_aid_does_no_wrong_even_after_the_mood_passes() {
    for over in [false, true] {
        let (mut brain, mut world) = visitor_with_chat();
        assert!(strike(&mut brain, &world));
        if over {
            world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
            brain.end_mood();
        }
        let at = world.pos.unwrap().offset(1, 0).unwrap();
        appears(&mut world, ANA + 1, "Spark", at);
        let hit = Event::Message {
            class: ot_game::Notice::Event,
            text: "You lose 2 hitpoints due to an attack by Spark.".into(),
        };
        for at in [4.2, 5.2, 6.2] {
            brain.on_events(&world, std::slice::from_ref(&hit), at);
            world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
            assert!(!turn(&mut brain, &world, at).contains(&Deed::Attack(ANA + 1)));
            assert!(brain.shared.bands.borrow().calls.is_empty());
            assert!(brain.shared.people.borrow_mut().take_news(at).is_none());
        }
        assert!(brain.fleeing);
        if over {
            world.creatures.get_mut(&(ANA + 1)).unwrap().visible = false;
        }
        brain.on_events(&world, &[hit, Event::Died], 7.0);
        let mut people = brain.shared.people.borrow_mut();
        let tie = people.standing("Spark");
        assert_eq!((tie.hurt, tie.killed), (0, 0));
        assert!(!people.facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(_))));
        assert!(people.take_news(7.0).is_none());
    }
}

#[test]
fn the_victims_answer_is_no_wrong_even_after_a_death_two_hours_and_a_login() {
    for reconnect in [false, true] {
        let (mut brain, world) = visitor_with_chat();
        let rules = Rc::make_mut(&mut brain.behavior);
        rules.temperaments.real_players = RealPlayers::Full;
        rules.temperaments.lines.warn = vec!["stop".into()];
        assert!(strike(&mut brain, &world));
        let hit = Event::Message { class: ot_game::Notice::Event, text: REPLY.into() };
        brain.on_events(&world, &[hit.clone(), Event::Died], 4.0);
        assert!(brain.shared.people.borrow_mut().take_news(4.0).is_none());
        assert!(brain.shared.bands.borrow().peace.holds("Ember", 100_010));
        if reconnect {
            let shared = brain.shared.clone();
            let behavior = Rc::clone(&brain.behavior);
            drop(brain);
            brain = Brain::new(behavior, Personality::default(), Vec::new(), Rng::seeded(2), shared);
            brain.in_the_game_since = Some(-100.0);
            brain.reflexes.pace = Default::default();
        }
        brain.clock = || 107_200.0;
        brain.temper.fights_back = 1.0;
        brain.personality.brave = 1.0;
        // A later peace from another bot must hold too.
        brain.shared.bands.borrow_mut().peace.begin("Ember", 107_000, 3600, false);
        for at in 7200..7215 {
            let at = f64::from(at);
            brain.on_events(&world, std::slice::from_ref(&hit), at);
            let out = turn(&mut brain, &world, at);
            assert!(!out.contains(&Deed::Attack(ANA)));
            assert!(!out.iter().any(|d| matches!(d, Deed::Say(_))));
            assert!(brain.shared.bands.borrow().calls.is_empty());
            assert!(brain.shared.bands.borrow().peace.holds("Ember", 107_200));
        }
        assert!(brain.fleeing);
        brain.on_events(&world, &[hit, Event::Died], 7216.0);
        let mut people = brain.shared.people.borrow_mut();
        let tie = people.standing("Ember");
        assert_eq!((tie.hurt, tie.killed), (0, 0));
        assert!(people.take_news(7216.0).is_none());
        assert!(!people.facts.iter().any(|f| matches!(f, crate::day::Fact::Attacked(_))));
        assert!(people.answers_mood("EMBER"));
        people.count_falls_on(2);
        assert!(!people.answers_mood("Ember"));
    }
}

#[test]
fn a_bot_gone_in_its_mood_leaves_its_witnesses_no_excuse() {
    let (mut brain, world) = encounter(true);
    assert!(strike(&mut brain, &world) && brain.bored());
    let (bands, soon) = (Rc::clone(&brain.shared.bands), (brain.clock)() + 60.0);
    bands.borrow_mut().mood_bot = Some((brain.shared.name.clone(), soon + 7200.0));
    drop(brain);
    assert!(bands.borrow().mood_bot.as_ref().is_some_and(|(_, until)| *until <= soon));
}

#[test]
fn a_second_helper_does_not_make_the_first_guilty() {
    let mut people = temperament::People::default();
    people.excuse_replies("Spark", 0.0, 6.0);
    people.excuse_replies("Frost", 7.0, 6.0);
    people.hurt("Spark", 5.0);
    assert_eq!(people.standing("Spark").hurt, 0);
    people.hurt("Spark", 8.0);
    assert_eq!(people.standing("Spark").hurt, 1);
}

#[test]
fn a_helpers_blocked_blow_is_no_wrong_either_but_only_once_it_has_picked_on_somebody() {
    for picked in [true, false] {
        let (mut brain, mut world) = visitor_with_chat();
        if picked {
            assert!(strike(&mut brain, &world));
            world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
        } else {
            world.creatures.remove(&ANA);
            turn(&mut brain, &world, 1.0);
        }
        assert!(brain.bored());
        assert_eq!(brain.shared.bands.borrow().mood_bot.is_some(), picked);
        let at = world.pos.unwrap().offset(1, 0).unwrap();
        appears(&mut world, ANA + 1, "Spark", at);
        let hit = Event::Message {
            class: ot_game::Notice::Event,
            text: "You lose 2 hitpoints due to an attack by Spark.".into(),
        };
        // The first and the last one are blocked: a black square and no message.
        for (at, lands) in [(4.0, false), (5.0, true), (7.0, true), (9.0, true), (11.5, false)] {
            let mut events = vec![Event::AttackedBy { id: ANA + 1 }];
            if lands {
                events.push(hit.clone());
            }
            brain.on_events(&world, &events, at);
            turn(&mut brain, &world, at);
            assert_eq!(brain.shared.people.borrow().standing("Spark").hurt > 0, !picked, "{at}");
        }
    }
}
