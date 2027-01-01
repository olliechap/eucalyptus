//! Light probes: L2 spherical harmonics, the [`ProbeVolume`] grid and its file format, and the
//! offline baker that renders a cube map at every probe through the full lighting path.

use std::f32::consts::PI;

use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::forward_light::PROBE_REACH;
use euc_renderer::math::look_rotation;
use euc_renderer::{FrameInput, Renderer, View, ViewId, ViewKind};
use euc_rhi::{f16_to_f32, f32_to_f16};

use crate::shadow::CUBE_AXES;
use crate::LightingError;

/// Coefficients in an L2 spherical-harmonic expansion.
pub const SH_COEFFS: usize = 9;

/// The nine real L2 basis functions at unit direction `d`.
pub fn sh_basis(d: Vec3) -> [f32; SH_COEFFS] {
    [
        0.282_095,
        0.488_603 * d.y,
        0.488_603 * d.z,
        0.488_603 * d.x,
        1.092_548 * d.x * d.y,
        1.092_548 * d.y * d.z,
        0.315_392 * (3.0 * d.z * d.z - 1.0),
        1.092_548 * d.x * d.z,
        0.546_274 * (d.x * d.x - d.y * d.y),
    ]
}

/// Convolution weights of the clamped cosine per band (Ramamoorthi and Hanrahan 2001): radiance
/// coefficients times these are irradiance coefficients.
pub const COSINE_BANDS: [f32; 3] = [PI, 2.0 * PI / 3.0, PI / 4.0];

/// What a GGX lobe of `roughness` leaves of each SH band of the radiance it sees, about the
/// reflected direction (LGT-56): 1 for a mirror, the cosine lobe's 2/3 and 1/4 at roughness 1.
/// The resolve's `sh_specular` in Rust.
pub fn specular_bands(roughness: f32) -> [f32; 3] {
    let r = roughness.clamp(0.0, 1.0);
    [
        1.0,
        1.0 - r * r * (0.452 + r * (0.363_333_33 - 0.482 * r)),
        1.0 - r * r * (1.472 + r * (0.028 - 0.75 * r)),
    ]
}

fn band(i: usize) -> usize {
    match i {
        0 => 0,
        1..=3 => 1,
        _ => 2,
    }
}

/// RGB radiance projected onto L2 spherical harmonics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShL2 {
    pub coeffs: [[f32; 3]; SH_COEFFS],
}

impl ShL2 {
    /// Adds a radiance sample from direction `d` (unit, pointing away from the probe) with
    /// solid-angle weight `weight`.
    pub fn add_sample(&mut self, d: Vec3, radiance: [f32; 3], weight: f32) {
        let basis = sh_basis(d);
        for (c, b) in self.coeffs.iter_mut().zip(basis) {
            for ch in 0..3 {
                c[ch] += radiance[ch] * b * weight;
            }
        }
    }

    pub fn scale(&mut self, s: f32) {
        for c in &mut self.coeffs {
            for v in c.iter_mut() {
                *v *= s;
            }
        }
    }

    /// Radiance arriving from direction `d`.
    pub fn radiance(&self, d: Vec3) -> [f32; 3] {
        let basis = sh_basis(d);
        let mut out = [0.0; 3];
        for (c, b) in self.coeffs.iter().zip(basis) {
            for ch in 0..3 {
                out[ch] += c[ch] * b;
            }
        }
        out
    }

    /// Radiance a GGX lobe of `roughness` sees about the reflected direction `d`
    /// ([`specular_bands`]).
    pub fn specular(&self, d: Vec3, roughness: f32) -> [f32; 3] {
        let bands = specular_bands(roughness);
        let basis = sh_basis(d);
        let mut out = [0.0; 3];
        for (i, (c, b)) in self.coeffs.iter().zip(basis).enumerate() {
            for ch in 0..3 {
                out[ch] += c[ch] * b * bands[band(i)];
            }
        }
        out.map(|v| v.max(0.0))
    }

    /// Irradiance on a surface with normal `n`.
    pub fn irradiance(&self, n: Vec3) -> [f32; 3] {
        let basis = sh_basis(n);
        let mut out = [0.0; 3];
        for (i, (c, b)) in self.coeffs.iter().zip(basis).enumerate() {
            let a = COSINE_BANDS[band(i)];
            for ch in 0..3 {
                out[ch] += c[ch] * b * a;
            }
        }
        out.map(|v| v.max(0.0))
    }

    /// Linear blend.
    pub fn lerp(&self, other: &ShL2, t: f32) -> ShL2 {
        let mut out = *self;
        for (o, b) in out.coeffs.iter_mut().zip(other.coeffs) {
            for ch in 0..3 {
                o[ch] += (b[ch] - o[ch]) * t;
            }
        }
        out
    }
}

/// Solid angle of texel `(i, j)` of a cube face `size` texels across.
pub fn cube_texel_solid_angle(i: u32, j: u32, size: u32) -> f32 {
    let s = size.max(1) as f32;
    let corner = |u: f32, v: f32| (u * v).atan2((u * u + v * v + 1.0).sqrt());
    let u0 = 2.0 * i as f32 / s - 1.0;
    let u1 = 2.0 * (i + 1) as f32 / s - 1.0;
    let v0 = 2.0 * j as f32 / s - 1.0;
    let v1 = 2.0 * (j + 1) as f32 / s - 1.0;
    corner(u0, v0) - corner(u0, v1) - corner(u1, v0) + corner(u1, v1)
}

/// The rotation of the camera that renders cube face `face` (see [`CUBE_AXES`]).
pub fn cube_face_rotation(face: usize) -> Quat {
    let axis = CUBE_AXES[face % 6];
    let up = if axis.y.abs() > 0.5 { Vec3::Z } else { Vec3::Y };
    look_rotation(Vec3::ZERO, axis, up)
}

/// The world direction through the centre of texel `(i, j)` (row `j` from the top) of the
/// 90° face camera with `rotation`.
pub fn cube_texel_direction(rotation: Quat, i: u32, j: u32, size: u32) -> Vec3 {
    let s = size.max(1) as f32;
    let x = (i as f32 + 0.5) / s * 2.0 - 1.0;
    let y = 1.0 - (j as f32 + 0.5) / s * 2.0;
    rotation.rotate(Vec3::new(x, y, -1.0)).normalize_or_zero()
}

/// Projects six rendered cube faces (`size`² linear RGB texels each, rows from the top, in
/// [`CUBE_AXES`] order) onto L2 spherical harmonics.
pub fn project_cube(faces: &[Vec<[f32; 3]>; 6], size: u32) -> ShL2 {
    let mut sh = ShL2::default();
    let mut total = 0.0;
    for (face, texels) in faces.iter().enumerate() {
        let rotation = cube_face_rotation(face);
        for j in 0..size {
            for i in 0..size {
                let Some(radiance) = texels.get((j * size + i) as usize) else {
                    continue;
                };
                let w = cube_texel_solid_angle(i, j, size);
                total += w;
                sh.add_sample(cube_texel_direction(rotation, i, j, size), *radiance, w);
            }
        }
    }
    if total > 0.0 {
        sh.scale(4.0 * PI / total);
    }
    sh
}

/// A grid of radiance probes. Probe `(x, y, z)` sits at `origin + (x, y, z) * spacing_m`.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeVolume {
    pub origin: WorldPos,
    pub spacing_m: f32,
    pub dims: [u32; 3],
    /// `x` fastest, then `y`, then `z`.
    pub probes: Vec<ShL2>,
    /// False for probes that should not be used (buried in geometry).
    pub valid: Vec<bool>,
    /// The first shadow channel holds the sun (LGT-23): the static lights' visibility at each
    /// probe, in the order a lightmap's shadow mask holds them (the sun, then point lights).
    pub shadow_sun: bool,
    /// Point lights in the shadow channels after the sun.
    pub shadow_points: u32,
    /// Per probe, the visibility of each shadow channel's light from the probe, 0 to 1 (the
    /// static casters of the bake scene); channels past [`Self::shadow_channels`] are 0.
    /// Empty when the volume has no channels.
    pub shadow: Vec<[f32; 4]>,
}

/// File magic of a cooked probe volume.
pub const PROBE_MAGIC: [u8; 4] = *b"MPRB";
/// Current probe volume format version: 2 adds the shadow channels (LGT-23). A volume without
/// channels is still written as version 1, byte for byte as before.
pub const PROBE_VERSION: u32 = 2;
/// Most shadow channels a volume holds: as many as a lightmap's shadow mask.
pub const PROBE_SHADOW_LIGHTS: usize = crate::lightmap::SHADOW_MASK_LIGHTS;
/// Most probes a volume may hold.
pub const MAX_PROBES: u32 = 1 << 20;

impl ProbeVolume {
    /// A volume with every probe zero and valid.
    pub fn new(origin: WorldPos, spacing_m: f32, dims: [u32; 3]) -> Self {
        let count = dims.iter().map(|d| *d as usize).product::<usize>();
        Self {
            origin,
            spacing_m,
            dims,
            probes: vec![ShL2::default(); count],
            valid: vec![true; count],
            shadow_sun: false,
            shadow_points: 0,
            shadow: Vec::new(),
        }
    }

    /// Shadow channels: the sun's, then the point lights'.
    pub fn shadow_channels(&self) -> usize {
        usize::from(self.shadow_sun) + self.shadow_points as usize
    }

    /// The GPU buffer's entries: nine per probe in index order, rgb, with `w` 1 on coefficient
    /// 0 of a valid probe, shadow channel `k`'s visibility in the `w` of coefficient `k + 1`
    /// (LGT-23), and 0 everywhere else.
    pub fn gpu_coefficients(&self) -> Vec<[f32; 4]> {
        let mut out = Vec::with_capacity(self.probes.len() * SH_COEFFS);
        let channels = self.shadow_channels().min(PROBE_SHADOW_LIGHTS);
        for (i, (probe, valid)) in self.probes.iter().zip(&self.valid).enumerate() {
            let shadow = self.shadow.get(i).copied().unwrap_or([0.0; 4]);
            for (k, c) in probe.coeffs.iter().enumerate() {
                let w = match k {
                    0 => f32::from(u8::from(*valid)),
                    k if k <= channels => shadow[k - 1],
                    _ => 0.0,
                };
                out.push([c[0], c[1], c[2], w]);
            }
        }
        out
    }

    pub fn len(&self) -> usize {
        self.probes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.probes.is_empty()
    }

    pub fn index(&self, x: u32, y: u32, z: u32) -> usize {
        ((z * self.dims[1] + y) * self.dims[0] + x) as usize
    }

    /// World position of probe `(x, y, z)`.
    pub fn position(&self, x: u32, y: u32, z: u32) -> WorldPos {
        self.origin
            .offset(Vec3::new(x as f32, y as f32, z as f32) * self.spacing_m)
    }

    /// The probes around `p` blended trilinearly, skipping invalid ones; `None` outside the
    /// volume or with no valid neighbour. Same weights as `probe_sh` in the shaders.
    pub fn sample(&self, p: WorldPos) -> Option<ShL2> {
        let local = p.relative_to(self.origin) * (1.0 / self.spacing_m.max(1e-6));
        let max = |d: u32| d.saturating_sub(1) as f32;
        let g = [local.x, local.y, local.z];
        if (0..3).any(|i| g[i] < 0.0 || g[i] > max(self.dims[i])) {
            return None;
        }
        let base = [0, 1, 2].map(|i| (g[i].floor() as u32).min(self.dims[i].saturating_sub(2)));
        let t = [0, 1, 2].map(|i| (g[i] - base[i] as f32).clamp(0.0, 1.0));
        let mut sum = ShL2::default();
        let mut weight = 0.0;
        for corner in 0..8u32 {
            let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let c = [0, 1, 2].map(|i| (base[i] + o[i]).min(self.dims[i].saturating_sub(1)));
            let index = self.index(c[0], c[1], c[2]);
            if !self.valid.get(index).copied().unwrap_or(false) {
                continue;
            }
            let w: f32 = (0..3)
                .map(|i| if o[i] == 1 { t[i] } else { 1.0 - t[i] })
                .product();
            if w <= 0.0 {
                continue;
            }
            let mut probe = self.probes[index];
            probe.scale(w);
            for (s, c) in sum.coeffs.iter_mut().zip(probe.coeffs) {
                for ch in 0..3 {
                    s[ch] += c[ch];
                }
            }
            weight += w;
        }
        (weight > 1e-6).then(|| {
            sum.scale(1.0 / weight);
            sum
        })
    }

    /// The shadow channels around `p` blended as [`Self::sample`] blends the probes, where
    /// each probe covers a cell one spacing wide: a point up to half a spacing outside the grid
    /// takes the nearest probes. `None` farther out, with no valid neighbour or without
    /// channels. The CPU twin of the shaders' `probe_shadow` (LGT-23).
    pub fn sample_shadow(&self, p: WorldPos) -> Option<[f32; 4]> {
        if self.shadow.len() != self.probes.len() || self.shadow_channels() == 0 {
            return None;
        }
        let local = p.relative_to(self.origin) * (1.0 / self.spacing_m.max(1e-6));
        let max = |d: u32| d.saturating_sub(1) as f32;
        let outside = [local.x, local.y, local.z];
        if (0..3).any(|i| outside[i] < -PROBE_REACH || outside[i] > max(self.dims[i]) + PROBE_REACH)
        {
            return None;
        }
        let g = [0, 1, 2].map(|i| outside[i].clamp(0.0, max(self.dims[i])));
        let base = [0, 1, 2].map(|i| (g[i].floor() as u32).min(self.dims[i].saturating_sub(2)));
        let t = [0, 1, 2].map(|i| (g[i] - base[i] as f32).clamp(0.0, 1.0));
        let mut sum = [0.0f32; 4];
        let mut weight = 0.0;
        for corner in 0..8u32 {
            let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let c = [0, 1, 2].map(|i| (base[i] + o[i]).min(self.dims[i].saturating_sub(1)));
            let index = self.index(c[0], c[1], c[2]);
            if !self.valid.get(index).copied().unwrap_or(false) {
                continue;
            }
            let w: f32 = (0..3)
                .map(|i| if o[i] == 1 { t[i] } else { 1.0 - t[i] })
                .product();
            if w <= 0.0 {
                continue;
            }
            for (s, v) in sum.iter_mut().zip(self.shadow[index]) {
                *s += v * w;
            }
            weight += w;
        }
        (weight > 1e-6).then(|| sum.map(|s| s / weight))
    }

    /// The cooked form: magic, version, origin (3 × f64), spacing, dims, then 27 `f16` per probe
    /// and a validity bit mask. Version 2 (only when the volume has shadow channels) follows
    /// with the sun channel (a byte, 0 or 1), the point channels (a byte) and four unorm bytes
    /// a probe, rounded to nearest; a volume without channels is version 1.
    pub fn to_bytes(&self) -> Vec<u8> {
        let channels = self.shadow_channels() > 0;
        let mut out = Vec::with_capacity(50 + self.probes.len() * 58 + self.probes.len() / 8 + 1);
        out.extend(PROBE_MAGIC);
        out.extend(if channels { PROBE_VERSION } else { 1 }.to_le_bytes());
        for v in [self.origin.0.x, self.origin.0.y, self.origin.0.z] {
            out.extend(v.to_le_bytes());
        }
        out.extend(self.spacing_m.to_le_bytes());
        for d in self.dims {
            out.extend(d.to_le_bytes());
        }
        for probe in &self.probes {
            for c in probe.coeffs {
                for v in c {
                    out.extend(f32_to_f16(v).to_le_bytes());
                }
            }
        }
        let mut mask = vec![0u8; self.probes.len().div_ceil(8)];
        for (i, valid) in self.valid.iter().enumerate() {
            if *valid {
                mask[i / 8] |= 1 << (i % 8);
            }
        }
        out.extend(mask);
        if channels {
            out.push(u8::from(self.shadow_sun));
            out.push(self.shadow_points.min(u32::from(u8::MAX)) as u8);
            for i in 0..self.probes.len() {
                let v = self.shadow.get(i).copied().unwrap_or([1.0; 4]);
                out.extend(v.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
            }
        }
        out
    }

    /// Reads [`Self::to_bytes`]. Any malformed input is an error, never a panic.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LightingError> {
        let bad = |why: &str| LightingError::BadProbeVolume(why.to_string());
        let mut at = 0usize;
        let mut take = |n: usize| -> Result<&[u8], LightingError> {
            let slice = bytes
                .get(at..at + n)
                .ok_or_else(|| bad("the file is truncated"))?;
            at += n;
            Ok(slice)
        };
        if take(4)? != PROBE_MAGIC {
            return Err(bad("not a probe volume"));
        }
        let u32_at = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let version = u32_at(take(4)?);
        if version != 1 && version != PROBE_VERSION {
            return Err(bad(&format!("version {version} is not supported")));
        }
        let mut origin = [0.0f64; 3];
        for o in &mut origin {
            let b = take(8)?;
            *o = f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        }
        let b = take(4)?;
        let spacing_m = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let mut dims = [0u32; 3];
        for d in &mut dims {
            *d = u32_at(take(4)?);
        }
        let count = dims
            .iter()
            .try_fold(1u64, |acc, d| acc.checked_mul(*d as u64))
            .filter(|c| *c <= MAX_PROBES as u64)
            .ok_or_else(|| bad("too many probes"))? as usize;
        if !(spacing_m.is_finite() && spacing_m > 0.0) || origin.iter().any(|o| !o.is_finite()) {
            return Err(bad("bad origin or spacing"));
        }
        // Reserve no more probes than the bytes could hold: a damaged count is refused by the
        // reads below, not by the allocator.
        let mut probes = Vec::with_capacity(count.min(bytes.len() / (SH_COEFFS * 3 * 2)));
        for _ in 0..count {
            let raw = take(SH_COEFFS * 3 * 2)?;
            let mut sh = ShL2::default();
            for (k, pair) in raw.as_chunks::<2>().0.iter().enumerate() {
                sh.coeffs[k / 3][k % 3] = f16_to_f32(u16::from_le_bytes([pair[0], pair[1]]));
            }
            probes.push(sh);
        }
        let mask = take(count.div_ceil(8))?;
        let valid = (0..count)
            .map(|i| mask[i / 8] & (1 << (i % 8)) != 0)
            .collect();
        let (mut shadow_sun, mut shadow_points, mut shadow) = (false, 0, Vec::new());
        if version == PROBE_VERSION {
            let head = take(2)?;
            if head[0] > 1 {
                return Err(bad("bad sun channel"));
            }
            shadow_sun = head[0] == 1;
            shadow_points = u32::from(head[1]);
            let channels = usize::from(shadow_sun) + shadow_points as usize;
            if channels == 0 || channels > PROBE_SHADOW_LIGHTS {
                return Err(bad("a version 2 volume holds 1 to 4 shadow channels"));
            }
            let raw = take(count * 4)?;
            shadow = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| {
                    let mut v = c.map(|b| f32::from(b) / 255.0);
                    v[channels..].fill(0.0);
                    v
                })
                .collect();
        }
        if at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        Ok(Self {
            origin: WorldPos(euc_math::DVec3::new(origin[0], origin[1], origin[2])),
            spacing_m,
            dims,
            probes,
            valid,
            shadow_sun,
            shadow_points,
            shadow,
        })
    }
}

/// How to bake a probe volume.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeBakeDesc {
    pub origin: WorldPos,
    pub spacing_m: f32,
    pub dims: [u32; 3],
    /// Texels across each cube face rendered per probe.
    pub face_size: u32,
    /// Bounces: each pass renders with the previous pass's probes as ambient light.
    pub bounces: u32,
    /// A probe is invalid when more than this fraction of its view is closer than a tenth of the
    /// spacing (it is buried in geometry).
    pub buried_fraction: f32,
}

impl ProbeBakeDesc {
    pub fn new(origin: WorldPos, spacing_m: f32, dims: [u32; 3]) -> Self {
        Self {
            origin,
            spacing_m,
            dims,
            face_size: 16,
            bounces: 2,
            buried_fraction: 0.25,
        }
    }
}

/// The view id the baker renders through.
pub const BAKE_VIEW: ViewId = ViewId(0x4C42_414B);

/// Bakes a probe volume by rendering the scene at every probe: six 90° faces through the
/// renderer with `handle`'s lighting feature, projected onto L2 SH. GI runs as probes only and
/// AO is off while it bakes; both are restored after. Deterministic for a given scene.
pub fn bake_probes(
    renderer: &mut Renderer,
    handle: &crate::LightingHandle,
    desc: &ProbeBakeDesc,
) -> Result<ProbeVolume, LightingError> {
    let count = desc.dims.iter().map(|d| *d as u64).product::<u64>();
    let positive = desc.spacing_m > 0.0;
    if count == 0 || count > MAX_PROBES as u64 || !positive {
        return Err(LightingError::BadProbeVolume(
            "a bake needs at least one probe, at most 2^20, and a positive spacing".into(),
        ));
    }
    let size = desc.face_size.clamp(4, 256);
    let restore = handle.begin_bake();
    let result = (|| {
        let mut volume = ProbeVolume::new(desc.origin, desc.spacing_m, desc.dims);
        handle.set_probes(None);
        for _ in 0..desc.bounces.max(1) {
            let mut next = volume.clone();
            for z in 0..desc.dims[2] {
                for y in 0..desc.dims[1] {
                    for x in 0..desc.dims[0] {
                        let position = volume.position(x, y, z);
                        let mut faces: [Vec<[f32; 3]>; 6] = Default::default();
                        let mut buried = 0usize;
                        for (face, texels) in faces.iter_mut().enumerate() {
                            let mut view =
                                View::perspective(BAKE_VIEW, position, PI / 2.0, size, size)
                                    .with_kind(ViewKind::Capture);
                            view.rotation = cube_face_rotation(face);
                            renderer.render(&FrameInput {
                                views: &[view],
                                time: 0.0,
                            })?;
                            let hdr = handle.read_capture(
                                renderer.device(),
                                BAKE_VIEW,
                                crate::LIT_HDR,
                            )?;
                            let depth = handle.read_capture(
                                renderer.device(),
                                BAKE_VIEW,
                                crate::LINEAR_DEPTH,
                            )?;
                            let colors = hdr
                                .to_f32()
                                .ok_or(LightingError::Capture("lit HDR is not float".into()))?;
                            let depths = depth
                                .to_f32()
                                .ok_or(LightingError::Capture("depth is not float".into()))?;
                            *texels = colors.iter().map(|c| [c[0], c[1], c[2]]).collect();
                            buried += depths
                                .iter()
                                .filter(|d| d[0] > 0.0 && d[0] < desc.spacing_m * 0.1)
                                .count();
                        }
                        let index = volume.index(x, y, z);
                        next.probes[index] = project_cube(&faces, size);
                        next.valid[index] =
                            (buried as f32) <= desc.buried_fraction * (6 * size * size) as f32;
                    }
                }
            }
            volume = next;
            handle.set_probes(Some(volume.clone()));
        }
        Ok(volume)
    })();
    handle.end_bake(restore);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= tol * b[i].abs().max(1.0))
    }

    /// The fit against the lobe itself, as the prefiltered cubemaps take it (the viewer along
    /// the reflected direction, weighted by the cosine).
    #[test]
    fn specular_bands_follow_the_lobe() {
        for roughness in [0.05f32, 0.2, 0.35, 0.5, 0.65, 0.8, 1.0] {
            let a2 = roughness.powi(4);
            let mut sums = [0.0f64; 3];
            for i in 0..2000 {
                let u = (i as f32 + 0.5) / 2000.0;
                let t = u * u * std::f32::consts::FRAC_PI_2;
                let c = (0.5 * t).cos();
                let w = a2 / (c * c * (a2 - 1.0) + 1.0).powi(2) * t.cos() * t.sin() * u;
                let x = t.cos();
                for (s, p) in sums.iter_mut().zip([1.0, x, 1.5 * x * x - 0.5]) {
                    *s += f64::from(w * p);
                }
            }
            for (l, got) in specular_bands(roughness).into_iter().enumerate() {
                let want = (sums[l] / sums[0]) as f32;
                assert!(
                    (got - want).abs() < 0.03,
                    "{roughness} band {l}: {got} {want}"
                );
            }
        }
        assert_eq!(specular_bands(0.0), [1.0; 3]);
        // At roughness 1 the lobe is the cosine's: matte specular is irradiance over pi.
        let mut sh = ShL2::default();
        for (i, c) in sh.coeffs.iter_mut().enumerate() {
            *c = [3.0 / (i as f32 + 1.0), 0.2, 1.0];
        }
        let d = Vec3::new(0.3, 0.8, -0.2).normalize_or_zero();
        let flat = sh.irradiance(d).map(|v| v / PI);
        assert!(close(sh.specular(d, 1.0), flat, 1e-3));
        assert!(close(sh.specular(d, 0.0), sh.radiance(d), 1e-5));
    }

    /// Radiance that is exactly L2: projecting it from a rendered cube and evaluating gives it
    /// back.
    #[test]
    fn sh_round_trips_through_a_cube_map() {
        let f = |d: Vec3| {
            [
                1.0 + 0.5 * d.y + 0.25 * d.x * d.z,
                0.5 + 0.3 * d.x - 0.2 * (d.x * d.x - d.y * d.y),
                2.0 - 0.7 * d.z + 0.4 * d.x * d.y,
            ]
        };
        let size = 32;
        let faces: [Vec<[f32; 3]>; 6] = std::array::from_fn(|face| {
            let rotation = cube_face_rotation(face);
            (0..size * size)
                .map(|k| f(cube_texel_direction(rotation, k % size, k / size, size)))
                .collect()
        });
        let sh = project_cube(&faces, size);
        for d in [
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            Vec3::new(0.6, -0.48, 0.64),
            Vec3::new(-0.36, 0.48, -0.8),
        ] {
            assert!(
                close(sh.radiance(d), f(d), 2e-3),
                "{d:?} {:?} {:?}",
                sh.radiance(d),
                f(d)
            );
        }
        // Total solid angle of a cube is 4π.
        let total: f32 = (0..size * size)
            .map(|k| cube_texel_solid_angle(k % size, k / size, size))
            .sum::<f32>()
            * 6.0;
        assert!((total - 4.0 * PI).abs() < 1e-3);
    }

    #[test]
    fn irradiance_of_a_two_tone_sky_matches_the_exact_answer() {
        // Radiance 1 above the horizon and 0.2 below; the exact irradiance facing up is π.
        let size = 32;
        let faces: [Vec<[f32; 3]>; 6] = std::array::from_fn(|face| {
            let rotation = cube_face_rotation(face);
            (0..size * size)
                .map(|k| {
                    let d = cube_texel_direction(rotation, k % size, k / size, size);
                    if d.y >= 0.0 {
                        [1.0; 3]
                    } else {
                        [0.2; 3]
                    }
                })
                .collect()
        });
        let sh = project_cube(&faces, size);
        for n in [Vec3::Y, Vec3::new(0.0, -1.0, 0.0), Vec3::X] {
            let exact = crate::units::hemisphere_irradiance([1.0; 3], [0.2; 3], n);
            assert!(
                close(sh.irradiance(n), exact, 0.04),
                "{n:?} {:?} {exact:?}",
                sh.irradiance(n)
            );
        }
    }

    #[test]
    fn volumes_round_trip_through_bytes_and_reject_bad_files() {
        let mut volume = ProbeVolume::new(WorldPos(DVec3::new(1.5, -2.0, 1.0e6)), 2.0, [2, 3, 2]);
        for (i, probe) in volume.probes.iter_mut().enumerate() {
            probe.add_sample(Vec3::Y, [i as f32, 0.5, 0.25], 1.0);
        }
        volume.valid[3] = false;
        let bytes = volume.to_bytes();
        let back = ProbeVolume::from_bytes(&bytes).unwrap();
        assert_eq!(back.dims, volume.dims);
        assert_eq!(back.valid, volume.valid);
        assert_eq!(back.origin, volume.origin);
        for (a, b) in back.probes.iter().zip(&volume.probes) {
            for (x, y) in a.coeffs.iter().zip(b.coeffs) {
                assert!(close(*x, y, 2e-3));
            }
        }
        assert!(ProbeVolume::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(ProbeVolume::from_bytes(b"MPRB").is_err());
        let mut huge = bytes.clone();
        huge[36..40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(ProbeVolume::from_bytes(&huge).is_err());
        for cut in 0..bytes.len() {
            let _ = ProbeVolume::from_bytes(&bytes[..cut]);
        }
    }

    #[test]
    fn shadow_channels_round_trip_as_version_2_and_version_1_is_unchanged() {
        let mut volume = ProbeVolume::new(WorldPos(DVec3::new(1.5, -2.0, 3.0)), 2.0, [2, 2, 1]);
        volume.probes[2].coeffs[0] = [0.5, 0.25, 0.125];
        volume.valid[1] = false;
        let v1 = volume.to_bytes();
        assert_eq!(u32::from_le_bytes([v1[4], v1[5], v1[6], v1[7]]), 1);
        assert_eq!(ProbeVolume::from_bytes(&v1).unwrap().shadow_channels(), 0);
        // No channels: the GPU coefficients' w are validity, then 0.
        let gpu = volume.gpu_coefficients();
        assert_eq!((gpu[0][3], gpu[9][3], gpu[1][3]), (1.0, 0.0, 0.0));

        volume.shadow_sun = true;
        volume.shadow_points = 2;
        volume.shadow = vec![
            [1.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.5, 0.25, 1.0, 0.0],
            [0.0; 4],
        ];
        let v2 = volume.to_bytes();
        assert_eq!(
            u32::from_le_bytes([v2[4], v2[5], v2[6], v2[7]]),
            PROBE_VERSION
        );
        assert_eq!(&v2[..8 - 4], &v1[..4]);
        assert_eq!(&v2[8..v1.len()], &v1[8..]);
        assert_eq!(v2.len(), v1.len() + 2 + 4 * 4);
        let back = ProbeVolume::from_bytes(&v2).unwrap();
        assert!(back.shadow_sun);
        assert_eq!(back.shadow_points, 2);
        for (a, b) in back.shadow.iter().zip(&volume.shadow) {
            for (x, y) in a.iter().zip(b) {
                assert!((x - y).abs() <= 0.5 / 255.0 + 1e-6, "{a:?} {b:?}");
            }
        }
        // Channel k in the w of coefficient k + 1.
        let gpu = volume.gpu_coefficients();
        assert_eq!(
            [gpu[18][3], gpu[19][3], gpu[20][3], gpu[21][3], gpu[22][3]],
            [1.0, 0.5, 0.25, 1.0, 0.0]
        );
        // Damage is refused or read, never a panic; a fifth channel is refused.
        for cut in 0..v2.len() {
            assert!(ProbeVolume::from_bytes(&v2[..cut]).is_err());
        }
        for at in 0..v2.len() {
            let mut damaged = v2.clone();
            damaged[at] ^= 0x5A;
            let _ = ProbeVolume::from_bytes(&damaged);
        }
        let mut five = v2.clone();
        five[v1.len() + 1] = 4;
        assert!(ProbeVolume::from_bytes(&five).is_err());
    }

    #[test]
    fn shadow_samples_blend_valid_neighbours_as_the_probes_do() {
        let mut volume = ProbeVolume::new(WorldPos::ORIGIN, 1.0, [2, 1, 1]);
        assert!(volume.sample_shadow(WorldPos::ORIGIN).is_none());
        volume.shadow_sun = true;
        volume.shadow = vec![[0.0; 4], [1.0, 0.0, 0.0, 0.0]];
        let at = |x: f32| WorldPos::ORIGIN.offset(Vec3::new(x, 0.0, 0.0));
        assert!((volume.sample_shadow(at(0.25)).unwrap()[0] - 0.25).abs() < 1e-6);
        volume.valid[0] = false;
        assert_eq!(volume.sample_shadow(at(0.25)).unwrap()[0], 1.0);
        // Half a spacing past the grid takes the nearest probes; farther out, none.
        assert_eq!(volume.sample_shadow(at(1.4)).unwrap()[0], 1.0);
        assert!(volume.sample_shadow(at(1.53)).is_some());
        assert!(volume.sample_shadow(at(-0.6)).is_none());
        assert!(volume.sample_shadow(at(1.6)).is_none());
    }

    #[test]
    fn sampling_blends_valid_neighbours() {
        let mut volume = ProbeVolume::new(WorldPos::ORIGIN, 1.0, [2, 1, 1]);
        volume.probes[0].coeffs[0] = [1.0; 3];
        volume.probes[1].coeffs[0] = [3.0; 3];
        let mid = volume
            .sample(WorldPos::ORIGIN.offset(Vec3::new(0.5, 0.0, 0.0)))
            .unwrap();
        assert!((mid.coeffs[0][0] - 2.0).abs() < 1e-5);
        volume.valid[1] = false;
        let mid = volume
            .sample(WorldPos::ORIGIN.offset(Vec3::new(0.5, 0.0, 0.0)))
            .unwrap();
        assert!((mid.coeffs[0][0] - 1.0).abs() < 1e-5);
        assert!(volume
            .sample(WorldPos::ORIGIN.offset(Vec3::new(-0.5, 0.0, 0.0)))
            .is_none());
    }
}
