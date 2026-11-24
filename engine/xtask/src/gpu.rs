//! Whether this machine has a Vulkan driver, so `xtask ci` makes GPU tests fail instead of
//! skipping when they find no adapter (VER-21): it sets `EUC_REQUIRE_GPU=1` for its steps.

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
}
