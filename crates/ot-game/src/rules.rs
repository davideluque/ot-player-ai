//! The rules of one game: what is the same for everybody who plays on one server
//! and differs from one server to the next. How fast one walks, how long a fight
//! lasts, how much a pile holds, what one says to an NPC and what the server
//! writes back. Nothing here says which server; a profile fills one in and hands
//! it to whoever plays.

use crate::deed::Speech;
use crate::sight::Sight;

/// Everything a player has to know about the game it is in, beyond what it sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    pub sight: Sight,
    pub walking: Walking,
    pub fights: Fights,
    pub mending: Mending,
    pub things: Things,
    pub depot: Option<Depot>,
    /// Whether a player can keep a list of people and see when they are online.
    pub watchlist: bool,
    /// What a player reads who looks at another one, where that tells their level.
    pub looks: Option<Looks>,
    pub locate: Option<&'static Locate>,
    pub talk: Talk,
    pub words: Words,
    pub lines: Lines,
    pub characters: Characters,
    /// What a usual character of each level can do and bear, for each way to fight.
    pub fighters: &'static [Fighter],
    /// The towns of this server's map that a bot can live in: those with a
    /// depot, a bank, shops, something to hunt and a boat that leads back.
    /// Empty where the bots keep to one town.
    pub cities: &'static [&'static str],
    pub beginners: Option<Beginners>,
    /// When the server restarts every day, as hour and minute in UTC, if it does.
    pub daily_restart: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Looks {
    /// What a creature on the ground is called when it is looked at.
    pub creature: u16,
    /// Stand before the name and between the name and the level: "You see Ana (Level 8)."
    pub before_name: &'static str,
    pub before_level: &'static str,
}

impl Looks {
    pub fn read<'a>(&self, text: &'a str) -> Option<(&'a str, u16)> {
        let (name, rest) = text.strip_prefix(self.before_name)?.split_once(self.before_level)?;
        Some((name, rest.split_once(')')?.0.parse().ok()?))
    }
}

/// The spell that gives a bearing to another player. Directions in Direction::ALL order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Locate {
    pub words: &'static str,
    pub level: u16,
    pub mana: u32,
    pub pause: f64,
    pub directions: [&'static str; 8],
    /// After the name, floor relative to here, nearest and furthest possible distance.
    pub answers: &'static [(&'static str, i8, u32, u32)],
}

/// The lockers on the map and the three containers a player opens in turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Depot {
    pub lockers: &'static [u16],
    pub windows: [u16; 3],
    pub anywhere: u8,
}

/// Where new characters start, and who sends them on to choose a vocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Beginners {
    pub town: &'static str,
    pub npc: &'static str,
    pub level: u16,
    /// The towns one is sent to, and how many of a hundred beginners choose each.
    pub towns: &'static [(&'static str, u32)],
}

impl Rules {
    /// How many seconds from `clock`, seconds since 1970, until the daily restart.
    pub fn restarts_after(&self, clock: f64) -> Option<f64> {
        const DAY: f64 = 86_400.0;
        let (hour, minute) = self.daily_restart?;
        Some((f64::from(hour * 3600 + minute * 60) - clock).rem_euclid(DAY))
    }

    /// The server's own day at `clock`, from one daily restart to the next, as a number.
    pub fn day(&self, clock: f64) -> Option<i64> {
        let (hour, minute) = self.daily_restart?;
        Some(((clock - f64::from(hour * 3600 + minute * 60)) / 86_400.0).floor() as i64)
    }
}

/// How long a step takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walking {
    /// A diagonal step takes as long as this many straight ones.
    pub diagonal_steps: u32,
    /// The speed of ground nobody knows the speed of (lower is faster).
    pub usual_ground: u16,
    /// The speed of a creature nobody knows the speed of: a new character's.
    pub usual_speed: u16,
    /// How a character's speed grows with its level.
    pub speeds: Speeds,
    /// The server takes a straight step for no shorter than this many thousandths
    /// of a second, or twice as many, or three times... 1 where it counts them all.
    pub step_beat_ms: u32,
}

/// How a character's speed grows with its level, without spells or boots.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Speeds {
    /// Every level adds this much.
    Steady(u16),
    /// Every level adds `each` to a number n, and the speed is
    /// `stretch * ln(n + shift) - less`: the higher the level, the less it adds.
    Slowing { each: f64, stretch: f64, shift: f64, less: f64 },
}

impl Speeds {
    /// How many levels lie between somebody of the speed `slow` and somebody of the
    /// speed `fast`; negative when it is the other way round.
    pub fn levels_between(&self, slow: u16, fast: u16) -> f64 {
        let levels = |speed: u16| match self {
            Speeds::Steady(each) => f64::from(speed) / f64::from((*each).max(1)),
            Speeds::Slowing { each, stretch, shift, less } => {
                (((f64::from(speed) + less) / stretch).exp() - shift) / each
            }
        };
        levels(fast) - levels(slow)
    }
}

impl Walking {
    /// Speed at this level without haste or equipment, from the speed at level one.
    pub fn speed_at(&self, level: u32) -> u16 {
        let first = f64::from(self.usual_speed);
        let gained = f64::from(level.saturating_sub(1));
        match self.speeds {
            Speeds::Steady(each) => (first + gained * f64::from(each)) as u16,
            Speeds::Slowing { each, stretch, less, .. } => {
                // Inverting the curve gives n + shift at level one.
                let start = ((first + less) / stretch).exp();
                (stretch * (start + gained * each).ln() - less).round() as u16
            }
        }
    }

    /// How many seconds a step onto ground of this speed takes a creature of
    /// this speed: the one divided by the other, and more for a diagonal step.
    pub fn step_seconds(&self, ground: u16, speed: u16, diagonal: bool) -> f64 {
        let exact = f64::from(ground) / f64::from(speed);
        let straight = if self.step_beat_ms > 1 {
            let beat = f64::from(self.step_beat_ms) / 1000.0;
            // A step that takes just so many beats must not become one more.
            (exact / beat - 1e-9).ceil() * beat
        } else {
            exact
        };
        straight * if diagonal { f64::from(self.diagonal_steps) } else { 1.0 }
    }
}

/// Fights, and what goes with them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fights {
    /// A fight lasts this many seconds after the last blow. Nobody can log out
    /// while it lasts.
    pub lasts_seconds: f64,
    /// A character whose connection is gone without a logout stays in the game
    /// about this many seconds.
    pub dropped_seconds: f64,
    /// Whoever logs in with such a character gets it as it stands there. Where this is
    /// not so, the login fails until the character is gone.
    pub hands_over: bool,
    /// One exchange of blows takes this many seconds.
    pub turn_seconds: f64,
    /// A potion can be drunk once in this many seconds.
    pub potion_seconds: f64,
    pub rune_range: (u16, u16),
    /// Told it is exhausted, a character can do nothing of the kind for this
    /// many seconds.
    pub exhausted_seconds: f64,
    /// After one spell, the others of its kind cannot be cast for at least
    /// this many thousandths of a second, whatever the spell itself says.
    pub least_spell_pause_ms: u32,
    /// Spells are ready again this many times sooner than the server's data
    /// files say.
    pub spells_sooner: f64,
    /// First word of attack spells that keep hurting their target after they land.
    pub lasting_spell_word: Option<&'static str>,
    /// A fighter takes this many times as much off a monster each second as in
    /// the plain game. Better too little than too much: by this a bot judges which
    /// monsters are not too hard for it.
    pub hits_harder: f64,
    /// Killed monsters return this many times faster than the map says.
    pub respawn_rate: f64,
}

impl Fights {
    /// How many seconds a spell needs to be ready again that says so many
    /// thousandths of a second.
    pub fn spell_seconds(&self, ms: u32) -> f64 {
        f64::from(ms) / 1000.0 / self.spells_sooner
    }

    /// The same for the others of its kind.
    pub fn group_seconds(&self, ms: u32) -> f64 {
        self.spell_seconds(ms).max(f64::from(self.least_spell_pause_ms) / 1000.0)
    }
}

/// What brings health and mana back, and what does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mending {
    /// Whether health and mana come back to one who has not eaten.
    pub without_food: bool,
    /// Whether they come back to one who stands in a protection zone.
    pub in_safe_places: bool,
}

/// What can be done with the things of the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Things {
    /// A pile of things of one kind holds at most this many.
    pub pile: u32,
    /// One deal at a shop moves at most this many of a thing.
    pub deal: u32,
    /// The coins by name, in small letters, and what each is worth in gold.
    pub coins: &'static [(&'static str, u32)],
    /// Name endings for empty flasks and for supplies kept even by bots that cannot use them.
    pub flasks: &'static [&'static str],
    pub supplies: &'static [&'static str],
    /// A word in the name of what is worn on a finger or round the neck.
    pub trinkets: &'static [&'static str],
    /// How the name of what a creature leaves behind when it dies begins, in
    /// small letters.
    pub body_names: &'static [&'static str],
    /// What the body of a player is called, in small letters.
    pub player_bodies: &'static [&'static str],
    /// A player can have this many containers open. They are numbered from 0.
    pub containers: u8,
    /// From this many tiles off a thing can be used, opened or picked up.
    pub reach: u32,
    /// A body belongs to its killer for a while; this many seconds after the
    /// kill anybody may open it. It is what a player who waits for somebody
    /// else's body counts, a little more than the server's own time, which
    /// nobody has written down.
    pub body_owner_seconds: f64,
    /// Whether a full pile of coins, used with itself, becomes one coin of the
    /// next kind.
    pub coins_change: bool,
}

impl Things {
    /// What one coin of this name (in small letters) is worth in gold; 0 for
    /// what is no coin.
    pub fn coin(&self, name: &str) -> u32 {
        self.coins.iter().find(|(coin, _)| *coin == name).map_or(0, |(_, worth)| *worth)
    }

    /// Whether a thing of this name (in small letters) is called a body.
    pub fn names_a_body(&self, name: &str) -> bool {
        self.body_names.iter().any(|start| name.starts_with(start))
    }

    /// Whether a thing of this name (in small letters) is what is left of a player.
    pub fn is_a_players_body(&self, name: &str) -> bool {
        self.player_bodies.contains(&name)
    }
}

/// How far a word carries, and how much of it the server lets through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Talk {
    /// Public chat, if any: channel number and first level allowed to speak.
    pub public: Option<(u16, u16)>,
    /// An NPC hears a player from at most this many tiles.
    pub npc_hears: u32,
    /// The server drops a line longer than this many characters.
    pub longest_line: usize,
    /// The server mutes a player who says more than this many lines quickly...
    pub quick_lines: u32,
    /// ...which is faster than one in this many seconds.
    pub quick_seconds: f64,
}

/// What a player says to an NPC to get something done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Words {
    /// The greeting: an NPC listens to nobody who has not greeted it.
    pub greeting: &'static str,
    /// Whether the greeting is said aloud, for everybody near to hear.
    pub greeting_aloud: bool,
    /// Whether what follows the greeting is said to the NPC alone.
    pub rest_in_private: bool,
    /// Asks a shopkeeper for its shop window.
    pub trade: &'static str,
    /// Ends the talk.
    pub farewell: &'static str,
    /// Asks a banker what the account holds.
    pub balance: &'static str,
    /// Puts gold into the account: this word, a space, and how much.
    pub deposit: &'static str,
    /// Confirms what the NPC asks back.
    pub yes: &'static str,
}

impl Words {
    /// The greeting, said the way it is said here.
    pub fn greet(&self) -> Speech {
        self.greet_with(self.greeting)
    }

    pub fn greet_with(&self, greeting: &str) -> Speech {
        if self.greeting_aloud {
            Speech::Say(greeting.into())
        } else {
            Speech::ToNpc(greeting.into())
        }
    }

    /// Something said to an NPC that has been greeted, the way it is said here.
    pub fn to_npc(&self, text: impl Into<String>) -> Speech {
        if self.rest_in_private {
            Speech::ToNpc(text.into())
        } else {
            Speech::Say(text.into())
        }
    }

    /// The words that put this much gold into the account.
    pub fn deposit_of(&self, amount: u32) -> String {
        format!("{} {amount}", self.deposit)
    }
}

/// Lines the server or its NPCs write that a player acts on. Whoever reads
/// them says how: at the start of a line or anywhere in it, in the server's
/// letters or in small ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lines {
    /// One of these stands between who lost health and who struck, in the line about a
    /// blow: "You lose 12 hitpoints due to an attack by Ana."
    pub blow_by: &'static [&'static str],
    /// Stands after that line when no blow of theirs did it: it came back from their armour.
    pub blow_came_back: &'static str,
    /// Follows the one who was struck in that line: "You lose", "A rat loses".
    pub blow_lost: &'static str,
    /// The full verb for another creature, and the units of health loss (not mana).
    pub other_lost: &'static str,
    pub hitpoints: &'static [&'static str],
    /// What the server calls the player in a line about the player itself.
    pub you: &'static str,
    /// The whole line for one who eats and can eat no more.
    pub full: &'static str,
    /// How the line about a potion being drunk begins, in small letters.
    pub using: &'static str,
    /// How the lines begin that say a spell or potion did its work, in small letters.
    pub remedy_worked: &'static [&'static str],
    /// How the line begins that says somebody else healed the player, up to their
    /// name, and what follows the name: "You were healed by Ana for 50 hitpoints."
    pub healed_by: &'static str,
    pub healed_for: &'static str,
    /// Found in the line that says it is too soon for another, in small letters.
    pub too_soon: &'static str,
    /// Found in the lines that refuse a spell or potion for a reason that
    /// waiting a moment will not change, in small letters.
    pub lasting_refusals: &'static [&'static str],
    pub already_promoted: Option<&'static str>,
    /// Whoever was asked to trade reads this too when the other one calls it off.
    pub trade_cancelled: &'static str,
    /// Stands before the amount in a banker's line about what the account holds...
    pub balance_is: &'static str,
    /// ...sometimes with this between the two.
    pub balance_now: &'static str,
    /// Stands before the amount in a banker's line about gold paid in.
    pub deposited: &'static str,
    /// Stands before the amount in a banker's line about gold taken out.
    pub withdrawn: &'static str,
    /// Found in the lines that refuse a login for a reason that trying again
    /// will not change, in small letters.
    pub final_refusals: &'static [&'static str],
    /// What stands before the number of minutes when the server tells everybody
    /// that it will throw them out.
    pub going_down: &'static [&'static str],
}

impl Lines {
    /// In how many minutes the server restarts, if this line says that it will.
    pub fn restarts_in(&self, line: &str) -> Option<u32> {
        // From its first word on: what somebody wrote on a sheet of paper is not meant.
        let mut after = self.going_down.iter().find_map(|start| line.strip_prefix(start))?.split_whitespace();
        let minutes = after.next()?.parse().ok().filter(|minutes| *minutes <= 60)?;
        after.next()?.starts_with("minute").then_some(minutes)
    }
}

/// What a character fights with by choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FightsWith {
    /// Something for fighting next to the foe.
    Melee,
    /// Something shot or thrown.
    Distance,
    /// A wand or a rod.
    Wand,
}

/// A usual character who fights in one way, in the gear such a character has: by
/// this a bot judges how strong one must be for a place. Better too weak than too
/// strong.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fighter {
    pub with: FightsWith,
    /// Full health at `FIRST_LEVEL`, and what every level adds.
    pub health: (u32, u32),
    /// What it takes off a monster each second: at some levels, rising evenly
    /// between two of them, and the same after the last.
    pub cuts: &'static [(u32, f64)],
    /// The share of a monster's blows from the next tile that gets through: armour
    /// and a shield stop some, and who fights from afar is not always reached.
    pub let_through: f64,
    /// What it gets back in a fight by healing itself, however long that lasts, as a
    /// share of its full health, at some levels like `cuts`: no more than its mana
    /// pays for in one fight after another. Empty leaves healing out of the reckoning.
    pub mends: &'static [(u32, f64)],
}

/// The level a character has when it comes to the world of the grown.
pub const FIRST_LEVEL: u32 = 8;

impl Fighter {
    pub fn health_at(&self, level: u32) -> f64 {
        f64::from(self.health.0 + self.health.1 * level.saturating_sub(FIRST_LEVEL))
    }

    pub fn cut_at(&self, level: u32) -> f64 {
        at_level(self.cuts, level)
    }

    pub fn mends_at(&self, level: u32) -> f64 {
        at_level(self.mends, level)
    }
}

fn at_level(known: &[(u32, f64)], level: u32) -> f64 {
    let after = known.iter().position(|(at, _)| *at > level).unwrap_or(known.len());
    match (after.checked_sub(1).map(|i| known[i]), known.get(after).copied()) {
        (Some((from, low)), Some((to, high))) => low + (high - low) * f64::from(level - from) / f64::from(to - from),
        (Some((_, value)), None) | (None, Some((_, value))) => value,
        (None, None) => 0.0,
    }
}

/// What kinds of character there are, and how they can look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Characters {
    /// The vocations by name, in small letters, and what each fights with by choice.
    pub vocations: &'static [(&'static str, FightsWith)],
    /// The colours of clothes are numbered 0 to this.
    pub last_colour: u8,
}

/// A beginner has no vocation yet. An empty name means the vocation is unknown.
pub const NO_VOCATION: &str = "none";

impl Characters {
    /// What a character of this vocation (in small letters) fights with by choice.
    pub fn fights_with(&self, vocation: &str) -> Option<FightsWith> {
        if vocation == NO_VOCATION {
            return Some(FightsWith::Melee);
        }
        self.vocations.iter().find(|(name, _)| *name == vocation).map(|(_, with)| *with)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXACT: Walking =
        Walking { diagonal_steps: 3, usual_ground: 150, usual_speed: 220, speeds: Speeds::Steady(2), step_beat_ms: 1 };

    #[test]
    fn a_step_takes_whole_beats_where_the_server_counts_so() {
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} is not {b}");
        close(EXACT.step_seconds(150, 220, false), 150.0 / 220.0);
        let beats = Walking { step_beat_ms: 50, ..EXACT };
        close(beats.step_seconds(150, 481, false), 0.35); // 312 ms
        close(beats.step_seconds(150, 481, true), 1.05);
        close(beats.step_seconds(150, 500, false), 0.3); // 300 ms: six beats, not seven
    }

    #[test]
    fn a_fighter_grows_evenly_between_two_known_levels() {
        let fighter = Fighter {
            with: FightsWith::Melee,
            health: (185, 15),
            cuts: &[(8, 10.0), (20, 34.0), (50, 40.0)],
            let_through: 0.5,
            mends: &[],
        };
        assert_eq!((fighter.health_at(8), fighter.health_at(20), fighter.health_at(1)), (185.0, 365.0, 185.0));
        let cuts = [1, 8, 14, 20, 35, 50, 300].map(|level| fighter.cut_at(level));
        assert_eq!(cuts, [10.0, 10.0, 22.0, 34.0, 37.0, 40.0, 40.0]);
        assert_eq!(fighter.mends_at(20), 0.0, "nothing is said of its healing");
        assert_eq!(Fighter { mends: &[(20, 0.25), (50, 0.75)], ..fighter }.mends_at(35), 0.5);
    }

    #[test]
    fn a_speed_tells_the_level() {
        assert_eq!(EXACT.speed_at(41), 300);
        assert_eq!(Speeds::Steady(2).levels_between(220, 230), 5.0);
        let slowing = Speeds::Slowing { each: 1.0, stretch: 857.36, shift: 261.29, less: 4795.01 };
        let speed = |level: f64| (857.36 * (209.0 + level + 261.29).ln() - 4795.01).round() as u16;
        assert_eq!((speed(1.0), speed(60.0)), (482, 584));
        let between = slowing.levels_between(speed(8.0), speed(60.0));
        assert!((between - 52.0).abs() < 1.0, "{between}");
        // Where a level adds only half as much, the same speeds are twice as many levels apart.
        let slower = Speeds::Slowing { each: 0.5, stretch: 857.36, shift: 261.29, less: 4795.01 };
        let walking = Walking { speeds: slower, usual_speed: speed(1.0), ..EXACT };
        assert!(walking.speed_at(119).abs_diff(speed(60.0)) <= 1, "the starting speed was rounded");
        assert!((slower.levels_between(speed(8.0), speed(60.0)) - 2.0 * between).abs() < 1e-6);
    }
}
