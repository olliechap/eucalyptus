//! The pipeline settings the code reads (`asset-pipeline.settings.ron`).

use std::path::Path;

use mer_reflect::settings::{SettingValue, Values};

use crate::AssetError;

/// Pipeline settings from a project's saved values. Unset keys keep the spec's defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipelineSettings {
    /// `cook.local_parallelism`: cook steps at once; 0 uses the core count minus 2.
    pub local_parallelism: u32,
    /// `cook.hot_reload_debounce_ms`: how long a changed file must stay still before reload.
    pub hot_reload_debounce_ms: u64,
    /// `ddc.local_max_gb`: the local cache's size cap.
    pub ddc_local_max_gb: u64,
}

impl Default for PipelineSettings {
    fn default() -> Self {
        Self {
            local_parallelism: 0,
            hot_reload_debounce_ms: 100,
            ddc_local_max_gb: 200,
        }
    }
}

impl PipelineSettings {
    /// The project's saved values for this module, relative to the project root.
    pub const CONFIG_PATH: &'static str = "config/asset-pipeline.ron";

    pub fn from_values(values: &Values) -> Self {
        let int = |key: &str| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v as u64)
        };
        let mut out = Self::default();
        if let Some(v) = int("cook.local_parallelism") {
            out.local_parallelism = v.min(256) as u32;
        }
        if let Some(v) = int("cook.hot_reload_debounce_ms") {
            out.hot_reload_debounce_ms = v.min(2000);
        }
        if let Some(v) = int("ddc.local_max_gb") {
            out.ddc_local_max_gb = v.clamp(1, 16384);
        }
        out
    }

    /// Reads `config/asset-pipeline.ron` under the project root; defaults when absent.
    pub fn load(project_root: &Path) -> Result<Self, AssetError> {
        let path = project_root.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|e| AssetError::Ron(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(AssetError::Ron(format!("{}: {e}", path.display()))),
        }
    }

    /// Worker threads for cook steps.
    pub fn workers(&self) -> usize {
        match self.local_parallelism {
            0 => std::thread::available_parallelism()
                .map(|n| n.get().saturating_sub(2))
                .unwrap_or(1)
                .max(1),
            n => n as usize,
        }
    }

    pub fn ddc_max_bytes(&self) -> u64 {
        self.ddc_local_max_gb.saturating_mul(1 << 30)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_values_are_read() {
        let values = Values::from_ron(
            r#"{"cook.local_parallelism": 3, "cook.hot_reload_debounce_ms": 40, "ddc.local_max_gb": 2}"#,
        )
        .unwrap();
        let s = PipelineSettings::from_values(&values);
        assert_eq!(s.workers(), 3);
        assert_eq!(s.hot_reload_debounce_ms, 40);
        assert_eq!(s.ddc_max_bytes(), 2 << 30);
        assert!(PipelineSettings::default().workers() >= 1);
    }
}
