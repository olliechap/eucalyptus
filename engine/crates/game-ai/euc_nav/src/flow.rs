//! Flow fields: one search answers every agent that shares a goal. A [`FlowField`] runs
//! Dijkstra's search outwards from the goal and records, for each way out of each polygon it
//! reaches, what going on to the goal from there costs, so any number of agents read their route
//! from it instead of planning one each. [`crate::Crowd`] builds and refreshes fields by itself
//! when enough agents head for one goal; a game can also build its own, to ask "how far is it
//! on foot from here to the goal" for many places at once.
//!
//! Costs are path.rs's: ground by area cost, links by length, their own cost and the filter's
//! link costs. One-way links are only ever followed their own way, and shut gates are walls.
//! The search labels crossings, not polygons: the best way out of a large polygon depends on
//! where one stands in it, and one label a polygon would send some agents the long way.
//!
//! The search is lazy and sliced. [`FlowField::reach`] settles only as far as the polygons it
//! is asked for and keeps its frontier, so a later call carries on from there. Settled polygons
//! can be read at once. Equal costs settle in the order they were found, so the same mesh and
//! calls give the same field.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use euc_math::{Vec3, WorldPos};

use crate::geom::closest_on_segment;
use crate::path::{cut_back, steps_out_to, straight_path, MAX_SEARCH_NODES};
use crate::{
    CorridorStep, LinkId, NavLayer, NavMesh, PathCorridor, PathFailure, PolyRef, QueryFilter,
    Waypoint, DEFAULT_EXTENTS,
};

/// Polygons a follower looks ahead when it string-pulls its way along a field.
const LOOKAHEAD_POLYS: usize = 8;

/// What a flow field leads to and how far it may reach.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowFieldQuery {
    pub layer: NavLayer,
    pub goal: WorldPos,
    pub filter: QueryFilter,
    /// Half-extents for snapping the goal to the mesh.
    pub extents: Vec3,
    /// Polygons that cost more than this to reach the goal from are left out. This is path
    /// cost, metres weighted by area cost, not straight distance.
    pub max_cost: f32,
}

impl FlowFieldQuery {
    /// A field to `goal` on `layer` with the default filter, reaching everywhere.
    pub fn new(layer: NavLayer, goal: WorldPos) -> Self {
        Self {
            layer,
            goal,
            filter: QueryFilter::default(),
            extents: DEFAULT_EXTENTS,
            max_cost: f32::INFINITY,
        }
    }
}

/// The polygons of one tile in the polygon list.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    generation: u16,
    len: u32,
    base: u32,
}

/// A polygon's ways out in the crossing list; none until the search finds it.
#[derive(Clone, Copy, Debug, Default)]
struct PolyWays {
    first: u32,
    len: u32,
    /// One of them is settled, so the way to the goal is known.
    covered: bool,
}

/// One way out of a polygon. Points are relative to the goal.
#[derive(Clone, Copy, Debug)]
struct Crossing {
    to: PolyRef,
    step: CorridorStep,
    /// Where it leaves the polygon and where it enters `to`: a portal's middle, or a link's
    /// ends.
    out: Vec3,
    entry: Vec3,
    /// What the link costs to cross; zero for a portal.
    across: f32,
    /// From `out` to the goal.
    cost: f32,
    settled: bool,
}

#[derive(Clone, Copy, Debug)]
struct Open {
    cost: f32,
    seq: u32,
    crossing: u32,
    poly: PolyRef,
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
        // Min-heap on cost, then the first found.
        other
            .cost
            .total_cmp(&self.cost)
            .then(other.seq.cmp(&self.seq))
    }
}

/// A link that lands in `to`.
#[derive(Clone, Copy, Debug)]
struct Incoming {
    to: PolyRef,
    from: PolyRef,
    link: LinkId,
    reverse: bool,
}

/// One step along a field.
#[derive(Clone, Copy, Debug)]
struct Hop {
    /// Cost from the asking point to the goal by this way.
    cost: f32,
    way: Crossing,
}

/// Where a follower should steer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FlowAim {
    pub waypoint: Waypoint,
    /// The waypoint is the goal itself, not the end of the look-ahead.
    pub at_goal: bool,
    /// The waypoint is a step out of dear ground, and the goal comes right after it.
    pub goal_next: bool,
    /// The direction the link at the waypoint is taken in, and where it lands.
    pub link: Option<(bool, PolyRef)>,
}

/// The polygons between `pos` on `poly` and `goal`, when the straight line there stays on ground
/// no dearer than the cheapest.
pub(crate) fn sees(
    mesh: &NavMesh,
    filter: &QueryFilter,
    poly: PolyRef,
    pos: WorldPos,
    (goal_poly, goal): (PolyRef, WorldPos),
) -> Option<Vec<PolyRef>> {
    let cheapest = filter.heuristic_scale();
    let ray = mesh.raycast(poly, pos, goal, filter).ok()?;
    let clear = !ray.hit
        && ray.end_poly() == Some(goal_poly)
        && ray
            .path
            .iter()
            .all(|p| (filter.cost(mesh.area_at(*p)) - cheapest).abs() < 1e-6);
    clear.then_some(ray.path)
}

/// Every polygon's way to one goal; see the module docs.
#[derive(Clone, Debug)]
pub struct FlowField {
    layer: NavLayer,
    filter: QueryFilter,
    goal_poly: PolyRef,
    goal: WorldPos,
    max_cost: f32,
    mesh_version: u64,
    /// By tile slot.
    spans: Vec<Span>,
    polys: Vec<PolyWays>,
    ways: Vec<Crossing>,
    open: BinaryHeap<Open>,
    incoming: Vec<Incoming>,
    seq: u32,
    /// Crossings settled.
    settled: usize,
    /// The cost the search has to pass before the polygons asked for are known from every
    /// point on them, not only by their first way out.
    settle_to: f32,
    complete: bool,
    /// Scratch for snapping the goal.
    cand: Vec<u16>,
}

impl FlowField {
    /// A field with its goal snapped to the mesh and nothing settled yet; [`FlowField::reach`]
    /// or [`FlowField::step`] fills it.
    pub fn new(mesh: &NavMesh, query: &FlowFieldQuery) -> Result<Self, PathFailure> {
        let mut field = Self::empty();
        field.reset(mesh, query)?;
        Ok(field)
    }

    /// A field that reaches everywhere the query allows, built in one call.
    pub fn build(mesh: &NavMesh, query: &FlowFieldQuery) -> Result<Self, PathFailure> {
        let mut field = Self::new(mesh, query)?;
        field.step(mesh, usize::MAX);
        Ok(field)
    }

    pub(crate) fn empty() -> Self {
        Self {
            layer: NavLayer(0),
            filter: QueryFilter::default(),
            goal_poly: PolyRef::from_bits(u64::MAX),
            goal: WorldPos::ORIGIN,
            max_cost: 0.0,
            mesh_version: 0,
            spans: Vec::new(),
            polys: Vec::new(),
            ways: Vec::new(),
            open: BinaryHeap::new(),
            incoming: Vec::new(),
            seq: 0,
            settled: 0,
            settle_to: 0.0,
            complete: true,
            cand: Vec::new(),
        }
    }

    /// Starts the field again for `query`, keeping its buffers, so a field that is refreshed
    /// does not allocate once they have grown. On an error the field is left as it was.
    pub fn reset(&mut self, mesh: &NavMesh, query: &FlowFieldQuery) -> Result<(), PathFailure> {
        let (poly, goal) = mesh
            .nearest_poly_with(
                query.layer,
                query.goal,
                query.extents,
                &query.filter,
                &mut self.cand,
            )
            .ok_or(PathFailure::NoGoalPoly)?;
        self.reset_at(mesh, poly, goal, &query.filter, query.max_cost);
        Ok(())
    }

    /// [`FlowField::reset`] for a goal already snapped to `poly`.
    pub(crate) fn reset_at(
        &mut self,
        mesh: &NavMesh,
        poly: PolyRef,
        goal: WorldPos,
        filter: &QueryFilter,
        max_cost: f32,
    ) {
        self.layer = poly.layer();
        self.filter = *filter;
        self.goal_poly = poly;
        self.goal = goal;
        self.max_cost = if max_cost.is_nan() {
            0.0
        } else {
            max_cost.max(0.0)
        };
        self.mesh_version = mesh.version();
        self.spans.clear();
        self.polys.clear();
        self.ways.clear();
        self.open.clear();
        self.seq = 0;
        self.settled = 0;
        self.settle_to = 0.0;
        self.complete = false;
        // The mesh keeps the ways out of a polygon; the search needs the ways in.
        self.incoming.clear();
        for (id, link, joined) in mesh.links() {
            let Some((start, _, end, _)) = mesh.link_ends(id).filter(|_| joined) else {
                continue;
            };
            if start.layer() != self.layer || !mesh.link_passable(id, filter) {
                continue;
            }
            self.incoming.push(Incoming {
                to: end,
                from: start,
                link: id,
                reverse: false,
            });
            if link.bidirectional {
                self.incoming.push(Incoming {
                    to: start,
                    from: end,
                    link: id,
                    reverse: true,
                });
            }
        }
        self.incoming
            .sort_unstable_by_key(|i| (i.to, i.link, i.reverse));
        if let Some(at) = self.find(mesh, poly) {
            self.polys[at].covered = true;
        }
        self.relax_into(mesh, poly, None, Vec3::ZERO, 0.0);
    }

    pub fn layer(&self) -> NavLayer {
        self.layer
    }

    pub fn filter(&self) -> &QueryFilter {
        &self.filter
    }

    /// The goal, snapped to the mesh.
    pub fn goal(&self) -> WorldPos {
        self.goal
    }

    /// The polygon the goal is on.
    pub fn goal_poly(&self) -> PolyRef {
        self.goal_poly
    }

    /// [`NavMesh::version`] when the field was started. A field older than its mesh still
    /// answers, and checks that each step it gives is still there.
    pub fn mesh_version(&self) -> u64 {
        self.mesh_version
    }

    /// True once there is nothing left to settle within the field's reach.
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Ways out of polygons settled so far: how much work the field has taken.
    pub fn settled_count(&self) -> usize {
        self.settled
    }

    /// True when the field knows the way from `poly`.
    pub fn covers(&self, poly: PolyRef) -> bool {
        self.slot_of(poly).is_some_and(|at| self.polys[at].covered)
    }

    fn slot_of(&self, poly: PolyRef) -> Option<usize> {
        let span = self.spans.get(poly.tile_slot() as usize)?;
        let p = u32::from(poly.poly());
        (span.generation == poly.generation() && p < span.len && poly.layer() == self.layer)
            .then_some((span.base + p) as usize)
    }

    /// The polygon's entry, listing its ways out if this is the first the search sees of it.
    fn find(&mut self, mesh: &NavMesh, poly: PolyRef) -> Option<usize> {
        let (slot, tile, p) = mesh.resolve_slot(poly)?;
        let at = match self.slot_of(poly) {
            Some(at) => at,
            None => {
                let slot = poly.tile_slot() as usize;
                if self.spans.len() <= slot {
                    self.spans.resize(slot + 1, Span::default());
                }
                let base = self.polys.len();
                let len = tile.polys.len();
                self.spans[slot] = Span {
                    generation: poly.generation(),
                    len: len as u32,
                    base: base as u32,
                };
                self.polys.resize(base + len, PolyWays::default());
                base + p
            }
        };
        if self.polys[at].len == 0 && self.ways.len() < MAX_SEARCH_NODES {
            let first = self.ways.len();
            let off = tile.origin().relative_to(self.goal);
            for c in &slot.conns[p] {
                if !self.filter.passes(mesh.area_at(c.to)) {
                    continue;
                }
                let (step, out, entry, across) = match c.link {
                    Some((link, reverse)) => {
                        let Some((a, b, across)) = self.link_way(mesh, link, reverse) else {
                            continue;
                        };
                        (CorridorStep::Link { link, reverse }, a, b, across)
                    }
                    None => {
                        let mid = (c.a + c.b) * 0.5 + off;
                        (CorridorStep::Portal, mid, mid, 0.0)
                    }
                };
                self.ways.push(Crossing {
                    to: c.to,
                    step,
                    out,
                    entry,
                    across,
                    cost: f32::INFINITY,
                    settled: false,
                });
            }
            self.polys[at].first = first as u32;
            self.polys[at].len = (self.ways.len() - first) as u32;
        }
        Some(at)
    }

    fn ways_of(&self, poly: PolyRef) -> &[Crossing] {
        self.slot_of(poly).map_or(&[][..], |at| {
            let p = self.polys[at];
            &self.ways[p.first as usize..(p.first + p.len) as usize]
        })
    }

    /// Offers every way into `poly` the way on from `out` on it, which costs `cost` to the goal
    /// and leads to `next`. A way in from `next` is left alone: it would only turn back.
    fn relax_into(
        &mut self,
        mesh: &NavMesh,
        poly: PolyRef,
        next: Option<PolyRef>,
        out: Vec3,
        cost: f32,
    ) {
        let Some((slot, tile, p)) = mesh.resolve_slot(poly) else {
            return;
        };
        let here = self.filter.cost(tile.polys[p].area);
        for c in &slot.conns[p] {
            if c.link.is_none() && next != Some(c.to) && self.filter.passes(mesh.area_at(c.to)) {
                self.relax(mesh, c.to, poly, CorridorStep::Portal, out, here, cost);
            }
        }
        let first = self.incoming.partition_point(|i| i.to < poly);
        for i in first..self.incoming.len() {
            let way = self.incoming[i];
            if way.to != poly {
                break;
            }
            if next != Some(way.from) && self.filter.passes(mesh.area_at(way.from)) {
                let step = CorridorStep::Link {
                    link: way.link,
                    reverse: way.reverse,
                };
                self.relax(mesh, way.from, poly, step, out, here, cost);
            }
        }
    }

    /// Offers the way `step` from `from` into `to` the way on from `out`.
    #[allow(clippy::too_many_arguments)]
    fn relax(
        &mut self,
        mesh: &NavMesh,
        from: PolyRef,
        to: PolyRef,
        step: CorridorStep,
        out: Vec3,
        area_cost: f32,
        cost: f32,
    ) {
        let Some(at) = self.find(mesh, from) else {
            return;
        };
        let ways = self.polys[at];
        for i in ways.first..ways.first + ways.len {
            let way = &mut self.ways[i as usize];
            if way.to != to || way.step != step {
                continue;
            }
            let cost = cost + (way.entry - out).length() * area_cost + way.across;
            // `cost <= max_cost` also refuses a cost that is not a number.
            if !way.settled && cost < way.cost && cost <= self.max_cost {
                way.cost = cost;
                self.open.push(Open {
                    cost,
                    seq: self.seq,
                    crossing: i,
                    poly: from,
                });
                self.seq = self.seq.wrapping_add(1);
            }
            return;
        }
    }

    /// Settles the cheapest way out not settled yet and offers it to the ways into its polygon.
    /// Returns its polygon and cost, and whether it is the polygon's first.
    fn settle_next(&mut self, mesh: &NavMesh) -> Option<(PolyRef, f32, bool)> {
        let (poly, way) = loop {
            let Some(open) = self.open.pop() else {
                self.complete = true;
                return None;
            };
            let way = &mut self.ways[open.crossing as usize];
            if !way.settled {
                way.settled = true;
                break (open.poly, *way);
            }
        };
        self.settled += 1;
        let first = (self.slot_of(poly))
            .is_some_and(|at| !std::mem::replace(&mut self.polys[at].covered, true));
        self.relax_into(mesh, poly, Some(way.to), way.out, way.cost);
        Some((poly, way.cost, first))
    }

    /// The cost past which no other way out of `poly` can beat the first one settled, wherever
    /// on it one stands.
    fn known_at(&self, mesh: &NavMesh, poly: PolyRef, cost: f32) -> f32 {
        let ways = self.ways_of(poly);
        let Some(first) = ways.iter().find(|w| w.settled) else {
            return cost;
        };
        let far = ways
            .iter()
            .map(|w| (w.out - first.out).length())
            .fold(0.0, f32::max);
        cost + far * self.filter.cost(mesh.area_at(poly))
    }

    /// Where a link is entered and left, relative to the goal, and what crossing it costs, if
    /// it may be used now.
    fn link_way(&self, mesh: &NavMesh, id: LinkId, reverse: bool) -> Option<(Vec3, Vec3, f32)> {
        if !mesh.link_passable(id, &self.filter) {
            return None;
        }
        let (_, s, _, e) = mesh.link_ends(id)?;
        let link = mesh.link(id)?;
        let (a, b) = if reverse { (e, s) } else { (s, e) };
        let (a, b) = (a.relative_to(self.goal), b.relative_to(self.goal));
        let extra = self.filter.link_costs.get(link.kind).extra_m;
        Some((a, b, (b - a).length() + link.cost + extra))
    }

    /// Settles up to `max_nodes` more ways out. Returns how many it settled.
    pub fn step(&mut self, mesh: &NavMesh, max_nodes: usize) -> usize {
        let mut ran = 0;
        while ran < max_nodes && self.settle_next(mesh).is_some() {
            ran += 1;
        }
        ran
    }

    /// Carries the search on until the way from every one of `polys` is known, the field is
    /// complete or `max_nodes` ways out are settled. `polys` must be sorted, without repeats.
    /// Returns how many it settled.
    pub fn reach(&mut self, mesh: &NavMesh, polys: &[PolyRef], max_nodes: usize) -> usize {
        let mut left = polys.iter().filter(|p| !self.covers(**p)).count();
        let mut ran = 0;
        while ran < max_nodes && (left > 0 || self.owes()) {
            let Some((poly, cost, first)) = self.settle_next(mesh) else {
                break;
            };
            ran += 1;
            if first && polys.binary_search(&poly).is_ok() {
                left -= 1;
                self.settle_to = self.settle_to.max(self.known_at(mesh, poly, cost));
            }
        }
        ran
    }

    /// True while a cheaper way out of a polygon already reached may still turn up.
    fn owes(&self) -> bool {
        self.open.peek().is_some_and(|o| o.cost < self.settle_to)
    }

    /// True when [`FlowField::reach`] has nothing more to do for `polys`.
    pub fn has_reached(&self, polys: &[PolyRef]) -> bool {
        self.complete || (!self.owes() && polys.iter().all(|p| self.covers(*p)))
    }

    /// The point nearest to `pos` on the edge that `poly` shares with `to`.
    fn nearest_on_edge(
        &self,
        mesh: &NavMesh,
        poly: PolyRef,
        to: PolyRef,
        pos: Vec3,
    ) -> Option<Vec3> {
        let (slot, tile, p) = mesh.resolve_slot(poly)?;
        let off = tile.origin().relative_to(self.goal);
        let edge = (slot.conns[p].iter()).find(|c| c.to == to && c.link.is_none())?;
        Some(closest_on_segment(edge.a + off, edge.b + off, pos).0)
    }

    /// The cheapest step from `pos` on `poly`, having come from `from`. `None` where the field
    /// has not reached, and where that step has gone since (a tile was swapped, a gate shut):
    /// what is left may lead backwards.
    fn hop(&self, mesh: &NavMesh, poly: PolyRef, pos: Vec3, from: Option<PolyRef>) -> Option<Hop> {
        let here = self.filter.cost(mesh.area_at(poly));
        let mut best: Option<Hop> = None;
        for way in self.ways_of(poly) {
            if !way.settled || from == Some(way.to) {
                continue;
            }
            let mut to_edge = (way.out - pos).length() * here;
            // Out of dear ground, and then along its edge.
            if from.is_none() && way.step == CorridorStep::Portal {
                let there = self.filter.cost(mesh.area_at(way.to));
                if there < here
                    && let Some(near) = self.nearest_on_edge(mesh, poly, way.to, pos)
                {
                    to_edge = to_edge
                        .min((near - pos).length() * here + (way.out - near).length() * there);
                }
            }
            let cost = to_edge + way.cost;
            if best.as_ref().is_none_or(|b| cost < b.cost) {
                best = Some(Hop { cost, way: *way });
            }
        }
        best.filter(|h| {
            mesh.is_valid(poly)
                && mesh.is_valid(h.way.to)
                && match h.way.step {
                    CorridorStep::Portal => true,
                    CorridorStep::Link { link, .. } => {
                        mesh.link_passable(link, &self.filter) && mesh.link_ends(link).is_some()
                    }
                }
        })
    }

    /// What the way to the goal costs from `pos` on `poly`, in metres weighted by area cost;
    /// `None` where the field has not reached. Out of dear ground it counts by the nearest point of the
    /// edge, and from there along it.
    pub fn cost_from(&self, mesh: &NavMesh, poly: PolyRef, pos: WorldPos) -> Option<f32> {
        let p = pos.relative_to(self.goal);
        if poly == self.goal_poly {
            return mesh
                .is_valid(poly)
                .then(|| p.length() * self.filter.cost(mesh.area_at(poly)));
        }
        self.hop(mesh, poly, p, None).map(|h| h.cost)
    }

    /// Follows the field from `pos` on `poly` for up to `max` steps, or to the first link when
    /// `to_link`. Returns `None` when it ends on the goal's polygon, else where it stopped,
    /// relative to the goal.
    #[allow(clippy::too_many_arguments)]
    fn trace(
        &self,
        mesh: &NavMesh,
        poly: PolyRef,
        pos: WorldPos,
        max: usize,
        to_link: bool,
        polys: &mut Vec<PolyRef>,
        steps: &mut Vec<CorridorStep>,
    ) -> Option<Vec3> {
        let mut at = pos.relative_to(self.goal);
        let mut cur = poly;
        let mut came_from = None;
        polys.push(poly);
        while cur != self.goal_poly && steps.len() < max {
            let Some(hop) = self.hop(mesh, cur, at, came_from) else {
                break;
            };
            polys.push(hop.way.to);
            steps.push(hop.way.step);
            came_from = Some(cur);
            (cur, at) = (hop.way.to, hop.way.entry);
            if to_link && !matches!(hop.way.step, CorridorStep::Portal) {
                break;
            }
        }
        (cur != self.goal_poly).then_some(at)
    }

    /// The whole route from `pos` on `poly`, as a corridor an agent can follow by itself;
    /// `None` where the field has not reached.
    pub fn corridor_from(
        &self,
        mesh: &NavMesh,
        poly: PolyRef,
        pos: WorldPos,
    ) -> Option<PathCorridor> {
        let (mut polys, mut steps) = (Vec::new(), Vec::new());
        mesh.resolve_slot(poly)?;
        // As a path search does, take the straight line when the goal is in plain sight.
        if let Some(straight) = sees(mesh, &self.filter, poly, pos, (self.goal_poly, self.goal)) {
            steps.resize(straight.len() - 1, CorridorStep::Portal);
            return Some(PathCorridor::from_route(
                mesh, self.layer, straight, steps, pos, self.goal,
            ));
        }
        let short = self.trace(
            mesh,
            poly,
            pos,
            MAX_SEARCH_NODES,
            false,
            &mut polys,
            &mut steps,
        );
        if short.is_some() {
            return None;
        }
        Some(PathCorridor::from_route(
            mesh, self.layer, polys, steps, pos, self.goal,
        ))
    }

    /// Where an agent at `pos` on `poly` should steer, heading for its own `goal` near the
    /// field's: the first corner of the next few polygons, string-pulled, or the point where it steps out
    /// of dear ground first, when `step_out` lets it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn aim(
        &self,
        mesh: &NavMesh,
        poly: PolyRef,
        pos: WorldPos,
        goal: WorldPos,
        step_out: bool,
        polys: &mut Vec<PolyRef>,
        steps: &mut Vec<CorridorStep>,
    ) -> Option<FlowAim> {
        polys.clear();
        steps.clear();
        let short = self.trace(mesh, poly, pos, LOOKAHEAD_POLYS, true, polys, steps);
        if short.is_some() && steps.is_empty() {
            return None;
        }
        let end = match short {
            // Past the last step the way leads on to that polygon's exit.
            Some(entry) => {
                let from = polys.iter().rev().nth(1).copied();
                let on = polys.last().and_then(|p| self.hop(mesh, *p, entry, from));
                self.goal.offset(on.map_or(entry, |h| h.way.out))
            }
            None => goal,
        };
        // In mud, the field may lead back to the road that it came from, and from there straight through
        // the same mud: it goes by the middles of the edges.
        if let [here, next, _, ..] = polys[..]
            && self.filter.cost(mesh.area_at(next)) < self.filter.cost(mesh.area_at(here))
        {
            let leg = match steps.last() {
                Some(CorridorStep::Link { link, reverse }) => mesh
                    .link_ends(*link)
                    .map(|(_, a, _, b)| (polys.len() - 1, if *reverse { b } else { a })),
                _ => Some((polys.len(), end)),
            };
            if let Some(leg) = leg {
                cut_back(mesh, pos, polys, steps, leg, &self.filter);
            }
        }
        let ways = straight_path(mesh, pos, polys, steps, Vec3::ZERO, end.relative_to(pos), 3);
        // Skip a corner the agent is already standing on.
        let near = |w: &Waypoint| {
            let d = w.pos.relative_to(pos);
            d.x * d.x + d.z * d.z < 0.05 * 0.05
        };
        let mut i = 1;
        while i + 1 < ways.len() && near(&ways[i]) && ways[i].kind == crate::WaypointKind::Corner {
            i += 1;
        }
        let waypoint = *ways.get(i)?;
        let at_goal = short.is_none() && waypoint.kind == crate::WaypointKind::Goal;
        if step_out
            && let Some(out) = steps_out_to(mesh, pos, polys, steps, waypoint.pos, &self.filter)
        {
            return Some(FlowAim {
                waypoint: Waypoint {
                    pos: out,
                    kind: crate::WaypointKind::Corner,
                },
                at_goal: false,
                goal_next: at_goal,
                link: None,
            });
        }
        let link = match (waypoint.kind, steps.last(), polys.last()) {
            (
                crate::WaypointKind::LinkStart { .. },
                Some(CorridorStep::Link { reverse, .. }),
                Some(land),
            ) => Some((*reverse, *land)),
            _ => None,
        };
        Some(FlowAim {
            waypoint,
            at_goal,
            goal_next: false,
            link,
        })
    }
}
