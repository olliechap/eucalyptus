//! Client build integrity (`euc_anticheat_integrity`, L4, client): the [`IntegrityProvider`]
//! trait, [`DevNull`] and [`SignedBuild`] (anti-cheat spec, Integrity; ACHT-06).
//!
//! [`SignedBuild`] hashes the running executable and the native modules a build manifest lists,
//! and attests those digests; the server's `euc_anticheat::integrity::IntegrityMonitor` compares
//! them with the manifests it accepts. This catches a build that was not built to lie: a patched
//! executable, a listed module replaced or missing, a stale or mixed install. It does **not** see
//! files the manifest does not list, so a library dropped beside the game and loaded by the OS is
//! not detected, and it does not stop a client written to send the genuine digest. A heartbeat
//! only shows that the provider is still running; version 1 re-checks nothing on a heartbeat.
//! The attestation carries no signature and no nonce: "signed" means a release-signed package.
//!
//! No path leaves the client. [`IntegrityError`] may name a file for the local log; the
//! attestation and heartbeat carry only digests and a stamp.
//!
//! The owner holds the provider: there is no global registry. Hashing is blocking file IO, so
//! the owner runs [`SignedBuild::from_files`] once on a background job and keeps the result;
//! [`IntegrityProvider::attest`] then only returns the cached digests. No vendor SDK is linked
//! and there is no `VendorPlugin` (anti-cheat spec, AC-D5: a later task with a person's review).
//! The crate is `side = "client"`, so no dedicated-server build links it.
//!
//! On the wire (ACHT-10), [`IntegrityClientPlugin`] holds the provider, hashes a
//! [`SignedBuild`] on a background job at app start, attests once after replication's `Hello`
//! passes and heartbeats at the interval the server sends.

mod plugin;

pub use plugin::{
    IntegrityClient, IntegrityClientCounts, IntegrityClientPlugin, IntegrityPluginError,
    ProviderSource, HEARTBEAT_S_RANGE, INTEGRITY_CLIENT_PLUGIN,
};

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use euc_anticheat::integrity::{
    module_set_digest, Attestation, BuildDigest, BuildManifest, Heartbeat, IntegrityStamp,
    ManifestError, INTEGRITY_FILE,
};

/// Why the client could not attest. Its paths are for the local log only; they never go on the
/// wire.
#[derive(Debug, thiserror::Error)]
pub enum IntegrityError {
    /// The running executable could not be found or read. The owner then sends nothing, which
    /// the server reports as not attested.
    #[error("cannot hash the executable {path}: {source}")]
    Executable {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// [`manifest_from_files`] could not read a file.
    #[error("cannot hash {path}: {source}")]
    File {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// [`manifest_from_files`] built a manifest that does not check.
    #[error(transparent)]
    Manifest(#[from] ManifestError),
}

/// A client's build check (anti-cheat spec, API sketch, with the 2026-11-02 Resolution: digests
/// are [`BuildDigest`]s, `heartbeat` returns the next [`Heartbeat`], and the owner holds the
/// provider).
pub trait IntegrityProvider: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    /// What the client sends once, after replication's `Hello` passes.
    fn attest(&self) -> Attestation;
    /// The next heartbeat; `seq` starts at 1 and increases on every call.
    fn heartbeat(&self) -> Heartbeat;
    /// The module-set digest this provider attests.
    fn module_digest(&self) -> BuildDigest;
}

/// The heartbeat counter both providers share: 1, 2, 3, … and it saturates rather than wrap.
#[derive(Debug, Default)]
struct Beats(AtomicU32);

impl Beats {
    fn next(&self) -> Heartbeat {
        let prev = self
            .0
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_add(1))
            })
            .unwrap_or(u32::MAX);
        Heartbeat {
            seq: prev.saturating_add(1),
        }
    }
}

/// Editor, PIE and dev builds: checks nothing and attests [`IntegrityStamp::Dev`] with zero
/// digests. Only a server built with `euc_anticheat`'s `tools` feature, and told to, accepts it;
/// a shipping server refuses it (and disconnects it when integrity is required).
#[derive(Debug, Default)]
pub struct DevNull {
    beats: Beats,
}

impl DevNull {
    pub fn new() -> Self {
        Self::default()
    }
}

impl IntegrityProvider for DevNull {
    fn name(&self) -> &'static str {
        "dev_null"
    }

    fn attest(&self) -> Attestation {
        Attestation {
            stamp: IntegrityStamp::Dev,
            manifest: BuildDigest::MISSING,
            executable: BuildDigest::MISSING,
            modules: BuildDigest::MISSING,
        }
    }

    fn heartbeat(&self) -> Heartbeat {
        self.beats.next()
    }

    fn module_digest(&self) -> BuildDigest {
        BuildDigest::MISSING
    }
}

/// A shipping client's provider: the digests of the running executable and of the manifest's
/// modules as found on disk, hashed once.
#[derive(Debug)]
pub struct SignedBuild {
    attestation: Attestation,
    /// Modules the manifest lists that could not be read; for the local log.
    missing: Vec<String>,
    beats: Beats,
}

impl SignedBuild {
    /// Hashes `exe`, the running executable (not the manifest's path, so a patched binary run
    /// from elsewhere is still hashed), and each module the manifest lists, opened by its name
    /// relative to `root`, the package root. A listed module that is missing or unreadable folds
    /// [`BuildDigest::MISSING`] into the module set, so the attestation mismatches instead of
    /// failing. Only an unreadable executable is an error.
    ///
    /// Blocking file IO: run it on a background job.
    pub fn from_files(
        exe: &Path,
        root: &Path,
        manifest: &BuildManifest,
    ) -> Result<Self, IntegrityError> {
        let executable = digest_file(exe).map_err(|source| IntegrityError::Executable {
            path: exe.to_path_buf(),
            source,
        })?;
        let mut missing = Vec::new();
        let modules: Vec<(String, BuildDigest)> = manifest
            .modules
            .iter()
            .map(|(name, _)| {
                let digest = digest_file(&package_path(root, name)).unwrap_or_else(|_| {
                    missing.push(name.clone());
                    BuildDigest::MISSING
                });
                (name.clone(), digest)
            })
            .collect();
        Ok(Self {
            attestation: Attestation {
                stamp: IntegrityStamp::Signed,
                manifest: manifest.manifest_digest(),
                executable,
                modules: module_set_digest(&modules),
            },
            missing,
            beats: Beats::default(),
        })
    }

    /// [`SignedBuild::from_files`] with `std::env::current_exe()` as the executable.
    pub fn from_current_exe(root: &Path, manifest: &BuildManifest) -> Result<Self, IntegrityError> {
        let exe = std::env::current_exe().map_err(|source| IntegrityError::Executable {
            path: PathBuf::new(),
            source,
        })?;
        Self::from_files(&exe, root, manifest)
    }

    /// The listed modules that could not be read, by manifest name, for the local log (and a
    /// "verify your install" message). Never sent.
    pub fn missing_modules(&self) -> &[String] {
        &self.missing
    }
}

impl IntegrityProvider for SignedBuild {
    fn name(&self) -> &'static str {
        "signed_build"
    }

    fn attest(&self) -> Attestation {
        self.attestation
    }

    fn heartbeat(&self) -> Heartbeat {
        self.beats.next()
    }

    fn module_digest(&self) -> BuildDigest {
        self.attestation.modules
    }
}

/// A test and dev helper: the manifest of the files under `root`, named by their root-relative
/// `/` paths. `modules` may come in any order; they are sorted by name bytes. Shipping manifests
/// come from packaging, derived from the signed package manifest, not from this.
pub fn manifest_from_files(
    root: &Path,
    exe_rel: &str,
    modules: &[&str],
    build_id: &str,
) -> Result<BuildManifest, IntegrityError> {
    let hash = |name: &str| {
        let path = package_path(root, name);
        digest_file(&path)
            .map(|digest| (name.to_owned(), digest))
            .map_err(|source| IntegrityError::File { path, source })
    };
    let executable = hash(exe_rel)?;
    let mut listed = modules
        .iter()
        .map(|name| hash(name))
        .collect::<Result<Vec<_>, _>>()?;
    listed.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    Ok(BuildManifest::new(build_id, executable, listed)?)
}

/// The build manifest a packed client carries: [`INTEGRITY_FILE`] at the package root, which
/// packaging writes beside the signed manifest (PKG-13). It is not signed: a tampered copy only
/// makes this client's attestation fail, since the server compares against the manifests in its
/// own image.
///
/// Blocking file IO: run it on a background job.
pub fn read_package_manifest(root: &Path) -> Result<BuildManifest, IntegrityError> {
    let path = root.join(INTEGRITY_FILE);
    let text = std::fs::read_to_string(&path).map_err(|source| IntegrityError::File {
        path: path.clone(),
        source,
    })?;
    Ok(BuildManifest::from_ron(&text)?)
}

/// `root` joined with a `/`-separated package name.
fn package_path(root: &Path, name: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for component in name.split('/') {
        path.push(component);
    }
    path
}

/// blake3 of the file's raw bytes, streamed. `io::copy` retries an interrupted read, so a
/// spurious `EINTR` is not a false mismatch.
fn digest_file(path: &Path) -> io::Result<BuildDigest> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    io::copy(&mut file, &mut hasher)?;
    Ok(BuildDigest(*hasher.finalize().as_bytes()))
}
