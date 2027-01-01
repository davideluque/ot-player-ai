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
