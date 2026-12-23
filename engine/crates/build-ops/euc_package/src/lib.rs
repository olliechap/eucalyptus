//! Packaging and deployment (`euc_package`): signed package manifests, desktop archives with a
//! notices file, a FastCDC chunk store, PC store depot layouts, and the install-time PSO
//! warm-up bookkeeping.
//!
//! Without the `tools` feature this crate is the small part a game links: [`verify_install`]
//! checks a signed install, and [`warmup`] runs the PSO warm-up on first launch or after a
//! driver change. With `prewarm` it also runs that warm-up on the game's device in one call
//! (`prewarm::warm_pipelines`). With `tools` (the default) it is also the packer behind the
//! `euc-package` command: [`pack::Packager`], [`archive`], [`notices`], [`chunk`], [`store`]
//! and [`codesign`], patch planning ([`plan`]) and the delta applicator ([`apply`]), the
//! dedicated server's OCI image ([`server_image`]), a game's web release for a static host
//! ([`web`]), and the release checklist report ([`cert`]).
//!
//! Spec: `docs/game-engine/modules/build-ops/packaging-deployment.md`.

#![forbid(unsafe_code)]

pub mod content_key;
mod digest;
pub mod manifest;
pub mod sign;
pub mod target;
mod verify;
pub mod warmup;

#[cfg(feature = "tools")]
mod agent_surface;
#[cfg(feature = "tools")]
pub mod apply;
#[cfg(feature = "tools")]
pub mod archive;
#[cfg(feature = "tools")]
pub mod cert;
#[cfg(feature = "tools")]
pub mod chunk;
#[cfg(feature = "tools")]
pub mod codesign;
#[cfg(feature = "tools")]
pub mod elf;
#[cfg(feature = "tools")]
pub mod integrity;
#[cfg(feature = "tools")]
pub mod machine_paths;
#[cfg(feature = "tools")]
pub mod notices;
#[cfg(feature = "tools")]
pub mod pack;
#[cfg(feature = "tools")]
pub mod plan;
#[cfg(feature = "prewarm")]
pub mod prewarm;
#[cfg(feature = "tools")]
pub mod release_build;
#[cfg(feature = "tools")]
pub mod server_image;
#[cfg(feature = "tools")]
pub mod settings;
#[cfg(feature = "tools")]
pub mod store;
#[cfg(feature = "tools")]
pub mod symbols;
#[cfg(feature = "tools")]
mod tool;
#[cfg(feature = "tools")]
pub mod web;

#[cfg(feature = "tools")]
pub use agent_surface::{PackageSurface, PACKAGE_OUT_DIR};
pub use content_key::{content_key_value, parse_content_key, CONTENT_KEY_ENV, CONTENT_KEY_PREFIX};
pub use digest::Digest;
pub use manifest::{
    BuildId, ChunkParams, ChunkRef, FileRole, MpakEntry, MpakRoot, NoticesRef, PackageManifest,
    PackagedFile, PsoPayloadRef, SymbolsRecord, INTEGRITY_FILE, MANIFEST_FILE, MANIFEST_FORMAT,
    SIGNATURE_FILE,
};
pub use sign::{KeyKind, PublicKey};
pub use target::{Arch, PcOs, PcStore, PlatformTarget};
pub use verify::{install_root, installed_release, verify_install, VerifiedPackage, VerifyPolicy};

use std::path::Path;

/// Everything that can go wrong while packing, verifying or warming up. Content, files and
/// user input never panic; they return one of these.
#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error("manifest hash mismatch")]
    HashMismatch,
    #[error("signature verification failed for {0}")]
    BadSignature(String),
    #[error("{0}: size or hash differs from the manifest")]
    FileMismatch(String),
    #[error("{0} is missing from the package")]
    MissingFile(String),
    #[error("{0} is in the package but not in the manifest")]
    UnexpectedFile(String),
    #[error("a dev signing key cannot sign a shipping package")]
    DevKeyForShipping,
    #[error(
        "{0} is inside the project; signing keys and store credentials never live in the repo"
    )]
    SecretInRepo(String),
    #[error("bad package path {0:?}")]
    BadPath(String),
    #[error("notices: {0}")]
    Notices(String),
    #[error("chunk {0} is missing or corrupt")]
    Chunk(String),
    #[error("PSO warm-up: {0}")]
    Warmup(String),
    #[error("{tool}: {message}")]
    Tool { tool: String, message: String },
    #[error("{path}: {message}")]
    Io { path: String, message: String },
    #[error("certification incomplete: {0} open items")]
    CertBlocked(u32),
    #[error("{what}: {message}")]
    Format { what: String, message: String },
    #[error("{0}")]
    Invalid(String),
}

impl PackageError {
    pub(crate) fn io(path: &Path, err: std::io::Error) -> Self {
        Self::Io {
            path: path.display().to_string(),
            message: err.to_string(),
        }
    }

    pub(crate) fn format(what: impl Into<String>, message: impl ToString) -> Self {
        Self::Format {
            what: what.into(),
            message: message.to_string(),
        }
    }
}

/// `path` with `suffix` added to its file name: `out/game.zip` and `.part` give
/// `out/game.zip.part`.
pub(crate) fn sibling(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    std::path::PathBuf::from(name)
}

/// Writes `bytes` to `path` through a sibling temporary file and a rename, so a reader never
/// sees half a file.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), PackageError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
    }
    // Unique per call: two workers may write the same content-addressed chunk at once.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = sibling(path, &format!(".tmp-{}-{n}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|err| PackageError::io(&tmp, err))?;
    std::fs::rename(&tmp, path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        PackageError::io(path, err)
    })
}
