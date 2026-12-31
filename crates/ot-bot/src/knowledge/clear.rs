//! How a hunter checks several ways without walking the same tiles over and over.

use super::{around, feared, Ground, Knowledge, StepCost, ROUTE_SEARCH_NODES, STRAIGHT_COST};
use ot_game::{Direction, Position};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// Out of tiles for this turn. Never counts as a closed way.
#[derive(Debug, PartialEq)]
pub(crate) struct Pending;

/// One start and one set of dangers. A landing is a new start, and two
/// stretches can share a search only if they count wild tiles the same way.
pub(crate) struct ClearWays {
    from: Position,
    fears: Vec<(Position, u32)>,
    floors: HashMap<(Position, bool), Search>,
    answers: HashMap<(Position, u32), bool>,
    checked: HashMap<(Position, Position, u32), bool>,
    checking: Option<((Position, Position, u32), Search)>,
}

impl ClearWays {
    pub(crate) fn new(from: Position, fears: Vec<(Position, u32)>) -> Self {
        Self { from, fears, floors: HashMap::new(), answers: HashMap::new(), checked: HashMap::new(), checking: None }
    }

    pub(crate) fn fears(&self) -> &[(Position, u32)] {
        &self.fears
    }

    pub(crate) fn reaches(&mut self, map: &Knowledge, ground: &Ground, left: &mut usize) -> Result<bool, Pending> {
        let (to, near) = (ground.center, ground.radius.min(3));
        if let Some(&answer) = self.answers.get(&(to, near)) {
            return Ok(answer);
        }
        let Self { from, fears, floors, checked, checking, .. } = self;
        // The start itself is never part of the walk.
        let can_end = |at, end, reach| around(end, reach).any(|p| p == at || (map.walkable(p) && !feared(fears, p)));
        let mut pending = false;
        let mut walk = |at: Position, end: Position, reach, landing: Option<Position>| {
            if at.z != end.z || landing.is_some_and(|p| feared(fears, p) || !can_end(at, end, reach)) {
                return None;
            }
            let wild = map.through_the_wild(at, end);
            let search = floors.entry((at, wild)).or_insert_with(|| Search::new(at, wild, fears));
            let answer = search.advance(map, end, reach, false, left).and_then(|clear| {
                if let Some(clear) = clear {
                    return Ok(clear);
                }
                // Only A* aimed at this end can break a tie between safe and
                // unsafe ways, or say whether it fits its own tile limit.
                let key = (at, end, reach);
                if let Some(&clear) = checked.get(&key) {
                    return Ok(clear);
                }
                if checking.as_ref().is_some_and(|(goal, _)| *goal != key) {
                    *checking = None;
                }
                let (_, exact) = checking.get_or_insert_with(|| (key, Search::new(at, wild, fears)));
                let clear = exact.advance(map, end, reach, true, left)?.expect("A* breaks ties");
                *checking = None;
                checked.insert(key, clear);
                Ok(clear)
            });
            pending = answer.is_err();
            answer.ok().filter(|clear| *clear).map(|_| ())
        };
        let clear = can_end(*from, to, near) && map.follow(*from, to, near, &mut walk).is_some();
        if pending {
            return Err(Pending);
        }
        self.answers.insert((to, near), clear);
        Ok(clear)
    }
}

struct Tile {
    extra: u32,
    feared: bool,
    cost: u32,
    // None when equally cheap ways here disagree about safety.
    clear: Option<bool>,
    settled: bool,
}

struct Search {
    cost: StepCost,
    best: HashMap<Position, Option<Tile>>,
    open: BinaryHeap<Reverse<(u32, u32, Position)>>,
    visited: usize,
    clear_until: u32,
}

impl Search {
    fn new(from: Position, wild: bool, fears: &[(Position, u32)]) -> Self {
        let start = Tile { extra: 0, feared: false, cost: 0, clear: Some(true), settled: false };
        Self {
            cost: StepCost::new(from, wild, 0, fears),
            best: HashMap::from([(from, Some(start))]),
            open: BinaryHeap::from([Reverse((0, 0, from))]),
            visited: 0,
            clear_until: 0,
        }
    }

    /// Dijkstra for all destinations, or the walker's A* for a single one.
    /// A* keeps the first cheapest predecessor, just like pathfind::search.
    /// Carry its safety along instead of reconstructing and scanning the path.
    fn advance(
        &mut self,
        map: &Knowledge,
        to: Position,
        near: u32,
        exact: bool,
        left: &mut usize,
    ) -> Result<Option<bool>, Pending> {
        // Within reach, both take the cheapest tile, then the first in position order.
        if !exact {
            let reached = around(to, near).filter_map(|p| {
                let tile = self.best.get(&p)?.as_ref()?;
                tile.settled.then_some((tile.cost, p, tile.clear))
            });
            if let Some((_, _, clear)) = reached.min() {
                return Ok(clear);
            }
        }
        let diagonal = map.rules.walking.diagonal_steps * STRAIGHT_COST;
        while let Some(&Reverse((_, cost, pos))) = self.open.peek() {
            if !exact {
                // Every cheapest clear way continues from a clear way in the queue.
                if cost > self.clear_until {
                    return Ok(Some(false));
                }
                if self.visited > ROUTE_SEARCH_NODES {
                    return Ok(None);
                }
            }
            // Even stale queue entries cost work. Pause before removing one.
            *left = left.checked_sub(1).ok_or(Pending)?;
            self.open.pop();
            let tile = self.best.get_mut(&pos).and_then(Option::as_mut).expect("a queued tile is walkable");
            if tile.cost < cost {
                continue;
            }
            tile.settled = true;
            let clear = tile.clear;
            let reached = pos.distance(to) <= near;
            if exact && reached {
                return Ok(clear);
            }
            self.visited += 1;
            if exact && self.visited > ROUTE_SEARCH_NODES {
                return Ok(Some(false));
            }
            for dir in Direction::ALL {
                let Some(next) = pos.step(dir) else { continue };
                let tile = self.best.entry(next).or_insert_with(|| {
                    if !map.walkable(next) {
                        return None;
                    }
                    let (extra, feared) = self.cost.at(map, next);
                    Some(Tile { extra, feared, cost: u32::MAX, clear: None, settled: false })
                });
                let Some(tile) = tile else { continue };
                let cost = cost + if dir.is_diagonal() { diagonal } else { STRAIGHT_COST } + tile.extra;
                let safe = if tile.feared { Some(false) } else { clear };
                if cost < tile.cost {
                    tile.cost = cost;
                    tile.clear = safe;
                    let estimate = if exact { next.distance(to).saturating_sub(near) * STRAIGHT_COST } else { 0 };
                    self.open.push(Reverse((cost + estimate, cost, next)));
                } else if !exact && cost == tile.cost && tile.clear != safe {
                    tile.clear = None;
                }
                if cost == tile.cost && safe != Some(false) {
                    self.clear_until = self.clear_until.max(cost);
                }
            }
            if reached {
                return Ok(clear);
            }
        }
        Ok(Some(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::tests::{knowledge, on, storeys, HOUSE};

    #[test]
    fn one_tile_at_a_time_even_across_two_passages() {
        let map = storeys(&HOUSE);
        let mut ground = knowledge(&["s"]).grounds.pop().unwrap();
        ground.center = on(6, 5, 6);
        ground.radius = 0;
        let mut ways = ClearWays::new(on(1, 1, 6), Vec::new());
        let mut visited = 0;
        for turn in 1..200 {
            let mut left = 1;
            let answer = ways.reaches(&map, &ground, &mut left);
            let total: usize = ways.floors.values().map(|search| search.visited).sum();
            assert!(total - visited <= 1);
            visited = total;
            if let Ok(clear) = answer {
                assert!(clear && turn > 1);
                assert_eq!(ways.floors.len(), 3);
                let mut none = 0;
                assert_eq!(ways.reaches(&map, &ground, &mut none), Ok(true));
                return;
            }
            assert_eq!(left, 0);
        }
        panic!("did not finish the walk");
    }

    #[test]
    fn the_destination_specific_check_also_waits_its_turn() {
        let map = knowledge(&["............."]);
        let from = on(0, 0, 7);
        let mut ground = knowledge(&["s"]).grounds.pop().unwrap();
        ground.center = on(12, 0, 7);
        ground.radius = 0;
        for fears in [vec![], vec![(on(6, 0, 7), 0)]] {
            let mut ways = ClearWays::new(from, fears.clone());
            // Put the shared search just past its limit to force the A* fallback.
            let mut shared = Search::new(from, false, &fears);
            shared.visited = ROUTE_SEARCH_NODES + 1;
            ways.floors.insert((from, false), shared);
            let mut left = 4;
            assert_eq!(ways.reaches(&map, &ground, &mut left), Err(Pending));
            assert_eq!(ways.checking.as_ref().unwrap().1.visited, 4);
            let mut left = 9;
            assert_eq!(ways.reaches(&map, &ground, &mut left), Ok(fears.is_empty()));
            assert_eq!(left, 0);
        }
    }
}
