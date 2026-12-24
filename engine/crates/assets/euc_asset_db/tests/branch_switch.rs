//! ADB-12: a branch switch updates the database from its list of changed paths, and gives what
//! a fresh open gives.

#[path = "support/corpus.rs"]
mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use euc_asset_db::{
    meta_path_for, metrics, types, AssetDb, AssetId, AssetQuery, AssetRecord, AssetRecordChanged,
    ContentHash, DbSettings, DeclaredRef, EdgeKind, EdgeMask, ImporterMeta, MetaFile, MetadataMap,
    RefreshStats, CACHE_PATH, SOURCE_HASH_CACHE_PATH,
};
use euc_reflect::settings::SettingValue;
use support::{corpus, write_aged, write_files, Rng, PLANTED};

/// Assets in the folder `xtask ci` switches: an unoptimised build takes over a minute to open
/// [`LARGE`] twice.
const SMALL: usize = 20_000;
/// Assets in the folder the module spec names, which the benches switch and check the same way.
const LARGE: usize = 100_000;
/// Paths the switch changes.
const SWITCH: usize = 1_000;
const SEED: u64 = 0x0adb_0012;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc_adb12_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(root: &Path) -> AssetDb {
    AssetDb::open(root, DbSettings::default()).unwrap()
}

/// A fresh open with every source hashed.
fn open_hashed(root: &Path) -> AssetDb {
    let mut db = open(root);
    db.refresh_source_hashes();
    db
}

fn caches(root: &Path) -> [Vec<u8>; 2] {
    [CACHE_PATH, SOURCE_HASH_CACHE_PATH].map(|cache| std::fs::read(root.join(cache)).unwrap())
}

/// Everything two databases over the same folder must agree on.
fn assert_same(a: &AssetDb, b: &AssetDb, what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    for (a, b) in a.records().zip(b.records()) {
        assert_eq!(a, b, "{what}");
    }
    for record in a.records() {
        assert_eq!(
            a.graph().edges(record.id),
            b.graph().edges(record.id),
            "{what}"
        );
        assert_eq!(
            a.graph().dependents(record.id, EdgeMask::ALL),
            b.graph().dependents(record.id, EdgeMask::ALL),
            "{what}"
        );
        let path = record.source_path.as_deref().unwrap();
        assert_eq!(a.by_path(path), Some(record.id), "{what}");
    }
    assert_eq!(a.graph().cook_cycles(), b.graph().cook_cycles(), "{what}");
    assert_eq!(
        a.graph().cook_cycles(),
        a.graph().cycles(EdgeMask::COOK),
        "{what}"
    );
    assert_eq!(a.duplicates(), b.duplicates(), "{what}");
    let sorted = |db: &AssetDb| db.problems().iter().cloned().collect::<BTreeSet<_>>();
    assert_eq!(sorted(a), sorted(b), "{what}");
}

fn read_meta(root: &Path, rel: &str) -> MetaFile {
    MetaFile::read(&meta_path_for(&root.join(rel))).unwrap()
}

fn write_meta(root: &Path, rel: &str, meta: &MetaFile, secs: u64) {
    let text = meta.to_text().unwrap();
    write_aged(&meta_path_for(&root.join(rel)), text.as_bytes(), secs);
}

fn meta_rel(rel: &str) -> String {
    format!("{rel}.meta")
}

/// Changes the folder at `root` as a switch to another branch does, touching about `count`
/// paths, and returns them: retagged and re-pointed sidecars (some closing or opening cook
/// cycles), edited sources, removed, added and renamed assets. `paths` is kept up to date.
fn switch(root: &Path, paths: &mut Vec<String>, count: usize, seed: u64, secs: u64) -> Vec<String> {
    let mut rng = Rng::new(seed);
    let mut changed = BTreeSet::new();
    let mut touched = BTreeSet::new();
    let mut at = 0;
    while changed.len() < count {
        at += 1;
        let i = rng.below(paths.len());
        let rel = paths[i].clone();
        if !touched.insert(rel.clone()) {
            continue;
        }
        let source = root.join(&rel);
        match at % 10 {
            0..=3 => {
                let mut meta = read_meta(root, &rel);
                meta.tags = vec!["branch".into(), format!("tag{}", rng.below(9))];
                write_meta(root, &rel, &meta, secs);
                changed.insert(meta_rel(&rel));
            }
            4 | 5 => {
                let mut meta = read_meta(root, &rel);
                // A build edge to a random asset, or to one that already needs this one.
                let other = paths[rng.below(paths.len())].clone();
                let other = match touched.contains(&other) {
                    true => continue,
                    false => read_meta(root, &other),
                };
                let back = other.references.first().map(|r| r.id).unwrap_or(other.id);
                meta.references = vec![
                    DeclaredRef {
                        id: back,
                        kind: EdgeKind::Build,
                    },
                    DeclaredRef {
                        id: other.id,
                        kind: EdgeKind::Hard,
                    },
                ];
                write_meta(root, &rel, &meta, secs);
                changed.insert(meta_rel(&rel));
            }
            6 | 7 => {
                write_aged(&source, format!("branch {seed} {at}").as_bytes(), secs);
                changed.insert(rel);
            }
            8 => {
                std::fs::remove_file(&source).unwrap();
                std::fs::remove_file(meta_path_for(&source)).unwrap();
                paths.swap_remove(i);
                changed.extend([meta_rel(&rel), rel]);
            }
            _ => {
                // A rename: the sidecar moves with its id. And a new asset where it was
                // half of the time.
                let to = format!("branch/{seed}_{at}.png");
                std::fs::create_dir_all(root.join("branch")).unwrap();
                let meta = read_meta(root, &rel);
                std::fs::remove_file(&source).unwrap();
                std::fs::remove_file(meta_path_for(&source)).unwrap();
                write_aged(&root.join(&to), format!("moved {at}").as_bytes(), secs);
                write_meta(root, &to, &meta, secs);
                if at % 20 == 9 {
                    let mut fresh = meta.clone();
                    fresh.id = support::corpus_id(seed, at as u64);
                    write_aged(&source, format!("new {at}").as_bytes(), secs);
                    write_meta(root, &rel, &fresh, secs);
                } else {
                    paths.swap_remove(i);
                }
                paths.push(to.clone());
                changed.extend([meta_rel(&rel), rel, meta_rel(&to), to]);
            }
        }
    }
    changed.into_iter().collect()
}

/// Checks that `db`, refreshed after a switch under `root`, and the two caches it wrote are
/// what an open with no cache gives, over the assets at `paths`.
fn assert_equals_a_fresh_open(db: &AssetDb, root: &Path, paths: &[String]) {
    let refreshed = caches(root);
    for cache in [CACHE_PATH, SOURCE_HASH_CACHE_PATH] {
        std::fs::remove_file(root.join(cache)).unwrap();
    }
    let fresh = open_hashed(root);
    assert!(!fresh.open_stats().cache_valid);
    assert_eq!(fresh.len(), paths.len());
    assert_same(db, &fresh, "the switch");
    // So the next open reads no sidecar and no source.
    assert!(refreshed == caches(root), "the same cache files");
    for words in ["branch tag3", "textures 000", "png"] {
        let found = |db: &AssetDb| db.search_text(words, &AssetQuery::default(), 50);
        assert_eq!(found(db), found(&fresh), "{words}");
    }
}

/// 1,000 changed paths, listed as version control would.
#[test]
fn a_switch_equals_a_fresh_open() {
    let scratch = Scratch::new("equals");
    let root = &scratch.0;
    let one = corpus(SMALL, SEED);
    let mut paths = write_files(&one, root);
    let mut db = open_hashed(root);
    assert_eq!(db.len(), SMALL);
    assert_eq!(db.graph().cook_cycles(), one.planted);

    let changed = switch(root, &mut paths, SWITCH, 7, 2_000);
    let stats = db.refresh_paths(&changed);
    assert!(stats.added > 0 && stats.changed > 0 && stats.removed > 0);
    assert!(stats.sidecars_read <= changed.len(), "{stats:?}");
    assert!(stats.sources_hashed < changed.len(), "{stats:?}");
    assert!(!stats.upkeep.full_pass, "{stats:?}");
    assert_ne!(db.graph().cook_cycles().len(), PLANTED, "cycles changed");
    assert_equals_a_fresh_open(&db, root, &paths);
}

/// Many small switches over few files, with the states a merge can leave: a copied id, a
/// sidecar with no source, a source with no sidecar, one that does not parse, and files that
/// swapped names.
#[test]
fn random_switches_equal_a_fresh_open() {
    let scratch = Scratch::new("random");
    let root = &scratch.0;
    let mut rng = Rng::new(12);
    let mut db = open_hashed(root);
    let names: Vec<String> = ["a", "a-b", "a/x", "b"]
        .iter()
        .flat_map(|dir| (0..4).map(move |i| format!("{dir}/{i}.png")))
        .collect();
    for dir in ["a/x", "a-b", "b"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let mut seen_duplicates = 0;
    let mut seen_problems = 0;
    for round in 0..150u64 {
        let mut changed = Vec::new();
        for _ in 0..1 + rng.below(5) {
            let rel = names[rng.below(names.len())].clone();
            let other = names[rng.below(names.len())].clone();
            let (source, sidecar) = (root.join(&rel), meta_path_for(&root.join(&rel)));
            let secs = 1_000 + round;
            match rng.below(8) {
                0 => {
                    let _ = std::fs::remove_file(&source);
                    changed.push(rel);
                }
                1 => {
                    let _ = std::fs::remove_file(&sidecar);
                    changed.push(meta_rel(&rel));
                }
                2 => {
                    write_aged(&sidecar, b"<<<<<<< ours", secs);
                    changed.push(meta_rel(&rel));
                }
                3 if meta_path_for(&root.join(&other)).is_file() => {
                    // A copy in the file system: two sidecars with one id.
                    write_aged(&source, b"a copy", secs);
                    std::fs::copy(meta_path_for(&root.join(&other)), &sidecar).unwrap();
                    changed.extend([rel.clone(), meta_rel(&rel)]);
                }
                4 if sidecar.is_file() && rel != other => {
                    // The two swap places, or one moves.
                    let from = [source.clone(), sidecar.clone()];
                    let to = [root.join(&other), meta_path_for(&root.join(&other))];
                    for (from, to) in from.iter().zip(&to) {
                        let (a, b) = (std::fs::read(from), std::fs::read(to));
                        let _ = std::fs::remove_file(from);
                        let _ = std::fs::remove_file(to);
                        if let Ok(a) = a {
                            write_aged(to, &a, secs);
                        }
                        if let Ok(b) = b {
                            write_aged(from, &b, secs);
                        }
                    }
                    changed.extend([meta_rel(&rel), rel, meta_rel(&other), other]);
                }
                _ => {
                    let id = match MetaFile::read(&sidecar) {
                        Ok(meta) if rng.below(4) > 0 => meta.id,
                        _ => support::corpus_id(round, rng.next()),
                    };
                    let mut meta = MetaFile::new(id, types::TEXTURE, ImporterMeta::default());
                    meta.tags = vec![format!("t{}", rng.below(3))];
                    let ids: Vec<AssetId> = db.records().map(|r| r.id).collect();
                    if !ids.is_empty() && rng.below(3) > 0 {
                        meta.references.push(DeclaredRef {
                            id: rng.pick(&ids),
                            kind: EdgeKind::Hard,
                        });
                    }
                    write_aged(&source, format!("b{}", rng.below(4)).as_bytes(), secs);
                    write_meta(root, &rel, &meta, secs);
                    changed.extend([rel.clone(), meta_rel(&rel)]);
                }
            }
        }
        // Who a fresh open says keeps each id two sidecars claim, before the refresh settles
        // it on disk.
        let before = AssetDb::open_read_only(root, DbSettings::default()).unwrap();
        let claims = |db: &AssetDb| -> BTreeSet<String> {
            db.problems()
                .iter()
                .filter_map(|p| Some(p.split_once(" already has")?.0.to_string()))
                .collect()
        };
        db.refresh_paths(&changed);
        for claim in &claims(&before) {
            assert!(claims(&db).contains(claim), "round {round}: {claim}");
            seen_duplicates += 1;
        }
        let keep: Vec<(String, AssetId)> = before
            .records()
            .filter(|r| r.validation.is_empty())
            .map(|r| (r.source_path.clone().unwrap(), r.id))
            .collect();
        for (path, id) in keep {
            assert_eq!(db.by_path(&path), Some(id), "round {round}: {path}");
        }
        // The refresh wrote the fresh ids back, so an open now lists no duplicate. The rest is
        // the same.
        let fresh = open_hashed(root);
        seen_problems += fresh.problems().len();
        let touched: Vec<String> = names.iter().map(|rel| meta_rel(rel)).collect();
        db.refresh_paths(&touched);
        assert_same(&db, &fresh, &format!("round {round}: {changed:?}"));
        assert_eq!(caches(root), {
            let _ = open_hashed(root);
            caches(root)
        });
    }
    assert!(seen_duplicates > 5 && seen_problems > 20);
}

fn png(root: &Path, rel: &str, id: AssetId, bytes: &[u8]) {
    std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
    write_aged(&root.join(rel), bytes, 1_000);
    let meta = MetaFile::new(id, types::TEXTURE, ImporterMeta::default());
    write_meta(root, rel, &meta, 1_000);
}

/// What the pipeline extracted stays through a refresh, follows a rename, and goes with the
/// asset; the change events say what happened.
#[test]
fn extracted_data_follows_the_asset() {
    let scratch = Scratch::new("extracted");
    let root = &scratch.0;
    let id = |n| support::corpus_id(1, n);
    png(root, "a/one.png", id(1), b"one");
    png(root, "a/two.png", id(2), b"two");
    png(root, "a/three.png", id(3), b"three");
    let mut db = open_hashed(root);
    let part = db.upsert_sub_asset(id(1), "part/0", types::TEXTURE, "part");
    let lost = db.upsert_sub_asset(id(2), "part/0", types::TEXTURE, "part");
    let metadata = MetadataMap::from([(metrics::TEXTURE_PX.to_string(), SettingValue::Int(2048))]);
    db.set_metadata(id(1), metadata.clone());
    db.set_edges(id(1), &[(id(3), EdgeKind::Hard)]);
    db.take_changes();

    std::fs::create_dir_all(root.join("b")).unwrap();
    for (from, to) in [
        ("a/one.png", "b/uno.png"),
        ("a/one.png.meta", "b/uno.png.meta"),
    ] {
        std::fs::rename(root.join(from), root.join(to)).unwrap();
    }
    std::fs::remove_file(root.join("a/two.png")).unwrap();
    // Only the new path of the rename is listed: the old one is looked at because its record
    // has the id.
    let changed = ["b/uno.png", "a/two.png", "a/three.png"].map(String::from);
    let stats = db.refresh_paths(&changed);
    assert_eq!(
        (stats.added, stats.changed, stats.removed, stats.unchanged),
        (0, 1, 1, 1),
        "{stats:?}"
    );
    let record: &AssetRecord = db.get(id(1)).unwrap();
    assert_eq!(record.source_path.as_deref(), Some("b/uno.png"));
    assert_eq!(record.metadata, metadata);
    assert_eq!(record.source_hash, Some(ContentHash::of(b"one")));
    assert_eq!(db.graph().edges(id(1)), [(id(3), EdgeKind::Hard)]);
    assert_eq!(db.by_path("a/one.png"), None);
    assert!(db.get(id(2)).is_none() && db.get(lost).is_none());
    let words = |words: &str| -> Vec<AssetId> {
        let hits = db.search_text(words, &AssetQuery::default(), 9);
        hits.iter().map(|hit| hit.id).collect()
    };
    assert_eq!(
        words("uno part"),
        [part],
        "a sub-asset is found by its new path"
    );
    assert_eq!(words("uno 2048px"), [id(1)]);
    assert!(words("one").is_empty() && words("two").is_empty());
    let changes = db.take_changes();
    assert!(changes.contains(&AssetRecordChanged::Moved {
        id: id(1),
        from: "a/one.png".into(),
        to: "b/uno.png".into()
    }));
    assert!(changes.contains(&AssetRecordChanged::Deleted(id(2))));
    assert_eq!(changes.len(), 3, "{changes:?}");
}

/// Paths a scan would not reach change nothing, and a read-only database writes nothing.
#[test]
fn a_refresh_reaches_only_what_an_open_reaches() {
    let scratch = Scratch::new("reach");
    let root = &scratch.0;
    let id = |n| support::corpus_id(2, n);
    png(root, "a/one.png", id(1), b"one");
    let mut db = AssetDb::open_read_only(root, DbSettings::default()).unwrap();
    png(root, "target/two.png", id(2), b"two");
    png(root, ".hidden/three.png", id(3), b"three");
    png(root, "a/four.png", id(4), b"four");
    let mut changed: Vec<String> = [
        "target/two.png",
        ".hidden/three.png.meta",
        "../four.png",
        "/a/four.png",
        "",
        "a",
    ]
    .map(String::from)
    .to_vec();
    #[cfg(unix)]
    {
        let outside = Scratch::new("reach_outside");
        png(&outside.0, "five.png", id(5), b"five");
        std::os::unix::fs::symlink(&outside.0, root.join("linked")).unwrap();
        changed.push("linked/five.png".into());
        assert_eq!(db.refresh_paths(&changed), RefreshStats::default());
    }
    assert_eq!(db.refresh_paths(&changed), RefreshStats::default());
    assert_eq!(db.len(), 1);
    changed.push("./a//four.png".into());
    assert_eq!(db.refresh_paths(&changed).added, 1);
    assert_eq!(db.by_path("a/four.png"), Some(id(4)));
    assert!(!root.join(CACHE_PATH).exists() && !root.join(SOURCE_HASH_CACHE_PATH).exists());
    assert_eq!(
        AssetDb::new().refresh_paths(&changed),
        RefreshStats::default(),
        "no folder"
    );
}

/// A cache entry that changed in the clock tick its cache was written in stays untrusted when
/// a refresh writes the cache again later.
#[test]
fn a_refresh_does_not_settle_a_racy_entry() {
    let scratch = Scratch::new("racy");
    let root = &scratch.0;
    png(root, "one.png", support::corpus_id(3, 1), b"one");
    png(root, "two.png", support::corpus_id(3, 2), b"two");
    let mut db = open_hashed(root);
    // As if both caches had been written in the tick the files changed in.
    for cache in [CACHE_PATH, SOURCE_HASH_CACHE_PATH] {
        let bytes = std::fs::read(root.join(cache)).unwrap();
        write_aged(&root.join(cache), &bytes, 1_000);
    }
    // The same size, in the same tick, and in nobody's list.
    let mut meta = read_meta(root, "one.png");
    let size = |root: &Path| std::fs::metadata(root.join("one.png.meta")).unwrap().len();
    let old = size(root);
    meta.type_id = types::TEXTURE.replace("texture", "terrain");
    write_meta(root, "one.png", &meta, 1_000);
    assert_eq!(size(root), old);
    write_aged(&root.join("one.png"), b"uno", 1_000);
    db.refresh_paths(&["two.png".to_string()]);
    let mut again = open(root);
    assert_eq!((again.open_stats().cached, again.open_stats().read), (1, 1));
    assert_eq!(again.refresh_source_hashes().hashed, 1);
    let id = again.by_path("one.png").unwrap();
    assert_eq!(again.get(id).unwrap().type_id, "euc.terrain");
    assert_eq!(
        again.get(id).unwrap().source_hash,
        Some(ContentHash::of(b"uno"))
    );
}

// ----- the benches the perf gate runs -----

/// Wall time of `body` in milliseconds.
#[allow(clippy::disallowed_methods)] // Times a bench on the wall clock; not sim code.
fn timed_ms<T>(body: impl FnOnce() -> T) -> (T, f64) {
    let started = std::time::Instant::now();
    let out = std::hint::black_box(body());
    (out, started.elapsed().as_secs_f64() * 1000.0)
}

/// `refresh_paths` after a switch of about `count` paths in a folder of 100,000 assets, each
/// sample another switch, in ms. The switch itself, version control's work, is not timed. After
/// the last one the database must equal a fresh open. The caller holds the bench lock.
fn bench_switches(name: &str, count: usize) {
    let scratch = Scratch::new(name);
    let root = &scratch.0;
    let one = corpus(LARGE, SEED);
    let mut paths = write_files(&one, root);
    drop(one);
    let mut db = open_hashed(root);
    assert_eq!(db.len(), LARGE);
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count() as u64)
        .map(|k| {
            let changed = switch(root, &mut paths, count, 100 + k, 2_000 + k);
            assert!((count..count + 4).contains(&changed.len()));
            let (stats, ms) = timed_ms(|| db.refresh_paths(&changed));
            assert!(stats.sidecars_read > count / 2, "{stats:?}");
            assert_eq!(db.len(), paths.len());
            ms
        })
        .collect();
    assert_equals_a_fresh_open(&db, root, &paths);
    euc_verify_harness::bench::record(
        &format!("{}::{name}", env!("CARGO_PKG_NAME")),
        "ms",
        &samples,
    );
}

/// `bench_incremental_1k`: a refresh from 1,000 changed paths, folder of 100,000 assets.
#[test]
#[ignore = "a benchmark; writes 200,000 small files"]
fn bench_incremental_1k() {
    let _alone = euc_verify_harness::bench::exclusive();
    bench_switches("bench_incremental_1k", SWITCH);
}

/// `bench_branch_switch`: a refresh from 10,000 changed paths, folder of 100,000 assets.
#[test]
#[ignore = "a benchmark; writes 200,000 small files"]
fn bench_branch_switch() {
    let _alone = euc_verify_harness::bench::exclusive();
    bench_switches("bench_branch_switch", 10_000);
}
