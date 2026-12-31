use super::helpers::*;
use crate::brain::*;
use crate::world::tests::world;
use ot_game::{Notice, Skull};

#[test]
fn healing_a_companion_counts_as_a_spell_even_with_a_target() {
    let mut knowledge = Knowledge::default();
    knowledge.learn_spells(&healing_spells());
    assert!(knowledge.is_spell("exura sio \"party member"));
    assert!(knowledge.is_spell("exura"));
    assert!(!knowledge.is_spell("exura \"party member"));
    assert!(!knowledge.is_spell("exura sio is useful"));
}

#[test]
fn the_druid_heals_the_worst_hurt_in_its_party_and_keeps_a_heal_for_itself() {
    use ot_game::{deed::Speech, PartyMark};
    let says = |health, mana, knight| {
        let mut brain = druid(0, Default::default());
        let (mut world, _) = hunting::tests::scene(&[
            (ANA, "Ana Bell", 103, 100, knight),
            (ANA + 1, "Paladin", 101, 100, if knight < 60 { 55 } else { 90 }),
            (ANA + 2, "Stranger", 100, 101, 10),
        ]);
        world.creatures.get_mut(&ANA).unwrap().party_shield = PartyMark::LeaderSharing;
        world.creatures.get_mut(&(ANA + 1)).unwrap().party_shield = PartyMark::Member;
        has(&mut world, health, mana);
        let mut out = Vec::new();
        brain.tick(&world, 3.0, &mut out);
        out.into_iter()
            .filter_map(|d| match d {
                Deed::Say(Speech::Say(words)) => Some(words),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(says(200, 80, 50), ["exura sio \"Ana Bell"]);
    assert!(says(200, 100, 90).is_empty());
    assert_eq!(says(90, 100, 50), ["exura"]);
    assert!(says(200, 0, 50).is_empty());
    assert!(says(200, 79, 50).is_empty());
}

#[test]
fn no_spell_for_either_side_of_a_fight_with_a_real_player() {
    let casts = |mark, bot, blows: &[(u32, u32)], now| {
        let mut brain = druid(0, Default::default());
        let (mut world, _) = hunting::tests::scene(&[
            (ANA, "Ana", 101, 100, 30),
            (ANA + 1, "Ben", 102, 100, 90),
            (ANA + 2, "Cam", 103, 100, 90),
        ]);
        has(&mut world, 200, 100);
        world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member;
        skull(&mut world, mark);
        if bot {
            brain.shared.bots.borrow_mut().insert("ana".into());
        }
        for &(by, who) in blows {
            let name = |i| &world.creatures[&(ANA + i)].name;
            let text = format!("{} loses 9 hitpoints due to an attack by {}.", name(who), name(by));
            brain.on_blow(&world, &text, 1.0);
        }
        let mut out = Vec::new();
        brain.tick(&world, now, &mut out);
        out.contains(&Deed::Say(ot_game::Speech::Say("exura sio \"Ana".into())))
    };
    for mark in [Skull::Yellow, Skull::White, Skull::Red, Skull::Black] {
        assert!(!casts(mark, false, &[], 3.0));
        assert!(casts(mark, true, &[], 3.0));
        assert!(!casts(mark, false, &[(1, 0), (0, 1)], 3.0));
        assert!(!casts(mark, false, &[(1, 0), (0, 2)], 3.0));
        assert!(!casts(mark, false, &[(1, 0)], 30.0));
    }
    assert!(!casts(Skull::None, false, &[(0, 1), (1, 0)], 3.0));
    assert!(casts(Skull::Green, false, &[(0, 1)], 30.0));
    for bot in [false, true] {
        assert!(!casts(Skull::None, bot, &[(1, 0)], 3.0));
        assert!(!casts(Skull::None, bot, &[(0, 1)], 3.0));
        assert!(casts(Skull::None, bot, &[(1, 0)], 17.0));
    }
}

#[test]
fn a_players_blow_is_known_by_the_servers_own_words() {
    let blow = |text| blow(&crate::profile::rules().lines, text);
    assert_eq!(blow("You lose 12 hitpoints due to an attack by Ana Bell."), Some(("You", "Ana Bell")));
    assert_eq!(blow("You lose 3 mana due to an attack by Ana. (Prey Damage Reduction -5%)"), Some(("You", "Ana")));
    assert_eq!(blow("A rat loses 9 hitpoints due to an attack by Bruno."), Some(("A rat", "Bruno")));
    assert_eq!(blow("You lose 12 hitpoints due to your own attack."), None);
    assert_eq!(blow("You loses 9 hitpoints due to an attack by Bruno."), None);
    assert_eq!(blow("You lose loses 9 hitpoints due to an attack by Bruno."), None);
    assert_eq!(blow("You lose 12 hitpoints."), None);
}

#[test]
fn a_skull_changes_nothing_while_defending_against_that_player() {
    let struck = |mark| {
        let (mut brain, mut world) = beside_ana(1.0);
        let behavior = Rc::make_mut(&mut brain.behavior);
        behavior.temperaments.real_players = RealPlayers::Defend;
        behavior.reflexes.fight_back = Some(reflexes::FightBack { calm_after_seconds: 4.0 });
        brain.temper.fights_back = 1.0;
        skull(&mut world, mark);
        let mut out = Vec::new();
        for tick in 0..24 {
            let now = 1.0 + f64::from(tick) * 0.5;
            let text = "You lose 12 hitpoints due to an attack by Ana.".to_string();
            brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], now);
            brain.tick(&world, now, &mut out);
        }
        assert!(!gave_up(&brain, &world));
        assert!(out.contains(&Deed::Attack(ANA)), "{:?} {out:?}", brain.lasting());
        out
    };
    assert_eq!(struck(Skull::Red), struck(Skull::None));
}

#[test]
fn a_death_can_end_a_hunt_without_counting_against_the_ground() {
    for player in [false, true] {
        let (mut brain, mut world) = among_snakes(false);
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
        let center = world.pos.unwrap();
        brain.track_hunt(&world, 0.0);
        world.stats.experience += 100;
        if player {
            brain.last_blow = Some((299.0, CreatureKind::Player, "Ana".into()));
        } else {
            world.pos = Some(brain.shared.knowledge.cities()[0].temple);
            brain.last_blow = Some((299.0, CreatureKind::Monster, "Snake".into()));
        }
        brain.on_events(&world, &[Event::Died], 300.0);
        brain.trip = None;
        assert_eq!(brain.shared.people.borrow().grounds()[&center].died_at, 0);
        assert_eq!(brain.hunt_to_tell(&world, 301.0).unwrap().0, talk::Hunt::Died);
    }
}

#[test]
fn a_monsters_last_blow_counts_against_the_ground_but_a_players_does_not() {
    for (id, name, by) in [(ANA, "Ana", "Ana"), (RAT, "Rat", "a rat")] {
        let (mut brain, mut world) = among_snakes(false);
        Rc::make_mut(&mut brain.behavior).hunt_memory = Some(hunting::tests::MEMORY);
        let here = world.pos.unwrap();
        appears(&mut world, id, name, here.offset(-1, 0).unwrap());
        let text = format!("You lose 12 hitpoints due to an attack by {by}.");
        brain.on_events(&world, &[Event::Message { class: Notice::Event, text }, Event::Died], 1.0);
        let people = brain.shared.people.borrow();
        assert!(matches!(people.facts.last(), Some(Fact::Died(Some((_, killer)))) if killer == name));
        assert_eq!(people.grounds().get(&here).is_some_and(|h| h.died_at > 0), id == RAT);
    }
}

/// Ana hits the rat the bot is fighting, every ten seconds; what the bot has to tell.
fn ana_hits_its_rat(first_hers: bool, friend: bool, rats: u16) -> Vec<String> {
    use crate::world::tests::creature;
    let mut brain = brain(
        "[plan.main]\nsteps = [{ wait = [500, 600] }]\n\
         [relations.standing]\nfriend = 2.0\npartner_hunts = 3\npartner_days = 14\nrival = -2.0\nenemy = -6.0\n",
    );
    let mut world = world();
    let rat = 0x4000_0001;
    for (id, name, x) in [(0x1000_0010, "Ana", 102), (rat, "Rat", 101)] {
        let thing = creature(id, name, true, 0);
        let pos = Position::new(x, 100, 7);
        world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
    }
    for more in 1..rats {
        let thing = creature(rat + u32::from(more), "Rat", true, 0);
        let pos = Position::new(100, 100 + more, 7);
        world.apply(ot_game::Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
    }
    if friend {
        for at in 0..4 {
            brain.shared.people.borrow_mut().helped("Ana", f64::from(at) * 1000.0);
        }
    }
    brain.trip = Some(0);
    if first_hers {
        brain.quarrels.theirs = vec![rat];
    }
    let mut now = 5000.0;
    for tick in 0..1500 {
        now += 0.1;
        let around = pieces::Surroundings {
            world: &world,
            knowledge: &brain.shared.knowledge,
            claims: &brain.shared.claims,
            owner: 0,
        };
        brain.reflexes.engage(rat, &around, &mut brain.mover, now, &mut Vec::new());
        brain.quarrels.is_at(Some((rat, "Rat")), Vec::new, now);
        if tick % 100 == 99 {
            assert_eq!(brain.reflexes.target(), Some(rat));
            let text = "A rat loses 9 hitpoints due to an attack by Ana.".to_string();
            brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], now);
        }
    }
    brain.quarrels.open()
}

#[test]
fn whoever_keeps_hitting_its_monster_makes_it_angry_but_not_a_friend_or_whose_it_was() {
    assert_eq!(ana_hits_its_rat(false, false, 1), ["Ana"]);
    assert!(ana_hits_its_rat(false, true, 1).is_empty(), "a friend may");
    assert!(ana_hits_its_rat(true, false, 1).is_empty(), "it was hers first");
    assert!(ana_hits_its_rat(false, false, 2).is_empty(), "nobody can say which rat it was");
}

#[test]
fn no_rescue_potion_for_a_bot_just_struck_by_a_real_player() {
    use crate::world::tests::POTION;
    let (mut brain, mut world) = beside_ana_in_trouble(100);
    has(&mut world, 200, 100);
    world.creatures.get_mut(&ANA).unwrap().pos = Position::new(101, 100, 7);
    world.creatures.get_mut(&RAT).unwrap().pos = Position::new(102, 100, 7);
    appears(&mut world, ANA + 1, "Ben", Position::new(100, 101, 7));
    world.inventory[ot_game::Slot::Belt] = Some(ot_game::Item { id: POTION, subtype: Some(5) });
    brain.shared.bots.borrow_mut().insert("ana".into());
    Rc::get_mut(&mut brain.shared.knowledge).unwrap().learn_spells(&healing_spells());
    Rc::make_mut(&mut brain.behavior).reflexes.heal =
        Some(reflexes::Heal { below: 0.6, potions: vec!["health potion".into()], mana_potions: vec![] });
    brain.reflexes.pace = Default::default();
    brain.on_blow(&world, "Ana loses 9 hitpoints due to an attack by Ben.", 5000.0);
    let (people, novice) = (Rc::clone(&brain.shared.people), hunting::tests::novice());
    for (now, gives) in [(5001.0, false), (5016.0, true)] {
        let mut out = Vec::new();
        brain.help_a_friend(&novice, false, true, &mut people.borrow_mut(), &world, now, &mut out);
        assert_eq!(out.iter().any(|d| matches!(d, Deed::UseOnCreature { creature_id: ANA, .. })), gives);
    }
}

#[test]
fn whoever_struck_before_the_fire_did_not_kill_it() {
    for (last, killed) in [("You lose 5 hitpoints.", 0), ("You loses 5 hitpoints.", 1), ("You see a rat.", 1)] {
        let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
        let foe = &world.creatures[&ANA].name;
        let blow = |text: String| Event::Message { class: Notice::Event, text };
        brain.on_events(&world, &[blow(format!("You lose 12 hitpoints due to an attack by {foe}."))], 1.0);
        brain.shared.people.borrow_mut().hurt(foe, 1.0);
        brain.on_events(&world, &[blow(last.into()), Event::Died], 2.0);
        assert_eq!(brain.shared.people.borrow().standing(foe).killed, killed, "{last}");
    }
}

#[test]
fn the_daily_report_takes_the_killer_from_a_blow_and_never_takes_talk() {
    let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
    let foe = &world.creatures[&ANA].name;
    let words = "keep these words private";
    asks_for_place(&mut brain, &world, foe, words, 1.1);
    let text = format!("You lose 12 hitpoints due to an attack by {foe}.");
    brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], 1.2);
    for tick in 13..40 {
        brain.tick(&world, f64::from(tick) / 10.0, &mut Vec::new());
    }
    let text = "You lose 12 hitpoints due to an attack by a rat.".into();
    brain.on_events(&world, &[Event::Message { class: Notice::Event, text }, Event::Died], 4.0);
    let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
    let report = crate::day::from_facts(facts);
    assert!(report.contains(&format!("vs \"{foe}\"  other began")), "{report}");
    assert!(report.contains("killed by Rat"));
    let people = brain.shared.people.borrow();
    assert_eq!((people.standing(foe).hurt, people.standing(foe).killed), (1, 0));
    assert_eq!(people.grudge(&foe.to_lowercase()), None);
    assert!(!report.contains(words));
}

#[test]
fn a_player_called_a_bear_does_not_answer_for_the_blows_of_a_bear() {
    use crate::world::tests::creature;
    let mut brain = brain("[plan.main]\nsteps = [{ wait = [50, 60] }]\n");
    let mut world = world();
    let player = creature(0x1000_0010, "A Bear", true, 0);
    let add = ot_game::Report::TileAdd { pos: Position::new(101, 100, 7), stack_pos: 1, thing: player };
    world.apply(add, 0.0, &mut Vec::new());
    let mut blamed = |by: &str| {
        let text = format!("You lose 12 hitpoints due to an attack by {by}.");
        brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], 1.0);
        brain.reflexes.players_attacking(&world, 1.0).len()
    };
    assert_eq!(blamed("a bear"), 0);
    assert_eq!(blamed("A Bear"), 1);
}

#[test]
fn attack_magic_follows_the_duel_and_never_opens_one_even_under_full() {
    let plans = r#"
[plan.main]
steps = [{ wait = [50, 60] }]
[reflex.fight_back]
calm_after_seconds = 8
[reflex.strike]
keep_mana = 0.5
runes = [{ name = "bolt rune", vocations = ["paladin"], count = 5, health = 500, kind = "ordinary" }]
"#;
    let spell = ot_data::Spell {
        group: "attack".into(),
        aggressive: true,
        at_the_target: true,
        need_target: true,
        direct_hit: true,
        damage: "physical".into(),
        words: "exori con".into(),
        cooldown_ms: 60000,
        ..Default::default()
    };
    let mut knowledge = Knowledge::default();
    knowledge.strikes.push(spell.clone());
    knowledge.runes.push(ot_data::Spell { name: "bolt rune".into(), rune: true, rune_id: 401, ..spell });
    let knowledge = Rc::new(knowledge);
    let mut world = world();
    has(&mut world, 200, 100);
    world.inventory[reflexes::BELT] = Some(ot_game::Item::new(401));
    appears(&mut world, ANA, "Ana", Position::new(101, 100, 7));
    skull(&mut world, Skull::Yellow);
    let cast = Deed::Say(ot_game::Speech::Say("exori con".into()));
    let shot = |d: &Deed| matches!(d, Deed::UseOnCreature { item_id: 401, creature_id: ANA, .. });
    for (setting, willing, spared) in [
        (RealPlayers::Off, true, ""),
        (RealPlayers::Defend, false, ""),
        (RealPlayers::Defend, true, ""),
        (RealPlayers::Defend, true, "friend"),
        (RealPlayers::Defend, true, "reflected"),
        (RealPlayers::Full, true, ""),
        (RealPlayers::Full, true, "began"),
    ] {
        let shared = Shared { knowledge: Rc::clone(&knowledge), vocation: "paladin".into(), ..Shared::default() };
        let mut brain = brain_with(plans, shared);
        Rc::make_mut(&mut brain.behavior).temperaments.real_players = setting;
        brain.temper.fights_back = if willing { 1.0 } else { 0.0 };
        brain.personality.brave = 1.0;
        match spared {
            "began" => brain.shared.people.borrow_mut().picks_on("Ana", 0.0),
            "friend" => {
                // An old one: a single blow does not end that.
                for n in 0..8 {
                    brain.shared.people.borrow_mut().helped("Ana", f64::from(n) * 2000.0);
                }
                assert!(brain.goes_along_with("Ana"));
            }
            _ => {}
        }
        let mut pass = |from, hits| {
            let mut out = Vec::new();
            for tick in 0..40 {
                let now = from + f64::from(tick) * 0.5;
                // They slip once. One who goes on is no friend any more.
                if hits && (spared != "friend" || tick == 0) {
                    let note = if spared == "reflected" { "  (damage reflection)" } else { "" };
                    let text = format!("You lose 12 hitpoints due to an attack by Ana.{note}");
                    brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], now);
                }
                brain.tick(&world, now, &mut out);
            }
            out
        };
        let quiet = pass(1.0, false);
        assert!(!quiet.contains(&cast) && !quiet.iter().any(shot));
        let out = pass(21.0, true);
        let answers = setting != RealPlayers::Off && willing && spared.is_empty();
        assert_eq!(out.contains(&cast), answers, "{setting:?} {spared} {out:?}");
        assert_eq!(out.iter().any(shot), answers, "{setting:?} {spared} {out:?}");
        let quiet = pass(41.0 + duel::LET_GO_SECONDS, false);
        assert!(!quiet.contains(&cast) && !quiet.iter().any(shot));
        let log = brain.news();
        assert_eq!(log.iter().any(|line| line == "answers Ana with exori con"), answers);
        assert_eq!(log.iter().any(|line| line == "answers Ana with bolt rune"), answers);
    }
}

#[test]
fn a_real_player_who_strikes_is_never_struck_back_while_the_switch_is_off() {
    use crate::world::tests::creature;
    use ot_game::Report;
    let hothead = "[plan.main]\nsteps = [{ wait = [50, 60] }]\n[reflex.fight_back]\ncalm_after_seconds = 4\n\
                   [temperament.hothead]\nchance = 1\nfights_back = 1.0\n\
                   [players.attacks]\non_real_players = \"off\"\n";
    let mut brain = brain(hothead);
    let mut world = world();
    let ana = 0x1000_0010;
    let add = Report::TileAdd { pos: Position::new(101, 100, 7), stack_pos: 1, thing: creature(ana, "Ana", true, 0) };
    world.apply(add, 0.0, &mut Vec::new());
    // Ana strikes every half second for twelve seconds, or stands there and
    // does nothing for thirty; what the bot sends meanwhile.
    let mut clock = 1.0;
    let mut pass = |brain: &mut Brain, strikes: bool| {
        let mut out = Vec::new();
        for tick in 0..if strikes { 120 } else { 300 } {
            if strikes && tick % 5 == 0 {
                let text = "You lose 12 hitpoints due to an attack by Ana.".to_string();
                brain.on_events(&world, &[Event::Message { class: Notice::Event, text }], clock);
            }
            brain.tick(&world, clock, &mut out);
            clock += 0.1;
        }
        out
    };
    let at_ana = |out: &[Deed]| out.iter().filter(|m| **m == Deed::Attack(ana)).count();
    let catch = |secure| Deed::FightModes { fight: Stance::Balanced, chase: false, secure };
    // A real player: remembered, and left alone.
    let out = pass(&mut brain, true);
    assert_eq!(at_ana(&out), 0, "{out:?}");
    assert!(!out.contains(&catch(false)), "{out:?}");
    assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 1);
    // Another bot that this program has in the game: that one is fought.
    pass(&mut brain, false);
    brain.shared.online.borrow_mut().insert("ana".into());
    let out = pass(&mut brain, true);
    assert_eq!(at_ana(&out), 1, "{out:?}");
    assert!(out.contains(&catch(false)), "{out:?}");
    // She is not the program's any more (or the switch was turned off under
    // way): the attack is called off at once, and not taken up again.
    brain.shared.online.borrow_mut().clear();
    let out = pass(&mut brain, true);
    assert_eq!(out[..2], [Deed::Attack(0), catch(true)], "{out:?}");
    assert_eq!(at_ana(&out), 0, "{out:?}");
    // Allowed to defend itself: not before she strikes, only while she
    // does, and not again afterwards.
    let mut behavior = (*brain.behavior).clone();
    behavior.temperaments.real_players = RealPlayers::Defend;
    brain.set_behavior(Rc::new(behavior));
    assert_eq!(at_ana(&pass(&mut brain, false)), 0);
    let out = pass(&mut brain, true);
    assert_eq!(at_ana(&out), 1, "{out:?}");
    let out = pass(&mut brain, false);
    assert!(out.contains(&Deed::Attack(0)) && out.contains(&catch(true)), "it lets go: {out:?}");
    assert_eq!(brain.reflexes.target(), None);
    assert_eq!(at_ana(&out), 0, "{out:?}");
}
