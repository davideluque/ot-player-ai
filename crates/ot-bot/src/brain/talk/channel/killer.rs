//! A skull alone says nothing about who dealt the last blow.

use super::{name_ok, Kind, Story, Talker};
use crate::brain::{company, duel, relations::Tie, temperament::KILLED_WITHIN_SECONDS, tree, Brain};
use crate::world::{Creature, Event, World};
use ot_game::{CreatureKind, Position, Skull};

impl Talker {
    pub(in crate::brain) fn saw_blow(&mut self, who: &str, by: Option<&Creature>, now: f64) {
        let blows = &mut self.channel.blows;
        blows.retain(|_, (.., at)| now - *at < KILLED_WITHIN_SECONDS);
        if let Some(player) = by {
            blows.insert(who.into(), (player.id, player.name.clone(), now));
        } else {
            // A monster or an unseen attacker struck last.
            blows.remove(who);
        }
    }
}

impl Brain {
    pub(in crate::brain) fn warns_of_killers(&self, world: &World) -> bool {
        world.rules.talk.public.is_some() && self.behavior.talk.as_ref().is_some_and(|t| t.channel.killers)
    }

    pub(in crate::brain) fn witnessed_kill(&mut self, world: &World, events: &[Event], now: f64) {
        if self.talker.channel.blows.is_empty() {
            return;
        }
        for event in events {
            let Event::CreatureHealth { id, new: 0, .. } = *event else { continue };
            let Some(dead) = world.creatures.get(&id) else { continue };
            // The body can replace the player in the same frame.
            if dead.kind != CreatureKind::Player
                || id == world.player_id
                || !(dead.visible || events.contains(&Event::CreatureGone { id }))
            {
                continue;
            }
            let Some((by, name, at)) = self.talker.channel.blows.remove(&dead.name) else { continue };
            let Some(killer) = world.creatures.get(&by) else { continue };
            if now - at >= KILLED_WITHIN_SECONDS
                || by == id
                || by == world.player_id
                || !killer.visible
                || killer.kind != CreatureKind::Player
                || killer.name != name
                || !matches!(killer.skull, Skull::White | Skull::Red | Skull::Black)
                || self.fought_against(dead, now)
            {
                continue;
            }
            // After our hunt only an independent witness may report the hunter.
            if self.shared.bands.borrow().peace.holds(&dead.name, (self.clock)() as u64)
                && !(self.shared.bots.borrow().contains(&name.to_lowercase())
                    && self.shared.people.borrow().tie(&name) == Tie::Stranger)
            {
                continue;
            }
            self.warn(world, &name, dead.pos, 0.3, now);
        }
    }

    fn fought_against(&self, dead: &Creature, now: f64) -> bool {
        let people = self.shared.people.borrow();
        self.reflexes.player_target.as_ref().is_some_and(|(id, _)| *id == dead.id)
            || self.skull_hunt.target() == Some(dead.id)
            || self.reflexes.helping == Some(dead.id)
            || self.shared.bands.borrow().helps_against(self.shared.owner, &dead.name)
            || people.picked_on(&dead.name, now)
            || people.helped_against(&dead.name, now)
    }

    pub(in crate::brain) fn killed_by(&mut self, world: &World, name: &str, companion: Option<&str>, now: f64) {
        // The earlier "hit me" must not go out instead if we stay quiet.
        self.shared.people.borrow_mut().take_news(now);
        let Some(here) = world.pos else { return };
        let people = self.shared.people.borrow();
        if companion.is_some_and(|with| with.eq_ignore_ascii_case(name))
            || people.picked_on(name, now)
            || people.helped_against(name, now)
            || self.shared.bands.borrow().peace.holds(&self.shared.name, (self.clock)() as u64)
        {
            return;
        }
        drop(people);
        self.warn(world, name, here, 0.6, now);
    }

    fn may_warn(&self, world: &World, name: &str) -> bool {
        self.warns_of_killers(world)
            && !self.shared.on_island(world)
            && !name.eq_ignore_ascii_case(&self.shared.name)
            && !self.goes_along_with(name)
            && !self.shared.bands.borrow().peace.holds(name, (self.clock)() as u64)
            && !company::by_name(world, name)
                .is_some_and(|c| company::in_a_party(c.party_shield) || self.shared.island_at(c.pos))
    }

    /// A friend may have joined us or peace begun while we were typing.
    pub(in crate::brain::talk) fn channel_news(&mut self, world: &World, now: f64) -> Option<(Story, f64)> {
        if let Some(line) = &self.talker.channel.typing {
            if line.kind == Kind::Killer && now >= line.due && !self.may_warn(world, &line.what) {
                self.talker.channel.typing = None;
            }
        }
        let news = self.shared.people.borrow_mut().take_news(now)?;
        if let Story::Killer { name, .. } = &news.0 {
            if !self.may_warn(world, name) {
                return None;
            }
        }
        Some(news)
    }

    fn warn(&mut self, world: &World, name: &str, at: Position, chance: f64, now: f64) {
        if !label(name) || self.shared.island_at(at) || !self.may_warn(world, name) {
            return;
        }
        let Some(area) = self.kill_area(at) else { return };
        if !self.channel_rng.chance(chance * (0.5 + self.personality.social)) {
            return;
        }
        let level = company::by_name(world, name).and_then(|c| {
            // A slowed player can look just like us to the duel estimate.
            if c.speed <= world.rules.walking.usual_speed {
                return None;
            }
            let guess = (duel::level_of(world, c, 0.0) / 10.0).round() * 10.0;
            (10.0..=f64::from(u16::MAX)).contains(&guess).then_some(guess as u16)
        });
        self.shared.people.borrow_mut().offer_news(Story::Killer { name: name.into(), area, level }, now);
    }

    fn kill_area(&self, at: Position) -> Option<String> {
        let map = &self.shared.knowledge;
        let Some(town) = map.area(at).filter(|s| label(s)) else {
            let town = &map.cities()[map.city_index(at)?].name;
            return label(town).then(|| town.to_lowercase());
        };
        let region = map.region(at);
        let ground = map
            .grounds
            .iter()
            .filter(|g| g.region == region && tree::is_on(g, at))
            .min_by_key(|g| g.center.distance(at));
        let place = match ground.and_then(|g| g.main_prey()).filter(|s| label(s)) {
            Some(prey) => format!("{prey} near {town}"),
            None => town.to_owned(),
        };
        Some(place.to_lowercase())
    }
}

fn label(s: &str) -> bool {
    name_ok(s) && !s.chars().any(char::is_numeric)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{bot, heard, play};
    use super::*;
    use crate::rng::Rng;
    use ot_game::{Notice, Report};
    use std::rc::Rc;

    const VICTIM: u32 = 0x1000_0020;

    fn witness(name: &str, killer: &str, skull: Skull) -> (Brain, World) {
        let (mut brain, mut world) = bot(name);
        Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().channel.killers = true;
        brain.channel_rng = (0..100).map(Rng::seeded).find(|rng| rng.clone().unit() < 0.1).unwrap();
        let pos = world.pos.unwrap().offset(0, 1).unwrap();
        let thing = crate::world::tests::creature(VICTIM, "Lee", true, 0);
        world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 2.0, &mut Vec::new());
        world.creatures.get_mut(&world.player_id).unwrap().speed = world.rules.walking.speed_at(8);
        let ana = world.creatures.values_mut().find(|c| c.name == "Ana").unwrap();
        ana.name = killer.into();
        ana.speed = world.rules.walking.speed_at(72);
        ana.skull = skull;
        (brain, world)
    }

    fn blow(who: &str, by: &str) -> Event {
        let text = format!("{who} 12 hitpoints due to an attack by {by}.");
        Event::Message { class: Notice::Event, text }
    }

    fn falls(brain: &mut Brain, world: &mut World, killer: &str) {
        let mut events = vec![blow("Lee loses", killer)];
        world.apply(Report::CreatureHealth { id: VICTIM, percent: 0 }, 3.0, &mut events);
        brain.on_events(world, &events, 3.0);
        // The warning must still describe the scene after the killer leaves.
        world.creatures.values_mut().find(|c| c.name == killer).unwrap().visible = false;
    }

    #[test]
    fn only_a_visible_killer_with_a_skull_makes_news() {
        for skull in [Skull::None, Skull::Yellow, Skull::Green, Skull::White, Skull::Red, Skull::Black] {
            let (mut brain, mut world) = witness("Ben", "Ana", skull);
            falls(&mut brain, &mut world, "Ana");
            let expected = matches!(skull, Skull::White | Skull::Red | Skull::Black);
            assert!(play(&mut brain, &world, 4..23).is_empty());
            let lines = play(&mut brain, &world, 23..94);
            assert_eq!(lines.len(), usize::from(expected), "{skull:?}");
            for line in lines {
                assert!(line.contains("ana") && line.contains("testville") && !line.contains("lee"), "{line}");
                assert_eq!(line.chars().filter(char::is_ascii_digit).collect::<String>(), "70");
            }
        }
    }

    #[test]
    fn the_last_blow_must_match_the_death_and_the_skull_must_still_be_there() {
        for why in ["gone", "no skull", "new name", "monster", "stale", "unseen victim", "same frame", "seen"] {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            brain.on_events(&world, &[blow("Lee loses", "Ana")], 2.0);
            let mut events = vec![Event::CreatureHealth { id: VICTIM, old: 10, new: 0 }];
            let ana = world.creatures.values_mut().find(|c| c.name == "Ana").unwrap();
            match why {
                "gone" => ana.visible = false,
                "no skull" => ana.skull = Skull::None,
                "new name" => ana.name = "Eve".into(),
                "monster" => events.insert(0, blow("Lee loses", "a rat")),
                "same frame" | "unseen victim" => {
                    world.creatures.get_mut(&VICTIM).unwrap().visible = false;
                    if why == "same frame" {
                        events.push(Event::CreatureGone { id: VICTIM });
                    }
                }
                _ => {}
            }
            brain.on_events(&world, &events, if why == "stale" { 6.0 } else { 3.0 });
            let news = brain.shared.people.borrow_mut().take_news(7.0);
            assert_eq!(news.is_some(), matches!(why, "same frame" | "seen"), "{why}");
        }
    }

    #[test]
    fn a_failed_roll_leaves_no_hit_or_death_warning_and_a_victim_is_more_likely_to_tell() {
        for (victim, social, tells) in [(false, 0.5, false), (true, 0.5, true), (true, 0.0, false), (false, 1.0, true)]
        {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            brain.personality.social = social;
            brain.channel_rng =
                (0..1000).map(Rng::seeded).find(|rng| (0.32..0.44).contains(&rng.clone().unit())).unwrap();
            if victim {
                brain.on_events(&world, &[blow("You lose", "Ana"), Event::Died], 3.0);
            } else {
                falls(&mut brain, &mut world, "Ana");
            }
            let news = brain.shared.people.borrow_mut().take_news(4.0);
            assert_eq!(news.map(|(story, _)| story.kind()), tells.then_some(Kind::Killer));
        }
    }

    #[test]
    fn a_victim_recovers_then_warns_from_memory_without_guessing_an_unseen_level() {
        let (mut first, mut world) = witness("Ben", "Ana", Skull::None);
        first.on_events(&world, &[blow("You lose", "Ana")], 2.0);
        world.creatures.values_mut().find(|c| c.name == "Ana").unwrap().visible = false;
        first.on_events(&world, &[Event::Died], 3.0);
        let (mut back, mut home) = witness("Ben", "Ana", Skull::None);
        back.shared.people = Rc::clone(&first.shared.people);
        back.shared.people.borrow_mut().begin_session();
        back.shared.knowledge = Rc::new(crate::knowledge::tests::islands());
        home.stats.health = 120;
        assert!(play(&mut back, &home, 4..100).is_empty());
        home.stats.health = home.stats.max_health;
        let lines = play(&mut back, &home, 100..115);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("ana") && lines[0].contains("testville"));
        assert!(!lines[0].chars().any(char::is_numeric));
    }

    #[test]
    fn neither_friends_nor_hunters_tell_but_a_stranger_can_report_a_bot() {
        for who in ["friend", "hunter", "helper", "partner", "stranger"] {
            let (mut brain, mut world) = witness("Ben", "Cat", Skull::Red);
            if who != "hunter" {
                brain.shared.bands.borrow_mut().peace.begin("Lee", (brain.clock)() as u64, 3600, true);
            }
            match who {
                "friend" => {
                    for n in 0..4 {
                        brain.shared.people.borrow_mut().helped("Cat", f64::from(n) * 1000.0);
                    }
                    assert!(brain.shared.people.borrow().tie("Cat").good());
                }
                "hunter" => brain.reflexes.player_target = Some((VICTIM, "Lee".into())),
                "helper" => brain.shared.people.borrow_mut().helps_against("Lee", 1.0),
                "partner" => {
                    let cat = world.creatures.values_mut().find(|c| c.name == "Cat").unwrap();
                    cat.party_shield = ot_game::PartyMark::Member;
                }
                _ => {}
            }
            falls(&mut brain, &mut world, "Cat");
            if who == "hunter" {
                assert!(brain.shared.bands.borrow().peace.holds("Lee", (brain.clock)() as u64));
            }
            assert_eq!(brain.shared.people.borrow_mut().take_news(4.0).is_some(), who == "stranger", "{who}");
        }
    }

    #[test]
    fn no_warning_for_the_victim_of_our_hunt_even_if_peace_starts_while_typing() {
        let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
        falls(&mut brain, &mut world, "Ana");
        play(&mut brain, &world, 4..15);
        assert_eq!(brain.talker.channel.typing.as_ref().unwrap().kind, Kind::Killer);
        brain.shared.bands.borrow_mut().peace.begin("Ana", (brain.clock)() as u64, 3600, true);
        assert!(play(&mut brain, &world, 15..100).is_empty());
    }

    #[test]
    fn the_ground_and_town_survive_but_an_unreliable_level_does_not() {
        let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
        brain.shared.knowledge = Rc::new(crate::knowledge::tests::islands());
        let center = brain.shared.knowledge.grounds[0].center;
        let town = brain.shared.knowledge.area(center).unwrap().to_lowercase();
        world.creatures.get_mut(&VICTIM).unwrap().pos = center;
        world.creatures.values_mut().find(|c| c.name == "Ana").unwrap().speed = 0;
        falls(&mut brain, &mut world, "Ana");
        let lines = play(&mut brain, &world, 4..95);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains(&format!("snake near {town}")), "{lines:?}");
        assert!(!lines[0].chars().any(char::is_numeric));
    }

    #[test]
    fn no_warning_without_a_safe_name_area_or_channel_or_on_the_island() {
        for why in ["bad{name}", "name12", "island", "unknown", "channel", "peace"] {
            let (mut brain, mut world) = witness("Ben", why, Skull::White);
            match why {
                "island" => {
                    let map = crate::knowledge::tests::with_beginners();
                    world.pos = Some(map.cities()[map.beginners().unwrap()].temple);
                    brain.shared.knowledge = Rc::new(map);
                }
                "unknown" => brain.shared.knowledge = Rc::default(),
                "channel" => world.rules = crate::profile::rules(),
                "peace" => {
                    brain.shared.bands.borrow_mut().peace.begin(why, (brain.clock)() as u64, 3600, true);
                }
                _ => {}
            }
            falls(&mut brain, &mut world, why);
            assert!(brain.shared.people.borrow_mut().take_news(4.0).is_none(), "{why}");
        }
    }

    #[test]
    fn killer_pauses_are_shared_and_the_name_counts_across_areas_and_case() {
        let (mut ben, mut world) = witness("Ben", "Ana", Skull::White);
        falls(&mut ben, &mut world, "Ana");
        assert_eq!(play(&mut ben, &world, 4..95).len(), 1);
        let (mut cat, mut world) = witness("Cat", "Dan", Skull::Red);
        cat.shared.partners = Rc::clone(&ben.shared.partners);
        cat.clock = || 1_800_001_199.0;
        falls(&mut cat, &mut world, "Dan");
        assert!(play(&mut cat, &world, 4..95).is_empty());
        cat.clock = || 1_800_001_200.0;
        assert_eq!(play(&mut cat, &world, 95..100).len(), 1);
        let (mut dan, mut world) = witness("Dan", "ANA", Skull::Black);
        dan.shared.partners = Rc::clone(&ben.shared.partners);
        dan.shared.knowledge = Rc::new(crate::knowledge::tests::islands());
        dan.clock = || 1_800_003_599.0;
        falls(&mut dan, &mut world, "ANA");
        assert!(play(&mut dan, &world, 4..95).is_empty());
        dan.clock = || 1_800_003_600.0;
        assert_eq!(play(&mut dan, &world, 95..100).len(), 1);
    }

    #[test]
    fn a_warning_expires_while_two_players_talk() {
        let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
        falls(&mut brain, &mut world, "Ana");
        play(&mut brain, &world, 4..10);
        let chat = [heard(&world, "One", "hey there"), heard(&world, "Two", "hey")];
        brain.on_events(&world, &chat, 10.0);
        assert!(play(&mut brain, &world, 11..303).is_empty());
        brain.clock = || 1_800_000_300.0;
        assert!(play(&mut brain, &world, 303..315).is_empty());
    }

    #[test]
    fn a_warning_gets_an_ouch_and_one_detail_if_asked() {
        for (question, answer) in [("where?", "testville"), ("who?", "ana")] {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().channel.react = 1.0;
            falls(&mut brain, &mut world, "Ana");
            assert_eq!(play(&mut brain, &world, 4..95).len(), 1);
            assert_eq!(brain.shared.partners.borrow().room.echo.as_ref().unwrap().1, Kind::Ouch);
            brain.on_events(&world, &[heard(&world, "Visitor", question)], 95.0);
            assert_eq!(play(&mut brain, &world, 96..110), [answer]);
            brain.clock = || 1_800_000_015.0;
            brain.on_events(&world, &[heard(&world, "Visitor", question)], 110.0);
            assert!(play(&mut brain, &world, 111..125).is_empty());
        }
    }

    #[test]
    fn the_new_placeholders_are_only_for_warnings() {
        let (brain, world) = bot("Ben");
        let talk = brain.behavior.talk.as_ref().unwrap();
        let lines = &talk.tongues[0].news[&Kind::Killer];
        for level in [true, false] {
            assert!((4..=5).contains(&lines.iter().filter(|s| s.contains("{level}") == level).count()));
        }
        for (kind, line) in [
            (Kind::Killer, "{area} {what} {xyz}"),
            (Kind::Killer, "{what}"),
            (Kind::Killer, "{area}"),
            (Kind::Killer, "{area} {what} 123"),
            (Kind::Level, "{area}"),
            (Kind::Hit, "{level}"),
        ] {
            let mut bad = talk.clone();
            bad.tongues[0].news.insert(kind, vec![line.into()]);
            assert!(bad.check(world.rules.talk.longest_line).is_err());
        }
        let text = include_str!("../../../../../../behavior/talk.toml");
        let parse = |s: &str| -> Result<crate::brain::talk::TalkDefs, toml::de::Error> {
            let file: toml::Table = toml::from_str(s)?;
            file["talk"]["small"].clone().try_into()
        };
        assert!(parse(&text.replace("killers = false", "killers = true")).unwrap().channel.killers);
        assert!(parse(&text.replace("killers = false", "killer = true")).is_err());
    }

    #[test]
    fn killer_news_is_off_without_a_single_extra_draw() {
        let (mut brain, mut world) = bot("Ben");
        assert!(!brain.behavior.talk.as_ref().unwrap().channel.killers);
        let mut same = brain.channel_rng.clone();
        let thing = crate::world::tests::creature(VICTIM, "Lee", true, 0);
        let pos = world.pos.unwrap().offset(0, 1).unwrap();
        world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 2.0, &mut Vec::new());
        world.creatures.values_mut().find(|c| c.name == "Ana").unwrap().skull = Skull::White;
        falls(&mut brain, &mut world, "Ana");
        assert!(brain.shared.people.borrow_mut().take_news(4.0).is_none());
        world.creatures.values_mut().find(|c| c.name == "Ana").unwrap().visible = true;
        brain.on_events(&world, &[blow("You lose", "Ana"), Event::Died], 5.0);
        assert_eq!(brain.shared.people.borrow_mut().take_news(6.0).unwrap().0.kind(), Kind::Fell);
        assert_eq!(brain.channel_rng.next_u64(), same.next_u64());
    }

    #[test]
    fn no_warning_for_our_own_kill_or_someone_fighting_back() {
        let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
        world.creatures.get_mut(&world.player_id).unwrap().skull = Skull::White;
        brain.on_events(&world, &[blow("Lee loses", "Ana")], 2.0);
        falls(&mut brain, &mut world, "Ben");
        assert!(brain.shared.people.borrow_mut().take_news(4.0).is_none());
        for helper in [false, true] {
            let (mut brain, world) = witness("Ben", "Ana", Skull::White);
            if helper {
                brain.shared.people.borrow_mut().helps_against("Ana", 1.0);
            } else {
                brain.shared.people.borrow_mut().picks_on("Ana", 1.0);
            }
            brain.on_events(&world, &[blow("You lose", "Ana"), Event::Died], 2.0);
            assert!(brain.shared.people.borrow_mut().take_news(3.0).is_none());
        }
    }
}
