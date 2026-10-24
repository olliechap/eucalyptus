//! The post stack (per-view configuration), the jitter sequence and the `r.post.*` settings
//! this crate reads.

use euc_reflect::settings::SettingValue;
use euc_renderer::QualityTier;

use crate::access::{
    AccessSettings, COLORBLIND_FILTER, COLORBLIND_SIMULATION, COLORBLIND_STRENGTH, FLASH_LIMITER,
    SHARPEN,
};
use crate::color::{ColorGrade, Tonemapper};
use crate::exposure::ExposureSettings;
use crate::profile::{PostProfileRules, ProfileViolation};

/// `r.post.taa_gamma`: width of the TAA history clip box in standard deviations.
pub const TAA_GAMMA: &str = "r.post.taa_gamma";
/// `r.post.bloom`: bloom on or off.
pub const BLOOM: &str = "r.post.bloom";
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

/// `r.post.paper_white`: white in HDR, in nits. The renderer reads it
/// (`euc_renderer::settings::PAPER_WHITE`) and hands it to the UI on a float output; the
/// stack's own HDR output, which would scale paper-white scene values by it, is not built.
pub const PAPER_WHITE: &str = "r.post.paper_white";

/// Every setting key the post feature reads.
pub const SETTINGS: &[&str] = &[
    TAA_GAMMA,
    BLOOM,
    EXPOSURE_COMPENSATION,
    TONEMAPPER,
    LUT_SIZE,
    SHARPEN,
    FLASH_LIMITER,
    COLORBLIND_FILTER,
    COLORBLIND_STRENGTH,
    COLORBLIND_SIMULATION,
    REDUCED_MOTION,
    SCALE,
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
    /// one over this.
    pub max_history: f32,
    /// Halton phases before the jitter sequence repeats.
    pub phases: u32,
    /// Relative view-depth change past which history counts as disoccluded.
    pub depth_tolerance: f32,
    /// A camera move longer than this in one frame resets history (a teleport).
    pub teleport_distance_m: f32,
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
}

impl Default for BloomSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            intensity: 0.04,
            threshold: 0.0,
            knee: 0.5,
            max_levels: 6,
        }
    }
}

/// Rendering below the output size and upsampling to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpscaleSettings {
    /// Render size per axis as a share of the output, 0.33 to 1 (`r.post.scale`). The stack's
    /// default is 1 (native), so previews and captures that apply no settings stay native;
    /// games get the settings catalogue's 0.67 when they apply settings.
    pub scale: f32,
}

impl Default for UpscaleSettings {
    fn default() -> Self {
        Self { scale: 1.0 }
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
    pub grade: ColorGrade,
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
}

impl Default for PostStack {
    fn default() -> Self {
        Self {
            profile: PostProfile::SinglePlayer,
            exposure: ExposureSettings::default(),
            bloom: BloomSettings::default(),
            taa: TaaSettings::default(),
            upscale: UpscaleSettings::default(),
            grade: ColorGrade::default(),
            lut_size: 33,
            debug: PostDebug::Off,
            access: AccessSettings::default(),
            reduced_motion: false,
            rules: None,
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

    /// Pulls the stack's values inside its rules (exposure compensation into its range, a kept
    /// toggle on).
    pub fn enforce(&mut self) {
        let Some(rules) = &self.rules else {
            return;
        };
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
        match key {
            TAA_GAMMA => value.as_f64().is_some_and(|v| {
                self.taa.gamma = (v as f32).clamp(0.5, 2.0);
                true
            }),
            SCALE => value.as_f64().is_some_and(|v| {
                self.upscale.scale = (v as f32).clamp(0.33, 1.0);
                true
            }),
            BLOOM => value.as_bool().is_some_and(|on| {
                self.bloom.enabled = on;
                true
            }),
            EXPOSURE_COMPENSATION => value.as_f64().is_some_and(|v| {
                self.exposure.compensation_ev = (v as f32).clamp(-5.0, 5.0);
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
    /// 65³ on Ultra (and Cinematic) and 33³ below.
    pub fn set_quality(&mut self, tier: QualityTier) {
        self.lut_size = if tier >= QualityTier::Ultra { 65 } else { 33 };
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
        assert!(!stack.apply_setting("r.post.dof", &SettingValue::Bool(true)));
        stack.set_quality(QualityTier::Ultra);
        assert_eq!(stack.lut_size, 65);
        stack.set_quality(QualityTier::High);
        assert_eq!(stack.lut_size, 33);
    }
}
