//! Package signing: a signed `.mpak` mounts with its key, and a changed block or another key is
//! refused. Keys are made in the test from fixed seeds, never written to the repository.

use std::path::PathBuf;

use ed25519_dalek::Signer;
use euc_asset_db::AssetId;
use euc_io::{
    sign_package, IoError, PackageAsset, PackageSigner, PackageWriter, VerifyingKey, Vfs,
};

struct TestKey(ed25519_dalek::SigningKey);

impl TestKey {
    fn new(seed: u8) -> Self {
        Self(ed25519_dalek::SigningKey::from_bytes(&[seed; 32]))
    }

    fn verifying(&self) -> VerifyingKey {
        VerifyingKey::from_bytes(self.0.verifying_key().to_bytes()).unwrap()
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

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-io-sign-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// A package of two assets, one spanning several blocks.
    fn package(&self) -> PathBuf {
        let path = self.0.join("base.mpak");
        let mut writer = PackageWriter::new(7, 0);
        for (name, len) in [("a/small.bin", 100usize), ("a/large.bin", 200_000)] {
            writer
                .add(PackageAsset {
                    id: AssetId::from_path(name),
                    type_name: "file".into(),
                    path: Some(name.into()),
                    locality: 0,
                    levels: vec![(0..len).map(|i| (i * 31 % 251) as u8).collect()],
                })
                .unwrap();
        }
        writer.write_to(&path).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn signed_package_mounts() {
    let scratch = Scratch::new("mounts");
    let path = scratch.package();
    let key = TestKey::new(1);
    let vfs = Vfs::new();
    let unsigned = vfs
        .mount_package_verified(&path, &key.verifying())
        .unwrap_err();
    assert!(unsigned.to_string().contains("not signed"), "{unsigned}");
    assert!(vfs.mounts().is_empty());

    sign_package(&path, &key).unwrap();
    vfs.mount_package_verified(&path, &key.verifying()).unwrap();
    assert_eq!(vfs.read("a/small.bin").unwrap().len(), 100);
    assert_eq!(vfs.read("a/large.bin").unwrap().len(), 200_000);
    // Signing again gives the same signature: ed25519 is deterministic.
    let first = std::fs::read(&path).unwrap();
    sign_package(&path, &key).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), first);
}

#[test]
fn tampered_block_refuses_mount() {
    let scratch = Scratch::new("tampered");
    let path = scratch.package();
    let key = TestKey::new(2);
    sign_package(&path, &key).unwrap();
    let signed = std::fs::read(&path).unwrap();

    // A byte of block data.
    let mut bytes = signed.clone();
    let last = bytes.len() - 10;
    bytes[last] ^= 0x40;
    std::fs::write(&path, &bytes).unwrap();
    let vfs = Vfs::new();
    let err = vfs
        .mount_package_verified(&path, &key.verifying())
        .unwrap_err();
    assert!(
        matches!(err, IoError::Corrupt { .. } | IoError::Package(_)),
        "{err:?}"
    );
    assert!(vfs.mounts().is_empty());

    // A byte of the tables, outside the blocks the Merkle root covers.
    let mut bytes = signed.clone();
    bytes[4096 + 20] ^= 0x01;
    std::fs::write(&path, &bytes).unwrap();
    assert!(vfs.mount_package_verified(&path, &key.verifying()).is_err());

    // The build id in the header (after the magic, counts, offsets, root and signature).
    let mut bytes = signed;
    bytes[160] ^= 0x01;
    std::fs::write(&path, &bytes).unwrap();
    assert!(vfs.mount_package_verified(&path, &key.verifying()).is_err());
    assert!(vfs.mounts().is_empty());
}

#[test]
fn wrong_key_refuses_mount() {
    let scratch = Scratch::new("wrong-key");
    let path = scratch.package();
    sign_package(&path, &TestKey::new(3)).unwrap();
    let vfs = Vfs::new();
    let err = vfs
        .mount_package_verified(&path, &TestKey::new(4).verifying())
        .unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    assert!(vfs.mounts().is_empty());
}

/// IO-16: a package a browser build fetched into memory passes the same checks as one on disk.
#[test]
fn a_package_in_memory_mounts_only_when_its_signature_checks() {
    let scratch = Scratch::new("memory");
    let path = scratch.package();
    let key = TestKey::new(6);
    let vfs = Vfs::new();
    let unsigned: std::sync::Arc<[u8]> = std::fs::read(&path).unwrap().into();
    let err = vfs
        .mount_package_bytes_verified("content.mpak", unsigned, &key.verifying())
        .unwrap_err();
    assert!(err.to_string().contains("not signed"), "{err}");

    sign_package(&path, &key).unwrap();
    let signed = std::fs::read(&path).unwrap();
    let err = vfs
        .mount_package_bytes_verified(
            "content.mpak",
            signed.clone().into(),
            &TestKey::new(7).verifying(),
        )
        .unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    let mut tampered = signed.clone();
    let last = tampered.len() - 10;
    tampered[last] ^= 0x40;
    assert!(vfs
        .mount_package_bytes_verified("content.mpak", tampered.into(), &key.verifying())
        .is_err());
    assert!(vfs.mounts().is_empty());

    vfs.mount_package_bytes_verified("content.mpak", signed.into(), &key.verifying())
        .unwrap();
    assert_eq!(vfs.mounts()[0].name, "content.mpak");
    assert_eq!(vfs.read("a/large.bin").unwrap().len(), 200_000);
}

#[test]
fn a_corrupt_package_is_not_signed() {
    let scratch = Scratch::new("corrupt");
    let path = scratch.package();
    let mut bytes = std::fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    assert!(sign_package(&path, &TestKey::new(5)).is_err());
}

/// APIPE-38 review C2: a signed range-chunked package's chunk size and flag are signed, so
/// changing either refuses the verified mount.
#[test]
fn a_signed_packages_range_chunk_is_covered_by_its_signature() {
    use euc_io::package::{FLAG_RANGE_CHUNKS, MIN_RANGE_CHUNK};
    let scratch = Scratch::new("range-chunks");
    let path = scratch.0.join("chunked.mpak");
    let mut writer = PackageWriter::new(7, 0);
    writer.set_range_chunk(MIN_RANGE_CHUNK).unwrap();
    for (name, len) in [("a/small.bin", 100usize), ("a/large.bin", 200_000)] {
        writer
            .add(PackageAsset {
                id: AssetId::from_path(name),
                type_name: "file".into(),
                path: Some(name.into()),
                locality: 0,
                levels: vec![(0..len).map(|i| (i * 31 % 251) as u8).collect()],
            })
            .unwrap();
    }
    writer.write_to(&path).unwrap();
    let key = TestKey::new(5);
    sign_package(&path, &key).unwrap();
    let signed = std::fs::read(&path).unwrap();
    Vfs::new()
        .mount_package_verified(&path, &key.verifying())
        .unwrap();

    // The header's flags (byte 6) and range chunk (bytes 194 to 197).
    const FLAGS: usize = 6;
    const CHUNK: usize = 194;
    let mut bigger = signed.clone();
    bigger[CHUNK..CHUNK + 4].copy_from_slice(&(2 * MIN_RANGE_CHUNK).to_le_bytes());
    let mut unflagged = signed;
    let flags = u16::from_le_bytes([unflagged[FLAGS], unflagged[FLAGS + 1]]) & !FLAG_RANGE_CHUNKS;
    unflagged[FLAGS..FLAGS + 2].copy_from_slice(&flags.to_le_bytes());
    for (what, bytes) in [("a larger chunk", bigger), ("the flag cleared", unflagged)] {
        std::fs::write(&path, &bytes).unwrap();
        let vfs = Vfs::new();
        let err = vfs
            .mount_package_verified(&path, &key.verifying())
            .unwrap_err();
        assert!(
            err.to_string().contains("signature does not match"),
            "{what}: {err}"
        );
        assert!(vfs.mounts().is_empty(), "{what}");
    }
}
