//! Terrain's road data into navigation's lane graph (NAV-06): two roads cross over a cell
//! edge; terrain's cook finds the junction and writes each cell's lane runs, and navigation's
//! lane cook joins them into a graph that routes through the junction and across the edge.
//!
//! Like `nav_export.rs`, this test is the only place the two modules meet: it stands in for a
//! world's lane cook, which copies each `RoadCellData` into a `LaneCellInput`. Terrain and
//! navigation have no crate edge.

use euc_math::{DVec3, WorldPos};
use euc_nav::{
    LaneChunkKey, LaneCost, LaneFollower, LaneGraph, LaneKey, LaneKind as NavLaneKind,
    LaneSettings, RouteVia,
};
use euc_nav_build::{
    cook_lane_chunks, JunctionArmInput, JunctionInput, LaneCellInput, LaneRunInput, LaneTravel,
};
use euc_terrain::{
    LaneDesc, LaneDirection, LaneKind, RoadCellData, RoadProfile, SplineKind, SplinePoint,
    SplineRoad, TerrainLayerId,
};
use euc_terrain_cook::{cook_road_data, find_junctions, JunctionParams, RoadCurve, RoadMeshParams};
use euc_world::GridDesc;

fn grid() -> GridDesc {
    // 16 leaf cells of 128 m: cell (8, 8) starts at the world origin.
    GridDesc::new(128.0, 3, 4, 64.0).unwrap()
}

fn road(id: u32, points: &[(f64, f64)]) -> SplineRoad {
    let lane = |offset_m, direction| LaneDesc {
        offset_m,
        width_m: 3.5,
        direction,
        speed_limit_mps: 13.9,
        kind: LaneKind::Car,
    };
    SplineRoad {
        id,
        kind: SplineKind::Road,
        points: points
            .iter()
            .map(|(x, z)| SplinePoint {
                pos: WorldPos(DVec3::new(*x, 5.0, *z)),
                width_m: 8.0,
                bank_rad: 0.0,
            })
            .collect(),
        profile: RoadProfile::flat(0.0),
        lanes: vec![
            lane(-1.75, LaneDirection::Backward),
            lane(1.75, LaneDirection::Forward),
        ],
        surface_layer: TerrainLayerId(20),
        shoulder_layer: None,
        flatten_falloff_m: 3.0,
        priority: 0,
    }
}

/// What a world's lane cook does with terrain's road data.
fn lane_input(data: &RoadCellData, grid: &GridDesc) -> LaneCellInput {
    LaneCellInput {
        chunk: LaneChunkKey(data.cell.to_bits()),
        origin: RoadCellData::origin(data.cell, grid),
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

#[test]
fn terrain_roads_cook_into_a_lane_graph_that_routes_through_the_junction_and_the_cell_edge() {
    let grid = grid();
    // An avenue east along z = 60 from cell (8, 8) into (9, 8), and a street north across it
    // at x = 60.
    let roads = vec![
        RoadCurve::new(road(1, &[(10.0, 60.0), (130.0, 60.0), (240.0, 60.0)])).unwrap(),
        RoadCurve::new(road(2, &[(60.0, 8.0), (60.0, 120.0)])).unwrap(),
    ];
    let junctions = find_junctions(&roads, &JunctionParams::default());
    assert_eq!(junctions.len(), 1);
    let data = cook_road_data(&grid, &roads, &junctions, &RoadMeshParams::default());
    assert_eq!(data.len(), 2);
    let cells: Vec<LaneCellInput> = data.iter().map(|d| lane_input(d, &grid)).collect();
    let chunks = cook_lane_chunks(&cells, &LaneSettings::default()).unwrap();
    assert_eq!(chunks.len(), 2);
    assert!(!chunks[0].connectors.is_empty());

    let mut graph = LaneGraph::new(LaneSettings::default());
    // The far cell first: lanes join whichever cell arrives first.
    graph.insert_chunk(chunks[1].clone()).unwrap();
    graph.insert_chunk(chunks[0].clone()).unwrap();
    let find = |road: u32, lane: u8, reverse: bool, first: bool| {
        let key = LaneKey {
            road,
            lane,
            reverse,
        };
        let mut lanes: Vec<_> = graph.lanes().filter(|(_, l)| l.key() == key).collect();
        lanes.sort_by(|a, b| a.1.s_entry_m().total_cmp(&b.1.s_entry_m()));
        if first == !reverse {
            lanes[0].0
        } else {
            lanes[lanes.len() - 1].0
        }
    };
    // Each forward lane: from its first run to its last.
    let west = find(1, 1, false, true);
    let east = find(1, 1, false, false);
    let east_lane = graph.lane(east).unwrap();
    assert_ne!(graph.lane(west).unwrap().chunk(), east_lane.chunk());
    let cost = LaneCost::default();
    let route = graph
        .route((west, 0.5), (east, east_lane.length_m() - 1.0), &cost)
        .unwrap();
    assert!(route
        .steps
        .iter()
        .any(|s| matches!(s.via, RouteVia::Junction { .. })));
    assert!(route.steps.iter().any(|s| s.via == RouteVia::Continue));
    assert!(
        (route.length_m - 228.0).abs() < 3.0,
        "the avenue's forward lane is about 230 m: {}",
        route.length_m
    );
    // Turning onto the street both ways.
    for reverse in [false, true] {
        let street = find(2, if reverse { 0 } else { 1 }, reverse, false);
        let len = graph.lane(street).unwrap().length_m();
        let turn = graph
            .route((west, 0.5), (street, len - 1.0), &cost)
            .unwrap();
        assert!(turn
            .steps
            .iter()
            .any(|s| matches!(s.via, RouteVia::Junction { .. })));
        // And a car follows it without leaving its lane.
        let mut follower = LaneFollower::new();
        for p in turn.points.iter().step_by(3) {
            let t = follower.target(&graph, &turn, p.pos, 8.0);
            assert!(t.cross_track_m.abs() < 0.05);
        }
    }
}
