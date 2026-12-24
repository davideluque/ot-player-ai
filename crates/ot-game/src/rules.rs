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
    pub talk: Talk,
    pub words: Words,
    pub lines: Lines,
    pub characters: Characters,
}

/// How long a step takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Walking {
    /// A diagonal step takes as long as this many straight ones.
    pub diagonal_steps: u32,
    /// The speed of ground nobody knows the speed of (lower is faster).
    pub usual_ground: u16,
    /// The speed of a creature nobody knows the speed of: a new character's.
    pub usual_speed: u16,
    /// How much faster every level makes a character.
    pub speed_per_level: u16,
}

impl Walking {
    /// How many seconds a step onto ground of this speed takes a creature of
    /// this speed: the one divided by the other, and more for a diagonal step.
    pub fn step_seconds(&self, ground: u16, speed: u16, diagonal: bool) -> f64 {
        f64::from(ground) / f64::from(speed) * if diagonal { f64::from(self.diagonal_steps) } else { 1.0 }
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
    /// One exchange of blows takes this many seconds.
    pub turn_seconds: f64,
    /// A potion can be drunk once in this many seconds.
    pub potion_seconds: f64,
    /// Told it is exhausted, a character can do nothing of the kind for this
    /// many seconds.
    pub exhausted_seconds: f64,
    /// After one spell, the others of its kind cannot be cast for at least
    /// this many thousandths of a second, whatever the spell itself says.
    pub least_spell_pause_ms: u32,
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
    /// How the name of what a creature leaves behind when it dies begins, in
    /// small letters.
    pub body_names: &'static [&'static str],
    /// A player can have this many containers open. They are numbered from 0.
    pub containers: u8,
    /// From this many tiles off a thing can be used, opened or picked up.
    pub reach: u32,
    /// A body belongs to its killer for a while; this many seconds after the
    /// kill anybody may open it. It is what a player who waits for somebody
    /// else's body counts, a little more than the server's own time, which
    /// nobody has written down.
    pub body_owner_seconds: f64,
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
}

/// How far a word carries, and how much of it the server lets through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Talk {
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
        if self.greeting_aloud {
            Speech::Say(self.greeting.into())
        } else {
            Speech::ToNpc(self.greeting.into())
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
    /// Stands between who lost health and who struck, in the line about a blow:
    /// "You lose 12 hitpoints due to an attack by Ana."
    pub blow_by: &'static str,
    /// Follows the one who was struck in that line: "You lose", "A rat loses".
    pub blow_lost: &'static str,
    /// What the server calls the player in a line about the player itself.
    pub you: &'static str,
    /// The whole line for one who eats and can eat no more.
    pub full: &'static str,
    /// How the line about a potion being drunk begins, in small letters.
    pub using: &'static str,
    /// How the lines begin that say a spell or potion did its work, in small letters.
    pub remedy_worked: &'static [&'static str],
    /// Found in the line that says it is too soon for another, in small letters.
    pub too_soon: &'static str,
    /// Found in the lines that refuse a spell or potion for a reason that
    /// waiting a moment will not change, in small letters.
    pub lasting_refusals: &'static [&'static str],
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

/// What kinds of character there are, and how they can look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Characters {
    /// The vocations by name, in small letters, and what each fights with by choice.
    pub vocations: &'static [(&'static str, FightsWith)],
    /// The colours of clothes are numbered 0 to this.
    pub last_colour: u8,
}

impl Characters {
    /// What a character of this vocation (in small letters) fights with by choice.
    pub fn fights_with(&self, vocation: &str) -> Option<FightsWith> {
        self.vocations.iter().find(|(name, _)| *name == vocation).map(|(_, with)| *with)
    }
}
