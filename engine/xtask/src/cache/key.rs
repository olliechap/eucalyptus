//! The snapshot key and the source-tree hash (BUILD-10).
//!
//! The key is a blake3 hash over a text of everything that changes every build output at once:
//! the lock file, the toolchain, Cargo's configuration files and the environment Cargo and build
//! scripts read. The text is kept beside a snapshot, so a miss can name the lines that differ.
//! Profiles, features and target triples need no line: a snapshot holds the whole target
//! folder, and Cargo keeps each of them in a unit of its own, hashed by them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// Bumped when the snapshot layout or the key's meaning changes: every older snapshot misses.
pub const FORMAT: u32 = 1;

/// Environment variables that change outputs although Cargo's own fingerprints may not see
/// them, matched by exact name. `RUSTUP_TOOLCHAIN` is not one: rustup sets it for whatever it
/// runs, and `rustc -vV` already names the toolchain.
const ENV_EXACT: &[&str] = &[
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "CARGO_INCREMENTAL",
    "RUSTC",
    "RUSTC_BOOTSTRAP",
    "RUSTC_WORKSPACE_WRAPPER",
    "CC",
    "CXX",
    "CFLAGS",
    "CXXFLAGS",
    "LDFLAGS",
    "AR",
    "PKG_CONFIG_PATH",
    "PKG_CONFIG_SYSROOT_DIR",
    "SDKROOT",
    "MACOSX_DEPLOYMENT_TARGET",
];

/// Prefixes of environment variables that change outputs.
const ENV_PREFIXES: &[&str] = &["CARGO_PROFILE_", "CARGO_BUILD_", "CARGO_TARGET_", "CMAKE_"];

/// Variables under those prefixes that only say where or how fast to build. `RUSTC_WRAPPER` is
/// not matched at all: sccache hands back the bytes rustc wrote.
const ENV_IGNORED: &[&str] = &[
    "CARGO_BUILD_JOBS",
    "CARGO_BUILD_TARGET_DIR",
    "CARGO_BUILD_BUILD_DIR",
    "CARGO_TARGET_DIR",
    "CARGO_TARGET_TMPDIR",
];

/// Whether an environment variable is a line of the key.
pub fn affects_outputs(name: &str) -> bool {
    if ENV_IGNORED.contains(&name) {
        return false;
    }
    ENV_EXACT.contains(&name) || ENV_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// What the key is made from, gathered by [`KeyInputs::gather`] or written by a test.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyInputs {
    /// `Cargo.lock`'s bytes; empty when there is none.
    pub lock: Vec<u8>,
    /// `rustc -vV`: version, commit and host triple.
    pub rustc: String,
    /// `cargo -V`.
    pub cargo: String,
    /// Toolchain and Cargo configuration files that exist, by path, with their bytes.
    pub files: BTreeMap<String, Vec<u8>>,
    /// `CARGO_HOME`: third-party sources are found, and their dep-info written, under it.
    pub cargo_home: String,
    /// The environment variables [`affects_outputs`] keeps.
    pub env: BTreeMap<String, String>,
}

impl KeyInputs {
    /// Reads the inputs for the workspace at `workspace` from this machine. A file inside
    /// `checkout` (the repository's top folder) is named by its path there, so two worktrees of
    /// one commit share a key; one outside it by its absolute path.
    pub fn gather(workspace: &Path, checkout: &Path) -> Result<Self, String> {
        let lock = std::fs::read(workspace.join("Cargo.lock")).unwrap_or_default();
        let rustc_bin = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
        let rustc = run(Command::new(rustc_bin).arg("-vV").current_dir(workspace))?;
        let cargo_bin = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let cargo = run(Command::new(cargo_bin).arg("-V").current_dir(workspace))?;
        let cargo_home = cargo_home().unwrap_or_default();
        let mut files = BTreeMap::new();
        let mut candidates = Vec::new();
        let start = workspace
            .canonicalize()
            .unwrap_or_else(|_| workspace.to_path_buf());
        for dir in start.ancestors() {
            for name in [
                "rust-toolchain.toml",
                "rust-toolchain",
                ".cargo/config.toml",
                ".cargo/config",
            ] {
                candidates.push(dir.join(name));
            }
        }
        if !cargo_home.as_os_str().is_empty() {
            candidates.push(cargo_home.join("config.toml"));
            candidates.push(cargo_home.join("config"));
        }
        let checkout = checkout
            .canonicalize()
            .unwrap_or_else(|_| checkout.to_path_buf());
        for path in candidates {
            if let Ok(bytes) = std::fs::read(&path) {
                let name = match path.strip_prefix(&checkout) {
                    Ok(rel) => format!("<checkout>/{}", rel.to_string_lossy().replace('\\', "/")),
                    Err(_) => path.to_string_lossy().into_owned(),
                };
                files.insert(name, bytes);
            }
        }
        let env = std::env::vars()
            .filter(|(name, _)| affects_outputs(name))
            .collect();
        Ok(Self {
            lock,
            rustc,
            cargo,
            files,
            cargo_home: cargo_home.to_string_lossy().into_owned(),
            env,
        })
    }

    /// The key's text: one line per input, in a fixed order.
    pub fn text(&self) -> String {
        let mut out = format!("format {FORMAT}\n");
        out.push_str(&format!("lock {}\n", hex(&self.lock)));
        for line in self.rustc.lines().filter(|l| !l.trim().is_empty()) {
            out.push_str(&format!("rustc {}\n", line.trim()));
        }
        for line in self.cargo.lines().filter(|l| !l.trim().is_empty()) {
            out.push_str(&format!("cargo {}\n", line.trim()));
        }
        for (path, bytes) in &self.files {
            out.push_str(&format!("file {path} {}\n", hex(bytes)));
        }
        out.push_str(&format!("cargo_home {}\n", self.cargo_home));
        for (name, value) in &self.env {
            out.push_str(&format!("env {name}={value}\n"));
        }
        out
    }
}

/// The key a key text names: 32 hex characters of its blake3 hash.
pub fn key_of(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex()[..32].to_string()
}

/// The lines of `ours` not in `theirs`, and of `theirs` not in `ours`, for a miss report.
pub fn differing_lines(ours: &str, theirs: &str) -> (Vec<String>, Vec<String>) {
    let a: std::collections::BTreeSet<&str> = ours.lines().collect();
    let b: std::collections::BTreeSet<&str> = theirs.lines().collect();
    (
        a.difference(&b).map(|s| s.to_string()).collect(),
        b.difference(&a).map(|s| s.to_string()).collect(),
    )
}

fn hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd
        .output()
        .map_err(|e| format!("{:?}: {e}", cmd.get_program()))?;
    if !out.status.success() {
        return Err(format!(
            "{:?} failed: {}",
            cmd.get_program(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `CARGO_HOME`, else `~/.cargo`.
pub fn cargo_home() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    var("CARGO_HOME").map(PathBuf::from).or_else(|| {
        var("HOME")
            .or_else(|| var("USERPROFILE"))
            .map(|h| PathBuf::from(h).join(".cargo"))
    })
}

/// A checkout's source tree: what git calls its files (tracked, and untracked but not ignored),
/// hashed by path, executable bit and content, and the newest modification time among them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceTree {
    /// The repository's top folder, canonical.
    pub root: PathBuf,
    pub hash: String,
    pub newest: SystemTime,
    /// Every file in it, by absolute path under `root`.
    pub files: std::collections::BTreeSet<PathBuf>,
}

impl SourceTree {
    /// The tree of the git checkout holding `dir`; `None` outside git or when git fails, and
    /// then no workspace crate is ever kept from a snapshot.
    pub fn of(dir: &Path) -> Option<Self> {
        let top = Command::new("git")
            .args(["rev-parse", "--show-toplevel"])
            .current_dir(dir)
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let root = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
        let root = root.canonicalize().unwrap_or(root);
        let list = Command::new("git")
            .args(["ls-files", "-z", "-c", "-o", "--exclude-standard"])
            .current_dir(&root)
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let mut paths: Vec<&[u8]> = list
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .collect();
        paths.sort();
        paths.dedup();
        let mut hasher = blake3::Hasher::new();
        let mut newest = SystemTime::UNIX_EPOCH;
        let mut files = std::collections::BTreeSet::new();
        for path in paths {
            let rel = String::from_utf8_lossy(path);
            let full = root.join(&*rel);
            files.insert(full.clone());
            hasher.update(rel.as_bytes());
            hasher.update(&[0]);
            match std::fs::symlink_metadata(&full) {
                Ok(meta) => {
                    if let Ok(time) = meta.modified() {
                        newest = newest.max(time);
                    }
                    if meta.file_type().is_symlink() {
                        let target = std::fs::read_link(&full).ok()?;
                        hasher.update(b"link\0");
                        hasher.update(target.to_string_lossy().as_bytes());
                    } else if meta.is_file() {
                        hasher.update(if is_executable(&meta) { b"x\0" } else { b"f\0" });
                        let bytes = std::fs::read(&full).ok()?;
                        hasher.update(&(bytes.len() as u64).to_le_bytes());
                        hasher.update(&bytes);
                    } else {
                        hasher.update(b"other\0");
                    }
                }
                // A tracked file deleted from the working tree.
                Err(_) => {
                    hasher.update(b"missing\0");
                }
            }
            hasher.update(&[0xff]);
        }
        Some(Self {
            root,
            hash: hasher.finalize().to_hex().to_string(),
            newest,
            files,
        })
    }
}

#[cfg(unix)]
pub fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
pub fn is_executable(_meta: &std::fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> KeyInputs {
        KeyInputs {
            lock: b"lock".to_vec(),
            rustc: "rustc 1.99.0\nhost: x86_64-unknown-linux-gnu\n".into(),
            cargo: "cargo 1.99.0\n".into(),
            files: BTreeMap::from([("/w/rust-toolchain.toml".into(), b"1.99".to_vec())]),
            cargo_home: "/home/u/.cargo".into(),
            env: BTreeMap::from([("CARGO_INCREMENTAL".into(), "0".into())]),
        }
    }

    #[test]
    fn every_input_changes_the_key() {
        let base = key_of(&inputs().text());
        let mut changes: Vec<KeyInputs> = Vec::new();
        let mut i = inputs();
        i.lock = b"other".to_vec();
        changes.push(i);
        let mut i = inputs();
        i.rustc = "rustc 1.99.1\nhost: x86_64-unknown-linux-gnu\n".into();
        changes.push(i);
        let mut i = inputs();
        i.rustc = "rustc 1.99.0\nhost: aarch64-unknown-linux-gnu\n".into();
        changes.push(i);
        let mut i = inputs();
        i.cargo = "cargo 1.98.0\n".into();
        changes.push(i);
        let mut i = inputs();
        i.files
            .insert("/w/.cargo/config.toml".into(), b"[build]".to_vec());
        changes.push(i);
        let mut i = inputs();
        i.cargo_home = "/other/.cargo".into();
        changes.push(i);
        let mut i = inputs();
        i.env.insert("CARGO_PROFILE_DEV_DEBUG".into(), "0".into());
        changes.push(i);
        let mut i = inputs();
        i.env.insert("CARGO_INCREMENTAL".into(), "1".into());
        changes.push(i);
        for (n, changed) in changes.iter().enumerate() {
            assert_ne!(key_of(&changed.text()), base, "change {n} kept the key");
        }
        assert_eq!(key_of(&inputs().text()), base);
    }

    #[test]
    fn only_variables_that_change_outputs_are_in_the_key() {
        for name in [
            "RUSTFLAGS",
            "CARGO_PROFILE_TEST_DEBUG",
            "CARGO_BUILD_TARGET",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
            "CC",
            "CMAKE_GENERATOR",
            "RUSTC_WORKSPACE_WRAPPER",
        ] {
            assert!(affects_outputs(name), "{name}");
        }
        for name in [
            "RUSTC_WRAPPER",
            "SCCACHE_DIR",
            "CARGO_TARGET_DIR",
            "CARGO_TARGET_TMPDIR",
            "CARGO_BUILD_JOBS",
            "CARGO_MANIFEST_DIR",
            "PATH",
            "HOME",
        ] {
            assert!(!affects_outputs(name), "{name}");
        }
    }

    #[test]
    fn two_checkouts_of_one_tree_share_a_key() {
        let scratch = euc_verify_harness::scratch_dir("cache_key_checkouts");
        let toolchain =
            std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../rust-toolchain.toml"))
                .unwrap();
        let mut texts = Vec::new();
        for name in ["a", "deeper/b"] {
            let checkout = scratch.path().join(name);
            let ws = checkout.join("engine");
            std::fs::create_dir_all(&ws).unwrap();
            std::fs::write(ws.join("rust-toolchain.toml"), &toolchain).unwrap();
            std::fs::write(ws.join("Cargo.lock"), "lock").unwrap();
            texts.push(KeyInputs::gather(&ws, &checkout).unwrap().text());
        }
        assert_eq!(texts[0], texts[1]);
        assert!(
            texts[0].contains("file <checkout>/engine/rust-toolchain.toml "),
            "{}",
            texts[0]
        );
    }

    #[test]
    fn a_miss_names_the_lines_that_differ() {
        let ours = inputs().text();
        let mut other = inputs();
        other.env.insert("CARGO_INCREMENTAL".into(), "1".into());
        let (mine, theirs) = differing_lines(&ours, &other.text());
        assert_eq!(mine, ["env CARGO_INCREMENTAL=0"]);
        assert_eq!(theirs, ["env CARGO_INCREMENTAL=1"]);
    }
}
