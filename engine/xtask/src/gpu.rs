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

/// The folder under each search root that holds explicit layers' manifests.
const EXPLICIT_LAYERS: &str = "vulkan/explicit_layer.d";

/// The Linux loader's system config folder (`SYSCONFDIR`; `/etc` on Debian and Ubuntu).
const SYSCONFDIR: &str = "/etc";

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

/// An installed validation layer: its manifest, the `api_version` it declares (if that
/// parses) and its `library_path` as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub path: PathBuf,
    pub version: Option<LayerVersion>,
    pub library: Option<String>,
}

impl Layer {
    /// The library the loader opens, for the `ci:` line: an absolute `library_path` as is, a
    /// relative one beside the manifest, and a bare file name marked as found by the system's
    /// library search, which can open another install's file than the manifest describes
    /// (`ci-logs/p4m/rhi40/findings.md`, phase 2).
    pub fn library_text(&self) -> String {
        match self.library.as_deref() {
            None => "no library_path".to_string(),
            Some(lib) if Path::new(lib).is_absolute() => lib.to_string(),
            Some(lib) if lib.contains('/') => match self.path.parent() {
                Some(dir) => dir.join(lib).display().to_string(),
                None => lib.to_string(),
            },
            Some(lib) => format!("{lib}, a bare name the system library search resolves"),
        }
    }
}

/// The folders the Linux loader reads explicit layers' manifests from, in its order, with
/// `var` reading the environment (RHI-40 review C1): `VK_ADD_LAYER_PATH` first; then
/// `VK_LAYER_PATH` in place of the defaults, or else `$XDG_CONFIG_HOME` (else `~/.config`),
/// `$XDG_CONFIG_DIRS` (else `/etc/xdg`), `/etc`, `$XDG_DATA_HOME` (else `~/.local/share`) and
/// `$XDG_DATA_DIRS` (else `/usr/local/share:/usr/share`), each with `vulkan/explicit_layer.d`.
/// The loader uses the first manifest that names a layer, so the order decides which
/// validation layer, old or new, the tests get.
pub fn layer_search_dirs(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let list = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
    };
    let mut dirs = list("VK_ADD_LAYER_PATH").unwrap_or_default();
    if let Some(replaced) = list("VK_LAYER_PATH") {
        dirs.extend(replaced);
        return dirs;
    }
    let home = var("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let user = |xdg: &str, fallback: &str| {
        var(xdg)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(fallback)))
    };
    let system = |xdg: &str, fallback: &str| {
        list(xdg).unwrap_or_else(|| std::env::split_paths(fallback).collect())
    };
    let mut roots = Vec::new();
    roots.extend(user("XDG_CONFIG_HOME", ".config"));
    roots.extend(system("XDG_CONFIG_DIRS", "/etc/xdg"));
    roots.push(PathBuf::from(SYSCONFDIR));
    roots.extend(user("XDG_DATA_HOME", ".local/share"));
    roots.extend(system("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    dirs.extend(roots.into_iter().map(|root| root.join(EXPLICIT_LAYERS)));
    dirs
}

/// The validation layer's manifest as the loader would pick it, if installed
/// ([`layer_search_dirs`]). Linux only, as [`vulkan_driver`] is.
pub fn validation_layer() -> Option<Layer> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    layer_in(
        &layer_search_dirs(|name| std::env::var_os(name)),
        VALIDATION_LAYER,
    )
}

/// The first `.json` in `dirs` (each in name order) that declares the layer `name`, in the
/// manifest's `layer` object or its `layers` list, with that entry's `api_version` and
/// `library_path`.
fn layer_in(dirs: &[PathBuf], name: &str) -> Option<Layer> {
    dirs.iter().find_map(|dir| {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        found.sort();
        found.into_iter().find_map(|path| {
            declared_layer(&path, name).map(|(version, library)| Layer {
                path,
                version,
                library,
            })
        })
    })
}

/// `Some` when `manifest` declares the layer `name`, holding its `api_version` if that parses
/// and its `library_path`.
fn declared_layer(manifest: &Path, name: &str) -> Option<(Option<LayerVersion>, Option<String>)> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let json = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    let named = |layer: &&serde_json::Value| layer["name"].as_str() == Some(name);
    let layer = std::iter::once(&json["layer"])
        .chain(json["layers"].as_array().into_iter().flatten())
        .find(named)?;
    Some((
        layer["api_version"].as_str().and_then(LayerVersion::parse),
        layer["library_path"].as_str().map(str::to_string),
    ))
}

/// What ci does about the validation layer (BUILD-40).
#[derive(Debug, PartialEq, Eq)]
pub enum Validation {
    /// GPU tests are not required because of a driver, so neither is the layer.
    NotRequired,
    /// Installed at [`VALIDATION_LAYER_THREAD_SAFE`] or later: the Vulkan tests run with it on,
    /// in parallel.
    On(Layer, LayerVersion),
    /// Installed but older than [`VALIDATION_LAYER_THREAD_SAFE`], or of a version that does not
    /// parse: the tests run with it on, one at a time ([`TEST_THREADS_VAR`]`=1`), since the
    /// layer's own maps race (RHI-40). Nothing is skipped.
    OnSerial(Layer),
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
            Validation::On(layer, version) => Some(format!(
                "the Khronos validation layer {version} is installed ({}, library {}), so \
                 Vulkan tests run with it on, in parallel",
                layer.path.display(),
                layer.library_text(),
            )),
            Validation::OnSerial(layer) => Some(format!(
                "the Khronos validation layer {} is installed ({}, library {}); {}, so tests run \
                 one at a time ({TEST_THREADS_VAR}=1) with it on; install a layer at \
                 {VALIDATION_LAYER_THREAD_SAFE} or later (CONTRIBUTING.md) to run them in parallel",
                version_text(layer.version),
                layer.path.display(),
                layer.library_text(),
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
            Validation::OnSerial(Layer {
                version: Some(version),
                ..
            }) => Some(format!(
                "validation layer {version} < {VALIDATION_LAYER_THREAD_SAFE}"
            )),
            Validation::OnSerial(Layer { version: None, .. }) => Some(format!(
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
        return match layer.version {
            Some(version) if version >= VALIDATION_LAYER_THREAD_SAFE => {
                Validation::On(layer.clone(), version)
            }
            _ => Validation::OnSerial(layer.clone()),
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
            library: Some("libVkLayer_khronos_validation.so".to_string()),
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
            Validation::On(new.clone(), VALIDATION_LAYER_THREAD_SAFE)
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
            Validation::On(new.clone(), VALIDATION_LAYER_THREAD_SAFE)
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
        assert_eq!(serial, Validation::OnSerial(old.clone()));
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
        assert_eq!(unknown, Validation::OnSerial(layer(None)));
        assert!(unknown.serial_reason().unwrap().contains("unknown"));

        for version in [VALIDATION_LAYER_THREAD_SAFE, LayerVersion(1, 4, 363)] {
            let on = validation(None, driver, Some(&layer(Some(version))), false);
            assert_eq!(on, Validation::On(layer(Some(version)), version));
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
                version: Some(LayerVersion(1, 3, 275)),
                library: None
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
                version: Some(VALIDATION_LAYER_THREAD_SAFE),
                library: None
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
                version: None,
                library: None
            })
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn env<'a>(
        pairs: &'a [(&'a str, &'a str)],
    ) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| std::ffi::OsString::from(value))
        }
    }

    fn dirs(roots: &[&str]) -> Vec<PathBuf> {
        roots
            .iter()
            .map(|root| Path::new(root).join(EXPLICIT_LAYERS))
            .collect()
    }

    /// RHI-40 review C1: the folders come in the loader's order, so the manifest ci reads is the
    /// one the loader loads.
    #[test]
    fn layers_are_searched_in_the_loaders_order() {
        let defaults = dirs(&[
            "/home/u/.config",
            "/etc/xdg",
            "/etc",
            "/home/u/.local/share",
            "/usr/local/share",
            "/usr/share",
        ]);
        assert_eq!(layer_search_dirs(env(&[("HOME", "/home/u")])), defaults);
        // Empty variables count as unset.
        assert_eq!(
            layer_search_dirs(env(&[
                ("HOME", "/home/u"),
                ("XDG_CONFIG_DIRS", ""),
                ("VK_LAYER_PATH", "")
            ])),
            defaults
        );
        assert_eq!(
            layer_search_dirs(env(&[
                ("HOME", "/home/u"),
                ("XDG_CONFIG_HOME", "/cfg"),
                ("XDG_CONFIG_DIRS", "/c1:/c2"),
                ("XDG_DATA_HOME", "/data"),
                ("XDG_DATA_DIRS", "/d1:/d2"),
            ])),
            dirs(&["/cfg", "/c1", "/c2", "/etc", "/data", "/d1", "/d2"])
        );
        // No HOME and no XDG user folders: the system folders only.
        assert_eq!(
            layer_search_dirs(env(&[])),
            dirs(&["/etc/xdg", "/etc", "/usr/local/share", "/usr/share"])
        );
        // VK_ADD_LAYER_PATH goes first; VK_LAYER_PATH replaces the defaults.
        let mut added = vec![PathBuf::from("/a"), PathBuf::from("/b")];
        added.extend(defaults);
        assert_eq!(
            layer_search_dirs(env(&[("HOME", "/home/u"), ("VK_ADD_LAYER_PATH", "/a:/b")])),
            added
        );
        assert_eq!(
            layer_search_dirs(env(&[
                ("HOME", "/home/u"),
                ("VK_ADD_LAYER_PATH", "/a"),
                ("VK_LAYER_PATH", "/x:/y")
            ])),
            vec![
                PathBuf::from("/a"),
                PathBuf::from("/x"),
                PathBuf::from("/y")
            ]
        );
    }

    /// RHI-40 review C1: with a new layer in an `/etc`-like folder and an old one in a
    /// `/usr/share`-like folder, the earlier folder decides, both ways round.
    #[test]
    fn the_first_manifest_in_the_loaders_order_decides_the_mode() {
        let root = std::env::temp_dir().join(format!("xtask_layer_order_{}", std::process::id()));
        let etc = root.join("etc").join(EXPLICIT_LAYERS);
        let usr = root.join("usr/share").join(EXPLICIT_LAYERS);
        std::fs::create_dir_all(&etc).unwrap();
        std::fs::create_dir_all(&usr).unwrap();
        let manifest = |version: &str, library: &str| {
            format!(
                r#"{{"file_format_version":"1.2.0","layer":{{"name":"VK_LAYER_KHRONOS_validation","library_path":"{library}","api_version":"{version}"}}}}"#
            )
        };
        let sdk = "/opt/vulkan/1.4.304.0/x86_64/lib/libVkLayer_khronos_validation.so";
        std::fs::write(
            etc.join("VkLayer_khronos_validation.json"),
            manifest("1.4.304", sdk),
        )
        .unwrap();
        std::fs::write(
            usr.join("VkLayer_khronos_validation.json"),
            manifest("1.3.275", "libVkLayer_khronos_validation.so"),
        )
        .unwrap();
        let driver = Some(Path::new("/usr/share/vulkan/icd.d/lvp_icd.json"));
        let roots = |first: &Path, second: &Path| {
            let list = std::env::join_paths([
                first.parent().unwrap().parent().unwrap(),
                second.parent().unwrap().parent().unwrap(),
            ])
            .unwrap();
            let list = list.into_string().unwrap();
            layer_search_dirs(env(&[("XDG_DATA_DIRS", list.as_str())]))
        };

        // The setup script's layout: 1.4.304 earlier, Ubuntu's 1.3.275 later. Parallel.
        let picked = layer_in(&roots(&etc, &usr), VALIDATION_LAYER).unwrap();
        assert_eq!(picked.version, Some(VALIDATION_LAYER_THREAD_SAFE));
        let on = validation(None, driver, Some(&picked), false);
        assert!(matches!(on, Validation::On(_, v) if v == VALIDATION_LAYER_THREAD_SAFE));
        let line = on.line().unwrap();
        assert!(line.contains(sdk) && line.contains("in parallel"), "{line}");

        // The reverse: the old layer is the one the loader loads. Serial.
        let picked = layer_in(&roots(&usr, &etc), VALIDATION_LAYER).unwrap();
        assert_eq!(picked.version, Some(LayerVersion(1, 3, 275)));
        let serial = validation(None, driver, Some(&picked), false);
        assert!(matches!(serial, Validation::OnSerial(_)));
        let line = serial.line().unwrap();
        assert!(
            line.contains("a bare name") && line.contains("one at a time"),
            "{line}"
        );

        // The real defaults put /etc before /usr/share, as the loader does.
        let defaults = layer_search_dirs(env(&[]));
        let at = |dir: &str| {
            defaults
                .iter()
                .position(|d| d == &Path::new(dir).join(EXPLICIT_LAYERS))
        };
        assert!(at("/etc").unwrap() < at("/usr/share").unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// RHI-40 review C2: the `ci:` line names the library the manifest points at.
    #[test]
    fn the_library_is_named_as_the_loader_would_open_it() {
        let with = |library: Option<&str>| Layer {
            path: PathBuf::from("/etc/vulkan/explicit_layer.d/VkLayer_khronos_validation.json"),
            version: Some(VALIDATION_LAYER_THREAD_SAFE),
            library: library.map(str::to_string),
        };
        assert_eq!(with(Some("/opt/v/lib.so")).library_text(), "/opt/v/lib.so");
        assert_eq!(
            with(Some("../../../lib/lib.so")).library_text(),
            "/etc/vulkan/explicit_layer.d/../../../lib/lib.so"
        );
        assert!(with(Some("lib.so")).library_text().contains("a bare name"));
        assert_eq!(with(None).library_text(), "no library_path");
    }
}
