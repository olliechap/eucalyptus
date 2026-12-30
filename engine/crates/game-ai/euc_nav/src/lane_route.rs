//! Routes on time through a [`LaneGraph`] (NAV-06, NAV-27): A* over lanes and changes of lanes, on
//! lists that are kept from one search to the next, and in parts if the caller wants to spread a
//! long one over several ticks.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use euc_math::WorldPos;

use crate::lane::MIN_ROUTE_SPEED_MPS;
use crate::lane_follow::{flatten_route, LaneRoute, LaneRouteStep, RouteVia};
use crate::{
    ConnectorKind, Lane, LaneCost, LaneGraph, LaneId, LaneSettings, NavError, SignalState,
};

/// What a node's `way` holds in place of the number of a way out.
const NO_WAY: u32 = u32::MAX;
const TO_GOAL: u32 = u32::MAX - 1;
const CHANGE: u32 = u32::MAX - 2;

/// A lane, entered at its beginning or by a change of lanes, or the goal, or the start.
#[derive(Clone, Copy, Debug)]
struct Node {
    /// Seconds from the start.
    cost_s: f64,
    /// Where the lane is entered.
    entry_m: f32,
    parent: u32,
    /// How it is reached from there: the number of the way out of that lane, or one of the above.
    way: u32,
    /// The number of the search that last touched it, one more once that has closed it. A node of
    /// an older search is as new.
    seen: u32,
}

const NEW: Node = Node {
    cost_s: f64::INFINITY,
    entry_m: 0.0,
    parent: 0,
    way: NO_WAY,
    seen: 0,
};

/// A search under way, and the state of the graph it belongs to.
#[derive(Clone, Copy, Debug)]
struct Search {
    revision: u64,
    slots: usize,
    start: usize,
    settings: LaneSettings,
    cost: LaneCost,
    goal: usize,
    goal_m: f32,
    goal_pos: WorldPos,
    max_speed: f64,
}

/// Finds routes in a [`LaneGraph`] and keeps its lists between them. The routes are those of
/// [`LaneGraph::route`]. Keep one for each user, not one for each route: it holds about 64 bytes
/// for each lane slot of the graph, and up to twice that while the graph grows.
#[derive(Clone, Debug, Default)]
pub struct LanePlanner {
    /// Two for each lane slot (entered at its beginning, and by a change), the goal, and the start: a
    /// route may come round to the beginning of the lane that it starts on (NAV-28).
    nodes: Vec<Node>,
    open: BinaryHeap<Open>,
    /// The number of the last search. Always even.
    number: u32,
    search: Option<Search>,
    /// The nodes of a route from its end, while it is made.
    chain: Vec<u32>,
}

fn speed_of(lane: &Lane) -> f32 {
    lane.speed_limit_mps().max(MIN_ROUTE_SPEED_MPS)
}

fn usable(lane: &Lane, cost: &LaneCost) -> bool {
    cost.kinds.contains(lane.kind()) && lane.width_m() >= cost.width_m
}

impl LanePlanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// [`LaneGraph::route`]. Drops a search under way.
    pub fn route(
        &mut self,
        graph: &LaneGraph,
        from: (LaneId, f32),
        to: (LaneId, f32),
        cost: &LaneCost,
    ) -> Result<LaneRoute, NavError> {
        self.begin(graph, from, to, cost)?;
        loop {
            if let Some(done) = self.go_on(graph, &mut { u32::MAX }) {
                return done;
            }
        }
    }

    /// Begins a search that [`Self::go_on`] works off. Drops one under way.
    pub fn begin(
        &mut self,
        graph: &LaneGraph,
        from: (LaneId, f32),
        to: (LaneId, f32),
        cost: &LaneCost,
    ) -> Result<(), NavError> {
        self.search = None;
        self.open.clear();
        let start = graph.slot_of(from.0).ok_or(NavError::StaleLane(from.0))?;
        let goal = graph.slot_of(to.0).ok_or(NavError::StaleLane(to.0))?;
        let lane = |id: LaneId| graph.lane(id).ok_or(NavError::StaleLane(id));
        let (start_lane, goal_lane) = (lane(from.0)?, lane(to.0)?);
        if !usable(start_lane, cost) || !usable(goal_lane, cost) {
            return Err(NavError::NoLaneRoute);
        }
        let start_m = from.1.clamp(0.0, start_lane.length_m());
        let goal_m = to.1.clamp(0.0, goal_lane.length_m());
        let slots = graph.slot_count();
        if self.nodes.len() < slots * 2 + 2 {
            self.nodes.resize(slots * 2 + 2, NEW);
        }
        self.number = self.number.wrapping_add(2);
        if self.number == 0 {
            // The numbers begin again, and an old one may not look like a new one.
            self.nodes.fill(NEW);
            self.number = 2;
        }
        let search = Search {
            revision: graph.revision(),
            slots,
            start,
            settings: *graph.settings(),
            cost: *cost,
            goal,
            goal_m,
            goal_pos: goal_lane.point_at(goal_m),
            max_speed: f64::from(graph.max_speed_mps().max(MIN_ROUTE_SPEED_MPS)),
        };
        let node = search.start_node();
        self.nodes[node] = Node {
            cost_s: 0.0,
            entry_m: start_m,
            seen: self.number,
            ..NEW
        };
        self.open.push(Open {
            f: search.left_s(start_lane, start_m),
            node: node as u32,
        });
        self.search = Some(search);
        Ok(())
    }

    /// Searches on, at most `nodes` nodes, and takes from `nodes` what it used. None while it is
    /// not done. Fails with [`NavError::LanesChanged`] if a chunk came or went since it began, and
    /// with [`NavError::NoLaneRoute`] if no search is under way.
    ///
    /// Give it the graph that the search began with: another one with the same revision and number
    /// of slots is not noticed, and the route may be wrong. Congestion and signals count as they are
    /// when the search comes to them.
    pub fn go_on(
        &mut self,
        graph: &LaneGraph,
        nodes: &mut u32,
    ) -> Option<Result<LaneRoute, NavError>> {
        let Some(search) = self.search else {
            return Some(Err(NavError::NoLaneRoute));
        };
        let done = if (graph.revision(), graph.slot_count()) != (search.revision, search.slots) {
            Err(NavError::LanesChanged)
        } else {
            self.search_on(graph, &search, nodes)?
        };
        self.search = None;
        Some(done)
    }

    fn search_on(
        &mut self,
        graph: &LaneGraph,
        search: &Search,
        nodes: &mut u32,
    ) -> Option<Result<LaneRoute, NavError>> {
        let goal_node = search.goal_node();
        let closed = self.number + 1;
        loop {
            if self.open.is_empty() {
                return Some(Err(NavError::NoLaneRoute));
            }
            if *nodes == 0 {
                return None;
            }
            *nodes -= 1;
            let node = self.open.pop()?.node as usize;
            if self.nodes[node].seen == closed {
                continue;
            }
            self.nodes[node].seen = closed;
            if node == goal_node {
                return Some(self.finish(graph, search));
            }
            if self.look_round(graph, search, node).is_none() {
                // Another graph with the same revision.
                return Some(Err(NavError::LanesChanged));
            }
        }
    }

    /// Looks at every way out of a node's lane, and at the lanes beside it.
    fn look_round(&mut self, graph: &LaneGraph, search: &Search, node: usize) -> Option<()> {
        let cost = &search.cost;
        let (s, changed) = search.lane_of(node);
        let (_, lane) = graph.in_slot(s)?;
        let e = self.nodes[node].entry_m;
        let len = lane.length_m();
        let v = speed_of(lane);
        let jam = f64::from(cost.congestion_weight * graph.jam_in(s));
        if s == search.goal && e <= search.goal_m + 0.01 {
            let t = f64::from((search.goal_m - e).max(0.0) / v) + jam;
            self.relax(node, search.goal_node(), 0.0, t, TO_GOAL, || 0.0);
        }
        let run = f64::from((len - e).max(0.0) / v) + jam;
        for (way, c) in graph.ways_out(s).iter().enumerate() {
            let t = c.to.slot() as usize;
            let (_, to) = graph.in_slot(t)?;
            if !usable(to, cost) || c.min_radius_m < cost.min_turn_radius_m {
                continue;
            }
            let mut step = run + f64::from(c.length_m / v.min(speed_of(to)));
            if let ConnectorKind::Junction { signal, .. } = c.kind {
                step += f64::from(search.settings.junction_penalty_s);
                if graph.signal_state(signal) == SignalState::Red {
                    step += f64::from(cost.signal_weight);
                }
            }
            let left_s = || search.left_s(to, 0.0);
            self.relax(node, t * 2, 0.0, step, way as u32, left_s);
        }
        if changed {
            return Some(());
        }
        let blend = search.settings.change_length_m;
        for side in [lane.left(), lane.right()].into_iter().flatten() {
            let Some(t) = graph.slot_of(side) else {
                continue;
            };
            let (_, other) = graph.in_slot(t)?;
            if !usable(other, cost) {
                continue;
            }
            let scale = other.length_m() / len.max(f32::EPSILON);
            let to_entry = (e + blend) * scale;
            if to_entry > other.length_m() - 1.0 {
                continue;
            }
            let step = f64::from(blend / v.min(speed_of(other)) + search.settings.change_penalty_s)
                + jam * f64::from(blend / len.max(f32::EPSILON));
            let left_s = || search.left_s(other, to_entry);
            self.relax(node, t * 2 + 1, to_entry, step, CHANGE, left_s);
        }
        Some(())
    }

    /// Notes a way to a node, if it is quicker than the one known.
    fn relax(
        &mut self,
        from: usize,
        to: usize,
        entry_m: f32,
        step_s: f64,
        way: u32,
        left_s: impl Fn() -> f64,
    ) {
        let cost_s = self.nodes[from].cost_s + step_s;
        let node = &mut self.nodes[to];
        let known = node.seen == self.number && node.cost_s <= cost_s;
        // A time without end, or that is not a number, is no way.
        if known || node.seen == self.number + 1 || !cost_s.is_finite() {
            return;
        }
        *node = Node {
            cost_s,
            entry_m,
            parent: from as u32,
            way,
            seen: self.number,
        };
        self.open.push(Open {
            f: cost_s + left_s(),
            node: to as u32,
        });
    }

    /// The route, from the goal back. Each node is one step.
    fn finish(&mut self, graph: &LaneGraph, search: &Search) -> Result<LaneRoute, NavError> {
        let goal_node = search.goal_node();
        self.chain.clear();
        let mut at = goal_node;
        while self.nodes[at].way != NO_WAY {
            self.chain.push(at as u32);
            at = self.nodes[at].parent as usize;
        }
        let mut steps = Vec::with_capacity(self.chain.len());
        let (mut via, mut curve) = (RouteVia::Start, None);
        for to in self.chain.iter().rev() {
            let Node { parent, way, .. } = self.nodes[*to as usize];
            let from_m = self.nodes[parent as usize].entry_m;
            let (slot, _) = search.lane_of(parent as usize);
            let (id, lane) = graph.in_slot(slot).ok_or(NavError::LanesChanged)?;
            let (to_m, next) = match way {
                TO_GOAL => (search.goal_m, (RouteVia::Start, None)),
                CHANGE => (from_m, (RouteVia::Change, None)),
                way => {
                    let ways = graph.ways_out(slot);
                    let c = ways.get(way as usize).ok_or(NavError::LanesChanged)?;
                    let next = match c.kind {
                        ConnectorKind::Continue => (RouteVia::Continue, None),
                        ConnectorKind::Junction { junction, signal } => {
                            (RouteVia::Junction { junction, signal }, c.curve)
                        }
                    };
                    (lane.length_m(), next)
                }
            };
            steps.push(LaneRouteStep {
                lane: id,
                from_m,
                to_m: to_m.max(from_m),
                via,
                curve,
            });
            (via, curve) = next;
        }
        let cost_s = self.nodes[goal_node].cost_s as f32;
        Ok(flatten_route(graph, steps, cost_s))
    }
}

impl Search {
    fn goal_node(&self) -> usize {
        self.slots * 2
    }

    fn start_node(&self) -> usize {
        self.slots * 2 + 1
    }

    /// The slot of a node's lane, and whether it was entered by a change. Not for the goal.
    fn lane_of(&self, node: usize) -> (usize, bool) {
        if node == self.start_node() {
            (self.start, false)
        } else {
            (node / 2, node % 2 == 1)
        }
    }

    /// The least time from a place on a lane to the goal.
    fn left_s(&self, lane: &Lane, at_m: f32) -> f64 {
        lane.point_at(at_m).distance(self.goal_pos) / self.max_speed
    }
}

/// An open-list entry: least `f` first, then least node, so ties never depend on push order.
#[derive(Clone, Copy, Debug)]
struct Open {
    f: f64,
    node: u32,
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
            .then_with(|| other.node.cmp(&self.node))
    }
}

#[cfg(test)]
mod tests {
    use euc_math::Vec3;

    use super::*;
    use crate::{ChunkLane, LaneChunk, LaneChunkKey, LaneKey, LaneKind};

    /// Two lanes of one road beside each other, 50 m a chunk.
    fn road(chunks: u64) -> LaneGraph {
        let mut g = LaneGraph::new(LaneSettings::default());
        for k in 0..chunks {
            let from_m = k as f32 * 50.0;
            let lane = |lane: u8| ChunkLane {
                key: LaneKey {
                    road: 1,
                    lane,
                    reverse: false,
                },
                kind: LaneKind::Car,
                width_m: 3.5,
                speed_limit_mps: 13.9,
                s_entry_m: from_m,
                s_exit_m: from_m + 50.0,
                points: [from_m, from_m + 50.0]
                    .map(|x| Vec3::new(x, 0.0, f32::from(lane) * 3.5))
                    .to_vec(),
                left: (lane == 1).then_some(0),
                right: (lane == 0).then_some(1),
            };
            g.insert_chunk(LaneChunk {
                key: LaneChunkKey(k),
                origin: WorldPos::ORIGIN,
                lanes: vec![lane(0), lane(1)],
                connectors: Vec::new(),
                junctions: Vec::new(),
            })
            .unwrap();
        }
        g
    }

    #[test]
    fn a_node_is_small() {
        assert!(size_of::<Node>() <= 32);
    }

    /// Which of two routes that take the same time is given may not depend on the heap.
    #[test]
    fn at_equal_times_the_lower_node_comes_first() {
        let entries = [(2.0, 5), (2.0, 3), (1.0, 12), (2.0, 9)];
        let mut open: BinaryHeap<_> = entries.map(|(f, node)| Open { f, node }).into();
        let order: Vec<_> = std::iter::from_fn(|| open.pop().map(|o| o.node)).collect();
        assert_eq!(order, [12, 3, 5, 9]);
    }

    /// Nodes that the first searches left behind do not look like those of a later one.
    #[test]
    fn the_number_of_a_search_runs_over() {
        let g = road(12);
        let lanes: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
        let cost = LaneCost::default();
        let (from, to) = ((lanes[0], 5.0), (lanes[21], 30.0));
        let right = g.route(from, to, &cost).unwrap();
        assert!(right.steps.len() > 10);
        // Of the first searches of a planner, or of the last before the numbers begin again.
        for before in [0, 2] {
            let mut kept = LanePlanner::new();
            kept.route(&g, from, to, &cost).unwrap();
            kept.number = u32::MAX - 1 - before;
            for _ in 0..4 {
                assert_eq!(kept.route(&g, from, to, &cost).as_ref(), Ok(&right));
            }
            assert!(kept.number < 10);
        }
    }
}
