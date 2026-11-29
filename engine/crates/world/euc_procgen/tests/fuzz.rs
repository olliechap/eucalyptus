//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::sync::Arc;

use euc_memory::CountingAllocator;
use euc_procgen::{
    Field, GenSpline, GridRect, NodeOutputs, OutputElementId, PinData, Placement, PlacementSet,
    PointSet, ProcDdc, ProcGraph, ScatterPoint, SplineClass, SplineSet, SplineVertex,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// DDC entries: no outputs, scalars alone, and one of every kind of value.
fn ddc_entries() -> Vec<Vec<u8>> {
    let rect = GridRect::new(-3, 7, 24, 20);
    let height = Field::from_fn(rect, |x, z| (x as f32 * 0.25).sin() * 40.0 + z as f32 * 0.1);
    let mask = Field::from_fn(rect, |x, _| if x > 2 { 1.0 } else { 0.0 });
    let small = GridRect::new(0, 0, 8, 8);
    let points = PointSet::new(
        small,
        2.0,
        vec![
            ScatterPoint {
                id: OutputElementId(7),
                x: 3.5,
                z: 1.25,
                yaw: 0.5,
                scale: 1.5,
                variant: 2,
            },
            ScatterPoint {
                id: OutputElementId(3),
                x: 9.0,
                z: 0.5,
                yaw: -0.0,
                scale: 1.0,
                variant: 0,
            },
        ],
    )
    .unwrap();
    let placements = PlacementSet::new(
        small,
        2.0,
        vec![Placement {
            id: OutputElementId(11),
            template: "rock/ä".into(),
            pos: [1.0, -2.5, 15.75],
            yaw: 1.0,
            scale: 0.75,
            up: [0.6, 0.8, 0.0],
        }],
    )
    .unwrap();
    let vertex = |x: f64, width_m: f32| SplineVertex {
        pos: [x, 1.0, -3.0],
        width_m,
        bank_rad: 0.0,
    };
    let splines = SplineSet::new(
        small,
        2.0,
        vec![GenSpline {
            id: OutputElementId(5),
            class: SplineClass::Rail,
            tag: "line".into(),
            lanes_each_way: 0,
            speed_limit_mps: 0.0,
            points: vec![vertex(0.5, 3.0), vertex(40.0, 3.5)],
        }],
    )
    .unwrap();
    let scalars = NodeOutputs::new()
        .with("value", PinData::Scalar(-0.0))
        .with("seed", PinData::Seed(u64::MAX));
    let every = NodeOutputs::new()
        .with("height", PinData::Heightfield(Arc::new(height)))
        .with("mask", PinData::Mask(Arc::new(mask)))
        .with("value", PinData::Scalar(2.5))
        .with("points", PinData::PointSet(Arc::new(points)))
        .with("placements", PinData::Placements(Arc::new(placements)))
        .with("splines", PinData::SplineSet(Arc::new(splines)));
    [NodeOutputs::new(), scalars, every]
        .iter()
        .map(|outputs| ProcDdc::encode_entry(outputs).unwrap())
        .collect()
}

fn graphs() -> Vec<Vec<u8>> {
    vec![
        br#"(version: 1, nodes: [(stable_id: 9, node_type: "a.b@2")])"#.to_vec(),
        br#"(
            version: 1,
            mode: OfflineOnly,
            params: [(name: "roughness", default: Float(0.5), range: Some((0.0, 1.0)), unit: "")],
            nodes: [
                (stable_id: 1, node_type: "terrain.noise@1", params: {"gain": Exposed("roughness")}),
                (stable_id: 2, node_type: "terrain.terrace@1", params: {"steps": Int(6)}),
            ],
            edges: [(from: (1, "height"), to: (2, "height"))],
            layout: {1: (0.0, 0.0), 2: (240.0, 0.0)},
        )"#
        .to_vec(),
        include_bytes!("../../../../content/world/reference/pg_valley.procgraph.ron").to_vec(),
    ]
}

fn read_graph(bytes: &[u8]) -> Result<ProcGraph, String> {
    let text = std::str::from_utf8(bytes).map_err(|err| err.to_string())?;
    ProcGraph::from_ron(text).map_err(|err| err.to_string())
}

#[test]
fn fuzz_decoders() {
    let entries = ddc_entries();
    for seed in &entries {
        assert!(ProcDdc::decode_entry(seed).is_ok());
    }
    let graph_seeds = graphs();
    for seed in &graph_seeds {
        assert!(read_graph(seed).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(
            Target::new("procgen_ddc_entry", entries, |bytes| {
                round_trip(bytes, ProcDdc::decode_entry, |outputs| {
                    ProcDdc::encode_entry(outputs).expect("decoded outputs encode")
                });
            })
        )
        .target(Target::new("procgen_graph", graph_seeds, |bytes| {
            round_trip(bytes, read_graph, |graph| {
                graph.to_ron().expect("a read graph writes").into_bytes()
            });
            if let Ok(graph) = read_graph(bytes) {
                let _ = graph.content_hash();
            }
        }))
        .run_or_panic();
}
