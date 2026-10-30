use euc_math::Vec2;
use euc_nav::{find_grid_path, smooth_grid_path, GridCell, GridPath, GridPathQuery};
use euc_tilemap::{CollisionWorld, Moved};

use crate::{body_radius, rate, remove_into, PIECE_RADII};

/// NAV-14's neighbour order: orthogonal, then diagonal.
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
/// A wish cut below this share of its length by a contact pins the follower.
const PINNED: f32 = 0.1;

/// Walks a smoothed grid path and asks for a new one on a cadence. Bodies do not collide with
/// one another in this crate: a follower slides only off cells and blockers. Not
/// `euc_gameplay_grid::PathFollower`, which steps a grid mover cell by cell.
#[derive(Clone, Debug, PartialEq)]
pub struct GridPathFollower {
    points: Vec<Vec2>,
    next: usize,
    since: u32,
    replan_ticks: u32,
    pinned: bool,
    early_used: bool,
}

impl GridPathFollower {
    pub fn new(replan_ticks: u32) -> Self {
        Self {
            points: Vec::new(),
            next: 0,
            since: 0,
            replan_ticks,
            pinned: false,
            early_used: false,
        }
    }

    /// Plans from `from` to `to` over the world's cells with NAV-14's `find_grid_path`, and
    /// smooths with a sight test that is true only when a circle of `radius` can travel the
    /// straight segment without touching a `solid` cell or any blocker (whatever its
    /// `blocks_rays`), and is never clear when the body would be blocked. The start cell is
    /// always enterable; a goal cell that is not plans to its enterable neighbour nearest `to`.
    /// Keeps the old path when the new one is `Unreachable`. Returns the search's answer.
    pub fn plan(
        &mut self,
        world: &CollisionWorld,
        from: Vec2,
        to: Vec2,
        radius: f32,
        max_expansions: u32,
    ) -> GridPath {
        self.since = 0;
        self.pinned = false;
        let radius = body_radius(radius);
        let start = world.cell_at(from);
        let goal_cell = world.cell_at(to);
        let cost = |cell: GridCell| {
            if cell == start {
                Some(world.path_cost(cell).unwrap_or(1.0))
            } else {
                world.path_cost(cell)
            }
        };
        let goal = if cost(goal_cell).is_some() {
            goal_cell
        } else {
            let mut best: Option<(GridCell, f32)> = None;
            for (dx, dy) in STEPS {
                let cell = (goal_cell.0 + dx, goal_cell.1 + dy);
                if cost(cell).is_none() {
                    continue;
                }
                let d = (world.cell_center(cell) - to).length();
                if best.is_none_or(|(_, b)| d < b) {
                    best = Some((cell, d));
                }
            }
            match best {
                Some((cell, _)) => cell,
                None => return GridPath::Unreachable,
            }
        };
        let classes = world.classes();
        let min_cost = (0..=255u8)
            .filter_map(|v| classes.get(v).path_cost)
            .filter(|c| c.is_finite() && *c >= 0.0)
            .fold(f32::INFINITY, f32::min);
        let query = GridPathQuery {
            start,
            goal,
            diagonal: true,
            max_expansions,
            min_cost: if min_cost.is_finite() { min_cost } else { 0.0 },
        };
        let result = find_grid_path(&query, cost);
        let (cells, found) = match &result {
            GridPath::Found(cells) => (cells, true),
            GridPath::Partial(cells) => (cells, false),
            GridPath::Unreachable => return result,
        };
        let reaches_goal = found && goal == goal_cell;
        let last = *cells.last().expect("paths hold their start");
        let end = if reaches_goal {
            to
        } else {
            world.cell_center(last)
        };
        self.points = if cells.len() == 1 {
            vec![from, end]
        } else {
            let center = |cell: GridCell| {
                if cell == start {
                    from
                } else if cell == last {
                    end
                } else {
                    world.cell_center(cell)
                }
            };
            smooth_grid_path(cells, center, |a, b| clear(world, a, b, radius))
        };
        self.next = 1;
        result
    }

    /// `from`, the smoothed interior points, then `to` when the path reaches the goal cell
    /// (otherwise the last cell's centre); empty before the first path.
    pub fn points(&self) -> &[Vec2] {
        &self.points
    }

    /// Counts one tick; true when `replan_ticks` have passed since the last plan, or on the
    /// first call after `steer` found the follower pinned (at most one early re-plan per
    /// cadence, so a follower stuck on a thin blocker does not search every tick).
    pub fn tick(&mut self) -> bool {
        self.since = self.since.saturating_add(1);
        if self.since >= self.replan_ticks {
            self.early_used = false;
            return true;
        }
        if self.pinned && !self.early_used {
            self.pinned = false;
            self.early_used = true;
            return true;
        }
        false
    }

    /// The wish (length at most 1) toward the next point; zero with no path or at the end. A
    /// point is passed within `reach`, or once overshot (the offset from it has a positive dot
    /// product with the segment toward it). After a blocked move, the part of the wish into
    /// the contact normal is removed, so the body slides off the cell or blocker that blocked
    /// it; when what is left is shorter than 0.1 of the wish's length, the follower is pinned
    /// and re-plans early.
    pub fn steer(&mut self, pos: Vec2, reach: f32, last: Option<&Moved>) -> Vec2 {
        let reach = rate(reach);
        while self.next < self.points.len() {
            let point = self.points[self.next];
            let segment = point - self.points[self.next - 1];
            if (point - pos).length() <= reach || (pos - point).dot(segment) > 0.0 {
                self.next += 1;
            } else {
                break;
            }
        }
        let Some(&point) = self.points.get(self.next) else {
            return Vec2::ZERO;
        };
        let wish = (point - pos).normalize_or_zero();
        match last {
            Some(moved) if moved.blocked => match moved.normal {
                Some(normal) => {
                    let slid = remove_into(wish, normal);
                    if slid.length() < PINNED * wish.length() {
                        self.pinned = true;
                    }
                    slid
                }
                None => wish,
            },
            _ => wish,
        }
    }
}

/// True only when a circle of `radius` can travel from `a` to `b` without touching a solid
/// cell or any blocker: `move_circle` in pieces of at most [`PIECE_RADII`] radii.
fn clear(world: &CollisionWorld, a: Vec2, b: Vec2, radius: f32) -> bool {
    let delta = b - a;
    let pieces = (delta.length() / (PIECE_RADII * radius))
        .ceil()
        .clamp(1.0, 1024.0);
    let part = delta * (1.0 / pieces);
    let mut pos = a;
    for _ in 0..pieces as u32 {
        let moved = world.move_circle(pos, radius, part);
        if moved.blocked {
            return false;
        }
        pos = moved.pos;
    }
    true
}
