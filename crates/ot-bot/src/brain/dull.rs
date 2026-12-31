//! What a bot's own blows teach it: some monsters take no harm at all from what it
//! holds in its hands, as a wasp from a rod that poisons. It is told by nobody. It sees
//! that blow after blow changes nothing, and keeps that in mind for this weapon or
//! spell and this kind of monster, until it sees one of them hurt after all.

use super::reflexes::{ANSWER_SECONDS, HANDS};
use crate::world::{Creature, World};
use ot_data::{Spell, WeaponKind};
use ot_game::CreatureKind;
use std::collections::HashMap;

/// A wand never misses: so many seconds of it without a scratch are no bad luck.
const WAND_SECONDS: f64 = 16.0;
/// A blade glances off and a spear misses, again and again.
const OTHERS_SECONDS: f64 = 40.0;
/// Looks further apart than this had something else in between, which does not count.
const ONE_LOOK_SECONDS: f64 = 1.0;
/// After so long it is another fight.
const ANOTHER_FIGHT_SECONDS: f64 = 30.0;
/// No weapon has this number.
const BARE_HANDS: u16 = 0;
/// With less mana than this a wand may well do nothing to anybody.
const WAND_MANA: u32 = 25;
/// A wound seen this long after its last blow may still be from that.
const LANDS_SECONDS: f64 = 3.0;
/// Later it may be stronger, or was wrong: it tries again.
const TRIES_AGAIN_SECONDS: f64 = 3600.0;
/// A light hit may not move the percentage. Give it three chances to show.
const CASTS_IN_VAIN: u8 = 3;
/// Allow half a minute for the last wound from a burning or poisoning.
const LASTING_SECONDS: f64 = 30.0;

struct Cast {
    id: u32,
    what: (String, String),
    at: f64,
    mana: u32,
    paid: bool,
    lasting: bool,
    /// No other player in sight when the spell was cast.
    alone: bool,
    effect: Effect,
    /// A wound to credit to the weapon after all if the spell never left.
    pending_wound: Option<(bool, f64)>,
}

enum Effect {
    Unhurt,
    Unclear,
    Hurt,
}

/// A monster struck at in vain: with what, its name in small letters, for how long, and
/// when last.
struct InVain {
    weapon: u16,
    name: String,
    seconds: f64,
    /// The same whatever the reason: no mana for it, bare hands, no way to get there.
    in_all: f64,
    seen: f64,
    /// When it last was where its blows can land.
    struck: f64,
    /// A wound that might be from a lasting spell leaves this turn in doubt.
    unsure_until: f64,
}

#[derive(Default)]
pub struct Dull {
    fights: HashMap<u32, InVain>,
    /// Whom it has been at for long without a scratch: with what, and when it last had
    /// enough of them.
    tried: HashMap<u32, (u16, f64)>,
    /// The weapon and the monster's name in small letters, and until when that counts.
    known: HashMap<(u16, String), f64>,
    /// Of those, the ones in sight it can still hurt with a spell this turn.
    pub(super) by_spell: Vec<u32>,
    /// The spell's words and the monster's name, how often in vain, and until when.
    spells: HashMap<(String, String), (u8, f64)>,
    /// Only while the spell could still wound the monster.
    casts: Vec<Cast>,
    /// Whom it has given up on, whatever the reason, and until when.
    let_be: HashMap<u32, f64>,
}

/// The weapon in the bot's hands, and of which kind.
pub(super) fn weapon(world: &World) -> Option<(u16, WeaponKind)> {
    let held = HANDS.iter().filter_map(|slot| world.inventory[*slot].as_ref());
    let mut arms = held.filter_map(|item| Some((item.id, world.item_types().arms(item.id)?.kind)));
    arms.find(|(_, kind)| super::pack::fights(*kind))
}

impl Dull {
    pub fn spell_in_vain(&self, spell: &Spell, foe: &Creature, now: f64) -> bool {
        if self.spells.is_empty() {
            return false;
        }
        let what = (spell.words.clone(), foe.name.to_lowercase());
        self.spells.get(&what).is_some_and(|&(times, until)| times >= CASTS_IN_VAIN && now < until)
    }

    pub fn casts(&mut self, world: &World, spell: &Spell, foe: &Creature, alone: bool, now: f64) {
        let first = spell.words.split_whitespace().next().unwrap_or_default();
        let lasting = world.rules.fights.lasting_spell_word.is_some_and(|word| word.eq_ignore_ascii_case(first));
        self.casts.push(Cast {
            id: foe.id,
            what: (spell.words.clone(), foe.name.to_lowercase()),
            at: now,
            mana: spell.mana,
            paid: false,
            lasting,
            alone,
            effect: Effect::Unhurt,
            pending_wound: None,
        });
    }

    /// The pause between spells is longer than the wait for the server's answer.
    /// A wand spends mana too: look for the cost of the spell itself.
    pub fn spent(&mut self, amount: u32, now: f64) {
        if let Some(cast) = self.casts.last_mut().filter(|cast| now - cast.at <= ANSWER_SECONDS) {
            cast.paid |= amount == cast.mana;
        }
    }

    pub fn interrupted(&mut self, now: f64) {
        if self.casts.last().is_some_and(|cast| now - cast.at <= ANSWER_SECONDS) {
            self.discard();
        }
    }

    /// Losing sight of the target proves nothing. A wound seen before it fell still counts.
    pub fn lost_target(&mut self, now: f64) {
        self.casts.retain(|cast| now - cast.at > ANSWER_SECONDS || !matches!(cast.effect, Effect::Unhurt));
    }

    fn discard(&mut self) {
        let Some(cast) = self.casts.pop() else { return };
        if let Some((target, at)) = cast.pending_wound {
            self.weapon_wound(cast.id, target, at);
        }
    }

    /// Health and mana can arrive in either order. Wait for both, and for any refusal.
    pub fn settle(&mut self, now: f64) {
        if self.casts.last().is_some_and(|cast| !cast.paid && now - cast.at > ANSWER_SECONDS) {
            self.discard();
        }
        self.casts.retain(|cast| {
            let age = now - cast.at;
            let lasts = if cast.lasting { LASTING_SECONDS } else { ANSWER_SECONDS };
            if age <= lasts {
                return true;
            }
            match cast.effect {
                Effect::Unhurt => {
                    self.spells.retain(|_, (_, until)| now < *until);
                    let entry = self.spells.entry(cast.what.clone()).or_default();
                    *entry = (entry.0.saturating_add(1), cast.at + lasts + TRIES_AGAIN_SECONDS);
                }
                Effect::Hurt => {
                    self.spells.remove(&cast.what);
                }
                // Perhaps it did hurt: else a few strays among many good casts would add up.
                Effect::Unclear => {
                    if let Some((times, _)) = self.spells.get_mut(&cast.what) {
                        *times = times.saturating_sub(1);
                    }
                }
            }
            false
        });
    }

    /// The bot is after this monster with a weapon that reaches so far. It strikes only
    /// when it is `at_it`; else something keeps it from getting there.
    pub fn strikes(&mut self, world: &World, foe: &Creature, reach: u32, at_it: bool, now: f64) {
        let (weapon, kind) = weapon(world).map_or((BARE_HANDS, None), |(id, kind)| (id, Some(kind)));
        let wand = kind == Some(WeaponKind::Wand);
        // A bow with nothing to shoot is a stick.
        let empty = kind.is_none() || (kind == Some(WeaponKind::Distance) && reach <= 1);
        if foe.kind != CreatureKind::Monster {
            return;
        }
        let anew = || InVain {
            weapon,
            name: foe.name.to_lowercase(),
            seconds: 0.0,
            in_all: 0.0,
            seen: now,
            struck: f64::NEG_INFINITY,
            unsure_until: now,
        };
        let fight = self.fights.entry(foe.id).or_insert_with(anew);
        if fight.weapon != weapon || now - fight.seen > ANOTHER_FIGHT_SECONDS {
            *fight = anew();
        }
        if now - fight.seen <= ONE_LOOK_SECONDS {
            let seconds = (now - fight.seen.max(fight.unsure_until)).max(0.0);
            fight.in_all += seconds;
            // That says nothing about the weapon when there is nothing to shoot with.
            if at_it && !(empty || (wand && world.stats.mana < WAND_MANA)) {
                fight.seconds += seconds;
            }
        }
        fight.seen = now;
        if at_it {
            fight.struck = now;
        }
        let long = if wand { WAND_SECONDS } else { OTHERS_SECONDS };
        if fight.in_all >= long {
            fight.in_all = 0.0;
            self.tried.insert(foe.id, (weapon, now));
        }
        if fight.seconds >= long {
            fight.seconds = 0.0;
            let what = (weapon, fight.name.clone());
            self.known.retain(|_, until| now < *until);
            self.known.insert(what, now + TRIES_AGAIN_SECONDS);
        }
    }

    /// This one was wounded. By somebody else, perhaps: then it thinks better of its weapon
    /// than it should, and finds out again. Not when it could not even get there. The one it
    /// has already turned away from, no longer its `target`, does not call it back.
    pub fn is_wounded(&mut self, id: u32, target: bool, turn: f64, now: f64) {
        let weapon = self.fights.get(&id).is_some_and(|fight| now - fight.struck <= LANDS_SECONDS);
        let only_spell = !weapon && self.casts.iter().filter(|cast| cast.id == id).count() == 1;
        let mut lasting = false;
        for cast in self.casts.iter_mut().filter(|cast| cast.id == id) {
            if only_spell && cast.alone {
                cast.effect = Effect::Hurt;
            } else if matches!(cast.effect, Effect::Unhurt) {
                cast.effect = Effect::Unclear;
            }
            if cast.lasting && !lasting {
                if weapon && now - cast.at <= ANSWER_SECONDS {
                    cast.pending_wound = Some((target, now));
                }
                lasting = true;
            }
        }
        // Neither credit the weapon nor count a blow against it. A good wand may
        // wound every turn. Only the quiet time between burns tells against it.
        if lasting {
            if let Some(fight) = self.fights.get_mut(&id) {
                fight.unsure_until = now + turn;
            }
        } else if weapon {
            self.weapon_wound(id, target, now);
        }
    }

    fn weapon_wound(&mut self, id: u32, target: bool, now: f64) {
        if let Some(fight) = self.fights.get_mut(&id) {
            fight.unsure_until = now;
            (fight.seconds, fight.in_all) = (0.0, 0.0);
            if target {
                self.tried.remove(&id);
                self.let_be.remove(&id);
            }
            self.known.remove(&(fight.weapon, fight.name.clone()));
        }
    }

    /// Whose turn it is, the lowest first: whoever it has not been at for long without a
    /// scratch, then the one that was longest ago. It says nothing about others of its kind,
    /// and nothing any more with another weapon in hand.
    pub fn turn(&self, world: &World, id: u32) -> u64 {
        let held = weapon(world).map_or(BARE_HANDS, |(weapon, _)| weapon);
        let tried = self.tried.get(&id).filter(|(weapon, _)| *weapon == held);
        tried.map_or(0, |(_, at)| 1 + (at * 1000.0) as u64)
    }

    /// It got nowhere with this one. It might as well be made of stone.
    pub fn lets_be(&mut self, foe: u32, until: f64, now: f64) {
        self.let_be.retain(|_, until| now < *until);
        self.let_be.insert(foe, until);
    }

    pub fn lets_nobody_be(&mut self) {
        self.let_be.clear();
    }

    /// Whether it can do nothing to this one, or has given up on it.
    pub fn against(&self, world: &World, foe: &Creature, now: f64) -> bool {
        if foe.kind == CreatureKind::Monster && self.let_be.get(&foe.id).is_some_and(|until| now < *until) {
            return true;
        }
        foe.kind == CreatureKind::Monster
            && !self.by_spell.contains(&foe.id)
            && self.does_nothing_to(world, &foe.name, now)
    }

    /// What it has learnt about this kind of monster with the weapon in hand.
    pub fn does_nothing_to(&self, world: &World, name: &str, now: f64) -> bool {
        if self.known.is_empty() {
            return false;
        }
        let known = |weapon| self.known.get(&(weapon, name.to_lowercase())).is_some_and(|until| now < *until);
        weapon(world).is_some_and(|(weapon, _)| known(weapon))
    }

    #[cfg(test)]
    pub fn does_nothing_for_tests(&mut self, weapon: u16, name: &str) {
        self.known.insert((weapon, name.into()), f64::INFINITY);
    }

    pub fn is_gone(&mut self, id: u32) {
        self.casts.retain(|cast| cast.id != id || matches!(cast.effect, Effect::Hurt));
        self.fights.remove(&id);
        self.tried.remove(&id);
    }
}
