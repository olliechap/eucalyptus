//! PROC-23: source rasters reach a bake through hashed source nodes and declared inputs.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use euc_procgen::ProcDdc;
use euc_procgen_bake::{BakeError, BakeFiles, BakeResult, Baker, OverrideSet};

fn files(paint_salt: f32) -> BakeFiles {
    BakeFiles::new().with(PAINT, paint(paint_salt))
}

fn keys(result: &BakeResult) -> BTreeMap<u64, String> {
    result
        .manifest
        .nodes
        .iter()
        .map(|node| (node.id.0, node.key.clone()))
        .collect()
}

fn bytes(result: &BakeResult, path: &str) -> Vec<u8> {
    result.file(path).expect("baked").bytes.clone()
}

#[test]
fn a_changed_source_file_misses_exactly_the_nodes_that_read_it() {
    let registry = registry();
    let cache = ddc(&scratch("sources_cache"));
    let runner = euc_ddc::StepRunner::new(cache.clone()).with_workers(2);
    let proc_ddc = Arc::new(ProcDdc::new(cache));
    let baker = Baker::new(&runner, &registry).with_proc_ddc(proc_ddc.clone());
    let none = OverrideSet::empty("test_zone");
    let graph = painted_graph();

    let first = baker
        .bake_with(&spec(), &graph, &none, &files(0.0))
        .expect("bakes");
    assert!(!first.cache_hit);
    assert!(
        baker
            .bake_with(&spec(), &graph, &none, &files(0.0))
            .expect("bakes")
            .cache_hit
    );

    let before = proc_ddc.stats();
    let repainted = baker
        .bake_with(&spec(), &graph, &none, &files(0.25))
        .expect("bakes");
    assert!(!repainted.cache_hit);
    let after = proc_ddc.stats();
    let (a, b) = (keys(&first), keys(&repainted));
    let changed: Vec<u64> = a.keys().copied().filter(|id| a[id] != b[id]).collect();
    assert_eq!(
        changed,
        [SCATTER, PLACE, PAINT_NODE, PAINTED_DENSITY],
        "the paint and everything downstream of it"
    );
    assert!(after.hits > before.hits, "the rest came from the proc DDC");
    assert!(after.misses > before.misses);
    assert_eq!(
        bytes(&first, "height.procfield"),
        bytes(&repainted, "height.procfield")
    );
    assert_ne!(
        bytes(&first, "points.procset.ron"),
        bytes(&repainted, "points.procset.ron")
    );
}

#[test]
fn a_bake_with_sources_is_the_same_for_any_worker_count() {
    let registry = registry();
    let graph = painted_graph();
    let none = OverrideSet::empty("test_zone");
    let bake = |workers| {
        let runner = runner("sources_workers", workers);
        let result = Baker::new(&runner, &registry)
            .bake_with(&spec(), &graph, &none, &files(0.0))
            .expect("bakes");
        result
            .files
            .into_iter()
            .map(|f| (f.path, f.bytes))
            .collect::<Vec<_>>()
    };
    assert_eq!(bake(1), bake(5));
    let runner = runner("sources_double", 4);
    assert!(Baker::new(&runner, &registry)
        .double_cook_with(&spec(), &graph, &none, &files(0.0))
        .expect("cooks"));
}

#[test]
fn a_missing_or_damaged_source_file_is_refused() {
    let registry = registry();
    let runner = runner("sources_missing", 1);
    let baker = Baker::new(&runner, &registry);
    let none = OverrideSet::empty("test_zone");
    let graph = painted_graph();
    let error = baker.bake(&spec(), &graph, &none).expect_err("no file");
    assert!(
        matches!(&error, BakeError::Input(m) if m.contains(PAINT)),
        "{error}"
    );
    let mut damaged = paint(0.0);
    damaged.truncate(damaged.len() - 3);
    let error = baker
        .bake_with(
            &spec(),
            &graph,
            &none,
            &BakeFiles::new().with(PAINT, damaged),
        )
        .expect_err("damaged");
    assert!(matches!(error, BakeError::Input(_)), "{error}");
    let error = baker
        .bake_with(
            &spec(),
            &graph,
            &none,
            &BakeFiles::new().with(PAINT, b"EPFD".to_vec()),
        )
        .expect_err("short");
    assert!(matches!(error, BakeError::Input(_)), "{error}");
}

#[test]
fn the_manifest_lists_the_files_a_bake_read() {
    let registry = registry();
    let runner = runner("sources_manifest", 2);
    let none = OverrideSet::empty("test_zone");
    let result = Baker::new(&runner, &registry)
        .bake_with(&spec(), &painted_graph(), &none, &files(0.0))
        .expect("bakes");
    let inputs = &result.manifest.inputs;
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].path, PAINT);
    assert_eq!(
        inputs[0].hash,
        blake3::hash(&paint(0.0)).to_hex().to_string()
    );
    let paint_node = result
        .manifest
        .nodes
        .iter()
        .find(|n| n.id.0 == PAINT_NODE)
        .expect("listed");
    assert_eq!(paint_node.node_type, "source.mask@1");

    // A file the graph does not read is not an input, and changes nothing.
    let plain = Baker::new(&runner, &registry)
        .bake_with(
            &spec(),
            &graph(),
            &none,
            &BakeFiles::new().with("unused.procfield", vec![1, 2, 3]),
        )
        .expect("bakes");
    assert!(plain.manifest.inputs.is_empty());
    let text = std::str::from_utf8(
        &plain
            .file(euc_procgen_bake::MANIFEST_FILE)
            .expect("there")
            .bytes,
    )
    .expect("text")
    .to_string();
    assert!(
        !text.contains("inputs") && !text.contains("layers"),
        "{text}"
    );
}
