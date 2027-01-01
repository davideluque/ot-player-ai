//! A profile says which game the bots play: which version of the wire the
//! server speaks, which reader understands the server's data files, and by
//! which rules the game goes there. `profile` under `[server]` in config.toml
//! names one. This is the only part of the program that knows the versions and
//! the servers by name; everything else speaks of creatures, items and what
//! happens to them.

use anyhow::{bail, Result};
use ot_data::Reader;
use ot_game::rules::{
    Beginners, Characters, Fighter, Fights, FightsWith, Lines, Mending, Speeds, Talk, Things, Walking, Words,
};
use ot_game::{Rules, Wire};

/// The profile of a config.toml that names none: the server the bots grew up on.
pub const DEFAULT: &str = "tfs-860";

#[derive(Clone, Copy, Debug)]
pub struct Profile {
    pub name: &'static str,
    /// The version of the wire, as its module names it.
    pub wire: &'static str,
    /// The reader of the server's data files, as its module names it.
    pub data: &'static str,
    new_wire: fn() -> Box<dyn Wire>,
    new_reader: fn() -> Box<dyn Reader>,
    knows_key: fn(&str) -> bool,
    rules: &'static Rules,
}

/// Every profile there is.
pub const PROFILES: &[Profile] = &[
    Profile {
        name: "tfs-860",
        wire: ot_protocol::v860::VERSION,
        data: ot_data::tfs::NAME,
        new_wire: || Box::new(ot_protocol::v860::V860::new()),
        new_reader: || Box::new(ot_data::tfs::Tfs),
        knows_key: ot_protocol::v860::V860::knows_key,
        rules: &TFS_860,
    },
    Profile {
        name: "canary-860",
        wire: ot_protocol::v860::VERSION_CANARY,
        data: ot_data::canary::NAME,
        new_wire: || Box::new(ot_protocol::v860::V860::of(ot_protocol::game::Dialect::Canary)),
        new_reader: || Box::new(ot_data::canary::Canary),
        knows_key: ot_protocol::v860::V860::knows_key,
        rules: &CANARY_860,
    },
];

/// The rules of the server the bots grew up on. Every number and every text is
/// what the bots have taken that server to go by from the start; to change one
/// is to say the server works differently.
const TFS_860: Rules = Rules {
    watchlist: true,
    looks: None,
    locate: None,
    depot: None,
    beginners: None,
    daily_restart: None,
    // The wire reads map descriptions by the same numbers: the two cannot disagree.
    sight: ot_protocol::v860::SIGHT,
    walking: Walking {
        diagonal_steps: 3,
        usual_ground: 150,
        usual_speed: 220,
        speeds: Speeds::Steady(2),
        step_beat_ms: 1,
    },
    fights: Fights {
        lasts_seconds: 60.0,
        dropped_seconds: 60.0,
        // Nobody has tried.
        hands_over: false,
        turn_seconds: 2.0,
        potion_seconds: 1.0,
        rune_range: (7, 5),
        exhausted_seconds: 1.0,
        least_spell_pause_ms: 1000,
        spells_sooner: 1.0,
        lasting_spell_word: Some("utori"),
        hits_harder: 1.0,
        respawn_rate: 1.0,
    },
    mending: Mending { without_food: false, in_safe_places: false },
    things: Things {
        pile: 100,
        deal: 100,
        coins: &[("gold coin", 1), ("platinum coin", 100), ("crystal coin", 10_000)],
        flasks: &["empty flask", "potion flask", "vial"],
        supplies: &["potion", "rune"],
        trinkets: &["ring", "amulet", "necklace"],
        body_names: &["dead ", "slain ", "remains of "],
        player_bodies: &["dead human"],
        containers: 16,
        reach: 1,
        body_owner_seconds: 12.0,
        // Nobody has tried.
        coins_change: false,
    },
    talk: Talk { public: None, npc_hears: 3, longest_line: 255, quick_lines: 4, quick_seconds: 1.5 },
    words: Words {
        greeting: "hi",
        greeting_aloud: true,
        rest_in_private: true,
        trade: "trade",
        farewell: "bye",
        balance: "balance",
        deposit: "deposit",
        yes: "yes",
    },
    lines: Lines {
        blow_by: &[" due to an attack by "],
        blow_came_back: "(damage reflection)",
        blow_lost: " lose",
        other_lost: " loses",
        hitpoints: &["hitpoint", "hitpoints"],
        you: "You",
        full: "You are full.",
        using: "using ",
        remedy_worked: &["you healed", "you gained"],
        healed_by: "You were healed by ",
        healed_for: " for ",
        too_soon: "exhausted",
        lasting_refusals: &[
            "vocation",
            "not possible",
            "level",
            "learn",
            "premium",
            "cannot use",
            "can not use",
            "soul",
        ],
        already_promoted: None,
        trade_cancelled: "Trade cancelled.",
        balance_is: "account balance is",
        balance_now: "now ",
        deposited: "You have deposited",
        withdrawn: "You have withdrawn",
        final_refusals: &["not correct", "banished", "banned", "namelock", "only clients with protocol"],
        going_down: &["Server is saving game in ", "Server is shutting down in "],
    },
    characters: Characters {
        vocations: &[
            ("knight", FightsWith::Melee),
            ("paladin", FightsWith::Distance),
            ("sorcerer", FightsWith::Wand),
            ("druid", FightsWith::Wand),
        ],
        last_colour: 132,
    },
    // The plain game: about what a character's health lets one guess.
    fighters: &[
        Fighter {
            with: FightsWith::Melee,
            health: (185, 15),
            cuts: &[(8, 9.0), (20, 18.0), (50, 40.0), (100, 78.0)],
            let_through: 0.55,
            mends: &[],
        },
        Fighter {
            with: FightsWith::Distance,
            health: (185, 10),
            cuts: &[(8, 9.0), (20, 15.0), (50, 30.0), (100, 55.0)],
            let_through: 0.7,
            mends: &[],
        },
        Fighter {
            with: FightsWith::Wand,
            health: (185, 5),
            cuts: &[(8, 9.0), (20, 12.0), (50, 20.0), (100, 32.0)],
            let_through: 0.8,
            mends: &[],
        },
    ],
    cities: &[],
};

/// The rules of Canary with the 8.60 port that Ardora's branch has. What it shares
/// with the first server is said there; what differs was read in its files.
const CANARY_860: Rules = Rules {
    // "You see Ana (Level 55). She is a sorcerer."
    looks: Some(ot_game::rules::Looks { creature: 99, before_name: "You see ", before_level: " (Level " }),
    locate: Some(&ot_game::rules::Locate {
        words: "exiva",
        level: 8,
        mana: 20,
        pause: 2.0,
        directions: ["north", "east", "south", "west", "north-east", "south-east", "south-west", "north-west"],
        answers: &[
            (" is standing next to you", 0, 0, 4),
            (" is below you", 1, 0, 4),
            (" is above you", -1, 0, 4),
            (" is to the ", 0, 5, 100),
            (" is on a lower level to the ", 1, 5, 100),
            (" is on a higher level to the ", -1, 5, 100),
            (" is far to the ", 0, 101, 274),
            (" is very far to the ", 0, 275, u32::MAX),
        ],
    }),
    depot: Some(ot_game::rules::Depot {
        lockers: &[3497, 3498, 3499, 3500],
        windows: [3497, 3502, 22797],
        anywhere: 255,
    }),
    beginners: Some(Beginners {
        town: "Rookgaard",
        npc: "The Oracle",
        level: 8,
        towns: &[("Thais", 60), ("Carlin", 20), ("Venore", 20)],
    }),
    daily_restart: Some((6, 5)),
    // Left out: towns no boat leads back from without a quest done first, and
    // those with nothing around them a bot could hunt.
    cities: &[
        "Thais",
        "Carlin",
        "Venore",
        "Ab'Dendriel",
        "Edron",
        "Port Hope",
        "Liberty Bay",
        "Ankrahmun",
        "Svargrond",
    ],
    walking: Walking {
        // Level 1 walks at 773, and it takes two levels to add what one used to.
        usual_speed: 773,
        speeds: Speeds::Slowing { each: 0.5, stretch: 857.36, shift: 261.29, less: 4795.01 },
        step_beat_ms: 50,
        ..TFS_860.walking
    },
    // The owner made the game faster (`pace.lua` on the server): a blow every 0.8 s,
    // and harder ones, but only against monsters. Going by that file a fighter
    // takes at least five times as much off a monster at level 20 as in the plain
    // game, and nearly four times at level 100; the bots count on less.
    // A character that lost its connection is handed over at once: tried on a copy of
    // the server, with bots cut off in a fight.
    fights: Fights {
        hands_over: true,
        turn_seconds: 0.8,
        spells_sooner: 2.0,
        hits_harder: 2.5,
        respawn_rate: 3.0,
        ..TFS_860.fights
    },
    // Reckoned from `pace.lua` for the plain gear the bots wear, and then halved for
    // armour, misses and walking up to the next one. Healing is reckoned from the
    // server's formulas: the bots count on a third of what the best spell gives them
    // for half their mana, and a mage on even less. Potions are extra.
    fighters: &[
        Fighter {
            with: FightsWith::Melee,
            health: (185, 15),
            cuts: &[(8, 27.0), (20, 80.0), (50, 140.0), (80, 175.0), (150, 230.0)],
            let_through: 0.55,
            mends: &[(8, 0.08), (50, 0.12)],
        },
        Fighter {
            with: FightsWith::Distance,
            health: (185, 10),
            cuts: &[(8, 28.0), (20, 75.0), (50, 135.0), (80, 165.0), (150, 220.0)],
            let_through: 0.7,
            mends: &[(8, 0.06), (20, 0.09), (50, 0.26)],
        },
        Fighter {
            with: FightsWith::Wand,
            health: (185, 5),
            cuts: &[(8, 30.0), (20, 65.0), (50, 120.0), (80, 140.0), (150, 180.0)],
            let_through: 0.8,
            mends: &[(8, 0.06), (20, 0.6), (50, 1.2)],
        },
    ],
    // A plain use is refused there.
    things: Things { coins_change: true, ..TFS_860.things },
    // Without food a little comes back too, too little to wait for.
    mending: Mending { without_food: false, in_safe_places: false },
    talk: Talk { public: Some((3, 2)), npc_hears: 4, ..TFS_860.talk },
    lines: Lines {
        blow_by: &[" due to an attack by ", " due to a critical attack by "],
        remedy_worked: &["you heal yourself", "you were healed"],
        already_promoted: Some("You are already promoted!"),
        // "Alright, we have added the amount of 100 gold to your balance."
        deposited: "we have added the amount of",
        // "Here you are, 100 gold."
        withdrawn: "Here you are,",
        final_refusals: &["not correct", "has been banned", "permanently banned", "namelock"],
        // "Ardora restarts in 5 minutes. Please find a safe place.", or in its older words
        // "Server is saving the game in 5 minute(s). Please logout."
        going_down: &["Ardora restarts in ", "Server is saving the game in "],
        ..TFS_860.lines
    },
    ..TFS_860
};

impl Profile {
    pub fn named(name: &str) -> Result<Profile> {
        match PROFILES.iter().find(|profile| profile.name == name) {
            Some(profile) => Ok(*profile),
            None => {
                let known: Vec<&str> = PROFILES.iter().map(|profile| profile.name).collect();
                bail!("no profile named \"{name}\"; there is: {}", known.join(", "))
            }
        }
    }

    /// A fresh wire for one connection.
    pub fn wire(&self) -> Box<dyn Wire> {
        (self.new_wire)()
    }

    /// The reader for the server's data files.
    pub fn reader(&self) -> Box<dyn Reader> {
        (self.new_reader)()
    }

    /// Whether the server's public key from the config is one this version can use.
    pub fn knows_key(&self, server_key: &str) -> bool {
        (self.knows_key)(server_key)
    }

    /// The same game by other rules.
    #[cfg(test)]
    pub(crate) fn by(self, rules: &'static Rules) -> Profile {
        Profile { rules, ..self }
    }

    /// The rules the game goes by there.
    pub fn rules(&self) -> &'static Rules {
        self.rules
    }
}

impl Default for Profile {
    fn default() -> Self {
        PROFILES[0]
    }
}

/// The rules the tests play by: those of the default profile.
#[cfg(test)]
pub(crate) fn rules() -> &'static Rules {
    Profile::default().rules()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ot_game::Sight;

    #[test]
    fn locating_a_player_matches_the_whole_name_then_the_whole_answer() {
        use crate::brain::skull_hunt::tracking::{bearing, Bearing};
        use ot_game::Direction::*;
        let spell = CANARY_860.locate.unwrap();
        let name = "Who is to the East";
        let read = |tail: &str| bearing(spell, name, &format!("{name} is {tail}."));
        for (tail, floor) in [("standing next to you", 0), ("above you", -1), ("below you", 1)] {
            assert_eq!(read(tail), Some(Bearing(None, floor, 0, 4)));
        }
        for (text, dir) in [
            ("north", North),
            ("north-east", NorthEast),
            ("east", East),
            ("south-east", SouthEast),
            ("south", South),
            ("south-west", SouthWest),
            ("west", West),
            ("north-west", NorthWest),
        ] {
            for (prefix, floor, min, max) in [
                ("to the", 0, 5, 100),
                ("on a lower level to the", 1, 5, 100),
                ("on a higher level to the", -1, 5, 100),
                ("far to the", 0, 101, 274),
                ("very far to the", 0, 275, u32::MAX),
            ] {
                assert_eq!(read(&format!("{prefix} {text}")), Some(Bearing(Some(dir), floor, min, max)));
            }
        }
        for text in ["Ana is to the west.", "Ana is above you", "Ann is below you."] {
            assert_eq!(bearing(spell, "An", text), None);
        }
        assert_eq!(read("to the east behind you"), None);
        assert_eq!(read("very far to the "), None);
        assert_eq!(bearing(spell, "Ana", "Ana is below you"), Some(Bearing(None, 1, 0, 4)));
    }

    #[test]
    fn the_rules_of_the_default_profile_are_the_ones_the_bots_have_always_played_by() {
        // Written out a second time on purpose: whoever changes a rule of this
        // server changes it here too, and so says that it was meant.
        let expected = Rules {
            watchlist: true,
            looks: None,
            locate: None,
            depot: None,
            beginners: None,
            daily_restart: None,
            cities: &[],
            sight: Sight { view_x: 8, view_y: 6, surface_floor: 7, deepest_floor: 15, tile_things: 10 },
            walking: Walking {
                diagonal_steps: 3,
                usual_ground: 150,
                usual_speed: 220,
                speeds: Speeds::Steady(2),
                step_beat_ms: 1,
            },
            fights: Fights {
                lasts_seconds: 60.0,
                dropped_seconds: 60.0,
                hands_over: false,
                turn_seconds: 2.0,
                potion_seconds: 1.0,
                rune_range: (7, 5),
                exhausted_seconds: 1.0,
                least_spell_pause_ms: 1000,
                spells_sooner: 1.0,
                lasting_spell_word: Some("utori"),
                hits_harder: 1.0,
                respawn_rate: 1.0,
            },
            mending: Mending { without_food: false, in_safe_places: false },
            things: Things {
                pile: 100,
                deal: 100,
                coins: &[("gold coin", 1), ("platinum coin", 100), ("crystal coin", 10_000)],
                flasks: &["empty flask", "potion flask", "vial"],
                supplies: &["potion", "rune"],
                trinkets: &["ring", "amulet", "necklace"],
                body_names: &["dead ", "slain ", "remains of "],
                player_bodies: &["dead human"],
                containers: 16,
                reach: 1,
                body_owner_seconds: 12.0,
                coins_change: false,
            },
            talk: Talk { public: None, npc_hears: 3, longest_line: 255, quick_lines: 4, quick_seconds: 1.5 },
            words: Words {
                greeting: "hi",
                greeting_aloud: true,
                rest_in_private: true,
                trade: "trade",
                farewell: "bye",
                balance: "balance",
                deposit: "deposit",
                yes: "yes",
            },
            lines: Lines {
                blow_by: &[" due to an attack by "],
                blow_came_back: "(damage reflection)",
                blow_lost: " lose",
                other_lost: " loses",
                hitpoints: &["hitpoint", "hitpoints"],
                you: "You",
                full: "You are full.",
                using: "using ",
                remedy_worked: &["you healed", "you gained"],
                healed_by: "You were healed by ",
                healed_for: " for ",
                too_soon: "exhausted",
                lasting_refusals: &[
                    "vocation",
                    "not possible",
                    "level",
                    "learn",
                    "premium",
                    "cannot use",
                    "can not use",
                    "soul",
                ],
                already_promoted: None,
                trade_cancelled: "Trade cancelled.",
                balance_is: "account balance is",
                balance_now: "now ",
                deposited: "You have deposited",
                withdrawn: "You have withdrawn",
                final_refusals: &["not correct", "banished", "banned", "namelock", "only clients with protocol"],
                going_down: &["Server is saving game in ", "Server is shutting down in "],
            },
            characters: Characters {
                vocations: &[
                    ("knight", FightsWith::Melee),
                    ("paladin", FightsWith::Distance),
                    ("sorcerer", FightsWith::Wand),
                    ("druid", FightsWith::Wand),
                ],
                last_colour: 132,
            },
            fighters: &[
                Fighter {
                    with: FightsWith::Melee,
                    health: (185, 15),
                    cuts: &[(8, 9.0), (20, 18.0), (50, 40.0), (100, 78.0)],
                    let_through: 0.55,
                    mends: &[],
                },
                Fighter {
                    with: FightsWith::Distance,
                    health: (185, 10),
                    cuts: &[(8, 9.0), (20, 15.0), (50, 30.0), (100, 55.0)],
                    let_through: 0.7,
                    mends: &[],
                },
                Fighter {
                    with: FightsWith::Wand,
                    health: (185, 5),
                    cuts: &[(8, 9.0), (20, 12.0), (50, 20.0), (100, 32.0)],
                    let_through: 0.8,
                    mends: &[],
                },
            ],
        };
        assert_eq!(*Profile::default().rules(), expected);
        assert_eq!(Profile::default().name, DEFAULT);
    }

    #[test]
    fn what_is_said_to_an_npc_goes_the_way_it_always_went() {
        use ot_game::deed::Speech;
        let words = rules().words;
        assert_eq!(words.greet(), Speech::Say("hi".into()));
        assert_eq!(words.to_npc(words.trade), Speech::ToNpc("trade".into()));
        assert_eq!(words.to_npc(words.deposit_of(230)), Speech::ToNpc("deposit 230".into()));
        assert_eq!(words.to_npc(words.farewell), Speech::ToNpc("bye".into()));
    }

    #[test]
    fn canary_differs_from_the_first_server_only_where_it_was_seen_to() {
        let (canary, first) = (Profile::named("canary-860").unwrap(), Profile::default());
        assert_eq!((canary.wire, canary.data), ("8.60-canary", "canary"));
        assert_eq!((canary.wire().version(), canary.reader().name()), (canary.wire, canary.data));
        let (its, ours) = (canary.rules(), first.rules());
        let start = its.beginners.unwrap();
        assert_eq!((start.town, start.npc, start.level), ("Rookgaard", "The Oracle", 8));
        assert_eq!(start.towns, [("Thais", 60), ("Carlin", 20), ("Venore", 20)]);
        assert_eq!((its.sight, its.words), (ours.sight, ours.words));
        assert_eq!(its.things, Things { coins_change: true, ..ours.things });
        let faster =
            Fights { turn_seconds: 0.8, spells_sooner: 2.0, hits_harder: 2.5, respawn_rate: 3.0, ..ours.fights };
        assert_eq!(its.fights, Fights { hands_over: true, ..faster });
        assert_eq!((its.fights.spell_seconds(4000), its.fights.group_seconds(1000)), (2.0, 1.0));
        assert_eq!((its.talk.npc_hears, its.walking.step_beat_ms), (4, 50));
        assert_eq!(its.characters, ours.characters);
        for (its, ours) in its.fighters.iter().zip(ours.fighters) {
            assert_eq!((its.with, its.health, its.let_through), (ours.with, ours.health, ours.let_through));
            assert!([8, 20, 50, 100].iter().all(|level| its.cut_at(*level) > 2.0 * ours.cut_at(*level)));
        }
    }

    #[test]
    fn the_daily_restart_comes_round_every_day() {
        let after = |name: &str, clock| Profile::named(name).unwrap().rules().restarts_after(clock);
        let day = 20_000.0 * 86_400.0;
        assert_eq!(after("canary-860", day + 6.0 * 3600.0), Some(300.0));
        assert_eq!(after("canary-860", day + 6.0 * 3600.0 + 301.0), Some(86_399.0));
        assert_eq!(after("tfs-860", day), None);
    }

    #[test]
    fn each_server_says_in_its_own_words_that_it_restarts() {
        let said = |name: &str, line: &str| Profile::named(name).unwrap().rules().lines.restarts_in(line);
        assert_eq!(said("tfs-860", "Server is saving game in 5 minute(s). Please logout."), Some(5));
        assert_eq!(said("canary-860", "Server is saving the game in 3 minute(s). Please logout."), Some(3));
        assert_eq!(said("canary-860", "Ardora restarts in 5 minutes. Please find a safe place."), Some(5));
        let last = "Ardora restarts in 1 minute. Please log out now. It will be back shortly.";
        assert_eq!(said("canary-860", last), Some(1));
        assert_eq!(said("canary-860", "Server is saving the game in a while."), None);
        assert_eq!(said("canary-860", "Ardora restarts in 5 seconds."), None);
        assert_eq!(said("canary-860", "You read: Ardora restarts in 5 minutes."), None);
        assert_eq!(said("canary-860", "You see a server."), None);
    }
}
