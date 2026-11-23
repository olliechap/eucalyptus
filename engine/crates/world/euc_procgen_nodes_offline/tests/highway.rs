//! PROC-09: highways routed over the height field, as splines.

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_procgen::gate::check_tiling;
use euc_procgen::{
    compile, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, Field, GenContext,
    GenOutput, GenSpline, GridRect, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry,
    NodeStableId, NodeTypeName, ParamDesc, ParamValue, Params, PinData, PinDesc, PinRef, PinType,
    ProcCache, ProcError, ProcGraph, ProcNode, SplineClass, SplineSet,
};
use euc_procgen_nodes_offline::highway::turn_radius;

const SEED: u64 = 0x6869_6768;
const RES: f32 = 4.0;

fn ty(name: &str) -> NodeTypeName {
    NodeTypeName::parse(name).expect("node type")
}

/// `test.wall@1`: a mask that is 1 in a band `half_m` either side of `x = at_m`, except where
/// `gap_from_m <= z < gap_to_m`.
struct Wall;

impl ProcNode for Wall {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.wall@1"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: ["at_m", "half_m", "gap_from_m", "gap_to_m"]
                .into_iter()
                .map(|name| ParamDesc::new(name, ParamValue::Float(0.0), ""))
                .collect(),
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let (at, half) = (params.f64("at_m")?, params.f64("half_m")?);
        let (from, to) = (params.f64("gap_from_m")?, params.f64("gap_to_m")?);
        let field = Field::from_fn(ctx.region, |x, z| {
            let [wx, wz] = GridRect::world(x, z, ctx.resolution_m);
            let in_gap = wz >= from && wz < to;
            if (wx - at).abs() <= half && !in_gap {
                1.0
            } else {
                0.0
            }
        });
        Ok(NodeOutputs::new().with("mask", PinData::Mask(Arc::new(field))))
    }
}

fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("built-in nodes");
    euc_procgen_nodes_offline::register(&mut registry).expect("offline nodes");
    registry.register(Box::new(Wall)).expect("registers");
    registry
}

fn node(id: u64, node_type: &str, params: &[(&str, ParamValue)]) -> NodeInstance {
    let mut set = Params::new();
    for (name, value) in params {
        set.set(name, value.clone());
    }
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: ty(node_type),
        params: set,
    }
}

fn edge(from: (u64, &str), to: (u64, &str)) -> Edge {
    Edge {
        from: pin(from.0, from.1),
        to: pin(to.0, to.1),
    }
}

fn pin(node: u64, name: &str) -> PinRef {
    PinRef::new(NodeStableId(node), name)
}

fn f(value: f64) -> ParamValue {
    ParamValue::Float(value)
}

fn hills() -> NodeInstance {
    node(
        1,
        "terrain.noise@1",
        &[
            ("wavelength_m", f(600.0)),
            ("amplitude_m", f(40.0)),
            ("octaves", ParamValue::Int(3)),
        ],
    )
}

fn flat() -> NodeInstance {
    node(1, "terrain.constant@1", &[("value_m", f(10.0))])
}

fn anchors(points: &[[f64; 2]]) -> NodeInstance {
    let list = points
        .iter()
        .map(|[x, z]| ParamValue::List(vec![f(*x), f(*z)]))
        .collect();
    node(2, "points.anchors@1", &[("points", ParamValue::List(list))])
}

/// ground(1) and anchors(2) → highway(3) → mask.splines(4); an optional avoid mask (5).
fn graph(
    ground: NodeInstance,
    points: &[[f64; 2]],
    avoid: Option<NodeInstance>,
    highway: &[(&str, ParamValue)],
) -> ProcGraph {
    let mut nodes = vec![
        ground,
        anchors(points),
        node(3, "road.highway@1", highway),
        node(
            4,
            "mask.splines@1",
            &[("widen_m", f(2.0)), ("falloff_m", f(12.0))],
        ),
    ];
    let mut edges = vec![
        edge((1, "height"), (3, "height")),
        edge((2, "points"), (3, "anchors")),
        edge((3, "splines"), (4, "splines")),
    ];
    if let Some(mut avoid) = avoid {
        avoid.stable_id = NodeStableId(5);
        nodes.push(avoid);
        edges.push(edge((5, "mask"), (3, "avoid")));
    }
    ProcGraph {
        nodes,
        edges,
        ..ProcGraph::default()
    }
}

fn region() -> GridRect {
    GridRect::new(0, 0, 256, 256) // 1 km square at 4 m
}

fn request(outputs: &[PinRef], seed: u64) -> EvalRequest {
    EvalRequest {
        outputs: outputs.to_vec(),
        region: region(),
        seed,
        mode: EvalMode::Offline,
    }
}

fn options() -> CompileOptions {
    CompileOptions {
        resolution_m: RES,
        ..CompileOptions::default()
    }
}

fn evaluate(graph: &ProcGraph, outputs: &[PinRef], seed: u64) -> Result<GenOutput, ProcError> {
    let registry = registry();
    let compiled = compile(graph, &registry, &options())?;
    Evaluator::new(&registry, ProcCache::new(), EvalConfig::default()).evaluate(
        &JobSystem::new(2),
        &compiled,
        &request(outputs, seed),
    )
}

fn splines(out: &GenOutput) -> Arc<SplineSet> {
    match out.get(&pin(3, "splines")).expect("requested") {
        PinData::SplineSet(set) => Arc::clone(set),
        other => panic!("{other:?}"),
    }
}

const TOWNS: [[f64; 2]; 4] = [
    [100.0, 120.0],
    [880.0, 160.0],
    [520.0, 900.0],
    [860.0, 820.0],
];

fn ground_xz(spline: &GenSpline, k: usize) -> [f64; 2] {
    [spline.points[k].pos[0], spline.points[k].pos[2]]
}

#[test]
fn highways_join_every_anchor_within_the_grade_and_the_radius() {
    let params = [
        ("width_m", f(18.0)),
        ("lanes_each_way", ParamValue::Int(3)),
        ("max_grade", f(0.05)),
        ("min_radius_m", f(200.0)),
        ("spacing_m", f(16.0)),
    ];
    let out = evaluate(
        &graph(hills(), &TOWNS, None, &params),
        &[pin(3, "splines")],
        SEED,
    )
    .expect("runs");
    let set = splines(&out);
    // A spanning tree: one highway fewer than there are towns, and every town is an end.
    assert_eq!(set.len(), TOWNS.len() - 1);
    for town in TOWNS {
        assert!(
            set.splines().iter().any(|s| {
                let last = s.points.len() - 1;
                ground_xz(s, 0) == town || ground_xz(s, last) == town
            }),
            "{town:?} is not joined"
        );
    }
    for spline in set.splines() {
        assert_eq!(spline.class, SplineClass::Road);
        assert_eq!(spline.tag, "highway");
        assert_eq!(spline.lanes_each_way, 3);
        assert!(spline.points.iter().all(|p| p.width_m == 18.0));
        assert!(spline.points.len() <= 4096);
        for pair in spline.points.windows(2) {
            let run = ((pair[1].pos[0] - pair[0].pos[0]).powi(2)
                + (pair[1].pos[2] - pair[0].pos[2]).powi(2))
            .sqrt();
            let rise = (pair[1].pos[1] - pair[0].pos[1]).abs();
            assert!(rise <= 0.05 * run + 1e-9, "grade {}", rise / run);
            assert!(run <= 16.0 * 1.5, "control points {run} m apart");
            assert!(run > 0.0, "two control points in one place");
        }
        for k in 1..spline.points.len() - 1 {
            let r = turn_radius(
                ground_xz(spline, k - 1),
                ground_xz(spline, k),
                ground_xz(spline, k + 1),
            );
            assert!(r >= 200.0, "a {r} m turn");
        }
    }
}

#[test]
fn a_route_goes_around_a_wall_through_its_gap() {
    let wall = node(
        0,
        "test.wall@1",
        &[
            ("at_m", f(500.0)),
            ("half_m", f(24.0)),
            ("gap_from_m", f(760.0)),
            ("gap_to_m", f(860.0)),
        ],
    );
    let ends = [[100.0, 300.0], [900.0, 300.0]];
    let out = evaluate(
        &graph(flat(), &ends, Some(wall), &[("min_radius_m", f(60.0))]),
        &[pin(3, "splines")],
        SEED,
    )
    .expect("runs");
    let set = splines(&out);
    assert_eq!(set.len(), 1);
    let spline = &set.splines()[0];
    assert!(spline.length_m() > 1000.0, "{} m", spline.length_m());
    // Where the centre line crosses x = 500, it is in the gap.
    let mut crossings = 0;
    for pair in spline.points.windows(2) {
        let (a, b) = (pair[0].pos, pair[1].pos);
        if (a[0] - 500.0) * (b[0] - 500.0) <= 0.0 && a[0] != b[0] {
            let t = (500.0 - a[0]) / (b[0] - a[0]);
            let z = a[2] + (b[2] - a[2]) * t;
            // Blocked is where the mask, read between samples, is 1: up to a sample into
            // the wall's edge it is less.
            let edge = f64::from(RES);
            assert!(
                (760.0 - edge..860.0 + edge).contains(&z),
                "crosses the wall at z = {z}"
            );
            crossings += 1;
        }
    }
    assert_eq!(crossings, 1);
    // On flat ground the road lies on it.
    assert!(spline.points.iter().all(|p| (p.pos[1] - 10.0).abs() < 1e-9));
}

#[test]
fn anchors_with_no_way_between_them_fail_with_the_reason() {
    let wall = node(
        0,
        "test.wall@1",
        &[
            ("at_m", f(500.0)),
            ("half_m", f(24.0)),
            ("gap_from_m", f(-10.0)),
            ("gap_to_m", f(-5.0)),
        ],
    );
    let err = evaluate(
        &graph(flat(), &[[100.0, 300.0], [900.0, 300.0]], Some(wall), &[]),
        &[pin(3, "splines")],
        SEED,
    )
    .expect_err("blocked");
    match err {
        ProcError::NodeFailed { node, reason } => {
            assert_eq!(node.name(), "road.highway");
            assert!(reason.contains("cannot be joined"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn highways_and_their_mask_pass_the_tiling_gate() {
    let registry = registry();
    let graph = graph(hills(), &TOWNS, None, &[]);
    let outputs = [pin(4, "mask"), pin(3, "splines")];
    let first = check_tiling(
        &registry,
        &JobSystem::new(0),
        &graph,
        &options(),
        &request(&outputs, SEED),
        &[64.0, 200.0, 4096.0],
    )
    .unwrap_or_else(|failure| panic!("{failure}"));
    // And for any worker count.
    let again = check_tiling(
        &registry,
        &JobSystem::new(7),
        &graph,
        &options(),
        &request(&outputs, SEED),
        &[128.0, 4096.0],
    )
    .unwrap_or_else(|failure| panic!("{failure}"));
    for ((_, a), (_, b)) in first.outputs.iter().zip(&again.outputs) {
        assert!(euc_procgen::gate::same_bits(a, b));
    }
    // The mask is 1 on the road's centre line and 0 far from every road.
    let mask = Arc::clone(
        first
            .get(&pin(4, "mask"))
            .and_then(PinData::field)
            .expect("mask"),
    );
    let set = splines(&first);
    let on = ground_xz(&set.splines()[0], 3);
    let sample = |p: [f64; 2]| {
        mask.at(
            (p[0] / f64::from(RES)).round() as i64,
            (p[1] / f64::from(RES)).round() as i64,
        )
    };
    assert_eq!(sample(on), 1.0);
    assert!(mask.data().contains(&0.0));
}

#[test]
fn highway_ids_survive_a_reseed() {
    let graph = graph(hills(), &TOWNS, None, &[]);
    let a = splines(&evaluate(&graph, &[pin(3, "splines")], SEED).expect("runs"));
    let b = splines(&evaluate(&graph, &[pin(3, "splines")], SEED ^ 7).expect("runs"));
    let ids = |set: &SplineSet| set.splines().iter().map(|s| s.id).collect::<Vec<_>>();
    assert_eq!(ids(&a), ids(&b));
    assert!(!a.same_bits(&b), "the reseeded hills move the roads");
}
