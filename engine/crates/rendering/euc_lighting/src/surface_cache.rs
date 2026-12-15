//! The surface cache of SDF GI (LGT-09): every registered mesh instance's surface cards
//! (LGT-29) hold a rectangle of a card atlas sized from a memory budget, with the material
//! attributes captured once, and each frame, within an update budget in texels, the most needed
//! cards are relit: direct light from the sun and the local lights, each shadowed by a ray
//! through the mesh distance fields (LGT-08), and one bounce of indirect light from rays through
//! the same fields that read the radiance the cards they hit had last frame, or the sky where
//! they miss. The radiance atlas is what the radiance cache (LGT-39) and hit lighting read.
//!
//! This module is the CPU side: the capture, the atlas allocator, residency and the schedule
//! (a [`FramePlan`] a frame), and [`CpuSurfaceCache`], the twin of the GPU update in
//! `surface_cache_gpu.rs`. Both do the same arithmetic in the same order: no transcendental
//! functions, the bounce directions a fixed table, the field read by [`MeshSdf::sample`]'s rule.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::{MaterialId, MeshHandle};

use crate::components::{LightDesc, LightKind};
use crate::feature::SunState;
use crate::lights::GpuLight;
use crate::mesh_cards::{CardAxis, MeshCard, MeshCards};
use crate::mesh_sdf::MeshSdf;
use crate::radiance_cache::CpuRadianceCache;
use crate::sdf_clipmap::{
    ClipLevel, ClipSource, ClipView, ClipmapSettings, SdfClipmap, Traced, WorldBounds,
    CLIPMAP_LEVELS,
};
use crate::settings::LightingSettings;
use crate::LightingError;

/// Texels a side of an update tile: a workgroup of the GPU passes.
pub const SURFACE_CACHE_TILE: u32 = 8;
/// Bytes a texel of the atlas holds over every layer: albedo `Rgba8Unorm` (4), normal and depth
/// `Rgba16Float` (8), emissive `Rgba16Float` (8), radiance `Rgba16Float` (8), and direct and
/// indirect irradiance as `vec4<f32>` each (32).
pub const SURFACE_CACHE_BYTES_PER_TEXEL: u64 = 60;
/// The longest shadow or bounce ray, metres: the spec's 200 m, past which the radiance cache
/// answers (LGT-39).
pub const SURFACE_CACHE_TRACE_M: f32 = 200.0;
/// Most instances the cache holds.
pub const MAX_GI_INSTANCES: usize = 4096;
/// Size of the fixed set of cosine-weighted bounce directions.
pub const BOUNCE_DIRECTIONS: usize = 64;
/// The smallest card side, texels: residency never halves a card below it.
pub const MIN_CARD_TEXELS: u32 = 4;
/// Most levels a card's resolution is halved by distance and bias together.
pub const MAX_CARD_LEVEL: u32 = 8;
/// Least share of the new estimate a later update of a texel's indirect light takes; it takes
/// more where the estimate moved further than noise does ([`bounce_blend`], LGT-44).
pub const BOUNCE_BLEND: f32 = 0.5;

/// The share of a texel's new indirect estimate an update takes (LGT-44): [`BOUNCE_BLEND`], or
/// the estimate's relative change in luminance `|e − o| / (e + o)` where that is larger, so a
/// light switched on reaches the cards' bounces in a frame or two while a frame's noise (a few
/// tens of percent) is still halved.
pub fn bounce_blend(estimate: [f32; 3], old: [f32; 3]) -> f32 {
    let lum = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let (e, o) = (lum(estimate), lum(old));
    let change = (e - o).abs() / (e + o).max(1e-4);
    change.clamp(BOUNCE_BLEND, 1.0)
}

const PI: f32 = std::f32::consts::PI;

// ----- capture -----

/// The white-sky albedo of the engine BRDF's GGX lobe (`units::brdf_cos`: GGX, height-correlated
/// Smith, Schlick Fresnel) at perceptual roughness `i / 16`, split by Fresnel as
/// `ρ = F0 · A + B`: the lobe's light reflected over the hemisphere under uniform light,
/// averaged over the hemisphere of views. Integrated numerically (importance sampled, 256 views
/// and 65,536 half vectors each); `card_albedo_matches_the_brdf` checks it against the BRDF.
const SPECULAR_ALBEDO_A: [f32; 17] = [
    0.9524, 0.9524, 0.9524, 0.9514, 0.9478, 0.9390, 0.9229, 0.8981, 0.8638, 0.8203, 0.7688, 0.7110,
    0.6492, 0.5857, 0.5229, 0.4627, 0.4064,
];
const SPECULAR_ALBEDO_B: [f32; 17] = [
    0.0476, 0.0475, 0.0465, 0.0439, 0.0396, 0.0343, 0.0287, 0.0234, 0.0187, 0.0147, 0.0115, 0.0090,
    0.0070, 0.0055, 0.0044, 0.0035, 0.0028,
];

/// The tables behind [`specular_albedo`] (`ρ = F0 · A + B` at sixteenths of roughness), for
/// the GPU capture's copy of it (LGT-43).
pub(crate) fn specular_albedo_tables() -> (&'static [f32; 17], &'static [f32; 17]) {
    (&SPECULAR_ALBEDO_A, &SPECULAR_ALBEDO_B)
}

/// The white-sky albedo of the engine BRDF's specular lobe at perceptual `roughness` (clamped
/// to 0..1) and normal-incidence reflectance `f0`, interpolated from a table at sixteenths.
pub fn specular_albedo(roughness: f32, f0: f32) -> f32 {
    let x = roughness.clamp(0.0, 1.0) * 16.0;
    let i = (x as usize).min(15);
    let t = x - i as f32;
    let a = SPECULAR_ALBEDO_A[i] + (SPECULAR_ALBEDO_A[i + 1] - SPECULAR_ALBEDO_A[i]) * t;
    let b = SPECULAR_ALBEDO_B[i] + (SPECULAR_ALBEDO_B[i + 1] - SPECULAR_ALBEDO_B[i]) * t;
    f0 * a + b
}

/// The albedo a card captures for a surface of the engine's BRDF (LGT-44): the light it
/// reflects under diffuse light, its diffuse albedo `base × (1 − metallic)` plus its GGX lobe's
/// white-sky albedo with `F0 = mix(0.04, base, metallic)`, at most 1. The surface cache relights
/// cards as Lambertian, so this keeps the lobe's energy in the bounces (a rough dielectric
/// reflects about 2% to 8% more than its base colour); the view-dependent shape of the lobe is
/// not kept. `base` is linear.
pub fn card_albedo(base: [f32; 3], roughness: f32, metallic: f32) -> [f32; 3] {
    let m = metallic.clamp(0.0, 1.0);
    base.map(|b| {
        let f0 = 0.04 + (b - 0.04) * m;
        (b * (1.0 - m) + specular_albedo(roughness, f0)).clamp(0.0, 1.0)
    })
}

/// One texel of a captured card, in the mesh's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardTexel {
    /// The surface's linear reflectance under diffuse light: for the engine's BRDF the
    /// diffuse albedo and the specular lobe's share, [`card_albedo`].
    pub albedo: [f32; 3],
    /// Emitted radiance, nits.
    pub emissive: [f32; 3],
    /// The surface's unit normal, mesh space.
    pub normal: [f32; 3],
    /// How far into the card's box the surface is, 0 at the card's face, 1 at the far side.
    pub depth: f32,
    /// The texel sees a front face.
    pub valid: bool,
}

impl CardTexel {
    pub const EMPTY: Self = Self {
        albedo: [0.0; 3],
        emissive: [0.0; 3],
        normal: [0.0; 3],
        depth: 0.0,
        valid: false,
    };
}

/// A card's captured attributes at its cooked resolution, `size[0]` along the first of
/// [`CardAxis::uv_axes`], rows along the second.
#[derive(Clone, Debug, PartialEq)]
pub struct CardCapture {
    pub size: [u32; 2],
    pub texels: Vec<CardTexel>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn mul(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        [0.0; 3]
    }
}

/// Captures each card of `cards` from the mesh: one ray a texel centre at the card's cooked
/// resolution, from the card's face inward along its axis; the first triangle hit gives the
/// texel's albedo and emissive (per triangle), its geometric normal and its depth into the box.
/// A texel that hits nothing or a back face is not valid. Triangles are binned by their
/// projected bounds into the card's texel grid, so each ray tests only those over it.
pub fn capture_cards(
    positions: &[[f32; 3]],
    indices: &[u32],
    albedo: &[[f32; 3]],
    emissive: &[[f32; 3]],
    cards: &MeshCards,
) -> Result<Vec<CardCapture>, LightingError> {
    let bad = |m: String| LightingError::BadMeshCards(m);
    if !indices.len().is_multiple_of(3) {
        return Err(bad(format!(
            "{} indices is not whole triangles",
            indices.len()
        )));
    }
    let triangles = indices.len() / 3;
    if albedo.len() != triangles || emissive.len() != triangles {
        return Err(bad(format!(
            "{triangles} triangles with {} albedos and {} emissives",
            albedo.len(),
            emissive.len()
        )));
    }
    if let Some(i) = indices.iter().find(|&&i| i as usize >= positions.len()) {
        return Err(bad(format!("index {i} past {} positions", positions.len())));
    }
    let tri = |t: usize| [0, 1, 2].map(|k| positions[indices[t * 3 + k] as usize]);
    let mut out = Vec::with_capacity(cards.cards.len());
    for card in &cards.cards {
        let [w, h] = card.resolution();
        let k = card.axis.component();
        let (ua, va) = card.axis.uv_axes();
        let (lo, hi) = (card.obb_min, card.obb_max);
        let extent = hi[k] - lo[k];
        let du = (hi[ua] - lo[ua]) / w as f32;
        let dv = (hi[va] - lo[va]) / h as f32;
        // Bin each triangle facing the card into the texels its projection overlaps.
        let mut bins: Vec<Vec<u32>> = vec![Vec::new(); (w * h) as usize];
        for t in 0..triangles {
            let p = tri(t);
            let cell = |c: f32, lo: f32, d: f32, n: u32| {
                if d > 0.0 {
                    (((c - lo) / d).floor().max(0.0) as u32).min(n - 1)
                } else {
                    0
                }
            };
            let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for q in &p {
                u0 = u0.min(q[ua]);
                u1 = u1.max(q[ua]);
                v0 = v0.min(q[va]);
                v1 = v1.max(q[va]);
            }
            if u1 < lo[ua] || u0 > hi[ua] || v1 < lo[va] || v0 > hi[va] {
                continue;
            }
            let (i0, i1) = (cell(u0, lo[ua], du, w), cell(u1, lo[ua], du, w));
            let (j0, j1) = (cell(v0, lo[va], dv, h), cell(v1, lo[va], dv, h));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    bins[(j * w + i) as usize].push(t as u32);
                }
            }
        }
        let dir = card.axis.dir();
        let ray_dir = scale(dir, -1.0);
        let mut texels = Vec::with_capacity((w * h) as usize);
        for j in 0..h {
            for i in 0..w {
                let mut o = [0.0f32; 3];
                o[ua] = lo[ua] + (i as f32 + 0.5) * du;
                o[va] = lo[va] + (j as f32 + 0.5) * dv;
                o[k] = if card.axis.positive() { hi[k] } else { lo[k] };
                let mut best: Option<(f32, u32)> = None;
                for &t in &bins[(j * w + i) as usize] {
                    if let Some(d) = ray_triangle(o, ray_dir, tri(t as usize))
                        && best.is_none_or(|(b, bt)| d < b || (d == b && t < bt))
                    {
                        best = Some((d, t));
                    }
                }
                let texel = match best {
                    Some((d, t)) if extent >= 0.0 => {
                        let p = tri(t as usize);
                        let n = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
                        let depth = if extent > 0.0 {
                            (d / extent).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        CardTexel {
                            albedo: albedo[t as usize],
                            emissive: emissive[t as usize],
                            normal: n,
                            depth,
                            valid: dot(n, dir) > 0.0,
                        }
                    }
                    _ => CardTexel::EMPTY,
                };
                texels.push(texel);
            }
        }
        out.push(CardCapture {
            size: [w, h],
            texels,
        });
    }
    Ok(out)
}

/// [`capture_cards`] with a flat material for each range of `indices` (LGT-43): each triangle
/// takes its part's [`card_albedo`] and emissive. It is the CPU twin of the GPU capture for
/// materials whose outputs are constants, on meshes whose vertex normals are their faces'.
/// Triangles outside every range are refused.
pub fn capture_cards_flat(
    positions: &[[f32; 3]],
    indices: &[u32],
    parts: &[(Range<u32>, CardMaterial)],
    cards: &MeshCards,
) -> Result<Vec<CardCapture>, LightingError> {
    let triangles = indices.len() / 3;
    let mut albedo = Vec::with_capacity(triangles);
    let mut emissive = Vec::with_capacity(triangles);
    for t in 0..triangles {
        let first = (t * 3) as u32;
        let Some((_, m)) = parts.iter().find(|(r, _)| r.contains(&first)) else {
            return Err(LightingError::BadMeshCards(format!(
                "triangle {t} is in no part"
            )));
        };
        albedo.push(card_albedo(m.base_color, m.roughness, m.metallic));
        emissive.push(m.emissive);
    }
    capture_cards(positions, indices, &albedo, &emissive, cards)
}

/// Möller–Trumbore, both faces: the distance along `d` to the triangle, if hit at or past 0.
fn ray_triangle(o: [f32; 3], d: [f32; 3], p: [[f32; 3]; 3]) -> Option<f32> {
    let e1 = sub(p[1], p[0]);
    let e2 = sub(p[2], p[0]);
    let q = cross(d, e2);
    let det = dot(e1, q);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, p[0]);
    let u = dot(s, q) * inv;
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return None;
    }
    let r = cross(s, e1);
    let v = dot(d, r) * inv;
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = dot(e2, r) * inv;
    (t >= -1e-5).then_some(t.max(0.0))
}

/// A capture box-filtered down `level` times (a factor of `2^level` a side): colours, normals
/// and depth averaged over the valid texels of each block (normals renormalised), valid where
/// at least half the block is.
pub fn downsample_capture(capture: &CardCapture, level: u32) -> CardCapture {
    if level == 0 {
        return capture.clone();
    }
    let f = 1u32 << level;
    let [w, h] = capture.size;
    let (nw, nh) = ((w / f).max(1), (h / f).max(1));
    let (fx, fy) = (w / nw, h / nh);
    let mut texels = Vec::with_capacity((nw * nh) as usize);
    for j in 0..nh {
        for i in 0..nw {
            let mut sum = CardTexel::EMPTY;
            let mut count = 0u32;
            for y in 0..fy {
                for x in 0..fx {
                    let t = capture.texels[((j * fy + y) * w + i * fx + x) as usize];
                    if t.valid {
                        sum.albedo = add(sum.albedo, t.albedo);
                        sum.emissive = add(sum.emissive, t.emissive);
                        sum.normal = add(sum.normal, t.normal);
                        sum.depth += t.depth;
                        count += 1;
                    }
                }
            }
            let texel = if count * 2 >= fx * fy && count > 0 {
                let inv = 1.0 / count as f32;
                CardTexel {
                    albedo: scale(sum.albedo, inv),
                    emissive: scale(sum.emissive, inv),
                    normal: normalize(sum.normal),
                    depth: sum.depth * inv,
                    valid: true,
                }
            } else {
                CardTexel::EMPTY
            };
            texels.push(texel);
        }
    }
    CardCapture {
        size: [nw, nh],
        texels,
    }
}

// ----- the atlas -----

/// The card atlas's allocator. Squares come from a quadtree buddy: a free square splits into
/// four, the lowest free address of the smallest fitting size is taken first, and four free
/// siblings merge back. A `w × h` rectangle (powers of two) is a slot of a square of side
/// `max(w, h)` cut into same-shaped slots: partly used squares of a shape are filled lowest
/// address and lowest slot first, and a square whose slots are all free goes back to the
/// quadtree. The layout depends only on the order of allocations and frees.
#[derive(Clone, Debug)]
pub struct CardAtlas {
    size: [u32; 2],
    /// Free squares by side (log2), each set ordered by (y, x).
    free: BTreeMap<u8, std::collections::BTreeSet<(u32, u32)>>,
    /// Squares cut into slots of a shape (log2 of width and height): square (y, x) to a mask
    /// of used slots.
    slabs: BTreeMap<(u8, u8), BTreeMap<(u32, u32), u64>>,
    free_texels: u64,
}

fn log2_exact(v: u32) -> Option<u8> {
    v.is_power_of_two().then(|| v.trailing_zeros() as u8)
}

/// Most slots a square holds: a 64-bit mask, so a rectangle's sides differ by at most 2^6.
const MAX_SLOTS_LOG2: u8 = 6;

impl CardAtlas {
    /// An empty atlas of `size` texels: powers of two, square or twice as wide as high.
    pub fn new(size: [u32; 2]) -> Self {
        let lh = log2_exact(size[1]).expect("power of two");
        assert!(
            size[0] == size[1] || size[0] == 2 * size[1],
            "square or 2:1"
        );
        let mut roots = std::collections::BTreeSet::new();
        let mut x = 0;
        while x < size[0] {
            roots.insert((0, x));
            x += size[1];
        }
        Self {
            size,
            free: BTreeMap::from([(lh, roots)]),
            slabs: BTreeMap::new(),
            free_texels: u64::from(size[0]) * u64::from(size[1]),
        }
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn free_texels(&self) -> u64 {
        self.free_texels
    }

    fn root_log2(&self) -> u8 {
        log2_exact(self.size[1]).expect("power of two")
    }

    fn alloc_square(&mut self, s: u8) -> Option<(u32, u32)> {
        let (&found, _) = self.free.range(s..).find(|(_, set)| !set.is_empty())?;
        let (y, x) = self.free.get_mut(&found)?.pop_first()?;
        let mut side = found;
        while side > s {
            side -= 1;
            let half = 1u32 << side;
            let set = self.free.entry(side).or_default();
            set.insert((y, x + half));
            set.insert((y + half, x));
            set.insert((y + half, x + half));
        }
        Some((y, x))
    }

    fn free_square(&mut self, mut s: u8, mut y: u32, mut x: u32) {
        let root = self.root_log2();
        while s < root {
            let parent = 1u32 << (s + 1);
            let (py, px) = (y & !(parent - 1), x & !(parent - 1));
            let half = 1u32 << s;
            let siblings = [
                (py, px),
                (py, px + half),
                (py + half, px),
                (py + half, px + half),
            ];
            let set = self.free.entry(s).or_default();
            if !siblings.iter().all(|q| *q == (y, x) || set.contains(q)) {
                break;
            }
            for q in siblings {
                set.remove(&q);
            }
            (s, y, x) = (s + 1, py, px);
        }
        self.free.entry(s).or_default().insert((y, x));
    }

    /// A rectangle of `size` (powers of two, sides at most 64 times apart), its top-left
    /// corner, or `None` when there is no room.
    pub fn alloc(&mut self, size: [u32; 2]) -> Option<[u32; 2]> {
        let (lw, lh) = (log2_exact(size[0])?, log2_exact(size[1])?);
        let s = lw.max(lh);
        if s > self.root_log2() || s - lw.min(lh) > MAX_SLOTS_LOG2 {
            return None;
        }
        let slots = 1u32 << (s - lw.min(lh));
        let full = if slots == 64 {
            u64::MAX
        } else {
            (1u64 << slots) - 1
        };
        let slab = self.slabs.entry((lw, lh)).or_default();
        let open = slab
            .iter()
            .find(|(_, used)| **used != full)
            .map(|(k, u)| (*k, *u));
        let ((y, x), used) = match open {
            Some(o) => o,
            None => {
                let at = self.alloc_square(s)?;
                (at, 0)
            }
        };
        let slot = (!used).trailing_zeros();
        self.slabs
            .entry((lw, lh))
            .or_default()
            .insert((y, x), used | 1 << slot);
        self.free_texels -= u64::from(size[0]) * u64::from(size[1]);
        // Slots run along the shorter side's direction: a wide rectangle stacks downwards.
        Some(if lw >= lh {
            [x, y + slot * size[1]]
        } else {
            [x + slot * size[0], y]
        })
    }

    /// Frees a rectangle [`Self::alloc`] returned.
    pub fn free(&mut self, at: [u32; 2], size: [u32; 2]) {
        let (Some(lw), Some(lh)) = (log2_exact(size[0]), log2_exact(size[1])) else {
            return;
        };
        let s = lw.max(lh);
        let mask = (1u32 << s) - 1;
        let (x, y) = (at[0] & !mask, at[1] & !mask);
        let slot = if lw >= lh {
            (at[1] - y) / size[1]
        } else {
            (at[0] - x) / size[0]
        };
        let Some(slab) = self.slabs.get_mut(&(lw, lh)) else {
            return;
        };
        let Some(used) = slab.get_mut(&(y, x)) else {
            return;
        };
        if *used & (1 << slot) == 0 {
            return;
        }
        *used &= !(1 << slot);
        self.free_texels += u64::from(size[0]) * u64::from(size[1]);
        if *used == 0 {
            slab.remove(&(y, x));
            self.free_square(s, y, x);
        }
    }
}

/// Most texels an atlas holds: its direct and indirect irradiance (32 bytes a texel) stay in
/// one storage binding of WebGPU's default 128 MiB.
pub const MAX_ATLAS_TEXELS: u64 = 2048 * 2048;

/// The largest power-of-two atlas (square, or twice as wide as high) whose texels fit
/// `budget_mb` at [`SURFACE_CACHE_BYTES_PER_TEXEL`], at least 256 × 256 and at most
/// [`MAX_ATLAS_TEXELS`].
pub fn atlas_size_for_budget(budget_mb: u32) -> [u32; 2] {
    let texels = u64::from(budget_mb) * 1024 * 1024 / SURFACE_CACHE_BYTES_PER_TEXEL;
    let mut size = [256u32, 256u32];
    loop {
        let next = if size[0] == size[1] {
            [size[0] * 2, size[1]]
        } else {
            [size[0], size[1] * 2]
        };
        let n = u64::from(next[0]) * u64::from(next[1]);
        if n > MAX_ATLAS_TEXELS || n > texels {
            return size;
        }
        size = next;
    }
}

// ----- settings -----

/// What the surface cache reads from settings (`r.gi.surface_cache_*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceCacheSettings {
    /// GPU memory for the atlas, MB (`r.gi.surface_cache_budget`).
    pub budget_mb: u32,
    /// Texels relit a frame (`r.gi.surface_cache_update_texels`).
    pub update_texels: u32,
    /// Times every card's resolution is halved (`r.gi.surface_cache_lod_bias`).
    pub lod_bias: u32,
    /// Bounce rays a texel a frame it is lit (`r.gi.surface_cache_bounce_rays`).
    pub bounce_rays: u32,
    /// Distance at which cards drop to half resolution, doubling a level each time
    /// (`r.gi.surface_cache_lod_distance_m`).
    pub lod_distance_m: f32,
    /// The global distance-field clipmap every ray traces (`r.gi.sdf_clipmap_*`, LGT-39).
    pub clipmap: ClipmapSettings,
}

impl SurfaceCacheSettings {
    pub fn from_lighting(s: &LightingSettings) -> Self {
        Self {
            budget_mb: s.surface_cache_budget_mb,
            update_texels: s.surface_cache_update_texels,
            lod_bias: s.surface_cache_lod_bias,
            bounce_rays: s.surface_cache_bounce_rays,
            lod_distance_m: s.surface_cache_lod_distance_m,
            clipmap: ClipmapSettings {
                resolution: s.sdf_clipmap_resolution,
                voxel_m: s.sdf_clipmap_voxel_m,
                update_cells: s.sdf_clipmap_update_cells,
            },
        }
    }
}

impl Default for SurfaceCacheSettings {
    fn default() -> Self {
        Self::from_lighting(&LightingSettings::default())
    }
}

// ----- the scene -----

/// A mesh the cache can light: its cards, its distance field and the cards' captures, one a
/// card in the cards' order.
#[derive(Clone, Debug)]
pub struct GiMeshDesc {
    pub cards: MeshCards,
    pub sdf: MeshSdf,
    /// The cards' CPU captures (per-triangle colours, [`capture_cards`] or
    /// [`capture_cards_flat`]): what a card holds until its GPU capture is drawn, and always
    /// when `gpu` is `None`.
    pub captures: Vec<CardCapture>,
    /// The mesh as the renderer draws it, to capture the cards through each part's material
    /// graph on the GPU (LGT-43).
    pub gpu: Option<GiMeshGpu>,
}

/// A GI mesh as the renderer draws it (LGT-43): each part, a range of a static mesh's indices
/// in the renderer's [`euc_renderer::MeshPool`] with the renderer material (an instance of the
/// material system) that shades it. The parts may share one mesh or each name a mesh of its own
/// (LGT-52: a cooked scene mesh's parts, as the client already draws them, so the capture needs
/// no second upload). Together they must be the mesh the cards and the field were cooked from,
/// in the same space.
#[derive(Clone, Debug, PartialEq)]
pub struct GiMeshGpu {
    pub parts: Vec<GiMeshPart>,
}

/// One part of a [`GiMeshGpu`]: `indices` of `mesh`'s own index range, shaded by `material`.
#[derive(Clone, Debug, PartialEq)]
pub struct GiMeshPart {
    pub mesh: MeshHandle,
    pub indices: Range<u32>,
    pub material: MaterialId,
}

impl GiMeshGpu {
    /// Parts that are ranges of one mesh's indices.
    pub fn one_mesh(
        mesh: MeshHandle,
        parts: impl IntoIterator<Item = (Range<u32>, MaterialId)>,
    ) -> Self {
        Self {
            parts: parts
                .into_iter()
                .map(|(indices, material)| GiMeshPart {
                    mesh,
                    indices,
                    material,
                })
                .collect(),
        }
    }
}

/// A material's flat outputs, for [`capture_cards_flat`]: what a material graph with constant
/// outputs gives everywhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardMaterial {
    /// Linear base colour.
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    /// Emitted radiance, nits.
    pub emissive: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GiMeshId(pub u32);

/// A placed mesh. Scale is uniform, so distances in the field scale with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GiInstance {
    pub mesh: GiMeshId,
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: f32,
}

/// The light the cards see this frame.
#[derive(Clone, Debug, Default)]
pub struct CacheLighting {
    pub sun: Option<SunState>,
    /// The sky's radiance above and below the horizon, nits (the resolve's hemisphere sky).
    pub sky: ([f32; 3], [f32; 3]),
    /// Point and spot lights; other kinds are not read yet.
    pub lights: Vec<LightDesc>,
}

/// A card with a rectangle of the atlas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResidentCard {
    pub instance: u64,
    pub axis: CardAxis,
    /// Top-left texel in the atlas.
    pub at: [u32; 2],
    pub size: [u32; 2],
    /// Times the card's cooked resolution was halved.
    pub level: u32,
    /// The card was lit in an earlier frame, so its radiance is good to read.
    pub lit: bool,
}

/// One frame's work: cards to upload (indices into [`SurfaceCache::cards`]), cards to relight,
/// their 8×8 tiles `[x, y, card, first]` (`first` is 1 on a card's first update) and the
/// texels relit.
#[derive(Clone, Debug, Default)]
pub struct FramePlan {
    pub frame: u64,
    /// Camera-relative positions are relative to this.
    pub origin: WorldPos,
    pub uploads: Vec<usize>,
    pub updates: Vec<usize>,
    pub tiles: Vec<[u32; 4]>,
    pub texels: u64,
    /// World boxes whose surfaces or card radiance changed this frame: instances placed, moved
    /// or removed, and instances whose cards were (re)uploaded. The radiance cache refreshes the
    /// probes near them first.
    pub changed: Vec<WorldBounds>,
    /// Clipmap storage cells composed this frame, for the GPU to upload
    /// ([`SdfClipmap::take_dirty`]).
    pub clip_dirty: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurfaceCacheStats {
    pub meshes: u32,
    pub instances: u32,
    pub resident_cards: u32,
    /// Cards of instances that found no room in the atlas.
    pub dropped_cards: u32,
    pub atlas_texels: u64,
    pub used_texels: u64,
    /// Texels relit by the last plan.
    pub updated_texels: u64,
    /// Cards uploaded since the cache was made.
    pub uploads: u64,
    pub frames: u64,
}

#[derive(Clone, Debug)]
struct Placed {
    instance: GiInstance,
    /// Resident level, if resident.
    level: Option<u32>,
    /// The level it was placed for (it may sit coarser when the atlas was full); hysteresis
    /// is held against this, so a full atlas does not move it every frame.
    target: u32,
    distance: f32,
}

#[derive(Clone, Debug)]
struct CardState {
    card: ResidentCard,
    /// Frame last lit.
    last_lit: Option<u64>,
}

/// The surface cache's CPU side: the scene, the atlas and the schedule.
#[derive(Clone, Debug)]
pub struct SurfaceCache {
    settings: SurfaceCacheSettings,
    meshes: BTreeMap<u32, GiMeshDesc>,
    next_mesh: u32,
    /// Bumped when the set of meshes changes, so the GPU rebuilds its field buffers.
    mesh_generation: u64,
    instances: BTreeMap<u64, Placed>,
    atlas: CardAtlas,
    resident: BTreeMap<(u64, u8), CardState>,
    cards: Vec<ResidentCard>,
    frame: u64,
    stats: SurfaceCacheStats,
    /// The global distance-field clipmap the traces read (LGT-39).
    clipmap: SdfClipmap,
    /// Instance bounds changed since the last plan.
    changed: Vec<WorldBounds>,
}

impl SurfaceCache {
    pub fn new(settings: SurfaceCacheSettings) -> Self {
        Self {
            clipmap: SdfClipmap::new(settings.clipmap),
            changed: Vec::new(),
            settings,
            meshes: BTreeMap::new(),
            next_mesh: 0,
            mesh_generation: 0,
            instances: BTreeMap::new(),
            atlas: CardAtlas::new(atlas_size_for_budget(settings.budget_mb)),
            resident: BTreeMap::new(),
            cards: Vec::new(),
            frame: 0,
            stats: SurfaceCacheStats::default(),
        }
    }

    pub fn settings(&self) -> SurfaceCacheSettings {
        self.settings
    }

    /// New settings. A new budget clears the atlas: every card is placed and uploaded again.
    pub fn set_settings(&mut self, settings: SurfaceCacheSettings) {
        if settings.budget_mb != self.settings.budget_mb
            || settings.lod_bias != self.settings.lod_bias
        {
            self.atlas = CardAtlas::new(atlas_size_for_budget(settings.budget_mb));
            self.resident.clear();
            self.cards.clear();
            for p in self.instances.values_mut() {
                p.level = None;
            }
        }
        let (new, old) = (settings.clipmap.clamped(), self.settings.clipmap.clamped());
        if (new.resolution, new.voxel_m) != (old.resolution, old.voxel_m) {
            self.clipmap = SdfClipmap::new(settings.clipmap);
        } else {
            self.clipmap.set_update_cells(new.update_cells);
        }
        self.settings = settings;
    }

    /// The global distance-field clipmap.
    pub fn clipmap(&self) -> &SdfClipmap {
        &self.clipmap
    }

    /// The clipmap's source for a placed instance.
    fn source<'a>(&'a self, instance: &GiInstance) -> ClipSource<'a> {
        ClipSource {
            position: instance.position,
            columns: rotation_columns(instance.rotation),
            scale: instance.scale,
            sdf: &self.meshes[&instance.mesh.0].sdf,
        }
    }

    /// Notes that an instance's region changed, for the clipmap and the radiance cache.
    fn note_change(&mut self, instance: &GiInstance) {
        if self.meshes.contains_key(&instance.mesh.0) {
            let b = self.source(instance).bounds();
            self.clipmap.invalidate(b);
            self.changed.push(b);
        }
    }

    pub fn atlas_size(&self) -> [u32; 2] {
        self.atlas.size()
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    pub fn mesh_generation(&self) -> u64 {
        self.mesh_generation
    }

    /// Registers a mesh. Its captures must match its cards, one each, at their resolution.
    pub fn add_mesh(&mut self, desc: GiMeshDesc) -> Result<GiMeshId, LightingError> {
        let bad = |m: String| LightingError::BadMeshCards(m);
        if desc.captures.len() != desc.cards.cards.len() {
            return Err(bad(format!(
                "{} captures for {} cards",
                desc.captures.len(),
                desc.cards.cards.len()
            )));
        }
        for (card, capture) in desc.cards.cards.iter().zip(&desc.captures) {
            if capture.size != card.resolution()
                || capture.texels.len() as u64
                    != u64::from(capture.size[0]) * u64::from(capture.size[1])
            {
                return Err(bad(format!(
                    "a {:?} capture of {:?} for a card of {:?}",
                    card.axis,
                    capture.size,
                    card.resolution()
                )));
            }
        }
        if !desc.sdf.voxel.is_finite() || desc.sdf.voxel <= 0.0 || desc.sdf.bricks.contains(&0) {
            return Err(LightingError::BadMeshSdf("an empty field".into()));
        }
        let id = self.next_mesh;
        self.next_mesh += 1;
        self.meshes.insert(id, desc);
        self.mesh_generation += 1;
        Ok(GiMeshId(id))
    }

    /// Removes a mesh and every instance of it.
    pub fn remove_mesh(&mut self, id: GiMeshId) {
        if !self.meshes.contains_key(&id.0) {
            return;
        }
        let keys: Vec<u64> = self
            .instances
            .iter()
            .filter(|(_, p)| p.instance.mesh == id)
            .map(|(k, _)| *k)
            .collect();
        for key in keys {
            self.remove_instance(key);
        }
        self.meshes.remove(&id.0);
        self.mesh_generation += 1;
    }

    /// Places (or moves) an instance under `key`.
    pub fn set_instance(&mut self, key: u64, instance: GiInstance) -> Result<(), LightingError> {
        if !self.meshes.contains_key(&instance.mesh.0) {
            return Err(LightingError::BadMeshCards(format!(
                "no GI mesh {}",
                instance.mesh.0
            )));
        }
        if !(instance.scale > 0.0 && instance.scale.is_finite()) {
            return Err(LightingError::BadMeshCards(format!(
                "scale {} is not positive",
                instance.scale
            )));
        }
        if !self.instances.contains_key(&key) && self.instances.len() >= MAX_GI_INSTANCES {
            return Err(LightingError::BadMeshCards(format!(
                "more than {MAX_GI_INSTANCES} GI instances"
            )));
        }
        if let Some(old) = self.instances.get(&key).map(|p| p.instance) {
            if old == instance {
                return Ok(());
            }
            self.note_change(&old);
        }
        self.note_change(&instance);
        match self.instances.get_mut(&key) {
            Some(p) if p.instance.mesh == instance.mesh => p.instance = instance,
            _ => {
                self.free_instance(key);
                self.instances.insert(
                    key,
                    Placed {
                        instance,
                        level: None,
                        target: 0,
                        distance: 0.0,
                    },
                );
            }
        }
        Ok(())
    }

    pub fn remove_instance(&mut self, key: u64) {
        if let Some(old) = self.instances.get(&key).map(|p| p.instance) {
            self.note_change(&old);
        }
        self.free_instance(key);
        self.instances.remove(&key);
    }

    fn free_instance(&mut self, key: u64) {
        let axes: Vec<(u64, u8)> = self
            .resident
            .range((key, 0)..=(key, u8::MAX))
            .map(|(k, _)| *k)
            .collect();
        for k in axes {
            let s = self.resident.remove(&k).expect("listed");
            self.atlas.free(s.card.at, s.card.size);
        }
        if let Some(p) = self.instances.get_mut(&key) {
            p.level = None;
        }
    }

    /// The level an instance at `distance` wants: the bias, plus one a doubling of the distance
    /// past `lod_distance_m`.
    fn level_for(&self, distance: f32) -> u32 {
        let mut level = self.settings.lod_bias;
        let mut edge = self.settings.lod_distance_m.max(1e-3);
        while distance > edge && level < MAX_CARD_LEVEL {
            level += 1;
            edge *= 2.0;
        }
        level.min(MAX_CARD_LEVEL)
    }

    /// A card's size at `level`, never under [`MIN_CARD_TEXELS`] a side.
    fn card_size(res: [u32; 2], level: u32) -> ([u32; 2], u32) {
        let min_side = res[0].min(res[1]);
        let mut l = 0;
        while l < level && (min_side >> (l + 1)) >= MIN_CARD_TEXELS {
            l += 1;
        }
        ([res[0] >> l, res[1] >> l], l)
    }

    /// Residency, then the schedule, for a frame seen from `camera`.
    pub fn plan(&mut self, camera: WorldPos) -> FramePlan {
        self.frame += 1;
        let frame = self.frame;
        // 1. Levels by distance, with hysteresis; instances whose level moves leave.
        let keys: Vec<u64> = self.instances.keys().copied().collect();
        for &key in &keys {
            let (distance, current) = {
                let p = &self.instances[&key];
                (
                    p.instance.position.relative_to(camera).length(),
                    p.level.map(|_| p.target),
                )
            };
            let want = self.level_for(distance);
            let keep = current.filter(|&r| {
                let lo = self.level_for(distance / 1.25);
                let hi = self.level_for(distance * 1.25);
                lo <= r && r <= hi
            });
            let p = self.instances.get_mut(&key).expect("listed");
            p.distance = distance;
            if keep.is_none() && current.is_some() && current != Some(want) {
                self.free_instance(key);
            }
        }
        // 2. Instances without rectangles, nearest first.
        let mut pending: Vec<(f32, u64)> = self
            .instances
            .iter()
            .filter(|(_, p)| p.level.is_none())
            .map(|(k, p)| (p.distance, *k))
            .collect();
        pending.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut uploaded: Vec<(u64, u8)> = Vec::new();
        for (distance, key) in pending {
            let want = self.level_for(distance);
            loop {
                if self.place(key, want, &mut uploaded) {
                    break;
                }
                // Evict the farthest resident instance farther than this one.
                let victim = self
                    .instances
                    .iter()
                    .filter(|(k, p)| **k != key && p.level.is_some() && p.distance > distance)
                    .max_by(|a, b| a.1.distance.total_cmp(&b.1.distance).then(a.0.cmp(b.0)))
                    .map(|(k, _)| *k);
                match victim {
                    Some(v) => {
                        self.free_instance(v);
                        uploaded.retain(|(k, _)| *k != v);
                    }
                    None => break,
                }
            }
        }
        // 3. The card table, in (instance, axis) order.
        self.cards.clear();
        let mut index = BTreeMap::new();
        for (k, s) in &mut self.resident {
            s.card.lit = s.last_lit.is_some_and(|f| f < frame);
            index.insert(*k, self.cards.len());
            self.cards.push(s.card);
        }
        let uploads: Vec<usize> = uploaded.iter().map(|k| index[k]).collect();
        // 4. The schedule: never-lit cards first, nearest first; then by age over distance.
        let mut order: Vec<(bool, f32, u64, u8)> = self
            .resident
            .iter()
            .map(|(&(key, axis), s)| {
                let distance = self.instances[&key].distance;
                match s.last_lit {
                    None => (false, distance, key, axis),
                    Some(f) => {
                        let age = (frame - f) as f32;
                        (true, -(age * 1024.0 / (16.0 + distance)), key, axis)
                    }
                }
            })
            .collect();
        order.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.cmp(&b.3))
        });
        let budget = u64::from(self.settings.update_texels.max(1));
        let mut texels = 0u64;
        let mut updates = Vec::new();
        let mut tiles = Vec::new();
        for (_, _, key, axis) in order {
            let s = self.resident.get_mut(&(key, axis)).expect("listed");
            let n = u64::from(s.card.size[0]) * u64::from(s.card.size[1]);
            if texels + n > budget && !updates.is_empty() {
                break;
            }
            texels += n;
            let i = index[&(key, axis)];
            let first = u32::from(s.last_lit.is_none());
            s.last_lit = Some(frame);
            updates.push(i);
            let [w, h] = s.card.size;
            for ty in 0..h.div_ceil(SURFACE_CACHE_TILE) {
                for tx in 0..w.div_ceil(SURFACE_CACHE_TILE) {
                    tiles.push([
                        s.card.at[0] + tx * SURFACE_CACHE_TILE,
                        s.card.at[1] + ty * SURFACE_CACHE_TILE,
                        i as u32,
                        first,
                    ]);
                }
            }
        }
        // Stats.
        let mut dropped = 0u32;
        for p in self.instances.values() {
            if p.level.is_none() {
                dropped += self.meshes[&p.instance.mesh.0].cards.cards.len() as u32;
            }
        }
        let atlas_texels = {
            let [w, h] = self.atlas.size();
            u64::from(w) * u64::from(h)
        };
        // The clipmap, around the camera, after this frame's changes.
        let mut changed = std::mem::take(&mut self.changed);
        let mut fresh: Vec<u64> = uploaded.iter().map(|(k, _)| *k).collect();
        fresh.dedup();
        for key in fresh {
            let instance = self.instances[&key].instance;
            changed.push(self.source(&instance).bounds());
        }
        {
            let sources: Vec<ClipSource<'_>> = self
                .instances
                .values()
                .map(|p| ClipSource {
                    position: p.instance.position,
                    columns: rotation_columns(p.instance.rotation),
                    scale: p.instance.scale,
                    sdf: &self.meshes[&p.instance.mesh.0].sdf,
                })
                .collect();
            self.clipmap.update(camera, &sources);
        }
        let clip_dirty = self.clipmap.take_dirty();
        self.stats = SurfaceCacheStats {
            meshes: self.meshes.len() as u32,
            instances: self.instances.len() as u32,
            resident_cards: self.cards.len() as u32,
            dropped_cards: dropped,
            atlas_texels,
            used_texels: atlas_texels - self.atlas.free_texels(),
            updated_texels: texels,
            uploads: self.stats.uploads + uploads.len() as u64,
            frames: frame,
        };
        FramePlan {
            frame,
            origin: camera,
            uploads,
            updates,
            tiles,
            texels,
            changed,
            clip_dirty,
        }
    }

    /// Places every card of `key` at `level` or coarser; false (and nothing placed) when the
    /// atlas has no room even at the coarsest.
    fn place(&mut self, key: u64, level: u32, uploaded: &mut Vec<(u64, u8)>) -> bool {
        let mesh = self.instances[&key].instance.mesh;
        let cards: Vec<_> = self.meshes[&mesh.0].cards.cards.clone();
        let mut l = level;
        loop {
            let mut placed: Vec<(u8, ResidentCard)> = Vec::new();
            let mut ok = true;
            for card in &cards {
                let (size, card_level) = Self::card_size(card.resolution(), l);
                match self.atlas.alloc(size) {
                    Some(at) => placed.push((
                        card.axis.index() as u8,
                        ResidentCard {
                            instance: key,
                            axis: card.axis,
                            at,
                            size,
                            level: card_level,
                            lit: false,
                        },
                    )),
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                for (axis, card) in placed {
                    self.resident.insert(
                        (key, axis),
                        CardState {
                            card,
                            last_lit: None,
                        },
                    );
                    uploaded.push((key, axis));
                }
                let p = self.instances.get_mut(&key).expect("placed");
                p.level = Some(l);
                p.target = level;
                return true;
            }
            for (_, card) in placed {
                self.atlas.free(card.at, card.size);
            }
            // Coarser, while any card can still shrink.
            let shrinks = cards.iter().any(|c| {
                Self::card_size(c.resolution(), l + 1).1 > Self::card_size(c.resolution(), l).1
            });
            if !shrinks || l >= MAX_CARD_LEVEL {
                return false;
            }
            l += 1;
        }
    }

    /// The resident cards, in (instance key, axis) order: the card table of the last plan.
    pub fn cards(&self) -> &[ResidentCard] {
        &self.cards
    }

    pub fn stats(&self) -> SurfaceCacheStats {
        self.stats
    }

    /// The renderer materials of every registered mesh with a GPU source that has an instance:
    /// what the material feature compiles card captures for (LGT-43).
    pub fn gpu_materials(&self) -> BTreeSet<MaterialId> {
        let mut used = BTreeSet::new();
        for p in self.instances.values() {
            if let Some(gpu) = &self.meshes[&p.instance.mesh.0].gpu {
                used.extend(gpu.parts.iter().map(|p| p.material));
            }
        }
        used
    }

    /// Card `index` of [`Self::cards`]'s mesh and its cooked card, for a GPU capture: the GPU
    /// source, the card, and the mesh's bounds (mesh space). `None` without a GPU source.
    pub fn card_source(&self, index: usize) -> Option<(&GiMeshGpu, &MeshCard, [f32; 3], [f32; 3])> {
        let card = self.cards.get(index)?;
        let mesh = &self.meshes[&self.instances[&card.instance].instance.mesh.0];
        let gpu = mesh.gpu.as_ref()?;
        let cooked = mesh.cards.cards.iter().find(|c| c.axis == card.axis)?;
        Some((gpu, cooked, mesh.sdf.mesh_min, mesh.sdf.mesh_max))
    }

    /// The attributes card `index` of [`Self::cards`] uploads: its capture at its level.
    pub fn card_attributes(&self, index: usize) -> CardCapture {
        let card = self.cards[index];
        let mesh = &self.meshes[&self.instances[&card.instance].instance.mesh.0];
        let i = mesh
            .cards
            .cards
            .iter()
            .position(|c| c.axis == card.axis)
            .expect("a resident card is one of its mesh's");
        downsample_capture(&mesh.captures[i], card.level)
    }

    /// The scene in the layout the GPU reads, camera-relative to `origin`.
    pub(crate) fn pack(&self, origin: WorldPos) -> PackedScene {
        let mut fields = Vec::new();
        let mut field_of = BTreeMap::new();
        for id in self.meshes.keys() {
            field_of.insert(*id, fields.len() as u32);
            fields.push(*id);
        }
        let mut instances = Vec::new();
        let mut first = 0usize;
        for (key, p) in &self.instances {
            let count = self
                .cards
                .iter()
                .skip(first)
                .take_while(|c| c.instance == *key)
                .count();
            let sdf = &self.meshes[&p.instance.mesh.0].sdf;
            let r = rotation_columns(p.instance.rotation);
            let pos = p.instance.position.relative_to(origin);
            let (bmin, bmax) = self.source(&p.instance).bounds();
            let o = [origin.0.x, origin.0.y, origin.0.z];
            // Rounded outwards by a millimetre: a box the field is never nearer than.
            let lo = [0, 1, 2].map(|k| (bmin[k] - o[k]) as f32 - 1e-3);
            let hi = [0, 1, 2].map(|k| (bmax[k] - o[k]) as f32 + 1e-3);
            instances.push(PackedInstance {
                columns: r,
                scale: p.instance.scale,
                inv_scale: 1.0 / p.instance.scale,
                voxel: sdf.voxel * p.instance.scale,
                position: [pos.x, pos.y, pos.z],
                field: field_of[&p.instance.mesh.0],
                card_first: first as u32,
                card_count: count as u32,
                key: *key,
                lo,
                hi,
            });
            first += count;
        }
        PackedScene {
            instances,
            fields,
            levels: self.clipmap.levels(origin),
        }
    }

    /// Traces a ray from camera-relative `o` (relative to `origin`) through the clipmap as the
    /// GPU does, against the scene as of the last plan (tools and tests).
    pub fn trace_ray(&self, origin: WorldPos, o: [f32; 3], d: [f32; 3], tmax: f32) -> RayHit {
        let scene = self.pack(origin);
        match trace(self, &scene, o, normalize(d), tmax) {
            Traced::Hit { t, instance } => RayHit::Hit {
                t,
                instance: scene.instances[instance].key,
            },
            Traced::Miss => RayHit::Miss,
            Traced::Escaped { t } => RayHit::Escaped { t },
        }
    }

    /// The clipmap's lower bound on the distance to any surface at camera-relative `p`
    /// (relative to `origin`), metres, or `None` outside it (tools and tests).
    pub fn clipmap_bound(&self, origin: WorldPos, p: [f32; 3]) -> Option<f32> {
        self.clip_view(&self.pack(origin)).bound_at(p)
    }

    /// The clipmap as this frame's traces read it.
    pub(crate) fn clip_view(&self, scene: &PackedScene) -> ClipView<'_> {
        ClipView {
            voxels: self.clipmap.voxels(),
            lists: self.clipmap.lists(),
            levels: scene.levels,
            resolution: self.clipmap.settings().resolution,
        }
    }

    /// The field of a packed field index.
    pub(crate) fn field(&self, packed: &PackedScene, field: u32) -> &MeshSdf {
        &self.meshes[&packed.fields[field as usize]].sdf
    }

    /// The cards of a packed field's mesh.
    pub(crate) fn field_cards(&self, packed: &PackedScene, field: u32) -> &MeshCards {
        &self.meshes[&packed.fields[field as usize]].cards
    }

    /// The fields in packed order.
    pub(crate) fn fields_in_order(&self) -> Vec<&MeshSdf> {
        self.meshes.values().map(|m| &m.sdf).collect()
    }
}

/// What a ray through the clipmap found ([`SurfaceCache::trace_ray`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RayHit {
    /// A surface at `t` metres, of the instance placed under key `instance`.
    Hit { t: f32, instance: u64 },
    /// Nothing within the ray's length.
    Miss,
    /// The ray left the clipmap at `t` with nothing hit.
    Escaped { t: f32 },
}

/// An instance as the GPU reads it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PackedInstance {
    /// Mesh-to-world rotation, by columns.
    pub columns: [[f32; 3]; 3],
    pub scale: f32,
    pub inv_scale: f32,
    /// Its field's voxel in metres.
    pub voxel: f32,
    /// Camera-relative position.
    pub position: [f32; 3],
    pub field: u32,
    pub card_first: u32,
    pub card_count: u32,
    pub key: u64,
    /// Camera-relative bounds of the mesh, grown by a voxel of its field.
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

impl PackedInstance {
    /// The squared distance from `p` to the instance's bounds.
    pub fn box_distance2(&self, p: [f32; 3]) -> f32 {
        let mut d2 = 0.0f32;
        for (k, &x) in p.iter().enumerate() {
            let e = (self.lo[k] - x).max(x - self.hi[k]).max(0.0);
            d2 += e * e;
        }
        d2
    }

    pub fn world_dir(&self, v: [f32; 3]) -> [f32; 3] {
        let c = &self.columns;
        add(add(scale(c[0], v[0]), scale(c[1], v[1])), scale(c[2], v[2]))
    }

    pub fn mesh_dir(&self, v: [f32; 3]) -> [f32; 3] {
        [
            dot(self.columns[0], v),
            dot(self.columns[1], v),
            dot(self.columns[2], v),
        ]
    }

    pub fn world_point(&self, p: [f32; 3]) -> [f32; 3] {
        add(self.world_dir(scale(p, self.scale)), self.position)
    }

    pub fn mesh_point(&self, p: [f32; 3]) -> [f32; 3] {
        scale(self.mesh_dir(sub(p, self.position)), self.inv_scale)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PackedScene {
    pub instances: Vec<PackedInstance>,
    /// Mesh ids in field order.
    pub fields: Vec<u32>,
    /// The clipmap's levels relative to the origin.
    pub levels: [ClipLevel; CLIPMAP_LEVELS],
}

/// The rotation's matrix columns.
pub(crate) fn rotation_columns(q: Quat) -> [[f32; 3]; 3] {
    let r = |v: Vec3| {
        let w = q.rotate(v);
        [w.x, w.y, w.z]
    };
    [
        r(Vec3::new(1.0, 0.0, 0.0)),
        r(Vec3::new(0.0, 1.0, 0.0)),
        r(Vec3::new(0.0, 0.0, 1.0)),
    ]
}

/// Most bounce rays a texel traces a frame.
pub const MAX_BOUNCE_RAYS: u32 = 16;
/// Rotations about the normal a texel's ray set can take.
pub const BOUNCE_ROTATIONS: u32 = 64;

/// The bounce table the update reads, as 64 `vec4`s: entries `0..rays` are a stratified
/// cosine-weighted set of `rays` directions about +z (Hammersley: elevation by `(r + ½) / rays`,
/// azimuth by the radical inverse of `r`); entries `16..48` hold [`BOUNCE_ROTATIONS`] rotations
/// about the normal as `(cos, sin)` pairs, two an entry. A texel turns the whole set by one
/// rotation chosen by its position and the frame, so its rays stay stratified and neighbours
/// and frames differ, with no transcendental function in the update.
pub fn bounce_table(rays: u32) -> [[f32; 4]; BOUNCE_DIRECTIONS] {
    let rays = rays.clamp(1, MAX_BOUNCE_RAYS);
    let mut out = [[0.0f32; 4]; BOUNCE_DIRECTIONS];
    for (r, d) in out.iter_mut().enumerate().take(rays as usize) {
        let u = (r as f32 + 0.5) / rays as f32;
        let v = (r as u32).reverse_bits() as f32 / 4_294_967_296.0;
        let radius = u.sqrt();
        let phi = 2.0 * PI * v;
        *d = [
            radius * phi.cos(),
            radius * phi.sin(),
            (1.0 - u).max(0.0).sqrt(),
            0.0,
        ];
    }
    for k in 0..BOUNCE_ROTATIONS as usize {
        let a = 2.0 * PI * k as f32 / BOUNCE_ROTATIONS as f32;
        let e = &mut out[MAX_BOUNCE_RAYS as usize + k / 2];
        e[(k % 2) * 2] = a.cos();
        e[(k % 2) * 2 + 1] = a.sin();
    }
    out
}

/// The rotation a texel's ray set takes this frame.
pub(crate) fn bounce_rotation(x: u32, y: u32, frame: u64) -> usize {
    (x.wrapping_mul(37)
        .wrapping_add(y.wrapping_mul(101))
        .wrapping_add((frame as u32).wrapping_mul(29))
        % BOUNCE_ROTATIONS) as usize
}

/// A tangent frame about unit `n` (Duff et al. 2017).
pub(crate) fn tangent_frame(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let sign = if n[2] >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (sign + n[2]);
    let b = n[0] * n[1] * a;
    (
        [1.0 + sign * n[0] * n[0] * a, sign * b, -sign * n[0]],
        [b, sign + n[1] * n[1] * a, -n[1]],
    )
}

// ----- the twin -----

fn f16(v: f32) -> f32 {
    euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(v))
}

fn unorm8(v: f32) -> f32 {
    (v.clamp(0.0, 1.0) * 255.0).round() / 255.0
}

/// The CPU twin of the GPU atlas: the same layers, quantised as the GPU stores them, updated by
/// the same plan with the same arithmetic.
#[derive(Clone, Debug)]
pub struct CpuSurfaceCache {
    size: [u32; 2],
    /// rgb albedo, a valid.
    albedo: Vec<[f32; 4]>,
    /// Mesh-space normal, depth.
    normal_depth: Vec<[f32; 4]>,
    emissive: Vec<[f32; 4]>,
    direct: Vec<[f32; 4]>,
    indirect: Vec<[f32; 4]>,
    radiance: Vec<[f32; 4]>,
}

/// A ray's first hit through the fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TraceHit {
    pub t: f32,
    pub instance: usize,
}

/// Traces `o + t·d` for `t` in `[0, tmax]` through the global distance-field clipmap, reading
/// the exact fields of the instances it lists near surfaces (LGT-39).
pub(crate) fn trace(
    cache: &SurfaceCache,
    scene: &PackedScene,
    o: [f32; 3],
    d: [f32; 3],
    tmax: f32,
) -> Traced {
    cache.clip_view(scene).trace(
        o,
        d,
        tmax,
        |i, p| scene.instances[i].box_distance2(p),
        |i, p| instance_distance(cache, scene, i, p),
    )
}

/// Whether camera-relative `p` is inside any instance the clipmap lists there.
pub(crate) fn inside(cache: &SurfaceCache, scene: &PackedScene, p: [f32; 3]) -> bool {
    cache
        .clip_view(scene)
        .inside(p, |i, q| instance_distance(cache, scene, i, q))
}

/// Packed instance `i`'s field distance at camera-relative `p`, metres, and its hit threshold (a
/// quarter of its voxel).
fn instance_distance(
    cache: &SurfaceCache,
    scene: &PackedScene,
    i: usize,
    p: [f32; 3],
) -> (f32, f32) {
    let inst = &scene.instances[i];
    let f = cache.field(scene, inst.field);
    (f.sample(inst.mesh_point(p)) * inst.scale, 0.25 * inst.voxel)
}

/// The field's normal at mesh-space `p`: central differences half a voxel apart.
pub(crate) fn field_normal(f: &MeshSdf, p: [f32; 3]) -> [f32; 3] {
    let e = 0.5 * f.voxel;
    let g = |k: usize| {
        let mut a = p;
        let mut b = p;
        a[k] += e;
        b[k] -= e;
        f.sample(a) - f.sample(b)
    };
    normalize([g(0), g(1), g(2)])
}

/// A card's mesh-space point at texel `(i, j)` and depth `depth`.
fn card_point(
    card: &crate::mesh_cards::MeshCard,
    size: [u32; 2],
    i: u32,
    j: u32,
    depth: f32,
) -> [f32; 3] {
    let k = card.axis.component();
    let (ua, va) = card.axis.uv_axes();
    let (lo, hi) = (card.obb_min, card.obb_max);
    let mut p = [0.0f32; 3];
    p[ua] = lo[ua] + (i as f32 + 0.5) / size[0] as f32 * (hi[ua] - lo[ua]);
    p[va] = lo[va] + (j as f32 + 0.5) / size[1] as f32 * (hi[va] - lo[va]);
    let extent = hi[k] - lo[k];
    p[k] = if card.axis.positive() {
        hi[k] - depth * extent
    } else {
        lo[k] + depth * extent
    };
    p
}

impl CpuSurfaceCache {
    pub fn new(cache: &SurfaceCache) -> Self {
        let [w, h] = cache.atlas_size();
        let n = (w * h) as usize;
        Self {
            size: [w, h],
            albedo: vec![[0.0; 4]; n],
            normal_depth: vec![[0.0; 4]; n],
            emissive: vec![[0.0; 4]; n],
            direct: vec![[0.0; 4]; n],
            indirect: vec![[0.0; 4]; n],
            radiance: vec![[0.0; 4]; n],
        }
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// The radiance atlas, rgb nits and a = 1 where a valid texel was lit.
    pub fn radiance(&self) -> &[[f32; 4]] {
        &self.radiance
    }

    /// Direct and indirect irradiance, lux.
    pub fn irradiance(&self) -> (&[[f32; 4]], &[[f32; 4]]) {
        (&self.direct, &self.indirect)
    }

    /// Uploads the plan's new cards and relights its tiles.
    pub fn apply(&mut self, cache: &SurfaceCache, plan: &FramePlan, lighting: &CacheLighting) {
        self.apply_with(cache, plan, lighting, None);
    }

    /// [`Self::apply`], with bounce rays that leave the clipmap reading `radiance` (the radiance
    /// cache after [`CpuRadianceCache::begin_frame`] for this frame) instead of the sky.
    pub fn apply_with(
        &mut self,
        cache: &SurfaceCache,
        plan: &FramePlan,
        lighting: &CacheLighting,
        radiance: Option<&CpuRadianceCache>,
    ) {
        let w = self.size[0] as usize;
        for &i in &plan.uploads {
            let card = cache.cards()[i];
            let capture = cache.card_attributes(i);
            for j in 0..card.size[1] {
                for x in 0..card.size[0] {
                    let t = capture.texels[(j * card.size[0] + x) as usize];
                    let at = (card.at[1] + j) as usize * w + (card.at[0] + x) as usize;
                    self.albedo[at] = if t.valid {
                        [
                            unorm8(t.albedo[0]),
                            unorm8(t.albedo[1]),
                            unorm8(t.albedo[2]),
                            1.0,
                        ]
                    } else {
                        [0.0; 4]
                    };
                    self.normal_depth[at] = [
                        f16(t.normal[0]),
                        f16(t.normal[1]),
                        f16(t.normal[2]),
                        f16(t.depth),
                    ];
                    self.emissive[at] = [
                        f16(t.emissive[0]),
                        f16(t.emissive[1]),
                        f16(t.emissive[2]),
                        0.0,
                    ];
                }
            }
        }
        let scene = cache.pack(plan.origin);
        let frame = FrameInputs::new(plan, lighting, cache.settings().bounce_rays);
        let index: BTreeMap<u64, usize> = scene
            .instances
            .iter()
            .enumerate()
            .map(|(i, inst)| (inst.key, i))
            .collect();
        let previous = self.radiance.clone();
        let mut lit = Vec::new();
        for tile in &plan.tiles {
            for ly in 0..SURFACE_CACHE_TILE {
                for lx in 0..SURFACE_CACHE_TILE {
                    let (x, y) = (tile[0] + lx, tile[1] + ly);
                    let inst = index[&cache.cards()[tile[2] as usize].instance];
                    if let Some(out) = self
                        .light_texel(cache, &scene, &frame, &previous, radiance, tile, inst, x, y)
                    {
                        lit.push(out);
                    }
                }
            }
        }
        for (at, direct, indirect) in lit {
            self.direct[at] = direct;
            self.indirect[at] = indirect;
        }
        // Combine.
        for tile in &plan.tiles {
            let card = cache.cards()[tile[2] as usize];
            for ly in 0..SURFACE_CACHE_TILE {
                for lx in 0..SURFACE_CACHE_TILE {
                    let (x, y) = (tile[0] + lx, tile[1] + ly);
                    if x >= card.at[0] + card.size[0] || y >= card.at[1] + card.size[1] {
                        continue;
                    }
                    let at = y as usize * w + x as usize;
                    let a = self.albedo[at];
                    self.radiance[at] = if a[3] < 0.5 {
                        [0.0; 4]
                    } else {
                        let e = add(
                            [self.direct[at][0], self.direct[at][1], self.direct[at][2]],
                            [
                                self.indirect[at][0],
                                self.indirect[at][1],
                                self.indirect[at][2],
                            ],
                        );
                        let r = add(
                            scale(mul([a[0], a[1], a[2]], e), 1.0 / PI),
                            [
                                self.emissive[at][0],
                                self.emissive[at][1],
                                self.emissive[at][2],
                            ],
                        );
                        [f16(r[0]), f16(r[1]), f16(r[2]), 1.0]
                    };
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn light_texel(
        &self,
        cache: &SurfaceCache,
        scene: &PackedScene,
        frame: &FrameInputs,
        previous: &[[f32; 4]],
        radiance: Option<&CpuRadianceCache>,
        tile: &[u32; 4],
        inst_index: usize,
        x: u32,
        y: u32,
    ) -> Option<(usize, [f32; 4], [f32; 4])> {
        let w = self.size[0] as usize;
        let card = cache.cards()[tile[2] as usize];
        if x >= card.at[0] + card.size[0] || y >= card.at[1] + card.size[1] {
            return None;
        }
        let at = y as usize * w + x as usize;
        if self.albedo[at][3] < 0.5 {
            return Some((at, [0.0; 4], [0.0; 4]));
        }
        let inst = &scene.instances[inst_index];
        let mesh_card = cache.meshes[&scene.fields[inst.field as usize]]
            .cards
            .card(card.axis)
            .expect("its mesh's card");
        let nd = self.normal_depth[at];
        let pm = card_point(mesh_card, card.size, x - card.at[0], y - card.at[1], nd[3]);
        let p = inst.world_point(pm);
        let n = normalize(inst.world_dir([nd[0], nd[1], nd[2]]));
        let bias = inst.voxel;
        let o = add(p, scale(n, bias));
        let mut direct = [0.0f32; 3];
        // The sun.
        if frame.sun_on {
            let ndl = dot(n, frame.to_sun);
            if ndl > 0.0
                && !matches!(
                    trace(cache, scene, o, frame.to_sun, SURFACE_CACHE_TRACE_M),
                    Traced::Hit { .. }
                )
            {
                direct = add(direct, scale(frame.sun, ndl));
            }
        }
        // Point and spot lights.
        for light in &frame.lights {
            let to_light = sub(
                [light.pos_range[0], light.pos_range[1], light.pos_range[2]],
                p,
            );
            let dist2 = dot(to_light, to_light);
            let range = light.pos_range[3];
            if dist2 >= range * range {
                continue;
            }
            let dist = dist2.sqrt();
            let l = scale(to_light, 1.0 / dist.max(1e-5));
            let ndl = dot(n, l);
            if ndl <= 0.0 {
                continue;
            }
            let ratio = dist2 / (range * range);
            let window = (1.0 - ratio * ratio).clamp(0.0, 1.0);
            let mut attenuation = window * window / dist2.max(1e-4);
            if light.dir_kind[3] as u32 == crate::lights::KIND_SPOT {
                let a = (dot(
                    scale(l, -1.0),
                    [light.dir_kind[0], light.dir_kind[1], light.dir_kind[2]],
                ) * light.cone[1]
                    + light.cone[2])
                    .clamp(0.0, 1.0);
                attenuation *= a * a;
            }
            if attenuation <= 0.0 {
                continue;
            }
            if matches!(
                trace(cache, scene, o, l, (dist - bias).max(0.0)),
                Traced::Hit { .. }
            ) {
                continue;
            }
            direct = add(
                direct,
                scale(
                    [light.color[0], light.color[1], light.color[2]],
                    attenuation * ndl,
                ),
            );
        }
        // One bounce.
        let (t0, b0) = tangent_frame(n);
        let k = bounce_rotation(x, y, frame.frame);
        let rot = frame.dirs[MAX_BOUNCE_RAYS as usize + k / 2];
        let (c, s) = (rot[(k % 2) * 2], rot[(k % 2) * 2 + 1]);
        let t = add(scale(t0, c), scale(b0, s));
        let b = sub(scale(b0, c), scale(t0, s));
        let mut sum = [0.0f32; 3];
        let rays = frame.rays.max(1);
        for r in 0..rays {
            let s = frame.dirs[r as usize];
            let d = normalize(add(add(scale(t, s[0]), scale(b, s[1])), scale(n, s[2])));
            let sky = if d[1] >= 0.0 {
                frame.sky_up
            } else {
                frame.sky_down
            };
            let l = match trace(cache, scene, o, d, SURFACE_CACHE_TRACE_M) {
                Traced::Miss => sky,
                // Beyond the clipmap: the radiance cache where it has probes, else the sky.
                Traced::Escaped { t } => radiance
                    .and_then(|rc| rc.sample(add(o, scale(d, t)), d))
                    .unwrap_or(sky),
                Traced::Hit { t, instance } => {
                    self.hit_radiance(cache, scene, previous, o, d, TraceHit { t, instance })
                }
            };
            sum = add(sum, l);
        }
        let estimate = scale(sum, PI / rays as f32);
        let old = self.indirect[at];
        let indirect = if tile[3] == 1 {
            estimate
        } else {
            let o3 = [old[0], old[1], old[2]];
            add(o3, scale(sub(estimate, o3), bounce_blend(estimate, o3)))
        };
        Some((
            at,
            [direct[0], direct[1], direct[2], 0.0],
            [indirect[0], indirect[1], indirect[2], 0.0],
        ))
    }

    /// The radiance at a hit: the hit instance's lit card facing its normal best whose capture
    /// there is within two voxels of the hit, last frame's value; none without one.
    pub(crate) fn hit_radiance(
        &self,
        cache: &SurfaceCache,
        scene: &PackedScene,
        previous: &[[f32; 4]],
        o: [f32; 3],
        d: [f32; 3],
        hit: TraceHit,
    ) -> [f32; 3] {
        let inst = &scene.instances[hit.instance];
        let field = cache.field(scene, inst.field);
        let pm = inst.mesh_point(add(o, scale(d, hit.t)));
        // The ray in mesh space: a card facing along it is the far side of a surface thinner
        // than the field resolves, never what the ray hit (LGT-42).
        let dm = sub(pm, inst.mesh_point(add(o, scale(d, hit.t - 1.0))));
        let nm = field_normal(field, pm);
        let mesh = &cache.meshes[&scene.fields[inst.field as usize]];
        let w = self.size[0] as usize;
        let mut best: Option<(f32, usize)> = None;
        for c in inst.card_first..inst.card_first + inst.card_count {
            let card = cache.cards()[c as usize];
            if !card.lit {
                continue;
            }
            let mc = mesh.cards.card(card.axis).expect("its mesh's card");
            let facing = dot(nm, mc.axis.dir());
            if facing <= 0.1
                || best.is_some_and(|(f, _)| facing <= f)
                || dot(dm, mc.axis.dir()) >= 0.0
            {
                continue;
            }
            let Some(at) = card_texel(
                mc,
                card,
                pm,
                field.voxel,
                |at| {
                    let a = self.albedo[at];
                    (a[3] >= 0.5).then_some(self.normal_depth[at][3])
                },
                w,
            ) else {
                continue;
            };
            best = Some((facing, at));
        }
        match best {
            Some((_, at)) => [previous[at][0], previous[at][1], previous[at][2]],
            None => [0.0; 3],
        }
    }
}

/// The atlas texel of resident `card` that sees mesh-space `pm`, if its capture there is valid
/// and within two voxels of `pm` along the card's axis. `depth_at` gives a texel's captured
/// depth when it is valid.
pub(crate) fn card_texel(
    mc: &crate::mesh_cards::MeshCard,
    card: ResidentCard,
    pm: [f32; 3],
    voxel: f32,
    depth_at: impl Fn(usize) -> Option<f32>,
    atlas_width: usize,
) -> Option<usize> {
    let k = mc.axis.component();
    let (ua, va) = mc.axis.uv_axes();
    let (lo, hi) = (mc.obb_min, mc.obb_max);
    let fu = (pm[ua] - lo[ua]) / (hi[ua] - lo[ua]).max(1e-6);
    let fv = (pm[va] - lo[va]) / (hi[va] - lo[va]).max(1e-6);
    let i = ((fu * card.size[0] as f32).floor().max(0.0) as u32).min(card.size[0] - 1);
    let j = ((fv * card.size[1] as f32).floor().max(0.0) as u32).min(card.size[1] - 1);
    let at = (card.at[1] + j) as usize * atlas_width + (card.at[0] + i) as usize;
    let depth = depth_at(at)?;
    let extent = hi[k] - lo[k];
    let hit_depth = if mc.axis.positive() {
        hi[k] - pm[k]
    } else {
        pm[k] - lo[k]
    };
    ((depth * extent - hit_depth).abs() <= 2.0 * voxel).then_some(at)
}

/// What a frame's update reads, packed once: the sun, the sky, the lights, the directions.
pub(crate) struct FrameInputs {
    pub frame: u64,
    pub sun_on: bool,
    pub to_sun: [f32; 3],
    /// Colour times lux.
    pub sun: [f32; 3],
    pub sky_up: [f32; 3],
    pub sky_down: [f32; 3],
    pub lights: Vec<GpuLight>,
    pub rays: u32,
    pub dirs: [[f32; 4]; BOUNCE_DIRECTIONS],
}

impl FrameInputs {
    pub fn new(plan: &FramePlan, lighting: &CacheLighting, rays: u32) -> Self {
        let (sun_on, to_sun, sun) = match &lighting.sun {
            Some(s) if s.illuminance_lux > 0.0 => (
                true,
                normalize([s.to_sun.x, s.to_sun.y, s.to_sun.z]),
                scale(s.color, s.illuminance_lux),
            ),
            _ => (false, [0.0, 1.0, 0.0], [0.0; 3]),
        };
        let lights = lighting
            .lights
            .iter()
            .filter(|l| matches!(l.kind, LightKind::Point | LightKind::Spot { .. }))
            .filter_map(|l| GpuLight::pack(l, plan.origin))
            .collect();
        Self {
            frame: plan.frame,
            sun_on,
            to_sun,
            sun,
            sky_up: lighting.sky.0,
            sky_down: lighting.sky.1,
            lights,
            rays: rays.clamp(1, MAX_BOUNCE_RAYS),
            dirs: bounce_table(rays),
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn card_albedo_matches_the_brdf() {
        use crate::units::{brdf_cos, SurfaceParams};
        // The white-sky albedo of `brdf_cos` by midpoint quadrature over both hemispheres in
        // cosine-weighted coordinates, against the table, at roughness where the lobe is broad
        // enough for the grid.
        let n = Vec3::new(0.0, 0.0, 1.0);
        let dir = |u: f32, phi: f32| {
            let s = u.sqrt();
            Vec3::new(s * phi.cos(), s * phi.sin(), (1.0 - u).sqrt())
        };
        for (roughness, metallic, base) in [(1.0, 0.0, 0.5), (0.75, 0.0, 0.5), (0.6, 1.0, 0.8)] {
            let surface = SurfaceParams {
                base_color: [base; 3],
                roughness,
                metallic,
            };
            let k = 24;
            let mut sum = 0.0f64;
            for i in 0..k {
                let v = dir((i as f32 + 0.5) / k as f32, 0.0);
                for j in 0..k {
                    for a in 0..2 * k {
                        let l = dir(
                            (j as f32 + 0.5) / k as f32,
                            PI * (a as f32 + 0.5) / k as f32,
                        );
                        // brdf × n·l over the cosine-weighted density of l (n·l / π).
                        sum += f64::from(brdf_cos(n, v, l, &surface)[0] * PI / l.z);
                    }
                }
            }
            let measured = (sum / f64::from(2 * k * k * k)) as f32;
            let table = card_albedo([base; 3], roughness, metallic)[0];
            assert!(
                (measured - table).abs() <= 0.02 * table + 0.002,
                "roughness {roughness}, metallic {metallic}: {measured} against {table}"
            );
        }
        // A rough dielectric reflects a little more than its base colour; a mirror-smooth one
        // its Fresnel's white-sky average; never over 1.
        let c = card_albedo([0.5; 3], 1.0, 0.0)[0];
        assert!(c > 0.515 && c < 0.525, "{c}");
        assert!((specular_albedo(0.0, 0.04) - 0.0857).abs() < 1e-3);
        assert_eq!(card_albedo([1.0; 3], 0.3, 0.0), [1.0; 3]);
    }
    use super::*;

    #[test]
    fn the_atlas_allocates_splits_and_merges() {
        let mut a = CardAtlas::new([64, 64]);
        assert_eq!(a.alloc([32, 32]), Some([0, 0]));
        assert_eq!(a.alloc([32, 32]), Some([32, 0]));
        // Two wide rectangles share a 16-texel square, stacked.
        assert_eq!(a.alloc([16, 8]), Some([0, 32]));
        assert_eq!(a.alloc([16, 8]), Some([0, 40]));
        assert_eq!(a.free_texels(), 64 * 64 - 2 * 1024 - 2 * 128);
        // Not a power of two.
        assert_eq!(a.alloc([12, 8]), None);
        // Too big for what is left.
        assert_eq!(a.alloc([64, 32]), None);
        a.free([0, 32], [16, 8]);
        a.free([0, 40], [16, 8]);
        a.free([0, 0], [32, 32]);
        a.free([32, 0], [32, 32]);
        assert_eq!(a.free_texels(), 64 * 64);
        // Everything merged back: the whole atlas is one rectangle again.
        assert_eq!(a.alloc([64, 64]), Some([0, 0]));
        assert_eq!(a.alloc([4, 4]), None);
        a.free([0, 0], [64, 64]);
        // Thin rectangles both ways, and a full atlas refuses.
        let mut placed = Vec::new();
        while let Some(at) = a.alloc([8, 4]) {
            placed.push(at);
        }
        assert_eq!(placed.len(), 64 * 64 / 32);
        let mut seen = std::collections::BTreeSet::new();
        for at in &placed {
            for y in 0..4 {
                for x in 0..8 {
                    assert!(seen.insert((at[0] + x, at[1] + y)), "overlap at {at:?}");
                }
            }
        }
        for at in placed.iter().rev() {
            a.free(*at, [8, 4]);
        }
        assert_eq!(a.alloc([64, 64]), Some([0, 0]));
        a.free([0, 0], [64, 64]);
        assert_eq!(a.alloc([4, 16]), Some([0, 0]));
        assert_eq!(a.alloc([4, 16]), Some([4, 0]));
    }

    #[test]
    fn random_allocations_never_overlap_and_free_back_to_one() {
        let mut a = CardAtlas::new([128, 64]);
        let mut live: Vec<([u32; 2], [u32; 2])> = Vec::new();
        let mut state = 12345u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 8
        };
        for _ in 0..2000 {
            if next() % 3 != 0 || live.is_empty() {
                let size = [4 << (next() % 4), 4 << (next() % 4)];
                if let Some(at) = a.alloc(size) {
                    assert!(at[0] + size[0] <= 128 && at[1] + size[1] <= 64);
                    assert_eq!(at[0] % size[0], 0);
                    assert_eq!(at[1] % size[1], 0);
                    for (bat, bsize) in &live {
                        let apart = at[0] + size[0] <= bat[0]
                            || bat[0] + bsize[0] <= at[0]
                            || at[1] + size[1] <= bat[1]
                            || bat[1] + bsize[1] <= at[1];
                        assert!(apart, "{at:?} {size:?} overlaps {bat:?} {bsize:?}");
                    }
                    live.push((at, size));
                }
            } else {
                let i = next() as usize % live.len();
                let (at, size) = live.swap_remove(i);
                a.free(at, size);
            }
        }
        for (at, size) in live.drain(..) {
            a.free(at, size);
        }
        assert_eq!(a.free_texels(), 128 * 64);
        // Both root squares merged back.
        assert_eq!(a.alloc([64, 64]), Some([0, 0]));
        assert_eq!(a.alloc([64, 64]), Some([64, 0]));
        assert_eq!(a.alloc([4, 4]), None);
    }

    #[test]
    fn atlas_sizes_follow_the_budget() {
        assert_eq!(atlas_size_for_budget(256), [2048, 2048]);
        assert_eq!(atlas_size_for_budget(128), [2048, 1024]);
        assert_eq!(atlas_size_for_budget(32), [1024, 512]);
        // Capped: the irradiance buffer stays in one 128 MiB binding.
        assert_eq!(atlas_size_for_budget(1024), [2048, 2048]);
        assert_eq!(atlas_size_for_budget(1), [256, 256]);
        for mb in [32, 64, 128, 256, 512, 1024] {
            let [w, h] = atlas_size_for_budget(mb);
            assert!(
                u64::from(w) * u64::from(h) * SURFACE_CACHE_BYTES_PER_TEXEL <= u64::from(mb) << 20
            );
        }
    }

    #[test]
    fn bounce_sets_are_cosine_weighted_stratified_and_unit() {
        for rays in [1u32, 4, 8, 16] {
            let table = bounce_table(rays);
            let mut mean_z = 0.0;
            for d in &table[..rays as usize] {
                let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                assert!((l - 1.0).abs() < 1e-5);
                assert!(d[2] > 0.0);
                mean_z += d[2] / rays as f32;
            }
            // E[cos] under a cosine-weighted pdf is 2/3; a stratified set is close to it.
            if rays >= 8 {
                assert!((mean_z - 2.0 / 3.0).abs() < 0.01, "{rays}: {mean_z}");
            }
            // The set spans the circle: every quadrant of azimuth holds a ray from 4 up.
            if rays >= 4 {
                let mut quadrants = [false; 4];
                for d in &table[..rays as usize] {
                    quadrants[usize::from(d[0] < 0.0) * 2 + usize::from(d[1] < 0.0)] = true;
                }
                assert_eq!(quadrants, [true; 4], "{rays}");
            }
            for k in 0..BOUNCE_ROTATIONS as usize {
                let e = table[MAX_BOUNCE_RAYS as usize + k / 2];
                let (c, s) = (e[(k % 2) * 2], e[(k % 2) * 2 + 1]);
                assert!((c * c + s * s - 1.0).abs() < 1e-5);
            }
        }
        // Neighbouring texels and frames take different rotations.
        assert_ne!(bounce_rotation(3, 5, 7), bounce_rotation(4, 5, 7));
        assert_ne!(bounce_rotation(3, 5, 7), bounce_rotation(3, 6, 7));
        assert_ne!(bounce_rotation(3, 5, 7), bounce_rotation(3, 5, 8));
    }

    #[test]
    fn tangent_frames_are_orthonormal() {
        for n in [
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            [0.6, 0.0, 0.8],
            [0.0, -1.0, 0.0],
        ] {
            let (t, b) = tangent_frame(n);
            assert!(dot(t, n).abs() < 1e-6 && dot(b, n).abs() < 1e-6 && dot(t, b).abs() < 1e-6);
            assert!((dot(t, t) - 1.0).abs() < 1e-5 && (dot(b, b) - 1.0).abs() < 1e-5);
        }
    }
}
