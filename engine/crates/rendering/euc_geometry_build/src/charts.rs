//! Chart layout (LGT-20, moved here for WPART-16): a mesh's triangles cut into charts, each
//! flattened without overlap and packed with padding into a square, deterministically and with
//! no trigonometry. Lighting's lightmap UVs (`euc_lighting_bake::generate_lightmap_uvs`) and
//! the world cook's HLOD material atlases both lay out their charts here, so the two share one
//! layout and lightmap bytes are what they were before the move.
//!
//! A chart grows breadth first from the first triangle not yet in one, across edges shared by
//! position, taking a neighbour whose face is within about 37° of the seed's and whose
//! flattened triangle does not overlap the chart's. It is flattened onto the plane at right
//! angles to its seed's normal, turned to its smallest bounding box over its convex hull's edge
//! directions and laid wider than tall. A skyline packer places the charts bottom-left in a
//! square of [`ChartLayout::resolution`] texels with [`ChartSettings::padding`] texels clear
//! round each, at the largest scale that fits, found by halving then bisection.

use std::collections::{BTreeMap, VecDeque};

/// The largest side of a layout, in texels.
pub const MAX_LAYOUT_SIZE: u32 = 8192;
/// Most padding texels round a chart.
pub const MAX_PADDING: u32 = 16;
/// The smallest layout a mesh gets, in texels.
pub const MIN_RESOLUTION: u32 = 16;
/// Most vertices, and most triangles, in one laid-out mesh.
pub const MAX_CHART_VERTICES: u32 = 1 << 24;

/// A neighbour joins a chart when its face normal is within this cosine of the seed's (about
/// 37°), so flattening stretches no triangle's area by more than 1.25.
pub const CHART_COS: f32 = 0.8;
/// Bisection steps once the fitting scale is bracketed.
const BISECT: u32 = 10;

type V2 = [f32; 2];
type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normalize(a: V3) -> V3 {
    let len = dot(a, a).sqrt();
    if len > 0.0 {
        scale(a, 1.0 / len)
    } else {
        a
    }
}
/// Two unit vectors at right angles to `n` and to each other.
fn basis(n: V3) -> (V3, V3) {
    let a = if n[0].abs() > 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let t = normalize(cross(a, n));
    (t, cross(n, t))
}

/// Why a mesh could not be laid out.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChartError {
    /// The mesh or the settings are not something a layout can be made of.
    #[error("{0}")]
    BadInput(String),
    /// The charts do not fit the largest layout.
    #[error("{0}")]
    DoNotFit(String),
}

/// How a layout is made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartSettings {
    /// The texel density the layout is sized for (texels per metre of the mesh).
    pub texels_per_m: f32,
    /// Texels kept clear round every chart at the layout's resolution, so bilinear filtering
    /// and block compression never mix two charts.
    pub padding: u32,
    /// The largest layout, in texels.
    pub max_resolution: u32,
}

impl ChartSettings {
    /// Why these settings make no layout, if they do not.
    pub fn check(&self) -> Result<(), ChartError> {
        let bad = |why: &str| Err(ChartError::BadInput(why.to_string()));
        if !(self.texels_per_m.is_finite()
            && self.texels_per_m > 0.0
            && self.texels_per_m <= 1024.0)
        {
            return bad("the texel density must be above 0 and at most 1024 a metre");
        }
        if self.padding > MAX_PADDING {
            return bad("padding is at most 16 texels");
        }
        if !(MIN_RESOLUTION..=MAX_LAYOUT_SIZE).contains(&self.max_resolution)
            || !self.max_resolution.is_multiple_of(4)
        {
            return bad("the largest layout must be a multiple of 4 from 16 to 8192");
        }
        Ok(())
    }
}

/// A mesh's chart layout: its triangles in their order, over vertices split where a position
/// is in two charts.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartLayout {
    /// The side in texels the charts were packed for.
    pub resolution: u32,
    pub charts: u32,
    /// The source vertex of each new vertex.
    pub remap: Vec<u32>,
    /// The source mesh's triangles, in order, over the new vertices.
    pub indices: Vec<u32>,
    /// One per new vertex, in [0, 1].
    pub uvs: Vec<V2>,
}

/// One chart while it grows: its triangles, its projection and a grid of its flattened
/// triangles for the overlap test.
struct Chart {
    triangles: Vec<u32>,
    /// The projection plane's basis.
    t: V3,
    b: V3,
    cells: BTreeMap<(i32, i32), Vec<u32>>,
    /// Triangles too large for the grid, tested against every candidate.
    large: Vec<u32>,
}

fn flatten(corners: &[V3; 3], t: V3, b: V3) -> [V2; 3] {
    corners.map(|p| [dot(p, t), dot(p, b)])
}

fn bounds2(tri: &[V2; 3]) -> (V2, V2) {
    let mut lo = [f32::MAX; 2];
    let mut hi = [f32::MIN; 2];
    for p in tri {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// Whether two flattened triangles overlap by more than `tol`: no edge normal of either
/// separates them. Triangles that only touch along an edge or at a corner do not overlap.
pub fn overlap(a: &[V2; 3], b: &[V2; 3], tol: f32) -> bool {
    for tri in [a, b] {
        for i in 0..3 {
            let (p, q) = (tri[i], tri[(i + 1) % 3]);
            let axis = [p[1] - q[1], q[0] - p[0]];
            let len = (axis[0] * axis[0] + axis[1] * axis[1]).sqrt();
            if len <= 0.0 {
                continue;
            }
            let project = |t: &[V2; 3]| {
                t.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| {
                    let d = v[0] * axis[0] + v[1] * axis[1];
                    (lo.min(d), hi.max(d))
                })
            };
            let ((amin, amax), (bmin, bmax)) = (project(a), project(b));
            let slack = tol * len;
            if amax <= bmin + slack || bmax <= amin + slack {
                return false;
            }
        }
    }
    true
}

impl Chart {
    fn cell_range(lo: V2, hi: V2, cell: f32) -> Option<[i32; 4]> {
        let c = |v: f32| (v / cell).floor().clamp(-1.0e6, 1.0e6) as i32;
        let r = [c(lo[0]), c(lo[1]), c(hi[0]), c(hi[1])];
        let count = (i64::from(r[2] - r[0]) + 1) * (i64::from(r[3] - r[1]) + 1);
        (count <= 64).then_some(r)
    }

    fn insert(&mut self, tri: u32, flat: &[V2; 3], cell: f32) {
        let (lo, hi) = bounds2(flat);
        match Self::cell_range(lo, hi, cell) {
            Some([x0, y0, x1, y1]) => {
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        self.cells.entry((x, y)).or_default().push(tri);
                    }
                }
            }
            None => self.large.push(tri),
        }
        self.triangles.push(tri);
    }

    /// Whether `flat` overlaps a triangle already in the chart.
    fn overlaps(&self, flat: &[V2; 3], flats: &[[V2; 3]], cell: f32, tol: f32) -> bool {
        if self
            .large
            .iter()
            .any(|t| overlap(flat, &flats[*t as usize], tol))
        {
            return true;
        }
        let (lo, hi) = bounds2(flat);
        let Some([x0, y0, x1, y1]) = Self::cell_range(lo, hi, cell) else {
            return self
                .triangles
                .iter()
                .any(|t| overlap(flat, &flats[*t as usize], tol));
        };
        for y in y0..=y1 {
            for x in x0..=x1 {
                if let Some(list) = self.cells.get(&(x, y))
                    && list.iter().any(|t| overlap(flat, &flats[*t as usize], tol))
                {
                    return true;
                }
            }
        }
        false
    }
}

/// The convex hull of `points` (Andrew's monotone chain), counter-clockwise.
fn hull(points: &[V2]) -> Vec<V2> {
    let mut p: Vec<V2> = points.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let turn = |o: V2, a: V2, b: V2| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut out: Vec<V2> = Vec::with_capacity(p.len() * 2);
    for pass in 0..2 {
        let start = out.len();
        let iter: Box<dyn Iterator<Item = &V2>> = if pass == 0 {
            Box::new(p.iter())
        } else {
            Box::new(p.iter().rev())
        };
        for &q in iter {
            while out.len() >= start + 2 && turn(out[out.len() - 2], out[out.len() - 1], q) <= 0.0 {
                out.pop();
            }
            out.push(q);
        }
        out.pop();
    }
    out
}

/// A skyline packer over a square of `side` texels: rects placed bottom-left.
pub struct Skyline {
    heights: Vec<u32>,
    side: u32,
}

impl Skyline {
    pub fn new(side: u32) -> Self {
        Self {
            heights: vec![0; side as usize],
            side,
        }
    }

    /// Places a `w` × `h` rect where its top is lowest, leftmost on a tie.
    pub fn place(&mut self, w: u32, h: u32) -> Option<[u32; 2]> {
        if w > self.side || h > self.side {
            return None;
        }
        let mut best: Option<(u32, u32)> = None;
        let mut x = 0u32;
        while x + w <= self.side {
            let top = *self.heights[x as usize..(x + w) as usize]
                .iter()
                .max()
                .unwrap_or(&0);
            if top + h <= self.side && best.is_none_or(|(_, b)| top < b) {
                best = Some((x, top));
            }
            // The next place the skyline changes height.
            let here = self.heights[x as usize];
            let mut next = x + 1;
            while next + w <= self.side && self.heights[next as usize] == here {
                next += 1;
            }
            x = next;
        }
        let (x, y) = best?;
        for v in &mut self.heights[x as usize..(x + w) as usize] {
            *v = y + h;
        }
        Some([x, y])
    }
}

/// Packs `sizes` (w, h in texels) in the given order into a square of `side`; `None` when one
/// does not fit.
pub fn pack(side: u32, sizes: &[[u32; 2]], order: &[usize]) -> Option<Vec<[u32; 2]>> {
    let mut skyline = Skyline::new(side);
    let mut at = vec![[0u32; 2]; sizes.len()];
    for &i in order {
        at[i] = skyline.place(sizes[i][0], sizes[i][1])?;
    }
    Some(at)
}

/// A flattened chart: its extent in metres and its triangles' corners in that frame.
struct Flat {
    size: V2,
    /// Per chart triangle, in the chart's order, its three corners from the box's corner.
    corners: Vec<[V2; 3]>,
}

fn layout(flats: Vec<[V2; 3]>) -> Flat {
    let points: Vec<V2> = flats.iter().flatten().copied().collect();
    let h = hull(&points);
    // The edge direction (c, s) whose box is smallest; (1, 0) keeps the plane's own axes.
    let mut best = ([1.0f32, 0.0f32], f32::MAX);
    for i in 0..h.len() {
        let (p, q) = (h[i], h[(i + 1) % h.len()]);
        let d = [q[0] - p[0], q[1] - p[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len <= 0.0 {
            continue;
        }
        let (c, s) = (d[0] / len, d[1] / len);
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for v in &h {
            let r = [c * v[0] + s * v[1], c * v[1] - s * v[0]];
            for k in 0..2 {
                lo[k] = lo[k].min(r[k]);
                hi[k] = hi[k].max(r[k]);
            }
        }
        let area = (hi[0] - lo[0]) * (hi[1] - lo[1]);
        if area < best.1 {
            best = ([c, s], area);
        }
    }
    let [c, s] = best.0;
    let mut corners: Vec<[V2; 3]> = flats
        .iter()
        .map(|t| t.map(|v| [c * v[0] + s * v[1], c * v[1] - s * v[0]]))
        .collect();
    let extent = |corners: &[[V2; 3]]| {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for v in corners.iter().flatten() {
            for k in 0..2 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        (lo, hi)
    };
    let (lo, hi) = extent(&corners);
    if hi[1] - lo[1] > hi[0] - lo[0] {
        // A quarter turn, so the chart is wider than tall.
        for t in &mut corners {
            *t = t.map(|v| [-v[1], v[0]]);
        }
    }
    let (lo, hi) = extent(&corners);
    for t in &mut corners {
        *t = t.map(|v| [v[0] - lo[0], v[1] - lo[1]]);
    }
    Flat {
        size: [(hi[0] - lo[0]).max(0.0), (hi[1] - lo[1]).max(0.0)],
        corners,
    }
}

/// The charts' rects in texels at `scale` texels a metre, padding included.
fn rect_sizes(flats: &[Flat], scale: f32, padding: u32) -> Vec<[u32; 2]> {
    flats
        .iter()
        .map(|f| {
            let w = ((f.size[0] * scale).ceil() as u32).max(1);
            let h = ((f.size[1] * scale).ceil() as u32).max(1);
            [w.saturating_add(2 * padding), h.saturating_add(2 * padding)]
        })
        .collect()
}

fn pack_at(flats: &[Flat], scale: f32, padding: u32, side: u32) -> Option<Vec<[u32; 2]>> {
    let sizes = rect_sizes(flats, scale, padding);
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|&a, &b| {
        sizes[b][1]
            .cmp(&sizes[a][1])
            .then(sizes[b][0].cmp(&sizes[a][0]))
            .then(a.cmp(&b))
    });
    pack(side, &sizes, &order)
}

/// Why `positions` and `indices` cannot be laid out, if they cannot.
fn check_mesh(positions: &[V3], indices: &[u32]) -> Result<(), ChartError> {
    let bad = |why: String| Err(ChartError::BadInput(why));
    if positions.len() > MAX_CHART_VERTICES as usize
        || indices.len() / 3 > MAX_CHART_VERTICES as usize
    {
        return bad(format!(
            "at most {MAX_CHART_VERTICES} vertices and triangles"
        ));
    }
    if indices.is_empty() || !indices.len().is_multiple_of(3) {
        return bad("a mesh needs whole triangles, at least one".into());
    }
    if let Some(i) = indices.iter().find(|i| **i as usize >= positions.len()) {
        return bad(format!("index {i} names a vertex that is not there"));
    }
    if !positions.iter().flatten().all(|v| v.is_finite()) {
        return bad("a position is not finite".into());
    }
    Ok(())
}

/// Lays out charts for the triangle list `indices` over `positions`, in the mesh's units.
pub fn layout_charts(
    positions: &[V3],
    indices: &[u32],
    settings: &ChartSettings,
) -> Result<ChartLayout, ChartError> {
    check_mesh(positions, indices)?;
    settings.check()?;
    let count = indices.len() / 3;
    let corners: Vec<[V3; 3]> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| t.map(|i| positions[i as usize]))
        .collect();
    let crosses: Vec<V3> = corners
        .iter()
        .map(|c| cross(sub(c[1], c[0]), sub(c[2], c[0])))
        .collect();
    let areas: Vec<f32> = crosses.iter().map(|c| 0.5 * dot(*c, *c).sqrt()).collect();
    let total_area: f64 = areas.iter().map(|a| f64::from(*a)).sum();
    let extent = positions
        .iter()
        .flatten()
        .fold(0.0f32, |m, v| m.max(v.abs()));
    let degenerate_below = (extent * 1e-6) * (extent * 1e-6);
    let degenerate: Vec<bool> = areas.iter().map(|a| *a <= degenerate_below).collect();
    let normals: Vec<V3> = crosses.iter().map(|c| normalize(*c)).collect();

    // Neighbours across edges shared by position.
    let mut weld: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    let welded: Vec<u32> = positions
        .iter()
        .map(|p| {
            let next = weld.len() as u32;
            *weld.entry(p.map(f32::to_bits)).or_insert(next)
        })
        .collect();
    let mut edges: Vec<(u32, u32, u32)> = Vec::with_capacity(count * 3);
    for (t, _) in degenerate.iter().enumerate().filter(|(_, d)| !**d) {
        let i = &indices[t * 3..t * 3 + 3];
        for k in 0..3 {
            let (a, b) = (welded[i[k] as usize], welded[i[(k + 1) % 3] as usize]);
            if a != b {
                edges.push((a.min(b), a.max(b), t as u32));
            }
        }
    }
    edges.sort_unstable();
    let mut neighbours: Vec<Vec<u32>> = vec![Vec::new(); count];
    let mut at = 0;
    while at < edges.len() {
        let mut end = at + 1;
        while end < edges.len() && (edges[end].0, edges[end].1) == (edges[at].0, edges[at].1) {
            end += 1;
        }
        for x in at..end {
            for y in at..end {
                if x != y {
                    neighbours[edges[x].2 as usize].push(edges[y].2);
                }
            }
        }
        at = end;
    }
    for list in &mut neighbours {
        list.sort_unstable();
        list.dedup();
    }

    // Grow the charts.
    let cell = (2.0 * (total_area / count.max(1) as f64).sqrt()).max(1e-6) as f32;
    let tol = (extent * 1e-6).max(1e-12);
    let mut chart_of = vec![u32::MAX; count];
    let mut flats = vec![[[0.0f32; 2]; 3]; count];
    let mut charts: Vec<Vec<u32>> = Vec::new();
    let mut degenerate_chart: Option<u32> = None;
    for seed in 0..count {
        if chart_of[seed] != u32::MAX {
            continue;
        }
        if degenerate[seed] {
            let id = *degenerate_chart.get_or_insert_with(|| {
                charts.push(Vec::new());
                charts.len() as u32 - 1
            });
            charts[id as usize].push(seed as u32);
            chart_of[seed] = id;
            continue;
        }
        let id = charts.len() as u32;
        let n = normals[seed];
        let (t, b) = basis(n);
        let mut chart = Chart {
            triangles: Vec::new(),
            t,
            b,
            cells: BTreeMap::new(),
            large: Vec::new(),
        };
        flats[seed] = flatten(&corners[seed], chart.t, chart.b);
        chart.insert(seed as u32, &flats[seed], cell);
        chart_of[seed] = id;
        let mut queue = VecDeque::from([seed as u32]);
        while let Some(at) = queue.pop_front() {
            for &next in &neighbours[at as usize] {
                let next_i = next as usize;
                if chart_of[next_i] != u32::MAX || dot(normals[next_i], n) < CHART_COS {
                    continue;
                }
                let flat = flatten(&corners[next_i], chart.t, chart.b);
                if chart.overlaps(&flat, &flats, cell, tol) {
                    continue;
                }
                flats[next_i] = flat;
                chart.insert(next, &flat, cell);
                chart_of[next_i] = id;
                queue.push_back(next);
            }
        }
        charts.push(chart.triangles);
    }

    let laid: Vec<Flat> = charts
        .iter()
        .map(|tris| layout(tris.iter().map(|t| flats[*t as usize]).collect()))
        .collect();

    // The layout's side and the largest scale at which every chart fits it.
    let padding = settings.padding;
    let by_area = (f64::from(settings.texels_per_m) * total_area.sqrt() * 1.25) as f32;
    let by_charts = (charts.len() as f32).sqrt() * (2 * padding + 2) as f32 * 1.5;
    let side = round4(by_area.max(by_charts)).clamp(MIN_RESOLUTION, settings.max_resolution);
    let box_area: f64 = laid
        .iter()
        .map(|f| f64::from(f.size[0]) * f64::from(f.size[1]))
        .sum();
    let first = if box_area > 0.0 {
        ((f64::from(side) * f64::from(side) * 0.5 / box_area).sqrt()) as f32
    } else {
        1.0
    };
    let fits = |s: f32| pack_at(&laid, s, padding, side).is_some();
    let (mut lo, mut hi);
    if fits(first) {
        lo = first;
        hi = first * 2.0;
        let mut grow = 0;
        while fits(hi) && grow < 24 {
            lo = hi;
            hi *= 2.0;
            grow += 1;
        }
    } else {
        hi = first;
        lo = first * 0.5;
        let mut shrink = 0;
        while !fits(lo) {
            hi = lo;
            lo *= 0.5;
            shrink += 1;
            if shrink > 40 {
                return Err(ChartError::DoNotFit(format!(
                    "{} charts do not fit a {side}-texel layout with {padding} texels of \
                     padding; raise the largest layout or the density",
                    charts.len()
                )));
            }
        }
    }
    for _ in 0..BISECT {
        let mid = (lo + hi) * 0.5;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let scale = lo;
    let places = pack_at(&laid, scale, padding, side).ok_or_else(|| {
        ChartError::DoNotFit("the packed layout did not fit a second time".into())
    })?;

    // New vertices: one per (chart, source vertex).
    let inv = 1.0 / side as f32;
    let mut stamp = vec![u32::MAX; positions.len()];
    let mut slot = vec![0u32; positions.len()];
    let mut remap = Vec::new();
    let mut uvs = Vec::new();
    let mut out = vec![0u32; indices.len()];
    for (c, tris) in charts.iter().enumerate() {
        let origin = [
            (places[c][0] + padding) as f32,
            (places[c][1] + padding) as f32,
        ];
        for (k, t) in tris.iter().enumerate() {
            let t = *t as usize;
            for corner in 0..3 {
                let v = indices[t * 3 + corner] as usize;
                if stamp[v] != c as u32 {
                    stamp[v] = c as u32;
                    slot[v] = remap.len() as u32;
                    remap.push(v as u32);
                    let p = laid[c].corners[k][corner];
                    uvs.push([
                        ((origin[0] + p[0] * scale) * inv).clamp(0.0, 1.0),
                        ((origin[1] + p[1] * scale) * inv).clamp(0.0, 1.0),
                    ]);
                }
                out[t * 3 + corner] = slot[v];
            }
        }
    }
    Ok(ChartLayout {
        resolution: side,
        charts: charts.len() as u32,
        remap,
        indices: out,
        uvs,
    })
}

/// `v` rounded up to a multiple of 4 (a block-compression block), as a texel count.
pub fn round4(v: f32) -> u32 {
    let v = if v.is_finite() {
        v.max(0.0).ceil()
    } else {
        0.0
    };
    let n = v.min(MAX_LAYOUT_SIZE as f32) as u32;
    n.div_ceil(4) * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skyline_packs_bottom_left() {
        let mut s = Skyline::new(8);
        assert_eq!(s.place(4, 2), Some([0, 0]));
        assert_eq!(s.place(4, 3), Some([4, 0]));
        assert_eq!(s.place(4, 2), Some([0, 2]));
        assert_eq!(s.place(9, 1), None);
        assert_eq!(s.place(8, 4), Some([0, 4]));
        assert_eq!(s.place(1, 1), None);
    }

    #[test]
    fn the_hull_is_counter_clockwise() {
        let h = hull(&[[0.0, 0.0], [1.0, 0.0], [0.5, 0.5], [1.0, 1.0], [0.0, 1.0]]);
        assert_eq!(h, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    }

    #[test]
    fn a_cube_is_six_charts_that_never_overlap() {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        for axis in 0..3 {
            for sign in [-1.0f32, 1.0] {
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let base = positions.len() as u32;
                for (du, dv) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let mut p = [0.0f32; 3];
                    p[axis] = sign;
                    p[u] = du * sign;
                    p[v] = dv;
                    positions.push(p);
                }
                indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
            }
        }
        let settings = ChartSettings {
            texels_per_m: 8.0,
            padding: 2,
            max_resolution: 1024,
        };
        let layout = layout_charts(&positions, &indices, &settings).unwrap();
        assert_eq!(layout.charts, 6);
        assert_eq!(layout.indices.len(), indices.len());
        let tri = |t: usize| -> [V2; 3] {
            std::array::from_fn(|k| layout.uvs[layout.indices[t * 3 + k] as usize])
        };
        let tol = 0.01 / layout.resolution as f32;
        for a in 0..12 {
            for b in a + 1..12 {
                assert!(!overlap(&tri(a), &tri(b), tol), "{a} {b}");
            }
        }
        assert_eq!(layout_charts(&positions, &indices, &settings), Ok(layout));
    }

    #[test]
    fn bad_meshes_and_settings_are_refused() {
        let settings = ChartSettings {
            texels_per_m: 8.0,
            padding: 2,
            max_resolution: 1024,
        };
        let p = [[0.0f32; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        assert!(layout_charts(&p, &[], &settings).is_err());
        assert!(layout_charts(&p, &[0, 1], &settings).is_err());
        assert!(layout_charts(&p, &[0, 1, 3], &settings).is_err());
        assert!(layout_charts(&[[f32::NAN; 3], p[1], p[2]], &[0, 1, 2], &settings).is_err());
        for bad in [
            ChartSettings {
                texels_per_m: 0.0,
                ..settings
            },
            ChartSettings {
                padding: 17,
                ..settings
            },
            ChartSettings {
                max_resolution: 18,
                ..settings
            },
        ] {
            assert!(layout_charts(&p, &[0, 1, 2], &bad).is_err());
        }
        assert!(layout_charts(&p, &[0, 1, 2], &settings).is_ok());
    }
}
