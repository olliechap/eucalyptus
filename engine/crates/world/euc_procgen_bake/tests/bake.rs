//! PROC-10: bakes are deterministic and cached, and record what made every file.

mod common;

use std::sync::Arc;

use common::*;
use euc_asset_db::{AssetId, ContentHash, Origin};
use euc_kernel::JobSystem;
use euc_procgen::{
    compile, CompileOptions, EvalConfig, EvalMode, EvalRequest, Evaluator, NodeStableId,
    ParamValue, PinData, ProcCache, ProcDdc,
};
use euc_procgen_bake::{
    BakeError, BakeManifest, BakeResult, BakedElements, BakedField, BakedSet, Baker, ElementId,
    FieldKind, OverrideSet, Patch, PatchOp, BAKE_STEP, BAKE_STEP_VERSION, MANIFEST_FILE,
};

fn some_overrides() -> OverrideSet {
    let mut overrides = OverrideSet::empty("test_zone");
    let registry = registry();
    let runner = runner("some_overrides", 1);
    let base = Baker::new(&runner, &registry)
        .bake(&spec(), &graph(), &overrides)
        .expect("bakes");
    let text = std::str::from_utf8(&base.file("trees.procset.ron").expect("there").bytes)
        .expect("text")
        .to_string();
    let BakedElements::Placements(trees) = BakedSet::from_ron(&text).expect("reads").elements
    else {
        panic!("placements");
    };
    for (i, tree) in trees.iter().take(6).enumerate() {
        let op = if i % 2 == 0 {
            PatchOp::Delete
        } else {
            PatchOp::Move {
                pos: [tree.pos[0] + 0.5, tree.pos[1], tree.pos[2]],
                yaw: None,
                scale: Some(2.0),
            }
        };
        overrides.upsert(Patch {
            pin: pin(PLACE, "placements"),
            element: tree.id,
            at: tree.pos,
            op,
        });
    }
    overrides
}

fn files(result: &BakeResult) -> Vec<(String, Vec<u8>)> {
    result
        .files
        .iter()
        .map(|f| (f.path.clone(), f.bytes.clone()))
        .collect()
}

#[test]
fn a_bake_is_the_same_bytes_for_any_worker_count_and_tile_size() {
    let registry = registry();
    let graph = graph();
    for overrides in [OverrideSet::empty("test_zone"), some_overrides()] {
        let mut seen = None;
        for workers in [1, 6] {
            for tile_size_m in [8.0, 24.0, 512.0] {
                let runner = runner("workers", workers);
                let result = Baker::new(&runner, &registry)
                    .with_config(EvalConfig { tile_size_m })
                    .bake(&spec(), &graph, &overrides)
                    .expect("bakes");
                assert!(!result.cache_hit);
                let bytes = files(&result);
                match &seen {
                    None => seen = Some(bytes),
                    Some(first) => assert!(
                        *first == bytes,
                        "{workers} workers, {tile_size_m} m tiles differ"
                    ),
                }
            }
        }
        let names: Vec<String> = seen
            .expect("baked")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            [
                "height.procfield",
                "points.procset.ron",
                "trees.procset.ron",
                "roads.procset.ron",
                MANIFEST_FILE
            ]
        );
        let runner = runner("double", 4);
        assert!(Baker::new(&runner, &registry)
            .double_cook(&spec(), &graph, &overrides)
            .expect("cooks"));
    }
}

#[test]
fn a_second_bake_is_a_cache_hit_and_any_input_change_misses() {
    let registry = registry();
    let dir = scratch("cache");
    let cache = ddc(&dir);
    let runner = euc_ddc::StepRunner::new(cache.clone()).with_workers(2);
    let proc_ddc = Arc::new(ProcDdc::new(cache));
    let baker = Baker::new(&runner, &registry).with_proc_ddc(proc_ddc.clone());
    let none = OverrideSet::empty("test_zone");
    let graph = graph();

    let first = baker.bake(&spec(), &graph, &none).expect("bakes");
    assert!(!first.cache_hit);
    let again = baker.bake(&spec(), &graph, &none).expect("bakes");
    assert!(again.cache_hit);
    assert_eq!(files(&again), files(&first));

    // Moving nodes on the editor canvas changes nothing the bake writes.
    let mut moved = graph.clone();
    moved.layout.insert(NodeStableId(HEIGHT), (120.0, -40.0));
    assert!(baker.bake(&spec(), &moved, &none).expect("bakes").cache_hit);

    // An override edit is a new bake, but every graph piece comes from the proc DDC.
    let before = proc_ddc.stats();
    let edited = baker
        .bake(&spec(), &graph, &some_overrides())
        .expect("bakes");
    assert!(!edited.cache_hit);
    let after = proc_ddc.stats();
    assert_eq!(
        after.misses, before.misses,
        "no piece was computed again: {before:?} {after:?}"
    );
    assert!(after.hits > before.hits);
    assert_ne!(files(&edited), files(&first));

    // Every other input misses.
    let reseeded = euc_procgen_bake::BakeSpec {
        seed: spec().seed + 1,
        ..spec()
    };
    let mut exposed = spec();
    exposed.exposed.set("density", ParamValue::Float(0.25));
    let mut region = spec();
    region.region.w += 8;
    let mut output_removed = spec();
    output_removed.outputs.pop();
    let mut node_param = graph.clone();
    node_param.nodes[0]
        .params
        .set("amplitude_m", ParamValue::Float(11.0));
    for (what, spec, graph) in [
        ("seed", reseeded, &graph),
        ("exposed value", exposed, &graph),
        ("region", region, &graph),
        ("outputs", output_removed, &graph),
        ("node parameter", spec(), &node_param),
    ] {
        let result = baker.bake(&spec, graph, &none).expect("bakes");
        assert!(!result.cache_hit, "{what}");
        assert_ne!(files(&result), files(&first), "{what}");
    }
}

#[test]
fn the_manifest_records_what_made_each_file() {
    let registry = registry();
    let runner = runner("manifest", 2);
    let graph = graph();
    let overrides = some_overrides();
    let result = Baker::new(&runner, &registry)
        .bake(&spec(), &graph, &overrides)
        .expect("bakes");
    let manifest = &result.manifest;
    let text = std::str::from_utf8(&result.file(MANIFEST_FILE).expect("there").bytes)
        .expect("text")
        .to_string();
    assert_eq!(&BakeManifest::from_ron(&text).expect("reads"), manifest);
    assert_eq!(manifest.to_ron(), text);

    let compiled = compile(
        &graph,
        &registry,
        &CompileOptions {
            resolution_m: 1.0,
            ..CompileOptions::default()
        },
    )
    .expect("compiles");
    let hex = |bytes: &[u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(manifest.bake, "test_zone");
    assert_eq!(
        (manifest.step.as_str(), manifest.step_version),
        (BAKE_STEP, BAKE_STEP_VERSION)
    );
    assert_eq!(manifest.graph, "world/test_zone.procgraph.ron");
    assert_eq!(manifest.graph_hash, hex(&compiled.graph_hash().0));
    assert_eq!(manifest.seed, spec().seed);
    assert_eq!(manifest.region, spec().region);
    assert_eq!(manifest.resolution_m, 1.0);
    assert_eq!(manifest.overrides_hash, hex(&overrides.content_hash()));
    // Every node is read by some output, in evaluation order, with its key.
    let listed: Vec<(NodeStableId, String, String)> = manifest
        .nodes
        .iter()
        .map(|n| (n.id, n.node_type.clone(), n.key.clone()))
        .collect();
    let expected: Vec<(NodeStableId, String, String)> = compiled
        .nodes()
        .iter()
        .map(|n| (n.id, n.node_type.to_string(), hex(&n.key.0)))
        .collect();
    assert_eq!(listed, expected);
    assert_eq!(manifest.outputs.len(), 4);
    for output in &manifest.outputs {
        let file = result.file(&output.file).expect("the file is there");
        assert_eq!(output.hash, hex(&file.hash));
        let node = compiled.node(output.pin.node).expect("node");
        assert_eq!(output.node_type, node.node_type.to_string());
        assert_eq!(output.node_key, hex(&node.key.0));
    }
    let trees = manifest.output("trees.procset.ron").expect("listed");
    assert_eq!(trees.node_type, "scatter.place@1");
    assert_eq!(trees.patched, 6);
    assert!(trees.elements.expect("a set") > 50);
    assert_eq!(
        manifest
            .output("height.procfield")
            .expect("listed")
            .elements,
        None
    );
    assert_eq!(manifest.overrides.applied, 6);
    // Nothing that differs between machines or runs.
    assert!(!text.contains("unix"), "{text}");
    assert!(!text.contains(std::env::temp_dir().to_str().expect("path")));
}

#[test]
fn baked_files_read_back_to_the_pins_they_came_from() {
    let registry = registry();
    let runner = runner("read_back", 2);
    let graph = graph();
    let result = Baker::new(&runner, &registry)
        .bake(&spec(), &graph, &OverrideSet::empty("test_zone"))
        .expect("bakes");
    let compiled = compile(
        &graph,
        &registry,
        &CompileOptions {
            resolution_m: 1.0,
            ..CompileOptions::default()
        },
    )
    .expect("compiles");
    let outputs: Vec<_> = spec().outputs.iter().map(|o| o.pin.clone()).collect();
    let evaluated = Evaluator::new(&registry, ProcCache::new(), EvalConfig::default())
        .evaluate(
            &JobSystem::new(2),
            &compiled,
            &EvalRequest {
                outputs: outputs.clone(),
                region: spec().region,
                seed: spec().seed,
                mode: EvalMode::Offline,
            },
        )
        .expect("runs");
    for output in spec().outputs {
        let generated = evaluated.get(&output.pin).expect("output");
        let file = &result
            .files
            .iter()
            .find(|f| f.path.starts_with(&format!("{}.", output.name)))
            .expect("baked")
            .bytes;
        match generated {
            PinData::Heightfield(field) => {
                let baked = BakedField::decode(file).expect("reads");
                assert_eq!(baked.kind, FieldKind::Height);
                assert_eq!(baked.resolution_m, 1.0);
                assert!(baked.field.same_bits(field));
                assert_eq!(&baked.to_pin(), generated);
            }
            _ => {
                let set =
                    BakedSet::from_ron(std::str::from_utf8(file).expect("text")).expect("reads");
                assert!(!set.elements.is_empty(), "{}", output.name);
                assert_eq!(&set.to_pin().expect("valid"), generated, "{}", output.name);
            }
        }
    }
}

#[test]
fn the_provenance_entries_name_the_graph_and_seed() {
    let registry = registry();
    let runner = runner("provenance", 1);
    let result = Baker::new(&runner, &registry)
        .bake(&spec(), &graph(), &OverrideSet::empty("test_zone"))
        .expect("bakes");
    let entries = result.provenance("LicenseRef-Studio-Internal");
    assert_eq!(entries.len(), result.files.len());
    for ((path, entry), file) in entries.iter().zip(&result.files) {
        assert_eq!(path, &file.path);
        assert_eq!(entry.produced, ContentHash(file.hash));
        assert_eq!(entry.licence, "LicenseRef-Studio-Internal");
        let node = match result.manifest.output(&file.path) {
            Some(output) => format!("{} {}", output.pin, output.node_type),
            None => {
                assert_eq!(file.path, MANIFEST_FILE, "only the manifest has no node");
                String::new()
            }
        };
        assert_eq!(
            entry.origin,
            Origin::Procedural {
                graph: AssetId::from_path("world/test_zone.procgraph.ron"),
                seed: spec().seed,
                graph_hash: result.manifest.graph_hash.clone(),
                node,
                step: format!("{BAKE_STEP}@{BAKE_STEP_VERSION}"),
            }
        );
    }
    let trees = &entries
        .iter()
        .find(|(path, _)| path == "trees.procset.ron")
        .expect("the trees")
        .1;
    let Origin::Procedural { node, .. } = &trees.origin else {
        panic!("procedural");
    };
    assert_eq!(node, &format!("{PLACE}.placements scatter.place@1"));
}

#[test]
fn a_bad_bake_file_is_refused() {
    let registry = registry();
    let runner = runner("bad_spec", 1);
    let baker = Baker::new(&runner, &registry);
    let none = OverrideSet::empty("test_zone");
    // A pin the graph does not have.
    let mut missing = spec();
    missing.outputs[0].pin = pin(HEIGHT, "nope");
    assert!(matches!(
        baker.bake(&missing, &graph(), &none),
        Err(BakeError::Proc(_))
    ));
    // A node the graph does not have.
    let mut no_node = spec();
    no_node.outputs[0].pin = pin(99, "height");
    assert!(baker.bake(&no_node, &graph(), &none).is_err());
    // An exposed value out of range.
    let mut out_of_range = spec();
    out_of_range.exposed.set("density", ParamValue::Float(2.0));
    assert!(matches!(
        baker.bake(&out_of_range, &graph(), &none),
        Err(BakeError::Proc(_))
    ));
    // A bad spec.
    let mut empty = spec();
    empty.outputs.clear();
    assert!(matches!(
        baker.bake(&empty, &graph(), &none),
        Err(BakeError::Spec(_))
    ));
    // Unused: an id that names nothing is fine to construct.
    let _ = ElementId(0);
}
