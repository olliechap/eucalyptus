//! The machine and profile documents: versioned RON, non-default values only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use euc_input::BindingProfile;
use euc_reflect::settings::{Problem, SettingValue, Values};
use serde::{Deserialize, Serialize};

use crate::SettingsError;

/// The machine document's file name, in the platform config directory.
pub const MACHINE_FILE: &str = "machine_settings.ron";
/// The profile document's file name.
pub const PROFILE_FILE: &str = "profile_settings.ron";
/// The document format version both files are written with.
pub const SCHEMA_VERSION: u32 = 1;

/// The GPU probe result, cached with the adapter's name so a new GPU probes again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbeCache {
    pub gpu_name: String,
    /// The recommended preset (`low`, `medium`, `high`, `ultra`).
    pub recommended: String,
}

/// Settings that belong to this computer: display, graphics, the probe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MachineSettings {
    #[serde(default)]
    pub schema_version: u32,
    /// Machine-scope rows that differ from their defaults, by key.
    #[serde(default)]
    pub values: Values,
    #[serde(default)]
    pub probe: Option<ProbeCache>,
    /// The first-launch card is still to be confirmed. A document from before the card reads
    /// as false, so an existing install never shows it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub first_launch_card: bool,
}

impl Default for MachineSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            values: Values::new(),
            probe: None,
            first_launch_card: false,
        }
    }
}

/// Settings that belong to the player and could roam: controls, audio, interface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileSettings {
    #[serde(default)]
    pub schema_version: u32,
    /// Profile-scope rows that differ from their defaults, by key.
    #[serde(default)]
    pub values: Values,
    /// Input's bindings document, keyboard and gamepad apart.
    #[serde(default)]
    pub bindings: BindingProfile,
    /// True once the phase 1 volume and binding files were imported.
    #[serde(default)]
    pub imported_p1: bool,
    /// When each category last changed (seconds since 1970), by menu page id or `bindings`:
    /// a roaming copy wins a category only when its stamp is newer.
    #[serde(default)]
    pub stamps: BTreeMap<String, u64>,
}

impl Default for ProfileSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            values: Values::new(),
            bindings: BindingProfile::default(),
            imported_p1: false,
            stamps: BTreeMap::new(),
        }
    }
}

/// What loading found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadReport {
    /// Neither file existed: probe, write defaults, show the first-launch card.
    pub first_launch: bool,
    /// Files that could not be read and were renamed aside (the new name).
    pub set_aside: Vec<PathBuf>,
    /// Saved keys dropped because the setting no longer exists or the value is out of range.
    pub dropped: Vec<String>,
    /// The game's saved values that were not applied, and why
    /// (`SettingsStore::set_game_values`, SET-11).
    pub game_values: Vec<Problem>,
}

impl LoadReport {
    /// A file was bad: boot with safe video rather than guess.
    pub fn safe_video(&self) -> bool {
        !self.set_aside.is_empty()
    }
}

pub(crate) trait Versioned: Serialize + for<'de> Deserialize<'de> + Default {
    fn version(&self) -> u32;
    fn set_version(&mut self, v: u32);
}

impl Versioned for MachineSettings {
    fn version(&self) -> u32 {
        self.schema_version
    }
    fn set_version(&mut self, v: u32) {
        self.schema_version = v;
    }
}

impl Versioned for ProfileSettings {
    fn version(&self) -> u32 {
        self.schema_version
    }
    fn set_version(&mut self, v: u32) {
        self.schema_version = v;
    }
}

/// Reads a document. `Ok(None)` when the file does not exist.
pub(crate) fn read_doc<T: Versioned>(path: &Path) -> Result<Option<T>, SettingsError> {
    if !path.exists() {
        return Ok(None);
    }
    let bytes = euc_platform::read_file(path).map_err(|e| SettingsError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    let text = String::from_utf8(bytes).map_err(|_| SettingsError::Parse {
        path: path.display().to_string(),
        message: "not UTF-8".into(),
    })?;
    parse_doc(&text, &path.display().to_string()).map(Some)
}

/// Parses and migrates a document. Version 0 (no version field) is read as version 1.
pub(crate) fn parse_doc<T: Versioned>(text: &str, origin: &str) -> Result<T, SettingsError> {
    let mut doc: T = euc_reflect::from_ron(text).map_err(|e| SettingsError::Parse {
        path: origin.to_string(),
        message: e.to_string(),
    })?;
    match doc.version() {
        0 => doc.set_version(SCHEMA_VERSION),
        v if v > SCHEMA_VERSION => {
            return Err(SettingsError::NewerSchema {
                path: origin.to_string(),
                found: v,
                supported: SCHEMA_VERSION,
            })
        }
        _ => {}
    }
    Ok(doc)
}

/// Writes a document atomically through the platform file layer.
pub(crate) fn write_doc<T: Serialize>(path: &Path, doc: &T) -> Result<(), SettingsError> {
    let text = euc_reflect::to_ron(doc).map_err(|e| SettingsError::Parse {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    euc_platform::write_atomic(path, text.as_bytes()).map_err(|e| SettingsError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })
}

/// Renames a bad file aside (`<name>.bad`, or `.bad2`, ...). Returns the new path.
pub(crate) fn set_aside(path: &Path) -> Option<PathBuf> {
    for n in 1..100 {
        let suffix = if n == 1 {
            "bad".to_string()
        } else {
            format!("bad{n}")
        };
        let target = path.with_extension(format!("ron.{suffix}"));
        if !target.exists() {
            return std::fs::rename(path, &target).ok().map(|_| target);
        }
    }
    None
}

/// The documents as one lookup, for resolving against the catalogue.
pub(crate) fn merged(machine: &Values, profile: &Values) -> Values {
    let mut all = machine.clone();
    all.extend(profile.clone());
    all
}

/// `SettingValue` equality that treats 1 and 1.0 alike.
pub(crate) fn same(a: &SettingValue, b: &SettingValue) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}
