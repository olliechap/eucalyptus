//! PROC-13: a city layout agrees with terrain's roads and junctions. The layout samples the
//! same curves terrain draws and meets roads where terrain's junctions put them, so its road
//! vertices lie on terrain's station polylines and its junctions inside terrain's junction
//! discs. Ruling: `reviews/p5/proc13-ruling.md`.

use euc_math::{DVec3, WorldPos};
use euc_procgen::city::JunctionKind;
use euc_procgen::{
    EvalMode, GenContext, GenSpline, GridRect, NodeStableId, NodeTypeName, OutputElementId,
    ParamValue, Params, SplineClass, SplineSet, SplineVertex,
};
use euc_procgen_nodes_offline::city::{layout, CityParams};
use euc_terrain::{RoadProfile, SplineKind, SplinePoint, SplineRoad, TerrainLayerId};
use euc_terrain_cook::{find_junctions, JunctionParams, RoadCurve};

fn road(id: u64, pts: &[[f64; 2]], width: f32) -> GenSpline {
    GenSpline {
        id: OutputElementId(id),
        class: SplineClass::Road,
        tag: "local".into(),
        lanes_each_way: 1,
        speed_limit_mps: 13.0,
        points: pts
            .iter()
            .map(|p| SplineVertex {
                pos: [p[0], 0.0, p[1]],
                width_m: width,
                bank_rad: 0.0,
            })
            .collect(),
    }
}

/// Arterials on a cross, a grid of streets ending a metre short of them, one rotated street
/// and an arc.
fn city() -> Vec<GenSpline> {
    let mut out = Vec::new();
    let mut id = 100;
    let mut next = || {
        id += 1;
        id
    };
    for at in [-300.0, 0.0, 300.0] {
        out.push(road(next(), &[[at, -330.0], [at, 330.0]], 14.0));
        out.push(road(next(), &[[-330.0, at], [330.0, at]], 14.0));
    }
    // Two quadrants of axis-aligned streets.
    for (x0, z0) in [(0.0, 0.0), (-300.0, -300.0)] {
        for k in 1..3 {
            let a = k as f64 * 100.0;
            out.push(road(
                next(),
                &[[x0 + a, z0 + 1.0], [x0 + a, z0 + 299.0]],
                8.0,
            ));
            out.push(road(
                next(),
                &[[x0 + 1.0, z0 + a], [x0 + 299.0, z0 + a]],
                8.0,
            ));
        }
    }
    // A rotated street across a quadrant.
    out.push(road(next(), &[[1.0, -230.0], [299.0, -60.0]], 8.0));
    // An arc from one arterial to the other.
    let arc: Vec<[f64; 2]> = (0..=8)
        .map(|k| {
            let a = (-89.7 + 89.4 * k as f64 / 8.0).to_radians();
            [-300.0 + 220.0 * a.cos(), 300.0 + 220.0 * a.sin()]
        })
        .collect();
    out.push(road(next(), &arc, 8.0));
    out
}

fn terrain_road(s: &GenSpline) -> SplineRoad {
    SplineRoad {
        id: s.id.0 as u32,
        kind: SplineKind::Road,
        points: s
            .points
            .iter()
            .map(|v| SplinePoint {
                pos: WorldPos(DVec3::new(v.pos[0], v.pos[1], v.pos[2])),
                width_m: v.width_m,
                bank_rad: v.bank_rad,
            })
            .collect(),
        profile: RoadProfile::flat(0.0),
        lanes: vec![],
        surface_layer: TerrainLayerId(1),
        shoulder_layer: None,
        flatten_falloff_m: 0.0,
        priority: 0,
    }
}

fn dist_to_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (bx, bz) = (b[0] - a[0], b[1] - a[1]);
    let len2 = bx * bx + bz * bz;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * bx + (p[1] - a[1]) * bz) / len2).clamp(0.0, 1.0)
    };
    let (dx, dz) = (p[0] - a[0] - bx * t, p[1] - a[1] - bz * t);
    (dx * dx + dz * dz).sqrt()
}

#[test]
fn a_layout_agrees_with_terrains_roads_and_junctions() {
    let splines = city();
    let params = Params::new()
        .with(
            "districts",
            ParamValue::List(vec![ParamValue::List(vec![
                ParamValue::Text("all".into()),
                ParamValue::List(
                    [
                        [-300.0, -300.0],
                        [300.0, -300.0],
                        [300.0, 300.0],
                        [-300.0, 300.0],
                    ]
                    .iter()
                    .map(|[x, z]| {
                        ParamValue::List(vec![ParamValue::Float(*x), ParamValue::Float(*z)])
                    })
                    .collect(),
                ),
                ParamValue::List(vec![]),
            ])]),
        )
        .with("sidewalk_m", ParamValue::Float(3.0))
        .with("min_lot_m2", ParamValue::Float(300.0))
        .with("max_lot_m2", ParamValue::Float(2000.0))
        .with("min_frontage_m", ParamValue::Float(8.0))
        .with("split_jitter", ParamValue::Float(0.1))
        .with("curve_step_m", ParamValue::Float(4.0))
        .with("max_height_gap_m", ParamValue::Float(1.5));
    let p = CityParams::read(&params).expect("params");
    let region = GridRect::new(-400, -400, 800, 800);
    let ctx = GenContext {
        seed: 1,
        node: NodeStableId(3),
        region,
        tile: None,
        resolution_m: 1.0,
        mode: EvalMode::Offline,
        sources: None,
    };
    let set = SplineSet::new(region, 1.0, splines.clone()).expect("roads");
    let ty = NodeTypeName::new("city.layout", 1).unwrap();
    let city = layout(ctx.node, &ty, ctx.hash_rng(), &set, &p).expect("a layout");
    assert!(!city.lots.is_empty());

    let curves: Vec<RoadCurve> = set
        .splines()
        .iter()
        .map(|s| RoadCurve::new(terrain_road(s)).expect("a terrain road"))
        .collect();
    // Every road vertex lies on terrain's station polylines.
    let mut worst = 0.0f64;
    for v in &city.road_graph.vertices {
        let q = v.to_m();
        let d = curves
            .iter()
            .flat_map(|c| {
                c.stations().windows(2).map(move |w| {
                    dist_to_segment(
                        q,
                        [w[0].pos.0.x, w[0].pos.0.z],
                        [w[1].pos.0.x, w[1].pos.0.z],
                    )
                })
            })
            .fold(f64::INFINITY, f64::min);
        worst = worst.max(d);
    }
    println!("worst vertex distance from terrain's roads: {worst:.4} m");
    assert!(
        worst <= 0.05,
        "a road vertex lies {worst} m off terrain's roads"
    );

    // Junctions agree both ways.
    let junctions = find_junctions(&curves, &JunctionParams::default());
    let inside = |p: [f64; 2], j: &euc_terrain_cook::Junction| {
        let (dx, dz) = (p[0] - j.pos.0.x, p[1] - j.pos.0.z);
        (dx * dx + dz * dz).sqrt() <= f64::from(j.radius_m) + 1e-3
    };
    let ours: Vec<[f64; 2]> = city
        .junctions
        .iter()
        .filter(|j| !matches!(j.kind, JunctionKind::Overpass | JunctionKind::DeadEnd))
        .map(|j| city.road_graph.vertices[j.vertex as usize].to_m())
        .collect();
    println!(
        "{} layout junctions, {} terrain junctions",
        ours.len(),
        junctions.len()
    );
    for p in &ours {
        assert!(
            junctions.iter().any(|j| inside(*p, j)),
            "the layout junction at ({:.2}, {:.2}) is in no terrain junction",
            p[0],
            p[1]
        );
    }
    for j in &junctions {
        assert!(
            ours.iter().any(|p| inside(*p, j)),
            "terrain's junction at ({:.2}, {:.2}) holds no layout junction",
            j.pos.0.x,
            j.pos.0.z
        );
    }
}
