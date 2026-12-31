//! What friends tell one another. Only the private line in the game delivers the news.
use super::*;
use crate::brain::friends;
use crate::voice::Voice;
use ot_game::Speech;

#[derive(Default, Debug)]
pub(in crate::brain) struct Sightings {
    wanted: HashMap<u32, Wanted>,
    sent: Vec<Letter>,
}

#[derive(Debug)]
struct Wanted {
    foes: Vec<String>,
    friends: Vec<String>,
}

#[derive(Debug)]
pub(super) struct Letter {
    from: u32,
    to: u32,
    name: String,
    text: String,
    at: f64,
    news: Option<News>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct News {
    pub place: Option<Position>,
    pub level: f64,
}

impl Sightings {
    /// They have left the game since. A letter still on its way is old news.
    pub(super) fn outdated(&mut self, reader: u32, name: &str) {
        for letter in self.sent.iter_mut().filter(|l| l.to == reader && l.name.eq_ignore_ascii_case(name)) {
            letter.news = None;
        }
    }

    pub(in crate::brain) fn gone(&mut self, owner: u32) {
        self.wanted.remove(&owner);
        // Keep the pauses across logins, but never deliver to another session.
        for letter in &mut self.sent {
            if letter.from == owner || letter.to == owner {
                letter.news = None;
            }
        }
    }
}

impl crate::brain::Shared {
    fn who_to_tell(&self, world: &World, foe: &Creature, writing: Option<&Letter>, clock: f64) -> Option<u32> {
        let bands = self.bands.borrow();
        let board = &bands.sightings;
        let (owner, me) = (self.owner, self.name.to_lowercase());
        let key = foe.name.to_lowercase();
        let recent = |l: &Letter| l.name.eq_ignore_ascii_case(&key) && (l.from == owner || clock - l.at < 600.0);
        if board.sent.iter().any(recent) || bands.peace.holds(&key, clock as u64) {
            return None;
        }
        let k = &self.knowledge;
        let friend = |(&id, w): (&u32, &Wanted)| {
            if id == owner || !w.foes.contains(&key) || !w.friends.contains(&me) || writing.is_some_and(|l| l.to != id)
            {
                return None;
            }
            let mate = bands.mate(id)?;
            let near = mate.at.z == foe.pos.z
                && (world.rules.sight.can_see(mate.at, foe.pos)
                    || k.grounds.iter().any(|g| tree::is_on(g, foe.pos) && tree::is_on(g, mate.at)));
            (!near
                && self.online.borrow().contains(&mate.name.to_lowercase())
                && self.people.borrow().tie(&mate.name).good()
                && !board.sent.iter().any(|l| l.from == owner && l.to == id))
            .then_some(id)
        };
        board.wanted.iter().filter_map(friend).min()
    }
}

impl Brain {
    fn old_enemies(&self, world: &World, people: &People) -> Option<Wanted> {
        if people.last_avenged.is_some_and(|at| crate::wardrobe::today().saturating_sub(at) < WEEK) {
            return None;
        }
        let rules = &self.behavior.hunts;
        let bots = self.shared.bots.borrow();
        let wants = |name: &str| {
            self.behavior.temperaments.may_hunt(name)
                && !bots.contains(&name.to_lowercase())
                && !people.hunted_with_or_friend(name)
                && people
                    .grudge(name)
                    .is_some_and(|(tie, age)| rules.grudge_chance(tie, age, self.personality.brave) > 0.0)
        };
        let list = world.watchlist().values().filter(|e| e.online && wants(&e.name));
        let foes: Vec<_> = list.map(|e| e.name.to_lowercase()).collect();
        if foes.is_empty() {
            return None;
        }
        let friends = self.shared.online.borrow().iter().filter(|n| people.tie(n).good()).cloned().collect();
        Some(Wanted { foes, friends })
    }

    pub(in crate::brain) fn tell_friends(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        if self.locator(world).is_none() {
            return;
        }
        let owner = self.shared.owner;
        let clock = (self.clock)();
        let writing = self.skull_hunt.tracking.writing.take();
        let shared = &self.shared.bands;
        shared.borrow_mut().sightings.wanted.remove(&owner);
        let Some(here) = world.pos else { return };
        if world.dead
            || !self.shared.online.borrow().contains(&self.shared.name.to_lowercase())
            || world.unread
            || world.trading
            || world.shop.is_some()
            || world.conditions.has(Condition::InAFight)
            || world.conditions.has(Condition::ProtectionZoneBlock)
            || world.conditions.has(Condition::InProtectionZone)
            || self.reflexes.is_hunted()
            || self.reflexes.target().is_some()
            || self.fleeing
            || !self.reflexes.players_attacking(world, now).is_empty()
            || !self.reflexes.monsters_attacking(&self.behavior.reflexes, world, now).is_empty()
            || self.skull_hunt.target().is_some()
            || self.locating()
        {
            return;
        }
        let people = self.shared.people.borrow();
        if let Some(wanted) = self.old_enemies(world, &people) {
            shared.borrow_mut().sightings.wanted.insert(owner, wanted);
        }
        if shared.borrow().sightings.wanted.is_empty()
            || !self.voice.can_say_now(now)
            || out.iter().any(|d| matches!(d, Deed::Say(_)))
        {
            return;
        }
        shared.borrow_mut().sightings.sent.retain(|l| clock - l.at < 3600.0);
        let rules = &self.behavior.hunts;
        let k = &self.shared.knowledge;
        let safe = |p| self.shared.island_at(p) || k.near_safety(p, rules.far_from_safety);
        // Nobody tells on a friend of its own.
        let bands = &self.shared.bands;
        let (with, me) = (self.company.with().map(str::to_lowercase), self.shared.owner);
        let beside_a_friend = |c: &Creature| {
            people.hunted_with_or_friend(&c.name)
                || company::in_a_party(c.party_shield)
                || with.as_ref() == Some(&c.name.to_lowercase())
                || bands.borrow().hunts_beside(me, &c.name)
        };
        for foe in world.visible_creatures().filter(|c| {
            c.kind == CreatureKind::Player && c.id != world.player_id && c.pos.z == here.z && c.health_percent > 0
        }) {
            let key = foe.name.to_lowercase();
            let Some(meeting) = self.skull_hunt.meetings.get_mut(&key) else { continue };
            if writing.as_ref().map_or(meeting.told, |l| l.name != foe.name)
                || people.in_a_feud(&key, now)
                || beside_a_friend(foe)
                || self.skull_hunt.tracking.fighting.get(&key).is_some_and(|until| now < *until)
            {
                continue;
            }
            let Some(to) = self.shared.who_to_tell(world, foe, writing.as_ref(), clock) else { continue };
            if safe(here) || safe(foe.pos) || !crate::brain::talk::channel::name_ok(&foe.name) {
                continue;
            }
            if let Some(letter) = writing {
                if now < letter.at {
                    self.skull_hunt.tracking.writing = Some(letter);
                } else if now - letter.at <= 5.0 {
                    let mut bands = shared.borrow_mut();
                    let Some(mate) = bands.mate(to) else { return };
                    let speech = Speech::Private { to: mate.name.clone(), text: letter.text.clone() };
                    if self.voice.say_typed(speech, now) {
                        self.voice.tick(now, out);
                        self.notes.push(format!("tells {} about {}", mate.name, letter.name).into());
                        bands.sightings.sent.push(Letter { at: clock, ..letter });
                    }
                }
                return;
            }
            meeting.told = true;
            if !self.rng.chance(0.5) {
                continue;
            }
            let (place, center) = friends::place(k, foe.pos);
            let lines = &self.behavior.temperaments.lines.seen;
            let line = if place.is_empty() { lines.first() } else { self.rng.pick(lines) };
            let Some(line) = line else { return };
            let text = line.replace("{name}", &foe.name).replace("{place}", &place);
            let news = News { place: center, level: duel::level_of(world, foe, 0.0) };
            let at = now + Voice::typing_seconds(&text, &mut self.rng);
            self.skull_hunt.tracking.writing =
                Some(Letter { from: owner, to, name: foe.name.clone(), at, text, news: Some(news) });
            return;
        }
    }

    pub(in crate::brain) fn heard_sighting(&mut self, world: &World, event: &Event, now: f64) -> bool {
        let Event::Heard { speaker, class: ot_game::Voice::Private, text, channel: None, .. } = event else {
            return false;
        };
        if self.locator(world).is_none() || !self.shared.online.borrow().contains(&speaker.to_lowercase()) {
            return false;
        }
        let mut bands = self.shared.bands.borrow_mut();
        let Some(i) = bands.sightings.sent.iter().position(|l| {
            l.to == self.shared.owner
                && l.text == *text
                && (self.clock)() - l.at < 60.0
                && bands.mate(l.from).is_some_and(|m| m.name.eq_ignore_ascii_case(speaker))
        }) else {
            return false;
        };
        let letter = &mut bands.sightings.sent[i];
        if let Some(news) = letter.news.take() {
            let people = self.shared.people.borrow();
            if people.tie(speaker).good() && people.grudge(&letter.name).is_some() && world.online(&letter.name) {
                let at = now + self.rng.range(20.0, 90.0);
                self.skull_hunt.tracking.heard(&letter.name, at, now + 90.0, news);
            }
        }
        true
    }
}
