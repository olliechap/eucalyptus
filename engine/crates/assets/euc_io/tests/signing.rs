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

    /// A package of two assets, one spanning several blocks, with the block hash table signing
    /// needs (IO-25).
    fn package(&self) -> PathBuf {
        let path = self.0.join("base.mpak");
        let mut writer = PackageWriter::new(7, 0);
        writer.set_block_leaves(true);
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

/// How many of the fixture's two assets fail their read as corrupt.
fn corrupt_reads(vfs: &Vfs) -> usize {
    ["a/small.bin", "a/large.bin"]
        .into_iter()
        .filter(|path| matches!(vfs.read(path), Err(IoError::Corrupt { .. })))
        .count()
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

    // A byte of block data: the mount reads no block (IO-25), and the block's signed leaf
    // refuses it at every read.
    let mut bytes = signed.clone();
    let last = bytes.len() - 10;
    bytes[last] ^= 0x40;
    std::fs::write(&path, &bytes).unwrap();
    let vfs = Vfs::new();
    vfs.mount_package_verified(&path, &key.verifying()).unwrap();
    for _ in 0..3 {
        assert_eq!(corrupt_reads(&vfs), 1);
    }
    let vfs = Vfs::new();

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
    // The mount reads no block (IO-25); the changed one fails its read.
    let tampered_vfs = Vfs::new();
    tampered_vfs
        .mount_package_bytes_verified("content.mpak", tampered.into(), &key.verifying())
        .unwrap();
    assert_eq!(corrupt_reads(&tampered_vfs), 1);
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
    writer.set_block_leaves(true);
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

/// IO-23: the reserved header bytes past the last known field are signed.
const FIELDS_END: usize = 198;

/// A package like [`Scratch::package`], with range chunks and block leaves when asked.
fn package_at(scratch: &Scratch, name: &str, chunks: bool, leaves: bool) -> PathBuf {
    let path = scratch.0.join(name);
    let mut writer = PackageWriter::new(7, 0);
    if chunks {
        writer
            .set_range_chunk(euc_io::package::MIN_RANGE_CHUNK)
            .unwrap();
    }
    writer.set_block_leaves(leaves);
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

/// IO-23: a non-zero byte anywhere past the header's known fields breaks the signature.
#[test]
fn a_reserved_header_byte_is_covered_by_the_signature() {
    let scratch = Scratch::new("reserved");
    let path = scratch.package();
    let key = TestKey::new(5);
    sign_package(&path, &key).unwrap();
    let signed = std::fs::read(&path).unwrap();
    assert!(signed[FIELDS_END..4096].iter().all(|b| *b == 0));
    for at in [FIELDS_END, 300, 4095] {
        let mut changed = signed.clone();
        changed[at] = 1;
        let vfs = Vfs::new();
        let err = vfs
            .mount_package_bytes_verified("content.mpak", changed.clone().into(), &key.verifying())
            .unwrap_err();
        assert!(
            err.to_string().contains("signature does not match"),
            "byte {at}: {err}"
        );
        std::fs::write(&path, &changed).unwrap();
        let err = vfs
            .mount_package_verified(&path, &key.verifying())
            .unwrap_err();
        assert!(
            err.to_string().contains("signature does not match"),
            "byte {at}: {err}"
        );
        assert!(vfs.mounts().is_empty());
    }
}

/// IO-23: the signed message did not change for an honest package, so a package signed before
/// IO-23 still verifies. ed25519 is deterministic, so each signature here, recorded on main before
/// the change, is the same only if the message is.
#[test]
fn packages_signed_before_io23_keep_their_signatures() {
    let scratch = Scratch::new("golden");
    let key = TestKey::new(5);
    for (name, chunks, leaves, want) in [
        ("plain.mpak", false, false, GOLDEN_PLAIN),
        ("chunked.mpak", true, false, GOLDEN_CHUNKED),
        ("leaves.mpak", true, true, GOLDEN_LEAVES),
    ] {
        // The recorded signature, put in the header as signing put it then, still checks:
        // packages without leaves can no longer be signed (IO-25), but their old signatures
        // still verify.
        let path = package_at(&scratch, name, chunks, leaves);
        let mut bytes = std::fs::read(&path).unwrap();
        let flags = u16::from_le_bytes([bytes[6], bytes[7]]) | 2;
        bytes[6..8].copy_from_slice(&flags.to_le_bytes());
        for (i, byte) in bytes[94..158].iter_mut().enumerate() {
            *byte = u8::from_str_radix(&want[2 * i..2 * i + 2], 16).unwrap();
        }
        let reader =
            euc_io::PackageReader::from_bytes(name, bytes.clone(), euc_io::VerifyMode::Always)
                .unwrap();
        euc_io::verify_package_signature(&reader, &key.verifying()).unwrap();
        if leaves {
            sign_package(&path, &key).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
            Vfs::new()
                .mount_package_verified(&path, &key.verifying())
                .unwrap();
        } else {
            let err = sign_package(&path, &key).unwrap_err().to_string();
            assert!(err.contains("re-cook"), "{err}");
        }
    }
}

const GOLDEN_PLAIN: &str = "4f0b717c3db732a431b1f15b18c4121d9ca77876a74f54299a6ea0d2b54d16d0116b193d062c18e28fe36f8a5cfe0f2fd1c160d6087ec0eafdcf392e73eb130d";
const GOLDEN_CHUNKED: &str = "f376e1e6fc04eefb81bd019f8ee9ec7213d9bba17c4b6d38925d0ea9b625e1bb711d643ecdc4e52cd17f24290f6420a5b00fb6ca3c157723cd25ef573581e108";
const GOLDEN_LEAVES: &str = "d181a751566804de9fc1074cbf8cb2f10123fb23c8776476544488a0b7fe22e879e4d60da90a3632a47b204130c02c4e69f1098f309a040c3941bacf1dd0e003";

/// IO-23: signing keeps the reserved bytes and unknown informational flags a newer writer set,
/// signs them, and signing again still verifies.
#[test]
fn signing_keeps_reserved_bytes_and_unknown_flags() {
    let scratch = Scratch::new("keeps");
    let path = scratch.package();
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[300] = 0x5a;
    let flags = u16::from_le_bytes([bytes[6], bytes[7]]) | 0x0080;
    bytes[6..8].copy_from_slice(&flags.to_le_bytes());
    std::fs::write(&path, &bytes).unwrap();
    let key = TestKey::new(5);
    for _ in 0..2 {
        sign_package(&path, &key).unwrap();
        let signed = std::fs::read(&path).unwrap();
        assert_eq!(signed[300], 0x5a);
        assert_eq!(u16::from_le_bytes([signed[6], signed[7]]) & 0x0080, 0x0080);
        Vfs::new()
            .mount_package_verified(&path, &key.verifying())
            .unwrap();
    }
    let mut cleared = std::fs::read(&path).unwrap();
    cleared[300] = 0;
    std::fs::write(&path, &cleared).unwrap();
    assert!(Vfs::new()
        .mount_package_verified(&path, &key.verifying())
        .is_err());
}

/// IO-25: the signature is checked against the tables the reader parsed, never a second read of
/// the file. Forged tables parsed at open, with the genuine file put back before the check, are
/// refused: a check that read the file again would pass them.
#[test]
fn a_file_swapped_after_open_is_refused() {
    let scratch = Scratch::new("swap");
    let path = scratch.package();
    let key = TestKey::new(5);
    sign_package(&path, &key).unwrap();
    let genuine = std::fs::read(&path).unwrap();
    let mut forged = genuine.clone();
    // The first TOC entry's type code: the tables still parse.
    forged[4096 + 16] ^= 0x01;
    std::fs::write(&path, &forged).unwrap();
    let reader = euc_io::PackageReader::open(&path, euc_io::VerifyMode::FirstRead).unwrap();
    std::fs::write(&path, &genuine).unwrap();
    let err = euc_io::verify_package_signature(&reader, &key.verifying()).unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    // The genuine file, opened again, passes.
    let reader = euc_io::PackageReader::open(&path, euc_io::VerifyMode::FirstRead).unwrap();
    euc_io::verify_package_signature(&reader, &key.verifying()).unwrap();
}

/// IO-25: a block changed on disk after a verified mount, even after its first read, is refused
/// at every later read: each read is checked against its signed leaf, not the first only.
#[test]
fn a_block_changed_after_mount_is_refused_at_every_read() {
    let scratch = Scratch::new("after-mount");
    let path = scratch.package();
    let key = TestKey::new(5);
    sign_package(&path, &key).unwrap();
    let genuine = std::fs::read(&path).unwrap();
    let vfs = Vfs::new();
    vfs.mount_package_verified(&path, &key.verifying()).unwrap();
    assert_eq!(corrupt_reads(&vfs), 0);
    let mut changed = genuine.clone();
    let last = changed.len() - 10;
    changed[last] ^= 0x40;
    std::fs::write(&path, &changed).unwrap();
    for _ in 0..3 {
        assert_eq!(corrupt_reads(&vfs), 1);
    }
    std::fs::write(&path, &genuine).unwrap();
    assert_eq!(corrupt_reads(&vfs), 0);
}

/// IO-25: a package without its block hash table is never signed, and one signed before IO-25
/// does not mount verified, from a file or from memory: re-cook it.
#[test]
fn a_package_without_leaves_is_not_signed_or_mounted_verified() {
    let scratch = Scratch::new("no-leaves");
    let path = package_at(&scratch, "plain.mpak", false, false);
    let key = TestKey::new(5);
    let err = sign_package(&path, &key).unwrap_err().to_string();
    assert!(err.contains("re-cook"), "{err}");
    // As a signer before IO-25 left it: the flag and a signature set.
    let mut old = std::fs::read(&path).unwrap();
    let flags = u16::from_le_bytes([old[6], old[7]]) | 2;
    old[6..8].copy_from_slice(&flags.to_le_bytes());
    old[94..158].fill(0x5a);
    std::fs::write(&path, &old).unwrap();
    let vfs = Vfs::new();
    let err = vfs
        .mount_package_verified(&path, &key.verifying())
        .unwrap_err()
        .to_string();
    assert!(err.contains("re-cook"), "{err}");
    let err = vfs
        .mount_package_bytes_verified("old.mpak", old.into(), &key.verifying())
        .unwrap_err()
        .to_string();
    assert!(err.contains("re-cook"), "{err}");
    assert!(vfs.mounts().is_empty());
}

/// IO-24: signing changes only the signature and the signed flag, which the digest leaves out,
/// so the cook's output and the signed release pin alike, read from a file or from memory. Signed
/// again with another key, the digest is still the same.
#[test]
fn the_digest_is_the_same_before_and_after_signing() {
    let scratch = Scratch::new("digest");
    let path = package_at(&scratch, "chunked.mpak", true, true);
    let open = |path: &std::path::Path| {
        euc_io::PackageReader::open(path, euc_io::VerifyMode::Never).unwrap()
    };
    let cooked = open(&path).digest().unwrap();
    let cooked_bytes = std::fs::read(&path).unwrap();
    sign_package(&path, &TestKey::new(5)).unwrap();
    let signed = open(&path);
    assert_ne!(signed.header().flags & euc_io::package::FLAG_SIGNED, 0);
    assert_eq!(signed.digest().unwrap(), cooked);
    let in_memory = euc_io::PackageReader::from_bytes(
        "signed.mpak",
        std::fs::read(&path).unwrap(),
        euc_io::VerifyMode::Never,
    )
    .unwrap();
    assert_eq!(in_memory.digest().unwrap(), cooked);
    assert_ne!(std::fs::read(&path).unwrap(), cooked_bytes);
    sign_package(&path, &TestKey::new(6)).unwrap();
    assert_eq!(open(&path).digest().unwrap(), cooked);
    // Another package's digest differs.
    let other = package_at(&scratch, "plain.mpak", false, true);
    assert_ne!(open(&other).digest().unwrap(), cooked);
}
