//! The analytic sky as a function of view direction, and ray-integrated height fog. These are
//! the CPU references of the GPU pass in [`crate::EnvironmentFeature`]; the WGSL mirrors them
//! line by line. Radiance is in nits, like lighting's lit HDR.

use euc_math::Vec3;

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

/// Nits of daytime sky per lux of sun in [`SkyBrightness::Sun`]: a 100 000 lux sun gives an
/// 8 000 nit sky.
pub const DEFAULT_NITS_PER_LUX: f32 = 0.08;

/// Where the drawn sky's brightness and tint come from. The sky's shape (the gradient, the glow
/// around the sun and the darker ground) is the same in every mode; the sun disc always comes
/// from the sun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkyBrightness {
    /// From the sun: `nits_per_lux` times its illuminance, dimmed as it sets down to
    /// [`AnalyticSky::night_floor`]. With [`crate::EnvironmentFeature::with_lighting`] the
    /// feature hands lighting the matching ambient.
    Sun { nits_per_lux: f32 },
    /// Matches two hemisphere radiances in nits, per channel: the sky's cosine-weighted average
    /// over the upper hemisphere is `upper`, and over the lower one `lower`. What lighting's
    /// `SkyLight::radiance` gives. With lighting the feature hands lighting the same pair.
    Hemispheres { upper: [f32; 3], lower: [f32; 3] },
    /// Lighting's sky light, read every frame: a `SkyLight` component, else
    /// `LightingHandle::set_sky`. The sky is drawn as [`SkyBrightness::Hemispheres`] of it and
    /// the feature leaves lighting's sky alone. Needs
    /// [`crate::EnvironmentFeature::with_lighting`]; until lighting has a sky, and in the CPU
    /// references, it is [`SkyBrightness::Sun`] at [`DEFAULT_NITS_PER_LUX`].
    Lighting,
}

impl Default for SkyBrightness {
    fn default() -> Self {
        Self::Sun {
            nits_per_lux: DEFAULT_NITS_PER_LUX,
        }
    }
}

/// An art-directed colour ramp for [`AnalyticSky`], in place of the `sky_rgb` ramp: a sunset's
/// orange band toward the sun, a pink or lavender horizon away from it, and the zenith colour
/// overhead, with a glow around the sun of chosen width.
///
/// The colours are relative linear RGB about 0.2 to 1, like `sky_rgb`'s: the sky's brightness
/// still comes from [`AnalyticSky::brightness`], so [`SkyBrightness::Hemispheres`] and
/// [`sky_ambient`] keep working with the new shape, and fog's in-scatter, which is the horizon
/// sky in the view's azimuth, picks up the horizon colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyGradient {
    /// Colour straight up.
    pub zenith: [f32; 3],
    /// Colour at the horizon away from the sun.
    pub horizon: [f32; 3],
    /// Colour at the horizon toward the sun (the sunset band). It blends with `horizon` by
    /// azimuth: `((dot(flat_dir, flat_sun) + 1) / 2) ^ sun_side_power`.
    pub horizon_sun: [f32; 3],
    /// How tightly the band hugs the sun's side of the sky: larger is narrower.
    pub sun_side_power: f32,
    /// How fast the horizon colour gives way to the zenith going up: the horizon's weight is
    /// `(1 - max(d.y, 0)) ^ falloff`. Larger keeps the band thin.
    pub falloff: f32,
    /// Strength of the glow around the sun, in the `horizon_sun` colour; replaces
    /// [`AnalyticSky::glow`].
    pub glow: f32,
    /// Exponent of the glow's falloff, `((cos + 1) / 2) ^ glow_power`: 32 is the plain sky's
    /// tight glow, about 6 to 8 a wide warm one.
    pub glow_power: f32,
}

impl Default for SkyGradient {
    /// A golden-hour sky: a soft blue zenith, a pink horizon and an orange band toward the sun.
    fn default() -> Self {
        Self {
            zenith: [0.45, 0.5, 0.8],
            horizon: [1.0, 0.62, 0.55],
            horizon_sun: [1.0, 0.45, 0.15],
            sun_side_power: 2.0,
            falloff: 5.0,
            glow: 3.0,
            glow_power: 6.0,
        }
    }
}

impl SkyGradient {
    /// The values with every factor finite and non-negative, as the GPU pass gets them.
    pub(crate) fn cleaned(&self) -> Self {
        let c = |v: [f32; 3]| non_negative3(v);
        let f = |v: f32, fallback: f32| if v.is_finite() { v.max(0.0) } else { fallback };
        Self {
            zenith: c(self.zenith),
            horizon: c(self.horizon),
            horizon_sun: c(self.horizon_sun),
            sun_side_power: f(self.sun_side_power, 2.0),
            falloff: f(self.falloff, 5.0),
            glow: f(self.glow, 0.0),
            glow_power: f(self.glow_power, 32.0).max(1.0),
        }
    }

    /// The horizon colour along the flat azimuth of `d`, with the sun at `s`.
    fn horizon_at(&self, s: Vec3, d: Vec3) -> [f32; 3] {
        let flat = |v: Vec3| {
            let f = Vec3::new(v.x, 0.0, v.z);
            if f.length() < 1e-6 {
                Vec3::ZERO
            } else {
                f.normalize_or_zero()
            }
        };
        let side = ((flat(d).dot(flat(s)) + 1.0) * 0.5)
            .clamp(0.0, 1.0)
            .powf(self.sun_side_power);
        mix3(self.horizon, self.horizon_sun, side)
    }
}

/// The analytic sky: the crate's `sky_rgb` colour at the zenith, whiter toward the horizon (or
/// a [`SkyGradient`]'s colours), a glow around the sun, dimmer ground below the horizon, and
/// the sun disc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnalyticSky {
    /// How bright the sky is, and its tint.
    pub brightness: SkyBrightness,
    /// How bright the sky that lights the scene is, when it should differ from the drawn one:
    /// lighting's ambient (and [`sky_ambient`]) uses this brightness instead, with the same
    /// shape. `None`, the default, lights the scene with the drawn sky. An art control: a sky
    /// that must read as a saturated blue through the tonemapper would tint every shadow if it
    /// lit them too. In [`SkyBrightness::Lighting`] lighting owns the ambient and this is unused.
    pub ambient: Option<SkyBrightness>,
    /// Share of the daytime brightness left at night, in [`SkyBrightness::Sun`].
    pub night_floor: f32,
    /// Strength of the glow around the sun.
    pub glow: f32,
    /// Ground brightness below the horizon, as a share of the horizon.
    pub ground_albedo: f32,
    pub sun_disc: bool,
    /// An art-directed colour ramp in place of the `sky_rgb` one. `None`, the default, is the
    /// plain sky.
    pub gradient: Option<SkyGradient>,
}

impl Default for AnalyticSky {
    fn default() -> Self {
        Self {
            brightness: SkyBrightness::default(),
            ambient: None,
            night_floor: 0.002,
            glow: 2.0,
            ground_albedo: 0.25,
            sun_disc: true,
            gradient: None,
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

/// The sky's shape along unit `d`, before [`SkyScale`]: unitless, about 0.2 to 1 overhead.
fn sky_shape(sky: &AnalyticSky, s: Vec3, sun_color: [f32; 3], d: Vec3) -> [f32; 3] {
    if let Some(gradient) = sky.gradient {
        return gradient_shape(sky, &gradient.cleaned(), s, sun_color, d);
    }
    let base = sky_rgb(s.y);
    let top = base[0].max(base[1]).max(base[2]);
    let horizon = mix3(base, [top * 1.3, top * 1.3, top * 1.35], 0.5);
    let w = (1.0 - d.y.max(0.0)).powi(4);
    let mut c = mix3(base, horizon, w);
    let cos = d.dot(s).clamp(-1.0, 1.0);
    let g = sky.glow.max(0.0) * ((cos + 1.0) * 0.5).powi(32);
    let l = luma(base);
    c = [0, 1, 2].map(|i| c[i] + g * l * sun_color[i]);
    let ground = horizon.map(|h| h * sky.ground_albedo.max(0.0));
    mix3(c, ground, smoothstep(0.0, 0.1, -d.y))
}

/// [`sky_shape`] with a [`SkyGradient`] (already cleaned).
fn gradient_shape(
    sky: &AnalyticSky,
    gradient: &SkyGradient,
    s: Vec3,
    sun_color: [f32; 3],
    d: Vec3,
) -> [f32; 3] {
    let horizon = gradient.horizon_at(s, d);
    let w = (1.0 - d.y.max(0.0)).clamp(0.0, 1.0).powf(gradient.falloff);
    let mut c = mix3(gradient.zenith, horizon, w);
    let cos = d.dot(s).clamp(-1.0, 1.0);
    // The glow takes the sun-side horizon colour, so a strong one reads as a warm haze around
    // the sun rather than a white blob.
    let g = gradient.glow * ((cos + 1.0) * 0.5).powf(gradient.glow_power);
    c = [0, 1, 2].map(|i| c[i] + g * gradient.horizon_sun[i] * sun_color[i]);
    let ground = horizon.map(|h| h * sky.ground_albedo.max(0.0));
    mix3(c, ground, smoothstep(0.0, 0.1, -d.y))
}

/// Share of the shape's upper-hemisphere scale used along `d`: 1 above the horizon, falling to
/// 0 at 0.1 below it, the band where the shape fades to the ground.
fn upper_share(d_y: f32) -> f32 {
    1.0 - smoothstep(0.0, 0.1, -d_y)
}

/// What the sky's shape is multiplied by to give nits, per channel, above the horizon
/// (`upper`) and below it (`lower`); between them it blends over the ground band.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkyScale {
    pub upper: [f32; 3],
    pub lower: [f32; 3],
}

fn non_negative3(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 })
}

/// The [`SkyScale`] for `sky`'s brightness with the sun at `sun`.
pub fn sky_scale(sky: &AnalyticSky, sun: &Sun) -> SkyScale {
    let s = sun_direction(sun.to_sun);
    match sky.brightness {
        SkyBrightness::Hemispheres { upper, lower } => {
            // Per channel, the shape's own hemisphere averages scaled to the targets. The
            // averaging rings stay clear of the horizon band, so each hemisphere sees one scale.
            let (up, down) = hemisphere_averages(|d| sky_shape(sky, s, sun.color, d));
            let ratio =
                |want: [f32; 3], have: [f32; 3]| [0, 1, 2].map(|i| want[i] / have[i].max(1e-6));
            SkyScale {
                upper: ratio(non_negative3(upper), up),
                lower: ratio(non_negative3(lower), down),
            }
        }
        SkyBrightness::Sun { .. } | SkyBrightness::Lighting => {
            let nits_per_lux = match sky.brightness {
                SkyBrightness::Sun { nits_per_lux } => nits_per_lux,
                _ => DEFAULT_NITS_PER_LUX,
            };
            let floor = sky.night_floor.clamp(0.0, 1.0);
            let day = floor + (1.0 - floor) * smoothstep(-0.1, 0.2, s.y);
            let nits = non_negative3([nits_per_lux * sun.illuminance_lux * day; 3]);
            SkyScale {
                upper: nits,
                lower: nits,
            }
        }
    }
}

/// Sky radiance in nits seen along `dir` (any length) with the sun at `sun`.
pub fn sky_radiance(sky: &AnalyticSky, sun: &Sun, dir: Vec3) -> [f32; 3] {
    sky_radiance_scaled(sky, sun, &sky_scale(sky, sun), dir)
}

/// [`sky_radiance`] with the scale already worked out, as the GPU pass gets it.
pub fn sky_radiance_scaled(sky: &AnalyticSky, sun: &Sun, scale: &SkyScale, dir: Vec3) -> [f32; 3] {
    let d = dir.normalize_or_zero();
    let s = sun_direction(sun.to_sun);
    let c = sky_shape(sky, s, sun.color, d);
    let k = upper_share(d.y);
    let mut out =
        [0, 1, 2].map(|i| c[i] * (scale.lower[i] + (scale.upper[i] - scale.lower[i]) * k));
    let cos = d.dot(s).clamp(-1.0, 1.0);
    let r = sun.angular_radius_rad.max(1e-4);
    if sky.sun_disc && cos >= r.cos() && d.y > -0.01 {
        let disc = (sun.illuminance_lux / (std::f32::consts::PI * r * r)).min(SUN_DISC_MAX_NITS);
        out = [0, 1, 2].map(|i| out[i] + disc * sun.color[i]);
    }
    out
}

/// Cosine-weighted average sky radiance over the upper and lower hemispheres, without the sun
/// disc: what lighting's two-colour `SkyLight` wants. It is the sky at
/// [`AnalyticSky::ambient`]'s brightness when that is set.
pub fn sky_ambient(sky: &AnalyticSky, sun: &Sun) -> ([f32; 3], [f32; 3]) {
    let no_disc = AnalyticSky {
        brightness: sky.ambient.unwrap_or(sky.brightness),
        ambient: None,
        sun_disc: false,
        ..*sky
    };
    let scale = sky_scale(&no_disc, sun);
    hemisphere_averages(|d| sky_radiance_scaled(&no_disc, sun, &scale, d))
}

/// Cosine-weighted averages of `f` over the upper and lower hemispheres, on 128 rays each in
/// equal-area rings. The lowest ring is about 14 degrees off the horizon.
fn hemisphere_averages(f: impl Fn(Vec3) -> [f32; 3]) -> ([f32; 3], [f32; 3]) {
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
            let a = f(Vec3::new(x, cos_t, z));
            let b = f(Vec3::new(x, -cos_t, z));
            for i in 0..3 {
                up[i] += a[i];
                down[i] += b[i];
            }
            weight += 1.0;
        }
    }
    (up.map(|v| v / weight), down.map(|v| v / weight))
}

/// What the height fog's [`HeightFog::height`] is measured from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FogReference {
    /// World height: a layer that sits at one altitude, thinning over hills and pooling in
    /// valleys.
    #[default]
    World,
    /// Height relative to the camera: the layer is at `eye_y + height`, so the haze a view sees
    /// is the same at every camera altitude (a negative height puts the layer below the eye).
    Camera,
}

/// Haze that depends only on distance: none nearer than `start_m`, then extinction `density`
/// per metre. The classic open-world haze that makes far ridges pale. It takes the same colour
/// as the height fog (the horizon sky in the view's azimuth, times
/// [`FogSettings::inscatter`]) and adds to its optical depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceFog {
    pub start_m: f32,
    pub density: f32,
}

impl Default for DistanceFog {
    /// Haze from 150 m, half the light gone by about 850 m.
    fn default() -> Self {
        Self {
            start_m: 150.0,
            density: 0.001,
        }
    }
}

impl DistanceFog {
    /// Optical depth over `distance` metres.
    pub fn optical_depth(&self, distance: f32) -> f32 {
        let density = if self.density.is_finite() {
            self.density.max(0.0)
        } else {
            0.0
        };
        density * (distance.max(0.0) - self.start_m.max(0.0)).max(0.0)
    }
}

/// Height fog for the GPU pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogSettings {
    pub enabled: bool,
    /// The crate's height fog: extinction `density / (1 + |y - height|)` per metre.
    pub height_fog: HeightFog,
    /// What `height_fog.height` is measured from.
    pub reference: FogReference,
    /// Distance haze on top of the height fog; `None`, the default, has none.
    pub distance: Option<DistanceFog>,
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
            reference: FogReference::World,
            distance: None,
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

impl FogSettings {
    /// The height fog with its height in world metres for an eye at `eye_y`.
    pub fn height_fog_at(&self, eye_y: f32) -> HeightFog {
        match self.reference {
            FogReference::World => self.height_fog,
            FogReference::Camera => HeightFog {
                height: eye_y + self.height_fog.height,
                ..self.height_fog
            },
        }
    }

    /// Optical depth of all the fog (height and distance) along a ray from `eye_y` with unit
    /// direction y-component `dir_y`, over `distance` metres.
    pub fn optical_depth(&self, eye_y: f32, dir_y: f32, distance: f32) -> f32 {
        let height = fog_optical_depth(self.height_fog_at(eye_y), eye_y, dir_y, distance);
        height + self.distance.map_or(0.0, |d| d.optical_depth(distance))
    }

    /// Share of the light replaced by all the fog along a ray.
    pub fn amount(&self, eye_y: f32, dir_y: f32, distance: f32) -> f32 {
        1.0 - (-self.optical_depth(eye_y, dir_y, distance)).exp()
    }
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
    let amount = fog.amount(eye_y, d.y, distance);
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
    fn brightness_follows_the_sun_or_two_hemispheres() {
        let sky = AnalyticSky::default();
        let sun = Sun::default();
        // A high sun at 100 000 lux keeps the old 8 000 nit sky.
        assert_eq!(sky_scale(&sky, &sun).upper, [8_000.0; 3]);
        let dir = Vec3::new(-0.3, 0.6, 0.5);
        let full = sky_radiance(&sky, &sun, dir);
        let dim = Sun {
            illuminance_lux: 25_000.0,
            ..sun
        };
        let quarter = sky_radiance(&sky, &dim, dir);
        for i in 0..3 {
            assert!(
                (quarter[i] - full[i] * 0.25).abs() < 1e-3 * full[i],
                "{quarter:?}"
            );
        }

        // Two hemispheres: the ambient lighting would see is exactly them, per channel.
        let upper = [900.0, 1_100.0, 1_500.0];
        let lower = [200.0, 180.0, 150.0];
        let tinted = AnalyticSky {
            brightness: SkyBrightness::Hemispheres { upper, lower },
            ..sky
        };
        let (up, down) = sky_ambient(&tinted, &sun);
        for i in 0..3 {
            assert!((up[i] - upper[i]).abs() < 1e-3 * upper[i], "{up:?}");
            assert!((down[i] - lower[i]).abs() < 1e-3 * lower[i], "{down:?}");
        }
        // The shape stays: whiter toward the horizon, brighter toward the sun.
        let zenith = sky_radiance(&tinted, &sun, Vec3::Y);
        let horizon = sky_radiance(&tinted, &sun, Vec3::new(-1.0, 0.05, 0.0));
        assert!(horizon[0] / horizon[2] > zenith[0] / zenith[2]);
        let toward = sky_radiance(&tinted, &sun, Vec3::new(0.4, 0.5, 0.2));
        let away = sky_radiance(&tinted, &sun, Vec3::new(-0.4, 0.5, -0.2));
        assert!(luma(toward) > luma(away));
        // Twice the hemispheres, twice the sky; the sun disc is the sun's alone.
        let doubled = AnalyticSky {
            brightness: SkyBrightness::Hemispheres {
                upper: upper.map(|v| v * 2.0),
                lower: lower.map(|v| v * 2.0),
            },
            ..sky
        };
        let twice = sky_radiance(&doubled, &sun, dir);
        let once = sky_radiance(&tinted, &sun, dir);
        assert!((twice[1] - once[1] * 2.0).abs() < 1e-3 * once[1]);
        let disc = sky_radiance(&tinted, &sun, sun.to_sun);
        assert!(disc[1] > SUN_DISC_MAX_NITS * 0.9);
        // Negative or broken values draw black, not NaN.
        let broken = AnalyticSky {
            brightness: SkyBrightness::Hemispheres {
                upper: [f32::NAN, -1.0, 5.0],
                lower: [f32::INFINITY, 0.0, 1.0],
            },
            ..sky
        };
        assert!(sky_radiance(&broken, &sun, dir)
            .iter()
            .all(|v| v.is_finite() && *v >= 0.0));

        // A separate ambient lights the scene; the drawn sky stays as it was.
        let lights = SkyBrightness::Hemispheres {
            upper: [500.0, 520.0, 600.0],
            lower: [100.0, 100.0, 90.0],
        };
        let split = AnalyticSky {
            ambient: Some(lights),
            ..tinted
        };
        let (up, down) = sky_ambient(&split, &sun);
        for i in 0..3 {
            assert!(
                (up[i] - [500.0, 520.0, 600.0][i]).abs() < 1e-3 * up[i],
                "{up:?}"
            );
            assert!(
                (down[i] - [100.0, 100.0, 90.0][i]).abs() < 1e-3 * down[i],
                "{down:?}"
            );
        }
        assert_eq!(sky_radiance(&split, &sun, dir), once);

        // The CPU references read lighting's mode as the default sun.
        let lit = AnalyticSky {
            brightness: SkyBrightness::Lighting,
            ..sky
        };
        assert_eq!(sky_radiance(&lit, &sun, dir), full);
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

    /// The plain sky's shape as it was before gradients, written out: `None` must match it.
    fn plain_shape(sky: &AnalyticSky, s: Vec3, sun_color: [f32; 3], d: Vec3) -> [f32; 3] {
        let base = sky_rgb(s.y);
        let top = base[0].max(base[1]).max(base[2]);
        let horizon = mix3(base, [top * 1.3, top * 1.3, top * 1.35], 0.5);
        let w = (1.0 - d.y.max(0.0)).powi(4);
        let mut c = mix3(base, horizon, w);
        let cos = d.dot(s).clamp(-1.0, 1.0);
        let g = sky.glow.max(0.0) * ((cos + 1.0) * 0.5).powi(32);
        let l = luma(base);
        c = [0, 1, 2].map(|i| c[i] + g * l * sun_color[i]);
        let ground = horizon.map(|h| h * sky.ground_albedo.max(0.0));
        mix3(c, ground, smoothstep(0.0, 0.1, -d.y))
    }

    fn sunset_sun() -> Sun {
        let e = 5f32.to_radians();
        Sun {
            to_sun: Vec3::new(e.cos(), e.sin(), 0.0),
            ..Sun::default()
        }
    }

    #[test]
    fn without_a_gradient_the_sky_is_unchanged() {
        let sky = AnalyticSky::default();
        for sun in [Sun::default(), sunset_sun()] {
            let s = sun_direction(sun.to_sun);
            for i in 0..64 {
                let t = i as f32 * 0.7;
                let d = Vec3::new(t.cos(), (t * 0.37).sin(), t.sin() * 0.8).normalize_or_zero();
                assert_eq!(
                    sky_shape(&sky, s, sun.color, d),
                    plain_shape(&sky, s, sun.color, d)
                );
            }
        }
    }

    #[test]
    fn a_gradient_draws_a_sunset_band_toward_the_sun() {
        let sky = AnalyticSky {
            gradient: Some(SkyGradient::default()),
            ..AnalyticSky::default()
        };
        let sun = sunset_sun();
        let zenith = sky_radiance(&sky, &sun, Vec3::Y);
        let toward = sky_radiance(&sky, &sun, Vec3::new(1.0, 0.02, 0.3));
        let away = sky_radiance(&sky, &sun, Vec3::new(-1.0, 0.02, 0.0));
        let warmth = |c: [f32; 3]| c[0] / c[2];
        assert!(
            warmth(toward) > 3.0 * warmth(zenith),
            "toward {toward:?} zenith {zenith:?}"
        );
        // Away from the sun the horizon is the `horizon` colour's hue (pink, not orange).
        let g = SkyGradient::default();
        let hue = |c: [f32; 3]| [c[1] / c[0], c[2] / c[0]];
        let (want, got) = (hue(g.horizon), hue(away));
        assert!(
            (want[0] - got[0]).abs() < 0.08 && (want[1] - got[1]).abs() < 0.08,
            "away {away:?}"
        );
        // Overhead it stays the zenith's blue, warmed a little by the wide glow.
        assert!(
            zenith[2] > 1.4 * zenith[0] && zenith[2] > 1.4 * zenith[1],
            "zenith {zenith:?}"
        );
        // A wider glow: brighter 30 degrees from the sun than the plain sky's tight one.
        let near =
            Vec3::new(30f32.to_radians().cos(), 0.3, 30f32.to_radians().sin()).normalize_or_zero();
        let plain = AnalyticSky {
            glow: 3.0,
            ..AnalyticSky::default()
        };
        let ratio = |sky: &AnalyticSky| {
            let s = sun_direction(sun.to_sun);
            let with = sky_shape(sky, s, sun.color, near);
            let without = sky_shape(
                &AnalyticSky {
                    glow: 0.0,
                    gradient: sky.gradient.map(|g| SkyGradient { glow: 0.0, ..g }),
                    ..*sky
                },
                s,
                sun.color,
                near,
            );
            luma(with) / luma(without)
        };
        assert!(
            ratio(&sky) > ratio(&plain),
            "{} {}",
            ratio(&sky),
            ratio(&plain)
        );
        // Hemisphere brightness still matches its targets with the gradient's shape.
        let upper = [900.0, 700.0, 600.0];
        let lower = [150.0, 120.0, 100.0];
        let tinted = AnalyticSky {
            brightness: SkyBrightness::Hemispheres { upper, lower },
            ..sky
        };
        let (up, down) = sky_ambient(&tinted, &sun);
        for i in 0..3 {
            assert!((up[i] - upper[i]).abs() < 1e-3 * upper[i], "{up:?}");
            assert!((down[i] - lower[i]).abs() < 1e-3 * lower[i], "{down:?}");
        }
        // The fog takes the horizon colour: warmer toward the sun.
        let fog = FogSettings::default();
        let fog_toward = fog_inscatter(&sky, &sun, &fog, Vec3::new(1.0, 0.0, 0.0));
        let fog_away = fog_inscatter(&sky, &sun, &fog, Vec3::new(-1.0, 0.0, 0.0));
        assert!(warmth(fog_toward) > warmth(fog_away));
        // Broken values draw finite, non-negative light.
        let broken = AnalyticSky {
            gradient: Some(SkyGradient {
                zenith: [f32::NAN, -1.0, 1.0],
                falloff: f32::INFINITY,
                glow_power: -3.0,
                ..SkyGradient::default()
            }),
            ..sky
        };
        for d in [Vec3::Y, Vec3::X, Vec3::new(0.3, -0.5, 0.1)] {
            assert!(sky_radiance(&broken, &sun, d)
                .iter()
                .all(|v| v.is_finite() && *v >= 0.0));
        }
    }

    #[test]
    fn camera_fog_is_the_same_at_every_eye_height() {
        let fog = FogSettings {
            height_fog: HeightFog {
                density: 0.01,
                height: -30.0,
            },
            reference: FogReference::Camera,
            ..FogSettings::default()
        };
        for (dir_y, d) in [(0.0, 500.0), (-0.05, 900.0), (0.1, 300.0)] {
            let low = fog.amount(10.0, dir_y, d);
            let high = fog.amount(210.0, dir_y, d);
            assert!((low - high).abs() < 1e-6, "{low} {high}");
            assert!(low > 0.0);
        }
        // Measured from the world, the higher eye sees thinner fog.
        let world = FogSettings {
            reference: FogReference::World,
            height_fog: HeightFog {
                density: 0.01,
                height: 0.0,
            },
            ..fog
        };
        assert!(world.amount(210.0, 0.0, 500.0) < world.amount(10.0, 0.0, 500.0));
        // World reference is the height fog alone, as before.
        assert_eq!(
            world.amount(10.0, 0.1, 300.0),
            fog_amount_ray(world.height_fog, 10.0, 0.1, 300.0)
        );
    }

    #[test]
    fn distance_fog_starts_at_its_distance() {
        let haze = DistanceFog {
            start_m: 150.0,
            density: 0.002,
        };
        let fog = FogSettings {
            height_fog: HeightFog {
                density: 0.0,
                height: 0.0,
            },
            distance: Some(haze),
            ..FogSettings::default()
        };
        assert_eq!(fog.amount(2.0, 0.0, 100.0), 0.0);
        assert_eq!(fog.amount(2.0, 0.0, 150.0), 0.0);
        let far = fog.amount(2.0, 0.0, 650.0);
        assert!((far - (1.0 - (-1.0f32).exp())).abs() < 1e-5, "{far}");
        // It is the same looking up or down, and adds to the height fog.
        assert_eq!(fog.amount(2.0, 0.5, 650.0), far);
        let both = FogSettings {
            height_fog: HeightFog {
                density: 0.01,
                height: 0.0,
            },
            ..fog
        };
        assert!(both.amount(2.0, 0.0, 650.0) > far);
        // Composite blends the far ground toward the in-scatter colour.
        let sky = AnalyticSky::default();
        let sun = Sun::default();
        let lit = [0.0; 3];
        let out = composite(&sky, &sun, &fog, 2.0, Vec3::X, Some((lit, 650.0)));
        let colour = fog_inscatter(&sky, &sun, &fog, Vec3::X);
        assert!((out[1] - colour[1] * far).abs() < 1e-2 * colour[1]);
        // Broken values add nothing.
        let broken = DistanceFog {
            start_m: f32::NAN,
            density: f32::NAN,
        };
        assert_eq!(broken.optical_depth(1000.0), 0.0);
    }

    #[test]
    fn sun_uniform_layout() {
        let bytes = Sun::default().to_bytes();
        let f = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert!((f(0) * f(0) + f(1) * f(1) + f(2) * f(2) - 1.0).abs() < 1e-5);
        assert_eq!(f(7), 100_000.0);
    }
}
