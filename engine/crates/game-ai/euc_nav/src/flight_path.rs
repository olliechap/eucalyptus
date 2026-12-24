//! Ways through a [`FlightVolume`]: A* over its open cubes, in slices, then shortened by line of
//! sight (NAV-26).

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use euc_math::WorldPos;
use thiserror::Error;

use crate::flight::{voxel_of, Cube, FlightVolume};

/// Points along a found way that one shortcut may look past without seeing them.
const LOOK_PAST: usize = 6;
/// Times each corner is drawn in towards the straight line past it, and how finely.
const TIGHTEN_PASSES: usize = 2;
const TIGHTEN_STEPS: usize = 6;
/// How much more the way left counts than the way come. Searches take a small part of the nodes a
/// shortest way would, for ways a few percent longer: `ways_are_short_clear_and_always_found`
/// (euc_nav_build) measures both.
const GREED: f64 = 1.5;
const NONE: u32 = u32::MAX;

/// Why a flyer has no way to its goal.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum FlightFailure {
    #[error("the flyer is in something solid, with no open space near")]
    NoStart,
    #[error("no open space near the goal")]
    NoGoal,
    #[error("the goal is in a space that cannot be reached")]
    Unreachable,
    #[error("the search ran out of nodes without getting nearer")]
    BudgetExceeded,
}

/// What a search has found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightSearchStatus {
    /// Nothing asked, or not finished: step it again.
    Searching,
    /// [`FlightSearch::path`] is a way to the goal.
    Found,
    /// The node limit was reached: the path goes to the nearest point to the goal found.
    Partial,
    Failed(FlightFailure),
}

#[derive(Clone, Copy, Debug)]
struct Node {
    cube: Cube,
    id: u32,
    parent: u32,
    /// Cost from the start to `at`.
    cost: f64,
    /// Where the way comes into the cube.
    at: [f64; 3],
    /// Where it leaves the parent, straight across the face from `at`.
    from: [f64; 3],
    closed: bool,
}

#[derive(Clone, Copy, Debug)]
struct Open {
    total: f64,
    left: f64,
    node: u32,
    id: u32,
}

impl PartialEq for Open {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Open {
    /// Greatest is searched first: the least total, then the nearest to the goal, then the
    /// lowest cube, so ties do not depend on the order things were found in.
    fn cmp(&self, o: &Self) -> Ordering {
        o.total
            .total_cmp(&self.total)
            .then(o.left.total_cmp(&self.left))
            .then(o.id.cmp(&self.id))
            .then(o.node.cmp(&self.node))
    }
}

/// One search at a time through a [`FlightVolume`], and the buffers it needs. Kept and reused, it
/// allocates nothing once they have grown.
#[derive(Clone, Debug)]
pub struct FlightSearch {
    status: FlightSearchStatus,
    goal: [f64; 3],
    goal_id: u32,
    max_nodes: usize,
    expanded: usize,
    round: u32,
    /// Per open cube: the search that last reached it, and its place in `nodes`.
    seen: Vec<(u32, u32)>,
    nodes: Vec<Node>,
    open: BinaryHeap<Open>,
    nearest: (f64, u32),
    points: Vec<[f64; 3]>,
    path: Vec<WorldPos>,
}

impl Default for FlightSearch {
    fn default() -> Self {
        Self {
            status: FlightSearchStatus::Searching,
            goal: [0.0; 3],
            goal_id: NONE,
            max_nodes: 0,
            expanded: 0,
            round: 0,
            seen: Vec::new(),
            nodes: Vec::new(),
            open: BinaryHeap::new(),
            nearest: (f64::INFINITY, 0),
            points: Vec::new(),
            path: Vec::new(),
        }
    }
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

impl FlightSearch {
    /// Starts a search from one open point to another, dropping the last one. Between spaces
    /// that do not join it fails at once. `max_nodes` is where it settles for a partial way.
    pub fn begin(
        &mut self,
        volume: &FlightVolume,
        from: WorldPos,
        to: WorldPos,
        max_nodes: usize,
    ) -> FlightSearchStatus {
        self.nodes.clear();
        self.open.clear();
        self.path.clear();
        self.expanded = 0;
        self.max_nodes = max_nodes.max(1);
        let cube_at = |p| voxel_of(volume.local(p)).and_then(|v| volume.cube(v));
        self.status = match (cube_at(from), cube_at(to)) {
            (None, _) => FlightSearchStatus::Failed(FlightFailure::NoStart),
            (_, None) => FlightSearchStatus::Failed(FlightFailure::NoGoal),
            (Some(a), Some(b)) if volume.space(from) != volume.space(to) => {
                debug_assert_ne!(a, b);
                FlightSearchStatus::Failed(FlightFailure::Unreachable)
            }
            (Some(start), Some(end)) => {
                if self.seen.len() != volume.open_cubes() || self.round == u32::MAX {
                    self.seen.clear();
                    self.seen.resize(volume.open_cubes(), (0, 0));
                    self.round = 0;
                }
                self.round += 1;
                self.goal = volume.local(to);
                self.goal_id = volume.cube_id(&end);
                let at = volume.local(from);
                let id = volume.cube_id(&start);
                let left = dist(at, self.goal);
                self.nearest = (left, 0);
                self.reach(start, id, NONE, 0.0, at, at);
                FlightSearchStatus::Searching
            }
        };
        self.status
    }

    /// Nodes the search has taken from its open list so far.
    pub fn nodes(&self) -> usize {
        self.expanded
    }

    pub fn status(&self) -> FlightSearchStatus {
        self.status
    }

    /// The way found, from the start to the goal: straight between each point and the next,
    /// clear of anything solid.
    pub fn path(&self) -> &[WorldPos] {
        &self.path
    }

    fn reach(&mut self, cube: Cube, id: u32, parent: u32, cost: f64, from: [f64; 3], at: [f64; 3]) {
        let node = Node {
            cube,
            id,
            parent,
            cost,
            at,
            from,
            closed: false,
        };
        let seen = &mut self.seen[id as usize];
        let i = if seen.0 == self.round {
            let old = &mut self.nodes[seen.1 as usize];
            if old.closed || old.cost <= cost {
                return;
            }
            *old = node;
            seen.1
        } else {
            *seen = (self.round, self.nodes.len() as u32);
            self.nodes.push(node);
            seen.1
        };
        let left = dist(at, self.goal);
        self.open.push(Open {
            total: cost + left * GREED,
            left,
            node: i,
            id,
        });
    }

    /// Searches on for up to `budget` nodes. Returns how many it took.
    pub fn step(&mut self, volume: &FlightVolume, budget: usize) -> usize {
        let before = self.expanded;
        while self.status == FlightSearchStatus::Searching && self.expanded - before < budget {
            let Some(top) = self.open.pop() else {
                // Only when nothing was asked: the goal is known to be in reach.
                break;
            };
            let node = self.nodes[top.node as usize];
            // An entry left behind when its cube was reached a shorter way.
            if node.closed {
                continue;
            }
            self.nodes[top.node as usize].closed = true;
            self.expanded += 1;
            if top.left < self.nearest.0 {
                self.nearest = (top.left, top.node);
            }
            if node.id == self.goal_id {
                self.finish(volume, top.node, true);
                break;
            }
            if self.expanded >= self.max_nodes {
                if self.nearest.1 == 0 {
                    self.status = FlightSearchStatus::Failed(FlightFailure::BudgetExceeded);
                } else {
                    self.finish(volume, self.nearest.1, false);
                }
                break;
            }
            volume.neighbours(&node.cube, |cube, axis| {
                // Straight across the shared face: to it inside this cube, then over it.
                let at = cube.clamp(node.at, 0.5);
                let mut from = at;
                from[axis] = node.cube.clamp(at, 0.5)[axis];
                let id = volume.cube_id(&cube);
                let cost = node.cost + dist(node.at, from) + dist(from, at);
                self.reach(cube, id, top.node, cost, from, at);
            });
        }
        self.expanded - before
    }

    fn finish(&mut self, volume: &FlightVolume, last: u32, found: bool) {
        self.points.clear();
        if found {
            self.points.push(self.goal);
        }
        let mut at = last;
        while at != NONE {
            let node = &self.nodes[at as usize];
            self.points.push(node.at);
            if node.parent != NONE {
                self.points.push(node.from);
            }
            at = node.parent;
        }
        self.points.reverse();
        self.points.dedup();
        self.shorten(volume);
        for _ in 0..TIGHTEN_PASSES {
            self.tighten(volume);
        }
        self.shorten(volume);
        self.path
            .extend(self.points.iter().map(|&p| volume.world(p)));
        self.status = if found {
            FlightSearchStatus::Found
        } else {
            FlightSearchStatus::Partial
        };
    }

    /// Leaves out the points it can see past.
    fn shorten(&mut self, volume: &FlightVolume) {
        let points = &mut self.points;
        let (mut kept, mut at) = (1, 0);
        while at + 1 < points.len() {
            let (from, mut far, mut to) = (points[at], at + 1, at + 2);
            while to < points.len() && to <= far + LOOK_PAST {
                if volume.sweep(from, points[to]).clear >= 1.0 {
                    far = to;
                }
                to += 1;
            }
            at = far;
            points[kept] = points[far];
            kept += 1;
        }
        points.truncate(kept.min(points.len()));
    }

    /// Draws each corner in as far as both its sides stay clear.
    fn tighten(&mut self, volume: &FlightVolume) {
        let points = &mut self.points;
        for i in 1..points.len().saturating_sub(1) {
            let (a, corner, b) = (points[i - 1], points[i], points[i + 1]);
            let ab: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
            let len2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
            if len2 <= 0.0 {
                continue;
            }
            let t = (0..3).map(|k| (corner[k] - a[k]) * ab[k]).sum::<f64>() / len2;
            let t = t.clamp(0.0, 1.0);
            let line: [f64; 3] = std::array::from_fn(|k| a[k] + ab[k] * t);
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..TIGHTEN_STEPS {
                let mid = (lo + hi) * 0.5;
                let q = std::array::from_fn(|k| corner[k] + (line[k] - corner[k]) * mid);
                let clear = |to| volume.sweep(q, to).clear >= 1.0;
                if voxel_of(q).is_some_and(|v| volume.open_voxel(v))
                    && volume.settle(q) == q
                    && clear(a)
                    && clear(b)
                {
                    lo = mid;
                    points[i] = q;
                } else {
                    hi = mid;
                }
            }
        }
    }
}
