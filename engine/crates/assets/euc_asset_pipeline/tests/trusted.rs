//! `Content` under a content key (IO-37): on every route it mounts only a package signed with the
//! key, and says why it refuses any other. Keys are made in the test from fixed seeds, never
//! written to the repository.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ed25519_dalek::Signer;
use euc_asset_db::AssetId;
use euc_asset_pipeline::{AssetError, Content, ContentSource, PACKAGE_FILE};
use euc_io::package::{PackageHeader, HEADER_SIZE, MIN_RANGE_CHUNK};
use euc_io::ranged::{RangeFetcher, RangedBytes};
use euc_io::{
    sign_package, IoError, IoSettings, PackageAsset, PackageSigner, PackageWriter, SignatureFault,
    VerifyMode, VerifyingKey,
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

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-trusted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// `bytes` in a package file, signed when `key` is given; and the file's bytes.
    fn package(&self, bytes: &[u8], key: Option<&TestKey>) -> (PathBuf, Vec<u8>) {
        let path = self.0.join(PACKAGE_FILE);
        std::fs::write(&path, bytes).unwrap();
        if let Some(key) = key {
            sign_package(&path, key).unwrap();
        }
        let bytes = std::fs::read(&path).unwrap();
        (path, bytes)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const DATA: &str = "data/notes.ron";

/// One data file in range chunks.
fn cooked(leaves: bool) -> Vec<u8> {
    let mut writer = PackageWriter::new(9, 0);
    writer.set_range_chunk(MIN_RANGE_CHUNK).unwrap();
    writer.set_block_leaves(leaves);
    writer
        .add(PackageAsset {
            id: AssetId::from_path(DATA),
            type_name: euc_asset_db::types::FILE.into(),
            path: Some(DATA.into()),
            locality: 0,
            levels: vec![b"(notes: 3)".to_vec()],
        })
        .unwrap();
    writer.finish().unwrap()
}

/// A fetcher that notes what it is asked for.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<std::ops::Range<u64>>>>);

impl RangeFetcher for Asked {
    fn fetch(&self, range: std::ops::Range<u64>) {
        self.0.lock().unwrap().push(range);
    }
}

fn ranged(bytes: &[u8]) -> (Arc<RangedBytes>, Asked) {
    let asked = Asked::default();
    let header = PackageHeader::read(&bytes[..HEADER_SIZE as usize]).unwrap();
    let ranged = RangedBytes::new(
        PACKAGE_FILE,
        bytes.len() as u64,
        bytes[..header.table_len() as usize].into(),
        Box::new(asked.clone()),
    )
    .unwrap();
    (Arc::new(ranged), asked)
}

fn open(source: ContentSource, key: &TestKey) -> Result<Content, AssetError> {
    // Settings that ask for no checking weaken nothing.
    let settings = IoSettings {
        verify_blocks: VerifyMode::Never,
        ..IoSettings::default()
    };
    Content::open_trusted(source, &settings, None, &key.verifying())
}

fn fault(source: ContentSource, key: &TestKey) -> SignatureFault {
    match open(source, key).err().expect("refused") {
        AssetError::Io(IoError::Untrusted { key: id, why, .. }) => {
            assert_eq!(id, key.verifying().id());
            why
        }
        other => panic!("not Untrusted: {other}"),
    }
}

fn every_route(path: &Path, bytes: &[u8]) -> [ContentSource; 3] {
    [
        ContentSource::Package(path.to_path_buf()),
        ContentSource::Memory(bytes.into()),
        ContentSource::Ranged(ranged(bytes).0),
    ]
}

#[test]
fn trusted_content_opens_only_its_signed_package() {
    let scratch = Scratch::new("routes");
    let key = TestKey::new(1);
    let (path, signed) = scratch.package(&cooked(true), Some(&key));
    for source in every_route(&path, &signed) {
        let content = open(source.clone(), &key).unwrap_or_else(|e| panic!("{source}: {e}"));
        let mounts = content.io().vfs().mounts();
        assert_eq!(mounts.len(), 1, "{source}");
        assert!(mounts[0].verified, "{source}");
        if !matches!(source, ContentSource::Ranged(_)) {
            assert_eq!(content.read(DATA).unwrap(), b"(notes: 3)", "{source}");
        }
    }
    // A block changed after the mount is refused at its read, though `io.verify_blocks` is off.
    let content = open(ContentSource::Package(path.clone()), &key).unwrap();
    let mut changed = signed.clone();
    let data = PackageHeader::read(&signed[..HEADER_SIZE as usize])
        .unwrap()
        .data_off as usize;
    changed[data] ^= 1;
    std::fs::write(&path, &changed).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            content.read(DATA),
            Err(AssetError::Io(IoError::Corrupt { .. }))
        ));
    }

    // A registry beside it is not read before the signature is checked.
    std::fs::write(path.with_extension("mreg"), b"not a registry").unwrap();
    let mut tables = signed.clone();
    tables[euc_io::package::HEADER_FIELDS_END as usize] ^= 1;
    let mut no_leaves = cooked(false);
    let flags = u16::from_le_bytes([no_leaves[6], no_leaves[7]]) | 2;
    no_leaves[6..8].copy_from_slice(&flags.to_le_bytes());
    no_leaves[94..158].fill(0x5a);
    let other = scratch.package(&cooked(true), Some(&TestKey::new(2))).1;
    for (bytes, why) in [
        (cooked(true), SignatureFault::NotSigned),
        (other, SignatureFault::Mismatch),
        (no_leaves, SignatureFault::NoBlockHashes),
        (tables, SignatureFault::Mismatch),
    ] {
        let (path, bytes) = scratch.package(&bytes, None);
        for source in every_route(&path, &bytes) {
            assert_eq!(fault(source.clone(), &key), why, "{source}");
        }
    }
}

#[test]
fn trusted_content_refuses_a_folder() {
    let scratch = Scratch::new("folder");
    std::fs::create_dir_all(scratch.0.join("data")).unwrap();
    std::fs::write(scratch.0.join(DATA), b"(notes: 3)").unwrap();
    let key = TestKey::new(3);
    // Without a key the folder opens, as in development.
    let source = ContentSource::at(&scratch.0);
    assert_eq!(source, ContentSource::Folder(scratch.0.clone()));
    assert!(Content::open(source.clone()).is_ok());
    assert_eq!(fault(source, &key), SignatureFault::Folder);
    let missing = ContentSource::Folder(scratch.0.join("missing"));
    assert_eq!(fault(missing, &key), SignatureFault::Folder);
}

/// C1: over HTTP the signature is checked from the tables, before anything past them is asked
/// for; then the start set is.
#[test]
fn a_trusted_ranged_package_fetches_nothing_before_its_signature_checks() {
    let scratch = Scratch::new("fetches");
    let key = TestKey::new(4);
    let signed = scratch.package(&cooked(true), Some(&key)).1;
    let (bytes, asked) = ranged(&signed);
    let content = open(ContentSource::Ranged(Arc::clone(&bytes)), &key).unwrap();
    assert!(asked.0.lock().unwrap().is_empty());
    assert_eq!(bytes.stats().fetches, 0);
    assert!(!content.fetch_start(&[]).unwrap().done);
    assert_eq!(asked.0.lock().unwrap().len(), 1, "then the start set");
    for unsigned in [
        cooked(true),
        scratch.package(&cooked(true), Some(&TestKey::new(5))).1,
    ] {
        let (bytes, asked) = ranged(&unsigned);
        assert!(open(ContentSource::Ranged(Arc::clone(&bytes)), &key).is_err());
        assert!(asked.0.lock().unwrap().is_empty());
        assert_eq!(bytes.stats().fetches, 0);
    }
}
