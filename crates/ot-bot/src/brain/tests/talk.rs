use super::helpers::*;
use crate::brain::*;

#[test]
fn the_report_follows_a_request_until_the_voice_sends_or_drops_it() {
    for cancel in [false, true] {
        let (mut brain, mut world) = among_snakes(false);
        let at = world.pos.unwrap().offset(-1, 0).unwrap();
        appears(&mut world, ANA, "Ana", at);
        asks_for_place(&mut brain, &world, "Ana", "please go", 1.0);
        let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
        let mut out = Vec::new();
        brain.answer_place(9.0, &mut out);
        assert!(!brain.voice.is_idle());
        if cancel {
            brain.voice.cancel_queued();
        }
        brain.voice.tick(14.0, &mut out);
        brain.voice.tick(30.0, &mut out);
        let report = crate::day::from_facts(facts);
        assert!(report.contains("topic asks to leave 1"));
        let answered = u64::from(!cancel);
        assert!(
            report.contains(&format!("player \"Ana\"  lines 1  meant for a bot 1  answered {answered}")),
            "{report}"
        );
    }
}

#[test]
fn a_thief_apologising_counts_as_an_answer() {
    let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
    let lines = &mut Rc::make_mut(&mut brain.behavior).temperaments.thief_lines;
    lines.complaints = vec!["give that back".into()];
    lines.sorry = vec!["sorry".into()];
    brain.temper.steals = false;
    brain.caught.has_taken(1, 1.0);
    asks_for_place(&mut brain, &world, "Ana", "give that back", 1.1);
    let mut out = Vec::new();
    brain.answer_complaints(4.0, &mut out);
    brain.voice.tick(8.0, &mut out);
    let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
    let report = crate::day::from_facts(facts);
    assert!(report.contains("player \"Ana\"  lines 1  meant for a bot 1  answered 1"), "{report}");
    assert!(report.contains("within 15 seconds 0"));
}

#[test]
fn one_hearing_even_when_a_greeting_and_a_question_overlap() {
    let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
    let defs = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
    let behavior = Rc::make_mut(&mut brain.behavior);
    behavior.talk = defs.talk;
    behavior.reactions = defs.reactions.into_iter().filter(|d| d.on == reactions::Trigger::Greeted).collect();
    for def in &mut behavior.reactions {
        def.chance = 0.0;
    }
    asks_for_place(&mut brain, &world, "Ana", "hi", 1.1);
    asks_for_place(&mut brain, &world, "Ana", "hi Me lvl?", 1.2);
    let mut out = Vec::new();
    for tick in 13..250 {
        brain.tick(&world, f64::from(tick) / 10.0, &mut out);
    }
    assert!(out.iter().any(|d| matches!(d, Deed::Say(_))));
    let report = crate::day::from_facts(std::mem::take(&mut brain.shared.people.borrow_mut().facts));
    assert!(report.contains("heard 2  answered 1"), "{report}");
    assert!(report.contains("chose not to answer 1"));
    assert!(report.contains("topic what level 1"));
    assert!(report.contains("player \"Ana\"  lines 2  meant for a bot 2  answered 1"));
}

#[test]
fn after_a_hello_the_next_line_is_meant_for_it() {
    let (remark, question) = ("i found a dragon shield yesterday", "what level are you");
    for (hello, somebody_else, text, lines) in [
        (Some("hi Me"), false, remark, 2),
        (Some("hi"), false, remark, 2),
        (None, false, remark, 0),
        // It may be meant for the other one.
        (Some("hi"), true, question, 1),
        (Some("hi Me"), true, question, 2),
    ] {
        let (mut brain, mut world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let defs = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let behavior = Rc::make_mut(&mut brain.behavior);
        behavior.talk = defs.talk;
        behavior.talk.as_mut().unwrap().nods = 1.0;
        behavior.reactions = defs.reactions.into_iter().filter(|d| d.on == reactions::Trigger::Greeted).collect();
        for def in &mut behavior.reactions {
            def.chance = 100.0;
        }
        if somebody_else {
            let thing = crate::world::tests::creature(ANA + 1, "Bob", true, 0);
            let add = ot_game::Report::TileAdd { pos: Position::new(104, 101, 7), stack_pos: 1, thing };
            world.apply(add, 1.0, &mut Vec::new());
        }
        if let Some(hello) = hello {
            asks_for_place(&mut brain, &world, "Ana", hello, 1.1);
        }
        let mut out = Vec::new();
        for tick in 12..350 {
            let now = f64::from(tick) / 10.0;
            if tick == 150 {
                asks_for_place(&mut brain, &world, "Ana", text, now);
            }
            brain.tick(&world, now, &mut out);
        }
        assert_eq!(out.iter().filter(|d| matches!(d, Deed::Say(_))).count(), lines, "{hello:?} {text}: {out:?}");
    }
}

#[test]
fn a_hello_gets_one_line_and_a_spell_none() {
    for (text, lines) in [("hi Me", 1), ("hi Me?", 1), ("exura sio \"Me", 0), ("Me it was huge", 1)] {
        let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let defs = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let behavior = Rc::make_mut(&mut brain.behavior);
        behavior.talk = defs.talk;
        behavior.talk.as_mut().unwrap().nods = 1.0;
        behavior.reactions = defs.reactions.into_iter().filter(|d| d.on == reactions::Trigger::Greeted).collect();
        let mut spells = ot_data::Spells::default();
        spells.add(ot_data::Spell { words: "exura sio".into(), ..Default::default() });
        let mut knowledge = Knowledge::default();
        knowledge.learn_spells(&spells);
        brain.shared.knowledge = Rc::new(knowledge);
        asks_for_place(&mut brain, &world, "Ana", text, 1.1);
        let mut out = Vec::new();
        for tick in 12..250 {
            brain.tick(&world, f64::from(tick) / 10.0, &mut out);
        }
        assert_eq!(out.iter().filter(|d| matches!(d, Deed::Say(_))).count(), lines, "{text}");
    }
}

#[test]
fn counting_through_all_the_handlers_leaves_the_same_next_draw() {
    let run = |count| {
        let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        brain.behavior = Rc::new(Behavior::load(&dir, &[], crate::profile::rules()).unwrap());
        let events = ["hi", "what level?", "join us"].map(|text| Event::Heard {
            speaker: "Ana".into(),
            class: ot_game::Voice::Say,
            text: text.into(),
            pos: world.pos,
            channel: None,
        });
        if count {
            brain.on_events(&world, &events, 1.1);
            let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
            assert!(crate::day::from_facts(facts).contains("topic asks to hunt together 1"));
        } else {
            brain.handle_events(&world, &events, 1.1, talk::Hearings::new());
        }
        brain.rng.next_u64()
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn only_a_real_player_in_earshot_or_in_private_counts() {
    let (mut brain, world) = in_the_street("[plan.main]\nsteps = [{ wait = [50, 60] }]\n", 1);
    brain.shared.bots.borrow_mut().insert("ana".into());
    asks_for_place(&mut brain, &world, "Ana", "hello", 1.1);
    asks_for_place(&mut brain, &world, "Unseen", "hello", 1.2);
    let private = Event::Heard {
        speaker: "Unseen".into(),
        class: ot_game::Voice::Private,
        text: "unprintablesecret".into(),
        pos: None,
        channel: None,
    };
    brain.on_events(&world, &[private], 1.3);
    let facts = std::mem::take(&mut brain.shared.people.borrow_mut().facts);
    let report = crate::day::from_facts(facts);
    assert!(report.contains("heard 1  answered 0"), "{report}");
    assert!(report.contains("player \"Unseen\"  lines 1  meant for a bot 1  answered 0"));
    assert!(!report.contains("player \"Ana\""));
    assert!(!report.contains("unprintable"));
}
