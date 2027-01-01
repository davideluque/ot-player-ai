use super::*;
use crate::brain::data::{Hunts, SkullWeights};

#[test]
fn white_uses_its_own_tie_even_when_joining() {
    let rules =
        Hunts { white: SkullWeights { stranger: 0.05, rival: 0.25, enemy: 0.5 }, joins: 0.3, ..Default::default() };
    for (tie, weight) in
        [(Tie::Stranger, 0.05_f64), (Tie::Rival, 0.25), (Tie::Enemy, 0.5), (Tie::Friend, 0.0), (Tie::Partner, 0.0)]
    {
        assert_eq!(rules.chance(Skull::White, tie, 0.5, false), weight);
        assert_eq!(rules.chance(Skull::White, tie, 1.0, false), weight * 1.5);
        assert_eq!(rules.chance(Skull::White, tie, 0.0, true), weight.min(0.3) * 0.5);
    }
}

#[test]
fn missing_or_zero_white_preserves_whole_turns_and_both_random_streams() {
    let line = "white = { stranger = 1, rival = 1, enemy = 1 }";
    for white in ["", "white = { stranger = 0, rival = 0, enemy = 0 }"] {
        let parsed = brain_with(&PLAN.replace(line, white), Shared::default());
        assert_eq!(parsed.behavior.hunts.white, SkullWeights::default());
        for bot in [false, true] {
            let (mut before, world) = prowler(Skull::White, bot);
            let (mut after, other) = prowler(Skull::White, bot);
            Rc::make_mut(&mut after.behavior).hunts = parsed.behavior.hunts.clone();
            before.reflexes.pace = pace::Pace::of(&before.personality, 23);
            after.reflexes.pace = before.reflexes.pace.clone();
            for now in [1.0, 2.0, 4.0, 7.0, 9.0] {
                assert_eq!(turn(&mut before, &world, now), turn(&mut after, &other, now));
                assert_eq!(before.news(), after.news());
                assert_eq!(before.status.activity, after.status.activity);
                let sample = |mut rng: Rng| [(); 4].map(|_| rng.next_u64());
                assert_eq!(sample(before.rng.clone()), sample(after.rng.clone()));
                assert_eq!(before.reflexes.pace.clone().seconds(0.0), after.reflexes.pace.clone().seconds(0.0));
            }
        }
    }
}

#[test]
fn an_ordinary_prowler_gets_no_second_chance_at_white() {
    for bot in [true, false] {
        let (mut brain, mut world) = prowler(Skull::White, bot);
        brain.personality.brave = 1.0;
        world.creatures.get_mut(&ANA).unwrap().health_percent = 20;
        let rules = &mut Rc::make_mut(&mut brain.behavior).hunts;
        rules.skulls = true;
        rules.white.enemy = 0.5;
        for now in [1.0, 2.0, 4.0, 7.0, 9.0] {
            assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(ANA)));
        }
    }
}

#[test]
fn a_skull_that_turns_red_buys_no_second_decision() {
    let (mut brain, mut world) = meeting(Skull::White);
    Rc::make_mut(&mut brain.behavior).hunts.white.stranger = 0.0;
    assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    world.creatures.get_mut(&ANA).unwrap().skull = Skull::Red;
    for now in [12.0, 13.0] {
        brain.last_step = now;
        brain.rng = willing();
        assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(ANA)));
    }
}

pub(super) fn report(brain: &mut Brain, world: &mut World, marks: &[Skull], now: f64) {
    let mut events = Vec::new();
    world.begin_frame();
    for &skull in marks {
        world.apply(ot_game::Report::CreatureSkull { id: ANA, skull }, now, &mut events);
    }
    world.end_frame(&mut events);
    brain.on_events(world, &events, now);
}

#[test]
fn fading_to_white_keeps_the_hunt_only_when_white_is_enabled_and_the_hunter_is_not_orange() {
    for (enabled, own) in [(true, Skull::None), (false, Skull::None), (true, Skull::Orange)] {
        let (mut brain, mut world) = meeting(Skull::Red);
        world.creatures.get_mut(&ME).unwrap().skull = own;
        if !enabled {
            Rc::make_mut(&mut brain.behavior).hunts.white = SkullWeights::default();
        }
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        report(&mut brain, &mut world, &[Skull::White], 12.0);
        let out = turn(&mut brain, &world, 12.0);
        let next = turn(&mut brain, &world, 16.0);
        if enabled && own != Skull::Orange {
            assert!(!catch(&out, true) && spell(&out) && rune(&next));
        } else {
            assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
            joining::no_blow(&out);
            joining::no_blow(&next);
        }
    }
}

#[test]
fn a_white_skull_lost_while_closing_or_between_blows_cannot_restart_the_fight() {
    for closing in [true, false] {
        let (mut brain, mut world) = meeting(Skull::White);
        if closing {
            world.creatures.get_mut(&ANA).unwrap().pos.x = 120;
            passage(&mut world, HOLE);
        }
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        if closing {
            assert!(brain.reflexes.struck_players.is_empty());
            world.creatures.get_mut(&ANA).unwrap().pos.x = 116;
        } else {
            assert!(spell(&turn(&mut brain, &world, 12.0)));
        }
        let now = if closing { 12.0 } else { 16.0 };
        report(&mut brain, &mut world, &[Skull::None], now);
        let out = turn(&mut brain, &world, now);
        report(&mut brain, &mut world, &[Skull::White], now);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
        assert!(!out.contains(&Deed::Attack(ANA)) && !spell(&out) && !rune(&out));
        assert_eq!(brain.reflexes.truce_count(), 1);
        assert!(brain.reflexes.return_blow("Ana", now + 5.99));
        assert!(!brain.reflexes.return_blow("Ana", now + 6.0));
        for at in [now + 1.0, now + 7.0, now + 190.0, now + 191.0] {
            brain.last_step = at;
            brain.rng = willing();
            let out = turn(&mut brain, &world, at);
            assert!(!out.contains(&Deed::Attack(ANA)) && !spell(&out) && !rune(&out));
        }
        let news = brain.news();
        assert_eq!(news.iter().filter(|s| *s == "lets Ana go: the skull is gone").count(), 1);
        assert_eq!(news.iter().filter(|s| s.contains("leaves Ana in peace")).count(), 1);
        assert!(brain.shared.bands.borrow().peace.holds("Ana", 103_599));
    }
}
