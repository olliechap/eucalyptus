//! The anti-cheat settings (`anti-cheat.settings.ron`).

use euc_reflect::settings::{SettingValue, Values};

use crate::case::CasePolicy;

/// Anti-cheat settings from a game's saved values. Unset or out-of-range keys keep the spec's
/// defaults or are clamped to the declared range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AntiCheatSettings {
    /// `anticheat.movement_slack`, 1 to 1.5.
    pub movement_slack: f32,
    /// `anticheat.los_sample_n`, 1 to 16.
    pub los_sample_n: u32,
    /// `anticheat.visibility_hysteresis_ms`, 0 to 1000.
    pub visibility_hysteresis_ms: u32,
    /// `anticheat.model_threshold`, 0 to 1.
    pub model_threshold: f32,
    /// `anticheat.integrity_required`.
    pub integrity_required: bool,
    /// `anticheat.heartbeat_s`, 5 to 120.
    pub heartbeat_s: u32,
    /// `anticheat.auto_restrict`.
    pub auto_restrict: bool,
}

impl Default for AntiCheatSettings {
    fn default() -> Self {
        Self {
            movement_slack: 1.05,
            los_sample_n: 4,
            visibility_hysteresis_ms: 150,
            model_threshold: 0.97,
            integrity_required: false,
            heartbeat_s: 30,
            auto_restrict: true,
        }
    }
}

impl AntiCheatSettings {
    /// The project's saved values for this module, relative to a game folder.
    pub const CONFIG_PATH: &'static str = "config/anti-cheat.ron";

    pub fn from_values(values: &Values) -> Self {
        let num = |key: &str, min: f64, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max))
        };
        let flag = |key: &str| values.get(key).and_then(SettingValue::as_bool);
        let mut out = Self::default();
        if let Some(v) = num("anticheat.movement_slack", 1.0, 1.5) {
            out.movement_slack = v as f32;
        }
        if let Some(v) = num("anticheat.los_sample_n", 1.0, 16.0) {
            out.los_sample_n = v as u32;
        }
        if let Some(v) = num("anticheat.visibility_hysteresis_ms", 0.0, 1000.0) {
            out.visibility_hysteresis_ms = v as u32;
        }
        if let Some(v) = num("anticheat.model_threshold", 0.0, 1.0) {
            out.model_threshold = v as f32;
        }
        if let Some(v) = flag("anticheat.integrity_required") {
            out.integrity_required = v;
        }
        if let Some(v) = num("anticheat.heartbeat_s", 5.0, 120.0) {
            out.heartbeat_s = v as u32;
        }
        if let Some(v) = flag("anticheat.auto_restrict") {
            out.auto_restrict = v;
        }
        out
    }

    /// What the case book reads.
    pub fn case_policy(&self) -> CasePolicy {
        CasePolicy {
            model_threshold: self.model_threshold,
            auto_restrict: self.auto_restrict,
        }
    }
}
