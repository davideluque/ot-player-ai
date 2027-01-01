//! A private call between bots playing together. Like a band, it lasts only
//! while they are online. A line from chat can never give a bot a target.

use super::duel::{self, Odds, LET_GO_SECONDS};
use super::reflexes::{health_share, marked_foe, Urge};
use super::temperament::People;
use super::{company, pieces, skulls, tree, Brain, RealPlayers, World, HEALTH_TO_GO_ALONG};
use crate::api::stories::Topic;
use crate::world::Creature;
use ot_game::{Condition, CreatureKind, Deed, Position, Speech};
use std::time::{Duration, Instant};

const HELPERS: usize = 3;
const WALK_SECONDS: f64 = 60.0;

#[derive(Debug)]
pub(super) struct Call {
    owner: u32,
    from: String,
    foe: u32,
    name: String,
    /// Where the call came from. Never updated to follow somebody who left.
    at: Position,
    odds: Odds,
    until: Instant,
    friends: Vec<Friend>,
    accepted: usize,
    send_at: f64,
}

#[derive(Debug)]
struct Friend {
    owner: u32,
    name: String,
    reply: Reply,
}

#[derive(Clone, Copy, Debug)]
enum Reply {
    Waiting,
    Asked,
    Thinking { at: f64, until: f64 },
    Coming { since: f64, seen: bool, level: u16 },
    Done,
}

impl super::band::Bands {
    pub(super) fn coming_to_help(&self, owner: u32) -> bool {
        self.calls.iter().any(|call| call.coming(owner))
    }

    pub(super) fn helps_against(&self, owner: u32, name: &str) -> bool {
        self.calls.iter().any(|call| call.name.eq_ignore_ascii_case(name) && call.coming(owner))
    }

    /// Those who hunt this player and those who help against them, together.
    pub(super) fn sent_against(&self, name: &str) -> usize {
        let calls = self.calls.iter().filter(|call| call.name.eq_ignore_ascii_case(name));
        calls.map(|call| call.accepted).sum::<usize>() + self.skull_hunts.on(name)
    }

    #[cfg(test)]
    pub(super) fn sends_helpers(&mut self, name: &str, accepted: usize) {
        self.calls.push(Call {
            owner: 99,
            from: "Dan".into(),
            foe: 0,
            name: name.into(),
            at: Position::new(100, 100, 7),
            odds: Odds {
                my_level: 50.0,
                my_health: 1.0,
                their_level: 50.0,
                their_health: 1.0,
                others: 0,
                friends: 0,
                armed: true,
                heals: true,
                supplies: Default::default(),
                blow: 0.05,
                to_safety: None,
                shut_out: false,
            },
            until: Instant::now() + Duration::from_secs(60),
            friends: Vec::new(),
            accepted,
            send_at: 0.0,
        });
    }
}

pub(super) fn place(knowledge: &crate::knowledge::Knowledge, at: Position) -> (String, Option<Position>) {
    let ground = knowledge.grounds.iter().find(|g| tree::is_on(g, at));
    if let Some((g, name)) = ground.and_then(|g| Some((g, g.main_prey()?))) {
        return (format!(" at the {} camp", name.to_lowercase()), Some(g.center));
    }
    let Some(town) = knowledge.area(at) else { return (String::new(), None) };
    let temple = knowledge.places.iter().find(|p| p.kind == crate::knowledge::PlaceKind::Temple && p.name == town);
    (format!(" near {town}"), temple.map(|p| p.center))
}

impl Call {
    fn coming(&self, owner: u32) -> bool {
        self.friends.iter().any(|f| f.owner == owner && matches!(f.reply, Reply::Coming { .. }))
    }

    pub(super) fn stays(&mut self, owner: u32) -> bool {
        self.friends.retain(|f| f.owner != owner);
        self.owner != owner
    }

    fn invite(&mut self, brain: &mut Brain, now: f64, out: &mut Vec<Deed>) {
        if now < self.send_at || !brain.voice.can_say_now(now) {
            return;
        }
        let Some(friend) = self.friends.iter_mut().find(|f| matches!(f.reply, Reply::Waiting)) else { return };
        let (place, _) = place(&brain.shared.knowledge, self.at);
        let lines = &brain.behavior.temperaments.lines.help;
        let Some(line) = brain.rng.pick(lines) else { return };
        let text = line.replace("{name}", &self.name).replace("{place}", &place);
        let message = Speech::Private { to: friend.name.clone(), text };
        if brain.voice.say_typed(message, now) {
            brain.voice.tick(now, out);
            friend.reply = Reply::Asked;
        } else {
            brain.notes.push(format!("could not call {} for help", friend.name).into());
            friend.reply = Reply::Done;
        }
    }

    fn answer(
        &mut self,
        brain: &mut Brain,
        world: &World,
        people: &mut People,
        busy: bool,
        full: bool,
        now: f64,
    ) -> Option<Urge> {
        let here = world.pos?;
        let owner = brain.shared.owner;
        let i = self.friends.iter().position(|f| f.owner == owner)?;
        let reply = self.friends[i].reply;
        let (since, seen) = match reply {
            Reply::Waiting | Reply::Done => return None,
            Reply::Asked => {
                let at = now + brain.rng.range(1.5, 5.0);
                self.friends[i].reply = Reply::Thinking { at, until: now + 20.0 };
                return None;
            }
            Reply::Thinking { at, .. } if now < at => return None,
            Reply::Thinking { .. } => (now, false),
            Reply::Coming { since, seen, .. } => (since, seen),
        };
        let coming = matches!(reply, Reply::Coming { .. });
        let knowledge = &brain.shared.knowledge;
        let around = pieces::Surroundings { world, knowledge, claims: &brain.shared.claims, owner };
        let foe = world.creatures.get(&self.foe).filter(|c| c.visible && c.pos.z == here.z);
        let walking = &world.rules.walking;
        let speed = world.me().map_or(walking.usual_speed, |me| me.speed).max(1);
        let steps = f64::from(here.distance(self.at));
        let far = steps * walking.step_seconds(walking.usual_ground, speed, false) > WALK_SECONDS;
        // The attacker's own skull keeps no friend away, nor does the place left
        // because of it. Another killer does, and so does a request to leave.
        let name = self.name.to_lowercase();
        let left = brain.left_because_of(&name, now);
        let forbidden = brain.behavior.temperaments.real_players == RealPlayers::Off && !brain.may_fight(&self.name);
        let safe = knowledge.is_safe(here) || world.conditions.has(Condition::InProtectionZone);
        let mut why = if Instant::now() >= self.until {
            Some("the attack ended")
        } else if !coming && full {
            Some("three already went")
        } else if forbidden
            || brain.mood.victim(&self.name)
            || people.picked_on(&self.name, now)
            || people.tie(&self.name).good()
            || brain.skull_hunt.fought(&name)
        {
            Some("will not strike this player")
        } else if brain.shared.on_island(world) {
            Some("on the beginners' island")
        } else if matches!(reply, Reply::Thinking { until, .. } if now >= until) {
            Some("took too long to answer")
        } else if busy || brain.fleeing || brain.at_a_counter || world.shop.is_some() || brain.making_room.is_some() {
            if !coming {
                return None; // It may still be free in time.
            }
            Some("busy or in trouble")
        } else if seen && safe {
            Some("back in safety")
        } else if health_share(world) < HEALTH_TO_GO_ALONG {
            Some("hurt")
        } else if brain.company.gives_way(now, brain.behavior.company.stay_away_minutes)
            || tree::keeps_away_but_for(left, &around, self.at)
            || foe.is_some_and(|c| tree::keeps_away_but_for(left, &around, c.pos))
        {
            Some("asked to leave")
        } else if brain.skulls.iter().any(|(who, d)| *who != name && matches!(d, skulls::Decision::Left { .. })) {
            Some("keeping away from a killer")
        } else if here.z != self.at.z || far || (!seen && now - since > WALK_SECONDS) || brain.mover.no_way_to(self.at)
        {
            Some("too far away")
        } else if world.dead_creature(self.foe).is_some_and(|c| c.name == self.name) {
            Some("they are dead")
        } else if foe.is_some_and(|c| {
            c.kind != CreatureKind::Player
                || c.name != self.name
                || c.id == world.player_id
                || knowledge.is_safe(c.pos)
                || c.pos.distance(self.at) > 9
                || !marked_foe(c)
        }) {
            Some("no live marked attacker here")
        } else if foe.is_none() && (seen || steps <= 1.0) {
            Some("lost sight of the attacker")
        } else {
            None
        };
        let level = world.stats.level;
        if why.is_none() && !coming {
            // Count only those actually coming, including this bot if it says yes.
            let others = self.friends.iter().filter_map(|f| match f.reply {
                Reply::Coming { level, .. } => Some(f64::from(level)),
                _ => None,
            });
            let ratio = self.odds.with_help(f64::from(level) + others.sum::<f64>());
            let tie = people.helps(&self.from, 0.6);
            let brave = brain.personality.brave;
            let chance = tie * (0.5 + brave) * ratio.min(1.2);
            if ratio < super::duel::HOPELESS || !brain.rng.chance(chance) {
                why = Some("would not risk it");
            } else {
                self.accepted += 1;
                let lines = &brain.behavior.temperaments.lines.coming;
                company::say(lines, &self.from, true, &mut brain.voice, &mut brain.rng, now);
                let action = format!("comes to help {} against {}", self.from, self.name);
                let log = format!("{action}: odds {ratio:.1} to one, courage {brave:.1}, tie {tie:.1}");
                brain.notes.push(Topic::Help.story(action).in_log(log));
            }
        }
        if let Some(why) = why {
            let action = if coming { "stops helping" } else { "does not come to help" };
            brain.notes.push(format!("{action} {} against {}: {why}", self.from, self.name).into());
            self.friends[i].reply = Reply::Done;
            return None;
        }
        self.friends[i].reply = Reply::Coming { since, seen: foe.is_some() && !safe, level };
        if foe.is_some() && !safe {
            people.helps_against(&self.name, now);
            Some(Urge::Fight { id: self.foe })
        } else {
            Some(Urge::Help { at: self.at })
        }
    }
}

impl Brain {
    pub(super) fn request_for_help<'a>(
        &self,
        world: &'a World,
        eye: &duel::Eye,
        here: Position,
        may_fight: impl Fn(&str) -> bool,
        people: &People,
        now: f64,
    ) -> Option<(&'a Creature, Odds, f64, bool)> {
        let around = pieces::Surroundings {
            world,
            knowledge: &self.shared.knowledge,
            claims: &self.shared.claims,
            owner: self.shared.owner,
        };
        self.duels.needs_help().and_then(|(id, runs)| {
            let (_, last) = eye.attackers.iter().find(|(who, _)| *who == id)?;
            let foe = world.creatures.get(&id)?;
            let odds = duel::odds(eye, foe, people);
            let (first, second) = self.reflexes.repeated_blows(id)?;
            let unexcused = |at| !people.picked_on(&foe.name, at) && !people.helped_against(&foe.name, at);
            let calls = now - last <= LET_GO_SECONDS
                && may_fight(&foe.name)
                && !self.mood.victim(&foe.name)
                && unexcused(first)
                && unexcused(second)
                && unexcused(*last)
                && !self.shared.on_island(world)
                && !tree::keeps_away_but_for(self.left_because_of(&foe.name, now), &around, here);
            calls.then_some((foe, odds, *last, runs))
        })
    }

    /// The caller alone can keep the call alive. Session clocks differ, so
    /// translate the time left since its last blow to the bands' shared clock.
    pub(super) fn friends(
        &mut self,
        world: &World,
        people: &mut People,
        request: Option<(&Creature, Odds, f64, bool)>,
        busy: bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<Urge> {
        let here = world.pos?;
        let owner = self.shared.owner;
        let shared = self.shared.bands.clone();
        let mut bands = shared.borrow_mut();
        bands.calls.retain(|call| {
            if call.owner != owner || request.is_some_and(|(foe, ..)| foe.id == call.foe) {
                return true;
            }
            self.notes.push(format!("ends the call for help against {}", call.name).into());
            for friend in &call.friends {
                if matches!(friend.reply, Reply::Waiting | Reply::Asked | Reply::Thinking { .. }) {
                    self.notes.push(format!("{} did not come: the fight ended first", friend.name).into());
                }
            }
            false
        });
        if let Some((foe, odds, last, runs)) = request {
            let until = Instant::now() + Duration::from_secs_f64((LET_GO_SECONDS - (now - last)).max(0.0));
            if let Some(call) = bands.calls.iter_mut().find(|c| c.owner == owner) {
                call.until = until;
                call.odds = odds;
                call.invite(self, now, out);
            } else if runs || !odds.clear_edge() {
                let mut ids = bands.called(owner, |name| {
                    name != foe.name
                        && (people.tie(name).good()
                            || bands.hunts_beside(owner, name)
                            || self.company.with().is_some_and(|with| with.eq_ignore_ascii_case(name)))
                });
                ids.sort_by_key(|id| bands.mate(*id).map(|mate| (mate.at.distance(here), *id)));
                let friends: Vec<_> = ids
                    .into_iter()
                    .filter_map(|owner| {
                        Some(Friend { owner, name: bands.mate(owner)?.name.clone(), reply: Reply::Waiting })
                    })
                    .collect();
                let send_at = if friends.is_empty() {
                    self.notes.push(format!("has nobody to call for help against {}", foe.name).into());
                    now
                } else {
                    self.notes.push(format!("calls {} friends for help against {}", friends.len(), foe.name).into());
                    now + self.rng.range(1.0, 2.0)
                };
                bands.calls.push(Call {
                    owner,
                    from: self.shared.name.clone(),
                    foe: foe.id,
                    name: foe.name.clone(),
                    at: here,
                    odds,
                    until,
                    friends,
                    accepted: 0,
                    send_at,
                });
            }
        }
        let mut help = None;
        // Two friends hit by the same player still get at most three helpers.
        for i in 0..bands.calls.len() {
            let call = &bands.calls[i];
            if !call.friends.iter().any(|f| f.owner == owner) {
                continue;
            }
            let same = bands.calls.iter().filter(|other| other.foe == call.foe);
            let full = same.map(|other| other.accepted).sum::<usize>() >= HELPERS;
            // Hunters may soon be gone. Until then a friend waits with its answer.
            let comes = call.coming(owner);
            let hunted = !comes && bands.sent_against(&call.name) >= HELPERS;
            let busy = busy
                || hunted
                || bands.against(owner).is_some()
                || bands.skull_hunts.exclusive(&call.name)
                || help.is_some()
                || bands.hunts_beside(owner, &call.name)
                || self.company.with().is_some_and(|with| with.eq_ignore_ascii_case(&call.name));
            if let Some(urge) = bands.calls[i].answer(self, world, people, busy, full, now) {
                help = Some(urge);
            }
        }
        help
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::tests::{brain_with, has, RAT};
    use crate::brain::{band::Bands, Shared};
    use crate::world::tests::{creature, stand_at, world, CLUB};
    use crate::world::Event;
    use ot_game::report::Notice;
    use ot_game::{Item, Report, Skull, Slot};
    use std::cell::RefCell;
    use std::rc::Rc;

    const ANA: u32 = 0x1000_0010;
    const BEN: u32 = ANA + 1;
    const PLANS: &str = r#"
[plan.main]
steps = [{ wait = [100, 120] }]
[reflex.fight_back]
calm_after_seconds = 8
[players.attacks]
on_real_players = "defend"
[players.says]
warn = ["stop"]
help = ["help{place}, {name} is after me"]
coming = ["omw"]
why = ["why"]
"#;

    struct Player {
        brain: Brain,
        world: World,
        sent: Vec<(f64, Deed)>,
    }

    impl Player {
        fn new(owner: u32, bands: &Rc<RefCell<Bands>>) -> Self {
            let shared = Shared { owner, name: format!("Bot {owner}"), bands: bands.clone(), ..Default::default() };
            let mut brain = brain_with(PLANS, shared);
            brain.reflexes.pace = Default::default();
            brain.personality.brave = 1.0;
            brain.personality.patient = 0.0;
            brain.temper.fights_back = 1.0;
            let mut world = world();
            has(&mut world, 200, 100);
            world.inventory[Slot::LeftHand] = Some(Item::new(CLUB));
            let mut p = Self { brain, world, sent: Vec::new() };
            p.stands(100);
            p.tick(0.0);
            p
        }

        fn stands(&mut self, x: u16) {
            stand_at(&mut self.world, Position::new(x, 101, 7));
            for (id, name, y) in [(ANA, "Ana", 101), (BEN, "Ben", 102)] {
                let thing = creature(id, name, true, 0);
                let pos = Position::new(x + 1, y, 7);
                self.world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, 0.0, &mut Vec::new());
                let c = self.world.creatures.get_mut(&id).unwrap();
                c.health_percent = 25;
                c.skull = Skull::Yellow;
            }
        }

        fn likes(&mut self, name: &str) {
            let mut people = self.brain.shared.people.borrow_mut();
            for t in 0..5 {
                people.helped(name, f64::from(t) * 2000.0);
            }
            assert!(people.tie(name).good());
        }

        fn hit(&mut self, who: &str, now: f64) {
            let text = format!("You lose 12 hitpoints due to an attack by {who}.");
            self.brain.on_events(&self.world, &[Event::Message { class: Notice::Event, text }], now);
        }

        fn tick(&mut self, now: f64) {
            let mut out = Vec::new();
            self.brain.tick(&self.world, now, &mut out);
            self.sent.extend(out.into_iter().map(|d| (now, d)));
        }

        fn when(&self, deed: Deed) -> Option<f64> {
            self.sent.iter().find(|(_, d)| *d == deed).map(|(at, _)| *at)
        }

        fn messages(&self) -> impl Iterator<Item = (f64, &str, &str)> {
            self.sent.iter().filter_map(|(at, d)| match d {
                Deed::Say(Speech::Private { to, text }) => Some((*at, to.as_str(), text.as_str())),
                _ => None,
            })
        }
    }

    fn group(n: u32) -> (Player, Vec<Player>) {
        let bands = Rc::new(RefCell::new(Bands::default()));
        let mut caller = Player::new(0, &bands);
        let friends = (1..=n)
            .map(|id| {
                let mut p = Player::new(id, &bands);
                caller.likes(&p.brain.shared.name);
                p.likes("Bot 0");
                p
            })
            .collect();
        (caller, friends)
    }

    fn fight(caller: &mut Player, friends: &mut [Player], seconds: u32) {
        for tick in 1..=seconds * 4 {
            let now = f64::from(tick) / 4.0;
            if tick % 4 == 1 {
                caller.hit("Ana", now);
            }
            caller.tick(now);
            for friend in &mut *friends {
                friend.tick(now);
            }
        }
    }

    #[test]
    fn hunters_and_helpers_are_three_together_and_a_hunter_does_not_come_back_as_a_helper() {
        for hunters in 0..=3 {
            let (mut caller, mut friends) = group(5);
            {
                let mut bands = caller.brain.shared.bands.borrow_mut();
                for n in 0..hunters {
                    assert!(bands.skull_hunts.take("Ana", 90 + n, n > 0));
                }
            }
            fight(&mut caller, &mut friends, 25);
            let came = friends.iter().filter(|p| p.when(Deed::Attack(ANA)).is_some()).count();
            assert_eq!(came, 3 - hunters as usize);
        }
        let (mut caller, mut friends) = group(5);
        for n in 0..3 {
            assert!(caller.brain.shared.bands.borrow_mut().skull_hunts.take("Ana", 90 + n, n > 0));
        }
        for tick in 1..=140 {
            let now = f64::from(tick) / 4.0;
            if tick == 64 {
                assert!(friends.iter().all(|p| p.when(Deed::Attack(ANA)).is_none()));
                let mut bands = caller.brain.shared.bands.borrow_mut();
                let replies = || bands.calls[0].friends.iter().map(|f| f.reply);
                assert!(replies().any(|r| matches!(r, Reply::Thinking { at, .. } if at < now)));
                assert!(!replies().any(|r| matches!(r, Reply::Done)));
                bands.skull_hunts = Default::default();
            }
            if tick % 4 == 1 {
                caller.hit("Ana", now);
            }
            caller.tick(now);
            friends.iter_mut().for_each(|friend| friend.tick(now));
        }
        assert_eq!(friends.iter().filter(|p| p.when(Deed::Attack(ANA)).is_some()).count(), 3);
        let (mut caller, mut friends) = group(1);
        friends[0].brain.skull_hunt.has_fought("Ana");
        fight(&mut caller, &mut friends, 25);
        assert_eq!(friends[0].when(Deed::Attack(ANA)), None);
    }

    #[test]
    fn only_friends_are_asked_and_three_answer_after_a_pause() {
        let (mut caller, mut friends) = group(5);
        let stranger = Player::new(6, &caller.brain.shared.bands);
        fight(&mut caller, &mut friends, 25);
        let calls: Vec<_> = caller.messages().collect();
        assert_eq!(calls.len(), 5);
        assert!(calls.iter().all(|(_, to, _)| *to != stranger.brain.shared.name));
        let mut arrived = Vec::new();
        for p in &friends {
            assert_eq!(p.when(Deed::Attack(BEN)), None);
            if let Some(at) = p.when(Deed::Attack(ANA)) {
                let (asked, _, _) = calls.iter().find(|(_, to, _)| *to == p.brain.shared.name).unwrap();
                assert!(at >= asked + 1.5);
                assert!(p.messages().any(|(_, to, text)| to == "Bot 0" && text == "omw"));
                arrived.push(at);
            }
        }
        assert_eq!(arrived.len(), 3);
        assert_ne!(arrived[0], arrived[2]);
        assert!(friends[4].brain.news().iter().any(|s| s.contains("three already went")));
    }

    #[test]
    fn hitting_two_bots_does_not_double_the_number_of_helpers() {
        let (mut caller, mut friends) = group(4);
        let mut other = Player::new(8, &caller.brain.shared.bands);
        other.likes("Bot 4");
        friends[3].likes("Bot 8");
        for tick in 1..=80 {
            let at = f64::from(tick) / 4.0;
            for p in [&mut caller, &mut other] {
                p.hit("Ana", at);
                p.tick(at);
            }
            for p in &mut friends {
                p.tick(at);
            }
        }
        let came = |p: &&Player| p.when(Deed::Attack(ANA)).is_some();
        assert_eq!(friends.iter().filter(came).count(), 3);
        assert!(friends[3].when(Deed::Attack(ANA)).is_some());
    }

    #[test]
    fn one_stray_blow_or_a_fight_the_bot_picked_never_calls_anybody() {
        for began in [false, true] {
            let (mut caller, mut friends) = group(1);
            if began {
                Rc::make_mut(&mut caller.brain.behavior).temperaments.real_players = RealPlayers::Full;
                caller.brain.shared.people.borrow_mut().picks_on("Ana", 0.0);
                fight(&mut caller, &mut friends, 12);
            } else {
                caller.hit("Ana", 0.1);
                for i in 1..=12 {
                    caller.tick(f64::from(i));
                    friends[0].tick(f64::from(i));
                }
            }
            assert!(caller.messages().next().is_none());
            assert!(friends[0].when(Deed::Attack(ANA)).is_none());
        }
    }

    #[test]
    fn a_stray_blow_counts_as_another_only_if_the_attacker_got_away() {
        for escaped in [false, true] {
            let (mut caller, _) = group(0);
            fight(&mut caller, &mut [], 12);
            assert!(caller.brain.reflexes.went_on(ANA));
            caller.world.creatures.get_mut(&ANA).unwrap().visible = !escaped;
            caller.tick(19.0);
            caller.world.creatures.get_mut(&ANA).unwrap().visible = true;
            caller.hit("Ana", 20.0);
            assert_eq!(caller.brain.reflexes.went_on(ANA), escaped);
        }
    }

    #[test]
    fn permission_is_checked_at_both_ends_and_again_during_the_fight() {
        for who in ["caller", "friend", "reload", "full"] {
            let (mut caller, mut friends) = group(1);
            let mode = |p: &mut Player, setting| {
                Rc::make_mut(&mut p.brain.behavior).temperaments.real_players = setting;
            };
            match who {
                "caller" => {
                    mode(&mut caller, RealPlayers::Off);
                    caller.world.stats.health = 2;
                    caller.world.creatures.get_mut(&ANA).unwrap().health_percent = 100;
                }
                "friend" => mode(&mut friends[0], RealPlayers::Off),
                "full" => mode(&mut friends[0], RealPlayers::Full),
                _ => {}
            }
            fight(&mut caller, &mut friends, 12);
            assert_eq!(caller.messages().next().is_some(), who != "caller");
            let friend = &mut friends[0];
            assert_eq!(friend.when(Deed::Attack(ANA)).is_some(), matches!(who, "reload" | "full"));
            if who == "reload" {
                mode(friend, RealPlayers::Off);
                friend.tick(12.25);
                assert_eq!(friend.brain.reflexes.target(), None);
                assert!(friend.when(Deed::Attack(0)).is_some());
            }
        }
    }

    #[test]
    fn neither_to_nor_from_the_beginners_island() {
        for to in [false, true] {
            let (mut caller, mut friends) = group(1);
            let island = if to { &mut caller } else { &mut friends[0] };
            island.brain.shared.knowledge = Rc::new(crate::knowledge::tests::with_beginners());
            island.stands(186);
            assert!(island.brain.shared.on_island(&island.world));
            fight(&mut caller, &mut friends, 12);
            assert_eq!(caller.messages().next().is_none(), to);
            assert!(friends[0].messages().next().is_none());
            if !to {
                assert!(friends[0].brain.news().iter().any(|s| s.contains("beginners' island")));
            }
        }
    }

    #[test]
    fn a_friend_walks_to_the_call_and_attacks_only_after_seeing_the_attacker() {
        let (mut caller, mut friends) = group(1);
        let rows = ["................", "............::T:", "................"];
        let town = Rc::new(crate::knowledge::tests::knowledge(&rows));
        caller.brain.shared.knowledge = town.clone();
        let p = &mut friends[0];
        p.brain.mover = crate::mover::Mover::new(town.clone());
        p.brain.shared.knowledge = town;
        stand_at(&mut p.world, Position::new(110, 101, 7));
        assert!(!p.world.creatures[&ANA].visible);
        for n in 1..=48 {
            let at = f64::from(n) / 4.0;
            caller.hit("Ana", at);
            caller.tick(at);
            p.tick(at);
            if p.brain.mover.goal() == caller.world.pos {
                assert!(p.sent.iter().any(|(_, d)| matches!(d, Deed::Walk(_))));
                assert!(p.when(Deed::Attack(ANA)).is_none());
                assert!(caller.messages().any(|(_, _, text)| text.contains("Testville")));
                p.stands(100);
                p.tick(at + 0.25);
                assert_eq!(p.brain.reflexes.target(), Some(ANA));
                return;
            }
        }
        panic!("no walk to the call");
    }

    fn level_lead(caller: &mut Player) {
        caller.world.stats.level = 60;
        let me = caller.world.player_id;
        caller.world.creatures.get_mut(&me).unwrap().speed = 338;
        let ana = caller.world.creatures.get_mut(&ANA).unwrap();
        ana.speed = 298;
        ana.health_percent = 100;
    }

    #[test]
    fn gaining_a_clear_edge_does_not_end_an_open_call() {
        let (mut caller, mut friends) = group(1);
        level_lead(&mut caller);
        caller.world.stats.health = 120;
        fight(&mut caller, &mut friends, 15);
        let bands = caller.brain.shared.bands.clone();
        assert!(bands.borrow().calls.first().is_some_and(|call| !call.odds.clear_edge()));
        caller.world.stats.health = 200;
        caller.hit("Ana", 15.25);
        caller.tick(15.25);
        assert!(bands.borrow().calls.first().is_some_and(|call| call.odds.clear_edge()));
        caller.tick(22.0);
        assert!(bands.borrow().calls.is_empty());
    }

    #[test]
    fn a_second_blow_while_typing_leaves_time_for_the_warning_and_no_more() {
        let (mut caller, _) = group(0);
        level_lead(&mut caller);
        caller.brain.personality.brave = 1.0; // sure to fight
        caller.hit("Ana", 0.1);
        caller.tick(0.1);
        caller.tick(1.0);
        let due = caller.brain.voice.done_at().unwrap();
        caller.hit("Ana", 1.1);
        caller.tick(1.1);
        assert_eq!(caller.when(Deed::Attack(ANA)), None);
        caller.tick(due);
        let actions: Vec<_> =
            caller.sent.into_iter().filter(|(_, d)| matches!(d, Deed::Say(_) | Deed::Attack(_))).collect();
        assert_eq!(actions, [(due, Deed::Say(Speech::Say("stop".into()))), (due, Deed::Attack(ANA))]);
    }

    #[test]
    fn the_first_blow_that_counts_is_enough_for_defence_but_not_for_help() {
        let (mut caller, _friends) = group(1);
        let ana = caller.world.creatures.get_mut(&ANA).unwrap();
        ana.speed = caller.world.rules.walking.speed_at(200);
        ana.health_percent = 100;
        caller.brain.shared.people.borrow_mut().excuse_replies("Ana", 12.0, 60.0);
        caller.hit("Ana", 71.0);
        caller.tick(71.0);
        caller.hit("Ana", 72.0);
        caller.tick(72.0);
        assert!(caller.brain.reflexes.went_on(ANA));
        assert_eq!(caller.brain.duels.needs_help(), Some((ANA, true)));
        assert!(caller.brain.shared.bands.borrow().calls.is_empty());
        caller.hit("Ana", 73.0);
        caller.tick(73.0);
        assert_eq!(caller.brain.shared.bands.borrow().calls.len(), 1);
    }

    #[test]
    fn return_blows_never_bring_friends_not_even_once_the_hunt_is_forgiven() {
        for (forgiven_at, comes) in [(10.6, false), (4.0, true)] {
            let (mut caller, mut friends) = group(1);
            caller.brain.shared.people.borrow_mut().excuse_replies("Ana", 0.0, forgiven_at);
            // The last blow lands at 8.25.
            fight(&mut caller, &mut friends, 9);
            for tick in 37..=60 {
                let now = f64::from(tick) / 4.0;
                caller.tick(now);
                friends[0].tick(now);
            }
            assert_eq!(caller.messages().next().is_some(), comes, "{forgiven_at}");
        }
    }

    #[test]
    fn two_quick_blows_still_bring_a_word_before_the_first_blow_back() {
        let (mut caller, _) = group(0);
        level_lead(&mut caller);
        caller.brain.personality.brave = 1.0; // sure to fight
        for i in 1..=40 {
            let now = f64::from(i) / 4.0;
            caller.hit("Ana", now);
            caller.tick(now);
        }
        let said = caller.when(Deed::Say(Speech::Say("stop".into()))).unwrap();
        assert!(caller.when(Deed::Attack(ANA)).unwrap() >= said);
    }

    #[test]
    fn a_clear_edge_means_a_warning_then_immediate_defence_without_calling_anyone() {
        let (mut caller, mut friends) = group(1);
        level_lead(&mut caller);
        caller.brain.personality.brave = 1.0; // sure to fight
        caller.hit("Ana", 0.1);
        for i in 1..=15 {
            caller.tick(f64::from(i) / 4.0);
        }
        assert!(caller.when(Deed::Say(Speech::Say("stop".into()))).is_some());
        assert_eq!(caller.when(Deed::Attack(ANA)), None);
        for i in 16..=40 {
            let now = f64::from(i) / 4.0;
            caller.hit("Ana", now);
            caller.tick(now);
            friends[0].tick(now);
        }
        assert_eq!(caller.when(Deed::Attack(ANA)), Some(4.0));
        assert!(caller.brain.shared.bands.borrow().calls.is_empty());
        assert!(caller.messages().next().is_none());
    }

    #[test]
    fn the_call_lasts_by_the_callers_clock_even_when_the_friend_logged_in_much_earlier() {
        let (mut caller, mut friends) = group(1);
        let friend = &mut friends[0];
        for i in 1..=48 {
            let now = f64::from(i) / 4.0;
            caller.hit("Ana", now);
            caller.tick(now);
            friend.tick(3600.0 + now);
        }
        assert_eq!(friend.brain.reflexes.target(), Some(ANA));
        caller.tick(19.0);
        friend.tick(3619.0);
        assert_eq!(friend.when(Deed::Attack(0)), Some(3619.0));
    }

    #[test]
    fn the_mark_does_not_call_off_a_friend_who_has_joined_the_fight() {
        let (mut caller, mut friends) = group(1);
        Rc::make_mut(&mut friends[0].brain.behavior).hunts.skulls = true;
        fight(&mut caller, &mut friends, 12);
        let friend = &mut friends[0];
        assert_eq!(friend.brain.reflexes.target(), Some(ANA));
        friend.world.conditions = friend.world.conditions.with(Condition::ProtectionZoneBlock);
        caller.hit("Ana", 12.25);
        caller.tick(12.25);
        friend.tick(12.25);
        assert_eq!(friend.brain.reflexes.helping, Some(ANA));
        assert_eq!(friend.brain.reflexes.target(), Some(ANA));
        assert!(!friend.brain.prowl.lies_in_wait());
    }

    #[test]
    fn a_friend_finishes_the_rats_at_it_first_and_then_goes_on_helping() {
        let (mut caller, mut friends) = group(1);
        let p = &mut friends[0];
        let mut now = 0.0;
        for round in 1..=2 {
            let thing = creature(RAT, "Rat", true, 0);
            let pos = Position::new(99, 101, 7);
            p.world.apply(Report::TileAdd { pos, stack_pos: 1, thing }, now, &mut Vec::new());
            for with_rat in [true, false] {
                for _ in 0..48 {
                    now += 0.25;
                    caller.hit("Ana", now);
                    caller.tick(now);
                    if with_rat {
                        p.brain.on_events(&p.world, &[Event::AttackedBy { id: RAT }], now);
                    }
                    p.tick(now);
                }
                let target = if with_rat { RAT } else { ANA };
                assert_eq!(p.brain.reflexes.target(), Some(target), "round {round}");
                if with_rat {
                    p.world.creatures.remove(&RAT);
                    p.brain.on_events(&p.world, &[Event::CreatureGone { id: RAT }], now);
                }
            }
        }
        assert_eq!(p.messages().count(), 1, "it says once that it comes");
    }

    #[test]
    fn a_runner_calls_too_and_a_friend_counts_its_own_strength() {
        for level in [1, 80] {
            let (mut caller, mut friends) = group(1);
            caller.world.stats.health = 2;
            caller.world.creatures.get_mut(&ANA).unwrap().health_percent = 100;
            friends[0].world.stats.level = level;
            fight(&mut caller, &mut friends, 12);
            assert!(caller.messages().next().is_some());
            assert!(caller.when(Deed::Attack(ANA)).is_none());
            assert_eq!(friends[0].when(Deed::Attack(ANA)).is_some(), level == 80);
        }
    }

    #[test]
    fn a_call_does_not_override_distance_health_a_trade_another_killer_or_a_request_to_leave() {
        for reason in ["far", "hurt", "trade", "skull", "unmarked", "leave", "both"] {
            let (mut caller, mut friends) = group(1);
            let p = &mut friends[0];
            match reason {
                "far" => stand_at(&mut p.world, Position::new(500, 101, 7)),
                "hurt" => p.world.stats.health = 80,
                "trade" => p.world.shop = Some(Default::default()),
                "skull" => {
                    p.world.creatures.get_mut(&BEN).unwrap().skull = Skull::Red;
                    p.brain.personality.brave = 0.4;
                    Rc::make_mut(&mut p.brain.behavior).company.skull_seconds = (0.1, 0.2);
                }
                "unmarked" => p.world.creatures.get_mut(&ANA).unwrap().skull = Skull::None,
                "both" => {
                    p.world.creatures.get_mut(&ANA).unwrap().skull = Skull::White;
                    p.brain.personality.brave = 0.4;
                    p.brain.company.give_way(Position::new(500, 101, 7), 0.0);
                }
                _ => p.brain.shared.claims.borrow_mut().keep_away_from(
                    caller.world.pos.unwrap(),
                    p.brain.shared.owner,
                    Duration::from_secs(60),
                ),
            }
            fight(&mut caller, &mut friends, 35);
            let p = &mut friends[0];
            assert!(caller.messages().next().is_some());
            assert!(p.messages().next().is_none(), "{reason}");
            assert!(p.when(Deed::Attack(ANA)).is_none(), "{reason}");
            assert!(p.brain.news().iter().any(|line| line.contains("does not come")), "{reason}");
        }
    }

    #[test]
    fn a_friend_who_left_because_of_the_attackers_skull_comes_when_called() {
        for (brave, seconds) in [(0.4, (0.1, 0.2)), (0.4, (12.0, 12.5)), (1.0, (0.1, 0.2))] {
            let (mut caller, mut friends) = group(1);
            let p = &mut friends[0];
            p.world.creatures.get_mut(&ANA).unwrap().skull = Skull::White;
            p.brain.personality.brave = brave;
            p.likes("Bot 0");
            Rc::make_mut(&mut p.brain.behavior).company.skull_seconds = seconds;
            fight(&mut caller, &mut friends, 35);
            let p = &mut friends[0];
            assert!(p.when(Deed::Attack(ANA)).is_some(), "{brave} {seconds:?}: {:?}", p.brain.news());
            assert_eq!(p.when(Deed::Attack(BEN)), None);
            assert_eq!(p.brain.reflexes.target(), Some(ANA), "and stays to the end");
        }
    }

    #[test]
    fn a_struck_bot_calls_even_where_it_was_leaving_because_of_that_skull_but_not_after_a_request() {
        for asked in [false, true] {
            let (mut caller, mut friends) = group(1);
            caller.world.creatures.get_mut(&ANA).unwrap().skull = Skull::White;
            caller.brain.personality.brave = 0.4;
            Rc::make_mut(&mut caller.brain.behavior).company.skull_seconds = (0.1, 0.2);
            for tick in 1..=8 {
                caller.tick(f64::from(tick) / 8.0);
            }
            let here = caller.world.pos.unwrap();
            assert_eq!(caller.brain.left_because_of("Ana", 1.0), Some(here));
            if asked {
                caller.brain.company.give_way(here, 1.0);
                caller.brain.leave_place(here, 1.0);
            }
            caller.brain.personality.brave = 1.0;
            for tick in 5..=100 {
                let now = f64::from(tick) / 4.0;
                if tick % 4 == 1 {
                    caller.hit("Ana", now);
                }
                caller.tick(now);
                friends[0].tick(now);
            }
            assert_eq!(caller.messages().next().is_some(), !asked);
        }
    }

    #[test]
    fn one_that_only_walks_away_calls_too_while_the_attacker_goes_on() {
        let (mut caller, mut friends) = group(1);
        caller.brain.temper.fights_back = 0.0;
        fight(&mut caller, &mut friends, 30);
        let news = caller.brain.news();
        assert!(news.iter().any(|line| line.contains("walks away from Ana: not worth a fight")), "{news:?}");
        assert_eq!(caller.when(Deed::Attack(ANA)), None);
        assert_eq!(caller.messages().count(), 1);
        assert!(friends[0].when(Deed::Attack(ANA)).is_some());
        assert_eq!(friends[0].when(Deed::Attack(BEN)), None);
    }

    #[test]
    fn nobody_leaves_a_friend_alone_with_the_skull_that_strikes_them() {
        let left = |p: &mut Player| p.brain.lasting().iter().any(|line| line.contains("with a white skull"));
        let cases = [
            ("Bot 0", 100, vec!["Ana"], true),
            ("Bot 0", 100, vec!["Ana", "Ben"], true),
            ("Bot 0", 60, vec!["Ana"], false),
            ("Ben", 100, vec!["Ana"], false),
        ];
        for (victim, percent, strikers, stays) in cases {
            let (_caller, mut friends) = group(1);
            let p = &mut friends[0];
            for id in [ANA, BEN].into_iter().take(strikers.len()) {
                p.world.creatures.get_mut(&id).unwrap().skull = Skull::White;
            }
            p.brain.personality.brave = 0.4;
            p.world.stats.health = p.world.stats.max_health * percent / 100;
            Rc::make_mut(&mut p.brain.behavior).company.skull_seconds = (1.0, 2.0);
            for tick in 1..=80 {
                let now = f64::from(tick) / 4.0;
                if tick % 12 == 1 {
                    let by = strikers[tick as usize / 12 % strikers.len()];
                    let text = format!("{victim} loses 12 hitpoints due to an attack by {by}.");
                    p.brain.on_events(&p.world, &[Event::Message { class: Notice::Event, text }], now);
                }
                p.tick(now);
            }
            assert_eq!(left(p), !stays, "{victim} {percent} {strikers:?}");
            assert!(!p.brain.skulls.is_empty(), "and keeps its hands off what is not its own");
            assert_eq!(p.when(Deed::Attack(ANA)), None, "nobody called");
            for tick in 80..=160 {
                p.tick(f64::from(tick) / 4.0);
            }
            assert_eq!(left(p), stays, "goes once it is over, and only once");
        }
    }

    #[test]
    fn losing_the_caller_ends_the_fight_for_every_helper() {
        for how in ["death", "logout", "drop"] {
            let (mut caller, mut friends) = group(3);
            fight(&mut caller, &mut friends, 25);
            match how {
                "death" => caller.brain.on_events(&caller.world, &[Event::Died], 25.1),
                "logout" => caller.brain.leave(&mut Vec::new()),
                _ => drop(caller),
            }
            for p in &mut friends {
                assert_eq!(p.brain.reflexes.target(), Some(ANA));
                p.tick(25.25);
                assert_eq!(p.when(Deed::Attack(0)), Some(25.25), "{how}");
                assert_eq!(p.brain.reflexes.target(), None);
            }
        }
    }

    #[test]
    fn a_helper_stops_in_safety_or_when_led_more_than_nine_tiles_from_the_call() {
        for safe in [false, true] {
            let (mut caller, mut friends) = group(1);
            fight(&mut caller, &mut friends, 12);
            let p = &mut friends[0];
            p.stands(108);
            p.tick(12.25);
            assert_eq!(p.brain.reflexes.target(), Some(ANA));
            if safe {
                p.world.conditions = p.world.conditions.with(Condition::InProtectionZone);
            } else {
                p.stands(109);
            }
            p.tick(12.5);
            assert_eq!(p.when(Deed::Attack(0)), Some(12.5));
            assert_eq!(p.brain.mover.goal(), None);
            p.world.conditions = Default::default();
            p.stands(100);
            p.tick(13.0);
            assert_eq!(p.brain.reflexes.target(), None);
        }
    }

    #[test]
    fn a_defender_and_a_helper_each_remember_the_fall_once_even_with_hunts_off() {
        let (mut caller, mut friends) = group(1);
        fight(&mut caller, &mut friends, 12);
        let bands = Rc::clone(&caller.brain.shared.bands);
        let friend = &mut friends[0];
        friend.brain.shared.people.borrow_mut().stole("Ana", 12.0);
        let now = crate::wardrobe::today();
        bands.borrow_mut().peace.begin("Ana", now - 10, 3600, false);
        friend.hit("Ana", 12.1);
        let mut announcements = 0;
        for p in [&mut caller, friend] {
            assert!(!p.brain.hunts_players());
            p.tick(12.25);
            assert_eq!(p.brain.reflexes.target(), Some(ANA));
            assert!(bands.borrow().peace.holds("Ana", now));
            assert!(p.brain.shared.people.borrow().standing("Ana").score < 0.0);
            p.world.creatures.remove(&ANA);
            let death = Event::CreatureHealth { id: ANA, old: 25, new: 0 };
            let events = [Event::TargetLost, death.clone(), Event::CreatureGone { id: ANA }];
            p.brain.on_events(&p.world, &events, 12.5);
            p.brain.on_events(&p.world, &[death], 12.6);
            let diary = p.brain.lasting();
            assert!(diary.iter().any(|line| line.contains("less of a grudge after Ana fell")));
            let news = p.brain.news();
            announcements += news.iter().filter(|line| *line == "leaves Ana in peace for 3 days").count();
            let people = p.brain.shared.people.borrow();
            assert_eq!(people.standing("Ana").score, 0.0);
            let kills = people.moments_with("Ana").filter(|m| m.what == crate::memory::What::Avenged);
            assert_eq!(kills.count(), 1);
        }
        assert_eq!(announcements, 1);
        assert!(bands.borrow().peace.holds("ANA", now + 2 * 86400));
    }

    #[test]
    fn seeing_a_bystander_die_or_losing_a_target_is_not_a_kill() {
        let (mut caller, mut friends) = group(1);
        fight(&mut caller, &mut friends, 12);
        let p = &mut friends[0];
        assert_eq!(p.brain.reflexes.target(), Some(ANA));
        let events = [Event::CreatureHealth { id: BEN, old: 25, new: 0 }, Event::CreatureGone { id: ANA }];
        p.brain.on_events(&p.world, &events, 12.1);
        p.tick(12.25);
        let bands = p.brain.shared.bands.borrow();
        for name in ["Ana", "Ben"] {
            assert!(!bands.peace.holds(name, crate::wardrobe::today()));
        }
    }

    #[test]
    fn a_helpers_killer_is_known_even_during_the_call() {
        let (mut caller, mut friends) = group(1);
        fight(&mut caller, &mut friends, 12);
        let p = &mut friends[0];
        assert_eq!(p.brain.reflexes.target(), Some(ANA));
        p.hit("Ana", 12.1);
        p.brain.on_events(&p.world, &[Event::Died], 12.2);
        let people = p.brain.shared.people.borrow();
        let last = people.facts.last();
        assert!(matches!(last, Some(crate::day::Fact::Died(Some((CreatureKind::Player, name)))) if name == "Ana"));
        assert_eq!(people.standing("Ana").hurt, 0);
    }

    #[test]
    fn after_the_call_a_helper_can_defend_itself_without_a_grudge_or_another_call() {
        let (mut caller, mut friends) = group(1);
        fight(&mut caller, &mut friends, 12);
        let p = &mut friends[0];
        assert_eq!(p.brain.reflexes.target(), Some(ANA));
        caller.brain.leave(&mut Vec::new());
        p.tick(12.25);
        assert_eq!(p.brain.reflexes.target(), None);
        p.sent.clear();
        // Ana returns with another creature id.
        p.world.creatures.get_mut(&ANA).unwrap().visible = false;
        p.world.creatures.get_mut(&BEN).unwrap().name = "Ana".into();
        for i in 1..=60 {
            let now = 13.0 + f64::from(i) / 4.0;
            p.hit("Ana", now);
            p.tick(now);
            assert!(p.brain.shared.bands.borrow().calls.is_empty());
        }
        assert!(p.when(Deed::Attack(BEN)).is_some());
        p.hit("Ana", 611.0);
        p.tick(612.5);
        assert_eq!(p.brain.shared.people.borrow().standing("Ana").hurt, 0);
        p.hit("Ana", 613.0);
        p.tick(613.0);
        assert_eq!(p.brain.shared.people.borrow().standing("Ana").hurt, 1);
    }

    #[test]
    fn a_helper_does_not_resume_after_losing_sight_even_if_the_caller_can_still_see() {
        let (mut caller, mut friends) = group(1);
        fight(&mut caller, &mut friends, 12);
        let p = &mut friends[0];
        assert_eq!(p.brain.reflexes.target(), Some(ANA));
        p.world.creatures.get_mut(&ANA).unwrap().visible = false;
        p.tick(12.25);
        assert_eq!(p.brain.reflexes.target(), None);
        p.world.creatures.get_mut(&ANA).unwrap().visible = true;
        p.tick(13.0);
        assert_eq!(p.brain.reflexes.target(), None);
    }

    #[test]
    fn no_return_after_the_attacker_stops_dies_disappears_or_reaches_safety() {
        for how in ["stops", "dies", "gone", "safe"] {
            let (mut caller, mut friends) = group(1);
            fight(&mut caller, &mut friends, 12);
            let friend = &mut friends[0];
            assert_eq!(friend.brain.reflexes.target(), Some(ANA));
            let ana = caller.world.creatures.get_mut(&ANA).unwrap();
            match how {
                "dies" => ana.health_percent = 0,
                "gone" => ana.visible = false,
                "safe" => {
                    let rows = [".....", ".:T:.", "....."];
                    caller.brain.shared.knowledge = Rc::new(crate::knowledge::tests::knowledge(&rows));
                    assert!(caller.brain.shared.knowledge.is_safe(ana.pos));
                }
                _ => {}
            }
            let end = if how == "stops" { 12.0 + LET_GO_SECONDS } else { 12.25 };
            caller.tick(end);
            friend.tick(end);
            assert_eq!(friend.when(Deed::Attack(0)), Some(end), "{how}");
            assert!(caller.brain.news().iter().any(|line| line.contains("ends the call")));
            caller.stands(100);
            caller.brain.shared.knowledge = Default::default();
            for p in [&mut caller, friend] {
                p.sent.clear();
                for i in 1..10 {
                    p.tick(end + f64::from(i) / 4.0);
                }
                assert_eq!(p.when(Deed::Attack(ANA)), None, "{how}");
            }
        }
    }

    #[test]
    fn answering_a_call_creates_no_grudge_and_a_different_attacker_gets_a_separate_decision() {
        let (mut caller, mut friends) = group(1);
        fight(&mut caller, &mut friends, 12);
        let friend = &mut friends[0];
        assert_eq!(friend.brain.reflexes.target(), Some(ANA));
        friend.hit("Ana", 12.1);
        friend.brain.on_events(&friend.world, &[Event::AttackedBy { id: ANA }], 12.1);
        friend.tick(12.1);
        assert_eq!(friend.brain.shared.people.borrow().standing("Ana").hurt, 0);
        friend.hit("Ben", 12.2);
        friend.tick(12.2);
        assert_eq!(friend.brain.reflexes.target(), None);
        friend.hit("Ben", 13.2);
        friend.tick(14.0);
        assert_eq!(friend.brain.reflexes.target(), Some(BEN));
        // It defends itself, but Ben may be helping Ana: nothing it would hold against them later.
        assert_eq!(friend.brain.shared.people.borrow().standing("Ben").hurt, 0);
    }
}
