//! The screen probes of SDF GI (LGT-40): probes placed on the view's depth buffer, one a tile of
//! `r.gi.probe_spacing` pixels and more where those cannot serve their pixels, each tracing
//! `r.gi.rays_per_probe` rays allotted over its 8 × 8 octahedral texels by importance. A ray
//! marches a closest-depth pyramid of the view's linear depth first (a hit reads last frame's lit
//! HDR), then the global distance-field clipmap over a short near field (a hit reads the surface
//! cache's cards, LGT-09), then the radiance cache at its end (LGT-39). Probes are filtered with
//! their neighbours and projected to L1 SH; a full-resolution gather reads the nearest probes
//! with plane weights at the pixel's normal and blends with a reprojected history as long as
//! each tile's change test allows (LGT-46).
//!
//! [`CpuScreenProbes`] is the twin of `ScreenProbesGpu`: the same steps in the same order with
//! the same arithmetic, so tests compare the two. Nothing here allocates or iterates in an order
//! that depends on anything but the inputs.

use euc_renderer::{Projection, View};

use crate::radiance_cache::{
    octahedral_dir, octahedral_texel, pack_rgb9e5, sample_probes, sample_probes_weighted,
    unpack_rgb9e5, CpuRadianceCache, PROBE_SIDE,
};
use crate::sdf_clipmap::Traced;
use crate::surface_cache::{
    CacheLighting, CpuSurfaceCache, FramePlan, PackedScene, SurfaceCache, TraceHit,
    SURFACE_CACHE_TRACE_M,
};

/// Texels of a probe's octahedral map, as the radiance cache's.
pub const SCREEN_PROBE_TEXELS: usize = 64;
/// Most rays a probe traces a frame (a disoccluded probe's doubled budget included).
pub const MAX_SCREEN_PROBE_RAYS: u32 = 256;
/// Levels of the closest-depth pyramid: level 0 is the linear depth itself.
pub const SCREEN_HZB_LEVELS: usize = 6;
/// Most steps of a screen trace.
pub const SCREEN_TRACE_STEPS: u32 = 64;
/// Rays read the radiance cache past this many of its finest spacings.
pub const SCREEN_PROBE_NEAR_FIELD_SPACINGS: f32 = 2.0;
/// Most frames a pixel's history averages, and a tile's change statistics (LGT-46: 8 before,
/// with the history clamped to its probes' spread).
pub const SCREEN_PROBE_MAX_HISTORY: f32 = 16.0;
/// A tile's light has changed where its probe's irradiance is off the tile's mean by more than
/// this many of its standard deviations, relative to the mean...
pub const SP_CHANGE_SIGMAS: f32 = 3.0;
/// ...and by more than this ratio either way: `x` above the mean times it, or below the mean
/// over it (LGT-51; before, `x` off the mean by half of it, which a probe's ray noise passed
/// often enough to keep restarting the tiles' history).
pub const SP_CHANGE_RATIO: f32 = 2.5;
/// Frames after a tile's change during which the pixels it serves keep no history.
pub const SP_SETTLE: f32 = 4.0;
/// A tile takes the statistics of the tile its probe's pixel came from where their probes'
/// depths are within this share: a probe moves within its tile from frame to frame, so this is
/// looser than a pixel's [`SP_HISTORY_DEPTH`]; another surface's light fails the change test.
pub(crate) const SP_TILE_DEPTH: f32 = 0.5;
/// The share of a frame's signed deviation a tile's drift takes.
pub const SP_DRIFT_BLEND: f32 = 0.125;
/// A drift this many of its standard deviations from zero holds the history short...
pub const SP_DRIFT_SIGMAS: f32 = 2.0;
/// ...to this many frames past settling.
pub const SP_DRIFT_HISTORY: f32 = 4.0;
/// A new tile's relative variance (a standard deviation of 2%: a noisy tile learns its own within a dozen frames).
pub(crate) const SP_TILE_VAR0: f32 = 0.0004;
/// The share of a frame's squared deviation a tile's variance takes.
pub(crate) const SP_TILE_VAR_BLEND: f32 = 0.0625;
/// Probe flags.
pub const SP_VALID: u32 = 1;
pub const SP_ADAPTIVE: u32 = 2;
pub const SP_DISOCCLUDED: u32 = 4;

/// Depth the pyramid stores where nothing was drawn.
pub(crate) const SP_FAR: f32 = 1.0e30;
/// A neighbour off a pixel's plane by this share of its depth weighs nothing.
pub(crate) const SP_PLANE_TOLERANCE: f32 = 0.1;
/// Sub-tiles served by less than this get an adaptive probe.
pub(crate) const SP_ADAPTIVE_MIN_WEIGHT: f32 = 0.25;
/// The validity of a pixel no probe on its plane serves, gathered by distance alone (LGT-42):
/// above 0, so the resolve takes it over the bare sky, and small, so it takes baked light
/// over it.
pub(crate) const SP_FALLBACK_VALIDITY: f32 = 1.0 / 64.0;
/// Texels whose centre is this far below a probe's horizon trace no ray.
pub(crate) const SP_COS_CULL: f32 = -0.25;
/// The near plane of the screen trace, metres.
pub(crate) const SP_TRACE_NEAR: f32 = 0.05;
/// The world trace starts this far before where the screen trace stopped.
pub(crate) const SP_BACKOFF_M: f32 = 0.1;
/// A pixel's history is kept where its reprojected depth is within this share.
pub(crate) const SP_HISTORY_DEPTH: f32 = 0.1;
/// A radiance cache read past the near field is taken where the probes that see its point keep
/// at least this share of its trilinear weight; elsewhere (beside a wall, where the probes
/// beyond it fail the visibility test) the ray traces on to the cards (LGT-44).
pub(crate) const SP_RC_TRUST: f32 = 0.5;

/// What the screen probes read from settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenProbeSettings {
    /// Pixels a side of a tile (`r.gi.probe_spacing`).
    pub spacing_px: u32,
    /// Rays a probe (`r.gi.rays_per_probe`).
    pub rays: u32,
}

impl ScreenProbeSettings {
    pub fn from_lighting(s: &crate::settings::LightingSettings) -> Self {
        Self {
            spacing_px: s.probe_spacing,
            rays: s.rays_per_probe,
        }
    }

    /// The settings as used: an even spacing from 8 to 64 pixels, 8 to 256 rays (doubled at
    /// disocclusions, up to [`MAX_SCREEN_PROBE_RAYS`]).
    pub fn clamped(self) -> Self {
        Self {
            spacing_px: (self.spacing_px / 2 * 2).clamp(8, 64),
            rays: self.rays.clamp(8, MAX_SCREEN_PROBE_RAYS),
        }
    }
}

impl Default for ScreenProbeSettings {
    fn default() -> Self {
        Self::from_lighting(&crate::settings::LightingSettings::default())
    }
}

/// Where a view's probes go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenProbeLayout {
    pub width: u32,
    pub height: u32,
    pub spacing: u32,
    /// Tiles across and down.
    pub tiles: [u32; 2],
}

impl ScreenProbeLayout {
    pub fn new(settings: ScreenProbeSettings, width: u32, height: u32) -> Self {
        let s = settings.clamped().spacing_px;
        let (width, height) = (width.max(1), height.max(1));
        Self {
            width,
            height,
            spacing: s,
            tiles: [width.div_ceil(s), height.div_ceil(s)],
        }
    }

    /// Uniform probes: one a tile.
    pub fn uniform(&self) -> u32 {
        self.tiles[0] * self.tiles[1]
    }

    /// Probe slots: the uniform ones, then four adaptive slots a tile (one a sub-tile).
    pub fn total(&self) -> u32 {
        5 * self.uniform()
    }

    /// Levels 1 to 5 of the closest-depth pyramid: their sizes and offsets in its buffer.
    pub fn hzb_levels(&self) -> [([u32; 2], u32); SCREEN_HZB_LEVELS] {
        let mut out = [([0u32; 2], 0u32); SCREEN_HZB_LEVELS];
        out[0] = ([self.width, self.height], 0);
        let mut offset = 0;
        for (l, o) in out.iter_mut().enumerate().skip(1) {
            let size = [
                self.width.div_ceil(1 << l).max(1),
                self.height.div_ceil(1 << l).max(1),
            ];
            *o = (size, offset);
            offset += size[0] * size[1];
        }
        out
    }

    /// Floats of the pyramid's buffer (levels 1 to 5).
    pub fn hzb_len(&self) -> u32 {
        let l = self.hzb_levels();
        let (size, offset) = l[SCREEN_HZB_LEVELS - 1];
        offset + size[0] * size[1]
    }

    /// GPU bytes: probe records (48), radiance (256) and SH (48) a slot, two tiles' change
    /// statistics (32 each) a uniform probe, the pyramid, the output and two histories of
    /// irradiance and depth a pixel.
    pub fn bytes(&self) -> u64 {
        let probes = u64::from(self.total()) * (48 + 4 * SCREEN_PROBE_TEXELS as u64 + 48)
            + u64::from(self.uniform()) * 64;
        let pixels = u64::from(self.width) * u64::from(self.height);
        probes + u64::from(self.hzb_len()) * 4 + pixels * (8 + 2 * 8 + 2 * 4)
    }
}

/// A perspective view as the probes read it: the render size, the projection's four terms the
/// pixels need (`P[0][0]`, `P[1][1]`, `P[2][0]`, `P[2][1]`, with the jitter), and the rotation
/// from camera-relative world to view space (rows). Positions are relative to the camera, the
/// GI caches' origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenView {
    pub width: u32,
    pub height: u32,
    pub proj: [f32; 4],
    pub rotation: [[f32; 3]; 3],
    pub frame: u64,
}

impl ScreenView {
    /// `view` as the probes read it; `None` for an orthographic view.
    pub fn new(view: &View, frame: u64) -> Option<Self> {
        if !matches!(view.projection, Projection::Perspective { .. }) {
            return None;
        }
        let proj = view.jitter_matrix() * view.projection_matrix();
        let v = view.view_matrix(view.position);
        Some(Self {
            width: view.width.max(1),
            height: view.height.max(1),
            proj: [proj.at(0, 0), proj.at(1, 1), proj.at(0, 2), proj.at(1, 2)],
            rotation: std::array::from_fn(|r| std::array::from_fn(|c| v.at(r, c))),
            frame,
        })
    }

    /// View-space position of pixel position `px` (pixel centres at `.5`) at linear depth `d`.
    pub(crate) fn view_pos(&self, px: [f32; 2], d: f32) -> [f32; 3] {
        let nx = px[0] / self.width as f32 * 2.0 - 1.0;
        let ny = 1.0 - px[1] / self.height as f32 * 2.0;
        [
            (nx + self.proj[2]) * d / self.proj[0],
            (ny + self.proj[3]) * d / self.proj[1],
            -d,
        ]
    }

    /// Pixel position of a view-space point (in front of the camera).
    pub(crate) fn project(&self, v: [f32; 3]) -> [f32; 2] {
        let w = -v[2];
        let nx = (self.proj[0] * v[0] + self.proj[2] * v[2]) / w;
        let ny = (self.proj[1] * v[1] + self.proj[3] * v[2]) / w;
        [
            (nx * 0.5 + 0.5) * self.width as f32,
            (0.5 - ny * 0.5) * self.height as f32,
        ]
    }

    /// View-space direction or point of a camera-relative world one.
    pub(crate) fn to_view(self, w: [f32; 3]) -> [f32; 3] {
        let r = &self.rotation;
        [dot(r[0], w), dot(r[1], w), dot(r[2], w)]
    }

    /// Camera-relative world point or direction of a view-space one.
    pub(crate) fn to_world(self, v: [f32; 3]) -> [f32; 3] {
        let r = &self.rotation;
        [
            r[0][0] * v[0] + r[1][0] * v[1] + r[2][0] * v[2],
            r[0][1] * v[0] + r[1][1] * v[1] + r[2][1] * v[2],
            r[0][2] * v[0] + r[1][2] * v[1] + r[2][2] * v[2],
        ]
    }
}

/// One frame's G-buffer as the probes read it, render size, row-major: linear depth (view `-z`
/// metres, 0 where nothing was drawn), octahedral world normals as the G-buffer stores them,
/// motion in render UV a frame (last frame's UV is this one's less it), and last frame's lit HDR
/// where there is one.
#[derive(Clone, Copy, Debug)]
pub struct ScreenInputs<'a> {
    pub depth: &'a [f32],
    pub normal: &'a [[f32; 2]],
    pub motion: &'a [[f32; 2]],
    pub hdr_history: Option<&'a [[f32; 3]]>,
}

/// A probe slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenProbe {
    /// Camera-relative position, metres.
    pub pos: [f32; 3],
    /// Its pixel's linear depth.
    pub depth: f32,
    pub normal: [f32; 3],
    pub pixel: [u32; 2],
    /// [`SP_VALID`], [`SP_ADAPTIVE`], [`SP_DISOCCLUDED`]; 0 for an empty slot.
    pub flags: u32,
    /// Rays traced this frame.
    pub rays: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenProbeStats {
    /// Uniform probes placed.
    pub uniform: u32,
    /// Adaptive probes placed.
    pub adaptive: u32,
    /// Of all, disoccluded (traced with twice the rays).
    pub disoccluded: u32,
    /// Rays traced.
    pub rays: u64,
    /// GPU bytes of the layout.
    pub bytes: u64,
}

// ----- small vector helpers, in the WGSL's order -----

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = length(a);
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        a
    }
}

fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// An integer hash (lowbias32), as the WGSL's `sp_hash`.
pub(crate) fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// A hash's top 24 bits as a number in [0, 1).
fn unit(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// The G-buffer's octahedral normal encoding.
pub fn oct_encode_normal(n: [f32; 3]) -> [f32; 2] {
    let s = n[0].abs() + n[1].abs() + n[2].abs();
    let p = [n[0] / s, n[1] / s];
    if n[2] >= 0.0 {
        p
    } else {
        let sg = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        [(1.0 - p[1].abs()) * sg(p[0]), (1.0 - p[0].abs()) * sg(p[1])]
    }
}

/// The G-buffer's octahedral normal decoding (the renderer's `oct_decode`).
pub fn oct_decode_normal(e: [f32; 2]) -> [f32; 3] {
    let mut n = [e[0], e[1], 1.0 - e[0].abs() - e[1].abs()];
    let t = (-n[2]).max(0.0);
    n[0] += if n[0] >= 0.0 { -t } else { t };
    n[1] += if n[1] >= 0.0 { -t } else { t };
    normalize(n)
}

/// The direction through octahedral coordinates `(fx, fy)` in [-1, 1], y up (the radiance
/// cache's map), and the length of the unnormalised point on the octahedron.
fn oct_point(fx: f32, fy: f32) -> ([f32; 3], f32) {
    let mut n = [fx, 1.0 - fx.abs() - fy.abs(), fy];
    if n[1] < 0.0 {
        let sg = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
        n[0] = (1.0 - fy.abs()) * sg(fx);
        n[2] = (1.0 - fx.abs()) * sg(fy);
    }
    let l = length(n);
    (scale(n, 1.0 / l), l)
}

/// Each texel's solid angle over the sum of the unnormalised ones: `(2/8)² / |n|³` at its
/// centre, scaled so the 64 sum to 4π.
pub(crate) fn solid_angle_scale() -> f32 {
    let mut sum = 0.0f32;
    for t in 0..SCREEN_PROBE_TEXELS as u32 {
        sum += texel_solid_angle(t);
    }
    4.0 * std::f32::consts::PI / sum
}

/// Texel `t`'s unscaled solid angle.
pub(crate) fn texel_solid_angle(t: u32) -> f32 {
    let (i, j) = (t % PROBE_SIDE, t / PROBE_SIDE);
    let fx = (2 * i + 1) as f32 * 0.125 - 1.0;
    let fy = (2 * j + 1) as f32 * 0.125 - 1.0;
    let l = oct_point(fx, fy).1;
    0.0625 / (l * l * l)
}

const SH_Y0: f32 = 0.282_095;
const SH_Y1: f32 = 0.488_603;

/// L1 SH (`[c0, cx, cy, cz]` a channel) of radiance over a probe's 64 octahedral texels, each
/// weighted by its solid angle.
pub fn project_sh(radiance: &[[f32; 3]; SCREEN_PROBE_TEXELS]) -> [[f32; 4]; 3] {
    let scale_sa = solid_angle_scale();
    let mut sh = [[0.0f32; 4]; 3];
    for (t, l) in radiance.iter().enumerate() {
        let t = t as u32;
        let d = octahedral_dir(t % PROBE_SIDE, t / PROBE_SIDE);
        let sa = texel_solid_angle(t) * scale_sa;
        for (c, coeffs) in sh.iter_mut().enumerate() {
            let v = l[c] * sa;
            coeffs[0] += v * SH_Y0;
            coeffs[1] += v * SH_Y1 * d[0];
            coeffs[2] += v * SH_Y1 * d[1];
            coeffs[3] += v * SH_Y1 * d[2];
        }
    }
    sh
}

/// Most a probe's L1 SH is scaled by to give its exact irradiance at its own normal.
pub const SP_SH_FIT_MAX: f32 = 4.0;

/// [`project_sh`], scaled per channel so that [`sh_irradiance`] at `n` (the probe's normal) is
/// the texels' exact cosine-weighted irradiance there (LGT-44): L1 alone reads a bright source
/// facing the probe up to a quarter dark (a sunlit patch seen from the ceiling) and one at
/// its horizon bright; the fit keeps L1's variation about the normal for the gather's
/// neighbouring planes, and its exact value on the probe's own plane. A channel whose L1
/// irradiance is under 1e-4 is kept as projected; the scale is at most [`SP_SH_FIT_MAX`].
pub fn project_sh_at(radiance: &[[f32; 3]; SCREEN_PROBE_TEXELS], n: [f32; 3]) -> [[f32; 4]; 3] {
    project_sh_exact(radiance, n).0
}

/// [`project_sh_at`] and the exact irradiance at `n` it is fitted to.
fn project_sh_exact(
    radiance: &[[f32; 3]; SCREEN_PROBE_TEXELS],
    n: [f32; 3],
) -> ([[f32; 4]; 3], [f32; 3]) {
    let mut sh = project_sh(radiance);
    let scale_sa = solid_angle_scale();
    let mut exact = [0.0f32; 3];
    for (t, l) in radiance.iter().enumerate() {
        let t = t as u32;
        let d = octahedral_dir(t % PROBE_SIDE, t / PROBE_SIDE);
        let w = texel_solid_angle(t) * scale_sa * dot(d, n).max(0.0);
        exact = add(exact, scale(*l, w));
    }
    let a0 = std::f32::consts::PI * SH_Y0;
    let a1 = 2.0 * std::f32::consts::PI / 3.0 * SH_Y1;
    for (c, coeffs) in sh.iter_mut().enumerate() {
        let l1 = a0 * coeffs[0] + a1 * (coeffs[1] * n[0] + coeffs[2] * n[1] + coeffs[3] * n[2]);
        if l1 > 1e-4 {
            let k = (exact[c] / l1).clamp(0.0, SP_SH_FIT_MAX);
            for v in coeffs.iter_mut() {
                *v *= k;
            }
        }
    }
    (sh, exact)
}

/// The frames a pixel's history, or a tile's mean, may average `k` frames after the tile's
/// last change: one (none of the past) for [`SP_SETTLE`] frames while a change's later bounces
/// arrive, then one more a frame up to [`SCREEN_PROBE_MAX_HISTORY`].
pub fn history_cap(k: f32) -> f32 {
    (k - SP_SETTLE).clamp(1.0, SCREEN_PROBE_MAX_HISTORY)
}

/// A uniform tile's change statistics after this frame's value `x` (its probe's exact
/// irradiance at its normal, as luminance) and the statistics of the tile its probe's pixel was
/// at last frame, if any (LGT-46; the WGSL's `sp_tile_update`): `[mean, relative variance,
/// frames since its last change, depth, drift, 0, 0, 0]`.
///
/// The variance follows each frame's squared relative deviation from the mean less the drift
/// (so a steady trend is not read as noise), capped at [`SP_CHANGE_SIGMAS`] of its standard
/// deviations so a change does not swell it. The tile's
/// light has changed where `x` is off the mean by more than that and by more than
/// [`SP_CHANGE_RATIO`] either way: its count starts again from `x`. Otherwise the mean averages over
/// [`history_cap`] frames; and where the signed deviations' fast average (the drift) is more
/// than [`SP_DRIFT_SIGMAS`] of its own standard deviation from zero, the light is moving one
/// way (a light's later bounces arriving) and the count is held to [`SP_DRIFT_HISTORY`] frames
/// past settling, so the history follows it rather than lag a bounce at a time.
pub fn tile_update(prev: Option<[f32; 8]>, x: f32, depth: f32) -> [f32; 8] {
    let prev = prev.unwrap_or([0.0; 8]);
    if prev[2] < 1.0 || (prev[3] - depth).abs() > SP_TILE_DEPTH * depth {
        return [x, SP_TILE_VAR0, 1.0, depth, 0.0, 0.0, 0.0, 0.0];
    }
    let sd = (x - prev[0]) / prev[0].max(1e-3);
    let r = sd.abs();
    let d = prev[4] + (sd - prev[4]) * SP_DRIFT_BLEND;
    let e = sd - d;
    let var = prev[1]
        + ((e * e).min(SP_CHANGE_SIGMAS * SP_CHANGE_SIGMAS * prev[1]) - prev[1])
            * SP_TILE_VAR_BLEND;
    let ratio = (x.max(1e-6) / prev[0].max(1e-6)).ln().abs();
    if r > SP_CHANGE_SIGMAS * prev[1].sqrt() && ratio > SP_CHANGE_RATIO.ln() {
        return [x, var, 1.0, depth, 0.0, 0.0, 0.0, 0.0];
    }
    let mut k = (prev[2] + 1.0).min(SCREEN_PROBE_MAX_HISTORY + SP_SETTLE);
    if d.abs() > SP_DRIFT_SIGMAS * (prev[1] * SP_DRIFT_BLEND / (2.0 - SP_DRIFT_BLEND)).sqrt() {
        k = k.min(SP_SETTLE + SP_DRIFT_HISTORY);
    }
    let mean = prev[0] + (x - prev[0]) / history_cap(k);
    [mean, var, k, depth, d, 0.0, 0.0, 0.0]
}

/// Irradiance at normal `n` from L1 SH of radiance (`[c0, cx, cy, cz]` a channel), clamped at 0.
pub fn sh_irradiance(sh: &[[f32; 4]; 3], n: [f32; 3]) -> [f32; 3] {
    let a0 = std::f32::consts::PI * SH_Y0;
    let a1 = 2.0 * std::f32::consts::PI / 3.0 * SH_Y1;
    std::array::from_fn(|c| {
        let s = sh[c];
        (a0 * s[0] + a1 * (s[1] * n[0] + s[2] * n[1] + s[3] * n[2])).max(0.0)
    })
}

/// How well a probe at `q` with normal `nq` serves a point `p` with normal `n` at depth `depth`:
/// its distance from `p`'s plane against a share of the depth, times the normals' agreement.
pub(crate) fn plane_weight(p: [f32; 3], n: [f32; 3], depth: f32, q: [f32; 3], nq: [f32; 3]) -> f32 {
    let d = dot(sub(q, p), n).abs();
    let w = (1.0 - d / (SP_PLANE_TOLERANCE * depth)).clamp(0.0, 1.0);
    w * dot(n, nq).max(0.0)
}

/// The four uniform probes the gather reads at pixel `px` and their bilinear weights.
pub(crate) fn gather_corners(layout: &ScreenProbeLayout, px: [u32; 2]) -> [(u32, f32); 4] {
    let s = layout.spacing as f32;
    let mut b = [0u32; 2];
    let mut b1 = [0u32; 2];
    let mut f = [0.0f32; 2];
    for k in 0..2 {
        let t = layout.tiles[k];
        let u = (px[k] as f32 + 0.5) / s - 0.5;
        if t < 2 {
            b[k] = 0;
            b1[k] = 0;
            f[k] = 0.0;
        } else {
            let base = (u.floor().max(0.0) as u32).min(t - 2);
            b[k] = base;
            b1[k] = base + 1;
            f[k] = (u - base as f32).clamp(0.0, 1.0);
        }
    }
    let tx = layout.tiles[0];
    [
        (b[0] + b[1] * tx, (1.0 - f[0]) * (1.0 - f[1])),
        (b1[0] + b[1] * tx, f[0] * (1.0 - f[1])),
        (b[0] + b1[1] * tx, (1.0 - f[0]) * f[1]),
        (b1[0] + b1[1] * tx, f[0] * f[1]),
    ]
}

/// The f16 a storage write of `v` stores.
fn half(v: f32) -> f32 {
    euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(v))
}

/// Salt of the history's rounding.
const SP_ROUND_SALT: u32 = 0x68e3_1da4;

/// `v` (at least 0) as the history stores it (LGT-46): one of the two halves around it, the
/// upper where `u` (in [0, 1)) is under `v`'s share of the step between them, so the rounding
/// has no bias and the store converts it exactly. A history averaging 16 frames moves by a
/// sixteenth of each frame's difference, which a store's rounding to a half drops wherever it
/// is under the half's step (a quarter of a percent of the value at 16 frames); lavapipe's
/// rounds toward zero, so a steady history stopped 0.6% under the light it averaged.
pub fn round_half(v: f32, u: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    if v >= 65504.0 {
        return 65504.0;
    }
    let e = ((v.to_bits() >> 23) & 0xff) as i32 - 127;
    let (lo, step) = if e < -14 {
        let step = f32::from_bits(((-24 + 127) as u32) << 23);
        ((v / step).floor() * step, step)
    } else {
        (
            f32::from_bits(v.to_bits() & 0xffff_e000),
            f32::from_bits(((e - 10 + 127) as u32) << 23),
        )
    };
    if u * step < v - lo {
        lo + step
    } else {
        lo
    }
}

/// The CPU twin of the screen probes.
#[derive(Clone, Debug)]
pub struct CpuScreenProbes {
    layout: ScreenProbeLayout,
    rays: u32,
    hzb: Vec<f32>,
    probes: Vec<ScreenProbe>,
    radiance: Vec<u32>,
    sh: Vec<[[f32; 4]; 3]>,
    diffuse: Vec<[f32; 4]>,
    history: Vec<[f32; 4]>,
    prev_depth: Vec<f32>,
    tiles: Vec<[f32; 8]>,
    history_valid: bool,
    stats: ScreenProbeStats,
}

/// What a frame's probes read besides the G-buffer.
struct World<'a> {
    cache: &'a SurfaceCache,
    scene: PackedScene,
    surface: &'a CpuSurfaceCache,
    radiance: Option<&'a CpuRadianceCache>,
    sky_up: [f32; 3],
    sky_down: [f32; 3],
    near_field: f32,
}

impl World<'_> {
    fn sky(&self, d: [f32; 3]) -> [f32; 3] {
        if d[1] >= 0.0 {
            self.sky_up
        } else {
            self.sky_down
        }
    }

    fn rc(&self, p: [f32; 3], d: [f32; 3]) -> Option<[f32; 3]> {
        let rc = self.radiance?;
        sample_probes(rc.per_side(), rc.levels(), p, d, |i| rc.words()[i])
    }

    fn rc_weighted(&self, p: [f32; 3], d: [f32; 3]) -> Option<([f32; 3], f32)> {
        let rc = self.radiance?;
        sample_probes_weighted(rc.per_side(), rc.levels(), p, d, |i| rc.words()[i])
    }

    fn card(&self, o: [f32; 3], d: [f32; 3], t: f32, instance: usize) -> [f32; 3] {
        self.surface.hit_radiance(
            self.cache,
            &self.scene,
            self.surface.radiance(),
            o,
            d,
            TraceHit { t, instance },
        )
    }

    fn trace(&self, o: [f32; 3], d: [f32; 3], tmax: f32) -> Traced {
        crate::surface_cache::trace(self.cache, &self.scene, o, d, tmax)
    }

    /// The world part of a ray from `o` along `d` that is known free to `t0`.
    fn radiance(&self, o: [f32; 3], d: [f32; 3], t0: f32) -> [f32; 3] {
        let near = self.near_field;
        if t0 < near {
            let start = add(o, scale(d, t0));
            match self.trace(start, d, near - t0) {
                Traced::Hit { t, instance } => return self.card(start, d, t, instance),
                Traced::Escaped { t } => {
                    return self
                        .rc(add(start, scale(d, t)), d)
                        .unwrap_or_else(|| self.sky(d));
                }
                Traced::Miss => {}
            }
        }
        let end = add(o, scale(d, near.max(t0)));
        let rc = self.rc_weighted(end, d);
        if let Some((c, w)) = rc
            && w >= SP_RC_TRUST
        {
            return c;
        }
        match self.trace(end, d, SURFACE_CACHE_TRACE_M - near) {
            Traced::Hit { t, instance } => self.card(end, d, t, instance),
            Traced::Miss | Traced::Escaped { .. } => rc.map_or_else(|| self.sky(d), |(c, _)| c),
        }
    }
}

/// What the screen trace found.
enum Screen {
    Hit([f32; 3]),
    /// Nothing seen; the ray is known free to this distance.
    Free(f32),
}

impl CpuScreenProbes {
    pub fn new(settings: ScreenProbeSettings, width: u32, height: u32) -> Self {
        let settings = settings.clamped();
        let layout = ScreenProbeLayout::new(settings, width, height);
        let total = layout.total() as usize;
        let pixels = (layout.width * layout.height) as usize;
        Self {
            layout,
            rays: settings.rays,
            hzb: vec![0.0; layout.hzb_len() as usize],
            probes: vec![ScreenProbe::default(); total],
            radiance: vec![0; total * SCREEN_PROBE_TEXELS],
            sh: vec![[[0.0; 4]; 3]; total],
            diffuse: vec![[0.0; 4]; pixels],
            history: vec![[0.0; 4]; pixels],
            prev_depth: vec![0.0; pixels],
            tiles: vec![[0.0; 8]; layout.uniform() as usize],
            history_valid: false,
            stats: ScreenProbeStats::default(),
        }
    }

    pub fn layout(&self) -> ScreenProbeLayout {
        self.layout
    }

    /// Forgets the history (a camera cut).
    pub fn reset_history(&mut self) {
        self.history_valid = false;
    }

    pub fn probes(&self) -> &[ScreenProbe] {
        &self.probes
    }

    /// RGB9E5 radiance, 64 texels a slot (octahedral `x + 8 y`), after the trace.
    pub fn radiance(&self) -> &[u32] {
        &self.radiance
    }

    /// L1 SH of the filtered radiance a slot.
    pub fn sh(&self) -> &[[[f32; 4]; 3]] {
        &self.sh
    }

    /// Each uniform tile's change statistics ([`tile_update`]); zeros for an empty tile.
    pub fn tiles(&self) -> &[[f32; 8]] {
        &self.tiles
    }

    /// The gather: irradiance and validity a pixel, as the GPU's Rgba16Float stores them.
    pub fn diffuse(&self) -> &[[f32; 4]] {
        &self.diffuse
    }

    pub fn stats(&self) -> ScreenProbeStats {
        self.stats
    }

    /// One frame: places, traces, filters and gathers. `surface` and `radiance` are the twins
    /// after this frame's cache updates, planned by `surface_plan` from the same camera.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        view: &ScreenView,
        inputs: &ScreenInputs<'_>,
        cache: &SurfaceCache,
        surface_plan: &FramePlan,
        surface: &CpuSurfaceCache,
        radiance: Option<&CpuRadianceCache>,
        lighting: &CacheLighting,
    ) {
        let near_field = match radiance {
            Some(rc) if rc.levels()[0].spacing > 0.0 => {
                SCREEN_PROBE_NEAR_FIELD_SPACINGS * rc.levels()[0].spacing
            }
            _ => SURFACE_CACHE_TRACE_M,
        };
        let world = World {
            cache,
            scene: cache.pack(surface_plan.origin),
            surface,
            radiance,
            sky_up: lighting.sky.0,
            sky_down: lighting.sky.1,
            near_field,
        };
        self.build_hzb(inputs);
        self.place(view, inputs);
        let mut rays = 0u64;
        for slot in 0..self.probes.len() {
            rays += u64::from(self.trace_probe(view, inputs, &world, slot as u32));
        }
        let filtered: Vec<([[f32; 4]; 3], [f32; 3])> = (0..self.probes.len())
            .map(|slot| self.filter_probe(slot as u32))
            .collect();
        let tiles: Vec<[f32; 8]> = (0..self.layout.uniform() as usize)
            .map(|slot| {
                let p = self.probes[slot];
                if p.flags & SP_VALID == 0 {
                    return [0.0; 8];
                }
                let x = luminance(filtered[slot].1);
                tile_update(self.previous_tile(inputs, p.pixel), x, p.depth)
            })
            .collect();
        self.tiles = tiles;
        self.sh = filtered.into_iter().map(|(sh, _)| sh).collect();
        self.gather(view, inputs);
        let (mut uniform, mut adaptive, mut disoccluded) = (0, 0, 0);
        for p in &self.probes {
            if p.flags & SP_VALID != 0 {
                if p.flags & SP_ADAPTIVE != 0 {
                    adaptive += 1;
                } else {
                    uniform += 1;
                }
                if p.flags & SP_DISOCCLUDED != 0 {
                    disoccluded += 1;
                }
            }
        }
        self.stats = ScreenProbeStats {
            uniform,
            adaptive,
            disoccluded,
            rays,
            bytes: self.layout.bytes(),
        };
    }

    fn depth_at(&self, inputs: &ScreenInputs<'_>, level: usize, c: [u32; 2]) -> f32 {
        if level == 0 {
            let d = inputs.depth[(c[1] * self.layout.width + c[0]) as usize];
            return if d > 0.0 { d } else { SP_FAR };
        }
        let (size, offset) = self.layout.hzb_levels()[level];
        self.hzb[(offset + c[1] * size[0] + c[0]) as usize]
    }

    /// The closest-depth pyramid's levels 1 to 5: each texel the nearest of the 2 × 2 below.
    fn build_hzb(&mut self, inputs: &ScreenInputs<'_>) {
        let levels = self.layout.hzb_levels();
        for l in 1..SCREEN_HZB_LEVELS {
            let (below, _) = levels[l - 1];
            let (size, offset) = levels[l];
            for y in 0..size[1] {
                for x in 0..size[0] {
                    let mut m = SP_FAR;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let c = [2 * x + dx, 2 * y + dy];
                        if c[0] < below[0] && c[1] < below[1] {
                            m = m.min(self.depth_at(inputs, l - 1, c));
                        }
                    }
                    self.hzb[(offset + y * size[0] + x) as usize] = m;
                }
            }
        }
    }

    fn pixel_depth(&self, inputs: &ScreenInputs<'_>, p: [u32; 2]) -> f32 {
        inputs.depth[(p[1] * self.layout.width + p[0]) as usize]
    }

    /// A pixel's camera-relative position and normal.
    fn surface_at(
        &self,
        view: &ScreenView,
        inputs: &ScreenInputs<'_>,
        p: [u32; 2],
    ) -> ([f32; 3], [f32; 3], f32) {
        let d = self.pixel_depth(inputs, p);
        let pv = view.view_pos([p[0] as f32 + 0.5, p[1] as f32 + 0.5], d);
        let n = oct_decode_normal(inputs.normal[(p[1] * self.layout.width + p[0]) as usize]);
        (view.to_world(pv), n, d)
    }

    /// Last frame's statistics of the tile pixel `p` was in, with a history.
    fn previous_tile(&self, inputs: &ScreenInputs<'_>, p: [u32; 2]) -> Option<[f32; 8]> {
        if !self.history_valid {
            return None;
        }
        let (w, h) = (self.layout.width, self.layout.height);
        let m = inputs.motion[(p[1] * w + p[0]) as usize];
        let u = (p[0] as f32 + 0.5) / w as f32 - m[0];
        let v = (p[1] as f32 + 0.5) / h as f32 - m[1];
        if !((0.0..1.0).contains(&u) && (0.0..1.0).contains(&v)) {
            return None;
        }
        let s = self.layout.spacing;
        let qx = ((u * w as f32) as u32).min(w - 1) / s;
        let qy = ((v * h as f32) as u32).min(h - 1) / s;
        Some(self.tiles[(qx + qy * self.layout.tiles[0]) as usize])
    }

    /// The pixel of last frame a pixel's history is at, if its depth agrees.
    fn reprojected(&self, inputs: &ScreenInputs<'_>, p: [u32; 2], depth: f32) -> Option<usize> {
        if !self.history_valid {
            return None;
        }
        let (w, h) = (self.layout.width, self.layout.height);
        let m = inputs.motion[(p[1] * w + p[0]) as usize];
        let u = (p[0] as f32 + 0.5) / w as f32 - m[0];
        let v = (p[1] as f32 + 0.5) / h as f32 - m[1];
        if !((0.0..1.0).contains(&u) && (0.0..1.0).contains(&v)) {
            return None;
        }
        let q = [
            ((u * w as f32) as u32).min(w - 1),
            ((v * h as f32) as u32).min(h - 1),
        ];
        let i = (q[1] * w + q[0]) as usize;
        let pd = self.prev_depth[i];
        ((pd - depth).abs() <= SP_HISTORY_DEPTH * depth).then_some(i)
    }

    /// Tile `(i, j)`'s uniform probe pixel: the first of four candidates holding geometry.
    fn uniform_pixel(
        &self,
        inputs: &ScreenInputs<'_>,
        frame: u64,
        tile: [u32; 2],
    ) -> Option<[u32; 2]> {
        let s = self.layout.spacing;
        let h = hash((frame as u32) ^ hash(tile[0] | tile[1] << 16));
        let o = [h % s, (h >> 16) % s];
        for k in 0..4u32 {
            let c = [(o[0] + (k & 1) * s / 2) % s, (o[1] + (k >> 1) * s / 2) % s];
            let p = [tile[0] * s + c[0], tile[1] * s + c[1]];
            if p[0] < self.layout.width
                && p[1] < self.layout.height
                && self.pixel_depth(inputs, p) > 0.0
            {
                return Some(p);
            }
        }
        None
    }

    fn make_probe(
        &self,
        view: &ScreenView,
        inputs: &ScreenInputs<'_>,
        p: [u32; 2],
        flags: u32,
    ) -> ScreenProbe {
        let (pos, normal, depth) = self.surface_at(view, inputs, p);
        let mut flags = flags | SP_VALID;
        let mut rays = self.rays;
        if self.reprojected(inputs, p, depth).is_none() {
            flags |= SP_DISOCCLUDED;
            rays = (2 * rays).min(MAX_SCREEN_PROBE_RAYS);
        }
        ScreenProbe {
            pos,
            depth,
            normal,
            pixel: p,
            flags,
            rays,
        }
    }

    /// Uniform probes, then the adaptive ones of the sub-tiles they serve poorly.
    fn place(&mut self, view: &ScreenView, inputs: &ScreenInputs<'_>) {
        let l = self.layout;
        let [tx, ty] = l.tiles;
        for j in 0..ty {
            for i in 0..tx {
                let slot = (i + j * tx) as usize;
                self.probes[slot] = match self.uniform_pixel(inputs, view.frame, [i, j]) {
                    Some(p) => self.make_probe(view, inputs, p, 0),
                    None => ScreenProbe::default(),
                };
            }
        }
        let half = l.spacing / 2;
        let uniform = l.uniform();
        for b in 0..2 * ty {
            for a in 0..2 * tx {
                let slot = (uniform + a + b * 2 * tx) as usize;
                self.probes[slot] = ScreenProbe::default();
                let p = [a * half + half / 2, b * half + half / 2];
                if p[0] >= l.width || p[1] >= l.height || self.pixel_depth(inputs, p) <= 0.0 {
                    continue;
                }
                let (pos, n, depth) = self.surface_at(view, inputs, p);
                let mut served = 0.0f32;
                for (c, w) in gather_corners(&l, p) {
                    let q = self.probes[c as usize];
                    if q.flags & SP_VALID != 0 {
                        served += w * plane_weight(pos, n, depth, q.pos, q.normal);
                    }
                }
                if served < SP_ADAPTIVE_MIN_WEIGHT {
                    self.probes[slot] = self.make_probe(view, inputs, p, SP_ADAPTIVE);
                }
            }
        }
    }

    /// The screen part of a ray from camera-relative `o` along `d`, at most `tmax`.
    fn screen_trace(
        &self,
        view: &ScreenView,
        inputs: &ScreenInputs<'_>,
        o: [f32; 3],
        d: [f32; 3],
        tmax: f32,
    ) -> Screen {
        let Some(history) = inputs.hdr_history else {
            return Screen::Free(0.0);
        };
        let (w, h) = (self.layout.width, self.layout.height);
        let ov = view.to_view(o);
        let dv = view.to_view(d);
        let mut t_end = tmax;
        if dv[2] > 0.0 {
            t_end = t_end.min((-SP_TRACE_NEAR - ov[2]) / dv[2]);
        }
        if t_end <= 0.0 || -ov[2] < SP_TRACE_NEAR {
            return Screen::Free(0.0);
        }
        let ev = add(ov, scale(dv, t_end));
        let s0 = view.project(ov);
        let s1 = view.project(ev);
        let iz0 = 1.0 / -ov[2];
        let iz1 = 1.0 / -ev[2];
        let delta = [s1[0] - s0[0], s1[1] - s0[1]];
        let len = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
        if len < 1.5 {
            return Screen::Free(0.0);
        }
        let t_at = |s: f32| t_end * (s * iz1) / (iz0 + (iz1 - iz0) * s);
        let mut s = 1.5 / len;
        // How far the ray is known in front of every surface (LGT-42): where it goes behind one,
        // or meets one, the world trace starts from here, not from past a thin wall.
        let mut s_free = 0.0f32;
        let mut level = 0usize;
        let levels = self.layout.hzb_levels();
        for _ in 0..SCREEN_TRACE_STEPS {
            if s >= 1.0 {
                return Screen::Free(t_end);
            }
            let p = [s0[0] + delta[0] * s, s0[1] + delta[1] * s];
            if !(p[0] >= 0.0 && p[0] < w as f32 && p[1] >= 0.0 && p[1] < h as f32) {
                return Screen::Free(t_at(s));
            }
            let size = (1u32 << level) as f32;
            let cell = [(p[0] / size) as u32, (p[1] / size) as u32];
            let cell = [
                cell[0].min(levels[level].0[0] - 1),
                cell[1].min(levels[level].0[1] - 1),
            ];
            let mut s_exit = 1.0f32;
            for k in 0..2 {
                if delta[k] > 0.0 {
                    s_exit = s_exit.min(((cell[k] + 1) as f32 * size - s0[k]) / delta[k]);
                } else if delta[k] < 0.0 {
                    s_exit = s_exit.min((cell[k] as f32 * size - s0[k]) / delta[k]);
                }
            }
            let za = 1.0 / (iz0 + (iz1 - iz0) * s);
            let zb = 1.0 / (iz0 + (iz1 - iz0) * s_exit);
            let zmin = za.min(zb);
            let hz = self.depth_at(inputs, level, cell);
            // The whole segment in front of the cell's closest surface: skip it (LGT-42; its
            // nearer end alone skipped rays that cross a surface inside the cell).
            if za.max(zb) < hz {
                s_free = s_exit;
                s = s_exit + 0.01 / len;
                level = (level + 1).min(SCREEN_HZB_LEVELS - 1);
                continue;
            }
            if level > 0 {
                level -= 1;
                continue;
            }
            let thick = 0.15f32.max(0.03 * hz);
            if zmin > hz + thick {
                // Behind a surface: what is there is unknown.
                return Screen::Free(t_at(s_free));
            }
            // A hit: last frame's light there.
            let m = inputs.motion[(cell[1] * w + cell[0]) as usize];
            let u = (cell[0] as f32 + 0.5) / w as f32 - m[0];
            let v = (cell[1] as f32 + 0.5) / h as f32 - m[1];
            if !((0.0..1.0).contains(&u) && (0.0..1.0).contains(&v)) {
                return Screen::Free(t_at(s_free));
            }
            let q = [
                ((u * w as f32) as u32).min(w - 1),
                ((v * h as f32) as u32).min(h - 1),
            ];
            return Screen::Hit(history[(q[1] * w + q[0]) as usize]);
        }
        Screen::Free(t_at(s))
    }

    /// Traces a slot's probe; returns its rays.
    fn trace_probe(
        &mut self,
        view: &ScreenView,
        inputs: &ScreenInputs<'_>,
        world: &World<'_>,
        slot: u32,
    ) -> u32 {
        let probe = self.probes[slot as usize];
        let base = slot as usize * SCREEN_PROBE_TEXELS;
        if probe.flags & SP_VALID == 0 {
            self.radiance[base..base + SCREEN_PROBE_TEXELS].fill(0);
            return 0;
        }
        let o = add(
            probe.pos,
            scale(probe.normal, 0.05f32.max(0.005 * probe.depth)),
        );
        // Weights: the cosine and the light the radiance cache saw that way.
        let mut guide = [[0.0f32; 3]; SCREEN_PROBE_TEXELS];
        let mut weight = [0.0f32; SCREEN_PROBE_TEXELS];
        for t in 0..SCREEN_PROBE_TEXELS as u32 {
            let d = octahedral_dir(t % PROBE_SIDE, t / PROBE_SIDE);
            let g = world.rc(o, d).unwrap_or_else(|| world.sky(d));
            guide[t as usize] = g;
            let c = dot(d, probe.normal);
            weight[t as usize] = if c < SP_COS_CULL {
                0.0
            } else {
                (c.max(0.0) + 0.05) * (luminance(g) + 1.0)
            };
        }
        let counts = allot(&weight, probe.rays);
        let total: u32 = counts.iter().sum();
        let seed = hash(view.frame as u32 ^ hash(slot));
        let mut texels = [[0.0f32; 3]; SCREEN_PROBE_TEXELS];
        for t in 0..SCREEN_PROBE_TEXELS as u32 {
            let n = counts[t as usize];
            let radiance = if n == 0 {
                guide[t as usize]
            } else {
                let h = hash(seed ^ t.wrapping_mul(0x9e37_79b9));
                let j0 = unit(h);
                let j1 = unit(hash(h));
                let mut sum = [0.0f32; 3];
                for k in 0..n {
                    let a = fract(j0 + k as f32 * 0.754_877_7);
                    let b = fract(j1 + k as f32 * 0.569_840_3);
                    let fx = ((t % PROBE_SIDE) as f32 + a) * 0.25 - 1.0;
                    let fy = ((t / PROBE_SIDE) as f32 + b) * 0.25 - 1.0;
                    let d = oct_point(fx, fy).0;
                    let c = match self.screen_trace(view, inputs, o, d, SURFACE_CACHE_TRACE_M) {
                        Screen::Hit(c) => c,
                        Screen::Free(ts) => world.radiance(o, d, (ts - SP_BACKOFF_M).max(0.0)),
                    };
                    sum = add(sum, c);
                }
                scale(sum, 1.0 / n as f32)
            };
            texels[t as usize] = radiance;
        }
        // A texel facing into the probe's surface takes its mirror image in the probe's plane
        // (LGT-46): no ray goes that way, and the radiance cache's light there can come from
        // beyond a thin wall, which the SH would carry to the gather's other normals.
        let mut out = [0u32; SCREEN_PROBE_TEXELS];
        for t in 0..SCREEN_PROBE_TEXELS as u32 {
            let d = octahedral_dir(t % PROBE_SIDE, t / PROBE_SIDE);
            let c = dot(d, probe.normal);
            let radiance = if c < SP_COS_CULL {
                texels[octahedral_texel(sub(d, scale(probe.normal, 2.0 * c))) as usize]
            } else {
                texels[t as usize]
            };
            out[t as usize] = pack_rgb9e5(radiance);
        }
        self.radiance[base..base + SCREEN_PROBE_TEXELS].copy_from_slice(&out);
        total
    }

    /// A slot's texels averaged with its neighbours' by plane agreement, as L1 SH fitted to their
    /// exact irradiance at the probe's normal ([`project_sh_at`]), and that irradiance.
    fn filter_probe(&self, slot: u32) -> ([[f32; 4]; 3], [f32; 3]) {
        let probe = self.probes[slot as usize];
        if probe.flags & SP_VALID == 0 {
            return ([[0.0; 4]; 3], [0.0; 3]);
        }
        let neighbours = self.neighbours(slot);
        let mut filtered = [[0.0f32; 3]; SCREEN_PROBE_TEXELS];
        for (t, out) in filtered.iter_mut().enumerate() {
            let mut sum = [0.0f32; 3];
            let mut wsum = 0.0f32;
            for &(n, w) in neighbours.iter().filter(|(_, w)| *w > 0.0) {
                let c = unpack_rgb9e5(self.radiance[n as usize * SCREEN_PROBE_TEXELS + t]);
                sum = add(sum, scale(c, w));
                wsum += w;
            }
            *out = scale(sum, 1.0 / wsum);
        }
        project_sh_exact(&filtered, probe.normal)
    }

    /// A slot's filter neighbours and weights, itself first (weight 1): a uniform probe's eight
    /// uniform neighbours, an adaptive probe's four gather probes. Empty slots weigh 0.
    fn neighbours(&self, slot: u32) -> [(u32, f32); 9] {
        let l = self.layout;
        let p = self.probes[slot as usize];
        let mut out = [(slot, 0.0f32); 9];
        out[0] = (slot, 1.0);
        let weigh = |q: u32| {
            let q_probe = self.probes[q as usize];
            if q_probe.flags & SP_VALID == 0 {
                0.0
            } else {
                plane_weight(p.pos, p.normal, p.depth, q_probe.pos, q_probe.normal)
            }
        };
        if slot < l.uniform() {
            let (i, j) = ((slot % l.tiles[0]) as i32, (slot / l.tiles[0]) as i32);
            let mut k = 1;
            for dj in -1..=1i32 {
                for di in -1..=1i32 {
                    if di == 0 && dj == 0 {
                        continue;
                    }
                    let (x, y) = (i + di, j + dj);
                    if x >= 0 && y >= 0 && x < l.tiles[0] as i32 && y < l.tiles[1] as i32 {
                        let q = x as u32 + y as u32 * l.tiles[0];
                        out[k] = (q, weigh(q));
                    }
                    k += 1;
                }
            }
        } else {
            for (k, (q, _)) in gather_corners(&l, p.pixel).into_iter().enumerate() {
                out[1 + k] = (q, weigh(q));
            }
        }
        out
    }

    /// The full-resolution gather and the history.
    fn gather(&mut self, view: &ScreenView, inputs: &ScreenInputs<'_>) {
        let l = self.layout;
        let (w, h) = (l.width, l.height);
        let half_px = l.spacing / 2;
        let mut history = vec![[0.0f32; 4]; (w * h) as usize];
        let mut depth_out = vec![0.0f32; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let d = inputs.depth[i];
                if d <= 0.0 {
                    self.diffuse[i] = [0.0; 4];
                    continue;
                }
                let (pos, n, depth) = self.surface_at(view, inputs, [x, y]);
                let mut sum = [0.0f32; 3];
                let mut wsum = 0.0f32;
                // The longest history the tiles it reads allow.
                let mut cap = SCREEN_PROBE_MAX_HISTORY;
                let adaptive = l.uniform() + x / half_px + (y / half_px) * 2 * l.tiles[0];
                let corners = gather_corners(&l, [x, y]);
                let candidates = [
                    corners[0],
                    corners[1],
                    corners[2],
                    corners[3],
                    (adaptive, 1.0),
                ];
                for (slot, bw) in candidates {
                    let p = self.probes[slot as usize];
                    if p.flags & SP_VALID == 0 || bw <= 0.0 {
                        continue;
                    }
                    let pw = bw * plane_weight(pos, n, depth, p.pos, p.normal);
                    if pw <= 0.0 {
                        continue;
                    }
                    if slot < l.uniform() {
                        cap = cap.min(history_cap(self.tiles[slot as usize][2]));
                    }
                    let e = sh_irradiance(&self.sh[slot as usize], n);
                    sum = add(sum, scale(e, pw));
                    wsum += pw;
                }
                let (e, validity) = if wsum > 1e-3 {
                    (
                        scale(sum, 1.0 / wsum),
                        (wsum / SP_ADAPTIVE_MIN_WEIGHT).min(1.0),
                    )
                } else {
                    // No probe on the pixel's plane (a crease, a sliver at the screen's edge):
                    // the nearby probes by distance alone, at a token validity, rather than
                    // nothing (LGT-42).
                    let mut sum = [0.0f32; 3];
                    let mut bsum = 0.0f32;
                    for (slot, bw) in candidates {
                        let p = self.probes[slot as usize];
                        if p.flags & SP_VALID == 0 || bw <= 0.0 {
                            continue;
                        }
                        let e = sh_irradiance(&self.sh[slot as usize], n);
                        sum = add(sum, scale(e, bw));
                        bsum += bw;
                    }
                    if bsum > 1e-3 {
                        (scale(sum, 1.0 / bsum), SP_FALLBACK_VALIDITY)
                    } else {
                        ([0.0; 3], 0.0)
                    }
                };
                let (out, count) = match self.reprojected(inputs, [x, y], depth) {
                    Some(j) if wsum > 1e-3 => {
                        let hist = self.history[j];
                        let count = (hist[3] + 1.0).min(cap).max(1.0);
                        let a = 1.0 / count;
                        let c: [f32; 3] = std::array::from_fn(|k| hist[k] + (e[k] - hist[k]) * a);
                        (c, count)
                    }
                    _ => (e, 1.0),
                };
                let u = unit(hash(view.frame as u32 ^ hash(i as u32 ^ SP_ROUND_SALT)));
                history[i] = [
                    round_half(out[0], u),
                    round_half(out[1], u),
                    round_half(out[2], u),
                    count,
                ];
                depth_out[i] = depth;
                self.diffuse[i] = [half(out[0]), half(out[1]), half(out[2]), half(validity)];
            }
        }
        self.history = history;
        self.prev_depth = depth_out;
        self.history_valid = true;
    }
}

/// Rays a texel for `weights` and a probe's `rays`: the `min(rays, live)` heaviest texels one
/// each (ties by index), the rest shared among them by weight, rounded down.
pub(crate) fn allot(weights: &[f32; SCREEN_PROBE_TEXELS], rays: u32) -> [u32; SCREEN_PROBE_TEXELS] {
    let live = weights.iter().filter(|w| **w > 0.0).count() as u32;
    let traced = rays.min(live);
    let mut rank = [0u32; SCREEN_PROBE_TEXELS];
    for t in 0..SCREEN_PROBE_TEXELS {
        let mut r = 0;
        for u in 0..SCREEN_PROBE_TEXELS {
            if weights[u] > weights[t] || (weights[u] == weights[t] && u < t) {
                r += 1;
            }
        }
        rank[t] = r;
    }
    let mut wsum = 0.0f32;
    for t in 0..SCREEN_PROBE_TEXELS {
        if rank[t] < traced && weights[t] > 0.0 {
            wsum += weights[t];
        }
    }
    let extra = (rays - traced) as f32;
    std::array::from_fn(|t| {
        if rank[t] < traced && weights[t] > 0.0 {
            1 + (extra * weights[t] / wsum).floor() as u32
        } else {
            0
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allotment_spends_at_most_the_budget_and_favours_weight() {
        let mut w = [0.0f32; SCREEN_PROBE_TEXELS];
        for (t, v) in w.iter_mut().enumerate().take(40) {
            *v = 1.0 + t as f32;
        }
        let c = allot(&w, 64);
        let total: u32 = c.iter().sum();
        assert!((64 - 40..=64).contains(&total), "{total}");
        assert!(c[39] >= c[0]);
        assert!(c[40..].iter().all(|&n| n == 0));
        // Fewer rays than live texels: the heaviest get one each.
        let c = allot(&w, 8);
        assert_eq!(c.iter().sum::<u32>(), 8);
        assert!(c[32..40].iter().all(|&n| n == 1));
    }

    /// A deterministic noise in [-1, 1).
    fn noise(i: u32) -> f32 {
        unit(hash(i)) * 2.0 - 1.0
    }

    #[test]
    fn a_still_tile_keeps_its_history_and_a_switch_drops_it() {
        // 10% noise about 100: the count climbs to the longest history.
        let mut t = tile_update(None, 100.0, 3.0);
        for i in 0..80 {
            t = tile_update(Some(t), 100.0 * (1.0 + 0.1 * noise(i)), 3.0);
        }
        assert_eq!(history_cap(t[2]), SCREEN_PROBE_MAX_HISTORY, "{t:?}");
        assert!((t[0] - 100.0).abs() < 5.0, "{t:?}");
        assert!(t[1].sqrt() < 0.1, "{t:?}");
        // A light switched on: three times the light starts the count again, and the pixels
        // keep no history while it settles.
        t = tile_update(Some(t), 300.0, 3.0);
        assert_eq!((t[0], t[2]), (300.0, 1.0), "{t:?}");
        for _ in 0..SP_SETTLE as usize {
            t = tile_update(Some(t), 300.0, 3.0);
            assert_eq!(history_cap(t[2]), 1.0, "{t:?}");
        }
        // Another surface's statistics (a depth far off) are not taken.
        let other = tile_update(Some(t), 300.0, 9.0);
        assert_eq!(other[2], 1.0);
    }

    #[test]
    fn a_noisy_frame_is_not_a_change_and_a_dimmed_light_is() {
        // LGT-51: a tile learns 10% noise, then one frame of twice its light (a probe's rays
        // finding the window) keeps its history; a third of the light (a lamp switched off)
        // starts it again.
        let mut t = tile_update(None, 100.0, 3.0);
        for i in 0..80 {
            t = tile_update(Some(t), 100.0 * (1.0 + 0.1 * noise(i)), 3.0);
        }
        // The count goes on (the drift may hold it short for a few frames); it does not start
        // again.
        let spike = tile_update(Some(t), 200.0, 3.0);
        assert!(history_cap(spike[2]) > 1.0, "{spike:?}");
        assert!((spike[0] - t[0]).abs() < 0.5 * t[0], "{spike:?}");
        let dimmed = tile_update(Some(t), 100.0 / 3.0, 3.0);
        assert_eq!(dimmed[2], 1.0, "{dimmed:?}");
    }

    #[test]
    fn the_history_rounds_to_halves_without_bias() {
        // Every result is a half, one of the two around the value.
        for v in [0.0f32, 3.0e-6, 0.37, 1.0, 640.3, 2047.9, 70_000.0] {
            for i in 0..16 {
                let r = round_half(v, unit(hash(i)));
                assert_eq!(r, half(r), "{v}");
                assert!(
                    (r - v).abs() <= (v / 1024.0).max(6.0e-8) || v > 65504.0,
                    "{v} {r}"
                );
            }
        }
        // A 16-frame average of a light at 640.3 settles on it; rounding toward zero would
        // hold it a quarter of a percent or more below.
        let mut h = 600.0f32;
        let mut sum = 0.0f64;
        for i in 0..4000u32 {
            h = round_half(h + (640.3 - h) / 16.0, unit(hash(i)));
            if i >= 1000 {
                sum += f64::from(h);
            }
        }
        let mean = sum / 3000.0;
        assert!((mean - 640.3).abs() < 0.05, "{mean}");
    }

    #[test]
    fn a_tile_whose_light_climbs_keeps_a_short_history() {
        // Settled at 100 with 2% noise, then the light climbs 1% a frame (a light's later
        // bounces): no frame is a change, but the drift holds the history short.
        let mut t = tile_update(None, 100.0, 3.0);
        for i in 0..80 {
            t = tile_update(Some(t), 100.0 * (1.0 + 0.02 * noise(i)), 3.0);
        }
        assert_eq!(history_cap(t[2]), SCREEN_PROBE_MAX_HISTORY);
        let mut x = 100.0f32;
        let mut held = false;
        for i in 0..40 {
            x *= 1.01;
            t = tile_update(Some(t), x * (1.0 + 0.02 * noise(1000 + i)), 3.0);
            assert!(t[2] > 1.0, "a change at {i}: {t:?}");
            held |= history_cap(t[2]) <= SP_DRIFT_HISTORY;
        }
        assert!(held, "{t:?}");
        // The mean follows the climb within a few frames' worth of it.
        assert!(t[0] > 0.9 * x, "{} against {x}", t[0]);
    }

    #[test]
    fn solid_angles_sum_to_the_sphere() {
        let s = solid_angle_scale();
        let sum: f32 = (0..64).map(|t| texel_solid_angle(t) * s).sum();
        assert!((sum - 4.0 * std::f32::consts::PI).abs() < 1e-4);
    }

    #[test]
    fn normals_round_trip_the_gbuffer_encoding() {
        for n in [
            [0.0, 1.0, 0.0],
            [0.6, -0.8, 0.0],
            [0.0, 0.0, -1.0],
            [0.48, 0.6, -0.64],
        ] {
            let back = oct_decode_normal(oct_encode_normal(n));
            assert!(
                (0..3).all(|k| (back[k] - n[k]).abs() < 1e-5),
                "{n:?} {back:?}"
            );
        }
    }

    #[test]
    fn settings_clamp() {
        let s = ScreenProbeSettings {
            spacing_px: 13,
            rays: 1000,
        }
        .clamped();
        assert_eq!((s.spacing_px, s.rays), (12, 256));
        let l = ScreenProbeLayout::new(
            ScreenProbeSettings {
                spacing_px: 16,
                rays: 64,
            },
            2560,
            1440,
        );
        assert_eq!(l.tiles, [160, 90]);
        assert_eq!(l.total(), 5 * 14_400);
    }
}
