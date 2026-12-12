use euc_math::Vec2;
use euc_nav::{find_grid_path, smooth_grid_path, GridCell, GridPath, GridPathQuery};
use euc_tilemap::Moved;

use crate::{body_radius, rate, remove_into, TopDownGrid, TopDownWorld, PIECE_RADII};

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
    /// GAME-57: the goal of the last plan, whether that plan reached it in full, whether it was
    /// unreachable, the pinned steers in a row, and how many of those give up.
    goal: Option<Vec2>,
    found: bool,
    unreachable: bool,
    pinned_run: u32,
    give_up: Option<u32>,
}

/// Where a [`GridPathFollower`]'s walk stands (GAME-57).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowStatus {
    /// No plan yet.
    Idle,
    /// On the way.
    Walking,
    /// Passed the last point of a plan that reached the goal.
    Arrived,
    /// The goal is unreachable, or the body stayed pinned for the give-up count.
    Stuck,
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
            goal: None,
            found: false,
            unreachable: false,
            pinned_run: 0,
            give_up: None,
        }
    }

    /// Gives up (GAME-57): after `pinned_steers` calls to [`GridPathFollower::steer`] in a row
    /// that leave the body pinned, re-plans included, [`GridPathFollower::status`] is
    /// [`FollowStatus::Stuck`]. 0 never gives up (the default).
    pub fn with_give_up(self, pinned_steers: u32) -> Self {
        Self {
            give_up: (pinned_steers > 0).then_some(pinned_steers),
            ..self
        }
    }

    /// Where the walk stands (GAME-57). A plan toward a new goal starts it again; the
    /// follower's own re-plans toward the same goal keep the pinned count.
    pub fn status(&self) -> FollowStatus {
        if self.goal.is_none() {
            FollowStatus::Idle
        } else if self.unreachable || self.give_up.is_some_and(|n| self.pinned_run >= n) {
            FollowStatus::Stuck
        } else if self.found && !self.points.is_empty() && self.next >= self.points.len() {
            FollowStatus::Arrived
        } else {
            FollowStatus::Walking
        }
    }

    /// Plans from `from` to `to` over the world's cells with NAV-14's `find_grid_path`, and
    /// smooths with a sight test that is true only when a circle of `radius` can travel the
    /// straight segment without touching a `solid` cell or any blocker (whatever its
    /// `blocks_rays`), and is never clear when the body would be blocked. The start cell is
    /// always enterable; a goal cell that is not plans to its enterable neighbour nearest `to`
    /// ([`GridPathFollower::plan_near`] with a ring of 1). Keeps the old path when the new one
    /// is `Unreachable`. Returns the search's answer.
    pub fn plan(
        &mut self,
        world: &(impl TopDownGrid + ?Sized),
        from: Vec2,
        to: Vec2,
        radius: f32,
        max_expansions: u32,
    ) -> GridPath {
        self.plan_near(world, from, to, radius, max_expansions, 1)
    }

    /// [`GridPathFollower::plan`], with a goal cell that cannot be entered replaced by the
    /// enterable cell nearest `to` within `max_ring` cells of it (rings of Chebyshev distance
    /// 1, 2, ... round the goal cell; cells are square). Ties in distance to `to` go to the cell
    /// nearest `from`, then to the first in ring order, so the choice is deterministic. With no
    /// enterable cell in reach, or a `max_ring` of 0, the answer is `Unreachable`.
    ///
    /// The search reads up to `(2 × max_ring + 1)²` cells, all of them when nothing in reach is
    /// enterable (a goal far off the map), so keep `max_ring` to the size of the obstacles a goal
    /// can sit in: a few cells.
    pub fn plan_near(
        &mut self,
        world: &(impl TopDownGrid + ?Sized),
        from: Vec2,
        to: Vec2,
        radius: f32,
        max_expansions: u32,
        max_ring: u32,
    ) -> GridPath {
        self.since = 0;
        self.pinned = false;
        if self.goal != Some(to) {
            self.pinned_run = 0;
        }
        self.goal = Some(to);
        self.found = false;
        self.unreachable = false;
        let result = self.plan_inner(world, from, to, radius, max_expansions, max_ring);
        match &result {
            GridPath::Unreachable => self.unreachable = true,
            GridPath::Found(_) => self.found = true,
            GridPath::Partial(_) => {}
        }
        result
    }

    fn plan_inner(
        &mut self,
        world: &(impl TopDownGrid + ?Sized),
        from: Vec2,
        to: Vec2,
        radius: f32,
        max_expansions: u32,
        max_ring: u32,
    ) -> GridPath {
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
            match nearest_enterable(world, goal_cell, from, to, max_ring, &cost) {
                Some(cell) => cell,
                None => return GridPath::Unreachable,
            }
        };
        let min_cost = world.min_path_cost();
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
        let mut pinned = false;
        let out = match last {
            Some(moved) if moved.blocked => match moved.normal {
                Some(normal) => {
                    let slid = remove_into(wish, normal);
                    if slid.length() < PINNED * wish.length() {
                        self.pinned = true;
                        pinned = true;
                    }
                    slid
                }
                None => wish,
            },
            _ => wish,
        };
        self.pinned_run = if pinned {
            self.pinned_run.saturating_add(1)
        } else {
            0
        };
        out
    }
}

/// True only when a circle of `radius` can travel from `a` to `b` without touching a solid
/// cell or any blocker: `move_circle` in pieces of at most [`PIECE_RADII`] radii.
/// The enterable cell within `max_ring` rings of `goal` whose centre is nearest `to`, ties to
/// the one nearest `from`, then the first in ring order. Rings are searched outwards. Once ring
/// `r` has a candidate, no cell beyond ring ⌊(r + 1)√2⌋ can be nearer: a ring-`k` centre is at
/// least `k` cells from the goal cell's centre, `to` is within `√2 / 2` cells of that centre,
/// and the candidate is at most `r√2 + √2 / 2` cells from `to`.
fn nearest_enterable(
    world: &(impl TopDownGrid + ?Sized),
    goal: GridCell,
    from: Vec2,
    to: Vec2,
    max_ring: u32,
    cost: &impl Fn(GridCell) -> Option<f32>,
) -> Option<GridCell> {
    let max_ring = i32::try_from(max_ring).unwrap_or(i32::MAX);
    let mut best: Option<(GridCell, f32, f32)> = None;
    let mut last_ring = max_ring;
    // Whether `last_ring` has been cut to the reach of the first ring with a candidate.
    let mut bounded = false;
    let mut ring = 1;
    while ring <= last_ring {
        for cell in ring_cells(goal, ring) {
            if cost(cell).is_none() {
                continue;
            }
            let center = world.cell_center(cell);
            let (d_goal, d_walker) = (center.distance_squared(to), center.distance_squared(from));
            let better = best.is_none_or(|(_, g, w)| d_goal < g || (d_goal == g && d_walker < w));
            if better {
                best = Some((cell, d_goal, d_walker));
            }
        }
        if best.is_some() && !bounded {
            let reach = ((ring as f32 + 1.0) * std::f32::consts::SQRT_2).floor() as i32;
            last_ring = reach.clamp(ring, max_ring);
            bounded = true;
        }
        ring += 1;
    }
    best.map(|(cell, _, _)| cell)
}

/// The cells at Chebyshev distance `ring` from `c`, in a fixed order: the eight NAV-14 step
/// directions scaled to the ring first (so ring 1 is [`STEPS`]), then the rest of each side.
fn ring_cells(c: GridCell, ring: i32) -> impl Iterator<Item = GridCell> {
    let corners_and_axes = STEPS
        .into_iter()
        .map(move |(dx, dy)| (c.0 + dx * ring, c.1 + dy * ring));
    let sides = (-ring + 1..ring).filter(|&t| t != 0).flat_map(move |t| {
        [
            (c.0 + ring, c.1 + t),
            (c.0 + t, c.1 + ring),
            (c.0 - ring, c.1 + t),
            (c.0 + t, c.1 - ring),
        ]
    });
    corners_and_axes.chain(sides)
}

fn clear(world: &(impl TopDownWorld + ?Sized), a: Vec2, b: Vec2, radius: f32) -> bool {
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
