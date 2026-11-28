//! PROC-11: the P4 reference world, baked, written into terrain, cooked and streamed, against
//! its goldens. One bake and cook is shared by the tests that only read it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use euc_asset_db::AssetId;
use euc_ddc::{DerivedDataCache, StepRunner};
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_nav::{LaneChunkKey, LaneKind as NavLaneKind, LaneSettings};
use euc_nav_build::{
    cook_lane_chunks, crossing_connectors, JunctionArmInput, JunctionInput, LaneCellInput,
    LaneRunInput, LaneTravel,
};
use euc_procgen::{EvalConfig, NodeRegistry, ProcGraph};
use euc_procgen_bake::reference::{
    golden_text, reference_files, ReferenceCook, ReferenceWorld, LAYER_ALPINE, LAYER_FOREST,
    LAYER_MEADOW, LAYER_ROAD, LAYER_ROCK, LAYER_WATER, REFERENCE_BAKE, REFERENCE_GOLDEN,
    REFERENCE_GRAPH, REFERENCE_OVERRIDES,
};
use euc_procgen_bake::{BakeResult, BakeSpec, BakedElements, BakedSet, Baker, OverrideSet};
use euc_terrain::{
    register_payload_kinds, FoliageInstances, SamplePrecision, Terrain, TerrainLayerId,
    TILE_RESOLUTION,
};
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, PartitionRole, PayloadRecord,
    ScriptedIo, StreamConfig, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("registers");
    euc_procgen_nodes_offline::register(&mut registry).expect("registers");
    registry
}

/// A scratch folder for one derived-data cache, emptied first; the caller removes it.
fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir()
        .join("euc_procgen_bake_reference")
        .join(format!("{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

fn runner(dir: &std::path::Path, workers: usize) -> StepRunner {
    let ddc = Arc::new(DerivedDataCache::open(dir, 1 << 30).expect("opens"));
    StepRunner::new(ddc).with_workers(workers)
}

struct Shared {
    world: ReferenceWorld,
    bake: BakeResult,
    cook: ReferenceCook,
}

/// The world baked on four workers and cooked, once per test process.
fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| {
        let world = ReferenceWorld::load().expect("loads");
        let dir = scratch("shared");
        let bake = world
            .bake(&runner(&dir, 4), &registry())
            .expect("the reference world bakes");
        let _ = std::fs::remove_dir_all(&dir);
        let cook = world.cook(&bake).expect("the reference world cooks");
        Shared { world, bake, cook }
    })
}

fn content_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../content")
}

#[test]
fn the_reference_world_matches_its_golden() {
    let s = shared();
    let now = golden_text(&s.bake, &s.cook);
    let path = content_dir().join(REFERENCE_GOLDEN);
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        std::fs::write(&path, &now).expect("writes the golden");
    }
    let kept = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        kept == now,
        "the reference world changed. A golden change needs a person's approval: review what \
         moved, then run this test with EUC_BLESS=1 to rewrite engine/content/{REFERENCE_GOLDEN}.\n\
         now:\n{now}"
    );
}

fn layer_somewhere(cook: &ReferenceCook, id: TerrainLayerId) -> bool {
    cook.sources.cells().any(|cell| {
        cook.sources.tile(cell).is_some_and(|tile| {
            tile.layers
                .iter()
                .any(|l| l.id == id && l.weights.iter().any(|w| *w > 0))
        })
    })
}

fn towns(bake: &BakeResult) -> Vec<[f64; 2]> {
    let file = bake.file("towns.procset.ron").expect("towns");
    let set = BakedSet::from_ron(std::str::from_utf8(&file.bytes).expect("text")).expect("set");
    let BakedElements::Points(points) = set.elements else {
        panic!("towns are points");
    };
    points.iter().map(|p| [p.x, p.z]).collect()
}

#[test]
fn the_reference_world_runs_every_p4_feature() {
    let Shared { world, bake, cook } = shared();

    // The bake: every output written, both overrides applied with nothing to report.
    let names: Vec<&str> = bake
        .manifest
        .outputs
        .iter()
        .map(|o| o.name.as_str())
        .collect();
    let wanted: Vec<&str> = world.spec.outputs.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, wanted);
    assert_eq!(bake.manifest.overrides.applied, 2);
    assert!(
        bake.manifest.overrides.issues.is_empty(),
        "{:?}",
        bake.manifest.overrides.issues
    );

    // Terrain sources: every one of the 8 × 8 cells, each biome somewhere, nothing kept.
    let t = &cook.terrain;
    assert_eq!(t.report.written.len(), 64, "{:?}", t.report);
    assert!(t.report.kept.is_empty() && t.report.partly_covered.is_empty());
    assert_eq!(cook.tiles.len(), 64);
    assert!(cook
        .tiles
        .iter()
        .all(|tile| tile.resolution() == TILE_RESOLUTION));
    assert!(!cook.far.is_empty());
    for layer in [
        LAYER_MEADOW,
        LAYER_FOREST,
        LAYER_ALPINE,
        LAYER_ROCK,
        LAYER_WATER,
        LAYER_ROAD,
    ] {
        assert!(layer_somewhere(cook, layer), "no {layer:?} anywhere");
    }

    // Roads: a highway per spanning-tree link, valid, meeting at every town two of them share,
    // and every one in the road data.
    let towns = towns(bake);
    assert_eq!(towns.len(), 4);
    assert!(t.spline_issues.is_empty(), "{:?}", t.spline_issues);
    assert_eq!(cook.roads.len(), towns.len() - 1);
    let mut shared_towns = 0;
    for town in &towns {
        let ends: Vec<f64> = t
            .splines
            .iter()
            .flat_map(|r| [&r.points[0], &r.points[r.points.len() - 1]])
            .filter(|p| [p.pos.0.x, p.pos.0.z] == *town)
            .map(|p| p.pos.0.y)
            .collect();
        assert!(!ends.is_empty(), "{town:?} is not joined");
        if ends.len() < 2 {
            continue;
        }
        assert!(ends.iter().all(|y| y.to_bits() == ends[0].to_bits()));
        let junction = cook.junctions.iter().find(|j| {
            let (dx, dz) = (j.pos.0.x - town[0], j.pos.0.z - town[1]);
            dx * dx + dz * dz < 30.0 * 30.0
        });
        let junction = junction.unwrap_or_else(|| panic!("no junction at {town:?}"));
        assert_eq!(junction.arms.len(), ends.len());
        shared_towns += 1;
    }
    assert!(shared_towns >= 1, "no town is shared");
    for road in &t.splines {
        road.validate().expect("valid");
        assert!(
            cook.road_data
                .iter()
                .any(|cell| cell.lanes.iter().any(|lane| lane.spline_id == road.id)),
            "no lanes of road {}",
            road.id
        );
    }

    // Foliage: baked trees and boulders and terrain's own shrubs, none refused.
    assert!(t.foliage_issues.is_empty(), "{:?}", t.foliage_issues);
    let mut per_type = vec![0usize; world.foliage_types.len()];
    for cell in &cook.foliage {
        for instance in &cell.instances {
            per_type[usize::from(instance.type_index)] += 1;
        }
    }
    assert!(per_type.iter().all(|n| *n > 0), "{per_type:?}");
}

#[test]
fn the_reference_bake_is_the_same_bytes_on_other_workers_and_tiles_and_is_cached() {
    let s = shared();
    let registry = registry();
    // The shared bake ran on four workers and 512 m tiles; this one on two and 256 m.
    let dir = scratch("two-workers");
    let runner = runner(&dir, 2);
    let baker = Baker::new(&runner, &registry).with_config(EvalConfig { tile_size_m: 256.0 });
    let again = baker
        .bake(&s.world.spec, &s.world.graph, &s.world.overrides)
        .expect("bakes");
    assert!(!again.cache_hit);
    assert_eq!(again.files.len(), s.bake.files.len());
    for (a, b) in again.files.iter().zip(&s.bake.files) {
        assert_eq!(a.path, b.path);
        assert!(a.bytes == b.bytes, "{} differs", a.path);
    }
    let cached = baker
        .bake(&s.world.spec, &s.world.graph, &s.world.overrides)
        .expect("bakes");
    assert!(cached.cache_hit);
    assert_eq!(cached.manifest, again.manifest);
    drop(runner);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_reference_world_streams_through_world_partition() {
    let s = shared();
    let grid = s.world.grid;
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(3);
    for (n, (cell, kind, bytes)) in s.cook.payloads().into_iter().enumerate() {
        let asset = AssetId(n as u128 + 1);
        builder.add_payload(
            cell,
            PayloadRecord {
                kind: payload_kind_hash(kind),
                layer: None,
                asset,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        io.insert(asset, 0, bytes);
    }
    let manifest = WorldManifest::open(builder.finish().expect("builds")).expect("opens");
    let mut activation = Activation::new(PartitionRole::Client);
    register_payload_kinds(&mut activation, grid).expect("registers");
    let mut streamer = CellStreamer::new(manifest, StreamConfig::default());
    let mut ecs = World::new(WorldDesc::default());

    // The cell north-east of the origin, with its tile and foliage.
    let cell = CellId::from_world(WorldPos(DVec3::new(10.0, 0.0, 20.0)), 0, &grid);
    let foliage = s
        .cook
        .foliage
        .iter()
        .find(|f| f.cell == cell)
        .map_or(0, |f| f.instances.len());
    assert!(foliage > 0, "the test cell has foliage");
    streamer.set_wanted(cell, true, None);
    for tick in 1..=24 {
        io.set_tick(tick);
        let mut activator = activation.with_world(&mut ecs);
        streamer.update(tick, &mut io, &mut activator);
    }
    assert_eq!(streamer.state(cell), CellState::Active);
    let terrain = ecs.resource::<Terrain>().expect("terrain");
    let origin = cell.bounds(&grid).min;
    for (i, j) in [(10usize, 20usize), (64, 64), (127, 3)] {
        let at = WorldPos(DVec3::new(
            origin.0.x + i as f64,
            0.0,
            origin.0.z + j as f64,
        ));
        let sample = terrain.sample(at);
        assert_eq!(sample.precision, SamplePrecision::Tile);
        let source = s.cook.sources.tile(cell).expect("source tile").heights
            [j * usize::from(TILE_RESOLUTION) + i];
        assert!(
            (sample.height_m - f64::from(source)).abs() < 0.01,
            "{} against {source}",
            sample.height_m
        );
    }
    assert_eq!(
        ecs.resource::<FoliageInstances>().expect("foliage").len(),
        foliage
    );
    assert_eq!(activation.counters().unknown_kind_payloads, 0);
}

#[test]
fn the_reference_files_read_back_and_name_each_other() {
    let files = reference_files();
    let on_disk = |path: &str| {
        std::fs::read_to_string(content_dir().join(path))
            .expect("reads")
            .replace("\r\n", "\n")
    };
    // The text built into the crate is the file in the content folder.
    for (path, text) in files {
        assert_eq!(on_disk(path), text, "{path}");
    }
    let graph = ProcGraph::from_ron(files[0].1).expect("graph");
    let spec = BakeSpec::from_ron(files[1].1).expect("bake");
    let overrides = OverrideSet::from_ron(files[2].1).expect("overrides");
    assert_eq!(
        [files[0].0, files[1].0, files[2].0],
        [REFERENCE_GRAPH, REFERENCE_BAKE, REFERENCE_OVERRIDES]
    );
    assert_eq!(spec.graph, REFERENCE_GRAPH);
    assert_eq!(overrides.bake, spec.name);
    // Each reads back to the same value from its own canonical text.
    assert_eq!(
        ProcGraph::from_ron(&graph.to_ron().expect("writes")).expect("reads"),
        graph
    );
    assert_eq!(BakeSpec::from_ron(&spec.to_ron()).expect("reads"), spec);
    assert_eq!(
        OverrideSet::from_ron(&overrides.to_ron()).expect("reads"),
        overrides
    );
}

/// What a world's lane cook does with terrain's road data (as `euc_terrain_cook`'s
/// `lane_export.rs` does).
fn lane_input(data: &euc_terrain::RoadCellData, grid: &euc_world::GridDesc) -> LaneCellInput {
    use euc_terrain::{LaneDirection, LaneKind};
    LaneCellInput {
        chunk: LaneChunkKey(data.cell.to_bits()),
        origin: euc_terrain::RoadCellData::origin(data.cell, grid),
        runs: data
            .lanes
            .iter()
            .map(|l| LaneRunInput {
                road: l.spline_id,
                lane: l.lane,
                kind: match l.kind {
                    LaneKind::Car => NavLaneKind::Car,
                    LaneKind::Bus => NavLaneKind::Bus,
                    LaneKind::Bike => NavLaneKind::Bike,
                    LaneKind::Tram => NavLaneKind::Tram,
                    LaneKind::Rail => NavLaneKind::Rail,
                    LaneKind::Sidewalk => NavLaneKind::Sidewalk,
                    LaneKind::Parking => NavLaneKind::Parking,
                },
                travel: match l.direction {
                    LaneDirection::Forward => LaneTravel::Forward,
                    LaneDirection::Backward => LaneTravel::Backward,
                    LaneDirection::Both => LaneTravel::Both,
                },
                width_m: l.width_m,
                speed_limit_mps: l.speed_limit_mps,
                s_start_m: l.s_start_m,
                s_end_m: l.s_end_m,
                points: l
                    .points
                    .iter()
                    .map(|p| euc_math::Vec3::new(p[0], p[1], p[2]))
                    .collect(),
            })
            .collect(),
        junctions: data
            .junctions
            .iter()
            .map(|j| JunctionInput {
                id: j.id,
                pos: euc_math::Vec3::new(j.pos[0], j.pos[1], j.pos[2]),
                radius_m: j.radius_m,
                arms: j
                    .arms
                    .iter()
                    .map(|a| JunctionArmInput {
                        road: a.spline_id,
                        s_m: a.s_m,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// NAV-19: every junction of the reference world goes through the lane cook with no two
/// connectors of one arm joining one kind crossing, U-turns on or off. TERR-32: the two
/// junctions at the shared town overlapped and are one, so every road joins the others there
/// without U-turns.
#[test]
fn the_reference_junctions_cook_with_no_crossing_connectors() {
    let Shared { world, cook, .. } = shared();
    let cells: Vec<LaneCellInput> = cook
        .road_data
        .iter()
        .map(|d| lane_input(d, &world.grid))
        .collect();
    assert_eq!(cook.junctions.len(), 1);
    assert_eq!(cook.junctions[0].arms.len(), 3);
    for u_turns in [false, true] {
        let settings = LaneSettings {
            u_turns,
            ..LaneSettings::default()
        };
        let chunks = cook_lane_chunks(&cells, &settings).expect("the lanes cook");
        let junctions: usize = chunks.iter().map(|c| c.junctions.len()).sum();
        assert_eq!(junctions, cook.junctions.len(), "u-turns {u_turns}");
        // Every road both arrives at and leaves the junction through connectors to another
        // road. Before TERR-32 road 1 started inside a second junction that lay inside the
        // first, and joined nothing without U-turns.
        let connectors: Vec<_> = chunks.iter().flat_map(|c| c.connectors.iter()).collect();
        for road in &cook.roads {
            let id = road.road().id;
            let into = connectors
                .iter()
                .any(|x| x.to.road == id && x.from.road != id);
            let out_of = connectors
                .iter()
                .any(|x| x.from.road == id && x.to.road != id);
            assert!(into && out_of, "road {id} joins nothing, u-turns {u_turns}");
        }
        assert_eq!(crossing_connectors(&chunks), vec![], "u-turns {u_turns}");
    }
}
