//! Camera effects (POST-07): depth of field, motion blur and the lens and screen effects
//! (chromatic aberration, vignette, flare ghosts, lens dirt and film grain). This module holds
//! their settings and the CPU references of the maths the shaders run. Every effect is off by
//! default, and a stack with all of them off adds no pass and no texture.

use crate::exposure::PhysicalCamera;

/// `r.post.dof`: depth of field on or off.
pub const DOF: &str = "r.post.dof";
/// `r.post.dof_quality`: `gaussian`, `gather` or `bokeh`.
pub const DOF_QUALITY: &str = "r.post.dof_quality";
/// `r.post.mblur`: motion blur on or off.
pub const MOTION_BLUR: &str = "r.post.mblur";
/// `r.post.grain`: film grain on or off.
pub const GRAIN: &str = "r.post.grain";
/// `r.post.chromatic_aberration`: chromatic aberration on or off.
pub const CHROMATIC_ABERRATION: &str = "r.post.chromatic_aberration";
/// `r.post.vignette`: vignette on or off.
pub const VIGNETTE: &str = "r.post.vignette";
/// `r.post.lens_flare`: lens flare ghosts on or off.
pub const LENS_FLARE: &str = "r.post.lens_flare";
/// `r.post.lens_dirt`: lens dirt on or off.
pub const LENS_DIRT: &str = "r.post.lens_dirt";

/// The toggles of this module, in the order the stack turns them off for a profile.
pub const EFFECT_TOGGLES: &[&str] = &[
    DOF,
    MOTION_BLUR,
    GRAIN,
    CHROMATIC_ABERRATION,
    VIGNETTE,
    LENS_FLARE,
    LENS_DIRT,
];

/// How depth of field gathers (`r.post.dof_quality`). Each is the same half-resolution gather
/// with more rings of taps; `Bokeh` also weights bright samples up so highlights keep the
/// shape of the aperture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DofQuality {
    /// One ring of 8 taps: the low tier.
    Gaussian,
    /// Two rings, 24 taps.
    #[default]
    Gather,
    /// Three rings, 48 taps, with bright samples weighted up.
    Bokeh,
}

impl DofQuality {
    pub fn key(self) -> &'static str {
        match self {
            DofQuality::Gaussian => "gaussian",
            DofQuality::Gather => "gather",
            DofQuality::Bokeh => "bokeh",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "gaussian" => Some(DofQuality::Gaussian),
            "gather" => Some(DofQuality::Gather),
            "bokeh" => Some(DofQuality::Bokeh),
            _ => None,
        }
    }

    /// Rings of taps around the centre; ring `i` (from 1) has `8 * i` taps.
    pub fn rings(self) -> u32 {
        match self {
            DofQuality::Gaussian => 1,
            DofQuality::Gather => 2,
            DofQuality::Bokeh => 3,
        }
    }

    /// Taps a pixel reads in the gather, the centre included.
    pub fn taps(self) -> u32 {
        1 + 4 * self.rings() * (self.rings() + 1)
    }
}

/// Depth of field from a thin lens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DofSettings {
    pub enabled: bool,
    pub quality: DofQuality,
    /// Distance from the camera to the plane in focus, in metres.
    pub focus_distance_m: f32,
    /// The lens: aperture, focal length and sensor height set the circle of confusion. Use
    /// [`crate::PostStack::set_camera`] to share one camera with exposure and motion blur.
    pub camera: PhysicalCamera,
    /// The largest circle of confusion, as a diameter in shares of the view height. It bounds
    /// the gather's reach and so its cost.
    pub max_coc: f32,
}

impl Default for DofSettings {
    /// Off; a 50 mm f/2.8 lens on a full-frame sensor focused at 5 m.
    fn default() -> Self {
        Self {
            enabled: false,
            quality: DofQuality::Gather,
            focus_distance_m: 5.0,
            camera: PhysicalCamera {
                aperture_f: 2.8,
                focal_length_mm: 50.0,
                ..PhysicalCamera::default()
            },
            max_coc: 0.03,
        }
    }
}

impl DofSettings {
    /// The circle of confusion of a point infinitely far away, as a diameter in shares of the
    /// view height: `f² / (N (s − f))` over the sensor height, with `s` the focus distance.
    /// The shader multiplies it by `(d − s) / d` for a point at distance `d`.
    pub fn coc_at_infinity(&self) -> f32 {
        let f = self.camera.focal_length_mm.max(1.0);
        let n = self.camera.aperture_f.max(0.5);
        let focus_mm = (self.focus_distance_m * 1000.0).max(f + 1.0);
        let sensor = self.camera.sensor_mm[1].max(1.0);
        f * f / (n * (focus_mm - f)) / sensor
    }

    /// The signed circle of confusion of a point `distance_m` away, as a diameter in shares of
    /// the view height: negative in front of the focus plane, positive behind it, zero on it,
    /// and never past [`Self::max_coc`].
    pub fn coc(&self, distance_m: f32) -> f32 {
        let d = distance_m.max(1e-4);
        let coc = self.coc_at_infinity() * (d - self.focus_distance_m) / d;
        coc.clamp(-self.max_coc, self.max_coc)
    }
}

/// Motion blur along the motion vectors (tile maximum and neighbour maximum, after McGuire
/// 2012).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionBlurSettings {
    pub enabled: bool,
    /// How long the shutter is open, as an angle: 360 blurs over the whole frame's motion, 180
    /// over half of it.
    pub shutter_angle_deg: f32,
    /// The longest blur either side of a pixel, in shares of the view height.
    pub max_blur: f32,
    /// Taps along the blur.
    pub samples: u32,
    /// How much of the camera's own motion blurs, 0 to 1. 0 blurs only what moves in the world.
    pub camera_scale: f32,
    /// How much of objects' motion blurs, 0 to 1.
    pub object_scale: f32,
}

impl Default for MotionBlurSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            shutter_angle_deg: 180.0,
            max_blur: 0.03,
            samples: 9,
            camera_scale: 1.0,
            object_scale: 1.0,
        }
    }
}

impl MotionBlurSettings {
    /// The share of a frame's motion the shutter is open for.
    pub fn shutter_fraction(&self) -> f32 {
        (self.shutter_angle_deg / 360.0).clamp(0.0, 1.0)
    }

    /// The shutter angle of a camera whose shutter is open `shutter_s` seconds of a frame
    /// `frame_s` long.
    pub fn angle_from_shutter(shutter_s: f32, frame_s: f32) -> f32 {
        (shutter_s / frame_s.max(1e-6) * 360.0).clamp(0.0, 360.0)
    }

    /// How far a pixel blurs either side, in output pixels, when it moved `motion_px` this
    /// frame in a view `height_px` high: half the motion during the open shutter, capped.
    pub fn blur_radius_px(&self, motion_px: f32, height_px: f32) -> f32 {
        (0.5 * self.shutter_fraction() * motion_px.abs()).min(self.max_blur * height_px)
    }
}

/// Lens and screen effects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensSettings {
    /// Red and blue split radially (`r.post.chromatic_aberration`).
    pub chromatic_aberration: bool,
    /// How far red and blue each move at the edge of the view, as a share of its size.
    pub chromatic_strength: f32,
    /// Darker corners (`r.post.vignette`).
    pub vignette: bool,
    /// How much the corner darkens, 0 to 1.
    pub vignette_intensity: f32,
    /// The power of the falloff: higher keeps the centre flat for longer.
    pub vignette_falloff: f32,
    /// Film grain (`r.post.grain`): noise that changes every frame, strongest in the midtones.
    pub grain: bool,
    /// The grain's peak amplitude in display values.
    pub grain_intensity: f32,
    /// Screen-space flare ghosts of bright areas (`r.post.lens_flare`).
    pub flare: bool,
    pub flare_intensity: f32,
    /// Exposed luminance above which an area flares.
    pub flare_threshold: f32,
    /// Ghosts along the line through the centre, 1 to 4.
    pub flare_ghosts: u32,
    /// Smudges lit by bright areas (`r.post.lens_dirt`).
    pub dirt: bool,
    pub dirt_intensity: f32,
}

impl Default for LensSettings {
    fn default() -> Self {
        Self {
            chromatic_aberration: false,
            chromatic_strength: 0.006,
            vignette: false,
            vignette_intensity: 0.35,
            vignette_falloff: 2.5,
            grain: false,
            grain_intensity: 0.03,
            flare: false,
            flare_intensity: 0.08,
            flare_threshold: 1.0,
            flare_ghosts: 3,
            dirt: false,
            dirt_intensity: 0.5,
        }
    }
}

/// How far each flare ghost sits along the line from a bright point through the centre, as a
/// multiple of the point's offset from the centre mirrored: 1 is the mirror image.
pub const FLARE_GHOST_SCALES: [f32; 4] = [1.0, 0.55, 1.6, 0.3];

impl LensSettings {
    /// Whether the lens pass runs (grain is applied in the tonemap pass and needs none).
    pub fn pass_needed(&self) -> bool {
        self.chromatic_aberration || self.vignette || self.flare || self.dirt
    }

    /// Whether the flare or the dirt needs the blurred bright image of the bloom chain.
    pub fn needs_blur(&self) -> bool {
        self.flare || self.dirt
    }

    /// The vignette's gain at `uv` (0..1 across the view): 1 at the centre, falling to
    /// `1 − intensity` at the corners. 1 everywhere when the vignette is off.
    pub fn vignette_gain(&self, uv: [f32; 2]) -> f32 {
        if !self.vignette {
            return 1.0;
        }
        let (x, y) = (uv[0] * 2.0 - 1.0, uv[1] * 2.0 - 1.0);
        let r = ((x * x + y * y) * 0.5).sqrt().min(1.0);
        1.0 - self.vignette_intensity.clamp(0.0, 1.0) * r.powf(self.vignette_falloff.max(0.1))
    }

    /// Where red is read for the pixel at `uv`; blue is read as far the other way and green at
    /// `uv`. Red is read from nearer the centre, so a white point's red lands further out.
    pub fn chromatic_red_uv(&self, uv: [f32; 2]) -> [f32; 2] {
        let s = if self.chromatic_aberration {
            self.chromatic_strength
        } else {
            0.0
        };
        [
            uv[0] - (uv[0] - 0.5) * s * 2.0,
            uv[1] - (uv[1] - 0.5) * s * 2.0,
        ]
    }

    /// Where ghost `index` of the pixel at `uv` reads the bright image.
    pub fn ghost_uv(uv: [f32; 2], index: usize) -> [f32; 2] {
        let scale = FLARE_GHOST_SCALES[index % FLARE_GHOST_SCALES.len()];
        [0.5 + (0.5 - uv[0]) * scale, 0.5 + (0.5 - uv[1]) * scale]
    }
}

/// The grain's noise for a pixel and a frame, in −1..1: an integer hash, the same on the CPU
/// and in the shader.
pub fn grain_noise(x: u32, y: u32, frame: u32) -> f32 {
    let mut h =
        x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ frame.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / 8_388_608.0 - 1.0
}

/// Film grain on one display-linear colour: `noise` (−1..1) times the intensity, scaled by how
/// far the colour's luminance is from black and white, so the mean stays where it was and
/// nothing clips.
pub fn apply_grain(color: [f32; 3], noise: f32, intensity: f32) -> [f32; 3] {
    let luma = (0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2]).clamp(0.0, 1.0);
    let response = 2.0 * (luma * (1.0 - luma)).sqrt();
    let add = noise * intensity * response;
    color.map(|c| (c + add).clamp(0.0, 1.0))
}

/// The built-in lens dirt: soft smudges of different sizes, as `size * size` values 0..255.
/// A game replaces it with its own mask through [`crate::PostHandle::set_lens_dirt`].
pub fn default_lens_dirt(size: u32) -> Vec<u8> {
    let size = size.max(1);
    // A fixed sequence, so the mask is the same on every machine.
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / 16_777_216.0
    };
    let smudges: Vec<[f32; 4]> = (0..24)
        .map(|_| [next(), next(), 0.03 + 0.12 * next(), 0.3 + 0.7 * next()])
        .collect();
    let mut out = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = (
                (x as f32 + 0.5) / size as f32,
                (y as f32 + 0.5) / size as f32,
            );
            let mut value = 0.0f32;
            for [cx, cy, radius, strength] in &smudges {
                let d = ((u - cx).powi(2) + (v - cy).powi(2)).sqrt() / radius;
                if d < 1.0 {
                    let soft = 1.0 - d * d;
                    value = value.max(strength * soft * soft);
                }
            }
            out.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coc_follows_the_thin_lens() {
        let dof = DofSettings {
            focus_distance_m: 2.0,
            camera: PhysicalCamera {
                aperture_f: 2.0,
                focal_length_mm: 50.0,
                sensor_mm: [36.0, 24.0],
                ..PhysicalCamera::default()
            },
            max_coc: 1.0,
            ..DofSettings::default()
        };
        // f² / (N (s − f)) = 2500 / (2 × 1950) mm = 0.641 mm, over a 24 mm sensor.
        let inf = dof.coc_at_infinity();
        assert!((inf - 0.641_025_6 / 24.0).abs() < 1e-6, "{inf}");
        assert_eq!(dof.coc(2.0), 0.0);
        assert!(dof.coc(1.0) < 0.0 && dof.coc(4.0) > 0.0);
        // A point at half the focus distance is as blurred as one infinitely far.
        assert!((dof.coc(1.0) + inf).abs() < 1e-6);
        assert!((dof.coc(4.0) - inf * 0.5).abs() < 1e-6);
        assert!((dof.coc(1.0e9) - inf).abs() < 1e-6);
        // A wider aperture and a longer lens blur more; a larger sensor frames wider and
        // blurs less of the view.
        let mut wide = dof;
        wide.camera.aperture_f = 1.0;
        assert!((wide.coc_at_infinity() - 2.0 * inf).abs() < 1e-6);
        let mut long = dof;
        long.camera.focal_length_mm = 100.0;
        assert!(long.coc_at_infinity() > 4.0 * inf);
        let mut big = dof;
        big.camera.sensor_mm = [72.0, 48.0];
        assert!((big.coc_at_infinity() - 0.5 * inf).abs() < 1e-6);
        // The cap holds on both sides.
        let capped = DofSettings {
            max_coc: 0.01,
            ..dof
        };
        assert_eq!(capped.coc(1.0e9), 0.01);
        assert_eq!(capped.coc(0.1), -0.01);
        // Focus inside the focal length does not divide by zero or flip sign.
        let close = DofSettings {
            focus_distance_m: 0.01,
            ..dof
        };
        assert!(close.coc_at_infinity().is_finite() && close.coc_at_infinity() > 0.0);
    }

    #[test]
    fn dof_quality_keys_and_taps() {
        for q in [DofQuality::Gaussian, DofQuality::Gather, DofQuality::Bokeh] {
            assert_eq!(DofQuality::parse(q.key()), Some(q));
        }
        assert_eq!(DofQuality::parse("tiles"), None);
        assert_eq!(
            [
                DofQuality::Gaussian.taps(),
                DofQuality::Gather.taps(),
                DofQuality::Bokeh.taps()
            ],
            [9, 25, 49]
        );
    }

    #[test]
    fn shutter_angle_sets_the_blur_length() {
        let mut blur = MotionBlurSettings::default();
        assert_eq!(blur.shutter_fraction(), 0.5);
        // 16 pixels of motion at 180 degrees: 8 pixels of exposure, 4 either side.
        assert_eq!(blur.blur_radius_px(16.0, 1080.0), 4.0);
        assert_eq!(blur.blur_radius_px(-16.0, 1080.0), 4.0);
        blur.shutter_angle_deg = 360.0;
        assert_eq!(blur.blur_radius_px(16.0, 1080.0), 8.0);
        // The cap: 3% of the height.
        assert_eq!(blur.blur_radius_px(4000.0, 100.0), 3.0);
        blur.shutter_angle_deg = 0.0;
        assert_eq!(blur.blur_radius_px(16.0, 1080.0), 0.0);
        // 1/120 s on a 60 Hz frame is a 180 degree shutter.
        assert_eq!(
            MotionBlurSettings::angle_from_shutter(1.0 / 120.0, 1.0 / 60.0),
            180.0
        );
        assert_eq!(
            MotionBlurSettings::angle_from_shutter(1.0, 1.0 / 60.0),
            360.0
        );
    }

    #[test]
    fn vignette_darkens_toward_the_corners_only() {
        let mut lens = LensSettings::default();
        assert_eq!(lens.vignette_gain([0.0, 0.0]), 1.0, "off");
        lens.vignette = true;
        lens.vignette_intensity = 0.4;
        assert_eq!(lens.vignette_gain([0.5, 0.5]), 1.0);
        assert!((lens.vignette_gain([0.0, 0.0]) - 0.6).abs() < 1e-6);
        assert!((lens.vignette_gain([1.0, 1.0]) - 0.6).abs() < 1e-6);
        let edge = lens.vignette_gain([1.0, 0.5]);
        let mid = lens.vignette_gain([0.75, 0.5]);
        assert!(0.6 < edge && edge < mid && mid < 1.0, "{edge} {mid}");
    }

    #[test]
    fn chromatic_aberration_parts_red_and_blue_radially() {
        let mut lens = LensSettings::default();
        assert_eq!(lens.chromatic_red_uv([0.9, 0.2]), [0.9, 0.2], "off");
        lens.chromatic_aberration = true;
        lens.chromatic_strength = 0.05;
        assert_eq!(lens.chromatic_red_uv([0.5, 0.5]), [0.5, 0.5]);
        let red = lens.chromatic_red_uv([1.0, 0.5]);
        assert!((red[0] - 0.95).abs() < 1e-6 && red[1] == 0.5, "{red:?}");
    }

    #[test]
    fn ghosts_mirror_through_the_centre() {
        assert_eq!(LensSettings::ghost_uv([0.25, 0.75], 0), [0.75, 0.25]);
        assert_eq!(LensSettings::ghost_uv([0.5, 0.5], 2), [0.5, 0.5]);
        let near = LensSettings::ghost_uv([0.0, 0.5], 1);
        assert!((near[0] - 0.775).abs() < 1e-6, "{near:?}");
    }

    #[test]
    fn grain_is_centred_changes_each_frame_and_never_clips() {
        let n = 64u32;
        let frame =
            |f: u32| -> Vec<f32> { (0..n * n).map(|i| grain_noise(i % n, i / n, f)).collect() };
        let a = frame(0);
        let b = frame(1);
        assert!(a.iter().all(|v| (-1.0..=1.0).contains(v)));
        let mean = a.iter().sum::<f32>() / a.len() as f32;
        assert!(mean.abs() < 0.03, "{mean}");
        let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        assert!(differ > a.len() * 9 / 10, "{differ}");
        assert_eq!(frame(0), a, "the same pixel and frame give the same noise");
        // Mid-grey takes the whole intensity; black and white take none.
        assert_eq!(apply_grain([0.0; 3], 1.0, 0.1), [0.0; 3]);
        assert_eq!(apply_grain([1.0; 3], -1.0, 0.1), [1.0; 3]);
        let mid = apply_grain([0.5; 3], 1.0, 0.1);
        assert!((mid[0] - 0.6).abs() < 1e-6, "{mid:?}");
        assert_eq!(apply_grain([0.5; 3], 0.0, 0.1), [0.5; 3]);
    }

    #[test]
    fn the_default_dirt_is_fixed_and_uneven() {
        let dirt = default_lens_dirt(64);
        assert_eq!(dirt.len(), 64 * 64);
        assert_eq!(dirt, default_lens_dirt(64));
        let clean = dirt.iter().filter(|v| **v == 0).count();
        let marked = dirt.iter().filter(|v| **v > 64).count();
        assert!(
            clean > 400 && marked > 400,
            "{clean} clean, {marked} marked"
        );
    }
}
