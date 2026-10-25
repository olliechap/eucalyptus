//! The `rhi.*` settings this crate reads, from `rhi.settings.ron`.

use std::path::PathBuf;

use euc_reflect::settings::{Resolved, SettingValue};

use crate::swapchain::PresentMode;

/// `rhi.present_mode`: fifo, mailbox, immediate, vrr or low_latency.
pub const PRESENT_MODE: &str = "rhi.present_mode";
/// `rhi.max_frames_in_flight`: 1 to 3 frames the CPU may record ahead.
pub const MAX_FRAMES_IN_FLIGHT: &str = "rhi.max_frames_in_flight";
/// `rhi.validate`: the engine's own recording checks (barriers, states, push constants).
pub const VALIDATE: &str = "rhi.validate";
/// `rhi.api_validation`: the native API's validation layer, at instance creation.
pub const API_VALIDATION: &str = "rhi.api_validation";
/// `rhi.pso_cache_path`: the folder compiled pipelines persist in; empty is the platform's cache
/// folder.
pub const PSO_CACHE_PATH: &str = "rhi.pso_cache_path";
/// The cache file's name inside that folder.
pub const PSO_CACHE_FILE: &str = "pipelines.mpso";

/// The `.mpso` file `rhi.pso_cache_path` names for application `app`, for
/// [`crate::DeviceDesc::pso_cache`]: by default the user's cache folder for that application,
/// never the install folder or a package. `None` when the setting is empty and the platform has no
/// cache folder, and always on the web, which has no file system to keep a driver blob in.
pub fn pso_cache_file(lookup: &dyn Fn(&str) -> Option<SettingValue>, app: &str) -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let folder = lookup(PSO_CACHE_PATH)
        .as_ref()
        .and_then(SettingValue::as_str)
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from);
    let folder = match folder {
        Some(folder) => folder,
        None => euc_platform::known_dir(app, euc_platform::KnownDir::Cache).ok()?,
    };
    Some(folder.join(PSO_CACHE_FILE))
}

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

    #[test]
    fn the_cache_file_follows_the_setting() {
        let set =
            |key: &str| (key == PSO_CACHE_PATH).then(|| SettingValue::Text("/games/cache".into()));
        assert_eq!(
            pso_cache_file(&set, "game"),
            Some(PathBuf::from("/games/cache").join(PSO_CACHE_FILE))
        );
        // Empty is the platform's cache folder for the application, when it has one.
        let empty = |_: &str| Some(SettingValue::Text(String::new()));
        if let Ok(folder) = euc_platform::known_dir("game", euc_platform::KnownDir::Cache) {
            assert_eq!(
                pso_cache_file(&empty, "game"),
                Some(folder.join(PSO_CACHE_FILE))
            );
        }
    }
}
