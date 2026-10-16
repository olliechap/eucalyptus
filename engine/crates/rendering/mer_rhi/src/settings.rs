//! The `rhi.*` settings this crate reads, from `rhi.settings.ron`.

use mer_reflect::settings::{Resolved, SettingValue};

use crate::swapchain::PresentMode;

/// `rhi.present_mode`: fifo, mailbox, immediate, vrr or low_latency.
pub const PRESENT_MODE: &str = "rhi.present_mode";
/// `rhi.max_frames_in_flight`: 1 to 3 frames the CPU may record ahead.
pub const MAX_FRAMES_IN_FLIGHT: &str = "rhi.max_frames_in_flight";
/// `rhi.validate`: the engine's own recording checks (barriers, states, push constants).
pub const VALIDATE: &str = "rhi.validate";
/// `rhi.api_validation`: the native API's validation layer, at instance creation.
pub const API_VALIDATION: &str = "rhi.api_validation";

/// RHI settings with their defaults from `rhi.settings.ron`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RhiSettings {
    pub present_mode: PresentMode,
    pub max_frames_in_flight: u8,
    pub validate: bool,
    pub api_validation: bool,
}

impl Default for RhiSettings {
    fn default() -> Self {
        Self {
            present_mode: PresentMode::Vrr,
            max_frames_in_flight: 2,
            validate: cfg!(debug_assertions),
            api_validation: false,
        }
    }
}

impl RhiSettings {
    /// Reads every key through `lookup`; missing or malformed values keep the default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let mut out = Self::default();
        if let Some(mode) = lookup(PRESENT_MODE)
            .as_ref()
            .and_then(SettingValue::as_str)
            .and_then(PresentMode::parse)
        {
            out.present_mode = mode;
        }
        if let Some(frames) = lookup(MAX_FRAMES_IN_FLIGHT).and_then(|v| v.as_f64()) {
            out.max_frames_in_flight = frames.clamp(1.0, 3.0) as u8;
        }
        if let Some(on) = lookup(VALIDATE).and_then(|v| v.as_bool()) {
            out.validate = on;
        }
        if let Some(on) = lookup(API_VALIDATION).and_then(|v| v.as_bool()) {
            out.api_validation = on;
        }
        out
    }

    pub fn from_resolved(resolved: &Resolved) -> Self {
        Self::from_lookup(&|key| resolved.get(key).cloned())
    }

    /// Applies the settings that can change on a live device.
    pub fn apply(&self, device: &crate::Device) {
        device.set_max_frames_in_flight(self.max_frames_in_flight);
        device.set_validation(self.validate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_known_keys_and_keep_defaults_otherwise() {
        let lookup = |key: &str| match key {
            "rhi.present_mode" => Some(SettingValue::Text("low_latency".into())),
            "rhi.max_frames_in_flight" => Some(SettingValue::Int(7)),
            "rhi.validate" => Some(SettingValue::Text("nonsense".into())),
            _ => None,
        };
        let settings = RhiSettings::from_lookup(&lookup);
        assert_eq!(settings.present_mode, PresentMode::LowLatency);
        assert_eq!(settings.max_frames_in_flight, 3);
        assert_eq!(settings.validate, RhiSettings::default().validate);
        assert!(!settings.api_validation);
    }
}
