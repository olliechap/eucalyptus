//! Whether this machine has a Vulkan driver, so `xtask ci` makes GPU tests fail instead of
//! skipping when they find no adapter (VER-21): it sets `EUC_REQUIRE_GPU=1` for its steps.
//! Wherever GPU tests are required on a machine with a driver, whoever set the variable, it also
//! needs the Khronos validation layer (BUILD-40, BUILD-44): the Vulkan
//! backend's tests and its `unsafe` rest on the layer being on, and Miri cannot run foreign
//! calls, so the layer is the only automatic check of Vulkan valid usage.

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

/// The validation layer's manifest as the loader would list it, if installed: `VK_LAYER_PATH`
/// replaces the loader's folders, `VK_ADD_LAYER_PATH` goes before them. Linux only, as
/// [`vulkan_driver`] is.
pub fn validation_layer() -> Option<PathBuf> {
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
/// manifest's `layer` object or its `layers` list.
fn layer_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        found.sort();
        found.into_iter().find(|path| declares_layer(path, name))
    })
}

fn declares_layer(manifest: &Path, name: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(manifest) else {
        return false;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    let named = |layer: &serde_json::Value| layer["name"].as_str() == Some(name);
    named(&json["layer"])
        || json["layers"]
            .as_array()
            .is_some_and(|all| all.iter().any(named))
}

/// What ci does about the validation layer (BUILD-40).
#[derive(Debug, PartialEq, Eq)]
pub enum Validation {
    /// GPU tests are not required because of a driver, so neither is the layer.
    NotRequired,
    /// Required and installed: the Vulkan tests run with it on.
    On(PathBuf),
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
            Validation::On(path) => Some(format!(
                "the Khronos validation layer is installed ({}), so Vulkan tests run with it on",
                path.display()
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

/// Whether ci needs the validation layer: wherever GPU tests are required (`EUC_REQUIRE_GPU=1`,
/// set by the caller or by ci itself; `set` is the caller's value of the variable) and a Vulkan
/// driver is installed (`driver`, the manifest [`vulkan_driver`] found), and then the layer must
/// be listed unless `allow_missing` (BUILD-40; a caller's own `1` counts since BUILD-44).
pub fn validation(
    set: Option<&str>,
    driver: Option<&Path>,
    layer: Option<&Path>,
    allow_missing: bool,
) -> Validation {
    let required = set.is_none_or(|value| value == "1");
    if !required || driver.is_none() {
        return Validation::NotRequired;
    }
    match (layer, allow_missing) {
        (Some(layer), _) => Validation::On(layer.to_path_buf()),
        (None, true) => Validation::Allowed,
        (None, false) => Validation::Refused,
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

    /// BUILD-40, BUILD-44: required GPU tests on a driver need the layer, whoever set
    /// `EUC_REQUIRE_GPU=1`; the flag lets ci run without it, and `0` or no driver needs none.
    #[test]
    fn a_driver_needs_the_validation_layer_unless_allowed() {
        let driver = Some(Path::new("/usr/share/vulkan/icd.d/lvp_icd.json"));
        let layer = Path::new("/usr/share/vulkan/explicit_layer.d/VkLayer_khronos_validation.json");
        assert_eq!(
            validation(None, driver, Some(layer), false),
            Validation::On(layer.to_path_buf())
        );
        assert_eq!(validation(None, driver, None, false), Validation::Refused);
        assert_eq!(validation(None, driver, None, true), Validation::Allowed);
        assert_eq!(validation(None, None, None, false), Validation::NotRequired);
        // BUILD-44: a caller's own `EUC_REQUIRE_GPU=1` needs the layer as ci's does.
        assert_eq!(
            validation(Some("1"), driver, None, false),
            Validation::Refused
        );
        assert_eq!(
            validation(Some("1"), driver, None, true),
            Validation::Allowed
        );
        assert_eq!(
            validation(Some("1"), driver, Some(layer), false),
            Validation::On(layer.to_path_buf())
        );
        // Not required by the caller, or no driver to validate: no layer needed.
        assert_eq!(
            validation(Some("0"), driver, None, false),
            Validation::NotRequired
        );
        assert_eq!(
            validation(Some("1"), None, None, false),
            Validation::NotRequired
        );
        let refused = Validation::Refused.line().unwrap();
        assert!(
            refused.contains(VALIDATION_PACKAGE)
                && refused.contains("--allow-missing vk-validation")
        );
        assert_eq!(Validation::NotRequired.line(), None);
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
            r#"{"file_format_version":"1.2.0","layer":{"name":"VK_LAYER_KHRONOS_validation"}}"#,
        )
        .unwrap();
        assert_eq!(
            layer_in(&[other.clone(), khronos.clone()], VALIDATION_LAYER),
            Some(one)
        );
        std::fs::write(
            other.join("c.json"),
            r#"{"layers":[{"name":"VK_LAYER_x"},{"name":"VK_LAYER_KHRONOS_validation"}]}"#,
        )
        .unwrap();
        assert_eq!(
            layer_in(&[other.clone(), khronos], VALIDATION_LAYER),
            Some(other.join("c.json"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
