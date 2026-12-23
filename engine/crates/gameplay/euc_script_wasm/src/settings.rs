//! The sandbox's settings, declared in `scripting.settings.ron`.

use euc_reflect::settings::SettingValue;
use euc_script::{FaultPolicy, ScriptSettings};

/// Setting key: the most memory one module may use, in MiB.
pub const MAX_MEMORY_MB_KEY: &str = "script.wasm.max_memory_mb";
/// Setting key: fuel for one call into a module.
pub const FUEL_PER_CALL_KEY: &str = "script.wasm.fuel_per_call";
/// Setting key: faults within the window that disable a module.
pub const TRAP_LIMIT_KEY: &str = "script.wasm.trap_limit";
/// Setting key: the window faults are counted in, in seconds of game ticks.
pub const TRAP_WINDOW_S_KEY: &str = "script.wasm.trap_window_s";

/// What limits a module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmSettings {
    /// `script.wasm.max_memory_mb`. A manifest may ask for less.
    pub max_memory_mb: u32,
    /// `script.wasm.fuel_per_call`: fuel for each system's call, and for `_initialize`.
    pub fuel_per_call: u64,
    /// `script.wasm.trap_limit`, read by [`FaultPolicy::DisableModule`].
    pub trap_limit: u32,
    /// `script.wasm.trap_window_s`, counted in ticks.
    pub trap_window_s: u32,
    /// `script.fault_policy`, shared with graphs.
    pub fault_policy: FaultPolicy,
}

impl Default for WasmSettings {
    fn default() -> Self {
        Self {
            max_memory_mb: 64,
            fuel_per_call: 1_000_000,
            trap_limit: 3,
            trap_window_s: 60,
            fault_policy: FaultPolicy::DisableModule,
        }
    }
}

impl WasmSettings {
    /// Reads the sandbox's settings through `get`, such as a resolved settings catalogue.
    /// A missing, ill-typed or out-of-range value keeps its default, so no file can lift a limit.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let whole = |key: &str, min: u32, max: u32| {
            get(key)
                .and_then(|value| value.as_f64())
                .filter(|v| v.fract() == 0.0 && (f64::from(min)..=f64::from(max)).contains(v))
                .map(|v| v as u32)
        };
        let default = Self::default();
        Self {
            max_memory_mb: whole(MAX_MEMORY_MB_KEY, 8, 1024).unwrap_or(default.max_memory_mb),
            fuel_per_call: whole(FUEL_PER_CALL_KEY, 10_000, 1_000_000_000)
                .map_or(default.fuel_per_call, u64::from),
            trap_limit: whole(TRAP_LIMIT_KEY, 1, 100).unwrap_or(default.trap_limit),
            trap_window_s: whole(TRAP_WINDOW_S_KEY, 1, 3600).unwrap_or(default.trap_window_s),
            fault_policy: ScriptSettings::from_settings(&get).fault_policy,
        }
    }
}
