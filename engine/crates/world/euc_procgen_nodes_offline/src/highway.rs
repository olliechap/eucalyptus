//! Highways (PROC-09, PROC-24, PROC-26): `road.highway@3` joins anchor points with least-cost
//! routes over the height field and returns each route as a road spline.
//!
//! 1. **Which anchors.** The anchors are joined by a minimum spanning tree on straight-line
//!    distance (Kruskal, ties by anchor order), so every anchor is reached and no two routes
//!    duplicate a link.
//! 2. **Routing.** A* over a lattice of `step_m` cells laid over the node's region, each cell
//!    joined to 16 neighbours (the eight around it and the eight a knight's move away, so a
//!    route can turn by less than 45°). A move costs its length times
//!    `1 + grade_weight · (grade / max_grade)² + avoid_weight · avoid`, and a cell whose
//!    `avoid` mask is 1 cannot be entered. The heuristic is the straight-line distance, which
//!    never overestimates, so the route is the cheapest on the lattice.
//!
//!    A route leaves each anchor from its **end cell** (PROC-26): the anchor's nearest cell when
//!    the straight stretch to it stays off blocked ground, otherwise the nearest cell within two
//!    steps whose stretch does (ties by lower row, then lower column). An anchor where `avoid`
//!    is 1, or with no such cell, is refused with [`ProcError::Anchor`] naming it. The anchor
//!    takes its end cell's place in the line only where the stretch to the next cell is clear,
//!    so no stretch of a highway, its ends included, crosses blocked ground.
//! 3. **Smoothing.** The lattice route is simplified (Douglas-Peucker, half a cell), resampled
//!    to control points `spacing_m` apart, and relaxed where three points in a row turn on a
//!    circle tighter than `min_radius_m`. The ends stay on the anchors. Simplifying and relaxing
//!    never put a stretch on blocked ground.
//! 4. **Anchor heights.** Every anchor gets one height, which every highway ending at it ends
//!    at exactly, so highways that share a town meet there (PROC-24). It is the anchor's
//!    ground height wherever each link can climb between its two anchors' ground at
//!    `max_grade` over its route; elsewhere the heights are evened out along the tree just
//!    enough that every link can (see [`anchor_heights`]).
//! 5. **Grade.** The heights along the route are the mean of the highest and the lowest
//!    profiles that climb at most `max_grade` between control points and stay below (above)
//!    the ground, so cuts and fills balance, clamped near the ends so they reach the anchors'
//!    heights within the grade (see [`pinned_profile`]). No two control points are steeper
//!    than `max_grade` apart.
//!
//! Everything is plain `f64` arithmetic and square roots, in a fixed order, so the splines are
//! the same bits on every machine. A spline's id comes from the node and the ids of the two
//! anchors it joins, so it survives a reseed and any change that keeps both anchors.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;

use euc_procgen::{
    AnchorProblem, Field, GenContext, GenSpline, GridRect, NodeDesc, NodeInputs, NodeOutputs,
    NodeScope, NodeTypeName, OutputElementId, ParamDesc, ParamValue, Params, PinData, PinDesc,
    PinType, ProcError, ProcNode, SplineClass, SplineSet, SplineVertex,
};

/// The most routing cells one run may lay out. A larger region needs a larger `step_m`.
pub const MAX_ROUTING_CELLS: u64 = 1 << 24;
/// The most control points one highway may have: a terrain spline's limit.
pub const MAX_HIGHWAY_POINTS: usize = 4096;
/// Relaxation passes for the turning radius, at most.
const RELAX_PASSES: usize = 512;

/// `road.highway@3`. Global and offline only. Version 2 (PROC-24) gives each anchor one
/// height for every highway that ends at it; version 3 (PROC-26) checks the stretches to the
/// anchors against `avoid` and refuses an anchor on blocked ground. Earlier versions are no
/// longer registered.
pub struct Highway;

/// The 16 moves: `(dx, dz)` in cells.
const MOVES: [(i64, i64); 16] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
    (2, 1),
    (2, -1),
    (-2, 1),
    (-2, -1),
    (1, 2),
    (1, -2),
    (-1, 2),
    (-1, -2),
];

/// The settings of one run, read from the parameters.
struct Settings {
    step_m: f64,
    max_grade: f64,
    grade_weight: f64,
    avoid_weight: f64,
    width_m: f32,
    lanes_each_way: u8,
    speed_limit_mps: f32,
    min_radius_m: f64,
    spacing_m: f64,
    tag: String,
}

impl Settings {
    fn read(params: &Params) -> Result<Self, ProcError> {
        let positive = |name: &str| -> Result<f64, ProcError> {
            let value = params.f64(name)?;
            if value > 0.0 && value.is_finite() {
                Ok(value)
            } else {
                Err(ProcError::Param {
                    name: name.into(),
                    reason: "must be more than 0".into(),
                })
            }
        };
        Ok(Self {
            step_m: positive("step_m")?,
            max_grade: positive("max_grade")?,
            grade_weight: params.f64("grade_weight")?.max(0.0),
            avoid_weight: params.f64("avoid_weight")?.max(0.0),
            width_m: positive("width_m")? as f32,
            lanes_each_way: params.i64("lanes_each_way")?.clamp(0, 255) as u8,
            speed_limit_mps: params.f64("speed_limit_mps")?.max(0.0) as f32,
            min_radius_m: params.f64("min_radius_m")?.max(0.0),
            spacing_m: positive("spacing_m")?,
            tag: params.text("tag")?.to_string(),
        })
    }
}

/// A field read between samples, in world metres; outside the field the nearest edge.
fn bilinear(field: &Field, x_m: f64, z_m: f64, res: f64) -> f64 {
    bilinear_samples(field, x_m / res, z_m / res)
}

/// A field read between samples, at `(u, v)` in samples; outside the field the nearest edge.
fn bilinear_samples(field: &Field, u: f64, v: f64) -> f64 {
    let rect = field.rect();
    let (x1, z1) = rect.end();
    let u = u.clamp(rect.x as f64, (x1 - 1) as f64);
    let v = v.clamp(rect.z as f64, (z1 - 1) as f64);
    let (ix, iz) = (u.floor() as i64, v.floor() as i64);
    let (fx, fz) = (u - ix as f64, v - iz as f64);
    let at = |x: i64, z: i64| f64::from(field.at(x.min(x1 - 1), z.min(z1 - 1)));
    let top = at(ix, iz) * (1.0 - fx) + at(ix + 1, iz) * fx;
    let bottom = at(ix, iz + 1) * (1.0 - fx) + at(ix + 1, iz + 1) * fx;
    top * (1.0 - fz) + bottom * fz
}

/// Where a route may not go: where the avoid mask is 1, read between samples.
#[derive(Clone, Copy)]
struct Blocker<'a> {
    avoid: Option<&'a Field>,
    res: f64,
    /// Longest step between the points a segment is checked at, in metres.
    every: f64,
}

impl Blocker<'_> {
    fn blocked(&self, p: [f64; 2]) -> bool {
        self.avoid
            .is_some_and(|field| bilinear(field, p[0], p[1], self.res) >= 1.0)
    }

    /// Whether the straight segment from `a` to `b` stays off blocked ground: it is read at
    /// points at most `every` apart, ends included, and wherever it crosses a row or column of
    /// samples (PROC-26). On a row or column the mask is read between two samples only, so a
    /// wall one sample thick, which is blocked only along its own row or column, is seen
    /// wherever a segment crosses it.
    fn clear(&self, a: [f64; 2], b: [f64; 2]) -> bool {
        let Some(field) = self.avoid else {
            return true;
        };
        let steps = (distance(a, b) / self.every).ceil().max(1.0) as usize;
        let sampled = (0..=steps).all(|k| {
            let t = k as f64 / steps as f64;
            !self.blocked([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
        });
        if !sampled {
            return false;
        }
        // The crossings, in samples, with the crossed coordinate exactly on its row or column.
        let (ua, ub) = (
            [a[0] / self.res, a[1] / self.res],
            [b[0] / self.res, b[1] / self.res],
        );
        for axis in 0..2 {
            let other = 1 - axis;
            let d = ub[axis] - ua[axis];
            if d == 0.0 {
                continue;
            }
            let (lo, hi) = (ua[axis].min(ub[axis]), ua[axis].max(ub[axis]));
            let mut line = lo.ceil();
            while line <= hi {
                let t = (line - ua[axis]) / d;
                let across = ua[other] + (ub[other] - ua[other]) * t;
                let (u, v) = if axis == 0 {
                    (line, across)
                } else {
                    (across, line)
                };
                if bilinear_samples(field, u, v) >= 1.0 {
                    return false;
                }
                line += 1.0;
            }
        }
        true
    }
}

/// The routing lattice over a region.
struct Lattice {
    origin: [f64; 2],
    step: f64,
    nx: i64,
    nz: i64,
    height: Vec<f64>,
    avoid: Vec<f64>,
}

impl Lattice {
    fn new(
        rect: GridRect,
        res: f64,
        step: f64,
        height: &Field,
        avoid: Option<&Field>,
    ) -> Result<Self, ProcError> {
        let origin = [rect.x as f64 * res, rect.z as f64 * res];
        let extent = [
            f64::from(rect.w.saturating_sub(1)) * res,
            f64::from(rect.h.saturating_sub(1)) * res,
        ];
        let nx = (extent[0] / step).floor() as i64 + 1;
        let nz = (extent[1] / step).floor() as i64 + 1;
        if (nx as u64).saturating_mul(nz as u64) > MAX_ROUTING_CELLS {
            return Err(ProcError::Field(format!(
                "road.highway: {nx} × {nz} routing cells is more than {MAX_ROUTING_CELLS}; raise step_m"
            )));
        }
        let mut lattice = Self {
            origin,
            step,
            nx,
            nz,
            height: Vec::with_capacity((nx * nz) as usize),
            avoid: Vec::with_capacity((nx * nz) as usize),
        };
        for j in 0..nz {
            for i in 0..nx {
                let [x, z] = lattice.world(i, j);
                lattice.height.push(bilinear(height, x, z, res));
                lattice
                    .avoid
                    .push(avoid.map_or(0.0, |field| bilinear(field, x, z, res).clamp(0.0, 1.0)));
            }
        }
        Ok(lattice)
    }

    fn world(&self, i: i64, j: i64) -> [f64; 2] {
        [
            self.origin[0] + i as f64 * self.step,
            self.origin[1] + j as f64 * self.step,
        ]
    }

    fn nearest(&self, p: [f64; 2]) -> (i64, i64) {
        let i = ((p[0] - self.origin[0]) / self.step).round() as i64;
        let j = ((p[1] - self.origin[1]) / self.step).round() as i64;
        (i.clamp(0, self.nx - 1), j.clamp(0, self.nz - 1))
    }

    fn index(&self, i: i64, j: i64) -> usize {
        (j * self.nx + i) as usize
    }

    /// The cell a route from `anchor` starts or ends at: the anchor's nearest cell when the
    /// straight stretch to it stays off blocked ground; otherwise, of the cells within two steps
    /// of the anchor whose stretch does, the nearest, ties by lower row and then lower column
    /// (the lower cell index). `None` when there is no such cell.
    fn end_cell(&self, anchor: [f64; 2], blocker: &Blocker<'_>) -> Option<(i64, i64)> {
        let open = |(i, j): (i64, i64)| {
            self.avoid[self.index(i, j)] < 1.0 && blocker.clear(anchor, self.world(i, j))
        };
        let near = self.nearest(anchor);
        if open(near) {
            return Some(near);
        }
        let reach = 2.0 * self.step;
        let mut best: Option<(u64, i64, i64)> = None;
        for j in (near.1 - 2).max(0)..=(near.1 + 2).min(self.nz - 1) {
            for i in (near.0 - 2).max(0)..=(near.0 + 2).min(self.nx - 1) {
                let d = distance(anchor, self.world(i, j));
                // Distances are finite and not negative, so their bits sort as they do.
                let key = (d.to_bits(), j, i);
                if d <= reach && best.is_none_or(|b| key < b) && open((i, j)) {
                    best = Some(key);
                }
            }
        }
        best.map(|(_, j, i)| (i, j))
    }

    /// The cheapest route between two cells, as cells from `from` to `to`; `None` when every
    /// way is blocked.
    fn route(
        &self,
        from: (i64, i64),
        to: (i64, i64),
        s: &Settings,
        blocker: &Blocker<'_>,
    ) -> Option<Vec<(i64, i64)>> {
        let count = (self.nx * self.nz) as usize;
        let mut best = vec![f64::INFINITY; count];
        let mut came = vec![u32::MAX; count];
        let goal = self.index(to.0, to.1);
        let start = self.index(from.0, from.1);
        let target = self.world(to.0, to.1);
        let guess = |i: i64, j: i64| {
            let [x, z] = self.world(i, j);
            ((x - target[0]) * (x - target[0]) + (z - target[1]) * (z - target[1])).sqrt()
        };
        // Costs are finite and not negative, so their bits sort as the numbers do; ties go to
        // the lower cell index.
        let mut open = BinaryHeap::new();
        best[start] = 0.0;
        open.push(Reverse((guess(from.0, from.1).to_bits(), start as u32)));
        let lengths: Vec<f64> = MOVES
            .iter()
            .map(|(dx, dz)| ((dx * dx + dz * dz) as f64).sqrt() * self.step)
            .collect();
        while let Some(Reverse((estimate, cell))) = open.pop() {
            let cell = cell as usize;
            if cell == goal {
                break;
            }
            let (i, j) = (cell as i64 % self.nx, cell as i64 / self.nx);
            let here = best[cell];
            if f64::from_bits(estimate) > here + guess(i, j) {
                continue; // a stale entry
            }
            for (&(dx, dz), &length) in MOVES.iter().zip(&lengths) {
                let (ni, nj) = (i + dx, j + dz);
                if ni < 0 || nj < 0 || ni >= self.nx || nj >= self.nz {
                    continue;
                }
                let next = self.index(ni, nj);
                // A move may not cross blocked ground between its cells, so a thin wall
                // cannot be stepped over.
                if self.avoid[next] >= 1.0 || !blocker.clear(self.world(i, j), self.world(ni, nj)) {
                    continue;
                }
                let grade = (self.height[next] - self.height[cell]).abs() / length;
                let steep = grade / s.max_grade;
                let avoid = (self.avoid[cell] + self.avoid[next]) * 0.5;
                let cost = length * (1.0 + s.grade_weight * steep * steep + s.avoid_weight * avoid);
                let total = here + cost;
                if total < best[next] {
                    best[next] = total;
                    came[next] = cell as u32;
                    open.push(Reverse(((total + guess(ni, nj)).to_bits(), next as u32)));
                }
            }
        }
        if !best[goal].is_finite() {
            return None;
        }
        let mut cells = vec![to];
        let mut at = goal;
        while at != start {
            at = came[at] as usize;
            cells.push((at as i64 % self.nx, at as i64 / self.nx));
        }
        cells.reverse();
        Some(cells)
    }
}

/// Douglas-Peucker: the points of `line` that keep it within `tolerance` metres, and keep
/// every straight stretch off blocked ground.
fn simplify(line: &[[f64; 2]], tolerance: f64, blocker: &Blocker<'_>) -> Vec<[f64; 2]> {
    if line.len() < 3 {
        return line.to_vec();
    }
    let mut keep = vec![false; line.len()];
    keep[0] = true;
    keep[line.len() - 1] = true;
    let mut spans = vec![(0usize, line.len() - 1)];
    while let Some((a, b)) = spans.pop() {
        let (pa, pb) = (line[a], line[b]);
        let (dx, dz) = (pb[0] - pa[0], pb[1] - pa[1]);
        let len = (dx * dx + dz * dz).sqrt();
        let mut far = (0.0, a);
        for (k, p) in line.iter().enumerate().take(b).skip(a + 1) {
            let d = if len > 0.0 {
                ((p[0] - pa[0]) * dz - (p[1] - pa[1]) * dx).abs() / len
            } else {
                ((p[0] - pa[0]) * (p[0] - pa[0]) + (p[1] - pa[1]) * (p[1] - pa[1])).sqrt()
            };
            if d > far.0 {
                far = (d, k);
            }
        }
        if b > a + 1 && far.1 == a {
            far.1 = (a + b) / 2;
        }
        if b > a + 1 && (far.0 > tolerance || !blocker.clear(pa, pb)) {
            keep[far.1] = true;
            spans.push((a, far.1));
            spans.push((far.1, b));
        }
    }
    line.iter()
        .zip(&keep)
        .filter(|(_, keep)| **keep)
        .map(|(p, _)| *p)
        .collect()
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])).sqrt()
}

/// `line` with each stretch cut into equal parts at most `spacing` long. Every point of
/// `line` is kept, so no new stretch cuts a corner.
fn resample(line: &[[f64; 2]], spacing: f64) -> Vec<[f64; 2]> {
    let mut out = vec![line[0]];
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let parts = ((distance(a, b) / spacing).ceil() as usize).max(1);
        for k in 1..=parts {
            let t = k as f64 / parts as f64;
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    out
}

/// The radius of the circle through three points; infinite when they are in a line.
pub fn turn_radius(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if cross == 0.0 {
        return f64::INFINITY;
    }
    distance(a, b) * distance(b, c) * distance(a, c) / (2.0 * cross.abs())
}

/// Moves points that turn too tightly toward the middle of their neighbours, all at once each
/// pass, until none does or the passes run out. The ends never move, and a point stays put
/// where moving it would put the line on blocked ground: there the block wins over the radius.
fn relax(points: &mut [[f64; 2]], min_radius: f64, blocker: &Blocker<'_>) {
    if points.len() < 3 || min_radius <= 0.0 {
        return;
    }
    for _ in 0..RELAX_PASSES {
        let before = points.to_vec();
        let mut moved = false;
        for k in 1..before.len() - 1 {
            if turn_radius(before[k - 1], before[k], before[k + 1]) < min_radius {
                let mut q = before[k];
                for axis in 0..2 {
                    q[axis] =
                        before[k][axis] * 0.5 + (before[k - 1][axis] + before[k + 1][axis]) * 0.25;
                }
                // Checked against where the neighbours end up: the one before has had its
                // turn this pass, and the one after checks itself against this point when
                // it has its turn, so every stretch that changes is checked.
                if blocker.clear(points[k - 1], q) && blocker.clear(q, before[k + 1]) {
                    points[k] = q;
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
}

/// Heights that change by at most `grade` per metre along the line: the mean of the highest
/// such profile on or under the ground and the lowest on or over it.
pub fn grade_profile(ground: &[f64], gaps: &[f64], grade: f64) -> Vec<f64> {
    let n = ground.len();
    let mut low = ground.to_vec();
    let mut high = ground.to_vec();
    for k in 1..n {
        low[k] = low[k].min(low[k - 1] + grade * gaps[k - 1]);
        high[k] = high[k].max(high[k - 1] - grade * gaps[k - 1]);
    }
    for k in (0..n.saturating_sub(1)).rev() {
        low[k] = low[k].min(low[k + 1] + grade * gaps[k]);
        high[k] = high[k].max(high[k + 1] - grade * gaps[k]);
    }
    low.iter().zip(&high).map(|(l, h)| (l + h) * 0.5).collect()
}

/// [`grade_profile`] pinned to `ends`: the free profile clamped between the two cones that
/// climb at most `grade` per metre from each end, with the end points exactly `ends`. Where
/// the ends can be joined within the grade (`|ends[1] - ends[0]|` at most `grade` times the
/// length), no two points are steeper than `grade` apart; away from the ends the profile is
/// the free one.
pub fn pinned_profile(ground: &[f64], gaps: &[f64], grade: f64, ends: [f64; 2]) -> Vec<f64> {
    let n = ground.len();
    let mut profile = grade_profile(ground, gaps, grade);
    if n == 0 {
        return profile;
    }
    // Distance to the end, summed from the end so both cones are as exact at their own end.
    let mut to_end = vec![0.0; n];
    for k in (0..n - 1).rev() {
        to_end[k] = to_end[k + 1] + gaps[k];
    }
    let mut from_start = 0.0;
    for k in 0..n {
        if k > 0 {
            from_start += gaps[k - 1];
        }
        let low = (ends[0] - grade * from_start).max(ends[1] - grade * to_end[k]);
        let high = (ends[0] + grade * from_start).min(ends[1] + grade * to_end[k]);
        profile[k] = profile[k].min(high).max(low);
    }
    profile[0] = ends[0];
    profile[n - 1] = ends[1];
    profile
}

/// One height per anchor. `links` are the spanning tree's links, `(a, b, route length)`. With
/// `D(a, b)` the route length between two anchors along the tree, the height of `a` is the
/// mean of `min_b(ground_b + grade · D(a, b))` and `max_b(ground_b - grade · D(a, b))`: the
/// highest heights on or under the ground and the lowest on or over it that change by at most
/// `grade` per metre along the tree. Both change by at most that along every link, so their
/// mean does too and every link can climb between its ends; where every link already can,
/// each height is the ground's. Anchors the links do not join to `a` do not count for it.
pub fn anchor_heights(ground: &[f64], links: &[(usize, usize, f64)], grade: f64) -> Vec<f64> {
    let n = ground.len();
    let mut next: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    for &(a, b, length) in links {
        next[a].push((b, length));
        next[b].push((a, length));
    }
    let mut heights = Vec::with_capacity(n);
    let mut reach = vec![f64::INFINITY; n];
    let mut stack = Vec::new();
    for a in 0..n {
        reach.fill(f64::INFINITY);
        reach[a] = 0.0;
        stack.push(a);
        let (mut low, mut high) = (ground[a], ground[a]);
        // A tree: each anchor is reached once, by its one path from `a`.
        while let Some(at) = stack.pop() {
            for &(b, length) in &next[at] {
                if reach[b].is_infinite() {
                    reach[b] = reach[at] + length;
                    low = low.min(ground[b] + grade * reach[b]);
                    high = high.max(ground[b] - grade * reach[b]);
                    stack.push(b);
                }
            }
        }
        heights.push((low + high) * 0.5);
    }
    heights
}

/// One routed link of the spanning tree: its anchors, control points and the gaps between them.
struct Route {
    a: usize,
    b: usize,
    line: Vec<[f64; 2]>,
    gaps: Vec<f64>,
}

/// A union-find over anchor indices, for the spanning tree.
fn find(parent: &mut [usize], mut a: usize) -> usize {
    while parent[a] != a {
        parent[a] = parent[parent[a]];
        a = parent[a];
    }
    a
}

impl ProcNode for Highway {
    fn desc(&self) -> NodeDesc {
        let p = |name: &str, value: f64, min: f64, max: f64, unit: &str, help: &str| {
            ParamDesc::new(name, ParamValue::Float(value), help)
                .range(min, max)
                .unit(unit)
        };
        NodeDesc {
            name: NodeTypeName::new("road.highway", 3).expect("a well-formed name"),
            category: "roads".into(),
            inputs: vec![
                PinDesc::new("height", PinType::Heightfield),
                PinDesc::new("anchors", PinType::PointSet),
                PinDesc::optional("avoid", PinType::Mask),
            ],
            outputs: vec![PinDesc::new("splines", PinType::SplineSet)],
            params: vec![
                p(
                    "step_m",
                    16.0,
                    1.0,
                    1024.0,
                    "m",
                    "Routing cell size. Larger is faster and coarser.",
                ),
                p(
                    "max_grade",
                    0.06,
                    0.005,
                    0.5,
                    "",
                    "Steepest climb between control points, rise over run.",
                ),
                p(
                    "grade_weight",
                    4.0,
                    0.0,
                    1000.0,
                    "",
                    "How strongly routes avoid climbing: cost added at the steepest grade.",
                ),
                p(
                    "avoid_weight",
                    20.0,
                    0.0,
                    1.0e6,
                    "",
                    "Cost added where the avoid mask is set; where it is 1 a route cannot go.",
                ),
                p(
                    "width_m",
                    14.0,
                    1.0,
                    256.0,
                    "m",
                    "Width of the highway, edge to edge.",
                ),
                ParamDesc::new(
                    "lanes_each_way",
                    ParamValue::Int(2),
                    "Traffic lanes in each direction.",
                )
                .range(0.0, 16.0),
                p("speed_limit_mps", 30.0, 0.0, 150.0, "m/s", "Speed limit."),
                p(
                    "min_radius_m",
                    250.0,
                    0.0,
                    10_000.0,
                    "m",
                    "Tightest curve, as the radius through three control points in a row.",
                ),
                p(
                    "spacing_m",
                    20.0,
                    1.0,
                    1000.0,
                    "m",
                    "Distance between control points.",
                ),
                ParamDesc::new(
                    "tag",
                    ParamValue::Text("highway".into()),
                    "The tag the splines carry, for masks and the bake.",
                ),
            ],
        }
    }

    fn scope(&self) -> NodeScope {
        NodeScope::Global
    }

    fn runtime_allowed(&self) -> bool {
        false
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let s = Settings::read(params)?;
        let height = inputs.heightfield("height")?;
        let anchors = inputs.points("anchors")?;
        let avoid = match inputs.get("avoid") {
            Some(_) => Some(inputs.mask("avoid")?),
            None => None,
        };
        let res = f64::from(ctx.resolution_m);
        let lattice = Lattice::new(ctx.region, res, s.step_m, height, avoid)?;
        let blocker = Blocker {
            avoid,
            res,
            every: (res * 0.5).min(s.step_m * 0.25),
        };

        // Every anchor a road can end at, and the cell its routes leave from, in anchor order.
        let points = anchors.items();
        let mut ends = Vec::with_capacity(points.len());
        for p in points {
            let refuse = |problem| ProcError::Anchor {
                node: self.desc().name,
                anchor: p.id,
                x: p.x,
                z: p.z,
                problem,
            };
            if blocker.blocked([p.x, p.z]) {
                return Err(refuse(AnchorProblem::OnBlockedGround));
            }
            ends.push(
                lattice
                    .end_cell([p.x, p.z], &blocker)
                    .ok_or_else(|| refuse(AnchorProblem::Walled))?,
            );
        }

        // The spanning tree, shortest links first; ties by anchor order.
        let mut links: Vec<(u64, usize, usize)> = Vec::new();
        for a in 0..points.len() {
            for b in a + 1..points.len() {
                let (dx, dz) = (points[b].x - points[a].x, points[b].z - points[a].z);
                links.push(((dx * dx + dz * dz).to_bits(), a, b));
            }
        }
        links.sort_unstable();
        let mut parent: Vec<usize> = (0..points.len()).collect();
        // Every link of the tree with its route length, and the routes that are roads.
        let mut tree: Vec<(usize, usize, f64)> = Vec::new();
        let mut routes: Vec<Route> = Vec::new();
        for (_, a, b) in links {
            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
            if ra == rb {
                continue;
            }
            parent[ra.max(rb)] = ra.min(rb);
            let (pa, pb) = (&points[a], &points[b]);
            let cells = lattice
                .route(ends[a], ends[b], &s, &blocker)
                .ok_or_else(|| ProcError::NodeFailed {
                    node: self.desc().name,
                    reason: format!(
                        "anchors at ({}, {}) and ({}, {}) cannot be joined: every way is blocked",
                        pa.x, pa.z, pb.x, pb.z
                    ),
                })?;
            let mut line: Vec<[f64; 2]> = cells.iter().map(|&(i, j)| lattice.world(i, j)).collect();
            // The ends sit on the anchors themselves, so routes that share one meet there. An
            // anchor takes its end cell's place where the stretch from it to the next point is
            // clear, and comes before the end cell otherwise: the stretch to the end cell is
            // clear (`end_cell`) and so is every move of the route, so every stretch is.
            let (ea, eb) = ([pa.x, pa.z], [pb.x, pb.z]);
            if line.len() == 1 {
                line = if blocker.clear(ea, eb) {
                    vec![ea, eb]
                } else {
                    vec![ea, line[0], eb]
                };
            } else {
                if blocker.clear(ea, line[1]) {
                    line[0] = ea;
                } else {
                    line.insert(0, ea);
                }
                let last = line.len() - 1;
                if blocker.clear(line[last - 1], eb) {
                    line[last] = eb;
                } else {
                    line.push(eb);
                }
            }
            let last = line.len() - 1;
            if distance(line[0], line[last]) == 0.0 && line.len() == 2 {
                // Two anchors in one place need no road, and share a height.
                tree.push((a, b, 0.0));
                continue;
            }
            let mut line = resample(&simplify(&line, s.step_m * 0.5, &blocker), s.spacing_m);
            relax(&mut line, s.min_radius_m, &blocker);
            // Terrain refuses two control points in a row in one place.
            line.dedup();
            debug_assert!(
                line.windows(2).all(|w| blocker.clear(w[0], w[1])),
                "a highway stretch crosses blocked ground"
            );
            if line.len() > MAX_HIGHWAY_POINTS {
                return Err(ProcError::NodeFailed {
                    node: self.desc().name,
                    reason: format!(
                        "a highway needs {} control points, more than {MAX_HIGHWAY_POINTS}; raise spacing_m",
                        line.len()
                    ),
                });
            }
            let gaps: Vec<f64> = line.windows(2).map(|w| distance(w[0], w[1])).collect();
            tree.push((a, b, gaps.iter().sum()));
            routes.push(Route { a, b, line, gaps });
        }

        // One height per anchor, then each route's profile pinned to its two anchors.
        let ground_at: Vec<f64> = points
            .iter()
            .map(|p| bilinear(height, p.x, p.z, res))
            .collect();
        let anchor_y = anchor_heights(&ground_at, &tree, s.max_grade);
        let mut splines = Vec::with_capacity(routes.len());
        for Route { a, b, line, gaps } in routes {
            let (pa, pb) = (&points[a], &points[b]);
            let ground: Vec<f64> = line
                .iter()
                .map(|p| bilinear(height, p[0], p[1], res))
                .collect();
            let heights = pinned_profile(&ground, &gaps, s.max_grade, [anchor_y[a], anchor_y[b]]);
            let (lo, hi) = (pa.id.0.min(pb.id.0), pa.id.0.max(pb.id.0));
            splines.push(GenSpline {
                id: OutputElementId::in_cell(ctx.node, lo as i64, hi as i64, 0),
                class: SplineClass::Road,
                tag: s.tag.clone(),
                lanes_each_way: s.lanes_each_way,
                speed_limit_mps: s.speed_limit_mps,
                points: line
                    .iter()
                    .zip(&heights)
                    .map(|(p, y)| SplineVertex {
                        pos: [p[0], *y, p[1]],
                        width_m: s.width_m,
                        bank_rad: 0.0,
                    })
                    .collect(),
            });
        }
        let set = SplineSet::new(ctx.region, ctx.resolution_m, splines)?;
        Ok(NodeOutputs::new().with("splines", PinData::SplineSet(Arc::new(set))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grade_profile_never_climbs_faster_than_the_grade() {
        let ground = [0.0, 10.0, -5.0, 3.0, 3.0, 40.0, 0.0];
        let gaps = [20.0, 20.0, 5.0, 50.0, 20.0, 20.0];
        let profile = grade_profile(&ground, &gaps, 0.06);
        for (k, gap) in gaps.iter().enumerate() {
            assert!((profile[k + 1] - profile[k]).abs() <= 0.06 * gap * (1.0 + 1e-12));
        }
        // Flat ground stays as it is.
        assert_eq!(grade_profile(&[2.0; 4], &[1.0; 3], 0.06), vec![2.0; 4]);
    }

    #[test]
    fn a_pinned_profile_meets_its_ends_within_the_grade() {
        let ground = [0.0, 10.0, -5.0, 3.0, 3.0, 40.0, 0.0];
        let gaps = [20.0, 20.0, 5.0, 50.0, 20.0, 20.0];
        let ends = [4.0, -3.0];
        let profile = pinned_profile(&ground, &gaps, 0.06, ends);
        assert_eq!((profile[0], profile[6]), (4.0, -3.0));
        for (k, gap) in gaps.iter().enumerate() {
            assert!((profile[k + 1] - profile[k]).abs() <= 0.06 * gap * (1.0 + 1e-12));
        }
        // Away from the ends (here, ten times as far apart) it is the free profile.
        let far = gaps.map(|g| g * 10.0);
        let free = grade_profile(&ground, &far, 0.06);
        assert_eq!(pinned_profile(&ground, &far, 0.06, ends)[3], free[3]);
        // Flat ground with its own height at the ends stays as it is.
        assert_eq!(
            pinned_profile(&[2.0; 4], &[1.0; 3], 0.06, [2.0, 2.0]),
            vec![2.0; 4]
        );
    }

    #[test]
    fn anchor_heights_keep_the_ground_unless_a_link_is_too_steep() {
        // A path of three anchors 100 m apart: 5 m rises are within 0.06.
        let links = [(0, 1, 100.0), (1, 2, 100.0)];
        assert_eq!(
            anchor_heights(&[0.0, 5.0, 3.0], &links, 0.06),
            vec![0.0, 5.0, 3.0]
        );
        // A 20 m rise over 100 m is not: the two ends move toward each other, the third
        // anchor stays where its link allows.
        let heights = anchor_heights(&[0.0, 20.0, 20.0], &links, 0.06);
        assert!(
            (heights[1] - heights[0]).abs() <= 6.0 * (1.0 + 1e-12),
            "{heights:?}"
        );
        assert!(
            (heights[2] - heights[1]).abs() <= 6.0 * (1.0 + 1e-12),
            "{heights:?}"
        );
        assert_eq!(heights, vec![7.0, 13.0, 16.0]);
        // Two anchors in one place share a height.
        let heights = anchor_heights(&[0.0, 1.0, 9.0], &[(0, 1, 0.0), (1, 2, 1000.0)], 0.06);
        assert_eq!(heights[0], heights[1]);
    }

    #[test]
    fn simplify_keeps_corners_and_resample_keeps_ends() {
        let line = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [2.0, 2.0]];
        let open = Blocker {
            avoid: None,
            res: 1.0,
            every: 1.0,
        };
        assert_eq!(
            simplify(&line, 0.1, &open),
            vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]]
        );
        let even = resample(&[[0.0, 0.0], [10.0, 0.0]], 3.0);
        assert_eq!(even.len(), 5);
        assert_eq!(even[0], [0.0, 0.0]);
        assert_eq!(even[4], [10.0, 0.0]);
        assert!((distance(even[1], even[2]) - 2.5).abs() < 1e-12);
    }

    #[test]
    fn relaxing_opens_tight_turns_and_keeps_the_ends() {
        let mut points = resample(&[[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]], 10.0);
        let ends = (points[0], points[points.len() - 1]);
        let open = Blocker {
            avoid: None,
            res: 1.0,
            every: 1.0,
        };
        relax(&mut points, 60.0, &open);
        assert_eq!((points[0], points[points.len() - 1]), ends);
        let tightest = points
            .windows(3)
            .map(|w| turn_radius(w[0], w[1], w[2]))
            .fold(f64::INFINITY, f64::min);
        assert!(tightest >= 60.0, "{tightest}");
    }
}
