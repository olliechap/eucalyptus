//! Surface card placement as a cook step (LGT-29): `euc.lighting.surface_cards` makes a
//! [`MeshCards`] (`MCRD`, the format `euc_lighting` reads) from a cooked mesh.
//!
//! Each triangle goes to the signed axis its normal is nearest; an axis whose triangles hold
//! enough of the surface gets a card, the tight box of those triangles, with a power-of-two
//! resolution from the box's two other sides. A validator then measures the card coverage the
//! spec's risk asks for: area-weighted, stratified samples on the surface, each seen when its
//! face looks toward a card, it lies in that card's box, and a ray from it along the card's axis
//! leaves the box without hitting a triangle. A mesh whose coverage is under
//! [`SurfaceCardSettings::min_coverage`] is marked for SDF hit lighting.
//!
//! The same determinism as the probe bake and the distance field (see `trace.rs`): correctly
//! rounded `f32` arithmetic only, samples in fixed chunks counted in integers, so the bytes never
//! depend on the machine or the worker count.

use euc_asset_pipeline::decode_cooked_mesh;
use euc_ddc::{CacheKey, CookCtx, CookStep, StepInputs, StepRunner};
use euc_lighting::mesh_cards::{
    CardAxis, MeshCard, MeshCards, MAX_CARD_RESOLUTION_LOG2, MAX_MESH_CARDS,
};

use crate::scene::{Reader, Writer, V3};
use crate::trace::{self, Bvh, Rng, EPSILON};
use crate::BakeError;

/// The name of the surface card step in cache keys and cook reports.
pub const SURFACE_CARD_STEP: &str = "euc.lighting.surface_cards";
/// The step's version: bump it whenever the same inputs would give different bytes.
pub const SURFACE_CARD_STEP_VERSION: u32 = 1;
/// Most coverage samples a mesh.
pub const MAX_COVERAGE_SAMPLES: u32 = 1 << 20;

const SETTINGS_MAGIC: [u8; 4] = *b"MCDS";
const SETTINGS_VERSION: u16 = 1;
/// Picks the samples' barycentric points; part of the step's version, never an input.
const SAMPLE_SEED: u32 = 0xCA_2D_29;
/// Samples a worker takes at once.
const CHUNK: u32 = 256;

/// How a mesh's surface cards are placed and checked. Part of the step's key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceCardSettings {
    /// Texels per metre (mesh unit) along a card's sides, before the power-of-two round and
    /// the clamp.
    pub texels_per_m: f32,
    /// Fewest and most texels along a card's side, as powers of two.
    pub min_resolution_log2: u8,
    pub max_resolution_log2: u8,
    /// An axis whose triangles hold less than this share of the surface gets no card.
    pub min_card_area: f32,
    /// A card sees a face only when the cosine between the face's normal and the card's axis is
    /// above this: grazing faces get too few texels to count as covered.
    pub min_facing: f32,
    /// Both faces of every triangle are surface (foliage cards, cloth): a triangle also goes to
    /// the opposite axis, and a sample is seen from either side.
    pub two_sided: bool,
    /// Samples the validator takes over the surface.
    pub coverage_samples: u32,
    /// Under this share of the surface seen, the mesh is marked for SDF hit lighting.
    pub min_coverage: f32,
}

impl Default for SurfaceCardSettings {
    fn default() -> Self {
        Self {
            texels_per_m: 16.0,
            min_resolution_log2: 2,
            max_resolution_log2: 7,
            min_card_area: 0.005,
            min_facing: 0.25,
            two_sided: false,
            coverage_samples: 4096,
            min_coverage: 0.8,
        }
    }
}

impl SurfaceCardSettings {
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: &str| Err(BakeError::BadSettings(why.into()));
        if !(self.texels_per_m.is_finite() && self.texels_per_m > 0.0) {
            return bad("texels_per_m must be finite and above 0");
        }
        if self.min_resolution_log2 > self.max_resolution_log2
            || self.max_resolution_log2 > MAX_CARD_RESOLUTION_LOG2
        {
            return bad("the resolution must satisfy min <= max <= 12 (powers of two)");
        }
        if !(0.0..1.0).contains(&self.min_card_area) {
            return bad("min_card_area must be in 0..1");
        }
        if !(0.0..1.0).contains(&self.min_facing) {
            return bad("min_facing must be in 0..1");
        }
        if !(1..=MAX_COVERAGE_SAMPLES).contains(&self.coverage_samples) {
            return bad("coverage_samples must be in 1..=1048576");
        }
        if !(0.0..=1.0).contains(&self.min_coverage) {
            return bad("min_coverage must be in 0..=1");
        }
        Ok(())
    }

    /// The settings in the `MCDS` format, little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(&SETTINGS_MAGIC);
        w.0.extend_from_slice(&SETTINGS_VERSION.to_le_bytes());
        w.f32(self.texels_per_m);
        w.0.push(self.min_resolution_log2);
        w.0.push(self.max_resolution_log2);
        w.f32(self.min_card_area);
        w.f32(self.min_facing);
        w.0.push(u8::from(self.two_sided));
        w.u32(self.coverage_samples);
        w.f32(self.min_coverage);
        w.0
    }

    /// Reads [`SurfaceCardSettings::encode`]; refuses damaged, truncated or trailing bytes and
    /// settings [`SurfaceCardSettings::check`] refuses.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let bad = || BakeError::BadSettings("not surface card settings".into());
        let mut r = Reader { bytes, at: 0 };
        if r.array::<4>()? != SETTINGS_MAGIC || r.array::<2>()? != SETTINGS_VERSION.to_le_bytes() {
            return Err(bad());
        }
        let texels_per_m = r.f32()?;
        let [min_resolution_log2, max_resolution_log2] = r.array::<2>()?;
        let min_card_area = r.f32()?;
        let min_facing = r.f32()?;
        let two_sided = match r.array::<1>()?[0] {
            0 => false,
            1 => true,
            _ => return Err(bad()),
        };
        let coverage_samples = r.u32()?;
        let min_coverage = r.f32()?;
        if r.at != bytes.len() {
            return Err(bad());
        }
        let s = Self {
            texels_per_m,
            min_resolution_log2,
            max_resolution_log2,
            min_card_area,
            min_facing,
            two_sided,
            coverage_samples,
            min_coverage,
        };
        s.check()?;
        Ok(s)
    }
}

/// Everything a sample's check reads: the triangles, their BVH and running areas, the cards.
struct Placement {
    triangles: Vec<[V3; 3]>,
    normals: Vec<V3>,
    /// Running sum of the triangles' areas, triangle `i` included.
    running: Vec<f32>,
    total: f32,
    bvh: Bvh,
    settings: SurfaceCardSettings,
    mesh_min: V3,
    mesh_max: V3,
    /// How far outside a card's box a sample may sit, for rounding: a millionth of the mesh's
    /// diagonal.
    slack: f32,
    cards: Vec<MeshCard>,
}

impl Placement {
    fn new(
        positions: &[[f32; 3]],
        indices: &[u32],
        settings: &SurfaceCardSettings,
    ) -> Result<Self, BakeError> {
        settings.check()?;
        let triangles = trace::triangle_list(positions, indices)?;
        let areas: Vec<f32> = triangles.iter().map(trace::area).collect();
        let normals: Vec<V3> = triangles
            .iter()
            .zip(&areas)
            .map(|(t, a)| if *a > 0.0 { trace::normal(t) } else { [0.0; 3] })
            .collect();
        let mut running = Vec::with_capacity(areas.len());
        let mut total = 0.0f32;
        for a in &areas {
            total += *a;
            running.push(total);
        }
        if !(total > 0.0 && total.is_finite()) {
            return Err(BakeError::BadMesh("the mesh has no area".into()));
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in triangles.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }

        // Each triangle to the axis its normal is nearest; ties to the lower axis.
        let mut area = [0.0f32; MAX_MESH_CARDS];
        let mut boxes = [([f32::MAX; 3], [f32::MIN; 3]); MAX_MESH_CARDS];
        for ((tri, n), a) in triangles.iter().zip(&normals).zip(&areas) {
            if *a <= 0.0 {
                continue;
            }
            let mut best = 0usize;
            let mut best_dot = f32::MIN;
            for axis in CardAxis::ALL {
                let d = trace::dot(*n, axis.dir());
                if d > best_dot {
                    best = axis.index();
                    best_dot = d;
                }
            }
            let sides: &[usize] = if settings.two_sided {
                &[best, best ^ 1]
            } else {
                &[best]
            };
            for s in sides {
                area[*s] += *a;
                let (bmin, bmax) = &mut boxes[*s];
                for p in tri {
                    for k in 0..3 {
                        bmin[k] = bmin[k].min(p[k]);
                        bmax[k] = bmax[k].max(p[k]);
                    }
                }
            }
        }
        let cards = CardAxis::ALL
            .into_iter()
            .filter(|a| {
                let share = area[a.index()];
                share > 0.0 && share >= settings.min_card_area * total
            })
            .map(|axis| {
                let (obb_min, obb_max) = boxes[axis.index()];
                let (u, v) = axis.uv_axes();
                let side = |k: usize| resolution_log2(obb_max[k] - obb_min[k], settings);
                MeshCard {
                    axis,
                    obb_min,
                    obb_max,
                    resolution_log2: [side(u), side(v)],
                }
            })
            .collect();
        let d = trace::sub(hi, lo);
        Ok(Self {
            bvh: Bvh::build(&triangles),
            triangles,
            normals,
            running,
            total,
            settings: *settings,
            mesh_min: lo,
            mesh_max: hi,
            slack: trace::dot(d, d).sqrt() * 1e-6,
            cards,
        })
    }

    /// Whether coverage sample `i` is seen by some card.
    fn seen(&self, i: u32) -> bool {
        let n = self.settings.coverage_samples;
        let at = (i as f32 + 0.5) / n as f32 * self.total;
        // The first triangle whose running area passes `at`: never one without area.
        let t = self
            .running
            .partition_point(|r| *r <= at)
            .min(self.triangles.len() - 1);
        let tri = &self.triangles[t];
        let mut rng = Rng::new(i, 0, SAMPLE_SEED);
        let (mut u, mut v) = (rng.next(), rng.next());
        if u + v > 1.0 {
            (u, v) = (1.0 - u, 1.0 - v);
        }
        let p = trace::add(
            tri[0],
            trace::add(
                trace::scale(trace::sub(tri[1], tri[0]), u),
                trace::scale(trace::sub(tri[2], tri[0]), v),
            ),
        );
        let normal = self.normals[t];
        self.cards
            .iter()
            .any(|card| self.card_sees(card, p, normal))
    }

    fn card_sees(&self, card: &MeshCard, p: V3, normal: V3) -> bool {
        let dir = card.axis.dir();
        let facing = trace::dot(normal, dir);
        let facing = if self.settings.two_sided {
            facing.abs()
        } else {
            facing
        };
        if facing <= self.settings.min_facing {
            return false;
        }
        let s = self.slack;
        if (0..3).any(|k| p[k] < card.obb_min[k] - s || p[k] > card.obb_max[k] + s) {
            return false;
        }
        let k = card.axis.component();
        let to_face = if card.axis.positive() {
            card.obb_max[k] - p[k]
        } else {
            p[k] - card.obb_min[k]
        };
        // A surface on the box's face itself still hides what is behind it.
        self.bvh
            .intersect(&self.triangles, p, dir, to_face.max(0.0) + EPSILON)
            .is_none()
    }

    fn chunks(&self) -> Vec<u32> {
        (0..self.settings.coverage_samples.div_ceil(CHUNK)).collect()
    }

    /// Samples of chunk `c` that some card sees.
    fn chunk(&self, c: u32) -> u32 {
        let end = ((c + 1) * CHUNK).min(self.settings.coverage_samples);
        (c * CHUNK..end).filter(|i| self.seen(*i)).count() as u32
    }

    fn assemble(self, seen: u32) -> MeshCards {
        let coverage = seen as f32 / self.settings.coverage_samples as f32;
        MeshCards {
            mesh_min: self.mesh_min,
            mesh_max: self.mesh_max,
            coverage,
            sdf_fallback: coverage < self.settings.min_coverage,
            cards: self.cards,
        }
    }
}

/// The power of two of texels along a card side of length `side`: the smallest at least
/// `ceil(side × texels_per_m)`, clamped. By doubling, not `log2`.
fn resolution_log2(side: f32, settings: &SurfaceCardSettings) -> u8 {
    // Saturates for huge sides, which the clamp catches.
    let texels = (side * settings.texels_per_m).ceil() as u64;
    let mut l = settings.min_resolution_log2;
    while l < settings.max_resolution_log2 && (1u64 << l) < texels {
        l += 1;
    }
    l
}

/// Places the surface cards of a triangle list and measures their coverage on this thread. The
/// same as the cook step's cards, bit for bit.
pub fn place_surface_cards(
    positions: &[[f32; 3]],
    indices: &[u32],
    settings: &SurfaceCardSettings,
) -> Result<MeshCards, BakeError> {
    let placement = Placement::new(positions, indices, settings)?;
    let seen = placement
        .chunks()
        .into_iter()
        .map(|c| placement.chunk(c))
        .sum();
    Ok(placement.assemble(seen))
}

/// The surface card cook step: `mesh` (a cooked mesh, `MSH2`; only its positions and triangles
/// are read) and `cards` ([`SurfaceCardSettings::encode`]) in, `MeshCards::to_bytes` out.
#[derive(Clone, Copy, Debug, Default)]
pub struct SurfaceCardStep;

impl CookStep for SurfaceCardStep {
    fn name(&self) -> &'static str {
        SURFACE_CARD_STEP
    }

    fn version(&self) -> u32 {
        SURFACE_CARD_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let mesh = decode_cooked_mesh(ctx.input("mesh")?).map_err(|e| e.to_string())?;
        let settings =
            SurfaceCardSettings::decode(ctx.input("cards")?).map_err(|e| e.to_string())?;
        let placement =
            Placement::new(&mesh.positions, &mesh.indices, &settings).map_err(|e| e.to_string())?;
        let seen = ctx
            .par_map(&placement.chunks(), |c| placement.chunk(*c))
            .into_iter()
            .sum();
        let cards = placement.assemble(seen);
        if cards.sdf_fallback {
            ctx.warn(format!(
                "the surface cards see {:.1}% of the surface, under the {:.1}% minimum: \
                 its hits are lit from the distance field",
                cards.coverage * 100.0,
                settings.min_coverage * 100.0
            ));
        }
        Ok(cards.to_bytes())
    }
}

/// Surface cards from the cache or the step.
#[derive(Clone, Debug)]
pub struct SurfaceCardCook {
    pub cards: MeshCards,
    /// The cards in the `MCRD` format, as the cache holds them.
    pub bytes: Vec<u8>,
    pub key: CacheKey,
    pub cache_hit: bool,
    /// `Some(true)` when the double-cook sample placed the cards again and found the same bytes.
    pub verified: Option<bool>,
}

/// Places surface cards through the derived-data cache.
#[derive(Clone, Copy)]
pub struct SurfaceCardBaker<'a> {
    /// The cook's step runner (`Cooker::step_runner`).
    pub runner: &'a StepRunner,
}

impl SurfaceCardBaker<'_> {
    /// The cards of `mesh` (cooked bytes): from the cache when it holds them, placed otherwise.
    pub fn bake(
        &self,
        mesh: &[u8],
        settings: &SurfaceCardSettings,
    ) -> Result<SurfaceCardCook, BakeError> {
        settings.check()?;
        let settings_bytes = settings.encode();
        let inputs = StepInputs::new()
            .with("mesh", mesh)
            .with("cards", &settings_bytes);
        let out = self.runner.run(&SurfaceCardStep, &inputs)?;
        let cards = MeshCards::from_bytes(&out.bytes)?;
        Ok(SurfaceCardCook {
            cards,
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            verified: out.verified,
        })
    }

    /// The key the cards are cached under.
    pub fn key(&self, mesh: &[u8], settings: &SurfaceCardSettings) -> CacheKey {
        let settings_bytes = settings.encode();
        self.runner.key(
            &SurfaceCardStep,
            &StepInputs::new()
                .with("mesh", mesh)
                .with("cards", &settings_bytes),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolutions_round_up_to_powers_of_two_and_clamp() {
        let s = SurfaceCardSettings::default();
        // 16 texels a metre, 4 to 128 texels.
        for (side, log2) in [
            (0.0, 2),
            (0.1, 2),
            (0.25, 2),
            (0.26, 3),
            (1.0, 4),
            (1.01, 5),
            (8.0, 7),
            (1e30, 7),
            (f32::INFINITY, 7),
        ] {
            assert_eq!(resolution_log2(side, &s), log2, "{side}");
        }
    }

    #[test]
    fn every_sample_lands_on_a_triangle_with_area() {
        // A degenerate triangle between two real ones gets no sample.
        let positions = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
        ];
        let indices = [0, 1, 2, 3, 4, 5, 1, 0, 2];
        let p = Placement::new(&positions, &indices, &SurfaceCardSettings::default()).unwrap();
        for i in 0..p.settings.coverage_samples {
            let at = (i as f32 + 0.5) / p.settings.coverage_samples as f32 * p.total;
            let t = p.running.partition_point(|r| *r <= at).min(2);
            assert_ne!(t, 1);
        }
    }
}
