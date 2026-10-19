//! Checking a signed package before it runs. Fails closed: a bad signature, a manifest whose
//! hash does not match its bytes, or any file whose size or hash differs stops the check.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::sign::{verify_signature, KeyKind, PublicKey};
use crate::{PackageError, PackageManifest, MANIFEST_FILE, SIGNATURE_FILE};

/// What verification accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifyPolicy {
    /// Accept a package signed with a dev key. Never for a shipping manifest.
    pub allow_dev_keys: bool,
    /// Accept files the manifest does not list, such as logs a store wrote into the install.
    pub allow_extra_files: bool,
}

impl VerifyPolicy {
    /// Release keys only, and nothing beside the listed files.
    pub const STRICT: Self = Self {
        allow_dev_keys: false,
        allow_extra_files: false,
    };
    /// Dev keys allowed (for non-shipping packages), nothing extra.
    pub const DEV: Self = Self {
        allow_dev_keys: true,
        allow_extra_files: false,
    };
}

/// A package that passed verification.
#[derive(Clone, Debug)]
pub struct VerifiedPackage {
    pub manifest: PackageManifest,
    /// The trusted key that signed it.
    pub key: PublicKey,
}

/// Checks the signature, then the manifest hash, then the key policy. Shared by installs and
/// archives.
pub(crate) fn verify_manifest(
    manifest_bytes: &[u8],
    signature_bytes: &[u8],
    trusted: &[PublicKey],
    policy: VerifyPolicy,
) -> Result<VerifiedPackage, PackageError> {
    let key = verify_signature(manifest_bytes, signature_bytes, trusted)?;
    let manifest = PackageManifest::from_bytes(manifest_bytes)?;
    if key.kind == KeyKind::Dev && (manifest.shipping || !policy.allow_dev_keys) {
        return Err(PackageError::BadSignature(format!(
            "{SIGNATURE_FILE}: dev key {} is not accepted here",
            key.key_id()
        )));
    }
    Ok(VerifiedPackage { manifest, key })
}

/// Verifies an installed (unpacked) package at `root`: the signature with a trusted key, the
/// manifest hash, and the size and blake3 hash of every listed file.
pub fn verify_install(
    root: &Path,
    trusted: &[PublicKey],
    policy: VerifyPolicy,
) -> Result<VerifiedPackage, PackageError> {
    let read = |name: &str| {
        let path = root.join(name);
        std::fs::read(&path).map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => PackageError::MissingFile(name.to_string()),
            _ => PackageError::io(&path, err),
        })
    };
    let verified = verify_manifest(
        &read(MANIFEST_FILE)?,
        &read(SIGNATURE_FILE)?,
        trusted,
        policy,
    )?;
    for file in &verified.manifest.files {
        let path = root.join(&file.path);
        if !path.is_file() {
            return Err(PackageError::MissingFile(file.path.clone()));
        }
        let (hash, size) = crate::Digest::of_file(&path)?;
        if hash != file.hash || size != file.size {
            return Err(PackageError::FileMismatch(file.path.clone()));
        }
    }
    if !policy.allow_extra_files {
        let listed: BTreeSet<&str> = verified
            .manifest
            .files
            .iter()
            .map(|file| file.path.as_str())
            .chain([MANIFEST_FILE, SIGNATURE_FILE])
            .collect();
        for found in files_under(root)? {
            if !listed.contains(found.as_str()) {
                return Err(PackageError::UnexpectedFile(found));
            }
        }
    }
    Ok(verified)
}

/// The package root above an installed executable: the nearest folder, up to four levels up,
/// that holds `manifest.mpman`. On macOS the binary sits in `<Game>.app/Contents/MacOS/`.
pub fn install_root(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .skip(1)
        .take(4)
        .find(|dir| dir.join(MANIFEST_FILE).is_file())
        .map(Path::to_path_buf)
}

/// Every file under `root` as a sorted `/`-separated relative path. Symlinks are reported as
/// files and not followed.
pub(crate) fn files_under(root: &Path) -> Result<Vec<String>, PackageError> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|err| PackageError::io(&dir, err))?;
        for entry in entries {
            let entry = entry.map_err(|err| PackageError::io(&dir, err))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let kind = entry
                .file_type()
                .map_err(|err| PackageError::io(&entry.path(), err))?;
            if kind.is_dir() {
                stack.push((entry.path(), rel));
            } else {
                out.push(rel);
            }
        }
    }
    out.sort();
    Ok(out)
}
