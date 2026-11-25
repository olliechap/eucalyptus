//! The dedicated server's anti-cheat launch IO (PKG-13; anti-cheat spec, Integrity).
//!
//! A server image carries one build manifest per accepted client platform package, as
//! `<id>.ron` in [`ACCEPTED_MANIFESTS_DIR`], and names that folder in its environment as
//! [`ACCEPTED_MANIFESTS_ENV`]. [`accepted_for_launch`] reads them before the server listens.
//!
//! It fails closed. When the policy requires integrity, the launch is refused, naming the
//! variable, the folder or the file, if the variable is unset or empty, the path is not
//! absolute, the folder is missing or unreadable, it holds no manifest, or a file in it is not a
//! `.ron` file, is malformed, or repeats another's manifest. There is no default path to fall
//! back to. When integrity is not required nothing is read and the set is empty.
//!
//! `euc_anticheat` defines the names and parses the files ([`AcceptedManifests::from_ron_files`])
//! without IO; this crate is the IO. Side `server`: no client links it.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

pub use euc_anticheat::integrity::{
    AcceptedError, AcceptedManifests, IntegrityPolicy, ACCEPTED_MANIFESTS_DIR,
    ACCEPTED_MANIFESTS_ENV,
};

/// The largest accepted manifest file read. A manifest lists an executable and its modules; one
/// this large is not one packaging wrote.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Why a server could not read its accepted manifests. The launch stops before it listens.
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error(
        "{ACCEPTED_MANIFESTS_ENV} is not set: a server that requires integrity reads its \
         accepted manifests from the folder it names (the server image sets it to \
         {ACCEPTED_MANIFESTS_DIR})"
    )]
    Unset,
    #[error("{ACCEPTED_MANIFESTS_ENV} is {0:?}, which is not an absolute path")]
    NotAbsolute(PathBuf),
    #[error("cannot read the accepted manifests at {path}: {source}")]
    Unreadable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "{0} is not an accepted manifest: the folder holds only <id>.ron files, which packaging \
         writes"
    )]
    Stray(PathBuf),
    #[error("{path} is larger than {MAX_MANIFEST_BYTES} bytes")]
    TooLarge { path: PathBuf },
    #[error("{path} is not UTF-8")]
    NotUtf8 { path: PathBuf },
    #[error("the accepted manifests in {dir}: {source}")]
    Accepted {
        dir: PathBuf,
        #[source]
        source: AcceptedError,
    },
}

/// The accepted manifests for this launch, from the folder [`ACCEPTED_MANIFESTS_ENV`] names
/// ([`accepted_from`] with this process's environment).
pub fn accepted_for_launch(policy: &IntegrityPolicy) -> Result<AcceptedManifests, LaunchError> {
    accepted_from(policy, std::env::var_os(ACCEPTED_MANIFESTS_ENV))
}

/// The accepted manifests for a launch whose [`ACCEPTED_MANIFESTS_ENV`] is `value`.
///
/// - Integrity not required: nothing is read; the set is empty.
/// - A dev server (`accept_dev`, `tools` builds only) with the variable unset: the set is empty,
///   and only dev attestations pass. A set variable is read as below.
/// - Otherwise the variable must name an absolute folder, which [`read_accepted_dir`] reads.
pub fn accepted_from(
    policy: &IntegrityPolicy,
    value: Option<OsString>,
) -> Result<AcceptedManifests, LaunchError> {
    if !policy.required {
        return Ok(AcceptedManifests::new());
    }
    let value = value.filter(|value| !value.is_empty());
    let Some(value) = value else {
        #[cfg(feature = "tools")]
        if policy.accept_dev {
            return Ok(AcceptedManifests::new());
        }
        return Err(LaunchError::Unset);
    };
    let dir = PathBuf::from(value);
    if !dir.is_absolute() {
        return Err(LaunchError::NotAbsolute(dir));
    }
    read_accepted_dir(&dir)
}

/// Every manifest in `dir`, each a `.ron` file directly inside it. Anything else in the folder
/// (another file, a folder, a name that is not UTF-8) is refused, not skipped: only packaging
/// writes there. An empty folder, a malformed file or two files holding one manifest are
/// refused by [`AcceptedManifests::from_ron_files`], which names the file.
pub fn read_accepted_dir(dir: &Path) -> Result<AcceptedManifests, LaunchError> {
    let unreadable = |path: &Path| {
        let path = path.to_path_buf();
        move |source| LaunchError::Unreadable { path, source }
    };
    let entries = std::fs::read_dir(dir).map_err(unreadable(dir))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(unreadable(dir))?;
        let path = entry.path();
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| LaunchError::Stray(path.clone()))?;
        let metadata = std::fs::metadata(&path).map_err(unreadable(&path))?;
        if !metadata.is_file() || !name.ends_with(".ron") || name == ".ron" {
            return Err(LaunchError::Stray(path));
        }
        if metadata.len() > MAX_MANIFEST_BYTES {
            return Err(LaunchError::TooLarge { path });
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|file| file.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut bytes))
            .map_err(unreadable(&path))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(LaunchError::TooLarge { path });
        }
        let text = String::from_utf8(bytes).map_err(|_| LaunchError::NotUtf8 { path })?;
        files.push((name, text));
    }
    AcceptedManifests::from_ron_files(files).map_err(|source| LaunchError::Accepted {
        dir: dir.to_path_buf(),
        source,
    })
}
