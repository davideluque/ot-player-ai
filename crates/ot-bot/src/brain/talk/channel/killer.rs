//! A skull alone says nothing about who dealt the last blow.

use super::{name_ok, Kind, Story, Talker, WARNING_SECONDS};
use crate::brain::{company, duel, relations::Tie, Brain};
use crate::world::{Creature, Event, World};
use ot_game::{CreatureKind, Position, Skull};

pub(super) struct Blow {
    at: f64,
    victim: u32,
    killer: u32,
    name: String,
}

pub(in crate::brain) enum DeathNews {
    Ordinary,
    Silent,
    Warn(Story),
}

fn player<'a>(world: &'a World, name: &str) -> Option<&'a Creature> {
    let mut seen = world.visible_creatures().filter(|c| c.name == name);
    let c = seen.next()?;
    (c.kind == CreatureKind::Player && c.id != world.player_id && seen.next().is_none()).then_some(c)
}

// Even an unfamiliar message about the victim can cast doubt on an earlier hit.
fn about(world: &World, who: &str, text: &str) -> bool {
    let lines = &world.rules.lines;
    if who == lines.you && text.starts_with(lines.healed_by) {
        return false;
    }
    text.strip_prefix(who).is_some_and(|s| s.starts_with(' '))
}

impl Talker {
    pub(in crate::brain) fn saw_loss(&mut self, world: &World, text: &str, now: f64) {
        let blows = &mut self.channel.blows;
        // Forget the previous blow even if we cannot read the new cause of loss.
        blows.retain(|who, hit| now - hit.at <= 1.0 && !about(world, who, text));
        let lines = &world.rules.lines;
        let Some((loss, by)) = lines.blow_by.iter().find_map(|words| text.split_once(words)) else { return };
        let Some(by) = by.strip_suffix('.') else { return };
        let Some(killer) = player(world, by) else { return };
        let Some((start, unit)) = loss.rsplit_once(' ') else { return };
        let Some((subject, amount)) = start.rsplit_once(' ') else { return };
        if !lines.hitpoints.contains(&unit)
            || !amount.parse::<u32>().is_ok_and(|n| n > 0)
            || text.contains(lines.blow_came_back)
        {
            return;
        }
        let (who, victim) = if subject.strip_suffix(lines.blow_lost) == Some(lines.you) {
            if world.conditions.lingers() {
                return;
            }
            (lines.you, world.player_id)
        } else {
            let Some(who) = subject.strip_suffix(lines.other_lost) else { return };
            let Some(dead) = player(world, who) else { return };
            if who == lines.you || dead.id == killer.id {
                return;
            }
            (who, dead.id)
        };
        blows.insert(who.into(), Blow { at: now, victim, killer: killer.id, name: killer.name.clone() });
    }

    fn last_hit<'a>(
        &mut self,
        world: &'a World,
        who: &str,
        id: u32,
        later: &[Event],
        now: f64,
    ) -> Option<&'a Creature> {
        let hit = self.channel.blows.remove(who)?;
        // A loss reported after the death in this frame cannot confirm a kill.
        if later.iter().any(|e| matches!(e, Event::Message { text, .. } if about(world, who, text))) {
            return None;
        }
        let killer = player(world, &hit.name)?;
        (hit.victim == id && hit.killer == killer.id && (0.0..=1.0).contains(&(now - hit.at))).then_some(killer)
    }
}

fn marked(killer: &Creature) -> bool {
    matches!(killer.skull, Skull::White | Skull::Red | Skull::Black)
}

impl Brain {
    pub(in crate::brain) fn warns_of_killers(&self, world: &World) -> bool {
        world.rules.talk.public.is_some() && self.behavior.talk.as_ref().is_some_and(|t| t.channel.killers)
    }

    pub(in crate::brain) fn witnessed_kill(&mut self, world: &World, dead: &Creature, later: &[Event], now: f64) {
        let Some(killer) = self.talker.last_hit(world, &dead.name, dead.id, later, now) else { return };
        let seen = dead.visible || later.contains(&Event::CreatureGone { id: dead.id });
        if dead.id == world.player_id || !seen || !marked(killer) || self.fought_against(dead, now) {
            return;
        }
        // After our hunt only an independent witness may report the hunter.
        let name = &killer.name;
        if self.shared.bands.borrow().peace.holds(&dead.name, (self.clock)() as u64)
            && !(self.shared.bots.borrow().contains(&name.to_lowercase())
                && self.shared.people.borrow().tie(name) == Tie::Stranger)
        {
            return;
        }
        if let Some(story) = self.warning(world, killer, dead.pos, 0.3) {
            self.shared.people.borrow_mut().offer_news(story, now);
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

    pub(in crate::brain) fn death_warning(
        &mut self,
        world: &World,
        companion: Option<&str>,
        later: &[Event],
        now: f64,
    ) -> DeathNews {
        let Some(killer) = self.talker.last_hit(world, world.rules.lines.you, world.player_id, later, now) else {
            return DeathNews::Silent;
        };
        if world.conditions.lingers() {
            return DeathNews::Silent;
        }
        if !marked(killer) {
            return DeathNews::Ordinary;
        }
        let Some(here) = world.pos else { return DeathNews::Silent };
        let name = &killer.name;
        let people = self.shared.people.borrow();
        if companion.is_some_and(|with| with.eq_ignore_ascii_case(name))
            || people.picked_on(name, now)
            || people.helped_against(name, now)
            || self.shared.bands.borrow().peace.holds(&self.shared.name, (self.clock)() as u64)
        {
            return DeathNews::Silent;
        }
        drop(people);
        self.warning(world, killer, here, 0.6).map_or(DeathNews::Silent, DeathNews::Warn)
    }

    fn may_warn(&self, world: &World, name: &str, left: f64) -> bool {
        let clock = (self.clock)() as u64;
        let partners = self.shared.partners.borrow();
        let earliest = partners.room.earliest(&self.shared.name, Kind::Killer, &name.to_lowercase());
        self.warns_of_killers(world)
            && !self.shared.on_island(world)
            && earliest.is_some_and(|at| (at.saturating_sub(clock) as f64) < left)
            && !name.eq_ignore_ascii_case(&self.shared.name)
            && !self.goes_along_with(name)
            && !self.shared.bands.borrow().peace.holds(name, clock)
            && !company::by_name(world, name)
                .is_some_and(|c| company::in_a_party(c.party_shield) || self.shared.island_at(c.pos))
    }

    /// A friend may have joined us or peace begun while we were typing.
    pub(in crate::brain::talk) fn channel_news(&mut self, world: &World, now: f64) -> Option<(Story, f64)> {
        if let Some(line) = &self.talker.channel.typing {
            if line.kind == Kind::Killer && !self.may_warn(world, &line.what, line.expires - now) {
                self.talker.channel.typing = None;
            }
        }
        let news = self.shared.people.borrow_mut().take_news(now)?;
        if let Story::Killer { name, .. } = &news.0 {
            if !self.may_warn(world, name, WARNING_SECONDS - news.1) {
                return None;
            }
        }
        Some(news)
    }

    fn warning(&mut self, world: &World, killer: &Creature, at: Position, chance: f64) -> Option<Story> {
        let name = &killer.name;
        if !label(name) || self.shared.island_at(at) || !self.may_warn(world, name, WARNING_SECONDS) {
            return None;
        }
        let area = self.kill_area(at)?;
        if !self.channel_rng.chance(chance * (0.5 + self.personality.social)) {
            return None;
        }
        // A slowed player can look just like us to the duel estimate.
        let guess = (duel::level_of(world, killer, 0.0) / 10.0).round() * 10.0;
        let useful = killer.speed > world.rules.walking.usual_speed && (10.0..=f64::from(u16::MAX)).contains(&guess);
        Some(Story::Killer { name: name.clone(), area, level: useful.then_some(guess as u16) })
    }

    fn kill_area(&self, at: Position) -> Option<String> {
        let map = &self.shared.knowledge;
        let Some(town) = map.area(at).filter(|s| label(s)) else {
            let town = &map.cities()[map.city_index(at)?].name;
            return label(town).then(|| town.to_lowercase());
        };
        let ground = self.nearest_ground(at);
        let place = match ground.and_then(|g| g.main_prey()).filter(|s| label(s)) {
            Some(prey) => format!("{prey} near {town}"),
            None => town.to_owned(),
        };
        Some(place.to_lowercase())
    }
}

pub(super) fn label(s: &str) -> bool {
    name_ok(s)
        && !s.chars().any(char::is_numeric)
        && !company::words_of(s).iter().any(|w| matches!(w.as_str(), "bot" | "gm" | "admin"))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{bot, heard, play};
    use super::*;
    use crate::rng::Rng;
    use ot_game::{Condition, Notice, Report};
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
        let changes = ["gone", "no skull", "new name", "monster", "new victim", "new killer", "stale"];
        for why in changes.into_iter().chain(["unseen victim", "same frame", "seen"]) {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            brain.on_events(&world, &[blow("Lee loses", "Ana")], 2.0);
            let mut events = vec![Event::CreatureHealth { id: VICTIM, old: 10, new: 0 }];
            let ana = world.creatures.values_mut().find(|c| c.name == "Ana").unwrap();
            match why {
                "gone" => ana.visible = false,
                "no skull" => ana.skull = Skull::None,
                "new name" => ana.name = "Eve".into(),
                "new killer" | "new victim" => {
                    let old = if why == "new victim" { VICTIM } else { ana.id };
                    let mut replacement = world.creatures.remove(&old).unwrap();
                    replacement.id = old + 1;
                    world.creatures.insert(replacement.id, replacement);
                    if old == VICTIM {
                        events[0] = Event::CreatureHealth { id: old + 1, old: 10, new: 0 };
                    }
                }
                "monster" => events.insert(0, blow("Lee loses", "a rat")),
                "same frame" | "unseen victim" => {
                    world.creatures.get_mut(&VICTIM).unwrap().visible = false;
                    if why == "same frame" {
                        events.push(Event::CreatureGone { id: VICTIM });
                    }
                }
                _ => {}
            }
            brain.on_events(&world, &events, if why == "stale" { 3.001 } else { 3.0 });
            let news = brain.shared.people.borrow_mut().take_news(7.0);
            assert_eq!(news.is_some(), matches!(why, "same frame" | "seen"), "{why}");
        }
    }

    #[test]
    fn only_a_direct_health_loss_before_death_counts() {
        for victim in [false, true] {
            let who = if victim { "You lose" } else { "Lee loses" };
            let death = if victim { Event::Died } else { Event::CreatureHealth { id: VICTIM, old: 10, new: 0 } };
            for loss in [
                "1 hitpoint.",
                "5 hitpoints due to fire.",
                "4 mana due to an attack by Ana.",
                "3 hitpoints due to an attack by a rat.",
                "3 hitpoints due to an attack by a rat summoned by Ana.",
                "3 hitpoints due to an attack by Ana's summon.",
                "3 hitpoints due to an attack by Ana. (damage reflection)",
                "3 hitpoints due to your own attack.",
                "3 hitpoints due to an attack by an unseen player.",
            ] {
                let (mut brain, world) = witness("Ben", "Ana", Skull::Red);
                brain.on_events(&world, &[blow(who, "Ana")], 2.0);
                let later = Event::Message { class: Notice::Status, text: format!("{who} {loss}") };
                brain.on_events(&world, &[later, death.clone()], 2.5);
                let news = brain.shared.people.borrow_mut().take_news(3.0);
                assert!(!matches!(news, Some((Story::Killer { .. }, _))), "{who} {loss}");
            }
            let (mut brain, world) = witness("Ben", "Ana", Skull::Red);
            brain.on_events(&world, &[death.clone(), blow(who, "Ana")], 3.0);
            let news = brain.shared.people.borrow_mut().take_news(4.0);
            assert!(!matches!(news, Some((Story::Killer { .. }, _))));

            let (mut brain, world) = witness("Ben", "Ana", Skull::Red);
            let later = Event::Message { class: Notice::Status, text: format!("{who} 1 hitpoint.") };
            brain.on_events(&world, &[blow(who, "Ana"), death, later], 3.0);
            let news = brain.shared.people.borrow_mut().take_news(4.0);
            assert!(!matches!(news, Some((Story::Killer { .. }, _))));
        }
    }

    #[test]
    fn unrelated_damage_does_not_hide_the_last_direct_blow() {
        let (mut brain, world) = witness("Ben", "Ana", Skull::White);
        let text = "Lee loses 1 hitpoint due to a critical attack by Ana.".into();
        let events = [
            Event::Message { class: Notice::Event, text },
            blow("A rat loses", "Ana"),
            Event::CreatureHealth { id: VICTIM, old: 1, new: 0 },
        ];
        brain.on_events(&world, &events, 3.0);
        let news = brain.shared.people.borrow_mut().take_news(4.0);
        assert!(matches!(news, Some((Story::Killer { name, .. }, _)) if name == "Ana"));
    }

    #[test]
    fn lingering_damage_at_either_end_rules_out_a_victim_warning() {
        for condition in [Condition::Poisoned, Condition::Burning, Condition::Bleeding] {
            for at_hit in [true, false] {
                let (mut brain, mut world) = witness("Ben", "Ana", Skull::Red);
                let calm = world.conditions;
                if at_hit {
                    world.conditions = calm.with(condition);
                }
                brain.on_events(&world, &[blow("You lose", "Ana")], 2.0);
                world.conditions = if at_hit { calm } else { calm.with(condition) };
                brain.on_events(&world, &[Event::Died], 3.0);
                let news = brain.shared.people.borrow_mut().take_news(4.0);
                assert!(!matches!(news, Some((Story::Killer { .. }, _))), "{condition:?}");
            }
        }
    }

    #[test]
    fn the_victim_needs_the_same_visible_attacker_and_a_skull_at_death() {
        for why in ["gone", "renamed", "replaced", "late", "no skull", "seen"] {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::Black);
            brain.on_events(&world, &[blow("You lose", "Ana")], 2.0);
            let ana = world.creatures.values_mut().find(|c| c.name == "Ana").unwrap();
            match why {
                "gone" => ana.visible = false,
                "renamed" => ana.name = "Eve".into(),
                "replaced" => {
                    let id = ana.id;
                    let mut other = world.creatures.remove(&id).unwrap();
                    other.id += 1;
                    world.creatures.insert(other.id, other);
                }
                "no skull" => ana.skull = Skull::None,
                _ => {}
            }
            brain.on_events(&world, &[Event::Died], if why == "late" { 3.001 } else { 3.0 });
            let news = brain.shared.people.borrow_mut().take_news(4.0);
            assert_eq!(matches!(&news, Some((Story::Killer { .. }, _))), why == "seen", "{why}");
            if why == "no skull" {
                assert!(matches!(news, Some((Story::Plain(Kind::Fell, name), _)) if name == "Ana"));
            }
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
    fn a_victim_recovers_then_warns_from_memory() {
        let (mut first, mut world) = witness("Ben", "Ana", Skull::White);
        first.on_events(&world, &[blow("You lose", "Ana")], 2.0);
        world.creatures.values_mut().find(|c| c.name == "Ana").unwrap().speed = 0;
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
        assert!(brain.ground_at(center).is_none(), "hunt memory is off");
        assert_eq!(brain.nearest_ground(center).unwrap().center, center);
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
        let names = ["bad{name}", "name12", "I Am A Bot", "gM-Ana", "Ana'Admin"];
        for why in names.into_iter().chain(["island", "unknown", "channel", "peace"]) {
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
    fn an_impossible_warning_leaves_other_news_alone_even_while_typing() {
        let (mut ben, mut world) = witness("Ben", "Ana", Skull::White);
        falls(&mut ben, &mut world, "Ana");
        assert_eq!(play(&mut ben, &world, 4..95).len(), 1);
        for killer in ["Eve", "ANA"] {
            // The same subject is blocked right up to expiry, a new one by the shared pause.
            let clock: fn() -> f64 = if killer == "ANA" { || 1_800_003_300.0 } else { || 1_800_000_060.0 };
            for typing in [false, true] {
                let (mut cat, mut world) = witness("Cat", killer, Skull::Red);
                cat.clock = clock;
                cat.shared.partners = Rc::clone(&ben.shared.partners);
                cat.shared.people.borrow_mut().happened(Kind::Level, "10".into(), 2.0);
                if typing {
                    cat.talker.channel.joined = true;
                    world.creatures.values_mut().find(|c| c.name == killer).unwrap().skull = Skull::None;
                    assert!(play(&mut cat, &world, 2..3).is_empty());
                    assert_eq!(cat.talker.channel.typing.as_ref().unwrap().kind, Kind::Level);
                    world.creatures.values_mut().find(|c| c.name == killer).unwrap().skull = Skull::Red;
                }
                let mut same = cat.channel_rng.clone();
                falls(&mut cat, &mut world, killer);
                assert_eq!(cat.channel_rng.clone().next_u64(), same.next_u64());
                if typing {
                    assert!(play(&mut cat, &world, 3..4).is_empty());
                    assert_eq!(cat.talker.channel.typing.as_ref().unwrap().kind, Kind::Level);
                } else {
                    let news = cat.shared.people.borrow_mut().take_news(4.0).unwrap();
                    assert_eq!(news.0.kind(), Kind::Level);
                }
            }
        }
    }

    #[test]
    fn an_expired_warning_cannot_hold_up_a_find_while_busy() {
        let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
        falls(&mut brain, &mut world, "Ana");
        let mut people = brain.shared.people.borrow_mut();
        people.happened(Kind::Found, "sword".into(), 304.0);
        let news = people.take_news(305.0).unwrap();
        assert_eq!(news.0.kind(), Kind::Found);
    }

    #[test]
    fn a_warning_waits_for_quiet_but_only_for_five_minutes() {
        for expires in [false, true] {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            falls(&mut brain, &mut world, "Ana");
            play(&mut brain, &world, 4..10);
            let one = heard(&world, "One", "hey there");
            let two = heard(&world, "Two", "hey");
            brain.on_events(&world, &[one], 10.0);
            brain.clock = || 1_800_000_050.0;
            brain.on_events(&world, &[two], 60.0);
            brain.clock = || 1_800_000_100.0;
            assert!(play(&mut brain, &world, 110..120).is_empty());
            if expires {
                brain.clock = || 1_800_000_300.0;
                assert!(play(&mut brain, &world, 303..315).is_empty());
            } else {
                brain.clock = || 1_800_000_110.0;
                assert_eq!(play(&mut brain, &world, 120..130).len(), 1);
            }
        }
    }

    #[test]
    fn a_warning_gets_an_ouch_and_one_detail_if_asked() {
        for (question, answer) in [("where?", "testville"), ("who?", "ana")] {
            let (mut ben, mut world) = witness("Ben", "Ana", Skull::White);
            let (mut cat, there) = witness("Cat", "Ana", Skull::None);
            cat.shared.partners = Rc::clone(&ben.shared.partners);
            Rc::make_mut(&mut ben.behavior).talk.as_mut().unwrap().channel.react = 1.0;
            play(&mut cat, &there, 2..10);
            falls(&mut ben, &mut world, "Ana");
            let news = play(&mut ben, &world, 4..95);
            assert_eq!(news.len(), 1);
            let next = ben.shared.partners.borrow().room.next;
            cat.on_events(&there, &[heard(&there, "Ben", &news[0])], 95.0);
            let ouch = play(&mut cat, &there, 96..108);
            assert_eq!(ouch.len(), 1);
            let talk = cat.behavior.talk.as_ref().unwrap();
            assert!(talk.tongues[0].news[&Kind::Ouch].contains(&ouch[0]));
            assert_eq!(ben.shared.partners.borrow().room.next, next);
            assert_eq!(ben.shared.partners.borrow().room.answer_at, 0);
            ben.on_events(&world, &[heard(&world, "Cat", &ouch[0])], 108.0);
            for (bot, room) in [(&mut cat, &there), (&mut ben, &world)] {
                bot.on_events(room, &[heard(room, "Visitor", question)], 109.0);
            }
            assert!(play(&mut cat, &there, 110..125).is_empty());
            assert_eq!(play(&mut ben, &world, 110..125), [answer]);
            ben.clock = || 1_800_000_015.0;
            ben.on_events(&world, &[heard(&world, "Visitor", question)], 125.0);
            assert!(play(&mut ben, &world, 126..140).is_empty());
        }
    }

    #[test]
    fn a_detail_never_repeats_a_forbidden_name() {
        let mut room = super::super::Room { last: Some(("Ben".into(), None, 1)), ..Default::default() };
        for name in ["i am a BOT", "gm-ana", "ana'Admin", "Ana2", "A٣"] {
            room.warning = Some((name.into(), "testville".into()));
            assert!(room.detail("Ben", &["who".into()], 2).is_none());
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
            (Kind::Killer, "{area} {what} {le{what}vel}"),
            (Kind::Killer, "{area} {what} {{level}}"),
            (Kind::Killer, "{area} {what} {level"),
            (Kind::Killer, "{area} {what} }"),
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

    fn same_draws(a: &Brain, b: &Brain) {
        assert_eq!(format!("{:?}", a.rng), format!("{:?}", b.rng));
        assert_eq!(format!("{:?}", a.channel_rng), format!("{:?}", b.channel_rng));
    }

    #[test]
    fn with_warnings_off_a_witness_types_and_sends_the_same_level_on_the_same_turn() {
        let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
        Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().channel.killers = false;
        let (mut before, _) = bot("Ben");
        before.channel_rng = brain.channel_rng.clone();
        let level = Event::LevelChanged { old: 9, new: 10 };
        for bot in [&mut brain, &mut before] {
            bot.talker.channel.joined = true;
            bot.on_events(&world, std::slice::from_ref(&level), 3.0);
        }
        before.on_blow(&world, "Lee loses 12 hitpoints due to an attack by Ana.", 3.0);
        falls(&mut brain, &mut world, "Ana");
        same_draws(&brain, &before);

        // The ordinary typing delay used to add the two draws to the start in this order.
        let talk = before.behavior.talk.as_ref().unwrap();
        let mut rng = before.channel_rng.clone();
        let line = rng.pick(&talk.tongues[0].news[&Kind::Level]).unwrap().replace("{what}", "10");
        let due = 3.0 + rng.range(talk.delay.0, talk.delay.1) + crate::voice::Voice::typing_seconds(&line, &mut rng);
        let mut sent = Vec::new();
        for second in 3..30 {
            let lines = play(&mut brain, &world, second..second + 1);
            assert_eq!(lines, play(&mut before, &world, second..second + 1));
            if second == 3 {
                assert_eq!(brain.talker.channel.typing.as_ref().unwrap().due, due);
            }
            sent.extend(lines);
            same_draws(&brain, &before);
        }
        assert_eq!(sent, [line]);
    }

    #[test]
    fn death_keeps_the_old_order_and_off_keeps_both_random_streams() {
        use crate::day::Fact;
        use crate::memory::What;

        for enabled in [false, true] {
            let (mut brain, world) = witness("Ben", "Ana", Skull::White);
            let (mut before, home) = bot("Ben");
            assert!(!before.behavior.talk.as_ref().unwrap().channel.killers);
            Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().channel.killers = enabled;
            before.channel_rng = brain.channel_rng.clone();
            for bot in [&mut brain, &mut before] {
                bot.shared.people.borrow_mut().hurt("Ana", 2.0);
            }
            let hit = "You lose 12 hitpoints due to an attack by Ana.";
            let heal = "You were healed by Ana for 5 hitpoints.";
            let message = |text: &str| Event::Message { class: Notice::Event, text: text.into() };
            brain.on_events(&world, &[message(hit), Event::Died, message(heal)], 3.0);

            // Replay the old operations independently, including the heal after Died.
            before.on_blow(&world, hit, 3.0);
            before.shared.people.borrow_mut().died(3.0);
            before.on_blow(&world, heal, 3.0);
            let last = before.last_blow.take();
            {
                let mut expected = before.shared.people.borrow_mut();
                expected.facts.push(Fact::Attacked("Ana".into()));
                expected.death_news(last.as_ref(), 3.0);
                expected.facts.push(Fact::Died(Some((CreatureKind::Player, "Ana".into()))));
                let mut got = brain.shared.people.borrow_mut();
                let order: Vec<_> = got.moments_with("Ana").map(|m| m.what).collect();
                assert_eq!(order, [What::Healed, What::Killed, What::Attacked]);
                assert_eq!(got.standing("Ana"), expected.standing("Ana"));
                assert_eq!(got.tie("Ana"), Tie::Enemy);
                assert_eq!(got.lasting(), expected.lasting());
                assert_eq!(format!("{:?}", got.facts), format!("{:?}", expected.facts));
            }
            if enabled {
                let news = brain.shared.people.borrow_mut().take_news(4.0).unwrap();
                assert_eq!(news.0.kind(), Kind::Killer);
                continue;
            }
            same_draws(&brain, &before);
            // Resume on the next login with the same streams and the pending death story.
            let resume = |first: Brain| {
                let (mut back, _) = bot("Ben");
                back.shared.people = Rc::clone(&first.shared.people);
                back.shared.people.borrow_mut().begin_session();
                back.rng = first.rng.clone();
                back.channel_rng = first.channel_rng.clone();
                back
            };
            let (mut brain, mut before) = (resume(brain), resume(before));
            let lines = play(&mut brain, &home, 4..30);
            assert_eq!(lines, play(&mut before, &home, 4..30));
            assert_eq!(lines.len(), 1);
            assert!(lines[0].contains("ana"));
            same_draws(&brain, &before);
            for bot in [&mut brain, &mut before] {
                bot.clock = || 1_800_010_000.0;
                bot.on_events(&home, &[Event::LevelChanged { old: 9, new: 10 }], 30.0);
            }
            let lines = play(&mut brain, &home, 31..50);
            assert_eq!(lines, play(&mut before, &home, 31..50));
            assert_eq!(lines.len(), 1);
            assert!(lines[0].contains("10"));
            same_draws(&brain, &before);
        }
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
