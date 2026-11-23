//! The `r.env.*` settings the sky, the atmosphere and height fog honour, from
//! `environment.settings.ron`. Keys for clouds and water wait for those features.

use euc_reflect::settings::SettingValue;

/// `r.env.fog_far_m`: how far from the camera fog accumulates, in metres.
pub const FOG_FAR_M: &str = "r.env.fog_far_m";
/// `r.env.competitive_max_extinction`: the most fog extinction per metre in competitive modes.
pub const COMPETITIVE_MAX_EXTINCTION: &str = "r.env.competitive_max_extinction";
/// `r.env.debug_view`: `fog_media`, `fog_inscatter` and, with the atmosphere on,
/// `atmosphere_luts` are drawn; the others need features that are not built and draw nothing.
pub const DEBUG_VIEW: &str = "r.env.debug_view";
/// `r.env.sky_view_steps`: raymarch steps per texel of the atmosphere's sky-view table.
pub const SKY_VIEW_STEPS: &str = "r.env.sky_view_steps";
/// `r.env.aerial_perspective`: whether the atmosphere scatters light over distant geometry.
pub const AERIAL_PERSPECTIVE: &str = "r.env.aerial_perspective";
/// `r.env.aerial_far_km`: how far the aerial-perspective volume reaches, in kilometres.
pub const AERIAL_FAR_KM: &str = "r.env.aerial_far_km";
/// `r.env.fog_slices`: depth slices in the volumetric fog's froxel grid (ENV-05).
pub const FOG_SLICES: &str = "r.env.fog_slices";

/// Every key [`EnvSettings::apply`] reads.
pub const KEYS: &[&str] = &[
    FOG_FAR_M,
    COMPETITIVE_MAX_EXTINCTION,
    DEBUG_VIEW,
    SKY_VIEW_STEPS,
    AERIAL_PERSPECTIVE,
    AERIAL_FAR_KM,
    FOG_SLICES,
];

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
}

impl EnvDebugView {
    /// The shader's number for the view.
    pub(crate) fn code(self) -> f32 {
        match self {
            EnvDebugView::Off => 0.0,
            EnvDebugView::FogMedia => 1.0,
            EnvDebugView::FogInscatter => 2.0,
            EnvDebugView::AtmosphereLuts => 3.0,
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
                    // Cloud density, ocean, flow and wetness views need features this crate
                    // does not have yet.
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
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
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
        assert!(s.apply(AERIAL_FAR_KM, &SettingValue::Float(1.0)));
        assert_eq!(s.aerial_far_km, 8.0);
        assert!(s.apply(AERIAL_FAR_KM, &SettingValue::Int(128)));
        assert_eq!(s.aerial_far_km, 128.0);
        assert!(!s.apply(FOG_FAR_M, &SettingValue::Text("far".into())));
        assert!(!s.apply("r.env.cloud_steps", &SettingValue::Int(32)));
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
}
