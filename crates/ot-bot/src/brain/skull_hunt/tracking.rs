//! A login or a friend's word buys one chance. A search reserves a
//! single hunt slot. The meeting still has to pass the ordinary fight checks.
use super::sightings::{Letter, News};
use super::*;
use crate::brain::band::{Gathering, LookingBack};
use crate::knowledge::feared;
use crate::mover::MoveState;
use ot_game::{rules::Locate, Direction, Notice, Report, Speech};
use std::collections::BTreeSet;

#[derive(Default)]
pub(in crate::brain) struct Tracking {
    pending: Vec<(f64, f64, String, Option<News>)>,
    pub(super) writing: Option<Letter>,
    search: Option<Search>,
    visited: BTreeSet<Position>,
    earliest: f64,
}

#[derive(Default)]
struct Search {
    name: String,
    news: Option<News>,
    /// Retry a login only until this time. The search clock starts on departure.
    until: f64,
    since: f64,
    from: Option<Position>,
    resume: Option<Position>,
    gathering: Option<Gathering>,
    looking_back: LookingBack,
    alone: bool,
    needs_look: bool,
    seen: Option<f64>,
    far: bool,
    cast: Option<f64>,
    answer: Option<Bearing>,
    again: f64,
    tried: BTreeSet<Position>,
    closest: Option<u32>,
    stalled: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bearing(pub Option<Direction>, pub i8, pub u32, pub u32);

pub(crate) fn bearing(spell: &Locate, name: &str, text: &str) -> Option<Bearing> {
    let line = text.strip_suffix('.').unwrap_or(text).strip_prefix(name)?;
    spell.answers.iter().find_map(|&(prefix, floor, min, max)| {
        let rest = line.strip_prefix(prefix)?;
        let dir = if min == 0 {
            rest.is_empty().then_some(None)?
        } else {
            Some(Direction::ALL[spell.directions.iter().position(|&d| d == rest)?])
        };
        Some(Bearing(dir, floor, min, max))
    })
}

/// The spell gives an eighth of the compass. Compare the slope without rounding at the borders.
pub(super) fn compass(from: Position, to: Position) -> Option<Direction> {
    let dx = i32::from(to.x) - i32::from(from.x);
    let dy = i32::from(to.y) - i32::from(from.y);
    let rise = dy.abs() * 10_000;
    if rise < dx.abs() * 4142 {
        Direction::from_delta(dx.signum(), 0)
    } else if rise < dx.abs() * 24_142 {
        Direction::from_delta(dx.signum(), dy.signum())
    } else {
        Direction::from_delta(0, dy.signum())
    }
}

/// From this far off the bot sees whoever stands there.
const SEEN_FROM_A_STOP: u32 = 6;
const ROUTES_PER_ANSWER: usize = 3;

impl Tracking {
    pub(in crate::brain) fn after(&self, name: &str) -> bool {
        self.search.as_ref().is_some_and(|s| s.name.eq_ignore_ascii_case(name))
    }

    pub(super) fn heard(&mut self, name: &str, at: f64, until: f64, news: News) {
        if self.after(name) {
            return;
        }
        // Replace a pending login. It must not give a second roll after a refusal.
        self.pending.retain(|(_, _, n, _)| !n.eq_ignore_ascii_case(name));
        self.pending.push((at, until, name.to_owned(), Some(news)));
    }

    pub(in crate::brain) fn consider(&mut self, index: usize, now: f64) {
        let (_, until, name, news) = self.pending.remove(index);
        self.search = Some(Search { name, news, until, since: now, again: now, ..Search::default() });
    }
}

fn stayed_home(name: &str, why: Reason) -> String {
    format!("does not go looking for {name}: {}", why.0)
}

impl Hunt {
    pub(in crate::brain) fn due_search(&mut self, now: f64) -> Option<usize> {
        self.tracking.pending.retain(|(_, until, name, news)| {
            if news.is_some() {
                return now <= *until;
            }
            if now >= *until {
                self.refusals.push(stayed_home(name, OTHER_THINGS));
            }
            now < *until
        });
        if self.tracking.search.is_some() {
            return None;
        }
        self.tracking.pending.iter().position(|(at, ..)| now >= *at)
    }
}

impl Brain {
    pub(super) fn locator(&self, world: &World) -> Option<&'static Locate> {
        world.rules.locate.filter(|_| world.rules.watchlist && self.tracks_players())
    }

    pub(in crate::brain) fn tracks_players(&self) -> bool {
        let rules = &self.behavior.hunts;
        rules.tracks > 0.0 && rules.grudges && self.hunts_players() && self.behavior.watchlist.is_some()
    }

    pub(in crate::brain) fn watch_change(&mut self, world: &World, report: &Report, now: f64) {
        let (Report::VipLogin(id) | Report::VipLogout(id)) = report else { return };
        let Some(entry) = world.watchlist().get(id) else { return };
        let name = &entry.name;
        let again = self.behavior.hunts.joins > 0.0 && self.skull_hunt.tracking.after(name);
        if matches!(report, Report::VipLogout(_)) || again {
            self.notice_sought_player(world, now);
            self.forget_login(name);
        } else if !entry.online && self.locator(world).is_some() && self.shared.people.borrow().grudge(name).is_some() {
            let at = now + self.rng.range(120.0, 900.0);
            self.skull_hunt.tracking.pending.push((at, at + 900.0, name.clone(), None));
        }
    }

    pub(crate) fn stop_watching(&mut self, world: &mut World, guid: u32) -> Option<String> {
        let name = world.stop_watching(guid)?;
        self.forget_login(&name);
        Some(name)
    }

    fn forget_login(&mut self, name: &str) {
        self.shared.bands.borrow_mut().sightings.outdated(self.shared.owner, name);
        let enabled = self.tracks_players();
        let hunt = &mut self.skull_hunt;
        for (_, _, n, news) in hunt.tracking.pending.extract_if(.., |(_, _, n, _)| n.eq_ignore_ascii_case(name)) {
            if enabled && news.is_none() {
                hunt.refusals.push(stayed_home(&n, OFFLINE));
            }
        }
        if self.skull_hunt.tracking.after(name) {
            self.end_search(OFFLINE);
        }
    }

    pub(crate) fn locating(&self) -> bool {
        self.skull_hunt.tracking.search.as_ref().is_some_and(|s| s.from.is_some())
    }

    /// Only on the way there. Once the player appears, the ordinary meeting rules apply.
    pub(in crate::brain) fn searching_alone(&self) -> bool {
        self.skull_hunt.tracking.search.as_ref().is_some_and(|s| {
            s.from.is_some()
                && s.gathering.is_none()
                && s.seen.is_none()
                && !self.shared.bands.borrow().leads(self.shared.owner)
        })
    }

    pub(in crate::brain) fn search_defence(
        &mut self,
        world: &World,
        hunter: &hunting::Hunter,
        monsters: &[u32],
        urge: Option<&reflexes::Urge>,
    ) {
        match urge {
            None if !self.reflexes.is_hunted() => return,
            Some(reflexes::Urge::Fight { id }) if monsters.contains(id) && self.searching_alone() => {}
            _ => return self.end_search(OTHER_THINGS),
        }
        if self.driven_off_by_monsters(world, hunter, monsters) {
            return self.end_search(UNDER_ATTACK);
        }
        // Save the destination before the alarm hands the mover to ordinary defence.
        if let Some(s) = self.skull_hunt.tracking.search.as_mut().filter(|_| !self.alarmed) {
            s.resume = self.mover.goal();
            self.mover.stop();
        }
    }

    pub(in crate::brain) fn notice_sought_player(&mut self, world: &World, now: f64) {
        let hunt = &mut self.skull_hunt;
        hunt.now = now;
        let bands = self.shared.bands.borrow();
        // A new search does not make it forget whom it followed a moment ago.
        let mut names = bands.following_against(self.shared.owner, hunt.session + now);
        names.retain(|name| company::by_name(world, name).is_some());
        let search = hunt.tracking.search.as_mut();
        if let Some(s) = search.filter(|s| s.from.is_some() && s.gathering.is_none() && s.seen.is_none()) {
            if company::by_name(world, &s.name).is_some() {
                s.seen = Some(now);
                names.push(&s.name);
            }
        }
        // Count even a blow in this frame as an answer to our own provocation.
        for name in names {
            if let Some(replies) = bands.skull_hunts.replies.get(&name.to_lowercase()) {
                self.shared.people.borrow_mut().excuse_hunt(name, now, hunt.session, &replies.deadline);
            }
        }
    }

    pub(in crate::brain) fn search_events(&mut self, world: &World, events: &[Event], now: f64) {
        self.notice_sought_player(world, now);
        let spell = self.locator(world);
        if spell.is_none() && !self.mood_players() {
            return;
        }
        self.skull_hunt.fighting.retain(|_, until| now < *until);
        let alone = self.searching_alone();
        let mut hurt = false;
        let mut monster_hit = false;
        for event in events {
            if let Event::CreatureHealth { id, old, new } = *event {
                // Once we attack, the health bar alone cannot distinguish our own blows.
                let ours = self.mood_fight.as_ref().is_some_and(|fight| fight.id == id);
                if let Some(c) =
                    world.creatures.get(&id).filter(|c| !ours && new < old && c.kind == CreatureKind::Player)
                {
                    self.skull_hunt.fighting.insert(c.name.to_lowercase(), now + duel::LET_GO_SECONDS);
                }
            }
            let Some(spell) = spell else { continue };
            let tracking = &mut self.skull_hunt.tracking;
            if let Event::SelfMoved { to, .. } = *event {
                let paths = Direction::CARDINAL.into_iter().filter_map(|d| to.step(d));
                if paths.filter(|&p| self.shared.knowledge.walkable(p)).count() >= 3 {
                    tracking.visited.insert(to);
                }
            }
            let Some(s) = &mut tracking.search else { continue };
            match event {
                Event::AttackedBy { id }
                    if alone && world.creatures.get(id).is_some_and(|c| c.kind == CreatureKind::Monster) =>
                {
                    monster_hit = true
                }
                Event::AttackedBy { .. } | Event::Died => return self.end_search(UNDER_ATTACK),
                Event::HealthChanged { old, new } if new < old => {
                    if !alone || f64::from(*new) < STILL_WELL * f64::from(world.stats.max_health) {
                        return self.end_search(UNDER_ATTACK);
                    }
                    hurt = true;
                }
                Event::Message { class: Notice::Look, text }
                    if s.cast.is_some_and(|at| now - at <= 5.0) && s.answer.is_none() =>
                {
                    s.answer = bearing(spell, &s.name, text);
                }
                _ => {}
            }
        }
        // The attacking square can come after the loss of health in the same frame.
        let still_attacking = |c: &Creature| {
            c.kind == CreatureKind::Monster
                && c.health_percent > 0
                && world.pos.is_some_and(|here| c.pos.z == here.z)
                && self.reflexes.struck_lately(c.id, &self.behavior.reflexes, now)
        };
        if hurt && !monster_hit && !world.visible_creatures().any(still_attacking) {
            self.end_search(UNDER_ATTACK);
        }
    }

    pub(in crate::brain) fn end_search(&mut self, why: Reason) {
        let Some(s) = self.skull_hunt.tracking.search.take() else { return };
        if s.from.is_none() {
            if s.news.is_none() && self.tracks_players() {
                if why == OTHER_THINGS {
                    self.skull_hunt.tracking.pending.push((s.since + 5.0, s.until, s.name, None));
                } else {
                    self.skull_hunt.refusals.push(stayed_home(&s.name, why));
                }
            }
            return;
        }
        self.mover.stop();
        if s.gathering.is_some() {
            self.voice.cancel_queued();
        }
        let mut bands = self.shared.bands.borrow_mut();
        bands.skull_hunts.release(&s.name, self.shared.owner, false);
        bands.skull_hunts.end_replies(&s.name, self.skull_hunt.session + self.skull_hunt.now, false);
        if bands.against(self.shared.owner).is_some() {
            bands.dissolve(self.shared.owner);
        }
        drop(bands);
        if let Some(seen) = s.seen {
            self.skull_hunt.end_meeting(&s.name, seen);
        }
        self.notes.push(Topic::Fight.story(format!("gives up looking for {}: {}", s.name, why.0)));
    }

    pub(in crate::brain) fn search_choice(
        &self,
        eye: &duel::Eye,
        people: &People,
        armed: bool,
        busy: bool,
        now: f64,
    ) -> Result<Choice, Reason> {
        let world = eye.world;
        let spell = self.locator(world).ok_or(DISABLED)?;
        let s = self.skull_hunt.tracking.search.as_ref().ok_or(NO_HUNT)?;
        let name = &s.name;
        let visible = company::by_name(world, name);
        // Only a search that actually set out has won a roll.
        if s.from.is_none() && visible.is_some() {
            return Err(NO_HUNT);
        }
        if now - s.since >= 1800.0 {
            return Err(SEARCHED_LONG);
        }
        if !world.online(name) {
            return Err(OFFLINE);
        }
        let here = world.pos.ok_or(LOST_SIGHT)?;
        let (owner, bands) = (self.shared.owner, self.shared.bands.borrow());
        if self.company.with().is_some() || !bands.may_search(owner, name, s.from.is_some()) {
            return Err(IN_GROUP);
        }
        if let Some(&why) = bands.skull_hunts.stopped.get(&name.to_lowercase()) {
            return Err(why);
        }
        drop(bands);
        let low = self.needy || self.wont_mend || self.spent || world.stats.mana < spell.mana;
        // Once it has set out, the ordinary checks say whether it is well enough to fight.
        let hurt = if s.from.is_some() {
            reflexes::health_share(world) < STILL_WELL
        } else {
            world.stats.health < world.stats.max_health
        };
        let away = self.journey.is_some()
            || self.break_for.is_some()
            || (s.from.is_none()
                && self.mover.goal().is_some_and(|to| eye.knowledge.city_index(to) != eye.knowledge.city_index(here)));
        if busy
            || low
            || hurt
            || away
            || self.unload
            || world.trading
            || self.giving_way(now)
            || world.stats.level < spell.level
            || world.conditions.has(Condition::InProtectionZone)
            || self.skull_hunt.crowded
            || !self.trail_safe(world, s.from.unwrap_or(here), here)
        {
            return Err(OTHER_THINGS);
        }
        // Only use the last sighting for strength. With ambiguous identities, stay home.
        let mut known =
            world.creatures.values().filter(|c| c.kind == CreatureKind::Player && c.name.eq_ignore_ascii_case(name));
        let foe = match visible.or_else(|| known.next()) {
            Some(c) if c.id == world.player_id || (visible.is_none() && known.next().is_some()) => return Err(UNKNOWN),
            Some(c) => duel::Opponent::seen(world, c),
            None => {
                // What it has read itself goes before a friend's guess.
                let read = world.level(name).map(f64::from);
                let level = read.or(s.news.map(|n| n.level));
                if level.is_none() && (world.rules.looks.is_none() || self.behavior.hunts.joins == 0.0) {
                    return Err(UNKNOWN);
                }
                duel::Opponent { name, level, seen: None }
            }
        };
        if world.unread || !crate::brain::talk::channel::name_ok(name) {
            return Err(UNKNOWN);
        }
        if s.seen.is_some() && visible.is_none() {
            return Err(LOST_SIGHT);
        }
        if visible.is_none()
            && world.visible_creatures().any(|c| c.kind == CreatureKind::Player && tree::has_a_mark(c.skull))
        {
            return Err(ANOTHER_SKULL);
        }
        // A no of the last hour still counts, and what happened then is for a later meeting.
        let met = self.skull_hunt.meetings.get(&name.to_lowercase());
        if s.from.is_none() && met.is_some_and(|m| m.decided || !m.old_score) {
            return Err(NOT_TODAY);
        }
        if let Some(foe) = visible {
            if s.gathering.is_some() {
                return Ok(Choice::Wait);
            }
            // A walk begun without even an estimate cannot turn speed into permission to fight.
            if s.needs_look {
                let seen = s.seen.ok_or(NO_LEVEL)?;
                let Some(at) = self.looks.looked_since(name, seen) else {
                    // They may still be at the edge of the screen, too far away for a look.
                    return if now - seen < 20.0 { Ok(Choice::Wait) } else { Err(NO_LEVEL) };
                };
                if world.level_read_at(name).is_none_or(|read| read < at) {
                    return if self.looks.waits_for(world, name, now) { Ok(Choice::Wait) } else { Err(NO_LEVEL) };
                }
            }
            match self.allowed_skull(world, foe, people, now) {
                Err(NO_LEVEL) if met.and_then(Meeting::decision_time).is_some_and(|at| now < at + WAIT_SECONDS) => {
                    return Ok(Choice::Wait);
                }
                result => result?,
            }
            // The search already won its roll, but a zero chance still rules out this fight.
            let rules = &self.behavior.hunts;
            if rules.skulls
                && colour(foe.skull).is_some()
                && rules.chance(foe.skull, people.tie(name), eye.brave, false) == 0.0
            {
                return Err(NOT_TODAY);
            }
            let m = &self.skull_hunt.meetings[&name.to_lowercase()];
            let (Some(ready), Some(at)) = (m.ready, m.decide_at) else { return Err(NO_HUNT) };
            let solo = m.old_score && !m.decided && m.joining.is_none();
            if !solo || !eye.knowledge.walkable(foe.pos) || foe.skull == Skull::Yellow {
                return Err(NO_HUNT);
            }
            if now < at || (!ready && now < at + WAIT_SECONDS) || self.looks.waits_for(world, name, now) {
                return Ok(Choice::Wait);
            }
            if !self.skull_hunt.due().contains(&foe.id) {
                return Err(NO_HUNT);
            }
        }
        match self.skull_choice(eye, people, foe, armed, busy, now) {
            choice @ (Choice::Roll(_) | Choice::Search { .. }) => Ok(choice),
            Choice::No(why) => Err(why),
            Choice::TooStrong(..) => Err(TOO_STRONG),
            Choice::Wait if s.from.is_none() => Err(OTHER_THINGS),
            Choice::Wait => Err(NO_HUNT),
        }
    }

    pub(in crate::brain) fn decide_search(
        &mut self,
        world: &World,
        people: &People,
        choice: Result<Choice, Reason>,
        out: &mut Vec<Deed>,
    ) {
        let (Some(s), Some(here)) = (self.skull_hunt.tracking.search.as_mut(), world.pos) else { return };
        let name = s.name.clone();
        let owner = self.shared.owner;
        match choice {
            Ok(Choice::Wait) => return,
            Ok(Choice::Search { chance, level, alone }) => {
                s.alone = alone;
                if s.from.is_some() {
                    if !alone && self.shared.bands.borrow().against(owner).is_none() {
                        self.end_search(TOO_STRONG);
                    }
                    return;
                }
                let mut bands = self.shared.bands.borrow_mut();
                let clock = (self.clock)() as u64;
                let key = name.to_lowercase();
                bands.skull_hunts.set_out.retain(|_, at| clock.saturating_sub(*at) < 86_400);
                if bands.skull_hunts.travelling.len() >= 2 || bands.sent_against(&name) != 0 {
                    drop(bands);
                    return self.end_search(CLAIMED);
                }
                if bands.skull_hunts.set_out.contains_key(&key) || !self.rng.chance(self.behavior.hunts.tracks * chance)
                {
                    drop(bands);
                    return self.end_search(NOT_TODAY);
                }
                if bands.skull_hunts.take(&name, owner, false) {
                    drop(bands);
                    let now = s.since;
                    let gathering = level
                        .filter(|_| self.behavior.hunts.joins > 0.0 && (!alone || self.rng.chance(1.0 / 3.0)))
                        .and_then(|level| self.ask_to_search(people, here, &name, level, now));
                    let mut bands = self.shared.bands.borrow_mut();
                    if !alone && gathering.is_none() {
                        bands.skull_hunts.release(&name, owner, false);
                        drop(bands);
                        return self.end_search(TOO_STRONG);
                    }
                    bands.skull_hunts.start_replies(&key, self.skull_hunt.session + now);
                    bands.skull_hunts.set_out.insert(key.clone(), clock);
                    bands.skull_hunts.travelling.insert(key);
                    drop(bands);
                    if gathering.is_none() {
                        self.put_the_plan_off(self.mover.errand(), now);
                    }
                    if self.trip.is_some() {
                        self.chooser.finished(&self.behavior.goals, false, now);
                        self.end_trip();
                        self.plan_fights = false;
                        self.pack.leave_the_bodies(out);
                        let mut claims = self.shared.claims.borrow_mut();
                        claims.hunts_no_more(owner);
                        claims.release(owner);
                    }
                    let Some(s) = self.skull_hunt.tracking.search.as_mut() else { return };
                    s.from = Some(here);
                    s.needs_look = level.is_none();
                    s.gathering = gathering;
                    self.mover.stop();
                    self.notes.push(Topic::Fight.story(format!("goes looking for {name}")));
                    return;
                }
            }
            Ok(Choice::Roll(chance)) => {
                let Some(foe) = company::by_name(world, &name) else { return };
                // Exchange the reservation for a chase in this same turn.
                self.shared.bands.borrow_mut().skull_hunts.release(&name, owner, false);
                self.choose_skull(world, &[(foe.id, Choice::Roll(chance))], false);
                if self.skull_hunt.target() == Some(foe.id) {
                    self.skull_hunt.tracking.search = None;
                    self.mover.stop();
                    return;
                }
            }
            _ => {}
        }
        self.end_search(choice.err().unwrap_or(CANNOT_JOIN));
    }

    fn first_stop(&self, world: &World, place: Position) -> Option<Position> {
        let here = world.pos?;
        let k = &self.shared.knowledge;
        if place.z != here.z || here.distance(place) > k.hunt_reach(here) || k.city_index(place) != k.city_index(here) {
            return None;
        }
        let ground = k.grounds_at_home(here).into_iter().find(|g| g.center == place);
        if ground.is_none() && !k.temples.contains(&place) {
            return None;
        }
        let crossing = self
            .skull_hunt
            .tracking
            .visited
            .iter()
            .copied()
            .filter(|&p| p.z == here.z && ground.is_none_or(|g| tree::is_on(g, p)) && self.trail_safe(world, here, p))
            .min_by_key(|p| p.distance(place));
        let safe_way = |&goal: &Position| self.safe_way(world, here, here, goal);
        crossing.filter(safe_way).or_else(|| ground.map(|g| g.center).filter(safe_way))
    }

    fn safe_way(&self, world: &World, from: Position, here: Position, goal: Position) -> bool {
        let k = &self.shared.knowledge;
        goal != here
            && k.route_fearing(here, goal, 0, 0, self.mover.fears())
                .is_some_and(|path| path.iter().all(|&p| p.z == here.z && self.trail_safe(world, from, p)))
    }

    fn trail_safe(&self, world: &World, from: Position, p: Position) -> bool {
        let knowledge = &self.shared.knowledge;
        // Every leg, including a detour, belongs to the town we set out from.
        let city = knowledge.city_index(from);
        let temple = city.map(|i| knowledge.cities()[i].temple).or_else(|| knowledge.home(from));
        let Some(temple) = temple else { return false };
        let around = pieces::Surroundings { world, knowledge, claims: &self.shared.claims, owner: self.shared.owner };
        p.distance(temple) <= knowledge.hunt_reach(from)
            && p.z.abs_diff(temple.z) <= knowledge.hunt_floors(from)
            && knowledge.city_index(p) == city
            && knowledge.region(p) == knowledge.region(from)
            && knowledge.walkable(p)
            && !self.shared.island_at(p)
            && !feared(self.mover.fears(), p)
            && !knowledge.near_safety(p, self.behavior.hunts.far_from_safety)
            && !tree::keeps_away_from(&around, p)
    }

    /// Where to cast the spell again: about thirty steps the way it points.
    fn next_stop(&self, world: &World, search: &Search, answer: Bearing) -> Option<Position> {
        let Bearing(Some(dir), 0, min, max) = answer else { return None };
        let (here, from) = (world.pos?, search.from?);
        let k = &self.shared.knowledge;
        let (min, max) = (min.max(SEEN_FROM_A_STOP + 1), max.min(k.hunt_reach(here)));
        if min > max {
            return None;
        }
        // Around a place where it has cast the spell, the bot would have seen them.
        let fits = |p: &Position| {
            (min..=max).contains(&here.distance(*p))
                && compass(here, *p) == Some(dir)
                && k.same_floor_way(here, *p)
                && search.tried.iter().all(|t| t.z != p.z || t.distance(*p) > SEEN_FROM_A_STOP)
        };
        let mut crossings: Vec<_> = self.skull_hunt.tracking.visited.iter().copied().filter(fits).collect();
        crossings.sort_by_key(|p| here.distance(*p).abs_diff(30));
        // Then the middle and both sides of the eighth.
        let (dx, dy) = dir.delta();
        let preferred = 30.clamp(min, max);
        let distances = [preferred, preferred.midpoint(min), preferred.midpoint(max), min, max];
        let samples = distances.into_iter().flat_map(|d| [(d, 0), (d, -1), (d, 1)]).filter_map(|(distance, side)| {
            let d = distance as i32;
            let x = (dx * d - dy * side * d / 3).clamp(-d, d);
            let y = (dy * d + dx * side * d / 3).clamp(-d, d);
            let at = here.offset(x, y)?;
            let nearby = Direction::ALL.into_iter().filter_map(|dir| at.step(dir));
            std::iter::once(at).chain(nearby).find(|p| fits(p) && self.trail_safe(world, from, *p))
        });
        // A route round a river can take long to work out, and all bots wait for it.
        let mut refused: Vec<Position> = Vec::new();
        for p in crossings.into_iter().chain(samples) {
            if refused.iter().any(|r| r.distance(p) <= SEEN_FROM_A_STOP) || !self.trail_safe(world, from, p) {
                continue;
            }
            if self.safe_way(world, from, here, p) {
                return Some(p);
            }
            refused.push(p);
            if refused.len() == ROUTES_PER_ANSWER {
                break;
            }
        }
        None
    }

    pub(in crate::brain) fn seek(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) -> Result<(), Reason> {
        let spell = world.rules.locate.ok_or(DISABLED)?;
        let here = world.pos.ok_or(LOST_SIGHT)?;
        let owner = self.shared.owner;
        let s = self.skull_hunt.tracking.search.as_mut().ok_or(NO_HUNT)?;
        if let Some(goal) = s.resume.take() {
            self.mover.go(goal, 0, now);
        }
        if let Some(gathering) = &mut s.gathering {
            let mut bands = self.shared.bands.borrow_mut();
            if !gathering.assembled(&mut bands, owner, world, now, out)? {
                let online = self.shared.online.borrow();
                self.voice.keep_private_for(|to| online.contains(&to.to_lowercase()));
                self.voice.tick(now, out);
                return Ok(());
            }
            self.voice.cancel_queued();
            if !s.alone && !bands.leads(owner) {
                return Err(TOO_STRONG);
            }
            if !self.voice.can_say_now(now) {
                return Ok(());
            }
            s.gathering = None;
        }
        if let Some(place) = s.news.as_mut().and_then(|n| n.place.take()) {
            if let Some(goal) = self.first_stop(world, place) {
                self.mover.go(goal, 0, now);
            }
        }
        let s = self.skull_hunt.tracking.search.as_ref().ok_or(NO_HUNT)?;
        let from = s.from.ok_or(NO_HUNT)?;
        if company::by_name(world, &s.name).is_some() {
            return Ok(());
        }
        if let Some(answer @ Bearing(_, _, _, max)) = s.answer {
            if max == u32::MAX && s.far {
                return Err(TOO_FAR);
            }
            let goal = self.next_stop(world, s, answer);
            let s = self.skull_hunt.tracking.search.as_mut().ok_or(NO_HUNT)?;
            if s.closest.is_none_or(|best| max < best) {
                s.closest = Some(max);
                s.stalled = 0;
            } else if s.stalled >= 3 {
                return Err(UNREACHABLE);
            }
            s.answer = None;
            s.far = max == u32::MAX;
            let at = s.cast.take().ok_or(NO_ANSWER)?;
            s.again = at + self.rng.range(45.0, 120.0);
            if let Some(goal) = goal {
                self.mover.go(goal, 0, now);
            } else if !s.far {
                return Err(UNREACHABLE);
            }
        }
        let s = self.skull_hunt.tracking.search.as_mut().ok_or(NO_HUNT)?;
        if let Some(at) = s.cast {
            return if now - at > 5.0 { Err(NO_ANSWER) } else { Ok(()) };
        }
        if self.shared.bands.borrow().leads(owner) {
            let mut bands = self.shared.bands.borrow_mut();
            // Wait for stragglers, but never leave the safe trail to fetch them.
            s.looking_back.tick(&mut bands, owner, world, None, now);
            if bands.heads(owner) == 1 {
                bands.dissolve(owner);
                if !s.alone {
                    return Err(TOO_STRONG);
                }
            } else if s.looking_back.waiting() {
                self.mover.pause(now + 0.5);
                return Ok(());
            }
        }
        if matches!(self.mover.state(), MoveState::Failed(_)) {
            return Err(UNREACHABLE);
        }
        let arrived = matches!(self.mover.state(), MoveState::Arrived(_));
        let walking_to_report = s.tried.is_empty() && self.mover.goal().is_some_and(|p| p != here);
        if !walking_to_report && now >= self.skull_hunt.tracking.earliest && (now >= s.again || arrived) {
            if out.iter().any(|d| matches!(d, Deed::Say(_))) || !self.voice.can_say_now(now) {
                // It finishes its sentence first. Nothing else lets it speak during a search.
                self.voice.tick(now, out);
                return Ok(());
            }
            out.push(Deed::Say(Speech::Say(format!("{} \"{}\"", spell.words, s.name))));
            // A new destination alone is no progress until the bot gets there.
            if arrived {
                s.stalled = 0;
            } else if s.closest.is_some() {
                s.stalled += 1;
            }
            s.tried.insert(here);
            self.mover.stop();
            s.cast = Some(now);
            self.skull_hunt.tracking.earliest = now + spell.pause.max(20.0);
            return Ok(());
        }
        // The mover can also try doors, ladders and detours. Only ordinary safe steps may go out.
        let mut steps = Vec::new();
        self.mover.tick(world, now, &mut self.rng, &mut steps);
        for step in steps {
            let Deed::Walk(dir) = step else { return Err(UNREACHABLE) };
            if !here.step(dir).is_some_and(|p| self.trail_safe(world, from, p) && world.walkable(p)) {
                self.mover.withhold_step();
                return Err(UNREACHABLE);
            }
            out.push(step);
        }
        Ok(())
    }
}
