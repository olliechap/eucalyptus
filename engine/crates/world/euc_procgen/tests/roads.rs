//! PROC-09: designer anchors and splines drawn into masks.

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_procgen::gate::check_tiling;
use euc_procgen::{
    compile, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, GenContext,
    GenOutput, GenSpline, GridRect, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry,
    NodeScope, NodeStableId, NodeTypeName, OutputElementId, ParamValue, Params, PinData, PinDesc,
    PinRef, PinType, ProcCache, ProcError, ProcGraph, ProcNode, SplineClass, SplineSet,
    SplineVertex,
};

const SEED: u64 = 0x726f_6164;

fn ty(name: &str) -> NodeTypeName {
    NodeTypeName::parse(name).expect("node type")
}

/// `test.lines@1`: a global node that gives two fixed splines: a straight road 10 m wide from
/// (20, 50) to (180, 50) tagged `"road"`, and a river 4 m wide from (100, 0) to (100, 200)
/// tagged `"river"`.
struct Lines;

fn vertex(x: f64, z: f64, width_m: f32) -> SplineVertex {
    SplineVertex {
        pos: [x, 0.0, z],
        width_m,
        bank_rad: 0.0,
    }
}

impl ProcNode for Lines {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.lines@1"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("splines", PinType::SplineSet)],
            params: vec![],
        }
    }

    fn scope(&self) -> NodeScope {
        NodeScope::Global
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        _: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let line = |id: u64, class, tag: &str, points| GenSpline {
            id: OutputElementId(id),
            class,
            tag: tag.into(),
            lanes_each_way: 1,
            speed_limit_mps: 0.0,
            points,
        };
        let set = SplineSet::new(
            ctx.region,
            ctx.resolution_m,
            vec![
                line(
                    1,
                    SplineClass::Road,
                    "road",
                    vec![vertex(20.0, 50.0, 10.0), vertex(180.0, 50.0, 10.0)],
                ),
                line(
                    2,
                    SplineClass::River,
                    "river",
                    vec![vertex(100.0, 0.0, 4.0), vertex(100.0, 200.0, 4.0)],
                ),
            ],
        )?;
        Ok(NodeOutputs::new().with("splines", PinData::SplineSet(Arc::new(set))))
    }
}

fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("built-in nodes");
    registry.register(Box::new(Lines)).expect("registers");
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

fn pin(node: u64, name: &str) -> PinRef {
    PinRef::new(NodeStableId(node), name)
}

fn f(value: f64) -> ParamValue {
    ParamValue::Float(value)
}

fn request(outputs: &[PinRef], region: GridRect) -> EvalRequest {
    EvalRequest {
        outputs: outputs.to_vec(),
        region,
        seed: SEED,
        mode: EvalMode::Offline,
    }
}

fn run(graph: &ProcGraph, outputs: &[PinRef], region: GridRect) -> GenOutput {
    let registry = registry();
    let compiled = compile(graph, &registry, &CompileOptions::default()).expect("compiles");
    Evaluator::new(&registry, ProcCache::new(), EvalConfig::default())
        .evaluate(&JobSystem::new(2), &compiled, &request(outputs, region))
        .expect("runs")
}

fn mask_graph(params: &[(&str, ParamValue)]) -> ProcGraph {
    ProcGraph {
        nodes: vec![
            node(1, "test.lines@1", &[]),
            node(2, "mask.splines@1", params),
        ],
        edges: vec![Edge {
            from: pin(1, "splines"),
            to: pin(2, "splines"),
        }],
        ..ProcGraph::default()
    }
}

#[test]
fn the_spline_mask_covers_the_width_and_falls_off_beside_it() {
    let graph = mask_graph(&[
        ("widen_m", f(1.0)),
        ("falloff_m", f(8.0)),
        ("tag", ParamValue::Text("road".into())),
    ]);
    let region = GridRect::new(0, 0, 200, 200); // 1 m samples
    let out = run(&graph, &[pin(2, "mask")], region);
    let mask = Arc::clone(
        out.get(&pin(2, "mask"))
            .and_then(PinData::field)
            .expect("mask"),
    );
    // Half the width plus the widening is 6 m: 1 out to there, then a smoothstep over 8 m.
    assert_eq!(mask.at(60, 50), 1.0);
    assert_eq!(mask.at(60, 56), 1.0);
    assert_eq!(mask.at(60, 44), 1.0);
    assert_eq!(mask.at(60, 60), 0.5);
    assert!(mask.at(60, 58) > 0.5 && mask.at(60, 58) < 1.0);
    assert_eq!(mask.at(60, 64), 0.0);
    // Round the end of the road, too.
    assert_eq!(mask.at(14, 50), 1.0);
    assert_eq!(mask.at(10, 50), 0.5);
    // The river is not tagged "road".
    assert_eq!(mask.at(100, 150), 0.0);

    // Without a tag, both lines.
    let both = run(&mask_graph(&[]), &[pin(2, "mask")], region);
    let both = Arc::clone(
        both.get(&pin(2, "mask"))
            .and_then(PinData::field)
            .expect("mask"),
    );
    assert_eq!(both.at(100, 150), 1.0);
    assert_eq!(both.at(103, 150), 0.0);
}

#[test]
fn the_spline_mask_passes_the_tiling_gate() {
    let graph = mask_graph(&[("widen_m", f(3.0)), ("falloff_m", f(20.0))]);
    let registry = registry();
    check_tiling(
        &registry,
        &JobSystem::new(3),
        &graph,
        &CompileOptions::default(),
        &request(&[pin(2, "mask")], GridRect::new(-17, 9, 230, 180)),
        &[16.0, 37.0, 4096.0],
    )
    .unwrap_or_else(|failure| panic!("{failure}"));
}

#[test]
fn a_reader_in_one_tile_sees_whole_splines() {
    // A region far from the road's middle still gets the whole road.
    let graph = mask_graph(&[]);
    let out = run(&graph, &[pin(1, "splines")], GridRect::new(170, 40, 20, 20));
    let set = match out.get(&pin(1, "splines")).expect("splines") {
        PinData::SplineSet(set) => Arc::clone(set),
        other => panic!("{other:?}"),
    };
    assert_eq!(set.len(), 1);
    assert_eq!(set.splines()[0].points[0].pos, [20.0, 0.0, 50.0]);
}

#[test]
fn anchors_are_placed_where_the_list_says_with_ids_from_their_place_in_it() {
    let anchors = |points: &[[f64; 2]]| ProcGraph {
        nodes: vec![node(
            1,
            "points.anchors@1",
            &[(
                "points",
                ParamValue::List(
                    points
                        .iter()
                        .map(|[x, z]| ParamValue::List(vec![f(*x), f(*z)]))
                        .collect(),
                ),
            )],
        )],
        ..ProcGraph::default()
    };
    let region = GridRect::new(0, 0, 100, 100);
    let points_of = |graph: &ProcGraph| match run(graph, &[pin(1, "points")], region)
        .get(&pin(1, "points"))
        .expect("points")
    {
        PinData::PointSet(set) => set
            .items()
            .iter()
            .map(|p| (p.id, p.x, p.z))
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    // The last is outside the region and left out.
    let before = points_of(&anchors(&[[10.0, 20.0], [70.5, 5.25], [500.0, 5.0]]));
    assert_eq!(before.len(), 2);
    assert!(before.iter().any(|p| (p.1, p.2) == (10.0, 20.0)));
    // Moving the second keeps both ids.
    let after = points_of(&anchors(&[[10.0, 20.0], [40.0, 60.0]]));
    let ids = |points: &[(OutputElementId, f64, f64)]| {
        let mut ids: Vec<_> = points.iter().map(|p| p.0).collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(&before), ids(&after));
    // A malformed entry is refused with the reason.
    let registry = registry();
    let bad = ProcGraph {
        nodes: vec![node(
            1,
            "points.anchors@1",
            &[("points", ParamValue::List(vec![f(1.0)]))],
        )],
        ..ProcGraph::default()
    };
    let compiled = compile(&bad, &registry, &CompileOptions::default()).expect("compiles");
    let err = Evaluator::new(&registry, ProcCache::new(), EvalConfig::default())
        .evaluate(
            &JobSystem::new(0),
            &compiled,
            &request(&[pin(1, "points")], region),
        )
        .expect_err("refused");
    assert!(format!("{err}").contains("not an [x, z] pair"), "{err}");
}
