//! Grid paths for 2D games: A* over cells with per-cell costs from a callback, bounded by an
//! expansion budget, and smoothing of the result by the caller's line-of-sight test. Nothing
//! here knows a navmesh or a tilemap: costs and sight come in as closures.
//!
//! Cells are `(column, row)` with rows growing down, as the engine's 2D axes are. Results are
//! deterministic: neighbours expand in a fixed order, the open list breaks ties by `f`, then
//! `h`, then insertion order, and visited cells live in a `BTreeMap`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

use euc_math::Vec2;

pub type GridCell = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridPathQuery {
    pub start: GridCell,
    pub goal: GridCell,
    /// Diagonal steps, never across a blocked corner.
    pub diagonal: bool,
    /// Cells expanded before the search gives up with the closest cell it reached.
    pub max_expansions: u32,
    /// The cheapest cost any cell has, so the heuristic stays admissible; 0 or less turns the
    /// heuristic off (Dijkstra). A cell cheaper than this keeps the result deterministic but maybe
    /// not shortest.
    pub min_cost: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GridPath {
    /// From start to goal, both included.
    Found(Vec<GridCell>),
    /// Out of expansions: from start to the expanded cell nearest the goal.
    Partial(Vec<GridCell>),
    /// The start is impassable, or nothing joins start and goal.
    Unreachable,
}

/// Orthogonal neighbours first, then diagonals, each in a fixed order.
const STEPS: [(i32, i32); 8] = [
    (1, 0),
    (0, 1),
    (-1, 0),
    (0, -1),
    (1, 1),
    (-1, 1),
    (-1, -1),
    (1, -1),
];

/// One entry of the open list. The heap is a max-heap, so `Ord` puts the lowest `f`, then the
/// lowest `h`, then the earliest insertion on top.
#[derive(Clone, Copy, Debug)]
struct Open {
    f: f32,
    h: f32,
    seq: u64,
    g: f32,
    cell: GridCell,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.h.total_cmp(&self.h))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

#[derive(Clone, Copy, Debug)]
struct Visit {
    g: f32,
    parent: Option<GridCell>,
    closed: bool,
}

/// Octile distance between cells with diagonals, Manhattan without.
fn distance(a: GridCell, b: GridCell, diagonal: bool) -> f32 {
    let dx = (a.0 - b.0).unsigned_abs() as f32;
    let dy = (a.1 - b.1).unsigned_abs() as f32;
    if diagonal {
        let (lo, hi) = if dx < dy { (dx, dy) } else { (dy, dx) };
        hi + (std::f32::consts::SQRT_2 - 1.0) * lo
    } else {
        dx + dy
    }
}

/// A* over cells: `cost(cell)` is the cost of entering it, `None` when it cannot be entered.
pub fn find_grid_path(query: &GridPathQuery, cost: impl Fn(GridCell) -> Option<f32>) -> GridPath {
    // A cost that is negative or not finite cannot be entered.
    let cost = |cell: GridCell| cost(cell).filter(|c| c.is_finite() && *c >= 0.0);
    let (start, goal, diagonal) = (query.start, query.goal, query.diagonal);
    if cost(start).is_none() || cost(goal).is_none() {
        return GridPath::Unreachable;
    }
    if start == goal {
        return GridPath::Found(vec![start]);
    }
    let weight = query.min_cost.max(0.0);
    let heuristic = |cell: GridCell| distance(cell, goal, diagonal) * weight;

    let mut visits: BTreeMap<GridCell, Visit> = BTreeMap::new();
    let mut open = BinaryHeap::new();
    let mut seq = 0u64;
    visits.insert(
        start,
        Visit {
            g: 0.0,
            parent: None,
            closed: false,
        },
    );
    open.push(Open {
        f: heuristic(start),
        h: heuristic(start),
        seq,
        g: 0.0,
        cell: start,
    });

    // The expanded cell nearest the goal, for a partial answer.
    let mut nearest = (start, distance(start, goal, diagonal));
    let mut expansions = 0u32;
    while let Some(entry) = open.pop() {
        let visit = visits
            .get_mut(&entry.cell)
            .expect("pushed cells are visited");
        if visit.closed || entry.g > visit.g {
            continue;
        }
        if entry.cell == goal {
            return GridPath::Found(walk_back(&visits, goal));
        }
        if expansions >= query.max_expansions {
            return GridPath::Partial(walk_back(&visits, nearest.0));
        }
        visit.closed = true;
        expansions += 1;
        let to_goal = distance(entry.cell, goal, diagonal);
        if to_goal < nearest.1 {
            nearest = (entry.cell, to_goal);
        }

        let steps = if diagonal { &STEPS[..] } else { &STEPS[..4] };
        for &(dx, dy) in steps {
            let next = (entry.cell.0 + dx, entry.cell.1 + dy);
            let Some(enter) = cost(next) else {
                continue;
            };
            let step = if dx != 0 && dy != 0 {
                // Never across a blocked corner.
                if cost((entry.cell.0 + dx, entry.cell.1)).is_none()
                    || cost((entry.cell.0, entry.cell.1 + dy)).is_none()
                {
                    continue;
                }
                enter * std::f32::consts::SQRT_2
            } else {
                enter
            };
            let g = entry.g + step;
            match visits.get_mut(&next) {
                Some(seen) if seen.closed || seen.g <= g => continue,
                Some(seen) => {
                    seen.g = g;
                    seen.parent = Some(entry.cell);
                }
                None => {
                    visits.insert(
                        next,
                        Visit {
                            g,
                            parent: Some(entry.cell),
                            closed: false,
                        },
                    );
                }
            }
            seq += 1;
            let h = heuristic(next);
            open.push(Open {
                f: g + h,
                h,
                seq,
                g,
                cell: next,
            });
        }
    }
    GridPath::Unreachable
}

fn walk_back(visits: &BTreeMap<GridCell, Visit>, end: GridCell) -> Vec<GridCell> {
    let mut path = vec![end];
    let mut cell = end;
    while let Some(parent) = visits.get(&cell).and_then(|v| v.parent) {
        path.push(parent);
        cell = parent;
    }
    path.reverse();
    path
}

/// Points to walk: the cell centres of `path` with every point dropped that `clear(a, b)` lets a
/// straight segment skip.
pub fn smooth_grid_path(
    path: &[GridCell],
    center: impl Fn(GridCell) -> Vec2,
    clear: impl Fn(Vec2, Vec2) -> bool,
) -> Vec<Vec2> {
    let Some(&first) = path.first() else {
        return Vec::new();
    };
    let mut points = vec![center(first)];
    let mut from = 0;
    while from + 1 < path.len() {
        // Walk forward while the kept point still sees the next one; the step to a neighbour
        // is always kept, so a `clear` that refuses everything gives every centre back.
        let anchor = center(path[from]);
        let mut to = from + 1;
        while to + 1 < path.len() && clear(anchor, center(path[to + 1])) {
            to += 1;
        }
        points.push(center(path[to]));
        from = to;
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A generated map: `#` blocks, digits are costs, anything else costs 1.
    fn grid<'a>(rows: &'a [&'a str]) -> impl Fn(GridCell) -> Option<f32> + 'a {
        move |(col, row)| {
            let line = rows.get(usize::try_from(row).ok()?)?;
            match *line.as_bytes().get(usize::try_from(col).ok()?)? {
                b'#' => None,
                c @ b'1'..=b'9' => Some(f32::from(c - b'0')),
                _ => Some(1.0),
            }
        }
    }

    fn query(start: GridCell, goal: GridCell, diagonal: bool) -> GridPathQuery {
        GridPathQuery {
            start,
            goal,
            diagonal,
            max_expansions: 10_000,
            min_cost: 1.0,
        }
    }

    fn found(path: GridPath) -> Vec<GridCell> {
        match path {
            GridPath::Found(cells) => cells,
            other => panic!("expected a path, got {other:?}"),
        }
    }

    /// True when every step is to a neighbour and enters a passable cell.
    fn connected(cells: &[GridCell], cost: &impl Fn(GridCell) -> Option<f32>) -> bool {
        cells.windows(2).all(|w| {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            dx.abs() <= 1 && dy.abs() <= 1 && (dx, dy) != (0, 0) && cost(w[1]).is_some()
        })
    }

    #[test]
    fn straight_corridor_path() {
        let rows = ["#######", "#.....#", "#######"];
        let cells = found(find_grid_path(&query((1, 1), (5, 1), true), grid(&rows)));
        assert_eq!(cells, [(1, 1), (2, 1), (3, 1), (4, 1), (5, 1)]);
        assert_eq!(
            find_grid_path(&query((3, 1), (3, 1), false), grid(&rows)),
            GridPath::Found(vec![(3, 1)])
        );
    }

    #[test]
    fn diagonals_do_not_cut_corners() {
        // The only way from (1, 1) to (2, 2) diagonally passes the blocked corner (2, 1).
        let rows = ["#####", "#.#.#", "#...#", "#####"];
        let cost = grid(&rows);
        let cells = found(find_grid_path(&query((1, 1), (3, 1), true), &cost));
        assert!(connected(&cells, &cost));
        for w in cells.windows(2) {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            if dx != 0 && dy != 0 {
                assert!(cost((w[0].0 + dx, w[0].1)).is_some(), "{cells:?}");
                assert!(cost((w[0].0, w[0].1 + dy)).is_some(), "{cells:?}");
            }
        }
        assert_eq!(cells, [(1, 1), (1, 2), (2, 2), (3, 2), (3, 1)]);
    }

    #[test]
    fn costs_steer_around_slow_cells() {
        // A straight line through 9s, or a detour of ones.
        let rows = ["#######", "#.....#", "#.999.#", "#.....#", "#######"];
        let cells = found(find_grid_path(&query((1, 2), (5, 2), false), grid(&rows)));
        assert!(!cells.contains(&(3, 2)), "{cells:?}");
        assert_eq!(cells.len(), 7);
    }

    #[test]
    fn unreachable_goal() {
        let rows = ["#######", "#..#..#", "#######"];
        assert_eq!(
            find_grid_path(&query((1, 1), (5, 1), true), grid(&rows)),
            GridPath::Unreachable
        );
        // A goal that cannot be entered is unreachable at once.
        assert_eq!(
            find_grid_path(&query((1, 1), (3, 1), true), grid(&rows)),
            GridPath::Unreachable
        );
    }

    #[test]
    fn impassable_start_is_unreachable() {
        let rows = ["#####", "#...#", "#####"];
        assert_eq!(
            find_grid_path(&query((0, 1), (3, 1), true), grid(&rows)),
            GridPath::Unreachable
        );
    }

    #[test]
    fn budget_returns_partial_towards_goal() {
        // An open field with no edges: only the budget stops it.
        let open = |_: GridCell| Some(1.0);
        let mut q = query((0, 0), (40, 0), true);
        q.max_expansions = 10;
        let GridPath::Partial(cells) = find_grid_path(&q, open) else {
            panic!("expected a partial path");
        };
        assert_eq!(cells.first(), Some(&(0, 0)));
        let end = *cells.last().unwrap();
        assert!(end.0 > 0, "{cells:?}");
        assert!(distance(end, q.goal, true) < distance(q.start, q.goal, true));
        assert!(connected(&cells, &open));
        q.max_expansions = 0;
        assert_eq!(find_grid_path(&q, open), GridPath::Partial(vec![(0, 0)]));
    }

    #[test]
    fn results_repeat_exactly() {
        let rows = [
            "############",
            "#....2.....#",
            "#.##.#.###.#",
            "#..3.#...#.#",
            "#.####.#.#.#",
            "#......#...#",
            "############",
        ];
        for diagonal in [false, true] {
            let q = query((1, 1), (10, 5), diagonal);
            let a = find_grid_path(&q, grid(&rows));
            let b = find_grid_path(&q, grid(&rows));
            assert_eq!(a, b);
            assert!(connected(&found(a), &grid(&rows)));
        }
    }

    #[test]
    fn ties_break_the_same_way() {
        // A symmetric open field has many shortest paths; the search always picks one.
        let open = |(c, r): GridCell| ((0..6).contains(&c) && (0..6).contains(&r)).then_some(1.0);
        let straight = found(find_grid_path(&query((0, 0), (5, 5), false), open));
        assert_eq!(straight.len(), 11);
        // Ties on f break toward the lower h, so it runs along x first, then down.
        assert_eq!(
            straight,
            [
                (0, 0),
                (1, 0),
                (2, 0),
                (3, 0),
                (4, 0),
                (5, 0),
                (5, 1),
                (5, 2),
                (5, 3),
                (5, 4),
                (5, 5)
            ]
        );
        let diagonal = found(find_grid_path(&query((0, 0), (5, 3), true), open));
        assert_eq!(diagonal, [(0, 0), (1, 0), (2, 1), (3, 1), (4, 2), (5, 3)]);
    }

    #[test]
    fn smoothing_keeps_corners_and_drops_open_runs() {
        // An L-shaped corridor: along the top, then down the right side.
        let rows = ["#######", "#.....#", "####..#", "####..#", "#######"];
        let cost = grid(&rows);
        let cells = found(find_grid_path(&query((1, 1), (5, 3), false), &cost));
        let center = |(c, r): GridCell| Vec2::new(c as f32 + 0.5, r as f32 + 0.5);
        // Sight: every cell a densely sampled segment passes through can be entered.
        let clear = |a: Vec2, b: Vec2| {
            (0..=64).all(|i| {
                let p = a.lerp(b, i as f32 / 64.0);
                cost((p.x.floor() as i32, p.y.floor() as i32)).is_some()
            })
        };
        let points = smooth_grid_path(&cells, center, clear);
        assert_eq!(points.first(), Some(&center((1, 1))));
        assert_eq!(points.last(), Some(&center((5, 3))));
        assert!(points.len() < cells.len(), "{points:?}");
        assert!(points.windows(2).all(|w| clear(w[0], w[1])), "{points:?}");
        // The corner stays: the start cannot see the goal.
        assert!(points.len() >= 3, "{points:?}");
        // A `clear` that refuses everything gives every centre back.
        let all = smooth_grid_path(&cells, center, |_, _| false);
        assert_eq!(all.len(), cells.len());
        assert!(smooth_grid_path(&[], center, clear).is_empty());
    }
}
