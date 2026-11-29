//! A scratch folder of its own for every test (VER-35).
//!
//! Tests run in parallel threads of one process, and several `cargo test` runs can share a
//! machine. A folder named after the test and the process id is still shared by two tests that
//! reach the same helper, and one test's clean-up deletes the other's files mid-run (TERR-32's
//! `cook_to_runtime_round_trip` failure). [`scratch_dir`] makes a folder no other call has, in
//! this process or any other, and removes it when the [`ScratchDir`] drops.
//!
//! ```
//! let dir = euc_verify_harness::scratch_dir("my_test");
//! std::fs::write(dir.join("a.txt"), b"x").unwrap();
//! assert!(dir.path().is_dir());
//! // Removed here, when `dir` drops.
//! ```
//!
//! With `EUC_VERIFY_KEEP_SCRATCH=1` set, folders are left on disk for a look after the run.
//! `xtask check-deps` runs a scratch path check that refuses the shared shapes this replaces.

use std::io::ErrorKind;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The environment variable that keeps scratch folders after their tests.
pub const KEEP_SCRATCH_ENV: &str = "EUC_VERIFY_KEEP_SCRATCH";

/// The folder under the system temporary folder that every scratch folder is made in.
pub const SCRATCH_PARENT: &str = "euc-scratch";

/// The longest part of a folder name taken from the caller's name.
const NAME_MAX: usize = 48;

/// A fresh, empty folder that only its owner uses, removed with everything in it on drop.
#[derive(Debug)]
pub struct ScratchDir {
    path: PathBuf,
    keep: bool,
}

/// A new, empty folder named after `name` (a test's name, say), that no other call to
/// `scratch_dir` returns, in this process or another. It is made with one `create_dir`, which
/// fails if the folder exists, so two callers can never get the same one.
///
/// Panics when the folder cannot be made: a test cannot run without it.
pub fn scratch_dir(name: &str) -> ScratchDir {
    scratch_dir_in(&std::env::temp_dir().join(SCRATCH_PARENT), name)
}

/// [`scratch_dir`] under `parent` instead of the system temporary folder; `parent` is made if
/// missing. For a test whose folder must be on a given volume, such as cargo's
/// `CARGO_TARGET_TMPDIR`.
pub fn scratch_dir_in(parent: &Path, name: &str) -> ScratchDir {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Err(err) = std::fs::create_dir_all(parent) {
        panic!("scratch folder parent {}: {err}", parent.display());
    }
    let stem = sanitise(name);
    let pid = std::process::id();
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("{stem}-{pid}-{n}"));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                return ScratchDir {
                    path,
                    keep: std::env::var_os(KEEP_SCRATCH_ENV).is_some_and(|v| v != "0"),
                };
            }
            // Left by an earlier process that had this id: take the next number.
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("scratch folder {}: {err}", path.display()),
        }
    }
}

impl ScratchDir {
    /// The folder.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Leaves the folder on disk and returns its path.
    pub fn keep(mut self) -> PathBuf {
        // mutants: equivalent the path is taken out below, so the drop has no folder left to remove
        self.keep = true;
        std::mem::take(&mut self.path)
    }
}

impl Deref for ScratchDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for ScratchDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if !self.keep {
            // Best effort: a file still open on Windows, say, must not fail the test.
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// `name` as a folder name: ASCII letters, digits, `-`, `_` and `.` kept, anything else (a
/// path separator, `::`) a `-`, at most [`NAME_MAX`] characters, and `scratch` when empty.
fn sanitise(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .take(NAME_MAX)
        .collect();
    if out.trim_matches(['-', '.']).is_empty() {
        out = "scratch".to_string();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_folder_names() {
        assert_eq!(sanitise("a_test"), "a_test");
        assert_eq!(sanitise("mod::a test/../x"), "mod--a-test-..-x");
        assert_eq!(sanitise(""), "scratch");
        assert_eq!(sanitise(".."), "scratch");
        assert_eq!(sanitise(&"x".repeat(100)).len(), NAME_MAX);
    }
}
