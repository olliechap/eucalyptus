//! The cooked collider format, `.mphys` (PHYS-04 decision, section 6).
//!
//! A `.mphys` file is a 96-byte header and one payload: a convex hull, a compound of hulls, a
//! triangle mesh or a height field. Everything is little-endian, every array 4-byte aligned
//! and zero-padded. The format holds no parry or rapier types (physics module rule 2): this
//! crate depends on neither, so the bytes cannot carry one. `euc_physics_cook` writes it and
//! the physics runtime reads it.
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 4 | magic `MPHS` |
//! | 4 | 2 | `format_version` (1) |
//! | 6 | 1 | `kind`: 1 convex, 2 compound, 3 triangle mesh, 4 height field |
//! | 7 | 1 | `codec`: 0 raw |
//! | 8 | 4 | `flags`: triangle materials, cell holes, cell materials |
//! | 12 | 4 | `header_len` (96) |
//! | 16 | 8 | `payload_len` |
//! | 24 | 16 | `cook_fingerprint`: provenance only, never checked by a reader |
//! | 40 | 24 | `aabb_min`, `aabb_max`, from the payload |
//! | 64 | 32 | `payload_hash`: blake3 of the payload |
//!
//! [`encode`] writes the canonical form (section 6.5), so the same shape always gives the same
//! bytes and `encode(&decode(b)?.1, fingerprint) == b` for every valid `b`. [`decode`] checks
//! everything, sizes before the allocations they decide, and never panics.

#![forbid(unsafe_code)]

use std::cmp::Ordering;

mod static_batch;
pub use static_batch::{
    canonical_static_batch, decode_static_batch, encode_static_batch, PartShape, StaticBatchData,
    StaticBatchPart, BATCH_FORMAT_VERSION, BATCH_HEADER_LEN, BATCH_MAGIC, MAX_BATCH_BYTES,
    MAX_BATCH_PARTS, MAX_BATCH_SHAPES,
};

pub const MAGIC: [u8; 4] = *b"MPHS";
/// The version this build writes; it reads every version up to it.
pub const FORMAT_VERSION: u16 = 1;
pub const HEADER_LEN: usize = 96;
pub const MAX_HULL_VERTICES: usize = 255;
pub const MAX_COMPOUND_PARTS: usize = 256;
/// Fewest and most samples along one side of a height field.
pub const MIN_HEIGHTFIELD_SIDE: u32 = 2;
pub const MAX_HEIGHTFIELD_SIDE: u32 = 4097;

/// How far past its physics region's edge (x and z) a region's static batch may reach, in
/// metres.
pub const SEAM_MARGIN_M: f64 = 64.0;
/// The widest physics region, in metres: 22 cells of 128 m.
pub const MAX_REGION_SIZE_M: f64 = 2816.0;

/// The largest convex hull a collider may have: half the largest side of its points' box, in
/// its own frame, in metres. Contacts against larger hulls are not queried exactly (PHYS-24,
/// `reviews/phys24-plan-review.md` Addendum 3, T5: a cube hull crosses 1e-5 m between 25 and
/// 32 m, so 10 m keeps a 2.5× margin). Not a setting: a game cannot raise it safely. Cuboids
/// are never capped; a larger hull is built from boxes or as a triangle mesh.
pub const MAX_HULL_HALF_EXTENT_M: f32 = 10.0;

/// A collider part over PHYS-24's hull cap.
#[derive(Clone, Debug, PartialEq)]
pub struct HullTooLarge {
    /// The compound part, when the collider has parts.
    pub part: Option<usize>,
    /// The hull's half-extent ([`hull_half_extent`]).
    pub half_extent: f32,
}

impl std::fmt::Display for HullTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(part) = self.part {
            write!(f, "part {part}: ")?;
        }
        write!(
            f,
            "convex hull half-extent {} m is over the {} m cap; contacts against it would not be exact, so build it from boxes or as a triangle mesh",
            self.half_extent, MAX_HULL_HALF_EXTENT_M
        )
    }
}

impl std::error::Error for HullTooLarge {}

/// A hull's half-extent: half the largest side of its points' box, in its own frame.
pub fn hull_half_extent(points: impl IntoIterator<Item = [f32; 3]>) -> f32 {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in points {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    (0..3).map(|i| (hi[i] - lo[i]) * 0.5).fold(0.0, f32::max)
}

/// `Err` when a hull with these points is over [`MAX_HULL_HALF_EXTENT_M`] (or its size is not
/// a number).
pub fn check_hull(
    points: impl IntoIterator<Item = [f32; 3]>,
    part: Option<usize>,
) -> Result<(), HullTooLarge> {
    let half_extent = hull_half_extent(points);
    if half_extent <= MAX_HULL_HALF_EXTENT_M {
        Ok(())
    } else {
        Err(HullTooLarge { part, half_extent })
    }
}

/// Checks a cooked shape's hulls, part by part, against [`MAX_HULL_HALF_EXTENT_M`].
pub fn check_hulls(shape: &CookedShape) -> Result<(), HullTooLarge> {
    match shape {
        CookedShape::Convex(h) => check_hull(h.vertices.iter().copied(), None),
        CookedShape::Compound(parts) => parts
            .iter()
            .enumerate()
            .try_for_each(|(i, h)| check_hull(h.vertices.iter().copied(), Some(i))),
        CookedShape::TriMesh(_) | CookedShape::HeightField(_) => Ok(()),
    }
}

/// The longest triangle edge a triangle mesh or height field may have, in metres. Contacts are
/// queried on triangles cut to the query's neighbourhood (PHYS-29, `reviews/phys29-plan-review.md`
/// D4 and D5): every measured row up to 2 km edges is within 2.1e-7 m, so the cap is half the
/// largest measured, a 2× margin by size. Not a setting: a game cannot raise it safely.
pub const MAX_TRIANGLE_EDGE_M: f32 = 1000.0;

/// Where a triangle over the cap is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriangleAt {
    /// A triangle mesh's triangle, by index.
    Mesh(u32),
    /// A height field's cell, by row (along local Z) and column (along local X).
    Cell { row: u32, col: u32 },
}

/// A triangle mesh or height field with a triangle over [`MAX_TRIANGLE_EDGE_M`].
#[derive(Clone, Debug, PartialEq)]
pub struct TriangleTooLarge {
    pub at: TriangleAt,
    /// The triangle's longest edge, in metres.
    pub longest_edge: f32,
}

impl std::fmt::Display for TriangleTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.at {
            TriangleAt::Mesh(i) => write!(f, "triangle {i}")?,
            TriangleAt::Cell { row, col } => {
                write!(f, "height field cell (row {row}, column {col})")?
            }
        }
        write!(
            f,
            ": longest edge {} m is over the {} m cap; contacts against it would not be exact, so split it",
            self.longest_edge, MAX_TRIANGLE_EDGE_M
        )
    }
}

impl std::error::Error for TriangleTooLarge {}

/// A triangle's longest edge, in metres (computed in `f64`).
pub fn longest_edge(t: [[f32; 3]; 3]) -> f32 {
    let edge = |a: [f32; 3], b: [f32; 3]| {
        (0..3)
            .map(|i| {
                let d = f64::from(a[i]) - f64::from(b[i]);
                d * d
            })
            .sum::<f64>()
            .sqrt()
    };
    // NaN-propagating: `f64::max` drops a NaN operand, which would let a triangle with a NaN
    // (or, through `check_triangles`, an out-of-range) vertex pass on its one finite edge.
    let (a, b, c) = (edge(t[0], t[1]), edge(t[1], t[2]), edge(t[2], t[0]));
    if a.is_nan() || b.is_nan() || c.is_nan() {
        return f32::NAN;
    }
    a.max(b).max(c) as f32
}

/// `Err` when the triangle `t` at `at` is over [`MAX_TRIANGLE_EDGE_M`] (or its size is not a
/// number): the one check the cooker and registration make.
pub fn check_triangle(t: [[f32; 3]; 3], at: TriangleAt) -> Result<(), TriangleTooLarge> {
    let longest_edge = longest_edge(t);
    if longest_edge <= MAX_TRIANGLE_EDGE_M {
        Ok(())
    } else {
        Err(TriangleTooLarge { at, longest_edge })
    }
}

/// A height field's two triangles in cell (`row`, `col`), from the four corner positions
/// `corner(row, col)` (row along local Z, column along local X), split as the backend splits a
/// cell: `p00 p10 p01` and `p10 p11 p01`, the diagonal from (row + 1, col) to (row, col + 1).
pub fn cell_triangles(
    row: u32,
    col: u32,
    corner: impl Fn(u32, u32) -> [f32; 3],
) -> [[[f32; 3]; 3]; 2] {
    let (p00, p10) = (corner(row, col), corner(row + 1, col));
    let (p01, p11) = (corner(row, col + 1), corner(row + 1, col + 1));
    [[p00, p10, p01], [p10, p11, p01]]
}

/// Checks a cooked shape's triangles against [`MAX_TRIANGLE_EDGE_M`]: a mesh's every triangle,
/// a height field's every cell that is not a hole.
pub fn check_triangles(shape: &CookedShape) -> Result<(), TriangleTooLarge> {
    match shape {
        CookedShape::TriMesh(m) => m.triangles.iter().enumerate().try_for_each(|(i, t)| {
            let v = |k: usize| {
                m.vertices
                    .get(t[k] as usize)
                    .copied()
                    .unwrap_or([f32::NAN; 3])
            };
            check_triangle([v(0), v(1), v(2)], TriangleAt::Mesh(i as u32))
        }),
        CookedShape::HeightField(h) => {
            if h.rows < 2 || h.cols < 2 {
                return Ok(());
            }
            let (dx, dz) = (
                h.scale[0] / (h.cols - 1) as f32,
                h.scale[2] / (h.rows - 1) as f32,
            );
            // No cell can be over the cap when one spanning the whole height range is not.
            let (lo, hi) = h
                .heights
                .iter()
                .fold((u16::MAX, 0), |(l, u), &q| (l.min(q), u.max(q)));
            let dy =
                f64::from(hi.saturating_sub(lo)) * f64::from(h.height_step) * f64::from(h.scale[1]);
            let (wx, wz) = (f64::from(dx), f64::from(dz));
            let bound = (wx * wx + wz * wz + dy * dy).sqrt();
            if bound <= f64::from(MAX_TRIANGLE_EDGE_M) {
                return Ok(());
            }
            let corner =
                |r: u32, c: u32| [c as f32 * dx, h.height(r, c) * h.scale[1], r as f32 * dz];
            for row in 0..h.rows - 1 {
                for col in 0..h.cols - 1 {
                    if h.is_hole(row, col) {
                        continue;
                    }
                    for t in cell_triangles(row, col, corner) {
                        check_triangle(t, TriangleAt::Cell { row, col })?;
                    }
                }
            }
            Ok(())
        }
        CookedShape::Convex(_) | CookedShape::Compound(_) => Ok(()),
    }
}

/// The triangle mesh has a material per triangle.
pub const TRIANGLE_MATERIALS: u32 = 1;
/// The height field has a hole bitset over its cells.
pub const CELL_HOLES: u32 = 1 << 1;
/// The height field has a material per cell.
pub const CELL_MATERIALS: u32 = 1 << 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum ShapeKind {
    Convex = 1,
    Compound = 2,
    TriMesh = 3,
    HeightField = 4,
}

impl ShapeKind {
    pub const ALL: [ShapeKind; 4] = [
        ShapeKind::Convex,
        ShapeKind::Compound,
        ShapeKind::TriMesh,
        ShapeKind::HeightField,
    ];

    fn from_u8(v: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|k| *k as u8 == v)
    }
}

/// How the payload's arrays are stored. Compression is the package's job (zstd), never the
/// format's; 1 is reserved for quantised arrays in version 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Codec {
    Raw = 0,
}

/// The fixed header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CookedHeader {
    pub version: u16,
    pub kind: ShapeKind,
    pub codec: Codec,
    pub flags: u32,
    pub payload_len: u64,
    pub cook_fingerprint: [u8; 16],
    pub aabb_min: [f32; 3],
    pub aabb_max: [f32; 3],
    pub payload_hash: [u8; 32],
}

/// A convex hull: outward, counter-clockwise triangles of a closed convex surface.
#[derive(Clone, Debug, PartialEq)]
pub struct ConvexHull {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u16; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TriMesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// The dense `PhysicsMaterialId` of each triangle.
    pub materials: Option<Vec<u16>>,
}

/// Quantised heights, row-major with rows along local Z (the `ShapeRef::HeightField` layout).
/// A height is `height_min + q as f32 * height_step`, the same bits on every IEEE host.
#[derive(Clone, Debug, PartialEq)]
pub struct HeightField {
    pub rows: u32,
    pub cols: u32,
    /// Total size on each axis; heights are multiplied by `scale[1]`.
    pub scale: [f32; 3],
    pub height_min: f32,
    pub height_step: f32,
    pub heights: Vec<u16>,
    /// A bit per cell, `(rows - 1) * (cols - 1)` of them, 32 to a word; set is a hole.
    pub holes: Option<Vec<u32>>,
    /// A material per cell.
    pub materials: Option<Vec<u16>>,
}

impl HeightField {
    pub fn cells(&self) -> usize {
        cells(self.rows, self.cols)
    }

    /// The height of sample `(row, col)`, before `scale[1]`.
    pub fn height(&self, row: u32, col: u32) -> f32 {
        let q = self.heights[(row * self.cols + col) as usize];
        self.height_min + q as f32 * self.height_step
    }

    /// True when cell `(row, col)` is a hole.
    pub fn is_hole(&self, row: u32, col: u32) -> bool {
        let cell = (row * (self.cols - 1) + col) as usize;
        self.holes
            .as_ref()
            .is_some_and(|h| h[cell / 32] >> (cell % 32) & 1 == 1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CookedShape {
    Convex(ConvexHull),
    /// Parts in the shape's frame, in canonical order.
    Compound(Vec<ConvexHull>),
    TriMesh(TriMesh),
    HeightField(HeightField),
}

impl CookedShape {
    pub fn kind(&self) -> ShapeKind {
        match self {
            CookedShape::Convex(_) => ShapeKind::Convex,
            CookedShape::Compound(_) => ShapeKind::Compound,
            CookedShape::TriMesh(_) => ShapeKind::TriMesh,
            CookedShape::HeightField(_) => ShapeKind::HeightField,
        }
    }
}

/// What [`decode`] accepts, checked before any allocation they size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeLimits {
    pub max_bytes: u64,
    /// Vertices in the whole shape (every part of a compound).
    pub max_vertices: u32,
    pub max_triangles: u32,
    pub max_samples: u32,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_vertices: 4_000_000,
            max_triangles: 4_000_000,
            max_samples: MAX_HEIGHTFIELD_SIDE * MAX_HEIGHTFIELD_SIDE,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FormatError {
    #[error("header: {0}")]
    Header(String),
    #[error("payload length {found} does not match the header's {expected}")]
    Length { expected: u64, found: u64 },
    #[error("{what} {found} is over the limit {limit}")]
    Limit {
        what: &'static str,
        found: u64,
        limit: u64,
    },
    #[error("the payload hash does not match")]
    Hash,
    #[error("a non-finite number in {0}")]
    NonFinite(&'static str),
    #[error("an index out of range in {0}")]
    Index(&'static str),
    #[error("{0}")]
    Arrays(String),
    #[error("the header's bounding box does not match the payload")]
    Aabb,
    #[error("shape: {0}")]
    Shape(String),
}

fn cells(rows: u32, cols: u32) -> usize {
    rows.saturating_sub(1) as usize * cols.saturating_sub(1) as usize
}

fn hole_words(rows: u32, cols: u32) -> usize {
    cells(rows, cols).div_ceil(32)
}

fn pad4(n: usize) -> usize {
    n.div_ceil(4) * 4
}

// ---------- Header ----------

/// Reads and checks the header alone.
pub fn read_header(bytes: &[u8]) -> Result<CookedHeader, FormatError> {
    let bad = |why: String| Err(FormatError::Header(why));
    if bytes.len() < HEADER_LEN {
        return bad(format!("{} bytes, shorter than the header", bytes.len()));
    }
    if bytes[..4] != MAGIC {
        return bad("not a .mphys (no MPHS magic)".into());
    }
    let mut r = Reader::new(&bytes[..HEADER_LEN]);
    r.skip(4);
    let version = r.u16();
    let kind = r.u8();
    let codec = r.u8();
    let flags = r.u32();
    let header_len = r.u32();
    let payload_len = r.u64();
    let cook_fingerprint: [u8; 16] = r.take(16).try_into().expect("16");
    let aabb_min = [r.f32(), r.f32(), r.f32()];
    let aabb_max = [r.f32(), r.f32(), r.f32()];
    let payload_hash: [u8; 32] = r.take(32).try_into().expect("32");
    if version == 0 || version > FORMAT_VERSION {
        return bad(format!(
            "version {version} (this build reads up to {FORMAT_VERSION})"
        ));
    }
    let Some(kind) = ShapeKind::from_u8(kind) else {
        return bad(format!("kind {kind}"));
    };
    if codec != Codec::Raw as u8 {
        return bad(format!("codec {codec}"));
    }
    let allowed = match kind {
        ShapeKind::TriMesh => TRIANGLE_MATERIALS,
        ShapeKind::HeightField => CELL_HOLES | CELL_MATERIALS,
        _ => 0,
    };
    if flags & !allowed != 0 {
        return bad(format!("flags {flags:#x} on a {kind:?}"));
    }
    if header_len as usize != HEADER_LEN {
        return bad(format!("header length {header_len}"));
    }
    Ok(CookedHeader {
        version,
        kind,
        codec: Codec::Raw,
        flags,
        payload_len,
        cook_fingerprint,
        aabb_min,
        aabb_max,
        payload_hash,
    })
}

// ---------- Decode ----------

/// Reads a `.mphys`, checking in order: the header, the payload length, every count against
/// `limits` and the format's limits (before the allocation it sizes), the payload hash,
/// finite numbers, indices, material and hole arrays, the bounding box, and that the payload
/// is in canonical form.
pub fn decode(
    bytes: &[u8],
    limits: &DecodeLimits,
) -> Result<(CookedHeader, CookedShape), FormatError> {
    if bytes.len() as u64 > limits.max_bytes {
        return Err(FormatError::Limit {
            what: "file bytes",
            found: bytes.len() as u64,
            limit: limits.max_bytes,
        });
    }
    let header = read_header(bytes)?;
    let payload = &bytes[HEADER_LEN..];
    if header.payload_len != payload.len() as u64 {
        return Err(FormatError::Length {
            expected: header.payload_len,
            found: payload.len() as u64,
        });
    }
    check_sizes(&header, payload, limits)?;
    if *blake3::hash(payload).as_bytes() != header.payload_hash {
        return Err(FormatError::Hash);
    }
    let mut r = Reader::new(payload);
    let shape = match header.kind {
        ShapeKind::Convex => CookedShape::Convex(read_hull(&mut r)?),
        ShapeKind::Compound => {
            let n = r.u32() as usize;
            let mut parts = Vec::with_capacity(n);
            for _ in 0..n {
                parts.push(read_hull(&mut r)?);
            }
            CookedShape::Compound(parts)
        }
        ShapeKind::TriMesh => {
            let (v, t) = (r.u32() as usize, r.u32() as usize);
            let vertices = r.points(v);
            let mut triangles = Vec::with_capacity(t);
            for _ in 0..t {
                triangles.push([r.u32(), r.u32(), r.u32()]);
            }
            let materials = (header.flags & TRIANGLE_MATERIALS != 0).then(|| r.u16s(t));
            r.align();
            check_points(&vertices, "triangle mesh vertices")?;
            if triangles.iter().flatten().any(|i| *i as usize >= v) {
                return Err(FormatError::Index("triangle mesh triangles"));
            }
            CookedShape::TriMesh(TriMesh {
                vertices,
                triangles,
                materials,
            })
        }
        ShapeKind::HeightField => {
            let (rows, cols) = (r.u32(), r.u32());
            let scale = [r.f32(), r.f32(), r.f32()];
            let (height_min, height_step) = (r.f32(), r.f32());
            let heights = r.u16s(rows as usize * cols as usize);
            r.align();
            let holes = (header.flags & CELL_HOLES != 0).then(|| {
                (0..hole_words(rows, cols))
                    .map(|_| r.u32())
                    .collect::<Vec<_>>()
            });
            let materials = (header.flags & CELL_MATERIALS != 0).then(|| r.u16s(cells(rows, cols)));
            r.align();
            if !scale
                .iter()
                .chain([&height_min, &height_step])
                .all(|v| v.is_finite())
            {
                return Err(FormatError::NonFinite("height field"));
            }
            if height_step < 0.0 {
                return Err(FormatError::Shape("a negative height step".into()));
            }
            if let Some(h) = &holes {
                let spare = h.len() * 32 - cells(rows, cols);
                if spare > 0 && h[h.len() - 1] >> (32 - spare) != 0 {
                    return Err(FormatError::Arrays(
                        "hole bits past the last cell are set".into(),
                    ));
                }
            }
            CookedShape::HeightField(HeightField {
                rows,
                cols,
                scale,
                height_min,
                height_step,
                heights,
                holes,
                materials,
            })
        }
    };
    if r.at != payload.len() || r.padding_dirty {
        return Err(FormatError::Arrays(
            "padding is not zero or bytes follow the payload".into(),
        ));
    }
    let (min, max) = aabb(&shape).ok_or(FormatError::NonFinite("bounding box"))?;
    if bits(min) != bits(header.aabb_min) || bits(max) != bits(header.aabb_max) {
        return Err(FormatError::Aabb);
    }
    // Only the canonical form is valid, so a reader can re-encode a shape and get its bytes.
    if encode(&shape, header.cook_fingerprint)? != bytes {
        return Err(FormatError::Shape("not in canonical form".into()));
    }
    Ok((header, shape))
}

/// Walks the payload's counts and checks them, and that they add up to the payload's length,
/// without allocating.
fn check_sizes(
    header: &CookedHeader,
    payload: &[u8],
    limits: &DecodeLimits,
) -> Result<(), FormatError> {
    let mut r = Reader::new(payload);
    let short = || FormatError::Arrays("the payload ends early".into());
    let limit = |what, found: u64, limit: u64| {
        if found > limit {
            Err(FormatError::Limit { what, found, limit })
        } else {
            Ok(())
        }
    };
    let (mut vertices, mut triangles) = (0u64, 0u64);
    let mut hull = |r: &mut Reader| -> Result<(), FormatError> {
        let (v, t) = (
            r.try_u32().ok_or_else(short)?,
            r.try_u32().ok_or_else(short)?,
        );
        if !(4..=MAX_HULL_VERTICES as u32).contains(&v) || t < 4 {
            return Err(FormatError::Shape(format!(
                "a hull with {v} vertices and {t} triangles"
            )));
        }
        vertices += v as u64;
        triangles += t as u64;
        limit("vertices", vertices, limits.max_vertices as u64)?;
        limit("triangles", triangles, limits.max_triangles as u64)?;
        let bytes = v as usize * 12 + pad4(t as usize * 6);
        r.try_skip(bytes).ok_or_else(short)
    };
    match header.kind {
        ShapeKind::Convex => hull(&mut r)?,
        ShapeKind::Compound => {
            let n = r.try_u32().ok_or_else(short)?;
            if !(2..=MAX_COMPOUND_PARTS as u32).contains(&n) {
                return Err(FormatError::Shape(format!("a compound of {n} parts")));
            }
            for _ in 0..n {
                hull(&mut r)?;
            }
        }
        ShapeKind::TriMesh => {
            let (v, t) = (
                r.try_u32().ok_or_else(short)?,
                r.try_u32().ok_or_else(short)?,
            );
            limit("vertices", v as u64, limits.max_vertices as u64)?;
            limit("triangles", t as u64, limits.max_triangles as u64)?;
            if v == 0 || t == 0 {
                return Err(FormatError::Shape("an empty triangle mesh".into()));
            }
            let materials = if header.flags & TRIANGLE_MATERIALS != 0 {
                t as usize * 2
            } else {
                0
            };
            r.try_skip(v as usize * 12 + t as usize * 12 + pad4(materials))
                .ok_or_else(short)?;
        }
        ShapeKind::HeightField => {
            let (rows, cols) = (
                r.try_u32().ok_or_else(short)?,
                r.try_u32().ok_or_else(short)?,
            );
            let side = MIN_HEIGHTFIELD_SIDE..=MAX_HEIGHTFIELD_SIDE;
            if !side.contains(&rows) || !side.contains(&cols) {
                return Err(FormatError::Shape(format!(
                    "a height field of {rows} x {cols} samples"
                )));
            }
            limit(
                "samples",
                rows as u64 * cols as u64,
                limits.max_samples as u64,
            )?;
            let mut bytes = 20 + pad4(rows as usize * cols as usize * 2);
            if header.flags & CELL_HOLES != 0 {
                bytes += hole_words(rows, cols) * 4;
            }
            if header.flags & CELL_MATERIALS != 0 {
                bytes += pad4(cells(rows, cols) * 2);
            }
            r.try_skip(bytes).ok_or_else(short)?;
        }
    }
    if r.at != payload.len() {
        return Err(FormatError::Arrays(format!(
            "{} bytes follow the payload",
            payload.len() - r.at
        )));
    }
    Ok(())
}

fn read_hull(r: &mut Reader) -> Result<ConvexHull, FormatError> {
    let (v, t) = (r.u32() as usize, r.u32() as usize);
    let vertices = r.points(v);
    let mut triangles = Vec::with_capacity(t);
    for _ in 0..t {
        triangles.push([r.u16(), r.u16(), r.u16()]);
    }
    r.align();
    check_points(&vertices, "hull vertices")?;
    if triangles.iter().flatten().any(|i| *i as usize >= v) {
        return Err(FormatError::Index("hull triangles"));
    }
    Ok(ConvexHull {
        vertices,
        triangles,
    })
}

fn check_points(points: &[[f32; 3]], what: &'static str) -> Result<(), FormatError> {
    if points.iter().flatten().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(FormatError::NonFinite(what))
    }
}

// ---------- Encode ----------

/// Puts `shape` in canonical form (section 6.5), checks it, and writes a `.mphys` with
/// `cook_fingerprint` in its header.
pub fn encode(shape: &CookedShape, cook_fingerprint: [u8; 16]) -> Result<Vec<u8>, FormatError> {
    let shape = canonical(shape)?;
    let mut w = Vec::new();
    let mut flags = 0;
    match &shape {
        CookedShape::Convex(h) => write_hull(&mut w, h),
        CookedShape::Compound(parts) => {
            put_u32(&mut w, parts.len() as u32);
            for h in parts {
                write_hull(&mut w, h);
            }
        }
        CookedShape::TriMesh(m) => {
            put_u32(&mut w, m.vertices.len() as u32);
            put_u32(&mut w, m.triangles.len() as u32);
            for p in &m.vertices {
                put_point(&mut w, *p);
            }
            for t in &m.triangles {
                for i in t {
                    put_u32(&mut w, *i);
                }
            }
            if let Some(materials) = &m.materials {
                flags |= TRIANGLE_MATERIALS;
                for v in materials {
                    w.extend_from_slice(&v.to_le_bytes());
                }
            }
            align(&mut w);
        }
        CookedShape::HeightField(f) => {
            put_u32(&mut w, f.rows);
            put_u32(&mut w, f.cols);
            for v in f.scale.iter().chain([&f.height_min, &f.height_step]) {
                put_f32(&mut w, *v);
            }
            for q in &f.heights {
                w.extend_from_slice(&q.to_le_bytes());
            }
            align(&mut w);
            if let Some(holes) = &f.holes {
                flags |= CELL_HOLES;
                for word in holes {
                    put_u32(&mut w, *word);
                }
            }
            if let Some(materials) = &f.materials {
                flags |= CELL_MATERIALS;
                for v in materials {
                    w.extend_from_slice(&v.to_le_bytes());
                }
                align(&mut w);
            }
        }
    }
    let (min, max) = aabb(&shape).ok_or(FormatError::NonFinite("bounding box"))?;
    let mut out = Vec::with_capacity(HEADER_LEN + w.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.push(shape.kind() as u8);
    out.push(Codec::Raw as u8);
    put_u32(&mut out, flags);
    put_u32(&mut out, HEADER_LEN as u32);
    out.extend_from_slice(&(w.len() as u64).to_le_bytes());
    out.extend_from_slice(&cook_fingerprint);
    put_point(&mut out, min);
    put_point(&mut out, max);
    out.extend_from_slice(blake3::hash(&w).as_bytes());
    debug_assert_eq!(out.len(), HEADER_LEN);
    out.extend_from_slice(&w);
    Ok(out)
}

/// The canonical form of a shape (section 6.5): -0.0 as +0.0; a hull's vertices sorted by
/// `(x, y, z)` with `total_cmp`, each triangle rotated to start at its smallest index, and the
/// triangles sorted; a compound's parts each canonical, then sorted by their vertex lists; a
/// triangle mesh's vertices in first use, unused ones dropped, triangle order kept; a height
/// field as authored. Checks counts, finite numbers, indices and array lengths.
pub fn canonical(shape: &CookedShape) -> Result<CookedShape, FormatError> {
    Ok(match shape {
        CookedShape::Convex(h) => CookedShape::Convex(canonical_hull(h)?),
        CookedShape::Compound(parts) => {
            if !(2..=MAX_COMPOUND_PARTS).contains(&parts.len()) {
                return Err(FormatError::Shape(format!(
                    "a compound of {} parts (2 to {MAX_COMPOUND_PARTS})",
                    parts.len()
                )));
            }
            let mut parts = parts
                .iter()
                .map(canonical_hull)
                .collect::<Result<Vec<_>, _>>()?;
            parts.sort_by(|a, b| cmp_points(&a.vertices, &b.vertices));
            CookedShape::Compound(parts)
        }
        CookedShape::TriMesh(m) => {
            if m.vertices.is_empty() || m.triangles.is_empty() {
                return Err(FormatError::Shape("an empty triangle mesh".into()));
            }
            check_points(&m.vertices, "triangle mesh vertices")?;
            if m.triangles
                .iter()
                .flatten()
                .any(|i| *i as usize >= m.vertices.len())
            {
                return Err(FormatError::Index("triangle mesh triangles"));
            }
            if m.materials
                .as_ref()
                .is_some_and(|v| v.len() != m.triangles.len())
            {
                return Err(FormatError::Arrays(
                    "triangle materials do not match the triangles".into(),
                ));
            }
            let mut remap = vec![u32::MAX; m.vertices.len()];
            let mut vertices = Vec::new();
            let triangles = m
                .triangles
                .iter()
                .map(|t| {
                    t.map(|i| {
                        let slot = &mut remap[i as usize];
                        if *slot == u32::MAX {
                            *slot = vertices.len() as u32;
                            vertices.push(positive_zero(m.vertices[i as usize]));
                        }
                        *slot
                    })
                })
                .collect();
            CookedShape::TriMesh(TriMesh {
                vertices,
                triangles,
                materials: m.materials.clone(),
            })
        }
        CookedShape::HeightField(f) => {
            check_height_field(f)?;
            let z = |v: f32| if v == 0.0 { 0.0 } else { v };
            CookedShape::HeightField(HeightField {
                scale: f.scale.map(z),
                height_min: z(f.height_min),
                height_step: z(f.height_step),
                ..f.clone()
            })
        }
    })
}

/// What a height field must be to be written ([`encode`]) and what a reader checks, for one given
/// as values: its counts and lengths, and finite sizes, heights and bounds.
pub fn check_height_field(f: &HeightField) -> Result<(), FormatError> {
    let side = MIN_HEIGHTFIELD_SIDE..=MAX_HEIGHTFIELD_SIDE;
    if !side.contains(&f.rows) || !side.contains(&f.cols) {
        return Err(FormatError::Shape(format!(
            "a height field of {} x {} samples",
            f.rows, f.cols
        )));
    }
    if f.heights.len() != f.rows as usize * f.cols as usize {
        return Err(FormatError::Arrays(
            "heights do not match rows times columns".into(),
        ));
    }
    if !f
        .scale
        .iter()
        .chain([&f.height_min, &f.height_step])
        .all(|v| v.is_finite())
    {
        return Err(FormatError::NonFinite("height field"));
    }
    if f.height_step < 0.0 {
        return Err(FormatError::Shape("a negative height step".into()));
    }
    let cells = f.cells();
    if let Some(h) = &f.holes {
        if h.len() != hole_words(f.rows, f.cols) {
            return Err(FormatError::Arrays("holes do not match the cells".into()));
        }
        let spare = h.len() * 32 - cells;
        if spare > 0 && h[h.len() - 1] >> (32 - spare) != 0 {
            return Err(FormatError::Arrays(
                "hole bits past the last cell are set".into(),
            ));
        }
    }
    if f.materials.as_ref().is_some_and(|m| m.len() != cells) {
        return Err(FormatError::Arrays(
            "cell materials do not match the cells".into(),
        ));
    }
    // The lowest and the highest step are at the bounds, whichever way `scale[1]` points.
    let steps = f.heights.iter();
    let (lo, hi) = steps.fold((u16::MAX, 0), |(lo, hi), q| (lo.min(*q), hi.max(*q)));
    let height = |q: u16| (f.height_min + f32::from(q) * f.height_step) * f.scale[1];
    if !(height(lo).is_finite() && height(hi).is_finite()) {
        return Err(FormatError::NonFinite("bounding box"));
    }
    Ok(())
}

fn canonical_hull(h: &ConvexHull) -> Result<ConvexHull, FormatError> {
    let n = h.vertices.len();
    if !(4..=MAX_HULL_VERTICES).contains(&n) || h.triangles.len() < 4 {
        return Err(FormatError::Shape(format!(
            "a hull with {n} vertices (4 to {MAX_HULL_VERTICES}) and {} triangles",
            h.triangles.len()
        )));
    }
    check_points(&h.vertices, "hull vertices")?;
    if h.triangles.iter().flatten().any(|i| *i as usize >= n) {
        return Err(FormatError::Index("hull triangles"));
    }
    let points: Vec<[f32; 3]> = h.vertices.iter().map(|p| positive_zero(*p)).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| cmp_point(&points[*a], &points[*b]).then(a.cmp(b)));
    let mut remap = vec![0u16; n];
    for (new, old) in order.iter().enumerate() {
        remap[*old] = new as u16;
    }
    let mut triangles: Vec<[u16; 3]> = h
        .triangles
        .iter()
        .map(|t| {
            let t = t.map(|i| remap[i as usize]);
            let first = (0..3).min_by_key(|k| t[*k]).expect("3");
            [t[first], t[(first + 1) % 3], t[(first + 2) % 3]]
        })
        .collect();
    triangles.sort();
    Ok(ConvexHull {
        vertices: order.iter().map(|i| points[*i]).collect(),
        triangles,
    })
}

fn positive_zero(p: [f32; 3]) -> [f32; 3] {
    p.map(|v| if v == 0.0 { 0.0 } else { v })
}

fn cmp_point(a: &[f32; 3], b: &[f32; 3]) -> Ordering {
    a[0].total_cmp(&b[0])
        .then(a[1].total_cmp(&b[1]))
        .then(a[2].total_cmp(&b[2]))
}

fn cmp_points(a: &[[f32; 3]], b: &[[f32; 3]]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let o = cmp_point(x, y);
        if o != Ordering::Equal {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

fn write_hull(w: &mut Vec<u8>, h: &ConvexHull) {
    put_u32(w, h.vertices.len() as u32);
    put_u32(w, h.triangles.len() as u32);
    for p in &h.vertices {
        put_point(w, *p);
    }
    for t in &h.triangles {
        for i in t {
            w.extend_from_slice(&i.to_le_bytes());
        }
    }
    align(w);
}

/// The shape's bounding box in its local frame, from its payload; `None` when it has a
/// non-finite number.
pub fn aabb(shape: &CookedShape) -> Option<([f32; 3], [f32; 3])> {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let mut add = |p: [f32; 3]| {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    };
    match shape {
        CookedShape::Convex(h) => h.vertices.iter().for_each(|p| add(*p)),
        CookedShape::Compound(parts) => {
            parts.iter().flat_map(|h| &h.vertices).for_each(|p| add(*p))
        }
        CookedShape::TriMesh(m) => m.vertices.iter().for_each(|p| add(*p)),
        CookedShape::HeightField(f) => {
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            for q in &f.heights {
                let h = (f.height_min + *q as f32 * f.height_step) * f.scale[1];
                lo = lo.min(h);
                hi = hi.max(h);
            }
            add([-f.scale[0] * 0.5, lo, -f.scale[2] * 0.5]);
            add([f.scale[0] * 0.5, hi, f.scale[2] * 0.5]);
        }
    }
    let ok = min.iter().chain(&max).all(|v| v.is_finite());
    ok.then_some((positive_zero(min), positive_zero(max)))
}

fn bits(p: [f32; 3]) -> [u32; 3] {
    p.map(f32::to_bits)
}

fn put_u32(w: &mut Vec<u8>, v: u32) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_f32(w: &mut Vec<u8>, v: f32) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_point(w: &mut Vec<u8>, p: [f32; 3]) {
    for v in p {
        put_f32(w, v);
    }
}

fn align(w: &mut Vec<u8>) {
    w.resize(pad4(w.len()), 0);
}

/// A little-endian cursor. The infallible reads are used only after [`check_sizes`] has
/// proved the bytes are there.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    padding_dirty: bool,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            at: 0,
            padding_dirty: false,
        }
    }

    fn take(&mut self, n: usize) -> &'a [u8] {
        let out = &self.bytes[self.at..self.at + n];
        self.at += n;
        out
    }

    fn skip(&mut self, n: usize) {
        self.at += n;
    }

    fn try_skip(&mut self, n: usize) -> Option<()> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.bytes.len())?;
        self.at = end;
        Some(())
    }

    fn try_u32(&mut self) -> Option<u32> {
        let at = self.at;
        self.try_skip(4)?;
        Some(u32::from_le_bytes(self.bytes[at..at + 4].try_into().ok()?))
    }

    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().expect("2"))
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().expect("4"))
    }

    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().expect("8"))
    }

    fn f32(&mut self) -> f32 {
        f32::from_le_bytes(self.take(4).try_into().expect("4"))
    }

    fn points(&mut self, n: usize) -> Vec<[f32; 3]> {
        (0..n)
            .map(|_| [self.f32(), self.f32(), self.f32()])
            .collect()
    }

    fn u16s(&mut self, n: usize) -> Vec<u16> {
        (0..n).map(|_| self.u16()).collect()
    }

    /// Skips to the next 4-byte boundary, noting padding that is not zero.
    fn align(&mut self) {
        let end = pad4(self.at);
        if self.bytes[self.at..end].iter().any(|b| *b != 0) {
            self.padding_dirty = true;
        }
        self.at = end;
    }
}
