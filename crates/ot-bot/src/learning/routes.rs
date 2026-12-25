//! The walks in a recording, and the routes they come to: from one place where
//! the player stood to the next, as the few points where the way bends or changes
//! floors. A bot follows one by walking from point to point.

use super::read::Recording;
use super::{Did, Saw, What};
use crate::knowledge::Knowledge;
use ot_game::Position;
use serde::{Serialize, Serializer};

/// Standing for so long without a fight makes a tile a place.
const STAY_MS: u64 = 10_000;
/// So far from each other two tiles are still the same place.
const PLACE_TILES: u32 = 3;
/// A walk that never gets further than this from where it began leads nowhere.
const SHORTEST_TILES: u32 = 5;
/// A point is left out when the way without it passes no further from any tile
/// that was walked on.
const BEND_TILES: f64 = 1.5;
/// Two walks between the same places are one route when neither ever strays
/// further than this from the other.
const APART_TILES: u32 = 4;
/// So many routes are told, those taken most often first.
const ROUTES: usize = 100;

/// Whether these count as one place.
pub fn same_place(a: Position, b: Position) -> bool {
    a.z == b.z && a.distance(b) <= PLACE_TILES
}

/// A while at one place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stay {
    pub at: Position,
    pub seconds: f64,
}

/// Where a player stood and walked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Travels {
    pub stays: Vec<Stay>,
    /// Every tile of each walk from one stay to the next.
    pub walks: Vec<Vec<Position>>,
}

/// Follows the player through one recording.
#[derive(Default)]
struct Trail {
    travels: Travels,
    at: Option<Position>,
    since: u64,
    /// Whom it is fighting, and whether it has fought on this tile.
    foe: Option<u32>,
    fought: bool,
    /// The tiles since the last stay; empty when it is not known to have begun at one.
    walk: Vec<Position>,
}

impl Trail {
    /// The player leaves its tile, or the recording ends: was it a stay?
    fn leave(&mut self, now: u64) {
        let Some(at) = self.at else { return };
        let stood = now - self.since;
        if stood < STAY_MS || self.fought {
            return;
        }
        self.travels.stays.push(Stay { at, seconds: stood as f64 / 1000.0 });
        let walk = std::mem::replace(&mut self.walk, vec![at]);
        if walk.iter().any(|tile| tile.z != walk[0].z || tile.distance(walk[0]) >= SHORTEST_TILES) {
            self.travels.walks.push(walk);
        }
    }

    fn arrive(&mut self, at: Position, now: u64) {
        (self.at, self.since, self.fought) = (Some(at), now, self.foe.is_some());
    }

    fn step(&mut self, to: Position, now: u64) {
        if self.at == Some(to) {
            return;
        }
        self.leave(now);
        // Carried off by a boat or a spell: no way that can be walked.
        if !self.at.is_some_and(|at| on_foot(at, to)) {
            self.walk.clear();
        } else if !self.walk.is_empty() {
            self.walk.push(to);
        }
        self.arrive(to, now);
    }

    fn lose(&mut self) {
        (self.at, self.foe) = (None, None);
        self.walk.clear();
    }
}

/// Whether one gets from one tile to the other with a step, or by stairs or a ladder.
fn on_foot(from: Position, to: Position) -> bool {
    match from.z.abs_diff(to.z) {
        0 => from.distance(to) == 1,
        1 => from.distance(to) <= 2,
        _ => false,
    }
}

pub fn travels(recording: &Recording) -> Travels {
    let mut trail = Trail::default();
    for line in &recording.lines {
        match &line.what {
            What::Saw(Saw::Me { place: Some(place), .. }) => trail.step(*place, line.t),
            What::Saw(Saw::Step { to }) => trail.step(*to, line.t),
            What::Did(Did::Attack { id }) => (trail.foe, trail.fought) = (Some(*id), true),
            What::Did(Did::StopAttack) => trail.foe = None,
            What::Saw(Saw::Gone { id }) if trail.foe == Some(*id) => trail.foe = None,
            What::Saw(Saw::Creature { id, health: Some(left), .. }) if *left <= 0.0 && trail.foe == Some(*id) => {
                trail.foe = None;
            }
            What::Saw(Saw::Died | Saw::Gap) => trail.lose(),
            _ => {}
        }
    }
    trail.leave(recording.length());
    trail.travels
}

/// A way from one place to another that somebody has walked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Route {
    pub times: usize,
    /// How many steps the shortest of the walks took.
    pub steps: usize,
    /// Where it begins, bends, changes floors and ends. Where it changes floors, the
    /// tile next to the stairs is followed by the one where they come out.
    #[serde(serialize_with = "all_as_numbers")]
    pub points: Vec<Position>,
}

impl Route {
    /// The first leg the map knows no way for: with none, a bot can walk it, each
    /// point after the other.
    pub fn blocked(&self, knowledge: &Knowledge) -> Option<(Position, Position)> {
        let mut legs = self.points.windows(2).map(|leg| (leg[0], leg[1]));
        legs.find(|(from, to)| knowledge.route(*from, *to, 0, 0).is_none())
    }
}

/// Walks sorted into routes.
#[derive(Default)]
pub struct Routes(Vec<(Route, Vec<Position>)>);

impl Routes {
    pub fn take(&mut self, walk: Vec<Position>) {
        let (points, steps) = (simplified(&walk), walk.len().saturating_sub(1));
        let (Some(first), Some(last)) = (walk.first(), walk.last()) else { return };
        let known = self.0.iter_mut().find(|(route, tiles)| {
            same_place(route.points[0], *first)
                && same_place(route.points[route.points.len() - 1], *last)
                && keeps_close(&points, tiles)
                && keeps_close(&route.points, &walk)
        });
        match known {
            Some((route, tiles)) => {
                route.times += 1;
                // The shortest walk is the one with the least wandering about.
                if steps < route.steps {
                    (route.points, route.steps, *tiles) = (points, steps, walk);
                }
            }
            None => self.0.push((Route { times: 1, steps, points }, walk)),
        }
    }

    pub fn most_taken(self) -> Vec<Route> {
        let mut routes: Vec<Route> = self.0.into_iter().map(|(route, _)| route).collect();
        routes.sort_by_key(|route| std::cmp::Reverse(route.times));
        routes.truncate(ROUTES);
        routes
    }
}

fn keeps_close(points: &[Position], tiles: &[Position]) -> bool {
    points.iter().all(|p| tiles.iter().any(|tile| tile.z == p.z && tile.distance(*p) <= APART_TILES))
}

/// The points a walk can be told by.
fn simplified(walk: &[Position]) -> Vec<Position> {
    let floors = walk.chunk_by(|a, b| a.z == b.z);
    floors.flat_map(bends).collect()
}

/// The first tile, the last, and those in between where the way bends.
fn bends(tiles: &[Position]) -> Vec<Position> {
    let mut kept = vec![false; tiles.len()];
    let last = tiles.len() - 1;
    (kept[0], kept[last]) = (true, true);
    let mut stretches = vec![(0, last)];
    while let Some((from, to)) = stretches.pop() {
        let strays = |i: usize| distance_to_line(tiles[i], tiles[from], tiles[to]);
        let furthest = (from + 1..to).max_by(|a, b| strays(*a).total_cmp(&strays(*b)));
        if let Some(bend) = furthest.filter(|i| strays(*i) > BEND_TILES) {
            kept[bend] = true;
            stretches.extend([(from, bend), (bend, to)]);
        }
    }
    tiles.iter().zip(kept).filter(|(_, kept)| *kept).map(|(tile, _)| *tile).collect()
}

/// How far a tile is from the straight line between two others.
fn distance_to_line(p: Position, from: Position, to: Position) -> f64 {
    let vector = |a: Position, b: Position| (f64::from(b.x) - f64::from(a.x), f64::from(b.y) - f64::from(a.y));
    let ((lx, ly), (px, py)) = (vector(from, to), vector(from, p));
    let length = lx * lx + ly * ly;
    let along = if length > 0.0 { ((px * lx + py * ly) / length).clamp(0.0, 1.0) } else { 0.0 };
    (px - along * lx).hypot(py - along * ly)
}

fn numbers(p: Position) -> [u16; 3] {
    [p.x, p.y, u16::from(p.z)]
}

/// A place as `[x, y, z]`: short enough for a person to read a list of them.
pub fn as_numbers<S: Serializer>(place: &Position, to: S) -> Result<S::Ok, S::Error> {
    numbers(*place).serialize(to)
}

fn all_as_numbers<S: Serializer>(places: &[Position], to: S) -> Result<S::Ok, S::Error> {
    to.collect_seq(places.iter().copied().map(numbers))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::learning::read::Learner;
    use crate::learning::{Header, Line, VERSION};

    /// Walks over these tiles, half a second a step, with a long stand at both ends.
    pub(crate) fn recorded(walks: &[&[Position]]) -> Recording {
        let (mut lines, mut t) = (Vec::new(), 0);
        for walk in walks {
            for (i, tile) in walk.iter().enumerate() {
                lines.push(Line { t, what: What::Saw(Saw::Step { to: *tile }) });
                t += if i == 0 || i + 1 == walk.len() { 2 * STAY_MS } else { 500 };
            }
            lines.push(Line { t, what: What::Did(Did::Say) });
        }
        let header = Header { learning: VERSION, began: 0, session: None, by: None };
        Recording { header, lines, passed_over: 0 }
    }

    pub(crate) fn routes(recording: &Recording) -> Vec<Route> {
        let mut learner = Learner::default();
        learner.take(recording);
        learner.learned().routes
    }

    fn at(x: u16, y: u16) -> Position {
        Position::new(x, y, 7)
    }

    /// East along `y`, and then south.
    fn around_the_corner(y: u16) -> Vec<Position> {
        (100..=120).map(|x| at(x, y)).chain((y + 1..=y + 15).map(|y| at(120, y))).collect()
    }

    #[test]
    fn a_walk_is_told_by_its_ends_and_its_bends() {
        let walk = around_the_corner(100);
        let found = routes(&recorded(&[&walk]));
        assert_eq!(found, [Route { times: 1, steps: 35, points: vec![at(100, 100), at(120, 100), at(120, 115)] }]);
        assert_eq!(simplified(&[at(1, 1)]), [at(1, 1)]);
    }

    #[test]
    fn the_same_way_is_one_route_and_another_way_is_another() {
        let there = around_the_corner(100);
        let back: Vec<Position> = there.iter().rev().copied().collect();
        // First south and then east: the same ends, another way.
        let other: Vec<Position> = (100..=115).map(|y| at(100, y)).chain((101..=120).map(|x| at(x, 115))).collect();
        let found = routes(&recorded(&[&there, &back, &there, &back, &other]));
        assert_eq!(found.iter().map(|route| route.times).collect::<Vec<_>>(), [2, 2, 1]);
        assert_eq!((found[0].points[0], found[1].points[0]), (at(100, 100), at(120, 115)));
    }

    #[test]
    fn what_cannot_be_walked_is_no_route_and_a_fight_does_not_end_one() {
        let walk = around_the_corner(100);
        // Carried off in the middle.
        let mut carried = walk.clone();
        carried.drain(10..15);
        assert_eq!(routes(&recorded(&[&carried])), []);
        // Lines missing in the middle.
        let mut gap = recorded(&[&walk]);
        gap.lines[10].what = What::Saw(Saw::Gap);
        assert_eq!(routes(&gap), []);
        // A long fight on the way.
        let mut fight = recorded(&[&walk]);
        fight.lines.insert(11, Line { t: fight.lines[10].t, what: What::Did(Did::Attack { id: 1 }) });
        fight.lines[12..].iter_mut().for_each(|line| line.t += 3 * STAY_MS);
        let killed = Saw::Creature { id: 1, kind: None, name: None, place: None, health: Some(0.0) };
        fight.lines.insert(12, Line { t: fight.lines[12].t, what: What::Saw(killed) });
        assert_eq!(routes(&fight).len(), 1);
        // A few steps to the side and back.
        assert_eq!(routes(&recorded(&[&[at(1, 1), at(2, 1), at(3, 1), at(2, 1)]])), []);
    }
}
