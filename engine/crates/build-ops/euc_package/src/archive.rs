//! Desktop sideload archives: one zip per platform, the same bytes for the same inputs.
//!
//! Every entry sits under one folder, `<product>-<version>-<os>-<arch>/`, in path order, with
//! the 1980-01-01 timestamp, Unix permissions (0755 for executables, 0644 otherwise) and no
//! extra fields. `.mpak` packages are stored, not compressed again: their payloads are already
//! cooked and content-defined chunk reuse depends on their bytes.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System, ZipArchive, ZipWriter};

use crate::manifest::check_rel_path;
use crate::sign::PublicKey;
use crate::verify::verify_manifest;
use crate::{
    Digest, FileRole, PackageError, PackageManifest, VerifiedPackage, VerifyPolicy, INTEGRITY_FILE,
    MANIFEST_FILE, SIGNATURE_FILE,
};

/// The most of an archive's `integrity.ron` that is unpacked; a manifest is a few kilobytes.
const MAX_INTEGRITY_BYTES: u64 = 1024 * 1024;

/// The folder every entry sits under, and the archive's file name without `.zip`.
pub fn archive_stem(manifest: &PackageManifest) -> String {
    format!(
        "{}-{}-{}",
        manifest.product,
        manifest.version,
        manifest.target.tag()
    )
}

/// What [`write_archive`] wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveSummary {
    pub path: PathBuf,
    pub entries: usize,
    pub bytes: u64,
    pub hash: Digest,
}

/// Writes the signed image at `image` (which holds `manifest.mpman` and `manifest.sig`) to
/// the zip at `out`. Only files the manifest lists go in.
pub fn write_archive(
    image: &Path,
    manifest: &PackageManifest,
    out: &Path,
) -> Result<ArchiveSummary, PackageError> {
    let stem = archive_stem(manifest);
    let mut entries: Vec<(&str, bool, CompressionMethod)> = manifest
        .files
        .iter()
        .map(|file| {
            let method = if file.role == FileRole::Package {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            (file.path.as_str(), file.executable, method)
        })
        .collect();
    entries.push((MANIFEST_FILE, false, CompressionMethod::Deflated));
    entries.push((SIGNATURE_FILE, false, CompressionMethod::Deflated));
    if image.join(INTEGRITY_FILE).is_file() {
        entries.push((INTEGRITY_FILE, false, CompressionMethod::Deflated));
    }
    entries.sort_by(|a, b| a.0.cmp(b.0));

    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
    }
    let tmp = crate::sibling(out, ".part");
    let result = (|| {
        let file = File::create(&tmp).map_err(|err| PackageError::io(&tmp, err))?;
        let mut zip = ZipWriter::new(BufWriter::new(file));
        let zip_err = |err: zip::result::ZipError| PackageError::format("zip", err);
        for (path, executable, method) in &entries {
            let source = image.join(path);
            let size = std::fs::metadata(&source)
                .map_err(|err| PackageError::io(&source, err))?
                .len();
            let level = (*method == CompressionMethod::Deflated).then_some(6);
            let options = SimpleFileOptions::default()
                .compression_method(*method)
                .compression_level(level)
                .last_modified_time(DateTime::default())
                .unix_permissions(if *executable { 0o755 } else { 0o644 })
                .system(System::Unix)
                .large_file(size >= u64::from(u32::MAX) / 2);
            zip.start_file(format!("{stem}/{path}"), options)
                .map_err(zip_err)?;
            let mut reader =
                BufReader::new(File::open(&source).map_err(|err| PackageError::io(&source, err))?);
            std::io::copy(&mut reader, &mut zip).map_err(|err| PackageError::io(&source, err))?;
        }
        let mut writer = zip.finish().map_err(zip_err)?;
        writer.flush().map_err(|err| PackageError::io(&tmp, err))?;
        drop(writer);
        std::fs::rename(&tmp, out).map_err(|err| PackageError::io(out, err))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    let (hash, bytes) = Digest::of_file(out)?;
    Ok(ArchiveSummary {
        path: out.to_path_buf(),
        entries: entries.len(),
        bytes,
        hash,
    })
}

/// Verifies a sideload archive without unpacking it: the signature with a trusted key, the
/// manifest hash, every entry's size and hash, Unix execute bits, and nothing extra inside.
pub fn verify_archive(
    path: &Path,
    trusted: &[PublicKey],
    policy: VerifyPolicy,
) -> Result<VerifiedPackage, PackageError> {
    check_archive(path, trusted, policy, None)
}

/// Verifies an archive, then unpacks its listed files into `dest`, which must not exist yet.
/// The result is an install that [`crate::verify_install`] accepts.
pub fn extract_archive(
    path: &Path,
    dest: &Path,
    trusted: &[PublicKey],
    policy: VerifyPolicy,
) -> Result<VerifiedPackage, PackageError> {
    if dest.exists() {
        return Err(PackageError::Invalid(format!(
            "{} already exists",
            dest.display()
        )));
    }
    let staging = crate::sibling(dest, ".unpacking");
    let _ = std::fs::remove_dir_all(&staging);
    let result = check_archive(path, trusted, policy, Some(&staging)).and_then(|verified| {
        std::fs::rename(&staging, dest).map_err(|err| PackageError::io(dest, err))?;
        Ok(verified)
    });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

fn check_archive(
    path: &Path,
    trusted: &[PublicKey],
    policy: VerifyPolicy,
    unpack: Option<&Path>,
) -> Result<VerifiedPackage, PackageError> {
    let file = File::open(path).map_err(|err| PackageError::io(path, err))?;
    let mut zip =
        ZipArchive::new(BufReader::new(file)).map_err(|err| PackageError::format("zip", err))?;
    let names: Vec<String> = (0..zip.len())
        .map(|index| {
            zip.name_for_index(index)
                .ok_or_else(|| PackageError::format("zip", "entry without a name"))?
                .map(|name| name.into_owned())
                .map_err(|err| PackageError::format("zip", err))
        })
        .collect::<Result<_, _>>()?;
    let mut unique = BTreeSet::new();
    if let Some(duplicate) = names.iter().find(|name| !unique.insert(name.as_str())) {
        return Err(PackageError::UnexpectedFile(format!(
            "{duplicate} (listed twice in the archive)"
        )));
    }
    let stem = names
        .iter()
        .find_map(|name| name.strip_suffix(&format!("/{MANIFEST_FILE}")))
        .filter(|stem| !stem.contains('/'))
        .ok_or(PackageError::MissingFile(MANIFEST_FILE.into()))?
        .to_string();
    let mut read = |name: &str, limit: u64| -> Result<Vec<u8>, PackageError> {
        let mut entry = zip
            .by_name(&format!("{stem}/{name}"))
            .map_err(|_| PackageError::MissingFile(name.to_string()))?;
        let mut bytes = Vec::new();
        entry
            .by_ref()
            .take(limit)
            .read_to_end(&mut bytes)
            .map_err(|err| PackageError::format("zip", err))?;
        Ok(bytes)
    };
    let manifest_bytes = read(MANIFEST_FILE, 256 * 1024 * 1024)?;
    let signature_bytes = read(SIGNATURE_FILE, 64 * 1024)?;
    let verified = verify_manifest(&manifest_bytes, &signature_bytes, trusted, policy)?;

    let mut seen = BTreeSet::new();
    for (index, name) in names.iter().enumerate() {
        let rel = name
            .strip_prefix(&format!("{stem}/"))
            .ok_or_else(|| PackageError::UnexpectedFile(name.clone()))?;
        if rel.ends_with('/') {
            continue;
        }
        check_rel_path(rel)?;
        if rel == MANIFEST_FILE || rel == SIGNATURE_FILE {
            if let Some(dest) = unpack {
                let bytes = if rel == MANIFEST_FILE {
                    &manifest_bytes
                } else {
                    &signature_bytes
                };
                crate::write_atomic(&dest.join(rel), bytes)?;
            }
            continue;
        }
        if rel == INTEGRITY_FILE {
            // The unlisted anti-cheat sidecar (PKG-13): not signed, so only carried over; a
            // server image checks it against the signed manifest before accepting it.
            if let Some(dest) = unpack {
                let mut bytes = Vec::new();
                zip.by_index(index)
                    .map_err(|err| PackageError::format("zip", err))?
                    .take(MAX_INTEGRITY_BYTES)
                    .read_to_end(&mut bytes)
                    .map_err(|err| PackageError::format("zip", err))?;
                crate::write_atomic(&dest.join(rel), &bytes)?;
            }
            continue;
        }
        let Some(listed) = verified.manifest.file(rel) else {
            return Err(PackageError::UnexpectedFile(rel.to_string()));
        };
        seen.insert(rel.to_string());
        let mut entry = zip
            .by_index(index)
            .map_err(|err| PackageError::format("zip", err))?;
        let mode = entry.unix_mode().unwrap_or(0);
        if listed.executable && mode & 0o111 == 0 {
            return Err(PackageError::FileMismatch(rel.to_string()));
        }
        let mut sink: Box<dyn Write> = match unpack {
            Some(dest) => {
                let target = dest.join(rel);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
                }
                Box::new(BufWriter::new(
                    File::create(&target).map_err(|err| PackageError::io(&target, err))?,
                ))
            }
            None => Box::new(std::io::sink()),
        };
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0u8; 256 * 1024];
        let mut size = 0u64;
        loop {
            let read = entry
                .read(&mut buf)
                .map_err(|_| PackageError::FileMismatch(rel.to_string()))?;
            if read == 0 {
                break;
            }
            size += read as u64;
            if size > listed.size {
                return Err(PackageError::FileMismatch(rel.to_string()));
            }
            hasher.update(&buf[..read]);
            sink.write_all(&buf[..read])
                .map_err(|err| PackageError::io(Path::new(rel), err))?;
        }
        sink.flush()
            .map_err(|err| PackageError::io(Path::new(rel), err))?;
        if size != listed.size || Digest(*hasher.finalize().as_bytes()) != listed.hash {
            return Err(PackageError::FileMismatch(rel.to_string()));
        }
        #[cfg(unix)]
        if let (Some(dest), true) = (unpack, listed.executable) {
            use std::os::unix::fs::PermissionsExt;
            let target = dest.join(rel);
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
                .map_err(|err| PackageError::io(&target, err))?;
        }
    }
    if let Some(missing) = verified
        .manifest
        .files
        .iter()
        .find(|file| !seen.contains(&file.path))
    {
        return Err(PackageError::MissingFile(missing.path.clone()));
    }
    Ok(verified)
}
