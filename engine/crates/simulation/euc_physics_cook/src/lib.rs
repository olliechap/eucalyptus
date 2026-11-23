//! Collider cooking over parry3d (PHYS-04 decision): convex hulls, V-HACD decompositions,
//! triangle meshes and height fields, written as `.mphys` through `euc_physics_format`.
//!
//! The cook functions are pure: no clock, environment, file system, threads or RNG. Inputs are
//! plain slices and no parry type is public. Each returns the whole file, its blake3 (the
//! asset's content hash) and a report. Budgets ([`CookBudgets`]) reject bad colliders.
//!
//! Determinism: triangle-mesh and height-field cooks use only basic IEEE operations and give
//! the same bytes on every host ([`CookDeterminism::Strict`]). Convex and compound cooks reach
//! the platform's `acosf` and `cosf` through parry's eigensolver, so they give the same bytes
//! on one host ([`CookDeterminism::PerHost`]); a cache keys them on
//! [`host_math_fingerprint`] beside the target triple.
//!
//! Decomposition is parry's pure-Rust V-HACD (a port of V-HACD 2.x/3), on one thread, followed
//! by two steps parry lacks: a merge down to the hull budget and a vertex limit per hull.

#![forbid(unsafe_code)]

mod convex;

use std::collections::BTreeMap;

use euc_physics_format::{CookedShape, HeightField, TriMesh};
pub use euc_physics_format::{FormatError, ShapeKind, FORMAT_VERSION};

/// The `physics.cook_*` settings (`physics.settings.ron`, "Cooking") a cook host maps onto
/// [`DecompositionSettings`] and [`CookBudgets`]; the asset pipeline reads them (APIPE-15).
pub mod setting_keys {
    pub const MAX_HULLS: &str = "physics.cook_max_hulls";
    pub const MAX_HULL_VERTICES: &str = "physics.cook_max_hull_vertices";
    pub const MAX_TRIANGLES: &str = "physics.cook_max_triangles";
    pub const MIN_PART_FRACTION: &str = "physics.cook_min_part_fraction";
    pub const MAX_PART_RATIO: &str = "physics.cook_max_part_ratio";
    pub const VHACD_RESOLUTION: &str = "physics.cook_vhacd_resolution";
    pub const VHACD_CONCAVITY: &str = "physics.cook_vhacd_concavity";
}

/// The parry3d version this crate is built against; a test checks it against the workspace pin.
pub const PARRY_VERSION: &str = "0.31.1";
/// Inputs per function in [`host_math_fingerprint`].
const HOST_MATH_INPUTS: u32 = 65_536;
/// Height-field quantisation levels above the minimum.
const HEIGHT_LEVELS: f32 = 65_535.0;

/// Bumped on any change to a kind's output bytes; part of [`cook_fingerprint`].
pub fn cook_version(kind: ShapeKind) -> u32 {
    match kind {
        ShapeKind::Convex | ShapeKind::Compound | ShapeKind::TriMesh | ShapeKind::HeightField => 1,
    }
}

fn full_fingerprint(kind: ShapeKind) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"euc_physics_cook");
    h.update(&[kind as u8]);
    h.update(&cook_version(kind).to_le_bytes());
    h.update(&FORMAT_VERSION.to_le_bytes());
    if determinism(kind) == CookDeterminism::PerHost {
        h.update(b"parry3d");
        h.update(PARRY_VERSION.as_bytes());
    }
    *h.finalize().as_bytes()
}

/// The first 16 bytes of blake3 of the crate name, the kind, its cook version and the format
/// version, and for the parry-built kinds (convex, compound) parry's version. Written into
/// every header, so a change to the cooker changes the bytes.
pub fn cook_fingerprint(kind: ShapeKind) -> [u8; 16] {
    full_fingerprint(kind)[..16].try_into().expect("16")
}

/// blake3 over every kind's full fingerprint: what a build id hashes.
pub fn fingerprint() -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    for kind in ShapeKind::ALL {
        h.update(&full_fingerprint(kind));
    }
    *h.finalize().as_bytes()
}

/// blake3 of this host's `f32` `acos` and `cos` over 65,536 fixed inputs each: the platform
/// maths parry's eigensolver calls on the convex path (PHYS-04 decision, 4.7).
pub fn host_math_fingerprint() -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    for i in 0..HOST_MATH_INPUTS {
        let unit = i as f32 / (HOST_MATH_INPUTS - 1) as f32;
        hasher.update(&(unit * 2.0 - 1.0).acos().to_bits().to_le_bytes());
        hasher.update(&(unit * 400.0 - 200.0).cos().to_bits().to_le_bytes());
    }
    *hasher.finalize().as_bytes()
}

/// The platform functions [`host_math_fingerprint`] covers. Each parry bump re-audits the
/// hull and V-HACD path, and this list grows if the audit finds more.
pub const HOST_MATH_FUNCTIONS: [&str; 2] = ["f32::acos", "f32::cos"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CookDeterminism {
    /// The same bytes on every host.
    Strict,
    /// The same bytes on one host; keyed by [`host_math_fingerprint`] and the target triple.
    PerHost,
}

/// Convex and Compound: PerHost. TriMesh and HeightField: Strict.
pub fn determinism(kind: ShapeKind) -> CookDeterminism {
    match kind {
        ShapeKind::Convex | ShapeKind::Compound => CookDeterminism::PerHost,
        ShapeKind::TriMesh | ShapeKind::HeightField => CookDeterminism::Strict,
    }
}

/// A triangle mesh to cook.
#[derive(Clone, Copy, Debug)]
pub struct MeshInput<'a> {
    /// Metres, the pipeline's IR space (Y up).
    pub positions: &'a [[f32; 3]],
    /// Counter-clockwise from outside.
    pub triangles: &'a [[u32; 3]],
    /// A `PhysicsMaterialId` per triangle (triangle-mesh cooks only).
    pub materials: Option<&'a [u16]>,
}

/// A height field to cook.
#[derive(Clone, Copy, Debug)]
pub struct HeightfieldInput<'a> {
    /// Rows along local Z, columns along local X.
    pub rows: u32,
    pub cols: u32,
    /// Row-major, `rows * cols`.
    pub heights: &'a [f32],
    /// Total size on each axis, as `ShapeRef::HeightField`.
    pub scale: [f32; 3],
    /// A hole flag per cell, `(rows - 1) * (cols - 1)`.
    pub holes: Option<&'a [bool]>,
    /// A material per cell.
    pub materials: Option<&'a [u16]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConvexMode {
    /// One hull of every vertex, with the vertex limit.
    Hull,
    /// V-HACD, then the merge, sliver absorption and vertex limit.
    Decompose(DecompositionSettings),
}

/// How V-HACD fills the voxelised mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FillMode {
    /// Flood-fill the inside of a closed mesh.
    #[default]
    FloodFill,
    /// Only the voxels the surface crosses.
    SurfaceOnly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecompositionSettings {
    /// Parts kept after the merge.
    pub max_hulls: u16,
    /// Voxels on the longest axis, 16 to 256.
    pub resolution: u32,
    pub concavity: f32,
    pub plane_downsampling: u32,
    /// Plane scoring only; output hulls are exact.
    pub hull_downsampling: u32,
    pub alpha: f32,
    pub beta: f32,
    pub fill: FillMode,
    /// How far, as a fraction of a part's bounding-box diagonal, the vertex limit may leave a
    /// hull inside the true one before it stops adding vertices.
    pub hull_tolerance: f32,
}

impl Default for DecompositionSettings {
    fn default() -> Self {
        Self {
            max_hulls: 32,
            resolution: 64,
            concavity: 0.01,
            plane_downsampling: 4,
            hull_downsampling: 4,
            alpha: 0.05,
            beta: 0.05,
            fill: FillMode::FloodFill,
            hull_tolerance: 0.005,
        }
    }
}

/// What a collider may be. Over a budget, a cook fails with [`CookError::Budget`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CookBudgets {
    /// Compound parts after the merge; at most 256 (the format's limit).
    pub max_hulls: u16,
    /// Vertices per hull after the vertex limit; 8 to 255 (255 is the format's limit).
    pub max_hull_vertices: u16,
    /// Triangle-mesh triangles after degenerate removal.
    pub max_triangles: u32,
    /// Height-field samples, rows times columns.
    pub max_heightfield_samples: u32,
    /// Smallest part over the total volume, after sliver absorption.
    pub min_part_volume_fraction: f32,
    /// Largest part over the smallest: the mass ratio at uniform density.
    pub max_part_volume_ratio: f32,
}

impl Default for CookBudgets {
    fn default() -> Self {
        Self {
            max_hulls: 32,
            max_hull_vertices: 64,
            max_triangles: 200_000,
            max_heightfield_samples: 1_025 * 1_025,
            min_part_volume_fraction: 0.001,
            max_part_volume_ratio: 1_000.0,
        }
    }
}

/// A cooked collider: a whole `.mphys` file.
#[derive(Clone, Debug, PartialEq)]
pub struct CookedCollider {
    pub kind: ShapeKind,
    pub bytes: Vec<u8>,
    /// blake3 of `bytes`: the asset's `ContentHash`.
    pub hash: [u8; 32],
    pub report: CookReport,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CookReport {
    pub parts: u32,
    pub vertices: u32,
    pub triangles: u32,
    /// Zero-area triangles dropped (triangle meshes).
    pub degenerate_removed: u32,
    /// Positions that were bitwise equal to an earlier one (triangle meshes).
    pub welded: u32,
    /// The collider's volume: the hulls' sum, or a closed triangle mesh's enclosed volume.
    pub volume_m3: f64,
    /// Hull volume over the mesh's volume, when the input is closed; 0 otherwise.
    pub hull_volume_ratio: f64,
    /// The farthest a source vertex lies outside its hull after the vertex limit.
    pub max_hull_error_m: f32,
    /// The largest difference between a source height and its quantised height, in metres.
    pub max_height_error_m: f32,
    /// Inside voxels over all voxels of a decomposition; near 0 for an open mesh, which fills
    /// nothing inside.
    pub filled_fraction: f32,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CookError {
    #[error("input: {0}")]
    Input(String),
    /// For `min_part_volume_fraction` the actual value is under the limit; for every other
    /// rule it is over.
    #[error("budget {rule}: {actual} against the limit {limit}")]
    Budget {
        rule: &'static str,
        actual: f64,
        limit: f64,
    },
    #[error("degenerate: {0}")]
    Degenerate(String),
    #[error(transparent)]
    Format(#[from] FormatError),
    /// A hull over PHYS-24's cap (`euc_physics_format::MAX_HULL_HALF_EXTENT_M`).
    #[error("size: {0}")]
    HullTooLarge(#[from] euc_physics_format::HullTooLarge),
    /// A triangle over PHYS-29's cap (`euc_physics_format::MAX_TRIANGLE_EDGE_M`).
    #[error("size: {0}")]
    TriangleTooLarge(#[from] euc_physics_format::TriangleTooLarge),
}

pub(crate) fn input<T>(why: impl Into<String>) -> Result<T, CookError> {
    Err(CookError::Input(why.into()))
}

pub(crate) fn budget<T>(rule: &'static str, actual: f64, limit: f64) -> Result<T, CookError> {
    Err(CookError::Budget {
        rule,
        actual,
        limit,
    })
}

fn finish(shape: CookedShape, report: CookReport) -> Result<CookedCollider, CookError> {
    euc_physics_format::check_hulls(&shape)?;
    euc_physics_format::check_triangles(&shape)?;
    let kind = shape.kind();
    let bytes = euc_physics_format::encode(&shape, cook_fingerprint(kind))?;
    Ok(CookedCollider {
        kind,
        hash: *blake3::hash(&bytes).as_bytes(),
        bytes,
        report,
    })
}

pub(crate) fn check_budgets(b: &CookBudgets) -> Result<(), CookError> {
    if b.max_hulls == 0 || b.max_hulls as usize > euc_physics_format::MAX_COMPOUND_PARTS {
        return input(format!("max_hulls {} is not 1 to 256", b.max_hulls));
    }
    // Below 8, `limit_vertices`'s six axis extremes alone could pass the limit (PHYS-38).
    if b.max_hull_vertices < 8
        || b.max_hull_vertices as usize > euc_physics_format::MAX_HULL_VERTICES
    {
        return input(format!(
            "max_hull_vertices {} is not 8 to 255",
            b.max_hull_vertices
        ));
    }
    if !(b.min_part_volume_fraction.is_finite() && (0.0..1.0).contains(&b.min_part_volume_fraction))
        || !(b.max_part_volume_ratio.is_finite() && b.max_part_volume_ratio >= 1.0)
    {
        return input(
            "part volume budgets must be finite, a fraction below 1 and a ratio of 1 or more",
        );
    }
    Ok(())
}

/// Checks a mesh: finite positions, indices in range, materials of the right length.
pub(crate) fn check_mesh(mesh: &MeshInput<'_>) -> Result<(), CookError> {
    if mesh.triangles.is_empty() {
        return input("the mesh has no triangles");
    }
    if mesh.positions.iter().flatten().any(|v| !v.is_finite()) {
        return input("a position is not finite");
    }
    let n = mesh.positions.len();
    if mesh.triangles.iter().flatten().any(|i| *i as usize >= n) {
        return input("a triangle index is out of range");
    }
    if mesh
        .materials
        .is_some_and(|m| m.len() != mesh.triangles.len())
    {
        return input("materials do not match the triangles");
    }
    Ok(())
}

fn zero(v: f32) -> f32 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

/// The signed volume a closed, outward-wound triangle surface encloses: a sum of signed
/// tetrahedra over the triangles in index order, basic operations only.
pub(crate) fn signed_volume(points: &[[f32; 3]], triangles: &[[u32; 3]]) -> f64 {
    let p = |i: u32| points[i as usize].map(f64::from);
    triangles
        .iter()
        .map(|t| {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let cross = [
                b[1] * c[2] - b[2] * c[1],
                b[2] * c[0] - b[0] * c[2],
                b[0] * c[1] - b[1] * c[0],
            ];
            (a[0] * cross[0] + a[1] * cross[1] + a[2] * cross[2]) / 6.0
        })
        .sum()
}

/// Cooks a triangle mesh: positions welded only when bitwise equal (after -0.0 becomes +0.0),
/// zero-area triangles dropped with their materials, the source triangle order kept (a ray
/// hit's feature is a triangle index). [`CookDeterminism::Strict`].
pub fn cook_trimesh(
    mesh: &MeshInput<'_>,
    budgets: &CookBudgets,
) -> Result<CookedCollider, CookError> {
    check_mesh(mesh)?;
    let mut ids: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    let mut welded_points: Vec<[f32; 3]> = Vec::new();
    let mut remap = Vec::with_capacity(mesh.positions.len());
    let mut welded = 0;
    for p in mesh.positions {
        let p = p.map(zero);
        let key = p.map(f32::to_bits);
        let next = welded_points.len() as u32;
        let id = *ids.entry(key).or_insert(next);
        if id == next {
            welded_points.push(p);
        } else {
            welded += 1;
        }
        remap.push(id);
    }
    let mut triangles = Vec::with_capacity(mesh.triangles.len());
    let mut materials = mesh
        .materials
        .map(|_| Vec::with_capacity(mesh.triangles.len()));
    let mut degenerate = 0;
    for (k, t) in mesh.triangles.iter().enumerate() {
        let t = t.map(|i| remap[i as usize]);
        let [a, b, c] = t.map(|i| welded_points[i as usize]);
        let (u, v) = (sub(b, a), sub(c, a));
        if cross(u, v) == [0.0; 3] {
            degenerate += 1;
            continue;
        }
        triangles.push(t);
        if let (Some(out), Some(m)) = (&mut materials, mesh.materials) {
            out.push(m[k]);
        }
    }
    if triangles.is_empty() {
        return Err(CookError::Degenerate("every triangle has zero area".into()));
    }
    if triangles.len() as u64 > budgets.max_triangles as u64 {
        return budget(
            "max_triangles",
            triangles.len() as f64,
            budgets.max_triangles as f64,
        );
    }
    let volume = signed_volume(&welded_points, &triangles);
    let shape = CookedShape::TriMesh(TriMesh {
        vertices: welded_points,
        triangles,
        materials,
    });
    let canonical = euc_physics_format::canonical(&shape)?;
    let CookedShape::TriMesh(m) = &canonical else {
        unreachable!("a triangle mesh stays one")
    };
    let report = CookReport {
        parts: 1,
        vertices: m.vertices.len() as u32,
        triangles: m.triangles.len() as u32,
        degenerate_removed: degenerate,
        welded,
        volume_m3: volume.abs(),
        ..CookReport::default()
    };
    finish(canonical, report)
}

/// Cooks a height field: heights quantised to 16 bits between their minimum and maximum
/// (`q = round((h - min) / step)`, `step = (max - min) / 65535`), holes as a bitset.
/// [`CookDeterminism::Strict`].
pub fn cook_heightfield(
    field: &HeightfieldInput<'_>,
    budgets: &CookBudgets,
) -> Result<CookedCollider, CookError> {
    let (rows, cols) = (field.rows, field.cols);
    let side = euc_physics_format::MIN_HEIGHTFIELD_SIDE..=euc_physics_format::MAX_HEIGHTFIELD_SIDE;
    if !side.contains(&rows) || !side.contains(&cols) {
        return input(format!("a height field of {rows} x {cols} samples"));
    }
    let samples = rows as u64 * cols as u64;
    if samples > budgets.max_heightfield_samples as u64 {
        return budget(
            "max_heightfield_samples",
            samples as f64,
            budgets.max_heightfield_samples as f64,
        );
    }
    if field.heights.len() as u64 != samples {
        return input("heights do not match rows times columns");
    }
    if field
        .heights
        .iter()
        .chain(&field.scale)
        .any(|v| !v.is_finite())
    {
        return input("a height or the scale is not finite");
    }
    let cells = (rows - 1) as usize * (cols - 1) as usize;
    if field.holes.is_some_and(|h| h.len() != cells)
        || field.materials.is_some_and(|m| m.len() != cells)
    {
        return input("holes or materials do not match the cells");
    }
    let min = field.heights.iter().copied().fold(f32::INFINITY, f32::min);
    let max = field
        .heights
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let step = if max > min {
        (max - min) / HEIGHT_LEVELS
    } else {
        0.0
    };
    let mut error = 0.0f32;
    let heights = field
        .heights
        .iter()
        .map(|h| {
            let q = if step > 0.0 {
                ((h - min) / step).round().clamp(0.0, HEIGHT_LEVELS) as u16
            } else {
                0
            };
            error = error.max((min + q as f32 * step - h).abs());
            q
        })
        .collect();
    let holes = field.holes.map(|h| {
        let mut words = vec![0u32; cells.div_ceil(32)];
        for (i, hole) in h.iter().enumerate() {
            if *hole {
                words[i / 32] |= 1 << (i % 32);
            }
        }
        words
    });
    let shape = CookedShape::HeightField(HeightField {
        rows,
        cols,
        scale: field.scale,
        height_min: min,
        height_step: step,
        heights,
        holes,
        materials: field.materials.map(<[u16]>::to_vec),
    });
    let report = CookReport {
        parts: 1,
        vertices: samples as u32,
        triangles: (cells * 2) as u32,
        max_height_error_m: error * field.scale[1].abs(),
        ..CookReport::default()
    };
    finish(shape, report)
}

/// Cooks a convex collider: one hull ([`ConvexMode::Hull`]) or a decomposition
/// ([`ConvexMode::Decompose`]). A decomposition left with one part is written as a convex
/// shape, not a one-part compound. [`CookDeterminism::PerHost`].
pub fn cook_convex(
    mesh: &MeshInput<'_>,
    mode: &ConvexMode,
    budgets: &CookBudgets,
) -> Result<CookedCollider, CookError> {
    check_mesh(mesh)?;
    check_budgets(budgets)?;
    let (shape, report) = convex::cook(mesh, mode, budgets)?;
    finish(shape, report)
}

pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
