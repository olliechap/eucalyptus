//! `.mpak` v2 block compression (IO-05): zstd blocks with a raw fallback, dictionaries, v1
//! packages still mounting, hostile tables refused at open, and decoding on kernel jobs.
//! Every test here calls libzstd, which Miri cannot run.

use std::path::PathBuf;

use ed25519_dalek::Signer;
use euc_asset_db::{AssetId, ContentHash};
use euc_io::package::{Codec, MAX_BLOCK, REQUIRED_FLAGS, VERSION};
use euc_io::{
    sign_package, IoError, PackageAsset, PackageMount, PackageReader, PackageSigner, PackageWriter,
    VerifyMode, VerifyingKey, Vfs,
};
use euc_kernel::JobSystem;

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

/// Bytes that do not compress: already-compressed audio or a JPEG, as far as zstd can tell.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

fn asset(id: u128, type_name: &str, path: &str, levels: Vec<Vec<u8>>) -> PackageAsset {
    PackageAsset {
        id: AssetId(id),
        type_name: type_name.into(),
        path: Some(path.into()),
        locality: 0,
        levels,
    }
}

/// A multi-level, multi-block fixture with compressible, incompressible and empty data.
fn fixture() -> Vec<PackageAsset> {
    vec![
        asset(1, "euc.mesh", "mesh.bin", vec![content(150_000, 1)]),
        asset(2, "euc.audio", "music.bin", vec![noise(100_000, 2)]),
        asset(
            3,
            "euc.texture",
            "tex.bin",
            vec![content(3000, 3), content(80_000, 4)],
        ),
        asset(4, "euc.data", "empty.bin", vec![Vec::new()]),
        asset(5, "euc.data", "tiny.bin", vec![b"hello".to_vec()]),
    ]
}

fn pack(assets: Vec<PackageAsset>, level: u8) -> Vec<u8> {
    let mut writer = PackageWriter::new(9, 1);
    writer.set_zstd_level(level).unwrap();
    for asset in assets {
        writer.add(asset).unwrap();
    }
    writer.finish().unwrap()
}

fn open(bytes: Vec<u8>) -> Result<PackageReader, IoError> {
    PackageReader::from_bytes("t.mpak", bytes, VerifyMode::Always)
}

fn v1_fixture() -> Vec<u8> {
    std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.mpak"))
        .expect("tests/fixtures/v1.mpak")
}

#[test]
#[cfg_attr(miri, ignore)]
fn v1_and_v2_both_mount() {
    // Written by the v1 writer (`origin/main` before IO-05) and kept as bytes.
    let v1 = v1_fixture();
    assert_eq!(u16::from_le_bytes([v1[4], v1[5]]), 1);
    let reader = open(v1).unwrap();
    assert_eq!(reader.header().version, 1);
    assert_eq!(reader.read_level(AssetId(1), 0).unwrap(), b"hello");
    assert_eq!(reader.read_level(AssetId(2), 0).unwrap(), b"");
    assert_eq!(reader.read_level(AssetId(3), 0).unwrap(), b"coarse");
    let pattern: Vec<u8> = (0..5000u32).map(|n| (n % 251) as u8).collect();
    assert_eq!(reader.read_level(AssetId(3), 1).unwrap(), pattern);
    assert!(reader.verify_all().unwrap().ok());

    let v2 = open(pack(fixture(), 9)).unwrap();
    assert_eq!(v2.header().version, VERSION);
    assert_eq!(v2.read_level(AssetId(5), 0).unwrap(), b"hello");
    assert!(v2.verify_all().unwrap().ok());

    // A v1 package may not hold compressed blocks.
    let mut bad = v1_fixture();
    let block_off = u64::from_le_bytes(bad[38..46].try_into().unwrap()) as usize;
    bad[block_off + 18] = Codec::Zstd as u8;
    assert!(matches!(open(bad), Err(IoError::Unsupported(_))));
}

#[test]
#[cfg_attr(miri, ignore)]
fn compressed_round_trip() {
    let bytes = pack(fixture(), 9);
    let raw = pack(fixture(), 0);
    assert!(
        bytes.len() < raw.len() * 3 / 4,
        "{} vs {}",
        bytes.len(),
        raw.len()
    );
    let reader = open(bytes).unwrap();
    let codecs: Vec<u8> = reader.blocks().iter().map(|b| b.codec).collect();
    assert!(codecs.contains(&(Codec::Zstd as u8)));
    assert!(
        codecs.contains(&(Codec::Raw as u8)),
        "mixed raw and zstd blocks"
    );
    for source in fixture() {
        for (level, expected) in source.levels.iter().enumerate() {
            assert_eq!(
                &reader.read_level(source.id, level as u8).unwrap(),
                expected,
                "{} level {level}",
                source.id
            );
        }
    }
    // Ranges across block boundaries map logical offsets through the decompressed sizes.
    let mesh = content(150_000, 1);
    for (offset, len) in [(0u64, 10u64), (65_530, 20), (60_000, 80_000), (149_990, 10)] {
        assert_eq!(
            reader.read_range(AssetId(1), offset, len).unwrap(),
            &mesh[offset as usize..(offset + len) as usize]
        );
    }
    assert!(reader.read_range(AssetId(1), 149_990, 11).is_err());
    // Through a mount, as a game reads it.
    let vfs = Vfs::new();
    let dir = std::env::temp_dir().join(format!("euc-io-zstd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.mpak");
    let mut writer = PackageWriter::new(9, 1);
    writer.set_zstd_level(9).unwrap();
    for asset in fixture() {
        writer.add(asset).unwrap();
    }
    writer.write_to(&path).unwrap();
    vfs.mount(
        Box::new(PackageMount::open(&path, VerifyMode::FirstRead).unwrap()),
        50,
    );
    assert_eq!(vfs.read("mesh.bin").unwrap(), mesh);
    // A mount with a job system decodes the level's blocks as jobs, to the same bytes.
    let jobs = std::sync::Arc::new(JobSystem::new(2));
    let parallel = Vfs::new();
    parallel.mount(
        Box::new(
            PackageMount::open(&path, VerifyMode::FirstRead)
                .unwrap()
                .with_jobs(jobs),
        ),
        50,
    );
    assert!(parallel_reader_blocks(&path) > 1);
    assert_eq!(parallel.read("mesh.bin").unwrap(), mesh);
    std::fs::remove_dir_all(&dir).ok();
}

fn parallel_reader_blocks(path: &std::path::Path) -> u32 {
    let reader = PackageReader::open(path, VerifyMode::Never).unwrap();
    reader.level_block_count(AssetId(1), 0)
}

#[test]
#[cfg_attr(miri, ignore)]
fn incompressible_blocks_stay_raw() {
    let reader = open(pack(vec![asset(1, "a", "n", vec![noise(200_000, 7)])], 19)).unwrap();
    assert!(reader
        .blocks()
        .iter()
        .all(|b| b.codec == Codec::Raw as u8 && b.csize == b.usize));
    // A block that compresses, but not by a whole 4 KiB unit, stays raw too.
    let mut nearly = noise(7000, 8);
    nearly.extend(vec![0u8; 1000]);
    let reader = open(pack(vec![asset(1, "a", "n", vec![nearly.clone()])], 9)).unwrap();
    assert_eq!(reader.blocks()[0].codec, Codec::Raw as u8);
    assert_eq!(reader.read_level(AssetId(1), 0).unwrap(), nearly);
    // Level 0 stores everything raw.
    let reader = open(pack(fixture(), 0)).unwrap();
    assert!(reader.blocks().iter().all(|b| b.codec == Codec::Raw as u8));
}

#[test]
#[cfg_attr(miri, ignore)]
fn writer_output_is_golden() {
    let bytes = pack(fixture(), 9);
    let mut reversed = fixture();
    reversed.reverse();
    assert_eq!(bytes, pack(reversed, 9), "insertion order does not matter");
    let jobs = JobSystem::new(3);
    let mut writer = PackageWriter::new(9, 1);
    writer.set_zstd_level(9).unwrap();
    for asset in fixture() {
        writer.add(asset).unwrap();
    }
    assert_eq!(
        writer.finish_on(Some(&jobs)).unwrap(),
        bytes,
        "workers do not matter"
    );
    // The same on every OS: a change here is a format or zstd change (IO-05 decision).
    assert_eq!(ContentHash::of(&bytes).to_hex(), GOLDEN_V2);
}

const GOLDEN_V2: &str = "8c46aa7a6af776e48583915f641c2e96f3c87a32162be6bdc1a5ee3734272373";

#[test]
#[cfg_attr(miri, ignore)]
fn dictionaries_round_trip() {
    // A raw-content dictionary of what small text assets share.
    let shared = content(20_000, 11);
    let small: Vec<Vec<u8>> = (0..6)
        .map(|k| shared[k * 2000..k * 2000 + 6000].to_vec())
        .collect();
    let assets: Vec<PackageAsset> = small
        .iter()
        .enumerate()
        .map(|(k, bytes)| {
            asset(
                10 + k as u128,
                "euc.text",
                &format!("t{k}"),
                vec![bytes.clone()],
            )
        })
        .collect();
    let mut writer = PackageWriter::new(9, 1);
    writer.set_zstd_level(9).unwrap();
    writer.set_dictionary("euc.text", shared.clone()).unwrap();
    for asset in assets.clone() {
        writer.add(asset).unwrap();
    }
    let bytes = writer.finish().unwrap();
    let reader = open(bytes.clone()).unwrap();
    assert_eq!(reader.dictionary_count(), 1);
    assert!(reader
        .blocks()
        .iter()
        .all(|b| b.dict == 1 && b.codec == Codec::Zstd as u8));
    for asset in &assets {
        assert_eq!(&reader.read_level(asset.id, 0).unwrap(), &asset.levels[0]);
    }
    // A damaged dictionary refuses the mount.
    let dict_off = u64::from_le_bytes(bytes[46..54].try_into().unwrap()) as usize;
    let at = u64::from_le_bytes(bytes[dict_off..dict_off + 8].try_into().unwrap()) as usize;
    let mut bad = bytes.clone();
    bad[at + 100] ^= 1;
    assert!(open(bad).is_err());
    assert!(PackageWriter::new(0, 0)
        .set_dictionary("x", Vec::new())
        .is_err());
    assert!(PackageWriter::new(0, 0)
        .set_dictionary("x", vec![0; 1024 * 1024 + 1])
        .is_err());
}

/// Byte offsets in the tables of `bytes`.
struct Layout {
    sub_off: usize,
    block_off: usize,
    dict_off: usize,
}

fn layout(bytes: &[u8]) -> Layout {
    let at = |o: usize| u64::from_le_bytes(bytes[o..o + 8].try_into().unwrap()) as usize;
    Layout {
        sub_off: at(30),
        block_off: at(38),
        dict_off: at(46),
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn hostile_tables_refused_before_allocation() {
    let good = pack(fixture(), 9);
    let reader = open(good.clone()).unwrap();
    let zstd = reader
        .blocks()
        .iter()
        .position(|b| b.codec == Codec::Zstd as u8)
        .unwrap();
    let l = layout(&good);
    let block = |field: usize| l.block_off + zstd * 24 + field;
    let refused = |edit: &dyn Fn(&mut Vec<u8>), what: &str| {
        let mut bytes = good.clone();
        edit(&mut bytes);
        assert!(open(bytes).is_err(), "{what} was accepted");
    };
    refused(
        &|b| b[block(12)..block(16)].copy_from_slice(&(MAX_BLOCK + 1).to_le_bytes()),
        "usize over 64 KiB",
    );
    refused(
        &|b| {
            let usize = b[block(12)..block(16)].to_vec();
            b[block(8)..block(12)].copy_from_slice(&usize);
        },
        "csize equal to usize on a zstd block",
    );
    refused(&|b| b[block(8)..block(12)].fill(0), "an empty zstd block");
    refused(&|b| b[block(18)] = 7, "an unknown codec");
    refused(
        &|b| b[block(18)] = Codec::Lz4 as u8,
        "a codec this build lacks",
    );
    refused(&|b| b[block(19)] = 1, "non-zero codec flags");
    refused(&|b| b[block(16)] = 1, "a dictionary index out of range");
    // A zstd block in a level whose codec is raw.
    refused(
        &|b| {
            for sub in 0..reader.assets().map(|a| a.levels.len()).sum::<usize>() {
                b[l.sub_off + sub * 24 + 17] = Codec::Raw as u8;
            }
        },
        "a block codec outside its level's",
    );
    refused(&|b| b[l.sub_off + 17] = 9, "an unknown level codec");
    refused(
        &|b| b[6..8].copy_from_slice(&(1u16 | 0x0100).to_le_bytes()),
        "an unknown required header flag",
    );
    // Unknown informational flags are ignored.
    let mut info = good.clone();
    info[6] |= 0x80;
    assert!(open(info).is_ok());
    assert_eq!(REQUIRED_FLAGS, 0xff00);
    refused(
        &|b| b[20..22].copy_from_slice(&2000u16.to_le_bytes()),
        "too many dictionaries",
    );
    assert_eq!(l.dict_off, 0, "no dictionaries in this fixture");
    // A dictionary offset with no dictionaries: refused in version 2, never read in version 1.
    refused(
        &|b| b[46..54].copy_from_slice(&(u64::MAX - 8).to_le_bytes()),
        "a dictionary offset past the end with no dictionaries",
    );
    let mut v1 = v1_fixture();
    v1[46..54].copy_from_slice(&(u64::MAX - 8).to_le_bytes());
    assert!(open(v1).is_ok(), "version 1 ignores the dictionary offset");

    // With a dictionary: one over 1 MiB, and one outside its region.
    let mut writer = PackageWriter::new(9, 1);
    writer.set_zstd_level(9).unwrap();
    writer.set_dictionary("euc.mesh", content(4096, 5)).unwrap();
    for asset in fixture() {
        writer.add(asset).unwrap();
    }
    let with_dict = writer.finish().unwrap();
    assert!(open(with_dict.clone()).is_ok());
    let d = layout(&with_dict).dict_off;
    for (field, value, what) in [
        (8usize, (1u64 << 20) + 1, "a dictionary over 1 MiB"),
        (0, 0, "a dictionary at offset 0"),
        (0, u64::MAX - 4, "a dictionary past the end"),
    ] {
        let mut bytes = with_dict.clone();
        if field == 8 {
            bytes[d + 8..d + 12].copy_from_slice(&(value as u32).to_le_bytes());
        } else {
            bytes[d..d + 8].copy_from_slice(&value.to_le_bytes());
        }
        assert!(open(bytes).is_err(), "{what} was accepted");
    }
    let mut padded = with_dict.clone();
    padded[d + 17] = 1;
    assert!(open(padded).is_err(), "dictionary padding was accepted");
}

/// Recomputes block `index`'s stored hash after its bytes changed, so the frame itself, not
/// the hash, is what the reader sees as wrong.
fn rehash(bytes: &mut [u8], index: usize) {
    let l = layout(bytes);
    let entry = l.block_off + index * 24;
    let offset = u64::from_le_bytes(bytes[entry..entry + 8].try_into().unwrap()) as usize;
    let csize = u32::from_le_bytes(bytes[entry + 8..entry + 12].try_into().unwrap()) as usize;
    let hash = xxhash_rust::xxh3::xxh3_64(&bytes[offset..offset + csize]) as u32;
    bytes[entry + 20..entry + 24].copy_from_slice(&hash.to_le_bytes());
}

#[test]
#[cfg_attr(miri, ignore)]
fn corrupt_compressed_block_is_corrupt_error() {
    let good = pack(fixture(), 9);
    let reader = open(good.clone()).unwrap();
    let index = reader
        .blocks()
        .iter()
        .position(|b| b.codec == Codec::Zstd as u8)
        .unwrap();
    let block = reader.blocks()[index];
    let owner = reader
        .assets()
        .find(|a| a.levels.iter().any(|(_, size)| *size > 0))
        .unwrap()
        .id;
    assert_eq!(owner, AssetId(1), "the mesh's blocks come first");
    let start = block.offset as usize;
    // Garbage in the middle of the frame, re-hashed so the hash passes.
    let mut garbage = good.clone();
    for byte in &mut garbage[start + 8..start + block.csize as usize - 4] {
        *byte = byte.wrapping_mul(31).wrapping_add(7);
    }
    rehash(&mut garbage, index);
    // A frame whose content size disagrees with the table.
    let mut size = good.clone();
    let entry = layout(&good).block_off + index * 24;
    size[entry + 12..entry + 16].copy_from_slice(&(block.usize - 1).to_le_bytes());
    for bytes in [garbage, size] {
        let Ok(reader) = open(bytes) else {
            continue; // Refused at open is fine too.
        };
        assert_eq!(
            reader.read_level(AssetId(1), 0),
            Err(IoError::Corrupt {
                package: "t.mpak".into(),
                block: index as u32
            })
        );
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn verify_all_does_not_decompress() {
    let mut bytes = pack(fixture(), 9);
    let reader = open(bytes.clone()).unwrap();
    let index = reader
        .blocks()
        .iter()
        .position(|b| b.codec == Codec::Zstd as u8)
        .unwrap();
    let start = reader.blocks()[index].offset as usize;
    bytes[start + 20] ^= 0x55;
    rehash(&mut bytes, index);
    let reader = open(bytes).unwrap();
    // Every hash checks, so no block is bad; only the root (over the original bytes) differs.
    // The frame itself is broken, which only decompressing would find.
    let check = reader.verify_all().unwrap();
    assert!(check.bad_blocks.is_empty());
    assert!(reader.read_level(AssetId(1), 0).is_err());
}

#[test]
#[cfg_attr(miri, ignore)]
fn blocks_decode_in_parallel_on_jobs() {
    let reader = open(pack(fixture(), 9)).unwrap();
    for workers in [0, 1, 4] {
        let jobs = JobSystem::new(workers);
        for source in fixture() {
            for (level, expected) in source.levels.iter().enumerate() {
                assert_eq!(
                    &reader.read_level_on(source.id, level as u8, &jobs).unwrap(),
                    expected,
                    "{workers} workers"
                );
            }
        }
    }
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

fn signed_package(name: &str) -> (PathBuf, TestKey) {
    let dir = std::env::temp_dir().join(format!("euc-io-zstd-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("base.mpak");
    let mut writer = PackageWriter::new(7, 0);
    writer.set_zstd_level(9).unwrap();
    // Signing needs the block hash table (IO-25).
    writer.set_block_leaves(true);
    writer
        .set_dictionary("euc.texture", content(2048, 9))
        .unwrap();
    for asset in fixture() {
        writer.add(asset).unwrap();
    }
    writer.write_to(&path).unwrap();
    // A fixed seed made in the test, never written to the repository.
    let key = TestKey(ed25519_dalek::SigningKey::from_bytes(&[5; 32]));
    sign_package(&path, &key).unwrap();
    (path, key)
}

fn verifying(key: &TestKey) -> VerifyingKey {
    VerifyingKey::from_bytes(key.public_key()).unwrap()
}

#[test]
#[cfg_attr(miri, ignore)]
fn signed_v2_package_mounts() {
    let (path, key) = signed_package("signed");
    let vfs = Vfs::new();
    vfs.mount_package_verified(&path, &verifying(&key)).unwrap();
    assert_eq!(vfs.read("mesh.bin").unwrap(), content(150_000, 1));
    assert_eq!(vfs.read("tex.bin").unwrap(), content(3000, 3));
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
#[cfg_attr(miri, ignore)]
fn tampered_compressed_block_refuses_mount() {
    let (path, key) = signed_package("tampered");
    let signed = std::fs::read(&path).unwrap();
    let reader = open(signed.clone()).unwrap();
    let index = reader
        .blocks()
        .iter()
        .position(|b| b.codec == Codec::Zstd as u8)
        .unwrap();
    let start = reader.blocks()[index].offset as usize;
    // A changed compressed byte, with and without its block hash fixed up: its signed leaf
    // catches it when the block is read, every time, before it is decoded (IO-25: the mount
    // itself reads no block).
    let paths: Vec<String> = reader.assets().filter_map(|asset| asset.path).collect();
    for fix_hash in [false, true] {
        let mut bytes = signed.clone();
        bytes[start + 30] ^= 0x10;
        if fix_hash {
            rehash(&mut bytes, index);
        }
        std::fs::write(&path, &bytes).unwrap();
        let vfs = Vfs::new();
        if fix_hash {
            // The rewritten 32-bit hash is in the signed block table.
            let err = vfs
                .mount_package_verified(&path, &verifying(&key))
                .unwrap_err();
            assert!(
                err.to_string().contains("signature does not match"),
                "{err}"
            );
            continue;
        }
        vfs.mount_package_verified(&path, &verifying(&key)).unwrap();
        for _ in 0..2 {
            let corrupt = paths
                .iter()
                .filter(|path| matches!(vfs.read(path), Err(IoError::Corrupt { .. })))
                .count();
            assert_eq!(corrupt, 1);
        }
    }
    // A changed dictionary byte breaks the signature, which covers everything before the data.
    let mut bytes = signed.clone();
    let d = layout(&bytes).dict_off;
    let at = u64::from_le_bytes(bytes[d..d + 8].try_into().unwrap()) as usize;
    bytes[at + 1] ^= 0x01;
    std::fs::write(&path, &bytes).unwrap();
    assert!(Vfs::new()
        .mount_package_verified(&path, &verifying(&key))
        .is_err());
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

/// Vertex data of a gently curved grid, 32 bytes a vertex (position, normal, uv), the kind of
/// bytes most of a package holds.
fn mesh_vertices(size: usize) -> Vec<u8> {
    let side = 1024u32;
    (0..size as u32 / 32)
        .flat_map(|i| {
            let (x, z) = ((i % side) as f32 * 0.25, (i / side) as f32 * 0.25);
            let y = (x * 0.05).sin() * (z * 0.03).cos() * 4.0;
            [x, y, z, 0.0, 1.0, 0.0, x / 256.0, z / 256.0]
                .into_iter()
                .flat_map(f32::to_le_bytes)
        })
        .collect()
}

/// Decompressed bytes a second reading a 64 MiB level of level-9 zstd blocks of mesh vertices
/// through [`euc_io::Io`], as streaming reads it: on a 4-worker pool when `jobs`, else on the
/// IO thread.
#[allow(clippy::disallowed_methods)] // Times decoding on the wall clock; not sim code.
fn bench_io_decode(name: &str, jobs: bool) {
    use euc_io::{Io, IoConfig, IoPriority, IoRequest, LoadingScope, ResidencyManager};
    let size = 64 * 1024 * 1024;
    let data = mesh_vertices(size);
    let bytes = pack(vec![asset(1, "euc.mesh", "big.bin", vec![data.clone()])], 9);
    let reader = PackageReader::from_bytes("bench", bytes, VerifyMode::Never).unwrap();
    let vfs = std::sync::Arc::new(Vfs::new());
    vfs.mount(Box::new(PackageMount::new(reader)), 0);
    let io = Io::new(
        vfs,
        std::sync::Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig::default(),
    );
    let io = if jobs {
        io.with_jobs(std::sync::Arc::new(JobSystem::new(4)))
    } else {
        io
    };
    let scope = LoadingScope::begin("bench");
    let read = || {
        io.request(IoRequest::asset(AssetId(1), 0, IoPriority::Visible))
            .wait(&scope)
            .unwrap()
    };
    assert_eq!(read(), data);
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let started = std::time::Instant::now();
            std::hint::black_box(read());
            size as f64 / started.elapsed().as_secs_f64()
        })
        .collect();
    let stats = io.stats();
    assert_eq!(stats.io_thread_decodes == 0, jobs, "{stats:?}");
    euc_verify_harness::bench::record(name, "B/s", &samples);
}

/// `bench_zstd_parallel`: the streaming path, decoding on 4 job workers. The spec's budget is
/// 2 GB/s, with a hard limit of 1.5 GB/s on PC min
/// (`docs/game-engine/modules/assets/io-streaming.md`). Run in release.
#[test]
#[ignore = "a benchmark"]
fn bench_zstd_parallel() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench_io_decode(
        concat!(env!("CARGO_PKG_NAME"), "::bench_zstd_parallel"),
        true,
    );
}

/// `bench_zstd_io_thread`: the same read decoded on the IO thread, for comparison.
#[test]
#[ignore = "a benchmark"]
fn bench_zstd_io_thread() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench_io_decode(
        concat!(env!("CARGO_PKG_NAME"), "::bench_zstd_io_thread"),
        false,
    );
}
