//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::path::PathBuf;
use std::sync::Arc;

use ed25519_dalek::Signer;
use euc_asset_db::AssetId;
use euc_io::{
    sign_package, verify_package_signature, PackageAsset, PackageReader, PackageSigner,
    PackageWriter, VerifyMode, VerifyingKey,
};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{AllocBound, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// Bytes that compress like cooked content: a small alphabet, runs and some noise.
fn content(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|i| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if (state >> 16).is_multiple_of(5) {
                (state >> 24) as u8
            } else {
                b"position normal uv0 tangent "[i % 28]
            }
        })
        .collect()
}

fn asset(id: u128, type_name: &str, path: Option<&str>, levels: Vec<Vec<u8>>) -> PackageAsset {
    PackageAsset {
        id: AssetId(id),
        type_name: type_name.into(),
        path: path.map(Into::into),
        locality: 0,
        levels,
    }
}

fn pack(assets: Vec<PackageAsset>, level: u8, dictionary: Option<&str>) -> Vec<u8> {
    let mut writer = PackageWriter::new(9, 1);
    writer.set_zstd_level(level).unwrap();
    if let Some(type_name) = dictionary {
        writer.set_dictionary(type_name, content(1024, 9)).unwrap();
    }
    for asset in assets {
        writer.add(asset).unwrap();
    }
    writer.finish().unwrap()
}

struct TestKey(ed25519_dalek::SigningKey);

impl PackageSigner for TestKey {
    fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

/// A fixed seed made in the test, never written to the repository.
fn key() -> TestKey {
    TestKey(ed25519_dalek::SigningKey::from_bytes(&[5; 32]))
}

/// A small compressed package, written to a scratch file and signed there.
fn signed() -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("euc-io-fuzz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("signed.mpak");
    let mut writer = PackageWriter::new(7, 0);
    writer.set_zstd_level(3).unwrap();
    // Signing needs the block hash table (IO-25).
    writer.set_block_leaves(true);
    writer
        .add(asset(3, "euc.mesh", Some("m.bin"), vec![content(9000, 3)]))
        .unwrap();
    writer.write_to(&path).unwrap();
    sign_package(&path, &key()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    bytes
}

fn v1_fixture() -> Vec<u8> {
    std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.mpak"))
        .expect("tests/fixtures/v1.mpak")
}

fn packages() -> Vec<Vec<u8>> {
    let small = || {
        vec![
            asset(1, "euc.data", Some("a.bin"), vec![b"hello".to_vec()]),
            asset(2, "euc.data", None, vec![Vec::new()]),
            asset(
                5,
                "euc.texture",
                Some("t.bin"),
                vec![content(300, 1), content(6000, 2)],
            ),
        ]
    };
    vec![
        pack(Vec::new(), 0, None),
        pack(small(), 0, None),
        pack(small(), 9, None),
        pack(small(), 9, Some("euc.texture")),
        signed(),
        v1_fixture(),
    ]
}

/// What a mount does with a package: every level read whole, stored and decoded apart, a
/// range, the hashes and the signature checked.
fn read_everything(bytes: &[u8], key: &VerifyingKey) {
    let Ok(reader) = PackageReader::from_bytes("fuzz.mpak", bytes.to_vec(), VerifyMode::Never)
    else {
        return;
    };
    let reader = Arc::new(reader);
    let _ = reader.verify_all();
    let _ = verify_package_signature(&reader, key);
    let assets: Vec<_> = reader.assets().take(8).collect();
    for asset in assets {
        if let Some(path) = &asset.path {
            reader.lookup_path(path);
        }
        for &(level, size) in asset.levels.iter().take(4) {
            reader.level_sizes(asset.id, level);
            reader.level_block_count(asset.id, level);
            let _ = reader.read_level(asset.id, level);
            if let Ok(stored) = reader.read_level_stored(asset.id, level) {
                let _ = stored.into_bytes();
            }
            if level == 0 {
                let _ = reader.read_range(asset.id, size / 3, size / 3);
                if let Ok(stored) = reader.read_range_stored(asset.id, size / 2, size / 4) {
                    let _ = stored.into_bytes();
                }
            }
        }
    }
}

#[test]
fn fuzz_decoders() {
    let packages = packages();
    for seed in &packages {
        PackageReader::from_bytes("seed.mpak", seed.clone(), VerifyMode::Always).unwrap();
    }
    let other = ed25519_dalek::SigningKey::from_bytes(&[1; 32]).verifying_key();
    let keys = vec![key().public_key().to_vec(), other.to_bytes().to_vec()];
    for seed in &keys {
        VerifyingKey::from_bytes(seed.as_slice().try_into().unwrap()).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        // Blocks are read with `VerifyMode::Never`, so a mutated block reaches the zstd decoder
        // rather than failing its hash; `verify_all` checks the hashes apart. There is no round
        // trip: the reader keeps type codes, not the type names the writer takes.
        //
        // A level is allocated at its stated size before its blocks decode. Each block costs a
        // 24-byte table row and at least ~10 bytes of zstd frame for up to 64 KiB, so a valid
        // package decodes to under 2,000 times its length; 2,048 per byte is that ratio.
        .target(
            Target::new("io_package_mpak", packages, {
                let key = VerifyingKey::from_bytes(key().public_key()).unwrap();
                move |bytes| read_everything(bytes, &key)
            })
            .alloc_bound(AllocBound {
                floor: 1 << 20,
                per_byte: 2048,
            }),
        )
        // A trusted key as a mount's settings give it: 32 bytes, refused unless a point.
        .target(Target::new("io_verifying_key", keys, |bytes| {
            if let Ok(bytes) = <[u8; 32]>::try_from(bytes) {
                let _ = VerifyingKey::from_bytes(bytes);
            }
        }))
        .run_or_panic();
}
