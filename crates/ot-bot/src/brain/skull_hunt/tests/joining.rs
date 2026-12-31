use super::*;

const BEN: u32 = ANA + 1;

pub(super) fn leader() -> (Brain, World) {
    let (mut brain, world) = meeting(Skull::Red);
    brain.shared.name = "Ben".into();
    brain.shared.people.borrow_mut().hurt("Ana", 0.0);
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    (brain, world)
}

fn befriend(brain: &Brain, name: &str) {
    for at in [0.0, 2000.0, 4000.0] {
        brain.shared.people.borrow_mut().helped(name, at);
    }
    assert!(brain.shared.people.borrow().tie(name).good());
}

fn beside(first: &Brain, owner: u32, tie: Tie) -> (Brain, World) {
    let (mut brain, mut world) = meeting(Skull::Red);
    brain.shared.owner = owner;
    brain.shared.name = format!("Hunter {owner}");
    brain.shared.bands = Rc::clone(&first.shared.bands);
    brain.shared.bots.borrow_mut().insert("ben".into());
    appears(&mut world, BEN, "Ben", Position::new(117, 100, 7));
    match tie {
        Tie::Friend => befriend(&brain, "Ben"),
        Tie::Rival => brain.shared.people.borrow_mut().hurt("Ben", 0.0),
        _ => {}
    }
    assert_eq!(brain.shared.people.borrow().tie("Ben"), tie);
    (brain, world)
}

pub(super) fn joined(first: &Brain, owner: u32) -> (Brain, World) {
    let (mut brain, world) = beside(first, owner, Tie::Friend);
    brain.shared.people.borrow_mut().hurt("Ana", 0.0);
    let out = decide(&mut brain, &world);
    assert!(out.contains(&Deed::Attack(ANA)) && catch(&out, false), "{out:?}");
    assert!(!out.iter().any(|d| matches!(d, Deed::Say(_))));
    assert!(brain.news().contains(&"joins Ben against Ana, who has a red skull".to_string()));
    assert!(brain.shared.bands.borrow().calls.is_empty());
    (brain, world)
}

#[test]
fn only_a_friend_in_view_and_only_while_both_are_there() {
    for why in ["stranger", "rival", "unseen", "upstairs", "gone", "lost while thinking", "another target"] {
        let (first, _) = leader();
        let tie = match why {
            "stranger" => Tie::Stranger,
            "rival" => Tie::Rival,
            _ => Tie::Friend,
        };
        let (mut brain, mut world) = beside(&first, 2, tie);
        match why {
            "unseen" => world.creatures.get_mut(&BEN).unwrap().visible = false,
            "upstairs" => world.creatures.get_mut(&BEN).unwrap().pos.z -= 1,
            "gone" => world.creatures.get_mut(&ANA).unwrap().visible = false,
            "lost while thinking" => {
                turn(&mut brain, &world, 9.9);
                world.creatures.get_mut(&BEN).unwrap().visible = false;
            }
            "another target" => {
                world.creatures.get_mut(&ANA).unwrap().name = "Cam".into();
                world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(40);
            }
            _ => {}
        }
        let out = decide(&mut brain, &world);
        assert!(!out.contains(&Deed::Attack(ANA)) && brain.skull_hunt.target().is_none(), "{why} {out:?}");
    }
}

#[test]
fn joining_has_its_own_level_floor_but_the_same_ceiling() {
    for (level, floor, yes) in [(19, 0.8, false), (20, 0.8, true), (20, 0.9, false), (50, 0.8, true), (51, 0.8, false)]
    {
        let (first, _) = leader();
        let (mut brain, mut world) = beside(&first, 2, Tie::Friend);
        world.stats.level = level;
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(u32::from(level));
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::Black;
        Rc::make_mut(&mut brain.behavior).hunts.joins_from = floor;
        assert_eq!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), yes, "{level} {floor}");
        if yes {
            assert!(brain.news().contains(&"joins Ben against Ana, who has a black skull".to_string()));
        }
    }
}

#[test]
fn three_in_one_fight_or_split_between_two() {
    for split in [false, true] {
        let (first, _) = leader();
        let (second, _) = joined(&first, 2);
        let (mut third, mut world) = beside(&first, 3, Tie::Friend);
        if split {
            world.creatures.get_mut(&ANA).unwrap().name = "Cam".into();
        }
        assert!(decide(&mut third, &world).contains(&Deed::Attack(ANA)));
        let (mut fourth, other) = beside(&first, 4, Tie::Friend);
        assert!(!decide(&mut fourth, &other).contains(&Deed::Attack(ANA)));
        let bands = second.shared.bands.borrow();
        assert_eq!(bands.skull_hunts.hunting["ana"].len(), if split { 2 } else { 3 });
        assert_eq!(bands.skull_hunts.hunting.len(), if split { 2 } else { 1 });
    }
}

#[test]
fn one_more_decision_after_refusing_alone() {
    for accepts in [true, false] {
        let (mut first, world) = meeting(Skull::Red);
        first.shared.name = "Ben".into();
        let (mut brain, other) = beside(&first, 2, Tie::Friend);
        Rc::make_mut(&mut brain.behavior).hunts.red.stranger = 0.0;
        assert!(!decide(&mut brain, &other).contains(&Deed::Attack(ANA)));
        assert!(brain.skull_hunt.meetings["ana"].decided);
        assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
        brain.last_step = 12.0;
        assert!(!turn(&mut brain, &other, 12.0).contains(&Deed::Attack(ANA)));
        brain.rng = if accepts {
            willing()
        } else {
            let seed = (0..1000).find(|&seed| Rng::seeded(seed).unit() > 0.95).unwrap();
            Rng::seeded(seed)
        };
        assert_eq!(turn(&mut brain, &other, 13.0).contains(&Deed::Attack(ANA)), accepts);
        Rc::make_mut(&mut brain.behavior).hunts.joins = 1.0;
        for now in [14.0, 15.0, 16.0] {
            brain.last_step = now;
            brain.rng = willing();
            turn(&mut brain, &other, now);
            assert!(brain.skull_hunt.meetings["ana"].decided);
            assert_eq!(brain.skull_hunt.target().is_some(), accepts);
        }
    }
}

#[test]
fn a_monster_delays_joining() {
    let (first, _) = leader();
    let (mut brain, mut world) = beside(&first, 2, Tie::Friend);
    appears(&mut world, RAT, "Rat", Position::new(115, 101, 7));
    brain.on_events(&world, &[Event::AttackedBy { id: RAT }], 10.0);
    assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    assert!(!brain.skull_hunt.meetings["ana"].decided);
    world.creatures.get_mut(&RAT).unwrap().visible = false;
    brain.on_events(&world, &[Event::CreatureGone { id: RAT }], 11.5);
    brain.rng = willing();
    assert!(turn(&mut brain, &world, 12.0).contains(&Deed::Attack(ANA)));
}

fn no_blow(out: &[Deed]) {
    assert!(!out.contains(&Deed::Attack(ANA)) && !spell(out) && !rune(out), "{out:?}");
}

#[test]
fn the_joiner_checks_its_own_gate_at_the_start_and_before_another_blow() {
    for (why, mark) in both_skulls([
        "skull",
        "second skull",
        "stranger",
        "floor",
        "lost",
        "lost friend",
        "beginners",
        "weak",
        "strong",
        "friend",
        "party",
        "never",
        "peace",
        "off",
        "disabled",
        "solo",
        "login",
        "new",
        "hurt",
        "mana",
        "unarmed",
        "no heal",
        "monster",
        "near us",
        "near them",
        "safe",
        "asked",
        "wall",
    ]) {
        for started in [false, true] {
            // Once it fights, the ordinary fear for its life decides about these.
            if started && matches!(why, "strong" | "hurt" | "mana" | "new" | "no heal") {
                continue;
            }
            let (first, _) = leader();
            let (mut brain, mut world) = beside(&first, 2, Tie::Friend);
            world.creatures.get_mut(&ANA).unwrap().skull = mark;
            if started {
                assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
                assert!(spell(&turn(&mut brain, &world, 12.0)));
            }
            match why {
                "skull" => world.creatures.get_mut(&ANA).unwrap().skull = Skull::None,
                "second skull" => world.creatures.get_mut(&BEN).unwrap().skull = Skull::White,
                "stranger" => appears(&mut world, BEN + 1, "Cam", Position::new(119, 100, 7)),
                "floor" => world.creatures.get_mut(&ANA).unwrap().pos.z -= 1,
                "lost" => world.creatures.get_mut(&ANA).unwrap().visible = false,
                "lost friend" => world.creatures.get_mut(&BEN).unwrap().visible = false,
                "beginners" => {
                    on_beginners_island(&mut brain, &mut world);
                    let beside = world.pos.unwrap().offset(1, 0).unwrap();
                    appears(&mut world, BEN, "Ben", beside);
                }
                "weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(19),
                "strong" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(51),
                "friend" => befriend(&brain, "Ana"),
                "party" => world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member,
                "never" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted.push("ana".into()),
                "peace" => brain.leave_in_peace("Ana", true),
                "off" => Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Off,
                "disabled" => Rc::make_mut(&mut brain.behavior).hunts.skulls = false,
                "solo" => Rc::make_mut(&mut brain.behavior).hunts.joins = 0.0,
                "login" => {
                    world.tiles.get_mut(&Position::new(116, 101, 7)).unwrap().pop();
                    brain.skull_hunt.gone(ANA);
                }
                "new" => brain.in_the_game_since = None,
                "hurt" => world.stats.health = 160,
                "mana" => world.stats.mana = 60,
                "unarmed" => world.inventory[Slot::LeftHand] = None,
                "no heal" => Rc::make_mut(&mut brain.behavior).reflexes.heal = None,
                "monster" => {
                    appears(&mut world, RAT, "Rat", Position::new(115, 101, 7));
                    brain.on_events(&world, &[Event::AttackedBy { id: RAT }], if started { 16.0 } else { 10.0 });
                }
                "near us" => world.pos = Some(Position::new(114, 100, 7)),
                "near them" => world.creatures.get_mut(&ANA).unwrap().pos.x = 114,
                "safe" => world.conditions = Conditions::NONE.with(Condition::InProtectionZone),
                "asked" => brain.company.give_way(world.pos.unwrap(), 10.0),
                "wall" => {
                    world.creatures.get_mut(&ANA).unwrap().pos.x = 118;
                    for y in 95..=105 {
                        let tile = world.tiles.get_mut(&Position::new(117, y, 7)).unwrap();
                        tile.push(Entry::Item(Item::new(crate::world::tests::WALL)));
                    }
                }
                _ => unreachable!(),
            }
            let out = if started { turn(&mut brain, &world, 16.0) } else { decide(&mut brain, &world) };
            assert_eq!(brain.skull_hunt.target(), None, "{why} {started} {out:?}");
            assert_eq!(catch(&out, true), started, "{why} {started} {out:?}");
            no_blow(&out);
        }
    }
}

#[test]
fn a_joiner_sees_the_white_skull_end_before_anyone_can_strike_again() {
    for closing in [false, true] {
        let (mut first, world) = meeting(Skull::White);
        first.shared.name = "Ben".into();
        assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
        let (mut second, mut other) = beside(&first, 2, Tie::Friend);
        other.creatures.get_mut(&ANA).unwrap().skull = Skull::White;
        if closing {
            other.creatures.get_mut(&ANA).unwrap().pos.x = 120;
            passage(&mut other, HOLE);
        }
        assert!(decide(&mut second, &other).contains(&Deed::Attack(ANA)));
        assert!(second.news().contains(&"joins Ben against Ana, who has a white skull".to_string()));
        if closing {
            assert!(second.reflexes.struck_players.is_empty());
        } else {
            assert!(spell(&turn(&mut second, &other, 12.0)));
        }
        let now = if closing { 12.0 } else { 16.0 };
        white::report(&mut second, &mut other, &[Skull::None], now);
        let mut peace = 0;
        for (brain, view) in [(&mut first, &world), (&mut second, &other)] {
            let out = turn(brain, view, now);
            no_blow(&out);
            assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
            assert_eq!(brain.reflexes.truce_count(), 1);
            assert!(brain.reflexes.return_blow("Ana", now + 5.99));
            assert!(!brain.reflexes.return_blow("Ana", now + 6.0));
            let news = brain.news();
            assert_eq!(news.iter().filter(|s| s.starts_with("lets Ana go")).count(), 1);
            peace += news.iter().filter(|s| s.contains("leaves Ana in peace")).count();
        }
        assert_eq!(peace, 1);
        assert!(first.shared.bands.borrow().peace.holds("Ana", 103_599));
    }
}

#[test]
fn one_lets_go_and_all_three_spare_the_player_for_six_seconds() {
    let (first, world) = leader();
    let (second, mut other) = joined(&first, 2);
    let (third, last) = joined(&first, 3);
    other.creatures.get_mut(&ANA).unwrap().skull = Skull::None;
    let mut group = [(second, other), (first, world), (third, last)];
    for (brain, view) in &mut group {
        let out = turn(brain, view, 12.0);
        no_blow(&out);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
        assert!(brain.reflexes.return_blow("Ana", 17.99));
        assert!(!brain.reflexes.return_blow("Ana", 18.0));
        for now in [13.0, 15.0, 17.99] {
            brain.reflexes.struck_by(ANA, now);
            no_blow(&turn(brain, view, now));
        }
    }
    let bands = group[0].0.shared.bands.borrow();
    assert!(bands.skull_hunts.hunting.is_empty());
    assert!(bands.peace.holds("Ana", 103_599));
}

#[test]
fn nobody_begins_a_hunt_where_three_help_already() {
    for helpers in [2, 3] {
        let (mut brain, world) = meeting(Skull::Red);
        brain.shared.people.borrow_mut().hurt("Ana", 0.0);
        brain.shared.bands.borrow_mut().sends_helpers("Ana", helpers);
        assert_eq!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), helpers == 2);
    }
}

#[test]
fn one_that_notices_late_does_not_go_on_even_if_the_peace_is_over() {
    let (mut first, world) = leader();
    let (mut second, mut other) = joined(&first, 2);
    other.creatures.get_mut(&ANA).unwrap().skull = Skull::None;
    turn(&mut second, &other, 12.0);
    first.shared.bands.borrow_mut().peace.end("Ana", 100_006);
    assert!(!first.shared.bands.borrow().peace.holds("Ana", 100_006));
    let out = turn(&mut first, &world, 18.5);
    no_blow(&out);
    assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
    assert!(first.reflexes.return_blow("Ana", 19.0));
    assert!(!first.shared.bands.borrow().peace.holds("Ana", 100_006));
}

#[test]
fn a_joiner_that_is_losing_runs_and_the_first_lets_go() {
    let (mut first, world) = leader();
    let (mut second, mut other) = joined(&first, 2);
    other.stats.level = 20;
    other.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(110);
    second.reflexes.struck_by(ANA, 12.0);
    no_blow(&turn(&mut second, &other, 12.0));
    assert!(second.fleeing);
    assert_eq!(second.reflexes.blows_of_players(&other, 12.0), [(ANA, 12.0)]);
    assert!(!second.reflexes.return_blow("Ana", 12.5));
    let out = turn(&mut first, &world, 12.5);
    no_blow(&out);
    assert!(out.contains(&Deed::Attack(0)) && first.skull_hunt.target().is_none());
}

#[test]
fn death_is_seen_on_different_turns_but_only_the_first_report_starts_peace() {
    let (first, world) = leader();
    let (second, other) = joined(&first, 2);
    let (third, last) = joined(&first, 3);
    let mut group = [(first, world), (second, other), (third, last)];
    let mut announcements = 0;
    for (i, (brain, view)) in group.iter_mut().enumerate() {
        let now = 12.0 + i as f64;
        if i > 0 {
            brain.clock = || 100_001.0;
        }
        let death = [Event::CreatureHealth { id: ANA, old: 5, new: 0 }];
        view.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        brain.on_events(view, &death, now);
        brain.on_events(view, &death, now);
        no_blow(&turn(brain, view, now));
        announcements += brain.news().iter().filter(|s| s.contains("leaves Ana in peace")).count();
        let people = brain.shared.people.borrow();
        assert_eq!(people.standing("Ana").score, 0.0);
        assert_eq!(people.moments_with("Ana").filter(|m| m.what == crate::memory::What::Avenged).count(), 1);
    }
    assert_eq!(announcements, 1);
    let bands = group[0].0.shared.bands.borrow();
    assert!(bands.peace.holds("Ana", 359_199));
    assert!(!bands.peace.holds("Ana", 359_201));
}

#[test]
fn death_or_disconnect_of_the_first_hunter_ends_the_hunt() {
    for dies in [false, true] {
        let (mut first, world) = leader();
        let (mut second, other) = joined(&first, 2);
        if dies {
            first.on_events(&world, &[Event::Died], 12.0);
        } else {
            drop(first);
        }
        let out = turn(&mut second, &other, 12.0);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
        no_blow(&out);
        assert!(second.reflexes.return_blow("Ana", 17.99));
        assert!(second.shared.bands.borrow().skull_hunts.hunting.is_empty());
    }
}

#[test]
fn disabled_joining_preserves_the_whole_turn_and_both_random_streams() {
    for skulls in [true, false] {
        let (first, _) = leader();
        let (mut off, world) = beside(&first, 2, Tie::Friend);
        let (mut before, other) = beside(&first, 2, Tie::Friend);
        // The same occupied claim, but the hunter's name is unknown to the earlier bot.
        before.shared.bands = Default::default();
        assert!(before.shared.bands.borrow_mut().skull_hunts.take("Ana", 1, false));
        for brain in [&mut off, &mut before] {
            let behavior = Rc::make_mut(&mut brain.behavior);
            behavior.hunts.skulls = skulls;
            behavior.company.skull_seconds = (1.0, 3.0);
            brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
        }
        if skulls {
            Rc::make_mut(&mut off.behavior).hunts.joins = 0.0;
        }
        for now in [10.0, 11.0, 12.0, 13.0, 14.0, 17.0] {
            off.last_step = now;
            before.last_step = now;
            assert_eq!(turn(&mut off, &world, now), turn(&mut before, &other, now));
            assert_eq!(off.news(), before.news());
            assert_eq!(off.status.activity, before.status.activity);
            let sample = |mut rng: Rng| [(); 4].map(|_| rng.next_u64());
            assert_eq!(sample(off.rng.clone()), sample(before.rng.clone()));
            assert_eq!(off.reflexes.pace.clone().seconds(0.0), before.reflexes.pace.clone().seconds(0.0));
        }
    }
}

#[test]
fn no_credit_for_the_one_still_closing_in() {
    let (mut first, mut world) = leader();
    let (mut second, mut other) = beside(&first, 2, Tie::Friend);
    second.shared.people.borrow_mut().hurt("Ana", 0.0);
    other.creatures.get_mut(&ANA).unwrap().pos.x = 120;
    passage(&mut other, HOLE);
    assert!(decide(&mut second, &other).contains(&Deed::Attack(ANA)));
    assert!(second.reflexes.struck_players.is_empty());
    world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
    other.creatures.get_mut(&ANA).unwrap().health_percent = 0;
    turn(&mut first, &world, 12.0);
    turn(&mut second, &other, 12.0);
    let people = second.shared.people.borrow();
    assert_eq!(people.standing("Ana").score, -3.0);
    assert!(!people.moments_with("Ana").any(|m| m.what == crate::memory::What::Avenged));
}

#[test]
fn a_joiner_can_defend_itself_and_call_for_help_against_a_second_attacker() {
    let (first, _) = leader();
    let (mut brain, mut world) = beside(&first, 2, Tie::Friend);
    brain.temper.fights_back = 1.0;
    brain.personality.patient = 0.0;
    Rc::make_mut(&mut brain.behavior).temperaments.lines.help = vec!["help me".into()];
    assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    brain.reflexes.struck_by(ANA, 12.0);
    turn(&mut brain, &world, 12.0);
    assert_eq!(brain.skull_hunt.target(), Some(ANA));
    assert!(brain.shared.bands.borrow().calls.is_empty());

    let cam = BEN + 1;
    appears(&mut world, cam, "Cam", Position::new(115, 101, 7));
    world.creatures.get_mut(&cam).unwrap().skull = Skull::Yellow;
    let mut out = Vec::new();
    for now in 13..32 {
        let now = f64::from(now);
        brain.reflexes.struck_by(cam, now);
        out.extend(turn(&mut brain, &world, now));
    }
    assert_eq!(brain.skull_hunt.target(), None);
    assert!(out.contains(&Deed::Attack(cam)) && !out.contains(&Deed::Attack(ANA)));
    assert!(out.iter().any(|d| matches!(d, Deed::Say(Speech::Private { to, .. }) if to == "Ben")));
    let people = brain.shared.people.borrow();
    assert_eq!(people.standing("Ana").hurt, 0);
    assert_eq!(people.standing("Cam").hurt, 1);
}

#[test]
fn the_third_can_join_the_second_and_keep_fighting_when_the_first_comes_into_view() {
    let (first, _) = leader();
    let (_second, _) = joined(&first, 2);
    let (mut third, mut view) = beside(&first, 3, Tie::Friend);
    view.creatures.get_mut(&BEN).unwrap().visible = false;
    appears(&mut view, BEN + 1, "Hunter 2", Position::new(115, 101, 7));
    befriend(&third, "Hunter 2");
    assert!(decide(&mut third, &view).contains(&Deed::Attack(ANA)));
    assert!(third.news().contains(&"joins Hunter 2 against Ana, who has a red skull".to_string()));
    view.creatures.get_mut(&BEN).unwrap().visible = true;
    assert!(spell(&turn(&mut third, &view, 12.0)));
}

fn band() -> ((Brain, World), (Brain, World)) {
    use crate::brain::band::tests::mate;
    use ot_game::PartyMark;

    let (mut first, mut world) = meeting(Skull::Red);
    first.shared.name = "Ben".into();
    let (mut second, mut other) = beside(&first, 2, Tie::Stranger);
    let at = world.pos.unwrap();
    appears(&mut world, BEN, "Hunter 2", at.offset(0, -1).unwrap());
    first.shared.bots.borrow_mut().insert("hunter 2".into());
    first.shared.online.borrow_mut().insert("hunter 2".into());
    second.shared.online.borrow_mut().insert("ben".into());
    {
        let mut bands = first.shared.bands.borrow_mut();
        bands.report(1, mate("Ben", 40, false, true));
        bands.begin(1, at, vec![2, 3, 4]);
    }
    let rules = &mut Rc::make_mut(&mut second.behavior).company;
    rules.sociable = (1.0, 1.0);
    rules.tongues.push(company::Tongue::default());
    other.creatures.get_mut(&ANA).unwrap().visible = false;
    let ask = Event::Heard {
        speaker: "Ben".into(),
        class: ot_game::Voice::Private,
        text: "hunt together?".into(),
        pos: None,
        channel: None,
    };
    second.on_events(&other, &[ask], 0.0);
    turn(&mut second, &other, 3.0);
    assert_eq!(second.company.with(), Some("Ben"));
    other.creatures.get_mut(&ANA).unwrap().visible = true;
    for (view, me, them) in
        [(&mut world, PartyMark::Leader, PartyMark::Member), (&mut other, PartyMark::Member, PartyMark::Leader)]
    {
        view.creatures.get_mut(&ME).unwrap().party_shield = me;
        view.creatures.get_mut(&BEN).unwrap().party_shield = them;
    }
    ((first, world), (second, other))
}

#[test]
fn either_can_begin_and_both_resume_the_same_hunt() {
    for follower in [false, true] {
        let ((mut first, mut world), (mut second, mut other)) = band();
        first.shared.bands.borrow_mut().set_out(1);
        let (starter, here, joiner, there) = if follower {
            (&mut second, &other, &mut first, &world)
        } else {
            (&mut first, &world, &mut second, &other)
        };
        assert!(decide(starter, here).contains(&Deed::Attack(ANA)));
        assert!(!joiner.shared.people.borrow().tie(&starter.shared.name).good());
        assert!(decide(joiner, there).contains(&Deed::Attack(ANA)));
        assert_eq!(joiner.skull_hunt.meetings["ana"].joining, Some(BEN));
        for view in [&mut world, &mut other] {
            view.creatures.get_mut(&ANA).unwrap().visible = false;
        }
        for now in [12.0, 13.0] {
            for (bot, view) in [(&mut first, &world), (&mut second, &other)] {
                let deeds = turn(bot, view, now);
                assert!(!deeds.contains(&Deed::PartyLeave));
                assert!(bot.skull_hunt.target().is_none());
            }
        }
        assert_eq!(second.company.with(), Some("Ben"));
        assert!(first.shared.bands.borrow().hunts_beside(1, "Hunter 2"));
        assert!(second.status.activity.contains("Ben"));
    }
}

#[test]
fn the_fourth_mate_stays_out() {
    let ((mut first, world), (mut second, other)) = band();
    let (mut third, third_view) = beside(&first, 3, Tie::Stranger);
    let (mut fourth, fourth_view) = beside(&first, 4, Tie::Stranger);
    {
        let mut bands = first.shared.bands.borrow_mut();
        assert!(bands.answer(3, true) && bands.answer(4, true));
        bands.set_out(1);
    }
    for (bot, view) in [(&mut first, &world), (&mut second, &other), (&mut third, &third_view)] {
        assert!(decide(bot, view).contains(&Deed::Attack(ANA)));
    }
    no_blow(&decide(&mut fourth, &fourth_view));
    assert_eq!(fourth.skull_hunt.meetings["ana"].joining, Some(BEN));
    assert_eq!(fourth.refusals(), ["lets Ana be: already enough hunters"]);
    assert_eq!(first.shared.bands.borrow().skull_hunts.on("Ana"), 3);
}

#[test]
fn a_party_member_seen_by_only_one_blocks_both_and_ends_a_hunt() {
    for started in [false, true] {
        let ((mut first, world), (mut second, mut other)) = band();
        first.shared.bands.borrow_mut().set_out(1);
        if started {
            assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
        }
        appears(&mut other, BEN + 1, "Cam", Position::new(120, 100, 7));
        other.creatures.get_mut(&(BEN + 1)).unwrap().party_shield = ot_game::PartyMark::Member;
        second.on_events(&other, &[], 10.0);
        assert!(first.shared.bands.borrow().with_player(1));
        no_blow(&decide(&mut second, &other));
        other.creatures.get_mut(&(BEN + 1)).unwrap().visible = false;
        turn(&mut second, &other, 12.0);
        if started {
            let out = turn(&mut first, &world, 12.0);
            no_blow(&out);
            assert!(out.contains(&Deed::Attack(0)));
        } else {
            no_blow(&decide(&mut first, &world));
        }
        assert_eq!(second.refusals(), ["lets Ana be: in a group with a player"]);
    }
}

#[test]
fn the_leader_waits_for_a_follower_even_when_it_does_not_join() {
    let ((mut first, mut world), (mut second, mut other)) = band();
    first.shared.bands.borrow_mut().set_out(1);
    world.creatures.get_mut(&ANA).unwrap().visible = false;
    turn(&mut first, &world, 9.0);
    assert!(decide(&mut second, &other).contains(&Deed::Attack(ANA)));
    let goal = Position::new(112, 100, 7);
    first.mover.go(goal, 0, 11.0);
    for now in [12.0, 75.0] {
        let out = turn(&mut first, &world, now);
        assert!(!out.iter().any(|d| matches!(d, Deed::Walk(_) | Deed::AutoWalk(_))));
        assert_eq!(first.mover.goal(), Some(goal));
        assert!(first.status.activity.contains("waiting for the others"));
    }
    other.creatures.get_mut(&ANA).unwrap().visible = false;
    turn(&mut second, &other, 76.0);
    let out = turn(&mut first, &world, 76.0);
    assert!(out.iter().any(|d| matches!(d, Deed::Walk(_) | Deed::AutoWalk(_))), "{out:?}");
    assert!(!first.status.activity.contains("waiting for the others"));
    assert_eq!(second.company.with(), Some("Ben"));
}

#[test]
fn an_agreement_without_party_shields_also_protects_the_whole_group() {
    let ((mut first, world), (mut second, other)) = band();
    let (mut third, mut view) = beside(&first, 3, Tie::Stranger);
    view.creatures.get_mut(&ANA).unwrap().visible = false;
    appears(&mut view, BEN + 1, "Cam", Position::new(120, 100, 7));
    let rules = &mut Rc::make_mut(&mut third.behavior).company;
    rules.sociable = (1.0, 1.0);
    rules.tongues.push(company::Tongue { come: vec!["come".into()], ..Default::default() });
    let ask = Event::Heard {
        speaker: "Cam".into(),
        class: ot_game::Voice::Private,
        text: "come".into(),
        pos: None,
        channel: None,
    };
    third.on_events(&view, &[ask], 4.0);
    turn(&mut third, &view, 7.0);
    assert_eq!(third.company.with(), Some("Cam"));
    assert!(first.shared.bands.borrow_mut().answer(3, true));
    first.shared.bands.borrow_mut().set_out(1);
    view.creatures.get_mut(&ANA).unwrap().visible = true;
    no_blow(&decide(&mut third, &view));
    no_blow(&decide(&mut first, &world));
    no_blow(&decide(&mut second, &other));
    for bot in [&mut first, &mut second, &mut third] {
        assert_eq!(bot.refusals(), ["lets Ana be: in a group with a player"]);
    }
}

#[test]
fn with_hunts_off_a_mates_claim_changes_neither_turns_nor_draws() {
    let ((mut first, world), (mut second, other)) = band();
    let ((mut plain, view), (mut mate, elsewhere)) = band();
    for bot in [&mut first, &mut second, &mut plain, &mut mate] {
        Rc::make_mut(&mut bot.behavior).hunts.skulls = false;
        bot.reflexes.pace = pace::Pace::of(&bot.personality, 23);
        bot.shared.bands.borrow_mut().set_out(1);
    }
    assert!(first.shared.bands.borrow_mut().skull_hunts.take("Ana", 2, false));
    for now in [10.0, 11.0, 12.0, 15.0] {
        for (a, here, b, there) in
            [(&mut first, &world, &mut plain, &view), (&mut second, &other, &mut mate, &elsewhere)]
        {
            assert_eq!(turn(a, here, now), turn(b, there, now));
            assert_eq!(a.news(), b.news());
            assert_eq!(a.status.activity, b.status.activity);
            assert!(a.refusals().is_empty() && b.refusals().is_empty());
            let sample = |mut rng: Rng| [(); 4].map(|_| rng.next_u64());
            assert_eq!(sample(a.rng.clone()), sample(b.rng.clone()));
            assert_eq!(a.reflexes.pace.clone().seconds(0.0), b.reflexes.pace.clone().seconds(0.0));
        }
    }
}
