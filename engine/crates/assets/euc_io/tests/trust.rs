//! Which mount may answer once a signed package is mounted (IO-37): for what a verified package
//! holds, only a verified mount or, by an allowed id, a mod. Also what a refused package says.
//! Keys are made in the test from fixed seeds, never written to the repository.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use ed25519_dalek::Signer;
use euc_asset_db::AssetId;
use euc_io::package::{PackageHeader, HEADER_SIZE, MIN_RANGE_CHUNK};
use euc_io::ranged::{RangeFetcher, RangedBytes};
use euc_io::{
    priority, sign_package, IoError, IoSource, MemoryMount, MountId, MountKind, PackageAsset,
    PackageMount, PackageReader, PackageSigner, PackageWriter, SignatureFault, VerifyMode,
    VerifyingKey, Vfs,
};

struct TestKey(ed25519_dalek::SigningKey);

impl TestKey {
    fn new(seed: u8) -> Self {
        Self(ed25519_dalek::SigningKey::from_bytes(&[seed; 32]))
    }

    fn verifying(&self) -> VerifyingKey {
        VerifyingKey::from_bytes(self.public_key()).unwrap()
    }
}

impl PackageSigner for TestKey {
    fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

const HELD: AssetId = AssetId(1);
const LISTED: AssetId = AssetId(2);
const EXTRA: AssetId = AssetId(3);

/// A package file's bytes holding `assets`, each at its path, signed when `key` is given.
fn package(assets: &[(AssetId, &str, &[u8])], leaves: bool, key: Option<&TestKey>) -> Vec<u8> {
    let mut writer = PackageWriter::new(7, 0);
    writer.set_range_chunk(MIN_RANGE_CHUNK).unwrap();
    writer.set_block_leaves(leaves);
    for (id, path, bytes) in assets {
        writer
            .add(PackageAsset {
                id: *id,
                type_name: "euc.data".into(),
                path: Some((*path).into()),
                locality: 0,
                levels: vec![bytes.to_vec()],
            })
            .unwrap();
    }
    let bytes = writer.finish().unwrap();
    let Some(key) = key else {
        return bytes;
    };
    let path = scratch();
    std::fs::write(&path, bytes).unwrap();
    sign_package(&path, key).unwrap();
    let signed = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    signed
}

fn scratch() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("euc-io-trust-{}-{n}.mpak", std::process::id()))
}

fn mount_of(bytes: &[u8]) -> PackageMount {
    PackageMount::new(
        PackageReader::from_bytes("signed.mpak", bytes.to_vec(), VerifyMode::Never).unwrap(),
    )
}

/// The signed base package every test here mounts.
fn base(key: &TestKey) -> PackageMount {
    mount_of(&package(
        &[
            (HELD, "held.bin", b"signed held"),
            (LISTED, "listed.bin", b"signed listed"),
        ],
        true,
        Some(key),
    ))
}

/// A mount that would replace everything in the base package and adds an asset of its own.
fn intruder() -> MemoryMount {
    let mount = MemoryMount::new("intruder");
    for (id, path, bytes) in [
        (HELD, "held.bin", &b"forged held, longer"[..]),
        (LISTED, "listed.bin", b"forged listed, longer"),
        (EXTRA, "extra.bin", b"extra"),
    ] {
        mount.insert_asset(id, 0, bytes);
        mount.insert_asset(id, 1, bytes);
        mount.insert(path, bytes);
    }
    mount
}

/// Every way to read `id` and `path` from `vfs` gives `want`, from a mount `verified` or not.
fn answers(vfs: &Vfs, id: AssetId, path: &str, want: &[u8], verified: bool) {
    let len = want.len() as u64;
    let stored = |source: IoSource| vfs.read_stored(&source).unwrap().into_bytes().unwrap();
    // By id.
    assert_eq!(vfs.resolve(id).unwrap().verified, verified, "resolve {id}");
    assert_eq!(vfs.read_asset(id, 0).unwrap(), want, "read_asset {id}");
    assert_eq!(vfs.read_asset_range(id, 1, len - 1).unwrap(), want[1..]);
    assert_eq!(stored(IoSource::Asset { id, level: 0 }), want);
    let range = IoSource::AssetRange {
        id,
        offset: 2,
        len: 3,
    };
    assert_eq!(stored(range), want[2..5]);
    if verified {
        // The intruder's levels and sizes differ.
        assert_eq!(vfs.asset_levels(id), Some(vec![len]));
        let sizes = vfs.stored_sizes(&IoSource::Asset { id, level: 0 });
        assert_eq!(sizes.unwrap().1, len);
        assert!(vfs.read_asset(id, 1).is_err(), "no level from elsewhere");
    }
    // By path.
    let whole = |offset, len| IoSource::Path {
        path: path.into(),
        offset,
        len,
    };
    assert_eq!(vfs.read(path).unwrap(), want, "read {path}");
    assert_eq!(vfs.read_prefix(path, 4).unwrap(), want[..4]);
    assert_eq!(stored(whole(0, None)), want);
    assert_eq!(stored(whole(1, Some(3))), want[1..4]);
    if verified {
        assert_eq!(vfs.stored_sizes(&whole(0, None)).unwrap().1, len);
    }
}

/// The IO-37 shadow rule, C6 of IO-22: whatever its priority, and whether it was mounted before
/// or after, an unverified mount answers for nothing a verified package holds.
#[test]
fn an_unverified_mount_never_shadows_a_verified_package() {
    let key = TestKey::new(1);
    for at in [priority::PATCH, priority::BASE] {
        // Added after, with the resolutions cached before it came.
        let vfs = Vfs::new();
        vfs.mount_verified(base(&key), &key.verifying(), priority::BASE)
            .unwrap();
        answers(&vfs, HELD, "held.bin", b"signed held", true);
        vfs.mount(Box::new(intruder()), at);
        answers(&vfs, HELD, "held.bin", b"signed held", true);
        answers(&vfs, LISTED, "listed.bin", b"signed listed", true);
        // Added before, its own resolutions cached.
        let vfs = Vfs::new();
        vfs.mount(Box::new(intruder()), at);
        answers(&vfs, HELD, "held.bin", b"forged held, longer", false);
        vfs.mount_verified(base(&key), &key.verifying(), priority::BASE)
            .unwrap();
        answers(&vfs, HELD, "held.bin", b"signed held", true);
        answers(&vfs, LISTED, "listed.bin", b"signed listed", true);
        // An unverified package is no better than a file.
        let forged = package(&[(HELD, "held.bin", b"forged held")], true, None);
        vfs.mount(Box::new(mount_of(&forged)), at);
        answers(&vfs, HELD, "held.bin", b"signed held", true);
        let listed: Vec<(MountKind, bool)> = vfs
            .mounts()
            .into_iter()
            .map(|mount| (mount.kind, mount.verified))
            .collect();
        assert_eq!(listed.iter().filter(|(_, verified)| *verified).count(), 1);
        assert!(listed.contains(&(MountKind::Package, true)));
        assert!(listed.contains(&(MountKind::Package, false)));
    }
}

#[test]
fn an_unverified_mount_may_add_what_the_package_lacks() {
    let key = TestKey::new(2);
    let vfs = Vfs::new();
    vfs.mount_verified(base(&key), &key.verifying(), priority::BASE)
        .unwrap();
    vfs.mount(Box::new(intruder()), priority::DEV_LOOSE);
    answers(&vfs, EXTRA, "extra.bin", b"extra", false);
}

/// A mod is the one exception: it answers for the ids in its allow-list, above every unverified
/// mount, and for nothing by path.
#[test]
fn a_mod_shadows_a_verified_package_only_for_its_allowed_ids() {
    let key = TestKey::new(3);
    let vfs = Vfs::new();
    vfs.mount_verified(base(&key), &key.verifying(), priority::BASE)
        .unwrap();
    let modded = || {
        let modded = MemoryMount::new("mod");
        for id in [HELD, LISTED] {
            modded.insert_asset(id, 0, b"modded".to_vec());
        }
        modded.insert("listed.bin", b"modded");
        modded
    };
    let mounted = vfs.mount_mod(Box::new(modded()), &[LISTED]);
    // An unverified mount above the mod takes neither.
    vfs.mount(Box::new(intruder()), priority::PATCH);
    assert_eq!(vfs.read_asset(LISTED, 0).unwrap(), b"modded");
    assert_eq!(vfs.read_asset_range(LISTED, 0, 3).unwrap(), b"mod");
    let resolved = vfs.resolve(LISTED).unwrap();
    assert_eq!(
        (resolved.id, resolved.kind, resolved.verified),
        (mounted, MountKind::Mod, false)
    );
    assert_eq!(vfs.read("listed.bin").unwrap(), b"signed listed");
    answers(&vfs, HELD, "held.bin", b"signed held", true);
    // A mod mounted under the package stays under it.
    assert!(vfs.unmount(mounted));
    answers(&vfs, LISTED, "listed.bin", b"signed listed", true);
    vfs.mount_mod(Box::new(modded()), &[]);
    answers(&vfs, LISTED, "listed.bin", b"signed listed", true);
}

/// A mount that says it is a mod, or a package, is trusted as neither: only the call that made
/// it decides (C5).
#[test]
fn a_mounts_own_kind_is_no_claim_to_trust() {
    struct Claims(MemoryMount, MountKind);
    impl euc_io::MountSource for Claims {
        fn name(&self) -> &str {
            "claims"
        }
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>> {
            self.0.read(path)
        }
        fn contains_asset(&self, id: AssetId) -> bool {
            self.0.contains_asset(id)
        }
        fn read_asset(&self, id: AssetId, level: u8) -> Option<Result<Vec<u8>, IoError>> {
            self.0.read_asset(id, level)
        }
        fn kind(&self) -> MountKind {
            self.1
        }
    }
    let key = TestKey::new(3);
    for kind in [MountKind::Mod, MountKind::Package] {
        let vfs = Vfs::new();
        vfs.mount_verified(base(&key), &key.verifying(), priority::BASE)
            .unwrap();
        vfs.mount(Box::new(Claims(intruder(), kind)), priority::PATCH);
        answers(&vfs, HELD, "held.bin", b"signed held", true);
    }
}

#[test]
fn a_verified_patch_shadows_a_verified_base() {
    let key = TestKey::new(4);
    let vfs = Vfs::new();
    let patch = package(&[(HELD, "held.bin", b"patched")], true, Some(&key));
    vfs.mount_verified(base(&key), &key.verifying(), priority::BASE)
        .unwrap();
    vfs.mount_verified(mount_of(&patch), &key.verifying(), priority::PATCH)
        .unwrap();
    vfs.mount(Box::new(intruder()), priority::PATCH + 1);
    answers(&vfs, HELD, "held.bin", b"patched", true);
    answers(&vfs, LISTED, "listed.bin", b"signed listed", true);
}

/// With nothing verified in the stack the priorities decide, as before IO-37.
#[test]
fn without_a_verified_mount_priorities_are_unchanged() {
    let vfs = Vfs::new();
    let unsigned = package(&[(HELD, "held.bin", b"package")], true, None);
    let below: MountId = vfs.mount(Box::new(mount_of(&unsigned)), priority::BASE);
    answers(&vfs, HELD, "held.bin", b"package", false);
    let above = vfs.mount(Box::new(intruder()), priority::PATCH);
    answers(&vfs, HELD, "held.bin", b"forged held, longer", false);
    assert_eq!(vfs.resolve(HELD).unwrap().id, above);
    // At one priority the newer wins.
    assert!(vfs.unmount(above));
    let newer = vfs.mount(Box::new(intruder()), priority::BASE);
    assert_eq!(vfs.resolve(HELD).unwrap().id, newer);
    assert!(vfs.unmount(newer));
    assert_eq!(vfs.resolve(HELD).unwrap().id, below);
    assert!(vfs.mounts().iter().all(|mount| !mount.verified));
}

/// Nothing is fetched here: a refusal comes from the tables.
struct NoFetch;

impl RangeFetcher for NoFetch {
    fn fetch(&self, range: std::ops::Range<u64>) {
        panic!("{range:?} was fetched before the signature was checked");
    }
}

/// Each refusal, from a file, from memory and over HTTP, is `Untrusted` with the package, the
/// key's id and what is wrong, and mounts nothing.
#[test]
fn each_refusal_names_its_fault_and_the_key() {
    let key = TestKey::new(5);
    let trusted = key.verifying();
    let assets: &[(AssetId, &str, &[u8])] = &[(HELD, "held.bin", b"signed held")];
    // As a signer before IO-25 left it: the flag and a signature on a package without leaves.
    let mut no_leaves = package(assets, false, None);
    let flags = u16::from_le_bytes([no_leaves[6], no_leaves[7]]) | 2;
    no_leaves[6..8].copy_from_slice(&flags.to_le_bytes());
    no_leaves[94..158].fill(0x5a);
    let mut changed = package(assets, true, Some(&key));
    changed[euc_io::package::HEADER_FIELDS_END as usize] ^= 1;
    for (bytes, why, text) in [
        (
            package(assets, true, None),
            SignatureFault::NotSigned,
            "the package is not signed",
        ),
        (
            package(assets, false, None),
            SignatureFault::NotSigned,
            "the package is not signed",
        ),
        (
            no_leaves,
            SignatureFault::NoBlockHashes,
            "the package has no block hash table: re-cook it",
        ),
        (
            package(assets, true, Some(&TestKey::new(6))),
            SignatureFault::Mismatch,
            "its signature does not match: it was signed with another key, or its header or tables changed",
        ),
        (
            changed,
            SignatureFault::Mismatch,
            "its signature does not match: it was signed with another key, or its header or tables changed",
        ),
    ] {
        let path = scratch();
        std::fs::write(&path, &bytes).unwrap();
        let header = PackageHeader::read(&bytes[..HEADER_SIZE as usize]).unwrap();
        let tables: Arc<[u8]> = bytes[..header.table_len() as usize].into();
        let ranged =
            RangedBytes::new("web.mpak", bytes.len() as u64, tables, Box::new(NoFetch)).unwrap();
        let vfs = Vfs::new();
        let file = path.display().to_string();
        for (name, refused) in [
            (file.as_str(), vfs.mount_package_verified(&path, &trusted)),
            (
                "memory.mpak",
                vfs.mount_package_bytes_verified("memory.mpak", bytes.into(), &trusted),
            ),
            (
                "web.mpak",
                vfs.mount_package_ranged_verified(Arc::new(ranged), &trusted),
            ),
        ] {
            let err = refused.unwrap_err();
            assert_eq!(
                err,
                IoError::Untrusted {
                    package: name.into(),
                    key: trusted.id(),
                    why
                }
            );
            assert_eq!(
                err.to_string(),
                format!(
                    "`{name}` is not signed with this game's content key {}: {text}",
                    trusted.id()
                )
            );
        }
        assert!(vfs.mounts().is_empty());
        let _ = std::fs::remove_file(&path);
    }
    assert_eq!(trusted.id().len(), 16);
    assert_eq!(
        SignatureFault::Folder.to_string(),
        "it is a content folder, and this build loads only its signed package"
    );
}
