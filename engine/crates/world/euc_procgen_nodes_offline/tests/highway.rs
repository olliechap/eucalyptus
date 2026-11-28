//! PROC-09: highways routed over the height field, as splines. PROC-26: no stretch of one,
//! the ends to the anchors included, crosses ground where `avoid` is 1.

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_procgen::gate::check_tiling;
use euc_procgen::{
    compile, AnchorProblem, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator,
    Field, GenContext, GenOutput, GenSpline, GridRect, NodeDesc, NodeInputs, NodeInstance,
    NodeOutputs, NodeRegistry, NodeStableId, NodeTypeName, OutputElementId, ParamDesc, ParamValue,
    Params, PinData, PinDesc, PinRef, PinType, ProcCache, ProcError, ProcGraph, ProcNode,
    SplineClass, SplineSet,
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

/// `test.blocks@1`: a mask that is 1 inside each of the rectangles `[x0, z0, x1, z1]` in
/// `rects` (world metres, edges included) and 0 elsewhere. With corners on samples, the ground
/// the highway counts as blocked (the mask read between samples is 1) is exactly the
/// rectangles.
struct Blocks;

fn rects(params: &Params) -> Result<Vec<[f64; 4]>, ProcError> {
    params
        .list("rects")?
        .iter()
        .map(|rect| match rect {
            ParamValue::List(c) if c.len() == 4 => {
                let at = |k: usize| c[k].as_f64().unwrap_or(0.0);
                Ok([at(0), at(1), at(2), at(3)])
            }
            other => Err(ProcError::Param {
                name: "rects".into(),
                reason: format!("{other:?} is not [x0, z0, x1, z1]"),
            }),
        })
        .collect()
}

impl ProcNode for Blocks {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.blocks@1"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![ParamDesc::new("rects", ParamValue::List(vec![]), "")],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let rects = rects(params)?;
        let field = Field::from_fn(ctx.region, |x, z| {
            let [wx, wz] = GridRect::world(x, z, ctx.resolution_m);
            let inside = rects
                .iter()
                .any(|r| wx >= r[0] && wx <= r[2] && wz >= r[1] && wz <= r[3]);
            if inside {
                1.0
            } else {
                0.0
            }
        });
        Ok(NodeOutputs::new().with("mask", PinData::Mask(Arc::new(field))))
    }
}

/// `test.ramp@1`: ground that rises `slope` metres per metre of `x`.
struct Ramp;

impl ProcNode for Ramp {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.ramp@1"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("height", PinType::Heightfield)],
            params: vec![ParamDesc::new("slope", ParamValue::Float(0.0), "")],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let slope = params.f64("slope")?;
        let field = Field::from_fn(ctx.region, |x, z| {
            let [wx, _] = GridRect::world(x, z, ctx.resolution_m);
            (wx * slope) as f32
        });
        Ok(NodeOutputs::new().with("height", PinData::Heightfield(Arc::new(field))))
    }
}

fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("built-in nodes");
    euc_procgen_nodes_offline::register(&mut registry).expect("offline nodes");
    registry.register(Box::new(Wall)).expect("registers");
    registry.register(Box::new(Ramp)).expect("registers");
    registry.register(Box::new(Blocks)).expect("registers");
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
        node(3, "road.highway@3", highway),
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

/// The heights every highway ends at, by anchor.
fn ends_at(set: &SplineSet, anchor: [f64; 2]) -> Vec<f64> {
    set.splines()
        .iter()
        .flat_map(|s| [&s.points[0], &s.points[s.points.len() - 1]])
        .filter(|p| [p.pos[0], p.pos[2]] == anchor)
        .map(|p| p.pos[1])
        .collect()
}

#[test]
fn highways_that_share_an_anchor_end_there_at_one_height() {
    let out = evaluate(
        &graph(hills(), &TOWNS, None, &[]),
        &[pin(1, "height"), pin(3, "splines")],
        SEED,
    )
    .expect("runs");
    let set = splines(&out);
    let ground = Arc::clone(
        out.get(&pin(1, "height"))
            .and_then(PinData::field)
            .expect("height"),
    );
    let mut shared = 0;
    for town in TOWNS {
        let ends = ends_at(&set, town);
        assert!(!ends.is_empty(), "{town:?} is not joined");
        assert!(
            ends.iter().all(|y| y.to_bits() == ends[0].to_bits()),
            "{town:?}: ends at {ends:?}"
        );
        if ends.len() > 1 {
            shared += 1;
        }
        // These hills let every link climb between its towns' ground within the grade, so
        // each town keeps its ground height (the towns stand on samples).
        let at = ground.at(
            (town[0] / f64::from(RES)) as i64,
            (town[1] / f64::from(RES)) as i64,
        );
        assert_eq!(ends[0], f64::from(at), "{town:?}");
    }
    assert!(shared > 0, "no town ends two highways");
}

#[test]
fn anchors_steeper_than_the_grade_get_heights_the_grade_can_join() {
    // 400 m of rise between towns 800 m apart: no road at 0.06 climbs that.
    let ramp = node(1, "test.ramp@1", &[("slope", f(0.5))]);
    let ends = [[100.0, 500.0], [900.0, 500.0], [500.0, 900.0]];
    let out = evaluate(
        &graph(ramp, &ends, None, &[("min_radius_m", f(60.0))]),
        &[pin(3, "splines")],
        SEED,
    )
    .expect("runs");
    let set = splines(&out);
    assert_eq!(set.len(), 2);
    for spline in set.splines() {
        let (first, last) = (&spline.points[0], &spline.points[spline.points.len() - 1]);
        let rise = (last.pos[1] - first.pos[1]).abs();
        assert!(rise <= 0.06 * spline.length_m() + 1e-9, "{rise} m");
        // The ground is not kept: both ends are pulled toward each other.
        assert_ne!(first.pos[1], first.pos[0] * 0.5);
        assert_ne!(last.pos[1], last.pos[0] * 0.5);
        for pair in spline.points.windows(2) {
            let run = ((pair[1].pos[0] - pair[0].pos[0]).powi(2)
                + (pair[1].pos[2] - pair[0].pos[2]).powi(2))
            .sqrt();
            let rise = (pair[1].pos[1] - pair[0].pos[1]).abs();
            assert!(rise <= 0.06 * run + 1e-9, "grade {}", rise / run);
        }
    }
    for town in ends {
        let heights = ends_at(&set, town);
        assert!(heights.iter().all(|y| y.to_bits() == heights[0].to_bits()));
    }
}

fn blocks(rects: &[[f64; 4]]) -> NodeInstance {
    let list = rects
        .iter()
        .map(|r| ParamValue::List(r.iter().map(|v| f(*v)).collect()))
        .collect();
    node(0, "test.blocks@1", &[("rects", ParamValue::List(list))])
}

/// The id `points.anchors@1` (node 2) gives the anchor at `index` in its list.
fn anchor_id(index: u32) -> OutputElementId {
    OutputElementId::in_cell(NodeStableId(2), 0, 0, index)
}

#[test]
fn an_anchor_beside_a_thin_wall_is_not_joined_through_it() {
    // A wall one sample thick at x = 500 with a gap from z = 760 to 860. The first anchor is
    // 3 m east of the wall, so its nearest routing cell (x = 496 at the default 16 m step) is
    // west of it, on the other anchor's side: the route went straight west from that cell and
    // the stretch from the anchor to it crossed the wall. The route now leaves from a cell on
    // the anchor's own side and goes round through the gap. (A knight's move could also step
    // over a wall this thin; the blocker now reads a stretch wherever it crosses a sample
    // column, so none does.)
    let wall = node(
        0,
        "test.wall@1",
        &[
            ("at_m", f(500.0)),
            ("half_m", f(0.0)),
            ("gap_from_m", f(760.0)),
            ("gap_to_m", f(860.0)),
        ],
    );
    let ends = [[503.0, 300.0], [100.0, 300.0]];
    let out = evaluate(
        &graph(flat(), &ends, Some(wall), &[("min_radius_m", f(60.0))]),
        &[pin(3, "splines")],
        SEED,
    )
    .expect("runs");
    let set = splines(&out);
    assert_eq!(set.len(), 1);
    let spline = &set.splines()[0];
    let mut got = [
        ground_xz(spline, 0),
        ground_xz(spline, spline.points.len() - 1),
    ];
    got.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(got, [ends[1], ends[0]]);
    assert!(spline.length_m() > 1000.0, "{} m", spline.length_m());
    // The centre line crosses x = 500 once, in the gap (the wall is blocked on its own column
    // only, so exactly where it is open).
    let mut crossings = Vec::new();
    for pair in spline.points.windows(2) {
        let (a, b) = (pair[0].pos, pair[1].pos);
        if (a[0] - 500.0) * (b[0] - 500.0) <= 0.0 && a[0] != b[0] {
            let t = (500.0 - a[0]) / (b[0] - a[0]);
            crossings.push(a[2] + (b[2] - a[2]) * t);
        }
    }
    assert_eq!(crossings.len(), 1, "{crossings:?}");
    assert!((760.0..860.0).contains(&crossings[0]), "{crossings:?}");
}

#[test]
fn an_anchor_on_blocked_ground_is_refused_with_its_name() {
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
    let ends = [[100.0, 300.0], [510.0, 300.0], [900.0, 300.0]];
    let err = evaluate(
        &graph(flat(), &ends, Some(wall), &[]),
        &[pin(3, "splines")],
        SEED,
    )
    .expect_err("refused");
    assert_eq!(
        err,
        ProcError::Anchor {
            node: ty("road.highway@3"),
            anchor: anchor_id(1),
            x: 510.0,
            z: 300.0,
            problem: AnchorProblem::OnBlockedGround,
        }
    );
    assert!(err.to_string().contains("(510, 300)"), "{err}");
}

#[test]
fn an_anchor_walled_in_beyond_reach_is_refused() {
    // A ring of blocked ground round the first anchor, 4 m to 12 m from it on every side:
    // every cell within two steps is on the ring or beyond it.
    let ring = [
        [288.0, 288.0, 312.0, 296.0],
        [288.0, 304.0, 312.0, 312.0],
        [288.0, 288.0, 296.0, 312.0],
        [304.0, 288.0, 312.0, 312.0],
    ];
    let ends = [[300.0, 300.0], [900.0, 300.0]];
    let err = evaluate(
        &graph(flat(), &ends, Some(blocks(&ring)), &[]),
        &[pin(3, "splines")],
        SEED,
    )
    .expect_err("refused");
    assert_eq!(
        err,
        ProcError::Anchor {
            node: ty("road.highway@3"),
            anchor: anchor_id(0),
            x: 300.0,
            z: 300.0,
            problem: AnchorProblem::Walled,
        }
    );
}

#[test]
fn an_anchor_whose_nearest_cell_is_blocked_starts_from_the_nearest_clear_one() {
    // A block over the anchor's nearest cell (304, 304), the anchor 3 m south of it. Routing
    // from that cell failed: no move leaves blocked ground. The nearest clear cell reached by
    // a clear stretch is (304, 288), 9.1 m away, and the route leaves from it.
    let ends = [[303.0, 297.0], [900.0, 300.0]];
    let block = [280.0, 300.0, 308.0, 328.0];
    let out = evaluate(
        &graph(
            flat(),
            &ends,
            Some(blocks(&[block])),
            &[("min_radius_m", f(0.0))],
        ),
        &[pin(3, "splines")],
        SEED,
    )
    .expect("runs");
    let set = splines(&out);
    assert_eq!(set.len(), 1);
    let spline = &set.splines()[0];
    assert_eq!(ground_xz(spline, 0), ends[0]);
    assert_eq!(ground_xz(spline, spline.points.len() - 1), ends[1]);
    for pair in spline.points.windows(2) {
        let (a, b) = (
            [pair[0].pos[0], pair[0].pos[2]],
            [pair[1].pos[0], pair[1].pos[2]],
        );
        assert!(!meets_inside(a, b, block), "{a:?} to {b:?}");
    }
}

/// SplitMix64, for the property test's cases.
struct Cases(u64);

impl Cases {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A whole number in `lo..hi`.
    fn int(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo) as u64) as i64
    }
}

/// Whether the segment from `a` to `b` meets the inside of the rectangle `r` (open: its edges
/// do not count), by clipping the segment to each pair of edges in turn.
fn meets_inside(a: [f64; 2], b: [f64; 2], r: [f64; 4]) -> bool {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for axis in 0..2 {
        let (lo, hi) = (r[axis], r[axis + 2]);
        let d = b[axis] - a[axis];
        if d == 0.0 {
            if a[axis] <= lo || a[axis] >= hi {
                return false;
            }
        } else {
            let (mut u, mut v) = ((lo - a[axis]) / d, (hi - a[axis]) / d);
            if u > v {
                std::mem::swap(&mut u, &mut v);
            }
            t0 = t0.max(u);
            t1 = t1.min(v);
        }
    }
    t0 < t1
}

#[test]
fn seeded_highways_never_cross_blocked_ground() {
    let mut cases = Cases(0x0050_524f_432d_3236);
    let (mut joined, mut refused) = (0, 0);
    for case in 0..40 {
        // Blocks with corners on samples, two to thirty samples a side.
        let rects: Vec<[f64; 4]> = (0..cases.int(3, 9))
            .map(|_| {
                let (x, z) = (
                    cases.int(10, 230) as f64 * 4.0,
                    cases.int(10, 230) as f64 * 4.0,
                );
                let (w, h) = (cases.int(2, 31) as f64 * 4.0, cases.int(2, 31) as f64 * 4.0);
                [x, z, x + w, z + h]
            })
            .collect();
        // Anchors anywhere, and half of them just outside a block's edge, where the end
        // stretch is most likely to cross it.
        let anchors: Vec<[f64; 2]> = (0..cases.int(2, 6))
            .map(|k| {
                if k % 2 == 1 {
                    let r = rects[cases.int(0, rects.len() as i64) as usize];
                    let off = cases.int(1, 12) as f64 + 0.5;
                    let along = |lo: f64, hi: f64, c: &mut Cases| {
                        lo + (hi - lo) * c.int(0, 101) as f64 / 100.0
                    };
                    match cases.int(0, 4) {
                        0 => [r[0] - off, along(r[1], r[3], &mut cases)],
                        1 => [r[2] + off, along(r[1], r[3], &mut cases)],
                        2 => [along(r[0], r[2], &mut cases), r[1] - off],
                        _ => [along(r[0], r[2], &mut cases), r[3] + off],
                    }
                } else {
                    [
                        cases.int(20, 1000) as f64 + 0.25,
                        cases.int(20, 1000) as f64 + 0.75,
                    ]
                }
            })
            .collect();
        let step = [8.0, 16.0, 32.0][cases.int(0, 3) as usize];
        let radius = [0.0, 60.0, 250.0][cases.int(0, 3) as usize];
        let params = [("step_m", f(step)), ("min_radius_m", f(radius))];
        let result = evaluate(
            &graph(flat(), &anchors, Some(blocks(&rects)), &params),
            &[pin(3, "splines")],
            case,
        );
        let set = match result {
            Ok(out) => splines(&out),
            Err(ProcError::Anchor { .. }) => {
                refused += 1;
                continue;
            }
            Err(ProcError::NodeFailed { reason, .. }) if reason.contains("cannot be joined") => {
                refused += 1;
                continue;
            }
            Err(other) => panic!("case {case}: {other}"),
        };
        joined += 1;
        // The highway checks a stretch at points at most `res / 2` apart, so it sees any
        // crossing that goes more than `res / 4` into a block: the blocks shrunk by that are
        // what no stretch may meet.
        let inset = f64::from(RES) * 0.25;
        for spline in set.splines() {
            for pair in spline.points.windows(2) {
                let (a, b) = (
                    [pair[0].pos[0], pair[0].pos[2]],
                    [pair[1].pos[0], pair[1].pos[2]],
                );
                for r in &rects {
                    let inner = [r[0] + inset, r[1] + inset, r[2] - inset, r[3] - inset];
                    assert!(
                        !meets_inside(a, b, inner),
                        "case {case}: the stretch {a:?} to {b:?} crosses the block {r:?}"
                    );
                }
            }
        }
    }
    assert!(
        joined >= 25,
        "only {joined} of 40 cases ran ({refused} refused)"
    );
}
