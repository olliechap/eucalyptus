//! Path search (A* over polygons and links, run in slices), string pulling with the funnel
//! algorithm, and the path corridor an agent follows.

use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::collections::BinaryHeap;
use std::hash::BuildHasherDefault;

use euc_math::{Vec3, WorldPos};

use crate::geom::{centroid, closest_on_segment, dist_xz, side};
use crate::{LinkId, NavLayer, NavLinkKind, NavMesh, PathFailure, PathGoal, PolyRef, QueryFilter};

/// Polygons a single path search may hold.
pub const MAX_SEARCH_NODES: usize = 65_536;

/// Most A* expansions [`PathCorridor::repair`] spends before it gives up.
pub const REPAIR_MAX_NODES: usize = 4_096;

/// How the corridor goes from one polygon to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CorridorStep {
    /// Through a shared edge.
    Portal,
    /// Along an off-mesh link, from its end to its start when `reverse`.
    Link { link: LinkId, reverse: bool },
}

/// What a waypoint marks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WaypointKind {
    Start,
    /// A corner of the string-pulled path.
    Corner,
    /// Where an off-mesh link starts; the mover traverses it from here.
    LinkStart {
        link: LinkId,
        kind: NavLinkKind,
    },
    /// Where it lands.
    LinkEnd {
        link: LinkId,
        kind: NavLinkKind,
    },
    Goal,
}

/// A straight-path point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Waypoint {
    pub pos: WorldPos,
    pub kind: WaypointKind,
}

/// What [`PathCorridor::advance`] found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CorridorEvent {
    Moved,
    /// At the goal, within a quarter of a metre.
    ReachedGoal,
    /// A tile on the corridor was removed or replaced, or a link went away: plan again.
    Invalidated,
}

/// A found path: the polygons it crosses, how each step is taken, and the string-pulled
/// waypoints from the start. It follows a moving agent with [`PathCorridor::advance`].
#[derive(Clone, Debug, PartialEq)]
pub struct PathCorridor {
    layer: NavLayer,
    polys: Vec<PolyRef>,
    steps: Vec<CorridorStep>,
    pos: WorldPos,
    target: WorldPos,
    waypoints: Vec<Waypoint>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Open {
    f: f32,
    node: u32,
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap on f, then lower node first for determinism.
        other.f.total_cmp(&self.f).then(other.node.cmp(&self.node))
    }
}

#[derive(Clone, Debug)]
struct Node {
    poly: PolyRef,
    parent: u32,
    via: Option<(LinkId, bool)>,
    pos: Vec3,
    g: f32,
    closed: bool,
}

#[derive(Clone, Debug)]
enum Goals {
    Polys(Vec<(PolyRef, Vec3)>),
    Radius { center: Vec3, radius: f32 },
}

#[derive(Clone, Copy, Debug)]
enum End {
    Goal(u32, Vec3),
    Partial(u32),
    Failed(PathFailure),
    /// Every open node costs more than the bounded query's limit.
    OverCost,
}

/// A* node lookup on the hot path. It is only looked up, never iterated, and its hasher has
/// fixed keys, so nothing about a run's hash seed can reach a path.
#[allow(clippy::disallowed_types)] // Lookup-only, fixed hasher: see above.
type NodeIndex = std::collections::HashMap<PolyRef, u32, BuildHasherDefault<DefaultHasher>>;

/// One A* search, run a slice at a time.
#[derive(Clone, Debug)]
pub(crate) struct Search {
    frame: WorldPos,
    layer: NavLayer,
    filter: QueryFilter,
    h_scale: f32,
    goals: Goals,
    heuristic_goal: Vec3,
    nodes: Vec<Node>,
    index: NodeIndex,
    open: BinaryHeap<Open>,
    best: (u32, f32),
    max_cost: Option<f32>,
    /// Bounded cost queries only: stop once the cheapest open node's estimate is above this.
    f_limit: Option<f32>,
    end: Option<End>,
    pub(crate) expanded: usize,
    /// Scratch for snapping the start and goals to the mesh, kept between searches.
    cand: Vec<u16>,
    /// The goal list's buffer while the goals are not a list, kept for the next search.
    spare_goals: Vec<(PolyRef, Vec3)>,
    /// Tile slots the search may enter, sorted; empty for the whole mesh (NAV-08).
    region: Vec<u32>,
    /// Settles every reachable polygon with no heuristic and no goal (NAV-08).
    pub(crate) dijkstra: bool,
}

impl Search {
    pub(crate) fn new(
        mesh: &NavMesh,
        layer: NavLayer,
        start: WorldPos,
        goal: &PathGoal,
        extents: Vec3,
        filter: &QueryFilter,
        max_cost: Option<f32>,
    ) -> Result<Self, PathFailure> {
        let mut search = Self::empty();
        search.reset(mesh, layer, start, goal, extents, filter, max_cost)?;
        Ok(search)
    }

    /// A search with no start, holding nothing yet; [`Search::reset`] starts it.
    pub(crate) fn empty() -> Self {
        Self {
            frame: WorldPos::ORIGIN,
            layer: NavLayer(0),
            filter: QueryFilter::default(),
            h_scale: 1.0,
            goals: Goals::Polys(Vec::new()),
            heuristic_goal: Vec3::ZERO,
            nodes: Vec::new(),
            index: NodeIndex::default(),
            open: BinaryHeap::new(),
            best: (0, f32::INFINITY),
            max_cost: None,
            f_limit: None,
            end: None,
            expanded: 0,
            cand: Vec::new(),
            spare_goals: Vec::new(),
            region: Vec::new(),
            dijkstra: false,
        }
    }

    /// Starts a new search, keeping the buffers of the last one so a reused search does not
    /// allocate once they have grown.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reset(
        &mut self,
        mesh: &NavMesh,
        layer: NavLayer,
        start: WorldPos,
        goal: &PathGoal,
        extents: Vec3,
        filter: &QueryFilter,
        max_cost: Option<f32>,
    ) -> Result<(), PathFailure> {
        self.nodes.clear();
        self.index.clear();
        self.open.clear();
        self.end = Some(End::Failed(PathFailure::NoStartPoly));
        self.expanded = 0;
        self.f_limit = None;
        self.region.clear();
        self.dijkstra = false;
        let cand = &mut self.cand;
        let (sp, spos) = mesh
            .nearest_poly_with(layer, start, extents, filter, cand)
            .ok_or(PathFailure::NoStartPoly)?;
        let frame = spos;
        let mut snap = |p: WorldPos, ext: Vec3| mesh.nearest_poly_with(layer, p, ext, filter, cand);
        // The list's buffer is taken out while the goals are read and always put back, in
        // `goals` or in `spare_goals`, so a search that fails keeps it too.
        let mut list = match std::mem::replace(&mut self.goals, Goals::Polys(Vec::new())) {
            Goals::Polys(list) => list,
            Goals::Radius { .. } => std::mem::take(&mut self.spare_goals),
        };
        list.clear();
        let goals = match goal {
            PathGoal::Point(p) => {
                let Some((gp, gpos)) = snap(*p, extents) else {
                    self.goals = Goals::Polys(list);
                    return Err(PathFailure::NoGoalPoly);
                };
                list.push((gp, gpos.relative_to(frame)));
                Goals::Polys(list)
            }
            PathGoal::AnyOf(points) => {
                for p in points.iter() {
                    if let Some((r, p)) = snap(*p, extents) {
                        list.push((r, p.relative_to(frame)));
                    }
                }
                if list.is_empty() {
                    self.goals = Goals::Polys(list);
                    return Err(PathFailure::NoGoalPoly);
                }
                Goals::Polys(list)
            }
            PathGoal::WithinRadius { center, radius_m } => {
                let r = if radius_m.is_finite() {
                    radius_m.max(0.0)
                } else {
                    0.0
                };
                let ext = Vec3::new(extents.x.max(r), extents.y, extents.z.max(r));
                let found = snap(*center, ext);
                self.spare_goals = list;
                found.ok_or(PathFailure::NoGoalPoly)?;
                Goals::Radius {
                    center: center.relative_to(frame),
                    radius: r,
                }
            }
        };
        let heuristic_goal = match &goals {
            Goals::Polys(list) => {
                let Some(first) = list.iter().find(|(r, _)| mesh.may_reach(sp, *r)) else {
                    self.goals = goals;
                    return Err(PathFailure::Unreachable);
                };
                first.1
            }
            Goals::Radius { center, .. } => *center,
        };
        self.frame = frame;
        self.layer = layer;
        self.filter = *filter;
        self.h_scale = filter.heuristic_scale();
        self.goals = goals;
        self.heuristic_goal = heuristic_goal;
        self.max_cost = max_cost.filter(|c| c.is_finite() && *c > 0.0);
        self.end = None;
        let h = self.heuristic(Vec3::ZERO);
        self.best = (0, h);
        self.nodes.push(Node {
            poly: sp,
            parent: u32::MAX,
            via: None,
            pos: Vec3::ZERO,
            g: 0.0,
            closed: false,
        });
        self.index.insert(sp, 0);
        self.open.push(Open { f: h, node: 0 });
        Ok(())
    }

    /// Starts a search from a known polygon and point (no snapping), towards `goals` (each a
    /// polygon and a point in it), inside the tile slots of `region` (sorted; empty for the
    /// whole mesh). With no goals it is a Dijkstra search that settles everything it can reach
    /// in the region: [`Search::settled`] reads it. The hierarchy's searches (NAV-08).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reset_at(
        &mut self,
        layer: NavLayer,
        start: PolyRef,
        start_pos: WorldPos,
        goals: &[(PolyRef, WorldPos)],
        filter: &QueryFilter,
        region: &[u32],
    ) {
        self.nodes.clear();
        self.index.clear();
        self.open.clear();
        self.expanded = 0;
        self.f_limit = None;
        self.max_cost = None;
        self.region.clear();
        self.region.extend_from_slice(region);
        let frame = start_pos;
        let mut list = match std::mem::replace(&mut self.goals, Goals::Polys(Vec::new())) {
            Goals::Polys(list) => list,
            Goals::Radius { .. } => std::mem::take(&mut self.spare_goals),
        };
        list.clear();
        list.extend(goals.iter().map(|(r, p)| (*r, p.relative_to(frame))));
        self.dijkstra = list.is_empty();
        self.heuristic_goal = list.first().map_or(Vec3::ZERO, |g| g.1);
        self.goals = Goals::Polys(list);
        self.frame = frame;
        self.layer = layer;
        self.filter = *filter;
        self.h_scale = filter.heuristic_scale();
        self.end = None;
        let h = self.heuristic(Vec3::ZERO);
        self.best = (0, h);
        self.nodes.push(Node {
            poly: start,
            parent: u32::MAX,
            via: None,
            pos: Vec3::ZERO,
            g: 0.0,
            closed: false,
        });
        self.index.insert(start, 0);
        self.open.push(Open { f: h, node: 0 });
    }

    /// Every polygon the search reached, with its cost and entry point, in the order reached.
    pub(crate) fn settled(&self) -> impl Iterator<Item = (PolyRef, f32, WorldPos)> + '_ {
        self.nodes
            .iter()
            .map(|n| (n.poly, n.g, self.frame.offset(n.pos)))
    }

    /// The search's own cost to the goal it reached (no straight-line shortcut), the polygons
    /// and steps of its corridor, and the goal point; `None` unless it reached a goal.
    pub(crate) fn goal_route(
        &self,
        mesh: &NavMesh,
    ) -> Option<(f32, Vec<PolyRef>, Vec<CorridorStep>, WorldPos)> {
        let Some(End::Goal(node, end_pos)) = self.end else {
            return None;
        };
        let mut polys = Vec::new();
        let mut steps = Vec::new();
        let mut at = node;
        while at != u32::MAX {
            let n = &self.nodes[at as usize];
            polys.push(n.poly);
            if n.parent != u32::MAX {
                steps.push(match n.via {
                    Some((link, reverse)) => CorridorStep::Link { link, reverse },
                    None => CorridorStep::Portal,
                });
            }
            at = n.parent;
        }
        polys.reverse();
        steps.reverse();
        let mut cost = self.nodes[node as usize].g;
        if node == 0
            && let Some((_, tile, pi)) = mesh.resolve_slot(polys[0])
        {
            cost += end_pos.length() * self.filter.cost(tile.polys[pi].area);
        }
        Some((cost, polys, steps, self.frame.offset(end_pos)))
    }

    fn heuristic(&self, p: Vec3) -> f32 {
        if self.dijkstra {
            return 0.0;
        }
        let d = match &self.goals {
            Goals::Polys(list) => list
                .iter()
                .map(|(_, g)| (*g - p).length())
                .fold(f32::INFINITY, f32::min),
            Goals::Radius { center, radius } => ((*center - p).length() - radius).max(0.0),
        };
        d * self.h_scale
    }

    fn goal_of(&self, mesh: &NavMesh, poly: PolyRef) -> Option<Vec3> {
        match &self.goals {
            Goals::Polys(list) => list.iter().find(|(r, _)| *r == poly).map(|(_, p)| *p),
            Goals::Radius { center, radius } => {
                let c = mesh
                    .closest_point_on_poly(poly, self.frame.offset(*center))
                    .ok()?
                    .relative_to(self.frame);
                ((c - *center).length() <= *radius).then_some(c)
            }
        }
    }

    pub(crate) fn is_done(&self) -> bool {
        self.end.is_some()
    }

    /// Runs up to `max_nodes` expansions. Returns how many it ran.
    pub(crate) fn step(&mut self, mesh: &NavMesh, max_nodes: usize) -> usize {
        let mut ran = 0;
        while self.end.is_none() && ran < max_nodes.max(1) {
            let Some(Open { f, node }) = self.open.pop() else {
                self.end = Some(if self.best.0 != 0 {
                    End::Partial(self.best.0)
                } else {
                    End::Failed(PathFailure::Unreachable)
                });
                break;
            };
            let n = node as usize;
            if self.nodes[n].closed {
                continue;
            }
            if let Some(max) = self.max_cost
                && self.nodes[n].g > max
            {
                self.end = Some(End::Partial(self.best.0));
                break;
            }
            let cur = self.nodes[n].poly;
            if let Some(goal) = self.goal_of(mesh, cur) {
                self.end = Some(End::Goal(node, goal));
                break;
            }
            // The heuristic never overestimates, so no path through this node, or any node
            // still open, comes in under the limit.
            if self.f_limit.is_some_and(|limit| f > limit) {
                self.end = Some(End::OverCost);
                break;
            }
            self.nodes[n].closed = true;
            ran += 1;
            self.expanded += 1;
            self.expand(mesh, node);
        }
        ran
    }

    /// Ends the search if the next open node is a goal, without expanding anything, so a
    /// search that spent exactly its node limit still sees the goal it reached.
    fn settle(&mut self, mesh: &NavMesh) {
        while self.end.is_none() {
            let Some(&Open { node, .. }) = self.open.peek() else {
                return;
            };
            if self.nodes[node as usize].closed {
                self.open.pop();
                continue;
            }
            if let Some(goal) = self.goal_of(mesh, self.nodes[node as usize].poly) {
                self.open.pop();
                self.end = Some(End::Goal(node, goal));
            }
            return;
        }
    }

    fn expand(&mut self, mesh: &NavMesh, node: u32) {
        let (cur, pos, g0, parent) = {
            let n = &self.nodes[node as usize];
            (n.poly, n.pos, n.g, n.parent)
        };
        let Some((slot, tile, pi)) = mesh.resolve_slot(cur) else {
            return;
        };
        let off = tile.origin().relative_to(self.frame);
        let cost_here = self.filter.cost(tile.polys[pi].area);
        for c in &slot.conns[pi] {
            if !self.region.is_empty() && self.region.binary_search(&c.to.tile_slot()).is_err() {
                continue;
            }
            let Some((_, to_tile, to_pi)) = mesh.resolve_slot(c.to) else {
                continue;
            };
            let to_area = to_tile.polys[to_pi].area;
            if !self.filter.passes(to_area) {
                continue;
            }
            let (entry, step) = match c.link {
                Some((id, rev)) => {
                    if !mesh.link_passable(id, &self.filter) {
                        continue;
                    }
                    let (Some((_, s, _, e)), Some(link)) = (mesh.link_ends(id), mesh.link(id))
                    else {
                        continue;
                    };
                    let (a, b) = if rev { (e, s) } else { (s, e) };
                    let (a, b) = (a.relative_to(self.frame), b.relative_to(self.frame));
                    (
                        b,
                        (a - pos).length() * cost_here
                            + (b - a).length()
                            + link.cost
                            + self.filter.link_costs.get(link.kind).extra_m,
                    )
                }
                None => {
                    let mid = (c.a + c.b) * 0.5 + off;
                    let mut step = (mid - pos).length() * cost_here;
                    // From the start and out of dear ground: by the nearest point of the edge, and
                    // then along it, as the agent will walk (NAV-38).
                    let there = self.filter.cost(to_area);
                    if parent == u32::MAX && there < cost_here {
                        let near = closest_on_segment(c.a + off, c.b + off, pos).0;
                        step = step
                            .min((near - pos).length() * cost_here + (mid - near).length() * there);
                    }
                    (mid, step)
                }
            };
            let mut g = g0 + step;
            let mut at_goal = false;
            if let Goals::Polys(list) = &self.goals
                && let Some((_, gp)) = list.iter().find(|(r, _)| *r == c.to)
            {
                g += (*gp - entry).length() * self.filter.cost(to_area);
                at_goal = true;
            }
            // A goal polygon's g already runs to the goal. Bounded queries give it no
            // heuristic, so its estimate is exact and the cost limit never cuts it off.
            let h = if at_goal && self.f_limit.is_some() {
                0.0
            } else {
                self.heuristic(entry)
            };
            let idx = match self.index.get(&c.to) {
                Some(&i) => {
                    if g >= self.nodes[i as usize].g {
                        continue;
                    }
                    let n = &mut self.nodes[i as usize];
                    n.g = g;
                    n.parent = node;
                    n.via = c.link;
                    n.pos = entry;
                    n.closed = false;
                    i
                }
                None => {
                    if self.nodes.len() >= MAX_SEARCH_NODES {
                        continue;
                    }
                    let i = self.nodes.len() as u32;
                    self.nodes.push(Node {
                        poly: c.to,
                        parent: node,
                        via: c.link,
                        pos: entry,
                        g,
                        closed: false,
                    });
                    self.index.insert(c.to, i);
                    i
                }
            };
            if h < self.best.1 {
                self.best = (idx, h);
            }
            self.open.push(Open {
                f: g + h,
                node: idx,
            });
        }
    }

    /// The corridor, its cost and whether it is partial, once the search is done.
    pub(crate) fn finish(&self, mesh: &NavMesh) -> Result<(PathCorridor, f32, bool), PathFailure> {
        let (node, end_pos, partial) = match self.end {
            None | Some(End::OverCost) => return Err(PathFailure::BudgetExceeded),
            Some(End::Failed(f)) => return Err(f),
            Some(End::Goal(n, p)) => (n, p, false),
            Some(End::Partial(n)) => {
                let poly = self.nodes[n as usize].poly;
                let goal = self.frame.offset(self.heuristic_goal);
                let p = mesh
                    .closest_point_on_poly(poly, goal)
                    .map_err(|_| PathFailure::TileUnloaded)?;
                (n, p.relative_to(self.frame), true)
            }
        };
        let mut polys = Vec::new();
        let mut steps = Vec::new();
        let mut at = node;
        while at != u32::MAX {
            let n = &self.nodes[at as usize];
            polys.push(n.poly);
            if n.parent != u32::MAX {
                steps.push(match n.via {
                    Some((link, reverse)) => CorridorStep::Link { link, reverse },
                    None => CorridorStep::Portal,
                });
            }
            at = n.parent;
        }
        polys.reverse();
        steps.reverse();
        if polys.iter().any(|p| !mesh.is_valid(*p)) {
            return Err(PathFailure::TileUnloaded);
        }
        let mut straight = false;
        // When the goal is in plain sight over the cheapest areas, the straight line is the
        // best path; take it even if the polygon search settled on a staircase of equals.
        if steps.iter().all(|s| *s == CorridorStep::Portal) && polys.len() > 1 {
            let goal = self.frame.offset(end_pos);
            if let Ok(ray) = mesh.raycast(polys[0], self.frame, goal, &self.filter) {
                let cheapest = self.h_scale;
                let flat = ray
                    .path
                    .iter()
                    .all(|p| (self.filter.cost(mesh.area_at(*p)) - cheapest).abs() < 1e-6);
                if !ray.hit && ray.end_poly() == polys.last().copied() && flat {
                    steps = vec![CorridorStep::Portal; ray.path.len() - 1];
                    polys = ray.path;
                    straight = true;
                }
            }
        }
        let mut cost = self.nodes[node as usize].g;
        if node == 0
            && let Some((_, tile, pi)) = mesh.resolve_slot(polys[0])
        {
            cost += end_pos.length() * self.filter.cost(tile.polys[pi].area);
        }
        if straight {
            cost = cost.min(end_pos.length() * self.h_scale);
        }
        let target = self.frame.offset(end_pos);
        let waypoints = straight_path(
            mesh,
            self.frame,
            &polys,
            &steps,
            Vec3::ZERO,
            end_pos,
            usize::MAX,
        );
        let mut start_wp = waypoints;
        if let Some(first) = start_wp.first_mut() {
            first.kind = WaypointKind::Start;
        }
        Ok((
            PathCorridor {
                layer: self.layer,
                polys,
                steps,
                pos: self.frame,
                target,
                waypoints: start_wp,
            },
            cost,
            partial,
        ))
    }
}

/// Limits for a bounded path cost query ([`PathCostQuery::run`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathCostLimits {
    /// Most polygons the search expands (at least one).
    pub max_nodes: usize,
    /// The highest cost worth knowing; a path that costs more is over the limit.
    pub max_cost: f32,
}

/// Why a bounded path cost query gave no cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathCostStop {
    /// It expanded `max_nodes` polygons without reaching the goal.
    NodeLimit,
    /// Every path to the goal costs more than `max_cost`.
    CostLimit,
    /// No path: no polygon near either end, or the goal is unreachable.
    Failed(PathFailure),
}

/// The answer to a bounded path cost query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathCost {
    /// The cost of the cheapest path, in metres weighted by area cost, or why there is none.
    pub cost: Result<f32, PathCostStop>,
    /// Polygons the search expanded, whatever the outcome.
    pub expanded: usize,
}

/// A path cost query for many short questions, such as behaviour's position queries. It runs
/// the same A* search as [`NavMesh::find_path`] but stops at a node limit and a cost limit,
/// and builds no corridor. The query keeps its search buffers, so reusing one does not
/// allocate once they have grown.
///
/// The cost is the cheapest over the polygon graph, the same measure as
/// [`NavMesh::find_path_to`]'s cost. That search may also replace a path over the cheapest
/// area with the straight line when the goal is in plain sight, so its cost can be lower.
#[derive(Clone, Debug)]
pub struct PathCostQuery {
    search: Search,
}

impl Default for PathCostQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl PathCostQuery {
    pub fn new() -> Self {
        Self {
            search: Search::empty(),
        }
    }

    /// The cost from `from` to `to`, each snapped to the mesh within `extents`, within
    /// `limits`.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        mesh: &NavMesh,
        layer: NavLayer,
        from: WorldPos,
        to: WorldPos,
        extents: Vec3,
        filter: &QueryFilter,
        limits: PathCostLimits,
    ) -> PathCost {
        let search = &mut self.search;
        let goal = PathGoal::Point(to);
        if let Err(f) = search.reset(mesh, layer, from, &goal, extents, filter, None) {
            return PathCost {
                cost: Err(PathCostStop::Failed(f)),
                expanded: 0,
            };
        }
        let max_cost = if limits.max_cost.is_nan() {
            0.0
        } else {
            limits.max_cost.max(0.0)
        };
        search.f_limit = Some(max_cost);
        search.step(mesh, limits.max_nodes);
        search.settle(mesh);
        let cost = match search.end {
            None => Err(PathCostStop::NodeLimit),
            Some(End::OverCost) => Err(PathCostStop::CostLimit),
            Some(End::Failed(f)) => Err(PathCostStop::Failed(f)),
            Some(End::Partial(_)) => Err(PathCostStop::Failed(PathFailure::Unreachable)),
            Some(End::Goal(n, p)) => {
                let node = &search.nodes[n as usize];
                let mut cost = node.g;
                if n == 0 {
                    cost += p.length() * search.filter.cost(mesh.area_at(node.poly));
                }
                if cost > max_cost {
                    Err(PathCostStop::CostLimit)
                } else {
                    Ok(cost)
                }
            }
        };
        PathCost {
            cost,
            expanded: search.expanded,
        }
    }
}

/// The portal from `a` to `b` (not a link), as `(left, right)` in `frame` coordinates.
fn portal(mesh: &NavMesh, frame: WorldPos, a: PolyRef, b: PolyRef) -> Option<(Vec3, Vec3)> {
    let (slot, tile, pi) = mesh.resolve_slot(a)?;
    let off = tile.origin().relative_to(frame);
    let c = slot.conns[pi]
        .iter()
        .find(|c| c.to == b && c.link.is_none())?;
    let (pa, pb) = (c.a + off, c.b + off);
    let mut pts = [Vec3::ZERO; 6];
    let n = tile.poly_points_into(pi, off, &mut pts);
    let centre = centroid(&pts[..n]);
    let mid = (pa + pb) * 0.5;
    Some(if side(centre, mid, pa) >= side(centre, mid, pb) {
        (pa, pb)
    } else {
        (pb, pa)
    })
}

/// String-pulled waypoints along a corridor, in order, starting with `start`. Stops after
/// `max` points.
pub(crate) fn straight_path(
    mesh: &NavMesh,
    frame: WorldPos,
    polys: &[PolyRef],
    steps: &[CorridorStep],
    start: Vec3,
    end: Vec3,
    max: usize,
) -> Vec<Waypoint> {
    let at = |p: Vec3| frame.offset(p);
    let mut out = vec![Waypoint {
        pos: at(start),
        kind: WaypointKind::Corner,
    }];
    let mut seg_start = start;
    let mut portals: Vec<(Vec3, Vec3)> = Vec::new();
    for i in 0..polys.len() {
        if out.len() > max {
            break;
        }
        if i + 1 == polys.len() {
            portals.push((end, end));
            let points = funnel(seg_start, &portals);
            for (k, p) in points.iter().enumerate().skip(1) {
                let last = k + 1 == points.len();
                out.push(Waypoint {
                    pos: at(*p),
                    kind: if last {
                        WaypointKind::Goal
                    } else {
                        WaypointKind::Corner
                    },
                });
            }
            break;
        }
        match steps.get(i) {
            Some(CorridorStep::Link { link, reverse }) => {
                let (Some((_, s, _, e)), Some(l)) = (mesh.link_ends(*link), mesh.link(*link))
                else {
                    break;
                };
                let (a, b) = if *reverse { (e, s) } else { (s, e) };
                let (a, b) = (a.relative_to(frame), b.relative_to(frame));
                portals.push((a, a));
                let points = funnel(seg_start, &portals);
                for (k, p) in points.iter().enumerate().skip(1) {
                    let last = k + 1 == points.len();
                    out.push(Waypoint {
                        pos: at(*p),
                        kind: if last {
                            WaypointKind::LinkStart {
                                link: *link,
                                kind: l.kind,
                            }
                        } else {
                            WaypointKind::Corner
                        },
                    });
                }
                if points.len() == 1 {
                    out.push(Waypoint {
                        pos: at(a),
                        kind: WaypointKind::LinkStart {
                            link: *link,
                            kind: l.kind,
                        },
                    });
                }
                out.push(Waypoint {
                    pos: at(b),
                    kind: WaypointKind::LinkEnd {
                        link: *link,
                        kind: l.kind,
                    },
                });
                seg_start = b;
                portals.clear();
            }
            _ => match portal(mesh, frame, polys[i], polys[i + 1]) {
                Some(p) => portals.push(p),
                None => break,
            },
        }
    }
    out.truncate(max.saturating_add(1));
    out
}

/// String pulling through `(left, right)` portals; the last portal is the goal twice.
fn funnel(start: Vec3, portals: &[(Vec3, Vec3)]) -> Vec<Vec3> {
    let same = |a: Vec3, b: Vec3| (a.x - b.x).abs() < 1e-5 && (a.z - b.z).abs() < 1e-5;
    let mut points = vec![start];
    let (mut apex, mut left, mut right) = (start, start, start);
    let (mut left_i, mut right_i) = (0usize, 0usize);
    // Who stands on a portal is through it. Its two ends lie in opposite directions from there, which
    // is no funnel, and gives a way by way of both.
    let on = |(l, r): &(Vec3, Vec3)| dist_xz(closest_on_segment(*l, *r, start).0, start) < 1e-3;
    let mut i = portals.iter().take_while(|p| on(p)).count();
    let mut guard = 0;
    while i < portals.len() && guard < portals.len() * 4 + 16 {
        guard += 1;
        let (l, r) = portals[i];
        // Tighten the right side.
        if side(apex, right, r) >= 0.0 {
            if same(apex, right) || side(apex, left, r) < 0.0 {
                right = r;
                right_i = i;
            } else {
                apex = left;
                if !same(*points.last().unwrap_or(&start), apex) {
                    points.push(apex);
                }
                right = apex;
                right_i = left_i;
                i = left_i + 1;
                continue;
            }
        }
        // Tighten the left side.
        if side(apex, left, l) <= 0.0 {
            if same(apex, left) || side(apex, right, l) > 0.0 {
                left = l;
                left_i = i;
            } else {
                apex = right;
                if !same(*points.last().unwrap_or(&start), apex) {
                    points.push(apex);
                }
                left = apex;
                left_i = right_i;
                i = right_i + 1;
                continue;
            }
        }
        i += 1;
    }
    let goal = portals.last().map_or(start, |p| p.0);
    if !same(*points.last().unwrap_or(&start), goal) || points.len() == 1 {
        points.push(goal);
    }
    points
}

/// Whether a way that costs `new` may take the place of one that costs `old`: a thousandth more, and at
/// most 0.05 m of plain ground, counts as the same.
fn no_dearer(new: f32, old: f32) -> bool {
    new <= (1.001 * old).min(old + 0.05)
}

/// How near to a polygon's edge counts as on it, where a way's cost is measured: a way round dear ground
/// runs along its edge, and an agent walks it a little on the wrong side.
const EDGE_M: f32 = 0.02;

/// How far the segment from `a` to `b` stays over a polygon from `at` on, both as parts of it; `None`
/// where it is not over it at `at`. Only a segment that ends on the polygon or its edge may run beside
/// it: one that leaves it slowly would else count as over it for long.
fn stays_over(a: Vec3, b: Vec3, at: f32, pts: &[Vec3]) -> Option<f32> {
    let mut to = 1.0f32;
    for k in 0..pts.len() {
        let (p, q) = (pts[k], pts[(k + 1) % pts.len()]);
        let long = dist_xz(p, q).max(1e-6);
        let (from_a, from_b) = (side(p, q, a) / long, side(p, q, b) / long);
        let leaves = from_b < -EDGE_M;
        let from_here = from_a + (from_b - from_a) * at;
        if from_here < if leaves { 0.0 } else { -EDGE_M } {
            return None;
        }
        if leaves {
            to = to.min(from_a / (from_a - from_b));
        }
    }
    Some(to.max(at))
}

/// What the way through `points` costs over `polys`, which it crosses in order: its metres, height
/// included, each times the cost of the ground there. Along an edge that several of them share it is on
/// the cheapest.
fn cost_along(
    mesh: &NavMesh,
    frame: WorldPos,
    polys: &[PolyRef],
    points: &[Vec3],
    filter: &QueryFilter,
) -> f32 {
    /// How many polygons further on it looks for cheaper ground.
    const LOOK_POLYS: usize = 8;
    /// A way further above or below a polygon than this is on another storey.
    const STOREY_M: f32 = 1.0;
    // How far the segment stays over a polygon, and what its ground costs.
    let over = |poly: &PolyRef, a: Vec3, b: Vec3, at: f32| -> Option<(f32, f32)> {
        let mut pts = [Vec3::ZERO; 6];
        let (_, tile, pi) = mesh.resolve_slot(*poly)?;
        let n = tile.poly_points_into(pi, tile.origin().relative_to(frame), &mut pts);
        let to = stays_over(a, b, at, &pts[..n])?;
        let y = a.y + (b.y - a.y) * at;
        let (low, high) = (pts[..n].iter()).fold((f32::MAX, f32::MIN), |(low, high), p| {
            (low.min(p.y), high.max(p.y))
        });
        if y < low - STOREY_M || y > high + STOREY_M {
            return None;
        }
        Some((to, filter.cost(tile.polys[pi].area)))
    };
    // The polygon that the way is on in its turn, and the furthest that it has touched.
    let (mut sum, mut k, mut far) = (0.0, 0, 0);
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let long = (b - a).length();
        let mut at = 0.0f32;
        while at < 1.0 {
            let own = over(&polys[k], a, b, at);
            let (mut to, mut cost) = own.unwrap_or((at, f32::INFINITY));
            // A later polygon that the way is over too, by more than its edge's width. Those between
            // may lie behind already: the way was on their edge.
            for (m, poly) in polys
                .iter()
                .enumerate()
                .take(far.max(k) + LOOK_POLYS + 1)
                .skip(k + 1)
            {
                let Some((end, then)) = over(poly, a, b, at) else {
                    continue;
                };
                if then < cost && (end >= 1.0 || (end - at) * long > 4.0 * EDGE_M) {
                    (far, to, cost) = (m, end, then);
                }
            }
            if to <= at {
                if k + 1 < polys.len() {
                    k += 1;
                    continue;
                }
                // Off the end by a rounding error: the last polygon has what is left.
                (to, cost) = (1.0, filter.cost(mesh.area_at(polys[k])));
            }
            sum += (to - at) * long * cost;
            at = to;
        }
    }
    sum
}

/// How far past the edge of dear ground an agent aims that steps out of it, so that it crosses the edge
/// and does not stop beside it, in metres.
const STEP_PAST_M: f32 = 0.1;

/// Where an agent at `pos` steps out of dear ground first, when its way leads from the polygon `here` over
/// the edge to the cheaper `next`, and that costs less than to go straight to `corner`, the next one of its
/// way (NAV-38). The point nearest to it on that edge, relative to `pos`, and which way is out.
fn step_out(
    mesh: &NavMesh,
    pos: WorldPos,
    (here, next): (PolyRef, PolyRef),
    corner: Vec3,
    filter: &QueryFilter,
) -> Option<(Vec3, Vec3)> {
    let (dear, cheap) = (
        filter.cost(mesh.area_at(here)),
        filter.cost(mesh.area_at(next)),
    );
    if cheap >= dear {
        return None;
    }
    let (left, right) = portal(mesh, pos, here, next)?;
    let along = left - right;
    let out = Vec3::new(-along.z, 0.0, along.x) * (1.0 / dist_xz(left, right).max(1e-6));
    let near = closest_on_segment(left, right, Vec3::ZERO).0;
    // How much of the straight leg is on this ground.
    let (edge, end) = (left.dot(out), corner.dot(out));
    let inside = if end > edge {
        (edge / end).max(0.0)
    } else {
        1.0
    };
    let straight = corner.length() * (inside * dear + (1.0 - inside) * cheap);
    let first = near.length() * dear + (corner - near).length() * cheap;
    (first < straight).then_some((near, out))
}

/// Where an agent at `pos` heads for, whose way over `polys` has its next corner at `corner`: out of dear
/// ground first, where that costs less. `None` where it goes straight to the corner.
pub(crate) fn steps_out_to(
    mesh: &NavMesh,
    pos: WorldPos,
    polys: &[PolyRef],
    steps: &[CorridorStep],
    corner: WorldPos,
    filter: &QueryFilter,
) -> Option<WorldPos> {
    let ([here, next, ..], Some(CorridorStep::Portal)) = (polys, steps.first()) else {
        return None;
    };
    let (near, out) = step_out(mesh, pos, (*here, *next), corner.relative_to(pos), filter)?;
    Some(pos.offset(near + out * STEP_PAST_M))
}

/// What the way from `pos` to `end` costs over `polys` as an agent walks it: string-pulled, and out of
/// dear ground first where that costs less.
fn way_cost(
    mesh: &NavMesh,
    pos: WorldPos,
    polys: &[PolyRef],
    end: WorldPos,
    filter: &QueryFilter,
) -> f32 {
    let steps = vec![CorridorStep::Portal; polys.len() - 1];
    let end = end.relative_to(pos);
    let way = straight_path(mesh, pos, polys, &steps, Vec3::ZERO, end, usize::MAX);
    let mut way: Vec<Vec3> = way.iter().map(|w| w.pos.relative_to(pos)).collect();
    if let ([here, next, ..], Some(corner)) = (polys, way.get(1))
        && let Some((near, _)) = step_out(mesh, pos, (*here, *next), *corner, filter)
    {
        let on = straight_path(mesh, pos, &polys[1..], &steps[1..], near, end, usize::MAX);
        way.truncate(1);
        way.extend(on.iter().map(|w| w.pos.relative_to(pos)));
    }
    cost_along(mesh, pos, polys, &way, filter)
}

/// Where the way from `pos` on the first of `polys` comes back to that polygon, or to one that borders
/// it, leaves out what lies between if that costs no more up to `end`, on the polygon before `limit`.
pub(crate) fn cut_back(
    mesh: &NavMesh,
    pos: WorldPos,
    polys: &mut Vec<PolyRef>,
    steps: &mut Vec<CorridorStep>,
    (limit, end): (usize, WorldPos),
    filter: &QueryFilter,
) {
    /// How many polygons of the way it looks at.
    const CUT_POLYS: usize = 8;
    let mut whole = None;
    for k in (2..limit.min(CUT_POLYS)).rev() {
        // The first polygon stays, unless this is the same one.
        let first = usize::from(polys[k] != polys[0]);
        if first == 1 && portal(mesh, pos, polys[0], polys[k]).is_none() {
            continue;
        }
        let cut = [&polys[..first], &polys[k..limit]].concat();
        let whole = *whole.get_or_insert_with(|| way_cost(mesh, pos, &polys[..limit], end, filter));
        if no_dearer(way_cost(mesh, pos, &cut, end, filter), whole) {
            polys.drain(first..k);
            steps.drain(first..k);
            return;
        }
    }
}

impl PathCorridor {
    /// A corridor along a known route from `pos` on its first polygon to `target` on its last.
    pub(crate) fn from_route(
        mesh: &NavMesh,
        layer: NavLayer,
        polys: Vec<PolyRef>,
        steps: Vec<CorridorStep>,
        pos: WorldPos,
        target: WorldPos,
    ) -> Self {
        let end = target.relative_to(pos);
        let mut waypoints = straight_path(mesh, pos, &polys, &steps, Vec3::ZERO, end, usize::MAX);
        if let Some(first) = waypoints.first_mut() {
            first.kind = WaypointKind::Start;
        }
        Self {
            layer,
            polys,
            steps,
            pos,
            target,
            waypoints,
        }
    }

    /// Moves the end to `goal` when that is over the corridor's last polygon, within `up_m` of
    /// its surface, so a goal that moves a little needs no new search. The planned waypoints
    /// keep the old end.
    pub(crate) fn move_end(&mut self, mesh: &NavMesh, goal: WorldPos, up_m: f64) -> bool {
        let Some(last) = self.polys.last() else {
            return false;
        };
        match mesh.poly_height(*last, goal) {
            Some(y) if (y - goal.0.y).abs() <= up_m => {
                self.target = WorldPos(euc_math::DVec3::new(goal.0.x, y, goal.0.z));
                true
            }
            _ => false,
        }
    }

    /// The layer the corridor is on.
    pub fn layer(&self) -> NavLayer {
        self.layer
    }

    /// The polygons from the agent's current one to the goal's.
    pub fn polys(&self) -> &[PolyRef] {
        &self.polys
    }

    /// How each step between consecutive polygons is taken.
    pub fn steps(&self) -> &[CorridorStep] {
        &self.steps
    }

    /// The waypoints found when the path was planned, start and goal included.
    pub fn waypoints(&self) -> &[Waypoint] {
        &self.waypoints
    }

    /// The agent's position on the corridor.
    pub fn pos(&self) -> WorldPos {
        self.pos
    }

    /// The end of the path (the goal, or the nearest point for a partial path).
    pub fn target(&self) -> WorldPos {
        self.target
    }

    /// Length along the planned waypoints, in metres.
    pub fn length_m(&self) -> f64 {
        self.waypoints
            .windows(2)
            .map(|w| w[0].pos.distance(w[1].pos))
            .sum()
    }

    /// True while every polygon still resolves and every link still has both ends.
    pub fn is_valid(&self, mesh: &NavMesh) -> bool {
        self.polys.iter().all(|p| mesh.is_valid(*p))
            && self.steps.iter().all(|s| match s {
                CorridorStep::Portal => true,
                CorridorStep::Link { link, .. } => mesh.link_ends(*link).is_some(),
            })
    }

    /// The first link on the corridor: its step index, id and direction.
    pub fn next_link(&self) -> Option<(usize, LinkId, bool)> {
        self.steps.iter().enumerate().find_map(|(i, s)| match s {
            CorridorStep::Link { link, reverse } => Some((i, *link, *reverse)),
            CorridorStep::Portal => None,
        })
    }

    /// Up to `max` corners ahead of the agent, from its current position, ending at the next
    /// link start or the goal. They are the corners of the string-pulled way only: an agent of a
    /// [`Crowd`](crate::Crowd) that stands in dear ground steps out of it first where that costs less, and
    /// one that is walked by these corners does not.
    pub fn corners(&self, mesh: &NavMesh, max: usize) -> Vec<Waypoint> {
        let upto = self.next_link().map_or(self.polys.len(), |(i, _, _)| i + 2);
        let polys = &self.polys[..upto.min(self.polys.len())];
        let steps = &self.steps[..polys.len().saturating_sub(1)];
        let end = self.target.relative_to(self.pos);
        let mut out = straight_path(mesh, self.pos, polys, steps, Vec3::ZERO, end, max + 1);
        out.remove(0);
        if let Some(i) = out
            .iter()
            .position(|w| matches!(w.kind, WaypointKind::LinkStart { .. }))
        {
            out.truncate(i + 1);
        }
        out.truncate(max);
        out
    }

    /// Moves the agent to `new_pos` along the surface (sliding on walls) and trims or extends
    /// the start of the corridor to match.
    pub fn advance(
        &mut self,
        mesh: &NavMesh,
        new_pos: WorldPos,
        filter: &QueryFilter,
    ) -> CorridorEvent {
        if !self.is_valid(mesh) {
            return CorridorEvent::Invalidated;
        }
        let Ok((_, moved, visited)) =
            mesh.move_along_surface(self.polys[0], self.pos, new_pos, filter)
        else {
            return CorridorEvent::Invalidated;
        };
        let before = self.polys.first().copied();
        self.pos = moved;
        self.merge_start(mesh, &visited, filter);
        if self.polys.first().copied() != before {
            self.cut_across(mesh, filter);
        }
        if self.steps.is_empty() && dist_xz(self.target.relative_to(self.pos), Vec3::ZERO) < 0.25 {
            CorridorEvent::ReachedGoal
        } else {
            CorridorEvent::Moved
        }
    }

    fn merge_start(&mut self, mesh: &NavMesh, visited: &[PolyRef], filter: &QueryFilter) {
        let limit = self.next_link().map_or(self.polys.len(), |(i, _, _)| i + 1);
        let mut found = None;
        for j in (0..limit.min(self.polys.len())).rev() {
            if let Some(i) = visited.iter().rposition(|v| *v == self.polys[j]) {
                found = Some((i, j));
                break;
            }
        }
        let Some((mut i, mut j)) = found else {
            return;
        };
        // It may have touched a later polygon of its way, such as a large mud that the way goes round
        // to a goal in it. What lies between is left out only if that costs no more.
        let cost = |p: &PolyRef| filter.cost(mesh.area_at(*p));
        let dearest = visited[i + 1..]
            .iter()
            .chain([&self.polys[j]])
            .map(cost)
            .fold(0.0, f32::max);
        let skips = |p: &PolyRef| cost(p) < dearest && !visited[..=i].contains(p);
        if let (true, Some(end)) = (self.polys[..j].iter().any(skips), self.leg_end(mesh)) {
            let way = |i: usize, j: usize| -> Vec<PolyRef> {
                let came = visited[i + 1..].iter().rev();
                came.chain(&self.polys[j..limit]).copied().collect()
            };
            // Without leaving anything out: from the last polygon that it reached in its turn.
            let (last, first) = (0..visited.len())
                .rev()
                .find_map(|i| {
                    let j = self.polys[..limit].iter().position(|p| *p == visited[i])?;
                    (j <= i).then_some((i, j))
                })
                .unwrap_or((i, j));
            let all = way_cost(mesh, self.pos, &way(last, first), end, filter);
            if !no_dearer(way_cost(mesh, self.pos, &way(i, j), end, filter), all) {
                (i, j) = (last, first);
            }
        }
        let mut polys: Vec<PolyRef> = visited[i + 1..].iter().rev().copied().collect();
        let mut steps = vec![CorridorStep::Portal; polys.len()];
        polys.extend_from_slice(&self.polys[j..]);
        steps.extend_from_slice(&self.steps[j..]);
        self.polys = polys;
        self.steps = steps;
    }

    /// Leaves out the way back into the corridor where the polygon that the agent slid into, past a
    /// corner, also borders a later one of it and that way costs no more. Without it the agent walks back
    /// to the corner it has just passed.
    fn cut_across(&mut self, mesh: &NavMesh, filter: &QueryFilter) {
        // As far as the goal or the next link's start. What lies between the two ways may make the
        // one that is cheaper up to some polygon on it the dearer one.
        let limit = self.next_link().map_or(self.polys.len(), |(i, _, _)| i + 1);
        if let Some(end) = self.leg_end(mesh) {
            let (polys, steps) = (&mut self.polys, &mut self.steps);
            cut_back(mesh, self.pos, polys, steps, (limit, end), filter);
        }
    }

    /// The goal, or the next link's start.
    fn leg_end(&self, mesh: &NavMesh) -> Option<WorldPos> {
        let Some((_, link, reverse)) = self.next_link() else {
            return Some(self.target);
        };
        let (_, a, _, b) = mesh.link_ends(link)?;
        Some(if reverse { b } else { a })
    }

    /// Takes a shortcut when the mesh is open in a straight line from the agent to `towards`, and the
    /// line costs no more than the corridor's own way there: the search may have gone round dear
    /// ground (NAV-33).
    pub fn optimise_visibility(&mut self, mesh: &NavMesh, towards: WorldPos, filter: &QueryFilter) {
        if matches!(self.steps.first(), Some(CorridorStep::Link { .. })) {
            return;
        }
        let Ok(hit) = mesh.raycast(self.polys[0], self.pos, towards, filter) else {
            return;
        };
        if hit.hit || hit.path.len() < 2 {
            return;
        }
        let limit = self.next_link().map_or(self.polys.len(), |(i, _, _)| i + 1);
        let Some(last) = hit.end_poly() else {
            return;
        };
        let Some(j) = self.polys[..limit.min(self.polys.len())]
            .iter()
            .position(|p| *p == last)
        else {
            return;
        };
        if j + 1 < hit.path.len() {
            return;
        }
        // Ground all as cheap as the cheapest that it leaves out needs no measuring: nearly every line.
        let cost = |p: &PolyRef| filter.cost(mesh.area_at(*p));
        let old = &self.polys[..=j];
        let cheapest = old.iter().map(cost).fold(f32::INFINITY, f32::min);
        if hit.path.iter().any(|p| cost(p) > cheapest) {
            let old = way_cost(mesh, self.pos, old, towards, filter);
            if !no_dearer(way_cost(mesh, self.pos, &hit.path, towards, filter), old) {
                return;
            }
        }
        let mut polys = hit.path.clone();
        let mut steps = vec![CorridorStep::Portal; polys.len() - 1];
        polys.extend_from_slice(&self.polys[j + 1..]);
        steps.extend_from_slice(&self.steps[j..]);
        self.polys = polys;
        self.steps = steps;
    }

    /// Mends the corridor after tiles under it were swapped or a link on it went away: plans
    /// from the agent to the first polygon past the stale part that still resolves (the goal
    /// when none does), keeps the rest of the corridor, and string-pulls it again. The search
    /// spends at most [`REPAIR_MAX_NODES`] expansions. False when it cannot mend it, so the
    /// caller plans from scratch; the corridor is left as it was.
    pub fn repair(&mut self, mesh: &NavMesh, filter: &QueryFilter, extents: Vec3) -> bool {
        if self.is_valid(mesh) {
            return true;
        }
        let mut keep = self
            .polys
            .iter()
            .rposition(|p| !mesh.is_valid(*p))
            .map_or(0, |k| k + 1);
        // A link step joins `polys[i]` to `polys[i + 1]`; a stale one means keeping from `i + 1`.
        if let Some(i) = self.steps.iter().rposition(|s| match s {
            CorridorStep::Link { link, .. } => mesh.link_ends(*link).is_none(),
            CorridorStep::Portal => false,
        }) {
            keep = keep.max(i + 1);
        }
        let goal = match self.polys.get(keep) {
            Some(p) => match mesh.poly_centre(*p) {
                Some(c) => c,
                None => return false,
            },
            None => self.target,
        };
        let Ok(mut search) = Search::new(
            mesh,
            self.layer,
            self.pos,
            &PathGoal::Point(goal),
            extents,
            filter,
            None,
        ) else {
            return false;
        };
        search.step(mesh, REPAIR_MAX_NODES);
        if !search.is_done() {
            return false;
        }
        let Ok((head, _, partial)) = search.finish(mesh) else {
            return false;
        };
        if partial {
            return false;
        }
        let (mut polys, mut steps) = (head.polys, head.steps);
        if keep < self.polys.len() {
            if polys.last() != self.polys.get(keep) {
                return false;
            }
            polys.extend_from_slice(&self.polys[keep + 1..]);
            steps.extend_from_slice(&self.steps[keep..]);
        }
        let end = self.target.relative_to(head.pos);
        let mut waypoints =
            straight_path(mesh, head.pos, &polys, &steps, Vec3::ZERO, end, usize::MAX);
        if let Some(first) = waypoints.first_mut() {
            first.kind = WaypointKind::Start;
        }
        self.polys = polys;
        self.steps = steps;
        self.pos = head.pos;
        self.waypoints = waypoints;
        true
    }

    /// Steps the corridor past the link at its start, once the mover has traversed it.
    /// Returns where the link lands, or `None` if the corridor does not start with a link.
    pub fn finish_link(&mut self, mesh: &NavMesh) -> Option<WorldPos> {
        let CorridorStep::Link { link, reverse } = *self.steps.first()? else {
            return None;
        };
        let (_, s, _, e) = mesh.link_ends(link)?;
        self.polys.remove(0);
        self.steps.remove(0);
        self.pos = if reverse { s } else { e };
        Some(self.pos)
    }
}

impl PathCorridor {
    /// A corridor from known parts: the polygons from the start's to the goal's, the steps
    /// between them, the start and the goal (NAV-08's refined windows).
    pub(crate) fn from_parts(
        mesh: &NavMesh,
        layer: NavLayer,
        polys: Vec<PolyRef>,
        steps: Vec<CorridorStep>,
        start: WorldPos,
        target: WorldPos,
    ) -> Self {
        let mut waypoints = straight_path(
            mesh,
            start,
            &polys,
            &steps,
            Vec3::ZERO,
            target.relative_to(start),
            usize::MAX,
        );
        if let Some(first) = waypoints.first_mut() {
            first.kind = WaypointKind::Start;
        }
        Self {
            layer,
            polys,
            steps,
            pos: start,
            target,
            waypoints,
        }
    }
}

impl NavMesh {
    /// A path from `from` to `to`, each snapped to the mesh within `extents`, run to the end
    /// in one call. Brains use [`crate::PathRequests`] instead, which slices the work.
    pub fn find_path(
        &self,
        layer: NavLayer,
        from: WorldPos,
        to: WorldPos,
        extents: Vec3,
        filter: &QueryFilter,
    ) -> Result<PathCorridor, PathFailure> {
        let (corridor, _, partial) =
            self.find_path_to(layer, from, &PathGoal::Point(to), extents, filter, None)?;
        if partial {
            return Err(PathFailure::Unreachable);
        }
        Ok(corridor)
    }

    /// A path to any kind of goal, run to the end in one call. Returns the corridor, its cost
    /// and whether it is partial (the goal was out of reach, so it ends as near as it can).
    pub fn find_path_to(
        &self,
        layer: NavLayer,
        from: WorldPos,
        goal: &PathGoal,
        extents: Vec3,
        filter: &QueryFilter,
        max_partial_cost: Option<f32>,
    ) -> Result<(PathCorridor, f32, bool), PathFailure> {
        let mut search = Search::new(self, layer, from, goal, extents, filter, max_partial_cost)?;
        while !search.is_done() {
            search.step(self, MAX_SEARCH_NODES);
        }
        search.finish(self)
    }
}
