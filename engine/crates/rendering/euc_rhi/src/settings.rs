//! The `rhi.*` settings this crate reads, from `rhi.settings.ron`.

use std::path::PathBuf;

use euc_reflect::settings::{Resolved, SettingValue};

use crate::device::{BackendPreference, KeepDx12Shaders};
use crate::swapchain::PresentMode;

/// `rhi.present_mode`: fifo, mailbox, immediate, vrr or low_latency.
pub const PRESENT_MODE: &str = "rhi.present_mode";
/// `rhi.api`: the graphics API to start on: auto, vulkan, d3d12, metal or gl (RHI-50).
pub const API: &str = "rhi.api";
/// `rhi.max_frames_in_flight`: 1 to 3 frames the CPU may record ahead.
pub const MAX_FRAMES_IN_FLIGHT: &str = "rhi.max_frames_in_flight";
/// `rhi.validate`: the engine's own recording checks (barriers, states, push constants).
pub const VALIDATE: &str = "rhi.validate";
/// `rhi.api_validation`: the native API's validation layer, at instance creation.
pub const API_VALIDATION: &str = "rhi.api_validation";
/// `rhi.pso_cache_path`: the folder compiled pipelines persist in; empty is the platform's cache
/// folder.
pub const PSO_CACHE_PATH: &str = "rhi.pso_cache_path";
/// `rhi.dx12_shader_cache`: keep Direct3D 12's compiled shaders beside the pipeline cache
/// (RHI-54).
pub const DX12_SHADER_CACHE: &str = "rhi.dx12_shader_cache";
/// `rhi.staging_ring_mb`: the cap on pooled upload staging, in MiB (16 to 2048), read at device
/// creation.
pub const STAGING_RING_MB: &str = "rhi.staging_ring_mb";
/// `rhi.low_latency`: auto, off, on or boost (the fallback provider's pacing, RHI-07).
pub const LOW_LATENCY: &str = "rhi.low_latency";
/// `gameplay.competitive`, which turns an automatic `rhi.low_latency` on.
pub const COMPETITIVE: &str = "gameplay.competitive";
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

/// What `rhi.dx12_shader_cache` asks for, for [`crate::DeviceDesc::dx12_shaders`].
pub fn keep_dx12_shaders(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> KeepDx12Shaders {
    match lookup(DX12_SHADER_CACHE) {
        Some(SettingValue::Bool(true)) => KeepDx12Shaders::Yes,
        _ => KeepDx12Shaders::No,
    }
}

/// RHI settings with their defaults from `rhi.settings.ron`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RhiSettings {
    /// `rhi.api`: the API whose adapters are tried first.
    pub api: BackendPreference,
    pub present_mode: PresentMode,
    pub max_frames_in_flight: u8,
    /// `rhi.validate`. Unset, it is on in debug builds and off in release, as the setting's help
    /// says; the file's `default: false` is the release value.
    pub validate: bool,
    pub api_validation: bool,
    /// `rhi.staging_ring_mb`, for [`RhiSettings::staging_desc`].
    pub staging_ring_mb: u32,
    pub low_latency: LowLatencyMode,
    /// `gameplay.competitive`, read for an automatic `rhi.low_latency`.
    pub competitive: bool,
}

/// `rhi.low_latency`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LowLatencyMode {
    /// On in competitive modes (`gameplay.competitive`).
    Auto,
    Off,
    On,
    /// On, and a vendor provider's boost (P4); the fallback paces as `On` does.
    Boost,
}

impl LowLatencyMode {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "auto" => Self::Auto,
            "off" => Self::Off,
            "on" => Self::On,
            "boost" => Self::Boost,
            _ => return None,
        })
    }
}

impl Default for RhiSettings {
    fn default() -> Self {
        Self {
            api: BackendPreference::Auto,
            present_mode: PresentMode::Vrr,
            max_frames_in_flight: 2,
            validate: cfg!(debug_assertions),
            api_validation: false,
            staging_ring_mb: 256,
            low_latency: LowLatencyMode::Auto,
            competitive: false,
        }
    }
}

impl RhiSettings {
    /// Reads every key through `lookup`; missing or malformed values keep the default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let mut out = Self::default();
        if let Some(api) = lookup(API)
            .as_ref()
            .and_then(SettingValue::as_str)
            .and_then(BackendPreference::parse)
        {
            out.api = api;
        }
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
        if let Some(mb) = lookup(STAGING_RING_MB).and_then(|v| v.as_f64()) {
            out.staging_ring_mb = mb.clamp(16.0, 2048.0) as u32;
        }
        if let Some(mode) = lookup(LOW_LATENCY)
            .as_ref()
            .and_then(SettingValue::as_str)
            .and_then(LowLatencyMode::parse)
        {
            out.low_latency = mode;
        }
        if let Some(on) = lookup(COMPETITIVE).and_then(|v| v.as_bool()) {
            out.competitive = on;
        }
        out
    }

    /// Whether the low-latency provider paces frames: `rhi.low_latency` on or boost, or automatic
    /// in a competitive mode. Never in a browser build, where the page's animation frames pace
    /// the loop and the thread cannot sleep (RHI-34).
    pub fn low_latency_on(&self) -> bool {
        self.low_latency_on_for(cfg!(target_arch = "wasm32"))
    }

    /// [`Self::low_latency_on`] for a browser build (`browser`) or a native one.
    pub fn low_latency_on_for(&self, browser: bool) -> bool {
        if browser {
            return false;
        }
        match self.low_latency {
            LowLatencyMode::Auto => self.competitive,
            LowLatencyMode::Off => false,
            LowLatencyMode::On | LowLatencyMode::Boost => true,
        }
    }

    pub fn from_resolved(resolved: &Resolved) -> Self {
        Self::from_lookup(&|key| resolved.get(key).cloned())
    }

    /// The staging ring a new device gets: `rhi.staging_ring_mb` as the cap, the backing
    /// chosen by the backend.
    pub fn staging_desc(&self) -> crate::StagingDesc {
        crate::StagingDesc {
            cap_bytes: u64::from(self.staging_ring_mb) << 20,
            backing: crate::StagingBacking::Auto,
        }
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
        assert_eq!(settings.low_latency, LowLatencyMode::Auto);
        assert!(!settings.low_latency_on());
    }

    #[test]
    fn low_latency_follows_the_mode_and_competitive() {
        let on = |mode: &str, competitive: bool| {
            let mode = SettingValue::Text(mode.into());
            let lookup = move |key: &str| match key {
                LOW_LATENCY => Some(mode.clone()),
                COMPETITIVE => Some(SettingValue::Bool(competitive)),
                _ => None,
            };
            RhiSettings::from_lookup(&lookup).low_latency_on()
        };
        assert!(!on("auto", false));
        assert!(on("auto", true));
        assert!(!on("off", true));
        assert!(on("on", false));
        assert!(on("boost", false));
        assert!(
            !on("nonsense", false),
            "a bad value keeps the automatic default"
        );
    }

    /// RHI-34: a browser build never paces with the fallback provider, whatever the setting.
    #[test]
    fn low_latency_is_off_in_a_browser() {
        for mode in ["auto", "on", "boost"] {
            let mode = SettingValue::Text(mode.into());
            let lookup = move |key: &str| match key {
                LOW_LATENCY => Some(mode.clone()),
                COMPETITIVE => Some(SettingValue::Bool(true)),
                _ => None,
            };
            let settings = RhiSettings::from_lookup(&lookup);
            assert!(settings.low_latency_on_for(false));
            assert!(!settings.low_latency_on_for(true));
        }
    }

    #[test]
    fn staging_cap_follows_the_setting() {
        let cap = |value: Option<SettingValue>| {
            let lookup = move |key: &str| (key == STAGING_RING_MB).then(|| value.clone()).flatten();
            RhiSettings::from_lookup(&lookup).staging_desc()
        };
        assert_eq!(cap(Some(SettingValue::Int(512))).cap_bytes, 512 << 20);
        assert_eq!(cap(Some(SettingValue::Int(7))).cap_bytes, 16 << 20);
        assert_eq!(cap(Some(SettingValue::Int(99_999))).cap_bytes, 2048 << 20);
        assert_eq!(cap(None).cap_bytes, 256 << 20);
        assert_eq!(
            cap(Some(SettingValue::Text("lots".into()))).cap_bytes,
            256 << 20
        );
        assert_eq!(cap(None).backing, crate::StagingBacking::Auto);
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
