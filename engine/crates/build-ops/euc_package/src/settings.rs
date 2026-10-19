//! The packaging settings this crate reads, from the project's `config/packaging-deployment.ron`
//! (declared in `docs/game-engine/modules/build-ops/packaging-deployment.settings.ron`).

use std::path::Path;

use euc_reflect::settings::{SettingValue, Values};

use crate::{ChunkParams, PackageError};

/// Processes that pack and chunk files in parallel. 0 uses the core count minus 1.
pub const JOBS_KEY: &str = "package.jobs";
/// Average FastCDC chunk size in KiB.
pub const CHUNK_AVG_KEY: &str = "package.chunk_avg_kib";
/// The project values file, relative to the project root.
pub const SETTINGS_FILE: &str = "config/packaging-deployment.ron";

/// Packaging settings with the declared defaults filled in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageSettings {
    pub jobs: u32,
    pub chunk_avg_kib: u32,
}

impl Default for PackageSettings {
    fn default() -> Self {
        Self {
            jobs: 0,
            chunk_avg_kib: ChunkParams::DEFAULT_AVG_KIB,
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
}
