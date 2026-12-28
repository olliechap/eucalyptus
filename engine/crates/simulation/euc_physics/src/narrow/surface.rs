//! Triangle meshes and height fields: one-sided surfaces, their triangles found by place, and what lies
//! round each edge and corner.

use euc_math::Vec3;

use super::tree::{Bounds, Tree};
use super::vec::{v, V};

/// Why a surface was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceError {
    /// No triangles, or fewer than two samples on a side of a height field.
    Count,
    /// More vertices or triangles than a `u32` names, or an array of another length than the rest say.
    Length,
    /// A coordinate, height or size is not finite, or a height field's size is not positive.
    NotFinite,
    /// A triangle names a missing vertex.
    Index,
}

/// A triangle mesh, solid behind its triangles, which are counter-clockwise seen from in front.
#[derive(Clone, Debug)]
pub(crate) struct Mesh {
    vertices: Vec<Vec3>,
    /// As given, but for vertices in one place, which are all called by the first of them: a texture's
    /// seam is not the end of a surface.
    triangles: Vec<[u32; 3]>,
    /// The triangles round each vertex: the run of `fans` from `fan_starts[i]` to the next.
    fan_starts: Vec<u32>,
    fans: Vec<u32>,
    /// Whether each triangle has its own back among the others; empty when none was given one.
    backed: Vec<bool>,
    tree: Tree,
    bounds: Bounds,
}

impl Mesh {
    /// About how many bytes it holds.
    pub fn memory_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.vertices)
            + size_of_val(&*self.triangles)
            + size_of_val(&*self.fan_starts)
            + size_of_val(&*self.fans)
            + size_of_val(&*self.backed)
            + self.tree.memory_bytes()
    }

    /// A triangle's index is its place in `triangles`. One with no area is kept and never touched.
    pub fn new(vertices: &[Vec3], triangles: &[[u32; 3]]) -> Result<Mesh, SurfaceError> {
        if triangles.is_empty() {
            return Err(SurfaceError::Count);
        }
        if u32::try_from(vertices.len()).is_err() || u32::try_from(triangles.len() * 3).is_err() {
            return Err(SurfaceError::Length);
        }
        if vertices.iter().any(|p| !V::of(*p).is_finite()) {
            return Err(SurfaceError::NotFinite);
        }
        if triangles
            .iter()
            .flatten()
            .any(|i| *i as usize >= vertices.len())
        {
            return Err(SurfaceError::Index);
        }
        // Adding zero makes -0.0 and 0.0 one place.
        let place = |i: u32| {
            let p = vertices[i as usize];
            [p.x, p.y, p.z].map(|c| (c + 0.0).to_bits())
        };
        let mut order: Vec<u32> = (0..vertices.len() as u32).collect();
        order.sort_unstable_by_key(|i| (place(*i), *i));
        let mut called = vec![0; vertices.len()];
        for twins in order.chunk_by(|a, b| place(*a) == place(*b)) {
            for i in twins {
                called[*i as usize] = twins[0];
            }
        }
        let triangles: Vec<[u32; 3]> = triangles
            .iter()
            .map(|t| t.map(|i| called[i as usize]))
            .collect();

        let mut fan_starts = vec![0u32; vertices.len() + 1];
        for i in triangles.iter().flatten() {
            fan_starts[*i as usize + 1] += 1;
        }
        for i in 1..fan_starts.len() {
            fan_starts[i] += fan_starts[i - 1];
        }
        let mut next = fan_starts.clone();
        let mut fans = vec![0; triangles.len() * 3];
        for (t, corners) in triangles.iter().enumerate() {
            for i in corners {
                fans[next[*i as usize] as usize] = t as u32;
                next[*i as usize] += 1;
            }
        }
        let boxes: Vec<Bounds> = triangles
            .iter()
            .map(|t| Bounds::of(t.map(|i| V::of(vertices[i as usize]))))
            .collect();
        Ok(Mesh {
            tree: Tree::new(&boxes),
            bounds: Bounds::of(boxes.iter().flat_map(|b| [b.low, b.high])),
            vertices: vertices.to_vec(),
            triangles,
            fan_starts,
            fans,
            backed: Vec::new(),
        })
    }

    /// From content, which may be a solid or a sheet: triangles of a closed surface wound outwards are kept
    /// as they are, and any others get a copy wound the other way, after all the given ones, unless it is
    /// there already. So an open sheet, or a solid wound inside out, holds from both sides.
    pub fn from_content(vertices: &[Vec3], triangles: &[[u32; 3]]) -> Result<Mesh, SurfaceError> {
        let mesh = Mesh::new(vertices, triangles)?;
        let solid = mesh.is_solid();
        if solid.iter().all(|s| *s) {
            return Ok(mesh);
        }
        let mut there: Vec<[u32; 3]> = mesh.triangles.iter().map(|t| from_least(*t)).collect();
        there.sort_unstable();
        let sheets = mesh
            .triangles
            .iter()
            .zip(&solid)
            .filter(|(_, solid)| !**solid);
        let backs = sheets
            .map(|(t, _)| back_of(*t))
            .filter(|t| there.binary_search(&from_least(*t)).is_err());
        let both: Vec<[u32; 3]> = triangles.iter().copied().chain(backs).collect();
        let mut mesh = Mesh::new(vertices, &both)?;
        mesh.backed = solid.iter().map(|solid| !solid).collect();
        mesh.backed.resize(both.len(), true);
        Ok(mesh)
    }

    /// Whether each triangle is of a closed surface wound outwards: in its piece of the mesh, joined at
    /// corners, every edge has one triangle each way, and the volume inside is more than none.
    fn is_solid(&self) -> Vec<bool> {
        // The pieces, each called by one of its corners.
        let mut piece: Vec<u32> = (0..self.vertices.len() as u32).collect();
        fn root(piece: &mut [u32], mut i: u32) -> u32 {
            while piece[i as usize] != i {
                piece[i as usize] = piece[piece[i as usize] as usize];
                i = piece[i as usize];
            }
            i
        }
        // A triangle with a corner twice over has no area, and its other two edges cancel out.
        let has_area = |t: &&[u32; 3]| t[0] != t[1] && t[1] != t[2] && t[0] != t[2];
        for [a, b, c] in &self.triangles {
            let a = root(&mut piece, *a);
            for i in [b, c] {
                let i = root(&mut piece, *i);
                piece[i as usize] = a;
            }
        }
        let mut edges: Vec<[u32; 2]> = Vec::with_capacity(self.triangles.len() * 3);
        for t in self.triangles.iter().filter(has_area) {
            edges.extend((0..3).map(|k| [t[k], t[(k + 1) % 3]]));
        }
        edges.sort_unstable();
        let mut closed = vec![true; self.vertices.len()];
        for same in edges.chunk_by(|e, f| e == f) {
            let [a, b] = same[0];
            if same.len() > 1 || edges.binary_search(&[b, a]).is_err() {
                closed[root(&mut piece, a) as usize] = false;
            }
        }
        // Six times the volume, about a corner of the piece so a far one loses nothing.
        let mut volume = vec![0.0; self.vertices.len()];
        for t in &self.triangles {
            let r = root(&mut piece, t[0]);
            let [a, b, c] = t.map(|i| self.at(i) - self.at(r));
            volume[r as usize] += a.dot(b.cross(c));
        }
        let of = |t: &[u32; 3]| root(&mut piece, t[0]) as usize;
        self.triangles
            .iter()
            .map(of)
            .map(|r| closed[r] && volume[r] > 0.0)
            .collect()
    }

    fn at(&self, i: u32) -> V {
        V::of(self.vertices[i as usize])
    }

    fn fan(&self, vertex: u32) -> impl Iterator<Item = [u32; 3]> + '_ {
        let i = vertex as usize;
        self.fans[self.fan_starts[i] as usize..self.fan_starts[i + 1] as usize]
            .iter()
            .map(|t| self.triangles[*t as usize])
    }
}

/// A triangle wound the other way.
fn back_of([a, b, c]: [u32; 3]) -> [u32; 3] {
    [a, c, b]
}

/// The same triangle called from its least corner on.
fn from_least(t: [u32; 3]) -> [u32; 3] {
    let k = (0..3).min_by_key(|k| t[*k]).unwrap_or(0);
    [t[k], t[(k + 1) % 3], t[(k + 2) % 3]]
}

/// A grid of heights, solid below: rows along Z and columns along X, centred on its own origin, each
/// cell split from its (row + 1, column) corner to its (row, column + 1) one, as the cooker does.
/// Cell `i` has triangles `2 i` and `2 i + 1`.
#[derive(Clone, Debug)]
pub(crate) struct Field {
    rows: u32,
    cols: u32,
    /// Row by row, before the scale.
    heights: Vec<f32>,
    /// A bit a cell, 32 to a word, as a cooked field's.
    holes: Option<Vec<u32>>,
    size: V,
    /// The least and greatest height in each block of [`BLOCK`] by [`BLOCK`] cells, row by row.
    blocks: Vec<[f32; 2]>,
    bounds: Bounds,
}

const BLOCK: u32 = 16;

impl Field {
    /// About how many bytes it holds.
    pub fn memory_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.heights)
            + self.holes.as_deref().map_or(0, size_of_val)
            + size_of_val(&*self.blocks)
    }

    pub fn new(
        rows: u32,
        cols: u32,
        heights: Vec<f32>,
        size: Vec3,
        holes: Option<Vec<u32>>,
    ) -> Result<Field, SurfaceError> {
        if rows < 2 || cols < 2 {
            return Err(SurfaceError::Count);
        }
        let cells = u64::from(rows - 1) * u64::from(cols - 1);
        if u64::from(rows) * u64::from(cols) != heights.len() as u64
            || u32::try_from(cells * 2).is_err()
            || holes
                .as_ref()
                .is_some_and(|h| h.len() as u64 != cells.div_ceil(32))
        {
            return Err(SurfaceError::Length);
        }
        let size = V::of(size);
        if !(size.is_finite() && size.x > 0.0 && size.y > 0.0 && size.z > 0.0)
            || heights.iter().any(|h| !h.is_finite())
        {
            return Err(SurfaceError::NotFinite);
        }
        let mut blocks = Vec::new();
        for row in (0..rows - 1).step_by(BLOCK as usize) {
            for col in (0..cols - 1).step_by(BLOCK as usize) {
                let mut span = [f32::INFINITY, f32::NEG_INFINITY];
                for r in row..=(row + BLOCK).min(rows - 1) {
                    for c in col..=(col + BLOCK).min(cols - 1) {
                        let h = heights[(r * cols + c) as usize];
                        span = [span[0].min(h), span[1].max(h)];
                    }
                }
                blocks.push(span);
            }
        }
        let low = blocks.iter().fold(f32::INFINITY, |l, b| l.min(b[0]));
        let high = blocks.iter().fold(f32::NEG_INFINITY, |l, b| l.max(b[1]));
        let half = size * 0.5;
        Ok(Field {
            rows,
            cols,
            heights,
            holes,
            size,
            blocks,
            bounds: Bounds {
                low: v(-half.x, f64::from(low) * size.y, -half.z),
                high: v(half.x, f64::from(high) * size.y, half.z),
            },
        })
    }

    fn at(&self, row: u32, col: u32) -> V {
        let along = |i: u32, count: u32| f64::from(i) / f64::from(count - 1) - 0.5;
        v(
            along(col, self.cols) * self.size.x,
            f64::from(self.heights[(row * self.cols + col) as usize]) * self.size.y,
            along(row, self.rows) * self.size.z,
        )
    }

    fn is_hole(&self, row: u32, col: u32) -> bool {
        let cell = row * (self.cols - 1) + col;
        self.holes
            .as_ref()
            .is_some_and(|h| h[cell as usize / 32] >> (cell % 32) & 1 == 1)
    }

    fn walk(&self, bounds: &Bounds, each: &mut impl FnMut(u32)) {
        if !self.bounds.meets(bounds) {
            return;
        }
        // The cells the bounds reach along one axis, one more to be safe from rounding. The casts
        // saturate, so bounds far outside are the first or last cell.
        let reach = |low: f64, high: f64, size: f64, samples: u32| {
            let cell = |p: f64| (p / size + 0.5) * f64::from(samples - 1);
            let last = samples - 2;
            (
                ((cell(low) - 1e-3).max(0.0) as u32).min(last),
                ((cell(high) + 1e-3).max(0.0) as u32).min(last),
            )
        };
        let (row0, row1) = reach(bounds.low.z, bounds.high.z, self.size.z, self.rows);
        let (col0, col1) = reach(bounds.low.x, bounds.high.x, self.size.x, self.cols);
        let outside = |low: f32, high: f32| {
            f64::from(low) * self.size.y > bounds.high.y
                || f64::from(high) * self.size.y < bounds.low.y
        };
        let across = (self.cols - 1).div_ceil(BLOCK);
        for block_row in row0 / BLOCK..=row1 / BLOCK {
            for block_col in col0 / BLOCK..=col1 / BLOCK {
                let [low, high] = self.blocks[(block_row * across + block_col) as usize];
                if outside(low, high) {
                    continue;
                }
                let (first_row, first_col) = (block_row * BLOCK, block_col * BLOCK);
                for row in first_row.max(row0)..=(first_row + BLOCK - 1).min(row1) {
                    for col in first_col.max(col0)..=(first_col + BLOCK - 1).min(col1) {
                        let i = (row * self.cols + col) as usize;
                        let below = i + self.cols as usize;
                        let h = [i, i + 1, below, below + 1].map(|i| self.heights[i]);
                        let low = h.into_iter().fold(f32::INFINITY, f32::min);
                        let high = h.into_iter().fold(f32::NEG_INFINITY, f32::max);
                        if !outside(low, high) && !self.is_hole(row, col) {
                            let cell = row * (self.cols - 1) + col;
                            each(2 * cell);
                            each(2 * cell + 1);
                        }
                    }
                }
            }
        }
    }

    /// The corners of triangle `t` as (row, column).
    fn corners(&self, t: u32) -> [[u32; 2]; 3] {
        let (row, col) = (t / 2 / (self.cols - 1), t / 2 % (self.cols - 1));
        if t.is_multiple_of(2) {
            [[row, col], [row + 1, col], [row, col + 1]]
        } else {
            [[row + 1, col], [row + 1, col + 1], [row, col + 1]]
        }
    }
}

/// What lies next to a triangle.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Beside {
    /// The surface goes on to this corner.
    Goes(V),
    /// The height field ends, and is taken to go on level to here: another tile may lie beside it.
    Ends(V),
}

/// A mesh or a height field.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Surface<'a> {
    Mesh(&'a Mesh),
    Field(&'a Field),
}

impl Surface<'_> {
    pub fn bounds(&self) -> Bounds {
        match self {
            Surface::Mesh(m) => m.bounds,
            Surface::Field(f) => f.bounds,
        }
    }

    pub fn walk(&self, bounds: &Bounds, each: &mut impl FnMut(u32)) {
        match self {
            Surface::Mesh(m) => m.tree.walk(bounds, each),
            Surface::Field(f) => f.walk(bounds, each),
        }
    }

    pub fn triangle(&self, t: u32) -> [V; 3] {
        match self {
            Surface::Mesh(m) => m.triangles[t as usize].map(|i| m.at(i)),
            Surface::Field(f) => f.corners(t).map(|[r, c]| f.at(r, c)),
        }
    }

    /// Whether triangle `t` is of a sheet that has each triangle both ways round, so that a shape with its
    /// middle behind this one is the other's to push.
    pub fn is_backed(&self, t: u32) -> bool {
        match self {
            Surface::Mesh(m) => m.backed.get(t as usize).copied().unwrap_or(false),
            Surface::Field(_) => false,
        }
    }

    /// The far corner of every other triangle on the edge from corner `k` of `t` to the next, but for its
    /// own back. None where the surface ends.
    pub fn across(&self, t: u32, k: usize, each: &mut impl FnMut(Beside)) {
        match self {
            Surface::Mesh(m) => {
                let own = m.triangles[t as usize];
                let (a, b) = (own[k], own[(k + 1) % 3]);
                let mut itself = false;
                for other in m.fan(a) {
                    let Some(j) = (0..3).find(|j| {
                        let (p, q) = (other[*j], other[(*j + 1) % 3]);
                        (p, q) == (a, b) || (q, p) == (a, b)
                    }) else {
                        continue;
                    };
                    if other == own && !itself {
                        itself = true;
                    } else if from_least(other) != from_least(back_of(own)) {
                        each(Beside::Goes(m.at(other[(j + 2) % 3])));
                    }
                }
            }
            Surface::Field(f) => {
                let (row, col) = (t / 2 / (f.cols - 1), t / 2 % (f.cols - 1));
                // The cell on the other side, and its far corner.
                let (cell, far) = match (t % 2, k) {
                    (0, 0) => ([Some(row), col.checked_sub(1)], [row + 1, col.max(1) - 1]),
                    (0, 1) => ([Some(row), Some(col)], [row + 1, col + 1]),
                    (0, _) => ([row.checked_sub(1), Some(col)], [row.max(1) - 1, col + 1]),
                    (_, 0) => ([Some(row + 1), Some(col)], [row + 2, col]),
                    (_, 1) => ([Some(row), Some(col + 1)], [row, col + 2]),
                    _ => ([Some(row), Some(col)], [row, col]),
                };
                match cell {
                    [Some(r), Some(c)] if r < f.rows - 1 && c < f.cols - 1 => {
                        if !f.is_hole(r, c) {
                            each(Beside::Goes(f.at(far[0], far[1])));
                        }
                    }
                    _ => {
                        let p = self.triangle(t);
                        each(Beside::Ends(p[k] + p[(k + 1) % 3] - p[(k + 2) % 3]));
                    }
                }
            }
        }
    }

    /// Every corner that shares a triangle with corner `k` of `t`.
    pub fn round(&self, t: u32, k: usize, each: &mut impl FnMut(Beside)) {
        match self {
            Surface::Mesh(m) => {
                let own = m.triangles[t as usize][k];
                for i in m.fan(own).flatten().filter(|i| *i != own) {
                    each(Beside::Goes(m.at(i)));
                }
            }
            Surface::Field(f) => {
                let [row, col] = f.corners(t)[k];
                let here = f.at(row, col);
                // The four cells round it, and the corners each one's triangles join it to.
                let cells: [([u32; 2], &[[u32; 2]]); 4] = [
                    ([1, 1], &[[2, 1], [1, 2]]),
                    ([1, 0], &[[1, 0], [2, 0], [2, 1]]),
                    ([0, 1], &[[0, 1], [0, 2], [1, 2]]),
                    ([0, 0], &[[1, 0], [0, 1]]),
                ];
                for ([r, c], corners) in cells {
                    // One more than the row and column, so none is below zero.
                    let (r, c) = (row + r, col + c);
                    if !(1..f.rows).contains(&r) || !(1..f.cols).contains(&c) {
                        continue;
                    }
                    if f.is_hole(r - 1, c - 1) {
                        continue;
                    }
                    for [r, c] in corners {
                        let there = f.at(row + r - 1, col + c - 1);
                        each(Beside::Goes(there));
                        let off = |i: u32, step: u32, count: u32| {
                            (i == 0 && step == 2) || (i == count - 1 && step == 0)
                        };
                        if off(row, *r, f.rows) || off(col, *c, f.cols) {
                            each(Beside::Ends(here + here - there));
                        }
                    }
                }
            }
        }
    }
}
