//! The danger map: how strong one must be for each hunting ground.
//!
//! Every ground gets one number for each way to fight, alone and in a party: the
//! level from which a usual character is up to it. It comes from what the server's
//! files say of the monsters and from what the rules say of the characters, so it
//! fits the pace of the game that is played there.

use crate::knowledge::{Ground, Knowledge, AT_ONCE};
use ot_data::monsters::Monster;
use ot_game::rules::{Fighter, FightsWith, FIRST_LEVEL};
use ot_game::Position;

/// So many go hunting together at most.
pub const PARTY: usize = 4;
/// Up to a place is whom a fight with those who come at once costs at most this
/// share of their health: the rest is for bad luck.
const MAY_COST: f64 = 0.7;
/// This much of the hardest single blow is added to what a fight costs on average.
const BAD_LUCK: f64 = 0.5;
/// What each one more in a party adds, to the blows dealt and to the backs that
/// share those taken: less than one of them alone, since they wait for each other
/// and most monsters go for the one in front.
const HELPS: f64 = 0.8;
const SHARES: f64 = 0.5;
/// Beyond this level there is no telling.
const HIGHEST: u32 = 400;

/// The map shows places up to so many tiles from a city.
const MAP_TILES: u32 = 450;
/// A monster this close to the way notices who walks it.
const NOTICES_TILES: u32 = 5;
/// With a level given, the map shows what is up to so many times as hard, and what
/// is no easier than this share of it.
const FAR_ABOVE: f64 = 2.5;
const FAR_BELOW: f64 = 0.5;

/// A monster as far as fighting it goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Foe {
    pub health: f64,
    /// What its blows from the next tile take each second, and all the rest of it.
    pub blows: f64,
    pub other: f64,
    /// The most one of its attacks can take.
    pub hardest: f64,
}

impl Foe {
    pub fn of(monster: &Monster) -> Self {
        let blows = monster.blows_per_second();
        Self {
            health: f64::from(monster.health),
            blows,
            other: monster.damage_per_second() - blows,
            hardest: f64::from(monster.hardest_blow()),
        }
    }
}

/// From which level one is up to something: for each way to fight, alone and with
/// one, two or three others of about the same level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fits(Vec<(FightsWith, [Option<u32>; PARTY])>);

impl Fits {
    /// Reckoned for monsters of these kinds, so many of each.
    pub fn of(foes: &[(Foe, u32)], fighters: &[Fighter]) -> Self {
        let levels = |fighter: &Fighter| {
            let pack = Pack::worst_of(foes, fighter.let_through);
            std::array::from_fn(|others| lowest_level(foes, &pack, fighter, others + 1))
        };
        Self(fighters.iter().map(|fighter| (fighter.with, levels(fighter))).collect())
    }

    /// The level from which somebody who fights like this is up to it, when `party`
    /// of them go. `None`: nobody is, or nobody knows.
    pub fn level(&self, with: FightsWith, party: usize) -> Option<u32> {
        let (_, levels) = self.0.iter().find(|(kind, _)| *kind == with)?;
        levels[party.clamp(1, PARTY) - 1]
    }
}

/// The worst that can come at once, as the health of each and what it takes each
/// second from somebody who fights like this, in the order in which one kills them.
#[derive(Clone, Copy, Debug, Default)]
struct Pack {
    these: [(f64, f64); AT_ONCE],
}

impl Pack {
    /// The three that make the fight the costliest, out of all there are: that may be
    /// those that bite hard, or those that bite little and long. Picked one after the
    /// other they would not always be the worst, and a place could look easier for one
    /// monster more.
    fn worst_of(foes: &[(Foe, u32)], let_through: f64) -> Self {
        let each = |(foe, count): &(Foe, u32)| ((foe.health, foe.blows * let_through + foe.other), *count);
        let mut kinds: Vec<((f64, f64), u32)> = foes.iter().map(each).collect();
        // Those that hurt most for what it takes to kill them go first.
        let first = |((health, hurts), _): &((f64, f64), u32)| hurts / health.max(1.0);
        kinds.sort_by(|a, b| first(b).total_cmp(&first(a)));
        // Or nobody, where there are fewer.
        kinds.push(((0.0, 0.0), AT_ONCE as u32));
        let (mut worst, mut costs) = (Self::default(), 0.0);
        for a in 0..kinds.len() {
            for b in a..kinds.len() {
                for c in b..kinds.len() {
                    let picked: [usize; AT_ONCE] = [a, b, c];
                    let so_many = |kind: usize| picked.iter().filter(|other| **other == kind).count() as u32;
                    if picked.iter().any(|kind| so_many(*kind) > kinds[*kind].1) {
                        continue;
                    }
                    let pack = Self { these: picked.map(|kind| kinds[kind].0) };
                    if pack.bites_for(1.0) > costs {
                        (worst, costs) = (pack, pack.bites_for(1.0));
                    }
                }
            }
        }
        worst
    }

    /// What they take from one who takes this much off them each second.
    fn bites_for(&self, cut: f64) -> f64 {
        let (mut seconds, mut taken) = (0.0, 0.0);
        for (health, hurts) in self.these {
            seconds += health / cut;
            taken += hurts * seconds;
        }
        taken
    }
}

/// The lowest level at which the fight, with a little bad luck, costs no more than it
/// may.
fn lowest_level(foes: &[(Foe, u32)], pack: &Pack, fighter: &Fighter, party: usize) -> Option<u32> {
    let hardest = foes.iter().map(|(foe, _)| foe.hardest).fold(0.0, f64::max);
    let others = party.saturating_sub(1) as f64;
    let up_to_it = |level: u32| {
        let health = fighter.health_at(level).max(1.0);
        let cut = (fighter.cut_at(level) * (1.0 + HELPS * others)).max(0.1);
        let taken = (pack.bites_for(cut) / (1.0 + SHARES * others) - fighter.mends_at(level) * health).max(0.0);
        // No healing helps against a single blow that is too much.
        hardest.max(taken + BAD_LUCK * hardest) / health <= MAY_COST
    };
    if !up_to_it(HIGHEST) {
        return None;
    }
    // Whoever has grown is up to whatever it was up to before.
    let (mut low, mut high) = (FIRST_LEVEL, HIGHEST);
    while low < high {
        let middle = (low + high) / 2;
        if up_to_it(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    Some(low)
}

/// A hunting ground as the map shows it.
struct Entry<'a> {
    ground: &'a Ground,
    steps: usize,
    /// How many floors below the temple; negative above it.
    down: i32,
    /// What is worst on the way there, and from which level one is up to it.
    worst: Option<(&'a str, Option<u32>)>,
}

/// The way from a temple to a ground, and what is met on it that does not live there.
fn look_up<'a>(knowledge: &'a Knowledge, temple: Position, ground: &'a Ground) -> Option<Entry<'a>> {
    let way = knowledge.route(temple, ground.center, ground.radius.min(3), 0)?;
    let front = knowledge.rules.fighters.first()?.with;
    let lives_there = |name: &str| ground.monsters.iter().any(|(kind, _)| kind.eq_ignore_ascii_case(name));
    let met = knowledge.met_on(&way, NOTICES_TILES).into_iter().filter(|(name, _)| !lives_there(name));
    let worst = met
        .map(|(name, fits)| (name, fits.and_then(|fits| fits.level(front, 1))))
        .max_by_key(|(_, level)| level.unwrap_or(u32::MAX));
    Some(Entry { ground, steps: way.len(), down: i32::from(ground.center.z) - i32::from(temple.z), worst })
}

/// Whether somebody of this level might think of going there, alone or not.
fn thinkable(ground: &Ground, fighters: &[Fighter], level: Option<u32>) -> bool {
    let Some(level) = level.map(f64::from) else { return true };
    let near = |needs: u32| (level * FAR_BELOW..=level * FAR_ABOVE).contains(&f64::from(needs));
    fighters.iter().any(|fighter| (1..=PARTY).any(|party| ground.fits.level(fighter.with, party).is_some_and(near)))
}

fn shown(level: Option<u32>) -> String {
    level.map_or("?".into(), |level| level.to_string())
}

pub(crate) fn temples(knowledge: &Knowledge) -> Vec<(&str, Position)> {
    let mut temples: Vec<(&str, Position)> =
        knowledge.cities().iter().map(|city| (city.name.as_str(), city.temple)).collect();
    if temples.is_empty() {
        let places = knowledge.places.iter().filter(|place| place.kind == crate::knowledge::PlaceKind::Temple);
        temples = places.map(|place| (place.name.as_str(), place.center)).collect();
    }
    temples
}

/// What `otbot dangers` prints: every ground with something to gain, once, under
/// the nearest city there is a way from, as the crow flies, the easiest first.
pub fn map(knowledge: &Knowledge, level: Option<u32>) -> String {
    let rules = knowledge.rules;
    let Some(front) = rules.fighters.first().map(|fighter| fighter.with) else { return String::new() };
    let temples = temples(knowledge);
    let mut cities: Vec<Vec<Entry>> = temples.iter().map(|_| Vec::new()).collect();
    let mut no_way = 0;
    for ground in knowledge.grounds.iter().filter(|g| g.prey().experience > 0 && thinkable(g, rules.fighters, level)) {
        // On foot there and back: temples of the same land only.
        let on_foot = |temple: Position| ground.region != 0 && knowledge.region(temple) == ground.region;
        let near = temples.iter().enumerate().map(|(city, (_, temple))| (temple.distance(ground.center), city));
        let mut near: Vec<(u32, usize)> =
            near.filter(|(far, city)| *far <= MAP_TILES && on_foot(temples[*city].1)).collect();
        if near.is_empty() {
            continue;
        }
        near.sort_unstable();
        let found = near.iter().find_map(|(_, city)| Some((*city, look_up(knowledge, temples[*city].1, ground)?)));
        match found {
            Some((city, entry)) => cities[city].push(entry),
            None => no_way += 1,
        }
    }
    let mut out = String::new();
    for ((name, temple), mut entries) in temples.iter().zip(cities) {
        entries.sort_by_key(|entry| (entry.ground.fits.level(front, 1).unwrap_or(u32::MAX), entry.steps));
        out +=
            &format!("{name}, around the temple at {},{},{}: {} places\n", temple.x, temple.y, temple.z, entries.len());
        for Entry { ground, steps, down, worst } in entries {
            let alone = rules.characters.vocations.iter();
            let alone: Vec<String> =
                alone.map(|(who, with)| format!("{who} {}", shown(ground.fits.level(*with, 1)))).collect();
            let together: Vec<String> = (2..=PARTY).map(|party| shown(ground.fits.level(front, party))).collect();
            let floors = match down {
                0 => String::new(),
                down if down > 0 => format!(", {down} down"),
                up => format!(", {} up", -up),
            };
            let past = worst.map_or(String::new(), |(who, needs)| format!(", past {who} ({})", shown(needs)));
            let c = ground.center;
            let prey = ground.prey();
            out += &format!(
                "  {}; 2/3/4 together {}: {} at {},{},{}, {steps} steps{floors}{past}; {} exp and {:.0} gold each\n",
                alone.join(", "),
                together.join("/"),
                ground.describe(),
                c.x,
                c.y,
                c.z,
                prey.experience,
                prey.pay.max(0.0),
            );
        }
    }
    if no_way > 0 {
        out += &format!("{no_way} more places have no way there that a bot would find\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::tests::knowledge_with;
    use crate::profile::Profile;
    use ot_data::monsters::Attack;
    use ot_data::Monsters;

    fn foe(health: u32, most: u32) -> Foe {
        Foe::of(&beast("Thing", health, most, 10))
    }

    fn beast(name: &str, health: u32, most: u32, experience: u32) -> Monster {
        let bite =
            Attack { name: "melee".into(), interval_ms: 2000, chance: 100, max_damage: most, ..Attack::default() };
        Monster { name: name.into(), health, experience, attacks: vec![bite], ..Monster::default() }
    }

    fn fast() -> &'static [Fighter] {
        Profile::named("canary-860").unwrap().rules().fighters
    }

    fn alone(foes: &[(Foe, u32)]) -> u32 {
        Fits::of(foes, fast()).level(FightsWith::Melee, 1).unwrap()
    }

    #[test]
    fn the_harder_the_monsters_the_higher_the_level() {
        let (rat, cyclops, giant) = (foe(20, 8), foe(260, 105), foe(1300, 300));
        assert_eq!(alone(&[(rat, 12)]), FIRST_LEVEL);
        let (one, some) = (alone(&[(cyclops, 1)]), alone(&[(cyclops, 9)]));
        assert!(one < some && (20..=30).contains(&some), "one {one}, many {some}");
        assert_eq!(some, alone(&[(cyclops, 3)]), "no more than so many come at once");
        assert!(alone(&[(giant, 1)]) > some);
        assert_eq!(alone(&[(rat, 12), (cyclops, 3)]), some, "rats beside them make no difference");
    }

    #[test]
    fn together_one_is_up_to_more_and_a_mage_alone_to_less() {
        let fits = Fits::of(&[(foe(1000, 170), 3)], fast());
        let of = |with, party| fits.level(with, party).unwrap_or(u32::MAX);
        let parties: Vec<u32> = (1..=PARTY).map(|party| of(FightsWith::Melee, party)).collect();
        assert!(parties.windows(2).all(|pair| pair[1] < pair[0]), "{parties:?}");
        let mage = Fits::of(&[(foe(260, 105), 3)], fast());
        let mage = |with| mage.level(with, 1).expect("both are up to it at some level");
        assert!(mage(FightsWith::Wand) > mage(FightsWith::Melee));
        assert_eq!(of(FightsWith::Melee, 9), parties[PARTY - 1], "a bigger party counts as the biggest");
    }

    #[test]
    fn the_pace_of_the_server_and_its_healing_move_the_level() {
        let cyclopes = [(foe(260, 105), 3)];
        let level = |fighters: &[Fighter]| Fits::of(&cyclopes, fighters).level(FightsWith::Melee, 1).unwrap();
        assert!(level(crate::profile::rules().fighters) > level(fast()), "harder where one strikes slower");
        let healing: Vec<Fighter> = fast().iter().map(|fighter| Fighter { mends: &[(8, 0.5)], ..*fighter }).collect();
        assert!(level(&healing) < level(fast()));
        let healing = Fighter { mends: &[(8, 10.0)], ..fast()[0] };
        let needs = Fits::of(&[(foe(500, 400), 1)], &[healing]).level(FightsWith::Melee, 1).unwrap();
        assert!(healing.health_at(needs) >= 400.0 / MAY_COST, "one blow must leave it standing: {needs}");
    }

    #[test]
    fn healing_does_not_make_more_monsters_easier() {
        let mage = |foes: &[(Foe, u32)]| Fits::of(foes, fast()).level(FightsWith::Wand, 1);
        let three = mage(&[(foe(260, 105), 3)]).unwrap();
        assert!(mage(&[(foe(260, 105), 3), (foe(800, 65), 1)]).unwrap() >= three, "one more that is slow to kill");
        let three = alone(&[(foe(400, 60), 3)]);
        assert!(alone(&[(foe(400, 60), 3), (foe(3200, 10), 1)]) >= three, "one that takes the place of a worse one");
        assert!(mage(&[(foe(40_000, 60), 1)]).is_none_or(|level| level > 100), "no fight goes on for ever");
    }

    #[test]
    fn a_crowd_of_weak_ones_does_not_hide_one_that_is_hard_to_kill() {
        let (weak, tough) = (foe(20, 8), foe(4000, 60));
        let by_itself = alone(&[(tough, 1)]);
        assert!(by_itself > 2 * FIRST_LEVEL, "{by_itself}");
        assert!(alone(&[(weak, 30), (tough, 1)]) >= by_itself);
        assert!(alone(&[(tough, 1), (weak, 30)]) >= by_itself, "in whatever order");
    }

    #[test]
    fn nobody_is_up_to_what_would_kill_anybody() {
        assert_eq!(Fits::of(&[(foe(1_000_000, 90_000), 1)], fast()).level(FightsWith::Melee, PARTY), None);
        assert_eq!(Fits::default().level(FightsWith::Melee, 1), None);
    }

    fn world(rows: &[&str]) -> Knowledge {
        let mut monsters = Monsters::default();
        monsters.add(beast("Snake", 15, 8, 10));
        monsters.add(beast("Rat", 260, 105, 150));
        knowledge_with(rows, &monsters)
    }

    /// The snakes live behind the rats.
    fn town() -> Knowledge {
        world(&[
            "###############################################",
            "#:::::#.......................................#",
            "#::T::d...........r.r.r...........s.s.........#",
            "#:::::#.......................................#",
            "###############################################",
        ])
    }

    #[test]
    fn the_map_tells_the_level_the_way_and_what_is_met_on_it() {
        let knowledge = town();
        let printed = map(&knowledge, None);
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(lines.len(), 3, "{printed}");
        assert!(lines[0].ends_with("2 places"), "{printed}");
        let one_rat = Fits::of(&[(foe(260, 105), 1)], knowledge.rules.fighters).level(FightsWith::Melee, 1).unwrap();
        assert!(lines[1].contains("knight 8,") && lines[1].contains("2 snake at "), "the easiest first: {printed}");
        assert!(lines[1].contains(&format!("past rat ({one_rat})")), "{printed}");
        assert!(lines[2].contains("3 rat at ") && !lines[2].contains("past"), "{printed}");
        assert!(lines[2].contains("150 exp"), "{printed}");
        // From the temple at 103 to the middle one of the rats at 120, or right beside it.
        let steps: usize = lines[2].split(" steps").next().unwrap().rsplit(' ').next().unwrap().parse().unwrap();
        assert!((13..=17).contains(&steps), "{printed}");
    }

    #[test]
    fn a_monster_nobody_knows_makes_the_level_of_its_ground_unknown() {
        let knowledge = world(&[
            "##############################################",
            "#:::::#......................................#",
            "#::T::d..........r.x.r............s.s........#",
            "#:::::#......................................#",
            "##############################################",
        ]);
        let printed = map(&knowledge, None);
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(lines.len(), 3, "{printed}");
        assert!(lines[1].contains("2 snake at ") && lines[1].contains("(?)"), "met on the way: {printed}");
        assert!(lines[2].contains("knight ?,") && lines[2].contains("2/3/4 together ?/?/?"), "{printed}");
    }

    #[test]
    fn with_a_level_the_map_leaves_out_what_is_far_from_it() {
        let knowledge = town();
        let shown = |level: u32| {
            let printed = map(&knowledge, Some(level));
            (printed.contains("3 rat at "), printed.contains("2 snake at "))
        };
        let rats = knowledge.grounds.iter().find(|g| g.monsters[0].0 == "Rat").unwrap();
        let needs = |party| rats.fits.level(FightsWith::Melee, party).unwrap();
        assert!(needs(1) > 2 * FIRST_LEVEL, "{}", needs(1));
        assert_eq!(shown(needs(1)), (true, false));
        assert_eq!(shown(FIRST_LEVEL), (true, true), "four of them are up to the rats: {}", needs(PARTY));
        assert_eq!(shown(1000), (false, false));
    }
}
