//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_ecs::EntityGuid;
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_reflect::{Patch, PatchOp, Path, Value};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use euc_world::{
    expand_instances, CellDelta, CellId, DataLayerId, DataLayerKind, DataLayerTable, EntityPayload,
    GridDesc, HlodAtlas, HlodDesc, HlodImpostor, InstanceList, InstanceTransform, LevelPayload,
    ManifestLayer, PartitionRole, PayloadRecord, StaticMesh, StaticMeshes, WorldManifest,
};
use euc_world::{InteriorId, PortalGraph, PortalId, PortalKind, PortalRecord, PORTAL_STARTS_OPEN};
use euc_world_cook::{
    EntityPayloadBuilder, InstanceDesc, InstanceListBuilder, InstanceOverride, InteriorDesc,
    LevelBuilder, ManifestBuilder,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const HUT: AssetId = AssetId(0x1001);
const CAMP: AssetId = AssetId(0x1002);

fn cell(level: u8, x: u32, y: u32) -> CellId {
    CellId::new(level, x, y, 0).unwrap()
}

fn prop(serial: i32) -> Value {
    Value::Struct {
        name: "Prop".into(),
        fields: vec![
            ("serial".into(), Value::I32(serial)),
            ("size_m".into(), Value::F32(1.5)),
        ],
    }
}

fn set(field: &str, value: Value) -> Patch {
    Patch::new(vec![PatchOp::Set {
        path: Path::root().field(field),
        value,
    }])
}

fn at(x: f64, y: f64, z: f64) -> InstanceTransform {
    InstanceTransform::at(WorldPos(DVec3::new(x, y, z)))
}

fn instance(guid: u64, level: AssetId, transform: InstanceTransform) -> InstanceDesc {
    InstanceDesc {
        guid,
        level,
        transform,
        overrides: Vec::new(),
    }
}

fn static_meshes() -> Vec<Vec<u8>> {
    let c = cell(0, 4, 5);
    let mesh = |i: u32| StaticMesh {
        mesh: AssetId(0x100 + u128::from(i)),
        material: AssetId(u128::from(i)),
        position: WorldPos(DVec3::new(f64::from(i) * 3.0, 1.0, -2.0)),
        rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), i as f32),
        scale: Vec3::new(1.0, 2.0, 1.0),
        flags: i,
    };
    [Vec::new(), vec![mesh(0), mesh(1), mesh(2)]]
        .into_iter()
        .map(|meshes| StaticMeshes { cell: c, meshes }.encode().unwrap())
        .collect()
}

fn entities() -> Vec<Vec<u8>> {
    let empty = EntityPayloadBuilder::new();
    let mut rich = EntityPayloadBuilder::new();
    rich.add_entity(7);
    rich.add_value(9, "game::Prop", &prop(3));
    rich.add_value(9, "game::Tag", &Value::Unit);
    rich.add_value(12, "game::Prop", &prop(-1));
    vec![empty.finish().unwrap(), rich.finish().unwrap()]
}

/// A hut: three props.
fn hut() -> Vec<u8> {
    let mut level = LevelBuilder::new();
    for local in 1..=3u64 {
        level
            .entities
            .add_value(local, "game::Prop", &prop(local as i32));
    }
    level.finish().unwrap()
}

/// A camp: one prop and two huts, the second turned and with an override.
fn camp() -> Vec<u8> {
    let mut level = LevelBuilder::new();
    level.entities.add_value(1, "game::Prop", &prop(100));
    level.instances.add(instance(10, HUT, at(0.0, 0.0, 10.0)));
    level.instances.add(InstanceDesc {
        transform: InstanceTransform {
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 1.5),
            ..at(0.0, 0.0, -10.0)
        },
        overrides: vec![InstanceOverride {
            path: vec![2],
            type_path: "game::Prop".into(),
            patch: set("serial", Value::I32(55)),
        }],
        ..instance(11, HUT, at(0.0, 0.0, 0.0))
    });
    level.finish().unwrap()
}

fn instance_lists() -> Vec<Vec<u8>> {
    let empty = InstanceListBuilder::new();
    let mut rich = InstanceListBuilder::new();
    rich.add(instance(0x700, HUT, at(500.0, 2.0, 600.0)));
    rich.add(InstanceDesc {
        transform: InstanceTransform {
            scale: 3.0,
            ..at(-50.0, 0.0, 0.0)
        },
        overrides: vec![
            InstanceOverride {
                path: vec![1],
                type_path: "game::Prop".into(),
                patch: set("serial", Value::I32(9)),
            },
            InstanceOverride {
                path: vec![10, 3],
                type_path: "game::Prop".into(),
                patch: set("size_m", Value::F32(4.0)),
            },
        ],
        ..instance(0x701, CAMP, at(0.0, 0.0, 0.0))
    });
    vec![empty.finish().unwrap(), rich.finish().unwrap()]
}

fn hlod_descs() -> Vec<Vec<u8>> {
    let c = cell(2, 1, 1);
    let mesh = HlodDesc {
        cell: c,
        mesh: AssetId(0x55),
        source_count: 4,
        triangle_count: 12,
        error_m: 0.5,
        bounds_min: [-100.0, 0.0, -100.0],
        bounds_max: [100.0, 30.0, 100.0],
        materials: vec![AssetId::NONE, AssetId(3)],
        impostors: Vec::new(),
        atlas: AssetId::NONE,
        atlas_px: 0,
        emissive_scale: 0.0,
    };
    let impostor = |asset, x| HlodImpostor {
        asset: AssetId(asset),
        position: [x, 0.0, 1.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0, 1.0, 1.0],
    };
    let impostors = HlodDesc {
        mesh: AssetId::NONE,
        triangle_count: 0,
        materials: Vec::new(),
        impostors: vec![impostor(8, -4.0), impostor(8, 2.0), impostor(9, 0.0)],
        ..mesh.clone()
    };
    // WPART-16: a proxy with a baked atlas names no material.
    let atlas = HlodDesc {
        materials: Vec::new(),
        atlas: AssetId(0xA7),
        atlas_px: 256,
        emissive_scale: 2.5,
        ..mesh.clone()
    };
    vec![
        mesh.encode().unwrap(),
        impostors.encode().unwrap(),
        atlas.encode().unwrap(),
    ]
}

/// Atlas containers (`MHAT`, WPART-16), with and without an emissive texture.
fn hlod_atlases() -> Vec<Vec<u8>> {
    let blob = |fill: u8, len: usize| {
        let mut out = b"MTEX".to_vec();
        out.resize(len, fill);
        out
    };
    let (a, n, o, e) = (blob(1, 24), blob(2, 20), blob(3, 12), blob(4, 9));
    let full = HlodAtlas {
        px: 128,
        albedo: &a,
        normal: &n,
        orm: &o,
        emissive: Some(&e),
    };
    let plain = HlodAtlas {
        emissive: None,
        ..full
    };
    vec![full.encode(), plain.encode()]
}

fn cell_deltas() -> Vec<Vec<u8>> {
    let mut rich = CellDelta::default();
    rich.removed.insert(EntityGuid(0x30));
    rich.removed.insert(EntityGuid(0x07));
    rich.changed.insert(
        EntityGuid(0x21),
        BTreeMap::from([
            ("game::Prop".to_string(), set("serial", Value::I32(77))),
            (
                "game::Label".to_string(),
                set("text", Value::Str("open".into())),
            ),
        ]),
    );
    rich.added.insert(
        EntityGuid(0x8000_0000_0000_0042),
        BTreeMap::from([("game::Prop".to_string(), prop(5))]),
    );
    rich.added.insert(EntityGuid(0x31), BTreeMap::new());
    // WPART-36: a component the game took away.
    rich.removed_components.insert(
        EntityGuid(0x21),
        std::collections::BTreeSet::from(["game::Pos".to_string()]),
    );
    vec![
        CellDelta::default().encode().unwrap(),
        rich.encode().unwrap(),
    ]
}

fn manifests() -> Vec<Vec<u8>> {
    let empty = ManifestBuilder::new(GridDesc::default());
    let mut rich = ManifestBuilder::new(GridDesc::default());
    rich.add_layer(ManifestLayer {
        id: DataLayerId(1),
        kind: DataLayerKind::TimeOfDay,
        priority: 0,
        replicated: false,
    });
    let record = |kind, layer, asset, bytes| PayloadRecord {
        kind,
        layer,
        asset: AssetId(asset),
        level: 0,
        stored_bytes: bytes,
        raw_bytes: bytes * 2,
    };
    rich.add_payload(cell(0, 3, 4), record(11, None, 0x10, 1000));
    rich.add_payload(cell(0, 3, 4), record(12, Some(DataLayerId(1)), 0x11, 300));
    rich.add_payload(cell(0, 9, 4), record(11, None, 0x12, 50));
    rich.add_payload(cell(1, 1, 2), record(13, None, 0x13, 70));
    rich.add_dependency(cell(0, 3, 4), AssetId(0x99));
    rich.include_height(cell(0, 9, 4), -5.0, 120.0);
    // WPART-15: a seed with interiors and portals, so the fuzzer damages those tables too.
    let mut interiors = rich.clone();
    let room = |x: f64| DAabb {
        min: WorldPos(DVec3::new(x, 0.0, 10.0)),
        max: WorldPos(DVec3::new(x + 10.0, 4.0, 20.0)),
    };
    interiors.add_interior(InteriorDesc {
        id: InteriorId(1),
        bounds: room(10.0),
    });
    interiors.add_interior(InteriorDesc {
        id: InteriorId(2),
        bounds: room(20.0),
    });
    let portal = |id: u32, from: u32, to: Option<u32>, x: f64| PortalRecord {
        id: PortalId(id),
        from: InteriorId(from),
        to: to.map(InteriorId),
        kind: PortalKind::Door,
        flags: PORTAL_STARTS_OPEN,
        door: Some(EntityGuid(0xD0 + u64::from(id))),
        centre: WorldPos(DVec3::new(x, 1.0, 15.0)),
        normal: [1.0, 0.0, 0.0],
        half_extents: [0.5, 1.0],
    };
    interiors.add_portal(portal(1, 1, None, 10.0));
    interiors.add_portal(portal(2, 1, Some(2), 20.0));
    interiors.add_interior_payload(InteriorId(1), record(11, None, 0x20, 400));
    interiors.add_interior_payload(InteriorId(2), record(13, None, 0x21, 90));
    interiors.add_interior_dependency(InteriorId(2), AssetId(0x98));
    vec![
        empty.finish().unwrap(),
        rich.finish().unwrap(),
        interiors.finish().unwrap(),
    ]
}

fn layer_tables() -> Vec<Vec<u8>> {
    vec![
        b"[]".to_vec(),
        br#"[
            (id: (2), name: "heist", kind: Mission, priority: 20, replicated: true,
             condition: Flag("heist")),
            (id: (1), name: "night", kind: TimeOfDay, priority: 10,
             condition: HourRange(from: 20.0, to: 6.0)),
            (id: (3), name: "winter", kind: Seasonal, priority: 10),
        ]"#
        .to_vec(),
    ]
}

fn read_layers(bytes: &[u8]) -> Result<DataLayerTable, String> {
    let text = std::str::from_utf8(bytes).map_err(|err| err.to_string())?;
    DataLayerTable::from_ron(PartitionRole::Client, text).map_err(|err| err.to_string())
}

/// Walks a parsed entity payload as the activation pipeline does.
fn walk_entities(payload: &EntityPayload<'_>) {
    let _ = payload.types().count();
    let _ = payload.type_layouts().count();
    for index in 0..payload.len() + 1 {
        let _ = payload.guid(index);
        for component in payload.components(index) {
            let _ = (component.type_path.len(), component.value.len());
        }
    }
}

fn walk_instances(list: &InstanceList<'_>) {
    for record in list.iter() {
        let _ = record.transform.point(DVec3::new(1.0, 2.0, 3.0));
        assert!(record.overrides().count() <= record.override_count());
        for o in record.overrides() {
            let _ = (o.path().count(), o.type_path.len(), o.patch.len());
        }
    }
    let _ = list.get(list.len());
}

#[test]
fn fuzz_decoders() {
    let levels: BTreeMap<AssetId, Vec<u8>> = BTreeMap::from([(HUT, hut()), (CAMP, camp())]);
    let meshes = static_meshes();
    let entity_seeds = entities();
    let lists = instance_lists();
    let level_seeds: Vec<Vec<u8>> = levels.values().cloned().collect();
    let hlods = hlod_descs();
    let atlases = hlod_atlases();
    let deltas = cell_deltas();
    let manifest_seeds = manifests();
    let tables = layer_tables();
    for seed in &meshes {
        assert!(StaticMeshes::decode(seed).is_ok());
    }
    for seed in &entity_seeds {
        assert!(EntityPayload::parse(seed).is_ok());
    }
    for seed in &lists {
        let list = InstanceList::parse(seed).unwrap();
        assert!(expand_instances(&list, &|id| levels.get(&id).map(Vec::as_slice)).is_ok());
    }
    for seed in &level_seeds {
        assert!(LevelPayload::parse(seed).is_ok());
    }
    for seed in &hlods {
        assert!(HlodDesc::decode(seed).is_ok());
    }
    for seed in &atlases {
        assert!(HlodAtlas::parse(seed).is_ok());
    }
    for seed in &deltas {
        assert!(CellDelta::decode(seed).is_ok());
    }
    for seed in &manifest_seeds {
        assert!(WorldManifest::open(seed.as_slice()).is_ok());
    }
    for seed in &tables {
        assert!(read_layers(seed).is_ok());
    }
    let grid = GridDesc::default();
    Fuzzer::new(Some(PROBE))
        .target(Target::new("world_static_meshes", meshes, |bytes| {
            round_trip(bytes, StaticMeshes::decode, |m| {
                m.encode().expect("a decoded payload encodes")
            });
        }))
        // No round trip: the payload may carry component layout hashes, which the builder
        // writes only from a type registry, so the parsed form cannot be written back as is.
        .target(Target::new("world_entities", entity_seeds, |bytes| {
            if let Ok(payload) = EntityPayload::parse(bytes) {
                walk_entities(&payload);
            }
        }))
        // A cell's list, expanded against two fixed levels: what activation does with it,
        // decoding each override's patch on the way.
        .target(Target::new("world_instances", lists, move |bytes| {
            if let Ok(list) = InstanceList::parse(bytes) {
                walk_instances(&list);
                let _ = expand_instances(&list, &|id| levels.get(&id).map(Vec::as_slice));
            }
        }))
        .target(Target::new("world_level", level_seeds, |bytes| {
            if let Ok(level) = LevelPayload::parse(bytes) {
                walk_entities(level.entities());
                walk_instances(level.instances());
            }
        }))
        .target(Target::new("world_hlod_desc", hlods, |bytes| {
            round_trip(bytes, HlodDesc::decode, |d| {
                d.encode().expect("a decoded descriptor encodes")
            });
        }))
        .target(Target::new("world_hlod_atlas", atlases, |bytes| {
            // Read in place, so no round trip through an owned value: what parses writes
            // back to exactly its bytes.
            if let Ok(atlas) = HlodAtlas::parse(bytes) {
                assert_eq!(atlas.encode(), bytes, "an atlas writes back its own bytes");
            }
        }))
        .target(Target::new("world_cell_delta", deltas, |bytes| {
            round_trip(bytes, CellDelta::decode, |d| {
                d.encode().expect("a decoded delta encodes")
            });
        }))
        // No encoder on the read side: a manifest is used in place. Every accessor a streamer
        // calls must be safe on whatever `open` accepted.
        .target(Target::new(
            "world_manifest",
            manifest_seeds,
            move |bytes| {
                let Ok(manifest) = WorldManifest::open(bytes) else {
                    return;
                };
                let _ = (manifest.layers().count(), manifest.kinds().count());
                let _ = manifest.layer_index(DataLayerId(1));
                for record in manifest.cells() {
                    let _ = record.content_bounds(&grid);
                    let _ = manifest.payloads(&record).count();
                    let _ = manifest.dependencies(&record).count();
                    let _ = manifest.find(record.id);
                }
                for level in [0, 1, 7, 255] {
                    let _ = manifest.level_range(level);
                    let _ = manifest.descendants(cell(1, 1, 2), level);
                }
                let _ = manifest.cell(manifest.cell_count());
                for record in manifest.interiors() {
                    let _ = manifest.interior_payloads(&record).count();
                    let _ = manifest.interior_dependencies(&record).count();
                    let _ = manifest.find_interior(record.id);
                }
                for record in manifest.portals() {
                    let _ = manifest.find_portal(record.id);
                }
                let _ = manifest.interior(manifest.interior_count());
                let _ = manifest.portal(manifest.portal_count());
                // And the graph built over it, as a partition does.
                let graph = PortalGraph::from_manifest(&manifest);
                let _ = graph.interior_at(WorldPos(DVec3::new(15.0, 1.0, 15.0)));
                let mut links = Vec::new();
                for id in graph.interiors().collect::<Vec<_>>() {
                    graph.portals(id, &mut links);
                }
            },
        ))
        .target(Target::new("world_layer_table", tables, |bytes| {
            round_trip(bytes, read_layers, |t| {
                t.to_ron().expect("a read table writes").into_bytes()
            });
        }))
        .run_or_panic();
}
