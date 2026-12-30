//! PROC-32: a style with parking makes roads that cars park along, and pull in on, with nothing else
//! set up: from the graph through the bake, terrain's road cook and navigation's lane cook to the
//! traffic of `euc_population`.

mod common;
#[path = "support/lanes.rs"]
mod lanes;
#[path = "../../../game-ai/euc_population/tests/support/town.rs"]
mod town;

use std::collections::BTreeMap;

use common::{node, pin, runner, spec};
use euc_math::{Vec3, WorldPos};
use euc_nav::{Lane, LaneGraph, LaneKind, LaneSettings};
use euc_nav_build::cook_lane_chunks;
use euc_population::{
    send_member, ActivityRef, AgentId, DensityCurve, Errand, NoHooks, ParkedCars,
    PopulationProfile, SpotKey, TierSource,
};
use euc_procgen::{Edge, GridRect, ParamValue, ProcGraph};
use euc_procgen_bake::{
    BakeOutput, BakeSpec, Baker, OverrideSet, RoadStyle, TerrainTarget, TerrainWrite,
};
use euc_terrain::TILE_RESOLUTION;
use euc_terrain_cook::{
    cook_road_data, find_junctions, JunctionParams, RoadCurve, RoadMeshParams, SourceSet,
};
use euc_world::GridDesc;
use town::{anywhere, everywhere, models, profile, record, Town, HZ, MIX};

const GROUND: u64 = 1;
const ANCHORS: u64 = 2;
const HIGHWAY: u64 = 3;
const SPOT_M: f32 = 6.0;
/// The towns of the roads' own gate (`roads.rs`): three roads, and two junctions.
const TOWNS: [[f64; 2]; 4] = [
    [-400.0, -380.0],
    [380.0, -340.0],
    [20.0, 400.0],
    [360.0, 320.0],
];

/// The lanes of generated roads: one of 3.5 m each way and parking of 2.3 m, on 11.8 m.
fn baked_lanes() -> (LaneGraph, Vec<WorldPos>) {
    let f = ParamValue::Float;
    let towns = TOWNS.map(|[x, z]| ParamValue::List(vec![f(x), f(z)]));
    let graph = ProcGraph {
        nodes: vec![
            node(
                GROUND,
                "terrain.noise@1",
                &[("wavelength_m", f(600.0)), ("amplitude_m", f(40.0))],
            ),
            node(
                ANCHORS,
                "points.anchors@1",
                &[("points", ParamValue::List(towns.to_vec()))],
            ),
            node(
                HIGHWAY,
                "road.highway@3",
                &[
                    ("speed_limit_mps", f(13.9)),
                    ("lanes_each_way", ParamValue::Int(1)),
                    ("width_m", f(11.8)),
                ],
            ),
        ],
        edges: vec![
            Edge {
                from: pin(GROUND, "height"),
                to: pin(HIGHWAY, "height"),
            },
            Edge {
                from: pin(ANCHORS, "points"),
                to: pin(HIGHWAY, "anchors"),
            },
        ],
        ..ProcGraph::default()
    };
    let street = RoadStyle {
        tag: "highway".into(),
        lane_width_m: 3.5,
        sidewalk_width_m: 2.0,
        parking_width_m: 2.3,
        surface_layer: 1,
        shoulder_layer: None,
        flatten_falloff_m: 10.0,
        priority: 0,
        lift_m: 0.0,
        profile: vec![],
        v_length_m: 8.0,
        max_superelevation: 0.0,
    };
    let spec = BakeSpec {
        seed: 0x6869_6768,
        resolution_m: 4.0,
        region: GridRect::new(-128, -128, 256, 256),
        outputs: vec![BakeOutput {
            name: "streets".into(),
            pin: pin(HIGHWAY, "splines"),
            drift_m: 16.0,
            terrain: Some(TerrainTarget::Splines {
                styles: vec![street],
            }),
        }],
        ..spec()
    };
    let mut registry = common::registry();
    euc_procgen_nodes_offline::register(&mut registry).expect("registers");
    let runner = runner("parking", 2);
    let grid = GridDesc::new(128.0, 3, 3, 64.0).expect("grid");
    let written = Baker::new(&runner, &registry)
        .bake(&spec, &graph, &OverrideSet::empty("test_zone"))
        .expect("bakes")
        .write_terrain(
            &spec,
            &TerrainWrite {
                grid,
                tile_resolution: TILE_RESOLUTION,
                sources: &SourceSet::new(grid, vec![]).expect("set"),
                meta: &BTreeMap::new(),
                foliage_types: &[],
                splines: &[],
                previous: None,
            },
        )
        .expect("writes");
    assert!(written.spline_issues.is_empty());
    let curves: Vec<RoadCurve> = written
        .splines
        .into_iter()
        .map(|s| RoadCurve::new(s).expect("samples"))
        .collect();
    let junctions = find_junctions(&curves, &JunctionParams::default());
    let cells: Vec<_> = cook_road_data(&grid, &curves, &junctions, &RoadMeshParams::default())
        .iter()
        .map(|cell| lanes::lane_input(cell, &grid))
        .collect();
    let mut graph = LaneGraph::new(LaneSettings::default());
    for chunk in cook_lane_chunks(&cells, &LaneSettings::default()).expect("the lanes cook") {
        graph.insert_chunk(chunk).expect("a good chunk");
    }
    (graph, junctions.iter().map(|j| j.pos).collect())
}

/// A town of these lanes with this share of its spots taken, no bodies and no traffic.
fn town(lanes: LaneGraph, parked: f32) -> Town {
    let mut town = Town::new(lanes, anywhere(), NoHooks);
    let profile = PopulationProfile {
        parked: DensityCurve::flat(parked),
        ..profile("town", 0.0, MIX)
    };
    town.dense(profile, Vec::new(), 1);
    let vehicles = models().into_iter().map(|(a, m)| (a, m.vehicle)).collect();
    let mut cars = ParkedCars::new(5, vehicles);
    cars.max_bodies = 0;
    town.world.insert_resource(cars);
    town
}

fn flat(v: Vec3) -> (f64, f64) {
    let long = v.x.hypot(v.z);
    (f64::from(v.x / long), f64::from(v.z / long))
}

/// How far `to` lies to the right of `from` for somebody who looks along `ahead`.
fn to_the_right(from: WorldPos, ahead: (f64, f64), to: WorldPos) -> f64 {
    (to.0.z - from.0.z) * ahead.0 - (to.0.x - from.0.x) * ahead.1
}

/// Metres of the lane with a bend of less than 400 m to the left, so that the kerb is outside.
fn outside_m(lane: &Lane) -> f32 {
    const STEP: f32 = 10.0;
    let mut m = 0.0;
    let mut s = STEP;
    while s + STEP < lane.length_m() {
        let [a, b, c] = [s - STEP, s, s + STEP].map(|s| lane.point_at(s));
        let (dx, dz) = (c.0.x - a.0.x, c.0.z - a.0.z);
        let long = dx.hypot(dz);
        // The middle of the arc lies to the right of its chord by the square of half of it over
        // twice the radius.
        let off = to_the_right(a, (dx / long, dz / long), b);
        if off > (long / 2.0).powi(2) / (2.0 * 400.0) {
            m += STEP;
        }
        s += STEP;
    }
    m
}

#[test]
fn cars_park_along_a_baked_road() {
    let (lanes, junctions) = baked_lanes();
    assert_eq!(junctions.len(), 2);
    let mut town = town(lanes, 1.0);
    // Somebody looks at each part of the world in turn.
    let mut taken: BTreeMap<SpotKey, (WorldPos, (f64, f64))> = BTreeMap::new();
    for i in 0..64 {
        let middle = |i: i32| f64::from(i) * 128.0 - 448.0;
        town.sources(everywhere(middle(i % 8), middle(i / 8)));
        for _ in 0..HZ {
            town.populate();
        }
        for shown in town.world.resource::<ParkedCars>().unwrap().shown() {
            let ahead = flat(shown.rotation.rotate(-Vec3::Z));
            taken.insert(shown.car.spot, (shown.pos, ahead));
        }
    }
    println!("{} cars", taken.len());

    let (mut pieces, mut outside) = (0, 0.0);
    for (_, lane) in town.lanes.lanes() {
        let near = |p: WorldPos| junctions.iter().any(|j| p.relative_to(*j).length() < 40.0);
        if lane.kind() != LaneKind::Parking || lane.points().any(near) {
            continue;
        }
        let from = lane.s_entry_m().min(lane.s_exit_m());
        let to = lane.s_entry_m().max(lane.s_exit_m());
        let on_it = |spot: &&SpotKey| {
            let middle = (spot.index as f32 + 0.5) * SPOT_M;
            spot.lane == lane.key() && middle > from && middle < to
        };
        let (cars, whole) = (taken.keys().filter(on_it).count(), (to - from) / SPOT_M);
        assert!(
            cars + 3 >= whole as usize,
            "{cars} cars in {:?}, {from} m to {to} m, {} m of it outside a bend",
            lane.key(),
            outside_m(lane)
        );
        pieces += 1;
        outside += outside_m(lane);
    }
    println!("{pieces} pieces, {outside} m of them outside a bend");
    assert!(pieces > 20, "{pieces}");
    assert!(outside > 100.0, "the roads hardly bend: {outside} m");

    for (spot, (pos, ahead)) in &taken {
        let cars = town
            .lanes
            .lanes()
            .filter(|(_, l)| l.kind() == LaneKind::Car);
        let near = cars.map(|(_, lane)| (lane.project(*pos), lane));
        let ((s, _), lane) = near
            .min_by(|a, b| a.0 .1.total_cmp(&b.0 .1))
            .expect("a lane");
        let way = flat(lane.direction_at(s));
        let right = to_the_right(lane.point_at(s), way, *pos);
        assert!(
            way.0 * ahead.0 + way.1 * ahead.1 > 0.9,
            "{spot:?} is turned"
        );
        // The middles of the two lanes are 3.0 m apart, and a car may stand 0.2 m beside its own.
        assert!(
            (right - 3.0).abs() < 0.4,
            "{spot:?} is {right} m to the right"
        );
    }
}

#[test]
fn a_car_pulls_in_on_a_baked_road() {
    let (lanes, _) = baked_lanes();
    // The longest piece of each side of one road.
    let mut sides: BTreeMap<_, (f32, u16)> = BTreeMap::new();
    for (_, lane) in lanes.lanes().filter(|(_, l)| l.kind() == LaneKind::Car) {
        let side = sides.entry(lane.key()).or_insert((0.0, 0));
        side.0 = side.0.max(lane.length_m());
        side.1 += 1;
    }
    let road = sides.keys().next().expect("a lane").road;
    let sides: Vec<_> = sides.iter().filter(|(k, _)| k.road == road).collect();
    assert_eq!(sides.len(), 2, "one lane each way");
    let mut town = town(lanes, 0.0);
    for (id, (key, (longest, _))) in sides.into_iter().enumerate() {
        let id = id as u64;
        let is = |l: &Lane| l.key() == *key && l.length_m() == *longest;
        let (_, lane) = town
            .lanes
            .lanes()
            .find(|(_, l)| is(l))
            .expect("it is there");
        let start = lane.point_at(5.0);
        // 150 m on along the road, which may be in the next cell.
        let forward = lane.s_exit_m() > lane.s_entry_m();
        let on = lane.s_entry_m() + if forward { 155.0 } else { -155.0 };
        let there = town.lanes.lanes().map(|(_, l)| l).find(|l| {
            let (a, b) = (l.s_entry_m(), l.s_exit_m());
            l.key() == *key && on >= a.min(b) && on <= a.max(b)
        });
        let there = there.expect("the road goes on");
        let to = there.point_at((on - there.s_entry_m()).abs());
        town.sources(vec![TierSource {
            pos: start,
            view: None,
            velocity_mps: Vec3::ZERO,
        }]);
        town.add(record(id, 1, start, 1));
        town.populate();
        town.populate();
        let errand = Errand {
            activity: ActivityRef(2),
            destination: to,
            dwell_s: 600.0,
        };
        send_member(&mut town.world, AgentId(id), errand, true).expect("it goes");
        let mut ticks = 0;
        while town.flow().stats().at_kerb <= id as u32 {
            town.populate();
            ticks += 1;
            assert!(ticks < 60 * HZ, "{key:?}: {:?}", town.flow().stats());
        }
        let pose = town
            .flow()
            .pose(&town.lanes, AgentId(id))
            .expect("it is alive");
        assert!(pose.pos.relative_to(to).length() < 60.0);
        println!("{key:?}: at the kerb after {} s", ticks / HZ);
    }
}
