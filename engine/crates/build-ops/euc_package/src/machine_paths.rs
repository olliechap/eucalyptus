//! Build-machine paths in a binary to ship (PKG-15).
//!
//! A binary keeps absolute paths in its read-only data after `strip`: the panic and
//! `#[track_caller]` locations of every dependency built from Cargo's registry, and of any crate
//! outside the workspace. On a person's machine they hold the home folder, often their user
//! name. A shipping build profile remaps them (`euc_build::BuildPaths`); the packer refuses a
//! binary that still holds one, naming the first one found.
//!
//! What is searched for: this machine's home, rustup and Cargo folders, the workspace the binary
//! was built in when its path shows one (`<workspace>/target/...`), and Cargo's registry and git
//! source folders under any `.cargo`, which name a build machine wherever the binary was built.

use std::path::{Path, PathBuf};

use crate::PackageError;

/// Cargo's source folders under its home, on any machine: unremapped, they sit under the home
/// folder of whoever built the binary.
const CARGO_SOURCE_MARKERS: [&str; 4] = [
    "/.cargo/registry/src/",
    "/.cargo/git/checkouts/",
    "\\.cargo\\registry\\src\\",
    "\\.cargo\\git\\checkouts\\",
];

/// The folders a binary to ship must not name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachinePaths {
    folders: Vec<String>,
}

impl MachinePaths {
    /// Exactly `folders`; one that is the file system root, or empty, is left out.
    pub fn new<I, P>(folders: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let mut out: Vec<String> = folders
            .into_iter()
            .filter_map(|folder| {
                let folder = folder.as_ref();
                folder.parent()?;
                let text = folder.to_str()?.trim_end_matches(['/', '\\']);
                (!text.is_empty()).then(|| text.to_string())
            })
            .collect();
        out.sort();
        out.dedup();
        Self { folders: out }
    }

    /// This machine's home (`HOME`, or `USERPROFILE`), `RUSTUP_HOME` and `CARGO_HOME` (their
    /// defaults under the home when unset), and the workspace `executable` was built in.
    pub fn of_this_machine(executable: Option<&Path>) -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME").or_else(|| var("USERPROFILE"));
        let mut folders = Vec::new();
        if let Some(home) = &home {
            folders.push(home.clone());
        }
        folders.extend(var("RUSTUP_HOME").or_else(|| home.as_ref().map(|h| h.join(".rustup"))));
        folders.extend(var("CARGO_HOME").or_else(|| home.as_ref().map(|h| h.join(".cargo"))));
        folders.extend(executable.and_then(workspace_of));
        Self::new(folders)
    }

    pub fn folders(&self) -> &[String] {
        &self.folders
    }
}

/// The workspace a Cargo build output sits in: the folder holding the nearest `target` folder
/// above it, resolved. `None` for a binary outside a `target` folder.
pub fn workspace_of(executable: &Path) -> Option<PathBuf> {
    let resolved = std::fs::canonicalize(executable).ok()?;
    resolved
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "target"))?
        .parent()
        .map(Path::to_path_buf)
}

/// Refuses `binary` if it holds one of `paths`' folders, followed by a separator, or a Cargo
/// source folder under any `.cargo`. Names the one found first in the file.
pub fn check_no_machine_paths(binary: &[u8], paths: &MachinePaths) -> Result<(), PackageError> {
    let mut needles: Vec<String> = paths
        .folders
        .iter()
        .flat_map(|folder| [format!("{folder}/"), format!("{folder}\\")])
        .collect();
    needles.extend(CARGO_SOURCE_MARKERS.iter().map(|m| (*m).to_string()));
    let first = needles
        .iter()
        .filter_map(|needle| find(binary, needle.as_bytes()).map(|at| (at, needle)))
        .min();
    match first {
        None => Ok(()),
        Some((at, needle)) => {
            let end = binary[at..]
                .iter()
                .position(|b| *b == 0 || !b.is_ascii_graphic() && *b != b' ')
                .map_or(binary.len(), |n| at + n.min(160));
            let shown = String::from_utf8_lossy(&binary[at..end]);
            Err(PackageError::Invalid(format!(
                "the binary to ship holds the build machine's path {} at byte {at} ({shown}): \
                 build it with a shipping profile (`xtask build --profile <name>-ship`), which \
                 remaps the home, Cargo and workspace folders",
                needle.trim_end_matches(['/', '\\'])
            )))
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_path_in_the_file_is_named() {
        let paths = MachinePaths::new(["/home/ana", "/work/game"]);
        let binary = b"\0ok\0/work/game/src/main.rs\0/home/ana/.cargo/x.rs\0";
        let err = check_no_machine_paths(binary, &paths)
            .unwrap_err()
            .to_string();
        assert!(err.contains("path /work/game at byte 4"), "{err}");
        assert!(err.contains("/work/game/src/main.rs"), "{err}");
        assert!(
            check_no_machine_paths(b"/build/src/main.rs\0/cargo/registry/src/x", &paths).is_ok()
        );
    }

    #[test]
    fn a_cargo_source_folder_is_refused_from_any_machine() {
        let binary = b"/Users/bo/.cargo/registry/src/index.crates.io-1/serde/src/de.rs";
        assert!(check_no_machine_paths(binary, &MachinePaths::default()).is_err());
        let binary = b"C:\\Users\\bo\\.cargo\\git\\checkouts\\engine\\src\\lib.rs";
        assert!(check_no_machine_paths(binary, &MachinePaths::default()).is_err());
    }

    #[test]
    fn a_folder_must_be_followed_by_a_separator() {
        // `/root` is a home folder; `/rootfs` is not inside it.
        let paths = MachinePaths::new(["/root"]);
        assert!(check_no_machine_paths(b"/rootfs/etc", &paths).is_ok());
        assert!(check_no_machine_paths(b"/root/src", &paths).is_err());
        assert!(check_no_machine_paths(b"C:/x\0/root\\src", &paths).is_err());
    }

    #[test]
    fn the_root_and_empty_folders_are_left_out() {
        assert!(MachinePaths::new(["/", ""]).folders().is_empty());
        assert_eq!(MachinePaths::new(["/home/ana/"]).folders(), ["/home/ana"]);
    }
}
