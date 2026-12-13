//! Whether this machine has a Vulkan driver, so `xtask ci` makes GPU tests fail instead of
//! skipping when they find no adapter (VER-21): it sets `EUC_REQUIRE_GPU=1` for its steps.
//! When a driver is why, it also needs the Khronos validation layer (BUILD-40): the Vulkan
//! backend's tests and its `unsafe` rest on the layer being on, and Miri cannot run foreign
//! calls, so the layer is the only automatic check of Vulkan valid usage.
//!
//! The layer's version decides whether tests may run in parallel (RHI-40): layers before
//! [`VALIDATION_LAYER_THREAD_SAFE`] keep every instance's and device's data in one map with no
//! lock, so one test creating or dropping a device races every other test's Vulkan call in the
//! same process. On such a layer ci runs tests one at a time and says so on its last line.

use std::path::{Path, PathBuf};

/// The variable the GPU tests read (`euc_rhi::REQUIRE_GPU_VAR`).
pub const REQUIRE_GPU_VAR: &str = "EUC_REQUIRE_GPU";

/// Where the Vulkan loader looks for installed drivers' manifests on Linux.
const ICD_DIRS: &[&str] = &[
    "/usr/share/vulkan/icd.d",
    "/usr/local/share/vulkan/icd.d",
    "/etc/vulkan/icd.d",
];

/// The variables that name driver manifests directly, which the loader reads first.
const ICD_VARS: &[&str] = &["VK_DRIVER_FILES", "VK_ICD_FILENAMES"];

/// The driver manifest this machine has, if any: a file a driver variable names, or a `.json`
/// in one of the loader's directories. Other platforms are not looked at, so GPU tests there
/// still skip without an adapter unless the variable is set by hand.
pub fn vulkan_driver() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let named = ICD_VARS
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|list| std::env::split_paths(&list).collect::<Vec<_>>());
    let dirs: Vec<PathBuf> = ICD_DIRS.iter().map(PathBuf::from).collect();
    driver_in(named, &dirs)
}

/// The Khronos validation layer's name, as `euc_rhi_vulkan::VALIDATION_LAYER` asks for it.
pub const VALIDATION_LAYER: &str = "VK_LAYER_KHRONOS_validation";

/// The `--allow-missing` name that runs ci without the layer, and says so on the last line.
pub const ALLOW_NO_VALIDATION: &str = "vk-validation";

/// The Debian and Ubuntu package that installs the layer (`CONTRIBUTING.md`).
pub const VALIDATION_PACKAGE: &str = "vulkan-validationlayers";

/// Where the Vulkan loader looks for explicit layers' manifests on Linux, after the user's own
/// data folder (`$XDG_DATA_HOME`, else `~/.local/share`).
const LAYER_DIRS: &[&str] = &[
    "/usr/local/share/vulkan/explicit_layer.d",
    "/usr/share/vulkan/explicit_layer.d",
    "/etc/vulkan/explicit_layer.d",
];

/// The first validation layer whose dispatch maps are locked: before it, `GetLayerDataPtr` and
/// `FreeLayerDataPtr` read and write one global map with no lock ("TODO: We probably should
/// lock here"), so concurrent instance or device creation crashes other threads' calls
/// (KhronosGroup/Vulkan-ValidationLayers#4391; this gate's crashes: `ci-logs/p4m/rhi40/findings.md`).
/// SDK 1.4.304.0 guards them with `instance_mutex` and `device_mutex`.
pub const VALIDATION_LAYER_THREAD_SAFE: LayerVersion = LayerVersion(1, 4, 304);

/// The variable libtest reads for how many tests run at once; ci sets it to 1 on a layer older
/// than [`VALIDATION_LAYER_THREAD_SAFE`].
pub const TEST_THREADS_VAR: &str = "RUST_TEST_THREADS";

/// A layer's `api_version`, as `major.minor.patch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LayerVersion(pub u32, pub u32, pub u32);

impl LayerVersion {
    /// `1.3.275`; `None` for anything that is not three dot-separated numbers.
    pub fn parse(text: &str) -> Option<LayerVersion> {
        let mut parts = text.trim().split('.').map(|part| part.parse::<u32>().ok());
        let version = LayerVersion(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for LayerVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// An installed validation layer: its manifest and the `api_version` it declares, if that
/// parses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub path: PathBuf,
    pub version: Option<LayerVersion>,
}

/// The validation layer's manifest as the loader would list it, if installed: `VK_LAYER_PATH`
/// replaces the loader's folders, `VK_ADD_LAYER_PATH` goes before them. Linux only, as
/// [`vulkan_driver`] is.
pub fn validation_layer() -> Option<Layer> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let split = |var: &str| {
        std::env::var_os(var)
            .map(|list| std::env::split_paths(&list).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let mut dirs = split("VK_ADD_LAYER_PATH");
    let replaced = split("VK_LAYER_PATH");
    if replaced.is_empty() {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
        dirs.extend(data_home.map(|d| d.join("vulkan/explicit_layer.d")));
        dirs.extend(LAYER_DIRS.iter().map(PathBuf::from));
    } else {
        dirs.extend(replaced);
    }
    layer_in(&dirs, VALIDATION_LAYER)
}

/// The first `.json` in `dirs` (each in name order) that declares the layer `name`, in the
/// manifest's `layer` object or its `layers` list, with that entry's `api_version`.
fn layer_in(dirs: &[PathBuf], name: &str) -> Option<Layer> {
    dirs.iter().find_map(|dir| {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        found.sort();
        found
            .into_iter()
            .find_map(|path| declared_layer(&path, name).map(|version| Layer { path, version }))
    })
}

/// `Some` when `manifest` declares the layer `name`, holding its `api_version` if that parses.
fn declared_layer(manifest: &Path, name: &str) -> Option<Option<LayerVersion>> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let json = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    let named = |layer: &&serde_json::Value| layer["name"].as_str() == Some(name);
    let layer = std::iter::once(&json["layer"])
        .chain(json["layers"].as_array().into_iter().flatten())
        .find(named)?;
    Some(layer["api_version"].as_str().and_then(LayerVersion::parse))
}

/// What ci does about the validation layer (BUILD-40).
#[derive(Debug, PartialEq, Eq)]
pub enum Validation {
    /// GPU tests are not required because of a driver, so neither is the layer.
    NotRequired,
    /// Installed at [`VALIDATION_LAYER_THREAD_SAFE`] or later: the Vulkan tests run with it on,
    /// in parallel.
    On(PathBuf, LayerVersion),
    /// Installed but older than [`VALIDATION_LAYER_THREAD_SAFE`], or of a version that does not
    /// parse: the tests run with it on, one at a time ([`TEST_THREADS_VAR`]`=1`), since the
    /// layer's own maps race (RHI-40). Nothing is skipped.
    OnSerial(PathBuf, Option<LayerVersion>),
    /// Required, missing, and `--allow-missing vk-validation` was passed: run without it and
    /// name it on the last line.
    Allowed,
    /// Required and missing: ci fails before its first step.
    Refused,
}

impl Validation {
    /// The line ci prints about the layer, if any.
    pub fn line(&self) -> Option<String> {
        match self {
            Validation::NotRequired => None,
            Validation::On(path, version) => Some(format!(
                "the Khronos validation layer {version} is installed ({}), so Vulkan tests run \
                 with it on, in parallel",
                path.display()
            )),
            Validation::OnSerial(path, version) => Some(format!(
                "the Khronos validation layer {} is installed ({}); {}, so tests run one at a \
                 time ({TEST_THREADS_VAR}=1) with it on; install a layer at \
                 {VALIDATION_LAYER_THREAD_SAFE} or later (CONTRIBUTING.md) to run them in parallel",
                version_text(*version),
                path.display(),
                self.serial_reason().unwrap_or_default(),
            )),
            Validation::Allowed => Some(format!(
                "{VALIDATION_LAYER} is not installed, so Vulkan tests run without it \
                 (--allow-missing {ALLOW_NO_VALIDATION}); install {VALIDATION_PACKAGE}"
            )),
            Validation::Refused => Some(format!(
                "a Vulkan driver is installed but the Khronos validation layer \
                 ({VALIDATION_LAYER}) is not: install {VALIDATION_PACKAGE} (CONTRIBUTING.md), \
                 or pass --allow-missing {ALLOW_NO_VALIDATION} to run without it and say so"
            )),
        }
    }
}

fn version_text(version: Option<LayerVersion>) -> String {
    version.map_or_else(|| "of unknown version".to_string(), |v| v.to_string())
}

impl Validation {
    /// Why tests run one at a time, for the `ci:` line and the last line; `None` when they run
    /// in parallel.
    pub fn serial_reason(&self) -> Option<String> {
        match self {
            Validation::OnSerial(_, Some(version)) => Some(format!(
                "validation layer {version} < {VALIDATION_LAYER_THREAD_SAFE}"
            )),
            Validation::OnSerial(_, None) => Some(format!(
                "validation layer version unknown, {VALIDATION_LAYER_THREAD_SAFE} needed"
            )),
            _ => None,
        }
    }
}

/// What ci does about the validation layer, where `set` is the caller's value of
/// `EUC_REQUIRE_GPU`, `driver` the manifest [`vulkan_driver`] found and `layer` what
/// [`validation_layer`] found.
///
/// - With no driver, GPU tests do not run on Vulkan, so nothing is required.
/// - With a driver and the layer, the layer is on (debug builds turn wgpu's validation on, so
///   the loader loads it), and its version decides parallel or serial tests (RHI-40). This holds
///   whoever set `EUC_REQUIRE_GPU`, since the race is the layer's.
/// - With a driver and no layer, the layer is required wherever GPU tests are, whether ci or
///   the caller set `EUC_REQUIRE_GPU=1` (BUILD-44), unless `allow_missing`. A caller's
///   `EUC_REQUIRE_GPU=0` requires nothing.
pub fn validation(
    set: Option<&str>,
    driver: Option<&Path>,
    layer: Option<&Layer>,
    allow_missing: bool,
) -> Validation {
    if driver.is_none() {
        return Validation::NotRequired;
    }
    if let Some(layer) = layer {
        let path = layer.path.clone();
        return match layer.version {
            Some(version) if version >= VALIDATION_LAYER_THREAD_SAFE => {
                Validation::On(path, version)
            }
            version => Validation::OnSerial(path, version),
        };
    }
    let required = set.is_none_or(|value| value == "1");
    match (required, allow_missing) {
        (false, _) => Validation::NotRequired,
        (true, true) => Validation::Allowed,
        (true, false) => Validation::Refused,
    }
}

/// The first of `named` that is a file, else the first `.json` in `dirs`, in name order.
fn driver_in(named: impl IntoIterator<Item = PathBuf>, dirs: &[PathBuf]) -> Option<PathBuf> {
    if let Some(file) = named.into_iter().find(|path| path.is_file()) {
        return Some(file);
    }
    dirs.iter().find_map(|dir| first_manifest(dir))
}

fn first_manifest(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json") && path.is_file())
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Whether `xtask ci` requires the GPU tests to run: the variable as the caller set it, else
/// on when a Vulkan driver is installed. With the reason, for the log.
pub fn require_gpu(set: Option<&str>, driver: Option<&Path>) -> (bool, String) {
    match (set, driver) {
        (Some(value), _) => (
            value == "1",
            format!("{REQUIRE_GPU_VAR}={value} was set by the caller"),
        ),
        (None, Some(driver)) => (
            true,
            format!(
                "a Vulkan driver is installed ({}), so GPU tests must find an adapter: {REQUIRE_GPU_VAR}=1",
                driver.display()
            ),
        ),
        (None, None) => (
            false,
            "no Vulkan driver is installed, so GPU tests skip without an adapter".to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_is_found_by_variable_or_directory() {
        let root = std::env::temp_dir().join(format!("xtask_gpu_{}", std::process::id()));
        let empty = root.join("empty");
        let icd = root.join("icd.d");
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(&icd).unwrap();
        std::fs::write(icd.join("b_icd.json"), "{}").unwrap();
        std::fs::write(icd.join("a_icd.json"), "{}").unwrap();
        std::fs::write(icd.join("notes.txt"), "").unwrap();
        assert_eq!(driver_in([], std::slice::from_ref(&empty)), None);
        assert_eq!(
            driver_in([], &[empty.clone(), icd.clone()]),
            Some(icd.join("a_icd.json"))
        );
        let named = root.join("named.json");
        std::fs::write(&named, "{}").unwrap();
        assert_eq!(
            driver_in([root.join("missing.json"), named.clone()], &[icd]),
            Some(named)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_caller_decides_else_a_driver_does() {
        let driver = Path::new("/usr/share/vulkan/icd.d/lvp_icd.json");
        assert!(require_gpu(None, Some(driver)).0);
        assert!(!require_gpu(None, None).0);
        assert!(!require_gpu(Some("0"), Some(driver)).0);
        assert!(require_gpu(Some("1"), None).0);
    }

    const MANIFEST: &str = "/usr/share/vulkan/explicit_layer.d/VkLayer_khronos_validation.json";

    fn layer(version: Option<LayerVersion>) -> Layer {
        Layer {
            path: PathBuf::from(MANIFEST),
            version,
        }
    }

    /// BUILD-40 and BUILD-44: a driver makes ci need the layer, whether ci or the caller set
    /// `EUC_REQUIRE_GPU=1`; the flag lets it run without; a caller's `EUC_REQUIRE_GPU=0` or no
    /// driver needs none.
    #[test]
    fn a_driver_needs_the_validation_layer_unless_allowed() {
        let driver = Some(Path::new("/usr/share/vulkan/icd.d/lvp_icd.json"));
        let new = layer(Some(VALIDATION_LAYER_THREAD_SAFE));
        assert_eq!(
            validation(None, driver, Some(&new), false),
            Validation::On(PathBuf::from(MANIFEST), VALIDATION_LAYER_THREAD_SAFE)
        );
        assert_eq!(validation(None, driver, None, false), Validation::Refused);
        assert_eq!(validation(None, driver, None, true), Validation::Allowed);
        assert_eq!(validation(None, None, None, false), Validation::NotRequired);
        assert_eq!(
            validation(None, None, Some(&new), false),
            Validation::NotRequired
        );
        // BUILD-44: the caller's own EUC_REQUIRE_GPU=1 is checked the same way.
        assert_eq!(
            validation(Some("1"), driver, None, false),
            Validation::Refused
        );
        assert_eq!(
            validation(Some("1"), driver, None, true),
            Validation::Allowed
        );
        assert_eq!(
            validation(Some("1"), driver, Some(&new), false),
            Validation::On(PathBuf::from(MANIFEST), VALIDATION_LAYER_THREAD_SAFE)
        );
        assert_eq!(
            validation(Some("0"), driver, None, false),
            Validation::NotRequired
        );
        let refused = Validation::Refused.line().unwrap();
        assert!(
            refused.contains(VALIDATION_PACKAGE)
                && refused.contains("--allow-missing vk-validation")
        );
        assert_eq!(Validation::NotRequired.line(), None);
    }

    /// RHI-40: a layer's `api_version` parses as three numbers and nothing else.
    #[test]
    fn layer_versions_parse() {
        assert_eq!(
            LayerVersion::parse("1.3.275"),
            Some(LayerVersion(1, 3, 275))
        );
        assert_eq!(
            LayerVersion::parse("1.4.304"),
            Some(LayerVersion(1, 4, 304))
        );
        assert_eq!(
            LayerVersion::parse(" 1.4.363 "),
            Some(LayerVersion(1, 4, 363))
        );
        for bad in [
            "",
            "1.4",
            "1.4.",
            "1.4.304.0",
            "1.x.304",
            "latest",
            "-1.4.304",
        ] {
            assert_eq!(LayerVersion::parse(bad), None, "{bad:?}");
        }
        assert!(LayerVersion(1, 3, 275) < VALIDATION_LAYER_THREAD_SAFE);
        assert!(LayerVersion(1, 4, 303) < VALIDATION_LAYER_THREAD_SAFE);
        assert!(LayerVersion(1, 4, 363) > VALIDATION_LAYER_THREAD_SAFE);
        assert!(LayerVersion(2, 0, 0) > VALIDATION_LAYER_THREAD_SAFE);
        assert_eq!(VALIDATION_LAYER_THREAD_SAFE.to_string(), "1.4.304");
    }

    /// RHI-40: a layer older than the floor, or of a version that does not parse, makes tests
    /// serial; the floor and newer keep them parallel. The lines name the version and the mode.
    #[test]
    fn an_old_layer_makes_tests_serial() {
        let driver = Some(Path::new("/usr/share/vulkan/icd.d/lvp_icd.json"));
        let old = layer(Some(LayerVersion(1, 3, 275)));
        let serial = validation(None, driver, Some(&old), false);
        assert_eq!(
            serial,
            Validation::OnSerial(PathBuf::from(MANIFEST), Some(LayerVersion(1, 3, 275)))
        );
        assert_eq!(
            serial.serial_reason().as_deref(),
            Some("validation layer 1.3.275 < 1.4.304")
        );
        let line = serial.line().unwrap();
        assert!(
            line.contains("1.3.275") && line.contains("RUST_TEST_THREADS=1"),
            "{line}"
        );
        assert!(
            line.contains("one at a time") && line.contains(MANIFEST),
            "{line}"
        );
        // The caller's EUC_REQUIRE_GPU does not change it: the race is the layer's.
        assert_eq!(validation(Some("1"), driver, Some(&old), false), serial);
        assert_eq!(validation(Some("0"), driver, Some(&old), true), serial);

        let unknown = validation(None, driver, Some(&layer(None)), false);
        assert_eq!(unknown, Validation::OnSerial(PathBuf::from(MANIFEST), None));
        assert!(unknown.serial_reason().unwrap().contains("unknown"));

        for version in [VALIDATION_LAYER_THREAD_SAFE, LayerVersion(1, 4, 363)] {
            let on = validation(None, driver, Some(&layer(Some(version))), false);
            assert_eq!(on, Validation::On(PathBuf::from(MANIFEST), version));
            assert_eq!(on.serial_reason(), None);
            let line = on.line().unwrap();
            assert!(
                line.contains(&version.to_string()) && line.contains("in parallel"),
                "{line}"
            );
        }
        assert_eq!(Validation::Allowed.serial_reason(), None);
        assert_eq!(Validation::NotRequired.serial_reason(), None);
    }

    #[test]
    fn the_layer_is_found_by_its_manifest_name() {
        let root = std::env::temp_dir().join(format!("xtask_layer_{}", std::process::id()));
        let other = root.join("other");
        let khronos = root.join("khronos");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::create_dir_all(&khronos).unwrap();
        std::fs::write(
            other.join("a.json"),
            r#"{"file_format_version":"1.0.0","layer":{"name":"VK_LAYER_MESA_overlay"}}"#,
        )
        .unwrap();
        std::fs::write(other.join("b.json"), "not json").unwrap();
        assert_eq!(
            layer_in(std::slice::from_ref(&other), VALIDATION_LAYER),
            None
        );
        let one = khronos.join("VkLayer_khronos_validation.json");
        std::fs::write(
            &one,
            r#"{"file_format_version":"1.2.0","layer":{"name":"VK_LAYER_KHRONOS_validation","api_version":"1.3.275"}}"#,
        )
        .unwrap();
        assert_eq!(
            layer_in(&[other.clone(), khronos.clone()], VALIDATION_LAYER),
            Some(Layer {
                path: one,
                version: Some(LayerVersion(1, 3, 275))
            })
        );
        std::fs::write(
            other.join("c.json"),
            r#"{"layers":[{"name":"VK_LAYER_x","api_version":"9.9.9"},{"name":"VK_LAYER_KHRONOS_validation","api_version":"1.4.304"}]}"#,
        )
        .unwrap();
        assert_eq!(
            layer_in(&[other.clone(), khronos.clone()], VALIDATION_LAYER),
            Some(Layer {
                path: other.join("c.json"),
                version: Some(VALIDATION_LAYER_THREAD_SAFE)
            })
        );
        std::fs::write(
            other.join("c.json"),
            r#"{"layers":[{"name":"VK_LAYER_KHRONOS_validation","api_version":"soon"}]}"#,
        )
        .unwrap();
        assert_eq!(
            layer_in(&[other.clone(), khronos], VALIDATION_LAYER),
            Some(Layer {
                path: other.join("c.json"),
                version: None
            })
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
