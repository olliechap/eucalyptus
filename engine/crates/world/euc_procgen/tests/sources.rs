//! PROC-23: authored rasters read through source nodes, keyed by their content hash.

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_procgen::gate::same_bits;
use euc_procgen::{
    compile, hash_hex, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, Field,
    GridRect, NodeInstance, NodeRegistry, NodeStableId, NodeTypeName, ParamValue, Params, PinData,
    PinRef, ProcCache, ProcError, ProcGraph, SourceInputs, SourceRaster, SOURCE_HASH_PARAM,
};

const SEED: u64 = 0x5011_7ce5;
const PAINT: &str = "world/paint.procfield";
const STAMP: &str = "world/stamp.procfield";

fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("registers");
    registry
}

fn node(id: u64, ty: &str, params: &[(&str, ParamValue)]) -> NodeInstance {
    let mut set = Params::new();
    for (name, value) in params {
        set.set(name, value.clone());
    }
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: NodeTypeName::parse(ty).expect("type"),
        params: set,
    }
}

fn pin(node: u64, name: &str) -> PinRef {
    PinRef::new(NodeStableId(node), name)
}

/// A raster of `w × h` samples at `resolution_m`, from lattice `(x, z)`, each sample a
/// different value.
fn raster(x: i64, z: i64, w: u32, h: u32, resolution_m: f32, salt: f32) -> SourceRaster {
    let rect = GridRect::new(x, z, w, h);
    SourceRaster {
        resolution_m,
        field: Field::from_fn(rect, |i, j| (i * 7 + j * 13) as f32 * 0.01 + salt),
    }
}

/// A stand-in content hash byte for the paint of `salt`.
fn paint_hash(salt: f32) -> u8 {
    (salt * 100.0) as u8 + 1
}

fn sources(paint_salt: f32) -> SourceInputs {
    let mut sources = SourceInputs::new();
    sources
        .insert(
            PAINT,
            [paint_hash(paint_salt); 32],
            raster(-8, -8, 24, 20, 1.0, paint_salt),
        )
        .expect("adds");
    sources
        .insert(STAMP, [9; 32], raster(0, 0, 9, 9, 2.0, 0.5))
        .expect("adds");
    sources
}

/// 1: the painted mask read as a mask; 2: the stamp as a height, moved and grown; 3: noise
/// that reads neither; 4: the noise blended with the paint; 5: the stamp read straight.
fn graph() -> ProcGraph {
    let f = ParamValue::Float;
    let text = |t: &str| ParamValue::Text(t.into());
    ProcGraph {
        nodes: vec![
            node(1, "source.mask@1", &[("asset", text(PAINT))]),
            node(
                2,
                "source.height@1",
                &[
                    ("asset", text(STAMP)),
                    ("offset_x_m", f(3.0)),
                    ("offset_z_m", f(-2.5)),
                    ("scale", f(1.5)),
                    ("amplitude", f(4.0)),
                    ("outside", f(-1.0)),
                ],
            ),
            node(3, "mask.noise@1", &[("wavelength_m", f(16.0))]),
            node(4, "mask.blend@1", &[("mode", text("multiply"))]),
            node(5, "source.height@1", &[("asset", text(STAMP))]),
        ],
        edges: vec![
            Edge {
                from: pin(3, "mask"),
                to: pin(4, "a"),
            },
            Edge {
                from: pin(1, "mask"),
                to: pin(4, "b"),
            },
        ],
        ..ProcGraph::default()
    }
}

fn bound(sources: &SourceInputs) -> ProcGraph {
    let mut graph = graph();
    sources.bind(&mut graph).expect("binds");
    graph
}

fn run(
    graph: &ProcGraph,
    sources: Option<SourceInputs>,
    outputs: &[PinRef],
    region: GridRect,
    tile_size_m: f32,
) -> Result<Vec<PinData>, ProcError> {
    let registry = registry();
    let compiled = compile(graph, &registry, &CompileOptions::default())?;
    let mut evaluator = Evaluator::new(&registry, ProcCache::new(), EvalConfig { tile_size_m });
    if let Some(sources) = sources {
        evaluator = evaluator.with_sources(Arc::new(sources));
    }
    let request = EvalRequest {
        outputs: outputs.to_vec(),
        region,
        seed: SEED,
        mode: EvalMode::Offline,
    };
    let out = evaluator.evaluate(&JobSystem::new(2), &compiled, &request)?;
    Ok(out.outputs.into_iter().map(|(_, data)| data).collect())
}

fn field(data: &PinData) -> &Field {
    data.field().expect("a field")
}

#[test]
fn a_source_node_reads_its_raster_and_lands_on_samples_exactly() {
    let sources = sources(0.0);
    let graph = bound(&sources);
    let region = GridRect::new(-12, -12, 40, 32);
    let out = run(
        &graph,
        Some(sources),
        &[pin(1, "mask"), pin(5, "height")],
        region,
        16.0,
    )
    .expect("runs");
    let paint = raster(-8, -8, 24, 20, 1.0, 0.0).field;
    let mask = field(&out[0]);
    for z in region.z..region.z + i64::from(region.h) {
        for x in region.x..region.x + i64::from(region.w) {
            let want = paint.get(x, z).map_or(0.0, |v| v.clamp(0.0, 1.0));
            assert_eq!(
                mask.get(x, z).expect("in").to_bits(),
                want.to_bits(),
                "{x}, {z}"
            );
        }
    }
    // The stamp is at 2 m a sample: every other graph sample lands on one of its samples, the
    // ones between are halfway.
    let stamp = raster(0, 0, 9, 9, 2.0, 0.5).field;
    let height = field(&out[1]);
    assert_eq!(height.get(4, 6), stamp.get(2, 3));
    let between = (stamp.get(2, 3).expect("in") + stamp.get(3, 3).expect("in")) / 2.0;
    assert!((height.get(5, 6).expect("in") - between).abs() < 1e-6);
    assert_eq!(height.get(-1, 0), Some(0.0), "outside the raster");
    assert_eq!(
        height.get(16, 16),
        stamp.get(8, 8),
        "the last sample is inside"
    );
    assert_eq!(height.get(17, 16), Some(0.0));
}

#[test]
fn a_stamp_moves_and_scales() {
    let sources = sources(0.0);
    let graph = bound(&sources);
    let out = run(
        &graph,
        Some(sources),
        &[pin(2, "height")],
        GridRect::new(-4, -8, 40, 40),
        512.0,
    )
    .expect("runs");
    let stamp = raster(0, 0, 9, 9, 2.0, 0.5).field;
    let height = field(&out[0]);
    // World (3 + 1.5·2·i, -2.5 + 1.5·2·j) is stamp sample (i, j): x = 3 + 3i, z = -2.5 + 3j, so
    // stamp samples with odd j land between lattice rows; even j at whole z only when 3j - 2.5
    // is whole, which it never is. Take x on the lattice and check against bilinear rows.
    for i in 0..9 {
        let x = 3 + 3 * i;
        let z = 1; // stamp v = (1 + 2.5) / 3 = 7/6
        let v = 3.5 / 3.0;
        let a = f64::from(stamp.get(i, 1).expect("in"));
        let b = f64::from(stamp.get(i, 2).expect("in"));
        let want = ((a + (b - a) * (v - 1.0)) * 4.0) as f32;
        assert_eq!(
            height.get(x, z).expect("in").to_bits(),
            want.to_bits(),
            "column {i}"
        );
    }
    assert_eq!(height.get(2, 1), Some(-1.0), "outside the stamp");
}

#[test]
fn an_unbound_or_changed_source_is_refused() {
    let region = GridRect::new(0, 0, 8, 8);
    let unbound = graph();
    let error = run(
        &unbound,
        Some(sources(0.0)),
        &[pin(1, "mask")],
        region,
        64.0,
    )
    .expect_err("unbound");
    assert!(error.to_string().contains("not bound"), "{error}");

    let bound_graph = bound(&sources(0.0));
    let error = run(&bound_graph, None, &[pin(1, "mask")], region, 64.0).expect_err("no sources");
    assert!(error.to_string().contains("no raster"), "{error}");
    let error = run(
        &bound_graph,
        Some(sources(0.25)),
        &[pin(1, "mask")],
        region,
        64.0,
    )
    .expect_err("another file");
    assert!(error.to_string().contains("not the file"), "{error}");

    let mut missing = bound_graph.clone();
    let empty = SourceInputs::new();
    assert!(matches!(
        empty.bind(&mut missing),
        Err(ProcError::NodeParam {
            node: NodeStableId(1),
            ..
        })
    ));
    let mut no_asset = graph();
    no_asset.nodes[0].params = Params::new();
    assert!(sources(0.0).bind(&mut no_asset).is_err());
    let mut exposed = graph();
    exposed.nodes[0]
        .params
        .set("asset", ParamValue::Exposed("paint".into()));
    assert!(sources(0.0).bind(&mut exposed).is_err());
    let mut bad = SourceInputs::new();
    assert!(bad
        .insert("", [0; 32], raster(0, 0, 1, 1, 1.0, 0.0))
        .is_err());
    assert!(bad
        .insert("a", [0; 32], raster(0, 0, 1, 1, 0.0, 0.0))
        .is_err());
}

#[test]
fn a_source_is_the_same_for_any_tiling() {
    let region = GridRect::new(-20, -14, 60, 44);
    let outputs = [pin(1, "mask"), pin(2, "height"), pin(4, "mask")];
    let graph = bound(&sources(0.0));
    let one = run(&graph, Some(sources(0.0)), &outputs, region, 512.0).expect("runs");
    for tile in [4.0, 7.0, 16.0] {
        let other = run(&graph, Some(sources(0.0)), &outputs, region, tile).expect("runs");
        for (a, b) in one.iter().zip(&other) {
            assert!(same_bits(a, b), "tile {tile}");
        }
    }
}

#[test]
fn binding_changes_exactly_the_keys_that_read_the_source() {
    let registry = registry();
    let keys = |sources: &SourceInputs| {
        let compiled =
            compile(&bound(sources), &registry, &CompileOptions::default()).expect("compiles");
        compiled
            .nodes()
            .iter()
            .map(|node| (node.id.0, node.key))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = keys(&sources(0.0));
    let after = keys(&sources(0.25));
    let changed: Vec<u64> = before
        .iter()
        .filter(|(id, key)| after[id] != **key)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(changed, [1, 4], "the paint and the blend that reads it");
    let graph = bound(&sources(0.25));
    let hash = graph.nodes[0].params.get(SOURCE_HASH_PARAM).expect("bound");
    let want = hash_hex(&[paint_hash(0.25); 32]);
    assert_eq!(hash, &ParamValue::Text(want));
}
