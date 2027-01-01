use super::*;
use ot_game::Report;

// The bot is level 40, and Ana walks like level 25.
#[test]
fn it_waits_for_the_look_and_then_judges_by_the_level_it_read() {
    for (level, goes) in [(Some(25), true), (Some(33), false), (Some(19), false), (None, false)] {
        let (mut brain, mut world) = meeting(Skull::Red);
        world.rules = crate::brain::looks::tests::with_looks(&world);
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert!(!turn(&mut brain, &world, 11.1).contains(&Deed::Attack(ANA)));
        if let Some(level) = level {
            let text = format!("You see Ana (Level {level}). She is a druid.");
            world.apply(Report::TextMessage { class: Notice::Look, text }, 11.2, &mut Vec::new());
        }
        let now = if level.is_some() { 11.3 } else { 14.1 };
        brain.last_step = now;
        assert_eq!(turn(&mut brain, &world, now).contains(&Deed::Attack(ANA)), goes, "{level:?}");
    }
}

#[test]
fn speed_cannot_replace_a_missing_level_even_when_joining_a_friend() {
    for joining in [false, true] {
        let (first, _) = joining::leader();
        let (mut brain, mut world) =
            if joining { joining::beside(&first, 2, Tie::Friend) } else { meeting(Skull::Red) };
        world.rules = crate::brain::looks::tests::with_looks(&world);
        joining::no_blow(&decide(&mut brain, &world));
        assert_eq!(brain.skull_hunt.meetings["ana"].joining.is_some(), joining);
        for now in [14.1, 50.9] {
            brain.last_step = now;
            joining::no_blow(&turn(&mut brain, &world, now));
            assert!(brain.refusals().is_empty());
            assert_eq!(
                brain.allowed_skull(&world, &world.creatures[&ANA], &brain.shared.people.borrow(), now),
                Err(NO_LEVEL)
            );
        }
        joining::no_blow(&turn(&mut brain, &world, 51.0));
        assert_eq!(brain.refusals(), ["lets Ana be: could not read their level"]);
    }
}

#[test]
fn a_slowed_bot_begins_no_hunt() {
    let (mut brain, mut world) = meeting(Skull::Red);
    world.conditions = world.conditions.with(Condition::Paralysed);
    assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    world.conditions = ot_game::Conditions::NONE;
    assert!(turn(&mut brain, &world, 11.5).contains(&Deed::Attack(ANA)));
}
