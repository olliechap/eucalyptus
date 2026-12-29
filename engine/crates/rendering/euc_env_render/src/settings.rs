//! The `r.env.*` settings the sky, the atmosphere and height fog honour, from
//! `environment.settings.ron`. The keys for ripples and caustics wait for those features.

use euc_reflect::settings::SettingValue;

/// `r.env.fog_far_m`: how far from the camera fog accumulates, in metres.
pub const FOG_FAR_M: &str = "r.env.fog_far_m";
/// `r.env.competitive_max_extinction`: the most fog extinction per metre in competitive modes.
pub const COMPETITIVE_MAX_EXTINCTION: &str = "r.env.competitive_max_extinction";
/// `r.env.debug_view`: `fog_media`, `fog_inscatter` and, with the atmosphere on,
/// `atmosphere_luts` are drawn, with clouds `cloud_density`, with a wet clipmap `wetness`, and with a
/// wind sea `ocean_cascades`;
/// the others need features that are not built and draw nothing.
pub const DEBUG_VIEW: &str = "r.env.debug_view";
/// `r.env.sky_view_steps`: raymarch steps per texel of the atmosphere's sky-view table.
pub const SKY_VIEW_STEPS: &str = "r.env.sky_view_steps";
/// `r.env.aerial_perspective`: whether the atmosphere scatters light over distant geometry.
pub const AERIAL_PERSPECTIVE: &str = "r.env.aerial_perspective";
/// `r.env.aerial_far_km`: how far the aerial-perspective volume reaches, in kilometres.
pub const AERIAL_FAR_KM: &str = "r.env.aerial_far_km";
/// `r.env.fog_slices`: depth slices in the volumetric fog's froxel grid (ENV-05).
pub const FOG_SLICES: &str = "r.env.fog_slices";
/// `r.env.fog_temporal`: jittered froxel samples blended with last frame's (ENV-17).
pub const FOG_TEMPORAL: &str = "r.env.fog_temporal";
/// `r.env.fog_smoke`: the media target VFX's smoke writes into the fog (ENV-18).
pub const FOG_SMOKE: &str = "r.env.fog_smoke";

/// `r.env.cloud_steps`: view march steps through a cloud layer (ENV-06).
pub const CLOUD_STEPS: &str = "r.env.cloud_steps";
/// `r.env.cloud_light_steps`: steps toward the light at each cloud sample.
pub const CLOUD_LIGHT_STEPS: &str = "r.env.cloud_light_steps";
/// `r.env.cloud_res_div`: the clouds march at the view's resolution divided by this.
pub const CLOUD_RES_DIV: &str = "r.env.cloud_res_div";
/// `r.env.cloud_shadow_res`: texels a side of the cloud shadow map.
pub const CLOUD_SHADOW_RES: &str = "r.env.cloud_shadow_res";
/// `r.env.cloud_temporal`: one texel in 16 marched a frame, the rest reprojected (ENV-16).
pub const CLOUD_TEMPORAL: &str = "r.env.cloud_temporal";
/// `r.env.cloud_mode`: `volumetric`, or `flat` for the cached layer of the competitive tier
/// (ENV-23).
pub const CLOUD_MODE: &str = "r.env.cloud_mode";
/// `r.env.water_quality`: `low`, `medium` or `high`, how water is shaded (ENV-39).
pub const WATER_QUALITY: &str = "r.env.water_quality";
/// `r.env.ocean_cascades`: how many layers of its finest waves the sea is drawn with, 0 to 3 (ENV-32).
pub const OCEAN_CASCADES: &str = "r.env.ocean_cascades";
/// `r.env.water.cpu_fft_res`: cells a side of a wind sea's grid of short waves (ENV-33).
pub const WATER_FFT_RES: &str = "r.env.water.cpu_fft_res";

/// Every key [`EnvSettings::apply`] reads.
pub const KEYS: &[&str] = &[
    FOG_FAR_M,
    COMPETITIVE_MAX_EXTINCTION,
    DEBUG_VIEW,
    SKY_VIEW_STEPS,
    AERIAL_PERSPECTIVE,
    AERIAL_FAR_KM,
    FOG_SLICES,
    FOG_TEMPORAL,
    FOG_SMOKE,
    CLOUD_STEPS,
    CLOUD_LIGHT_STEPS,
    CLOUD_RES_DIV,
    CLOUD_SHADOW_RES,
    CLOUD_TEMPORAL,
    CLOUD_MODE,
    WATER_QUALITY,
    WATER_FFT_RES,
    OCEAN_CASCADES,
];

/// How the clouds are drawn (`r.env.cloud_mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CloudMode {
    /// Every view marches its clouds (ENV-06, ENV-16).
    #[default]
    Volumetric,
    /// The competitive tier (ENV-23): no view marches; the clouds are a layer on the sky,
    /// marched from the main view's eye a sixty-fourth a frame and laid over sky pixels, and the
    /// shadow map is held and refreshed the same way.
    Flat,
}

/// How water is shaded (`r.env.water_quality`). The surface, its ripples, the sky and the lamps in
/// it are the same in all three.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WaterQuality {
    /// For phones: what lies beneath is taken from straight behind the pixel, and the light in the
    /// water is not shadowed.
    Low,
    /// What lies beneath is sought where the bent look meets it.
    Medium,
    /// As `Medium`, and lakes, pools and rivers mirror the scene that is in the picture.
    #[default]
    High,
}

/// What the environment pass shows in place of the scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EnvDebugView {
    #[default]
    Off,
    /// The fog amount, 0 to 1, as grey.
    FogMedia,
    /// The fog's colour where it is thick.
    FogInscatter,
    /// The atmosphere's tables: the sky view over the transmittance and the multi-scattering.
    /// Nothing without [`crate::EnvironmentHandle::set_atmosphere`].
    AtmosphereLuts,
    /// Density slices through the cloud layers (ENV-25, [`crate::cloud_density_point`]): Off
    /// unless clouds draw.
    CloudDensity,
    /// Wetness (red), the puddle level (green) and the snow share (blue) on opaque pixels, as
    /// the surface pass reads them (ENV-09). Nothing while the world is dry.
    Wetness,
    /// The slope each layer of the sea's finest waves gives it (ENV-32), about grey: the 250 m layer
    /// red, the 37 m one green, the 5 m one blue.
    OceanCascades,
}

impl EnvDebugView {
    /// The shader's number for the view.
    pub(crate) fn code(self) -> f32 {
        match self {
            EnvDebugView::Off => 0.0,
            EnvDebugView::FogMedia => 1.0,
            EnvDebugView::FogInscatter => 2.0,
            EnvDebugView::AtmosphereLuts => 3.0,
            EnvDebugView::CloudDensity => 4.0,
            EnvDebugView::Wetness => 5.0,
            EnvDebugView::OceanCascades => 6.0,
        }
    }
}

/// The settings with their defaults from `environment.settings.ron`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvSettings {
    pub fog_far_m: f32,
    pub competitive_max_extinction: f32,
    pub debug_view: EnvDebugView,
    pub sky_view_steps: u32,
    pub aerial_perspective: bool,
    pub aerial_far_km: f32,
    pub fog_slices: u32,
    pub fog_temporal: bool,
    pub fog_smoke: bool,
    pub cloud_steps: u32,
    pub cloud_light_steps: u32,
    pub cloud_res_div: u32,
    pub cloud_shadow_res: u32,
    pub cloud_temporal: bool,
    pub cloud_mode: CloudMode,
    pub water_quality: WaterQuality,
    /// 32, 64, 128 or 256. The renderer does not read it: a game gives it to its sea when it
    /// starts, `OceanSettings { cascade: Some(OceanCascade { res }), .. }`, and a server sends its
    /// own with the sea, since two sides with different grids disagree about the water.
    pub water_fft_res: u32,
    pub ocean_cascades: u32,
}

impl Default for EnvSettings {
    fn default() -> Self {
        Self {
            fog_far_m: 2_000.0,
            competitive_max_extinction: 0.01,
            debug_view: EnvDebugView::Off,
            sky_view_steps: 32,
            aerial_perspective: true,
            aerial_far_km: 64.0,
            fog_slices: 64,
            fog_temporal: true,
            fog_smoke: true,
            cloud_steps: 64,
            cloud_light_steps: 6,
            cloud_res_div: 4,
            cloud_shadow_res: 2_048,
            cloud_temporal: true,
            cloud_mode: CloudMode::Volumetric,
            water_quality: WaterQuality::High,
            water_fft_res: 64,
            ocean_cascades: 3,
        }
    }
}

impl EnvSettings {
    /// Applies one setting. Returns true when the key is one of [`KEYS`] and the value fits;
    /// a value out of range is clamped to the settings file's range.
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            FOG_FAR_M => match value.as_f64() {
                Some(m) => {
                    self.fog_far_m = m.clamp(200.0, 10_000.0) as f32;
                    true
                }
                None => false,
            },
            COMPETITIVE_MAX_EXTINCTION => match value.as_f64() {
                Some(e) => {
                    self.competitive_max_extinction = e.clamp(0.0, 1.0) as f32;
                    true
                }
                None => false,
            },
            DEBUG_VIEW => {
                let view = match value.as_str() {
                    Some("off") => EnvDebugView::Off,
                    Some("fog_media") => EnvDebugView::FogMedia,
                    Some("fog_inscatter") => EnvDebugView::FogInscatter,
                    Some("atmosphere_luts") => EnvDebugView::AtmosphereLuts,
                    Some("cloud_density") => EnvDebugView::CloudDensity,
                    Some("wetness") => EnvDebugView::Wetness,
                    Some("ocean_cascades") => EnvDebugView::OceanCascades,
                    // Ocean and flow views need features this crate does not have yet.
                    Some(_) => EnvDebugView::Off,
                    None => return false,
                };
                self.debug_view = view;
                true
            }
            SKY_VIEW_STEPS => match value.as_f64() {
                Some(steps) => {
                    self.sky_view_steps = steps.clamp(8.0, 64.0) as u32;
                    true
                }
                None => false,
            },
            FOG_TEMPORAL => match value.as_bool() {
                Some(on) => {
                    self.fog_temporal = on;
                    true
                }
                None => false,
            },
            FOG_SMOKE => match value.as_bool() {
                Some(on) => {
                    self.fog_smoke = on;
                    true
                }
                None => false,
            },
            CLOUD_MODE => {
                self.cloud_mode = match value.as_str() {
                    Some("volumetric") => CloudMode::Volumetric,
                    Some("flat") => CloudMode::Flat,
                    _ => return false,
                };
                true
            }
            WATER_QUALITY => {
                self.water_quality = match value.as_str() {
                    Some("low") => WaterQuality::Low,
                    Some("medium") => WaterQuality::Medium,
                    Some("high") => WaterQuality::High,
                    _ => return false,
                };
                true
            }
            WATER_FFT_RES => match value.as_f64() {
                Some(res) if [32.0, 64.0, 128.0, 256.0].contains(&res) => {
                    self.water_fft_res = res as u32;
                    true
                }
                _ => false,
            },
            OCEAN_CASCADES => match value.as_f64() {
                Some(layers) if (0.0..=3.0).contains(&layers) => {
                    self.ocean_cascades = layers.round() as u32;
                    true
                }
                _ => false,
            },
            CLOUD_TEMPORAL => match value.as_bool() {
                Some(on) => {
                    self.cloud_temporal = on;
                    true
                }
                None => false,
            },
            AERIAL_PERSPECTIVE => match value.as_bool() {
                Some(on) => {
                    self.aerial_perspective = on;
                    true
                }
                None => false,
            },
            AERIAL_FAR_KM => match value.as_f64() {
                Some(km) => {
                    self.aerial_far_km = km.clamp(8.0, 256.0) as f32;
                    true
                }
                None => false,
            },
            FOG_SLICES => match value.as_f64() {
                Some(slices) => {
                    self.fog_slices = slices.clamp(16.0, 128.0) as u32;
                    true
                }
                None => false,
            },
            CLOUD_STEPS | CLOUD_LIGHT_STEPS | CLOUD_RES_DIV | CLOUD_SHADOW_RES => {
                let Some(v) = value.as_f64() else {
                    return false;
                };
                match key {
                    CLOUD_STEPS => self.cloud_steps = v.clamp(16.0, 128.0) as u32,
                    CLOUD_LIGHT_STEPS => self.cloud_light_steps = v.clamp(2.0, 16.0) as u32,
                    CLOUD_RES_DIV => self.cloud_res_div = v.clamp(1.0, 8.0) as u32,
                    _ => self.cloud_shadow_res = v.clamp(256.0, 4_096.0) as u32,
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_reflect::settings::ModuleSettings;

    use super::*;

    #[test]
    fn settings_read_known_keys_and_clamp() {
        let mut s = EnvSettings::default();
        assert!(s.apply(FOG_FAR_M, &SettingValue::Int(50_000)));
        assert_eq!(s.fog_far_m, 10_000.0);
        assert!(s.apply(FOG_FAR_M, &SettingValue::Float(500.0)));
        assert_eq!(s.fog_far_m, 500.0);
        assert!(s.apply(COMPETITIVE_MAX_EXTINCTION, &SettingValue::Float(0.002)));
        assert_eq!(s.competitive_max_extinction, 0.002);
        assert!(s.apply(DEBUG_VIEW, &SettingValue::Text("fog_media".into())));
        assert_eq!(s.debug_view, EnvDebugView::FogMedia);
        assert!(s.apply(DEBUG_VIEW, &SettingValue::Text("cloud_density".into())));
        assert_eq!(s.debug_view, EnvDebugView::CloudDensity);
        assert!(s.apply(DEBUG_VIEW, &SettingValue::Text("wetness".into())));
        assert_eq!(s.debug_view, EnvDebugView::Wetness);
        assert!(s.apply(DEBUG_VIEW, &SettingValue::Text("ocean_cascades".into())));
        assert_eq!(s.debug_view, EnvDebugView::OceanCascades);
        assert!(s.apply(DEBUG_VIEW, &SettingValue::Text("not_a_view".into())));
        assert_eq!(
            s.debug_view,
            EnvDebugView::Off,
            "unbuilt views draw nothing"
        );
        assert!(s.apply(DEBUG_VIEW, &SettingValue::Text("atmosphere_luts".into())));
        assert_eq!(s.debug_view, EnvDebugView::AtmosphereLuts);
        assert!(s.apply(SKY_VIEW_STEPS, &SettingValue::Int(200)));
        assert_eq!(s.sky_view_steps, 64);
        assert!(s.apply(SKY_VIEW_STEPS, &SettingValue::Int(16)));
        assert_eq!(s.sky_view_steps, 16);
        assert!(s.apply(AERIAL_PERSPECTIVE, &SettingValue::Bool(false)));
        assert!(!s.aerial_perspective);
        assert!(!s.apply(AERIAL_PERSPECTIVE, &SettingValue::Int(1)));
        assert!(s.apply(FOG_TEMPORAL, &SettingValue::Bool(false)));
        assert!(!s.fog_temporal);
        assert!(!s.apply(FOG_TEMPORAL, &SettingValue::Int(0)));
        assert!(s.fog_smoke);
        assert!(s.apply(FOG_SMOKE, &SettingValue::Bool(false)));
        assert!(!s.fog_smoke);
        assert!(!s.apply(FOG_SMOKE, &SettingValue::Int(0)));
        assert!(s.apply(AERIAL_FAR_KM, &SettingValue::Float(1.0)));
        assert_eq!(s.aerial_far_km, 8.0);
        assert!(s.apply(AERIAL_FAR_KM, &SettingValue::Int(128)));
        assert_eq!(s.aerial_far_km, 128.0);
        assert!(!s.apply(FOG_FAR_M, &SettingValue::Text("far".into())));
        assert!(!s.apply("r.env.ripples", &SettingValue::Bool(true)));
        assert_eq!(s.fog_far_m, 500.0);
    }

    #[test]
    fn fog_slices_are_read_and_clamped() {
        let mut s = EnvSettings::default();
        assert_eq!(s.fog_slices, 64);
        assert!(s.apply(FOG_SLICES, &SettingValue::Int(32)));
        assert_eq!(s.fog_slices, 32);
        assert!(s.apply(FOG_SLICES, &SettingValue::Int(4)));
        assert_eq!(s.fog_slices, 16);
        assert!(!s.apply(FOG_SLICES, &SettingValue::Text("many".into())));
    }

    #[test]
    fn water_quality_is_read() {
        let mut s = EnvSettings::default();
        assert_eq!(s.water_quality, WaterQuality::High);
        for (name, want) in [
            ("low", WaterQuality::Low),
            ("medium", WaterQuality::Medium),
            ("high", WaterQuality::High),
        ] {
            assert!(s.apply(WATER_QUALITY, &SettingValue::Text(name.into())));
            assert_eq!(s.water_quality, want);
        }
        // Each preset's value in the settings file is one of them.
        let file = include_str!(
            "../../../../../docs/game-engine/modules/rendering/environment.settings.ron"
        );
        let module = ModuleSettings::from_ron(file).expect("the settings file");
        let quality = module.settings.iter().find(|s| s.key == WATER_QUALITY);
        let quality = quality.expect("the key");
        assert!(s.apply(WATER_QUALITY, &quality.default));
        assert_eq!(s.water_quality, EnvSettings::default().water_quality);
        let tiers = quality.tiers.as_ref().expect("a value a preset");
        let want = [
            WaterQuality::Low,
            WaterQuality::Medium,
            WaterQuality::High,
            WaterQuality::High,
        ];
        for (value, want) in [&tiers.low, &tiers.medium, &tiers.high, &tiers.ultra]
            .into_iter()
            .zip(want)
        {
            assert!(s.apply(WATER_QUALITY, value));
            assert_eq!(s.water_quality, want);
        }
        assert!(!s.apply(WATER_QUALITY, &SettingValue::Text("best".into())));
        assert!(!s.apply(WATER_QUALITY, &SettingValue::Int(1)));
        assert_eq!(s.water_quality, WaterQuality::High);
    }

    #[test]
    fn the_sea_has_up_to_three_layers() {
        let mut s = EnvSettings::default();
        assert_eq!(s.ocean_cascades, 3);
        for layers in [0, 1, 2, 3] {
            assert!(s.apply(OCEAN_CASCADES, &SettingValue::Int(layers)));
            assert_eq!(i64::from(s.ocean_cascades), layers);
        }
        for layers in [-1, 4] {
            assert!(!s.apply(OCEAN_CASCADES, &SettingValue::Int(layers)));
        }
        assert_eq!(s.ocean_cascades, 3);
    }

    #[test]
    fn the_seas_grid_is_one_of_four_sizes() {
        let mut s = EnvSettings::default();
        assert_eq!(s.water_fft_res, 64);
        for res in [32, 128, 256] {
            assert!(s.apply(WATER_FFT_RES, &SettingValue::Int(res)));
            assert_eq!(i64::from(s.water_fft_res), res);
        }
        for res in [0, 16, 48, 512, -64] {
            assert!(!s.apply(WATER_FFT_RES, &SettingValue::Int(res)), "{res}");
        }
        assert_eq!(s.water_fft_res, 256);
        let cascade = euc_env_water::OceanCascade {
            res: s.water_fft_res,
        };
        assert!(cascade.is_valid());
    }

    #[test]
    fn cloud_settings_are_read_and_clamped() {
        let mut s = EnvSettings::default();
        assert_eq!(
            (
                s.cloud_steps,
                s.cloud_light_steps,
                s.cloud_res_div,
                s.cloud_shadow_res
            ),
            (64, 6, 4, 2_048)
        );
        assert!(s.apply(CLOUD_STEPS, &SettingValue::Int(500)));
        assert!(s.apply(CLOUD_LIGHT_STEPS, &SettingValue::Int(1)));
        assert!(s.apply(CLOUD_RES_DIV, &SettingValue::Int(2)));
        assert!(s.apply(CLOUD_SHADOW_RES, &SettingValue::Int(64)));
        assert_eq!(
            (
                s.cloud_steps,
                s.cloud_light_steps,
                s.cloud_res_div,
                s.cloud_shadow_res
            ),
            (128, 2, 2, 256)
        );
        assert!(!s.apply(CLOUD_STEPS, &SettingValue::Text("lots".into())));
        assert!(s.cloud_temporal);
        assert!(s.apply(CLOUD_TEMPORAL, &SettingValue::Bool(false)));
        assert!(!s.cloud_temporal);
        assert!(!s.apply(CLOUD_TEMPORAL, &SettingValue::Int(1)));
        assert_eq!(s.cloud_mode, CloudMode::Volumetric);
        assert!(s.apply(CLOUD_MODE, &SettingValue::Text("flat".into())));
        assert_eq!(s.cloud_mode, CloudMode::Flat);
        assert!(!s.apply(CLOUD_MODE, &SettingValue::Text("puffy".into())));
        assert!(!s.apply(CLOUD_MODE, &SettingValue::Int(1)));
        assert_eq!(s.cloud_mode, CloudMode::Flat);
        assert!(s.apply(CLOUD_MODE, &SettingValue::Text("volumetric".into())));
        assert_eq!(s.cloud_mode, CloudMode::Volumetric);
    }
}
