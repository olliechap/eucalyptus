//! PROC-07: lakes, flow accumulation and rivers.

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_procgen::gate::check_tiling;
use euc_procgen::{
    compile, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, Field, GenContext,
    GenOutput, GridRect, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry,
    NodeStableId, NodeTypeName, ParamDesc, ParamValue, Params, PinData, PinDesc, PinRef, PinType,
    ProcCache, ProcError, ProcGraph, ProcNode,
};

const SEED: u64 = 0x68_7964_726f;

fn ty(name: &str) -> NodeTypeName {
    NodeTypeName::parse(name).expect("node type")
}

/// `test.land@1`: terrain shapes in world metres.
/// `plane`: `a·x + b·z`. `valley`: `a·|x| − b·z`, a V along the z axis that drains toward +z.
/// `spike`: `a` at the origin sample, 0 elsewhere. `pit`: `a · min(max(|x|, |z|), b)`.
struct Land;

impl ProcNode for Land {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.land@1"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("height", PinType::Heightfield)],
            params: vec![
                ParamDesc::new("kind", ParamValue::Text("plane".into()), ""),
                ParamDesc::new("a", ParamValue::Float(0.0), ""),
                ParamDesc::new("b", ParamValue::Float(0.0), ""),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let (a, b) = (params.f64("a")?, params.f64("b")?);
        let kind = params.text("kind")?.to_string();
        let field = Field::from_fn(ctx.region, |x, z| {
            let [wx, wz] = GridRect::world(x, z, ctx.resolution_m);
            (match kind.as_str() {
                "valley" => a * wx.abs() - b * wz,
                // A square pit with sloping sides, `b` metres across, in flat ground.
                "pit" => a * wx.abs().max(wz.abs()).min(b),
                "spike" => {
                    if x == 0 && z == 0 {
                        a
                    } else {
                        0.0
                    }
                }
                _ => a * wx + b * wz,
            }) as f32
        });
        Ok(NodeOutputs::new().with("height", PinData::Heightfield(Arc::new(field))))
    }
}

fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("built-in nodes");
    euc_procgen_nodes_offline::register(&mut registry).expect("offline nodes");
    registry.register(Box::new(Land)).expect("registers");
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

fn int(value: i64) -> ParamValue {
    ParamValue::Int(value)
}

fn land(kind: &str, a: f64, b: f64) -> NodeInstance {
    node(
        1,
        "test.land@1",
        &[
            ("kind", ParamValue::Text(kind.into())),
            ("a", f(a)),
            ("b", f(b)),
        ],
    )
}

fn noise() -> NodeInstance {
    node(
        1,
        "terrain.noise@1",
        &[
            ("wavelength_m", f(40.0)),
            ("amplitude_m", f(30.0)),
            ("octaves", int(4)),
        ],
    )
}

/// `source` → node 2 of `node_type`.
fn feeding(source: NodeInstance, node_type: &str, params: &[(&str, ParamValue)]) -> ProcGraph {
    ProcGraph {
        nodes: vec![source, node(2, node_type, params)],
        edges: vec![edge((1, "height"), (2, "height"))],
        ..ProcGraph::default()
    }
}

fn run(graph: &ProcGraph, outputs: &[PinRef], region: GridRect, resolution_m: f32) -> GenOutput {
    let registry = registry();
    let options = CompileOptions {
        resolution_m,
        ..CompileOptions::default()
    };
    let compiled = compile(graph, &registry, &options).expect("compiles");
    let request = EvalRequest {
        outputs: outputs.to_vec(),
        region,
        seed: SEED,
        mode: EvalMode::Offline,
    };
    Evaluator::new(&registry, ProcCache::new(), EvalConfig::default())
        .evaluate(&JobSystem::new(2), &compiled, &request)
        .expect("runs")
}

fn field(out: &GenOutput, pin: &PinRef) -> Arc<Field> {
    Arc::clone(out.get(pin).and_then(PinData::field).expect("a field"))
}

fn hydrology(
    source: NodeInstance,
    params: &[(&str, ParamValue)],
    region: GridRect,
    resolution_m: f32,
) -> GenOutput {
    let graph = feeding(source, "terrain.hydrology@1", params);
    let outputs: Vec<PinRef> = ["height", "surface", "rivers", "lakes", "flow"]
        .iter()
        .map(|name| pin(2, name))
        .collect();
    let mut all = vec![pin(1, "height")];
    all.extend(outputs);
    run(&graph, &all, region, resolution_m)
}

#[test]
fn hydrology_is_a_global_offline_node() {
    let registry = registry();
    let node = registry
        .get(&ty("terrain.hydrology@1"))
        .expect("registered");
    assert_eq!(node.scope(), euc_procgen::NodeScope::Global);
    assert!(!node.runtime_allowed());
    assert_eq!(node.desc().category, "hydrology");
    for param in &node.desc().params {
        assert!(param.help.len() > 10, "`{}` has no help", param.name);
    }
}

#[test]
fn a_pit_fills_to_its_rim_as_a_lake() {
    // A square pit 0.5 m deep per metre, 12 m to the rim, in flat ground at 6 m.
    let region = GridRect::new(-20, -20, 41, 41);
    let out = hydrology(land("pit", 0.5, 12.0), &[], region, 1.0);
    let (terrain, surface, lakes) = (
        field(&out, &pin(1, "height")),
        field(&out, &pin(2, "surface")),
        field(&out, &pin(2, "lakes")),
    );
    // The water stands level with the rim wherever it is deep enough to be a lake; elsewhere
    // the surface is the terrain.
    for z in -20..=20 {
        for x in -20..=20 {
            let depth = 6.0 - terrain.at(x, z);
            let expected = if depth > 0.5 { 6.0 } else { terrain.at(x, z) };
            assert_eq!(surface.at(x, z), expected, "({x}, {z})");
            assert_eq!(
                lakes.at(x, z),
                if depth > 0.5 { 1.0 } else { 0.0 },
                "({x}, {z})"
            );
        }
    }
    assert_eq!(lakes.at(0, 0), 1.0);
    assert_eq!(lakes.at(15, 0), 0.0);
    // A lake bed is not cut, and with no slope outside nothing is a river.
    assert!(field(&out, &pin(2, "height")).same_bits(&terrain));
    assert!(field(&out, &pin(2, "rivers"))
        .data()
        .iter()
        .all(|v| *v == 0.0));
    // A deeper threshold makes the lake smaller.
    let deep = hydrology(
        land("pit", 0.5, 12.0),
        &[("lake_min_depth_m", f(3.0))],
        region,
        1.0,
    );
    let count = |field: &Field| field.data().iter().filter(|v| **v == 1.0).count();
    assert!(count(&field(&deep, &pin(2, "lakes"))) < count(&lakes));
    assert_eq!(field(&deep, &pin(2, "lakes")).at(0, 0), 1.0);
}

#[test]
fn a_valley_gathers_a_river_that_grows_downstream_and_cuts_its_bed() {
    // A V along z draining toward +z: `a·|x| − b·z`.
    let region = GridRect::new(-30, -30, 61, 60);
    let params = [
        ("river_area_m2", f(300.0)),
        ("flow_full_area_m2", f(3600.0)),
        ("width_m", f(2.0)),
        ("max_width_m", f(8.0)),
        ("depth_m", f(1.0)),
        ("max_depth_m", f(3.0)),
    ];
    let out = hydrology(land("valley", 0.5, 0.1), &params, region, 1.0);
    let (terrain, carved) = (
        field(&out, &pin(1, "height")),
        field(&out, &pin(2, "height")),
    );
    let (rivers, flow, lakes) = (
        field(&out, &pin(2, "rivers")),
        field(&out, &pin(2, "flow")),
        field(&out, &pin(2, "lakes")),
    );
    assert!(
        lakes.data().iter().all(|v| *v == 0.0),
        "a draining valley holds no lake"
    );

    // Flow along the floor only grows downstream. At the outlet it is most of the region
    // (61 × 60 cells of 1 m², the full-flow area); the rest leaves over the lower edge beside it.
    for z in -29..30 {
        assert!(flow.at(0, z) >= flow.at(0, z - 1), "row {z}");
    }
    assert!(
        flow.at(0, 29) > 0.6 && flow.at(0, 29) <= 1.0,
        "{}",
        flow.at(0, 29)
    );
    // The floor carries far more than the slopes beside it.
    assert!(flow.at(0, 10) > 20.0 * flow.at(15, 10));

    // The river starts where the catchment passes 300 m² and is on the floor from there on.
    let start = (-30..30)
        .find(|z| rivers.at(0, *z) == 1.0)
        .expect("a river");
    assert!(start > -30 && start < 0, "the river starts at row {start}");
    for z in start..30 {
        assert_eq!(rivers.at(0, z), 1.0, "row {z}");
    }
    assert_eq!(rivers.at(0, -30), 0.0);
    assert_eq!(rivers.at(20, 0), 0.0);
    // It widens downstream, up to the widest allowed (a half-width of 4 m).
    let width = |z: i64| (-10..=10).filter(|x| rivers.at(*x, z) > 0.0).count();
    assert!(
        width(25) > width(start + 1),
        "{} vs {}",
        width(25),
        width(start + 1)
    );
    assert!(width(25) <= 9);
    // The bed is cut where the river is, deepest on the centre line, never deeper than allowed,
    // and untouched away from it.
    for z in start..30 {
        let cut = terrain.at(0, z) - carved.at(0, z);
        assert!((1.0..=3.0).contains(&cut), "row {z}: cut {cut}");
        assert!(cut >= terrain.at(1, z) - carved.at(1, z));
    }
    assert!(terrain.at(0, 25) - carved.at(0, 25) > terrain.at(0, start) - carved.at(0, start));
    assert_eq!(carved.at(20, 0).to_bits(), terrain.at(20, 0).to_bits());
    // Mirror symmetric: the left bank is the right bank.
    for z in [start, 0, 25] {
        for x in 1..8 {
            assert_eq!(
                rivers.at(x, z).to_bits(),
                rivers.at(-x, z).to_bits(),
                "({x}, {z})"
            );
        }
    }
}

#[test]
fn rain_weights_the_catchment_and_no_rain_makes_no_river() {
    let region = GridRect::new(-20, -20, 41, 40);
    let params = [
        ("river_area_m2", f(200.0)),
        ("flow_full_area_m2", f(1640.0)),
    ];
    let with_rain = |value: f64| {
        let mut graph = feeding(land("valley", 0.5, 0.1), "terrain.hydrology@1", &params);
        graph
            .nodes
            .push(node(3, "mask.constant@1", &[("value", f(value))]));
        graph.edges.push(edge((3, "mask"), (2, "rain")));
        run(&graph, &[pin(2, "flow"), pin(2, "rivers")], region, 1.0)
    };
    let dry = with_rain(0.0);
    assert!(field(&dry, &pin(2, "flow"))
        .data()
        .iter()
        .all(|v| *v == 0.0));
    assert!(field(&dry, &pin(2, "rivers"))
        .data()
        .iter()
        .all(|v| *v == 0.0));
    // Half the rain is half the flow, and the river starts further down.
    let (half, full) = (with_rain(0.5), with_rain(1.0));
    let (half_flow, full_flow) = (field(&half, &pin(2, "flow")), field(&full, &pin(2, "flow")));
    assert!(full_flow.at(0, 19) > 0.005);
    assert!((half_flow.at(0, 19) - 0.5 * full_flow.at(0, 19)).abs() < 1.0e-6);
    let start = |out: &GenOutput| {
        (-20..20)
            .find(|z| field(out, &pin(2, "rivers")).at(0, *z) == 1.0)
            .expect("a river")
    };
    assert!(start(&half) > start(&full));
}

#[test]
fn the_resolution_changes_the_grid_not_the_metres() {
    // The same valley at 1 m and at 2 m: catchment areas are in square metres, so the flow at
    // the outlet is the same weight and the river is cut to the same depth.
    let params = [
        ("river_area_m2", f(400.0)),
        ("flow_full_area_m2", f(1.0e6)),
        ("width_m", f(4.0)),
        ("max_width_m", f(4.0)),
    ];
    let fine = hydrology(
        land("valley", 0.5, 0.1),
        &params,
        GridRect::new(-40, -40, 81, 80),
        1.0,
    );
    let coarse = hydrology(
        land("valley", 0.5, 0.1),
        &params,
        GridRect::new(-20, -20, 41, 40),
        2.0,
    );
    let (fine_flow, coarse_flow) = (
        field(&fine, &pin(2, "flow")).at(0, 39),
        field(&coarse, &pin(2, "flow")).at(0, 19),
    );
    assert!(
        (fine_flow - coarse_flow).abs() < 0.05 * fine_flow,
        "{fine_flow} vs {coarse_flow}"
    );
    let cut = |out: &GenOutput, z: i64| {
        field(out, &pin(1, "height")).at(0, z) - field(out, &pin(2, "height")).at(0, z)
    };
    assert!((cut(&fine, 39) - cut(&coarse, 19)).abs() < 0.1 * cut(&fine, 39));
    // A river too wide for the grid is refused with the reason.
    let registry = registry();
    let graph = feeding(
        land("valley", 0.5, 0.1),
        "terrain.hydrology@1",
        &[("max_width_m", f(400.0))],
    );
    let compiled = compile(&graph, &registry, &CompileOptions::default()).expect("compiles");
    let request = EvalRequest {
        outputs: vec![pin(2, "rivers")],
        region: GridRect::new(0, 0, 8, 8),
        seed: SEED,
        mode: EvalMode::Offline,
    };
    let result = Evaluator::new(&registry, ProcCache::new(), EvalConfig::default()).evaluate(
        &JobSystem::new(0),
        &compiled,
        &request,
    );
    assert!(matches!(result, Err(ProcError::Param { name, .. }) if name == "max_width_m"));
}

/// Tiled nodes read a global node's result through windows; the tiling still changes nothing,
/// and the global node runs once.
#[test]
fn nodes_downstream_of_hydrology_pass_the_tiling_gate() {
    let registry = registry();
    let jobs = JobSystem::new(3);
    // noise → hydrology → distance from rivers → moisture; and hydrology.height → slope.
    let graph = ProcGraph {
        nodes: vec![
            noise(),
            node(
                2,
                "terrain.hydrology@1",
                &[
                    ("river_area_m2", f(150.0)),
                    ("width_m", f(1.0)),
                    ("max_width_m", f(3.0)),
                ],
            ),
            node(3, "mask.distance@1", &[("max_distance_m", f(6.0))]),
            node(4, "climate.moisture@1", &[]),
            node(
                5,
                "mask.slope@1",
                &[("min_deg", f(5.0)), ("max_deg", f(60.0))],
            ),
        ],
        edges: vec![
            edge((1, "height"), (2, "height")),
            edge((2, "rivers"), (3, "mask")),
            edge((3, "mask"), (4, "water")),
            edge((2, "height"), (4, "height")),
            edge((2, "height"), (5, "height")),
        ],
        ..ProcGraph::default()
    };
    let request = EvalRequest {
        outputs: vec![pin(4, "mask"), pin(5, "mask"), pin(2, "lakes")],
        region: GridRect::new(-25, -11, 50, 40),
        seed: SEED,
        mode: EvalMode::Offline,
    };
    let out = check_tiling(
        &registry,
        &jobs,
        &graph,
        &CompileOptions::default(),
        &request,
        &[8192.0, 7.0, 16.0],
    )
    .unwrap_or_else(|failure| panic!("{failure}"));
    let hydrology = out
        .stats
        .nodes
        .iter()
        .find(|n| n.node == NodeStableId(2))
        .expect("ran");
    assert_eq!(hydrology.pieces, 1);
    // The noise terrain has rivers, so moisture varies.
    let moisture = field(&out, &pin(4, "mask"));
    assert!(moisture.data().iter().any(|v| *v > 0.5) && moisture.data().iter().any(|v| *v < 0.35));
}

/// Pinned output: a change to these hashes changes every river in every world built on this
/// node, and needs a person's approval and a version bump.
#[test]
fn hydrology_output_is_pinned() {
    let region = GridRect::new(-32, -32, 64, 64);
    let out = hydrology(noise(), &[("river_area_m2", f(200.0))], region, 1.0);
    let hex = |name: &str| {
        field(&out, &pin(2, name))
            .content_hash()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    assert_eq!(
        (hex("height").as_str(), hex("flow").as_str()),
        (
            "77e8954a923976aea2696e4b15958f2e0ebfca9dc64e0b8f42a929c0a6e8d4a8",
            "b34b0fec04f8893f87d1bd427412bd298658eff4da1dd2dba5609164b7e93639"
        )
    );
}
