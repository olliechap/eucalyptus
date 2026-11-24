//! Volumetric clouds on the CPU (ENV-06): the layers, the weather's cover about the eye, the
//! noise the GPU bakes, the density of a layer, the view march and the shadow march. These are
//! the twins of `env.clouds` and `env.cloud_shadow` in [`crate::clouds_gpu`].
//!
//! A layer is a shell between two altitudes above the atmosphere's sea level. A column of it
//! is cloudy where an equalised 2D coverage noise exceeds `1 − cover`, so the cloudy share of
//! the ground is the weather's cover; within a column the density follows a height profile per
//! kind, modulated by a periodic Perlin-Worley shape noise and a Worley detail noise
//! (Schneider's Nubis, simplified). Rays bend over the planet by the parabolic approximation
//! of its curvature, `h(t) = h0 + t·μ + t²(1 − μ²) / 2R`. Light is the atmosphere's sun or
//! moon through its transmittance table, marched toward the light for self-shadowing, with
//! three Wrenninge octaves of a two-lobe Henyey-Greenstein phase, plus the sky's two
//! hemispheres; each step is Hillaire's energy-conserving integral.

use std::collections::HashMap;
use std::sync::Arc;

use euc_math::{Vec3, WorldPos};
use euc_renderer::{Mat4Ext, View};
use euc_weather::{WeatherGrid, WeatherState};

use crate::atmosphere::{
    air_in_front, atmosphere_sky_light_shadowed, ground_light, transmittance_to_top,
    AtmosphereLight, AtmosphereLuts, AtmosphereSky, SkyInputs,
};
use crate::noise_set::CloudNoiseSet;
use crate::sky::{DEFAULT_NITS_PER_LUX, SUN_DISC_MAX_NITS};

/// The kind of a cloud layer, which sets its height profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CloudKind {
    /// Heaped clouds whose tops rise with the column's strength.
    Cumulus,
    /// A flat, even sheet.
    Stratus,
    /// A thin, high band of ice cloud.
    Cirrus,
}

impl CloudKind {
    pub(crate) fn code(self) -> f32 {
        match self {
            CloudKind::Cumulus => 0.0,
            CloudKind::Stratus => 1.0,
            CloudKind::Cirrus => 2.0,
        }
    }
}

/// Where a layer's cover comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CloudCover {
    /// The weather's cover about the eye times `scale`.
    Weather { scale: f32 },
    /// This cover everywhere, `0..=1`, whatever the weather.
    Fixed(f32),
}

/// One cloud layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudLayer {
    pub kind: CloudKind,
    /// Altitude of the base above the atmosphere's sea level, in metres.
    pub base_m: f32,
    /// Depth of the layer, in metres.
    pub thickness_m: f32,
    /// Extinction per metre at full density.
    pub extinction_per_m: f32,
    pub cover: CloudCover,
    /// Size of one cloud cell in metres: the coverage noise repeats every eight cells, the
    /// shape noise every two, the detail noise four times a cell.
    pub cell_m: f32,
}

impl CloudLayer {
    /// Fair-weather cumulus from 1.5 to 3 km, about 100 m visibility inside.
    pub fn cumulus() -> Self {
        Self {
            kind: CloudKind::Cumulus,
            base_m: 1_500.0,
            thickness_m: 1_500.0,
            extinction_per_m: 0.04,
            cover: CloudCover::Weather { scale: 1.0 },
            cell_m: 2_000.0,
        }
    }

    /// A low, even sheet from 800 m to 1.4 km.
    pub fn stratus() -> Self {
        Self {
            kind: CloudKind::Stratus,
            base_m: 800.0,
            thickness_m: 600.0,
            extinction_per_m: 0.03,
            cover: CloudCover::Weather { scale: 1.0 },
            cell_m: 4_000.0,
        }
    }

    /// Thin cirrus at 8 km over half the weather's cover.
    pub fn cirrus() -> Self {
        Self {
            kind: CloudKind::Cirrus,
            base_m: 8_000.0,
            thickness_m: 500.0,
            extinction_per_m: 0.002,
            cover: CloudCover::Weather { scale: 0.5 },
            cell_m: 6_000.0,
        }
    }

    /// The layer with every value in range.
    pub fn cleaned(&self) -> Self {
        let finite = |v: f32, d: f32| if v.is_finite() { v } else { d };
        Self {
            kind: self.kind,
            base_m: finite(self.base_m, 1_500.0).max(0.0),
            thickness_m: finite(self.thickness_m, 1_000.0).max(1.0),
            extinction_per_m: finite(self.extinction_per_m, 0.0).max(0.0),
            cover: match self.cover {
                CloudCover::Weather { scale } => CloudCover::Weather {
                    scale: finite(scale, 1.0).max(0.0),
                },
                CloudCover::Fixed(c) => CloudCover::Fixed(finite(c, 0.0).clamp(0.0, 1.0)),
            },
            cell_m: finite(self.cell_m, 2_000.0).max(10.0),
        }
    }

    pub fn top_m(&self) -> f32 {
        self.base_m + self.thickness_m
    }

    /// The period of the coverage noise in metres.
    pub fn cover_period_m(&self) -> f32 {
        self.cell_m * COVER_NOISE_CELLS as f32
    }

    /// The period of the shape noise in metres.
    pub fn shape_period_m(&self) -> f32 {
        self.cell_m * 2.0
    }

    /// The period of the detail noise in metres.
    pub fn detail_period_m(&self) -> f32 {
        self.cell_m * 0.25
    }

    /// The layer's cover at a place where the weather's cover is `weather`.
    pub fn cover_at(&self, weather: f32) -> f32 {
        match self.cover {
            CloudCover::Weather { scale } => (weather * scale).clamp(0.0, 1.0),
            CloudCover::Fixed(c) => c.clamp(0.0, 1.0),
        }
    }
}

/// At most this many layers are drawn.
pub const MAX_CLOUD_LAYERS: usize = 2;

/// The clouds a game draws over the atmosphere.
#[derive(Clone, Debug, PartialEq)]
pub struct Clouds {
    /// The layers, at most [`MAX_CLOUD_LAYERS`]; more are ignored.
    pub layers: Vec<CloudLayer>,
    /// `None`: the clouds drift on the world's `WindField` at each layer's altitude.
    /// `Some`: on this wind, in metres a second.
    pub wind_m_s: Option<Vec3>,
}

impl Default for Clouds {
    /// Cumulus under cirrus, on the world's wind.
    fn default() -> Self {
        Self {
            layers: vec![CloudLayer::cumulus(), CloudLayer::cirrus()],
            wind_m_s: None,
        }
    }
}

impl Clouds {
    /// The layers drawn, cleaned.
    pub fn used(&self) -> Vec<CloudLayer> {
        self.layers
            .iter()
            .take(MAX_CLOUD_LAYERS)
            .map(CloudLayer::cleaned)
            .collect()
    }

    /// The lowest base and the highest top of the layers drawn, in metres.
    pub fn shell_m(&self) -> Option<(f32, f32)> {
        let used = self.used();
        let low = used.iter().map(|l| l.base_m).reduce(f32::min)?;
        let high = used.iter().map(CloudLayer::top_m).reduce(f32::max)?;
        Some((low, high))
    }
}

/// The weather's cloud cover and rain about the eye: a square grid of texels on the ground,
/// read bilinearly between texel centres and held at its edge beyond them.
#[derive(Clone, Debug, PartialEq)]
pub struct CloudCoverage {
    size: u32,
    texel_m: f32,
    /// The grid's corner with the least x and z, in world metres.
    corner_x_m: f64,
    corner_z_m: f64,
    /// Per texel, x fastest: the cover `0..=1` and the rain in millimetres an hour.
    texels: Vec<[f32; 2]>,
}

impl CloudCoverage {
    /// Texels a side of a map made from a weather grid.
    pub const SIZE: u32 = 64;
    /// A texel's edge in metres: the map spans 64 km.
    pub const TEXEL_M: f32 = 1_000.0;

    /// One cover and rain everywhere.
    pub fn uniform(cover: f32, rain_mm_per_h: f32) -> Self {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        Self {
            size: 1,
            texel_m: Self::TEXEL_M,
            corner_x_m: 0.0,
            corner_z_m: 0.0,
            texels: vec![[clean(cover).clamp(0.0, 1.0), clean(rain_mm_per_h).max(0.0)]],
        }
    }

    /// The cover and rain of one weather state, everywhere.
    pub fn from_weather(state: &WeatherState) -> Self {
        Self::uniform(state.cloud_cover, state.precip_mm_per_h)
    }

    /// The grid's weather on [`Self::SIZE`]² texels of [`Self::TEXEL_M`] about `centre`,
    /// snapped to whole texels so the map does not crawl as the eye moves.
    pub fn from_grid(grid: &WeatherGrid, centre: WorldPos) -> Self {
        let texel = f64::from(Self::TEXEL_M);
        let (cx, cz) = Self::from_grid_corner(centre);
        let mut texels = Vec::with_capacity((Self::SIZE * Self::SIZE) as usize);
        for z in 0..Self::SIZE {
            for x in 0..Self::SIZE {
                let p = WorldPos(euc_math::DVec3::new(
                    cx + (f64::from(x) + 0.5) * texel,
                    0.0,
                    cz + (f64::from(z) + 0.5) * texel,
                ));
                let w = grid.sample(p);
                texels.push([w.cloud_cover.clamp(0.0, 1.0), w.precip_mm_per_h.max(0.0)]);
            }
        }
        Self {
            size: Self::SIZE,
            texel_m: Self::TEXEL_M,
            corner_x_m: cx,
            corner_z_m: cz,
            texels,
        }
    }

    /// The least corner a map [`Self::from_grid`] makes about `centre` has.
    pub fn from_grid_corner(centre: WorldPos) -> (f64, f64) {
        let texel = f64::from(Self::TEXEL_M);
        let half = f64::from(Self::SIZE) * 0.5;
        let snap = |v: f64| {
            if v.is_finite() {
                ((v / texel).round() - half) * texel
            } else {
                -half * texel
            }
        };
        (snap(centre.0.x), snap(centre.0.z))
    }

    /// A map of `size`² texels of `texel_m` with its least corner at `(x, z)`, from a
    /// function of the texel's centre.
    pub fn from_fn(
        size: u32,
        texel_m: f32,
        corner: (f64, f64),
        mut f: impl FnMut(f64, f64) -> (f32, f32),
    ) -> Self {
        let size = size.max(1);
        let texel_m = if texel_m.is_finite() {
            texel_m.max(1.0)
        } else {
            1_000.0
        };
        let mut texels = Vec::with_capacity((size * size) as usize);
        for z in 0..size {
            for x in 0..size {
                let (c, r) = f(
                    corner.0 + (f64::from(x) + 0.5) * f64::from(texel_m),
                    corner.1 + (f64::from(z) + 0.5) * f64::from(texel_m),
                );
                texels.push([c.clamp(0.0, 1.0), r.max(0.0)]);
            }
        }
        Self {
            size,
            texel_m,
            corner_x_m: corner.0,
            corner_z_m: corner.1,
            texels,
        }
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn texel_m(&self) -> f32 {
        self.texel_m
    }

    /// The least corner, world metres.
    pub fn corner(&self) -> (f64, f64) {
        (self.corner_x_m, self.corner_z_m)
    }

    pub fn texels(&self) -> &[[f32; 2]] {
        &self.texels
    }

    /// The cover and rain at world `(x, z)`, as the shader reads them: bilinear between
    /// texel centres, held at the edge.
    pub fn sample(&self, x_m: f64, z_m: f64) -> (f32, f32) {
        let fx = ((x_m - self.corner_x_m) / f64::from(self.texel_m)) as f32 - 0.5;
        let fz = ((z_m - self.corner_z_m) / f64::from(self.texel_m)) as f32 - 0.5;
        self.sample_texels(fx, fz)
    }

    /// The bilinear read at texel coordinates (centres at whole numbers).
    pub(crate) fn sample_texels(&self, fx: f32, fz: f32) -> (f32, f32) {
        let n = self.size as i32;
        let top = (n - 1) as f32;
        let (fx, fz) = (fx.clamp(0.0, top), fz.clamp(0.0, top));
        let (x0, z0) = (fx.floor(), fz.floor());
        let (tx, tz) = (fx - x0, fz - z0);
        let (x0, z0) = (x0 as i32, z0 as i32);
        let at = |x: i32, z: i32| self.texels[(z.min(n - 1) * n + x.min(n - 1)) as usize];
        let (a, b, c, d) = (
            at(x0, z0),
            at(x0 + 1, z0),
            at(x0, z0 + 1),
            at(x0 + 1, z0 + 1),
        );
        let mix = |i: usize| {
            let top = a[i] + (b[i] - a[i]) * tx;
            let bottom = c[i] + (d[i] - c[i]) * tx;
            top + (bottom - top) * tz
        };
        (mix(0), mix(1))
    }
}

// ---------------------------------------------------------------- noise

/// Texels a side of the shape noise.
pub const SHAPE_NOISE_SIZE: u32 = 128;
/// Texels a side of the detail noise.
pub const DETAIL_NOISE_SIZE: u32 = 32;
/// Texels a side of the coverage noise.
pub const COVER_NOISE_SIZE: u32 = 256;
/// Cloud cells across one period of the coverage noise.
pub const COVER_NOISE_CELLS: u32 = 8;

const SALT_PERLIN: u32 = 0x00c1_0d00;
const SALT_WORLEY: u32 = 0x00c1_0d10;
const SALT_DETAIL: u32 = 0x00c1_0d20;
const SALT_COVER_PERLIN: u32 = 0x00c1_0d30;
const SALT_COVER_WORLEY: u32 = 0x00c1_0d40;

/// The PCG hash (Jarzynski and Olano), as the bake shader has it.
pub(crate) fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

fn hash3(x: u32, y: u32, z: u32, salt: u32) -> u32 {
    pcg(x ^ pcg(y ^ pcg(z ^ pcg(salt))))
}

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / 16_777_216.0
}

fn wrap(i: i32, period: u32) -> u32 {
    i.rem_euclid(period as i32) as u32
}

/// Feature points of a Worley octave or gradient hashes of a Perlin octave, one per lattice
/// cell of a period, read in place of hashing every neighbour of every texel (ENV-21). The
/// values are the hashes' own, so a texel keeps its bits.
struct Lattice {
    salt: u32,
    period: u32,
    /// `unit` of the cell's hash and its next two PCG steps: the feature point in the cell.
    points: Vec<[f32; 3]>,
    /// The cell's hash, low four bits: the Perlin gradient.
    grads: Vec<u8>,
}

impl Lattice {
    fn new(salt: u32, period: u32) -> Self {
        let n = period as usize;
        let mut points = Vec::with_capacity(n * n * n);
        let mut grads = Vec::with_capacity(n * n * n);
        for z in 0..period {
            for y in 0..period {
                for x in 0..period {
                    let h = hash3(x, y, z, salt);
                    let h2 = pcg(h);
                    let h3 = pcg(h2);
                    points.push([unit(h), unit(h2), unit(h3)]);
                    grads.push((h & 15) as u8);
                }
            }
        }
        Self {
            salt,
            period,
            points,
            grads,
        }
    }

    fn index(&self, x: i32, y: i32, z: i32) -> usize {
        let p = self.period;
        ((wrap(z, p) * p + wrap(y, p)) * p + wrap(x, p)) as usize
    }
}

/// Every (salt, period) the clouds' noise reads.
fn lattices() -> &'static [Lattice] {
    static LATTICES: std::sync::OnceLock<Vec<Lattice>> = std::sync::OnceLock::new();
    LATTICES.get_or_init(|| {
        let mut out = Vec::new();
        for p in [4, 8, 16, 32] {
            out.push(Lattice::new(SALT_WORLEY, p));
        }
        for p in [4, 8, 16] {
            out.push(Lattice::new(SALT_PERLIN, p));
        }
        for p in [2, 4, 8] {
            out.push(Lattice::new(SALT_DETAIL, p));
        }
        let c = COVER_NOISE_CELLS;
        for p in [c, c * 2, c * 4] {
            out.push(Lattice::new(SALT_COVER_WORLEY, p));
            out.push(Lattice::new(SALT_COVER_PERLIN, p));
        }
        out
    })
}

fn lattice(salt: u32, period: u32) -> Option<&'static Lattice> {
    lattices()
        .iter()
        .find(|l| l.salt == salt && l.period == period)
}

/// Periodic Worley noise (one minus the distance to the nearest feature point) at `q`, in
/// cells, with `period` cells.
fn worley(q: [f32; 3], period: u32, salt: u32) -> f32 {
    let Some(table) = lattice(salt, period) else {
        return worley_hashed(q, period, salt);
    };
    let c = q.map(f32::floor);
    let f = [q[0] - c[0], q[1] - c[1], q[2] - c[2]];
    let ci = c.map(|v| v as i32);
    let mut best = 9.0f32;
    for oz in -1..=1 {
        for oy in -1..=1 {
            for ox in -1..=1 {
                let p = table.points[table.index(ci[0] + ox, ci[1] + oy, ci[2] + oz)];
                let dx = ox as f32 + p[0] - f[0];
                let dy = oy as f32 + p[1] - f[1];
                let dz = oz as f32 + p[2] - f[2];
                best = best.min(dx * dx + dy * dy + dz * dz);
            }
        }
    }
    1.0 - best.sqrt().clamp(0.0, 1.0)
}

/// [`worley`] by hashing every neighbour, as the bake shader does: the definition the lattice
/// tables hold.
fn worley_hashed(q: [f32; 3], period: u32, salt: u32) -> f32 {
    let c = q.map(f32::floor);
    let f = [q[0] - c[0], q[1] - c[1], q[2] - c[2]];
    let ci = c.map(|v| v as i32);
    let mut best = 9.0f32;
    for oz in -1..=1 {
        for oy in -1..=1 {
            for ox in -1..=1 {
                let h = hash3(
                    wrap(ci[0] + ox, period),
                    wrap(ci[1] + oy, period),
                    wrap(ci[2] + oz, period),
                    salt,
                );
                let h2 = pcg(h);
                let h3 = pcg(h2);
                let dx = ox as f32 + unit(h) - f[0];
                let dy = oy as f32 + unit(h2) - f[1];
                let dz = oz as f32 + unit(h3) - f[2];
                best = best.min(dx * dx + dy * dy + dz * dz);
            }
        }
    }
    1.0 - best.sqrt().clamp(0.0, 1.0)
}

fn grad(h: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = h & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Periodic Perlin gradient noise at `q`, in cells, with `period` cells; about `-1..1`.
fn perlin(q: [f32; 3], period: u32, salt: u32) -> f32 {
    let Some(table) = lattice(salt, period) else {
        return perlin_hashed(q, period, salt);
    };
    let c = q.map(f32::floor);
    let f = [q[0] - c[0], q[1] - c[1], q[2] - c[2]];
    let ci = c.map(|v| v as i32);
    let g = |ox: i32, oy: i32, oz: i32| {
        let h = u32::from(table.grads[table.index(ci[0] + ox, ci[1] + oy, ci[2] + oz)]);
        grad(h, f[0] - ox as f32, f[1] - oy as f32, f[2] - oz as f32)
    };
    perlin_blend(f, g)
}

/// [`perlin`] by hashing every corner, as the bake shader does.
fn perlin_hashed(q: [f32; 3], period: u32, salt: u32) -> f32 {
    let c = q.map(f32::floor);
    let f = [q[0] - c[0], q[1] - c[1], q[2] - c[2]];
    let ci = c.map(|v| v as i32);
    let g = |ox: i32, oy: i32, oz: i32| {
        let h = hash3(
            wrap(ci[0] + ox, period),
            wrap(ci[1] + oy, period),
            wrap(ci[2] + oz, period),
            salt,
        );
        grad(h, f[0] - ox as f32, f[1] - oy as f32, f[2] - oz as f32)
    };
    perlin_blend(f, g)
}

/// The corners' gradients blended by the fade of `f`, the position in the cell.
fn perlin_blend(f: [f32; 3], g: impl Fn(i32, i32, i32) -> f32) -> f32 {
    let (u, v, w) = (fade(f[0]), fade(f[1]), fade(f[2]));
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(g(0, 0, 0), g(1, 0, 0), u);
    let x10 = lerp(g(0, 1, 0), g(1, 1, 0), u);
    let x01 = lerp(g(0, 0, 1), g(1, 0, 1), u);
    let x11 = lerp(g(0, 1, 1), g(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w)
}

fn scaled(u: [f32; 3], freq: u32) -> [f32; 3] {
    u.map(|v| v * freq as f32)
}

/// Three octaves of Perlin from `freq` cells a period, mapped to `0..1`.
fn perlin_fbm(u: [f32; 3], freq: u32, salt: u32) -> f32 {
    let p = perlin(scaled(u, freq), freq, salt)
        + 0.5 * perlin(scaled(u, freq * 2), freq * 2, salt)
        + 0.25 * perlin(scaled(u, freq * 4), freq * 4, salt);
    (p / 1.75 + 0.5).clamp(0.0, 1.0)
}

fn remap(v: f32, lo: f32, hi: f32) -> f32 {
    ((v - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0)
}

/// One shape-noise texel before it is stored: the Perlin-Worley mix (r) and a Worley fbm an
/// octave up (g). `u` is in periods, `0..1`.
pub fn shape_noise(u: [f32; 3]) -> [f32; 2] {
    let w4 = worley(scaled(u, 4), 4, SALT_WORLEY);
    let w8 = worley(scaled(u, 8), 8, SALT_WORLEY);
    let w16 = worley(scaled(u, 16), 16, SALT_WORLEY);
    let w32 = worley(scaled(u, 32), 32, SALT_WORLEY);
    let low = w4 * 0.625 + w8 * 0.25 + w16 * 0.125;
    let high = w8 * 0.625 + w16 * 0.25 + w32 * 0.125;
    let p = perlin_fbm(u, 4, SALT_PERLIN);
    [remap(p, low - 1.0, 1.0), high]
}

/// One detail-noise texel before it is stored: a Worley fbm.
pub fn detail_noise(u: [f32; 3]) -> f32 {
    worley(scaled(u, 2), 2, SALT_DETAIL) * 0.625
        + worley(scaled(u, 4), 4, SALT_DETAIL) * 0.25
        + worley(scaled(u, 8), 8, SALT_DETAIL) * 0.125
}

/// The coverage noise before it is equalised: Perlin-Worley in the plane `z = 0`.
fn cover_noise_raw(u: [f32; 2]) -> f32 {
    let q = [u[0], u[1], 0.0];
    let c = COVER_NOISE_CELLS;
    let w = worley(scaled(q, c), c, SALT_COVER_WORLEY) * 0.625
        + worley(scaled(q, c * 2), c * 2, SALT_COVER_WORLEY) * 0.25
        + worley(scaled(q, c * 4), c * 4, SALT_COVER_WORLEY) * 0.125;
    let p = perlin_fbm(q, c, SALT_COVER_PERLIN);
    remap(p, w - 1.0, 1.0)
}

/// Each coverage noise texel's rank among all of them (ties by index), row-major, x fastest.
pub(crate) fn cover_ranks() -> Vec<u16> {
    let n = COVER_NOISE_SIZE;
    let raw: Vec<f32> = (0..n * n)
        .map(|i| {
            let (x, z) = (i % n, i / n);
            cover_noise_raw([(x as f32 + 0.5) / n as f32, (z as f32 + 0.5) / n as f32])
        })
        .collect();
    let mut order: Vec<u32> = (0..n * n).collect();
    order.sort_by(|a, b| raw[*a as usize].total_cmp(&raw[*b as usize]).then(a.cmp(b)));
    let mut out = vec![0u16; (n * n) as usize];
    for (rank, i) in order.iter().enumerate() {
        out[*i as usize] = rank as u16;
    }
    out
}

/// The coverage noise, equalised: each texel holds its rank among all of them, `(rank + ½) / n`,
/// so its values are uniform on `0..1` and the share of texels over `1 − c` is `c`. Row-major,
/// x fastest.
pub fn cover_noise() -> Vec<f32> {
    const _: () = assert!(COVER_NOISE_SIZE * COVER_NOISE_SIZE == 65_536);
    cover_ranks()
        .into_iter()
        .map(crate::noise_set::cover_value)
        .collect()
}

/// What an 8-bit unorm texel stores for `v`.
pub(crate) fn unorm8(v: f32) -> f32 {
    (v.clamp(0.0, 1.0) * 255.0).round() / 255.0
}

/// The fixed jitter of the view march at a low-resolution texel: interleaved gradient noise,
/// the same in every frame so the image does not shimmer without a temporal pass.
pub fn cloud_jitter(x: u32, y: u32) -> f32 {
    let v = 0.067_110_56 * x as f32 + 0.005_837_15 * y as f32;
    let v = 52.982_918 * (v - v.floor());
    v - v.floor()
}

// ---------------------------------------------------------------- temporal (ENV-16)

/// Texels a side of the block in which the temporal march updates one texel a frame: a 4 × 4
/// block, so 1/16 of the cloud image is marched each frame and the rest is reprojected.
pub const CLOUD_UPDATE_BLOCK: u32 = 4;
/// Frames before every texel of a block has been marched once.
pub const CLOUD_UPDATE_FRAMES: u64 = (CLOUD_UPDATE_BLOCK * CLOUD_UPDATE_BLOCK) as u64;
/// A texel keeps its history only where last frame's march reached within this factor of
/// this frame's (the farthest surface under it moved less than 2%).
pub const CLOUD_REACH_RATIO: f32 = 1.02;
/// A reprojected point within this many texels of a texel's centre (each axis) reads that
/// texel alone, so a still camera keeps its history exactly.
pub const CLOUD_SNAP_TEXELS: f32 = 0.01;

/// The texel of each [`CLOUD_UPDATE_BLOCK`] block that frame `frame` marches: a 4 × 4 Bayer
/// order, so consecutive frames fall far apart and every texel comes round once in
/// [`CLOUD_UPDATE_FRAMES`] frames.
pub fn cloud_update_texel(frame: u64) -> [u32; 2] {
    const ORDER: [[u32; 2]; 16] = [
        [0, 0],
        [2, 2],
        [2, 0],
        [0, 2],
        [1, 1],
        [3, 3],
        [3, 1],
        [1, 3],
        [1, 0],
        [3, 2],
        [3, 0],
        [1, 2],
        [0, 1],
        [2, 3],
        [2, 1],
        [0, 3],
    ];
    ORDER[(frame % CLOUD_UPDATE_FRAMES) as usize]
}

/// Texels a side of the block of which the flat mode refreshes one texel a frame (ENV-23): the
/// cached cloud layer and the held shadow map are marched a sixty-fourth a frame.
pub const CLOUD_FLAT_BLOCK: u32 = 8;

/// The texel of each `block` × `block` block that frame `frame` updates: a Bayer order over
/// `block²` frames, `block` a power of two from 1 to 8. Block 4 is [`cloud_update_texel`];
/// block 8 visits the four 4 × 4 orders in turn, each a texel of every 2 × 2 cell.
pub fn cloud_update_texel_in(frame: u64, block: u32) -> [u32; 2] {
    match block {
        0 | 1 => [0, 0],
        2 => {
            const ORDER: [[u32; 2]; 4] = [[0, 0], [1, 1], [1, 0], [0, 1]];
            ORDER[(frame % 4) as usize]
        }
        4 => cloud_update_texel(frame),
        _ => {
            let coarse = cloud_update_texel(frame);
            let fine = cloud_update_texel_in((frame / 16) % 4, 2);
            [coarse[0] * 2 + fine[0], coarse[1] * 2 + fine[1]]
        }
    }
}

/// Where `p` (relative to the eye of `view`) lies in `view`'s cloud image, marched at
/// `1 / div` of the view and `size` texels: continuous texel coordinates with centres at whole
/// numbers. None behind the eye or outside the image (more than half a texel past an edge).
/// The march's twin of `cs_clouds`'s reprojection through last frame's camera.
pub fn cloud_texel_coord(view: &View, p: Vec3, div: u32, size: [u32; 2]) -> Option<[f32; 2]> {
    let clip = view.view_proj(view.position).clip_point(p);
    let w = clip[3];
    if w <= 0.0 || !w.is_finite() {
        return None;
    }
    let div = div.max(1) as f32;
    let px = (clip[0] / w * 0.5 + 0.5) * view.width as f32;
    let py = (0.5 - clip[1] / w * 0.5) * view.height as f32;
    let g = [px / div - 0.5, py / div - 0.5];
    let inside = (0..2).all(|a| g[a] >= -0.5 && g[a] <= size[a] as f32 - 0.5);
    inside.then_some(g)
}

/// `g` moved to the texel centre it is within [`CLOUD_SNAP_TEXELS`] of, each axis.
pub fn cloud_snap(g: [f32; 2]) -> [f32; 2] {
    let near = g.map(|v| (v + 0.5).floor());
    if (0..2).all(|a| (g[a] - near[a]).abs() < CLOUD_SNAP_TEXELS) {
        near
    } else {
        g
    }
}

/// The nearest texel of a `size` image to `g`, held at the edge.
pub fn cloud_nearest(g: [f32; 2], size: [u32; 2]) -> [u32; 2] {
    let n = |v: f32, s: u32| ((v + 0.5).floor().max(0.0) as u32).min(s.max(1) - 1);
    [n(g[0], size[0]), n(g[1], size[1])]
}

/// Last frame's cloud image (`history`, row-major, `size` texels) at `g`, bilinear between
/// texel centres and held at the edge, after [`cloud_snap`]: what `cs_clouds` keeps for a
/// texel it does not march.
pub fn cloud_history_at(history: &[[f32; 4]], size: [u32; 2], g: [f32; 2]) -> [f32; 4] {
    let g = cloud_snap(g);
    let (w, h) = (size[0].max(1) as i32, size[1].max(1) as i32);
    let g0 = [g[0].floor(), g[1].floor()];
    let t = [g[0] - g0[0], g[1] - g0[1]];
    let at = |x: i32, y: i32| history[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize];
    let (x0, y0) = (g0[0] as i32, g0[1] as i32);
    let (a, b, c, d) = (
        at(x0, y0),
        at(x0 + 1, y0),
        at(x0, y0 + 1),
        at(x0 + 1, y0 + 1),
    );
    std::array::from_fn(|k| {
        let upper = a[k] + (b[k] - a[k]) * t[0];
        let lower = c[k] + (d[k] - c[k]) * t[0];
        upper + (lower - upper) * t[1]
    })
}

/// Whether a texel's history, marched to `then_m`, still holds for a march to `now_m`: the
/// two reaches within [`CLOUD_REACH_RATIO`] of each other.
pub fn cloud_reach_matches(now_m: f32, then_m: f32) -> bool {
    now_m.max(then_m) <= CLOUD_REACH_RATIO * now_m.min(then_m)
}

// ---------------------------------------------------------------- lighting

/// The single-scattering albedo of cloud droplets.
pub const CLOUD_ALBEDO: f32 = 0.99;
/// The light march toward the light reaches at most this far, in metres.
pub const CLOUD_LIGHT_MARCH_M: f32 = 3_000.0;
/// Shadow-map march steps through a volumetric layer (a cirrus layer takes a quarter).
pub const CLOUD_SHADOW_STEPS: u32 = 16;
/// The view march stops this far from the eye, in metres.
pub const CLOUD_MAX_DISTANCE_M: f32 = 250_000.0;
/// The shadow map spans this many metres a side.
pub const CLOUD_SHADOW_EXTENT_M: f32 = 32_000.0;
/// The light is held at least this high (its direction's y) for the shadow map, about 3°.
pub const CLOUD_MIN_LIGHT_Y: f32 = 0.05;
/// Forward and back lobes of the phase function and the back lobe's weight.
const PHASE_FORWARD: f32 = 0.8;
const PHASE_BACK: f32 = -0.3;
const PHASE_BACK_WEIGHT: f32 = 0.3;
/// The density's share left where the shape noise is lowest.
const SHAPE_FLOOR: f32 = 0.4;
/// How much the detail noise thins the clouds where they are thin.
const DETAIL_EROSION: f32 = 0.35;
/// The coverage noise's band, above `1 − cover`, over which a column rises to full strength.
const COVER_EDGE: f32 = 0.25;
/// The span of the combined shape noise (about its 3rd and 97th percentiles) and of the
/// detail noise that is stretched to `0..1`.
const BASE_RANGE: (f32, f32) = (0.6, 0.95);
const DETAIL_RANGE: (f32, f32) = (0.25, 0.75);
/// Rain thickens the clouds up to this many times.
const RAIN_THICKENS: f32 = 2.0;
/// Rain at which the thickening is full, in millimetres an hour.
const RAIN_FULL_MM_H: f32 = 5.0;

/// The light the clouds take: the atmosphere's brighter body as it arrives at the top of the
/// atmosphere (the march dims it by the air at each sample), and the sky's light from above
/// and below as two radiances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudLighting {
    pub to_light: Vec3,
    /// Illuminance outside the atmosphere, in lux (rgb).
    pub illuminance: [f32; 3],
    /// Mean radiance of the sky above and of the ground below, in nits.
    pub ambient_up: [f32; 3],
    pub ambient_down: [f32; 3],
}

impl CloudLighting {
    /// The sun, or the moon when more of its light reaches the clouds at 2 km, and the sky
    /// light `sky_light` (the sky capture's hemispheres, or lighting's sky). Without one, the
    /// sky is the analytic sky's rule: [`DEFAULT_NITS_PER_LUX`] of the ground light, a quarter
    /// of that from below.
    pub fn new(
        sky: &AtmosphereSky,
        inputs: &SkyInputs,
        sky_light: Option<([f32; 3], [f32; 3])>,
    ) -> Self {
        let params = sky.params_for(inputs);
        let lights = sky.lights(inputs);
        let r = params.bottom_km() + 2.0;
        let at = |i: usize| {
            let t = transmittance_to_top(&params, r, lights[i].to_light.y);
            luma([0, 1, 2].map(|c| lights[i].illuminance[c] * t[c]))
        };
        let pick = if at(1) > at(0) { 1 } else { 0 };
        let (up, down) = sky_light.unwrap_or_else(|| {
            let lux = ground_light(sky, inputs, 0.0).illuminance_lux * DEFAULT_NITS_PER_LUX;
            ([lux; 3], [lux * 0.25; 3])
        });
        let clean = |c: [f32; 3]| c.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
        Self {
            to_light: lights[pick].to_light,
            illuminance: clean(lights[pick].illuminance),
            ambient_up: clean(up),
            ambient_down: clean(down),
        }
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Henyey-Greenstein's phase function.
fn hg(cos_theta: f32, g: f32) -> f32 {
    let d = (1.0 + g * g - 2.0 * g * cos_theta).max(1e-6);
    (1.0 - g * g) / (4.0 * std::f32::consts::PI * d * d.sqrt())
}

/// The light a sample passes on toward the eye per lux, through optical depth `od` toward the
/// light, at cosine `cos_theta` between the view ray and the light: three octaves of the
/// two-lobe phase, each with half the last's extinction, weight and anisotropy.
pub fn cloud_light_energy(od: f32, cos_theta: f32) -> f32 {
    let mut e = 0.0;
    let mut k = 1.0;
    for _ in 0..3 {
        let phase = (1.0 - PHASE_BACK_WEIGHT) * hg(cos_theta, PHASE_FORWARD * k)
            + PHASE_BACK_WEIGHT * hg(cos_theta, PHASE_BACK * k);
        e += k * (-od * k).exp() * phase;
        k *= 0.5;
    }
    e
}

/// The span `(t0, t1)` of the first stretch of a ray inside altitudes `base..top`, `t ≥ 0`,
/// where the altitude along the ray is `h0 + t·mu + t²·k` (`k = (1 − mu²) / 2R`). Empty
/// (`t1 ≤ t0`) when the ray misses.
pub fn layer_span(h0: f32, mu: f32, k: f32, base: f32, top: f32) -> (f32, f32) {
    // Where the altitude is at most `h`: an interval of t (k > 0), or a half line for a
    // straight ray. `None` when it is nowhere.
    let under = |h: f32| -> Option<(f32, f32)> {
        let c = h0 - h;
        if k <= 1e-12 {
            if mu.abs() < 1e-9 {
                return (c <= 0.0).then_some((f32::NEG_INFINITY, f32::INFINITY));
            }
            let t = -c / mu;
            return Some(if mu > 0.0 {
                (f32::NEG_INFINITY, t)
            } else {
                (t, f32::INFINITY)
            });
        }
        let disc = mu * mu - 4.0 * k * c;
        if disc < 0.0 {
            return None;
        }
        // The stable pair of roots of k t² + mu t + c = 0.
        let sign = if mu >= 0.0 { 1.0 } else { -1.0 };
        let q = -0.5 * (mu + sign * disc.sqrt());
        let (a, b) = if q.abs() < 1e-30 {
            (-mu / (2.0 * k), -mu / (2.0 * k))
        } else {
            (q / k, c / q)
        };
        Some((a.min(b), a.max(b)))
    };
    let Some((a0, mut a1)) = under(top) else {
        return (0.0, 0.0);
    };
    // A ray stops where it reaches the ground (sea level) from above.
    if h0 >= 0.0
        && mu < 0.0
        && let Some((g0, _)) = under(0.0)
        && g0 >= 0.0
    {
        a1 = a1.min(g0);
    }
    let start = a0.max(0.0);
    if a1 <= start {
        return (0.0, 0.0);
    }
    // Inside is "under the top" less "under the base": the first stretch from `start`.
    let Some((b0, b1)) = under(base) else {
        return (start, a1);
    };
    if b1 <= start || b0 >= a1 {
        return (start, a1);
    }
    if b0 > start {
        // In the layer first, then under the base.
        return (start, b0);
    }
    // Under the base first, then into the layer.
    (b1.max(start), a1)
}

/// One view march's result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudSample {
    /// Light scattered toward the eye by the clouds, before the air in front of them, in nits.
    pub scattered: [f32; 3],
    pub transmittance: f32,
    /// Mean distance of the light scattered, weighted by what reaches the eye; the march's
    /// end when nothing was hit.
    pub distance_m: f32,
}

/// The CPU twin of the cloud passes: a layer set, the cover about the eye and the drift, with
/// the noise read as the GPU stores it (8-bit texels, trilinear, repeating; the coverage noise
/// and the cover map bilinear in `f32`).
pub struct CloudTwin {
    layers: Vec<CloudLayer>,
    coverage: CloudCoverage,
    drift: [f64; 2],
    planet_radius_m: f32,
    cover_noise: Vec<f32>,
    shape: HashMap<u32, [f32; 2]>,
    detail: HashMap<u32, f32>,
    /// A cooked set to read in place of the procedural noise (ENV-21).
    noise: Option<Arc<CloudNoiseSet>>,
}

impl CloudTwin {
    pub fn new(
        clouds: &Clouds,
        coverage: CloudCoverage,
        drift_m: [f64; 2],
        planet_radius_m: f32,
    ) -> Self {
        Self {
            layers: clouds.used(),
            coverage,
            drift: drift_m,
            planet_radius_m: planet_radius_m.max(1.0),
            cover_noise: cover_noise(),
            shape: HashMap::new(),
            detail: HashMap::new(),
            noise: None,
        }
    }

    /// The twin reading `set`'s texels, as the GPU does once the set is given to the feature
    /// ([`crate::EnvironmentHandle::set_cloud_noise`]). The procedural set reads the same values
    /// the twin makes without one.
    pub fn with_noise(mut self, set: Arc<CloudNoiseSet>) -> Self {
        self.cover_noise = set.cover_values();
        self.shape.clear();
        self.detail.clear();
        self.noise = Some(set);
        self
    }

    pub fn layers(&self) -> &[CloudLayer] {
        &self.layers
    }

    fn shape_texel(&mut self, x: u32, y: u32, z: u32) -> [f32; 2] {
        let n = SHAPE_NOISE_SIZE;
        let key = (z * n + y) * n + x;
        if let Some(set) = &self.noise {
            return set.shape_texel(x, y, z);
        }
        *self.shape.entry(key).or_insert_with(|| {
            let u = [x, y, z].map(|i| (i as f32 + 0.5) / n as f32);
            shape_noise(u).map(unorm8)
        })
    }

    fn detail_texel(&mut self, x: u32, y: u32, z: u32) -> f32 {
        let n = DETAIL_NOISE_SIZE;
        let key = (z * n + y) * n + x;
        if let Some(set) = &self.noise {
            return set.detail_texel(x, y, z);
        }
        *self.detail.entry(key).or_insert_with(|| {
            let u = [x, y, z].map(|i| (i as f32 + 0.5) / n as f32);
            unorm8(detail_noise(u))
        })
    }

    /// Trilinear, repeating, at `u` in periods, as a sampler reads a texture.
    fn trilinear<const C: usize>(
        &mut self,
        u: [f32; 3],
        n: u32,
        mut texel: impl FnMut(&mut Self, u32, u32, u32) -> [f32; C],
    ) -> [f32; C] {
        let f = u.map(|v| v * n as f32 - 0.5);
        let i = f.map(f32::floor);
        let t = [f[0] - i[0], f[1] - i[1], f[2] - i[2]];
        let i = i.map(|v| v as i32);
        let mut out = [0.0; C];
        for corner in 0..8 {
            let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let w = (0..3)
                .map(|a| if o[a] == 1 { t[a] } else { 1.0 - t[a] })
                .product::<f32>();
            let v = texel(
                self,
                wrap(i[0] + o[0], n),
                wrap(i[1] + o[1], n),
                wrap(i[2] + o[2], n),
            );
            for c in 0..C {
                out[c] += w * v[c];
            }
        }
        out
    }

    /// The coverage noise at `(u, v)` in periods: bilinear between texel centres, repeating.
    fn cover_noise_at(&self, u: f32, v: f32) -> f32 {
        let n = COVER_NOISE_SIZE;
        let fx = u * n as f32 - 0.5;
        let fz = v * n as f32 - 0.5;
        let (x0, z0) = (fx.floor(), fz.floor());
        let (tx, tz) = (fx - x0, fz - z0);
        let (x0, z0) = (x0 as i32, z0 as i32);
        let at = |x: i32, z: i32| self.cover_noise[(wrap(z, n) * n + wrap(x, n)) as usize];
        let top = at(x0, z0) + (at(x0 + 1, z0) - at(x0, z0)) * tx;
        let bottom = at(x0, z0 + 1) + (at(x0 + 1, z0 + 1) - at(x0, z0 + 1)) * tx;
        top + (bottom - top) * tz
    }

    /// The world position `(x, z)` and the drift in periods of `period_m`, reduced to one
    /// period in `f64` as the shaders receive it.
    fn periods(&self, x_m: f64, z_m: f64, period_m: f32) -> (f32, f32) {
        let p = f64::from(period_m);
        (
            ((x_m - self.drift[0]) / p).rem_euclid(1.0) as f32,
            ((z_m - self.drift[1]) / p).rem_euclid(1.0) as f32,
        )
    }

    /// A column's strength in layer `layer` at world `(x, z)`: 0 where it is clear, rising to
    /// 1 over the coverage noise's edge band. Cloudy (above 0) on the layer's cover share of
    /// the ground.
    pub fn column_cover(&self, layer: usize, x_m: f64, z_m: f64) -> f32 {
        let Some(l) = self.layers.get(layer) else {
            return 0.0;
        };
        let (weather, _) = self.coverage.sample(x_m, z_m);
        let cover = l.cover_at(weather);
        let (u, v) = self.periods(x_m, z_m, l.cover_period_m());
        column_strength(self.cover_noise_at(u, v), cover)
    }

    /// The density, `0..` (times the rain's thickening), of layer `layer` at world `(x, z)`
    /// and `altitude_m` above sea level.
    pub fn density(&mut self, layer: usize, x_m: f64, z_m: f64, altitude_m: f32) -> f32 {
        let Some(l) = self.layers.get(layer).copied() else {
            return 0.0;
        };
        let hf = (altitude_m - l.base_m) / l.thickness_m;
        if !(0.0..=1.0).contains(&hf) {
            return 0.0;
        }
        let (weather, rain) = self.coverage.sample(x_m, z_m);
        let cover = l.cover_at(weather);
        let (u, v) = self.periods(x_m, z_m, l.cover_period_m());
        let s = column_strength(self.cover_noise_at(u, v), cover);
        if s <= 0.0 {
            return 0.0;
        }
        let (sx, sz) = self.periods(x_m, z_m, l.shape_period_m());
        let sy = (altitude_m / l.shape_period_m()).rem_euclid(1.0);
        let shape = self.trilinear([sx, sy, sz], SHAPE_NOISE_SIZE, |t, x, y, z| {
            t.shape_texel(x, y, z)
        });
        let d0 = s * height_profile(l.kind, hf, s, shape_base(shape));
        if d0 <= 0.0 {
            return 0.0;
        }
        let (dx, dz) = self.periods(x_m, z_m, l.detail_period_m());
        let dy = (altitude_m / l.detail_period_m()).rem_euclid(1.0);
        let detail = self.trilinear([dx, dy, dz], DETAIL_NOISE_SIZE, |t, x, y, z| {
            [t.detail_texel(x, y, z)]
        })[0];
        density_from(d0, shape, detail, rain)
    }

    /// The view march from `eye` (world, with its altitude above sea level) along unit `dir`,
    /// out to `max_m`: `steps` samples through each volumetric layer (a cirrus layer takes an
    /// eighth, at least four), each lit by `light_steps` toward the light, placed at `jitter`
    /// within its step.
    #[allow(clippy::too_many_arguments)]
    pub fn march(
        &mut self,
        luts: &AtmosphereLuts,
        light: &CloudLighting,
        eye: WorldPos,
        eye_altitude_m: f32,
        dir: Vec3,
        max_m: f32,
        steps: u32,
        light_steps: u32,
        jitter: f32,
    ) -> CloudSample {
        let mu = dir.y;
        let k = (1.0 - mu * mu).max(0.0) / (2.0 * self.planet_radius_m);
        let max_m = max_m.min(CLOUD_MAX_DISTANCE_M);
        let mut spans: Vec<(f32, f32, usize)> = self
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let (t0, t1) = layer_span(eye_altitude_m, mu, k, l.base_m, l.top_m());
                (t0, t1.min(max_m), i)
            })
            .filter(|(t0, t1, _)| t1 > t0)
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let cos_theta = dir.dot(light.to_light);
        let r_bottom_km = self.planet_radius_m * 0.001;
        let mut scattered = [0.0f32; 3];
        let mut transmittance = 1.0f32;
        let (mut dist_sum, mut dist_weight) = (0.0f32, 0.0f32);
        'layers: for (t0, t1, layer) in spans {
            let l = self.layers[layer];
            let n = layer_steps(l.kind, steps);
            let ds = (t1 - t0) / n as f32;
            for i in 0..n {
                let t = t0 + (i as f32 + jitter) * ds;
                let alt = eye_altitude_m + t * mu + t * t * k;
                let x = eye.0.x + f64::from(dir.x * t);
                let z = eye.0.z + f64::from(dir.z * t);
                let d = self.density(layer, x, z, alt);
                if d <= 0.0 {
                    continue;
                }
                let sigma = l.extinction_per_m * d;
                let od = self.light_depth(layer, x, z, alt, light.to_light, light_steps);
                let air = luts.transmittance(r_bottom_km + alt * 0.001, light.to_light.y);
                let e = cloud_light_energy(od, cos_theta);
                let hf = ((alt - l.base_m) / l.thickness_m).clamp(0.0, 1.0);
                let step_t = (-sigma * ds).exp();
                let share = transmittance * CLOUD_ALBEDO * (1.0 - step_t);
                for c in 0..3 {
                    let ambient =
                        light.ambient_down[c] + (light.ambient_up[c] - light.ambient_down[c]) * hf;
                    scattered[c] += share * (light.illuminance[c] * air[c] * e + ambient);
                }
                let w = transmittance * (1.0 - step_t);
                dist_sum += w * t;
                dist_weight += w;
                transmittance *= step_t;
                if transmittance < CLOUD_MIN_TRANSMITTANCE {
                    break 'layers;
                }
            }
        }
        // Held under the half-float limit with its hue, as the shader writes it.
        let top = scattered[0].max(scattered[1]).max(scattered[2]);
        if top > SUN_DISC_MAX_NITS {
            scattered = scattered.map(|c| c * (SUN_DISC_MAX_NITS / top));
        }
        CloudSample {
            scattered,
            transmittance,
            distance_m: if dist_weight > 0.0 {
                dist_sum / dist_weight
            } else {
                max_m
            },
        }
    }

    /// Optical depth toward the light from a sample in `layer`, over [`CLOUD_LIGHT_MARCH_M`]
    /// in `steps` steps that lengthen with the square of their index.
    fn light_depth(
        &mut self,
        layer: usize,
        x: f64,
        z: f64,
        alt: f32,
        to_light: Vec3,
        steps: u32,
    ) -> f32 {
        let l = self.layers[layer];
        let n = steps.max(1);
        let reach = CLOUD_LIGHT_MARCH_M;
        let mut od = 0.0;
        for i in 0..n {
            let (a, b) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            let (e0, e1) = (reach * a * a, reach * b * b);
            let mid = 0.5 * (e0 + e1);
            let d = self.density(
                layer,
                x + f64::from(to_light.x * mid),
                z + f64::from(to_light.z * mid),
                alt + to_light.y * mid,
            );
            od += l.extinction_per_m * d * (e1 - e0);
        }
        od
    }

    /// The share of the light that gets through every layer along `to_light` from world
    /// `(x, z)` on the plane at `plane_m` above sea level: the shadow map's texel there.
    pub fn shadow(&mut self, x_m: f64, z_m: f64, plane_m: f32, to_light: Vec3) -> f32 {
        let l_y = to_light.y.max(CLOUD_MIN_LIGHT_Y);
        let mut od = 0.0;
        for layer in 0..self.layers.len() {
            let l = self.layers[layer];
            let t0 = ((l.base_m - plane_m) / l_y).max(0.0);
            let t1 = ((l.top_m() - plane_m) / l_y).max(0.0);
            if t1 <= t0 {
                continue;
            }
            let n = shadow_steps(l.kind);
            let ds = (t1 - t0) / n as f32;
            for i in 0..n {
                let t = t0 + (i as f32 + 0.5) * ds;
                let d = self.density(
                    layer,
                    x_m + f64::from(to_light.x * t),
                    z_m + f64::from(to_light.z * t),
                    plane_m + l_y * t,
                );
                od += l.extinction_per_m * d * ds;
            }
        }
        (-od).exp()
    }
}

/// The model's constants as WGSL, so the shaders cannot drift from the twin.
pub(crate) fn wgsl_constants() -> String {
    format!(
        "const SALT_PERLIN: u32 = {SALT_PERLIN}u;\nconst SALT_WORLEY: u32 = {SALT_WORLEY}u;\n\
         const SALT_DETAIL: u32 = {SALT_DETAIL}u;\nconst COVER_EDGE: f32 = {COVER_EDGE:?};\n\
         const BASE_LO: f32 = {:?};\nconst BASE_HI: f32 = {:?};\nconst DETAIL_LO: f32 = {:?};\n\
         const DETAIL_HI: f32 = {:?};\nconst SHAPE_FLOOR: f32 = {SHAPE_FLOOR:?};\n\
         const DETAIL_EROSION: f32 = {DETAIL_EROSION:?};\nconst RAIN_THICKENS: f32 = {RAIN_THICKENS:?};\n\
         const RAIN_FULL_MM_H: f32 = {RAIN_FULL_MM_H:?};\nconst PHASE_FORWARD: f32 = {PHASE_FORWARD:?};\n\
         const PHASE_BACK: f32 = {PHASE_BACK:?};\nconst PHASE_BACK_WEIGHT: f32 = {PHASE_BACK_WEIGHT:?};\n",
        BASE_RANGE.0, BASE_RANGE.1, DETAIL_RANGE.0, DETAIL_RANGE.1,
    )
}

/// The march stops once this little of the light behind gets through.
pub const CLOUD_MIN_TRANSMITTANCE: f32 = 0.005;

pub(crate) fn layer_steps(kind: CloudKind, steps: u32) -> u32 {
    match kind {
        CloudKind::Cirrus => (steps / 8).max(4),
        _ => steps.max(1),
    }
}

pub(crate) fn shadow_steps(kind: CloudKind) -> u32 {
    match kind {
        CloudKind::Cirrus => CLOUD_SHADOW_STEPS / 4,
        _ => CLOUD_SHADOW_STEPS,
    }
}

/// A column's strength from the coverage noise `m` and the cover: 0 below `1 − cover`, 1 at
/// the band's top; a full cover (from 0.95) fills every column.
pub fn column_strength(m: f32, cover: f32) -> f32 {
    if cover <= 0.0 {
        return 0.0;
    }
    let s = ((m - (1.0 - cover)) / COVER_EDGE).clamp(0.0, 1.0);
    s.max(((cover - 0.95) / 0.05).clamp(0.0, 1.0))
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The height profile of a kind at height fraction `hf` in a column of strength `s`, where
/// the combined shape noise is `base`: a cumulus's top rises with its column's strength and
/// heaps with the noise.
pub fn height_profile(kind: CloudKind, hf: f32, s: f32, base: f32) -> f32 {
    match kind {
        CloudKind::Cumulus => {
            let top = (0.25 + 0.75 * s) * (0.6 + 0.4 * base);
            smoothstep(0.0, 0.1, hf) * (1.0 - smoothstep(top * 0.7, top, hf))
        }
        CloudKind::Stratus => smoothstep(0.0, 0.15, hf) * (1.0 - smoothstep(0.5, 0.9, hf)),
        CloudKind::Cirrus => 1.0 - (2.0 * hf - 1.0).abs(),
    }
}

/// The shape noise's two channels as one value: Schneider's Perlin-Worley eroded by the
/// Worley octave above it, stretched over the values it mostly takes so it spans `0..1`.
pub fn shape_base(shape: [f32; 2]) -> f32 {
    remap(
        remap(shape[0], shape[1] - 1.0, 1.0),
        BASE_RANGE.0,
        BASE_RANGE.1,
    )
}

/// The density from the column's profiled strength `d0`, the shape noise's two channels, the
/// detail noise and the rain.
pub fn density_from(d0: f32, shape: [f32; 2], detail: f32, rain_mm_per_h: f32) -> f32 {
    let base = shape_base(shape);
    let d = d0 * (SHAPE_FLOOR + (1.0 - SHAPE_FLOOR) * base);
    let detail = remap(detail, DETAIL_RANGE.0, DETAIL_RANGE.1);
    let d = d * (1.0 - DETAIL_EROSION * detail * (1.0 - d).max(0.0));
    let rain = (rain_mm_per_h / RAIN_FULL_MM_H).clamp(0.0, 1.0);
    d * (1.0 + RAIN_THICKENS * rain)
}

/// The square the `cloud_density` view's horizontal slices cover about the eye, and the
/// length of its vertical slices (ENV-25).
pub const CLOUD_DENSITY_SPAN_M: f32 = 32_000.0;

/// Where render pixel `(px, py)` (continuous: centres at halves) of a `size` view lands in the
/// `cloud_density` debug view (ENV-25): the frame is split into a column a layer; in each, the
/// top two thirds are a horizontal slice at the layer's middle over [`CLOUD_DENSITY_SPAN_M`]
/// about the eye (x across, z down the frame), the bottom third a vertical slice through the eye
/// along x, the layer's top at its top and its base at the bottom. Returns the layer, the world
/// x and z and the altitude above sea level; None with no layers.
pub fn cloud_density_point(
    layers: &[CloudLayer],
    eye: WorldPos,
    size: [u32; 2],
    px: f32,
    py: f32,
) -> Option<(usize, f64, f64, f32)> {
    let n = layers.len().min(MAX_CLOUD_LAYERS);
    if n == 0 {
        return None;
    }
    let (w, h) = (size[0].max(1) as f32, size[1].max(1) as f32);
    let column = w / n as f32;
    let li = ((px / column).floor().max(0.0) as usize).min(n - 1);
    let u = (px - li as f32 * column) / column;
    let split = h * 2.0 / 3.0;
    let l = &layers[li];
    let x = eye.0.x + f64::from((u - 0.5) * CLOUD_DENSITY_SPAN_M);
    if py < split {
        let v = py / split;
        let z = eye.0.z + f64::from((v - 0.5) * CLOUD_DENSITY_SPAN_M);
        Some((li, x, z, l.base_m + 0.5 * l.thickness_m))
    } else {
        let v = (py - split) / (h - split);
        Some((li, x, eye.0.z, l.top_m() - v * l.thickness_m))
    }
}

/// A held shadow map (ENV-23) is made again once the light turns more than this (as a cosine:
/// half a degree).
pub const CLOUD_FLAT_LIGHT_COS: f32 = 0.999_962;

/// Where the shadow map lies: a square of `extent_m` on the plane at the lowest base, centred
/// where the light's ray through the eye crosses that plane, snapped to whole texels so it does
/// not crawl; made along `to_light` (its y at least [`CLOUD_MIN_LIGHT_Y`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudShadowFrame {
    /// The square's centre; its y is the plane's world height.
    pub centre: WorldPos,
    pub extent_m: f32,
    pub size: u32,
    pub to_light: Vec3,
    /// The plane's altitude above sea level, and the shell's depth above it.
    pub plane_m: f32,
    pub depth_m: f32,
}

impl CloudShadowFrame {
    /// The frame for an eye at `eye`, clouds whose lowest base and highest top are `shell`
    /// above `sea_level_m`, a light along `to_light`, `size` texels a side.
    pub fn new(
        eye: WorldPos,
        sea_level_m: f64,
        shell: (f32, f32),
        to_light: Vec3,
        size: u32,
    ) -> Self {
        let l = Vec3::new(to_light.x, to_light.y.max(CLOUD_MIN_LIGHT_Y), to_light.z)
            .normalize_or_zero();
        let plane_y = sea_level_m + f64::from(shell.0);
        let t = (plane_y - eye.0.y) / f64::from(l.y);
        let size = size.max(1);
        let texel = f64::from(CLOUD_SHADOW_EXTENT_M) / f64::from(size);
        let snap = |v: f64| {
            if v.is_finite() {
                (v / texel).round() * texel
            } else {
                0.0
            }
        };
        Self {
            centre: WorldPos(euc_math::DVec3::new(
                snap(eye.0.x + f64::from(l.x) * t),
                plane_y,
                snap(eye.0.z + f64::from(l.z) * t),
            )),
            extent_m: CLOUD_SHADOW_EXTENT_M,
            size,
            to_light: l,
            plane_m: shell.0,
            depth_m: (shell.1 - shell.0).max(1.0),
        }
    }

    /// Whether a map made for `self` still serves the frame `now` in the flat mode (ENV-23):
    /// the same size and plane, the light within [`CLOUD_FLAT_LIGHT_COS`], and `now`'s centre
    /// within an eighth of the extent of `self`'s, so the eye stays well inside the map.
    pub fn holds(&self, now: &CloudShadowFrame) -> bool {
        let reach = f64::from(self.extent_m) / 8.0;
        self.size == now.size
            && self.extent_m == now.extent_m
            && self.plane_m == now.plane_m
            && self.depth_m == now.depth_m
            && self.centre.0.y == now.centre.0.y
            && self.to_light.dot(now.to_light) >= CLOUD_FLAT_LIGHT_COS
            && (self.centre.0.x - now.centre.0.x).abs() <= reach
            && (self.centre.0.z - now.centre.0.z).abs() <= reach
    }

    /// Lighting's [`euc_lighting::SunOcclusion`] for the map `texture` made for this frame.
    pub fn occlusion(&self, texture: euc_rhi::Texture) -> euc_lighting::SunOcclusion {
        euc_lighting::SunOcclusion {
            texture,
            size: self.size,
            centre: self.centre,
            extent_m: self.extent_m,
            to_light: self.to_light,
            fade_m: self.depth_m,
        }
    }

    /// The world `(x, z)` of texel `(i, j)`'s centre.
    pub fn texel_xz(&self, i: u32, j: u32) -> (f64, f64) {
        let texel = f64::from(self.extent_m) / f64::from(self.size);
        let half = f64::from(self.extent_m) * 0.5;
        (
            self.centre.0.x - half + (f64::from(i) + 0.5) * texel,
            self.centre.0.z - half + (f64::from(j) + 0.5) * texel,
        )
    }
}

/// The cloudy sky table (ENV-22): the sky with its clouds as the main view's eye sees it, in
/// every direction, on a latitude-longitude grid in world axes. The sky capture and the sky
/// cubemap read it while clouds draw.
pub const CLOUD_SKY_SIZE: [u32; 2] = [256, 128];

/// The direction through table coordinates `(u, v)` in `0..1`: `u` the azimuth from +X toward
/// +Z, `v` from the zenith (0) through the horizon (0.5) to the nadir (1), on the square root of
/// the elevation's share of a right angle, so the rows crowd the horizon.
fn cloud_sky_uv_direction(u: f32, v: f32) -> Vec3 {
    let phi = u * std::f32::consts::TAU;
    let a = 0.5 - v;
    let e = a.signum() * 4.0 * a * a * std::f32::consts::FRAC_PI_2;
    let (se, ce) = e.sin_cos();
    Vec3::new(ce * phi.cos(), se, ce * phi.sin())
}

/// Texel `(x, y)`'s centre direction in the cloudy sky table. Row 0 is next to the zenith; the
/// horizon lies between rows 63 and 64, so no texel straddles it.
pub fn cloud_sky_direction(x: u32, y: u32) -> Vec3 {
    let [w, h] = CLOUD_SKY_SIZE;
    cloud_sky_uv_direction((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32)
}

/// Continuous texel coordinates of `dir` in the cloudy sky table, texel centres at whole
/// numbers: the inverse of [`cloud_sky_direction`].
pub fn cloud_sky_coord(dir: Vec3) -> [f32; 2] {
    let [w, h] = CLOUD_SKY_SIZE;
    let d = dir.normalize_or_zero();
    let mut u = d.z.atan2(d.x) / std::f32::consts::TAU;
    if u < 0.0 {
        u += 1.0;
    }
    let s = d.y.clamp(-1.0, 1.0).asin() / std::f32::consts::FRAC_PI_2;
    let v = 0.5 - 0.5 * s.signum() * s.abs().sqrt();
    [u * w as f32 - 0.5, v * h as f32 - 0.5]
}

/// The cloudy sky table `table` (row-major, [`CLOUD_SKY_SIZE`]) at `dir`: bilinear between
/// texel centres, wrapping in azimuth and held at the top and bottom rows, as the capture and
/// the cubemap read it.
pub fn cloud_sky_at(table: &[[f32; 4]], dir: Vec3) -> [f32; 4] {
    let [w, h] = CLOUD_SKY_SIZE;
    let [gx, gy] = cloud_sky_coord(dir);
    let gy = gy.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (gx.floor(), gy.floor());
    let (tx, ty) = (gx - x0, gy - y0);
    let wrap = |x: i64| x.rem_euclid(i64::from(w)) as u32;
    let (xa, xb) = (wrap(x0 as i64), wrap(x0 as i64 + 1));
    let (ya, yb) = (y0 as u32, (y0 as u32 + 1).min(h - 1));
    let at = |x: u32, y: u32| table[(y * w + x) as usize];
    std::array::from_fn(|c| {
        let top = at(xa, ya)[c] + (at(xb, ya)[c] - at(xa, ya)[c]) * tx;
        let bottom = at(xa, yb)[c] + (at(xb, yb)[c] - at(xa, yb)[c]) * tx;
        top + (bottom - top) * ty
    })
}

/// CPU twin of a texel of the cloudy sky table: the clear sky without discs
/// ([`atmosphere_sky_light_shadowed`], its ground's direct light times `ground_shadow`) behind
/// the clouds `sample` (from [`CloudTwin::march`]) and the air in front of them
/// ([`air_in_front`]): `T·sky + t_air·S + (1 − T)·s_air`, under the half-float limit.
pub fn cloud_sky_radiance(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    dir: Vec3,
    steps: u32,
    sample: &CloudSample,
    ground_shadow: f32,
) -> [f32; 3] {
    let sky = atmosphere_sky_light_shadowed(luts, lights, altitude_km, dir, steps, ground_shadow);
    let (t_air, s_air) = air_in_front(luts, lights, altitude_km, dir, sample.distance_m, steps);
    let t = sample.transmittance;
    let out: [f32; 3] =
        [0, 1, 2].map(|c| sky[c] * t + t_air[c] * sample.scattered[c] + (1.0 - t) * s_air[c]);
    let top = out[0].max(out[1]).max(out[2]);
    if top > SUN_DISC_MAX_NITS {
        out.map(|c| c * (SUN_DISC_MAX_NITS / top))
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atmosphere::AtmosphereParams;

    #[test]
    fn the_lattice_tables_give_the_hashed_noise() {
        // Every (salt, period) the noise reads, at points across and outside the period.
        for l in lattices() {
            for k in 0..200u32 {
                let q = [
                    (k as f32 * 0.37) % (l.period as f32 * 1.5) - 0.25 * l.period as f32,
                    (k as f32 * 0.61) % l.period as f32,
                    (k as f32 * 0.113) % (l.period as f32 + 3.0),
                ];
                assert_eq!(
                    worley(q, l.period, l.salt).to_bits(),
                    worley_hashed(q, l.period, l.salt).to_bits()
                );
                assert_eq!(
                    perlin(q, l.period, l.salt).to_bits(),
                    perlin_hashed(q, l.period, l.salt).to_bits()
                );
            }
        }
    }

    #[test]
    fn the_noise_repeats_and_stays_in_range() {
        for u in [[0.1, 0.2, 0.3], [0.7, 0.05, 0.9], [0.33, 0.66, 0.99]] {
            let a = shape_noise(u);
            let b = shape_noise([u[0] + 1.0, u[1] - 1.0, u[2] + 2.0]);
            for c in 0..2 {
                assert!((0.0..=1.0).contains(&a[c]), "{a:?}");
                assert!((a[c] - b[c]).abs() < 1e-4, "{a:?} {b:?}");
            }
            let d = detail_noise(u);
            assert!((0.0..=1.0).contains(&d));
            assert!((d - detail_noise([u[0] - 1.0, u[1], u[2] + 1.0])).abs() < 1e-4);
        }
        // The combined noise spans most of its range.
        let values: Vec<f32> = (0..256)
            .map(|i| shape_base(shape_noise([i as f32 / 256.0, 0.3, 0.6])))
            .collect();
        let (lo, hi) = values
            .iter()
            .fold((1.0f32, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(hi - lo > 0.6, "{lo} {hi}");
        assert_eq!(unorm8(0.5), 128.0 / 255.0);
    }

    #[test]
    fn the_cloudy_share_of_the_ground_is_the_cover() {
        let noise = cover_noise();
        for cover in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let cloudy = noise
                .iter()
                .filter(|m| column_strength(**m, cover) > 0.0)
                .count() as f32
                / noise.len() as f32;
            assert!((cloudy - cover).abs() < 0.02, "{cover}: {cloudy}");
        }
        // Read bilinearly over the ground, as the shaders do.
        let clouds = Clouds {
            layers: vec![CloudLayer {
                cover: CloudCover::Fixed(0.4),
                ..CloudLayer::cumulus()
            }],
            wind_m_s: None,
        };
        let twin = CloudTwin::new(&clouds, CloudCoverage::uniform(0.0, 0.0), [0.0; 2], 6.36e6);
        let period = f64::from(CloudLayer::cumulus().cover_period_m());
        let n = 200;
        let mut cloudy = 0;
        for j in 0..n {
            for i in 0..n {
                let x = (f64::from(i) + 0.37) / f64::from(n) * period;
                let z = (f64::from(j) + 0.61) / f64::from(n) * period;
                cloudy += usize::from(twin.column_cover(0, x, z) > 0.0);
            }
        }
        let share = cloudy as f32 / (n * n) as f32;
        assert!((share - 0.4).abs() < 0.03, "{share}");
    }

    #[test]
    fn clear_weather_has_no_cloud_and_overcast_covers_everything() {
        let clouds = Clouds {
            layers: vec![CloudLayer::cumulus()],
            wind_m_s: None,
        };
        let mut clear = CloudTwin::new(&clouds, CloudCoverage::uniform(0.0, 0.0), [0.0; 2], 6.36e6);
        let mut overcast =
            CloudTwin::new(&clouds, CloudCoverage::uniform(1.0, 0.0), [0.0; 2], 6.36e6);
        for i in 0..50 {
            let (x, z) = (f64::from(i) * 377.0, f64::from(i) * -611.0);
            assert_eq!(clear.column_cover(0, x, z), 0.0);
            assert_eq!(clear.density(0, x, z, 1_900.0), 0.0);
            assert_eq!(overcast.column_cover(0, x, z), 1.0);
            assert!(overcast.density(0, x, z, 1_900.0) > 0.0);
        }
    }

    #[test]
    fn coverage_follows_a_weather_grid() {
        use euc_weather::{ClimateProfile, WeatherGridDesc, WeatherKind};
        let desc = WeatherGridDesc::centred(2, 1, 8_192, 7);
        let mut grid = WeatherGrid::new(desc, ClimateProfile::temperate()).expect("grid");
        let mut state = WeatherState {
            kind: WeatherKind::Clear,
            cloud_cover: 0.0,
            ..WeatherState::default()
        };
        grid.set_region(euc_weather::RegionId(0), state);
        state.kind = WeatherKind::Overcast;
        state.cloud_cover = 1.0;
        state.precip_mm_per_h = 2.0;
        grid.set_region(euc_weather::RegionId(1), state);
        let map = CloudCoverage::from_grid(&grid, WorldPos(euc_math::DVec3::new(0.0, 0.0, 0.0)));
        assert_eq!(map.size(), CloudCoverage::SIZE);
        // West is clear, east overcast, a blend between the region centres.
        assert!(map.sample(-12_000.0, 0.0).0 < 0.01);
        assert!(map.sample(12_000.0, 0.0).0 > 0.99);
        assert!((map.sample(12_000.0, 0.0).1 - 2.0).abs() < 1e-3);
        let mid = map.sample(0.0, 0.0).0;
        assert!(mid > 0.3 && mid < 0.7, "{mid}");
        // A uniform map is one value.
        let u = CloudCoverage::from_weather(&state);
        assert_eq!(u.sample(1e6, -1e6), (1.0, 2.0));
    }

    #[test]
    fn a_layer_span_bends_over_the_planet() {
        let r = 6.36e6;
        let k = |mu: f32| (1.0 - mu * mu) / (2.0 * r);
        // Looking straight up from the ground: base to top.
        let (a, b) = layer_span(0.0, 1.0, k(1.0), 1_500.0, 3_000.0);
        assert!(
            (a - 1_500.0).abs() < 0.01 && (b - 3_000.0).abs() < 0.01,
            "{a} {b}"
        );
        // Inside, looking up: from the eye.
        let (a, b) = layer_span(2_000.0, 1.0, k(1.0), 1_500.0, 3_000.0);
        assert!(a == 0.0 && (b - 1_000.0).abs() < 0.01);
        // Above, looking down: top to base.
        let (a, b) = layer_span(5_000.0, -1.0, k(-1.0), 1_500.0, 3_000.0);
        assert!(
            (a - 2_000.0).abs() < 0.01 && (b - 3_500.0).abs() < 0.01,
            "{a} {b}"
        );
        // Below, looking down: nothing.
        let (a, b) = layer_span(100.0, -0.5, k(-0.5), 1_500.0, 3_000.0);
        assert!(b <= a);
        // At the horizon the layer is reached where the planet has curved away beneath it.
        let (a, b) = layer_span(0.0, 0.0, k(0.0), 1_500.0, 3_000.0);
        let expect = (2.0 * r * 1_500.0f32).sqrt();
        assert!((a - expect).abs() / expect < 1e-3, "{a} {expect}");
        assert!(b > a);
        // Slightly down from above the layer, the first stretch ends under the base.
        let (a, b) = layer_span(4_000.0, -0.2, k(-0.2), 1_500.0, 3_000.0);
        assert!(a > 0.0 && b > a);
        let h = |t: f32| 4_000.0 - 0.2 * t + t * t * k(-0.2);
        assert!((h(a) - 3_000.0).abs() < 1.0 && (h(b) - 1_500.0).abs() < 1.0);
    }

    fn slab(extinction: f32) -> Clouds {
        Clouds {
            layers: vec![CloudLayer {
                kind: CloudKind::Stratus,
                base_m: 1_000.0,
                thickness_m: 1_000.0,
                extinction_per_m: extinction,
                cover: CloudCover::Fixed(1.0),
                cell_m: 2_000.0,
            }],
            wind_m_s: None,
        }
    }

    #[test]
    fn no_cloud_lets_everything_through() {
        let luts = AtmosphereLuts::build(&AtmosphereParams::default());
        let light = CloudLighting {
            to_light: Vec3::Y,
            illuminance: [1.0e5; 3],
            ambient_up: [1.0e3; 3],
            ambient_down: [2.0e2; 3],
        };
        let mut twin = CloudTwin::new(
            &Clouds::default(),
            CloudCoverage::uniform(0.0, 0.0),
            [0.0; 2],
            6.36e6,
        );
        let s = twin.march(
            &luts,
            &light,
            WorldPos::default(),
            10.0,
            Vec3::new(0.3, 0.8, 0.1).normalize_or_zero(),
            1e6,
            32,
            4,
            0.5,
        );
        assert_eq!(s.transmittance, 1.0);
        assert_eq!(s.scattered, [0.0; 3]);
        assert_eq!(twin.shadow(0.0, 0.0, 1_500.0, Vec3::Y), 1.0);
    }

    #[test]
    fn a_thick_overcast_casts_a_deep_shadow_and_dims_the_sky() {
        let luts = AtmosphereLuts::build(&AtmosphereParams::default());
        let light = CloudLighting {
            to_light: Vec3::new(0.2, 0.9, 0.1).normalize_or_zero(),
            illuminance: [1.0e5; 3],
            ambient_up: [1.0e3; 3],
            ambient_down: [2.0e2; 3],
        };
        let mut twin = CloudTwin::new(
            &slab(0.05),
            CloudCoverage::uniform(1.0, 0.0),
            [0.0; 2],
            6.36e6,
        );
        assert!(twin.shadow(10.0, 20.0, 1_000.0, light.to_light) < 1e-3);
        let s = twin.march(
            &luts,
            &light,
            WorldPos::default(),
            0.0,
            Vec3::Y,
            1e6,
            64,
            6,
            0.5,
        );
        assert!(s.transmittance < 0.01, "{}", s.transmittance);
        assert!(s.scattered[1] > 0.0);
        // Its light comes from within the cloud's first hundred metres or so.
        assert!(
            s.distance_m > 1_000.0 && s.distance_m < 1_300.0,
            "{}",
            s.distance_m
        );
    }

    #[test]
    fn the_light_energy_is_the_phase_with_no_cloud_in_the_way() {
        // One octave's phase integrates to one; with three octaves and no optical depth the
        // energy is their weights' sum times the mean phase.
        let n = 20_000;
        let mut sum = 0.0;
        for i in 0..n {
            let c = -1.0 + 2.0 * (i as f32 + 0.5) / n as f32;
            sum += cloud_light_energy(0.0, c) * 2.0 * std::f32::consts::PI * (2.0 / n as f32);
        }
        assert!((sum - 1.75).abs() < 0.01, "{sum}");
        // Optical depth dims it.
        assert!(cloud_light_energy(5.0, 0.5) < cloud_light_energy(0.0, 0.5) * 0.2);
    }

    #[test]
    fn the_shadow_frame_follows_the_eye_along_the_light() {
        let l = Vec3::new(0.6, 0.6, 0.0).normalize_or_zero();
        let eye = WorldPos(euc_math::DVec3::new(10_000.0, 100.0, -3_000.0));
        let f = CloudShadowFrame::new(eye, 0.0, (1_500.0, 3_000.0), l, 512);
        // The light's ray through the eye crosses the plane 1400 m further along x.
        assert!((f.centre.0.x - 11_400.0).abs() <= 32.0, "{:?}", f.centre);
        assert!((f.centre.0.z + 3_000.0).abs() <= 32.0);
        assert_eq!(f.centre.0.y, 1_500.0);
        let (x, z) = f.texel_xz(256, 256);
        assert!((x - f.centre.0.x - 31.25).abs() < 1e-6 && (z - f.centre.0.z - 31.25).abs() < 1e-6);
    }

    #[test]
    fn the_clouds_move_downwind() {
        // A drift of (500, −200) m carries the pattern 500 m along x and 200 m against z.
        let clouds = Clouds::default();
        let still = CloudTwin::new(&clouds, CloudCoverage::uniform(0.5, 0.0), [0.0; 2], 6.36e6);
        let moved = CloudTwin::new(
            &clouds,
            CloudCoverage::uniform(0.5, 0.0),
            [500.0, -200.0],
            6.36e6,
        );
        let mut cloudy = 0;
        for k in 0..64 {
            let (x, z) = (
                f64::from(k) * 731.0 - 9_000.0,
                f64::from(k) * -419.0 + 3_000.0,
            );
            let a = still.column_cover(0, x, z);
            let b = moved.column_cover(0, x + 500.0, z - 200.0);
            assert!((a - b).abs() < 1e-4, "{k}: {a} vs {b}");
            cloudy += usize::from(a > 0.0);
        }
        assert!(cloudy > 8 && cloudy < 56, "{cloudy}");
    }

    #[test]
    fn the_update_order_visits_every_texel_of_a_block_once() {
        let mut seen: Vec<[u32; 2]> = (0..CLOUD_UPDATE_FRAMES).map(cloud_update_texel).collect();
        assert!(seen
            .iter()
            .all(|t| t[0] < CLOUD_UPDATE_BLOCK && t[1] < CLOUD_UPDATE_BLOCK));
        // Consecutive frames are never neighbours.
        for w in seen.windows(2) {
            let d = w[0][0].abs_diff(w[1][0]).max(w[0][1].abs_diff(w[1][1]));
            assert!(
                d >= 1 && !(d == 1 && w[0][0].abs_diff(w[1][0]) + w[0][1].abs_diff(w[1][1]) == 1),
                "{w:?}"
            );
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len() as u64, CLOUD_UPDATE_FRAMES);
        assert_eq!(
            cloud_update_texel(5),
            cloud_update_texel(5 + CLOUD_UPDATE_FRAMES)
        );
    }

    #[test]
    fn a_texel_centre_reprojects_to_itself() {
        use euc_math::DVec3;
        use euc_renderer::ViewId;
        let at = |x: f64, y: f64, z: f64| WorldPos(DVec3::new(x, y, z));
        let view = View::perspective(ViewId(0), at(10.0, 500.0, -30.0), 1.0, 64, 48)
            .looking_at(at(10.4, 500.3, -31.0));
        let size = [16, 12];
        let p = view.projection_matrix();
        for (x, y) in [(0u32, 0u32), (7, 5), (15, 11), (3, 10)] {
            let ndc = [
                (x as f32 + 0.5) * 4.0 / 64.0 * 2.0 - 1.0,
                1.0 - (y as f32 + 0.5) * 4.0 / 48.0 * 2.0,
            ];
            let dir = view
                .rotation
                .rotate(Vec3::new(ndc[0] / p.at(0, 0), ndc[1] / p.at(1, 1), -1.0))
                .normalize_or_zero();
            for d in [50.0f32, 3_000.0, 250_000.0] {
                let g = cloud_texel_coord(&view, dir * d, 4, size).expect("in the image");
                assert!(
                    (g[0] - x as f32).abs() < 2e-3 && (g[1] - y as f32).abs() < 2e-3,
                    "{x},{y} at {d}: {g:?}"
                );
            }
            // Behind the eye, and past the image's edge.
            assert_eq!(cloud_texel_coord(&view, -dir * 100.0, 4, size), None);
        }
        let right = view.rotation.rotate(Vec3::new(1.0, 0.0, -0.3));
        assert_eq!(cloud_texel_coord(&view, right * 100.0, 4, size), None);
    }

    #[test]
    fn the_history_read_snaps_blends_and_holds_the_edge() {
        let size = [3, 2];
        let history: Vec<[f32; 4]> = (0..6)
            .map(|k| [k as f32, 10.0 * k as f32, 0.0, 1.0])
            .collect();
        // At a centre, or within the snap of one, the texel alone.
        assert_eq!(cloud_history_at(&history, size, [1.0, 1.0]), history[4]);
        assert_eq!(cloud_history_at(&history, size, [1.004, 0.996]), history[4]);
        assert_eq!(cloud_snap([1.004, 0.996]), [1.0, 1.0]);
        assert_eq!(cloud_snap([1.02, 1.0]), [1.02, 1.0]);
        // Between centres, bilinear.
        let mid = cloud_history_at(&history, size, [0.5, 0.5]);
        assert!(
            (mid[0] - 2.0).abs() < 1e-6 && (mid[1] - 20.0).abs() < 1e-5,
            "{mid:?}"
        );
        // Past the edge, held.
        assert_eq!(cloud_history_at(&history, size, [-0.4, 0.0]), history[0]);
        assert_eq!(cloud_history_at(&history, size, [2.0, 1.45]), history[5]);
        assert_eq!(cloud_nearest([2.4, -0.4], size), [2, 0]);
        assert_eq!(cloud_nearest([0.6, 7.0], size), [1, 1]);
    }

    #[test]
    fn history_holds_only_for_the_same_reach() {
        assert!(cloud_reach_matches(250_000.0, 250_000.0));
        assert!(cloud_reach_matches(1_000.0, 1_015.0));
        assert!(cloud_reach_matches(1_015.0, 1_000.0));
        assert!(!cloud_reach_matches(1_000.0, 1_030.0));
        assert!(!cloud_reach_matches(8_000.0, 250_000.0));
    }

    #[test]
    fn the_cloud_sky_mapping_round_trips_and_crowds_the_horizon() {
        let [w, h] = CLOUD_SKY_SIZE;
        for y in 0..h {
            for x in (0..w).step_by(7) {
                let d = cloud_sky_direction(x, y);
                assert!((d.length() - 1.0).abs() < 1e-5);
                let [gx, gy] = cloud_sky_coord(d);
                assert!((gx - x as f32).abs() < 2e-3, "{x},{y}: {gx}");
                assert!((gy - y as f32).abs() < 2e-3, "{x},{y}: {gy}");
            }
            // The upper half looks up, the lower down: no row straddles the horizon.
            let up = cloud_sky_direction(0, y).y;
            assert_eq!(up > 0.0, y < h / 2, "row {y}: {up}");
        }
        let elevation = |y: u32| cloud_sky_direction(0, y).y.asin();
        let near = elevation(h / 2 - 2) - elevation(h / 2 - 1);
        let far = elevation(0) - elevation(1);
        assert!(near < far / 50.0, "{near} {far}");
        // The horizon row is within a milliradian of it.
        assert!(elevation(h / 2 - 1) < 1e-3);
    }

    #[test]
    fn the_cloud_sky_read_wraps_in_azimuth_and_holds_at_the_poles() {
        let [w, h] = CLOUD_SKY_SIZE;
        let table: Vec<[f32; 4]> = (0..w * h)
            .map(|i| [(i % w) as f32, (i / w) as f32, 1.0, 0.5])
            .collect();
        // Halfway between the last column and the first.
        let d = Vec3::new(1.0, 0.0, -0.000_001).normalize_or_zero();
        let [gx, _] = cloud_sky_coord(d);
        assert!((gx - (w as f32 - 0.5)).abs() < 1e-2, "{gx}");
        let v = cloud_sky_at(&table, d);
        assert!((v[0] - (w - 1) as f32 * 0.5).abs() < 1.0, "{v:?}");
        // A texel centre reads that texel.
        let v = cloud_sky_at(&table, cloud_sky_direction(40, 20));
        assert!(
            (v[0] - 40.0).abs() < 0.01 && (v[1] - 20.0).abs() < 0.01,
            "{v:?}"
        );
        // Straight up and down hold the first and last rows.
        assert!((cloud_sky_at(&table, Vec3::Y)[1]).abs() < 1e-6);
        assert!((cloud_sky_at(&table, -Vec3::Y)[1] - (h - 1) as f32).abs() < 1e-6);
    }

    #[test]
    fn a_clear_cloud_sky_texel_is_the_clear_sky() {
        let sky = AtmosphereSky::default();
        let inputs = SkyInputs {
            to_sun: Vec3::new(0.3, 0.5, -0.8).normalize_or_zero(),
            ..SkyInputs::default()
        };
        let luts = AtmosphereLuts::build(&sky.params_for(&inputs));
        let lights = sky.lights(&inputs);
        let clear = CloudSample {
            scattered: [0.0; 3],
            transmittance: 1.0,
            distance_m: CLOUD_MAX_DISTANCE_M,
        };
        for dir in [Vec3::Y, Vec3::new(0.5, 0.2, 0.1), Vec3::new(0.2, -0.4, 0.6)] {
            let dir = dir.normalize_or_zero();
            let want = crate::atmosphere::atmosphere_sky_light(&luts, &lights, 0.05, dir, 16);
            let got = cloud_sky_radiance(&luts, &lights, 0.05, dir, 16, &clear, 1.0);
            assert_eq!(got, want, "{dir:?}");
        }
        // Below the horizon the ground's direct light goes with the shadow, the sky above not.
        let down = Vec3::new(0.2, -0.4, 0.6).normalize_or_zero();
        let lit = cloud_sky_radiance(&luts, &lights, 0.05, down, 16, &clear, 1.0);
        let shaded = cloud_sky_radiance(&luts, &lights, 0.05, down, 16, &clear, 0.0);
        assert!(shaded[1] < 0.5 * lit[1], "{shaded:?} {lit:?}");
        assert_eq!(
            cloud_sky_radiance(&luts, &lights, 0.05, Vec3::Y, 16, &clear, 0.0),
            cloud_sky_radiance(&luts, &lights, 0.05, Vec3::Y, 16, &clear, 1.0)
        );
        // An opaque cloud hides the sky behind it: the clouds' light and the air in front.
        let cloud = CloudSample {
            scattered: [100.0, 200.0, 300.0],
            transmittance: 0.0,
            distance_m: 2_000.0,
        };
        let (t_air, s_air) = air_in_front(&luts, &lights, 0.05, Vec3::Y, 2_000.0, 16);
        let got = cloud_sky_radiance(&luts, &lights, 0.05, Vec3::Y, 16, &cloud, 1.0);
        for c in 0..3 {
            let want = t_air[c] * cloud.scattered[c] + s_air[c];
            assert!((got[c] - want).abs() <= 1e-4 * want, "{got:?}");
            assert!(t_air[c] > 0.9 && t_air[c] < 1.0, "{t_air:?}");
        }
    }

    #[test]
    fn the_eight_by_eight_order_visits_every_texel_once_and_nests_the_four_by_four() {
        for frame in 0..16 {
            assert_eq!(cloud_update_texel_in(frame, 4), cloud_update_texel(frame));
        }
        let mut seen = std::collections::HashSet::new();
        let mut last = cloud_update_texel_in(63, 8);
        for frame in 0..64 {
            let t = cloud_update_texel_in(frame, 8);
            assert!(t[0] < 8 && t[1] < 8, "{t:?}");
            assert!(seen.insert(t), "{t:?} twice");
            // Never the texel next to the last one.
            let (dx, dy) = (t[0].abs_diff(last[0]), t[1].abs_diff(last[1]));
            assert!(dx.max(dy) > 1, "{last:?} then {t:?}");
            // The first sixteen frames take one texel of every 2 × 2 cell.
            if frame < 16 {
                assert_eq!([t[0] % 2, t[1] % 2], [0, 0]);
            }
            last = t;
        }
        assert_eq!(cloud_update_texel_in(64, 8), cloud_update_texel_in(0, 8));
    }

    #[test]
    fn a_held_shadow_frame_serves_until_the_eye_or_the_light_moves_on() {
        let light = Vec3::new(0.3, 0.8, 0.2).normalize_or_zero();
        let at = |x: f64, z: f64, l: Vec3| {
            CloudShadowFrame::new(
                WorldPos(euc_math::DVec3::new(x, 10.0, z)),
                0.0,
                (1_500.0, 3_000.0),
                l,
                1_024,
            )
        };
        let held = at(0.0, 0.0, light);
        assert!(held.holds(&held));
        assert!(held.holds(&at(3_000.0, -3_000.0, light)));
        assert!(!held.holds(&at(4_500.0, 0.0, light)));
        assert!(!held.holds(&at(0.0, -4_500.0, light)));
        let turned = |deg: f32| {
            let r = deg.to_radians();
            Vec3::new(
                light.x * r.cos() - light.z * r.sin(),
                light.y,
                light.x * r.sin() + light.z * r.cos(),
            )
        };
        assert!(held.holds(&at(0.0, 0.0, turned(0.2))));
        assert!(!held.holds(&at(0.0, 0.0, turned(3.0))));
        let mut bigger = at(0.0, 0.0, light);
        bigger.size = 2_048;
        assert!(!held.holds(&bigger));
    }

    #[test]
    fn the_density_view_slices_each_layer() {
        let layers = [CloudLayer::cumulus(), CloudLayer::cirrus()];
        let eye = WorldPos(euc_math::DVec3::new(1_000.0, 30.0, -2_000.0));
        let size = [200, 90];
        // The left column is the first layer, the right the second.
        assert_eq!(
            cloud_density_point(&layers, eye, size, 10.0, 10.0)
                .unwrap()
                .0,
            0
        );
        assert_eq!(
            cloud_density_point(&layers, eye, size, 190.0, 10.0)
                .unwrap()
                .0,
            1
        );
        // The horizontal slice's centre is above the eye, at the layer's middle.
        let (_, x, z, alt) = cloud_density_point(&layers, eye, size, 50.0, 30.0).unwrap();
        assert!((x - eye.0.x).abs() < 1e-6 && (z - eye.0.z).abs() < 1e-6);
        let mid = layers[0].base_m + 0.5 * layers[0].thickness_m;
        assert!((alt - mid).abs() < 1e-3);
        // Its corners are half the span out.
        let (_, x, z, _) = cloud_density_point(&layers, eye, size, 99.999, 0.0).unwrap();
        assert!((x - (eye.0.x + 16_000.0)).abs() < 1.0 && (z - (eye.0.z - 16_000.0)).abs() < 1.0);
        // The vertical slice runs from the top down to the base, through the eye's z.
        let (_, _, z, top) = cloud_density_point(&layers, eye, size, 150.0, 60.0).unwrap();
        assert!((z - eye.0.z).abs() < 1e-6);
        assert!((top - layers[1].top_m()).abs() < 1e-3);
        let (_, _, _, base) = cloud_density_point(&layers, eye, size, 150.0, 90.0).unwrap();
        assert!((base - layers[1].base_m).abs() < 1e-3);
        assert_eq!(cloud_density_point(&[], eye, size, 1.0, 1.0), None);
    }
}
