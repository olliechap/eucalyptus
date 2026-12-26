//! The post stack (per-view configuration), the jitter sequence and the `r.post.*` settings
//! this crate reads.

use euc_reflect::settings::SettingValue;
use euc_renderer::{MaterialId, QualityTier};

use crate::access::{
    AccessSettings, COLORBLIND_FILTER, COLORBLIND_SIMULATION, COLORBLIND_SIMULATION_SEVERITY,
    COLORBLIND_STRENGTH, FLASH_LIMITER, SHARPEN,
};
use crate::color::{ColorGrade, ColorLimit, Tonemapper};
use crate::drs::{DrsSettings, DRS, DRS_HYSTERESIS, DRS_MAX_SCALE, DRS_MIN_SCALE, DRS_TARGET_MS};
use crate::effects::{
    DofQuality, DofSettings, LensSettings, MotionBlurSettings, CHROMATIC_ABERRATION, DOF,
    DOF_QUALITY, EFFECT_TOGGLES, GRAIN, LENS_DIRT, LENS_FLARE, MOTION_BLUR, VIGNETTE,
};
use crate::exposure::ExposureSettings;
use crate::exposure::{ExposureMode, PhysicalCamera};
use crate::output::{HdrOutput, OutputMode, HDR_MODE, HDR_PEAK_NITS};
use crate::profile::{PostProfileRules, ProfileViolation};

/// `r.post.taa_gamma`: width of the TAA history clip box in standard deviations.
pub const TAA_GAMMA: &str = "r.post.taa_gamma";
/// `r.post.taa_lock_native`: whether TAA keeps its thin-feature lock when the view renders at
/// its output size. Off on the Low preset: a native view then allocates no `post.taa_lock`
/// pair, 133 MB at a 4K output (POST-17). Under render scale the lock is always kept.
pub const TAA_LOCK_NATIVE: &str = "r.post.taa_lock_native";
/// `r.post.bloom`: bloom on or off.
pub const BLOOM: &str = "r.post.bloom";
/// `r.post.bloom_light`: the cheaper bloom, for a phone's GPU ([`BloomSettings::light`]).
pub const BLOOM_LIGHT: &str = "r.post.bloom_light";
/// `r.post.exposure_compensation`: stops added after metering.
pub const EXPOSURE_COMPENSATION: &str = "r.post.exposure_compensation";
/// `r.post.tonemapper`: `agx`, `aces` or `neutral`.
pub const TONEMAPPER: &str = "r.post.tonemapper";
/// `r.post.lut_size`: `33` or `65` texels per side of the grading LUT.
pub const LUT_SIZE: &str = "r.post.lut_size";
/// `ui.reduced_motion`: the player's reduced-motion choice, which adds the reduced-motion
/// profile's rules over the stack's profile.
pub const REDUCED_MOTION: &str = "ui.reduced_motion";

/// `r.post.scale`: the render size on each axis as a share of the output. Post answers the
/// renderer's `render_scale` with it and TAA upsamples to the output (POST-03).
pub const SCALE: &str = "r.post.scale";
/// The most pixels the finished picture's short side has, 0 for no limit (POST-40). The client
/// reads it, not this crate: it sets the size of the view post draws.
pub const MAX_OUTPUT_HEIGHT: &str = "r.post.max_output_height";

/// `r.post.upscaler`: which upscaler rebuilds the output (`auto`, `taau`, `nearest`, `bilinear`,
/// `fsr`, or a plugin's name); a name not registered or not able to run falls back to TAAU (POST-06).
pub const UPSCALER: &str = "r.post.upscaler";

/// `r.post.color_levels`: how many shades each colour channel is held to; under 2 is off
/// ([`ColorLimit::levels`], POST-35).
pub const COLOR_LEVELS: &str = "r.post.color_levels";
/// `r.post.color_dither`: how much of the step between shades is dithered
/// ([`ColorLimit::dither`]).
pub const COLOR_DITHER: &str = "r.post.color_dither";

/// `r.post.paper_white`: white in HDR, in nits. The renderer reads it
/// (`euc_renderer::settings::PAPER_WHITE`) and hands it to the UI on a float output; the
/// stack's HDR output puts the graded image's white at it ([`HdrOutput`]).
pub const PAPER_WHITE: &str = "r.post.paper_white";

/// Every setting key the post feature reads.
pub const SETTINGS: &[&str] = &[
    TAA_GAMMA,
    TAA_LOCK_NATIVE,
    BLOOM,
    BLOOM_LIGHT,
    EXPOSURE_COMPENSATION,
    TONEMAPPER,
    LUT_SIZE,
    SHARPEN,
    FLASH_LIMITER,
    COLORBLIND_FILTER,
    COLORBLIND_STRENGTH,
    COLORBLIND_SIMULATION,
    COLORBLIND_SIMULATION_SEVERITY,
    REDUCED_MOTION,
    SCALE,
    UPSCALER,
    COLOR_LEVELS,
    COLOR_DITHER,
    DOF,
    DOF_QUALITY,
    MOTION_BLUR,
    GRAIN,
    CHROMATIC_ABERRATION,
    VIGNETTE,
    LENS_FLARE,
    LENS_DIRT,
    HDR_MODE,
    HDR_PEAK_NITS,
    PAPER_WHITE,
    DRS,
    DRS_TARGET_MS,
    DRS_MIN_SCALE,
    DRS_MAX_SCALE,
    DRS_HYSTERESIS,
];

/// Who the stack is tuned for. [`PostStack::set_profile`] installs the competitive profile's
/// rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PostProfile {
    #[default]
    SinglePlayer,
    Competitive,
    Cinematic,
    Editor,
}

/// Temporal anti-aliasing at native resolution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaaSettings {
    pub enabled: bool,
    /// Clip box half-width in standard deviations (`r.post.taa_gamma`).
    pub gamma: f32,
    /// Frames of history a pixel may accumulate; the current frame's weight never drops below
    /// one over this. Used as a whole number from 1 to `TAA_MAX_HISTORY` (127): a fraction is
    /// dropped, so the history length packed with the lock in TAA's aux history stays exact
    /// (POST-22, POST-23).
    pub max_history: f32,
    /// Halton phases before the jitter sequence repeats.
    pub phases: u32,
    /// Relative view-depth change past which history counts as disoccluded.
    pub depth_tolerance: f32,
    /// A camera move longer than this in one frame resets history (a teleport).
    pub teleport_distance_m: f32,
    /// Keep the thin-feature lock at native resolution (`r.post.taa_lock_native`).
    pub lock_native: bool,
}

impl Default for TaaSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            gamma: 1.0,
            max_history: 16.0,
            phases: 8,
            depth_tolerance: 0.05,
            teleport_distance_m: 10.0,
            lock_native: true,
        }
    }
}

/// Bloom from a dual-filter downsample and upsample chain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BloomSettings {
    pub enabled: bool,
    /// Share of the final image that comes from the bloom chain.
    pub intensity: f32,
    /// Exposed luminance where bloom starts. 0 blooms everything and conserves energy (the
    /// image is blended toward its blur); above 0 the bright part is added on top.
    pub threshold: f32,
    /// Soft knee around the threshold, as a share of it.
    pub knee: f32,
    /// Most downsample levels; the chain also stops at 8 pixels.
    pub max_levels: u32,
    /// Starts the chain at a quarter of the output on each axis instead of a half, and reads it back
    /// with four samples a pixel instead of nine (POST-36). The glow loses its finest level.
    pub light: bool,
}

impl Default for BloomSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            intensity: 0.04,
            threshold: 0.0,
            knee: 0.5,
            max_levels: 6,
            light: false,
        }
    }
}

/// Rendering below the output size and upsampling to it.
#[derive(Clone, Debug, PartialEq)]
pub struct UpscaleSettings {
    /// Render size per axis as a share of the output, 0.33 to 1 (`r.post.scale`). The stack's
    /// default is 1 (native), so previews and captures that apply no settings stay native;
    /// games get the settings catalogue's 0.67 when they apply settings.
    pub scale: f32,
    /// The upscaler by name (`r.post.upscaler`): [`crate::AUTO`] (post's TAAU), [`crate::TAAU`],
    /// [`crate::NEAREST`], [`crate::BILINEAR`] or a plugin's name such as `fsr`.
    pub upscaler: String,
}

impl Default for UpscaleSettings {
    fn default() -> Self {
        Self {
            scale: 1.0,
            upscaler: crate::upscaler::AUTO.to_string(),
        }
    }
}

/// What post shows instead of the graded image, for debugging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PostDebug {
    #[default]
    Off,
    /// TAA history length per pixel, black (reset) to white (full).
    History,
}

/// Per-view post configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct PostStack {
    pub profile: PostProfile,
    pub exposure: ExposureSettings,
    pub bloom: BloomSettings,
    pub taa: TaaSettings,
    pub upscale: UpscaleSettings,
    /// Dynamic resolution (`r.post.drs`), off by default: while on, it picks the render scale
    /// within its bounds and `upscale.scale` is only where it starts.
    pub drs: DrsSettings,
    /// Depth of field (`r.post.dof`), off by default.
    pub dof: DofSettings,
    /// Motion blur (`r.post.mblur`), off by default.
    pub motion_blur: MotionBlurSettings,
    /// Chromatic aberration, vignette, flare, dirt and grain, each off by default.
    pub lens: LensSettings,
    /// How the graded image is sent to the display (`r.post.hdr_mode`), SDR by default.
    pub output: HdrOutput,
    pub grade: ColorGrade,
    /// Fewer colours, dithered, for a deliberate old-hardware look; off by default.
    pub color_limit: ColorLimit,
    /// Texels per side of the baked grading LUT (`r.post.lut_size`).
    pub lut_size: u32,
    pub debug: PostDebug,
    /// Sharpening and the accessibility filters.
    pub access: AccessSettings,
    /// The player asked for reduced motion: [`PostProfileRules::reduced_motion`] applies on top
    /// of the profile.
    pub reduced_motion: bool,
    /// The profile's rules, with reduced motion's when it is on, when there are any: settings
    /// outside them are refused.
    pub rules: Option<PostProfileRules>,
    /// Post-process materials (MAT-17), drawn in this order over the HDR image after the lens
    /// effects and before the exposure and the grade, by a feature made with
    /// `PostFeature::with_materials`. Those after the first [`MAX_POST_MATERIALS`] with weight
    /// are not drawn.
    pub materials: Vec<PostMaterial>,
}

/// Most post-process materials one view draws in a frame.
pub const MAX_POST_MATERIALS: usize = 8;

/// One post-process material on a stack: a `MaterialId` the material runtime gave a
/// PostProcess-domain instance, and how much of its effect is drawn (0 to 1; 0 draws nothing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostMaterial {
    pub material: MaterialId,
    pub weight: f32,
}

impl PostMaterial {
    /// `material` at full weight.
    pub fn new(material: MaterialId) -> Self {
        Self {
            material,
            weight: 1.0,
        }
    }
}

impl Default for PostStack {
    fn default() -> Self {
        Self {
            profile: PostProfile::SinglePlayer,
            exposure: ExposureSettings::default(),
            bloom: BloomSettings::default(),
            taa: TaaSettings::default(),
            upscale: UpscaleSettings::default(),
            drs: DrsSettings::default(),
            dof: DofSettings::default(),
            motion_blur: MotionBlurSettings::default(),
            lens: LensSettings::default(),
            output: HdrOutput::default(),
            grade: ColorGrade::default(),
            color_limit: ColorLimit::default(),
            lut_size: 33,
            debug: PostDebug::Off,
            access: AccessSettings::default(),
            reduced_motion: false,
            rules: None,
            materials: Vec::new(),
        }
    }
}

impl PostStack {
    /// Sets the profile. Competitive installs [`PostProfileRules::competitive`] and pulls the
    /// stack inside them; the others have no rules of their own. Reduced motion stays as it was.
    pub fn set_profile(&mut self, profile: PostProfile) {
        self.profile = profile;
        self.install_rules();
    }

    /// Turns reduced motion on or off over the profile, pulling the stack inside the combined
    /// rules (the flash limiter turns back on).
    pub fn set_reduced_motion(&mut self, on: bool) {
        self.reduced_motion = on;
        self.install_rules();
    }

    fn install_rules(&mut self) {
        let profile =
            (self.profile == PostProfile::Competitive).then(PostProfileRules::competitive);
        let motion = self.reduced_motion.then(PostProfileRules::reduced_motion);
        self.rules = match (profile, motion) {
            (Some(p), Some(m)) => Some(p.combine(&m)),
            (p, m) => p.or(m),
        };
        self.enforce();
    }

    /// One physical camera for exposure and depth of field: exposure switches to the camera's
    /// EV100 and the circle of confusion comes from its lens. Motion blur keeps its shutter
    /// angle; [`MotionBlurSettings::angle_from_shutter`] gives the camera's for a frame time.
    pub fn set_camera(&mut self, camera: PhysicalCamera) {
        self.exposure.mode = ExposureMode::PhysicalCamera(camera);
        self.dof.camera = camera;
    }

    /// The on-off switch of a camera effect, by its setting key.
    fn effect_toggle(&mut self, key: &str) -> Option<&mut bool> {
        match key {
            DOF => Some(&mut self.dof.enabled),
            MOTION_BLUR => Some(&mut self.motion_blur.enabled),
            GRAIN => Some(&mut self.lens.grain),
            CHROMATIC_ABERRATION => Some(&mut self.lens.chromatic_aberration),
            VIGNETTE => Some(&mut self.lens.vignette),
            LENS_FLARE => Some(&mut self.lens.flare),
            LENS_DIRT => Some(&mut self.lens.dirt),
            _ => None,
        }
    }

    /// Pulls the stack's values inside its rules (exposure compensation into its range, a kept
    /// toggle on, a forbidden camera effect off).
    pub fn enforce(&mut self) {
        let Some(rules) = self.rules.clone() else {
            return;
        };
        for key in EFFECT_TOGGLES {
            if rules.check(key, &SettingValue::Bool(true)).is_err()
                && let Some(on) = self.effect_toggle(key)
            {
                *on = false;
            }
        }
        if rules.keep_on.iter().any(|k| k == FLASH_LIMITER) {
            self.access.flash_limiter = true;
        }
        let comp = SettingValue::Float(f64::from(self.exposure.compensation_ev));
        if let Some(v) = rules
            .nearest(EXPOSURE_COMPENSATION, &comp)
            .and_then(|v| v.as_f64())
        {
            self.exposure.compensation_ev = v as f32;
        }
        let scale = SettingValue::Float(f64::from(self.upscale.scale));
        if let Some(v) = rules.nearest(SCALE, &scale).and_then(|v| v.as_f64()) {
            self.upscale.scale = v as f32;
        }
        for (key, value) in [
            (DRS_MIN_SCALE, &mut self.drs.min_scale),
            (DRS_MAX_SCALE, &mut self.drs.max_scale),
            (DRS_TARGET_MS, &mut self.drs.target_gpu_ms),
        ] {
            let current = SettingValue::Float(f64::from(*value));
            if let Some(v) = rules.nearest(key, &current).and_then(|v| v.as_f64()) {
                *value = v as f32;
            }
        }
    }

    /// Applies one `r.post.*` setting, refusing a value the profile's rules forbid. `Ok(true)`
    /// when the key is one post reads and the value fits.
    pub fn try_setting(
        &mut self,
        key: &str,
        value: &SettingValue,
    ) -> Result<bool, ProfileViolation> {
        if key == REDUCED_MOTION {
            return Ok(value.as_bool().is_some_and(|on| {
                self.set_reduced_motion(on);
                true
            }));
        }
        if let Some(rules) = &self.rules {
            rules.check(key, value)?;
        }
        Ok(self.apply_unchecked(key, value))
    }

    /// Applies one `r.post.*` setting. Returns true when the key is one post reads, the value
    /// fits and the profile allows it.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.try_setting(key, value).unwrap_or(false)
    }

    fn apply_unchecked(&mut self, key: &str, value: &SettingValue) -> bool {
        if self.access.apply_setting(key, value) {
            return true;
        }
        if let Some(on) = self.effect_toggle(key) {
            return value.as_bool().is_some_and(|v| {
                *on = v;
                true
            });
        }
        match key {
            DOF_QUALITY => value.as_str().and_then(DofQuality::parse).is_some_and(|q| {
                self.dof.quality = q;
                true
            }),
            HDR_MODE => value.as_str().and_then(OutputMode::parse).is_some_and(|m| {
                self.output.mode = m;
                true
            }),
            HDR_PEAK_NITS => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(HDR_PEAK_NITS, v))
                .is_some_and(|v| {
                    self.output.peak_nits = v;
                    true
                }),
            PAPER_WHITE => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(PAPER_WHITE, v))
                .is_some_and(|v| {
                    self.output.paper_white_nits = v;
                    true
                }),
            TAA_GAMMA => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(TAA_GAMMA, v))
                .is_some_and(|v| {
                    self.taa.gamma = v;
                    true
                }),
            TAA_LOCK_NATIVE => value.as_bool().is_some_and(|on| {
                self.taa.lock_native = on;
                true
            }),
            UPSCALER => value.as_str().is_some_and(|name| {
                let name = name.trim().to_ascii_lowercase();
                let ok = !name.is_empty();
                if ok {
                    self.upscale.upscaler = name;
                }
                ok
            }),
            SCALE => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(SCALE, v))
                .is_some_and(|v| {
                    self.upscale.scale = v;
                    true
                }),
            COLOR_LEVELS => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(COLOR_LEVELS, v))
                .is_some_and(|v| {
                    self.color_limit.levels = v as u32;
                    true
                }),
            COLOR_DITHER => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(COLOR_DITHER, v))
                .is_some_and(|v| {
                    self.color_limit.dither = v;
                    true
                }),
            DRS => value.as_bool().is_some_and(|on| {
                self.drs.enabled = on;
                true
            }),
            DRS_TARGET_MS => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(DRS_TARGET_MS, v))
                .is_some_and(|v| {
                    self.drs.target_gpu_ms = v;
                    true
                }),
            DRS_MIN_SCALE => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(DRS_MIN_SCALE, v))
                .is_some_and(|v| {
                    self.drs.min_scale = v;
                    true
                }),
            DRS_MAX_SCALE => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(DRS_MAX_SCALE, v))
                .is_some_and(|v| {
                    self.drs.max_scale = v;
                    true
                }),
            DRS_HYSTERESIS => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(DRS_HYSTERESIS, v))
                .is_some_and(|v| {
                    self.drs.hysteresis = v;
                    true
                }),
            BLOOM => value.as_bool().is_some_and(|on| {
                self.bloom.enabled = on;
                true
            }),
            BLOOM_LIGHT => value.as_bool().is_some_and(|on| {
                self.bloom.light = on;
                true
            }),
            EXPOSURE_COMPENSATION => value
                .as_f64()
                .and_then(|v| crate::bounds::clamp(EXPOSURE_COMPENSATION, v))
                .is_some_and(|v| {
                    self.exposure.compensation_ev = v;
                    true
                }),
            TONEMAPPER => value.as_str().and_then(Tonemapper::parse).is_some_and(|t| {
                self.grade.tonemapper = t;
                true
            }),
            LUT_SIZE => {
                let size = match value {
                    SettingValue::Text(text) => text.parse::<u32>().ok(),
                    other => other.as_f64().map(|v| v as u32),
                };
                match size {
                    Some(n @ (33 | 65)) => {
                        self.lut_size = n;
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The values `post-upscaling.settings.ron` gives each quality preset: the grading LUT is
    /// 65³ on Ultra (and Cinematic) and 33³ below, and depth of field gathers one ring on Low,
    /// two on Medium and High, and three with bokeh weighting on Ultra.
    pub fn set_quality(&mut self, tier: QualityTier) {
        self.lut_size = if tier >= QualityTier::Ultra { 65 } else { 33 };
        self.dof.quality = if tier >= QualityTier::Ultra {
            DofQuality::Bokeh
        } else if tier <= QualityTier::Low {
            DofQuality::Gaussian
        } else {
            DofQuality::Gather
        };
        self.taa.lock_native = tier > QualityTier::Low;
    }
}

/// Jitter phases at a render ratio: `base / ratio²` rounded up, so every output pixel still
/// sees about `base` samples, and within `base..=4 * base`. 8 at native, 18 at 0.67, 32 at 0.5.
pub fn jitter_phases(base: u32, ratio: f32) -> u32 {
    let ratio = ratio.clamp(0.01, 1.0);
    // Rounded first so 0.67 gives 18, not 18.000001 rounded up to 19.
    let wanted = (base as f32 / (ratio * ratio) * 1000.0).round() / 1000.0;
    (wanted.ceil() as u32).clamp(base, 4 * base)
}

/// Element `index` (from 1) of the Halton sequence in `base`, in 0..1.
pub fn halton(mut index: u32, base: u32) -> f32 {
    let mut f = 1.0f32;
    let mut r = 0.0f32;
    let base = base.max(2);
    while index > 0 {
        f /= base as f32;
        r += f * (index % base) as f32;
        index /= base;
    }
    r
}

/// The sub-pixel jitter for `frame`: Halton (2, 3) over `phases` frames, in pixels within
/// ±0.5, as the renderer's [`euc_renderer::View::jitter`] takes it.
pub fn jitter(frame: u64, phases: u32) -> [f32; 2] {
    let i = (frame % u64::from(phases.max(1))) as u32 + 1;
    [halton(i, 2) - 0.5, halton(i, 3) - 0.5]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_motion_applies_over_any_profile() {
        let mut stack = PostStack::default();
        stack.access.flash_limiter = false;
        stack.exposure.compensation_ev = 3.0;
        assert!(stack.apply_setting(REDUCED_MOTION, &SettingValue::Bool(true)));
        assert!(
            stack.reduced_motion && stack.access.flash_limiter,
            "kept on"
        );
        assert_eq!(stack.exposure.compensation_ev, 3.0, "no range of its own");
        assert!(!stack.apply_setting(FLASH_LIMITER, &SettingValue::Bool(false)));
        assert!(stack.access.flash_limiter);
        // Competitive on top: both profiles' rules, and switching back keeps reduced motion.
        stack.set_profile(PostProfile::Competitive);
        assert_eq!(stack.exposure.compensation_ev, 1.0);
        let rules = stack.rules.clone().unwrap();
        assert_eq!(rules.name, "competitive and reduced motion");
        assert!(stack
            .try_setting(FLASH_LIMITER, &SettingValue::Bool(false))
            .is_err());
        stack.set_profile(PostProfile::SinglePlayer);
        assert_eq!(
            stack.rules.as_ref().map(|r| r.name.as_str()),
            Some("reduced motion")
        );
        // Off again: no rules, and the player may turn the limiter off.
        assert!(stack.apply_setting(REDUCED_MOTION, &SettingValue::Bool(false)));
        assert!(stack.rules.is_none());
        assert!(stack.apply_setting(FLASH_LIMITER, &SettingValue::Bool(false)));
        assert!(!stack.access.flash_limiter);
        assert!(!stack.apply_setting(REDUCED_MOTION, &SettingValue::Int(1)));
    }

    #[test]
    fn halton_sequence() {
        let twos: Vec<f32> = (1..=4).map(|i| halton(i, 2)).collect();
        assert_eq!(twos, vec![0.5, 0.25, 0.75, 0.125]);
        let threes: Vec<f32> = (1..=3).map(|i| halton(i, 3)).collect();
        assert!((threes[0] - 1.0 / 3.0).abs() < 1e-6 && (threes[2] - 1.0 / 9.0).abs() < 1e-6);
        // Eight phases average near the pixel centre and stay inside it.
        let mean = (0..8)
            .map(|f| jitter(f, 8))
            .fold([0.0; 2], |a, j| [a[0] + j[0] / 8.0, a[1] + j[1] / 8.0]);
        assert!(mean[0].abs() < 0.07 && mean[1].abs() < 0.07, "{mean:?}");
        assert_eq!(jitter(3, 8), jitter(11, 8));
        assert!((0..64).all(|f| jitter(f, 16).iter().all(|v| v.abs() <= 0.5)));
    }

    #[test]
    fn jitter_phases_grow_as_the_scale_drops() {
        assert_eq!(jitter_phases(8, 1.0), 8);
        assert_eq!(jitter_phases(8, 0.67), 18);
        assert_eq!(jitter_phases(8, 0.5), 32);
        assert_eq!(jitter_phases(8, 0.33), 32, "at most four times the base");
    }

    /// POST-21: every number setting in `post-upscaling.settings.ron` is clamped to the range
    /// the file declares, at both ends. The keys come from the file, so a new one is covered
    /// (and `read` must learn it).
    #[test]
    fn every_number_setting_is_clamped_to_the_files_range() {
        fn read(stack: &PostStack, key: &str) -> f32 {
            match key {
                SCALE => stack.upscale.scale,
                TAA_GAMMA => stack.taa.gamma,
                DRS_TARGET_MS => stack.drs.target_gpu_ms,
                DRS_MIN_SCALE => stack.drs.min_scale,
                DRS_MAX_SCALE => stack.drs.max_scale,
                DRS_HYSTERESIS => stack.drs.hysteresis,
                EXPOSURE_COMPENSATION => stack.exposure.compensation_ev,
                PAPER_WHITE => stack.output.paper_white_nits,
                HDR_PEAK_NITS => stack.output.peak_nits,
                COLOR_LEVELS => stack.color_limit.levels as f32,
                COLOR_DITHER => stack.color_limit.dither,
                crate::access::SHARPEN => stack.access.sharpen,
                crate::access::COLORBLIND_STRENGTH => stack.access.filter_strength,
                crate::access::COLORBLIND_SIMULATION_SEVERITY => stack.access.simulation_severity,
                other => panic!("{other} is a number setting the test cannot read back"),
            }
        }
        let ranges = crate::bounds::number_ranges();
        assert!(ranges.len() >= 11, "{ranges:?}");
        for (key, min, max) in ranges {
            assert!(key.starts_with("r.post."), "{key}");
            // The client reads this one, and holds the view's size to it (POST-40).
            if key == MAX_OUTPUT_HEIGHT {
                continue;
            }
            let eps = (max - min).max(1.0) * 1e-3;
            let mut stack = PostStack::default();
            assert!(
                stack.apply_setting(key, &SettingValue::Float(min - eps)),
                "{key}"
            );
            assert_eq!(read(&stack, key), *min as f32, "{key} below its minimum");
            assert!(
                stack.apply_setting(key, &SettingValue::Float(max + eps)),
                "{key}"
            );
            assert_eq!(read(&stack, key), *max as f32, "{key} above its maximum");
            let mid = (min + max) / 2.0;
            assert!(stack.apply_setting(key, &SettingValue::Float(mid)), "{key}");
            assert_eq!(read(&stack, key), mid as f32, "{key} inside its range");
        }
    }

    #[test]
    fn settings_apply_by_key() {
        let mut stack = PostStack::default();
        assert!(stack.apply_setting(TONEMAPPER, &SettingValue::Text("aces".into())));
        assert_eq!(stack.grade.tonemapper, Tonemapper::AcesFitted);
        assert!(stack.apply_setting(LUT_SIZE, &SettingValue::Text("65".into())));
        assert_eq!(stack.lut_size, 65);
        assert!(!stack.apply_setting(LUT_SIZE, &SettingValue::Text("12".into())));
        assert!(stack.apply_setting(BLOOM, &SettingValue::Bool(false)));
        assert!(!stack.bloom.enabled);
        assert!(stack.apply_setting(TAA_GAMMA, &SettingValue::Float(1.25)));
        assert_eq!(stack.taa.gamma, 1.25);
        assert!(stack.apply_setting(EXPOSURE_COMPENSATION, &SettingValue::Float(-1.0)));
        assert_eq!(stack.exposure.compensation_ev, -1.0);
        assert!(!stack.apply_setting("r.post.framegen", &SettingValue::Bool(true)));
        stack.set_quality(QualityTier::Ultra);
        assert_eq!(stack.lut_size, 65);
        stack.set_quality(QualityTier::High);
        assert_eq!(stack.lut_size, 33);
    }

    /// POST-17: the lock setting applies by key and is off on the Low preset only; the budget
    /// rows' sizes at 1080p and 4K.
    #[test]
    fn the_taa_lock_setting_and_its_memory() {
        let mut stack = PostStack::default();
        assert!(stack.taa.lock_native);
        assert!(SETTINGS.contains(&TAA_LOCK_NATIVE));
        assert!(stack.apply_setting(TAA_LOCK_NATIVE, &SettingValue::Bool(false)));
        assert!(!stack.taa.lock_native);
        assert!(!stack.apply_setting(TAA_LOCK_NATIVE, &SettingValue::Float(1.0)));
        for (tier, on) in [
            (QualityTier::Low, false),
            (QualityTier::Medium, true),
            (QualityTier::High, true),
            (QualityTier::Ultra, true),
        ] {
            stack.set_quality(tier);
            assert_eq!(stack.taa.lock_native, on, "{tier:?}");
        }
        let mb = |size, lock, color| {
            crate::taa_history_bytes(size, lock, color).map(|(_, b)| b.map(|b| b as f64 / 1e6))
        };
        let round = |b: [Option<f64>; 3]| b.map(|b| b.map(|b| (b * 10.0).round() / 10.0));
        // The compact colour pair, the aux pair and the lock pair are 4 bytes a texel twice
        // (POST-23: the colour in Rg11b10Ufloat, the depth and the packed history length and
        // lock in one Rg16Float pair; POST-22 moved the lock's motion to Rg16Float).
        let compact = crate::TAA_COMPACT_FORMAT;
        assert_eq!(
            round(mb([3840, 2160], true, compact)),
            [Some(66.4), Some(66.4), Some(66.4)]
        );
        assert_eq!(
            round(mb([1920, 1080], true, compact)),
            [Some(16.6), Some(16.6), Some(16.6)]
        );
        // Without the compact format the colour pair is Rgba16Float, 8 bytes a texel twice.
        assert_eq!(
            round(mb([3840, 2160], true, euc_rhi::Format::Rgba16Float))[0],
            Some(132.7)
        );
        assert_eq!(mb([3840, 2160], false, compact)[2], None);
    }

    /// POST-22: every history length and lock the TAA shader can write survives a half float
    /// (TAA's aux history since POST-23) exactly, and the shader packs and decodes as the CPU
    /// does.
    #[test]
    fn the_taa_history_alpha_round_trips_every_length_and_lock() {
        use crate::{taa_history_alpha, taa_history_decode, TAA_MAX_HISTORY};
        let mut pairs = 0;
        for n in 1..=TAA_MAX_HISTORY as u32 {
            for step in 0..=8u32 {
                let (n, lock) = (n as f32, step as f32 / 8.0);
                let alpha = taa_history_alpha(n, lock);
                // Integer-coded: 16 alpha is 16 n + 8 lock.
                assert_eq!(alpha * 16.0, (16 * n as u32 + step) as f32);
                let stored = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(alpha));
                assert_eq!(stored, alpha, "n {n} lock {lock} is not exact in f16");
                assert_eq!(taa_history_decode(stored), (n, lock));
                pairs += 1;
            }
        }
        assert_eq!(pairs, 127 * 9);
        // The lock steps the shader writes are those multiples of 1/8.
        assert!(crate::shaders::TAA_WGSL.contains("const LOCK_DECAY: f32 = 0.125;"));
        // The shader's packing and decoding are the CPU's.
        let common = crate::shaders::COMMON_WGSL;
        assert!(common.contains("return n + 0.5 * lock;"));
        assert!(common.contains("return round(max(alpha, 0.0) * 16.0);"));
        assert!(common.contains("return floor(taa_history_code(alpha) / 16.0);"));
        assert!(common.contains("return (code - 16.0 * floor(code / 16.0)) / 8.0;"));
        assert!(common.contains("return max(floor(127.0 / max(most, 1.0)), 1.0);"));
        // Every length the setting allows fits: 16 frames, the default, are 7 steps each.
        assert_eq!(crate::taa_history_step(16.0), 7.0);
        for most in 1..=TAA_MAX_HISTORY as u32 {
            assert!(most as f32 * crate::taa_history_step(most as f32) <= TAA_MAX_HISTORY);
        }
    }

    /// POST-22: the depth history holds a view distance at R16Float. From 0.1 mm to 65 km (any
    /// projection: orthographic, or perspective at 1, 10 and 30 km with the smallest near
    /// plane, since the stored value is the distance, not the device depth) it keeps every
    /// distance within a hundredth of the disocclusion test's tolerance,
    /// `depth_tolerance * d + 0.01` m, and the sky's 0 stays 0.
    #[test]
    fn the_taa_depth_history_keeps_view_distance_within_the_disocclusion_tolerance() {
        let tolerance = PostStack::default().taa.depth_tolerance;
        assert!(crate::shaders::TAA_WGSL.contains("const HISTORY_DISTANCE_MAX: f32 = 65504.0;"));
        assert!(crate::shaders::TAA_WGSL
            .contains("return clamp(view_distance(d), 1e-4, HISTORY_DISTANCE_MAX);"));
        let mut d = 1e-4f32;
        let mut checked = 0;
        while d <= 65504.0 {
            let stored = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(d));
            assert!(stored > 0.0, "{d} reads as sky");
            let error = (stored - d).abs();
            assert!(
                error <= 0.01 * (tolerance * d + 0.01),
                "{d} m stored as {stored}"
            );
            d *= 1.01;
            checked += 1;
        }
        assert!(checked > 1500);
        for km in [1.0f32, 10.0, 30.0] {
            let d = km * 1000.0;
            let stored = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(d));
            assert!((stored - d).abs() / d <= 2f32.powi(-11), "{km} km");
        }
        assert_eq!(euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(0.0)), 0.0);
    }

    #[test]
    fn camera_effects_apply_by_key_and_are_off_by_default() {
        let mut stack = PostStack::default();
        assert!(!stack.dof.enabled && !stack.motion_blur.enabled);
        assert!(!stack.lens.pass_needed() && !stack.lens.grain);
        let on = SettingValue::Bool(true);
        for key in EFFECT_TOGGLES {
            assert!(SETTINGS.contains(key), "{key}");
            assert!(stack.apply_setting(key, &on), "{key}");
            assert!(!stack.apply_setting(key, &SettingValue::Text("yes".into())));
        }
        assert!(stack.dof.enabled && stack.motion_blur.enabled);
        let l = stack.lens;
        assert!(l.grain && l.chromatic_aberration && l.vignette && l.flare && l.dirt);
        assert!(stack.apply_setting(DOF, &SettingValue::Bool(false)));
        assert!(!stack.dof.enabled);
        assert!(stack.apply_setting(DOF_QUALITY, &SettingValue::Text("bokeh".into())));
        assert_eq!(stack.dof.quality, DofQuality::Bokeh);
        assert!(!stack.apply_setting(DOF_QUALITY, &SettingValue::Text("tiles".into())));
        // The quality presets: one ring on Low, bokeh on Ultra.
        stack.set_quality(QualityTier::Low);
        assert_eq!(stack.dof.quality, DofQuality::Gaussian);
        stack.set_quality(QualityTier::Medium);
        assert_eq!(stack.dof.quality, DofQuality::Gather);
        stack.set_quality(QualityTier::Ultra);
        assert_eq!(stack.dof.quality, DofQuality::Bokeh);
        // One camera for exposure and the lens.
        let camera = PhysicalCamera {
            aperture_f: 1.4,
            focal_length_mm: 85.0,
            ..PhysicalCamera::default()
        };
        stack.set_camera(camera);
        assert_eq!(stack.exposure.mode, ExposureMode::PhysicalCamera(camera));
        assert_eq!(stack.dof.camera, camera);
    }

    #[test]
    fn hdr_output_settings_apply_by_key() {
        let mut stack = PostStack::default();
        assert_eq!(stack.output.mode, OutputMode::Sdr);
        for key in [HDR_MODE, HDR_PEAK_NITS, PAPER_WHITE] {
            assert!(SETTINGS.contains(&key), "{key}");
        }
        assert!(stack.apply_setting(HDR_MODE, &SettingValue::Text("hdr10".into())));
        assert_eq!(stack.output.mode, OutputMode::Hdr10Pq);
        assert!(stack.apply_setting(HDR_MODE, &SettingValue::Text("scrgb".into())));
        assert_eq!(stack.output.mode, OutputMode::ScRgb);
        assert!(!stack.apply_setting(HDR_MODE, &SettingValue::Text("dolby".into())));
        assert!(stack.apply_setting(HDR_PEAK_NITS, &SettingValue::Float(1500.0)));
        assert_eq!(stack.output.peak(), 1500.0);
        assert!(stack.apply_setting(HDR_PEAK_NITS, &SettingValue::Float(0.0)));
        assert_eq!(stack.output.peak(), stack.output.display_peak_nits);
        assert!(stack.apply_setting(PAPER_WHITE, &SettingValue::Float(300.0)));
        assert_eq!(stack.output.paper_white_nits, 300.0);
        assert!(stack.apply_setting(PAPER_WHITE, &SettingValue::Float(5000.0)));
        assert_eq!(
            stack.output.paper_white_nits, 500.0,
            "clamped to the setting's range"
        );
        // The competitive profile has no rule about the output: HDR stays the player's choice.
        stack.set_profile(PostProfile::Competitive);
        assert_eq!(stack.output.mode, OutputMode::ScRgb);
    }

    #[test]
    fn profiles_turn_forbidden_camera_effects_off() {
        let all_on = || {
            let mut stack = PostStack::default();
            for key in EFFECT_TOGGLES {
                assert!(stack.apply_setting(key, &SettingValue::Bool(true)));
            }
            stack
        };
        // Competitive: everything but lens dirt is forbidden, and stays refused.
        let mut stack = all_on();
        stack.set_profile(PostProfile::Competitive);
        assert!(!stack.dof.enabled && !stack.motion_blur.enabled);
        let l = stack.lens;
        assert!(!l.grain && !l.chromatic_aberration && !l.vignette && !l.flare);
        assert!(l.dirt, "the competitive rules do not name lens dirt");
        for key in [
            DOF,
            MOTION_BLUR,
            GRAIN,
            CHROMATIC_ABERRATION,
            VIGNETTE,
            LENS_FLARE,
        ] {
            assert!(
                stack.try_setting(key, &SettingValue::Bool(true)).is_err(),
                "{key}"
            );
            assert!(
                stack.apply_setting(key, &SettingValue::Bool(false)),
                "{key}"
            );
        }
        assert!(!stack.dof.enabled && !stack.motion_blur.enabled && !stack.lens.grain);
        // Reduced motion: what moves on its own goes; depth of field and the vignette stay.
        let mut stack = all_on();
        stack.set_reduced_motion(true);
        assert!(!stack.motion_blur.enabled && !stack.lens.grain && !stack.lens.flare);
        assert!(stack.dof.enabled && stack.lens.vignette && stack.lens.chromatic_aberration);
        assert!(stack
            .try_setting(MOTION_BLUR, &SettingValue::Bool(true))
            .is_err());
    }

    #[test]
    fn drs_settings_apply_by_key_and_the_competitive_rules_bound_them() {
        let mut stack = PostStack::default();
        assert!(!stack.drs.enabled, "off unless settings turn it on");
        for (key, value) in [
            (DRS, SettingValue::Bool(true)),
            (DRS_TARGET_MS, SettingValue::Float(12.0)),
            (DRS_MIN_SCALE, SettingValue::Float(0.55)),
            (DRS_MAX_SCALE, SettingValue::Float(0.9)),
            (DRS_HYSTERESIS, SettingValue::Float(0.03)),
        ] {
            assert!(stack.apply_setting(key, &value), "{key}");
            assert!(SETTINGS.contains(&key), "{key}");
        }
        let d = stack.drs;
        assert!(d.enabled && d.target_gpu_ms == 12.0 && d.hysteresis == 0.03);
        assert_eq!((d.min_scale, d.max_scale), (0.55, 0.9));
        assert!(!stack.apply_setting(DRS, &SettingValue::Float(1.0)));
        // Competitive: at least 67% and at most 7.5 ms, pulled inside and refused outside.
        stack.set_profile(PostProfile::Competitive);
        assert_eq!(stack.drs.min_scale, 0.67);
        assert_eq!(stack.drs.target_gpu_ms, 7.5);
        assert!(stack
            .try_setting(DRS_MIN_SCALE, &SettingValue::Float(0.5))
            .is_err());
        assert!(stack
            .try_setting(DRS_TARGET_MS, &SettingValue::Float(15.0))
            .is_err());
        assert!(stack.apply_setting(DRS_TARGET_MS, &SettingValue::Float(6.0)));
        assert_eq!(stack.drs.bounds(), (0.67, 0.9));
    }

    #[test]
    fn upscaler_setting_applies_and_the_competitive_profile_refuses_ml() {
        let mut stack = PostStack::default();
        assert_eq!(stack.upscale.upscaler, "auto");
        assert!(stack.apply_setting(UPSCALER, &SettingValue::Text("FSR".into())));
        assert_eq!(stack.upscale.upscaler, "fsr");
        assert!(!stack.apply_setting(UPSCALER, &SettingValue::Text(" ".into())));
        assert!(!stack.apply_setting(UPSCALER, &SettingValue::Bool(true)));
        stack.set_profile(PostProfile::Competitive);
        assert!(stack
            .try_setting(UPSCALER, &SettingValue::Text("ml".into()))
            .is_err());
        assert!(stack.apply_setting(UPSCALER, &SettingValue::Text("fsr".into())));
    }
}
