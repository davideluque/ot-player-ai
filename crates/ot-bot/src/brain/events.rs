//! What the bot hears and sees between ticks.

use super::talk::channel::Kind as News;
use super::{
    caught, company, duel, pieces, quarrel, reactions, reflexes, talk, temperament, tree, Brain, CreatureKind, Deed,
    Event, Fact, Story, World, IN_TROUBLE_SHARE,
};
use ot_game::rules::Lines;
use std::rc::Rc;

/// "A rat" is a rat.
fn without_article(name: &str) -> &str {
    let articles = ["a ", "an ", "the ", "A ", "An ", "The "];
    articles.iter().find_map(|article| name.strip_prefix(article)).unwrap_or(name)
}

/// Who lost health and who struck, from the server's "You lose 12 hitpoints due
/// to an attack by Ana." or, to onlookers, "A rat loses 9 hitpoints due to an
/// attack by Ana." (also said of mana, and sometimes with a note after it).
/// `lines` has the words the server of this game puts it in.
pub(super) fn blow<'a>(lines: &Lines, text: &'a str) -> Option<(&'a str, &'a str)> {
    let (lost, by) = lines.blow_by.iter().find_map(|by| text.split_once(by))?;
    let (who, rest) = lost.split_once(lines.blow_lost)?;
    // A character may be called what the server calls the bot: "You loses 9 hitpoints".
    let mut rest = rest.chars();
    if who == lines.you && !(rest.next() == Some(' ') && rest.next().is_some_and(|c| c.is_ascii_digit())) {
        return None;
    }
    Some((who, by.split('.').next()?.trim()))
}

/// "You lose 12 hitpoints.": the bot was hurt, and nobody is named for it.
fn lost_with_no_name(lines: &Lines, text: &str) -> bool {
    let lost = text.strip_prefix(lines.you).and_then(|rest| rest.strip_prefix(lines.blow_lost));
    let mut rest = lost.unwrap_or_default().chars();
    rest.next() == Some(' ') && rest.next().is_some_and(|c| c.is_ascii_digit())
}

/// Who healed the bot, from the server's "You were healed by Ana for 50 hitpoints."
/// `None` for anything else, also when it did so itself.
fn healer<'a>(lines: &Lines, text: &'a str) -> Option<&'a str> {
    let (who, _) = text.strip_prefix(lines.healed_by)?.split_once(lines.healed_for)?;
    Some(who.trim())
}

impl Brain {
    pub(crate) fn begin_frame(&self, world: &mut World) {
        world.begin_frame();
        world.watch_losses = self.mood_players();
        world.watch_deaths = !world.unread && self.warns_of_killers(world);
    }

    pub fn on_events(&mut self, world: &World, events: &[Event], now: f64) {
        let within = self.behavior.talk.as_ref().map_or(company::HEARS_TILES, |defs| defs.within);
        let hearings = talk::listen(events, world, &self.shared.knowledge, &self.shared.bots.borrow(), within, now);
        self.handle_events(world, events, now, hearings);
    }

    pub(super) fn handle_events(&mut self, world: &World, events: &[Event], now: f64, mut hearings: talk::Hearings) {
        self.mood_day(world);
        self.search_events(world, events, now);
        // The friend can leave it at that. Do not answer the same line as small talk.
        let sightings: Vec<_> = events
            .iter()
            .enumerate()
            .filter_map(|(i, event)| self.heard_sighting(world, event, now).then_some(i))
            .collect();
        // With its hand in a body that is not its own it is as good as caught.
        if let Some(body) = self.pack.stole.take().or(self.pack.at_anothers_body()) {
            self.caught.has_taken(body, now);
        }
        let bots = Rc::clone(&self.shared.bots);
        let bots = bots.borrow();
        {
            let people = self.shared.people.borrow();
            let tie = |name: &str| people.tie(name);
            let clock = (self.clock)() as u64;
            let met = |name: &str, named| talk::said_hello(&self.shared.partners, world, &bots, (name, named), clock);
            let scene =
                reactions::Scene { world, personality: &self.personality, bots: &bots, tie: &tie, met: &met, now };
            let heard = events.iter().any(|event| matches!(event, Event::Heard { .. }));
            // "Hey, please go" is no hello.
            let (me, defs) = (&self.shared.name, &self.behavior.company);
            // Nor is "hey, that's my loot", to a thief.
            let (guilty, thief_lines) = (self.caught.is_guilty(now), &self.behavior.temperaments.thief_lines);
            let no_hello = |event: &Event| {
                let Event::Heard { class: ot_game::Voice::Say, text, .. } = event else { return false };
                let told_off =
                    || caught::complains(&company::without_name(&company::words_of(text), me, &[]).0, thief_lines);
                company::sends_away(text, me, defs) || (guilty && told_off())
            };
            let hellos = events.iter().enumerate().filter(|(_, event)| !no_hello(event));
            self.reactions.listening(&self.behavior.reactions, hellos, &scene, &mut self.rng, &mut hearings);
            if let Some(defs) = self.behavior.talk.as_ref().filter(|_| heard) {
                let mut facts = self.facts(world);
                if !hearings.is_empty() {
                    self.add_hunt_facts(&mut facts, world, now);
                }
                let (social, people) = (self.personality.social, &*people);
                let scene = talk::Scene {
                    world,
                    defs,
                    bots: &bots,
                    people,
                    partners: &self.shared.partners,
                    reactions: &self.behavior.reactions,
                    facts: &facts,
                    social,
                    still: false,
                    can_chat: self.can_chat(world)
                        && self.voice.can_say_now(now)
                        && self.reflexes.players_attacking(world, now).is_empty()
                        && self.reflexes.monsters_attacking(&self.behavior.reflexes, world, now).is_empty(),
                    now,
                    clock,
                };
                let (company, orders) = (&self.company, &self.behavior.company);
                // Nor does a thief that is told off make small talk about it.
                let is_order = |speaker: &str, said: &[String]| {
                    company.is_order(speaker, said, orders) || (guilty && caught::complains(said, thief_lines))
                };
                let cast = |event: &Event| match event {
                    Event::Heard { class: ot_game::Voice::Say, text, .. } => {
                        talk::is_cast(text, &self.shared.knowledge)
                    }
                    _ => false,
                };
                let channel = |event: &Event| matches!(event, Event::Heard { class: ot_game::Voice::Channel, .. });
                let spoken = events
                    .iter()
                    .enumerate()
                    .filter(|(i, event)| !sightings.contains(i) && !channel(event) && !cast(event));
                self.talker.listening(spoken, &scene, &is_order, &mut self.rng, &mut hearings);
                let chat = events.iter().enumerate().filter(|(_, event)| channel(event));
                self.talker.listening(chat, &scene, &is_order, &mut self.channel_rng, &mut hearings);
            }
        }
        let ground = self.hunting_ground().filter(|g| world.pos.is_some_and(|here| tree::is_on(g, here)));
        let scene = company::Scene {
            around: pieces::Surroundings {
                world,
                knowledge: &self.shared.knowledge,
                claims: &self.shared.claims,
                owner: self.shared.owner,
            },
            defs: &self.behavior.company,
            bots: &bots,
            bands: &self.shared.bands,
            social: self.personality.social,
            patient: self.personality.patient,
            lazy: self.personality.lazy,
            busy: false,
            spent: self.spent || self.hunt_share(world).0 == 0.0,
            harmless: false,
            must_leave: self.making_room.is_some(),
            ground: ground.map(|g| g.center),
            brave: if self.bored() || self.shared.on_island(world) { 0.0 } else { self.personality.brave },
            at_me: &[],
            bodies_left: false,
            potions: &[],
            now,
        };
        // Death and a goodbye end the company. Remember who was with us.
        let died = events.contains(&Event::Died);
        let warnings = self.warns_of_killers(world);
        let companion = if warnings { self.company.with().map(str::to_owned) } else { None };
        let mut warning = None;
        let mut hit = None;
        let mut reply = false;
        self.see_party(world, true);
        self.report_company(now);
        let asked_to_leave = self.company.listening(
            events.iter().enumerate().filter(|(i, _)| !sightings.contains(i)),
            &scene,
            &mut self.shared.people.borrow_mut(),
            &mut self.voice,
            &mut self.rng,
            &mut hearings,
        );
        if let Some(place) = self.company.asked_away() {
            self.leave_place(place, now);
        }
        self.hear_complaints(world, events, now, &hearings);
        // All listeners have had their turn. Each hearing creates just one
        // fact, even when more than one reply may still reach the voice.
        if !hearings.is_empty() {
            self.shared.people.borrow_mut().facts.extend(hearings.into_values().map(Fact::Talk));
        }
        // Count only the bot's own targets, before losing sight of one clears the target.
        if let (Some(foe), Some(visit)) = (self.target(world), &mut self.visit) {
            let hurt = |e: &Event| matches!(e, Event::CreatureHealth { id, old, new } if *id == foe.id && new < old);
            if foe.kind == CreatureKind::Monster && events.iter().any(hurt) {
                self.trip_prey.insert(foe.name.to_lowercase());
                visit.fallback = None;
            }
        }
        let visit = self.visit.as_ref().map(|v| v.center);
        if died {
            self.in_city = None;
            // Death makes the pack forget which bag was open.
            self.finish_visit(world, now);
        } else {
            // Several updates can arrive between turns.
            self.update_visit(world);
        }
        self.reflexes.update_truces(world, now);
        self.reflexes.on_events(events, world.rules, now);
        self.pack.on_events(events, world.rules, now);
        if self.pack.shops.balance_heard_at() == now {
            self.shared.savings.set(self.pack.shops.balance());
            let mut people = self.shared.people.borrow_mut();
            if people.promotion.needs_banker {
                let state = crate::memory::Promotion { needs_banker: false, ..people.promotion };
                people.remember_promotion(state);
            }
        }
        let (wardrobe, looks) = (&self.shared.wardrobe, &self.behavior.outfit);
        let (name, last_colour) = (&self.shared.name, world.rules.characters.last_colour);
        let dressed = self.dresser.on_events(
            events,
            name,
            &self.shared.figure,
            wardrobe,
            looks,
            last_colour,
            &mut self.rng,
            &mut self.outbox,
        );
        if let Some(dressed) = dressed {
            self.shared.people.borrow_mut().tell(dressed, now);
        }
        for (i, event) in events.iter().enumerate() {
            if let Event::LevelChanged { old, new } = *event {
                let mut people = self.shared.people.borrow_mut();
                let best = people.highest_level.max(old);
                people.highest_level = best.max(new);
                if old > 0 && new > old {
                    people.last_find = None;
                }
                let grown = world.rules.beginners.is_some_and(|b| b.level == new);
                if world.rules.talk.public.is_some() && old > 0 && new > best && (new.is_multiple_of(10) || grown) {
                    people.happened(News::Level, new.to_string(), now);
                }
            }
            if let Event::CreatureGone { id } = event {
                self.skull_hunt.gone(*id);
            }
            if let Event::Message { class, text } = event {
                self.on_blow(world, text, now);
                if warnings && matches!(class, ot_game::Notice::Event | ot_game::Notice::Status) {
                    self.saw_loss(world, text, now);
                }
            }
            if let Event::CreatureHealth { id, new: 0, .. } = event {
                if let Some(foe) = world.creatures.get(id).filter(|c| c.kind == CreatureKind::Player) {
                    let over = Fact::Over(foe.name.clone(), duel::End::TheyDied);
                    self.shared.people.borrow_mut().facts.push(over);
                }
                if warnings && !died && *id != world.player_id {
                    if let Some(story) = self.death_warning(world, world.at_death(i), *id, companion.as_deref(), now) {
                        self.shared.people.borrow_mut().offer_news(story, now);
                    }
                }
            }
            if matches!(event, Event::Died) {
                reply = self.last_mood_reply.is_some_and(|at| now - at < temperament::KILLED_WITHIN_SECONDS);
                if warnings {
                    let seen = world.at_death(i);
                    hit = self.hit_me(world, seen);
                    warning = self.death_warning(world, seen, world.player_id, companion.as_deref(), now);
                }
                let by = self.last_blow.as_ref().filter(|(_, kind, _)| !reply && *kind == CreatureKind::Player);
                let mut people = self.shared.people.borrow_mut();
                let by = by.filter(|(at, _, name)| !people.picked_on(name, *at));
                people.died(by.map(|(_, _, name)| name.as_str()), now);
            }
            if matches!(event, Event::SelfMoved { .. }) {
                self.last_step = now;
            }
            self.mover.on_event(event, now, &mut self.rng);
        }
        // A square can precede the damage line that identifies a fresh blow.
        for event in events.iter().filter(|_| !died) {
            let Event::AttackedBy { id } = event else { continue };
            if let Some(player) = world.creatures.get(id).filter(|c| c.kind == CreatureKind::Player) {
                // A square can also be the next tick of a burn.
                self.excuse_damage(world, player, now, !self.reflexes.lingers(world.conditions, now));
            }
        }
        self.saw_player_fall(world, events, now);
        self.report_company(now);
        self.check_mood(world, now);
        if asked_to_leave || died {
            self.end_mood();
        }
        if died {
            self.finish_skull_hunt(super::skull_hunt::DIED, now);
        } else if self.lost_the_skull(world) {
            // At once, not on the next turn: a friend who hunts along may be about to strike.
            self.finish_skull_hunt(super::skull_hunt::SKULL_GONE, now);
            self.mover.stop();
        } else if let Some(why) = self.hunt_stopped() {
            self.finish_skull_hunt(why, now);
            self.mover.stop();
        }
        let mut people = self.shared.people.borrow_mut();
        people.sees_own_skull(world);
        people.highest_level = people.highest_level.max(self.level_alive);
        if died {
            self.shared.bands.borrow_mut().gone(self.shared.owner);
            self.last_mood_reply = None;
            let recent = self.last_blow.take().filter(|(at, ..)| now - at < temperament::KILLED_WITHIN_SECONDS);
            if let Some((at, CreatureKind::Player, name)) = &recent {
                // The first blow may have killed it before it had a turn.
                if !reply && !people.picked_on(name, *at) {
                    people.facts.push(Fact::Attacked(name.clone()));
                }
            } else if let Some(center) = world.pos.and_then(|here| self.ground_at(here)) {
                let at = crate::wardrobe::today();
                people.hunted_at(center, |h| (h.died_level, h.died_at) = (self.level_alive, at));
            }
            if visit.is_some() {
                people.fatal_visit = visit;
            }
            if world.rules.talk.public.is_some() && !reply {
                if let Some(story) = warning {
                    people.offer_news(story, now);
                } else {
                    // Combat also records mana losses and messages received after death.
                    let last = recent.as_ref().filter(|(at, kind, name)| {
                        !warnings || *kind != CreatureKind::Player || hit == Some((*at, name.as_str()))
                    });
                    people.death_news(last, now);
                }
            }
            people.facts.push(Fact::Died(recent.map(|(_, kind, name)| (kind, name))));
        }
    }

    /// Somebody close by wants back what it has just taken.
    fn hear_complaints(&mut self, world: &World, events: &[Event], now: f64, hearings: &talk::Hearings) {
        if !self.caught.is_guilty(now) {
            return;
        }
        self.caught.honest = !self.temper.steals;
        for (i, event) in events.iter().enumerate() {
            let Event::Heard { speaker, class: ot_game::Voice::Say | ot_game::Voice::Yell, text, .. } = event else {
                continue;
            };
            let there = company::by_name(world, speaker).is_some_and(|c| c.id != world.player_id);
            let players =
                world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.id != world.player_id);
            let others: Vec<String> = players.map(|c| c.name.clone()).collect();
            let me = &self.shared.name;
            // A request to leave gets only the answer about the place.
            if !there || company::sends_away(text, me, &self.behavior.company) {
                continue;
            }
            let said = caught::said_to(text, speaker, me, &others);
            if said.is_some_and(|said| caught::complains(&said, &self.behavior.temperaments.thief_lines)) {
                self.caught.complaint(speaker, &self.personality, &mut self.rng, now, hearings.get(&i));
            }
        }
    }

    /// What a thief that was told off does about it.
    pub(super) fn answer_complaints(&mut self, now: f64, out: &mut Vec<Deed>) {
        let Some((name, reply, answer)) = self.caught.answer_to(now) else { return };
        if let Some(seconds) = reply.hands_off(&mut self.rng) {
            self.pack.hands_off(out);
            self.shared.people.borrow_mut().told_off(seconds, now);
        }
        let lines = &self.behavior.temperaments.thief_lines;
        let (lines, does) = match reply {
            caught::Reply::GivesIn => (&lines.sorry[..], "is sorry, and leaves the bodies of others alone for now"),
            caught::Reply::RunsOff => {
                self.quarrels.runs_from(&name, now);
                (&[][..], "runs off")
            }
            caught::Reply::Cheeky => (&lines.cheeky[..], "does not care"),
        };
        if let Some(line) = self.rng.pick(lines) {
            let speech = ot_game::Speech::Say(line.replace("{name}", company::first_name(&name)));
            self.voice.answering(answer, |v| v.say(speech, now, &mut self.rng));
        } else if let Some(answer) = answer {
            answer.missed(crate::day::talks::Outcome::Silent);
        }
        let told = format!("caught stealing by {name}: {does}");
        let story = Story::from(format!("is {told}")).in_log(told);
        self.shared.people.borrow_mut().tell_for_good(story, now);
    }

    /// Whether somebody who struck at `whom` meddles with the monster the bot is fighting:
    /// nobody it goes along with, no friend, and nobody who was at it first.
    fn is_after_its_own(&self, world: &World, whom: &str, by: &str) -> bool {
        let target = self.reflexes.target().and_then(|id| world.creatures.get(&id));
        let Some(target) = target.filter(|c| c.kind == CreatureKind::Monster) else { return false };
        // The server names the kind only: with two of them about, nobody can say which.
        let kind = |c: &&crate::world::Creature| c.name.eq_ignore_ascii_case(&target.name);
        let only_one = world.visible_creatures().filter(kind).count() == 1;
        let its_own = only_one && without_article(whom).eq_ignore_ascii_case(&target.name);
        let helps_them = self.rescuer.whom().is_some_and(|name| name.eq_ignore_ascii_case(by));
        its_own
            && self.trip.is_some()
            && !helps_them
            && self.quarrels.is_its_own(target.id, by)
            && !self.goes_along_with(by)
    }

    fn break_peace(&self, player: &crate::world::Creature, now: f64) {
        if self.last_mood_reply.is_some()
            || player.health_percent == 0
            || self.reflexes.helping == Some(player.id)
            || self.reflexes.return_blow(&player.name, now)
        {
            return;
        }
        let people = self.shared.people.borrow();
        let peace = &mut self.shared.bands.borrow_mut().peace;
        if peace.after_death(&player.name)
            || (!people.picked_on(&player.name, now) && !people.helped_against(&player.name, now))
        {
            peace.end(&player.name, (self.clock)() as u64);
        }
    }

    fn excuse_damage(&self, world: &World, player: &crate::world::Creature, now: f64, blow: bool) {
        let name = &player.name;
        let mut people = self.shared.people.borrow_mut();
        if blow {
            people.answered_hunt(name, now);
        }
        let by_right = tree::open_to_attack(world) && !self.shared.bots.borrow().contains(&name.to_lowercase());
        // What burns after a fresh blow comes from that one, not from the old fight.
        // A death in the same frame has already cleared the blows, but not what the bot holds against them.
        let fresh = people.hurt_lately(name, now)
            || self.reflexes.last_landed(player.id).is_some_and(|at| now - at < 30.0 && !people.picked_on(name, at));
        let lasting = !fresh && self.reflexes.lingers(world.conditions, now) && people.recently_excused(name, now);
        if (by_right || lasting) && !people.picked_on(name, now) {
            people.excuse_replies(name, now, 1.0);
        }
    }

    /// The server names both players who struck the bot and those who came to its aid.
    pub(super) fn on_blow(&mut self, world: &World, text: &str, now: f64) {
        let other = |name: &str| company::by_name(world, name).filter(|c| c.id != world.player_id);
        if let Some(friend) = healer(&world.rules.lines, text).and_then(other) {
            self.shared.people.borrow_mut().healed(&friend.name, now);
            return;
        }
        let Some((who, by)) = blow(&world.rules.lines, text) else {
            // Fire or poison struck last, not whoever struck before.
            if lost_with_no_name(&world.rules.lines, text) {
                self.last_blow = None;
                self.last_mood_reply = None;
            }
            return;
        };
        self.company.struck(by, who, now);
        // A monster can be beyond sight while the player's blows are still reported.
        let other_fight = who != world.rules.lines.you
            && !who.eq_ignore_ascii_case(&self.shared.name)
            && !by.eq_ignore_ascii_case(world.rules.lines.you)
            && !by.eq_ignore_ascii_case(&self.shared.name);
        let tracking = self.tracks_players() && self.mood_fight.is_none();
        if tracking || (self.mood_players() && other_fight) {
            let fighting = &mut self.skull_hunt.fighting;
            fighting.retain(|_, until| now < *until);
            for name in [who, by].into_iter().filter(|n| other(n).is_some()) {
                fighting.insert(name.to_lowercase(), now + duel::LET_GO_SECONDS);
            }
        }
        let player = other(by).filter(|c| c.name == by);
        if who == world.rules.lines.you {
            // Only a name seen in the game, never words from a message.
            let monster = || {
                world
                    .visible_creatures()
                    .find(|c| c.kind == CreatureKind::Monster && c.name.eq_ignore_ascii_case(without_article(by)))
            };
            // "a wolf" is a monster, seen or not. Anything else may be somebody's name.
            if !self.searching_alone() || !["a ", "an "].iter().any(|article| by.starts_with(article)) {
                self.end_search(super::skull_hunt::UNDER_ATTACK);
            }
            self.last_blow = player.or_else(monster).map(|c| (now, c.kind, c.name.clone()));
            let mut people = self.shared.people.borrow_mut();
            let helper = (player.is_some() || people.picked_on(by, now)) && self.had_it_coming(world, by);
            if helper && !people.picked_on(by, now) {
                people.excuse_replies(by, now, duel::LET_GO_SECONDS);
            }
            self.last_mood_reply = (helper || people.answers_mood(by)).then_some(now);
            // A reply to our help belongs to that fight, even if it kills us.
            if self.reflexes.return_blow(by, now) || player.is_some_and(|c| self.reflexes.helping == Some(c.id)) {
                return;
            }
        }
        // By the name as it is written: "a bear" is a bear, whatever players are called.
        let Some(player) = player else { return };
        if self.goes_along_with(who) {
            self.mate_struck_at = Some(now);
        }
        // A call for help is answered separately. Neither side gets a heal.
        if let Some(victim) = other(who).filter(|c| c.id != player.id) {
            let bots = self.shared.bots.borrow();
            if !bots.contains(&player.name.to_lowercase()) || !bots.contains(&victim.name.to_lowercase()) {
                let mut people = self.shared.people.borrow_mut();
                people.saw_a_feud(&player.name, now);
                people.saw_a_feud(&victim.name, now);
            }
        }
        // What it fights, and what is at it: one that runs fights nothing.
        let at_me = self.reflexes.monsters_attacking(&self.behavior.reflexes, world, now);
        let mine = self.reflexes.target().into_iter().chain(at_me).filter_map(|id| world.creatures.get(&id));
        let mut mine = mine.filter(|c| c.kind == CreatureKind::Monster).map(|c| c.name.to_lowercase());
        if who == world.rules.lines.you {
            let reflected = text.contains(world.rules.lines.blow_came_back);
            let landed = !reflected && self.reflexes.told_of_blow(player.id, world.conditions, now);
            self.excuse_damage(world, player, now, landed);
            if landed {
                self.break_peace(player, now);
            }
            if !reflected && world.rules.talk.public.is_some() && !world.conditions.lingers() {
                let mut people = self.shared.people.borrow_mut();
                // Only this same Hit can later name the player in a death story.
                if self.behavior.temperaments.may_hunt(by)
                    && !people.picked_on(by, now)
                    && !people.helped_against(by, now)
                {
                    people.happened(News::Hit, player.name.clone(), now);
                }
            }
        } else if reflexes::health_share(world) < IN_TROUBLE_SHARE
            && mine.any(|mine| who.to_lowercase().ends_with(&mine))
        {
            self.shared.people.borrow_mut().helped(&player.name, now);
            self.quarrels.is_welcome(&player.name);
        } else if self.is_after_its_own(world, who, &player.name) {
            let patient = self.personality.patient;
            self.quarrels.wronged(&player.name, quarrel::Wrong::TookMonster, patient, &mut self.rng, now);
        }
        self.quarrels.saw_a_blow(without_article(who), &player.name, now);
    }
}
