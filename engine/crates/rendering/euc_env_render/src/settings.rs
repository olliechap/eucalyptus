//! The `r.env.*` settings the analytic sky and height fog honour, from
//! `environment.settings.ron`. Keys for clouds, volumetric fog grids, water and the atmosphere
//! LUTs wait for those features.

use euc_reflect::settings::SettingValue;

/// `r.env.fog_far_m`: how far from the camera fog accumulates, in metres.
pub const FOG_FAR_M: &str = "r.env.fog_far_m";
/// `r.env.competitive_max_extinction`: the most fog extinction per metre in competitive modes.
pub const COMPETITIVE_MAX_EXTINCTION: &str = "r.env.competitive_max_extinction";
/// `r.env.debug_view`: `fog_media` and `fog_inscatter` are drawn; the others need features
/// that are not built and draw nothing.
pub const DEBUG_VIEW: &str = "r.env.debug_view";

/// Every key [`EnvSettings::apply`] reads.
pub const KEYS: &[&str] = &[FOG_FAR_M, COMPETITIVE_MAX_EXTINCTION, DEBUG_VIEW];

/// What the environment pass shows in place of the scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EnvDebugView {
    #[default]
    Off,
    /// The fog amount, 0 to 1, as grey.
    FogMedia,
    /// The fog's colour where it is thick.
    FogInscatter,
}

impl EnvDebugView {
    /// The shader's number for the view.
    pub(crate) fn code(self) -> f32 {
        match self {
            EnvDebugView::Off => 0.0,
            EnvDebugView::FogMedia => 1.0,
            EnvDebugView::FogInscatter => 2.0,
        }
    }
}

/// The settings with their defaults from `environment.settings.ron`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvSettings {
    pub fog_far_m: f32,
    pub competitive_max_extinction: f32,
    pub debug_view: EnvDebugView,
}

impl Default for EnvSettings {
    fn default() -> Self {
        Self {
            fog_far_m: 2_000.0,
            competitive_max_extinction: 0.01,
            debug_view: EnvDebugView::Off,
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
                    // Atmosphere LUTs, cloud density, ocean, flow and wetness views need
                    // features this crate does not have yet.
                    Some(_) => EnvDebugView::Off,
                    None => return false,
                };
                self.debug_view = view;
                true
            }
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
        assert!(!s.apply(FOG_FAR_M, &SettingValue::Text("far".into())));
        assert!(!s.apply("r.env.cloud_steps", &SettingValue::Int(32)));
        assert_eq!(s.fog_far_m, 500.0);
    }
}
