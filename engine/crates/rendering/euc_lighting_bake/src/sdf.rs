//! Mesh distance fields as a cook step (LGT-08): `euc.lighting.mesh_sdf` makes a
//! [`MeshSdf`] (`MSDF`, the format `euc_lighting` reads) from a cooked mesh.
//!
//! The lattice is the mesh's bounds widened by the band and a voxel on every side, at a
//! resolution from the mesh's size, clamped. A sample's distance is the exact distance to the
//! nearest triangle, through a closest-point walk of the bake's BVH; its sign is a vote of a
//! fixed set of rays, inside when more than [`MeshSdfSettings::inside_fraction`] of them first
//! hit a back face, so meshes with holes and stray faces still get a usable sign. A brick is
//! stored only when one of its samples is within the band; its centre's distance rules most
//! bricks out before any sample is taken.
//!
//! The same determinism as the probe bake (see `trace.rs`): correctly rounded `f32` arithmetic
//! only, bricks made one by one and joined in order, so the bytes never depend on the machine or
//! the worker count.

use euc_asset_pipeline::decode_cooked_mesh;
use euc_ddc::{CacheKey, CookCtx, CookStep, StepInputs, StepRunner};
use euc_lighting::mesh_sdf::{
    MeshSdf, MAX_MESH_SDF_BAND, MAX_MESH_SDF_BRICKS, MESH_SDF_BOUND_MASK, MESH_SDF_BRICK,
    MESH_SDF_BRICK_CELLS, MESH_SDF_BRICK_SAMPLES, MESH_SDF_EMPTY, MESH_SDF_INSIDE,
};

use crate::scene::{Reader, Writer, MAX_TRIANGLES, V3};
use crate::trace::{self, Bvh, Rng};
use crate::BakeError;

/// The name of the mesh distance field step in cache keys and cook reports.
pub const MESH_SDF_STEP: &str = "euc.lighting.mesh_sdf";
/// The step's version: bump it whenever the same inputs would give different bytes.
pub const MESH_SDF_STEP_VERSION: u32 = 1;
/// Most samples along a field's longest side.
pub const MAX_MESH_SDF_RESOLUTION: u32 = 256;
/// Rays in a sign vote.
pub const SIGN_RAYS: u32 = 32;

const SETTINGS_MAGIC: [u8; 4] = *b"MSDS";
const SETTINGS_VERSION: u16 = 1;
/// Picks the sign vote's directions; part of the step's version, never an input.
const SIGN_SEED: u32 = 0x5D_F0_08;
/// Half the diagonal of a unit cube: no point of a cell is further than this from a corner.
const HALF_CELL_DIAGONAL: f32 = 0.866_025_4;

/// How a mesh's distance field is made. Part of the step's key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshSdfSettings {
    /// Samples per metre (mesh unit) along the mesh's longest side, before the clamp.
    pub voxels_per_m: f32,
    /// Fewest and most cells along the longest side of the mesh's bounds.
    pub min_resolution: u32,
    pub max_resolution: u32,
    /// The distance an `R8_SNORM` 1 stands for, in voxels; bricks further than this from the
    /// surface are not stored. At least 1.
    pub band_voxels: f32,
    /// An unsigned field, for meshes with no inside (foliage cards, cloth): no sign vote.
    pub two_sided: bool,
    /// A sample is inside when more than this share of its sign rays first hit a back face.
    pub inside_fraction: f32,
}

impl Default for MeshSdfSettings {
    fn default() -> Self {
        Self {
            voxels_per_m: 8.0,
            min_resolution: 8,
            max_resolution: 64,
            band_voxels: 4.0,
            two_sided: false,
            inside_fraction: 0.25,
        }
    }
}

impl MeshSdfSettings {
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: &str| Err(BakeError::BadSettings(why.into()));
        if !(self.voxels_per_m.is_finite() && self.voxels_per_m > 0.0) {
            return bad("voxels_per_m must be finite and above 0");
        }
        if self.min_resolution < 1
            || self.min_resolution > self.max_resolution
            || self.max_resolution > MAX_MESH_SDF_RESOLUTION
        {
            return bad("the resolution must satisfy 1 <= min <= max <= 256");
        }
        if !(1.0..=MAX_MESH_SDF_BAND).contains(&self.band_voxels) {
            return bad("band_voxels must be in 1..=32");
        }
        if !(self.inside_fraction > 0.0 && self.inside_fraction < 1.0) {
            return bad("inside_fraction must be between 0 and 1");
        }
        Ok(())
    }

    /// The settings in the `MSDS` format, little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(&SETTINGS_MAGIC);
        w.0.extend_from_slice(&SETTINGS_VERSION.to_le_bytes());
        w.f32(self.voxels_per_m);
        w.u32(self.min_resolution);
        w.u32(self.max_resolution);
        w.f32(self.band_voxels);
        w.0.push(u8::from(self.two_sided));
        w.f32(self.inside_fraction);
        w.0
    }

    /// Reads [`MeshSdfSettings::encode`]; refuses damaged, truncated or trailing bytes and
    /// settings [`MeshSdfSettings::check`] refuses.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let bad = || BakeError::BadSettings("not mesh distance field settings".into());
        let mut r = Reader { bytes, at: 0 };
        if r.array::<4>()? != SETTINGS_MAGIC || r.array::<2>()? != SETTINGS_VERSION.to_le_bytes() {
            return Err(bad());
        }
        let voxels_per_m = r.f32()?;
        let min_resolution = r.u32()?;
        let max_resolution = r.u32()?;
        let band_voxels = r.f32()?;
        let two_sided = match r.array::<1>()?[0] {
            0 => false,
            1 => true,
            _ => return Err(bad()),
        };
        let inside_fraction = r.f32()?;
        if r.at != bytes.len() {
            return Err(bad());
        }
        let s = Self {
            voxels_per_m,
            min_resolution,
            max_resolution,
            band_voxels,
            two_sided,
            inside_fraction,
        };
        s.check()?;
        Ok(s)
    }
}

/// What a brick bakes to.
#[derive(Clone, Debug, PartialEq)]
enum Brick {
    /// No sample within the band: the side and the bound, in whole voxels.
    Empty {
        inside: bool,
        bound: u32,
    },
    Stored(Vec<i8>),
}

/// Everything a brick's bake reads: the triangles, their BVH, the lattice and the vote's rays.
struct Plan {
    triangles: Vec<[V3; 3]>,
    bvh: Bvh,
    rays: Vec<V3>,
    settings: MeshSdfSettings,
    mesh_min: V3,
    mesh_max: V3,
    lattice_min: V3,
    voxel: f32,
    bricks: [u32; 3],
}

impl Plan {
    fn new(
        positions: &[[f32; 3]],
        indices: &[u32],
        settings: &MeshSdfSettings,
    ) -> Result<Self, BakeError> {
        settings.check()?;
        let bad = |why: String| Err(BakeError::BadMesh(why));
        if indices.is_empty() || !indices.len().is_multiple_of(3) {
            return bad("a distance field needs a triangle list with a triangle in it".into());
        }
        if indices.len() / 3 > MAX_TRIANGLES as usize {
            return bad(format!("at most {MAX_TRIANGLES} triangles"));
        }
        if positions.iter().flatten().any(|v| !v.is_finite()) {
            return bad("a position is not finite".into());
        }
        let mut triangles = Vec::with_capacity(indices.len() / 3);
        for t in indices.as_chunks::<3>().0 {
            let mut tri = [[0.0f32; 3]; 3];
            for (corner, i) in tri.iter_mut().zip(t) {
                *corner = *positions
                    .get(*i as usize)
                    .ok_or_else(|| BakeError::BadMesh("an index is out of range".into()))?;
            }
            triangles.push(tri);
        }
        if triangles.iter().all(|t| trace::area(t) <= 0.0) {
            return bad("the mesh has no area".into());
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in triangles.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let side = (0..3).fold(0.0f32, |s, k| s.max(hi[k] - lo[k]));
        let resolution = (side * settings.voxels_per_m).ceil().clamp(
            settings.min_resolution as f32,
            settings.max_resolution as f32,
        );
        let voxel = side / resolution;
        if !(voxel.is_finite() && voxel > 0.0) {
            return bad("the mesh's bounds are too small or too large for a field".into());
        }
        let margin = (settings.band_voxels + 1.0) * voxel;
        let lattice_min = [0, 1, 2].map(|k| lo[k] - margin);
        let cells_per_brick = MESH_SDF_BRICK_CELLS as f32;
        let bricks = [0, 1, 2].map(|k| {
            let cells = ((hi[k] - lo[k] + 2.0 * margin) / voxel).ceil();
            ((cells / cells_per_brick).ceil() as u32).max(1)
        });
        if bricks.iter().map(|b| u64::from(*b)).product::<u64>() > u64::from(MAX_MESH_SDF_BRICKS) {
            return bad("the field's brick grid is over the cap".into());
        }
        let rays = (0..SIGN_RAYS)
            .map(|i| Rng::new(0, i, SIGN_SEED).sphere())
            .collect();
        Ok(Self {
            bvh: Bvh::build(&triangles),
            triangles,
            rays,
            settings: *settings,
            mesh_min: lo,
            mesh_max: hi,
            lattice_min,
            voxel,
            bricks,
        })
    }

    fn count(&self) -> u32 {
        self.bricks.iter().product()
    }

    /// The lattice point `(i, j, k)` in mesh space; fractional for brick centres.
    fn point(&self, at: [f32; 3]) -> V3 {
        [0, 1, 2].map(|k| self.lattice_min[k] + at[k] * self.voxel)
    }

    /// The unsigned distance from `p` to the mesh, no further than `max` (returned as `max`).
    fn distance(&self, p: V3, max: f32) -> f32 {
        match self.bvh.closest(&self.triangles, p, max * max) {
            Some((d2, _)) => d2.sqrt().min(max),
            None => max,
        }
    }

    /// Whether `p` is inside: more than `inside_fraction` of the vote's rays hit a back face.
    fn inside(&self, p: V3) -> bool {
        if self.settings.two_sided {
            return false;
        }
        let back = self
            .rays
            .iter()
            .filter(|dir| {
                self.bvh
                    .intersect(&self.triangles, p, **dir, f32::MAX)
                    .is_some_and(|(_, t)| {
                        trace::dot(**dir, trace::normal(&self.triangles[t as usize])) > 0.0
                    })
            })
            .count();
        back as f32 > self.settings.inside_fraction * SIGN_RAYS as f32
    }

    fn brick(&self, slot: u32) -> Brick {
        let [bx, by, _] = self.bricks;
        let b = [slot % bx, slot / bx % by, slot / (bx * by)];
        let cells = MESH_SDF_BRICK_CELLS as f32;
        let first = b.map(|v| (v * MESH_SDF_BRICK_CELLS) as f32);
        let band = self.settings.band_voxels * self.voxel;
        // No point of the brick is nearer the surface than its centre less its half diagonal.
        let centre = self.point(first.map(|f| f + 0.5 * cells));
        let half_diagonal = cells * HALF_CELL_DIAGONAL * self.voxel;
        let dc = self.distance(centre, f32::MAX);
        if dc - half_diagonal >= band {
            return Brick::Empty {
                inside: self.inside(centre),
                bound: whole_voxels((dc - half_diagonal) / self.voxel),
            };
        }
        let n = MESH_SDF_BRICK;
        let mut samples = Vec::with_capacity(MESH_SDF_BRICK_SAMPLES);
        let mut near = false;
        let mut inside = 0usize;
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    let p = self.point([
                        first[0] + x as f32,
                        first[1] + y as f32,
                        first[2] + z as f32,
                    ]);
                    let d = self.distance(p, band);
                    near |= d < band;
                    let signed = if self.inside(p) {
                        inside += 1;
                        -d
                    } else {
                        d
                    };
                    samples.push(quantise(signed / band));
                }
            }
        }
        if near {
            Brick::Stored(samples)
        } else {
            // Every point of the brick is within half a cell diagonal of a sample at least a
            // band away.
            Brick::Empty {
                inside: inside * 2 > MESH_SDF_BRICK_SAMPLES,
                bound: whole_voxels(self.settings.band_voxels - HALF_CELL_DIAGONAL),
            }
        }
    }

    fn assemble(&self, bricks: Vec<Brick>) -> MeshSdf {
        let mut index = Vec::with_capacity(bricks.len());
        let mut data = Vec::new();
        let mut stored = 0u32;
        for brick in bricks {
            match brick {
                Brick::Empty { inside, bound } => {
                    index.push(MESH_SDF_EMPTY | if inside { MESH_SDF_INSIDE } else { 0 } | bound)
                }
                Brick::Stored(samples) => {
                    index.push(stored);
                    stored += 1;
                    data.extend(samples);
                }
            }
        }
        MeshSdf {
            mesh_min: self.mesh_min,
            mesh_max: self.mesh_max,
            lattice_min: self.lattice_min,
            voxel: self.voxel,
            band_voxels: self.settings.band_voxels,
            two_sided: self.settings.two_sided,
            bricks: self.bricks,
            index,
            data,
        }
    }
}

/// A distance in voxels rounded down to the bound an empty entry holds.
fn whole_voxels(v: f32) -> u32 {
    (v.max(0.0).floor() as u32).min(MESH_SDF_BOUND_MASK)
}

/// A distance over the band to `R8_SNORM`.
fn quantise(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

/// Bakes the distance field of a triangle list on this thread. The same as the cook step's
/// field, bit for bit.
pub fn bake_mesh_sdf(
    positions: &[[f32; 3]],
    indices: &[u32],
    settings: &MeshSdfSettings,
) -> Result<MeshSdf, BakeError> {
    let plan = Plan::new(positions, indices, settings)?;
    let bricks = (0..plan.count()).map(|b| plan.brick(b)).collect();
    Ok(plan.assemble(bricks))
}

/// The mesh distance field cook step: `mesh` (a cooked mesh, `MSH2`; only its positions and
/// triangles are read) and `sdf` ([`MeshSdfSettings::encode`]) in, `MeshSdf::to_bytes` out.
#[derive(Clone, Copy, Debug, Default)]
pub struct MeshSdfStep;

impl CookStep for MeshSdfStep {
    fn name(&self) -> &'static str {
        MESH_SDF_STEP
    }

    fn version(&self) -> u32 {
        MESH_SDF_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let mesh = decode_cooked_mesh(ctx.input("mesh")?).map_err(|e| e.to_string())?;
        let settings = MeshSdfSettings::decode(ctx.input("sdf")?).map_err(|e| e.to_string())?;
        let plan =
            Plan::new(&mesh.positions, &mesh.indices, &settings).map_err(|e| e.to_string())?;
        let slots: Vec<u32> = (0..plan.count()).collect();
        let bricks = ctx.par_map(&slots, |b| plan.brick(*b));
        let sdf = plan.assemble(bricks);
        if sdf.brick_count() == 0 {
            ctx.warn("no brick of the field is within the band of the surface");
        }
        Ok(sdf.to_bytes())
    }
}

/// A mesh distance field from the cache or the step.
#[derive(Clone, Debug)]
pub struct MeshSdfCook {
    pub sdf: MeshSdf,
    /// The field in the `MSDF` format, as the cache holds it.
    pub bytes: Vec<u8>,
    pub key: CacheKey,
    pub cache_hit: bool,
    /// `Some(true)` when the double-cook sample made the field again and found the same bytes.
    pub verified: Option<bool>,
}

/// Makes mesh distance fields through the derived-data cache.
#[derive(Clone, Copy)]
pub struct MeshSdfBaker<'a> {
    /// The cook's step runner (`Cooker::step_runner`).
    pub runner: &'a StepRunner,
}

impl MeshSdfBaker<'_> {
    /// The field of `mesh` (cooked bytes): from the cache when it holds it, made otherwise.
    pub fn bake(&self, mesh: &[u8], settings: &MeshSdfSettings) -> Result<MeshSdfCook, BakeError> {
        settings.check()?;
        let settings_bytes = settings.encode();
        let inputs = StepInputs::new()
            .with("mesh", mesh)
            .with("sdf", &settings_bytes);
        let out = self.runner.run(&MeshSdfStep, &inputs)?;
        let sdf = MeshSdf::from_bytes(&out.bytes)?;
        Ok(MeshSdfCook {
            sdf,
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            verified: out.verified,
        })
    }

    /// The key the field is cached under.
    pub fn key(&self, mesh: &[u8], settings: &MeshSdfSettings) -> CacheKey {
        let settings_bytes = settings.encode();
        self.runner.key(
            &MeshSdfStep,
            &StepInputs::new()
                .with("mesh", mesh)
                .with("sdf", &settings_bytes),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::{closest_on_triangle, point_triangle_d2};

    fn pcg_points(n: u32) -> Vec<V3> {
        (0..n)
            .map(|i| {
                let mut r = Rng::new(i, 7, 3);
                [0, 1, 2].map(|_| r.next() * 4.0 - 2.0)
            })
            .collect()
    }

    /// The nearest point of a triangle by brute force: a dense barycentric grid.
    fn brute_d2(p: V3, tri: &[V3; 3]) -> f32 {
        let n = 200;
        let mut best = f32::MAX;
        for i in 0..=n {
            for j in 0..=n - i {
                let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
                let q = trace::add(
                    tri[0],
                    trace::add(
                        trace::scale(trace::sub(tri[1], tri[0]), u),
                        trace::scale(trace::sub(tri[2], tri[0]), v),
                    ),
                );
                let d = trace::sub(p, q);
                best = best.min(trace::dot(d, d));
            }
        }
        best
    }

    #[test]
    fn point_triangle_distance_matches_brute_force() {
        let tris = [
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [[0.3, -0.2, 0.5], [-0.7, 0.4, 0.1], [0.2, 0.9, -0.6]],
            // Degenerate: a sliver and a point.
            [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [2.0, 2.0, 2.0]],
            [[0.5, 0.5, 0.5]; 3],
        ];
        for tri in &tris {
            for p in pcg_points(200) {
                let exact = point_triangle_d2(p, tri);
                let brute = brute_d2(p, tri);
                // The grid is 1/200 of the triangle: its answer is never below the exact one
                // and never far above it.
                assert!(exact <= brute + 1e-5, "{p:?} {tri:?}: {exact} > {brute}");
                assert!(brute.sqrt() - exact.sqrt() < 0.02, "{p:?} {tri:?}");
                // The closest point is on the triangle's plane span.
                let q = closest_on_triangle(p, tri);
                assert!(q.iter().all(|v| v.is_finite()));
            }
        }
    }

    #[test]
    fn the_closest_walk_matches_brute_force() {
        let mut tris = Vec::new();
        for i in 0..300u32 {
            let mut r = Rng::new(i, 1, 9);
            let a = [0, 1, 2].map(|_| r.next() * 6.0 - 3.0);
            let tri = [0, 1, 2].map(|_| [0, 1, 2].map(|k| a[k] + r.next() * 0.5));
            tris.push(tri);
        }
        let bvh = Bvh::build(&tris);
        for p in pcg_points(300) {
            let p = p.map(|v| v * 2.0);
            let brute = tris
                .iter()
                .enumerate()
                .map(|(i, t)| (point_triangle_d2(p, t), i as u32))
                .fold((f32::MAX, u32::MAX), |b, c| if c.0 < b.0 { c } else { b });
            assert_eq!(bvh.closest(&tris, p, f32::MAX), Some(brute));
            // A cap below the answer finds nothing.
            assert_eq!(bvh.closest(&tris, p, brute.0 * 0.5), None);
        }
    }

    #[test]
    fn an_empty_bricks_bound_holds_everywhere_in_it() {
        // A small tetrahedron in a large lattice, so most bricks are empty by their centre.
        let positions = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        let indices = [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3];
        let settings = MeshSdfSettings {
            min_resolution: 4,
            max_resolution: 4,
            band_voxels: 1.0,
            ..MeshSdfSettings::default()
        };
        let plan = Plan::new(&positions, &indices, &settings).unwrap();
        let sdf = plan.assemble((0..plan.count()).map(|b| plan.brick(b)).collect());
        let mut empties = 0;
        for (slot, e) in sdf.index.iter().enumerate() {
            if e & MESH_SDF_EMPTY == 0 {
                continue;
            }
            empties += 1;
            let bound = (e & MESH_SDF_BOUND_MASK) as f32 * sdf.voxel;
            let slot = slot as u32;
            let [bx, by, _] = sdf.bricks;
            let b = [slot % bx, slot / bx % by, slot / (bx * by)];
            for i in 0..=14 {
                for j in 0..=14 {
                    for k in 0..=14 {
                        let at = [i, j, k].map(|v| v as f32 * 0.5);
                        let p = plan.point([0, 1, 2].map(|a| (b[a] * 7) as f32 + at[a]));
                        let d = plan.distance(p, f32::MAX);
                        assert!(d >= bound, "slot {slot}: {d} < {bound}");
                    }
                }
            }
        }
        assert!(empties > 0);
    }
}
