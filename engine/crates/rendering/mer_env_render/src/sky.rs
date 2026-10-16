//! The analytic sky as a function of view direction, and ray-integrated height fog. These are
//! the CPU references of the GPU pass in [`crate::EnvironmentFeature`]; the WGSL mirrors them
//! line by line. Radiance is in nits, like lighting's lit HDR.

use mer_math::Vec3;

use crate::{sky_rgb, HeightFog};

/// Half-float textures hold at most 65504, so the sun disc is clamped below that.
pub const SUN_DISC_MAX_NITS: f32 = 60_000.0;

/// The sun as the sky and fog see it. Lighting publishes the same four values in its
/// `lighting.sun` uniform; without lighting the environment feature uses its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sun {
    /// Unit direction from the ground to the sun.
    pub to_sun: Vec3,
    pub angular_radius_rad: f32,
    /// Linear colour at luminance 1.
    pub color: [f32; 3],
    pub illuminance_lux: f32,
}

impl Default for Sun {
    /// A mid-morning sun, 100 000 lux, the real sun's 0.27° radius.
    fn default() -> Self {
        Self {
            to_sun: Vec3::new(0.4, 0.6, 0.2).normalize_or_zero(),
            angular_radius_rad: 0.004_65,
            color: [1.0, 0.96, 0.9],
            illuminance_lux: 100_000.0,
        }
    }
}

impl Sun {
    /// The 32-byte uniform layout lighting's `lighting.sun` uses: direction to the sun and
    /// angular radius, then linear colour and lux.
    pub fn to_bytes(&self) -> [u8; 32] {
        let d = sun_direction(self.to_sun);
        let values = [
            d.x,
            d.y,
            d.z,
            self.angular_radius_rad,
            self.color[0],
            self.color[1],
            self.color[2],
            self.illuminance_lux,
        ];
        let mut out = [0u8; 32];
        for (i, v) in values.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// The analytic sky: the crate's `sky_rgb` colour at the zenith, whiter toward the horizon, a
/// glow around the sun, dimmer ground below the horizon, and the sun disc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnalyticSky {
    /// Luminance scale of a daytime sky in nits.
    pub luminance_nits: f32,
    /// Share of the daytime brightness left at night.
    pub night_floor: f32,
    /// Strength of the glow around the sun.
    pub glow: f32,
    /// Ground brightness below the horizon, as a share of the horizon.
    pub ground_albedo: f32,
    pub sun_disc: bool,
}

impl Default for AnalyticSky {
    fn default() -> Self {
        Self {
            luminance_nits: 8_000.0,
            night_floor: 0.002,
            glow: 2.0,
            ground_albedo: 0.25,
            sun_disc: true,
        }
    }
}

/// The unit direction to the sun; straight up when `to_sun` is zero, as on the GPU.
fn sun_direction(to_sun: Vec3) -> Vec3 {
    if to_sun.dot(to_sun) < 1e-8 {
        Vec3::Y
    } else {
        to_sun.normalize_or_zero()
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Sky radiance in nits seen along `dir` (any length) with the sun at `sun`.
pub fn sky_radiance(sky: &AnalyticSky, sun: &Sun, dir: Vec3) -> [f32; 3] {
    let d = dir.normalize_or_zero();
    let s = sun_direction(sun.to_sun);
    let base = sky_rgb(s.y);
    let top = base[0].max(base[1]).max(base[2]);
    let horizon = mix3(base, [top * 1.3, top * 1.3, top * 1.35], 0.5);
    let w = (1.0 - d.y.max(0.0)).powi(4);
    let mut c = mix3(base, horizon, w);
    let cos = d.dot(s).clamp(-1.0, 1.0);
    let g = sky.glow * ((cos + 1.0) * 0.5).powi(32);
    let l = luma(base);
    c = [0, 1, 2].map(|i| c[i] + g * l * sun.color[i]);
    let ground = horizon.map(|h| h * sky.ground_albedo);
    c = mix3(c, ground, smoothstep(0.0, 0.1, -d.y));
    let day = sky.night_floor + (1.0 - sky.night_floor) * smoothstep(-0.1, 0.2, s.y);
    let scale = sky.luminance_nits * day;
    let mut out = c.map(|v| v * scale);
    let r = sun.angular_radius_rad.max(1e-4);
    if sky.sun_disc && cos >= r.cos() && d.y > -0.01 {
        let disc = (sun.illuminance_lux / (std::f32::consts::PI * r * r)).min(SUN_DISC_MAX_NITS);
        out = [0, 1, 2].map(|i| out[i] + disc * sun.color[i]);
    }
    out
}

/// Cosine-weighted average sky radiance over the upper and lower hemispheres, without the sun
/// disc: what lighting's two-colour `SkyLight` wants.
pub fn sky_ambient(sky: &AnalyticSky, sun: &Sun) -> ([f32; 3], [f32; 3]) {
    let no_disc = AnalyticSky {
        sun_disc: false,
        ..*sky
    };
    let mut up = [0.0f32; 3];
    let mut down = [0.0f32; 3];
    let mut weight = 0.0f32;
    let (rings, segments) = (8, 16);
    for ring in 0..rings {
        // Equal-area rings in cos^2, so each sample has the same cosine weight.
        let cos_t = ((ring as f32 + 0.5) / rings as f32).sqrt();
        let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
        for seg in 0..segments {
            let phi = (seg as f32 + 0.5) / segments as f32 * std::f32::consts::TAU;
            let (x, z) = (sin_t * phi.cos(), sin_t * phi.sin());
            let a = sky_radiance(&no_disc, sun, Vec3::new(x, cos_t, z));
            let b = sky_radiance(&no_disc, sun, Vec3::new(x, -cos_t, z));
            for i in 0..3 {
                up[i] += a[i];
                down[i] += b[i];
            }
            weight += 1.0;
        }
    }
    (up.map(|v| v / weight), down.map(|v| v / weight))
}

/// Height fog for the GPU pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogSettings {
    pub enabled: bool,
    /// The crate's height fog: extinction `density / (1 + |y - height|)` per metre.
    pub height_fog: HeightFog,
    /// Fog colour as a share of the horizon sky radiance in the view's direction.
    pub inscatter: f32,
    /// Distance the sky counts as, for fog over the sky.
    pub sky_distance_m: f32,
}

impl Default for FogSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            height_fog: HeightFog {
                density: 0.002,
                height: 0.0,
            },
            inscatter: 1.0,
            sky_distance_m: 2_000.0,
        }
    }
}

/// Optical depth of the height fog along a ray from `eye_y` with unit direction y-component
/// `dir_y`, over `distance` metres: the integral of the crate's density profile.
pub fn fog_optical_depth(fog: HeightFog, eye_y: f32, dir_y: f32, distance: f32) -> f32 {
    let density = fog.density.max(0.0);
    let distance = distance.max(0.0);
    let u0 = eye_y - fog.height;
    let rise = dir_y * distance;
    if rise.abs() < 1e-3 {
        let mid = u0 + rise * 0.5;
        return density / (1.0 + mid.abs()) * distance;
    }
    // d/du of sign(u) ln(1 + |u|) is 1 / (1 + |u|).
    let f = |u: f32| u.signum() * u.abs().ln_1p();
    density * (f(u0 + rise) - f(u0)) / dir_y
}

/// Share of the light replaced by fog along a ray. For a level ray it is [`crate::fog_amount`].
pub fn fog_amount_ray(fog: HeightFog, eye_y: f32, dir_y: f32, distance: f32) -> f32 {
    1.0 - (-fog_optical_depth(fog, eye_y, dir_y, distance)).exp()
}

/// The fog's colour along `dir`: the horizon sky in that azimuth, without the disc, scaled.
pub fn fog_inscatter(sky: &AnalyticSky, sun: &Sun, fog: &FogSettings, dir: Vec3) -> [f32; 3] {
    let flat = Vec3::new(dir.x, 0.0, dir.z);
    let flat = if flat.length() < 1e-6 {
        Vec3::new(0.0, 0.0, -1.0)
    } else {
        flat
    };
    let no_disc = AnalyticSky {
        sun_disc: false,
        ..*sky
    };
    sky_radiance(&no_disc, sun, flat).map(|v| v * fog.inscatter.max(0.0))
}

/// What the GPU pass writes for a pixel: `lit` seen through fog over `distance` (the sky's
/// own radiance and [`FogSettings::sky_distance_m`] where nothing was drawn).
pub fn composite(
    sky: &AnalyticSky,
    sun: &Sun,
    fog: &FogSettings,
    eye_y: f32,
    dir: Vec3,
    hit: Option<([f32; 3], f32)>,
) -> [f32; 3] {
    let d = dir.normalize_or_zero();
    let (lit, distance) = hit.unwrap_or((sky_radiance(sky, sun, d), fog.sky_distance_m));
    if !fog.enabled {
        return lit;
    }
    let amount = fog_amount_ray(fog.height_fog, eye_y, d.y, distance);
    let color = fog_inscatter(sky, sun, fog, d);
    [0, 1, 2].map(|i| lit[i] * (1.0 - amount) + color[i] * amount)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fog_amount;

    #[test]
    fn sky_has_a_gradient_a_glow_and_a_disc() {
        let sky = AnalyticSky::default();
        let low = Sun {
            to_sun: Vec3::new(1.0, 0.1, 0.0).normalize_or_zero(),
            ..Sun::default()
        };
        let zenith = sky_radiance(&sky, &low, Vec3::Y);
        let horizon = sky_radiance(&sky, &low, Vec3::new(-1.0, 0.05, 0.0));
        // Whiter toward the horizon: red gains on blue.
        assert!(horizon[0] / horizon[2] > zenith[0] / zenith[2]);
        let toward = sky_radiance(&sky, &low, Vec3::new(1.0, 0.05, 0.3));
        assert!(luma(toward) > luma(horizon) * 1.5);
        let ground = sky_radiance(&sky, &low, Vec3::new(0.0, -1.0, 0.0));
        assert!(luma(ground) < luma(horizon) * 0.5);
        let sun = Sun::default();
        let disc = sky_radiance(&sky, &sun, sun.to_sun);
        assert!(disc[1] > SUN_DISC_MAX_NITS * 0.9 && disc[1].is_finite());
        // Night is dark but not black.
        let night = Sun {
            to_sun: Vec3::new(0.0, -0.5, 1.0).normalize_or_zero(),
            ..sun
        };
        let dark = sky_radiance(&sky, &night, Vec3::Y);
        assert!(luma(dark) > 0.0 && luma(dark) < luma(zenith) * 0.01);
    }

    #[test]
    fn ambient_is_bright_above_and_dim_below() {
        let (up, down) = sky_ambient(&AnalyticSky::default(), &Sun::default());
        assert!(luma(up) > 1000.0 && luma(down) < luma(up) * 0.5 && luma(down) > 0.0);
    }

    #[test]
    fn ray_fog_matches_the_level_formula_and_thins_with_height() {
        let fog = HeightFog {
            density: 0.01,
            height: 2.0,
        };
        for (eye, d) in [(2.0, 50.0), (10.0, 300.0), (-3.0, 7.0)] {
            let level = fog_amount(fog, eye, d);
            assert!((fog_amount_ray(fog, eye, 0.0, d) - level).abs() < 1e-5);
            assert!((fog_amount_ray(fog, eye, 1e-6, d) - level).abs() < 1e-4);
        }
        // More with distance, less looking up, symmetric looking down through the layer.
        let a = fog_amount_ray(fog, 2.0, 0.0, 100.0);
        let b = fog_amount_ray(fog, 2.0, 0.0, 200.0);
        let up = fog_amount_ray(fog, 2.0, 0.3, 200.0);
        assert!(b > a && up < b);
        let down = fog_amount_ray(fog, 2.0, -0.3, 200.0);
        assert!((down - up).abs() < 1e-5);
        // A numeric integral agrees.
        let (eye, dy, dist) = (0.5, 0.2, 80.0);
        let steps = 20_000;
        let tau: f32 = (0..steps)
            .map(|i| {
                let t = (i as f32 + 0.5) / steps as f32 * dist;
                fog.density / (1.0 + (eye + t * dy - fog.height).abs()) * dist / steps as f32
            })
            .sum();
        assert!((fog_optical_depth(fog, eye, dy, dist) - tau).abs() < 1e-3 * tau);
    }

    #[test]
    fn sun_uniform_layout() {
        let bytes = Sun::default().to_bytes();
        let f = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert!((f(0) * f(0) + f(1) * f(1) + f(2) * f(2) - 1.0).abs() < 1e-5);
        assert_eq!(f(7), 100_000.0);
    }
}
