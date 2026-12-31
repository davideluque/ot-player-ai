//! One decision per meeting. Only the bot that claimed the fight may pursue it.

use super::relations::Tie;
use super::temperament::People;
use super::{company, duel, pace, pieces, quarrel, reflexes, tree, Brain, RealPlayers, Topic, World};
use crate::pathfind::find_path;
use crate::world::{Creature, Event};
use ot_game::{Condition, CreatureKind, Deed, Position, Skull};
use std::collections::HashMap;

const OUT_OF_SIGHT: f64 = 180.0;
const HUNTERS: usize = 3;
/// A blow this soon after the bot let go was still meant for the fight.
const LAST_BLOWS: f64 = 1.5;

#[derive(Debug, Default)]
pub(super) struct Claims {
    hunting: HashMap<String, u32>,
}

impl Claims {
    fn take(&mut self, name: &str, owner: u32) -> bool {
        let key = name.to_lowercase();
        if self.hunting.len() >= HUNTERS || self.hunting.contains_key(&key) {
            return false;
        }
        self.hunting.insert(key, owner);
        true
    }

    fn release(&mut self, name: &str, owner: u32) {
        let key = name.to_lowercase();
        if self.hunting.get(&key) == Some(&owner) {
            self.hunting.remove(&key);
        }
    }
}

struct Meeting {
    seen: f64,
    decide_at: Option<f64>,
}

struct Chase {
    id: u32,
    name: String,
    began: Option<f64>,
    answered: bool,
    died: bool,
}

#[derive(Default)]
pub(super) struct Hunt {
    meetings: HashMap<String, Meeting>,
    due: Vec<u32>,
    chase: Option<Chase>,
    /// Whom it let go, and when. What they had already dealt cannot reopen the fight;
    /// if they go on striking, it defends itself like anybody.
    stopped: Option<(u32, f64)>,
    /// When this turn began.
    turn: f64,
}

impl Hunt {
    pub(super) fn target(&self) -> Option<u32> {
        self.chase.as_ref().map(|c| c.id)
    }

    pub(super) fn stopped(&self, id: u32) -> bool {
        self.stopped.is_some_and(|(who, _)| who == id)
    }

    pub(super) fn thinking(&self, name: &str) -> Option<f64> {
        self.meetings.get(name)?.decide_at
    }

    pub(super) fn considering(&self, id: u32) -> bool {
        self.target() == Some(id) || self.due.contains(&id)
    }
}

impl super::data::Hunts {
    pub(super) fn peace_seconds(&self, died: bool) -> u64 {
        if died {
            u64::from(self.peace_days) * 24 * 3600
        } else {
            u64::from(self.peace_minutes) * 60
        }
    }

    fn chance(&self, tie: Tie, brave: f64) -> f64 {
        let chance = match tie {
            Tie::Stranger => self.stranger,
            Tie::Rival => self.rival,
            Tie::Enemy => self.enemy,
            Tie::Friend | Tie::Partner => 0.0,
        };
        (chance * (0.5 + brave)).min(0.95)
    }
}

fn colour(skull: Skull) -> Option<&'static str> {
    match skull {
        Skull::Red => Some("red"),
        Skull::Black => Some("black"),
        _ => None,
    }
}

fn reachable(world: &World, here: Position, there: Position) -> bool {
    let diagonal = world.rules.walking.diagonal_steps;
    (here.distance(there) <= reflexes::fighting_reach(world) && world.clear_shot(here, there))
        || find_path(here, there, 1, 150, diagonal, |p| world.walkable(p)).is_some()
}

impl Brain {
    /// Only a player we actually went for counts. They can disappear in the same frame.
    pub(super) fn saw_player_fall(&mut self, world: &World, events: &[Event]) {
        let chase = self.skull_hunt.chase.as_ref().filter(|c| c.began.is_some() && !c.died);
        let target = self.reflexes.player_target.as_ref().map(|(id, name)| (*id, name));
        let Some((id, name)) = target.or_else(|| chase.map(|c| (c.id, &c.name))) else { return };
        if world.creatures.get(&id).is_some_and(|c| c.kind != CreatureKind::Player || c.name != *name) {
            return;
        }
        let fell = |e: &Event| matches!(e, Event::CreatureHealth { id: who, new: 0, .. } if *who == id);
        if world.dead_creature(id).is_none() && !events.iter().any(fell) {
            return;
        }
        let name = name.clone();
        self.reflexes.player_target = None;
        if let Some(chase) = self.skull_hunt.chase.as_mut().filter(|c| c.id == id) {
            chase.died = true;
        }
        self.shared.people.borrow_mut().avenged(&name);
        self.leave_in_peace(&name, true);
    }

    fn leave_in_peace(&mut self, name: &str, died: bool) {
        let rules = &self.behavior.hunts;
        let now = (self.clock)() as u64;
        if self.shared.bands.borrow_mut().peace.begin(name, now, rules.peace_seconds(died), died) {
            let (n, unit) = if died { (rules.peace_days, "day") } else { (rules.peace_minutes, "minute") };
            let plural = if n == 1 { "" } else { "s" };
            self.notes.push(Topic::Fight.story(format!("leaves {name} in peace for {n} {unit}{plural}")));
        }
    }

    pub(super) fn hunts_skulls(&self) -> bool {
        self.behavior.hunts.skulls && self.behavior.temperaments.real_players != RealPlayers::Off
    }

    pub(super) fn meet_skulls(&mut self, world: &World, here: Position, blows: &[(u32, f64)], now: f64) {
        let enabled = self.hunts_skulls();
        let hunt = &mut self.skull_hunt;
        hunt.turn = now;
        hunt.stopped =
            hunt.stopped.filter(|&(id, at)| blows.iter().any(|&(who, last)| who == id && last <= at + LAST_BLOWS));
        hunt.due.clear();
        if !enabled && hunt.meetings.is_empty() {
            return;
        }
        hunt.meetings.retain(|_, m| now - m.seen < OUT_OF_SIGHT);
        let (least, most) = self.behavior.company.skull_seconds;
        for c in world.visible_creatures() {
            if c.kind != CreatureKind::Player || c.id == world.player_id || c.pos.z != here.z || c.health_percent == 0 {
                continue;
            }
            let key = c.name.to_lowercase();
            // Losing the skull or changing id in sight does not start a new meeting.
            if let Some(meeting) = hunt.meetings.get_mut(&key) {
                meeting.seen = now;
            }
            if !enabled || colour(c.skull).is_none() {
                continue;
            }
            let meeting = match hunt.meetings.entry(key) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    if !reachable(world, here, c.pos) {
                        continue;
                    }
                    entry.insert(Meeting { seen: now, decide_at: Some(now + self.rng.range(least, most)) })
                }
            };
            if let Some(at) = meeting.decide_at {
                let ready = self.reflexes.ready(pace::Sight::Foe(c.id), world, now);
                if now >= at && ready {
                    meeting.decide_at = None;
                    hunt.due.push(c.id);
                }
            }
        }
        hunt.due.sort_by_key(|id| (here.distance(world.creatures[id].pos), *id));
    }

    /// Checked both when deciding and independently before each attack and cast.
    fn allowed_skull(&self, world: &World, foe: &Creature, people: &People, now: f64) -> Result<(), &'static str> {
        if !self.hunts_skulls() {
            return Err("the hunt is off");
        }
        let here = world.pos.ok_or("lost sight of them")?;
        if foe.health_percent == 0 {
            return Err("they died");
        }
        if world.dead
            || !foe.visible
            || foe.kind != CreatureKind::Player
            || foe.id == world.player_id
            || foe.pos.z != here.z
        {
            return Err("lost sight of them");
        }
        if colour(foe.skull).is_none() {
            return Err("the skull is gone");
        }
        let rules = &self.behavior.hunts;
        if duel::level_of(world, foe, 0.0) < f64::from(world.stats.level) * rules.weakest {
            return Err("they look too weak");
        }
        if rules.never.contains(&foe.name.to_lowercase()) {
            return Err("on the list of players to leave in peace");
        }
        if self.shared.bands.borrow().peace.holds(&foe.name, (self.clock)() as u64) {
            return Err("leaving them in peace");
        }
        if people.tie(&foe.name).good() || self.hunts_beside(&foe.name) || company::in_a_party(foe.party_shield) {
            return Err("a friend or companion");
        }
        let knowledge = &self.shared.knowledge;
        if self.shared.island_at(here) || self.shared.island_at(foe.pos) {
            return Err("on beginners' grounds");
        }
        if world.conditions.has(Condition::InProtectionZone)
            || knowledge.near_safety(here, rules.far_from_safety)
            || knowledge.near_safety(foe.pos, rules.far_from_safety)
        {
            return Err("too close to safety");
        }
        let around = pieces::Surroundings { world, knowledge, claims: &self.shared.claims, owner: self.shared.owner };
        if self.company.gives_way(now, self.behavior.company.stay_away_minutes)
            || self.company.is_leaving()
            || self.chooser.current.is_some_and(|cur| self.plans[cur].sent_away())
            || tree::keeps_away_from(&around, here)
            || tree::keeps_away_from(&around, foe.pos)
        {
            return Err("giving way");
        }
        if !reachable(world, here, foe.pos) {
            return Err("out of reach");
        }
        Ok(())
    }

    fn free_to_hunt(&self, world: &World, now: f64) -> bool {
        let walking =
            *self.mover.state() == crate::mover::MoveState::Moving || now - self.last_step < super::WALKING_SECONDS;
        let bands = self.shared.bands.borrow();
        let out = self.plan_fights || walking || self.hunting_ground().is_some();
        let busy = self.making_room.is_some()
            || self.at_a_counter
            || world.shop.is_some()
            || self.to_shelter
            || self.skulls.values().any(|d| matches!(d, super::skulls::Decision::Left { .. }))
            || self.gets_out.is_some()
            || self.fleeing
            || self.company.with().is_some()
            || self.company.begins(now)
            || bands.leads(self.shared.owner)
            || bands.follows(self.shared.owner)
            || self.reflexes.helping.is_some();
        out && !busy && self.in_the_game_since.is_some_and(|at| now - at >= super::SETTLE_IN_SECONDS)
    }

    pub(super) fn skull_choice(&self, eye: &duel::Eye, people: &People, now: f64) -> Option<(u32, f64)> {
        let world = eye.world;
        let hunt = &self.skull_hunt;
        if hunt.due.is_empty() || hunt.chase.is_some() {
            return None;
        }
        if !self.free_to_hunt(world, now)
            || self.reflexes.target().is_some()
            || eye.monsters != 0
            || !eye.attackers.is_empty()
            || super::dull::weapon(world).is_none()
            || world.stats.max_health == 0
            || reflexes::health_share(world) <= 0.8
            || eye.supplies.mana_left.is_some_and(|mana| mana <= 0.6)
            || tree::is_marked(world)
            || world.conditions.has(Condition::ProtectionZoneBlock)
            || quarrel::is_too_late(world.rules, (self.clock)())
        {
            return None;
        }
        let can_heal = |s: &ot_data::Spell| {
            s.castable_by(self.pack.vocation(), u32::from(world.stats.level))
                && s.mana <= world.stats.mana
                && self.reflexes.refused.get(&s.words).is_none_or(|until| now >= *until)
        };
        if self.behavior.reflexes.heal.is_none()
            || (eye.supplies.health == 0 && !eye.knowledge.healing.iter().any(can_heal))
        {
            return None;
        }
        for id in &hunt.due {
            let foe = &world.creatures[id];
            if self.allowed_skull(world, foe, people, now).is_err() {
                continue;
            }
            let odds = duel::odds(eye, foe, people);
            // Nobody else is coming. A wounded veteran can still be dangerous.
            if odds.my_level < 1.25 * odds.their_level
                || !quarrel::looks_easy(&duel::Odds { friends: 0, ..odds }, eye.brave)
            {
                continue;
            }
            return Some((*id, self.behavior.hunts.chance(people.tie(&foe.name), eye.brave)));
        }
        None
    }

    pub(super) fn choose_skull(&mut self, world: &World, id: u32, chance: f64) {
        let foe = &world.creatures[&id];
        let mut bands = self.shared.bands.borrow_mut();
        if self.rng.chance(chance) && bands.skull_hunts.take(&foe.name, self.shared.owner) {
            self.skull_hunt.chase =
                Some(Chase { id, name: foe.name.clone(), began: None, answered: false, died: false });
        }
    }

    fn check_chase(&self, world: &World, people: &People, now: f64) -> Result<u32, &'static str> {
        let chase = self.skull_hunt.chase.as_ref().ok_or("no hunt")?;
        if chase.died {
            return Err("they died");
        }
        let foe = world.creatures.get(&chase.id).filter(|c| c.name == chase.name).ok_or("lost sight of them")?;
        self.allowed_skull(world, foe, people, now)?;
        let bands = self.shared.bands.borrow();
        if bands.skull_hunts.hunting.get(&chase.name.to_lowercase()) != Some(&self.shared.owner) {
            return Err("the hunt is over");
        }
        if chase.began.is_some_and(|at| now - at >= tree::PICKED_FIGHT_SECONDS) {
            return Err("the fight has gone on long enough");
        }
        Ok(chase.id)
    }

    pub(super) fn skull_target(&self, world: &World, people: &People, now: f64) -> Option<u32> {
        self.check_chase(world, people, now).ok()
    }

    pub(super) fn guard_skull_hunt(&mut self, world: &World, now: f64) -> bool {
        let Some(chase) = &self.skull_hunt.chase else { return false };
        let check = self.check_chase(world, &self.shared.people.borrow(), now);
        let lost = chase.began.is_some() && !chase.answered && self.reflexes.target() != Some(chase.id);
        let reason = match check {
            Err(why) => why,
            Ok(_) if lost => "lost the target",
            Ok(id) => return self.reflexes.target() == Some(id),
        };
        self.end_skull_hunt(reason);
        self.mover.stop();
        false
    }

    /// Once the other player hits back, the duel decides whether to fight or run.
    pub(super) fn follow_skull(
        &mut self,
        world: &World,
        fight: &super::Fight,
        people: &People,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<u32> {
        let id = self.skull_hunt.target()?;
        let reply = fight.nearby.blows.iter().any(|&(who, _)| who == id);
        let advice = fight.response.advice;
        let reason = if let Err(why) = self.check_chase(world, people, now) {
            why
        } else if advice.runs || advice.stays {
            "getting away"
        } else if fight.response.monsters > 0 || fight.nearby.blows.iter().any(|&(who, _)| who != id) {
            "under attack"
        } else if let Some(chase) = self.skull_hunt.chase.as_mut() {
            chase.answered |= reply;
            if !chase.answered {
                return Some(id);
            }
            if reply && advice.stopped != Some(id) {
                return None;
            }
            "they stopped fighting"
        } else {
            return None;
        };
        self.end_skull_hunt(reason);
        self.reflexes.stand_down(&mut self.mover, out);
        None
    }

    pub(super) fn pursued(&mut self, world: &World, people: &mut People, now: f64) {
        let Some(chase) = &mut self.skull_hunt.chase else { return };
        if chase.began.is_none() {
            if self.reflexes.target() != Some(chase.id) {
                self.end_skull_hunt("did not strike");
                return;
            }
            let Some(mark) = colour(world.creatures[&chase.id].skull) else { return };
            chase.began = Some(now);
            people.picks_on(&chase.name, now);
            let line = format!("goes for {}, who has a {mark} skull", chase.name);
            people.tell_for_good(Topic::Fight.story(line), now);
        }
    }

    pub(super) fn end_skull_hunt(&mut self, why: &str) {
        let Some(chase) = self.skull_hunt.chase.take() else { return };
        self.shared.bands.borrow_mut().skull_hunts.release(&chase.name, self.shared.owner);
        if chase.began.is_some() {
            self.skull_hunt.stopped = Some((chase.id, self.skull_hunt.turn));
            self.notes.push(Topic::Fight.story(format!("lets {} go: {why}", chase.name)));
            if !chase.died {
                self.leave_in_peace(&chase.name, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::tests::{appears, brain_with, has, healing_spells};
    use crate::brain::Shared;
    use crate::rng::Rng;
    use crate::world::tests::{stand_at, world, ME, ROD};
    use ot_game::{Conditions, Item, Slot, Speech};
    use std::rc::Rc;

    const ANA: u32 = 0x1000_0010;
    const PLAN: &str = r#"
[plan.main]
steps = [{ wait = [300, 300] }]
[players.attacks]
on_real_players = "defend"
[players.hunts]
skulls = true
never = ["Bob"]
red = { stranger = 1, rival = 1, enemy = 1 }
far_from_safety = 15
weakest = 0.5
[reflex.fight_back]
calm_after_seconds = 8
[reflex.heal]
below = 0.6
[reflex.strike]
keep_mana = 0.5
runes = [{ name = "bolt rune", vocations = ["druid"], count = 5, health = 500, kind = "ordinary" }]
"#;

    // The safe tile is at x = 100. Both players are just outside the buffer.
    fn meeting(mark: Skull) -> (Brain, World) {
        meeting_with_rune(mark, true)
    }

    fn meeting_with_rune(mark: Skull, direct_hit: bool) -> (Brain, World) {
        let mut knowledge = crate::knowledge::tests::knowledge(&["T................................", ":", ":"]);
        knowledge.learn_spells(&healing_spells());
        let bolt = ot_data::Spell {
            group: "attack".into(),
            aggressive: true,
            at_the_target: true,
            need_target: true,
            direct_hit: true,
            damage: "physical".into(),
            words: "bolt".into(),
            cooldown_ms: 60000,
            ..Default::default()
        };
        // This would win on level if the cast path admitted a blast at the target.
        knowledge.strikes.push(ot_data::Spell { words: "blast".into(), direct_hit: false, level: 2, ..bolt.clone() });
        knowledge.strikes.push(bolt.clone());
        knowledge.runes.push(ot_data::Spell { name: "bolt rune".into(), rune: true, rune_id: 401, direct_hit, ..bolt });
        let shared = Shared { owner: 1, vocation: "druid".into(), knowledge: Rc::new(knowledge), ..Default::default() };
        let mut brain = brain_with(PLAN, shared);
        brain.in_the_game_since = Some(-100.0);
        brain.clock = || 100_000.0;
        brain.last_step = 10.0;
        brain.reflexes.pace = Default::default();
        brain.personality.brave = 1.0;
        Rc::make_mut(&mut brain.behavior).company.skull_seconds = (1.0, 1.0);
        let mut world = world();
        stand_at(&mut world, Position::new(115, 100, 7));
        has(&mut world, 200, 100);
        world.stats.level = 40;
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
        world.inventory[Slot::LeftHand] = Some(Item::new(ROD));
        world.inventory[Slot::Belt] = Some(Item::new(401));
        appears(&mut world, ANA, "Ana", Position::new(116, 100, 7));
        let ana = world.creatures.get_mut(&ANA).unwrap();
        ana.speed = world.rules.walking.speed_at(25);
        ana.skull = mark;
        (brain, world)
    }

    fn turn(brain: &mut Brain, world: &World, now: f64) -> Vec<Deed> {
        let mut out = Vec::new();
        brain.tick(world, now, &mut out);
        out
    }

    fn willing() -> Rng {
        let seed = (0..100).find(|&seed| Rng::seeded(seed).unit() < 0.2).unwrap();
        Rng::seeded(seed)
    }

    fn decide(brain: &mut Brain, world: &World) -> Vec<Deed> {
        for now in [10.0, 10.9] {
            assert!(!turn(brain, world, now).contains(&Deed::Attack(ANA)));
        }
        brain.next_evaluation = 20.0;
        // A willing roll even for a careful bot.
        brain.rng = willing();
        turn(brain, world, 11.0)
    }

    fn catch(out: &[Deed], on: bool) -> bool {
        out.iter().any(|d| matches!(d, Deed::FightModes { secure, .. } if *secure == on))
    }

    fn spell(out: &[Deed]) -> bool {
        out.contains(&Deed::Say(Speech::Say("bolt".into())))
    }

    fn rune(out: &[Deed]) -> bool {
        out.iter().any(|d| matches!(d, Deed::UseOnCreature { item_id: 401, creature_id: ANA, .. }))
    }

    #[test]
    fn only_red_and_black_after_a_moment_even_on_another_bot() {
        for mark in [Skull::None, Skull::Yellow, Skull::White, Skull::Green, Skull::Red, Skull::Black] {
            for bot in [false, true] {
                let (mut brain, world) = meeting(mark);
                if bot {
                    brain.shared.bots.borrow_mut().insert("ana".into());
                    brain.shared.online.borrow_mut().insert("ana".into());
                }
                let out = decide(&mut brain, &world);
                let goes = matches!(mark, Skull::Red | Skull::Black);
                assert_eq!(out.contains(&Deed::Attack(ANA)), goes, "{mark:?} bot {bot} {out:?}");
                assert_eq!(catch(&out, false), goes);
                assert_eq!(brain.shared.people.borrow().picked_on("ANA", 11.0), goes);
                if goes {
                    let colour = if mark == Skull::Red { "red" } else { "black" };
                    assert!(brain.news().contains(&format!("goes for Ana, who has a {colour} skull")));
                }
            }
        }
    }

    #[test]
    fn off_takes_no_roll_or_extra_reaction() {
        let (mut brain, world) = meeting(Skull::Red);
        Rc::make_mut(&mut brain.behavior).hunts.skulls = false;
        Rc::make_mut(&mut brain.behavior).company.skull_seconds = (1.0, 3.0);
        let mut expected = brain.rng.clone();
        brain.reflexes.pace = pace::Pace::of(&brain.personality, 23);
        let mut pace = brain.reflexes.pace.clone();
        brain.meet_skulls(&world, world.pos.unwrap(), &[], 10.0);
        assert!(brain.skull_hunt.meetings.is_empty());
        assert_eq!(brain.rng.next_u64(), expected.next_u64());
        assert_eq!(brain.reflexes.pace.seconds(0.0), pace.seconds(0.0));
        brain.reflexes.pace = Default::default();
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    }

    #[test]
    fn no_fight_when_unready_or_when_either_player_is_protected() {
        for why in [
            "friend",
            "partner",
            "party",
            "never",
            "off",
            "too strong",
            "too weak",
            "hurt",
            "mana",
            "empty",
            "unarmed",
            "no heal",
            "own skull",
            "marked",
            "asked",
            "near us",
            "near them",
            "upstairs",
            "gone",
            "new",
            "idle",
        ] {
            let (mut brain, mut world) = meeting(Skull::Red);
            match why {
                "friend" | "partner" => {
                    let mut people = brain.shared.people.borrow_mut();
                    for at in [0.0, 2000.0, 4000.0] {
                        if why == "friend" {
                            people.helped("Ana", at);
                        } else {
                            people.hunts_with("Ana", at);
                        }
                    }
                    assert!(people.tie("Ana").good());
                }
                "party" => world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member,
                "never" => world.creatures.get_mut(&ANA).unwrap().name = "bOB".into(),
                "off" => Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Off,
                "too strong" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(45),
                "too weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(19),
                "hurt" => world.stats.health = 160,
                "mana" => world.stats.mana = 60,
                "empty" => world.stats.mana = 0,
                "unarmed" => world.inventory[Slot::LeftHand] = None,
                "no heal" => Rc::make_mut(&mut brain.behavior).reflexes.heal = None,
                "own skull" => world.creatures.get_mut(&ME).unwrap().skull = Skull::White,
                "marked" => world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock),
                "asked" => brain.company.give_way(world.pos.unwrap(), 10.0),
                "near us" => world.pos = Some(Position::new(114, 100, 7)),
                "near them" => world.creatures.get_mut(&ANA).unwrap().pos.x = 114,
                "upstairs" => world.creatures.get_mut(&ANA).unwrap().pos.z -= 1,
                "gone" => world.creatures.get_mut(&ANA).unwrap().visible = false,
                "new" => brain.in_the_game_since = None,
                "idle" => brain.last_step = f64::NEG_INFINITY,
                _ => unreachable!(),
            }
            let out = decide(&mut brain, &world);
            assert!(!catch(&out, false) && !out.contains(&Deed::Attack(ANA)), "{why}: {out:?}");
        }
    }

    #[test]
    fn a_hunter_can_choose_a_skull_without_prowling_or_walking() {
        let (mut brain, mut world) = crate::brain::tests::among_snakes(false);
        let rules = Rc::make_mut(&mut brain.behavior);
        rules.hunts.skulls = true;
        rules.hunts.far_from_safety = 1;
        rules.temperaments.real_players = RealPlayers::Defend;
        rules.company.skull_seconds = (1.0, 1.0);
        rules.reflexes.heal =
            Some(reflexes::Heal { below: 0.6, potions: vec!["health potion".into()], mana_potions: vec![] });
        brain.clock = || 100_000.0;
        brain.in_the_game_since = Some(-100.0);
        brain.personality.brave = 1.0;
        brain.temper.attacks = false;
        world.inventory[Slot::Belt] = Some(Item::new(crate::world::tests::POTION));
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(8);
        let beside = world.pos.unwrap().offset(-1, 0).unwrap();
        appears(&mut world, ANA, "Ana", beside);
        let ana = world.creatures.get_mut(&ANA).unwrap();
        ana.skull = Skull::Red;
        ana.speed = world.rules.walking.speed_at(5);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    }

    #[test]
    fn not_on_the_beginners_island_even_far_from_the_temple() {
        let (mut brain, mut world) = meeting(Skull::Red);
        let mut knowledge = crate::knowledge::tests::with_beginners();
        knowledge.learn_spells(&healing_spells());
        let index = knowledge.beginners().unwrap();
        let here = knowledge.grounds.iter().find(|g| knowledge.city_index(g.center) == Some(index)).unwrap().center;
        brain.shared.knowledge = Rc::new(knowledge);
        brain.mover = crate::mover::Mover::new(Rc::clone(&brain.shared.knowledge));
        stand_at(&mut world, here);
        world.creatures.get_mut(&ME).unwrap().speed = world.rules.walking.speed_at(40);
        appears(&mut world, ANA, "Ana", here.offset(-1, 0).unwrap());
        let ana = world.creatures.get_mut(&ANA).unwrap();
        ana.speed = world.rules.walking.speed_at(25);
        ana.skull = Skull::Red;
        assert!(brain.shared.on_island(&world));
        assert!(!brain.shared.knowledge.near_safety(here, 15));
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
    }

    #[test]
    fn a_wall_or_a_monster_attacking_keeps_it_from_picking_a_fight() {
        for wall in [true, false] {
            let (mut brain, mut world) = meeting(Skull::Red);
            if wall {
                world.creatures.get_mut(&ANA).unwrap().pos.x = 118;
                for y in 95..=105 {
                    let tile = world.tiles.get_mut(&Position::new(117, y, 7)).unwrap();
                    tile.push(crate::world::Entry::Item(Item::new(crate::world::tests::WALL)));
                }
                assert!(!reachable(&world, world.pos.unwrap(), world.creatures[&ANA].pos));
            } else {
                let id = crate::brain::tests::RAT;
                appears(&mut world, id, "Rat", Position::new(115, 101, 7));
                brain.on_events(&world, &[Event::AttackedBy { id }], 10.0);
            }
            assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        }
    }

    #[test]
    fn a_careful_hunter_that_chose_to_fight_does_not_also_leave() {
        let (mut brain, world) = meeting(Skull::Red);
        brain.personality.brave = 0.2;
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        turn(&mut brain, &world, 12.0);
        assert!(brain.gets_out.is_none());
        assert_eq!(brain.reflexes.target(), Some(ANA));

        let (mut brain, world) = meeting(Skull::Red);
        brain.personality.brave = 0.2;
        Rc::make_mut(&mut brain.behavior).hunts.stranger = 0.0;
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        turn(&mut brain, &world, 12.0);
        assert!(brain.news().iter().any(|line| line.contains("leaves because of a player with a red skull")));
    }

    #[test]
    fn the_gate_closes_before_the_next_spell_or_rune_even_under_full() {
        let reasons = ["skull", "safe", "reload", "off", "never", "peace", "friend", "party", "changed", "too weak"];
        for why in reasons {
            for after_spell in [false, true] {
                let (mut brain, mut world) = meeting(Skull::Red);
                Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Full;
                assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
                if after_spell {
                    assert!(spell(&turn(&mut brain, &world, 12.0)));
                }
                match why {
                    "skull" => world.creatures.get_mut(&ANA).unwrap().skull = Skull::White,
                    "safe" => world.creatures.get_mut(&ANA).unwrap().pos.x = 100,
                    "reload" => {
                        let mut behavior = (*brain.behavior).clone();
                        behavior.hunts.skulls = false;
                        brain.set_behavior(Rc::new(behavior));
                    }
                    "off" => Rc::make_mut(&mut brain.behavior).temperaments.real_players = RealPlayers::Off,
                    "never" => Rc::make_mut(&mut brain.behavior).hunts.never.push("ana".into()),
                    "peace" => brain.leave_in_peace("Ana", true),
                    "friend" => {
                        for at in [0.0, 2000.0, 4000.0] {
                            brain.shared.people.borrow_mut().helped("Ana", at);
                        }
                    }
                    "party" => world.creatures.get_mut(&ANA).unwrap().party_shield = ot_game::PartyMark::Member,
                    "changed" => world.creatures.get_mut(&ANA).unwrap().name = "Eve".into(),
                    "too weak" => world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(12),
                    _ => unreachable!(),
                }
                // Even with the old target still set, the spell path gets no permission.
                assert_eq!(brain.reflexes.target(), Some(ANA));
                assert_eq!(brain.skull_target(&world, &brain.shared.people.borrow(), 16.0), None);
                let out = turn(&mut brain, &world, 16.0);
                assert!(out.contains(&Deed::Attack(0)) && catch(&out, true), "{why} {out:?}");
                assert!(!out.contains(&Deed::Attack(ANA)) && !spell(&out) && !rune(&out));
                assert_eq!(brain.reflexes.target(), None);
                if why == "skull" {
                    assert!(brain.news().contains(&"lets Ana go: the skull is gone".to_string()));
                }
            }
        }
    }

    #[test]
    fn no_blast_or_area_rune_when_the_direct_spell_is_spent() {
        let (mut brain, world) = meeting_with_rune(Skull::Red, false);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert!(spell(&turn(&mut brain, &world, 12.0)));
        let out = turn(&mut brain, &world, 16.0);
        assert_eq!(brain.reflexes.target(), Some(ANA));
        assert!(!out.contains(&Deed::Say(Speech::Say("blast".into()))));
        assert!(!rune(&out));
    }

    #[test]
    fn direct_magic_reaches_only_the_chosen_one_and_a_return_blow_is_not_a_grudge() {
        let (mut brain, mut world) = meeting(Skull::Black);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert!(spell(&turn(&mut brain, &world, 12.0)));
        assert!(rune(&turn(&mut brain, &world, 16.0)));
        brain.temper.fights_back = 1.0;
        for now in 17..32 {
            let now = f64::from(now);
            brain.reflexes.struck_by(ANA, now);
            turn(&mut brain, &world, now);
        }
        assert_eq!(brain.reflexes.target(), Some(ANA));
        assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 0);
        assert!(brain.shared.bands.borrow().calls.is_empty());
        world.creatures.get_mut(&ANA).unwrap().skull = Skull::None;
        brain.reflexes.struck_by(ANA, 32.0);
        let out = turn(&mut brain, &world, 32.0);
        assert!(out.contains(&Deed::Attack(0)) && catch(&out, true));
        assert!(!out.contains(&Deed::Attack(ANA)) && !spell(&out) && !rune(&out));
        // The blow that was on its way does not count.
        brain.reflexes.struck_by(ANA, 33.0);
        assert!(!turn(&mut brain, &world, 33.0).contains(&Deed::Attack(ANA)));
        // But whoever goes on striking is fought off like any attacker.
        let defends = (34..46).any(|now| {
            let now = f64::from(now);
            brain.reflexes.struck_by(ANA, now);
            turn(&mut brain, &world, now).contains(&Deed::Attack(ANA))
        });
        assert!(defends);
        assert_eq!(brain.skull_hunt.target(), None);
    }

    #[test]
    fn out_of_supplies_it_lets_go_before_the_next_blow() {
        for what in ["potion", "rune", "mana", "arrows"] {
            let (mut brain, mut world) = meeting(Skull::Red);
            if what == "potion" {
                let heal = Rc::make_mut(&mut brain.behavior).reflexes.heal.as_mut().unwrap();
                heal.potions.push("health potion".into());
                world.inventory[Slot::Belt] = Some(Item::new(crate::world::tests::POTION));
            }
            if what == "arrows" {
                world.inventory[Slot::LeftHand] = Some(Item::new(crate::world::tests::BOW));
                world.inventory[Slot::Belt] = Some(Item::new(crate::world::tests::ARROW));
            }
            assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)), "{what}");
            world.conditions = Conditions::NONE.with(Condition::ProtectionZoneBlock);
            if what == "mana" {
                world.stats.mana = 0;
            } else {
                world.inventory[Slot::Belt] = None;
            }
            let out = turn(&mut brain, &world, 12.0);
            assert_eq!(brain.skull_hunt.target(), None, "{what}");
            assert!(out.contains(&Deed::Attack(0)) && catch(&out, true), "{what}: {out:?}");
            assert!(!spell(&out) && !rune(&out));
            assert!(brain.news().contains(&"lets Ana go: nothing left to fight with".into()));
            assert!(brain.mover.goal().is_some_and(|p| p.x < 115 && !brain.knowledge().is_safe(p)));
        }
    }

    #[test]
    fn the_duel_takes_over_and_runs_from_a_bad_fight() {
        let (mut brain, mut world) = meeting(Skull::Red);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        assert!(brain.shared.knowledge.home(world.pos.unwrap()).is_some());
        world.stats.health = 50;
        world.creatures.get_mut(&ANA).unwrap().speed = world.rules.walking.speed_at(110);
        for now in [12.0, 13.0] {
            brain.reflexes.struck_by(ANA, now);
            let out = turn(&mut brain, &world, now);
            assert!(!out.contains(&Deed::Attack(ANA)));
        }
        assert!(brain.fleeing);
        assert_eq!(brain.skull_hunt.target(), None);
        assert_eq!(brain.shared.people.borrow().standing("Ana").hurt, 0);
    }

    #[test]
    fn the_tie_sets_the_chance_and_courage_shifts_it_but_never_to_certainty() {
        let rules = crate::brain::data::Hunts::default();
        assert_eq!(rules.chance(Tie::Stranger, 0.5), 0.6);
        assert_eq!(rules.chance(Tie::Rival, 0.5), 0.75);
        assert_eq!(rules.chance(Tie::Enemy, 0.5), 0.9);
        assert_eq!(rules.chance(Tie::Enemy, 1.0), 0.95);
        assert_eq!(rules.chance(Tie::Friend, 1.0), 0.0);
        assert_eq!(rules.chance(Tie::Partner, 1.0), 0.0);
        assert!(rules.chance(Tie::Stranger, 0.0) < 0.6 && rules.chance(Tie::Stranger, 1.0) > 0.6);
    }

    #[test]
    fn a_refusal_lasts_until_several_minutes_out_of_sight() {
        let (mut brain, mut world) = meeting(Skull::Red);
        Rc::make_mut(&mut brain.behavior).hunts.stranger = 0.0;
        assert!(!decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        Rc::make_mut(&mut brain.behavior).hunts.stranger = 1.0;
        world.creatures.get_mut(&ANA).unwrap().visible = false;
        turn(&mut brain, &world, 12.0);
        appears(&mut world, ANA + 1, "Ana", Position::new(115, 101, 7));
        let ana = world.creatures.get_mut(&(ANA + 1)).unwrap();
        ana.skull = Skull::Red;
        ana.speed = world.rules.walking.speed_at(25);
        brain.last_step = 30.0;
        for now in [30.0, 31.0, 32.0] {
            assert!(!turn(&mut brain, &world, now).contains(&Deed::Attack(ANA + 1)));
        }
        world.creatures.get_mut(&(ANA + 1)).unwrap().visible = false;
        turn(&mut brain, &world, 220.0);
        world.creatures.get_mut(&(ANA + 1)).unwrap().visible = true;
        brain.last_step = 221.0;
        turn(&mut brain, &world, 221.0);
        brain.next_evaluation = 230.0;
        brain.rng = willing();
        assert!(turn(&mut brain, &world, 222.0).contains(&Deed::Attack(ANA + 1)));
    }

    #[test]
    fn three_hunters_in_all_and_a_disconnect_releases_the_claim_with_a_pause() {
        let (mut brain, world) = meeting(Skull::Red);
        let bands = Rc::clone(&brain.shared.bands);
        assert!(decide(&mut brain, &world).contains(&Deed::Attack(ANA)));
        {
            let mut bands = bands.borrow_mut();
            assert!(bands.skull_hunts.take("Ben", 2));
            assert!(bands.skull_hunts.take("Cam", 3));
            assert!(!bands.skull_hunts.take("Dan", 4));
        }
        drop(brain);
        let mut bands = bands.borrow_mut();
        assert!(bands.peace.holds("Ana", 100_000));
        assert!(bands.skull_hunts.take("Dan", 4));
    }

    #[test]
    fn one_hunter_then_an_hour_of_peace_or_three_days_after_death() {
        for death in ["escaped", "seen", "forgotten"] {
            let (mut first, mut world) = meeting(Skull::Red);
            let (mut second, other) = meeting(Skull::Red);
            second.shared.owner = 2;
            second.shared.bands = Rc::clone(&first.shared.bands);
            first.shared.people.borrow_mut().hurt("Ana", 0.0);
            assert!(decide(&mut first, &world).contains(&Deed::Attack(ANA)));
            assert!(!decide(&mut second, &other).contains(&Deed::Attack(ANA)));
            let ana = world.creatures.get_mut(&ANA).unwrap();
            ana.visible = false;
            if death == "seen" {
                ana.health_percent = 0;
            } else if death == "forgotten" {
                world.creatures.remove(&ANA);
                first.on_events(&world, &[Event::CreatureHealth { id: ANA, old: 100, new: 0 }], 12.0);
            }
            first.on_events(&world, &[Event::CreatureGone { id: ANA }], 12.0);
            let out = turn(&mut first, &world, 12.0);
            assert!(catch(&out, true));
            let died = death != "escaped";
            let until = 100_000 + if died { 259200 } else { 3600 };
            let length = if died { "3 days" } else { "60 minutes" };
            assert!(first.news().contains(&format!("leaves Ana in peace for {length}")));
            let bands = second.shared.bands.borrow();
            assert!(bands.peace.holds("ANA", until - 1));
            assert!(!bands.peace.holds("ana", until));
            let people = first.shared.people.borrow();
            assert_eq!(people.standing("Ana").score, if died { 0.0 } else { -3.0 });
            let kills = people.moments_with("Ana").filter(|m| m.what == crate::memory::What::Avenged);
            assert_eq!(kills.count(), usize::from(died));
        }
    }

    #[test]
    fn another_bots_peace_blocks_a_hunt_silently_until_a_first_blow() {
        let (mut hunter, world) = meeting(Skull::Red);
        let (mut other, elsewhere) = meeting(Skull::Red);
        other.shared.owner = 2;
        other.shared.bands = Rc::clone(&hunter.shared.bands);
        other.leave_in_peace("aNA", true);
        assert!(!decide(&mut hunter, &world).contains(&Deed::Attack(ANA)));
        assert!(!hunter.news().iter().any(|line| line.contains("peace")));
        let blow = "You lose 12 hitpoints due to an attack by Ana.";
        other.shared.people.borrow_mut().picks_on("Ana", 1.0);
        other.on_blow(&elsewhere, blow, 2.0);
        hunter.on_blow(&world, &format!("{blow}  (damage reflection)"), 11.5);
        assert!(hunter.shared.bands.borrow().peace.holds("Ana", 100_000));
        hunter.on_blow(&world, blow, 12.0);
        assert!(!other.shared.bands.borrow().peace.holds("Ana", 100_000));
    }

    #[test]
    fn a_new_attack_after_death_is_no_reply_to_the_old_hunt() {
        let (mut hunter, mut world) = meeting(Skull::Red);
        assert!(decide(&mut hunter, &world).contains(&Deed::Attack(ANA)));
        world.creatures.get_mut(&ANA).unwrap().health_percent = 0;
        turn(&mut hunter, &world, 12.0);
        assert!(hunter.shared.bands.borrow().peace.holds("Ana", 100_000));
        assert!(hunter.shared.people.borrow().picked_on("Ana", 30.0));
        world.creatures.get_mut(&ANA).unwrap().health_percent = 100;
        hunter.on_blow(&world, "You lose 12 hitpoints due to an attack by Ana.", 30.0);
        assert!(!hunter.shared.bands.borrow().peace.holds("Ana", 100_000));
    }

    #[test]
    fn reloading_can_shorten_but_never_prolong_either_pause() {
        let (mut brain, _) = meeting(Skull::Red);
        brain.leave_in_peace("Ana", true);
        brain.leave_in_peace("Ben", false);
        let mut rules = (*brain.behavior).clone();
        for (days, minutes) in [(1, 5), (4, 90)] {
            rules.hunts.peace_days = days;
            rules.hunts.peace_minutes = minutes;
            brain.set_behavior(Rc::new(rules.clone()));
            let bands = brain.shared.bands.borrow();
            for (name, end) in [("Ana", 186_400), ("Ben", 100_300)] {
                assert!(bands.peace.holds(name, end - 1));
                assert!(!bands.peace.holds(name, end));
            }
        }
        brain.leave_in_peace("Cal", false);
        assert!(brain.shared.bands.borrow().peace.holds("Cal", 105_399));
        assert!(!brain.shared.bands.borrow().peace.holds("Cal", 105_400));
    }
}
