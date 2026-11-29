//! Reflection captures (LGT-17): parallax-corrected cube maps of the light around a point,
//! prefiltered for GGX roughness into a mip chain, placed as boxes with blend margins.
//!
//! A capture is baked offline by `euc_lighting_bake` (`euc.lighting.capture_bake`, the CPU path
//! tracer, deterministic and cached) into the `MRCP` format below, or built from any six faces
//! of radiance with [`ReflectionCapture::from_faces`]. Mip 0 holds the radiance at
//! `face_size` texels a face; mip `m` holds it prefiltered for GGX roughness `m / (mips − 1)`
//! with n = v = r (the split-sum convention ENV-14's sky cubemap uses), down to 4 texels a
//! face. The prefilter ([`Prefilter`]) uses only `+ − × ÷ √` and fixed loops, so its result is
//! the same on every machine. A capture stores its mips as RGB halves or, as the bake writes
//! them by default, as BC6H blocks encoded by the texture cook's encoder (LGT-25,
//! [`CaptureEncoding`]): an eighth of the GPU memory of `Rgba16Float`.
//!
//! At run time, `LightingHandle::set_reflection_capture` places captures. Each frame each view
//! picks those in its frustum that cover most of it ([`select_view_captures`]), a fixed pool of
//! cube slots holds them ([`CaptureResidency`]), the froxel pass marks per froxel which of them
//! may cover it (LGT-26, `crate::cluster::assign_captures`), and the resolve, SSR's misses and
//! the forward contract blend a point's marked captures in the view's order, handing what
//! remains to the probes or the sky ([`capture_specular`] is the CPU twin of that blend).
//!
//! Cube faces follow the GPU's cube convention, in the order +X, −X, +Y, −Y, +Z, −Z, rows from
//! the top: [`cube_texel_dir`] and [`cube_face_uv`].

use std::collections::BTreeMap;
use std::f32::consts::PI;
use std::sync::Arc;

use euc_asset_format::bc6h_decode_block;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{CaptureBlock, GpuCapture, MAX_VIEW_CAPTURES};
use euc_rhi::{f16_to_f32, f32_to_f16};

use crate::LightingError;

/// The smallest face size; the last mip is 4 texels a face.
pub const MIN_CAPTURE_FACE: u32 = 8;
/// The largest face size.
pub const MAX_CAPTURE_FACE: u32 = 1024;
/// Texels across a face at the last mip.
pub const LAST_MIP_FACE: u32 = 4;

const MAGIC: [u8; 4] = *b"MRCP";
const VERSION: u16 = 2;
/// `MRCP` with light terms (LGT-31); written only for a capture that has them.
const VERSION_TERMS: u16 = 3;
/// Most sun keys a capture's light terms hold: with the static and the two sky terms, 16 terms.
pub const MAX_SUN_KEYS: usize = 13;

/// A capture's box, in which it is read: a centre, the half extents along its axes and the
/// rotation that takes the world axes onto them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureBox {
    pub centre: WorldPos,
    pub half_extents: Vec3,
    pub rotation: Quat,
}

impl CaptureBox {
    /// A box along the world axes.
    pub fn axis_aligned(centre: WorldPos, half_extents: Vec3) -> Self {
        Self {
            centre,
            half_extents,
            rotation: Quat::IDENTITY,
        }
    }

    /// The box's unit axes in the world.
    pub fn axes(&self) -> [Vec3; 3] {
        [Vec3::X, Vec3::Y, Vec3::Z].map(|a| self.rotation.rotate(a).normalize_or_zero())
    }

    /// The volume in cubic metres.
    pub fn volume(&self) -> f32 {
        8.0 * self.half_extents.x * self.half_extents.y * self.half_extents.z
    }

    /// The distance from `p` to the box, 0 inside.
    pub fn distance(&self, p: WorldPos) -> f32 {
        let q = p.relative_to(self.centre);
        let [ax, ay, az] = self.axes();
        let h = self.half_extents;
        let out = |v: f32, half: f32| (v.abs() - half).max(0.0);
        let d = Vec3::new(
            out(q.dot(ax), h.x),
            out(q.dot(ay), h.y),
            out(q.dot(az), h.z),
        );
        d.length()
    }
}

/// Where a capture is seen from, the box it covers, how far inside the box its weight reaches
/// 1, and its face size (a power of two, [`MIN_CAPTURE_FACE`] to [`MAX_CAPTURE_FACE`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureDesc {
    pub position: WorldPos,
    pub bounds: CaptureBox,
    pub blend_m: f32,
    pub face_size: u32,
}

impl CaptureDesc {
    /// 128 texels a face and a 1 m blend margin.
    pub fn new(position: WorldPos, bounds: CaptureBox) -> Self {
        Self {
            position,
            bounds,
            blend_m: 1.0,
            face_size: 128,
        }
    }

    pub fn with_face_size(mut self, face_size: u32) -> Self {
        self.face_size = face_size;
        self
    }

    pub fn with_blend(mut self, blend_m: f32) -> Self {
        self.blend_m = blend_m;
        self
    }

    /// Mips down to [`LAST_MIP_FACE`] texels a face.
    pub fn mips(&self) -> u32 {
        mips_for(self.face_size)
    }

    /// Why the description cannot make a capture, if it cannot.
    pub fn check(&self) -> Result<(), LightingError> {
        let bad = |why: &str| Err(LightingError::BadCapture(why.to_string()));
        let s = self.face_size;
        if !s.is_power_of_two() || !(MIN_CAPTURE_FACE..=MAX_CAPTURE_FACE).contains(&s) {
            return bad("the face size must be a power of two from 8 to 1024");
        }
        let h = self.bounds.half_extents;
        if ![h.x, h.y, h.z].iter().all(|v| v.is_finite() && *v > 0.0) {
            return bad("the box's half extents must be positive");
        }
        if !(self.blend_m.is_finite() && self.blend_m >= 0.0) {
            return bad("the blend margin must be 0 or more");
        }
        let finite = |p: WorldPos| [p.0.x, p.0.y, p.0.z].iter().all(|v| v.is_finite());
        if !finite(self.position) || !finite(self.bounds.centre) {
            return bad("the position and the box's centre must be finite");
        }
        if !self.bounds.rotation.is_normalized() {
            return bad("the box's rotation must be a unit quaternion");
        }
        Ok(())
    }

    /// The capture as a view's block lists it, relative to `origin`.
    pub fn gpu(&self, origin: WorldPos, slot: u32) -> GpuCapture {
        GpuCapture {
            position: self.position.relative_to(origin),
            centre: self.bounds.centre.relative_to(origin),
            axes: self.bounds.axes(),
            half_extents: self.bounds.half_extents,
            blend_m: self.blend_m,
            slot,
            max_lod: self.mips().saturating_sub(1) as f32,
        }
    }
}

/// Mips from `face_size` down to [`LAST_MIP_FACE`] texels a face.
pub fn mips_for(face_size: u32) -> u32 {
    (face_size.max(LAST_MIP_FACE) / LAST_MIP_FACE).ilog2() + 1
}

/// The direction through the centre of texel `(i, j)` (row `j` from the top) of `face` of a
/// cube `size` texels across, not normalised, in the GPU's cube convention.
pub fn cube_texel_dir(face: usize, i: u32, j: u32, size: u32) -> Vec3 {
    let s = size.max(1) as f32;
    let u = (i as f32 + 0.5) / s * 2.0 - 1.0;
    let v = (j as f32 + 0.5) / s * 2.0 - 1.0;
    cube_face_dir(face, u, v)
}

/// The direction through face coordinates `(u, v)` (−1 to 1, `v` down) of `face`, not
/// normalised, in the GPU's cube convention.
pub fn cube_face_dir(face: usize, u: f32, v: f32) -> Vec3 {
    match face {
        0 => Vec3::new(1.0, -v, -u),
        1 => Vec3::new(-1.0, -v, u),
        2 => Vec3::new(u, 1.0, v),
        3 => Vec3::new(u, -1.0, -v),
        4 => Vec3::new(u, -v, 1.0),
        _ => Vec3::new(-u, -v, -1.0),
    }
}

/// The face and the coordinates in it (0 to 1, `v` down) that direction `d` reads, as the GPU
/// picks them; the inverse of [`cube_texel_dir`].
pub fn cube_face_uv(d: Vec3) -> (usize, f32, f32) {
    let (ax, ay, az) = (d.x.abs(), d.y.abs(), d.z.abs());
    let (face, sc, tc, ma) = if ax >= ay && ax >= az {
        if d.x > 0.0 {
            (0, -d.z, -d.y, ax)
        } else {
            (1, d.z, -d.y, ax)
        }
    } else if ay >= az {
        if d.y > 0.0 {
            (2, d.x, d.z, ay)
        } else {
            (3, d.x, -d.z, ay)
        }
    } else if d.z > 0.0 {
        (4, d.x, -d.y, az)
    } else {
        (5, -d.x, -d.y, az)
    };
    let ma = ma.max(1e-30);
    (face, 0.5 * (sc / ma + 1.0), 0.5 * (tc / ma + 1.0))
}

/// The solid angle of a texel whose centre is at face coordinates `(u, v)` (−1 to 1) of a
/// face `size` texels across, to first order: `(2 / size)² / (1 + u² + v²)^1.5`. Only
/// arithmetic and a square root, so it is the same everywhere.
fn texel_solid_angle(u: f32, v: f32, size: u32) -> f32 {
    let t = 2.0 / size as f32;
    let r2 = 1.0 + u * u + v * v;
    t * t / (r2 * r2.sqrt())
}

fn normalize(v: Vec3) -> Vec3 {
    let len = v.dot(v).sqrt();
    v * (1.0 / len.max(1e-30))
}

/// The GGX prefilter of one capture: a box pyramid of its radiance, and each prefiltered mip's
/// texels computed from it one at a time, so a cook can spread them over workers.
pub struct Prefilter {
    face_size: u32,
    mips: u32,
    /// The radiance box-filtered to each mip's size.
    pyramid: Vec<Vec<[f32; 3]>>,
}

impl Prefilter {
    /// `base` is six faces of `face_size`² texels.
    pub fn new(face_size: u32, base: &[Vec<[f32; 3]>; 6]) -> Self {
        let mips = mips_for(face_size);
        let mut level: Vec<[f32; 3]> = base.iter().flatten().copied().collect();
        let mut pyramid = Vec::with_capacity(mips as usize);
        let mut size = face_size;
        for _ in 0..mips {
            let half = (size / 2).max(1);
            let mut next = vec![[0.0f32; 3]; 6 * (half * half) as usize];
            for f in 0..6 {
                for j in 0..half {
                    for i in 0..half {
                        let at = |x: u32, y: u32| level[(f * size * size + y * size + x) as usize];
                        let quad = [
                            at(2 * i, 2 * j),
                            at(2 * i + 1, 2 * j),
                            at(2 * i, 2 * j + 1),
                            at(2 * i + 1, 2 * j + 1),
                        ];
                        let out = &mut next[(f * half * half + j * half + i) as usize];
                        for c in 0..3 {
                            out[c] = (quad[0][c] + quad[1][c] + quad[2][c] + quad[3][c]) * 0.25;
                        }
                    }
                }
            }
            pyramid.push(std::mem::replace(&mut level, next));
            size = half;
        }
        Self {
            face_size,
            mips,
            pyramid,
        }
    }

    pub fn mips(&self) -> u32 {
        self.mips
    }

    /// Texels across a face at `mip`.
    pub fn size(&self, mip: u32) -> u32 {
        (self.face_size >> mip).max(1)
    }

    /// Texels in `mip` (six faces).
    pub fn texels(&self, mip: u32) -> usize {
        let s = self.size(mip) as usize;
        6 * s * s
    }

    /// The pyramid level mip `mip` is prefiltered from: one level finer than itself, but mip
    /// 1 from its own size (mip 0 is the radiance itself).
    fn source(&self, mip: u32) -> u32 {
        mip.saturating_sub(1).max(1).min(self.mips - 1)
    }

    /// Texel `index` (face-major, rows from the top) of `mip`: the radiance itself at mip 0;
    /// otherwise every texel of the source level weighted by `D(h) (n·l) dω` with n = v the
    /// texel's direction and roughness `mip / (mips − 1)`, normalised by the weights' sum.
    pub fn texel(&self, mip: u32, index: usize) -> [f32; 3] {
        if mip == 0 {
            return self.pyramid[0][index];
        }
        let size = self.size(mip);
        let per_face = (size * size) as usize;
        let face = index / per_face;
        let (i, j) = (
            (index % per_face) as u32 % size,
            (index % per_face) as u32 / size,
        );
        let n = normalize(cube_texel_dir(face, i, j, size));
        let roughness = mip as f32 / (self.mips - 1).max(1) as f32;
        let a = roughness * roughness;
        let a2 = a * a;
        let src = self.source(mip);
        let ss = self.size(src);
        let level = &self.pyramid[src as usize];
        let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
        for f in 0..6 {
            for y in 0..ss {
                for x in 0..ss {
                    let d = cube_texel_dir(f, x, y, ss);
                    let len2 = d.dot(d);
                    let l = d * (1.0 / len2.sqrt());
                    let nl = n.dot(l);
                    if nl <= 0.0 {
                        continue;
                    }
                    // n = v, so h = normalize(n + l) and (n·h)² = (1 + n·l) / 2.
                    let nh2 = 0.5 * (1.0 + nl);
                    let k = nh2 * (a2 - 1.0) + 1.0;
                    let dist = a2 / (PI * k * k);
                    let u = (x as f32 + 0.5) / ss as f32 * 2.0 - 1.0;
                    let v = (y as f32 + 0.5) / ss as f32 * 2.0 - 1.0;
                    let w = dist * nl * texel_solid_angle(u, v, ss);
                    let r = level[(f as u32 * ss * ss + y * ss + x) as usize];
                    for c in 0..3 {
                        sum[c] += r[c] * w;
                    }
                    weight += w;
                }
            }
        }
        let inv = 1.0 / weight.max(1e-30);
        sum.map(|s| s * inv)
    }

    /// Every texel of `mip`, in order, on this thread.
    pub fn level(&self, mip: u32) -> Vec<[f32; 3]> {
        (0..self.texels(mip)).map(|t| self.texel(mip, t)).collect()
    }
}

/// The GGX prefilter of six faces of `face_size`² texels on this thread: every mip, mip 0 the
/// radiance itself. See [`Prefilter`].
pub fn prefilter_ggx(face_size: u32, base: &[Vec<[f32; 3]>; 6]) -> Vec<Vec<[f32; 3]>> {
    let p = Prefilter::new(face_size, base);
    (0..p.mips()).map(|m| p.level(m)).collect()
}

/// How a capture's texels are stored, in memory, in `MRCP` and on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureEncoding {
    /// RGB halves; uploaded as `Rgba16Float` (8 bytes a texel on the GPU).
    Half,
    /// BC6H unsigned blocks, 4×4 texels in 16 bytes, as the texture cook encodes them (LGT-25);
    /// uploaded as they are (1 byte a texel), or decoded to `Rgba16Float` on a GPU without BC.
    Bc6h,
}

impl CaptureEncoding {
    pub fn as_str(self) -> &'static str {
        match self {
            CaptureEncoding::Half => "half",
            CaptureEncoding::Bc6h => "bc6h",
        }
    }

    pub(crate) fn byte(self) -> u8 {
        match self {
            CaptureEncoding::Half => 0,
            CaptureEncoding::Bc6h => 1,
        }
    }

    pub(crate) fn from_byte(b: u8) -> Option<Self> {
        match b {
            0 => Some(CaptureEncoding::Half),
            1 => Some(CaptureEncoding::Bc6h),
            _ => None,
        }
    }
}

/// The GPU bytes of one capture slot of `face_size` texels a face with every mip: what
/// `r.gi.capture_slots` multiplies. BC6H is uploaded as it is; halves as `Rgba16Float`.
pub fn capture_slot_bytes(face_size: u32, encoding: CaptureEncoding) -> u64 {
    let texels: u64 = (0..mips_for(face_size))
        .map(|m| 6 * u64::from(face_size >> m).pow(2))
        .sum();
    match encoding {
        CaptureEncoding::Half => texels * 8,
        CaptureEncoding::Bc6h => texels,
    }
}

/// BC6H blocks across one face of a level `size` texels across.
fn blocks_across(size: u32) -> usize {
    size.div_ceil(4) as usize
}

/// Block `block` of a level `size` texels across (six faces, face-major, rows from the top),
/// numbered face by face and row-major in each face: its 16 texels, row-major, as
/// `euc_asset_pipeline::bc6h_encode_block` takes them. `size` is a multiple of 4.
pub fn block_texels(level: &[[f32; 3]], size: u32, block: usize) -> [[f32; 3]; 16] {
    let across = blocks_across(size);
    let per_face = across * across;
    let (face, b) = (block / per_face, block % per_face);
    let (bx, by) = (b % across * 4, b / across * 4);
    let size = size as usize;
    std::array::from_fn(|k| level[face * size * size + (by + k / 4) * size + bx + k % 4])
}

/// A capture's texels, compact: every mip, six faces each, face-major, rows from the top.
#[derive(Clone, Debug, PartialEq)]
enum Texels {
    /// RGB half bit patterns, texel by texel.
    Half(Vec<Vec<[u16; 3]>>),
    /// BC6H blocks, face by face, row-major in each face.
    Bc6h(Vec<Vec<u8>>),
}

impl Texels {
    /// Every mip, in order: RGB halves texel by texel, or the blocks.
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Texels::Half(levels) => {
                for c in levels.iter().flatten().flatten() {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            Texels::Bc6h(levels) => {
                for l in levels {
                    out.extend_from_slice(l);
                }
            }
        }
    }
}

/// A baked reflection capture: its description and its mips (each six faces, face-major,
/// rows from the top), as halves or BC6H blocks ([`CaptureEncoding`]). Every read
/// ([`Self::texel`], [`Self::sample`]) gives the value as stored, which is what the GPU reads.
#[derive(Clone, Debug, PartialEq)]
pub struct ReflectionCapture {
    pub desc: CaptureDesc,
    texels: Texels,
    /// The light terms a relightable capture carries (LGT-31).
    relight: Option<Arc<CaptureTerms>>,
}

/// A relightable baked capture's light terms (LGT-31). The radiance a bake holds is linear in
/// its sources, per channel, and so is every prefiltered mip, so the bake keeps, beside the
/// capture, what each source gives at unit strength: `terms[0]` the static sources (emitters
/// and point lights, as baked), `terms[1]` the upper sky and `terms[2]` the lower sky (per nit
/// of each hemisphere), then one term a sun key (per lux, the sun toward `sun_keys[k]`). Under
/// any light the capture is the sum of the terms times [`Self::weights`]
/// ([`ReflectionCapture::relit`]). Every term has the capture's description, mips and
/// encoding.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureTerms {
    /// The light the capture's own mips were baked under.
    pub bake_light: CaptureLight,
    /// Unit directions toward the sun of the sun terms, in order.
    pub sun_keys: Vec<Vec3>,
    pub terms: Vec<ReflectionCapture>,
}

/// The terms before the sun keys': static, upper sky, lower sky.
pub const FIXED_TERMS: usize = 3;

/// The sun keys that light a sun toward unit `to_sun`, with their shares: the nearest key
/// alone when the sun is on it or there is one key; else the two nearest keys by angle, each
/// weighted by the other's angle, so the share moves linearly along the arc between them.
pub fn sun_key_shares(keys: &[Vec3], to_sun: Vec3) -> Vec<(usize, f32)> {
    let to_sun = to_sun.normalize_or_zero();
    if keys.is_empty() || to_sun == Vec3::ZERO {
        return Vec::new();
    }
    let angle = |k: &Vec3| k.normalize_or_zero().dot(to_sun).clamp(-1.0, 1.0).acos();
    let mut order: Vec<(f32, usize)> = keys.iter().map(angle).zip(0..).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let (a, i) = order[0];
    match order.get(1) {
        Some(&(b, j)) if a > 1e-6 => vec![(i, b / (a + b)), (j, a / (a + b))],
        _ => vec![(i, 1.0)],
    }
}

/// The largest finite half: a relit texel is clamped to it, on the CPU and the GPU.
pub const HALF_MAX: f32 = 65504.0;

/// One relit texel: the terms' texels (`texel(k)`) times `weights`, summed in term order,
/// clamped to 0 and [`HALF_MAX`] (`lighting.capture_relight` sums in the same order).
pub fn relight_texel(weights: &[[f32; 3]], texel: impl Fn(usize) -> [f32; 3]) -> [f32; 3] {
    let mut sum = [0.0f32; 3];
    for (k, w) in weights.iter().enumerate() {
        let t = texel(k);
        for c in 0..3 {
            sum[c] += w[c] * t[c];
        }
    }
    sum.map(|v| v.clamp(0.0, HALF_MAX))
}

impl CaptureTerms {
    /// The colour each term is scaled by under `light`: 1 for the static term, the two sky
    /// radiances, and the sun's colour times its illuminance shared between the nearest sun
    /// keys ([`sun_key_shares`]); 0 for the other keys, or every key without a sun.
    pub fn weights(&self, light: &CaptureLight) -> Vec<[f32; 3]> {
        let mut w = vec![[1.0; 3], light.sky, light.sky_lower];
        w.resize(FIXED_TERMS + self.sun_keys.len(), [0.0; 3]);
        if let Some(travel) = light.sun_direction {
            for (k, share) in sun_key_shares(&self.sun_keys, travel * -1.0) {
                w[FIXED_TERMS + k] = light.sun.map(|c| c * share);
            }
        }
        w
    }
}

impl ReflectionCapture {
    /// Prefilters six faces of radiance (`face_size`² texels each, in nits) into a capture of
    /// halves.
    pub fn from_faces(desc: CaptureDesc, faces: [Vec<[f32; 3]>; 6]) -> Result<Self, LightingError> {
        desc.check()?;
        let per_face = (desc.face_size * desc.face_size) as usize;
        if faces.iter().any(|f| f.len() != per_face) {
            return Err(LightingError::BadCapture(format!(
                "a face of a {0}² capture needs {per_face} texels",
                desc.face_size
            )));
        }
        Self::from_levels(desc, prefilter_ggx(desc.face_size, &faces))
    }

    /// A capture of halves from mips already prefiltered (as [`Prefilter`] makes them).
    pub fn from_levels(
        desc: CaptureDesc,
        levels: Vec<Vec<[f32; 3]>>,
    ) -> Result<Self, LightingError> {
        desc.check()?;
        let mips = desc.mips();
        let sizes_ok = levels.len() == mips as usize
            && levels.iter().enumerate().all(|(m, l)| {
                let s = (desc.face_size >> m) as usize;
                l.len() == 6 * s * s
            });
        if !sizes_ok {
            return Err(LightingError::BadCapture(
                "the levels do not match the face size".into(),
            ));
        }
        if levels.iter().flatten().flatten().any(|v| !v.is_finite()) {
            return Err(LightingError::BadCapture("a texel is not finite".into()));
        }
        let levels = levels
            .into_iter()
            .map(|l| {
                l.into_iter()
                    .map(|t| t.map(|c| f32_to_f16(c.max(0.0))))
                    .collect()
            })
            .collect();
        Ok(Self {
            desc,
            texels: Texels::Half(levels),
            relight: None,
        })
    }

    /// A capture of BC6H blocks: every mip's blocks, face by face and row-major in each face
    /// ([`block_texels`] numbers them), each as `euc_asset_pipeline::bc6h_encode_block` writes
    /// it. Blocks the run time cannot decode are refused.
    pub fn from_bc6h(desc: CaptureDesc, blocks: Vec<Vec<u8>>) -> Result<Self, LightingError> {
        desc.check()?;
        let mips = desc.mips();
        let sizes_ok = blocks.len() == mips as usize
            && blocks.iter().enumerate().all(|(m, l)| {
                let across = blocks_across(desc.face_size >> m);
                l.len() == 6 * across * across * 16
            });
        if !sizes_ok {
            return Err(LightingError::BadCapture(
                "the blocks do not match the face size".into(),
            ));
        }
        for block in blocks.iter().flat_map(|l| l.as_chunks::<16>().0) {
            bc6h_decode_block(block).map_err(|e| LightingError::BadCapture(e.to_string()))?;
        }
        Ok(Self {
            desc,
            texels: Texels::Bc6h(blocks),
            relight: None,
        })
    }

    pub fn mips(&self) -> u32 {
        match &self.texels {
            Texels::Half(l) => l.len() as u32,
            Texels::Bc6h(l) => l.len() as u32,
        }
    }

    pub fn encoding(&self) -> CaptureEncoding {
        match self.texels {
            Texels::Half(_) => CaptureEncoding::Half,
            Texels::Bc6h(_) => CaptureEncoding::Bc6h,
        }
    }

    /// Texels across a face at `mip`.
    fn size(&self, mip: u32) -> u32 {
        (self.desc.face_size >> mip).max(1)
    }

    /// Texel `index` (face-major, rows from the top) of mip `mip`, as stored.
    pub fn texel(&self, mip: u32, index: usize) -> [f32; 3] {
        match &self.texels {
            Texels::Half(levels) => levels[mip as usize][index].map(f16_to_f32),
            Texels::Bc6h(levels) => {
                let size = self.size(mip) as usize;
                let (face, at) = (index / (size * size), index % (size * size));
                let (x, y) = (at % size, at / size);
                let across = blocks_across(size as u32);
                let block = (face * across + y / 4) * across + x / 4;
                let bytes = &levels[mip as usize][block * 16..block * 16 + 16];
                let bytes: &[u8; 16] = bytes.try_into().expect("16 bytes");
                // Every block was decoded when the capture was made.
                bc6h_decode_block(bytes)
                    .map_or([0.0; 3], |t| t[(y % 4) * 4 + x % 4].map(f16_to_f32))
            }
        }
    }

    /// Mip `mip` as stored, decoded: six faces, face-major, rows from the top.
    pub fn level(&self, mip: u32) -> Vec<[f32; 3]> {
        match &self.texels {
            Texels::Half(levels) => levels[mip as usize]
                .iter()
                .map(|t| t.map(f16_to_f32))
                .collect(),
            Texels::Bc6h(_) => self
                .decoded(mip)
                .into_iter()
                .map(|t| t.map(f16_to_f32))
                .collect(),
        }
    }

    /// Mip `mip` of a BC6H capture as half bit patterns, texel by texel.
    fn decoded(&self, mip: u32) -> Vec<[u16; 3]> {
        let Texels::Bc6h(levels) = &self.texels else {
            return Vec::new();
        };
        let size = self.size(mip) as usize;
        let across = blocks_across(size as u32);
        let mut out = vec![[0u16; 3]; 6 * size * size];
        for (block, bytes) in levels[mip as usize].as_chunks::<16>().0.iter().enumerate() {
            let Ok(texels) = bc6h_decode_block(bytes) else {
                continue;
            };
            let (face, b) = (block / (across * across), block % (across * across));
            let (bx, by) = (b % across * 4, b / across * 4);
            for (k, t) in texels.iter().enumerate() {
                let (x, y) = (bx + k % 4, by + k / 4);
                if x < size && y < size {
                    out[face * size * size + y * size + x] = *t;
                }
            }
        }
        out
    }

    /// Mip `mip` as `Rgba16Float` texels (alpha 1), face-major, rows from the top: what the
    /// run time uploads for halves, and for BC6H on a GPU without BC support.
    pub fn rgba16f(&self, mip: u32) -> Vec<u8> {
        let one = f32_to_f16(1.0).to_le_bytes();
        let halves = match &self.texels {
            Texels::Half(levels) => levels[mip as usize].clone(),
            Texels::Bc6h(_) => self.decoded(mip),
        };
        let mut out = Vec::with_capacity(halves.len() * 8);
        for t in &halves {
            for c in t {
                out.extend_from_slice(&c.to_le_bytes());
            }
            out.extend_from_slice(&one);
        }
        out
    }

    /// Mip `mip`'s BC6H blocks, face by face, as the run time uploads them; `None` for halves.
    pub fn bc6h(&self, mip: u32) -> Option<&[u8]> {
        match &self.texels {
            Texels::Half(_) => None,
            Texels::Bc6h(levels) => levels.get(mip as usize).map(Vec::as_slice),
        }
    }

    /// The capture with light terms (LGT-31), which must match it: one term more than three
    /// a sun key, at most [`MAX_SUN_KEYS`] keys, each a non-zero finite direction (made unit),
    /// and every term of this capture's description, mips and encoding, with no terms of its
    /// own.
    pub fn with_terms(mut self, mut terms: CaptureTerms) -> Result<Self, LightingError> {
        let bad = |why: &str| Err(LightingError::BadCapture(why.into()));
        if terms.sun_keys.len() > MAX_SUN_KEYS {
            return bad("a capture has at most 13 sun keys");
        }
        if terms.terms.len() != FIXED_TERMS + terms.sun_keys.len() {
            return bad("a capture's terms are three and one a sun key");
        }
        for k in &mut terms.sun_keys {
            let unit = k.normalize_or_zero();
            if !(k.x.is_finite() && k.y.is_finite() && k.z.is_finite()) || unit == Vec3::ZERO {
                return bad("a sun key is not a direction");
            }
            // A unit key is kept as it is, so a capture read back has the same bits.
            if (k.dot(*k).sqrt() - 1.0).abs() > 1e-6 {
                *k = unit;
            }
        }
        let l = &terms.bake_light;
        let finite = |v: [f32; 3]| v.iter().all(|c| c.is_finite());
        if !(finite(l.sun) && finite(l.sky) && finite(l.sky_lower))
            || l.sun_direction.is_some_and(|d| !finite([d.x, d.y, d.z]))
        {
            return bad("the bake's light is not finite");
        }
        let fits = |t: &ReflectionCapture| {
            t.desc == self.desc
                && t.mips() == self.mips()
                && t.encoding() == self.encoding()
                && t.relight.is_none()
        };
        if !terms.terms.iter().all(fits) {
            return bad("a term does not match its capture");
        }
        self.relight = Some(Arc::new(terms));
        Ok(self)
    }

    /// The capture's own mips with no light terms: what an unrelit pool holds of it, and the
    /// part a capture's terms are put back on (LGT-27).
    pub fn without_terms(&self) -> ReflectionCapture {
        Self {
            desc: self.desc,
            texels: self.texels.clone(),
            relight: None,
        }
    }

    /// Whether `other` has this capture's description and own mips, bit for bit, whatever
    /// their light terms.
    pub fn same_mips(&self, other: &ReflectionCapture) -> bool {
        self.desc == other.desc && self.texels == other.texels
    }

    /// The light terms of a relightable capture (LGT-31).
    pub fn terms(&self) -> Option<&CaptureTerms> {
        self.relight.as_deref()
    }

    /// The capture under `light`, as halves, from its terms: every texel of every mip
    /// [`relight_texel`] of the terms' texels as stored and [`CaptureTerms::weights`]. The CPU
    /// twin of `lighting.capture_relight`. An error for a capture without terms.
    pub fn relit(&self, light: &CaptureLight) -> Result<ReflectionCapture, LightingError> {
        let terms = self
            .terms()
            .ok_or_else(|| LightingError::BadCapture("the capture has no light terms".into()))?;
        let weights = terms.weights(light);
        let levels = (0..self.mips())
            .map(|m| {
                let levels: Vec<Vec<[f32; 3]>> = terms.terms.iter().map(|t| t.level(m)).collect();
                (0..levels[0].len())
                    .map(|i| relight_texel(&weights, |k| levels[k][i]))
                    .collect()
            })
            .collect();
        ReflectionCapture::from_levels(self.desc, levels)
    }

    /// The cooked bytes: `magic "MRCP", version u16` (2, or 3 with light terms), the position
    /// and box centre (3 × f64 each), half extents (3 × f32), rotation (x, y, z, w f32), blend
    /// f32, face size u32, mips u32, the encoding u8 (0 halves, 1 BC6H), then every mip: its
    /// texels as RGB halves, or its BC6H blocks face by face, row-major in each face;
    /// little-endian. Version 3 (LGT-31) then holds the bake's light (a sun u8 0 or 1, its
    /// direction of travel, its colour, the upper and lower sky, 3 × f32 each), the sun keys
    /// (a count u32, then 3 × f32 each), and every term's mips as the capture's.
    pub fn to_bytes(&self) -> Vec<u8> {
        let d = &self.desc;
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        let version = if self.relight.is_some() {
            VERSION_TERMS
        } else {
            VERSION
        };
        out.extend_from_slice(&version.to_le_bytes());
        for p in [d.position, d.bounds.centre] {
            for v in [p.0.x, p.0.y, p.0.z] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        let h = d.bounds.half_extents;
        let r = d.bounds.rotation;
        for v in [h.x, h.y, h.z, r.x, r.y, r.z, r.w, d.blend_m] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&d.face_size.to_le_bytes());
        out.extend_from_slice(&self.mips().to_le_bytes());
        out.push(self.encoding().byte());
        self.texels.write(&mut out);
        if let Some(terms) = &self.relight {
            let l = &terms.bake_light;
            out.push(u8::from(l.sun_direction.is_some()));
            let dir = l.sun_direction.unwrap_or(Vec3::ZERO);
            let floats = [dir.x, dir.y, dir.z]
                .into_iter()
                .chain(l.sun)
                .chain(l.sky)
                .chain(l.sky_lower);
            for v in floats {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&(terms.sun_keys.len() as u32).to_le_bytes());
            for k in &terms.sun_keys {
                for v in [k.x, k.y, k.z] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            for t in &terms.terms {
                t.texels.write(&mut out);
            }
        }
        out
    }

    /// Reads [`Self::to_bytes`]; never panics. `MRCP` v1 (LGT-17's, halves only) is refused:
    /// the bake step's version changed with it, so no cache holds it.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LightingError> {
        let bad = || LightingError::BadCapture("not a reflection capture of this version".into());
        let mut at = 0usize;
        let mut take = |n: usize| -> Result<&[u8], LightingError> {
            let s = bytes.get(at..at + n).ok_or_else(bad)?;
            at += n;
            Ok(s)
        };
        if take(4)? != MAGIC {
            return Err(bad());
        }
        let version = u16::from_le_bytes(take(2)?.try_into().map_err(|_| bad())?);
        if version != VERSION && version != VERSION_TERMS {
            return Err(bad());
        }
        let mut f64s = [0.0f64; 6];
        for v in &mut f64s {
            *v = f64::from_le_bytes(take(8)?.try_into().map_err(|_| bad())?);
        }
        let mut f32s = [0.0f32; 8];
        for v in &mut f32s {
            *v = f32::from_le_bytes(take(4)?.try_into().map_err(|_| bad())?);
        }
        let face_size = u32::from_le_bytes(take(4)?.try_into().map_err(|_| bad())?);
        let mips = u32::from_le_bytes(take(4)?.try_into().map_err(|_| bad())?);
        let encoding = CaptureEncoding::from_byte(take(1)?[0]).ok_or_else(bad)?;
        let desc = CaptureDesc {
            position: WorldPos(DVec3::new(f64s[0], f64s[1], f64s[2])),
            bounds: CaptureBox {
                centre: WorldPos(DVec3::new(f64s[3], f64s[4], f64s[5])),
                half_extents: Vec3::new(f32s[0], f32s[1], f32s[2]),
                rotation: Quat {
                    x: f32s[3],
                    y: f32s[4],
                    z: f32s[5],
                    w: f32s[6],
                },
            },
            blend_m: f32s[7],
            face_size,
        };
        desc.check()?;
        if mips != desc.mips() {
            return Err(bad());
        }
        let mut capture = Self::read_texels(desc, encoding, &mut take)?;
        if version == VERSION_TERMS {
            let sun = take(1)?[0];
            let mut floats = [0.0f32; 12];
            for v in &mut floats {
                *v = f32::from_le_bytes(take(4)?.try_into().map_err(|_| bad())?);
            }
            let three = |i: usize| [floats[i], floats[i + 1], floats[i + 2]];
            let bake_light = CaptureLight {
                sun_direction: match sun {
                    0 => None,
                    1 => Some(Vec3::new(floats[0], floats[1], floats[2])),
                    _ => return Err(bad()),
                },
                sun: three(3),
                sky: three(6),
                sky_lower: three(9),
            };
            let keys = u32::from_le_bytes(take(4)?.try_into().map_err(|_| bad())?) as usize;
            if keys > MAX_SUN_KEYS {
                return Err(bad());
            }
            let mut sun_keys = Vec::with_capacity(keys);
            for _ in 0..keys {
                let mut k = [0.0f32; 3];
                for v in &mut k {
                    *v = f32::from_le_bytes(take(4)?.try_into().map_err(|_| bad())?);
                }
                sun_keys.push(Vec3::new(k[0], k[1], k[2]));
            }
            let mut terms = Vec::with_capacity(FIXED_TERMS + keys);
            for _ in 0..FIXED_TERMS + keys {
                terms.push(Self::read_texels(desc, encoding, &mut take)?);
            }
            capture = capture.with_terms(CaptureTerms {
                bake_light,
                sun_keys,
                terms,
            })?;
        }
        if at != bytes.len() {
            return Err(bad());
        }
        Ok(capture)
    }

    /// Every mip of a capture of `desc` in `encoding`, as [`Texels::write`] wrote them.
    fn read_texels<'b>(
        desc: CaptureDesc,
        encoding: CaptureEncoding,
        take: &mut impl FnMut(usize) -> Result<&'b [u8], LightingError>,
    ) -> Result<Self, LightingError> {
        let bad = || LightingError::BadCapture("not a reflection capture of this version".into());
        let (face_size, mips) = (desc.face_size, desc.mips());
        match encoding {
            CaptureEncoding::Half => {
                let mut levels = Vec::with_capacity(mips as usize);
                for m in 0..mips {
                    let s = (face_size >> m) as usize;
                    let raw = take(6 * s * s * 6)?;
                    let level: Vec<[u16; 3]> = raw
                        .as_chunks::<6>()
                        .0
                        .iter()
                        .map(|t| {
                            std::array::from_fn(|c| u16::from_le_bytes([t[2 * c], t[2 * c + 1]]))
                        })
                        .collect();
                    levels.push(level);
                }
                if levels
                    .iter()
                    .flatten()
                    .flatten()
                    .any(|h| !f16_to_f32(*h).is_finite())
                {
                    return Err(bad());
                }
                Ok(Self {
                    desc,
                    texels: Texels::Half(levels),
                    relight: None,
                })
            }
            CaptureEncoding::Bc6h => {
                let mut levels = Vec::with_capacity(mips as usize);
                for m in 0..mips {
                    let across = blocks_across(face_size >> m);
                    levels.push(take(6 * across * across * 16)?.to_vec());
                }
                Self::from_bc6h(desc, levels)
            }
        }
    }

    /// Mip `mip` read bilinearly in direction `d` (clamped at the face's edges), as the GPU's
    /// linear sampler reads it inside a face.
    pub fn sample_mip(&self, mip: u32, d: Vec3) -> [f32; 3] {
        let mip = mip.min(self.mips() - 1);
        let size = self.size(mip);
        let (face, u, v) = cube_face_uv(d);
        let (x, y) = (u * size as f32 - 0.5, v * size as f32 - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let top = size as i64 - 1;
        let at = |dx: i64, dy: i64| {
            let xi = (x0 as i64 + dx).clamp(0, top) as u32;
            let yi = (y0 as i64 + dy).clamp(0, top) as u32;
            self.texel(mip, (face as u32 * size * size + yi * size + xi) as usize)
        };
        let lerp = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
        };
        lerp(
            lerp(at(0, 0), at(1, 0), fx),
            lerp(at(0, 1), at(1, 1), fx),
            fy,
        )
    }

    /// The capture read in direction `d` at fractional mip `lod`, trilinear: the GPU's read.
    pub fn sample(&self, d: Vec3, lod: f32) -> [f32; 3] {
        let top = (self.mips() - 1) as f32;
        let lod = lod.clamp(0.0, top);
        let m0 = lod.floor();
        let t = lod - m0;
        let a = self.sample_mip(m0 as u32, d);
        if t <= 0.0 {
            return a;
        }
        let b = self.sample_mip(m0 as u32 + 1, d);
        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
    }

    /// The capture's share at `p` (see `euc_renderer::GpuCapture::weight`).
    pub fn weight(&self, p: WorldPos) -> f32 {
        let origin = self.desc.bounds.centre;
        self.desc.gpu(origin, 0).weight(p.relative_to(origin))
    }

    /// The direction to read the capture in for a ray from `p` along unit `d` (see
    /// `euc_renderer::GpuCapture::lookup_dir`).
    pub fn lookup_dir(&self, p: WorldPos, d: Vec3) -> Vec3 {
        let origin = self.desc.bounds.centre;
        self.desc
            .gpu(origin, 0)
            .lookup_dir(p.relative_to(origin), d)
    }
}

/// The reflected radiance along unit `d` from `p` on a surface of `roughness`, as shading
/// blends `captures` (in their order) over `fallback` (the probes' or the sky's radiance along
/// `d`), with or without the `roughness_correction` for the distance to each box wall
/// (LGT-28, `r.gi.capture_roughness_correction`): the CPU twin of the resolve's and the
/// forward contract's capture blend.
pub fn capture_specular(
    captures: &[&ReflectionCapture],
    p: WorldPos,
    d: Vec3,
    roughness: f32,
    fallback: [f32; 3],
    roughness_correction: bool,
) -> [f32; 3] {
    let block = CaptureBlock {
        captures: captures
            .iter()
            .enumerate()
            .map(|(i, c)| c.desc.gpu(p, i as u32))
            .collect(),
        roughness_correction,
        lists: None,
    };
    block.specular(Vec3::ZERO, d, roughness, fallback, |g, dir, lod| {
        captures[g.slot as usize].sample(dir, lod)
    })
}

/// A capture's name in a lighting handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CaptureId(pub u64);

/// A placed capture and its version (a replaced capture is uploaded again).
#[derive(Clone, Debug)]
pub struct PlacedCapture {
    pub desc: CaptureDesc,
    /// The baked texels; `None` for a run-time capture (LGT-24), which is rendered into its
    /// slot.
    pub baked: Option<Arc<ReflectionCapture>>,
    pub generation: u64,
    /// Bumped when a baked capture's light terms are swapped in place
    /// (`LightingHandle::set_reflection_capture_terms`, LGT-27): its slot is relit, not
    /// uploaded again.
    pub terms_generation: u64,
}

/// How a run-time capture is kept up to date (LGT-24).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CaptureRefresh {
    /// Rendered when placed, when its slot was lost, when asked
    /// (`LightingHandle::refresh_reflection_capture`) and when the sun or the sky changed past
    /// `r.gi.capture_relight_deg` since its last render ([`CaptureLight::moved_from`]).
    #[default]
    OnChange,
    /// Rendered again whenever the budget has room after the stale captures: for scenes that
    /// move (doors, vehicles, lights switched by scripts).
    Always,
}

/// The light a run-time capture was rendered under, or a relit capture's slot holds (LGT-31):
/// the first directional light's direction and its colour times its illuminance, and the sky's
/// two hemispheres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaptureLight {
    /// The direction the sun's light travels, as lighting's directional lights have it.
    pub sun_direction: Option<Vec3>,
    pub sun: [f32; 3],
    pub sky: [f32; 3],
    /// The sky's lower hemisphere (LGT-31).
    pub sky_lower: [f32; 3],
}

/// The share of a colour a channel may change by before a capture is rendered again.
pub const RELIGHT_COLOUR_STEP: f32 = 1.0 / 32.0;

impl CaptureLight {
    /// True when the sun appeared or went, turned more than `step_deg`, or the sun's or the
    /// sky's colour changed in a channel by more than [`RELIGHT_COLOUR_STEP`] of the larger
    /// value, since `then`.
    pub fn moved_from(&self, then: &CaptureLight, step_deg: f32) -> bool {
        let turned = match (self.sun_direction, then.sun_direction) {
            (Some(a), Some(b)) => {
                let (a, b) = (a.normalize_or_zero(), b.normalize_or_zero());
                a.dot(b).clamp(-1.0, 1.0) < step_deg.to_radians().cos()
            }
            (None, None) => false,
            _ => true,
        };
        let changed = |a: [f32; 3], b: [f32; 3]| {
            (0..3).any(|c| {
                let scale = a[c].abs().max(b[c].abs());
                (a[c] - b[c]).abs() > (scale * RELIGHT_COLOUR_STEP).max(1e-6)
            })
        };
        turned
            || changed(self.sun, then.sun)
            || changed(self.sky, then.sky)
            || changed(self.sky_lower, then.sky_lower)
    }
}

/// Faces of a cube, rendered one capture view each.
pub const CAPTURE_FACES: u32 = 6;

/// A face of a run-time capture to render this frame (LGT-24).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduledFace {
    pub id: CaptureId,
    pub generation: u64,
    pub desc: CaptureDesc,
    /// 0 to 5, in the cube order of [`cube_texel_dir`].
    pub face: u32,
    /// The capture's sixth face: its staging cube is prefiltered into its slot after it.
    pub last: bool,
    /// The light the capture is rendered under (that of the frame its first face rendered in).
    pub light: CaptureLight,
}

#[derive(Clone, Copy, Debug)]
struct RuntimeEntry {
    desc: CaptureDesc,
    refresh: CaptureRefresh,
    generation: u64,
    /// Asked for again since the render now in flight, if any, began.
    dirty: bool,
    /// The slot it was last written to, the frame its slot first held it, the frame of its
    /// last render, and the light that render was under.
    rendered: Option<(u32, u64, u64, CaptureLight)>,
}

#[derive(Clone, Copy, Debug)]
struct InFlight {
    id: CaptureId,
    generation: u64,
    next_face: u32,
    light: CaptureLight,
}

/// Which run-time captures render which faces each frame (LGT-24): at most one capture in
/// flight, its faces in order under the frame's budget; the next is chosen stale ones first,
/// then by the coverage the frame's views give it, then the oldest render, then the id. Pure
/// state: the lighting feature reports what reached a slot ([`Self::finished`]) and what lost
/// one ([`Self::forget_slot`]).
#[derive(Clone, Debug, Default)]
pub struct RuntimeCaptures {
    entries: BTreeMap<CaptureId, RuntimeEntry>,
    in_flight: Option<InFlight>,
}

impl RuntimeCaptures {
    /// Places or replaces `id` at `generation`: it renders again from its first face.
    pub fn place(
        &mut self,
        id: CaptureId,
        desc: CaptureDesc,
        refresh: CaptureRefresh,
        generation: u64,
    ) {
        self.entries.insert(
            id,
            RuntimeEntry {
                desc,
                refresh,
                generation,
                dirty: true,
                rendered: None,
            },
        );
        if self.in_flight.is_some_and(|f| f.id == id) {
            self.in_flight = None;
        }
    }

    pub fn remove(&mut self, id: CaptureId) {
        self.entries.remove(&id);
        if self.in_flight.is_some_and(|f| f.id == id) {
            self.in_flight = None;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, id: CaptureId) -> bool {
        self.entries.contains_key(&id)
    }

    /// Renders `id` again; what it holds stays readable meanwhile.
    pub fn refresh(&mut self, id: CaptureId) {
        if let Some(e) = self.entries.get_mut(&id) {
            e.dirty = true;
        }
    }

    /// The slot `id` at `generation` was written to and the frame the slot first held it
    /// (it is readable from the next frame on, whatever order the frame's passes run in), if
    /// it has been.
    pub fn rendered(&self, id: CaptureId, generation: u64) -> Option<(u32, u64)> {
        self.entries
            .get(&id)
            .filter(|e| e.generation == generation)
            .and_then(|e| e.rendered)
            .map(|r| (r.0, r.1))
    }

    /// `id`'s slot was given to another capture: it renders again before it is read.
    pub fn forget_slot(&mut self, id: CaptureId) {
        if let Some(e) = self.entries.get_mut(&id) {
            e.rendered = None;
        }
    }

    /// The faces of `id` at `generation` reached `slot` at `frame`, rendered under `light`.
    pub fn finished(
        &mut self,
        id: CaptureId,
        generation: u64,
        slot: u32,
        frame: u64,
        light: CaptureLight,
    ) {
        if let Some(e) = self.entries.get_mut(&id)
            && e.generation == generation
        {
            let since = e.rendered.filter(|r| r.0 == slot).map_or(frame, |r| r.1);
            e.rendered = Some((slot, since, frame, light));
        }
    }

    fn stale(e: &RuntimeEntry, light: &CaptureLight, step_deg: f32) -> bool {
        match e.rendered {
            None => true,
            Some((_, _, _, then)) => {
                e.dirty
                    || (e.refresh == CaptureRefresh::OnChange && light.moved_from(&then, step_deg))
            }
        }
    }

    /// This frame's faces, at most `budget` (at most [`CAPTURE_FACES`]): the capture in flight
    /// continues; else the next is chosen among `wanted` (the run-time captures the frame's
    /// views would read, with their coverage) that are stale under `light`, or are
    /// [`CaptureRefresh::Always`].
    pub fn plan(
        &mut self,
        wanted: &[(CaptureId, f32)],
        light: CaptureLight,
        budget: u32,
        step_deg: f32,
    ) -> Vec<ScheduledFace> {
        let budget = budget.min(CAPTURE_FACES);
        if budget == 0 {
            return Vec::new();
        }
        if let Some(f) = self.in_flight
            && self
                .entries
                .get(&f.id)
                .is_none_or(|e| e.generation != f.generation)
        {
            self.in_flight = None;
        }
        if self.in_flight.is_none() {
            // (fresh, coverage, last render, id): smallest first, coverage largest first.
            let mut best: Option<(bool, f32, u64, CaptureId)> = None;
            for &(id, coverage) in wanted {
                let Some(e) = self.entries.get(&id) else {
                    continue;
                };
                let stale = Self::stale(e, &light, step_deg);
                if !stale && e.refresh != CaptureRefresh::Always {
                    continue;
                }
                let key = (!stale, coverage, e.rendered.map_or(0, |r| r.2 + 1), id);
                let before = |a: &(bool, f32, u64, CaptureId), b: &(bool, f32, u64, CaptureId)| {
                    a.0.cmp(&b.0)
                        .then(b.1.total_cmp(&a.1))
                        .then(a.2.cmp(&b.2))
                        .then(a.3.cmp(&b.3))
                        .is_lt()
                };
                if best.as_ref().is_none_or(|b| before(&key, b)) {
                    best = Some(key);
                }
            }
            let Some((_, _, _, id)) = best else {
                return Vec::new();
            };
            let e = self.entries.get_mut(&id).expect("chosen from the entries");
            e.dirty = false;
            self.in_flight = Some(InFlight {
                id,
                generation: e.generation,
                next_face: 0,
                light,
            });
        }
        let f = self.in_flight.as_mut().expect("in flight");
        let desc = self.entries[&f.id].desc;
        let end = (f.next_face + budget).min(CAPTURE_FACES);
        let faces = (f.next_face..end)
            .map(|face| ScheduledFace {
                id: f.id,
                generation: f.generation,
                desc,
                face,
                last: face + 1 == CAPTURE_FACES,
                light: f.light,
            })
            .collect();
        f.next_face = end;
        if end == CAPTURE_FACES {
            self.in_flight = None;
        }
        faces
    }
}

/// How much of a view whose camera is at `eye` the box can cover (LGT-26): the solid angle of
/// its bounding sphere as `(radius / distance)²`, with the distance to the box (0 inside), so a
/// box holding the eye covers the screen (`f32::INFINITY`).
pub fn capture_coverage(bounds: &CaptureBox, eye: WorldPos) -> f32 {
    let d = bounds.distance(eye);
    if d <= 0.0 {
        return f32::INFINITY;
    }
    let r = bounds.half_extents.length();
    (r / d) * (r / d)
}

/// True unless the box lies wholly outside one of `planes` (`[a, b, c, d]`, inside when
/// `a·x + b·y + c·z + d ≥ 0`, relative to `origin`): conservative, as the cull's test is.
pub fn capture_in_frustum(bounds: &CaptureBox, planes: &[[f32; 4]; 6], origin: WorldPos) -> bool {
    let c = bounds.centre.relative_to(origin);
    let axes = bounds.axes();
    let h = bounds.half_extents;
    planes.iter().all(|p| {
        let n = Vec3::new(p[0], p[1], p[2]);
        let reach =
            h.x * n.dot(axes[0]).abs() + h.y * n.dot(axes[1]).abs() + h.z * n.dot(axes[2]).abs();
        n.dot(c) + p[3] >= -reach
    })
}

/// Up to `max` captures (at most [`MAX_VIEW_CAPTURES`]) for a view whose camera is at `eye`
/// and whose frustum is `planes` (relative to `eye`; `None` keeps every box): the boxes in the
/// frustum that cover most of the view by [`capture_coverage`] (LGT-26; LGT-17 took the
/// nearest), ties by id, then ordered for blending, smallest box first (ties by id), so a small
/// room's capture wins over the street's around it. The order is also the bit order of the
/// per-froxel masks.
pub fn select_view_captures(
    captures: &BTreeMap<CaptureId, PlacedCapture>,
    eye: WorldPos,
    planes: Option<&[[f32; 4]; 6]>,
    max: usize,
) -> Vec<CaptureId> {
    let max = max.min(MAX_VIEW_CAPTURES);
    let mut covering: Vec<(f32, CaptureId)> = captures
        .iter()
        .filter(|(_, c)| planes.is_none_or(|p| capture_in_frustum(&c.desc.bounds, p, eye)))
        .map(|(id, c)| (capture_coverage(&c.desc.bounds, eye), *id))
        .collect();
    covering.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    covering.truncate(max);
    let mut picked: Vec<(f32, CaptureId)> = covering
        .into_iter()
        .map(|(_, id)| (captures[&id].desc.bounds.volume(), id))
        .collect();
    picked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    picked.into_iter().map(|(_, id)| id).collect()
}

/// A fixed pool of cube slots holding captures: a capture asked for keeps its slot, a new one
/// takes a free slot or the one used longest ago, and nothing is evicted that this frame
/// already asked for.
#[derive(Clone, Debug, Default)]
pub struct CaptureResidency {
    /// Per slot: the capture and its generation, and the frame it was last asked for.
    slots: Vec<Option<(CaptureId, u64, u64)>>,
}

impl CaptureResidency {
    pub fn new(slots: u32) -> Self {
        Self {
            slots: vec![None; slots as usize],
        }
    }

    pub fn slots(&self) -> u32 {
        self.slots.len() as u32
    }

    /// The slot of `id` at `generation`, if it is resident.
    pub fn slot_of(&self, id: CaptureId, generation: u64) -> Option<u32> {
        self.slots
            .iter()
            .position(|s| matches!(s, Some((i, g, _)) if *i == id && *g == generation))
            .map(|s| s as u32)
    }

    /// Makes `id` at `generation` resident for `frame`: its slot, and whether it must be
    /// uploaded. `None` when every slot is already asked for this frame.
    pub fn request(&mut self, id: CaptureId, generation: u64, frame: u64) -> Option<(u32, bool)> {
        if let Some(slot) = self.slot_of(id, generation) {
            if let Some(s) = &mut self.slots[slot as usize] {
                s.2 = frame;
            }
            return Some((slot, false));
        }
        // Another generation of the same capture gives its slot up first.
        let stale = self
            .slots
            .iter()
            .position(|s| matches!(s, Some((i, _, _)) if *i == id));
        let free = stale.or_else(|| self.slots.iter().position(Option::is_none));
        let slot = free.or_else(|| {
            self.slots
                .iter()
                .enumerate()
                .filter_map(|(k, s)| s.map(|(_, _, used)| (used, k)))
                .filter(|(used, _)| *used < frame)
                .min()
                .map(|(_, k)| k)
        })?;
        self.slots[slot] = Some((id, generation, frame));
        Some((slot as u32, true))
    }

    /// Forgets captures that are no longer placed.
    pub fn retain(&mut self, placed: impl Fn(CaptureId, u64) -> bool) {
        for s in &mut self.slots {
            if let Some((id, g, _)) = *s
                && !placed(id, g)
            {
                *s = None;
            }
        }
    }

    /// The resident captures, by slot.
    pub fn resident(&self) -> Vec<(u32, CaptureId)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(k, s)| s.map(|(id, _, _)| (k as u32, id)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(face: u32) -> CaptureDesc {
        CaptureDesc::new(
            WorldPos::ORIGIN,
            CaptureBox::axis_aligned(WorldPos::ORIGIN, Vec3::new(2.0, 1.5, 3.0)),
        )
        .with_face_size(face)
        .with_blend(0.5)
    }

    fn faces_of(face: u32, f: impl Fn(Vec3) -> [f32; 3]) -> [Vec<[f32; 3]>; 6] {
        std::array::from_fn(|k| {
            (0..face * face)
                .map(|t| f(normalize(cube_texel_dir(k, t % face, t / face, face))))
                .collect()
        })
    }

    #[test]
    fn face_coordinates_invert_texel_directions() {
        let size = 8;
        for face in 0..6 {
            for t in 0..size * size {
                let (i, j) = (t % size, t / size);
                let (f, u, v) = cube_face_uv(cube_texel_dir(face, i, j, size));
                assert_eq!(f, face);
                assert!((u * size as f32 - 0.5 - i as f32).abs() < 1e-4);
                assert!((v * size as f32 - 0.5 - j as f32).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn capture_round_trips_through_bytes() {
        let desc = room(16);
        let faces = faces_of(16, |d| [d.x.max(0.0) * 3.0, d.y.abs(), 0.25 + d.z * 0.1]);
        let c = ReflectionCapture::from_faces(desc, faces).unwrap();
        assert_eq!(c.mips(), 3);
        let bytes = c.to_bytes();
        let back = ReflectionCapture::from_bytes(&bytes).unwrap();
        assert_eq!(back, c);
        assert!(ReflectionCapture::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(ReflectionCapture::from_bytes(b"MRCP").is_err());
    }

    /// `levels` as BC6H, encoded by the texture cook's encoder as the bake does.
    fn bc6h_of(desc: CaptureDesc, levels: &[Vec<[f32; 3]>]) -> ReflectionCapture {
        let blocks = levels
            .iter()
            .enumerate()
            .map(|(m, l)| {
                (0..l.len() / 16)
                    .flat_map(|b| {
                        euc_asset_pipeline::bc6h_encode_block(&block_texels(
                            l,
                            desc.face_size >> m,
                            b,
                        ))
                    })
                    .collect()
            })
            .collect();
        ReflectionCapture::from_bc6h(desc, blocks).unwrap()
    }

    fn painted(d: Vec3) -> [f32; 3] {
        let lobe = d.x.max(0.0).powi(8) * 20.0;
        [
            lobe + 1.0 + 0.8 * d.y,
            1.0 + 0.6 * d.z,
            1.0 - 0.7 * d.y + 0.3 * d.x * d.z,
        ]
    }

    #[test]
    fn bc6h_capture_round_trips_through_bytes() {
        let desc = room(16);
        let levels = prefilter_ggx(16, &faces_of(16, painted));
        let c = bc6h_of(desc, &levels);
        assert_eq!((c.mips(), c.encoding()), (3, CaptureEncoding::Bc6h));
        let bytes = c.to_bytes();
        // The header, then one byte a texel.
        let texels: usize = (0..3).map(|m| 6 * (16usize >> m).pow(2)).sum();
        assert_eq!(bytes.len(), 4 + 2 + 48 + 32 + 8 + 1 + texels);
        let back = ReflectionCapture::from_bytes(&bytes).unwrap();
        assert_eq!(back, c);
        assert!(ReflectionCapture::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        let mut odd = bytes.clone();
        odd[4 + 2 + 48 + 32 + 8] = 7;
        assert!(ReflectionCapture::from_bytes(&odd).is_err());
        // LGT-17's version 1 is refused.
        let mut v1 = bytes;
        v1[4] = 1;
        assert!(ReflectionCapture::from_bytes(&v1).is_err());
    }

    #[test]
    fn bc6h_texels_are_the_decoded_blocks() {
        let desc = room(8);
        let c = bc6h_of(desc, &prefilter_ggx(8, &faces_of(8, painted)));
        for mip in 0..c.mips() {
            let size = (8 >> mip) as usize;
            let level = c.level(mip);
            let rgba = c.rgba16f(mip);
            let blocks = c.bc6h(mip).unwrap();
            assert_eq!(blocks.len(), level.len());
            for (i, t) in level.iter().enumerate() {
                assert_eq!(c.texel(mip, i), *t);
                for ch in 0..3 {
                    let h = u16::from_le_bytes([rgba[i * 8 + ch * 2], rgba[i * 8 + ch * 2 + 1]]);
                    assert_eq!(f16_to_f32(h), t[ch]);
                }
                // Against the block decoded directly.
                let (face, at) = (i / (size * size), i % (size * size));
                let (x, y) = (at % size, at / size);
                let across = size / 4;
                let b = (face * across + y / 4) * across + x / 4;
                let decoded =
                    bc6h_decode_block(blocks[b * 16..b * 16 + 16].try_into().unwrap()).unwrap();
                assert_eq!(decoded[(y % 4) * 4 + x % 4].map(f16_to_f32), *t);
            }
        }
        let halves =
            ReflectionCapture::from_levels(desc, prefilter_ggx(8, &faces_of(8, painted))).unwrap();
        assert_eq!(halves.bc6h(0), None);
    }

    /// The encoder's error over a smooth environment with a bright lobe: what BC6H costs a
    /// capture against its halves, every mip.
    #[test]
    fn bc6h_capture_is_close_to_the_halves() {
        let desc = room(32);
        let levels = prefilter_ggx(32, &faces_of(32, painted));
        let halves = ReflectionCapture::from_levels(desc, levels.clone()).unwrap();
        let blocks = bc6h_of(desc, &levels);
        let (mut sum, mut worst, mut n) = (0.0f64, 0.0f32, 0usize);
        for mip in 0..halves.mips() {
            let (mut level_sum, mut level_worst) = (0.0f64, 0.0f32);
            let (a, b) = (halves.level(mip), blocks.level(mip));
            for (a, b) in a.iter().zip(&b) {
                for c in 0..3 {
                    let e = (a[c] - b[c]).abs() / a[c].max(0.05);
                    level_sum += f64::from(e);
                    level_worst = level_worst.max(e);
                }
            }
            eprintln!(
                "mip {mip}: mean {:.4}, worst {level_worst:.4}",
                level_sum / (3 * a.len()) as f64
            );
            sum += level_sum;
            worst = worst.max(level_worst);
            n += 3 * a.len();
        }
        let mean = sum / n as f64;
        eprintln!("BC6H against halves: mean {mean:.5}, worst {worst:.5} over {n} values");
        // Measured 0.0107 and 0.1529 (the worst at the last mips, one block a face). With
        // mode 11 alone (LGT-25), one colour line a block, they were 0.0157 and 0.3415: a
        // strongly coloured face lost some of its weakest channel, which the two-region modes
        // (LGT-33) keep. The bounds are the measured values × 1.3.
        assert!(mean < 0.014, "{mean}");
        assert!(worst < 0.2, "{worst}");
    }

    #[test]
    fn bad_blocks_are_refused() {
        let desc = room(8);
        let mut blocks: Vec<Vec<u8>> = (0..desc.mips())
            .map(|m| vec![0x03; 6 * ((8 >> m) / 4usize).pow(2) * 16])
            .collect();
        assert!(ReflectionCapture::from_bc6h(desc, blocks.clone()).is_ok());
        // A reserved mode code (LGT-33: every other mode decodes).
        blocks[1][0] = 0b10011;
        assert!(ReflectionCapture::from_bc6h(desc, blocks.clone()).is_err());
        // Too few blocks.
        blocks[1].truncate(16);
        assert!(ReflectionCapture::from_bc6h(desc, blocks).is_err());
    }

    #[test]
    fn slot_bytes() {
        // A 128² capture: 131,040 texels over six mips.
        assert_eq!(capture_slot_bytes(128, CaptureEncoding::Half), 1_048_320);
        assert_eq!(capture_slot_bytes(128, CaptureEncoding::Bc6h), 131_040);
    }

    #[test]
    fn mip_counts_end_at_four_texels() {
        assert_eq!(mips_for(8), 2);
        assert_eq!(mips_for(128), 6);
        assert_eq!(mips_for(1024), 9);
        assert!(room(12).check().is_err());
        assert!(room(4).check().is_err());
    }

    /// The prefilter against an f64 Monte Carlo GGX integral of an analytic environment: the
    /// split-sum's prefiltered radiance, `∫ L(l) D(h) (n·l) dl / ∫ D(h) (n·l) dl` with n = v,
    /// by uniform sampling of the sphere.
    #[test]
    fn capture_prefilter_matches_the_ggx_integral() {
        let face = 32;
        // A bright lobe around +x over a dim gradient: smooth, so the box pyramid holds it.
        let env = |d: Vec3| {
            let lobe = (d.x.max(0.0)).powi(8) * 20.0;
            [lobe + 0.5 + 0.25 * d.y, lobe * 0.5 + 0.5, 0.5 - 0.25 * d.y]
        };
        let p = Prefilter::new(face, &faces_of(face, env));
        assert_eq!(p.mips(), 4);
        let mut rng = 0x1234_5678u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 11) as f64 / (1u64 << 53) as f64
        };
        let samples: Vec<[f64; 3]> = (0..400_000)
            .map(|_| {
                let z = 2.0 * next() - 1.0;
                let phi = 2.0 * std::f64::consts::PI * next();
                let r = (1.0 - z * z).sqrt();
                [r * phi.cos(), r * phi.sin(), z]
            })
            .collect();
        for mip in 1..p.mips() {
            let roughness = mip as f64 / (p.mips() - 1) as f64;
            let a2 = roughness.powi(4);
            let size = p.size(mip);
            // Texels near the lobe and away from it, on two faces.
            for (f, i, j) in [(0, size / 2, size / 2), (0, 0, size / 2), (2, size / 2, 1)] {
                let index = (f * size * size + j * size + i) as usize;
                let n = normalize(cube_texel_dir(f as usize, i, j, size));
                let (mut sum, mut weight) = ([0.0f64; 3], 0.0f64);
                for l in &samples {
                    let nl = n.x as f64 * l[0] + n.y as f64 * l[1] + n.z as f64 * l[2];
                    if nl <= 0.0 {
                        continue;
                    }
                    let nh2 = 0.5 * (1.0 + nl);
                    let k = nh2 * (a2 - 1.0) + 1.0;
                    let w = a2 / (std::f64::consts::PI * k * k) * nl;
                    let e = env(Vec3::new(l[0] as f32, l[1] as f32, l[2] as f32));
                    for c in 0..3 {
                        sum[c] += e[c] as f64 * w;
                    }
                    weight += w;
                }
                let want = sum.map(|s| s / weight);
                let got = p.texel(mip, index);
                for c in 0..3 {
                    let err = (got[c] as f64 - want[c]).abs() / want[c].max(0.05);
                    assert!(
                        err < 0.06,
                        "mip {mip} texel {index} channel {c}: {} against {}",
                        got[c],
                        want[c]
                    );
                }
            }
        }
    }

    #[test]
    fn parallax_lookup_hits_the_box_wall() {
        let c = ReflectionCapture::from_faces(room(8), faces_of(8, |_| [1.0; 3])).unwrap();
        // From (1, 0, 0) straight up: the ceiling at (1, 1.5, 0), seen from the origin.
        let p = WorldPos::ORIGIN.offset(Vec3::new(1.0, 0.0, 0.0));
        let d = c.lookup_dir(p, Vec3::Y);
        assert!((d - Vec3::new(1.0, 1.5, 0.0)).length() < 1e-5, "{d:?}");
        // Outside the box the weight is 0, deep inside 1.
        assert_eq!(
            c.weight(WorldPos::ORIGIN.offset(Vec3::new(3.0, 0.0, 0.0))),
            0.0
        );
        assert_eq!(c.weight(WorldPos::ORIGIN), 1.0);
    }

    #[test]
    fn capture_blend_hands_the_remainder_to_the_fallback() {
        let lit = ReflectionCapture::from_faces(room(8), faces_of(8, |_| [2.0; 3])).unwrap();
        let fallback = [0.5; 3];
        // Half the margin in from the +x face: weight smoothstep(0.5) = 0.5.
        let p = WorldPos::ORIGIN.offset(Vec3::new(1.75, 0.0, 0.0));
        let out = capture_specular(&[&lit], p, Vec3::Y, 0.3, fallback, true);
        for c in out {
            assert!((c - 1.25).abs() < 1e-5, "{out:?}");
        }
        // Outside: the fallback exactly.
        let outside = WorldPos::ORIGIN.offset(Vec3::new(5.0, 0.0, 0.0));
        assert_eq!(
            capture_specular(&[&lit], outside, Vec3::Y, 0.3, fallback, true),
            fallback
        );
    }

    #[test]
    fn views_pick_the_nearest_and_blend_the_smallest_first() {
        let place = |x: f32, half: f32| PlacedCapture {
            desc: CaptureDesc::new(
                WorldPos::ORIGIN,
                CaptureBox::axis_aligned(
                    WorldPos::ORIGIN.offset(Vec3::new(x, 0.0, 0.0)),
                    Vec3::new(half, half, half),
                ),
            ),
            baked: None,
            generation: 0,
            terms_generation: 0,
        };
        let mut all = BTreeMap::new();
        all.insert(CaptureId(1), place(0.0, 50.0));
        all.insert(CaptureId(2), place(0.0, 2.0));
        all.insert(CaptureId(3), place(100.0, 1.0));
        let picked = select_view_captures(&all, WorldPos::ORIGIN, None, 2);
        assert_eq!(picked, [CaptureId(2), CaptureId(1)]);
    }

    /// LGT-26: the boxes that cover most of the view, not the nearest, and none outside the
    /// frustum.
    #[test]
    fn views_pick_by_screen_coverage_in_the_frustum() {
        use euc_renderer::{Mat4Ext, View, ViewId};
        let place = |z: f32, half: f32| PlacedCapture {
            desc: CaptureDesc::new(
                WorldPos::ORIGIN,
                CaptureBox::axis_aligned(
                    WorldPos::ORIGIN.offset(Vec3::new(0.0, 0.0, z)),
                    Vec3::new(half, half, half),
                ),
            ),
            baked: None,
            generation: 0,
            terms_generation: 0,
        };
        let mut all = BTreeMap::new();
        // A hall 40 m ahead, a cupboard 4 m ahead, a room behind the camera.
        all.insert(CaptureId(1), place(-60.0, 20.0));
        all.insert(CaptureId(2), place(-4.5, 0.5));
        all.insert(CaptureId(3), place(10.0, 3.0));
        let eye = WorldPos::ORIGIN;
        // The hall's sphere covers (34.6 / 40)² = 0.75, the cupboard's (0.87 / 4)² = 0.05.
        let hall = capture_coverage(&all[&CaptureId(1)].desc.bounds, eye);
        let cupboard = capture_coverage(&all[&CaptureId(2)].desc.bounds, eye);
        assert!(hall > 10.0 * cupboard, "{hall} {cupboard}");
        // Without a frustum, the room behind (3 × √3 / 7)² = 0.55 beats the cupboard.
        assert_eq!(
            select_view_captures(&all, eye, None, 2),
            [CaptureId(3), CaptureId(1)]
        );
        let view = View::perspective(ViewId(0), eye, 1.0, 64, 64)
            .looking_at(eye.offset(Vec3::new(0.0, 0.0, -1.0)));
        let planes = view.view_proj(eye).frustum_planes();
        assert!(!capture_in_frustum(
            &all[&CaptureId(3)].desc.bounds,
            &planes,
            eye
        ));
        // In the frustum, the hall and the cupboard, blended smallest first.
        assert_eq!(
            select_view_captures(&all, eye, Some(&planes), 2),
            [CaptureId(2), CaptureId(1)]
        );
        assert_eq!(
            select_view_captures(&all, eye, Some(&planes), 1),
            [CaptureId(1)]
        );
        // A box holding the eye covers the screen.
        assert_eq!(
            capture_coverage(&CaptureBox::axis_aligned(eye, Vec3::ONE), eye),
            f32::INFINITY
        );
    }

    #[test]
    fn residency_keeps_what_is_asked_and_evicts_the_oldest() {
        let mut r = CaptureResidency::new(2);
        assert_eq!(r.request(CaptureId(1), 0, 1), Some((0, true)));
        assert_eq!(r.request(CaptureId(2), 0, 1), Some((1, true)));
        // Full this frame: a third waits.
        assert_eq!(r.request(CaptureId(3), 0, 1), None);
        assert_eq!(r.request(CaptureId(2), 0, 2), Some((1, false)));
        // Capture 1 was used longest ago.
        assert_eq!(r.request(CaptureId(3), 0, 2), Some((0, true)));
        // A new generation is uploaded again, in place.
        assert_eq!(r.request(CaptureId(2), 1, 3), Some((1, true)));
        r.retain(|id, _| id != CaptureId(3));
        assert_eq!(r.resident(), [(1, CaptureId(2))]);
    }

    fn runtime_desc(z: f32) -> CaptureDesc {
        CaptureDesc::new(
            WorldPos::ORIGIN.offset(Vec3::new(0.0, 0.0, z)),
            CaptureBox::axis_aligned(WorldPos::ORIGIN.offset(Vec3::new(0.0, 0.0, z)), Vec3::ONE),
        )
        .with_face_size(16)
    }

    fn faces(plan: &[ScheduledFace]) -> Vec<(u64, u32, bool)> {
        plan.iter().map(|f| (f.id.0, f.face, f.last)).collect()
    }

    /// LGT-24: one capture in flight, its faces in order under the budget, then the next.
    #[test]
    fn runtime_captures_render_faces_under_the_budget() {
        let mut rt = RuntimeCaptures::default();
        let light = CaptureLight::default();
        rt.place(CaptureId(1), runtime_desc(0.0), CaptureRefresh::OnChange, 1);
        rt.place(CaptureId(2), runtime_desc(5.0), CaptureRefresh::OnChange, 2);
        let wanted = [(CaptureId(1), 1.0), (CaptureId(2), 4.0)];
        assert!(rt.plan(&wanted, light, 0, 2.0).is_empty());
        // The larger coverage first, four faces then two; the budget never spans two captures.
        let a = rt.plan(&wanted, light, 4, 2.0);
        assert_eq!(
            faces(&a),
            [(2, 0, false), (2, 1, false), (2, 2, false), (2, 3, false)]
        );
        let b = rt.plan(&wanted, light, 4, 2.0);
        assert_eq!(faces(&b), [(2, 4, false), (2, 5, true)]);
        assert_eq!(rt.rendered(CaptureId(2), 2), None);
        rt.finished(CaptureId(2), 2, 3, 10, light);
        assert_eq!(rt.rendered(CaptureId(2), 2), Some((3, 10)));
        assert_eq!(rt.rendered(CaptureId(2), 1), None);
        // Then the other; a budget over six is six.
        let c = rt.plan(&wanted, light, 9, 2.0);
        assert_eq!(c.len(), 6);
        assert!(c.iter().all(|f| f.id == CaptureId(1) && f.generation == 1));
        assert!(c[5].last);
        rt.finished(CaptureId(1), 1, 4, 11, light);
        // Both fresh: nothing to do; a capture not wanted is never rendered.
        assert!(rt.plan(&wanted, light, 6, 2.0).is_empty());
        rt.forget_slot(CaptureId(1));
        assert!(rt.plan(&[(CaptureId(2), 1.0)], light, 6, 2.0).is_empty());
        assert_eq!(faces(&rt.plan(&wanted, light, 1, 2.0)), [(1, 0, false)]);
    }

    /// A refresh mid-flight renders again after; a replacement or removal mid-flight drops the
    /// faces rendered so far.
    #[test]
    fn runtime_captures_restart_when_replaced_and_keep_refreshes() {
        let mut rt = RuntimeCaptures::default();
        let light = CaptureLight::default();
        let wanted = [(CaptureId(1), 1.0)];
        rt.place(CaptureId(1), runtime_desc(0.0), CaptureRefresh::OnChange, 1);
        assert_eq!(rt.plan(&wanted, light, 3, 2.0).len(), 3);
        rt.refresh(CaptureId(1));
        let rest = rt.plan(&wanted, light, 3, 2.0);
        assert_eq!(faces(&rest), [(1, 3, false), (1, 4, false), (1, 5, true)]);
        rt.finished(CaptureId(1), 1, 0, 5, light);
        // Still readable while it renders again from its first face.
        assert_eq!(
            faces(&rt.plan(&wanted, light, 2, 2.0)),
            [(1, 0, false), (1, 1, false)]
        );
        assert_eq!(rt.rendered(CaptureId(1), 1), Some((0, 5)));
        // Rendered again into the same slot, it stays readable since its first render.
        rt.finished(CaptureId(1), 1, 0, 9, light);
        assert_eq!(rt.rendered(CaptureId(1), 1), Some((0, 5)));
        rt.finished(CaptureId(1), 1, 2, 12, light);
        assert_eq!(rt.rendered(CaptureId(1), 1), Some((2, 12)));
        rt.place(CaptureId(1), runtime_desc(1.0), CaptureRefresh::OnChange, 7);
        let again = rt.plan(&wanted, light, 2, 2.0);
        assert_eq!(faces(&again), [(1, 0, false), (1, 1, false)]);
        assert_eq!(again[0].generation, 7);
        assert_eq!(again[0].desc, runtime_desc(1.0));
        rt.remove(CaptureId(1));
        assert!(rt.plan(&wanted, light, 2, 2.0).is_empty());
        assert!(rt.is_empty());
    }

    /// The sun turning past the step or a colour changing past 1/32 makes an `OnChange`
    /// capture stale; `Always` captures render again after the stale ones.
    #[test]
    fn runtime_captures_follow_the_light() {
        let sun = |deg: f32| {
            let r = deg.to_radians();
            CaptureLight {
                sun_direction: Some(Vec3::new(r.cos(), r.sin(), 0.0)),
                sun: [10.0, 9.0, 8.0],
                sky: [1.0, 1.0, 2.0],
                sky_lower: [0.5, 0.4, 0.3],
            }
        };
        assert!(!sun(30.0).moved_from(&sun(31.5), 2.0));
        assert!(sun(30.0).moved_from(&sun(32.5), 2.0));
        let mut warmer = sun(30.0);
        warmer.sun[0] = 10.2;
        assert!(!warmer.moved_from(&sun(30.0), 2.0));
        warmer.sun[0] = 10.5;
        assert!(warmer.moved_from(&sun(30.0), 2.0));
        let mut night = sun(30.0);
        night.sun_direction = None;
        assert!(night.moved_from(&sun(30.0), 2.0));

        let mut rt = RuntimeCaptures::default();
        rt.place(CaptureId(1), runtime_desc(0.0), CaptureRefresh::OnChange, 1);
        rt.place(CaptureId(2), runtime_desc(9.0), CaptureRefresh::Always, 2);
        let wanted = [(CaptureId(1), 1.0), (CaptureId(2), 8.0)];
        for (id, g) in [(2, 2), (1, 1)] {
            let plan = rt.plan(&wanted, sun(30.0), 6, 2.0);
            assert!(plan
                .iter()
                .all(|f| f.id == CaptureId(id) && f.light == sun(30.0)));
            rt.finished(CaptureId(id), g, id as u32, 1, plan[0].light);
        }
        // Fresh: only the `Always` capture renders again.
        let plan = rt.plan(&wanted, sun(31.0), 6, 2.0);
        assert!(plan.iter().all(|f| f.id == CaptureId(2)));
        rt.finished(CaptureId(2), 2, 2, 2, sun(31.0));
        // The sun moved 3° since capture 1's render: it is stale, and goes before the
        // `Always` capture that covers more.
        let plan = rt.plan(&wanted, sun(33.0), 6, 2.0);
        assert!(plan.iter().all(|f| f.id == CaptureId(1)));
        assert_eq!(plan[0].light, sun(33.0));
    }

    /// A capture of `face` and its terms: each term a smooth pattern of its own, so a wrong
    /// weight or order shows.
    fn relightable(face: u32, keys: &[Vec3]) -> ReflectionCapture {
        let term = |k: usize| {
            let f = move |d: Vec3| {
                let d = d.normalize_or_zero();
                let base = 0.1 + 0.05 * k as f32;
                [
                    base + 0.5 * d.x.max(0.0),
                    base + 0.3 * d.y.abs(),
                    base + 0.2 * (k as f32) * d.z.max(0.0),
                ]
            };
            ReflectionCapture::from_faces(room(face), faces_of(face, f)).unwrap()
        };
        let terms: Vec<_> = (0..FIXED_TERMS + keys.len()).map(term).collect();
        terms[0]
            .clone()
            .with_terms(CaptureTerms {
                bake_light: CaptureLight::default(),
                sun_keys: keys.to_vec(),
                terms,
            })
            .unwrap()
    }

    fn degrees(elevation: f32) -> Vec3 {
        let r = elevation.to_radians();
        Vec3::new(r.cos(), r.sin(), 0.0)
    }

    /// The sun's share goes to the nearest key alone on a key, to the two nearest between
    /// them by angle; with one key all to it, with none or no sun to no key; the skies take
    /// their colours and the static term 1.
    #[test]
    fn relight_weights_follow_the_keys() {
        let keys = [degrees(20.0), degrees(40.0), degrees(60.0)];
        let on = sun_key_shares(&keys, degrees(40.0));
        assert_eq!(on.len(), 1);
        assert_eq!(on[0].0, 1);
        assert!((on[0].1 - 1.0).abs() < 1e-6);
        let between = sun_key_shares(&keys, degrees(45.0));
        assert_eq!(between.len(), 2);
        assert_eq!((between[0].0, between[1].0), (1, 2));
        assert!((between[0].1 - 0.75).abs() < 1e-4, "{between:?}");
        assert!((between[1].1 - 0.25).abs() < 1e-4, "{between:?}");
        assert_eq!(sun_key_shares(&keys[..1], degrees(80.0)), vec![(0, 1.0)]);
        assert!(sun_key_shares(&[], degrees(80.0)).is_empty());

        let c = relightable(8, &keys);
        let terms = c.terms().unwrap();
        let light = CaptureLight {
            // Travelling away from a sun at 45°.
            sun_direction: Some(degrees(45.0) * -1.0),
            sun: [100.0, 80.0, 60.0],
            sky: [1.0, 2.0, 3.0],
            sky_lower: [0.5, 0.25, 0.125],
        };
        let w = terms.weights(&light);
        assert_eq!(w.len(), 6);
        assert_eq!(w[0], [1.0; 3]);
        assert_eq!(w[1], light.sky);
        assert_eq!(w[2], light.sky_lower);
        assert_eq!(w[3], [0.0; 3]);
        for c in 0..3 {
            assert!((w[4][c] - 0.75 * light.sun[c]).abs() < 1e-2, "{w:?}");
            assert!((w[5][c] - 0.25 * light.sun[c]).abs() < 1e-2, "{w:?}");
        }
        let dark = CaptureLight {
            sun_direction: None,
            ..light
        };
        assert!(terms.weights(&dark)[3..].iter().all(|w| *w == [0.0; 3]));
    }

    /// `relit` is the weighted sum of the terms' stored texels, texel for texel, as halves.
    #[test]
    fn relit_is_the_weighted_sum_of_the_terms() {
        let keys = [degrees(30.0), degrees(70.0)];
        let c = relightable(8, &keys);
        let light = CaptureLight {
            sun_direction: Some(degrees(50.0) * -1.0),
            sun: [10.0, 20.0, 30.0],
            sky: [0.5, 0.6, 0.7],
            sky_lower: [0.1, 0.2, 0.3],
        };
        let relit = c.relit(&light).unwrap();
        assert_eq!(relit.encoding(), CaptureEncoding::Half);
        assert!(relit.terms().is_none());
        let terms = c.terms().unwrap();
        let w = terms.weights(&light);
        for mip in 0..c.mips() {
            let levels: Vec<_> = terms.terms.iter().map(|t| t.level(mip)).collect();
            for (i, got) in relit.level(mip).iter().enumerate() {
                let want: [f32; 3] = std::array::from_fn(|ch| {
                    (0..levels.len())
                        .map(|k| w[k][ch] * levels[k][i][ch])
                        .sum::<f32>()
                });
                for ch in 0..3 {
                    let tol = want[ch].abs() * 1e-3 + 1e-6;
                    assert!(
                        (got[ch] - want[ch]).abs() <= tol,
                        "{mip} {i} {got:?} {want:?}"
                    );
                }
            }
        }
        // Without terms there is nothing to relight.
        let plain = ReflectionCapture::from_faces(room(8), faces_of(8, |_| [1.0; 3])).unwrap();
        assert!(plain.relit(&light).is_err());
    }

    /// A capture with terms is `MRCP` v3 and comes back the same, halves and BC6H; one
    /// without terms is still v2.
    #[test]
    fn capture_terms_round_trip_through_mrcp_v3() {
        let keys = [degrees(25.0)];
        let mut c = relightable(8, &keys);
        let mut light = CaptureLight {
            sun_direction: Some(Vec3::new(0.0, -1.0, 0.0)),
            sun: [3.0, 2.0, 1.0],
            sky: [0.3; 3],
            sky_lower: [0.1; 3],
        };
        let mut terms = c.terms().unwrap().clone();
        terms.bake_light = light;
        c = c.with_terms(terms).unwrap();
        let bytes = c.to_bytes();
        assert_eq!(&bytes[4..6], &3u16.to_le_bytes());
        assert_eq!(ReflectionCapture::from_bytes(&bytes).unwrap(), c);
        // No sun at the bake.
        light.sun_direction = None;
        let mut terms = c.terms().unwrap().clone();
        terms.bake_light = light;
        let c = c.with_terms(terms).unwrap();
        assert_eq!(ReflectionCapture::from_bytes(&c.to_bytes()).unwrap(), c);
        assert!(ReflectionCapture::from_bytes(&c.to_bytes()[..bytes.len() - 1]).is_err());
        // BC6H terms.
        let blocks = |r: &ReflectionCapture| {
            let levels = (0..r.mips())
                .map(|m| {
                    let size = r.desc.face_size >> m;
                    let level = r.level(m);
                    (0..level.len() / 16)
                        .flat_map(|b| {
                            let t = block_texels(&level, size, b);
                            // A flat block of the first texel: mode 11 with equal endpoints.
                            flat_bc6h(t[0])
                        })
                        .collect()
                })
                .collect();
            ReflectionCapture::from_bc6h(r.desc, levels).unwrap()
        };
        let t = c.terms().unwrap();
        let bc = blocks(&c)
            .with_terms(CaptureTerms {
                bake_light: t.bake_light,
                sun_keys: t.sun_keys.clone(),
                terms: t.terms.iter().map(blocks).collect(),
            })
            .unwrap();
        assert_eq!(ReflectionCapture::from_bytes(&bc.to_bytes()).unwrap(), bc);
        // Without terms: v2, as LGT-25 wrote it.
        let plain = ReflectionCapture::from_faces(room(8), faces_of(8, |_| [1.0; 3])).unwrap();
        assert_eq!(&plain.to_bytes()[4..6], &2u16.to_le_bytes());
    }

    /// A mode 11 block of one colour (both endpoints the colour's top 10 bits of its half).
    fn flat_bc6h(c: [f32; 3]) -> [u8; 16] {
        let e = c.map(|v| u64::from(f32_to_f16(v.max(0.0)) >> 6) & 0x3ff);
        let mut bits: u128 = 0b00011;
        let mut at = 5;
        let mut put = |v: u64, n: u32| {
            bits |= u128::from(v) << at;
            at += n;
        };
        for v in e {
            put(v, 10);
        }
        for v in e {
            put(v, 10);
        }
        bits.to_le_bytes()
    }

    #[test]
    fn terms_that_do_not_match_are_refused() {
        let keys = [degrees(30.0)];
        let c = relightable(8, &keys);
        let terms = c.terms().unwrap().clone();
        let plain = ReflectionCapture::from_faces(room(8), faces_of(8, |_| [1.0; 3])).unwrap();
        // One term short.
        let mut short = terms.clone();
        short.terms.pop();
        assert!(plain.clone().with_terms(short).is_err());
        // Another face size.
        let mut other = terms.clone();
        other.terms[0] =
            ReflectionCapture::from_faces(room(16), faces_of(16, |_| [1.0; 3])).unwrap();
        assert!(plain.clone().with_terms(other).is_err());
        // A key that is not a direction.
        let mut zero = terms.clone();
        zero.sun_keys[0] = Vec3::ZERO;
        assert!(plain.clone().with_terms(zero).is_err());
        // Too many keys.
        let mut many = terms.clone();
        many.sun_keys = vec![Vec3::Y; MAX_SUN_KEYS + 1];
        many.terms = vec![plain.clone(); FIXED_TERMS + MAX_SUN_KEYS + 1];
        assert!(plain.clone().with_terms(many).is_err());
        // A term with terms of its own.
        let mut nested = terms;
        nested.terms[1] = c.clone();
        assert!(plain.with_terms(nested).is_err());
    }
}
