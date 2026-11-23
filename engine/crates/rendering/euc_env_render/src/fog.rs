//! Volumetric fog and dust (ENV-05): the participating media the froxel volume holds, the
//! froxel grid's maths, and the CPU twin of each GPU pass.
//!
//! A medium sample is the one materials' volume domain uses (MAT-16): extinction per metre
//! (`density`), single-scattering albedo and light given off per metre. The integration step
//! is MAT-16's exact step for a medium constant over the step, `(S − S·T) / σ`, so ENV-15 can
//! evaluate Volume materials in the same sums.
//!
//! Positions are world positions here; the GPU passes see them relative to the GPU scene's
//! origin, with the height layer and the noise lattice handed over in `f64` first, so an
//! origin shift changes nothing.

use std::f32::consts::PI;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_weather::{WeatherKind, WeatherState};

const DZERO: DVec3 = DVec3::new(0.0, 0.0, 0.0);

fn finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn abs3(v: Vec3) -> Vec3 {
    Vec3::new(v.x.abs(), v.y.abs(), v.z.abs())
}

/// `(p + offset) / cell`, in `f64`.
fn lattice(p: WorldPos, offset: DVec3, cell: f64) -> DVec3 {
    DVec3::new(
        (p.0.x + offset.x) / cell,
        (p.0.y + offset.y) / cell,
        (p.0.z + offset.z) / cell,
    )
}

/// Pixels on a side of a froxel's tile.
pub const FOG_TILE_PX: u32 = 16;
/// Most [`FogVolume`]s a view's light pass reads; later ones are left out.
pub const MAX_FOG_VOLUMES: usize = 64;
/// Lattice cells along each axis before the detail noise repeats (a power of two).
pub const FOG_NOISE_PERIOD: u32 = 64;
/// Extinction per metre of weather fog at `fog_density` 1: 50 m visibility by Koschmieder's
/// 2% contrast threshold (3.912 / V).
pub const FOG_EXTINCTION_AT_FULL: f32 = 3.912 / 50.0;
/// Below this density a step is empty of extinction (materials' `VOLUME_MIN_DENSITY`).
pub const MIN_DENSITY: f32 = 1e-6;

/// The medium everywhere: a height layer with detail noise that drifts on the wind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogMedia {
    /// Extinction per metre at and below `base_y_m`.
    pub density: f32,
    /// World height under which the layer is at full density.
    pub base_y_m: f64,
    /// Above `base_y_m` the density falls off as `exp(-(y - base) / scale_height_m)`.
    pub scale_height_m: f32,
    /// Single-scattering albedo.
    pub albedo: [f32; 3],
    /// Henyey-Greenstein anisotropy of directional and local light, -0.9 to 0.9.
    pub anisotropy: f32,
    /// Share of the density the value noise modulates: 0 is smooth, 1 is from nothing to
    /// twice the mean.
    pub noise: f32,
    /// The noise lattice's cell in metres.
    pub noise_cell_m: f32,
    /// Where the noise has drifted to: the wind times game time.
    pub noise_offset_m: DVec3,
}

impl FogMedia {
    /// No medium at all.
    pub const NONE: FogMedia = FogMedia {
        density: 0.0,
        base_y_m: 0.0,
        scale_height_m: 100.0,
        albedo: [0.9; 3],
        anisotropy: 0.5,
        noise: 0.0,
        noise_cell_m: 32.0,
        noise_offset_m: DZERO,
    };

    /// The weather's fog or dust over ground at `ground_y_m`: `fog_density` 1 is 50 m
    /// visibility ([`FOG_EXTINCTION_AT_FULL`]). Fog is white water droplets in a shallow
    /// layer; a sandstorm's is tan dust in a deeper, lumpier one. The noise drifts with
    /// `wind_m_s` (the wind at the camera, from `WindField::sample`) over `t_game_s`.
    pub fn from_weather(
        weather: &WeatherState,
        ground_y_m: f64,
        wind_m_s: Vec3,
        t_game_s: f64,
    ) -> Self {
        let w = weather.cleaned();
        let density = w.fog_density.clamp(0.0, 1.0) * FOG_EXTINCTION_AT_FULL;
        let wind = if finite3(wind_m_s) {
            wind_m_s
        } else {
            Vec3::ZERO
        };
        let t = if t_game_s.is_finite() { t_game_s } else { 0.0 };
        let drift = DVec3::new(
            f64::from(wind.x) * t,
            f64::from(wind.y) * t,
            f64::from(wind.z) * t,
        );
        let base = FogMedia {
            density,
            base_y_m: if ground_y_m.is_finite() {
                ground_y_m
            } else {
                0.0
            },
            noise_offset_m: drift,
            ..FogMedia::NONE
        };
        if w.kind == WeatherKind::Sandstorm {
            FogMedia {
                scale_height_m: 400.0,
                albedo: [0.8, 0.62, 0.45],
                anisotropy: 0.5,
                noise: 0.6,
                noise_cell_m: 24.0,
                ..base
            }
        } else {
            FogMedia {
                scale_height_m: 60.0,
                albedo: [0.97; 3],
                anisotropy: 0.6,
                noise: 0.3,
                noise_cell_m: 40.0,
                ..base
            }
        }
    }

    /// Values in range: densities and lengths at least 0 (cells at least 1 cm), albedo 0 to
    /// 1, anisotropy within ±0.9, noise 0 to 1; non-finite values fall back to `NONE`'s.
    pub fn cleaned(&self) -> Self {
        let n = FogMedia::NONE;
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        let off = self.noise_offset_m;
        FogMedia {
            density: fin(self.density, 0.0).max(0.0),
            base_y_m: if self.base_y_m.is_finite() {
                self.base_y_m
            } else {
                0.0
            },
            scale_height_m: fin(self.scale_height_m, n.scale_height_m).max(0.01),
            albedo: self.albedo.map(|c| fin(c, 0.9).clamp(0.0, 1.0)),
            anisotropy: fin(self.anisotropy, n.anisotropy).clamp(-0.9, 0.9),
            noise: fin(self.noise, 0.0).clamp(0.0, 1.0),
            noise_cell_m: fin(self.noise_cell_m, n.noise_cell_m).max(0.01),
            noise_offset_m: if off.x.is_finite() && off.y.is_finite() && off.z.is_finite() {
                off
            } else {
                DZERO
            },
        }
    }

    /// Extinction per metre at `p`.
    pub fn extinction_at(&self, p: WorldPos) -> f32 {
        let m = self.cleaned();
        if m.density <= 0.0 {
            return 0.0;
        }
        let above = ((p.0.y - m.base_y_m) as f32).max(0.0);
        let layer = m.density * (-above / m.scale_height_m).exp();
        layer * noise_factor(&m, noise_coord(&m, p))
    }

    /// The noise lattice coordinate of the GPU scene's `origin`, reduced to one period, as the
    /// light pass takes it: a point `p` relative to `origin` is at `p / cell + this`.
    pub fn noise_origin(&self, origin: WorldPos) -> Vec3 {
        let m = self.cleaned();
        let cell = f64::from(m.noise_cell_m);
        let period = f64::from(FOG_NOISE_PERIOD);
        let q = lattice(origin, m.noise_offset_m, cell);
        Vec3::new(
            q.x.rem_euclid(period) as f32,
            q.y.rem_euclid(period) as f32,
            q.z.rem_euclid(period) as f32,
        )
    }
}

impl Default for FogMedia {
    /// A light ground haze: 0.005 per metre (about 800 m visibility) under y = 0, thinning
    /// over 50 m.
    fn default() -> Self {
        FogMedia {
            density: 0.005,
            scale_height_m: 50.0,
            ..FogMedia::NONE
        }
    }
}

/// The noise lattice coordinate of `p`, reduced to one period in `f64`.
fn noise_coord(m: &FogMedia, p: WorldPos) -> Vec3 {
    let cell = f64::from(m.noise_cell_m);
    let period = f64::from(FOG_NOISE_PERIOD);
    let q = lattice(p, m.noise_offset_m, cell);
    Vec3::new(
        q.x.rem_euclid(period) as f32,
        q.y.rem_euclid(period) as f32,
        q.z.rem_euclid(period) as f32,
    )
}

/// The density factor the noise gives at lattice coordinate `q`: `1 + noise × (2n − 1)`.
fn noise_factor(m: &FogMedia, q: Vec3) -> f32 {
    if m.noise <= 0.0 {
        return 1.0;
    }
    1.0 + m.noise * (2.0 * value_noise(q) - 1.0)
}

/// A lattice value in `[0, 1)`, the same integer hash as `fog_hash` in the light pass.
pub fn lattice_value(x: i32, y: i32, z: i32) -> f32 {
    let mask = FOG_NOISE_PERIOD - 1;
    let (x, y, z) = (x as u32 & mask, y as u32 & mask, z as u32 & mask);
    let mut h = x
        .wrapping_mul(0x8da6_b343)
        .wrapping_add(y.wrapping_mul(0xd816_3841))
        .wrapping_add(z.wrapping_mul(0xcb1a_b31f));
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h >> 8) as f32 / 16_777_216.0
}

/// Value noise at lattice coordinate `q`: the eight corner values blended with a smoothstep.
pub fn value_noise(q: Vec3) -> f32 {
    let f = Vec3::new(q.x.floor(), q.y.floor(), q.z.floor());
    let t = q - f;

    let s = |v: f32| v * v * (3.0 - 2.0 * v);
    let (sx, sy, sz) = (s(t.x), s(t.y), s(t.z));
    let (x, y, z) = (f.x as i32, f.y as i32, f.z as i32);
    let mut out = 0.0;
    for corner in 0..8 {
        let (dx, dy, dz) = (corner & 1, (corner >> 1) & 1, (corner >> 2) & 1);
        let w = (if dx == 1 { sx } else { 1.0 - sx })
            * (if dy == 1 { sy } else { 1.0 - sy })
            * (if dz == 1 { sz } else { 1.0 - sz });
        out += w * lattice_value(x + dx, y + dy, z + dz);
    }
    out
}

/// The shape of a [`FogVolume`], axis-aligned about its centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FogShape {
    Box { half_extents: Vec3 },
    Sphere { radius: f32 },
}

/// Local media: a tunnel's haze, a swamp, a smoke-filled room. Its medium is added to the
/// global one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogVolume {
    pub centre: WorldPos,
    pub shape: FogShape,
    /// Extinction per metre at full density.
    pub extinction_per_m: f32,
    pub albedo: [f32; 3],
    /// Radiance given off per metre at full density.
    pub emission: [f32; 3],
    /// The density ramps from 0 at the surface to full this far inside (0: full at once).
    pub falloff_m: f32,
}

impl FogVolume {
    /// How far inside the shape `local` (relative to the centre) is; negative outside.
    pub fn depth_inside(&self, local: Vec3) -> f32 {
        match self.shape {
            FogShape::Box { half_extents } => {
                let h = abs3(half_extents);
                (h.x - local.x.abs())
                    .min(h.y - local.y.abs())
                    .min(h.z - local.z.abs())
            }
            FogShape::Sphere { radius } => radius.abs() - local.length(),
        }
    }

    /// The share of full density at `local`: 0 outside, ramping over `falloff_m` inside.
    pub fn weight(&self, local: Vec3) -> f32 {
        let d = self.depth_inside(local);
        if !d.is_finite() || d <= 0.0 {
            return 0.0;
        }
        if self.falloff_m > 0.0 {
            (d / self.falloff_m).min(1.0)
        } else {
            1.0
        }
    }

    /// The volume's bounding sphere radius.
    pub fn radius(&self) -> f32 {
        match self.shape {
            FogShape::Box { half_extents } => abs3(half_extents).length(),
            FogShape::Sphere { radius } => radius.abs(),
        }
    }
}

/// What the medium is at one point: materials' `volume::twin::Medium`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Medium {
    /// Extinction per metre.
    pub density: f32,
    /// Single-scattering albedo.
    pub albedo: [f32; 3],
    /// Radiance given off per metre.
    pub emission: [f32; 3],
}

/// The medium at `p`: the global layer plus every volume, extinctions summed, albedo weighted
/// by extinction, emission summed.
pub fn medium_at(media: &FogMedia, volumes: &[FogVolume], p: WorldPos) -> Medium {
    let m = media.cleaned();
    let global = m.extinction_at(p);
    let mut density = global;
    let mut scatter = m.albedo.map(|a| a * global);
    let mut emission = [0.0f32; 3];
    for v in volumes.iter().take(MAX_FOG_VOLUMES) {
        let local = p.relative_to(v.centre);
        let w = v.weight(local);
        if w <= 0.0 {
            continue;
        }
        let sigma = v.extinction_per_m.max(0.0) * w;
        density += sigma;
        for i in 0..3 {
            scatter[i] += v.albedo[i].clamp(0.0, 1.0) * sigma;
            emission[i] += v.emission[i].max(0.0) * w;
        }
    }
    let albedo = if density > MIN_DENSITY {
        scatter.map(|s| (s / density).clamp(0.0, 1.0))
    } else {
        m.albedo
    };
    Medium {
        density,
        albedo,
        emission,
    }
}

/// The Henyey-Greenstein phase function for the angle between the light's travel and the
/// way it scatters, per steradian.
pub fn henyey_greenstein(cos_theta: f32, g: f32) -> f32 {
    let g = g.clamp(-0.99, 0.99);
    let denom = (1.0 + g * g - 2.0 * g * cos_theta.clamp(-1.0, 1.0)).max(1e-6);
    (1.0 - g * g) / (4.0 * PI * denom * denom.sqrt())
}

/// A froxel's light: the radiance it scatters toward the eye per metre (with its emission)
/// and its extinction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FogPoint {
    pub scattering: [f32; 3],
    pub extinction: f32,
}

/// The CPU twin of `env.fog_light` for a froxel without shadows, probes or local lights:
/// `sun` is the direction the light travels and its colour times illuminance; `ambient` the
/// mean radiance around the point; `to_eye` the unit direction from the point to the eye.
pub fn lit_point(
    medium: &Medium,
    sun: Option<(Vec3, [f32; 3])>,
    ambient: [f32; 3],
    g: f32,
    to_eye: Vec3,
) -> FogPoint {
    let phase = sun.map(|(travel, _)| henyey_greenstein(travel.dot(to_eye), g));
    let mut scattering = [0.0f32; 3];
    for (i, out) in scattering.iter_mut().enumerate() {
        let direct = match (sun, phase) {
            (Some((_, color)), Some(p)) => color[i] * p,
            _ => 0.0,
        };
        *out = medium.albedo[i] * medium.density * (direct + ambient[i]) + medium.emission[i];
    }
    FogPoint {
        scattering,
        extinction: medium.density,
    }
}

/// The CPU twin of `env.fog_integrate` along one column: front to back, each slice's step
/// integrated exactly for a medium constant over it. Returns the in-scattered light and the
/// transmittance from the eye to the far side of every slice.
pub fn integrate_column(points: &[FogPoint], steps_m: &[f32]) -> Vec<([f32; 3], f32)> {
    let mut radiance = [0.0f32; 3];
    let mut transmittance = 1.0f32;
    points
        .iter()
        .zip(steps_m)
        .map(|(point, &step)| {
            let step = step.max(0.0);
            let sigma = point.extinction.max(0.0);
            let t = (-sigma * step).exp();
            for (i, r) in radiance.iter_mut().enumerate() {
                let s = point.scattering[i];
                let through = if sigma > MIN_DENSITY {
                    (s - s * t) / sigma
                } else {
                    s * step
                };
                *r += transmittance * through;
            }
            transmittance *= t;
            (radiance, transmittance)
        })
        .collect()
}

/// The froxel grid of one view: [`FOG_TILE_PX`] tiles across the render, `slices` slices of
/// view depth out to `far_m`, spaced on the square of the depth (as the aerial-perspective
/// volume's are), so slice `s` starts at `far · (s / slices)²`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FroxelGrid {
    pub size: [u32; 3],
    pub far_m: f32,
}

impl FroxelGrid {
    pub fn for_view(width: u32, height: u32, slices: u32, far_m: f32) -> Self {
        Self {
            size: [
                width.max(1).div_ceil(FOG_TILE_PX),
                height.max(1).div_ceil(FOG_TILE_PX),
                slices.max(1),
            ],
            far_m: if far_m.is_finite() {
                far_m.max(1.0)
            } else {
                2_000.0
            },
        }
    }

    /// The view depth at slice coordinate `s` (0 at the eye, `size[2]` at `far_m`).
    pub fn slice_depth(&self, s: f32) -> f32 {
        let u = s / self.size[2] as f32;
        self.far_m * u * u
    }

    /// The slice coordinate of `view_depth`; beyond `far_m` it passes `size[2]`.
    pub fn slice_of(&self, view_depth: f32) -> f32 {
        self.size[2] as f32 * (view_depth.max(0.0) / self.far_m).sqrt()
    }

    /// Froxels in the grid.
    pub fn froxels(&self) -> u64 {
        self.size.iter().map(|&s| u64::from(s)).product()
    }

    /// The pixel at the centre of tile `(x, y)`, clamped into a `width` × `height` render.
    pub fn tile_centre(&self, x: u32, y: u32, width: u32, height: u32) -> [f32; 2] {
        let c = |i: u32, n: u32| ((i as f32 + 0.5) * FOG_TILE_PX as f32).min(n.max(1) as f32 - 0.5);
        [c(x, width), c(y, height)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    #[test]
    fn the_slice_mapping_round_trips() {
        let g = FroxelGrid::for_view(1280, 720, 64, 2_000.0);
        assert_eq!(g.size, [80, 45, 64]);
        assert_eq!(g.slice_depth(0.0), 0.0);
        assert!((g.slice_depth(64.0) - 2_000.0).abs() < 1e-3);
        for s in [0.5f32, 3.0, 17.25, 40.0, 63.9] {
            assert!((g.slice_of(g.slice_depth(s)) - s).abs() < 1e-4, "{s}");
        }
        // Square spacing: the first slice is under half a metre, the last about 62 m deep.
        assert!(g.slice_depth(1.0) < 0.5);
        assert!((g.slice_depth(64.0) - g.slice_depth(63.0) - 62.0).abs() < 0.5);
        let odd = FroxelGrid::for_view(65, 1, 16, 100.0);
        assert_eq!(odd.size, [5, 1, 16]);
        assert_eq!(odd.tile_centre(4, 0, 65, 1), [64.5, 0.5]);
    }

    #[test]
    fn a_layer_thins_with_height_and_volumes_add_their_medium() {
        let media = FogMedia {
            density: 0.02,
            base_y_m: 10.0,
            scale_height_m: 20.0,
            ..FogMedia::NONE
        };
        assert!((media.extinction_at(at(5.0, -3.0, 0.0)) - 0.02).abs() < 1e-7);
        assert!((media.extinction_at(at(5.0, 10.0, 0.0)) - 0.02).abs() < 1e-7);
        let up = media.extinction_at(at(5.0, 30.0, 0.0));
        assert!((up - 0.02 * (-1.0f32).exp()).abs() < 1e-7);

        let room = FogVolume {
            centre: at(0.0, 100.0, 0.0),
            shape: FogShape::Box {
                half_extents: Vec3::new(4.0, 2.0, 4.0),
            },
            extinction_per_m: 0.5,
            albedo: [1.0, 0.0, 0.0],
            emission: [0.0, 0.0, 2.0],
            falloff_m: 1.0,
        };
        let ball = FogVolume {
            centre: at(0.0, 100.0, 0.0),
            shape: FogShape::Sphere { radius: 3.0 },
            extinction_per_m: 0.5,
            albedo: [0.0, 1.0, 0.0],
            emission: [0.0; 3],
            falloff_m: 0.0,
        };
        // Outside both, and above the layer: almost nothing.
        let far = medium_at(&media, &[room, ball], at(50.0, 100.0, 0.0));
        assert!(far.density < 1e-3 && far.emission == [0.0; 3]);
        // Half a metre inside the box's top face: half its density.
        let edge = medium_at(&FogMedia::NONE, &[room], at(0.0, 101.5, 0.0));
        assert!((edge.density - 0.25).abs() < 1e-6);
        assert!((edge.emission[2] - 1.0).abs() < 1e-6);
        // At the centre both volumes: summed density, albedo by extinction.
        let mid = medium_at(&FogMedia::NONE, &[room, ball], at(0.0, 100.0, 0.0));
        assert!((mid.density - 1.0).abs() < 1e-6);
        assert!((mid.albedo[0] - 0.5).abs() < 1e-6 && (mid.albedo[1] - 0.5).abs() < 1e-6);
        assert_eq!(room.radius(), Vec3::new(4.0, 2.0, 4.0).length());
    }

    #[test]
    fn noise_stays_within_its_share_and_drifts_with_the_offset() {
        let media = FogMedia {
            density: 1.0,
            scale_height_m: 1e6,
            noise: 0.4,
            noise_cell_m: 2.0,
            ..FogMedia::NONE
        };
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        let mut sum = 0.0;
        let n = 4_000;
        for i in 0..n {
            let p = at(i as f64 * 0.731, -5.0 - (i % 7) as f64, i as f64 * 0.377);
            let e = media.extinction_at(p);
            lo = lo.min(e);
            hi = hi.max(e);
            sum += e;
        }
        assert!(lo >= 0.6 - 1e-6 && hi <= 1.4 + 1e-6, "{lo} {hi}");
        assert!(hi - lo > 0.4, "{lo} {hi}");
        assert!(
            (sum / n as f32 - 1.0).abs() < 0.05,
            "mean {}",
            sum / n as f32
        );
        // Drifting by the offset moves the pattern with it.
        let moved = FogMedia {
            noise_offset_m: DVec3::new(7.0, 0.0, -3.0),
            ..media
        };
        let p = at(1.3, -2.0, 4.1);
        let q = at(1.3 + 7.0, -2.0, 4.1 - 3.0);
        assert!((moved.extinction_at(p) - media.extinction_at(q)).abs() < 1e-5);
        // The lattice origin handed to the GPU: p relative to an origin, plus it.
        let origin = at(100_000.25, 0.0, -73_000.5);
        let q0 = moved.noise_origin(origin);
        let rel = p.relative_to(origin) * (1.0 / moved.noise_cell_m) + q0;
        let direct = noise_coord(&moved.cleaned(), p);
        let wrap = |a: f32, b: f32| {
            let d = (a - b).rem_euclid(FOG_NOISE_PERIOD as f32);
            d.min(FOG_NOISE_PERIOD as f32 - d)
        };
        assert!(wrap(rel.x, direct.x) < 1e-3 && wrap(rel.z, direct.z) < 1e-3);
        // The period wraps.
        let period = FOG_NOISE_PERIOD as f32;
        let a = value_noise(Vec3::new(1.25, 2.5, 3.75));
        let b = value_noise(Vec3::new(1.25 + period, 2.5, 3.75 - period));
        assert!((a - b).abs() < 1e-6);
    }

    #[test]
    fn henyey_greenstein_integrates_to_one() {
        for g in [-0.6f32, 0.0, 0.3, 0.8] {
            let n = 20_000;
            let mut sum = 0.0f64;
            for i in 0..n {
                let mu = -1.0 + (i as f64 + 0.5) * 2.0 / n as f64;
                sum += f64::from(henyey_greenstein(mu as f32, g)) * 2.0 / n as f64;
            }
            let total = sum * 2.0 * std::f64::consts::PI;
            assert!((total - 1.0).abs() < 2e-3, "{g}: {total}");
        }
        assert!(henyey_greenstein(1.0, 0.6) > henyey_greenstein(-1.0, 0.6));
    }

    #[test]
    fn a_uniform_medium_is_the_closed_form_in_any_number_of_slices() {
        let medium = Medium {
            density: 0.05,
            albedo: [0.8, 0.5, 0.2],
            emission: [0.0; 3],
        };
        let ambient = [3.0, 2.0, 1.0];
        let point = lit_point(&medium, None, ambient, 0.5, Vec3::Y);
        let d = 60.0f32;
        let t = (-0.05f32 * d).exp();
        for slices in [1usize, 5, 64] {
            let points = vec![point; slices];
            let steps = vec![d / slices as f32; slices];
            let out = integrate_column(&points, &steps);
            let (radiance, transmittance) = *out.last().unwrap();
            assert!((transmittance - t).abs() < 1e-5, "{slices}");
            for i in 0..3 {
                let want = medium.albedo[i] * ambient[i] * (1.0 - t);
                assert!(
                    (radiance[i] - want).abs() < 1e-4 * want.max(1.0),
                    "{slices} {i}"
                );
            }
        }
        // The sun's light by the phase function, and emission alone.
        let sun = lit_point(
            &medium,
            Some((Vec3::new(0.0, -1.0, 0.0), [10.0; 3])),
            [0.0; 3],
            0.0,
            Vec3::X,
        );
        let iso = 1.0 / (4.0 * PI);
        assert!((sun.scattering[0] - 0.8 * 0.05 * 10.0 * iso).abs() < 1e-6);
        let glow = Medium {
            density: 0.0,
            albedo: [0.0; 3],
            emission: [0.5, 0.0, 0.0],
        };
        let out = integrate_column(&[lit_point(&glow, None, [0.0; 3], 0.0, Vec3::Y)], &[4.0]);
        assert_eq!(out[0], ([2.0, 0.0, 0.0], 1.0));
    }

    #[test]
    fn weather_maps_to_fog_or_dust() {
        let clear = WeatherState::of_kind(WeatherKind::Clear, 1.0, 20.0, 0.4);
        let m = FogMedia::from_weather(&clear, 0.0, Vec3::ZERO, 0.0);
        assert_eq!(m.density, 0.0);
        let mut fog = WeatherState::of_kind(WeatherKind::Fog, 1.0, 10.0, 0.9);
        fog.fog_density = 1.0;
        let m = FogMedia::from_weather(&fog, 12.0, Vec3::new(2.0, 0.0, 0.0), 10.0);
        assert!((3.912 / m.density - 50.0).abs() < 1e-3);
        assert_eq!(m.base_y_m, 12.0);
        assert_eq!(m.noise_offset_m, DVec3::new(20.0, 0.0, 0.0));
        assert!(m.albedo.iter().all(|&a| a > 0.9));
        let sand = WeatherState::of_kind(WeatherKind::Sandstorm, 1.0, 30.0, 0.2);
        let d = FogMedia::from_weather(&sand, 0.0, Vec3::ZERO, f64::NAN);
        assert!(d.density > 0.05 && d.albedo[0] > d.albedo[2] + 0.2);
        assert!(d.scale_height_m > m.scale_height_m && d.noise > m.noise);
        assert_eq!(d.noise_offset_m, DZERO);
        let bad = FogMedia {
            density: f32::NAN,
            anisotropy: 5.0,
            albedo: [2.0, -1.0, f32::INFINITY],
            ..FogMedia::NONE
        }
        .cleaned();
        assert_eq!(bad.density, 0.0);
        assert_eq!(bad.anisotropy, 0.9);
        assert_eq!(bad.albedo, [1.0, 0.0, 0.9]);
    }
}
