//! The packaging settings this crate reads, from the project's `config/packaging-deployment.ron`
//! (declared in `docs/game-engine/modules/build-ops/packaging-deployment.settings.ron`).

use std::path::Path;

use euc_reflect::settings::{SettingValue, Values};

use crate::{ChunkParams, PackageError};

/// Processes that pack and chunk files in parallel. 0 uses the core count minus 1.
pub const JOBS_KEY: &str = "package.jobs";
/// Average FastCDC chunk size in KiB.
pub const CHUNK_AVG_KEY: &str = "package.chunk_avg_kib";
/// The base image a dynamically linked dedicated server is assembled onto; empty means none, so
/// the server image is `FROM scratch` and its binary must be static (PKG-03).
pub const SERVER_BASE_IMAGE_KEY: &str = "package.server_base_image";
/// The largest wasm a web release may have, in MB of 1,000,000 bytes, before compression (PKG-24).
pub const WEB_MAX_WASM_KEY: &str = "package.web_max_wasm_mb";
/// The project values file, relative to the project root.
pub const SETTINGS_FILE: &str = "config/packaging-deployment.ron";

/// Packaging settings with the declared defaults filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageSettings {
    pub jobs: u32,
    pub chunk_avg_kib: u32,
    /// `package.server_base_image`: `name` or `name@sha256:<hex>`, or empty.
    pub server_base_image: String,
    /// `package.web_max_wasm_mb`: the web release's wasm limit in MB.
    pub web_max_wasm_mb: u32,
}

impl Default for PackageSettings {
    fn default() -> Self {
        Self {
            jobs: 0,
            chunk_avg_kib: ChunkParams::DEFAULT_AVG_KIB,
            server_base_image: String::new(),
            web_max_wasm_mb: 16,
        }
    }
}

impl PackageSettings {
    /// Reads the project's saved values. A missing file means the defaults.
    pub fn load(project_root: &Path) -> Result<Self, PackageError> {
        let path = project_root.join(SETTINGS_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let values = Values::from_ron(&text)
                    .map_err(|err| PackageError::format(path.display().to_string(), err))?;
                Self::from_values(&values)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(PackageError::io(&path, err)),
        }
    }

    /// Settings from resolved values; keys that are absent keep their defaults.
    pub fn from_values(values: &Values) -> Result<Self, PackageError> {
        let mut settings = Self::default();
        if let Some(value) = values.get(JOBS_KEY) {
            settings.jobs = int_in(value, JOBS_KEY, 0, 256)?;
        }
        if let Some(value) = values.get(CHUNK_AVG_KEY) {
            settings.chunk_avg_kib = int_in(value, CHUNK_AVG_KEY, 32, 512)?;
        }
        if let Some(value) = values.get(SERVER_BASE_IMAGE_KEY) {
            settings.server_base_image = value
                .as_str()
                .ok_or_else(|| {
                    PackageError::Invalid(format!("{SERVER_BASE_IMAGE_KEY} must be text"))
                })?
                .to_string();
        }
        if let Some(value) = values.get(WEB_MAX_WASM_KEY) {
            settings.web_max_wasm_mb = int_in(value, WEB_MAX_WASM_KEY, 1, 512)?;
        }
        Ok(settings)
    }

    /// Worker threads for hashing and chunking: `jobs`, or the core count minus 1.
    pub fn worker_count(&self) -> usize {
        if self.jobs > 0 {
            self.jobs as usize
        } else {
            std::thread::available_parallelism()
                .map(|cores| cores.get().saturating_sub(1))
                .unwrap_or(1)
                .max(1)
        }
    }

    pub fn chunk_params(&self) -> Result<ChunkParams, PackageError> {
        ChunkParams::from_avg_kib(self.chunk_avg_kib)
    }
}

fn int_in(value: &SettingValue, key: &str, min: u32, max: u32) -> Result<u32, PackageError> {
    value
        .as_f64()
        .filter(|number| number.fract() == 0.0)
        .filter(|number| (f64::from(min)..=f64::from(max)).contains(number))
        .map(|number| number as u32)
        .ok_or_else(|| {
            PackageError::Invalid(format!("{key} must be a whole number {min} to {max}"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_values_override_defaults_and_bad_values_fail() {
        assert_eq!(PackageSettings::default().chunk_avg_kib, 128);
        let values =
            Values::from_ron("{\"package.jobs\": 3, \"package.chunk_avg_kib\": 64}").unwrap();
        let settings = PackageSettings::from_values(&values).unwrap();
        assert_eq!(settings.jobs, 3);
        assert_eq!(settings.worker_count(), 3);
        assert_eq!(settings.chunk_params().unwrap().avg, 64 * 1024);
        let bad = Values::from_ron("{\"package.chunk_avg_kib\": 7}").unwrap();
        assert!(PackageSettings::from_values(&bad).is_err());
        assert!(PackageSettings::default().worker_count() >= 1);
        let missing = std::env::temp_dir().join("euc-package-no-project");
        assert_eq!(
            PackageSettings::load(&missing).unwrap(),
            PackageSettings::default()
        );
    }

    #[test]
    fn the_web_wasm_limit_is_read_and_checked() {
        assert_eq!(PackageSettings::default().web_max_wasm_mb, 16);
        let values = Values::from_ron("{\"package.web_max_wasm_mb\": 6}").unwrap();
        assert_eq!(
            PackageSettings::from_values(&values)
                .unwrap()
                .web_max_wasm_mb,
            6
        );
        for bad in ["0", "513", "2.5", "\"big\""] {
            let values =
                Values::from_ron(&format!("{{\"package.web_max_wasm_mb\": {bad}}}")).unwrap();
            let err = PackageSettings::from_values(&values).unwrap_err();
            assert!(err.to_string().contains(WEB_MAX_WASM_KEY), "{bad}: {err}");
        }
    }
}
