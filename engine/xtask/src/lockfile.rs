//! `xtask check-lockfile` (BUILD-17): the workspace commits `Cargo.lock`, and a change leaves it
//! as Cargo writes it. Paths are relative to the workspace folder, which is where git reads a
//! pathspec from when it runs there.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

const LOCK: &str = "Cargo.lock";

const FIX: &str = "commit the Cargo.lock that Cargo writes in the same change as the manifest edit that caused it";

/// Checks the lock in the workspace at `dir`, running `cargo` for the resolve. `Ok` holds notes
/// for the log; `Err` says what is wrong and how to fix it.
pub fn check(dir: &Path, cargo: &OsStr) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    if git(dir, &["rev-parse", "--is-inside-work-tree"]) {
        if !git(dir, &["ls-files", "--error-unmatch", "--", LOCK]) {
            return Err(format!(
                "{LOCK} is not tracked by git (is it ignored?): {FIX}"
            ));
        }
        if !git(dir, &["diff", "--quiet", "--", LOCK]) {
            return Err(format!(
                "{LOCK} differs from the one staged or committed, so Cargo rewrote it: {FIX}"
            ));
        }
    } else {
        notes.push("not a git checkout, so the tracked and unchanged checks were skipped".into());
    }
    let out = Command::new(cargo)
        .current_dir(dir)
        .args(["metadata", "--locked", "--format-version", "1"])
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{LOCK} is stale (cargo metadata --locked: {}): {FIX}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(notes)
}

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .is_ok_and(|out| out.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn cargo() -> std::ffi::OsString {
        std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
    }

    fn run(dir: &Path, program: &OsStr, args: &[&str]) {
        let out = Command::new(program)
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A git repository holding a one-crate workspace with no dependencies and its lock,
    /// committed. `ignore_lock` writes a `.gitignore` that hides the lock and commits without it.
    fn workspace(name: &str, ignore_lock: bool) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xtask_lockfile_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), "").unwrap();
        if ignore_lock {
            fs::write(dir.join(".gitignore"), "/target\nCargo.lock\n").unwrap();
        } else {
            fs::write(dir.join(".gitignore"), "/target\n").unwrap();
        }
        run(&dir, &cargo(), &["generate-lockfile", "--offline"]);
        let git = OsStr::new("git");
        run(&dir, git, &["init", "-q"]);
        run(&dir, git, &["add", "."]);
        run(
            &dir,
            git,
            &[
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-q",
                "-m",
                "fixture",
            ],
        );
        dir
    }

    #[test]
    fn lockfile_check_refuses_an_untracked_lock() {
        let dir = workspace("untracked", true);
        assert!(dir.join(LOCK).exists());
        let err = check(&dir, &cargo()).unwrap_err();
        assert!(err.contains("not tracked"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lockfile_check_refuses_a_rewritten_lock() {
        let dir = workspace("rewritten", false);
        let lock = fs::read_to_string(dir.join(LOCK)).unwrap();
        fs::write(dir.join(LOCK), format!("{lock}\n")).unwrap();
        let err = check(&dir, &cargo()).unwrap_err();
        assert!(err.contains("Cargo rewrote it"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lockfile_check_refuses_a_stale_lock() {
        let dir = workspace("stale", false);
        // A committed lock that misses the crate: clean in git, refused by `--locked`.
        fs::write(dir.join(LOCK), "version = 4\n").unwrap();
        let git = OsStr::new("git");
        run(&dir, git, &["add", LOCK]);
        run(
            &dir,
            git,
            &[
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-q",
                "-m",
                "stale",
            ],
        );
        let err = check(&dir, &cargo()).unwrap_err();
        assert!(err.contains("stale"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lockfile_check_passes_a_clean_checkout() {
        let dir = workspace("clean", false);
        assert_eq!(check(&dir, &cargo()), Ok(Vec::new()));
        let _ = fs::remove_dir_all(&dir);
    }
}
