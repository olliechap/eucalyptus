//! One target directory per checkout (NETC-27). Cargo identifies a workspace crate by its path
//! relative to the workspace and judges it fresh by file modification times, not by which
//! checkout it was built from. So two checkouts or worktrees of different commits that share
//! one `CARGO_TARGET_DIR` can link each other's crates: a checkout whose files are older than
//! the other's build reuses that build. NETC-27's shot test failed that way on `main`, linking
//! another branch's `euc_replication` (`ci-logs/netc27-stale-repro.log`). `xtask ci` records the
//! checkout that builds into a target directory and refuses one another checkout last used.

use std::path::{Path, PathBuf};

/// The file in a target directory that names the checkout that last ran `xtask ci` there.
pub const MARKER: &str = ".euc-checkout";

/// The target directory cargo builds `root`'s workspace into: `CARGO_TARGET_DIR` (relative to
/// the current directory, as cargo reads it), else `<root>/target`. A `build.target-dir` in a
/// cargo config is not read; the workspace sets none.
pub fn target_dir(root: &Path) -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR") {
        Some(dir) if !dir.is_empty() => {
            let dir = PathBuf::from(dir);
            if dir.is_absolute() {
                dir
            } else {
                std::env::current_dir().unwrap_or_default().join(dir)
            }
        }
        _ => root.join("target"),
    }
}

/// Claims `target` for the checkout at `root`: an error naming the other checkout when the
/// marker names one, and otherwise the marker is written (a new or unmarked target directory is
/// taken as this checkout's).
pub fn claim(target: &Path, root: &Path) -> Result<(), String> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mine = root.to_string_lossy().into_owned();
    let marker = target.join(MARKER);
    if let Ok(other) = std::fs::read_to_string(&marker) {
        let other = other.trim();
        if other != mine {
            return Err(format!(
                "the target directory {} was last built by the checkout at {other}, not this one \
                 ({mine}). Cargo judges a workspace crate fresh by file times, not by the \
                 checkout it came from, so this run could link the other checkout's crates \
                 (NETC-27). Give each checkout its own target directory, or run `cargo clean` \
                 there first; `--shared-target` runs anyway.",
                target.display()
            ));
        }
        return Ok(());
    }
    std::fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;
    std::fs::write(&marker, format!("{mine}\n")).map_err(|e| format!("{}: {e}", marker.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xtask_target_guard_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_target_directory_another_checkout_built_is_refused() {
        let dir = scratch("other");
        let (a, b, target) = (dir.join("a"), dir.join("b"), dir.join("target"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        claim(&target, &a).unwrap();
        // The same checkout again: allowed.
        claim(&target, &a).unwrap();
        let err = claim(&target, &b).unwrap_err();
        assert!(
            err.contains("NETC-27") && err.contains(&*a.canonicalize().unwrap().to_string_lossy()),
            "{err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_or_unmarked_target_directory_is_claimed() {
        let dir = scratch("new");
        let (a, target) = (dir.join("a"), dir.join("target"));
        std::fs::create_dir_all(&a).unwrap();
        claim(&target, &a).unwrap();
        let marker = std::fs::read_to_string(target.join(MARKER)).unwrap();
        assert_eq!(marker.trim(), a.canonicalize().unwrap().to_string_lossy());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
