//! The dependency graph and the runtime registry at scale (ADB-07): correctness on a seeded
//! 50,000-asset corpus, run by every `xtask ci`, and the 5M-asset benches the perf gate runs
//! (`#[ignore]`d; `--release --test-threads=1`).

#[path = "support/corpus.rs"]
mod support;

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use euc_asset_db::{AssetId, EdgeKind, EdgeMask, RuntimeRegistry};
use support::{corpus, Corpus, Rng, CELL_CLOSURE, PLANTED};

/// The correctness corpus `xtask ci` runs.
const SMALL: usize = 50_000;
/// The bench corpus.
const LARGE: usize = 5_000_000;
const SEED: u64 = 0x0adb_0007;

#[test]
fn the_corpus_is_the_same_from_one_seed() {
    let one = corpus(SMALL, SEED);
    let two = corpus(SMALL, SEED);
    assert_eq!(one.registry_bytes, two.registry_bytes);
    assert_eq!(one.all().collect::<Vec<_>>(), two.all().collect::<Vec<_>>());
    for id in one.all() {
        assert_eq!(one.graph.edges(id), two.graph.edges(id));
    }
    assert_eq!(
        (one.hot_texture, one.bench_cell, &one.planted),
        (two.hot_texture, two.bench_cell, &two.planted)
    );
    assert_ne!(
        corpus(SMALL, SEED + 1).registry_bytes,
        one.registry_bytes,
        "another seed, another corpus"
    );

    // The mix.
    assert_eq!(one.len(), SMALL);
    assert_eq!(
        [
            one.textures.len(),
            one.materials.len(),
            one.meshes.len(),
            one.scenes.len(),
            one.cells.len()
        ],
        [25_000, 10_000, 9_000, 5_000, 1_000]
    );
    let distinct: BTreeSet<AssetId> = one.all().collect();
    assert_eq!(distinct.len(), SMALL);
    assert!(!distinct.contains(&AssetId::NONE));
    let graph = &one.graph;
    let kind_of = |set: &[AssetId]| set.iter().copied().collect::<BTreeSet<_>>();
    let (textures, materials, meshes, scenes) = (
        kind_of(&one.textures),
        kind_of(&one.materials),
        kind_of(&one.meshes),
        kind_of(&one.scenes),
    );
    for id in &one.textures {
        assert!(graph.edges(*id).is_empty());
    }
    for id in &one.materials {
        let edges = graph.edges(*id);
        assert!((1..=5).contains(&edges.len()));
        assert!(edges
            .iter()
            .all(|(to, kind)| *kind == EdgeKind::Hard && textures.contains(to)));
    }
    assert_eq!(
        graph.dependents(one.hot_texture, EdgeMask::ALL).len(),
        one.materials.len() / 100
    );
    for id in &one.meshes {
        let edges = graph.edges(*id);
        let hard = edges.iter().filter(|(_, k)| *k == EdgeKind::Hard).count();
        assert!((1..=3).contains(&hard));
        assert!(edges.iter().all(|(to, kind)| match kind {
            EdgeKind::Hard => materials.contains(to),
            EdgeKind::Build => textures.contains(to) || meshes.contains(to),
            EdgeKind::Soft => false,
        }));
    }
    for id in &one.scenes {
        let edges = graph.edges(*id);
        assert!(edges.iter().all(|(to, kind)| match kind {
            EdgeKind::Hard => meshes.contains(to),
            EdgeKind::Soft => scenes.contains(to),
            EdgeKind::Build => false,
        }));
    }
    for id in &one.cells {
        assert!(graph
            .edges(*id)
            .iter()
            .all(|(to, kind)| *kind == EdgeKind::Hard && scenes.contains(to)));
    }
    let closure = graph.closure(&[one.bench_cell], EdgeMask::HARD, u32::MAX);
    assert!(closure.len() >= CELL_CLOSURE, "{}", closure.len());

    // The planted cycles are exactly the cook cycles, kept up to date while it was built and
    // equal to a full pass; the soft ones are none of them.
    assert_eq!(one.planted.len(), PLANTED);
    assert_eq!(graph.cook_cycles(), one.planted);
    assert_eq!(graph.cycles(EdgeMask::COOK), one.planted);
    let soft = graph.cycles(EdgeMask::SOFT);
    for cycle in &one.soft_planted {
        assert!(soft.iter().any(|c| cycle.iter().all(|id| c.contains(id))));
        assert!(!graph.on_cook_cycle(cycle[0]));
    }
}

#[test]
fn incremental_cycles_hold_on_the_corpus() {
    let mut one = corpus(SMALL, SEED);
    let mut rng = Rng::new(17);
    let mut counts = BTreeSet::new();
    for batch in 0..10 {
        let before = one.graph.cook_cycles();
        one.graph.begin_batch();
        for _ in 0..100 {
            let edit = random_edit(&one, &mut rng);
            one.graph.set_edges(edit.0, &edit.1);
        }
        assert_eq!(
            one.graph.cook_cycles(),
            before,
            "answers for before the batch"
        );
        let upkeep = one.graph.end_batch();
        assert!(!upkeep.full_pass);
        assert!(upkeep.changed > 0 && upkeep.changed <= 100);
        let full = one.graph.cycles(EdgeMask::COOK);
        assert_eq!(one.graph.cook_cycles(), full, "batch {batch}");
        counts.insert(full.len());
    }
    assert!(
        counts.len() > 1,
        "the edits made and broke cycles: {counts:?}"
    );
}

/// One edit of the kinds a project makes, some of which close or open cook cycles: a
/// material's textures, a texture that names one of its materials, a mesh's build edges to
/// other meshes (or none, which opens a planted cycle), and a scene's soft edges.
fn random_edit(one: &Corpus, rng: &mut Rng) -> (AssetId, Vec<(AssetId, EdgeKind)>) {
    match rng.below(5) {
        0 => {
            let material = rng.pick(&one.materials);
            let edges = (0..1 + rng.below(4))
                .map(|_| (rng.pick(&one.textures), EdgeKind::Hard))
                .collect();
            (material, edges)
        }
        1 => {
            let material = rng.pick(&one.materials);
            match one.graph.dependencies(material, EdgeMask::HARD).first() {
                Some(texture) => (*texture, vec![(material, EdgeKind::Hard)]),
                None => (material, Vec::new()),
            }
        }
        2 => {
            let texture = rng.pick(&one.textures);
            (texture, Vec::new())
        }
        3 => {
            let mesh = rng.pick(&one.meshes);
            let mut edges: Vec<(AssetId, EdgeKind)> = one
                .graph
                .edges(mesh)
                .into_iter()
                .filter(|(_, kind)| *kind == EdgeKind::Hard)
                .collect();
            for _ in 0..rng.below(3) {
                edges.push((rng.pick(&one.meshes), EdgeKind::Build));
            }
            (mesh, edges)
        }
        _ => {
            let scene = rng.pick(&one.scenes);
            let mut edges: Vec<(AssetId, EdgeKind)> = one
                .graph
                .edges(scene)
                .into_iter()
                .filter(|(_, kind)| *kind == EdgeKind::Hard)
                .collect();
            edges.push((rng.pick(&one.scenes), EdgeKind::Soft));
            (scene, edges)
        }
    }
}

// ----- the 5M-asset benches -----

/// The 5M corpus every bench shares, built once by the first bench that needs it (about 6 GB).
#[allow(clippy::disallowed_methods)] // Reports the build time; not sim code.
fn large() -> MutexGuard<'static, Corpus> {
    static LARGE_CORPUS: OnceLock<Mutex<Corpus>> = OnceLock::new();
    LARGE_CORPUS
        .get_or_init(|| {
            let started = std::time::Instant::now();
            let built = corpus(LARGE, SEED);
            println!(
                "5M corpus built in {:.1} s",
                started.elapsed().as_secs_f64()
            );
            Mutex::new(built)
        })
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The 5M corpus's shape, which every bench asserts before it times anything.
fn assert_large_shape(one: &Corpus) {
    assert_eq!(one.len(), LARGE);
    assert_eq!(one.materials.len(), 1_000_000);
    assert_eq!(one.graph.cook_cycles().len(), PLANTED);
    assert_eq!(one.graph.cook_cycles(), one.planted);
}

/// Wall time of `body` in milliseconds.
#[allow(clippy::disallowed_methods)] // Times a bench on the wall clock; not sim code.
fn timed_ms<T>(body: impl FnOnce() -> T) -> (T, f64) {
    let started = std::time::Instant::now();
    let out = std::hint::black_box(body());
    (out, started.elapsed().as_secs_f64() * 1000.0)
}

fn record(name: &str, unit: &str, samples: &[f64]) {
    euc_verify_harness::bench::record(
        &format!("{}::{name}", env!("CARGO_PKG_NAME")),
        unit,
        samples,
    );
}

/// `bench_cycles_edit_5m`: one asset's edges changed with cycle upkeep, outside a batch, on the
/// 5M-asset graph, as ms per edit over 1,000 edits a sample. Every 50th edit closes a cycle (a
/// texture that names a material using it) and the next opens it; the rest add a texture to a
/// material and take it away again, so a sample leaves the graph as it found it. Needs about
/// 6 GB.
#[test]
#[ignore = "a benchmark; about 6 GB"]
fn bench_cycles_edit_5m() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mut one = large();
    assert_large_shape(&one);
    let mut rng = Rng::new(50);
    let mut edits: Vec<(AssetId, Vec<(AssetId, EdgeKind)>)> = Vec::with_capacity(1_000);
    for i in 0..1_000 {
        match i % 50 {
            0 => {
                let material = rng.pick(&one.materials);
                let texture = one
                    .graph
                    .dependencies(material, EdgeMask::HARD)
                    .into_iter()
                    .find(|t| *t != one.hot_texture)
                    .expect("a material names a texture");
                edits.push((texture, vec![(material, EdgeKind::Hard)]));
            }
            1 => {
                let texture = edits[i - 1].0;
                edits.push((texture, Vec::new()));
            }
            k if k % 2 == 0 => {
                let material = rng.pick(&one.materials);
                let mut edges = one.graph.edges(material);
                edges.push((rng.pick(&one.textures[1..]), EdgeKind::Hard));
                edits.push((material, edges));
            }
            _ => {
                let material = edits[i - 1].0;
                edits.push((material, one.graph.edges(material)));
            }
        }
    }
    // A warm-up pass that checks every closing edit closes a cycle and the next opens it.
    for (i, (id, edges)) in edits.iter().enumerate() {
        one.graph.set_edges(*id, edges);
        let expect = PLANTED + usize::from(i % 50 == 0);
        assert_eq!(one.graph.cook_cycles().len(), expect, "edit {i}");
        assert_eq!(one.graph.on_cook_cycle(*id), i % 50 == 0, "edit {i}");
    }
    assert_large_shape(&one);
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let ((), ms) = timed_ms(|| {
                for (id, edges) in &edits {
                    one.graph.set_edges(*id, edges);
                }
            });
            assert_large_shape(&one);
            ms / edits.len() as f64
        })
        .collect();
    record("bench_cycles_edit_5m", "ms", &samples);
}

/// `bench_cycles_batch_1k_5m`: 1,000 assets' edges changed in one batch with cycle upkeep on
/// the 5M-asset graph, then the inverse batch, as the mean ms of the two. 980 materials gain a
/// texture and 20 textures name a material that uses them (20 new cycles); the inverse undoes
/// both. Needs about 6 GB.
#[test]
#[ignore = "a benchmark; about 6 GB"]
fn bench_cycles_batch_1k_5m() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mut one = large();
    assert_large_shape(&one);
    let mut rng = Rng::new(1_000);
    let mut materials = BTreeSet::new();
    let mut closing_textures = BTreeSet::new();
    let mut forward: Vec<(AssetId, Vec<(AssetId, EdgeKind)>)> = Vec::new();
    let mut inverse: Vec<(AssetId, Vec<(AssetId, EdgeKind)>)> = Vec::new();
    while closing_textures.len() < 20 {
        let material = rng.pick(&one.materials);
        let Some(texture) = one
            .graph
            .dependencies(material, EdgeMask::HARD)
            .into_iter()
            .find(|t| *t != one.hot_texture)
        else {
            continue;
        };
        if materials.contains(&material) || !closing_textures.insert(texture) {
            continue;
        }
        materials.insert(material);
        forward.push((texture, vec![(material, EdgeKind::Hard)]));
        inverse.push((texture, Vec::new()));
    }
    while forward.len() < 1_000 {
        let material = rng.pick(&one.materials);
        let texture = rng.pick(&one.textures[1..]);
        if closing_textures.contains(&texture) || !materials.insert(material) {
            continue;
        }
        let edges = one.graph.edges(material);
        let mut more = edges.clone();
        more.push((texture, EdgeKind::Hard));
        forward.push((material, more));
        inverse.push((material, edges));
    }
    let run = |edits: &[(AssetId, Vec<(AssetId, EdgeKind)>)], one: &mut Corpus| {
        timed_ms(|| {
            one.graph.begin_batch();
            for (id, edges) in edits {
                one.graph.set_edges(*id, edges);
            }
            one.graph.end_batch()
        })
    };
    // Warm up, checking the batch makes the 20 cycles and the inverse takes them away.
    let (upkeep, _) = run(&forward, &mut one);
    assert!(!upkeep.full_pass);
    assert_eq!(upkeep.changed, 1_000);
    assert_eq!(one.graph.cook_cycles().len(), PLANTED + 20);
    let (upkeep, _) = run(&inverse, &mut one);
    assert!(!upkeep.full_pass);
    assert_large_shape(&one);
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let (_, there) = run(&forward, &mut one);
            let (_, back) = run(&inverse, &mut one);
            assert_large_shape(&one);
            (there + back) / 2.0
        })
        .collect();
    record("bench_cycles_batch_1k_5m", "ms", &samples);
}

/// `bench_reverse_deps`: the dependents of a texture 10,000 materials reference, on the
/// 5M-asset graph, as ms per lookup (the mean of 10 a sample). Needs about 6 GB.
#[test]
#[ignore = "a benchmark; about 6 GB"]
fn bench_reverse_deps() {
    let _alone = euc_verify_harness::bench::exclusive();
    let one = large();
    assert_large_shape(&one);
    let hot = one.hot_texture;
    assert_eq!(one.graph.dependents(hot, EdgeMask::ALL).len(), 10_000);
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let ((), ms) = timed_ms(|| {
                for _ in 0..10 {
                    std::hint::black_box(one.graph.dependents(hot, EdgeMask::ALL));
                }
            });
            ms / 10.0
        })
        .collect();
    record("bench_reverse_deps", "ms", &samples);
}

/// `bench_cell_closure`: the hard closure of a cell of about 20,000 assets on the 5M-asset
/// graph, in ms. Needs about 6 GB.
#[test]
#[ignore = "a benchmark; about 6 GB"]
fn bench_cell_closure() {
    let _alone = euc_verify_harness::bench::exclusive();
    let one = large();
    assert_large_shape(&one);
    let cell = one.bench_cell;
    let size = one.graph.closure(&[cell], EdgeMask::HARD, u32::MAX).len();
    // The last scene added may overshoot by its own closure, a few hundred assets.
    assert!(
        (CELL_CLOSURE..CELL_CLOSURE + 2_000).contains(&size),
        "{size}"
    );
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| timed_ms(|| one.graph.closure(&[cell], EdgeMask::HARD, u32::MAX)).1)
        .collect();
    record("bench_cell_closure", "ms", &samples);
}

/// `bench_mreg_resolve_5m`: resolves of 1,000,000 random ids against the 5M-asset registry, as
/// ns per resolve. Needs about 6 GB (the shared corpus).
#[test]
#[ignore = "a benchmark; about 6 GB"]
fn bench_mreg_resolve_5m() {
    let _alone = euc_verify_harness::bench::exclusive();
    let one = large();
    assert_large_shape(&one);
    let registry = RuntimeRegistry::from_bytes(one.registry_bytes.clone()).expect("a registry");
    assert_eq!(registry.len(), LARGE);
    let all: Vec<AssetId> = one.all().collect();
    let mut rng = Rng::new(5);
    let ids: Vec<AssetId> = (0..1_000_000).map(|_| rng.pick(&all)).collect();
    drop(all);
    assert!(ids.iter().all(|id| registry.resolve(*id).is_some()));
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let ((), ms) = timed_ms(|| {
                for id in &ids {
                    std::hint::black_box(registry.resolve(*id));
                }
            });
            ms * 1e6 / ids.len() as f64
        })
        .collect();
    record("bench_mreg_resolve_5m", "ns", &samples);
}

/// `bench_mreg_open_5m`: `RuntimeRegistry::from_bytes` on the 5M-asset registry's bytes (every
/// v1 check, and the rows decoded), in ms. Needs about 6 GB (the shared corpus).
#[test]
#[ignore = "a benchmark; about 6 GB"]
fn bench_mreg_open_5m() {
    let _alone = euc_verify_harness::bench::exclusive();
    let one = large();
    assert_large_shape(&one);
    assert_eq!(one.registry_bytes.len() % 16, 0);
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let bytes = one.registry_bytes.clone();
            let (registry, ms) = timed_ms(|| RuntimeRegistry::from_bytes(bytes));
            assert_eq!(registry.expect("a registry").len(), LARGE);
            ms
        })
        .collect();
    record("bench_mreg_open_5m", "ms", &samples);
}
