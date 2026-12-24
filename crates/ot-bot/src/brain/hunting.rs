//! Hunting: which ground suits a bot, and which it picks.
//!
//! A bot goes where the monsters cannot do much to it, and of those places to the
//! one that pays best for the walk. As it grows, stronger grounds come within its
//! means and the weak ones stop being worth the trip.

use crate::knowledge::{Claims, Ground, Knowledge, WILD_MARGIN};
use crate::rng::Rng;
use crate::world::World;
use ot_protocol::{CreatureKind, Position};

/// A ground is safe when its hardest blow takes at most this share of the bot's
/// full health, for a bot of middling courage.
const BLOW_SHARE: f64 = 0.2;
/// ... and when the few of its monsters that come at once, cut down one after
/// the other while the rest keep biting, take less than its health. What a
/// fighter takes off a monster each second is guessed from its own health: a
/// beginner little, and never less than `LEAST_CUT`.
const HEALTH_PER_CUT: f64 = 20.0;
const LEAST_CUT: f64 = 5.0;
/// No monster falls faster than in one exchange of blows.
const TURN_SECONDS: f64 = 2.0;
/// A bot that died lately keeps this far from where it happened.
const BAD_MEMORY_TILES: u32 = 25;
/// A ground further from where the bot stands than this is out of the question:
/// the walks about town reach this far, and so does the way home.
const MAX_TRIP_TILES: u32 = 120;

/// The bot as far as hunting goes.
#[derive(Clone, Copy, Debug)]
pub struct Hunter {
    pub max_health: u32,
    /// 0 to 1.
    pub brave: f64,
    /// It died not long ago, here.
    pub died_at: Option<Position>,
}

/// Whether the bot can hunt on this ground without much risk.
pub fn suits(ground: &Ground, hunter: &Hunter) -> bool {
    let Some(threat) = &ground.threat else { return false };
    if hunter.max_health == 0 || ground.count() == 0 {
        return false;
    }
    // The brave take on more, those who died lately less.
    let nerve = (0.6 + 0.8 * hunter.brave.clamp(0.0, 1.0)) * if hunter.died_at.is_some() { 0.6 } else { 1.0 };
    let health = f64::from(hunter.max_health) * nerve;
    if f64::from(threat.worst_hit) > health * BLOW_SHARE {
        return false;
    }
    // The ones that hurt most for what it takes to kill them go first.
    let cut = (f64::from(hunter.max_health) / HEALTH_PER_CUT).max(LEAST_CUT);
    let mut pack: Vec<(f64, f64)> = threat.pack.iter().filter(|m| m.0 > 0).map(|m| (f64::from(m.0), m.1)).collect();
    pack.sort_by(|a, b| (b.1 / b.0).total_cmp(&(a.1 / a.0)));
    let (mut seconds, mut taken) = (0.0, 0.0);
    for (monster_health, damage_per_second) in pack {
        seconds += (monster_health / cut).max(TURN_SECONDS);
        taken += damage_per_second * seconds;
    }
    taken <= health
}

/// The land to keep out of on any walk: around every ground that does not suit.
pub fn fears(knowledge: &Knowledge, from: Position, hunter: &Hunter) -> Vec<(Position, u32)> {
    let grounds = knowledge.grounds_from(from).into_iter();
    grounds.filter(|g| !suits(g, hunter)).map(|g| (g.center, g.radius + WILD_MARGIN)).collect()
}

/// Whether this place is within reach of something feared.
pub fn feared(fears: &[(Position, u32)], at: Position) -> bool {
    fears.iter().any(|(center, reach)| center.z == at.z && center.distance(at) <= *reach)
}

/// Whether the way from `from` to the ground keeps clear of everything feared.
fn reachable(knowledge: &Knowledge, from: Position, ground: &Ground, fears: &[(Position, u32)]) -> bool {
    let Some(route) = knowledge.route_fearing(from, ground.center, ground.radius.min(3), 0, fears) else {
        return false;
    };
    !route.iter().any(|p| feared(fears, *p))
}

fn candidates<'a>(knowledge: &'a Knowledge, from: Position, hunter: &'a Hunter) -> impl Iterator<Item = &'a Ground> {
    let bad_memory = move |g: &Ground| {
        hunter.died_at.is_some_and(|at| at.z == g.center.z && at.distance(g.center) <= g.radius + BAD_MEMORY_TILES)
    };
    // Not further than a bot finds its way home from.
    let near = move |g: &Ground| g.center.z == from.z && g.center.distance(from) <= MAX_TRIP_TILES;
    knowledge.grounds_from(from).into_iter().filter(move |g| near(g) && suits(g, hunter) && !bad_memory(g))
}

/// Whether there is anywhere to hunt from here at all. This walks the ways there
/// in thought, so it is not something to ask every moment.
pub fn any(knowledge: &Knowledge, from: Position, hunter: &Hunter) -> bool {
    let fears = fears(knowledge, from, hunter);
    candidates(knowledge, from, hunter).any(|ground| reachable(knowledge, from, ground, &fears))
}

/// The ground to go to: its place in `knowledge.grounds`. One that another bot of
/// the program is already on is left to it when there is another.
pub fn pick(
    knowledge: &Knowledge,
    claims: &Claims,
    owner: u32,
    from: Position,
    hunter: &Hunter,
    rng: &mut Rng,
) -> Option<usize> {
    let fears = fears(knowledge, from, hunter);
    let mut best: Option<(f64, &Ground)> = None;
    for ground in candidates(knowledge, from, hunter) {
        // More experience is better, a long walk and company are worse, and no
        // two days are the same.
        let walk = 1.0 + f64::from(ground.center.distance(from)) / 60.0;
        let company = if claims.is_free(ground.center, owner) { 1.0 } else { 0.25 };
        let worth = f64::from(ground.experience.max(1)) * f64::from(ground.count()).sqrt() / walk
            * company
            * rng.range(0.6, 1.4);
        if best.as_ref().is_some_and(|(w, _)| *w >= worth) {
            continue;
        }
        // The way there must not lead past something that does not suit.
        if reachable(knowledge, from, ground, &fears) {
            best = Some((worth, ground));
        }
    }
    let (_, chosen) = best?;
    knowledge.grounds.iter().position(|g| std::ptr::eq(g, chosen))
}

/// The next monster of this ground to go for: the nearest in sight that nobody
/// else is at, that is not one of `given_up` and does not stand on feared land.
pub fn prey(
    world: &World,
    ground: &Ground,
    here: Position,
    given_up: &[u32],
    fears: &[(Position, u32)],
) -> Option<u32> {
    let players: Vec<Position> = world
        .visible_creatures()
        .filter(|c| c.kind == CreatureKind::Player && c.id != world.player_id)
        .map(|c| c.pos)
        .collect();
    world
        .visible_creatures()
        .filter(|c| c.kind == CreatureKind::Monster && c.pos.z == here.z && c.health_percent > 0)
        .filter(|c| !given_up.contains(&c.id))
        .filter(|c| ground.monsters.iter().any(|(name, _)| name.eq_ignore_ascii_case(&c.name)))
        .filter(|c| c.pos.distance(ground.center) <= ground.radius + WILD_MARGIN)
        .filter(|c| !feared(fears, c.pos))
        // Somebody is standing next to it: that one is taken.
        .filter(|c| !players.iter().any(|p| p.z == c.pos.z && p.distance(c.pos) <= 1))
        .min_by_key(|c| (c.pos.distance(here), c.id))
        .map(|c| c.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::Threat;

    fn ground(x: u16, worst_hit: u32, dps: f64, experience: u32) -> Ground {
        Ground {
            center: Position::new(x, 100, 7),
            region: 1,
            radius: 3,
            monsters: vec![("Thing".into(), 3)],
            threat: Some(Threat {
                health: 50,
                worst_hit,
                damage_per_second: dps,
                ranged: false,
                lingering: false,
                pack: [(50, dps); 3],
            }),
            experience,
        }
    }

    #[test]
    fn a_ground_suits_when_its_monsters_cannot_do_much() {
        let novice = Hunter { max_health: 185, brave: 0.5, died_at: None };
        assert!(suits(&ground(0, 8, 1.5, 10), &novice), "snakes");
        assert!(suits(&ground(0, 30, 3.0, 20), &novice), "trolls");
        assert!(!suits(&ground(0, 105, 26.0, 150), &novice), "cyclopes");
        assert!(!suits(&ground(0, 20, 9.0, 30), &novice), "weak blows, but too many of them");
        // The same cyclopes are fine for someone who has grown.
        assert!(suits(&ground(0, 105, 26.0, 150), &Hunter { max_health: 1500, ..novice }));
        // Courage and a fresh death move the line.
        let wasps = ground(0, 45, 3.0, 25);
        assert!(!suits(&wasps, &novice));
        assert!(suits(&wasps, &Hunter { brave: 1.0, ..novice }));
        let trolls = ground(0, 30, 3.0, 20);
        assert!(!suits(&trolls, &Hunter { died_at: Some(Position::new(500, 500, 7)), ..novice }));
        // What dies quickly bites for a short while only: even the timid go for
        // snakes with a troll among them, but not for something as biting that lasts.
        let timid = Hunter { brave: 0.2, ..novice };
        let snakes = ground(0, 15, 3.9, 12);
        assert!(suits(&snakes, &timid));
        let tough = Threat { health: 200, pack: [(200, 3.9); 3], ..snakes.threat.unwrap() };
        assert!(!suits(&Ground { threat: Some(tough), ..snakes }, &timid));
        // Nobody goes where the monsters are not known.
        assert!(!suits(&Ground { threat: None, ..trolls }, &Hunter { max_health: 100_000, ..novice }));
    }

    fn bestiary() -> ot_data::Monsters {
        use ot_data::monsters::{Attack, Monster};
        let bite = |max_damage| Attack {
            name: "melee".into(),
            interval_ms: 2000,
            chance: 100,
            max_damage,
            ..Attack::default()
        };
        let mut monsters = ot_data::Monsters::default();
        let snake =
            Monster { name: "Snake".into(), health: 15, experience: 10, attacks: vec![bite(8)], ..Monster::default() };
        let rat = Monster {
            name: "Rat".into(),
            health: 900,
            experience: 400,
            attacks: vec![bite(150)],
            ..Monster::default()
        };
        monsters.add(snake);
        monsters.add(rat);
        monsters
    }

    #[test]
    fn picks_a_ground_that_suits_and_leaves_one_another_bot_is_on() {
        // Snakes close by and further on; giant rats far to the south, off the road.
        let rows = [
            "####################################################################",
            "#:::::#............................................................#",
            "#::T::d...s.s......................................s.s.............#",
            "#:::::#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#............................................................#",
            "#.....#...............r.r..........................................#",
            "####################################################################",
        ];
        let k = crate::knowledge::tests::knowledge_with(&rows, &bestiary());
        let temple = Position::new(103, 102, 7);
        let novice = Hunter { max_health: 185, brave: 0.5, died_at: None };
        let mut rng = Rng::seeded(1);
        let (near, far) = (Position::new(110, 102, 7), Position::new(151, 102, 7));
        let center = |i: usize| k.grounds[i].center;
        assert!(any(&k, temple, &novice));
        assert_eq!(fears(&k, temple, &novice).len(), 1, "the rats");
        // Free to choose, it takes the near snakes mostly: same pay, less of a walk.
        let mut claims = Claims::default();
        let picks: Vec<Position> =
            (0..20).filter_map(|_| pick(&k, &claims, 1, temple, &novice, &mut rng)).map(center).collect();
        assert_eq!(picks.len(), 20);
        assert!(picks.iter().all(|p| p.distance(near) <= 2 || p.distance(far) <= 2), "never the rats: {picks:?}");
        assert!(picks.iter().filter(|p| p.distance(near) <= 2).count() >= 12, "{picks:?}");
        // Another bot is on the near ones: the far ones, mostly.
        let taken = picks.iter().copied().find(|p| p.distance(near) <= 2).unwrap();
        claims.claim(taken, 2, std::time::Duration::from_secs(600));
        let picks: Vec<Position> =
            (0..20).filter_map(|_| pick(&k, &claims, 1, temple, &novice, &mut rng)).map(center).collect();
        assert!(picks.iter().filter(|p| p.distance(far) <= 2).count() >= 14, "{picks:?}");
        // Having died by the near ones lately, it keeps away from them.
        let shaken = Hunter { died_at: Some(near), brave: 1.0, ..novice };
        let pick = pick(&k, &Claims::default(), 1, temple, &shaken, &mut rng).map(center).unwrap();
        assert!(pick.distance(far) <= 2, "{pick:?}");
        // Someone much stronger has nothing to fear from the rats.
        let veteran = Hunter { max_health: 4000, ..novice };
        assert!(fears(&k, temple, &veteran).is_empty());
    }

    #[test]
    fn does_not_go_where_the_only_way_leads_past_something_too_strong() {
        let rows = [
            "###########################################################",
            "#:::::#...................................................#",
            "#::T::d..............r.r........................s.s.......#",
            "#:::::#...................................................#",
            "###########################################################",
        ];
        let k = crate::knowledge::tests::knowledge_with(&rows, &bestiary());
        let temple = Position::new(103, 102, 7);
        let novice = Hunter { max_health: 185, brave: 0.5, died_at: None };
        assert!(!any(&k, temple, &novice));
        assert_eq!(pick(&k, &Claims::default(), 1, temple, &novice, &mut Rng::seeded(1)), None);
        let veteran = Hunter { max_health: 4000, ..novice };
        assert!(any(&k, temple, &veteran));
    }
}
