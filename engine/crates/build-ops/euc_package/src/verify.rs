//! Checking a signed package before it runs. Fails closed: a bad signature, a manifest whose
//! hash does not match its bytes, or any file whose size or hash differs stops the check.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::sign::{verify_signature, KeyKind, PublicKey};
use crate::{
    BuildId, PackageError, PackageManifest, INTEGRITY_FILE, MANIFEST_FILE, SIGNATURE_FILE,
};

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
        let mpak = verified
            .manifest
            .mpak_roots
            .iter()
            .find(|mpak| mpak.path == file.path);
        if let Some(mpak) = mpak {
            verify_mpak(&path, file, mpak, &verified.key)?;
            continue;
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
            .chain([MANIFEST_FILE, SIGNATURE_FILE, INTEGRITY_FILE])
            .collect();
        for found in files_under(root)? {
            if !listed.contains(found.as_str()) {
                return Err(PackageError::UnexpectedFile(found));
            }
        }
    }
    Ok(verified)
}

/// Checks a `.mpak` through its Merkle root rather than rehashing the file: its size, the root in
/// its header against the manifest's, every block against its hash and the root, and, when it is
/// signed, its signature with the key that signed the manifest.
fn verify_mpak(
    path: &Path,
    file: &crate::PackagedFile,
    mpak: &crate::MpakRoot,
    key: &PublicKey,
) -> Result<(), PackageError> {
    let mismatch = || PackageError::FileMismatch(file.path.clone());
    let size = std::fs::metadata(path)
        .map_err(|err| PackageError::io(path, err))?
        .len();
    if size != file.size {
        return Err(mismatch());
    }
    let reader =
        euc_io::PackageReader::open(path, euc_io::VerifyMode::Always).map_err(|_| mismatch())?;
    let header = reader.header();
    let signed = header.flags & euc_io::package::FLAG_SIGNED != 0;
    if header.merkle_root != mpak.root.0 || signed != mpak.signed {
        return Err(mismatch());
    }
    if !reader.verify_all().map_err(|_| mismatch())?.ok() {
        return Err(mismatch());
    }
    if signed {
        let key = euc_io::VerifyingKey::from_bytes(*key.as_bytes())
            .map_err(|err| PackageError::BadSignature(format!("{}: {err}", file.path)))?;
        euc_io::verify_package_signature(&reader, &key)
            .map_err(|err| PackageError::BadSignature(err.to_string()))?;
    }
    Ok(())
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

/// The release id of the installed package that holds `executable` (PKG-14): the `build_id`
/// of the manifest in its [`install_root`]. `Ok(None)` when no manifest is found, as for a
/// development run from cargo, which reports `euc_diagnostics::DEV_RELEASE`. The manifest's
/// hash is checked, so a damaged one is an error rather than a wrong id; its signature and
/// payload are [`verify_install`]'s.
pub fn installed_release(executable: &Path) -> Result<Option<BuildId>, PackageError> {
    let Some(root) = install_root(executable) else {
        return Ok(None);
    };
    let path = root.join(MANIFEST_FILE);
    let bytes = std::fs::read(&path).map_err(|err| PackageError::io(&path, err))?;
    Ok(Some(PackageManifest::from_bytes(&bytes)?.build_id))
}

/// Every file under `root` as a sorted `/`-separated relative path. Links to files are reported
/// as files and not walked into, links to folders are refused by name (PKG-22), and a link whose
/// target is not under `root` is refused (PKG-21):
/// a packer that copies or reads what this lists never reaches a file outside the folder.
pub(crate) fn files_under(root: &Path) -> Result<Vec<String>, PackageError> {
    let mut real_root: Option<PathBuf> = None;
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
                continue;
            }
            if kind.is_symlink() {
                let real_root = match &real_root {
                    Some(real) => real,
                    None => real_root.insert(
                        root.canonicalize()
                            .map_err(|err| PackageError::io(root, err))?,
                    ),
                };
                let inside = entry
                    .path()
                    .canonicalize()
                    .is_ok_and(|target| target.starts_with(real_root.as_path()));
                if !inside {
                    return Err(PackageError::Invalid(format!(
                        "{rel} in {} is a link to somewhere outside it",
                        root.display()
                    )));
                }
                // A link to a folder inside the root would be listed as one file and fail to
                // copy; packages hold files, so it is refused by name (PKG-22).
                if entry.path().is_dir() {
                    return Err(PackageError::Invalid(format!(
                        "{rel} in {} is a link to a folder; replace it with the folder itself",
                        root.display()
                    )));
                }
            }
            out.push(rel);
        }
    }
    out.sort();
    Ok(out)
}
