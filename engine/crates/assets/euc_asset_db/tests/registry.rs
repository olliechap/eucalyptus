//! The runtime registry (`.mreg`): the golden file, lookups and redirects, lookups against a
//! linear scan of the file, refusal of damaged files, and the resolve benchmark.

use std::path::PathBuf;

use euc_asset_db::{
    AssetId, EntryFlags, RegistryWriter, RuntimeRegistry, MAX_REDIRECT_HOPS, REGISTRY_MAGIC,
};

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/fixture.mreg")
}

/// The fixture's one package.
const PACKAGE: u128 = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef;

/// A small cook: a scene with a mesh and a material, a texture, a sound and a data file, one
/// id merged into the texture and an old id that redirects through it.
fn fixture() -> RegistryWriter {
    let mut w = RegistryWriter::new();
    assert_eq!(w.package(PACKAGE).unwrap(), 0);
    let scene = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0001);
    let rows = [
        (scene, "euc.scene", EntryFlags::default()),
        (
            AssetId::derive(scene, "mesh/Body"),
            "euc.mesh",
            EntryFlags::SUB_ASSET,
        ),
        (
            AssetId::derive(scene, "material/Paint"),
            "euc.material",
            EntryFlags::SUB_ASSET,
        ),
        (
            AssetId(0x0193_0000_0000_7000_8000_0000_0000_0002),
            "euc.texture",
            EntryFlags::default(),
        ),
        (
            AssetId(0x0193_0000_0000_7000_8000_0000_0000_0003),
            "euc.audio",
            EntryFlags::default(),
        ),
        (
            AssetId(0x0193_0000_0000_7000_8000_0000_0000_0004),
            "euc.data",
            EntryFlags::default(),
        ),
    ];
    for (id, type_name, flags) in rows {
        w.add(id, type_name, flags, 0).unwrap();
    }
    let texture = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0002);
    let merged = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0010);
    let older = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0011);
    w.redirect(merged, texture).unwrap();
    w.redirect(older, merged).unwrap();
    w
}

#[test]
fn golden_mreg_matches_the_fixture() {
    let bytes = fixture().finish().unwrap();
    assert_eq!(
        bytes,
        fixture().finish().unwrap(),
        "same entries, same bytes"
    );
    assert_eq!(&bytes[..4], &REGISTRY_MAGIC);
    assert_eq!(bytes.len() % 16, 0);
    // 32 B header, 6 entries and 2 redirects at 32 B, one 16 B package, the 81 B type table
    // padded to a 16 B boundary, the 32 B trailer.
    assert_eq!(bytes.len(), 432);
    // `EUC_BLESS=1` writes the golden after a deliberate format change; a person reviews it.
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::write(golden_path(), &bytes).unwrap();
    }
    let golden = std::fs::read(golden_path()).expect("tests/golden/fixture.mreg");
    assert_eq!(
        bytes, golden,
        "the .mreg layout changed; it is a format change (ADB spec)"
    );
}

#[test]
fn resolve_by_id() {
    let registry = RuntimeRegistry::from_bytes(fixture().finish().unwrap()).unwrap();
    assert_eq!(registry.len(), 6);
    assert_eq!(registry.packages(), &[PACKAGE]);
    assert_eq!(registry.package_index(PACKAGE), Some(0));
    assert_eq!(registry.package_index(7), None);
    let scene = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0001);
    let mesh = AssetId::derive(scene, "mesh/Body");
    let entry = registry.resolve(mesh).unwrap();
    assert_eq!(entry.id, mesh);
    assert!(entry.flags.contains(EntryFlags::SUB_ASSET));
    assert_eq!(registry.type_of(mesh), Some("euc.mesh"));
    assert_eq!(registry.type_of(scene), Some("euc.scene"));
    assert_eq!(registry.resolve(AssetId(42)), None);

    // A merged id and an older one that pointed at it both reach the texture.
    let texture = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0002);
    for old in [0x10, 0x11] {
        let id = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0000 | old);
        assert_eq!(registry.resolve(id).map(|e| e.id), Some(texture));
        assert_eq!(registry.type_of(id), Some("euc.texture"));
    }
    assert_eq!(registry.redirects().count(), 2);
    let ids: Vec<AssetId> = registry.entries().map(|e| e.id).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "sorted by id");

    // Through a file, as a game opens it.
    let dir = std::env::temp_dir().join(format!("euc_mreg_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("content.mreg");
    fixture().write_to(&path).unwrap();
    let opened = RuntimeRegistry::open(&path).unwrap();
    assert_eq!(opened.resolve(mesh), Some(entry));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn writer_refuses_bad_entries_and_redirects() {
    let mut w = RegistryWriter::new();
    w.package(PACKAGE).unwrap();
    assert!(w.package(PACKAGE).is_err(), "a package twice");
    assert!(w
        .add(AssetId::NONE, "euc.data", EntryFlags::default(), 0)
        .is_err());
    w.add(AssetId(1), "euc.data", EntryFlags::default(), 0)
        .unwrap();
    assert!(w
        .add(AssetId(1), "euc.data", EntryFlags::default(), 0)
        .is_err());
    assert!(w.add(AssetId(2), "", EntryFlags::default(), 0).is_err());
    assert!(w.redirect(AssetId(3), AssetId(3)).is_err());
    // A redirect from an id that still has an entry, and one that leads nowhere.
    let mut entry_and_redirect = w.clone();
    entry_and_redirect.redirect(AssetId(1), AssetId(5)).unwrap();
    assert!(entry_and_redirect.finish().is_err());
    let mut dangling = w.clone();
    dangling.redirect(AssetId(7), AssetId(8)).unwrap();
    assert!(dangling.finish().is_err());
    // A chain longer than the hop limit leads nowhere too.
    let mut long = w.clone();
    let hops = MAX_REDIRECT_HOPS as u128 + 1;
    for k in 0..hops {
        let to = if k == 0 { 1 } else { 100 + k - 1 };
        long.redirect(AssetId(100 + k), AssetId(to)).unwrap();
    }
    assert!(long.finish().is_err());
    // A hint past the package table.
    let mut far = w.clone();
    far.add(AssetId(9), "euc.data", EntryFlags::default(), 1)
        .unwrap();
    assert!(far.finish().is_err());
    let mut unlisted = RegistryWriter::new();
    unlisted
        .add(AssetId(1), "euc.data", EntryFlags::default(), 0)
        .unwrap();
    assert!(unlisted.finish().is_err(), "entries but no package");
    let empty = RuntimeRegistry::from_bytes(RegistryWriter::new().finish().unwrap()).unwrap();
    assert!(empty.is_empty());
}

/// A small xorshift: the robustness test's bytes are the same on every run.
struct Bytes(u64);

impl Bytes {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn same_entries_in_any_order_give_the_same_bytes() {
    let rows: Vec<(AssetId, &str)> = (1..=200u128)
        .map(|k| {
            (
                AssetId(k * 0x9E37_79B9),
                ["euc.mesh", "euc.data", "euc.audio"][k as usize % 3],
            )
        })
        .collect();
    let build = |order: &[usize]| {
        let mut w = RegistryWriter::new();
        w.package(PACKAGE).unwrap();
        for i in order {
            let (id, type_name) = rows[*i];
            w.add(id, type_name, EntryFlags::default(), 0).unwrap();
        }
        w.finish().unwrap()
    };
    let forward: Vec<usize> = (0..rows.len()).collect();
    let mut shuffled = forward.clone();
    let mut rng = Bytes(99);
    for i in (1..shuffled.len()).rev() {
        shuffled.swap(i, (rng.next() % (i as u64 + 1)) as usize);
    }
    assert_eq!(build(&forward), build(&shuffled));
}

/// `bytes` with its trailer hash recomputed, so the checks behind the hash see the change.
fn reseal(mut bytes: Vec<u8>) -> Vec<u8> {
    let body = bytes.len() - 32;
    let hash = blake3_of(&bytes[..body]);
    bytes[body..].copy_from_slice(&hash);
    bytes
}

#[test]
fn reader_refuses_bad_packages_behind_a_valid_hash() {
    let good = fixture().finish().unwrap();
    assert!(RuntimeRegistry::from_bytes(reseal(good.clone())).is_ok());
    // The first entry's hint past the one package.
    let mut far = good.clone();
    far[32 + 24..32 + 28].copy_from_slice(&1u32.to_le_bytes());
    assert!(RuntimeRegistry::from_bytes(reseal(far)).is_err());
    // Two packages with the same build id.
    let mut two = fixture();
    two.package(PACKAGE + 1).unwrap();
    let twice = two.finish().unwrap();
    let second = 32 + 8 * 32 + 16;
    let mut dup = twice.clone();
    dup[second..second + 16].copy_from_slice(&PACKAGE.to_le_bytes());
    assert!(RuntimeRegistry::from_bytes(reseal(twice)).is_ok());
    assert!(RuntimeRegistry::from_bytes(reseal(dup)).is_err());
    // No package table under six entries, with the offsets made consistent.
    let table = 32 + 8 * 32;
    let mut none: Vec<u8> = good[..table]
        .iter()
        .chain(&good[table + 16..])
        .copied()
        .collect();
    none[28..32].copy_from_slice(&0u32.to_le_bytes());
    none[16..24].copy_from_slice(&(table as u64).to_le_bytes());
    assert!(RuntimeRegistry::from_bytes(reseal(none)).is_err());
    // A type name no entry uses: the scene's entry moved to the next type (only the scene is
    // a scene).
    let mut unused = good.clone();
    let scene_row = (0..6)
        .map(|i| 32 + i * 32)
        .find(|at| {
            u128::from_le_bytes(good[*at..at + 16].try_into().unwrap())
                == 0x0193_0000_0000_7000_8000_0000_0000_0001
        })
        .unwrap();
    let scene_type = u32::from_le_bytes(good[scene_row + 16..scene_row + 20].try_into().unwrap());
    unused[scene_row + 16..scene_row + 20].copy_from_slice(&((scene_type + 1) % 6).to_le_bytes());
    assert!(RuntimeRegistry::from_bytes(reseal(unused)).is_err());
}

#[test]
fn random_bytes_are_refused_without_panicking() {
    let good = fixture().finish().unwrap();
    let mut rng = Bytes(0x9E37_79B9_7F4A_7C15);
    // Every cut of the file.
    for len in 0..good.len() {
        assert!(
            RuntimeRegistry::from_bytes(good[..len].to_vec()).is_err(),
            "cut at {len}"
        );
    }
    // Single-byte changes anywhere.
    for at in 0..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 1 + (rng.next() % 255) as u8;
        assert!(RuntimeRegistry::from_bytes(bad).is_err(), "byte {at}");
    }
    // Noise, with and without a valid header and trailer hash, so the checks behind the hash
    // run on garbage too.
    for round in 0..2000 {
        let len = (rng.next() % 600) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        if round % 2 == 0 && len >= 64 {
            bytes[..4].copy_from_slice(&REGISTRY_MAGIC);
            bytes[4..6].copy_from_slice(&1u16.to_le_bytes());
            bytes[6..8].fill(0);
            bytes[8..12].copy_from_slice(&((rng.next() % 4) as u32).to_le_bytes());
            bytes[12..16].copy_from_slice(&((rng.next() % 3) as u32).to_le_bytes());
            let packages = rng.next() % 3;
            let rows = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as u64
                + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as u64;
            bytes[16..24].copy_from_slice(&(32 + rows * 32 + packages * 16).to_le_bytes());
            bytes[24..28].copy_from_slice(&((rng.next() % 4) as u32).to_le_bytes());
            bytes[28..32].copy_from_slice(&(packages as u32).to_le_bytes());
            bytes = reseal(bytes);
        }
        if let Ok(registry) = RuntimeRegistry::from_bytes(bytes) {
            // Anything that passes answers lookups without panicking.
            for entry in registry.entries() {
                assert_eq!(registry.resolve(entry.id), Some(entry));
            }
        }
    }
}

/// A row as the file lists it: `(id, type index, flags, package hint)`.
type FileRow = (AssetId, u32, u32, u32);

/// A registry of `n` random ids over three packages and five types, and its rows as the file
/// lists them.
fn random_registry(n: usize, seed: u64) -> (Vec<u8>, Vec<FileRow>) {
    let mut w = RegistryWriter::new();
    for p in 0..3 {
        w.package(PACKAGE + p).unwrap();
    }
    let mut rng = Bytes(seed);
    let types = ["euc.a", "euc.b", "euc.c", "euc.d", "euc.e"];
    let mut added = 0;
    while added < n {
        let id = AssetId((rng.next() as u128) << 64 | rng.next() as u128);
        let flags = EntryFlags((rng.next() % 2) as u32);
        let hint = (rng.next() % 3) as u32;
        // Every type is used once there are five entries; below that, only the first few.
        let type_name = types[added % types.len()];
        if id != AssetId::NONE && w.add(id, type_name, flags, hint).is_ok() {
            added += 1;
        }
    }
    let bytes = w.finish().unwrap();
    let rows = (0..n)
        .map(|i| {
            let at = 32 + 32 * i;
            let word = |o: usize| u32::from_le_bytes(bytes[at + o..at + o + 4].try_into().unwrap());
            (
                AssetId(u128::from_le_bytes(bytes[at..at + 16].try_into().unwrap())),
                word(16),
                word(20),
                word(24),
            )
        })
        .collect();
    (bytes, rows)
}

#[test]
fn lookups_match_a_linear_scan() {
    let check = |n: usize, seed: u64, misses: usize| {
        let (bytes, rows) = random_registry(n, seed);
        let registry = RuntimeRegistry::from_bytes(bytes).unwrap();
        assert_eq!(registry.len(), n);
        assert_eq!(registry.is_empty(), n == 0);
        // `entries()` is in the file's order.
        let entries: Vec<FileRow> = registry
            .entries()
            .map(|e| (e.id, e.type_index, e.flags.0, e.package_hint))
            .collect();
        assert_eq!(entries, rows, "n = {n}");
        // Every id resolves to the row a linear scan of the file finds.
        let scan = |id: AssetId| rows.iter().find(|row| row.0 == id).copied();
        let probe = |id: AssetId| {
            let found = registry
                .resolve(id)
                .map(|e| (e.id, e.type_index, e.flags.0, e.package_hint));
            assert_eq!(found, scan(id), "n = {n}, {id}");
        };
        for (id, ..) in &rows {
            probe(*id);
            // Its neighbours, which are misses unless they are entries too.
            probe(AssetId(id.0.wrapping_add(1)));
            probe(AssetId(id.0.wrapping_sub(1)));
        }
        probe(AssetId(1));
        probe(AssetId(u128::MAX));
        let mut rng = Bytes(seed ^ 0xFFFF);
        let sorted: Vec<AssetId> = rows.iter().map(|row| row.0).collect();
        for _ in 0..misses {
            let id = AssetId((rng.next() as u128) << 64 | rng.next() as u128);
            if sorted.binary_search(&id).is_err() {
                assert_eq!(registry.resolve(id), None, "n = {n}");
            }
        }
    };
    for n in 0..=70 {
        check(n, 1 + n as u64, 200);
    }
    let (bytes, rows) = random_registry(100_000, 77);
    let registry = RuntimeRegistry::from_bytes(bytes).unwrap();
    assert!(registry
        .entries()
        .map(|e| (e.id, e.type_index, e.flags.0, e.package_hint))
        .eq(rows.iter().copied()));
    for (id, type_index, flags, hint) in &rows {
        let entry = registry.resolve(*id).unwrap();
        assert_eq!(
            (
                entry.id,
                entry.type_index,
                entry.flags.0,
                entry.package_hint
            ),
            (*id, *type_index, *flags, *hint)
        );
    }
    let sorted: Vec<AssetId> = rows.iter().map(|row| row.0).collect();
    let mut rng = Bytes(0xADB07);
    let mut misses = 0;
    while misses < 10_000 {
        let id = AssetId((rng.next() as u128) << 64 | rng.next() as u128);
        if sorted.binary_search(&id).is_err() {
            assert_eq!(registry.resolve(id), None);
            misses += 1;
        }
    }
}

fn blake3_of(bytes: &[u8]) -> [u8; 32] {
    euc_asset_db::ContentHash::of(bytes).0
}

/// `bench_mreg_resolve`: resolves of 100,000 ids against a 100,000-asset registry, as ns per
/// resolve. The spec's target is 100 ns (`docs/game-engine/modules/assets/asset-database.md`).
#[test]
#[ignore = "a benchmark"]
#[allow(clippy::disallowed_methods)] // Times resolves on the wall clock; not sim code.
fn bench_mreg_resolve() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut w = RegistryWriter::new();
    w.package(PACKAGE).unwrap();
    let mut rng = Bytes(7);
    let mut ids = Vec::new();
    for k in 0..100_000u32 {
        let id = AssetId((rng.next() as u128) << 64 | rng.next() as u128);
        let type_name = ["euc.mesh", "euc.texture", "euc.audio"][k as usize % 3];
        w.add(id, type_name, EntryFlags::default(), 0).unwrap();
        ids.push(id);
    }
    let registry = RuntimeRegistry::from_bytes(w.finish().unwrap()).unwrap();
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let started = std::time::Instant::now();
            for id in &ids {
                std::hint::black_box(registry.resolve(*id));
            }
            started.elapsed().as_secs_f64() * 1e9 / ids.len() as f64
        })
        .collect();
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_mreg_resolve"),
        "ns",
        &samples,
    );
}
