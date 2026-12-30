//! The sea on the CPU side (ENV-07): the look, what the shader needs of an [`OceanSurface`] for
//! one view, and the projected grid's place.
//!
//! The drawn surface is the queried one: `ocean_gpu.rs` evaluates the function
//! `euc_env_water`'s `WaterQuery` does, height over world `(x, z)` by the same two Newton steps
//! on the same waves. [`waves_at`] forms each wave's phase in `f64` at an anchor of whole metres
//! by the eye, so what the shader adds in `f32` stays small wherever in the world the eye is.
//!
//! The grid is Johanson's projected grid (2004): it is even as seen from a projector over the
//! eye, at the eye itself while that is well above the crests and lifted when it is not. A
//! vertex only ever moves up and down, so the grid has to cover the ground under every part of
//! the view between the lowest trough and the highest crest, and [`grid`] finds exactly that.

use euc_env_water::{
    CascadeTable, OceanSurface, OceanWaveState, CASCADE_TILE_M, GRAVITY, MAX_WAVES,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{Projection, View};

use crate::ocean_detail::{DetailDraw, LAYERS, RES};
use crate::ocean_foam::{FoamAt, STREAK};
use crate::water::{Foot, FOAM_CYCLE, MAX_FALLS};

/// Grid cells away from the eye and across the view.
pub(crate) const GRID_ROWS: u32 = 192;
pub(crate) const GRID_COLUMNS: u32 = 128;
/// The sea is drawn this far out.
pub(crate) const OCEAN_FAR_M: f64 = 50_000.0;
/// The projector stands at least this far over the highest crest.
const PROJECTOR_LIFT_M: f64 = 10.0;

/// Sets of waves the shader holds: the sea now and the one it is turning from.
const SETS: usize = 2;
/// `vec4`s of the `OceanView` uniform before its waves.
const HEAD_VECS: usize = 25 + 2 * MAX_FALLS;
pub(crate) const OCEAN_UNIFORM_BYTES: u64 = (HEAD_VECS + 2 * SETS * MAX_WAVES) as u64 * 16;

const TAU: f64 = std::f64::consts::TAU;

/// What the sea's water is like: how it absorbs and scatters light, and how rough the surface
/// is below the smallest wave drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OceanLook {
    /// Light absorbed per metre of water, for red, green and blue.
    pub absorption_per_m: [f32; 3],
    /// Light scattered per metre of water.
    pub scattering_per_m: [f32; 3],
    /// Perceptual roughness of the surface; waves too small for a pixel add to it.
    pub roughness: f32,
    /// How much of the light coming down on the surface shows through it from below, spread evenly
    /// and in the water's own colour, 0 to 1 (ENV-43). What an eye under water sees above it past
    /// the bright circle overhead; 0 leaves only the light the deep water scatters, which is dark.
    pub underside: f32,
}

impl Default for OceanLook {
    /// Clear sea water: pure water's absorption near 650, 550 and 450 nm.
    fn default() -> Self {
        Self {
            absorption_per_m: [0.34, 0.0565, 0.0092],
            scattering_per_m: [0.002, 0.003, 0.004],
            roughness: 0.05,
            underside: crate::water::UNDERSIDE,
        }
    }
}

impl OceanLook {
    /// Values that are not finite or below 0 become 0, and the roughness is held in 0.02 to 1.
    pub(crate) fn cleaned(&self) -> Self {
        let clean = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        Self {
            absorption_per_m: self.absorption_per_m.map(clean),
            scattering_per_m: self.scattering_per_m.map(clean),
            roughness: clean(self.roughness).clamp(0.02, 1.0),
            underside: clean(self.underside).min(1.0),
        }
    }
}

/// Whether every number in `surface` is one a sea can have. One that is not is not drawn.
pub(crate) fn drawable(surface: &OceanSurface) -> bool {
    let state = |s: &OceanWaveState| {
        s.sea_level_m.is_finite()
            && s.time_s.is_finite()
            && s.waves.iter().all(|w| {
                w.direction.x.is_finite()
                    && w.direction.y.is_finite()
                    && w.wavelength_m.is_finite()
                    && w.wavelength_m > 0.0
                    && w.amplitude_m.is_finite()
                    && w.amplitude_m >= 0.0
                    && w.chop_m.is_finite()
                    && w.chop_m >= 0.0
                    && w.phase_rad.is_finite()
            })
            && s.cascade.as_ref().is_none_or(|c| {
                matches!(c.res, 32 | 64 | 128 | 256)
                    && c.heights.len() == (c.res * c.res) as usize
                    && c.heights.iter().all(|h| h.is_finite())
                    && c.reach_m.is_finite()
                    && c.reach_m >= 0.0
                    && c.slope_sq.is_finite()
            })
    };
    state(&surface.now)
        && surface
            .from
            .as_ref()
            .is_none_or(|(from, share)| state(from) && (0.0..=1.0).contains(share))
}

/// The lowest and the highest the sea can stand, in world metres.
pub(crate) fn extent(surface: &OceanSurface) -> [f64; 2] {
    let of = |s: &OceanWaveState| {
        let reach: f64 = s
            .waves
            .iter()
            .take(MAX_WAVES)
            .map(|w| f64::from(w.amplitude_m))
            .sum();
        let reach = reach + s.cascade.as_ref().map_or(0.0, |c| c.reach_m);
        [s.sea_level_m - reach, s.sea_level_m + reach]
    };
    let now = of(&surface.now);
    match &surface.from {
        // The blend lies between the two seas everywhere.
        Some((from, _)) => {
            let from = of(from);
            [now[0].min(from[0]), now[1].max(from[1])]
        }
        None => now,
    }
}

/// The world point the shader measures `(x, z)` from: whole metres, next to the eye.
pub(crate) fn anchor(eye: WorldPos) -> [f64; 2] {
    [eye.0.x.floor(), eye.0.z.floor()]
}

/// One wave as the shader takes it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ShaderWave {
    /// Wavenumber along world X and Z, the phase at the anchor in `-pi..=pi`, the wavenumber.
    pub phase: [f32; 4],
    /// Direction along world X and Z, amplitude, chop.
    pub shape: [f32; 4],
}

/// The waves of `state` with their phases at `anchor`, formed and reduced in `f64` from the
/// numbers `WaterQuery` forms them from. At most [`MAX_WAVES`], as there.
pub(crate) fn waves_at(state: &OceanWaveState, anchor: [f64; 2]) -> Vec<ShaderWave> {
    let turn = |x: f64| x - TAU * (x / TAU).round();
    state
        .waves
        .iter()
        .take(MAX_WAVES)
        .map(|w| {
            let k = TAU / f64::from(w.wavelength_m);
            let (dx, dz) = (f64::from(w.direction.x), f64::from(w.direction.y));
            let (kx, kz) = (k * dx, k * dz);
            let time = turn(f64::from(w.phase_rad) - (GRAVITY * k).sqrt() * state.time_s);
            let at = turn(turn(kx * anchor[0]) + turn(kz * anchor[1]) + time);
            ShaderWave {
                phase: [kx as f32, kz as f32, at as f32, k as f32],
                shape: [w.direction.x, w.direction.y, w.amplitude_m, w.chop_m],
            }
        })
        .collect()
}

/// The grids of short waves `surface` has (ENV-33), the sea's now first, as one texture has them:
/// one under the other from its first row.
pub(crate) fn tables(surface: &OceanSurface) -> impl Iterator<Item = &CascadeTable> {
    let from = surface
        .from
        .as_ref()
        .and_then(|(from, _)| from.cascade.as_ref());
    surface.now.cascade.iter().chain(from)
}

/// A grid as the shader takes it: cells a side or 0 without one, its first row in the texture, and
/// where in it the anchor is.
fn table_at(table: Option<&CascadeTable>, row: u32, anchor: [f64; 2]) -> [f32; 4] {
    table.map_or([0.0; 4], |table| {
        let res = f64::from(table.res);
        let at = anchor.map(|v| (v * (res / CASCADE_TILE_M)).rem_euclid(res) as f32);
        [res as f32, row as f32, at[0], at[1]]
    })
}

/// The grid's four corners on the sea's plane as homogeneous `(x, z, w)`, from the anchor: near
/// left, near right, far left, far right. A point of the grid is their bilinear mix over its
/// column and row shares, divided by its `w`.
pub(crate) type GridCorners = [[f64; 3]; 4];

/// Where the projected grid lies for `view` over a sea between the world heights
/// `low..=high`, or `None` when the view shows none of it, or is not a perspective one.
pub(crate) fn grid(view: &View, low: f64, high: f64, anchor: [f64; 2]) -> Option<GridCorners> {
    let Projection::Perspective { fov_y, near, far } = view.projection else {
        return None;
    };
    let add = |a: DVec3, b: DVec3, s: f64| DVec3::new(a.x + b.x * s, a.y + b.y * s, a.z + b.z * s);
    let axis = |v: Vec3| {
        let v = view.rotation.rotate(v);
        DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z))
    };
    let right = axis(Vec3::new(1.0, 0.0, 0.0));
    let up = axis(Vec3::new(0.0, 1.0, 0.0));
    let forward = axis(Vec3::new(0.0, 0.0, -1.0));
    let lens = view.lens_ndc().map(f64::from);
    // A little past the edges, for the sub-pixel jitter.
    let edge = |pixels: u32| 1.0 + 4.0 / f64::from(pixels.max(1));
    let tan_y = (f64::from(fov_y) * 0.5).tan();
    let tan = [
        tan_y * f64::from(view.aspect()) * edge(view.width),
        tan_y * edge(view.height),
    ];
    let far = far.map_or(OCEAN_FAR_M, f64::from).min(OCEAN_FAR_M);
    let near = f64::from(near).min(far);
    // Heights and places from here on are from the eye.
    let eye = view.position.0;
    let (low, high) = (low - eye.y, high - eye.y);
    let corner = |i: usize| {
        let side = |bit: usize| if i & bit != 0 { 1.0 } else { -1.0 };
        let ray = add(
            add(forward, right, (side(1) - lens[0]) * tan[0]),
            up,
            (side(2) - lens[1]) * tan[1],
        );
        add(
            DVec3::new(0.0, 0.0, 0.0),
            ray,
            if i & 4 != 0 { far } else { near },
        )
    };
    let corners: [DVec3; 8] = std::array::from_fn(corner);
    // The corners of the part of the view between the two planes: its own corners there, and
    // where its edges cross the planes.
    let mut points: Vec<DVec3> = Vec::with_capacity(32);
    points.extend(corners.iter().filter(|c| c.y >= low && c.y <= high));
    for i in 0..8 {
        for bit in [1, 2, 4] {
            if i & bit != 0 {
                continue;
            }
            let (a, b) = (corners[i], corners[i | bit]);
            for plane in [low, high] {
                if (a.y < plane) != (b.y < plane) {
                    let t = (plane - a.y) / (b.y - a.y);
                    points.push(add(a, add(b, a, -1.0), t));
                }
            }
        }
    }
    if points.is_empty() {
        return None;
    }
    // The way the view faces on the ground: its up axis takes over as it tips to look straight
    // down or up.
    let heading = add(forward, up, -forward.y);
    let length = heading.x.hypot(heading.z);
    let (hx, hz) = if length > 1e-9 {
        (heading.x / length, heading.z / length)
    } else {
        (0.0, -1.0)
    };
    // Each point on the ground, ahead of the eye and to its right.
    let ground: Vec<[f64; 2]> = points
        .iter()
        .map(|p| [p.x * hx + p.z * hz, p.z * hx - p.x * hz])
        .collect();
    let plane = 0.5 * (low + high);
    let height = (-plane).max(high - plane + PROJECTOR_LIFT_M);
    // The projector turns down to the middle of the angles it has to cover, which are under half
    // a turn, so everything is in front of it.
    let down = |p: &[f64; 2]| height.atan2(p[0]);
    let least = ground
        .iter()
        .map(down)
        .fold(f64::INFINITY, f64::min)
        .max(height / (4.0 * OCEAN_FAR_M));
    let most = ground.iter().map(down).fold(0.0, f64::max).max(least);
    let (sin, cos) = (0.5 * (least + most)).sin_cos();
    let mut bounds = [
        [f64::INFINITY, f64::NEG_INFINITY],
        [f64::INFINITY, f64::NEG_INFINITY],
    ];
    for [ahead, side] in &ground {
        let depth = ahead * cos + height * sin;
        let at = [side / depth, (ahead * sin - height * cos) / depth];
        for (b, v) in bounds.iter_mut().zip(at) {
            *b = [b[0].min(v), b[1].max(v)];
        }
    }
    let margin = bounds.map(|[a, b]| 1e-6 + 0.005 * (b - a));
    let [across, along] = bounds;
    let across = [across[0] - margin[0], across[1] + margin[0]];
    let mut along = [along[0] - margin[1], along[1] + margin[1]];
    // The margin never reaches the projector's horizon, where `sin - b * cos` is 0.
    let horizon = (sin - 0.25 * height / OCEAN_FAR_M) / cos;
    if cos > 0.0 {
        along[1] = along[1].min(horizon);
    } else if cos < 0.0 {
        along[0] = along[0].max(horizon);
    }
    let shift = [eye.x - anchor[0], eye.z - anchor[1]];
    let project = |a: f64, b: f64| {
        // A ray of the projector: `ahead`, down and to the right, met with the plane.
        let ahead = cos + b * sin;
        let w = (sin - b * cos) / height;
        [
            ahead * hx - a * hz + shift[0] * w,
            ahead * hz + a * hx + shift[1] * w,
            w,
        ]
    };
    Some([
        project(across[0], along[0]),
        project(across[1], along[0]),
        project(across[0], along[1]),
        project(across[1], along[1]),
    ])
}

/// The layers of the finest waves as the shaders take them.
pub(crate) fn detail_lanes(detail: &DetailDraw, anchor: [f64; 2]) -> Vec<[f32; 4]> {
    let mut lanes = Vec::with_capacity(9);
    for (layer, on) in LAYERS.iter().zip(detail.on) {
        // Texel `n` is the sea at `n` texels from the tile's corner.
        let at = anchor.map(|v| (v / layer.tile_m + 0.5 / RES as f64).rem_euclid(1.0) as f32);
        let per_m = if on { 1.0 / layer.tile_m as f32 } else { 0.0 };
        lanes.push([at[0], at[1], per_m, if detail.show { 1.0 } else { 0.0 }]);
    }
    for lost in &detail.lost {
        let (first, last) = lost.split_at(4);
        lanes.extend([first, last].map(|l| std::array::from_fn(|i| l[i])));
    }
    lanes
}

/// What else a view's sea has: where its map of foam is, unless nothing folds, the falls into it, and
/// where the mask is of what it stays out of.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SeaView<'a> {
    pub foam: Option<FoamAt>,
    pub feet: &'a [Foot],
    pub mask: Option<[f32; 4]>,
}

/// The way the wind blows over the sea now and over the one it turns from, and where `anchor` is on the
/// foam's pattern: along the wind in units of [`STREAK`] metres, and across it.
fn streaks(surface: &OceanSurface, anchor: [f64; 2]) -> [[f32; 4]; 2] {
    let way = |s: &OceanWaveState| {
        let wind = s.wind_sea?.wind.direction;
        let (x, z) = (f64::from(wind.x), f64::from(wind.y));
        let long = x.hypot(z);
        (long > 0.0).then(|| [x / long, z / long])
    };
    // Foam lies as the wind left it on a sea that turns to one without any.
    let from = (surface.from.as_ref()).and_then(|(from, _)| way(from));
    let now = way(&surface.now).or(from).unwrap_or([1.0, 0.0]);
    [now, from.unwrap_or(now)].map(|[x, z]| {
        let along = (anchor[0] * x + anchor[1] * z) / STREAK;
        let across = anchor[1] * x - anchor[0] * z;
        let on = |v: f64| v.rem_euclid(FOAM_CYCLE) as f32;
        [x as f32, z as f32, on(along), on(across)]
    })
}

/// The `OceanView` uniform of `surface` for a view: `origin` is the scene's, and `sky` which sky
/// it mirrors (`MirroredSky::code`). `detail` is the finest waves' layers, drawn only, and
/// `of_view` what is the view's own.
#[allow(clippy::too_many_arguments)]
pub(crate) fn ocean_uniform(
    surface: &OceanSurface,
    look: &OceanLook,
    corners: &GridCorners,
    anchor: [f64; 2],
    origin: WorldPos,
    sky: u32,
    detail: &DetailDraw,
    of_view: SeaView<'_>,
) -> Vec<u8> {
    let [low, high] = extent(surface);
    let plane = 0.5 * (low + high);
    let now = waves_at(&surface.now, anchor);
    let (from, from_level, share) = match &surface.from {
        Some((from, share)) => (waves_at(from, anchor), from.sea_level_m, *share as f32),
        None => (Vec::new(), surface.now.sea_level_m, 0.0),
    };
    let slope_sq = |s: &OceanWaveState| s.cascade.as_ref().map_or(0.0, |c| c.slope_sq);
    let look = look.cleaned();
    let [ar, ag, ab] = look.absorption_per_m;
    let [sr, sg, sb] = look.scattering_per_m;
    let mut lanes: Vec<[f32; 4]> = vec![
        [
            (anchor[0] - origin.0.x) as f32,
            (plane - origin.0.y) as f32,
            (anchor[1] - origin.0.z) as f32,
            slope_sq(&surface.now),
        ],
        [
            (surface.now.sea_level_m - plane) as f32,
            (from_level - plane) as f32,
            share,
            (surface.from.as_ref()).map_or(0.0, |(from, _)| slope_sq(from)),
        ],
        [
            now.len() as u32,
            from.len() as u32,
            sky,
            of_view.feet.len() as u32,
        ]
        .map(f32::from_bits),
        [ar, ag, ab, look.roughness],
        [sr, sg, sb, look.underside],
    ];
    lanes.extend(corners.map(|[x, z, w]| [x as f32, z as f32, w as f32, 0.0]));
    let now_table = surface.now.cascade.as_ref();
    let from_table = (surface.from.as_ref()).and_then(|(from, _)| from.cascade.as_ref());
    lanes.push(table_at(now_table, 0, anchor));
    let row = now_table.map_or(0, |t| t.res);
    lanes.push(table_at(from_table, row, anchor));
    lanes.extend(detail_lanes(detail, anchor));
    let cycle = |v: f64| v.rem_euclid(FOAM_CYCLE) as f32;
    let gain = of_view.foam.map_or(0.0, |_| detail.fold_gain);
    lanes.push([
        cycle(anchor[0]),
        cycle(anchor[1]),
        cycle(surface.now.time_s),
        gain,
    ]);
    lanes.push(of_view.foam.unwrap_or_default());
    lanes.extend(streaks(surface, anchor));
    lanes.push(of_view.mask.unwrap_or_default());
    let feet = lanes.len();
    lanes.extend(of_view.feet.iter().flat_map(|foot| foot.lanes(anchor, 0)));
    lanes.resize(feet + 2 * MAX_FALLS, [0.0; 4]);
    debug_assert_eq!(lanes.len(), HEAD_VECS);
    for set in [now, from] {
        let padded = set
            .into_iter()
            .chain(std::iter::repeat(ShaderWave::default()))
            .take(MAX_WAVES);
        lanes.extend(padded.flat_map(|w| [w.phase, w.shape]));
    }
    lanes
        .iter()
        .flatten()
        .flat_map(|v| v.to_bits().to_le_bytes())
        .collect()
}

/// The CPU twin of the shader's surface function, `ocean_set` in `ocean_gpu.rs`.
#[cfg(test)]
pub(crate) mod twin {
    use super::*;

    /// The surface over a point: height over the set's level, unit normal, and the mean square
    /// slope of the waves that faded out.
    #[derive(Clone, Copy, Debug)]
    pub struct Point {
        pub height_m: f32,
        pub normal: Vec3,
        pub lost: f32,
    }

    /// `water_sin_cos`: the water kernel's polynomials.
    pub fn sin_cos(x: f32) -> [f32; 2] {
        let q = (x * std::f32::consts::FRAC_2_PI).round_ties_even();
        let r = (x - q * 1.570_312_5) - q * 4.838_268e-4;
        let r2 = r * r;
        let r4 = r2 * r2;
        let r6 = r4 * r2;
        let s = r + r
            * ((r2 * -1.666_666_7e-1 + r4 * 8.333_333e-3)
                + r6 * (r2 * 2.755_731_9e-6 - 1.984_127e-4));
        let c = 1.0
            + ((r2 * -0.5 + r4 * 4.166_666_6e-2)
                + r6 * ((r2 * 2.480_158_7e-5 - 1.388_888_9e-3) + r4 * -2.755_732e-7));
        match (q as i32) & 3 {
            0 => [s, c],
            1 => [c, -s],
            2 => [-s, -c],
            _ => [-c, s],
        }
    }

    /// The share of a wave left where neighbouring samples are `step` apart along it: all of it
    /// from 4 samples a wavelength, none at 2.
    pub fn kept(k: f32, step: f32) -> f32 {
        (std::f32::consts::PI / (k * step.max(1e-6)) - 1.0).clamp(0.0, 1.0)
    }

    /// `ocean_set` at `q` metres from the anchor, with neighbouring samples at `steps`.
    pub fn point(waves: &[ShaderWave], q: [f32; 2], steps: [[f32; 2]; 2]) -> Point {
        let along = |w: &ShaderWave, s: [f32; 2]| (w.shape[0] * s[0] + w.shape[1] * s[1]).abs();
        let set: Vec<(f32, f32)> = waves
            .iter()
            .map(|w| {
                let step = along(w, steps[0]).max(along(w, steps[1]));
                (
                    w.phase[2] + w.phase[0] * q[0] + w.phase[1] * q[1],
                    kept(w.phase[3], step),
                )
            })
            .collect();
        let mut d = [0.0f32; 2];
        for _ in 0..euc_env_water::NEWTON_STEPS {
            let (mut p, mut j) = ([0.0f32; 2], [0.0f32; 3]);
            for (w, (theta, keep)) in waves.iter().zip(&set) {
                let [s, c] = sin_cos(theta + w.phase[0] * d[0] + w.phase[1] * d[1]);
                let chop = w.shape[3] * keep;
                p[0] += chop * w.shape[0] * s;
                p[1] += chop * w.shape[1] * s;
                let kc = chop * w.phase[3] * c;
                j[0] += kc * w.shape[0] * w.shape[0];
                j[1] += kc * w.shape[0] * w.shape[1];
                j[2] += kc * w.shape[1] * w.shape[1];
            }
            let f = [d[0] - p[0], d[1] - p[1]];
            let (a, b, c) = (1.0 - j[0], -j[1], 1.0 - j[2]);
            let det = (a * c - b * b).max(1e-4);
            d = [
                d[0] - (c * f[0] - b * f[1]) / det,
                d[1] - (a * f[1] - b * f[0]) / det,
            ];
        }
        let (mut height, mut lost) = (0.0f32, 0.0f32);
        let (mut slope, mut j) = ([0.0f32; 2], [0.0f32; 3]);
        for (w, (theta, keep)) in waves.iter().zip(&set) {
            let [s, c] = sin_cos(theta + w.phase[0] * d[0] + w.phase[1] * d[1]);
            let amplitude = w.shape[2] * keep;
            height += amplitude * c;
            slope[0] += amplitude * w.phase[0] * s;
            slope[1] += amplitude * w.phase[1] * s;
            let kc = w.shape[3] * keep * w.phase[3] * c;
            j[0] += kc * w.shape[0] * w.shape[0];
            j[1] += kc * w.shape[0] * w.shape[1];
            j[2] += kc * w.shape[1] * w.shape[1];
            let steep = w.shape[2] * w.phase[3];
            lost += 0.5 * steep * steep * (1.0 - keep * keep);
        }
        let tx = Vec3::new(1.0 - j[0], -slope[0], -j[1]);
        let tz = Vec3::new(-j[1], -slope[1], 1.0 - j[2]);
        Point {
            height_m: height,
            normal: tz.cross(tx).normalize_or_zero(),
            lost,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_env_water::{
        GerstnerWave, OceanSettings, OceanWind, WaterBody, WaterBodyId, WaterQuery, WaterShape,
        WaterWorld,
    };
    use euc_math::{Rng, StreamId, Vec2};
    use euc_renderer::ViewId;

    fn sea(speed_mps: f32) -> WaterWorld {
        let wind = OceanWind {
            direction: Vec2::new(0.8, 0.6),
            speed_mps,
        };
        let mut world = WaterWorld::new(60).unwrap();
        world
            .set_ocean(OceanSettings::wind_sea(2.0, 5, wind), 0, 0)
            .unwrap();
        world
            .insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))
            .unwrap();
        world
    }

    /// The foam's pattern stays where it is on the water as the anchor moves, far out too, and lies the
    /// way each sea's wind blows. On a sea without a wind it stays as the last one left it.
    #[test]
    fn foam_lies_along_the_wind() {
        let mut turning = sea(10.0).ocean_surface(4_321, 0.0).unwrap();
        let [now, from] = streaks(&turning, [0.0; 2]);
        assert_eq!([now, from], [[0.8, 0.6, 0.0, 0.0]; 2]);
        let place = |anchor: [f64; 2], point: [f64; 2]| {
            let [s, _] = streaks(&turning, anchor).map(|s| s.map(f64::from));
            let q = [point[0] - anchor[0], point[1] - anchor[1]];
            let along = (q[0] * s[0] + q[1] * s[1]) / STREAK + s[2];
            [along, q[1] * s[0] - q[0] * s[1] + s[3]]
        };
        for far in [[0.0, 0.0], [90_000.0, -64_000.0]] {
            let point = [far[0] + 12.5, far[1] - 31.0];
            let a = place(far, point);
            let b = place([far[0] + 40.0, far[1] + 8.0], point);
            for (a, b) in a.into_iter().zip(b) {
                let off = (a - b).rem_euclid(FOAM_CYCLE);
                assert!(off.min(FOAM_CYCLE - off) < 1e-4, "{a} {b}");
            }
        }
        let mut old = turning.now.clone();
        if let Some(wind_sea) = &mut old.wind_sea {
            wind_sea.wind.direction = Vec2::new(0.0, -1.0);
        }
        turning.from = Some((old, 0.5));
        let ways = |s: &OceanSurface| streaks(s, [0.0; 2]).map(|s| [s[0], s[1]]);
        assert_eq!(ways(&turning), [[0.8, 0.6], [0.0, -1.0]]);
        turning.now.wind_sea = None;
        assert_eq!(ways(&turning), [[0.0, -1.0]; 2]);
    }

    #[test]
    fn the_twin_is_the_queried_sea_and_90_km_out_too() {
        let world = sea(10.0);
        let tick = 4_321;
        let surface = world.ocean_surface(tick, 0.0).unwrap();
        let bound: f32 =
            1e-3 * (1.0 + surface.now.waves.iter().map(|w| w.amplitude_m).sum::<f32>());
        let mut rng = Rng::stream(1, StreamId::from_name("env07.twin"));
        for eye in [[3.5, -7.25], [90_000.3, -64_000.9]] {
            let eye = WorldPos(DVec3::new(eye[0], 5.0, eye[1]));
            let anchor = anchor(eye);
            let waves = waves_at(&surface.now, anchor);
            let mut worst = [0.0f32; 2];
            for _ in 0..2_000 {
                let q = [0, 1].map(|_| (rng.f32() - 0.5) * 2_000.0);
                let twin = twin::point(&waves, q, [[0.0; 2]; 2]);
                let at = DVec3::new(
                    anchor[0] + f64::from(q[0]),
                    0.0,
                    anchor[1] + f64::from(q[1]),
                );
                let want = world.sample(WorldPos(at), tick).unwrap();
                let height = want.surface_height_m - surface.now.sea_level_m;
                worst[0] = worst[0].max((f64::from(twin.height_m) - height).abs() as f32);
                worst[1] = worst[1].max((twin.normal - want.normal).length());
                assert_eq!(twin.lost, 0.0);
            }
            println!("twin: height {} m, normal {}", worst[0], worst[1]);
            assert!(worst[0] <= bound && worst[1] <= 1e-3, "{worst:?}");
        }
    }

    #[test]
    fn a_wave_fades_from_four_samples_to_two_and_its_slope_is_kept() {
        let wave = GerstnerWave {
            direction: Vec2::X,
            wavelength_m: 8.0,
            amplitude_m: 0.2,
            chop_m: 0.0,
            phase_rad: 0.0,
        };
        let state = OceanWaveState {
            sea_level_m: 0.0,
            waves: vec![wave],
            time_s: 0.0,
            cascade: None,
            wind_sea: None,
        };
        let waves = waves_at(&state, [0.0; 2]);
        let slope = 0.5 * (0.2 * std::f32::consts::TAU / 8.0f32).powi(2);
        // Steps along the wave, at its crest: what is left of its height, and of its slope.
        for (step, keep) in [(1.0, 1.0f32), (2.0, 1.0), (8.0 / 3.0, 0.5), (4.0, 0.0)] {
            let p = twin::point(&waves, [0.0; 2], [[0.0, 9.0], [step, 0.0]]);
            assert!((p.height_m - 0.2 * keep).abs() < 1e-6, "{step}: {p:?}");
            assert!((p.lost - slope * (1.0 - keep * keep)).abs() < 1e-6);
        }
    }

    #[test]
    fn the_look_and_the_sea_are_checked() {
        let odd = OceanLook {
            absorption_per_m: [f32::NAN, -1.0, 0.5],
            scattering_per_m: [f32::INFINITY, 0.1, 0.0],
            roughness: f32::NAN,
            underside: f32::NAN,
        };
        let clean = odd.cleaned();
        assert_eq!(clean.absorption_per_m, [0.0, 0.0, 0.5]);
        assert_eq!(clean.scattering_per_m, [0.0, 0.1, 0.0]);
        assert_eq!(clean.roughness, 0.02);
        assert_eq!(OceanLook::default().cleaned(), OceanLook::default());

        let good = sea(10.0).ocean_surface(0, 0.0).unwrap();
        assert!(drawable(&good));
        let broken: [fn(&mut OceanSurface); 5] = [
            |s| s.now.sea_level_m = f64::NAN,
            |s| s.now.time_s = f64::INFINITY,
            |s| s.now.waves[3].amplitude_m = f32::NAN,
            |s| s.now.waves[0].wavelength_m = 0.0,
            |s| s.from = Some((s.now.clone(), f64::NAN)),
        ];
        for spoil in broken {
            let mut bad = good.clone();
            spoil(&mut bad);
            assert!(!drawable(&bad), "{bad:?}");
        }
    }

    /// Every point of the sea's slab that a view shows is over the grid, from any eye.
    #[test]
    fn the_grid_covers_what_the_view_shows() {
        let mut rng = Rng::stream(3, StreamId::from_name("env07.grid"));
        let mut seen = 0;
        for case in 0..400 {
            let mut unit = || f64::from(rng.f32());
            let reach = 4.0 * unit();
            let (low, high) = (10.0 - reach, 10.0 + reach);
            let y = 10.0 + (unit() - 0.4) * [3.0, 30.0, 3_000.0][case % 3];
            let eye = WorldPos(DVec3::new(unit() * 1e4, y, -unit() * 1e4));
            let toward = DVec3::new(unit() - 0.5, 1.6 * (unit() - 0.7), unit() - 0.5);
            let target = WorldPos(DVec3::new(
                eye.0.x + toward.x,
                eye.0.y + toward.y,
                eye.0.z + toward.z,
            ));
            let fov = 0.5 + 1.2 * unit() as f32;
            let mut view = View::perspective(ViewId(0), eye, fov, 160, 90 + (case as u32 % 4) * 60);
            view = view.looking_at(target);
            let anchor = anchor(eye);
            let corners = grid(&view, low, high, anchor);
            if let Some(corners) = &corners {
                assert!(corners.iter().all(|c| c[2] > 0.0), "{corners:?}");
            }
            let (tan_y, aspect) = ((f64::from(fov) * 0.5).tan(), f64::from(view.aspect()));
            for _ in 0..200 {
                // A point of the view at a depth from 0.2 m to 40 km.
                let depth = 0.2 * 200_000.0f64.powf(unit());
                let (sx, sy) = (2.0 * unit() - 1.0, 2.0 * unit() - 1.0);
                let local = Vec3::new((sx * tan_y * aspect) as f32, (sy * tan_y) as f32, -1.0);
                let ray = view.rotation.rotate(local);
                let at = [ray.x, ray.y, ray.z].map(|v| f64::from(v) * depth);
                if !(low..=high).contains(&(eye.0.y + at[1])) {
                    continue;
                }
                seen += 1;
                let corners = corners.expect("the sea is in view");
                let q = [eye.0.x + at[0] - anchor[0], eye.0.z + at[2] - anchor[1]];
                // Undo the bilinear map: linear in the two shares once multiplied out.
                let d = |i: usize, a: usize| {
                    let from = |c: [f64; 3]| c[a] - q[a] * c[2];
                    from(corners[i]) - from(corners[0])
                };
                let c = [0, 1].map(|a| q[a] * corners[0][2] - corners[0][a]);
                let det = d(1, 0) * d(2, 1) - d(2, 0) * d(1, 1);
                let u = (c[0] * d(2, 1) - d(2, 0) * c[1]) / det;
                let v = (d(1, 0) * c[1] - c[0] * d(1, 1)) / det;
                assert!(
                    (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v),
                    "case {case}: {u}, {v} at {at:?} from {eye:?}"
                );
            }
        }
        assert!(seen > 2_000, "{seen}");
    }
}
