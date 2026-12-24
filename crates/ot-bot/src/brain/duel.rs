//! A player attacks the bot: what now? A person sizes the other one up, and then
//! warns them, walks off, runs or hits back. So does a bot, by what it can see:
//! how fast somebody walks tells about how high they are, the bar over their
//! head how hurt they are. It misjudges now and then, like anybody.
//!
//! Nothing here begins a fight. It answers one, and lets go as soon as the
//! other stops or leaves.

use super::temperament::{People, Temperament};
use crate::knowledge::Knowledge;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Creature, World};
use ot_game::deed::Speech;
use ot_game::CreatureKind;

/// Below this share of the attacker's strength there is no point in fighting.
const HOPELESS: f64 = 0.65;
/// A fight that has come to this is lost: time to run after all.
const GOING_BADLY: f64 = 0.45;
/// How long a warning is given to work, in seconds.
const WARNING_SECONDS: f64 = 4.0;
/// Who has not struck for this long and is out of reach has let go.
const LET_GO_SECONDS: f64 = 5.0;
const OUT_OF_REACH: u32 = 5;
/// A bot on the run whose attacker is out of sight goes on for this long.
const RUN_ON_SECONDS: f64 = 12.0;
/// Somebody who thinks well of the bot counts for so much of its own strength.
const FRIEND_COUNTS: f64 = 0.6;

/// What bots say, from the behavior files. `{name}` is the attacker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub warn: Vec<String>,
    pub help: Vec<String>,
    pub why: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Warn,
    WalkAway,
    Run,
    FightBack,
}

/// Two sides, as the bot sees them.
#[derive(Clone, Copy, Debug)]
pub struct Odds {
    pub my_level: f64,
    pub my_health: f64,
    pub their_level: f64,
    pub their_health: f64,
    /// Others who strike at the bot as well.
    pub others: u32,
    pub friends: u32,
    /// Whether it has something to fight with, and something to heal with.
    pub armed: bool,
    pub heals: bool,
    /// Steps to where nobody can be attacked.
    pub to_safety: Option<u32>,
}

impl Odds {
    /// The bot's strength against theirs: 1 is an even fight.
    pub fn ratio(&self) -> f64 {
        let strength = |level: f64, health: f64| level.max(1.0) * (0.3 + 0.7 * health);
        let mut mine = strength(self.my_level, self.my_health);
        mine *= if self.heals { 1.15 } else { 0.9 };
        mine *= if self.armed { 1.0 } else { 0.4 };
        mine += f64::from(self.friends) * FRIEND_COUNTS * self.my_level;
        mine / (strength(self.their_level, self.their_health) * (1.0 + 0.6 * f64::from(self.others)))
    }

    fn in_words(&self) -> String {
        let percent = |share: f64| (share * 100.0).round();
        let mut words = format!(
            "level {:.0} against about {:.0}, health {}% against {}%",
            self.my_level,
            self.their_level,
            percent(self.my_health),
            percent(self.their_health)
        );
        if self.others > 0 {
            words += &format!(", {} more at them", self.others);
        }
        if self.friends > 0 {
            words += &format!(", {} friend(s) near", self.friends);
        }
        if !self.armed {
            words += ", nothing to fight with";
        }
        if !self.heals {
            words += ", nothing to heal with";
        }
        match self.to_safety {
            Some(steps) => words + &format!(", {steps} steps to safety"),
            None => words + ", no safe place known",
        }
    }
}

/// What kind of person decides.
#[derive(Clone, Copy, Debug)]
pub struct Nature {
    /// 0 to 1.
    pub brave: f64,
    /// How likely it hits back, from its temperament.
    pub fights_back: f64,
    /// Whether this player may be fought at all.
    pub may_fight: bool,
}

/// Makes up its mind. `misjudged` is how far off the bot is about the odds: 1 is
/// right. `warned`: it has asked them to stop already.
pub fn decide(odds: &Odds, nature: Nature, warned: bool, misjudged: f64, rng: &mut Rng) -> (Choice, &'static str) {
    let ratio = odds.ratio() * misjudged;
    if ratio < HOPELESS {
        return (Choice::Run, "no chance against them");
    }
    if !warned && !rng.chance(nature.fights_back * 0.8) {
        return (Choice::Warn, "maybe they stop when asked");
    }
    // Braver ones hit back sooner, and everybody does when it looks easy.
    let willing = nature.fights_back * (0.6 + 0.8 * nature.brave) * ratio.clamp(0.7, 1.6);
    match (nature.may_fight, rng.chance(willing.min(1.0))) {
        (true, true) => (Choice::FightBack, "can take them on"),
        (true, false) => (Choice::WalkAway, "not worth a fight"),
        (false, _) => (Choice::WalkAway, "does not fight real players"),
    }
}

#[derive(Debug)]
struct Duel {
    id: u32,
    name: String,
    choice: Choice,
    /// Nobody decides within a tenth of a second.
    acts_at: f64,
    decided: bool,
    warned_at: Option<f64>,
    misjudged: f64,
    seen_at: f64,
}

/// Everything the bot looks at to judge.
pub struct Eye<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    /// Players who struck at the bot lately, with when they last did.
    pub attackers: &'a [(u32, f64)],
    /// Monsters that are at it too.
    pub monsters: u32,
    pub armed: bool,
    pub heals: bool,
    pub brave: f64,
    pub temper: &'a Temperament,
    pub lines: &'a Lines,
}

/// What the body is to do about it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Advice {
    pub fights: Option<u32>,
    pub runs: bool,
}

#[derive(Debug, Default)]
pub struct Duels {
    current: Option<Duel>,
}

impl Duels {
    pub fn tick(
        &mut self,
        eye: &Eye,
        may_fight: impl Fn(&str) -> bool,
        people: &mut People,
        voice: &mut Voice,
        rng: &mut Rng,
        now: f64,
    ) -> Advice {
        let world = eye.world;
        let Some(here) = world.pos else { return Advice::default() };
        let safe = eye.knowledge.is_safe(here);
        if self.current.is_none() {
            let Some((id, _)) = eye.attackers.first().filter(|_| !safe) else { return Advice::default() };
            let Some(foe) = world.creatures.get(id) else { return Advice::default() };
            self.current = Some(Duel {
                id: *id,
                name: foe.name.clone(),
                choice: Choice::Warn,
                acts_at: now + rng.range(0.4, 1.3),
                decided: false,
                warned_at: None,
                misjudged: rng.range(0.8, 1.25),
                seen_at: now,
            });
        }
        let Some(duel) = self.current.as_mut() else { return Advice::default() };
        let foe = world.creatures.get(&duel.id).filter(|c| c.visible && c.pos.z == here.z);
        let struck_at = eye.attackers.iter().find(|(id, _)| *id == duel.id).map(|(_, at)| *at);
        if foe.is_some() {
            duel.seen_at = now;
        }
        let mut say = |lines: &[String], name: &str, rng: &mut Rng| {
            if let Some(line) = rng.pick(lines) {
                voice.say(Speech::Say(line.replace("{name}", name)), now, rng);
            }
        };
        // How it ends.
        let away = matches!(duel.choice, Choice::Run | Choice::WalkAway) && duel.decided;
        let over = if foe.is_some_and(|foe| foe.health_percent == 0) {
            Some("they are dead")
        } else if safe {
            Some("safe from them")
        } else if away {
            match struck_at {
                _ if now - duel.seen_at > RUN_ON_SECONDS => Some("got away"),
                // Still about, but no blow for a good while.
                None if foe.is_some() => Some("they let go"),
                _ => None,
            }
        } else {
            let far = foe.is_none_or(|foe| foe.pos.distance(here) > OUT_OF_REACH);
            let quiet = struck_at.is_none_or(|at| now - at > LET_GO_SECONDS);
            (struck_at.is_none() || (far && quiet)).then_some("they let go")
        };
        if let Some(how) = over {
            if duel.decided {
                people.tell(format!("is done with {}: {how}", duel.name), now);
                if safe && foe.is_some() {
                    say(&eye.lines.why, &duel.name, rng);
                }
            }
            self.current = None;
            return Advice::default();
        }
        if now < duel.acts_at {
            return Advice::default();
        }
        if let Some(foe) = foe {
            let odds = odds(eye, foe, people);
            let fresh = match duel.choice {
                _ if !duel.decided => true,
                // They were asked to stop, and went on.
                Choice::Warn => duel.warned_at.is_some_and(|at| {
                    now - at > WARNING_SECONDS && struck_at.is_some_and(|blow| blow > at + WARNING_SECONDS / 2.0)
                }),
                _ => false,
            };
            let allowed = may_fight(&duel.name);
            let decision = if duel.decided && duel.choice == Choice::FightBack && !allowed {
                Some((Choice::WalkAway, "does not fight real players"))
            } else if duel.decided && duel.choice != Choice::Run && odds.ratio() * duel.misjudged < GOING_BADLY {
                Some((Choice::Run, "it goes badly"))
            } else if fresh {
                let nature = Nature { brave: eye.brave, fights_back: eye.temper.fights_back, may_fight: allowed };
                Some(decide(&odds, nature, duel.warned_at.is_some(), duel.misjudged, rng))
            } else {
                None
            };
            if let Some((choice, why)) = decision {
                (duel.choice, duel.decided) = (choice, true);
                let does = match choice {
                    Choice::Warn => "warns",
                    Choice::WalkAway => "walks away from",
                    Choice::Run => "runs from",
                    Choice::FightBack => "fights back against",
                };
                people.tell(format!("{does} {}: {why} ({})", duel.name, odds.in_words()), now);
                match choice {
                    Choice::Warn => {
                        duel.warned_at = Some(now);
                        say(&eye.lines.warn, &duel.name, rng);
                    }
                    Choice::Run => say(&eye.lines.help, &duel.name, rng),
                    _ => {}
                }
            }
        }
        match duel.choice {
            _ if !duel.decided => Advice::default(),
            Choice::Warn => Advice::default(),
            Choice::FightBack => Advice { fights: Some(duel.id), runs: false },
            Choice::Run | Choice::WalkAway => Advice { fights: None, runs: true },
        }
    }
}

/// How high somebody is, going by how much faster or slower than the bot they
/// walk. A spell that makes them faster makes them look higher.
fn level_of(world: &World, foe: &Creature) -> f64 {
    let mine = f64::from(world.stats.level);
    let my_speed = world.me().map_or(world.rules.walking.usual_speed, |me| me.speed);
    let faster = f64::from(foe.speed) - f64::from(my_speed);
    (mine + faster / f64::from(world.rules.walking.speed_per_level.max(1))).max(1.0)
}

fn odds(eye: &Eye, foe: &Creature, people: &People) -> Odds {
    let world = eye.world;
    let friend = |c: &&Creature| {
        c.kind == CreatureKind::Player
            && c.id != world.player_id
            && c.id != foe.id
            && !eye.attackers.iter().any(|(id, _)| *id == c.id)
            && people.standing(&c.name).score > 0.0
    };
    let here = world.pos.unwrap_or_default();
    Odds {
        my_level: f64::from(world.stats.level),
        my_health: super::reflexes::health_share(world),
        their_level: level_of(world, foe),
        their_health: f64::from(foe.health_percent) / 100.0,
        others: eye.monsters + eye.attackers.iter().filter(|(id, _)| *id != foe.id).count() as u32,
        friends: world.visible_creatures().filter(friend).count() as u32,
        armed: eye.armed,
        heals: eye.heals,
        to_safety: eye.knowledge.home(here).map(|home| home.distance(here)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVEN: Odds = Odds {
        my_level: 50.0,
        my_health: 1.0,
        their_level: 50.0,
        their_health: 1.0,
        others: 0,
        friends: 0,
        armed: true,
        heals: true,
        to_safety: Some(20),
    };
    const CALM: Nature = Nature { brave: 0.5, fights_back: 0.3, may_fight: true };

    /// How often of a thousand each choice is made: warn, walk away, run, fight.
    fn choices(odds: Odds, nature: Nature, warned: bool) -> [u32; 4] {
        let mut rng = Rng::seeded(5);
        let mut counts = [0; 4];
        for _ in 0..1000 {
            let misjudged = rng.range(0.8, 1.25);
            counts[decide(&odds, nature, warned, misjudged, &mut rng).0 as usize] += 1;
        }
        counts
    }

    #[test]
    fn against_somebody_much_stronger_everybody_runs() {
        let odds = Odds { their_level: 120.0, ..EVEN };
        let killer = Nature { brave: 1.0, fights_back: 1.0, may_fight: true };
        assert_eq!(choices(odds, killer, false), [0, 0, 1000, 0]);
        // With no weapon even a weaker one is too much.
        assert_eq!(choices(Odds { armed: false, their_level: 45.0, ..EVEN }, killer, true)[2], 1000);
    }

    #[test]
    fn against_an_equal_most_warn_first_and_not_all_decide_alike() {
        let [warn, away, run, fight] = choices(EVEN, CALM, false);
        assert!(warn > 600 && run == 0 && away > 50 && fight > 30, "{warn} {away} {run} {fight}");
        let [warn, away, _, fight] = choices(EVEN, CALM, true);
        assert!(warn == 0 && away > fight && fight > 200, "{away} {fight}");
        let brave = Nature { brave: 1.0, fights_back: 0.9, may_fight: true };
        assert!(choices(EVEN, brave, true)[3] > 900);
    }

    #[test]
    fn who_may_not_be_fought_never_is() {
        for warned in [false, true] {
            let nature = Nature { brave: 1.0, fights_back: 1.0, may_fight: false };
            assert_eq!(choices(Odds { their_level: 5.0, ..EVEN }, nature, warned)[3], 0);
        }
    }

    #[test]
    fn friends_help_the_odds_and_more_attackers_spoil_them() {
        let even = EVEN.ratio();
        assert!(Odds { friends: 1, ..EVEN }.ratio() > even * 1.4);
        assert!(Odds { others: 1, ..EVEN }.ratio() < even * 0.7);
        assert!(Odds { my_health: 0.3, ..EVEN }.ratio() < HOPELESS);
    }
}
