//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.
//!
//! The bake step's bundle of baked files is decoded too, but only by the bake step itself from
//! bytes the same step wrote to its cache; it is not reachable without a cook graph.

use std::sync::Arc;

use euc_memory::CountingAllocator;
use euc_procgen::{
    Field, GenSpline, GridRect, NodeStableId, OutputElementId, PinData, PinRef, Placement,
    PlacementSet, PointSet, ScatterPoint, SplineClass, SplineSet, SplineVertex,
};
use euc_procgen_bake::{
    BakeManifest, BakeOutput, BakeSpec, BakedField, BakedSet, ManifestInput, ManifestNode,
    ManifestOutput, OverrideSet,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const REFERENCE: &str = "../../../content/world/reference";

fn reference(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(REFERENCE)
        .join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

fn fields() -> Vec<Vec<u8>> {
    let rect = GridRect::new(-3, 7, 12, 9);
    let height = Field::from_fn(rect, |x, z| x as f32 * 0.5 - z as f32);
    let mask = Field::from_fn(GridRect::new(0, 0, 1, 1), |_, _| 1.0);
    vec![
        BakedField::from_pin(&PinData::Heightfield(Arc::new(height)), 2.0)
            .unwrap()
            .encode(),
        BakedField::from_pin(&PinData::Mask(Arc::new(mask)), 0.5)
            .unwrap()
            .encode(),
    ]
}

fn sets() -> Vec<Vec<u8>> {
    let small = GridRect::new(0, 0, 8, 8);
    let points = PointSet::new(
        small,
        2.0,
        vec![ScatterPoint {
            id: OutputElementId(7),
            x: 3.5,
            z: 1.25,
            yaw: 0.5,
            scale: 1.5,
            variant: 2,
        }],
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
    let vertex = |x: f64| SplineVertex {
        pos: [x, 1.0, -3.0],
        width_m: 3.0,
        bank_rad: 0.1,
    };
    let splines = SplineSet::new(
        small,
        2.0,
        vec![GenSpline {
            id: OutputElementId(5),
            class: SplineClass::Road,
            tag: "main".into(),
            lanes_each_way: 1,
            speed_limit_mps: 13.0,
            points: vec![vertex(0.5), vertex(40.0)],
        }],
    )
    .unwrap();
    let empty = PointSet::new(small, 1.0, Vec::new()).unwrap();
    [
        PinData::PointSet(Arc::new(empty)),
        PinData::PointSet(Arc::new(points)),
        PinData::Placements(Arc::new(placements)),
        PinData::SplineSet(Arc::new(splines)),
    ]
    .iter()
    .map(|pin| BakedSet::from_pin(pin).unwrap().to_ron().into_bytes())
    .collect()
}

fn manifests() -> Vec<Vec<u8>> {
    let hash = |c: char| c.to_string().repeat(64);
    let pin = PinRef::new(NodeStableId(3), "height");
    let empty = BakeManifest {
        version: 1,
        bake: "zone".into(),
        step: "euc.procgen.bake".into(),
        step_version: 1,
        graph: "world/zone.procgraph.ron".into(),
        graph_hash: hash('a'),
        seed: 9,
        resolution_m: 1.0,
        region: GridRect::new(-32, -32, 96, 64),
        exposed: Default::default(),
        overrides_hash: hash('b'),
        nodes: Vec::new(),
        outputs: Vec::new(),
        overrides: Default::default(),
        inputs: Vec::new(),
    };
    let rich = BakeManifest {
        nodes: vec![ManifestNode {
            id: NodeStableId(3),
            node_type: "terrain.noise@1".into(),
            key: hash('c'),
        }],
        outputs: vec![ManifestOutput {
            name: "height".into(),
            file: "height.procfield".into(),
            pin,
            node_type: "terrain.noise@1".into(),
            node_key: hash('c'),
            hash: hash('d'),
            elements: None,
            patched: 0,
            layers: 2,
        }],
        inputs: vec![ManifestInput {
            path: "world/source.raw".into(),
            hash: hash('e'),
        }],
        ..empty.clone()
    };
    vec![empty.to_ron().into_bytes(), rich.to_ron().into_bytes()]
}

/// Text through a reader: bytes that are not UTF-8 are refused before it.
fn text<T, E: std::fmt::Display>(
    bytes: &[u8],
    read: impl Fn(&str) -> Result<T, E>,
) -> Result<T, String> {
    let text = std::str::from_utf8(bytes).map_err(|err| err.to_string())?;
    read(text).map_err(|err| err.to_string())
}

#[test]
fn fuzz_decoders() {
    let field_seeds = fields();
    let set_seeds = sets();
    let spec_seeds = vec![
        reference("pg_valley_1km.procbake.ron"),
        BakeSpec {
            version: 1,
            name: "zone".into(),
            graph: "world/zone.procgraph.ron".into(),
            seed: 0x5eed,
            resolution_m: 1.0,
            region: GridRect::new(-32, -32, 96, 64),
            exposed: Default::default(),
            outputs: vec![BakeOutput {
                name: "height".into(),
                pin: PinRef::new(NodeStableId(1), "height"),
                drift_m: 4.0,
                terrain: None,
            }],
        }
        .to_ron()
        .into_bytes(),
    ];
    let override_seeds = vec![
        reference("pg_valley_1km.procoverrides.ron"),
        OverrideSet::empty("zone").to_ron().into_bytes(),
    ];
    let manifest_seeds = manifests();
    for seed in &field_seeds {
        assert!(BakedField::decode(seed).is_ok());
    }
    for seed in &set_seeds {
        assert!(text(seed, BakedSet::from_ron).is_ok());
    }
    for seed in &spec_seeds {
        text(seed, BakeSpec::from_ron).unwrap();
    }
    for seed in &override_seeds {
        assert!(text(seed, OverrideSet::from_ron).is_ok());
    }
    for seed in &manifest_seeds {
        assert!(text(seed, BakeManifest::from_ron).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("procbake_field", field_seeds, |bytes| {
            round_trip(bytes, BakedField::decode, BakedField::encode);
        }))
        .target(Target::new("procbake_set", set_seeds, |bytes| {
            round_trip(
                bytes,
                |b| text(b, BakedSet::from_ron),
                |s| s.to_ron().into_bytes(),
            );
            // The bake hands a read set on as a pin, which checks it again.
            if let Ok(set) = text(bytes, BakedSet::from_ron) {
                let _ = set.to_pin();
            }
        }))
        .target(Target::new("procbake_spec", spec_seeds, |bytes| {
            round_trip(
                bytes,
                |b| text(b, BakeSpec::from_ron),
                |s| s.to_ron().into_bytes(),
            );
        }))
        .target(Target::new("procbake_overrides", override_seeds, |bytes| {
            round_trip(
                bytes,
                |b| text(b, OverrideSet::from_ron),
                |s| s.to_ron().into_bytes(),
            );
        }))
        .target(Target::new("procbake_manifest", manifest_seeds, |bytes| {
            round_trip(
                bytes,
                |b| text(b, BakeManifest::from_ron),
                |m| m.to_ron().into_bytes(),
            );
        }))
        .run_or_panic();
}
