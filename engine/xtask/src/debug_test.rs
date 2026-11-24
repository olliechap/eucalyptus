//! `xtask debug-test` (BUILD-20): `cargo test` for the crates whose behaviour depends on debug
//! info or the binary's layout, with the profiles' own debug setting. A container short of disk
//! runs ci with `CARGO_PROFILE_*_DEBUG=0`, and a bug that shows only with debug info on (TELE-06's
//! `.debug_gdb_scripts` section) passed ci that way. So this step drops every `CARGO_PROFILE_*`
//! override and builds in a target directory of its own, which it deletes afterwards whether the
//! tests passed or not, so a debug-on build never stays on the disk.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_build::DEBUG_SENSITIVE_CRATES;

/// The step's own target directory, inside the workspace's.
pub fn target_dir(workspace_target: &Path) -> PathBuf {
    workspace_target.join("ci-debug")
}

/// The `cargo test` command for the debug-sensitive crates: no `CARGO_PROFILE_*` from the
/// environment, and `target` as its target directory.
pub fn command(cargo: &std::ffi::OsStr, root: &Path, target: &Path) -> Command {
    let mut command = Command::new(cargo);
    command.arg("test");
    for name in DEBUG_SENSITIVE_CRATES {
        command.args(["-p", name]);
    }
    command.current_dir(root).env("CARGO_TARGET_DIR", target);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("CARGO_PROFILE_") {
            command.env_remove(key);
        }
    }
    command
}

/// Runs `test` with `target` as its directory, then removes the directory, whatever `test`
/// returned. A directory that cannot be removed fails the step too.
pub fn run_and_clean(
    target: &Path,
    test: impl FnOnce() -> Result<bool, String>,
) -> Result<(), String> {
    let result = test();
    let cleaned = match std::fs::remove_dir_all(target) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("could not remove {}: {err}", target.display())),
    };
    match (result, cleaned) {
        (Ok(true), Ok(())) => Ok(()),
        (Ok(false), _) => Err("the debug-info tests failed".to_string()),
        (Err(err), _) => Err(err),
        (Ok(true), Err(err)) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc-debug-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A stand-in for the cargo run: it builds into the directory, then passes or fails.
    fn build_into(dir: &Path, passes: bool) -> impl FnOnce() -> Result<bool, String> + '_ {
        move || {
            std::fs::create_dir_all(dir.join("debug/deps")).unwrap();
            std::fs::write(dir.join("debug/deps/big.rlib"), b"debug info").unwrap();
            Ok(passes)
        }
    }

    #[test]
    fn the_target_directory_goes_on_success() {
        let dir = temp("pass");
        assert_eq!(run_and_clean(&dir, build_into(&dir, true)), Ok(()));
        assert!(!dir.exists());
    }

    #[test]
    fn the_target_directory_goes_on_failure() {
        let dir = temp("fail");
        assert!(run_and_clean(&dir, build_into(&dir, false)).is_err());
        assert!(!dir.exists());
        let dir = temp("error");
        let result = run_and_clean(&dir, || {
            std::fs::create_dir_all(&dir).unwrap();
            Err("could not start".to_string())
        });
        assert_eq!(result, Err("could not start".to_string()));
        assert!(!dir.exists());
    }

    #[test]
    fn the_command_tests_the_listed_crates_without_profile_overrides() {
        let target = PathBuf::from("/x/target/ci-debug");
        let command = command("cargo".as_ref(), Path::new("/x"), &target);
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let mut want = vec!["test".to_string()];
        for name in DEBUG_SENSITIVE_CRATES {
            want.extend(["-p".to_string(), name.to_string()]);
        }
        assert_eq!(args, want);
        let envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(envs.contains(&(
            "CARGO_TARGET_DIR".to_string(),
            Some(target.to_string_lossy().into_owned())
        )));
        // Every CARGO_PROFILE_ variable this process has is removed, none set.
        for (key, value) in &envs {
            if key.starts_with("CARGO_PROFILE_") {
                assert_eq!(value, &None, "{key} is passed on");
            }
        }
        for (key, _) in std::env::vars() {
            if key.starts_with("CARGO_PROFILE_") {
                assert!(envs.contains(&(key.clone(), None)), "{key} is not removed");
            }
        }
        assert_eq!(target_dir(Path::new("/x/target")), target);
    }
}
