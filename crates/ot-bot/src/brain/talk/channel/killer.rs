//! World Chat warns about a recent attack on an unmarked player.

use super::{name_ok, Kind, Story, WARNING_SECONDS};
use crate::brain::{company, duel, relations::Tie, Brain};
use crate::world::{Creature, World};
use ot_game::{CreatureKind, Position, Skull};

const ATTACK_SECONDS: f64 = 10.0;
const MAX_BLOWS: usize = 16;

pub(super) struct Blow {
    at: f64,
    /// None for the bot itself, distinct from a player named "You".
    victim: Option<String>,
    by: String,
}

fn player<'a>(seen: &'a [Creature], name: &str) -> Option<&'a Creature> {
    let mut matches = seen.iter().filter(|c| c.name == name);
    let c = matches.next()?;
    (c.kind == CreatureKind::Player && matches.next().is_none()).then_some(c)
}

impl Brain {
    pub(in crate::brain) fn saw_loss(&mut self, world: &World, text: &str, now: f64) {
        let lines = &world.rules.lines;
        let Some((loss, by)) = lines.blow_by.iter().find_map(|words| text.split_once(words)) else { return };
        let Some(by) = by.strip_suffix('.') else { return };
        let Some((start, unit)) = loss.rsplit_once(' ') else { return };
        let Some((subject, amount)) = start.rsplit_once(' ') else { return };
        if by.is_empty()
            || !lines.hitpoints.contains(&unit)
            || !amount.parse::<u32>().is_ok_and(|n| n > 0)
            || text.contains(lines.blow_came_back)
        {
            return;
        }
        let victim = match subject.strip_suffix(lines.other_lost) {
            Some(who) if who != by && !who.is_empty() => Some(who),
            None if subject.strip_suffix(lines.blow_lost) == Some(lines.you) => None,
            _ => return,
        };
        // An answer to the bot's own attack is no news, however late it dies of it.
        if victim.is_none() {
            let people = self.shared.people.borrow();
            if self.reflexes.return_blow(by, now) || people.picked_on(by, now) || people.helped_against(by, now) {
                return;
            }
        }
        if let Some(who) = victim {
            let bands = self.shared.bands.borrow();
            if bands
                .mood_bot
                .as_ref()
                .is_some_and(|(bot, until)| bot.eq_ignore_ascii_case(who) && (self.clock)() <= *until)
                && !self.shared.bots.borrow().contains(&by.to_lowercase())
            {
                return;
            }
            if bands.mood_day == world.rules.day((self.clock)())
                && bands
                    .mood_pair
                    .as_ref()
                    .is_some_and(|(bot, player)| bot.eq_ignore_ascii_case(who) && player.eq_ignore_ascii_case(by))
            {
                return;
            }
        }
        // One entry per pair, in report order even when two blows share a timestamp.
        let blows = &mut self.talker.channel.blows;
        blows.retain(|b| now - b.at <= ATTACK_SECONDS && (b.victim.as_deref() != victim || b.by != by));
        if blows.len() == MAX_BLOWS {
            blows.remove(0);
        }
        blows.push(Blow { at: now, victim: victim.map(str::to_owned), by: by.into() });
    }

    pub(in crate::brain) fn hit_me<'a>(&self, world: &World, seen: &'a [Creature]) -> Option<(f64, &'a str)> {
        let hit = self.talker.channel.blows.iter().rev().find(|b| b.victim.is_none())?;
        let by = player(seen, &hit.by)?;
        (by.id != world.player_id && label(&by.name)).then_some((hit.at, &by.name))
    }

    pub(in crate::brain) fn warns_of_killers(&self, world: &World) -> bool {
        world.rules.talk.public.is_some() && self.behavior.talk.as_ref().is_some_and(|t| t.channel.killers)
    }

    pub(in crate::brain) fn death_warning(
        &mut self,
        world: &World,
        seen: &[Creature],
        id: u32,
        companion: Option<&str>,
        now: f64,
    ) -> Option<Story> {
        let dead = seen.iter().find(|c| c.id == id && c.kind == CreatureKind::Player)?;
        let own = id == world.player_id;
        let victim = (!own).then_some(dead.name.as_str());
        let blows = &mut self.talker.channel.blows;
        let killer = blows
            .iter()
            .rev()
            .filter(|b| b.victim.as_deref() == victim && now - b.at <= ATTACK_SECONDS)
            .filter_map(|b| player(seen, &b.by))
            .find(|c| matches!(c.skull, Skull::White | Skull::Red | Skull::Black));
        blows.retain(|b| b.victim.as_deref() != victim && now - b.at <= ATTACK_SECONDS);
        let killer = killer?;
        let name = &killer.name;
        if !matches!(dead.skull, Skull::None | Skull::Green)
            || killer.id == world.player_id
            || company::in_a_party(killer.party_shield)
            || companion.is_some_and(|with| with.eq_ignore_ascii_case(name))
            || self.took_part(dead, killer, own, now)
            || !label(name)
            || self.shared.island_at(killer.pos)
            || self.shared.island_at(dead.pos)
            || !self.may_warn(world, name, WARNING_SECONDS)
        {
            return None;
        }
        let area = self.kill_area(dead.pos)?;
        let chance = if own { 0.6 } else { 0.3 };
        if !self.channel_rng.chance(chance * (0.5 + self.personality.social)) {
            return None;
        }
        // A slowed player can look just like us to the duel estimate.
        let guess = (duel::level_of(world, killer, 0.0) / 10.0).round() * 10.0;
        let useful = killer.speed > world.rules.walking.usual_speed && (10.0..=f64::from(u16::MAX)).contains(&guess);
        Some(Story::Killer { name: name.clone(), area, level: useful.then_some(guess as u16) })
    }

    fn took_part(&self, dead: &Creature, killer: &Creature, own: bool, now: f64) -> bool {
        let people = self.shared.people.borrow();
        let against = |name: &str| people.picked_on(name, now) || people.helped_against(name, now);
        if own {
            return against(&killer.name);
        }
        against(&dead.name)
            || self.reflexes.struck_players.iter().any(|(id, ..)| *id == dead.id)
            || self.skull_hunt.target() == Some(dead.id)
            || self.reflexes.helping == Some(dead.id)
            || self.shared.bands.borrow().helps_against(self.shared.owner, &dead.name)
    }

    fn may_warn(&self, world: &World, name: &str, left: f64) -> bool {
        let clock = (self.clock)() as u64;
        let key = name.to_lowercase();
        let earliest = self.shared.partners.borrow().room.earliest(&self.shared.name, Kind::Killer, &key);
        self.warns_of_killers(world)
            && !self.shared.on_island(world)
            && earliest.is_some_and(|at| (at.saturating_sub(clock) as f64) < left)
            && !name.eq_ignore_ascii_case(&self.shared.name)
            && !self.goes_along_with(name)
            && self.behavior.temperaments.may_hunt(name)
            && (!self.shared.bots.borrow().contains(&key) || self.shared.people.borrow().tie(name) == Tie::Stranger)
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
        // The list may have changed before the next login.
        if let Story::Plain(Kind::Hit | Kind::Fell, name) = &news.0 {
            if !self.behavior.temperaments.may_hunt(name) {
                return None;
            }
        }
        if let Story::Killer { name, .. } = &news.0 {
            if !self.may_warn(world, name, WARNING_SECONDS - news.1) {
                return None;
            }
        }
        Some(news)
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
    use crate::world::tests::{creature, ME};
    use crate::world::Event;
    use ot_game::{Condition, Notice, Report};
    use std::rc::Rc;

    const VICTIM: u32 = 0x1000_0020;
    const FALL: Report = Report::CreatureHealth { id: VICTIM, percent: 0 };
    const DEATHS: [(u32, &str, Report); 2] = [(ME, "You lose", Report::Death), (VICTIM, "Lee loses", FALL)];

    fn witness(name: &str, killer: &str, skull: Skull) -> (Brain, World) {
        let (mut brain, mut world) = bot(name);
        Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().channel.killers = true;
        brain.channel_rng = (0..100).map(Rng::seeded).find(|rng| rng.clone().unit() < 0.1).unwrap();
        let pos = world.pos.unwrap().offset(0, 1).unwrap();
        let thing = creature(VICTIM, "Lee", true, 0);
        world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 2.0, &mut Vec::new());
        world.creatures.get_mut(&world.player_id).unwrap().speed = world.rules.walking.speed_at(8);
        let ana = world.creatures.values_mut().find(|c| c.name == "Ana").unwrap();
        ana.name = killer.into();
        ana.speed = world.rules.walking.speed_at(72);
        ana.skull = skull;
        (brain, world)
    }

    fn message(text: &str) -> Report {
        Report::TextMessage { class: Notice::Status, text: text.into() }
    }

    fn blow(who: &str, by: &str) -> Report {
        message(&format!("{who} 12 hitpoints due to an attack by {by}."))
    }

    fn frame(brain: &mut Brain, world: &mut World, now: f64, reports: impl IntoIterator<Item = Report>) {
        let mut events = Vec::new();
        brain.begin_frame(world);
        for report in reports {
            world.apply(report, now, &mut events);
        }
        world.end_frame(&mut events);
        brain.on_events(world, &events, now);
    }

    fn warning(brain: &Brain, now: f64) -> Option<String> {
        match brain.shared.people.borrow_mut().take_news(now)?.0 {
            Story::Killer { name, .. } => Some(name),
            _ => None,
        }
    }

    fn falls(brain: &mut Brain, world: &mut World, killer: &str) {
        frame(brain, world, 3.0, [blow("Lee loses", killer), FALL]);
        world.creatures.values_mut().find(|c| c.name == killer).unwrap().visible = false;
    }

    #[test]
    fn a_witness_does_not_name_somebody_who_helped_the_victim() {
        let (mut brain, mut world) = witness("Wisp", "Frost", Skull::White);
        brain.shared.bands.borrow_mut().mood_bot = Some(("Lee".into(), (brain.clock)() + 60.0));
        falls(&mut brain, &mut world, "Frost");
        assert!(warning(&brain, 4.0).is_none());
    }

    #[test]
    fn a_witness_does_not_warn_about_the_mood_victim_answering_the_bot() {
        let (mut brain, mut world) = witness("Wisp", "Ember", Skull::White);
        brain.shared.bands.borrow_mut().mood_day = world.rules.day((brain.clock)());
        brain.shared.bands.borrow_mut().mood_pair = Some(("Spark".into(), "Ember".into()));
        world.creatures.get_mut(&VICTIM).unwrap().name = "Spark".into();
        frame(&mut brain, &mut world, 3.0, [blow("Spark loses", "Ember"), FALL]);
        assert!(warning(&brain, 4.0).is_none());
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
    fn the_latest_marked_attacker_counts_even_when_someone_else_finishes_the_fight() {
        for (skull, expected) in [(Skull::None, "Ana"), (Skull::Red, "Eve")] {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            let pos = world.pos.unwrap().offset(-1, 0).unwrap();
            let thing = creature(VICTIM + 1, "Eve", true, 0);
            let hit = message("Lee loses 1 hitpoint due to a critical attack by Ana.");
            frame(&mut brain, &mut world, 2.0, [hit, Report::CreatureHealth { id: VICTIM, percent: 10 }]);
            let eve = Report::TileAdd { pos, stack_pos: 1, thing };
            let mark = Report::CreatureSkull { id: VICTIM + 1, skull };
            frame(&mut brain, &mut world, 3.0, [eve, blow("Lee loses", "Eve"), mark, FALL]);
            frame(&mut brain, &mut world, 3.1, [blow("Lee loses", "a rat")]);
            assert_eq!(warning(&brain, 4.0).as_deref(), Some(expected));
        }
    }

    #[test]
    fn ten_seconds_inclusive_even_after_an_unattributed_loss() {
        for (_, who, death) in DEATHS {
            for (now, tells) in [(12.0, true), (12.001, false)] {
                let (mut brain, mut world) = witness("Ben", "Ana", Skull::Red);
                let poison = Report::Conditions(world.conditions.with(Condition::Poisoned));
                frame(&mut brain, &mut world, 2.0, [poison, blow(who, "Ana")]);
                frame(&mut brain, &mut world, now, [message(&format!("{who} 1 hitpoint.")), death.clone()]);
                assert_eq!(warning(&brain, now).is_some(), tells);
            }
        }
    }

    #[test]
    fn only_the_view_at_death_counts() {
        for (victim, who, death) in DEATHS {
            let (_, world) = witness("Ben", "Ana", Skull::White);
            let ana = company::by_name(&world, "Ana").unwrap();
            let leave = |pos| Report::TileRemove { pos, stack_pos: 1 };
            let mark = |id, skull| Report::CreatureSkull { id, skull };
            let thing = creature(VICTIM + 1, "Ana", true, 0);
            let arrive = Report::TileAdd { pos: ana.pos, stack_pos: 1, thing };
            for (reports, tells) in [
                (vec![mark(ana.id, Skull::None), death.clone(), mark(ana.id, Skull::Red)], false),
                (vec![leave(ana.pos), death.clone(), arrive.clone(), mark(VICTIM + 1, Skull::Red)], false),
                (vec![arrive, death.clone(), leave(ana.pos)], false),
                (vec![leave(world.creatures[&victim].pos), death.clone()], false),
                (vec![death, leave(world.creatures[&victim].pos), leave(ana.pos)], true),
            ] {
                let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
                frame(&mut brain, &mut world, 3.0, std::iter::once(blow(who, "Ana")).chain(reports.iter().cloned()));
                assert_eq!(warning(&brain, 4.0).is_some(), tells, "{who} {reports:?}");
            }
        }
    }

    #[test]
    fn a_marked_or_unreadable_victim_stays_out_of_warnings() {
        for (victim, who, death) in DEATHS {
            for skull in
                [Skull::Yellow, Skull::White, Skull::Red, Skull::Black, Skull::Orange, Skull::Other(7), Skull::Green]
            {
                let (mut brain, mut world) = witness("Ben", "Ana", Skull::Red);
                let mark = |skull| Report::CreatureSkull { id: victim, skull };
                let reports = [blow(who, "Ana"), mark(skull), death.clone(), mark(Skull::None)];
                frame(&mut brain, &mut world, 3.0, reports);
                assert_eq!(warning(&brain, 4.0).is_some(), skull == Skull::Green, "{who} {skull:?}");
            }
        }
    }

    #[test]
    fn only_a_server_health_loss_before_death_counts() {
        for (_, who, death) in DEATHS {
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
                let (mut brain, mut world) = witness("Ben", "Ana", Skull::Red);
                frame(&mut brain, &mut world, 3.0, [message(&format!("{who} {loss}")), death.clone()]);
                let news = brain.shared.people.borrow_mut().take_news(4.0);
                assert!(!matches!(news, Some((Story::Killer { .. } | Story::Plain(Kind::Fell, _), _))), "{loss}");
            }
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            let chat = Report::Speak(ot_game::report::Speak {
                statement_id: 1,
                speaker: "Ana".into(),
                level: 8,
                class: ot_game::Voice::Say,
                pos: world.pos,
                channel: None,
                text: format!("{who} 12 hitpoints due to an attack by Ana."),
            });
            frame(&mut brain, &mut world, 3.0, [chat, death, blow(who, "Ana")]);
            let news = brain.shared.people.borrow_mut().take_news(4.0);
            assert_eq!(news.map(|(story, _)| story.kind()), (who == "You lose").then_some(Kind::Died));
        }
    }

    #[test]
    fn a_burn_counts_and_the_victim_warns_after_recovering() {
        let (mut first, mut world) = witness("Ben", "Ana", Skull::White);
        let burning = Report::Conditions(world.conditions.with(Condition::Burning));
        frame(&mut first, &mut world, 2.0, [burning, blow("You lose", "Ana")]);
        world.creatures.values_mut().find(|c| c.name == "Ana").unwrap().speed = 0;
        frame(&mut first, &mut world, 3.0, [Report::Death]);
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
    fn only_a_stranger_can_report_a_bot_even_before_peace() {
        for who in ["friend", "rival", "hunter", "helper", "partner", "stranger", "peace"] {
            let name = if who == "friend" { "Ana" } else { "Cat" };
            let (mut brain, mut world) = witness("Ben", name, Skull::Red);
            match who {
                "friend" => {
                    let mut people = brain.shared.people.borrow_mut();
                    for n in 0..4 {
                        people.helped(name, f64::from(n) * 1000.0);
                    }
                    assert!(people.tie(name).good());
                }
                "rival" => {
                    brain.shared.people.borrow_mut().hurt(name, 1.0);
                    assert!(brain.shared.people.borrow().tie(name).grudge());
                }
                "hunter" => brain.reflexes.struck_players.push((VICTIM, "Lee".into(), 1.0)),
                "helper" => brain.shared.people.borrow_mut().helps_against("Lee", 1.0),
                "partner" => {
                    let cat = world.creatures.values_mut().find(|c| c.name == name).unwrap();
                    cat.party_shield = ot_game::PartyMark::Member;
                }
                "peace" => {
                    brain.shared.bands.borrow_mut().peace.begin("Lee", (brain.clock)() as u64, 3600, true);
                }
                _ => {}
            }
            falls(&mut brain, &mut world, name);
            assert_eq!(warning(&brain, 4.0).is_some(), matches!(who, "stranger" | "peace"), "{who}");
        }
    }

    #[test]
    fn an_answer_to_its_own_attack_is_no_news_even_if_it_dies_after_the_truce() {
        for (hunted, read_all) in [(false, true), (true, true), (false, false)] {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::Red);
            world.unread = !read_all;
            if hunted {
                let ana = world.creatures.values().find(|c| c.name == "Ana").unwrap().id;
                brain.reflexes.spare(ana, "ana".into(), 3.0);
            }
            frame(&mut brain, &mut world, 2.9, [blow("You lose", "Ana")]);
            frame(&mut brain, &mut world, 4.0, [Report::Death]);
            // After a frame it could not read, the skulls it remembers may be old.
            assert_eq!(warning(&brain, 5.0).is_some(), !hunted && read_all);
        }
    }

    #[test]
    fn a_goodbye_right_after_the_death_does_not_make_the_companion_news() {
        for together in [false, true] {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            let says = |text: &str| Event::Heard {
                speaker: "Ana".into(),
                class: ot_game::Voice::Private,
                text: text.into(),
                pos: None,
                channel: None,
            };
            if together {
                brain.on_events(&world, &[says("come with me")], 2.0);
                play(&mut brain, &world, 3..30);
                assert_eq!(brain.company.with(), Some("Ana"));
            }
            let mut events = Vec::new();
            brain.begin_frame(&mut world);
            for report in [blow("Lee loses", "Ana"), FALL] {
                world.apply(report, 30.0, &mut events);
            }
            world.end_frame(&mut events);
            events.push(says("bye"));
            brain.on_events(&world, &events, 30.0);
            assert_eq!(brain.company.with(), None);
            assert_eq!(warning(&brain, 31.0).is_some(), !together);
        }
    }

    #[test]
    fn a_skull_hunt_stays_quiet_whichever_bot_sees_the_death_first() {
        for hunter_first in [false, true] {
            let (mut ben, mut here) = witness("Ben", "Cat", Skull::White);
            let (mut cat, mut there) = witness("Cat", "Ben", Skull::None);
            cat.shared.owner = ben.shared.owner + 1;
            cat.shared.bands = Rc::clone(&ben.shared.bands);
            cat.reflexes.struck_players.push((VICTIM, "Lee".into(), 2.0));
            let mut turns = [(&mut ben, &mut here), (&mut cat, &mut there)];
            if hunter_first {
                turns.reverse();
            }
            for (bot, world) in turns {
                let red = Report::CreatureSkull { id: VICTIM, skull: Skull::Red };
                frame(bot, world, 3.0, [red, blow("Lee loses", "Cat"), FALL]);
                assert!(bot.shared.people.borrow_mut().take_news(4.0).is_none());
            }
            assert!(ben.shared.bands.borrow().peace.holds("Lee", (ben.clock)() as u64));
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
        for why in names.into_iter().chain(["island", "unknown", "channel", "peace", "listed"]) {
            let (mut brain, mut world) = witness("Ben", why, Skull::White);
            match why {
                "island" => {
                    let map = crate::knowledge::tests::with_beginners();
                    world.pos = Some(map.cities()[map.beginners().unwrap()].temple);
                    brain.shared.knowledge = Rc::new(map);
                }
                "unknown" => brain.shared.knowledge = Rc::default(),
                "channel" => world.rules = crate::profile::rules(),
                "listed" => Rc::make_mut(&mut brain.behavior).temperaments.never_hunted = vec![why.into()],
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
                cat.talker.channel.joined = true;
                if typing {
                    world.creatures.values_mut().find(|c| c.name == killer).unwrap().skull = Skull::None;
                    assert!(play(&mut cat, &world, 2..3).is_empty());
                    assert_eq!(cat.talker.channel.typing.as_ref().unwrap().kind, Kind::Level);
                    world.creatures.values_mut().find(|c| c.name == killer).unwrap().skull = Skull::Red;
                }
                let mut same = cat.channel_rng.clone();
                falls(&mut cat, &mut world, killer);
                assert_eq!(cat.channel_rng.clone().next_u64(), same.next_u64());
                assert!(play(&mut cat, &world, 3..4).is_empty());
                assert_eq!(cat.talker.channel.typing.as_ref().unwrap().kind, Kind::Level);
            }
        }
    }

    #[test]
    fn an_expired_warning_cannot_hold_up_a_find_while_busy() {
        let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
        falls(&mut brain, &mut world, "Ana");
        let mut people = brain.shared.people.borrow_mut();
        people.happened(Kind::Found, "sword".into(), 304.0);
        assert_eq!(people.take_news(305.0).unwrap().0.kind(), Kind::Found);
    }

    #[test]
    fn a_warning_gets_an_ouch_and_one_detail_if_asked() {
        for (question, answer) in [("where?", "testville"), ("who?", "called ana is pking")] {
            let (mut ben, mut world) = witness("Ben", "Ana Is Pking", Skull::White);
            let (mut cat, there) = witness("Cat", "Ana Is Pking", Skull::None);
            cat.shared.partners = Rc::clone(&ben.shared.partners);
            Rc::make_mut(&mut ben.behavior).talk.as_mut().unwrap().channel.react = 1.0;
            play(&mut cat, &there, 2..10);
            falls(&mut ben, &mut world, "Ana Is Pking");
            let (at, news) =
                (4..95).find_map(|t| play(&mut ben, &world, t..t + 1).pop().map(|line| (t, line))).unwrap();
            let next = ben.shared.partners.borrow().room.next;
            cat.clock = || 1_800_000_001.0;
            cat.on_events(&there, &[heard(&there, "Ben", &news)], f64::from(at + 1));
            let ouch = play(&mut cat, &there, at + 2..at + 14);
            assert_eq!(ouch.len(), 1);
            let talk = cat.behavior.talk.as_ref().unwrap();
            assert!(talk.tongues[0].news[&Kind::Ouch].contains(&ouch[0]));
            assert_eq!(ben.shared.partners.borrow().room.next, next);
            assert_eq!(ben.shared.partners.borrow().room.answer_at, 0);
            ben.clock = || 1_800_000_014.0;
            ben.on_events(&world, &[heard(&world, "Cat", &ouch[0])], f64::from(at + 14));
            for (bot, room) in [(&mut cat, &there), (&mut ben, &world)] {
                bot.clock = || 1_800_000_015.0;
                bot.on_events(room, &[heard(room, "Visitor", question)], f64::from(at + 15));
            }
            assert!(play(&mut cat, &there, at + 16..at + 31).is_empty());
            let said = play(&mut ben, &world, at + 16..at + 31);
            assert!(said.len() == 1 && said[0].ends_with(answer), "{said:?}");
            ben.clock = || 1_800_000_031.0;
            ben.on_events(&world, &[heard(&world, "Visitor", question)], f64::from(at + 31));
            assert!(play(&mut ben, &world, at + 32..at + 46).is_empty());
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
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            let (mut before, home) = bot("Ben");
            assert!(!before.behavior.talk.as_ref().unwrap().channel.killers);
            Rc::make_mut(&mut brain.behavior).talk.as_mut().unwrap().channel.killers = enabled;
            before.channel_rng = brain.channel_rng.clone();
            for bot in [&mut brain, &mut before] {
                bot.shared.people.borrow_mut().hurt("Ana", 2.0);
            }
            let hit = "You lose 12 hitpoints due to an attack by Ana.";
            let heal = "You were healed by Ana for 5 hitpoints.";
            let message = |text: &str| Report::TextMessage { class: Notice::Event, text: text.into() };
            frame(&mut brain, &mut world, 3.0, [message(hit), Report::Death, message(heal)]);

            // Replay the old operations independently, including the heal after Died.
            before.on_blow(&world, hit, 3.0);
            before.shared.people.borrow_mut().died(Some("Ana"), 3.0);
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
    fn an_ordinary_death_can_name_a_real_hit_but_never_our_targets_return_blow() {
        for why in ["no skull", "failed roll", "picked on", "helped"] {
            let (mut brain, mut world) = witness("Ben", "Ana", Skull::White);
            match why {
                "no skull" => world.creatures.values_mut().find(|c| c.name == "Ana").unwrap().skull = Skull::None,
                "failed roll" => {
                    brain.channel_rng = (0..1000).map(Rng::seeded).find(|rng| rng.clone().unit() > 0.95).unwrap();
                }
                "picked on" => brain.shared.people.borrow_mut().picks_on("Ana", 1.0),
                _ => brain.shared.people.borrow_mut().helps_against("Ana", 1.0),
            }
            frame(&mut brain, &mut world, 3.0, [blow("You lose", "Ana"), Report::Death]);
            let (story, _) = brain.shared.people.borrow_mut().take_news(4.0).unwrap();
            let named = matches!(why, "no skull" | "failed roll");
            assert_eq!(story.kind(), if named { Kind::Fell } else { Kind::Died }, "{why}");
        }
    }
}
