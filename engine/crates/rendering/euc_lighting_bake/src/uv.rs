//! Lightmap UVs (LGT-20): a mesh's triangles cut into charts, each flattened without overlap
//! and packed with padding into the unit square, deterministically and with no trigonometry.
//!
//! A chart grows breadth first from the first triangle not yet in one, across edges shared by
//! position, taking a neighbour whose face is within about 37° of the seed's and whose
//! flattened triangle does not overlap the chart's. It is flattened onto the plane at right
//! angles to its seed's normal, turned to its smallest bounding box over its convex hull's edge
//! directions and laid wider than tall. A skyline packer places the charts bottom-left in a
//! square of [`LightmapUvs::resolution`] texels with [`UvSettings::padding`] texels clear round
//! each, at the largest scale that fits, found by halving then bisection.

use std::collections::{BTreeMap, VecDeque};

use crate::scene::{Reader, Writer, V3};
use crate::trace::{basis, cross, dot, normalize, sub};
use crate::BakeError;

/// Most vertices, and most triangles, in one lightmapped mesh.
pub const MAX_MESH_VERTICES: u32 = 1 << 24;
/// The largest side of a lightmap UV layout or an atlas, in texels.
pub const MAX_LIGHTMAP_SIZE: u32 = 8192;
/// Most padding texels round a chart.
pub const MAX_PADDING: u32 = 16;

/// A neighbour joins a chart when its face normal is within this cosine of the seed's (about
/// 37°), so flattening stretches no triangle's area by more than 1.25.
const CHART_COS: f32 = 0.8;
/// The smallest layout a mesh gets, in texels.
const MIN_RESOLUTION: u32 = 16;
/// Bisection steps once the fitting scale is bracketed.
const BISECT: u32 = 10;

const MESH_MAGIC: [u8; 4] = *b"MLMM";
const UV_SETTINGS_MAGIC: [u8; 4] = *b"MLUS";
const UVS_MAGIC: [u8; 4] = *b"MLUV";
const VERSION: u16 = 1;

type V2 = [f32; 2];

/// A mesh to lightmap, in mesh-local metres.
#[derive(Clone, Debug, PartialEq)]
pub struct LightmapMesh {
    pub positions: Vec<V3>,
    /// Three per triangle, counter-clockwise seen from the lit front.
    pub indices: Vec<u32>,
    /// Lightmap UVs in [0, 1], one per position: the mesh's own second UV set (MAT-02) where
    /// the author made one, or [`LightmapUvs::apply`]'s. The bake needs them; laying them out
    /// does not.
    pub uvs: Option<Vec<V2>>,
    /// The side in texels the UVs were laid out for ([`LightmapUvs::resolution`]); 0 for UVs
    /// the author made. An instance's rect is never smaller than half of it, so padding laid
    /// out at this size stays at least a texel wide.
    pub uv_resolution: u32,
}

impl LightmapMesh {
    pub fn new(positions: Vec<V3>, indices: Vec<u32>) -> Self {
        Self {
            positions,
            indices,
            uvs: None,
            uv_resolution: 0,
        }
    }

    /// The same mesh with UVs its author made.
    pub fn with_uvs(mut self, uvs: Vec<V2>) -> Self {
        self.uvs = Some(uvs);
        self.uv_resolution = 0;
        self
    }

    /// A flat grid of `n` × `n` quads on the plane `y = 0`, from `(0, 0)` to `(size, size)` in
    /// x and z, facing up: the floor of tests and examples.
    pub fn grid(size: [f32; 2], n: u32) -> Self {
        let n = n.max(1);
        let mut positions = Vec::new();
        for j in 0..=n {
            for i in 0..=n {
                positions.push([
                    size[0] * i as f32 / n as f32,
                    0.0,
                    size[1] * j as f32 / n as f32,
                ]);
            }
        }
        let mut indices = Vec::new();
        for j in 0..n {
            for i in 0..n {
                let a = j * (n + 1) + i;
                let (b, c, d) = (a + 1, a + n + 2, a + n + 1);
                // Counter-clockwise seen from +y.
                indices.extend_from_slice(&[a, d, c, a, c, b]);
            }
        }
        Self::new(positions, indices)
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub(crate) fn corners(&self, t: usize) -> [V3; 3] {
        let i = &self.indices[t * 3..t * 3 + 3];
        [
            self.positions[i[0] as usize],
            self.positions[i[1] as usize],
            self.positions[i[2] as usize],
        ]
    }

    /// Why the mesh cannot be lightmapped, if it cannot.
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: String| Err(BakeError::BadMesh(why));
        if self.positions.len() > MAX_MESH_VERTICES as usize
            || self.indices.len() / 3 > MAX_MESH_VERTICES as usize
        {
            return bad(format!(
                "at most {MAX_MESH_VERTICES} vertices and triangles"
            ));
        }
        if self.indices.is_empty() || !self.indices.len().is_multiple_of(3) {
            return bad("a mesh needs whole triangles, at least one".into());
        }
        if let Some(i) = self
            .indices
            .iter()
            .find(|i| **i as usize >= self.positions.len())
        {
            return bad(format!("index {i} names a vertex that is not there"));
        }
        if !self.positions.iter().flatten().all(|v| v.is_finite()) {
            return bad("a position is not finite".into());
        }
        if let Some(uvs) = &self.uvs {
            if uvs.len() != self.positions.len() {
                return bad("a mesh's UVs need one per position".into());
            }
            if !uvs.iter().flatten().all(|v| (0.0..=1.0).contains(v)) {
                return bad("lightmap UVs must lie in [0, 1]".into());
            }
        }
        if self.uv_resolution > MAX_LIGHTMAP_SIZE {
            return bad(format!("the UV resolution is over {MAX_LIGHTMAP_SIZE}"));
        }
        Ok(())
    }

    /// The step input: `magic "MLMM", version u16`, the UV resolution u32, a UV flag byte,
    /// counted positions (3 × f32), the UVs (2 × f32 each) when flagged, counted indices.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(
            20 + self.positions.len() * 20 + self.indices.len() * 4,
        ));
        w.0.extend_from_slice(&MESH_MAGIC);
        w.0.extend_from_slice(&VERSION.to_le_bytes());
        w.u32(self.uv_resolution);
        w.0.push(u8::from(self.uvs.is_some()));
        w.u32(self.positions.len() as u32);
        for p in &self.positions {
            w.v3(*p);
        }
        if let Some(uvs) = &self.uvs {
            for uv in uvs {
                w.f32(uv[0]);
                w.f32(uv[1]);
            }
        }
        w.u32(self.indices.len() as u32);
        for i in &self.indices {
            w.u32(*i);
        }
        w.0
    }

    /// Reads [`Self::encode`] and checks the mesh; never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let mesh = Self::read(&mut Reader { bytes, at: 0 }, true).map_err(as_mesh)?;
        mesh.check()?;
        Ok(mesh)
    }

    pub(crate) fn read(r: &mut Reader<'_>, whole: bool) -> Result<Self, BakeError> {
        if r.take(4)? != MESH_MAGIC || u16::from_le_bytes(r.array()?) != VERSION {
            return Err(BakeError::BadMesh(
                "not a lightmap mesh of this version".into(),
            ));
        }
        let uv_resolution = r.u32()?;
        let has_uvs = match r.take(1)?[0] {
            0 => false,
            1 => true,
            _ => return Err(BakeError::BadMesh("bad UV flag".into())),
        };
        let count = r.count(MAX_MESH_VERTICES, if has_uvs { 20 } else { 12 })?;
        let mut positions = Vec::with_capacity(count);
        for _ in 0..count {
            positions.push(r.v3()?);
        }
        let uvs = if has_uvs {
            let mut uvs = Vec::with_capacity(count);
            for _ in 0..count {
                uvs.push([r.f32()?, r.f32()?]);
            }
            Some(uvs)
        } else {
            None
        };
        let count = r.count(MAX_MESH_VERTICES.saturating_mul(3), 4)?;
        let mut indices = Vec::with_capacity(count);
        for _ in 0..count {
            indices.push(r.u32()?);
        }
        if whole && r.at != r.bytes.len() {
            return Err(BakeError::BadMesh("trailing bytes".into()));
        }
        Ok(Self {
            positions,
            indices,
            uvs,
            uv_resolution,
        })
    }
}

fn as_mesh(e: BakeError) -> BakeError {
    match e {
        BakeError::BadScene(why) => BakeError::BadMesh(why),
        e => e,
    }
}

/// How lightmap UVs are laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UvSettings {
    /// The texel density the layout is sized for (texels per metre of the mesh): the bake's
    /// [`crate::LightmapSettings::texels_per_m`].
    pub texels_per_m: f32,
    /// Texels kept clear round every chart at the layout's resolution, so bilinear filtering
    /// and block compression never mix two charts.
    pub padding: u32,
    /// The largest layout, in texels.
    pub max_resolution: u32,
}

impl Default for UvSettings {
    fn default() -> Self {
        Self::new(4.0)
    }
}

impl UvSettings {
    pub fn new(texels_per_m: f32) -> Self {
        Self {
            texels_per_m,
            padding: 2,
            max_resolution: 1024,
        }
    }

    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: &str| Err(BakeError::BadSettings(why.to_string()));
        if !(self.texels_per_m.is_finite()
            && self.texels_per_m > 0.0
            && self.texels_per_m <= 1024.0)
        {
            return bad("the texel density must be above 0 and at most 1024 a metre");
        }
        if self.padding > MAX_PADDING {
            return bad("padding is at most 16 texels");
        }
        if !(MIN_RESOLUTION..=MAX_LIGHTMAP_SIZE).contains(&self.max_resolution)
            || !self.max_resolution.is_multiple_of(4)
        {
            return bad("the largest layout must be a multiple of 4 from 16 to 8192");
        }
        Ok(())
    }

    /// The step input: `magic "MLUS", version u16`, density f32, padding u32, largest u32.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(18));
        w.0.extend_from_slice(&UV_SETTINGS_MAGIC);
        w.0.extend_from_slice(&VERSION.to_le_bytes());
        w.f32(self.texels_per_m);
        w.u32(self.padding);
        w.u32(self.max_resolution);
        w.0
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let settings = (|| {
            let mut r = Reader { bytes, at: 0 };
            if r.take(4)? != UV_SETTINGS_MAGIC || u16::from_le_bytes(r.array()?) != VERSION {
                return Err(BakeError::BadScene(String::new()));
            }
            let s = Self {
                texels_per_m: r.f32()?,
                padding: r.u32()?,
                max_resolution: r.u32()?,
            };
            if r.at != bytes.len() {
                return Err(BakeError::BadScene(String::new()));
            }
            Ok(s)
        })()
        .map_err(|_| BakeError::BadSettings("not UV settings of this version".into()))?;
        settings.check()?;
        Ok(settings)
    }
}

/// A mesh's lightmap UV layout: its triangles in their order, over vertices split where a
/// position is in two charts.
#[derive(Clone, Debug, PartialEq)]
pub struct LightmapUvs {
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

impl LightmapUvs {
    /// `mesh` with these UVs: its vertices split as `remap` says.
    pub fn apply(&self, mesh: &LightmapMesh) -> LightmapMesh {
        LightmapMesh {
            positions: self
                .remap
                .iter()
                .map(|v| mesh.positions[*v as usize])
                .collect(),
            indices: self.indices.clone(),
            uvs: Some(self.uvs.clone()),
            uv_resolution: self.resolution,
        }
    }

    /// The step output: `magic "MLUV", version u16`, resolution u32, charts u32, counted
    /// vertices (source u32, u f32, v f32), counted indices.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(
            22 + self.uvs.len() * 12 + self.indices.len() * 4,
        ));
        w.0.extend_from_slice(&UVS_MAGIC);
        w.0.extend_from_slice(&VERSION.to_le_bytes());
        w.u32(self.resolution);
        w.u32(self.charts);
        w.u32(self.uvs.len() as u32);
        for (v, uv) in self.remap.iter().zip(&self.uvs) {
            w.u32(*v);
            w.f32(uv[0]);
            w.f32(uv[1]);
        }
        w.u32(self.indices.len() as u32);
        for i in &self.indices {
            w.u32(*i);
        }
        w.0
    }

    /// Reads [`Self::encode`]; never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let uvs = (|| {
            let mut r = Reader { bytes, at: 0 };
            if r.take(4)? != UVS_MAGIC || u16::from_le_bytes(r.array()?) != VERSION {
                return Err(BakeError::BadMesh(
                    "not lightmap UVs of this version".into(),
                ));
            }
            let resolution = r.u32()?;
            let charts = r.u32()?;
            let count = r.count(MAX_MESH_VERTICES.saturating_mul(3), 12)?;
            let (mut remap, mut uvs) = (Vec::with_capacity(count), Vec::with_capacity(count));
            for _ in 0..count {
                remap.push(r.u32()?);
                uvs.push([r.f32()?, r.f32()?]);
            }
            let count = r.count(MAX_MESH_VERTICES.saturating_mul(3), 4)?;
            let mut indices = Vec::with_capacity(count);
            for _ in 0..count {
                indices.push(r.u32()?);
            }
            if r.at != bytes.len() {
                return Err(BakeError::BadMesh("trailing bytes".into()));
            }
            Ok(Self {
                resolution,
                charts,
                remap,
                indices,
                uvs,
            })
        })()
        .map_err(as_mesh)?;
        if !uvs.indices.len().is_multiple_of(3)
            || uvs.indices.iter().any(|i| *i as usize >= uvs.uvs.len())
            || !uvs.uvs.iter().flatten().all(|v| (0.0..=1.0).contains(v))
            || uvs.resolution > MAX_LIGHTMAP_SIZE
        {
            return Err(BakeError::BadMesh(
                "lightmap UVs that do not hold together".into(),
            ));
        }
        Ok(uvs)
    }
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
pub(crate) fn overlap(a: &[V2; 3], b: &[V2; 3], tol: f32) -> bool {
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
pub(crate) struct Skyline {
    heights: Vec<u32>,
    side: u32,
}

impl Skyline {
    pub(crate) fn new(side: u32) -> Self {
        Self {
            heights: vec![0; side as usize],
            side,
        }
    }

    /// Places a `w` × `h` rect where its top is lowest, leftmost on a tie.
    pub(crate) fn place(&mut self, w: u32, h: u32) -> Option<[u32; 2]> {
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
pub(crate) fn pack(side: u32, sizes: &[[u32; 2]], order: &[usize]) -> Option<Vec<[u32; 2]>> {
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

/// Lays out lightmap UVs for `mesh` (its own UVs, if any, are ignored).
pub fn generate_lightmap_uvs(
    mesh: &LightmapMesh,
    settings: &UvSettings,
) -> Result<LightmapUvs, BakeError> {
    mesh.check()?;
    settings.check()?;
    let count = mesh.triangle_count();
    let corners: Vec<[V3; 3]> = (0..count).map(|t| mesh.corners(t)).collect();
    let crosses: Vec<V3> = corners
        .iter()
        .map(|c| cross(sub(c[1], c[0]), sub(c[2], c[0])))
        .collect();
    let areas: Vec<f32> = crosses.iter().map(|c| 0.5 * dot(*c, *c).sqrt()).collect();
    let total_area: f64 = areas.iter().map(|a| f64::from(*a)).sum();
    let extent = mesh
        .positions
        .iter()
        .flatten()
        .fold(0.0f32, |m, v| m.max(v.abs()));
    let degenerate_below = (extent * 1e-6) * (extent * 1e-6);
    let degenerate: Vec<bool> = areas.iter().map(|a| *a <= degenerate_below).collect();
    let normals: Vec<V3> = crosses.iter().map(|c| normalize(*c)).collect();

    // Neighbours across edges shared by position.
    let mut weld: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    let welded: Vec<u32> = mesh
        .positions
        .iter()
        .map(|p| {
            let next = weld.len() as u32;
            *weld.entry(p.map(f32::to_bits)).or_insert(next)
        })
        .collect();
    let mut edges: Vec<(u32, u32, u32)> = Vec::with_capacity(count * 3);
    for (t, _) in degenerate.iter().enumerate().filter(|(_, d)| !**d) {
        let i = &mesh.indices[t * 3..t * 3 + 3];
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
                return Err(BakeError::BadMesh(format!(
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
    let places = pack_at(&laid, scale, padding, side)
        .ok_or_else(|| BakeError::BadMesh("the packed layout did not fit a second time".into()))?;

    // New vertices: one per (chart, source vertex).
    let inv = 1.0 / side as f32;
    let mut stamp = vec![u32::MAX; mesh.positions.len()];
    let mut slot = vec![0u32; mesh.positions.len()];
    let mut remap = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = vec![0u32; mesh.indices.len()];
    for (c, tris) in charts.iter().enumerate() {
        let origin = [
            (places[c][0] + padding) as f32,
            (places[c][1] + padding) as f32,
        ];
        for (k, t) in tris.iter().enumerate() {
            let t = *t as usize;
            for corner in 0..3 {
                let v = mesh.indices[t * 3 + corner] as usize;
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
                indices[t * 3 + corner] = slot[v];
            }
        }
    }
    Ok(LightmapUvs {
        resolution: side,
        charts: charts.len() as u32,
        remap,
        indices,
        uvs,
    })
}

/// `v` rounded up to a multiple of 4 (a block-compression block), as a texel count.
pub(crate) fn round4(v: f32) -> u32 {
    let v = if v.is_finite() {
        v.max(0.0).ceil()
    } else {
        0.0
    };
    let n = v.min(MAX_LIGHTMAP_SIZE as f32) as u32;
    n.div_ceil(4) * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> LightmapMesh {
        let mut scene = crate::BakeScene::default();
        let m = scene.material(crate::BakeMaterial::diffuse([0.5; 3]));
        scene.cuboid([-1.0, -0.5, -0.25], [1.0, 0.5, 0.25], m);
        soup_to_mesh(&scene.triangles)
    }

    fn soup_to_mesh(tris: &[[V3; 3]]) -> LightmapMesh {
        let positions: Vec<V3> = tris.iter().flatten().copied().collect();
        LightmapMesh::new(positions, (0..tris.len() as u32 * 3).collect())
    }

    /// A tube round y of `segments` sides and `rings` rings, sharing its vertices.
    fn cylinder(segments: u32, rings: u32) -> LightmapMesh {
        // Unit circle points by repeated rotation through a fixed step's rational form, so no
        // trigonometry is needed: (1 - t², 2t) / (1 + t²).
        let mut positions = Vec::new();
        for r in 0..=rings {
            for s in 0..segments {
                let t = (s as f32 / segments as f32) * 4.0 - 2.0;
                let (x, z) = ((1.0 - t * t) / (1.0 + t * t), 2.0 * t / (1.0 + t * t));
                positions.push([x, r as f32 * 0.5, z]);
            }
        }
        let mut indices = Vec::new();
        for r in 0..rings {
            for s in 0..segments {
                let a = r * segments + s;
                let b = r * segments + (s + 1) % segments;
                let (c, d) = (b + segments, a + segments);
                indices.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
        LightmapMesh::new(positions, indices)
    }

    fn sphere(n: u32) -> LightmapMesh {
        // A cube's faces subdivided and pushed out to the sphere.
        let mut tris = Vec::new();
        for axis in 0..3 {
            for sign in [-1.0f32, 1.0] {
                for j in 0..n {
                    for i in 0..n {
                        let p = |i: u32, j: u32| {
                            let (u, v) = (
                                i as f32 / n as f32 * 2.0 - 1.0,
                                j as f32 / n as f32 * 2.0 - 1.0,
                            );
                            let mut q = [0.0f32; 3];
                            q[axis] = sign;
                            q[(axis + 1) % 3] = u * sign;
                            q[(axis + 2) % 3] = v;
                            normalize(q)
                        };
                        let (a, b, c, d) = (p(i, j), p(i + 1, j), p(i + 1, j + 1), p(i, j + 1));
                        tris.push([a, b, c]);
                        tris.push([a, c, d]);
                    }
                }
            }
        }
        let mut mesh = soup_to_mesh(&tris);
        // Share vertices by position, so charts can grow across faces.
        let mut seen: BTreeMap<[u32; 3], u32> = BTreeMap::new();
        let mut positions = Vec::new();
        mesh.indices = mesh
            .positions
            .iter()
            .map(|p| {
                *seen.entry(p.map(f32::to_bits)).or_insert_with(|| {
                    positions.push(*p);
                    positions.len() as u32 - 1
                })
            })
            .collect();
        mesh.positions = positions;
        mesh
    }

    fn soup(n: u32) -> LightmapMesh {
        let mut rng = crate::trace::Rng::new(9, 9, 9);
        let tris: Vec<[V3; 3]> = (0..n)
            .map(|_| {
                let c = [rng.next() * 6.0, rng.next() * 6.0, rng.next() * 6.0];
                let a = crate::trace::add(c, crate::trace::scale(rng.sphere(), 0.5));
                let b = crate::trace::add(c, crate::trace::scale(rng.sphere(), 0.5));
                [c, a, b]
            })
            .collect();
        soup_to_mesh(&tris)
    }

    fn uv_tri(uvs: &LightmapUvs, t: usize) -> [V2; 3] {
        let i = &uvs.indices[t * 3..t * 3 + 3];
        [
            uvs.uvs[i[0] as usize],
            uvs.uvs[i[1] as usize],
            uvs.uvs[i[2] as usize],
        ]
    }

    /// Every pair of triangles laid out apart, charts' boxes padded apart, density even.
    fn assert_sound(name: &str, mesh: &LightmapMesh, settings: &UvSettings) -> LightmapUvs {
        let uvs = generate_lightmap_uvs(mesh, settings).expect(name);
        let applied = uvs.apply(mesh);
        applied.check().expect("the applied mesh is sound");
        assert_eq!(uvs.indices.len(), mesh.indices.len());
        let tris = mesh.triangle_count();
        let side = uvs.resolution as f32;
        // Overlap in texels: anything more than a hundredth of a texel.
        let tol = 0.01 / side;
        for a in 0..tris {
            for b in a + 1..tris {
                let (ta, tb) = (uv_tri(&uvs, a), uv_tri(&uvs, b));
                assert!(
                    !overlap(&ta, &tb, tol),
                    "{name}: triangles {a} and {b} overlap: {ta:?} {tb:?}"
                );
            }
        }
        // Chart boxes stay padding apart.
        let mut chart_boxes: BTreeMap<u32, ([f32; 2], [f32; 2])> = BTreeMap::new();
        // Recover charts: vertices joined by triangles or at the same UV share a chart (charts
        // are padded apart, so no two share a UV).
        let mut parent: Vec<u32> = (0..uvs.uvs.len() as u32).collect();
        fn find(p: &mut [u32], x: u32) -> u32 {
            let mut x = x;
            while p[x as usize] != x {
                p[x as usize] = p[p[x as usize] as usize];
                x = p[x as usize];
            }
            x
        }
        for t in 0..tris {
            let i = &uvs.indices[t * 3..t * 3 + 3];
            for k in 1..3 {
                let (a, b) = (find(&mut parent, i[0]), find(&mut parent, i[k]));
                parent[a as usize] = b;
            }
        }
        let mut same: BTreeMap<[u32; 2], u32> = BTreeMap::new();
        for (v, uv) in uvs.uvs.iter().enumerate() {
            let first = *same.entry(uv.map(f32::to_bits)).or_insert(v as u32);
            let (a, b) = (find(&mut parent, first), find(&mut parent, v as u32));
            parent[a as usize] = b;
        }
        for v in 0..uvs.uvs.len() {
            let chart = find(&mut parent, v as u32);
            let e = chart_boxes
                .entry(chart)
                .or_insert(([f32::MAX; 2], [f32::MIN; 2]));
            for k in 0..2 {
                e.0[k] = e.0[k].min(uvs.uvs[v][k]);
                e.1[k] = e.1[k].max(uvs.uvs[v][k]);
            }
        }
        let boxes: Vec<_> = chart_boxes.values().copied().collect();
        let gap = settings.padding as f32 * 2.0 / side;
        for a in 0..boxes.len() {
            for b in a + 1..boxes.len() {
                let (pa, pb) = (boxes[a], boxes[b]);
                let apart_x =
                    pa.1[0] + gap <= pb.0[0] + 1.0 / side || pb.1[0] + gap <= pa.0[0] + 1.0 / side;
                let apart_y =
                    pa.1[1] + gap <= pb.0[1] + 1.0 / side || pb.1[1] + gap <= pa.0[1] + 1.0 / side;
                assert!(
                    apart_x || apart_y,
                    "{name}: chart boxes {pa:?} {pb:?} touch"
                );
            }
        }
        // Density: UV area over world area within the projection's stretch.
        let mut ratios = Vec::new();
        for t in 0..tris {
            let c = mesh.corners(t);
            let world = 0.5
                * dot(
                    cross(sub(c[1], c[0]), sub(c[2], c[0])),
                    cross(sub(c[1], c[0]), sub(c[2], c[0])),
                )
                .sqrt();
            if world < 1e-4 {
                continue;
            }
            let u = uv_tri(&uvs, t);
            let uv_area = 0.5
                * ((u[1][0] - u[0][0]) * (u[2][1] - u[0][1])
                    - (u[2][0] - u[0][0]) * (u[1][1] - u[0][1]))
                    .abs();
            ratios.push(uv_area / world);
        }
        let (lo, hi) = ratios
            .iter()
            .fold((f32::MAX, 0.0f32), |(lo, hi), r| (lo.min(*r), hi.max(*r)));
        assert!(
            hi / lo < 1.0 / CHART_COS + 0.01,
            "{name}: density from {lo} to {hi}"
        );
        assert_eq!(
            generate_lightmap_uvs(mesh, settings).unwrap(),
            uvs,
            "{name}: deterministic"
        );
        assert_eq!(LightmapUvs::decode(&uvs.encode()).unwrap(), uvs);
        uvs
    }

    #[test]
    fn charts_never_overlap_and_keep_their_padding() {
        let settings = UvSettings::new(8.0);
        let cube = assert_sound("cube", &cube(), &settings);
        assert_eq!(cube.charts, 6, "a box's faces are its charts");
        let tube = assert_sound("cylinder", &cylinder(24, 3), &settings);
        assert!(tube.charts >= 4 && tube.charts <= 12, "{}", tube.charts);
        assert_sound("sphere", &sphere(4), &settings);
        assert_sound("soup", &soup(60), &settings);
    }

    #[test]
    fn a_flat_grid_is_one_chart() {
        let uvs = assert_sound(
            "grid",
            &LightmapMesh::grid([4.0, 2.0], 8),
            &UvSettings::new(4.0),
        );
        assert_eq!(uvs.charts, 1);
        assert_eq!(uvs.uvs.len(), 81, "no vertex is split");
    }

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
}
