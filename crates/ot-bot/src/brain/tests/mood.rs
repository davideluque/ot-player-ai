use super::helpers::*;
use crate::brain::*;
use crate::world::tests::{HOLE, ME};
use ot_game::{Condition, Item, PartyMark, Skull};

fn ready(island: bool, hunted: f64) -> (Brain, World) {
    let (mut brain, mut world) = among_snakes(island);
    world.rules = Box::leak(Box::new(ot_game::Rules { daily_restart: Some((0, 0)), ..*world.rules }));
    brain.clock = || 100_000.0;
    brain.shared.name = "Wisp".into();
    brain.shared.born = "Spark".into();
    brain.shared.people.borrow_mut().hunted_today(1, hunted);
    brain.personality.brave = 1.0;
    brain.rng = Rng::seeded(2);
    let behavior = Rc::make_mut(&mut brain.behavior);
    behavior.mood = Some(data::MoodDef { days: 7, hours: (1.0, 1.0), now: "wisp".into() });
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
        "asked",
    ] {
        let (mut brain, mut world) = ready(why == "island", if why == "short" { 7199.0 } else { 7200.0 });
        match why {
            "friendly" => brain.temper.name = "friendly".into(),
            "killer" => brain.temper.attacks = true,
            "skull" => world.creatures.get_mut(&ME).unwrap().skull = Skull::White,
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
fn only_one_even_if_it_dies_or_goes_home_or_is_called_off() {
    for end in ["time", "death", "logout", "red", "black", "request", "off", "disconnect"] {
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
            assert!(brain.lasting().contains(&"is their old self again".to_string()), "{end}");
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
    let (brain, mut world) = ready(false, 7200.0);
    let at = world.pos.unwrap().offset(-1, 0).unwrap();
    appears(&mut world, ANA, "Ember", at);
    world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(8);
    let foe = world.creatures.get_mut(&ANA).unwrap();
    foe.health_percent = 20;
    foe.speed = world.rules.walking.speed_at(7);
    if passage {
        let beside = at.offset(0, 1).unwrap();
        world.tiles.get_mut(&beside).unwrap().push(crate::world::Entry::Item(Item::new(HOLE)));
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
    for why in
        ["real", "offline", "unknown", "unread", "friend", "partner", "weak", "safety", "listed", "peace", "just in"]
    {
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
        }
    }
}

#[test]
fn it_puts_the_catch_back_on_and_hides_when_time_runs_out_mid_fight() {
    let (mut brain, mut world) = encounter(true);
    assert!(strike(&mut brain, &world));
    world.creatures.get_mut(&ME).unwrap().skull = Skull::White;
    brain.clock = || 103_600.0;
    let out = turn(&mut brain, &world, 4.0);
    assert!(out.contains(&Deed::Attack(0)));
    assert!(out.iter().any(|d| matches!(d, Deed::FightModes { secure: true, .. })));
    assert!(!brain.bored() && brain.prowl.lies_in_wait());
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
