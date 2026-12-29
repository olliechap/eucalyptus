//! PROC-20: a bake's splines written into terrain as `SplineRoad`s. The gate: highways from
//! `road.highway@3` validate, cook through `RoadCurve` and `apply_roads` with the ground on
//! their surface, meet at junctions at every town they share (PROC-24: one height per town),
//! and cook into road data; a
//! re-bake keeps a road a person moved, and every road keeps its world id.

mod common;

use std::collections::BTreeMap;

use common::*;
use euc_procgen::NodeRegistry;
use euc_procgen::{
    Edge, GridRect, NodeInstance, NodeStableId, NodeTypeName, ParamValue, Params, PinRef, ProcGraph,
};
use euc_procgen_bake::{
    superelevation, BakeError, BakeOutput, BakeResult, BakeSpec, Baker, OverrideSet, RoadStyle,
    SplineIssue, StyleProfilePoint, TerrainBake, TerrainTarget, TerrainWrite,
};
use euc_procgen_nodes_offline::register;
use euc_terrain::{
    LaneDirection, LaneKind, SplineKind, SplinePoint, SplineRoad, TerrainLayerId,
    MAX_SPLINE_BANK_RAD, TILE_RESOLUTION,
};
use euc_terrain_cook::{
    cook_road_data, find_junctions, spline_hash, JunctionParams, KeptSpline, KeptSplineBecause,
    RoadCurve, RoadMeshParams, SourceMeta, SourceSet, SourceTile, SourceWriteRecord,
};
use euc_world::{CellId, GridDesc};

/// 8 × 8 cells of 128 m: the world is -512 m to 512 m.
fn world() -> GridDesc {
    GridDesc::new(128.0, 3, 3, 64.0).expect("grid")
}

const GROUND: u64 = 1;
const ANCHORS: u64 = 2;
const HIGHWAY: u64 = 3;
const SEED: u64 = 0x6869_6768;
/// Four towns; a spanning tree joins them with three highways, so a town ends two of them.
const TOWNS: [[f64; 2]; 4] = [
    [-400.0, -380.0],
    [380.0, -340.0],
    [20.0, 400.0],
    [360.0, 320.0],
];

fn node(id: u64, node_type: &str, params: &[(&str, ParamValue)]) -> NodeInstance {
    let mut set = Params::new();
    for (name, value) in params {
        set.set(name, value.clone());
    }
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: NodeTypeName::parse(node_type).expect("type"),
        params: set,
    }
}

fn link(from: (u64, &str), to: (u64, &str)) -> Edge {
    Edge {
        from: pin(from.0, from.1),
        to: pin(to.0, to.1),
    }
}

fn f(value: f64) -> ParamValue {
    ParamValue::Float(value)
}

/// Hills, the towns, and highways between them.
fn highway_graph() -> ProcGraph {
    let towns = TOWNS
        .iter()
        .map(|[x, z]| ParamValue::List(vec![f(*x), f(*z)]))
        .collect();
    ProcGraph {
        nodes: vec![
            node(
                GROUND,
                "terrain.noise@1",
                &[
                    ("wavelength_m", f(600.0)),
                    ("amplitude_m", f(40.0)),
                    ("octaves", ParamValue::Int(3)),
                ],
            ),
            node(
                ANCHORS,
                "points.anchors@1",
                &[("points", ParamValue::List(towns))],
            ),
            node(HIGHWAY, "road.highway@3", &[("speed_limit_mps", f(30.0))]),
        ],
        edges: vec![
            link((GROUND, "height"), (HIGHWAY, "height")),
            link((ANCHORS, "points"), (HIGHWAY, "anchors")),
        ],
        ..ProcGraph::default()
    }
}

fn style(tag: &str) -> RoadStyle {
    RoadStyle {
        tag: tag.into(),
        lane_width_m: 3.5,
        sidewalk_width_m: 0.0,
        parking_width_m: 0.0,
        surface_layer: 1,
        shoulder_layer: Some(2),
        flatten_falloff_m: 10.0,
        priority: 3,
        lift_m: 0.02,
        profile: vec![],
        v_length_m: 8.0,
        max_superelevation: 0.08,
    }
}

fn roads_output(name: &str, pin: PinRef, styles: Vec<RoadStyle>) -> BakeOutput {
    BakeOutput {
        name: name.into(),
        pin,
        drift_m: 16.0,
        terrain: Some(TerrainTarget::Splines { styles }),
    }
}

/// The highways over the whole world at 4 m.
fn highway_spec() -> BakeSpec {
    BakeSpec {
        name: "test_zone".into(),
        seed: SEED,
        resolution_m: 4.0,
        region: GridRect::new(-128, -128, 256, 256),
        outputs: vec![roads_output(
            "highways",
            pin(HIGHWAY, "splines"),
            vec![style("highway")],
        )],
        ..spec()
    }
}

fn full_registry() -> NodeRegistry {
    let mut registry = registry();
    register(&mut registry).expect("registers");
    registry
}

fn bake(spec: &BakeSpec, graph: &ProcGraph, workers: usize) -> BakeResult {
    let registry = full_registry();
    let runner = runner("roads", workers);
    Baker::new(&runner, &registry)
        .bake(spec, graph, &OverrideSet::empty("test_zone"))
        .expect("bakes")
}

fn write(
    result: &BakeResult,
    spec: &BakeSpec,
    splines: &[SplineRoad],
    previous: Option<&SourceWriteRecord>,
) -> Result<TerrainBake, BakeError> {
    let sources = SourceSet::new(world(), vec![]).expect("set");
    let meta: BTreeMap<CellId, SourceMeta> = BTreeMap::new();
    result.write_terrain(
        spec,
        &TerrainWrite {
            grid: world(),
            tile_resolution: TILE_RESOLUTION,
            sources: &sources,
            meta: &meta,
            foliage_types: &[],
            splines,
            previous,
        },
    )
}

/// A hand-made path in a corner, id 0.
fn hand_path() -> SplineRoad {
    let point = |x: f64| SplinePoint {
        pos: euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, 480.0)),
        width_m: 2.0,
        bank_rad: 0.0,
    };
    SplineRoad {
        id: 0,
        kind: SplineKind::Path,
        points: vec![point(-480.0), point(-440.0)],
        profile: euc_terrain::RoadProfile::flat(0.0),
        lanes: vec![],
        surface_layer: TerrainLayerId(4),
        shoulder_layer: None,
        flatten_falloff_m: 0.0,
        priority: 0,
    }
}

/// The source height at world `(x, z)`, bilinear between the four samples around it.
fn height_at(sources: &SourceSet, x: f64, z: f64) -> f64 {
    let (gx, gz) = (x + 512.0, z + 512.0);
    let (cx, cz) = ((gx / 128.0).floor() as u32, (gz / 128.0).floor() as u32);
    let tile = sources
        .tile(CellId::new(0, cx, cz, 0).expect("cell"))
        .expect("tile");
    let (lx, lz) = (gx - f64::from(cx) * 128.0, gz - f64::from(cz) * 128.0);
    let (i, j) = (lx.floor() as usize, lz.floor() as usize);
    let (fx, fz) = (lx - i as f64, lz - j as f64);
    let n = usize::from(TILE_RESOLUTION);
    let h = |i: usize, j: usize| f64::from(tile.heights[j * n + i]);
    let top = h(i, j) * (1.0 - fx) + h(i + 1, j) * fx;
    let bottom = h(i, j + 1) * (1.0 - fx) + h(i + 1, j + 1) * fx;
    top * (1.0 - fz) + bottom * fz
}

fn ground_xz(p: &SplinePoint) -> [f64; 2] {
    [p.pos.0.x, p.pos.0.z]
}

#[test]
fn baked_highways_become_terrain_roads_that_cook_and_meet() {
    let spec = highway_spec();
    let result = bake(&spec, &highway_graph(), 2);
    let out = write(&result, &spec, &[hand_path()], None).expect("writes");
    assert!(out.spline_issues.is_empty(), "{:?}", out.spline_issues);
    assert_eq!(out.splines.len(), 4);
    assert_eq!(out.splines[0], hand_path(), "the hand path is untouched");
    assert_eq!(out.spline_report.added, vec![1, 2, 3]);
    let roads: Vec<&SplineRoad> = out.splines[1..].iter().collect();
    for road in &roads {
        road.validate().expect("valid");
        assert_eq!(road.kind, SplineKind::Road);
        // Two lanes each way (the node's default), 3.5 m apart, centred.
        let lanes: Vec<(f32, LaneDirection)> = road
            .lanes
            .iter()
            .map(|l| (l.offset_m, l.direction))
            .collect();
        assert_eq!(
            lanes,
            vec![
                (-5.25, LaneDirection::Backward),
                (-1.75, LaneDirection::Backward),
                (1.75, LaneDirection::Forward),
                (5.25, LaneDirection::Forward),
            ]
        );
        assert!(road
            .lanes
            .iter()
            .all(|l| l.kind == LaneKind::Car && l.speed_limit_mps == 30.0));
        assert_eq!(road.surface_layer, TerrainLayerId(1));
        assert_eq!(road.shoulder_layer, Some(TerrainLayerId(2)));
        assert_eq!((road.priority, road.flatten_falloff_m), (3, 10.0));
    }

    // The roads cook: flat ground under all of them is flattened to their surface.
    let curves: Vec<RoadCurve> = out
        .splines
        .iter()
        .cloned()
        .map(|s| RoadCurve::new(s).expect("samples"))
        .collect();
    let grid = world();
    let tiles: Vec<SourceTile> = (0..8)
        .flat_map(|y| (0..8).map(move |x| (x, y)))
        .map(|(x, y)| {
            SourceTile::from_fn(
                CellId::new(0, x, y, 0).expect("cell"),
                TILE_RESOLUTION,
                |_, _| 0.0,
            )
        })
        .collect();
    let mut sources = SourceSet::new(grid, tiles).expect("set");
    let changed = sources.apply_roads(&curves);
    assert!(changed.len() >= 6, "{changed:?}");
    let mut probes = 0;
    for curve in &curves[1..] {
        let len = curve.length_m();
        for station in curve.stations().iter().step_by(40) {
            // Away from the towns, where two roads end together.
            if station.s_m < 40.0 || station.s_m > len - 40.0 {
                continue;
            }
            let (p, want) = (station.pos.0, station.pos.0.y);
            let got = height_at(&sources, p.x, p.z);
            assert!(
                (got - want).abs() < 0.02,
                "ground {got} under a road at {want} ({}, {})",
                p.x,
                p.z
            );
            probes += 1;
        }
    }
    assert!(probes > 50, "{probes} probes");

    // Highways that end together at a town end there at one height (PROC-24), so every
    // shared town is a junction with an arm for each of them. Before PROC-24 the gate's two
    // shared towns had their ends 1.2 m and 3.3 m apart, and the second made no junction.
    let params = JunctionParams::default();
    let junctions = find_junctions(&curves, &params);
    let mut met = 0;
    for town in TOWNS {
        let ends: Vec<f64> = roads
            .iter()
            .flat_map(|r| [&r.points[0], &r.points[r.points.len() - 1]])
            .filter(|p| ground_xz(p) == town)
            .map(|p| p.pos.0.y)
            .collect();
        assert!(!ends.is_empty(), "{town:?} is not joined");
        if ends.len() < 2 {
            continue;
        }
        assert!(
            ends.iter().all(|y| y.to_bits() == ends[0].to_bits()),
            "{town:?}: ends at {ends:?}"
        );
        let near = junctions.iter().find(|j| {
            let (dx, dz) = (j.pos.0.x - town[0], j.pos.0.z - town[1]);
            dx * dx + dz * dz < 30.0 * 30.0
        });
        let junction = near.unwrap_or_else(|| panic!("no junction at {town:?}"));
        assert_eq!(junction.arms.len(), ends.len(), "{junction:?}");
        met += 1;
    }
    assert_eq!(met, 2, "both shared towns meet");

    // And their road data: lane runs of every highway, named by the writer's ids.
    let data = cook_road_data(&grid, &curves, &junctions, &RoadMeshParams::default());
    for id in 1..=3 {
        assert!(
            data.iter()
                .any(|cell| cell.lanes.iter().any(|lane| lane.spline_id == id)),
            "no lanes of road {id}"
        );
    }
    assert!(data.iter().any(|cell| !cell.junctions.is_empty()));
}

#[test]
fn banks_lean_into_turns_within_the_style_s_limit() {
    let spec = highway_spec();
    let result = bake(&spec, &highway_graph(), 2);
    let out = write(&result, &spec, &[], None).expect("writes");
    let limit = 0.08f32.atan() + 1e-6;
    let mut leaning = 0;
    for road in &out.splines {
        let last = road.points.len() - 1;
        assert_eq!(
            (road.points[0].bank_rad, road.points[last].bank_rad),
            (0.0, 0.0)
        );
        let points: Vec<[f64; 3]> = road
            .points
            .iter()
            .map(|p| [p.pos.0.x, p.pos.0.y, p.pos.0.z])
            .collect();
        let banks: Vec<f32> = road.points.iter().map(|p| p.bank_rad).collect();
        assert_eq!(banks, superelevation(&points, 30.0, 0.08));
        for k in 1..last {
            let bank = road.points[k].bank_rad;
            assert!(bank.abs() <= limit && bank.abs() <= MAX_SPLINE_BANK_RAD);
            let (a, b, c) = (points[k - 1], points[k], points[k + 1]);
            let cross = (b[0] - a[0]) * (c[2] - b[2]) - (b[2] - a[2]) * (c[0] - b[0]);
            // Right turns lower the right edge (positive), left turns the left.
            assert!(bank == 0.0 || (bank > 0.0) == (cross > 0.0));
            if bank != 0.0 {
                leaning += 1;
            }
        }
    }
    assert!(leaning > 0, "no turn leans");

    // With no superelevation the graph's bank (0 from the highway node) is kept.
    let mut flat = style("highway");
    flat.max_superelevation = 0.0;
    let spec = BakeSpec {
        outputs: vec![roads_output(
            "highways",
            pin(HIGHWAY, "splines"),
            vec![flat],
        )],
        ..highway_spec()
    };
    let out = write(&bake(&spec, &highway_graph(), 2), &spec, &[], None).expect("writes");
    assert!(out
        .splines
        .iter()
        .all(|r| r.points.iter().all(|p| p.bank_rad == 0.0)));
}

/// One lane: offset, width, way, kind and speed.
type LaneRow = (f32, f32, LaneDirection, LaneKind, f32);

#[test]
fn parking_lanes_lie_between_the_lanes_and_the_sidewalks() {
    let written = |width_m: f64| {
        let mut graph = graph();
        let lines = graph.nodes.iter_mut().find(|n| n.stable_id.0 == LINES);
        lines.expect("lines").params.set("width_m", f(width_m));
        let street = RoadStyle {
            lane_width_m: 3.0,
            sidewalk_width_m: 2.0,
            parking_width_m: 2.3,
            ..style("test")
        };
        let spec = BakeSpec {
            outputs: vec![roads_output("roads", pin(LINES, "splines"), vec![street])],
            ..spec()
        };
        let out = write(&bake(&spec, &graph, 1), &spec, &[], None).expect("writes");
        assert_eq!(out.splines.len(), 2);
        assert_eq!(out.splines[1].kind, SplineKind::River);
        assert!(out.splines[1].lanes.is_empty(), "rivers have no lanes");
        // The road is as wide as the graph made it.
        let points = &out.splines[0].points;
        assert!(points.iter().all(|p| p.width_m == width_m as f32));
        out
    };
    let near = |out: &TerrainBake, want: &[LaneRow]| {
        let lanes = &out.splines[0].lanes;
        assert_eq!(lanes.len(), want.len(), "{lanes:?}");
        for (l, (offset, width, way, kind, speed)) in lanes.iter().zip(want) {
            assert!(
                (l.offset_m - offset).abs() < 1.0e-4,
                "{l:?} not at {offset}"
            );
            assert_eq!((l.width_m, l.direction, l.kind), (*width, *way, *kind));
            assert_eq!(l.speed_limit_mps, *speed);
        }
    };
    use LaneDirection::{Backward, Both, Forward};
    use LaneKind::{Car, Parking, Sidewalk};

    let out = written(10.8);
    assert!(out.spline_issues.is_empty(), "{:?}", out.spline_issues);
    near(
        &out,
        &[
            (-6.4, 2.0, Both, Sidewalk, 0.0),
            (-4.25, 2.3, Backward, Parking, 20.0),
            (-1.5, 3.0, Backward, Car, 20.0),
            (1.5, 3.0, Forward, Car, 20.0),
            (4.25, 2.3, Forward, Parking, 20.0),
            (6.4, 2.0, Both, Sidewalk, 0.0),
        ],
    );

    // 10 cm too narrow: as a style without parking has it, and said so.
    let out = written(10.7);
    near(
        &out,
        &[
            (-4.0, 2.0, Both, Sidewalk, 0.0),
            (-1.5, 3.0, Backward, Car, 20.0),
            (1.5, 3.0, Forward, Car, 20.0),
            (4.0, 2.0, Both, Sidewalk, 0.0),
        ],
    );
    let [SplineIssue::NoRoomToPark { needs_m, has_m, .. }] = out.spline_issues[..] else {
        panic!("{:?}", out.spline_issues);
    };
    assert!((needs_m - 10.8).abs() < 1.0e-4 && has_m == 10.7);
}

#[test]
fn lanes_and_style_come_from_the_tag_and_unknown_tags_are_reported() {
    // The test graph's two fixed lines, tag "test": a road and a river, one lane each way.
    let street = RoadStyle {
        lane_width_m: 3.0,
        sidewalk_width_m: 2.0,
        shoulder_layer: None,
        priority: -1,
        profile: vec![
            StyleProfilePoint {
                edge: -1.0,
                offset_m: 0.0,
                height_m: 0.15,
                u: 0.0,
            },
            StyleProfilePoint {
                edge: 1.0,
                offset_m: 0.0,
                height_m: 0.15,
                u: 1.0,
            },
        ],
        ..style("test")
    };
    let spec = BakeSpec {
        outputs: vec![roads_output("roads", pin(LINES, "splines"), vec![street])],
        ..spec()
    };
    let out = write(&bake(&spec, &graph(), 1), &spec, &[], None).expect("writes");
    assert!(out.spline_issues.is_empty());
    assert_eq!(out.splines.len(), 2);
    let road = &out.splines[0];
    assert_eq!(road.kind, SplineKind::Road);
    let lanes: Vec<(f32, f32, LaneDirection, LaneKind, f32)> = road
        .lanes
        .iter()
        .map(|l| {
            (
                l.offset_m,
                l.width_m,
                l.direction,
                l.kind,
                l.speed_limit_mps,
            )
        })
        .collect();
    assert_eq!(
        lanes,
        vec![
            (-4.0, 2.0, LaneDirection::Both, LaneKind::Sidewalk, 0.0),
            (-1.5, 3.0, LaneDirection::Backward, LaneKind::Car, 20.0),
            (1.5, 3.0, LaneDirection::Forward, LaneKind::Car, 20.0),
            (4.0, 2.0, LaneDirection::Both, LaneKind::Sidewalk, 0.0),
        ]
    );
    assert_eq!(road.profile.points[0].height_m, 0.15);
    assert_eq!((road.priority, road.shoulder_layer), (-1, None));
    assert_eq!(road.points.len(), 2);
    assert_eq!(road.points[0].width_m, 6.0);
    assert!(road.points.iter().all(|p| p.bank_rad == 0.0));
    let river = &out.splines[1];
    assert_eq!(river.kind, SplineKind::River);
    assert!(river.lanes.is_empty(), "rivers have no lanes");

    // No style for the tag: both reported, none written.
    let spec = BakeSpec {
        outputs: vec![roads_output(
            "roads",
            pin(LINES, "splines"),
            vec![style("other")],
        )],
        ..common::spec()
    };
    let out = write(&bake(&spec, &graph(), 1), &spec, &[], None).expect("writes");
    assert!(out.splines.is_empty());
    assert_eq!(out.spline_issues.len(), 2);
    assert!(out
        .spline_issues
        .iter()
        .all(|i| matches!(i, SplineIssue::UnknownTag { tag, .. } if tag == "test")));

    // A road terrain cannot use (300 m wide) is reported, not written.
    let mut wide = graph();
    wide.nodes
        .iter_mut()
        .find(|n| n.stable_id.0 == LINES)
        .expect("lines")
        .params
        .set("width_m", ParamValue::Float(300.0));
    let spec = BakeSpec {
        outputs: vec![roads_output(
            "roads",
            pin(LINES, "splines"),
            vec![style("test")],
        )],
        ..common::spec()
    };
    let out = write(&bake(&spec, &wide, 1), &spec, &[], None).expect("writes");
    assert!(out.splines.is_empty());
    assert!(out
        .spline_issues
        .iter()
        .all(|i| matches!(i, SplineIssue::Invalid { .. })));
}

#[test]
fn a_rebake_keeps_a_hand_moved_road_and_its_ids() {
    let spec = highway_spec();
    let first = write(
        &bake(&spec, &highway_graph(), 2),
        &spec,
        &[hand_path()],
        None,
    )
    .expect("writes");
    // The record goes to `bake.terrain.ron` and back.
    let text = first.record.to_ron();
    let record = SourceWriteRecord::from_ron(&text).expect("reads");
    assert_eq!(record, first.record);
    assert_eq!(record.splines.len(), 3);
    assert!(record
        .splines
        .iter()
        .all(|s| s.key.starts_with("highways/")));

    // A person nudges a control point of road 2.
    let mut world = first.splines.clone();
    let k = world[2].points.len() / 2;
    world[2].points[k].pos.0.x += 2.0;
    let moved = world[2].clone();

    // The world graph's hills change with the seed, so the highways do too.
    let reseeded = BakeSpec {
        seed: SEED ^ 7,
        ..highway_spec()
    };
    let second = write(
        &bake(&reseeded, &highway_graph(), 2),
        &reseeded,
        &world,
        Some(&record),
    )
    .expect("writes");
    let ids: Vec<u32> = second.splines.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![0, 1, 2, 3], "no id moves");
    assert_eq!(second.splines[0], hand_path());
    assert_eq!(second.splines[2], moved, "the moved road is kept");
    assert_eq!(
        second.spline_report.kept,
        vec![KeptSpline {
            key: record
                .splines
                .iter()
                .find(|s| s.id == 2)
                .expect("owned")
                .key
                .clone(),
            id: 2,
            because: KeptSplineBecause::Edited,
        }]
    );
    assert_eq!(second.spline_report.replaced, vec![1, 3]);
    assert_ne!(
        second.splines[1], first.splines[1],
        "the others follow the new hills"
    );

    // A bake with no roads target leaves the world's roads and the record's entries be.
    let no_roads = BakeSpec {
        outputs: vec![BakeOutput {
            name: "height".into(),
            pin: pin(GROUND, "height"),
            drift_m: 16.0,
            terrain: None,
        }],
        ..highway_spec()
    };
    let third = write(
        &bake(&no_roads, &highway_graph(), 1),
        &no_roads,
        &second.splines,
        Some(&second.record),
    )
    .expect("writes");
    assert_eq!(third.splines, second.splines);
    assert_eq!(third.record, second.record);
}

#[test]
fn the_spline_write_is_the_same_bytes_for_any_worker_count() {
    let spec = highway_spec();
    let mut seen: Option<(String, Vec<String>)> = None;
    for workers in [1, 6] {
        let out = write(
            &bake(&spec, &highway_graph(), workers),
            &spec,
            &[hand_path()],
            None,
        )
        .expect("writes");
        let now = (
            out.record.to_ron(),
            out.splines.iter().map(spline_hash).collect::<Vec<_>>(),
        );
        match &seen {
            None => seen = Some(now),
            Some(first) => assert!(*first == now, "{workers} workers differ"),
        }
    }
}

#[test]
fn a_splines_target_on_another_pin_is_refused() {
    let registry = full_registry();
    let runner = runner("roads-misfit", 1);
    let baker = Baker::new(&runner, &registry);
    let overrides = OverrideSet::empty("test_zone");
    for (pin, terrain) in [
        (
            pin(HEIGHT, "height"),
            TerrainTarget::Splines {
                styles: vec![style("test")],
            },
        ),
        (pin(LINES, "splines"), TerrainTarget::Layer(1)),
    ] {
        let spec = BakeSpec {
            outputs: vec![BakeOutput {
                name: "out".into(),
                pin,
                drift_m: 4.0,
                terrain: Some(terrain),
            }],
            ..spec()
        };
        let err = baker
            .bake(&spec, &graph(), &overrides)
            .expect_err("refused");
        assert!(matches!(err, BakeError::Spec(_)), "{err:?}");
    }
}
