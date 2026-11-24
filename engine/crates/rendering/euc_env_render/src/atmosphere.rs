//! The physically based atmosphere on the CPU (ENV-03): Hillaire's "A Scalable and Production
//! Ready Sky and Atmosphere Rendering Technique" (EGSR 2020).
//!
//! Everything here is the CPU reference of a GPU pass in [`crate::EnvironmentFeature`]: the
//! transmittance and multi-scattering tables ([`AtmosphereLuts`]), the sky-view raymarch
//! ([`sky_luminance`]), the aerial-perspective march ([`aerial_perspective`]) and what the sky
//! pass writes for a sky pixel ([`atmosphere_radiance`]). The WGSL in `atmosphere_gpu.rs`
//! mirrors these functions; here the geometry runs in `f64`, so the reference is the more exact
//! of the two.
//!
//! Units: distances in kilometres, coefficients per kilometre, illuminance in lux and luminance
//! in nits. No exposure is applied anywhere. The planet's centre is straight below the eye and
//! world +Y is up, as for [`euc_weather::CelestialState`]'s directions.

// Loops over the three colour channels index several arrays at once.
#![allow(clippy::needless_range_loop)]

use euc_math::Vec3;
use euc_weather::{CelestialState, WeatherState};

use crate::sky::SUN_DISC_MAX_NITS;

/// Size of the transmittance table: the cosine of the zenith angle by altitude.
pub const TRANSMITTANCE_LUT_SIZE: [u32; 2] = [256, 64];
/// Size of the multi-scattering table: the light's zenith cosine by altitude.
pub const MULTI_SCATTER_LUT_SIZE: [u32; 2] = [32, 32];
/// Size of the sky-view table: azimuth about the sun by elevation about the horizon.
pub const SKY_VIEW_LUT_SIZE: [u32; 2] = [192, 108];
/// Size of the aerial-perspective volume: screen by distance.
pub const AERIAL_VOLUME_SIZE: [u32; 3] = [32, 32, 32];
/// Steps of the transmittance integral.
pub const TRANSMITTANCE_STEPS: u32 = 40;
/// Directions (per axis) and steps of the multi-scattering integral.
pub const MULTI_SCATTER_SQRT_DIRECTIONS: u32 = 8;
pub const MULTI_SCATTER_STEPS: u32 = 20;
/// Steps the aerial-perspective march takes between two slices of the volume.
pub const AERIAL_STEPS_PER_SLICE: u32 = 2;
/// Where in a raymarch step the medium is sampled, as Hillaire has it.
pub const SAMPLE_OFFSET: f64 = 0.3;
/// The ozone layer: a tent of this half width about this altitude.
pub const OZONE_CENTRE_KM: f32 = 25.0;
pub const OZONE_HALF_WIDTH_KM: f32 = 15.0;
/// The eye is kept at least this far above the ground and below the top, in kilometres.
pub const ALTITUDE_MARGIN_KM: f32 = 0.001;
/// Illuminance of the sun outside the atmosphere, in lux.
pub const SUN_ILLUMINANCE_LUX: f32 = 128_000.0;
/// The sun's and the moon's mean angular radii, in radians.
pub const SUN_ANGULAR_RADIUS_RAD: f32 = 0.004_65;
pub const MOON_ANGULAR_RADIUS_RAD: f32 = 0.004_52;

type V3 = [f64; 3];

fn v3(v: Vec3) -> V3 {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn axpy(a: V3, t: f64, b: V3) -> V3 {
    [a[0] + t * b[0], a[1] + t * b[1], a[2] + t * b[2]]
}

fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: V3) -> V3 {
    let l = length(a);
    if l > 1e-12 {
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn to_f32(c: V3) -> [f32; 3] {
    [c[0] as f32, c[1] as f32, c[2] as f32]
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The atmosphere's medium. The defaults are Earth's, as in Hillaire's paper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereParams {
    /// Rayleigh scattering at sea level, per kilometre.
    pub rayleigh_scattering: [f32; 3],
    /// Altitude over which the Rayleigh density falls by `e`.
    pub rayleigh_scale_height_km: f32,
    /// Mie (aerosol) scattering and absorption at sea level, per kilometre.
    pub mie_scattering: f32,
    pub mie_absorption: f32,
    /// The Mie phase function's `g`, `0..1`: how strongly aerosols scatter forwards.
    pub mie_anisotropy: f32,
    pub mie_scale_height_km: f32,
    /// Ozone absorption at the middle of the ozone layer, per kilometre.
    pub ozone_absorption: [f32; 3],
    pub planet_radius_km: f32,
    pub atmosphere_height_km: f32,
    /// Diffuse reflectance of the ground.
    pub ground_albedo: [f32; 3],
}

impl Default for AtmosphereParams {
    fn default() -> Self {
        Self {
            rayleigh_scattering: [5.802e-3, 13.558e-3, 33.1e-3],
            rayleigh_scale_height_km: 8.0,
            mie_scattering: 3.996e-3,
            mie_absorption: 4.4e-3,
            mie_anisotropy: 0.8,
            mie_scale_height_km: 1.2,
            ozone_absorption: [0.650e-3, 1.881e-3, 0.085e-3],
            planet_radius_km: 6_360.0,
            atmosphere_height_km: 100.0,
            ground_albedo: [0.3; 3],
        }
    }
}

fn clean(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

impl AtmosphereParams {
    /// Radius of the ground, in kilometres.
    pub fn bottom_km(&self) -> f32 {
        self.planet_radius_km
    }

    /// Radius of the top of the atmosphere.
    pub fn top_km(&self) -> f32 {
        self.planet_radius_km + self.atmosphere_height_km
    }

    /// The parameters with every value finite and in a range the model holds for.
    pub fn cleaned(&self) -> Self {
        let d = Self::default();
        let rgb =
            |c: [f32; 3], max: f32, f: [f32; 3]| [0, 1, 2].map(|i| clean(c[i], 0.0, max, f[i]));
        Self {
            rayleigh_scattering: rgb(self.rayleigh_scattering, 10.0, d.rayleigh_scattering),
            rayleigh_scale_height_km: clean(self.rayleigh_scale_height_km, 0.1, 100.0, 8.0),
            mie_scattering: clean(self.mie_scattering, 0.0, 10.0, d.mie_scattering),
            mie_absorption: clean(self.mie_absorption, 0.0, 10.0, d.mie_absorption),
            mie_anisotropy: clean(self.mie_anisotropy, 0.0, 0.99, d.mie_anisotropy),
            mie_scale_height_km: clean(self.mie_scale_height_km, 0.1, 100.0, 1.2),
            ozone_absorption: rgb(self.ozone_absorption, 10.0, d.ozone_absorption),
            planet_radius_km: clean(self.planet_radius_km, 100.0, 100_000.0, d.planet_radius_km),
            atmosphere_height_km: clean(self.atmosphere_height_km, 10.0, 1_000.0, 100.0),
            ground_albedo: rgb(self.ground_albedo, 1.0, d.ground_albedo),
        }
    }

    fn values(&self) -> [f32; 16] {
        let (r, o, a) = (
            self.rayleigh_scattering,
            self.ozone_absorption,
            self.ground_albedo,
        );
        [
            r[0],
            r[1],
            r[2],
            self.rayleigh_scale_height_km,
            self.mie_scattering,
            self.mie_absorption,
            self.mie_anisotropy,
            self.mie_scale_height_km,
            o[0],
            o[1],
            o[2],
            self.planet_radius_km,
            self.atmosphere_height_km,
            a[0],
            a[1],
            a[2],
        ]
    }

    /// Whether every value is within `relative` of `other`'s: the test for baking the tables
    /// again.
    pub fn close_to(&self, other: &Self, relative: f32) -> bool {
        self.values()
            .iter()
            .zip(other.values())
            .all(|(a, b)| (a - b).abs() <= relative * a.abs().max(b.abs()))
    }

    /// The five `vec4`s the shaders read: Rayleigh and its scale height; Mie scattering,
    /// absorption, `g` and scale height; ozone; bottom, top and the ozone tent; ground albedo.
    pub(crate) fn gpu_values(&self) -> [f32; 20] {
        let (r, o, a) = (
            self.rayleigh_scattering,
            self.ozone_absorption,
            self.ground_albedo,
        );
        [
            r[0],
            r[1],
            r[2],
            self.rayleigh_scale_height_km,
            self.mie_scattering,
            self.mie_absorption,
            self.mie_anisotropy,
            self.mie_scale_height_km,
            o[0],
            o[1],
            o[2],
            0.0,
            self.bottom_km(),
            self.top_km(),
            OZONE_CENTRE_KM,
            OZONE_HALF_WIDTH_KM,
            a[0],
            a[1],
            a[2],
            0.0,
        ]
    }
}

/// The medium at one altitude: scattering by kind and total extinction, per kilometre.
#[derive(Clone, Copy)]
struct Medium {
    rayleigh: V3,
    mie: f64,
    extinction: V3,
}

impl Medium {
    fn at(p: &AtmosphereParams, altitude_km: f64) -> Self {
        let h = altitude_km.max(0.0);
        let dr = (-h / f64::from(p.rayleigh_scale_height_km)).exp();
        let dm = (-h / f64::from(p.mie_scale_height_km)).exp();
        let doz = ozone_density(h);
        let rayleigh = [0, 1, 2].map(|i| f64::from(p.rayleigh_scattering[i]) * dr);
        let mie = f64::from(p.mie_scattering) * dm;
        let mie_ext = mie + f64::from(p.mie_absorption) * dm;
        let extinction =
            [0, 1, 2].map(|i| rayleigh[i] + mie_ext + f64::from(p.ozone_absorption[i]) * doz);
        Self {
            rayleigh,
            mie,
            extinction,
        }
    }

    fn scattering(&self) -> V3 {
        self.rayleigh.map(|r| r + self.mie)
    }
}

/// The Rayleigh phase function, per steradian, for the cosine of the scattering angle.
pub fn rayleigh_phase(cos_theta: f32) -> f32 {
    rayleigh_phase64(f64::from(cos_theta)) as f32
}

fn rayleigh_phase64(c: f64) -> f64 {
    3.0 / (16.0 * std::f64::consts::PI) * (1.0 + c * c)
}

/// The Cornette-Shanks phase function Hillaire uses for aerosols, per steradian.
pub fn mie_phase(cos_theta: f32, g: f32) -> f32 {
    mie_phase64(f64::from(cos_theta), f64::from(g)) as f32
}

fn mie_phase64(c: f64, g: f64) -> f64 {
    let k = 3.0 / (8.0 * std::f64::consts::PI) * (1.0 - g * g) / (2.0 + g * g);
    k * (1.0 + c * c) / (1.0 + g * g - 2.0 * g * c).max(1e-9).powf(1.5)
}

/// Distance along a ray from radius `r`, zenith cosine `mu`, to the sphere of `radius` it is
/// inside.
fn distance_to_shell(radius: f64, r: f64, mu: f64) -> f64 {
    let disc = r * r * (mu * mu - 1.0) + radius * radius;
    (-r * mu + disc.max(0.0).sqrt()).max(0.0)
}

fn hits_ground(bottom: f64, r: f64, mu: f64) -> bool {
    mu < 0.0 && r * r * (mu * mu - 1.0) + bottom * bottom >= 0.0
}

fn distance_to_ground(bottom: f64, r: f64, mu: f64) -> f64 {
    let disc = r * r * (mu * mu - 1.0) + bottom * bottom;
    (-r * mu - disc.max(0.0).sqrt()).max(0.0)
}

/// A unit-range value to a texture coordinate whose ends are texel centres, and back.
fn unit_to_coord(x: f64, size: u32) -> f64 {
    let n = f64::from(size);
    0.5 / n + x * (1.0 - 1.0 / n)
}

fn coord_to_unit(u: f64, size: u32) -> f64 {
    let n = f64::from(size);
    (u - 0.5 / n) / (1.0 - 1.0 / n)
}

fn transmittance_uv64(p: &AtmosphereParams, r: f64, mu: f64) -> [f64; 2] {
    let (bottom, top) = (f64::from(p.bottom_km()), f64::from(p.top_km()));
    let h = (top * top - bottom * bottom).sqrt();
    let rho = (r * r - bottom * bottom).max(0.0).sqrt();
    let d = distance_to_shell(top, r, mu);
    let d_min = top - r;
    let d_max = rho + h;
    let x_mu = if d_max > d_min {
        ((d - d_min) / (d_max - d_min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let x_r = (rho / h).clamp(0.0, 1.0);
    [
        unit_to_coord(x_mu, TRANSMITTANCE_LUT_SIZE[0]),
        unit_to_coord(x_r, TRANSMITTANCE_LUT_SIZE[1]),
    ]
}

fn transmittance_r_mu64(p: &AtmosphereParams, uv: [f64; 2]) -> (f64, f64) {
    let (bottom, top) = (f64::from(p.bottom_km()), f64::from(p.top_km()));
    let x_mu = coord_to_unit(uv[0], TRANSMITTANCE_LUT_SIZE[0]).clamp(0.0, 1.0);
    let x_r = coord_to_unit(uv[1], TRANSMITTANCE_LUT_SIZE[1]).clamp(0.0, 1.0);
    let h = (top * top - bottom * bottom).sqrt();
    let rho = h * x_r;
    let r = (rho * rho + bottom * bottom).sqrt();
    let d_min = top - r;
    let d_max = rho + h;
    let d = d_min + x_mu * (d_max - d_min);
    let mu = if d <= 0.0 {
        1.0
    } else {
        ((h * h - rho * rho - d * d) / (2.0 * r * d)).clamp(-1.0, 1.0)
    };
    (r, mu)
}

/// Where the transmittance table holds radius `r_km` and zenith cosine `mu` (Bruneton's
/// mapping): `u` from the distance to the top of the atmosphere, `v` from the distance to the
/// horizon.
pub fn transmittance_uv(p: &AtmosphereParams, r_km: f32, mu: f32) -> [f32; 2] {
    transmittance_uv64(p, f64::from(r_km), f64::from(mu)).map(|v| v as f32)
}

/// The radius and zenith cosine the transmittance table holds at `uv`.
pub fn transmittance_r_mu(p: &AtmosphereParams, uv: [f32; 2]) -> (f32, f32) {
    let (r, mu) = transmittance_r_mu64(p, uv.map(f64::from));
    (r as f32, mu as f32)
}

/// The mean of `exp(-h / scale)` over a step whose ends are at altitudes `h0` and `h1`, taking
/// the altitude as linear along the step. Exact for a straight climb, so 40 steps hold the thin
/// aerosol layer that a midpoint sample would miss.
fn layer_mean(h0: f64, h1: f64, scale: f64) -> f64 {
    let (a, b) = (h0.max(0.0) / scale, h1.max(0.0) / scale);
    if (b - a).abs() < 1e-4 {
        (-(a + b) * 0.5).exp()
    } else {
        ((-a).exp() - (-b).exp()) / (b - a)
    }
}

fn ozone_density(h: f64) -> f64 {
    (1.0 - (h.max(0.0) - f64::from(OZONE_CENTRE_KM)).abs() / f64::from(OZONE_HALF_WIDTH_KM))
        .max(0.0)
}

fn transmittance64(p: &AtmosphereParams, r: f64, mu: f64) -> V3 {
    let (bottom, top) = (f64::from(p.bottom_km()), f64::from(p.top_km()));
    let d = distance_to_shell(top, r, mu);
    let dt = d / f64::from(TRANSMITTANCE_STEPS);
    let altitude = |t: f64| (t * t + 2.0 * r * mu * t + r * r).max(0.0).sqrt() - bottom;
    let (mut rayleigh, mut mie, mut ozone) = (0.0f64, 0.0f64, 0.0f64);
    let mut h0 = altitude(0.0);
    for i in 0..TRANSMITTANCE_STEPS {
        let t0 = f64::from(i) * dt;
        let (hm, h1) = (altitude(t0 + 0.5 * dt), altitude(t0 + dt));
        // The two halves separately: a ray that dips toward the ground turns within a step.
        rayleigh += 0.5
            * dt
            * (layer_mean(h0, hm, f64::from(p.rayleigh_scale_height_km))
                + layer_mean(hm, h1, f64::from(p.rayleigh_scale_height_km)));
        mie += 0.5
            * dt
            * (layer_mean(h0, hm, f64::from(p.mie_scale_height_km))
                + layer_mean(hm, h1, f64::from(p.mie_scale_height_km)));
        // Simpson's rule on the ozone tent.
        ozone += dt * (ozone_density(h0) + 4.0 * ozone_density(hm) + ozone_density(h1)) / 6.0;
        h0 = h1;
    }
    let mie_ext = f64::from(p.mie_scattering + p.mie_absorption) * mie;
    [0, 1, 2].map(|c| {
        let tau = f64::from(p.rayleigh_scattering[c]) * rayleigh
            + mie_ext
            + f64::from(p.ozone_absorption[c]) * ozone;
        (-tau).exp()
    })
}

/// Transmittance from radius `r_km` along zenith cosine `mu` to the top of the atmosphere,
/// integrated directly. The ground is not tested: a caller that can look down tests it.
pub fn transmittance_to_top(p: &AtmosphereParams, r_km: f32, mu: f32) -> [f32; 3] {
    to_f32(transmittance64(p, f64::from(r_km), f64::from(mu)))
}

fn bilinear(table: &[V3], size: [u32; 2], uv: [f64; 2]) -> V3 {
    let (w, h) = (size[0] as usize, size[1] as usize);
    let x = (uv[0] * w as f64 - 0.5).clamp(0.0, (w - 1) as f64);
    let y = (uv[1] * h as f64 - 0.5).clamp(0.0, (h - 1) as f64);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f64, y - y0 as f64);
    let at = |x: usize, y: usize| table[y * w + x];
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    [0, 1, 2].map(|i| {
        let top = a[i] + (b[i] - a[i]) * fx;
        let bottom = c[i] + (d[i] - c[i]) * fx;
        top + (bottom - top) * fy
    })
}

/// The two tables that depend on the medium alone, built on the CPU: the reference of the
/// GPU's `env.transmittance` and `env.multi_scatter` textures, read with the same bilinear
/// filter.
#[derive(Clone, Debug)]
pub struct AtmosphereLuts {
    params: AtmosphereParams,
    transmittance: Vec<V3>,
    multi_scatter: Vec<V3>,
}

impl AtmosphereLuts {
    /// Builds both tables for `params` (cleaned).
    pub fn build(params: &AtmosphereParams) -> Self {
        let params = params.cleaned();
        let [w, h] = TRANSMITTANCE_LUT_SIZE;
        let mut transmittance = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let uv = [
                    (f64::from(x) + 0.5) / f64::from(w),
                    (f64::from(y) + 0.5) / f64::from(h),
                ];
                let (r, mu) = transmittance_r_mu64(&params, uv);
                transmittance.push(transmittance64(&params, r, mu));
            }
        }
        let mut luts = Self {
            params,
            transmittance,
            multi_scatter: Vec::new(),
        };
        let [w, h] = MULTI_SCATTER_LUT_SIZE;
        let mut multi = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                multi.push(luts.multi_scatter_texel(x, y));
            }
        }
        luts.multi_scatter = multi;
        luts
    }

    pub fn params(&self) -> &AtmosphereParams {
        &self.params
    }

    fn transmittance64(&self, r: f64, mu: f64) -> V3 {
        bilinear(
            &self.transmittance,
            TRANSMITTANCE_LUT_SIZE,
            transmittance_uv64(&self.params, r, mu),
        )
    }

    /// Transmittance to the top of the atmosphere from the table.
    pub fn transmittance(&self, r_km: f32, mu: f32) -> [f32; 3] {
        to_f32(self.transmittance64(f64::from(r_km), f64::from(mu)))
    }

    /// One texel of the transmittance table.
    pub fn transmittance_texel(&self, x: u32, y: u32) -> [f32; 3] {
        to_f32(self.transmittance[(y * TRANSMITTANCE_LUT_SIZE[0] + x) as usize])
    }

    fn multi_scatter64(&self, r: f64, mu_light: f64) -> V3 {
        let (bottom, top) = (
            f64::from(self.params.bottom_km()),
            f64::from(self.params.top_km()),
        );
        let uv = [
            unit_to_coord(
                (mu_light * 0.5 + 0.5).clamp(0.0, 1.0),
                MULTI_SCATTER_LUT_SIZE[0],
            ),
            unit_to_coord(
                ((r - bottom) / (top - bottom)).clamp(0.0, 1.0),
                MULTI_SCATTER_LUT_SIZE[1],
            ),
        ];
        bilinear(&self.multi_scatter, MULTI_SCATTER_LUT_SIZE, uv)
    }

    /// Luminance scattered more than once toward any direction at radius `r_km`, per lux of a
    /// light at zenith cosine `mu_light`, from the table.
    pub fn multi_scatter(&self, r_km: f32, mu_light: f32) -> [f32; 3] {
        to_f32(self.multi_scatter64(f64::from(r_km), f64::from(mu_light)))
    }

    /// One texel of the multi-scattering table.
    pub fn multi_scatter_texel_value(&self, x: u32, y: u32) -> [f32; 3] {
        to_f32(self.multi_scatter[(y * MULTI_SCATTER_LUT_SIZE[0] + x) as usize])
    }

    /// Hillaire's equations 5 to 10: second-order scattering over the sphere with an isotropic
    /// phase function, and the share of light scattered again, summed as a geometric series.
    fn multi_scatter_texel(&self, x: u32, y: u32) -> V3 {
        let p = &self.params;
        let (bottom, top) = (f64::from(p.bottom_km()), f64::from(p.top_km()));
        let [w, h] = MULTI_SCATTER_LUT_SIZE;
        let x_mu = coord_to_unit((f64::from(x) + 0.5) / f64::from(w), w).clamp(0.0, 1.0);
        let x_r = coord_to_unit((f64::from(y) + 0.5) / f64::from(h), h).clamp(0.0, 1.0);
        let mu_s = x_mu * 2.0 - 1.0;
        let margin = f64::from(ALTITUDE_MARGIN_KM);
        let r = (bottom + x_r * (top - bottom)).clamp(bottom + margin, top - margin);
        let origin = [0.0, r, 0.0];
        let sun = [(1.0 - mu_s * mu_s).max(0.0).sqrt(), mu_s, 0.0];
        let n = MULTI_SCATTER_SQRT_DIRECTIONS;
        let isotropic = 1.0 / (4.0 * std::f64::consts::PI);
        let mut l_sum = [0.0f64; 3];
        let mut f_sum = [0.0f64; 3];
        for i in 0..n {
            for j in 0..n {
                let theta = std::f64::consts::TAU * (f64::from(i) + 0.5) / f64::from(n);
                let phi = (1.0 - 2.0 * (f64::from(j) + 0.5) / f64::from(n))
                    .clamp(-1.0, 1.0)
                    .acos();
                let dir = [phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin()];
                let mu = dir[1];
                let ground = hits_ground(bottom, r, mu);
                let t_max = if ground {
                    distance_to_ground(bottom, r, mu)
                } else {
                    distance_to_shell(top, r, mu)
                };
                let dt = t_max / f64::from(MULTI_SCATTER_STEPS);
                let mut throughput = [1.0f64; 3];
                let mut l = [0.0f64; 3];
                let mut f = [0.0f64; 3];
                for s in 0..MULTI_SCATTER_STEPS {
                    let t = (f64::from(s) + SAMPLE_OFFSET) * dt;
                    let pos = axpy(origin, t, dir);
                    let rp = length(pos);
                    let mu_l = dot(pos, sun) / rp;
                    let lit = if hits_ground(bottom, rp, mu_l) {
                        [0.0; 3]
                    } else {
                        self.transmittance64(rp, mu_l)
                    };
                    let m = Medium::at(p, rp - bottom);
                    let scat = m.scattering();
                    for c in 0..3 {
                        let ext = m.extinction[c].max(1e-9);
                        let step_t = (-ext * dt).exp();
                        let source = lit[c] * scat[c] * isotropic;
                        l[c] += throughput[c] * source * (1.0 - step_t) / ext;
                        f[c] += throughput[c] * scat[c] * (1.0 - step_t) / ext;
                        throughput[c] *= step_t;
                    }
                }
                if ground {
                    let hit = axpy(origin, t_max, dir);
                    let up = unit(hit);
                    let n_dot_l = dot(up, sun).max(0.0);
                    let lit = self.transmittance64(bottom, n_dot_l);
                    for c in 0..3 {
                        l[c] += throughput[c] * lit[c] * n_dot_l * f64::from(p.ground_albedo[c])
                            / std::f64::consts::PI;
                    }
                }
                for c in 0..3 {
                    l_sum[c] += l[c];
                    f_sum[c] += f[c];
                }
            }
        }
        // Each direction stands for 4 pi / n^2 steradians, and the isotropic phase is 1 / 4 pi.
        let per = 1.0 / f64::from(n * n);
        [0, 1, 2].map(|c| l_sum[c] * per / (1.0 - (f_sum[c] * per).min(0.999)))
    }
}

/// One light on the atmosphere: the sun or the moon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereLight {
    /// Unit direction to the light, world space.
    pub to_light: Vec3,
    /// Illuminance outside the atmosphere, in lux, per channel.
    pub illuminance: [f32; 3],
}

/// What a raymarch through the atmosphere gathered: in-scattered luminance in nits and the
/// transmittance left.
#[derive(Clone, Copy)]
struct March {
    luminance: V3,
    throughput: V3,
}

impl March {
    const START: Self = Self {
        luminance: [0.0; 3],
        throughput: [1.0; 3],
    };
}

/// A ray from a planet-centred origin along a unit direction, in kilometres.
#[derive(Clone, Copy)]
struct Ray {
    origin: V3,
    dir: V3,
}

/// Marches `steps` samples over `t0..t1` kilometres of `ray`, on from `state`.
fn march_segment(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    ray: Ray,
    (t0, t1): (f64, f64),
    steps: u32,
    mut state: March,
) -> March {
    let Ray { origin, dir } = ray;
    let p = &luts.params;
    let bottom = f64::from(p.bottom_km());
    let g = f64::from(p.mie_anisotropy);
    let steps = steps.max(1);
    let dt = (t1 - t0).max(0.0) / f64::from(steps);
    for s in 0..steps {
        let t = t0 + (f64::from(s) + SAMPLE_OFFSET) * dt;
        let pos = axpy(origin, t, dir);
        let rp = length(pos).max(bottom);
        let m = Medium::at(p, rp - bottom);
        let scat = m.scattering();
        let mut source = [0.0f64; 3];
        for light in lights {
            let to_light = unit(v3(light.to_light));
            let cos_theta = dot(dir, to_light);
            let (pr, pm) = (rayleigh_phase64(cos_theta), mie_phase64(cos_theta, g));
            let mu_l = dot(pos, to_light) / length(pos).max(1e-9);
            let lit = if hits_ground(bottom, rp, mu_l) {
                [0.0; 3]
            } else {
                luts.transmittance64(rp, mu_l)
            };
            let multi = luts.multi_scatter64(rp, mu_l);
            for c in 0..3 {
                source[c] += f64::from(light.illuminance[c])
                    * (lit[c] * (m.rayleigh[c] * pr + m.mie * pm) + multi[c] * scat[c]);
            }
        }
        for c in 0..3 {
            let ext = m.extinction[c].max(1e-9);
            let step_t = (-ext * dt).exp();
            state.luminance[c] += state.throughput[c] * source[c] * (1.0 - step_t) / ext;
            state.throughput[c] *= step_t;
        }
    }
    state
}

fn eye_radius(p: &AtmosphereParams, altitude_km: f32) -> f64 {
    let margin = f64::from(ALTITUDE_MARGIN_KM);
    (f64::from(p.bottom_km()) + f64::from(altitude_km)).clamp(
        f64::from(p.bottom_km()) + margin,
        f64::from(p.top_km()) - margin,
    )
}

/// The eye's radius in kilometres for an altitude above the ground, kept inside the atmosphere.
pub fn eye_radius_km(p: &AtmosphereParams, altitude_km: f32) -> f32 {
    eye_radius(p, altitude_km) as f32
}

/// The eye's altitude in kilometres as the model uses it: at least a metre up and under the
/// top.
pub fn eye_altitude_km(p: &AtmosphereParams, altitude_km: f32) -> f32 {
    (eye_radius(p, altitude_km) - f64::from(p.bottom_km())) as f32
}

fn sky_march(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    dir: Vec3,
    steps: u32,
) -> (March, bool) {
    let p = &luts.params;
    let (bottom, top) = (f64::from(p.bottom_km()), f64::from(p.top_km()));
    let r = eye_radius(p, altitude_km);
    let d = unit(v3(dir));
    let ground = hits_ground(bottom, r, d[1]);
    let t_max = if ground {
        distance_to_ground(bottom, r, d[1])
    } else {
        distance_to_shell(top, r, d[1])
    };
    (
        march_segment(
            luts,
            lights,
            Ray {
                origin: [0.0, r, 0.0],
                dir: d,
            },
            (0.0, t_max),
            steps,
            March::START,
        ),
        ground,
    )
}

/// Luminance in nits the atmosphere scatters toward an eye `altitude_km` above the ground
/// along `dir`, with `steps` samples to the ground or the top of the atmosphere: the reference
/// of one sky-view LUT texel. Without discs, stars and the ground's own colour.
pub fn sky_luminance(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    dir: Vec3,
    steps: u32,
) -> [f32; 3] {
    to_f32(sky_march(luts, lights, altitude_km, dir, steps).0.luminance)
}

/// Distance to slice `slice`'s centre in an aerial-perspective volume reaching `far_km`:
/// slices are spaced on the square of the distance.
pub fn aerial_slice_km(slice: u32, far_km: f32) -> f32 {
    let w = (slice as f32 + 0.5) / AERIAL_VOLUME_SIZE[2] as f32;
    far_km * w * w
}

/// Aerial perspective over `distance_km` along `dir`: the luminance scattered into the view in
/// nits, and the share of the surface's light that arrives (the mean over the three channels).
/// The march is uniform; the GPU's steps follow its slices.
pub fn aerial_perspective(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    dir: Vec3,
    distance_km: f32,
    steps: u32,
) -> ([f32; 3], f32) {
    let r = eye_radius(&luts.params, altitude_km);
    let end = march_segment(
        luts,
        lights,
        Ray {
            origin: [0.0, r, 0.0],
            dir: unit(v3(dir)),
        },
        (0.0, f64::from(distance_km.max(0.0))),
        steps,
        March::START,
    );
    let t = end.throughput;
    (to_f32(end.luminance), ((t[0] + t[1] + t[2]) / 3.0) as f32)
}

/// The axes azimuth is measured in for a sky-view table: `x` is level and points under the
/// sun, `z` is level and a quarter turn from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyViewFrame {
    pub x: Vec3,
    pub z: Vec3,
}

impl SkyViewFrame {
    /// The frame whose `x` axis lies under `to_light`; world +X when the light is overhead.
    pub fn toward(to_light: Vec3) -> Self {
        let flat = Vec3::new(to_light.x, 0.0, to_light.z);
        let x = if flat.length() < 1e-4 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            flat.normalize_or_zero()
        };
        // y cross x, so (x, up, z) is right-handed.
        Self {
            x,
            z: Vec3::new(-x.z, 0.0, x.x),
        }
    }
}

/// The angle from the zenith to the horizon at radius `r`, and the dip below the level.
fn horizon(p: &AtmosphereParams, r: f64) -> (f64, f64) {
    let bottom = f64::from(p.bottom_km());
    let cos_beta = ((r * r - bottom * bottom).max(0.0).sqrt() / r).clamp(-1.0, 1.0);
    let beta = cos_beta.acos();
    (std::f64::consts::PI - beta, beta)
}

fn sky_view_uv64(p: &AtmosphereParams, r: f64, frame: &SkyViewFrame, dir: V3) -> [f64; 2] {
    let d = unit(dir);
    let (zenith_horizon, beta) = horizon(p, r);
    let zenith = d[1].clamp(-1.0, 1.0).acos();
    let v = if zenith < zenith_horizon {
        let c = 1.0 - (1.0 - zenith / zenith_horizon).max(0.0).sqrt();
        c * 0.5
    } else {
        let c = ((zenith - zenith_horizon) / beta.max(1e-9))
            .clamp(0.0, 1.0)
            .sqrt();
        c * 0.5 + 0.5
    };
    let azimuth = dot(d, v3(frame.z)).atan2(dot(d, v3(frame.x)));
    let u = 0.5 + 0.5 * azimuth.signum() * (azimuth.abs() / std::f64::consts::PI).sqrt();
    [
        unit_to_coord(u.clamp(0.0, 1.0), SKY_VIEW_LUT_SIZE[0]),
        unit_to_coord(v.clamp(0.0, 1.0), SKY_VIEW_LUT_SIZE[1]),
    ]
}

/// The direction at `uv` and whether it is below the horizon.
fn sky_view_dir64(p: &AtmosphereParams, r: f64, frame: &SkyViewFrame, uv: [f64; 2]) -> (V3, bool) {
    let u = coord_to_unit(uv[0], SKY_VIEW_LUT_SIZE[0]).clamp(0.0, 1.0);
    let v = coord_to_unit(uv[1], SKY_VIEW_LUT_SIZE[1]).clamp(0.0, 1.0);
    let (zenith_horizon, beta) = horizon(p, r);
    let below = v >= 0.5;
    let zenith = if below {
        let c = v * 2.0 - 1.0;
        zenith_horizon + beta * c * c
    } else {
        let c = 1.0 - v * 2.0;
        zenith_horizon * (1.0 - c * c)
    };
    let a = u * 2.0 - 1.0;
    let azimuth = a.signum() * a * a * std::f64::consts::PI;
    let (x, z) = (v3(frame.x), v3(frame.z));
    let level = axpy(x.map(|c| c * azimuth.cos()), azimuth.sin(), z);
    let mut dir = level.map(|c| c * zenith.sin());
    dir[1] += zenith.cos();
    (dir, below)
}

/// Where the sky-view table holds `dir` for an eye at radius `r_km`: `v` from the angle to the
/// horizon, with more texels near it on both sides; `u` from the azimuth about `frame`'s `x`
/// axis, both ways, with more texels near it.
pub fn sky_view_uv(p: &AtmosphereParams, r_km: f32, frame: &SkyViewFrame, dir: Vec3) -> [f32; 2] {
    sky_view_uv64(p, f64::from(r_km), frame, v3(dir)).map(|v| v as f32)
}

/// The direction the sky-view table holds at `uv`.
pub fn sky_view_dir(p: &AtmosphereParams, r_km: f32, frame: &SkyViewFrame, uv: [f32; 2]) -> Vec3 {
    let (d, _) = sky_view_dir64(p, f64::from(r_km), frame, uv.map(f64::from));
    Vec3::new(d[0] as f32, d[1] as f32, d[2] as f32)
}

/// One texel of the sky-view table on the CPU: luminance in nits and the mean transmittance
/// to the end of the ray, as the GPU stores them.
pub fn sky_view_texel(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    frame: &SkyViewFrame,
    x: u32,
    y: u32,
    steps: u32,
) -> [f32; 4] {
    let p = &luts.params;
    let (bottom, top) = (f64::from(p.bottom_km()), f64::from(p.top_km()));
    let r = eye_radius(p, altitude_km);
    let uv = [
        (f64::from(x) + 0.5) / f64::from(SKY_VIEW_LUT_SIZE[0]),
        (f64::from(y) + 0.5) / f64::from(SKY_VIEW_LUT_SIZE[1]),
    ];
    let (dir, below) = sky_view_dir64(p, r, frame, uv);
    let t_max = if below {
        distance_to_ground(bottom, r, dir[1])
    } else {
        distance_to_shell(top, r, dir[1])
    };
    let end = march_segment(
        luts,
        lights,
        Ray {
            origin: [0.0, r, 0.0],
            dir,
        },
        (0.0, t_max),
        steps,
        March::START,
    );
    let l = end.luminance.map(|v| v.min(f64::from(SUN_DISC_MAX_NITS)));
    let t = end.throughput;
    [
        l[0] as f32,
        l[1] as f32,
        l[2] as f32,
        ((t[0] + t[1] + t[2]) / 3.0) as f32,
    ]
}

/// Which body lights the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SkyBody {
    Sun,
    Moon,
}

/// The physically based sky a game turns on with
/// [`crate::EnvironmentHandle::set_atmosphere`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereSky {
    pub params: AtmosphereParams,
    /// The sun's illuminance outside the atmosphere, in lux, and its colour at luminance 1.
    pub sun_illuminance_lux: f32,
    pub sun_color: [f32; 3],
    pub sun_angular_radius_rad: f32,
    /// How much darker the sun's limb is than its centre, `0..1`.
    pub sun_limb_darkening: f32,
    pub sun_disc: bool,
    pub moon_angular_radius_rad: f32,
    /// The moon's diffuse reflectance.
    pub moon_albedo: f32,
    /// The moon's colour at luminance 1.
    pub moon_color: [f32; 3],
    /// Luminance of the moon's unlit side, in nits.
    pub earthshine_nits: f32,
    pub moon_disc: bool,
    /// Scales every star's brightness; 0 draws none.
    pub star_brightness: f32,
    /// World height of the ground the atmosphere sits on, in metres.
    pub sea_level_m: f64,
    /// Ground albedo under full snow cover.
    pub snow_albedo: [f32; 3],
}

impl Default for AtmosphereSky {
    fn default() -> Self {
        Self {
            params: AtmosphereParams::default(),
            sun_illuminance_lux: SUN_ILLUMINANCE_LUX,
            sun_color: [1.0; 3],
            sun_angular_radius_rad: SUN_ANGULAR_RADIUS_RAD,
            sun_limb_darkening: 0.6,
            sun_disc: true,
            moon_angular_radius_rad: MOON_ANGULAR_RADIUS_RAD,
            moon_albedo: 0.12,
            moon_color: [1.0, 0.97, 0.9],
            earthshine_nits: 0.02,
            moon_disc: true,
            star_brightness: 1.0,
            sea_level_m: 0.0,
            snow_albedo: [0.8; 3],
        }
    }
}

/// What the sky needs from time and weather for one frame. The environment only reads it
/// (invariant 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyInputs {
    /// Unit directions to the sun and the moon as they appear, world space.
    pub to_sun: Vec3,
    pub to_moon: Vec3,
    /// Where the moon is in its cycle, `[0, 1)`: 0 new, 0.5 full.
    pub moon_phase: f32,
    /// Unit direction to the celestial pole, and how far the stars have turned about it.
    pub celestial_pole: Vec3,
    pub sidereal_angle_rad: f32,
    /// Multiplies the aerosol (Mie) density: 1 is a clear day.
    pub haze: f32,
    /// Share of the sky clouds cover, `0..=1`; it hides that share of the stars.
    pub cloud_cover: f32,
    /// Share of the ground under snow, `0..=1`; it brightens the ground albedo.
    pub snow_cover: f32,
}

impl Default for SkyInputs {
    /// A mid-morning sun, the moon down, a clear day.
    fn default() -> Self {
        Self {
            to_sun: Vec3::new(0.4, 0.6, 0.2).normalize_or_zero(),
            to_moon: Vec3::new(-0.4, -0.6, -0.2).normalize_or_zero(),
            moon_phase: 0.5,
            celestial_pole: Vec3::new(0.0, 0.6, -0.8),
            sidereal_angle_rad: 0.0,
            haze: 1.0,
            cloud_cover: 0.0,
            snow_cover: 0.0,
        }
    }
}

/// The apparent elevation of a body at geometric `elevation_deg`, in degrees: Bennett's
/// refraction formula, about 0.57 degrees at the horizon and nothing overhead. Below two
/// degrees under the horizon nothing is added.
pub fn refracted_elevation_deg(elevation_deg: f32) -> f32 {
    let h = elevation_deg;
    if !h.is_finite() || h <= -2.0 {
        return elevation_deg;
    }
    let at = h.max(-1.0);
    let arcmin = 1.0 / (at + 7.31 / (at + 4.4)).to_radians().tan();
    let fade = (h + 2.0).clamp(0.0, 1.0);
    h + arcmin.max(0.0) / 60.0 * fade
}

fn refracted(direction: Vec3) -> Vec3 {
    let d = direction.normalize_or_zero();
    let level = Vec3::new(d.x, 0.0, d.z);
    if level.length() < 1e-5 {
        return d;
    }
    let level = level.normalize_or_zero();
    let elevation = d.y.clamp(-1.0, 1.0).asin().to_degrees();
    let (sin, cos) = refracted_elevation_deg(elevation).to_radians().sin_cos();
    Vec3::new(level.x * cos, sin, level.z * cos)
}

impl SkyInputs {
    /// The sky for a celestial state and the weather over the camera. The sun and moon are
    /// lifted by refraction; humidity above 60% thickens the haze. Fog and dust are not haze:
    /// they are the volumetric fog's medium (`FogMedia::from_weather`, ENV-05). `snow_cover` is
    /// the share of the ground under snow (from `SurfaceSample::snow_m`, as the game judges it).
    pub fn from_weather(
        celestial: &CelestialState,
        weather: &WeatherState,
        snow_cover: f32,
    ) -> Self {
        let weather = weather.cleaned();
        let damp = ((weather.humidity - 0.6) / 0.4).clamp(0.0, 1.0);
        let pole = celestial.celestial_pole;
        Self {
            to_sun: refracted(celestial.sun.direction()),
            to_moon: refracted(celestial.moon.direction()),
            moon_phase: celestial.moon_phase,
            celestial_pole: Vec3::new(pole[0], pole[1], pole[2]),
            sidereal_angle_rad: celestial.sidereal_angle_rad,
            haze: 1.0 + 2.0 * damp,
            cloud_cover: weather.cloud_cover.clamp(0.0, 1.0),
            snow_cover: clean(snow_cover, 0.0, 1.0, 0.0),
        }
    }
}

/// The moon's illuminance on the top of the atmosphere in lux for a place in its cycle
/// (`0` new, `0.5` full): Allen's magnitude against the phase angle, 0.26 lux when full.
pub fn moon_illuminance_lux(moon_phase: f32) -> f32 {
    let phase = if moon_phase.is_finite() {
        moon_phase.rem_euclid(1.0)
    } else {
        0.5
    };
    let angle_deg = 180.0 * (1.0 - 2.0 * phase).abs();
    let magnitude = -12.73 + 0.026 * angle_deg + 4.0e-9 * angle_deg.powi(4);
    10f32.powf(-0.4 * (magnitude + 14.18))
}

impl AtmosphereSky {
    /// The medium with the frame's weather applied: haze scales the aerosols, snow whitens
    /// the ground.
    pub fn params_for(&self, inputs: &SkyInputs) -> AtmosphereParams {
        let haze = clean(inputs.haze, 0.0, 50.0, 1.0);
        let snow = clean(inputs.snow_cover, 0.0, 1.0, 0.0);
        let p = self.params;
        AtmosphereParams {
            mie_scattering: p.mie_scattering * haze,
            mie_absorption: p.mie_absorption * haze,
            ground_albedo: [0, 1, 2]
                .map(|i| p.ground_albedo[i] + (self.snow_albedo[i] - p.ground_albedo[i]) * snow),
            ..p
        }
        .cleaned()
    }

    /// The sun and the moon as lights on the atmosphere.
    pub fn lights(&self, inputs: &SkyInputs) -> [AtmosphereLight; 2] {
        let sun = self.sun_illuminance_lux.max(0.0);
        let moon = moon_illuminance_lux(inputs.moon_phase) * sun / SUN_ILLUMINANCE_LUX;
        [
            AtmosphereLight {
                to_light: inputs.to_sun.normalize_or_zero(),
                illuminance: self.sun_color.map(|c| c.max(0.0) * sun),
            },
            AtmosphereLight {
                to_light: inputs.to_moon.normalize_or_zero(),
                illuminance: self.moon_color.map(|c| c.max(0.0) * moon),
            },
        ]
    }

    /// Luminance of the moon's disc where the sun stands straight over it, in nits.
    pub fn moon_disc_nits(&self) -> f32 {
        self.moon_albedo.max(0.0) * self.sun_illuminance_lux.max(0.0) / std::f32::consts::PI
    }

    /// The eye's altitude above the atmosphere's ground, in kilometres, for a world height.
    pub fn altitude_km(&self, eye_y_m: f64) -> f32 {
        ((eye_y_m - self.sea_level_m) / 1000.0) as f32
    }
}

/// The light that reaches the ground from the sky's brighter body: what a game gives
/// lighting's directional light so lit surfaces match the sky.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundLight {
    /// Unit direction to the body, world space.
    pub to_light: Vec3,
    /// Linear colour at luminance 1, reddened by the air it crossed.
    pub color: [f32; 3],
    /// Illuminance on a surface facing the body, in lux. 0 when both bodies are down.
    pub illuminance_lux: f32,
    pub body: SkyBody,
}

/// The direct light of the sun, or of the moon when it gives more, at `altitude_m` above the
/// atmosphere's ground, through the air it crosses. Integrated directly, with no table.
pub fn ground_light(sky: &AtmosphereSky, inputs: &SkyInputs, altitude_m: f32) -> GroundLight {
    let params = sky.params_for(inputs);
    let r = eye_radius(&params, altitude_m / 1000.0);
    let bottom = f64::from(params.bottom_km());
    let lights = sky.lights(inputs);
    let arrive = |light: &AtmosphereLight| -> [f32; 3] {
        let mu = f64::from(light.to_light.y);
        if hits_ground(bottom, r, mu) {
            return [0.0; 3];
        }
        let t = transmittance64(&params, r, mu);
        [0, 1, 2].map(|c| light.illuminance[c] * t[c] as f32)
    };
    let (sun, moon) = (arrive(&lights[0]), arrive(&lights[1]));
    let (lux, to_light, body) = if luma(moon) > luma(sun) {
        (moon, lights[1].to_light, SkyBody::Moon)
    } else {
        (sun, lights[0].to_light, SkyBody::Sun)
    };
    let level = luma(lux);
    GroundLight {
        to_light,
        color: if level > 0.0 {
            lux.map(|c| c / level)
        } else {
            [1.0; 3]
        },
        illuminance_lux: level,
        body,
    }
}

/// Scales `c` so no channel passes the half-float limit, keeping its hue.
fn limit_nits(c: V3) -> V3 {
    let top = c[0].max(c[1]).max(c[2]);
    let limit = f64::from(SUN_DISC_MAX_NITS);
    if top > limit {
        c.map(|v| v * limit / top)
    } else {
        c
    }
}

/// The sky's light along `dir` without the sun and moon discs: the atmosphere's scattering
/// with `steps` samples and, below the horizon, the lit ground seen through the air. What the
/// sky light capture projects (ENV-04): the discs reach surfaces as lighting's directional
/// light. Under the half-float limit with the hue held, as the sky pass writes it.
pub fn atmosphere_sky_light(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    dir: Vec3,
    steps: u32,
) -> [f32; 3] {
    atmosphere_sky_light_shadowed(luts, lights, altitude_km, dir, steps, 1.0)
}

/// [`atmosphere_sky_light`] with the ground's direct light (each body's, through the air) times
/// `ground_shadow`, the share of it the clouds let through where the ray meets the ground: the
/// clear part of the cloudy sky table's texel (ENV-22). The ground's multiply scattered light
/// is left whole.
pub fn atmosphere_sky_light_shadowed(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    dir: Vec3,
    steps: u32,
    ground_shadow: f32,
) -> [f32; 3] {
    let p = &luts.params;
    let bottom = f64::from(p.bottom_km());
    let d = unit(v3(dir));
    let r = eye_radius(p, altitude_km);
    let (end, ground) = sky_march(luts, lights, altitude_km, dir, steps);
    let mut out = end.luminance.map(|v| v.min(f64::from(SUN_DISC_MAX_NITS)));
    if ground {
        let t = end.throughput;
        let mean_t = (t[0] + t[1] + t[2]) / 3.0;
        let hit = axpy([0.0, r, 0.0], distance_to_ground(bottom, r, d[1]), d);
        let lit = ground_radiance(luts, lights, unit(hit), f64::from(ground_shadow));
        for c in 0..3 {
            out[c] += lit[c] * mean_t;
        }
    }
    to_f32(limit_nits(out))
}

/// Where `dir` meets the ground from an eye `altitude_km` above it, in kilometres along the
/// ray; None when it does not (the eye kept inside the atmosphere as the model keeps it).
pub fn ground_distance_km(params: &AtmosphereParams, altitude_km: f32, dir: Vec3) -> Option<f32> {
    let bottom = f64::from(params.bottom_km());
    let r = eye_radius(params, altitude_km);
    let d = unit(v3(dir));
    hits_ground(bottom, r, d[1]).then(|| distance_to_ground(bottom, r, d[1]) as f32)
}

/// What the sky-view table holds along `dir`: the atmosphere's scattering alone, with `steps`
/// samples to the ground or the top, under the half-float limit.
pub fn atmosphere_scattering(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    dir: Vec3,
    steps: u32,
) -> [f32; 3] {
    let (end, _) = sky_march(luts, lights, altitude_km, dir, steps);
    to_f32(end.luminance.map(|v| v.min(f64::from(SUN_DISC_MAX_NITS))))
}

/// The air between an eye `altitude_km` up and a point `distance_m` along `dir`, as the clouds'
/// composite takes it (ENV-06): its transmittance from the table, and its light, the share of
/// the sky's scattering along the whole ray that the transmittance lost so far gives. Returns
/// (transmittance, light in nits).
pub fn air_in_front(
    luts: &AtmosphereLuts,
    lights: &[AtmosphereLight],
    altitude_km: f32,
    dir: Vec3,
    distance_m: f32,
    steps: u32,
) -> ([f32; 3], [f32; 3]) {
    let p = &luts.params;
    let r0 = eye_radius(p, altitude_km) as f32;
    let mu0 = dir.y.clamp(-1.0, 1.0);
    let dkm = distance_m * 0.001;
    let r1 = (r0 * r0 + dkm * dkm + 2.0 * r0 * dkm * mu0)
        .max(1e-6)
        .sqrt();
    let mu1 = ((r0 * mu0 + dkm) / r1).clamp(-1.0, 1.0);
    let bottom = p.bottom_km();
    let ground = mu0 < 0.0 && r0 * r0 * (mu0 * mu0 - 1.0) + bottom * bottom >= 0.0;
    let ratio =
        |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|c| (a[c] / b[c].max(1e-6)).clamp(0.0, 1.0));
    let t_air = if ground {
        ratio(luts.transmittance(r1, -mu1), luts.transmittance(r0, -mu0))
    } else {
        ratio(luts.transmittance(r0, mu0), luts.transmittance(r1, mu1))
    };
    let sky = atmosphere_scattering(luts, lights, altitude_km, dir, steps);
    let t_top = luts.transmittance(r0, mu0);
    let s_air =
        [0, 1, 2].map(|c| (sky[c] * (1.0 - t_air[c]) / (1.0 - t_top[c]).max(1e-4)).min(sky[c]));
    (t_air, s_air)
}

/// What the sky pass writes for a sky pixel along `dir`, before height fog and stars: the
/// atmosphere's scattering with `steps` samples, the lit ground below the horizon, and the sun
/// and moon discs, kept under the half-float limit with the hue held. The GPU reads the scattering from its sky-view LUT; this marches it.
pub fn atmosphere_radiance(
    sky: &AtmosphereSky,
    inputs: &SkyInputs,
    luts: &AtmosphereLuts,
    altitude_km: f32,
    dir: Vec3,
    steps: u32,
) -> [f32; 3] {
    let p = &luts.params;
    let bottom = f64::from(p.bottom_km());
    let lights = sky.lights(inputs);
    let d = unit(v3(dir));
    let r = eye_radius(p, altitude_km);
    let (end, ground) = sky_march(luts, &lights, altitude_km, dir, steps);
    let mut out = end.luminance.map(|v| v.min(f64::from(SUN_DISC_MAX_NITS)));
    let t = end.throughput;
    let mean_t = (t[0] + t[1] + t[2]) / 3.0;
    if ground {
        let hit = axpy([0.0, r, 0.0], distance_to_ground(bottom, r, d[1]), d);
        let lit = ground_radiance(luts, &lights, unit(hit), 1.0);
        for c in 0..3 {
            out[c] += lit[c] * mean_t;
        }
        return to_f32(limit_nits(out));
    }
    let view_t = luts.transmittance64(r, d[1]);
    let sun = unit(v3(inputs.to_sun));
    let sun_r = f64::from(sky.sun_angular_radius_rad.max(1e-4));
    let sin_sun = length(cross(d, sun));
    if sky.sun_disc && dot(d, sun) > 0.0 && sin_sun < sun_r.sin() {
        let x = sin_sun / sun_r.sin();
        let u = f64::from(sky.sun_limb_darkening.clamp(0.0, 1.0));
        let limb = (1.0 - u * (1.0 - (1.0 - x * x).max(0.0).sqrt())) / (1.0 - u / 3.0);
        let nits = limb / (std::f64::consts::PI * sun_r * sun_r);
        let disc =
            limit_nits([0, 1, 2].map(|c| f64::from(lights[0].illuminance[c]) * nits * view_t[c]));
        for c in 0..3 {
            out[c] += disc[c];
        }
    }
    let moon = unit(v3(inputs.to_moon));
    let moon_r = f64::from(sky.moon_angular_radius_rad.max(1e-4));
    let sin_moon = length(cross(d, moon));
    if sky.moon_disc && dot(d, moon) > 0.0 && sin_moon < moon_r.sin() {
        // The point of the moon's sphere this ray meets, and its normal toward the eye.
        let across = axpy(d, -dot(d, moon), moon).map(|v| v / moon_r.sin());
        let x2 = dot(across, across).min(1.0);
        let normal = axpy(across, -(1.0 - x2).sqrt(), moon);
        let lit = dot(normal, sun).max(0.0);
        let nits = f64::from(sky.moon_disc_nits()) * lit + f64::from(sky.earthshine_nits.max(0.0));
        for c in 0..3 {
            out[c] += f64::from(sky.moon_color[c].max(0.0)) * nits * view_t[c];
        }
    }
    to_f32(limit_nits(out))
}

/// Luminance of the ground where its normal is `up`: the direct light of each body through
/// the air, and the multiply scattered sky as ambient.
fn ground_radiance(luts: &AtmosphereLuts, lights: &[AtmosphereLight], up: V3, shadow: f64) -> V3 {
    let p = &luts.params;
    let bottom = f64::from(p.bottom_km());
    let mut out = [0.0f64; 3];
    for light in lights {
        let mu = dot(up, unit(v3(light.to_light)));
        let direct = if mu > 0.0 {
            luts.transmittance64(bottom, mu)
                .map(|t| t * mu / std::f64::consts::PI * shadow)
        } else {
            [0.0; 3]
        };
        let multi = luts.multi_scatter64(bottom, mu);
        for c in 0..3 {
            out[c] += f64::from(light.illuminance[c])
                * f64::from(p.ground_albedo[c])
                * (direct[c] + multi[c]);
        }
    }
    out
}

/// The fog colour's direction in the atmosphere model: level along `dir`'s azimuth and a
/// little above the horizon.
pub fn fog_horizon_dir(dir: Vec3) -> Vec3 {
    let flat = Vec3::new(dir.x, 0.0, dir.z);
    let flat = if flat.length() < 1e-6 {
        Vec3::new(0.0, 0.0, -1.0)
    } else {
        flat.normalize_or_zero()
    };
    Vec3::new(flat.x, 0.03, flat.z).normalize_or_zero()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-12)
    }

    #[test]
    fn transmittance_mapping_round_trips() {
        let p = AtmosphereParams::default();
        let mut worst = 0.0f64;
        for i in 0..40 {
            for j in 0..40 {
                let uv = [
                    unit_to_coord(f64::from(i) / 39.0, TRANSMITTANCE_LUT_SIZE[0]),
                    unit_to_coord(f64::from(j) / 39.0, TRANSMITTANCE_LUT_SIZE[1]),
                ];
                let (r, mu) = transmittance_r_mu64(&p, uv);
                assert!((6360.0 - 1e-9..=6460.0 + 1e-9).contains(&r) && mu.abs() <= 1.0);
                let back = transmittance_uv64(&p, r, mu);
                worst = worst
                    .max((back[0] - uv[0]).abs())
                    .max((back[1] - uv[1]).abs());
            }
        }
        assert!(worst < 1e-4, "worst {worst}");
        // The ends: the ground looking at the horizon, and the top looking up.
        let uv = transmittance_uv(&p, 6360.0, 0.0);
        assert!((uv[0] - (1.0 - 0.5 / 256.0)).abs() < 1e-4 && (uv[1] - 0.5 / 64.0).abs() < 1e-4);
        let uv = transmittance_uv(&p, 6460.0, 1.0);
        assert!((uv[0] - 0.5 / 256.0).abs() < 1e-4 && (uv[1] - (1.0 - 0.5 / 64.0)).abs() < 1e-4);
    }

    #[test]
    fn sky_view_mapping_round_trips() {
        let p = AtmosphereParams::default();
        let frame = SkyViewFrame::toward(Vec3::new(0.3, 0.5, -0.8));
        assert!(frame.x.dot(frame.z).abs() < 1e-6 && (frame.x.length() - 1.0).abs() < 1e-6);
        for r in [6360.001, 6360.5, 6372.0, 6440.0] {
            let mut worst = 0.0f64;
            for i in 0..=30 {
                for j in 0..=30 {
                    // Clear of the azimuth seam's two ends, which are one direction.
                    let uv = [
                        unit_to_coord(0.01 + 0.98 * f64::from(i) / 30.0, SKY_VIEW_LUT_SIZE[0]),
                        unit_to_coord(f64::from(j) / 30.0, SKY_VIEW_LUT_SIZE[1]),
                    ];
                    let (dir, below) = sky_view_dir64(&p, r, &frame, uv);
                    assert!((length(dir) - 1.0).abs() < 1e-6);
                    // Below the table's horizon is below the real one.
                    if j != 15 {
                        assert_eq!(below, hits_ground(6360.0, r, dir[1]), "r {r} uv {uv:?}");
                    }
                    let back = sky_view_uv64(&p, r, &frame, dir);
                    // The zenith and the nadir hold every azimuth.
                    if j != 0 && j != 30 {
                        worst = worst.max((back[0] - uv[0]).abs());
                    }
                    worst = worst.max((back[1] - uv[1]).abs());
                }
            }
            assert!(worst < 1e-4, "r {r}: worst {worst}");
        }
        // The sun's azimuth is the middle of the table, and the horizon its middle row.
        let level = sky_view_uv(&p, 6360.5, &frame, Vec3::new(0.3, 0.0, -0.8));
        assert!((level[0] - 0.5).abs() < 1e-4, "{level:?}");
        let (zenith_horizon, _) = horizon(&p, 6360.5);
        let at_horizon = Vec3::new(
            (zenith_horizon.sin() * 0.3 / 0.854_4) as f32,
            zenith_horizon.cos() as f32,
            (zenith_horizon.sin() * -0.8 / 0.854_4) as f32,
        );
        let uv = sky_view_uv(&p, 6360.5, &frame, at_horizon);
        assert!((uv[1] - 0.5).abs() < 2e-3, "{uv:?}");
    }

    /// The vertical optical depth has a closed form: each exponential layer's coefficient
    /// times its scale height (less what lies above the top), and the ozone tent's area.
    #[test]
    fn vertical_optical_depth_matches_its_closed_form() {
        let p = AtmosphereParams::default();
        let top = 100.0f64;
        let layer = |h: f64| h * (1.0 - (-top / h).exp());
        let t = transmittance_to_top(&p, 6360.0, 1.0);
        for c in 0..3 {
            let tau = f64::from(p.rayleigh_scattering[c]) * layer(8.0)
                + f64::from(p.mie_scattering + p.mie_absorption) * layer(1.2)
                + f64::from(p.ozone_absorption[c]) * 15.0;
            let got = -f64::from(t[c]).ln();
            assert!(rel(got, tau) < 0.01, "channel {c}: {got} against {tau}");
        }
        // The table agrees with the integral it was built from.
        let luts = AtmosphereLuts::build(&p);
        for (r, mu) in [
            (6360.0, 1.0),
            (6360.2, 0.3),
            (6365.0, 0.05),
            (6400.0, -0.05),
        ] {
            let direct = transmittance_to_top(&p, r, mu);
            let table = luts.transmittance(r, mu);
            for c in 0..3 {
                assert!(
                    rel(f64::from(table[c]), f64::from(direct[c])) < 0.01,
                    "r {r} mu {mu}: {table:?} against {direct:?}"
                );
            }
        }
    }

    /// With the sun well up the air is a flat slab: the optical depth grows as one over the
    /// sine of the elevation.
    #[test]
    fn transmittance_follows_the_air_mass_at_high_sun() {
        let p = AtmosphereParams::default();
        let zenith = transmittance_to_top(&p, 6360.0, 1.0);
        for elevation_deg in [60.0f64, 30.0, 20.0] {
            let mu = elevation_deg.to_radians().sin();
            let t = transmittance_to_top(&p, 6360.0, mu as f32);
            for c in 0..3 {
                let want = f64::from(zenith[c]).powf(1.0 / mu);
                assert!(
                    rel(f64::from(t[c]), want) < 0.02,
                    "{elevation_deg} degrees, channel {c}: {} against {want}",
                    t[c]
                );
            }
        }
        // Lower is dimmer and redder, all the way to the horizon.
        let mut last = zenith;
        for elevation_deg in [45.0f32, 15.0, 5.0, 1.0, 0.0] {
            let t = transmittance_to_top(&p, 6360.0, elevation_deg.to_radians().sin());
            assert!(t[0] < last[0] && t[1] < last[1] && t[2] < last[2]);
            assert!(t[0] / t[2] > last[0] / last[2], "{elevation_deg}: {t:?}");
            last = t;
        }
    }

    #[test]
    fn phase_functions_integrate_to_one() {
        let n = 20_000;
        for g in [0.0f64, 0.5, 0.8] {
            let (mut rayleigh, mut mie) = (0.0, 0.0);
            for i in 0..n {
                let cos = -1.0 + 2.0 * (f64::from(i) + 0.5) / f64::from(n);
                let w = std::f64::consts::TAU * 2.0 / f64::from(n);
                rayleigh += rayleigh_phase64(cos) * w;
                mie += mie_phase64(cos, g) * w;
            }
            assert!((rayleigh - 1.0).abs() < 1e-4, "{rayleigh}");
            assert!((mie - 1.0).abs() < 1e-3, "g {g}: {mie}");
        }
    }

    /// Cosine-weighted integral of `f` over the hemisphere about +Y (`up`) or -Y.
    fn irradiance(up: bool, f: impl Fn(Vec3) -> [f32; 3]) -> [f64; 3] {
        let (rings, segments) = (24, 48);
        let mut sum = [0.0f64; 3];
        for ring in 0..rings {
            // Equal steps in cos^2, so every sample has the same cosine-weighted share.
            let cos_t = ((f64::from(ring) + 0.5) / f64::from(rings)).sqrt();
            let sin_t = (1.0 - cos_t * cos_t).sqrt();
            for seg in 0..segments {
                let phi = (f64::from(seg) + 0.5) / f64::from(segments) * std::f64::consts::TAU;
                let y = if up { cos_t } else { -cos_t };
                let l = f(Vec3::new(
                    (sin_t * phi.cos()) as f32,
                    y as f32,
                    (sin_t * phi.sin()) as f32,
                ));
                for c in 0..3 {
                    sum[c] += f64::from(l[c]);
                }
            }
        }
        sum.map(|s| s * std::f64::consts::PI / f64::from(rings * segments))
    }

    /// In air that only scatters, over a black ground, no light is lost: what the sun sends
    /// down on a square metre leaves again as the direct beam and the sky's light at the
    /// ground, and as the light the air sends back to space.
    #[test]
    fn a_scattering_atmosphere_conserves_energy() {
        let p = AtmosphereParams {
            mie_absorption: 0.0,
            ozone_absorption: [0.0; 3],
            ground_albedo: [0.0; 3],
            ..AtmosphereParams::default()
        };
        let luts = AtmosphereLuts::build(&p);
        for elevation_deg in [90.0f32, 60.0, 40.0] {
            let mu = elevation_deg.to_radians().sin();
            let sun = AtmosphereLight {
                to_light: Vec3::new((1.0 - mu * mu).sqrt(), mu, 0.0),
                illuminance: [1.0; 3],
            };
            let direct = transmittance_to_top(&p, 6360.0, mu);
            let down = irradiance(true, |d| sky_luminance(&luts, &[sun], 0.0, d, 48));
            let up = irradiance(false, |d| sky_luminance(&luts, &[sun], 99.99, d, 48));
            for c in 0..3 {
                let out = f64::from(direct[c] * mu) + down[c] + up[c];
                assert!(
                    rel(out, f64::from(mu)) < 0.05,
                    "{elevation_deg} degrees, channel {c}: {out} of {mu} \
                     (direct {}, down {}, up {})",
                    direct[c] * mu,
                    down[c],
                    up[c]
                );
            }
        }
    }

    #[test]
    fn multi_scattering_brightens_the_sky_and_stays_bounded() {
        let luts = AtmosphereLuts::build(&AtmosphereParams::default());
        for (r, mu) in [(6360.0, 1.0), (6360.0, 0.2), (6370.0, 0.5), (6360.0, -0.1)] {
            let m = luts.multi_scatter(r, mu);
            assert!(m.iter().all(|v| v.is_finite() && *v >= 0.0), "{m:?}");
            // Per lux of sun: far below the 1 / pi of a white surface.
            assert!(m[2] < 0.2, "{m:?}");
        }
        // More light is scattered again in blue than in red, and more by day than at dusk.
        let noon = luts.multi_scatter(6360.0, 1.0);
        let dusk = luts.multi_scatter(6360.0, 0.0);
        assert!(noon[2] > noon[0] && noon[1] > dusk[1] && dusk[1] > 0.0);
    }

    #[test]
    fn the_day_sky_is_blue_and_the_low_sun_red() {
        let sky = AtmosphereSky::default();
        let luts = AtmosphereLuts::build(&sky.params);
        let at = |elevation_deg: f32| SkyInputs {
            to_sun: Vec3::new(
                elevation_deg.to_radians().cos(),
                elevation_deg.to_radians().sin(),
                0.0,
            ),
            ..SkyInputs::default()
        };
        let noon = at(60.0);
        let zenith = sky_luminance(&luts, &sky.lights(&noon), 0.0, Vec3::Y, 32);
        // A clear zenith is a few thousand nits and blue.
        let nits = luma(zenith);
        assert!(nits > 1_000.0 && nits < 8_000.0, "{nits}");
        assert!(zenith[2] > zenith[1] && zenith[1] > zenith[0], "{zenith:?}");
        // The horizon is brighter and whiter than the zenith.
        let horizon = sky_luminance(
            &luts,
            &sky.lights(&noon),
            0.0,
            Vec3::new(-1.0, 0.03, 0.0),
            32,
        );
        assert!(luma(horizon) > nits && horizon[0] / horizon[2] > zenith[0] / zenith[2]);

        // The sun on the ground: about 100 000 lux and near white overhead, a few thousand
        // and red at five degrees, gone below the horizon.
        let high = ground_light(&sky, &at(90.0), 0.0);
        assert_eq!(high.body, SkyBody::Sun);
        assert!(
            high.illuminance_lux > 95_000.0 && high.illuminance_lux < 115_000.0,
            "{high:?}"
        );
        assert!(high.color[0] > high.color[2] && high.color[0] / high.color[2] < 1.4);
        let low = ground_light(&sky, &at(5.0), 0.0);
        assert!(
            low.illuminance_lux > 5_000.0 && low.illuminance_lux < 40_000.0,
            "{low:?}"
        );
        assert!(low.color[0] / low.color[2] > 2.5, "{low:?}");
        let set = ground_light(&sky, &at(-5.0), 0.0);
        assert_eq!(set.illuminance_lux, 0.0);
        // From a mountain the same low sun crosses less air.
        assert!(ground_light(&sky, &at(5.0), 4_000.0).illuminance_lux > low.illuminance_lux);

        // The disc: clamped to the half-float limit, white at noon and red at sunset.
        let disc_noon = atmosphere_radiance(&sky, &noon, &luts, 0.0, noon.to_sun, 32);
        assert!(disc_noon[0] > SUN_DISC_MAX_NITS * 0.9 && disc_noon[2] > SUN_DISC_MAX_NITS * 0.6);
        let dusk = at(0.5);
        let disc_dusk = atmosphere_radiance(&sky, &dusk, &luts, 0.0, dusk.to_sun, 32);
        assert!(
            disc_dusk[0] > SUN_DISC_MAX_NITS * 0.9 && disc_dusk[2] < disc_dusk[0] * 0.2,
            "{disc_dusk:?}"
        );
        assert!(disc_dusk.iter().all(|v| *v <= SUN_DISC_MAX_NITS * 1.001));
    }

    #[test]
    fn the_moon_lights_the_night_and_shows_its_phase() {
        assert!((moon_illuminance_lux(0.5) - 0.263).abs() < 0.01);
        // A quarter moon gives about a tenth of the full moon's light, a new moon almost none.
        let quarter = moon_illuminance_lux(0.25) / moon_illuminance_lux(0.5);
        assert!(quarter > 0.05 && quarter < 0.15, "{quarter}");
        assert!(moon_illuminance_lux(0.0) < 1e-4);
        assert_eq!(moon_illuminance_lux(0.25), moon_illuminance_lux(0.75));

        let sky = AtmosphereSky::default();
        let luts = AtmosphereLuts::build(&sky.params);
        let night = SkyInputs {
            to_sun: Vec3::new(0.0, -0.6, 0.8),
            to_moon: Vec3::new(0.0, 0.6, -0.8),
            moon_phase: 0.5,
            ..SkyInputs::default()
        };
        let light = ground_light(&sky, &night, 0.0);
        assert_eq!(light.body, SkyBody::Moon);
        assert!(
            light.illuminance_lux > 0.1 && light.illuminance_lux < 0.3,
            "{light:?}"
        );
        // The moonlit sky is dark but not black, and blue like the day's.
        let zenith = sky_luminance(&luts, &sky.lights(&night), 0.0, Vec3::Y, 32);
        assert!(luma(zenith) > 1e-4 && luma(zenith) < 0.05 && zenith[2] > zenith[0]);
        // The full disc is lit across; a moon beside the sun shows only earthshine.
        let full = atmosphere_radiance(&sky, &night, &luts, 0.0, night.to_moon, 32);
        assert!(luma(full) > 2_000.0 && luma(full) < 6_000.0, "{full:?}");
        let new = SkyInputs {
            to_sun: Vec3::new(0.05, 0.6, -0.8).normalize_or_zero(),
            moon_phase: 0.0,
            ..night
        };
        let no_sun = AtmosphereSky {
            sun_disc: false,
            ..sky
        };
        let dark = atmosphere_radiance(&no_sun, &new, &luts, 0.0, new.to_moon, 32);
        let behind = sky_luminance(&luts, &no_sun.lights(&new), 0.0, new.to_moon, 32);
        assert!(
            (luma(dark) - luma(behind)).abs() < 1.0,
            "{dark:?} {behind:?}"
        );
        // A half moon: the side toward the sun is lit, the other is not.
        let half = SkyInputs {
            to_sun: Vec3::new(1.0, 0.0, 0.0),
            to_moon: Vec3::new(0.0, 0.6, -0.8),
            moon_phase: 0.25,
            ..night
        };
        let r = MOON_ANGULAR_RADIUS_RAD * 0.6;
        let toward = (half.to_moon + Vec3::new(r, 0.0, 0.0)).normalize_or_zero();
        let away = (half.to_moon - Vec3::new(r, 0.0, 0.0)).normalize_or_zero();
        let lit = atmosphere_radiance(&no_sun, &half, &luts, 0.0, toward, 32);
        let unlit = atmosphere_radiance(&no_sun, &half, &luts, 0.0, away, 32);
        let behind = luma(sky_luminance(&luts, &no_sun.lights(&half), 0.0, away, 32));
        assert!(
            luma(lit) - behind > 1_000.0 && (luma(unlit) - behind).abs() < 1.0,
            "{lit:?} {unlit:?} over {behind}"
        );
    }

    #[test]
    fn refraction_lifts_the_horizon_and_leaves_the_zenith() {
        assert!((refracted_elevation_deg(0.0) - 0.575).abs() < 0.02);
        assert!((refracted_elevation_deg(10.0) - 10.09).abs() < 0.01);
        assert!((refracted_elevation_deg(90.0) - 90.0).abs() < 1e-3);
        assert_eq!(refracted_elevation_deg(-10.0), -10.0);
        // It never reorders two elevations.
        let mut last = refracted_elevation_deg(-3.0);
        for i in 1..=930 {
            let e = refracted_elevation_deg(-3.0 + i as f32 * 0.1);
            assert!(e > last, "at {}", -3.0 + i as f32 * 0.1);
            last = e;
        }
    }

    #[test]
    fn weather_thickens_the_haze_and_whitens_the_ground() {
        use euc_weather::{CelestialSettings, WeatherKind, WorldClock};
        let celestial = euc_weather::celestial(
            &WorldClock::at(0, 172, 12.0),
            &CelestialSettings::new(45.0, 0.0),
        );
        let clear = SkyInputs::from_weather(&celestial, &WeatherState::default(), 0.0);
        assert_eq!(clear.haze, 1.0);
        assert!(clear.to_sun.y > 0.8 && (clear.to_sun.length() - 1.0).abs() < 1e-5);
        assert!(clear.to_sun.y >= celestial.sun.direction().y);
        assert_eq!(clear.moon_phase, celestial.moon_phase);
        let fog = WeatherState::of_kind(WeatherKind::Fog, 1.0, 8.0, 0.95);
        let foggy = SkyInputs::from_weather(&celestial, &fog, 1.0);
        assert!(foggy.haze > 2.5 && foggy.cloud_cover >= clear.cloud_cover);
        // Fog itself is the volumetric fog's medium, not haze (ENV-05).
        let mut dry_fog = fog;
        dry_fog.humidity = 0.5;
        assert_eq!(SkyInputs::from_weather(&celestial, &dry_fog, 0.0).haze, 1.0);
        let sky = AtmosphereSky::default();
        let hazy = sky.params_for(&foggy);
        assert!(hazy.mie_scattering > sky.params.mie_scattering * 2.5);
        assert_eq!(hazy.ground_albedo, sky.snow_albedo);
        assert_eq!(sky.params_for(&clear), sky.params);
        // Haze dims and reddens the sun.
        let (a, b) = (
            ground_light(&sky, &clear, 0.0),
            ground_light(&sky, &foggy, 0.0),
        );
        assert!(b.illuminance_lux < a.illuminance_lux * 0.99);
        // Broken values are cleaned, not passed on.
        let broken = SkyInputs {
            haze: f32::NAN,
            snow_cover: f32::INFINITY,
            ..clear
        };
        assert_eq!(sky.params_for(&broken), sky.params);
        assert!(sky.params.close_to(&sky.params, 0.0));
        assert!(!sky.params.close_to(&hazy, 0.005));
    }

    #[test]
    fn aerial_perspective_grows_with_distance() {
        let sky = AtmosphereSky::default();
        let luts = AtmosphereLuts::build(&sky.params);
        let lights = sky.lights(&SkyInputs::default());
        let dir = Vec3::new(-0.5, 0.02, 0.3);
        let (near, t_near) = aerial_perspective(&luts, &lights, 0.002, dir, 1.0, 16);
        let (far, t_far) = aerial_perspective(&luts, &lights, 0.002, dir, 30.0, 64);
        assert!(luma(far) > luma(near) * 5.0 && t_far < t_near && t_near < 1.0);
        assert!(
            t_near > 0.97 && t_far > 0.4 && t_far < 0.9,
            "{t_near} {t_far}"
        );
        // Blue comes in first.
        assert!(near[2] > near[0]);
        // Nothing at no distance.
        let (zero, t) = aerial_perspective(&luts, &lights, 0.002, dir, 0.0, 4);
        assert_eq!((zero, t), ([0.0; 3], 1.0));
        // Slices crowd toward the eye.
        assert!(aerial_slice_km(0, 64.0) < 0.05 && (aerial_slice_km(31, 64.0) - 62.0).abs() < 0.1);
    }
}
