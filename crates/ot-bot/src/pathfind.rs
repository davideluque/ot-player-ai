//! A* on one floor. The caller says which tiles can be walked.

use ot_game::{Direction, Position};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// What a straight step costs. Whoever adds a cost of its own counts in these.
pub const STRAIGHT_COST: u32 = 10;

/// The steps from `start` to within `near` tiles of `goal`, or `None` when there is no
/// way that visits at most `max_nodes` tiles. Empty when already there. A diagonal
/// step takes as long as `diagonal_steps` straight ones by the rules of the game:
/// much longer, so they are a last resort.
pub fn find_path(
    start: Position,
    goal: Position,
    near: u32,
    max_nodes: usize,
    diagonal_steps: u32,
    walkable: impl Fn(Position) -> bool,
) -> Option<Vec<Direction>> {
    find_path_with(start, goal, near, max_nodes, diagonal_steps, walkable, |_| 0)
}

/// Like `find_path`, with a small extra cost per tile: `liking` says how much the
/// walker would rather not step there (0 for "no matter"). Used to make routes differ
/// from one walk to the next without making them longer than they need to be.
pub fn find_path_with(
    start: Position,
    goal: Position,
    near: u32,
    max_nodes: usize,
    diagonal_steps: u32,
    walkable: impl Fn(Position) -> bool,
    dislike: impl Fn(Position) -> u32,
) -> Option<Vec<Direction>> {
    if start.z != goal.z {
        return None;
    }
    let done = |p: Position| p.distance(goal) <= near;
    let heuristic = |p: Position| p.distance(goal).saturating_sub(near) * STRAIGHT_COST;
    search(start, max_nodes, diagonal_steps, walkable, dislike, done, heuristic).map(|(_, path)| path)
}

/// With no particular destination, a zero estimate finds the nearest tile that will do.
pub(crate) fn search(
    start: Position,
    max_nodes: usize,
    diagonal_steps: u32,
    walkable: impl Fn(Position) -> bool,
    dislike: impl Fn(Position) -> u32,
    done: impl Fn(Position) -> bool,
    heuristic: impl Fn(Position) -> u32,
) -> Option<(Position, Vec<Direction>)> {
    if done(start) {
        return Some((start, Vec::new()));
    }
    let diagonal_cost = STRAIGHT_COST * diagonal_steps;
    let mut open = BinaryHeap::new();
    let mut best: HashMap<Position, (u32, Option<(Position, Direction)>)> = HashMap::new();
    best.insert(start, (0, None));
    open.push(Reverse((heuristic(start), 0u32, start)));
    let mut visited = 0usize;
    while let Some(Reverse((_, cost, pos))) = open.pop() {
        if best.get(&pos).is_some_and(|(c, _)| *c < cost) {
            continue;
        }
        if done(pos) {
            let mut path = Vec::new();
            let mut at = pos;
            while let Some((_, Some((prev, dir)))) = best.get(&at) {
                path.push(*dir);
                at = *prev;
            }
            path.reverse();
            return Some((pos, path));
        }
        visited += 1;
        if visited > max_nodes {
            return None;
        }
        for dir in Direction::ALL {
            let Some(next) = pos.step(dir) else { continue };
            if !walkable(next) {
                continue;
            }
            let next_cost = cost + if dir.is_diagonal() { diagonal_cost } else { STRAIGHT_COST } + dislike(next);
            if best.get(&next).is_none_or(|(c, _)| next_cost < *c) {
                best.insert(next, (next_cost, Some((pos, dir))));
                open.push(Reverse((next_cost + heuristic(next), next_cost, next)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a diagonal step costs under the rules of the default profile.
    fn diagonal() -> u32 {
        crate::profile::rules().walking.diagonal_steps
    }

    /// `#` is a wall, anything else is floor. Returns the walkable test for the picture.
    fn grid<'a>(rows: &'a [&'a str]) -> impl Fn(Position) -> bool + 'a {
        move |p: Position| {
            let (x, y) = (usize::from(p.x).wrapping_sub(100), usize::from(p.y).wrapping_sub(100));
            rows.get(y).and_then(|r| r.as_bytes().get(x)).is_some_and(|c| *c != b'#')
        }
    }

    fn at(x: u16, y: u16) -> Position {
        Position::new(100 + x, 100 + y, 7)
    }

    fn walk(start: Position, path: &[Direction]) -> Position {
        path.iter().fold(start, |p, d| p.step(*d).unwrap())
    }

    #[test]
    fn straight_line_avoids_diagonals() {
        let rows = [".....", ".....", "....."];
        let path = find_path(at(0, 1), at(4, 1), 0, 1000, diagonal(), grid(&rows)).unwrap();
        assert_eq!(path, vec![Direction::East; 4]);
        // Two tiles over and one down: two straight steps beat one diagonal plus one straight? No:
        // a diagonal costs three straight steps, so the path uses none here either.
        let path = find_path(at(0, 0), at(2, 1), 0, 1000, diagonal(), grid(&rows)).unwrap();
        assert_eq!(path.len(), 3);
        assert!(path.iter().all(|d| !d.is_diagonal()));
    }

    #[test]
    fn goes_around_walls_and_through_the_only_gap() {
        let rows = ["..#..", "..#..", ".....", "..#.."];
        let path = find_path(at(0, 0), at(4, 0), 0, 1000, diagonal(), grid(&rows)).unwrap();
        assert_eq!(walk(at(0, 0), &path), at(4, 0));
        assert!(path.len() >= 8);
        let mut p = at(0, 0);
        for d in &path {
            p = p.step(*d).unwrap();
            assert!(grid(&rows)(p));
        }
    }

    #[test]
    fn uses_a_diagonal_when_it_is_the_only_way() {
        let rows = [".#", "#."];
        assert_eq!(
            find_path(at(0, 0), at(1, 1), 0, 1000, diagonal(), grid(&rows)).unwrap(),
            vec![Direction::SouthEast]
        );
    }

    #[test]
    fn near_stops_next_to_a_blocked_goal() {
        let rows = ["....#"];
        let path = find_path(at(0, 0), at(4, 0), 1, 1000, diagonal(), grid(&rows)).unwrap();
        assert_eq!(walk(at(0, 0), &path), at(3, 0));
        assert_eq!(find_path(at(0, 0), at(4, 0), 0, 1000, diagonal(), grid(&rows)), None);
        assert_eq!(find_path(at(3, 0), at(4, 0), 1, 1000, diagonal(), grid(&rows)).unwrap(), vec![]);
    }

    #[test]
    fn no_way_and_other_floors() {
        let rows = [".#.", ".#.", ".#."];
        assert_eq!(find_path(at(0, 0), at(2, 0), 0, 1000, diagonal(), grid(&rows)), None);
        assert_eq!(find_path(at(0, 0), Position::new(102, 100, 8), 0, 1000, diagonal(), grid(&rows)), None);
        // The node budget bounds the search on open ground.
        let open = |_: Position| true;
        assert_eq!(
            find_path(Position::new(1000, 1000, 7), Position::new(1200, 1000, 7), 0, 50, diagonal(), open),
            None
        );
    }
}
