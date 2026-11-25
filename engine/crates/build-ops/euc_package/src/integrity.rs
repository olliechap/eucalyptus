//! The client's build manifest for anti-cheat, and the server image's accepted set (PKG-13).
//!
//! [`build_manifest`] derives a client platform package's `BuildManifest` from its signed
//! `PackageManifest`: the executable (`FileRole::Executable`) and every `FileRole::Runtime` file
//! that is a native object by its first bytes (ELF, PE, Mach-O or a fat Mach-O), by package path,
//! with the file digests the manifest already holds. Choosing modules by content, not by
//! extension, catches `libfoo.so.1` and extensionless framework binaries; bundle files
//! (`FileRole::Bundle`) are left out. `pack` writes the result as `integrity.ron` beside the
//! signed manifest, unlisted.
//!
//! A server image accepts a client only through [`accepted_from_package`]: the client package
//! (an image folder or its `.zip`) is verified against the trusted keys, its manifest derived
//! again with the same function, and checked byte for byte against the package's own
//! `integrity.ron`. [`accepted_unsigned`] reads a loose manifest for development; the image's
//! labels record that it was used (rulings: reviews/p4m-b6a-plan-ruling.md, PKG-13 addendum).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use euc_anticheat::integrity::{BuildDigest, BuildManifest};

use crate::archive::extract_archive;
use crate::sign::{KeyKind, PublicKey};
use crate::{
    verify_install, FileRole, PackageError, PackageManifest, VerifyPolicy, INTEGRITY_FILE,
};

/// The bytes [`is_native_object`] looks at.
pub const MAGIC_LEN: usize = 8;

/// Whether `head`, a file's first bytes, starts a native object: ELF, PE (`MZ`), thin Mach-O in
/// either byte order, or a fat Mach-O (32 or 64-bit). `0xCAFEBABE` is also a Java class file's
/// magic; a fat binary's next word is its architecture count, small, where a class file's is its
/// version, 45 or more.
pub fn is_native_object(head: &[u8]) -> bool {
    let Some(magic) = head.get(..4) else {
        return head.starts_with(b"MZ");
    };
    match magic {
        [0x7f, b'E', b'L', b'F'] => true,
        [0xfe, 0xed, 0xfa, 0xce | 0xcf] | [0xce | 0xcf, 0xfa, 0xed, 0xfe] => true,
        [0xca, 0xfe, 0xba, 0xbe] => head
            .get(4..8)
            .is_some_and(|n| u32::from_be_bytes([n[0], n[1], n[2], n[3]]) < 45),
        [0xca, 0xfe, 0xba, 0xbf] | [0xbe, 0xba, 0xfe, 0xca] => true,
        _ => magic.starts_with(b"MZ"),
    }
}

/// The client's build manifest from its package manifest. `head` reads a listed file's first
/// [`MAGIC_LEN`] bytes (fewer for a shorter file) by package path. Refuses a package without
/// exactly one executable.
pub fn build_manifest(
    manifest: &PackageManifest,
    mut head: impl FnMut(&str) -> Result<Vec<u8>, PackageError>,
) -> Result<BuildManifest, PackageError> {
    let mut executables = manifest
        .files
        .iter()
        .filter(|file| file.role == FileRole::Executable);
    let (Some(executable), None) = (executables.next(), executables.next()) else {
        return Err(PackageError::Invalid(
            "the client's integrity manifest needs exactly one executable in the package".into(),
        ));
    };
    let mut modules = Vec::new();
    for file in &manifest.files {
        if file.role == FileRole::Runtime && is_native_object(&head(&file.path)?) {
            modules.push((file.path.clone(), BuildDigest(file.hash.0)));
        }
    }
    modules.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    BuildManifest::new(
        manifest.build_id.to_hex(),
        (executable.path.clone(), BuildDigest(executable.hash.0)),
        modules,
    )
    .map_err(|err| PackageError::Invalid(format!("{INTEGRITY_FILE}: {err}")))
}

/// [`build_manifest`] over the files of an image folder.
pub fn build_manifest_in(
    image: &Path,
    manifest: &PackageManifest,
) -> Result<BuildManifest, PackageError> {
    build_manifest(manifest, |rel| read_head(&image.join(rel)))
}

/// `integrity.ron`'s text for `manifest`.
pub fn integrity_text(manifest: &BuildManifest) -> Result<String, PackageError> {
    manifest
        .to_ron()
        .map_err(|err| PackageError::Invalid(format!("{INTEGRITY_FILE}: {err}")))
}

fn read_head(path: &Path) -> Result<Vec<u8>, PackageError> {
    let mut head = Vec::with_capacity(MAGIC_LEN);
    std::fs::File::open(path)
        .and_then(|file| file.take(MAGIC_LEN as u64).read_to_end(&mut head))
        .map_err(|err| PackageError::io(path, err))?;
    Ok(head)
}

/// A client build a server image accepts, and whether a dev key signed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcceptedClient {
    pub manifest: BuildManifest,
    /// Signed with a dev key (accepted only under `VerifyPolicy::DEV`, the CLI's `--dev`); the
    /// image records it (`org.eucalyptus.accepted-dev`).
    pub dev_key: bool,
}

/// A client package a server image accepts: verified against `trusted` under `policy`, its
/// build manifest derived with [`build_manifest`], and that manifest's text equal byte for byte
/// to the package's `integrity.ron`. `package` is an image folder or a `.zip` archive of one.
pub fn accepted_from_package(
    package: &Path,
    trusted: &[PublicKey],
    policy: VerifyPolicy,
) -> Result<AcceptedClient, PackageError> {
    if package.is_dir() {
        return accepted_from_folder(package, trusted, policy);
    }
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let scratch = std::env::temp_dir().join(format!(
        "euc-package-accepted-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    let result = extract_archive(package, &scratch, trusted, policy)
        .and_then(|_| accepted_from_folder(&scratch, trusted, policy));
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn accepted_from_folder(
    root: &Path,
    trusted: &[PublicKey],
    policy: VerifyPolicy,
) -> Result<AcceptedClient, PackageError> {
    let verified = verify_install(root, trusted, policy)?;
    let derived = build_manifest_in(root, &verified.manifest)?;
    let path = root.join(INTEGRITY_FILE);
    let carried = std::fs::read(&path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => PackageError::MissingFile(INTEGRITY_FILE.into()),
        _ => PackageError::io(&path, err),
    })?;
    if carried != integrity_text(&derived)?.as_bytes() {
        return Err(PackageError::FileMismatch(format!(
            "{INTEGRITY_FILE} (it is not the manifest the signed package gives)"
        )));
    }
    Ok(AcceptedClient {
        manifest: derived,
        dev_key: verified.key.kind == KeyKind::Dev,
    })
}

/// A loose build manifest, for development only: nothing vouches for it, so a server image
/// built with one records `org.eucalyptus.accepted-unsigned: true`.
pub fn accepted_unsigned(path: &Path) -> Result<BuildManifest, PackageError> {
    let text = std::fs::read_to_string(path).map_err(|err| PackageError::io(path, err))?;
    BuildManifest::from_ron(&text)
        .map_err(|err| PackageError::Invalid(format!("{}: {err}", path.display())))
}

/// Where a server image keeps an accepted manifest: `<ACCEPTED_MANIFESTS_DIR>/<id>.ron`, as a
/// path inside the image without the leading `/`.
pub fn accepted_path(manifest: &BuildManifest) -> PathBuf {
    let dir = euc_anticheat::integrity::ACCEPTED_MANIFESTS_DIR.trim_start_matches('/');
    Path::new(dir).join(format!("{}.ron", manifest.manifest_digest()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_objects_are_found_by_their_first_bytes() {
        for head in [
            &b"\x7fELF\x02\x01\x01\0"[..],
            b"MZ\x90\0",
            b"\xcf\xfa\xed\xfe\x07\0\0\x01",
            b"\xfe\xed\xfa\xce",
            b"\xca\xfe\xba\xbe\0\0\0\x02",
            b"\xca\xfe\xba\xbf\0\0\0\x02",
        ] {
            assert!(is_native_object(head), "{head:?}");
        }
        for head in [
            &b"\xca\xfe\xba\xbe\0\0\0\x34"[..], // a Java class file, version 52
            b"(version: 1)",
            b"\x7fEL",
            b"M",
            b"",
        ] {
            assert!(!is_native_object(head), "{head:?}");
        }
    }

    #[test]
    fn the_names_match_the_anticheat_crate() {
        assert_eq!(INTEGRITY_FILE, euc_anticheat::integrity::INTEGRITY_FILE);
        assert_eq!(
            format!("/{}/integrity", crate::server_image::SERVER_DIR),
            euc_anticheat::integrity::ACCEPTED_MANIFESTS_DIR
        );
    }
}
