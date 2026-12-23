//! PROC-06: thermal and hydraulic erosion, the CPU reference.

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_procgen::gate::check_tiling;
use euc_procgen::{
    compile, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, Field, GenContext,
    GenOutput, GraphMode, GridRect, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry,
    NodeStableId, NodeTypeName, ParamDesc, ParamValue, Params, PinData, PinDesc, PinRef, PinType,
    ProcCache, ProcError, ProcGraph, ProcNode,
};
use euc_procgen_nodes_offline::erosion::HYDRAULIC_STENCIL;

const SEED: u64 = 0x65_726f_6465;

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
fn eroding(source: NodeInstance, node_type: &str, params: &[(&str, ParamValue)]) -> ProcGraph {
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

/// The input and the eroded height over `region`.
fn before_and_after(
    graph: &ProcGraph,
    region: GridRect,
    resolution_m: f32,
) -> (Arc<Field>, Arc<Field>) {
    let out = run(
        graph,
        &[pin(1, "height"), pin(2, "height")],
        region,
        resolution_m,
    );
    (
        field(&out, &pin(1, "height")),
        field(&out, &pin(2, "height")),
    )
}

fn total(field: &Field) -> f64 {
    field.data().iter().map(|v| f64::from(*v)).sum()
}

fn steepest_step(field: &Field) -> f32 {
    let rect = field.rect();
    let mut steepest = 0.0f32;
    for z in rect.z..rect.z + i64::from(rect.h) {
        for x in rect.x..rect.x + i64::from(rect.w) - 1 {
            steepest = steepest.max((field.at(x + 1, z) - field.at(x, z)).abs());
        }
    }
    for z in rect.z..rect.z + i64::from(rect.h) - 1 {
        for x in rect.x..rect.x + i64::from(rect.w) {
            steepest = steepest.max((field.at(x, z + 1) - field.at(x, z)).abs());
        }
    }
    steepest
}

const REGION: GridRect = GridRect::new(-20, -20, 40, 40);

// ---------- registration and mode ----------

#[test]
fn the_erosion_nodes_register_as_offline_only() {
    let mut registry = NodeRegistry::new();
    euc_procgen_nodes_offline::register(&mut registry).expect("registers");
    let names: Vec<String> = registry.schemas().map(|d| d.name.to_string()).collect();
    assert_eq!(
        names,
        [
            "city.layout@1",
            "road.highway@3",
            "terrain.erode_hydraulic@1",
            "terrain.erode_thermal@1",
            "terrain.hydrology@1"
        ]
    );
    for desc in registry.schemas() {
        assert!(["city", "erosion", "hydrology", "roads"].contains(&desc.category.as_str()));
        assert!(!registry.get(&desc.name).expect("node").runtime_allowed());
        for param in &desc.params {
            assert!(
                param.help.len() > 10,
                "{}: `{}` has no help",
                desc.name,
                param.name
            );
        }
    }
    assert!(matches!(
        euc_procgen_nodes_offline::register(&mut registry),
        Err(ProcError::DuplicateType(_))
    ));

    // A graph that may run in a game cannot hold them.
    let mut graph = eroding(noise(), "terrain.erode_thermal@1", &[]);
    graph.mode = GraphMode::RuntimeAllowed;
    assert_eq!(
        compile(&graph, &self::registry(), &CompileOptions::default()).err(),
        Some(ProcError::OfflineNodeAtRuntime(ty(
            "terrain.erode_thermal@1"
        )))
    );
}

#[test]
fn the_halo_is_the_stencil_times_the_iterations() {
    let registry = registry();
    let halo = |node_type: &str, iterations: i64| {
        let graph = eroding(noise(), node_type, &[("iterations", int(iterations))]);
        let compiled = compile(&graph, &registry, &CompileOptions::default()).expect("compiles");
        compiled.node(NodeStableId(2)).expect("node").halo
    };
    assert_eq!(halo("terrain.erode_thermal@1", 17), 17);
    assert_eq!(
        halo("terrain.erode_hydraulic@1", 17),
        17 * HYDRAULIC_STENCIL
    );
}

// ---------- the gate ----------

/// Erosion over tiles with halos is, to the bit, erosion over the whole region at once.
#[test]
fn erosion_passes_the_tiling_gate() {
    let registry = registry();
    let jobs = JobSystem::new(3);
    let rain = node(3, "mask.noise@1", &[("wavelength_m", f(25.0))]);
    let cases: Vec<(ProcGraph, Vec<PinRef>)> = vec![
        (
            eroding(
                noise(),
                "terrain.erode_thermal@1",
                &[("iterations", int(9)), ("talus_deg", f(10.0))],
            ),
            vec![pin(2, "height")],
        ),
        (
            eroding(
                noise(),
                "terrain.erode_hydraulic@1",
                &[("iterations", int(6)), ("rain", f(0.5))],
            ),
            vec![
                pin(2, "height"),
                pin(2, "sediment"),
                pin(2, "flow"),
                pin(2, "suspended"),
            ],
        ),
        ({
            let mut graph = eroding(
                noise(),
                "terrain.erode_hydraulic@1",
                &[("iterations", int(5)), ("rain", f(0.5))],
            );
            graph.nodes.push(rain);
            graph.edges.push(edge((3, "mask"), (2, "rain")));
            (graph, vec![pin(2, "height"), pin(2, "flow")])
        }),
    ];
    for (index, (graph, outputs)) in cases.iter().enumerate() {
        for resolution_m in [1.0, 2.0] {
            let options = CompileOptions {
                resolution_m,
                ..CompileOptions::default()
            };
            let request = EvalRequest {
                outputs: outputs.clone(),
                region: GridRect::new(-13, -6, 27, 21),
                seed: SEED,
                mode: EvalMode::Offline,
            };
            let out = check_tiling(
                &registry,
                &jobs,
                graph,
                &options,
                &request,
                &[8192.0, 5.0 * resolution_m, 16.0 * resolution_m],
            )
            .unwrap_or_else(|failure| panic!("case {index} at {resolution_m} m: {failure}"));
            for (pin, data) in &out.outputs {
                let values = data.field().expect("a field").data();
                assert!(values.iter().all(|v| v.is_finite()), "case {index}: {pin}");
            }
            // The node did something: the eroded height is not the input.
            let source = run(graph, &[pin(1, "height")], request.region, resolution_m);
            assert!(
                !field(&source, &pin(1, "height")).same_bits(&field(&out, &pin(2, "height"))),
                "case {index}"
            );
        }
    }
}

// ---------- thermal ----------

#[test]
fn thermal_erosion_leaves_ground_below_the_talus_angle_alone() {
    // Flat ground, and a 20° plane under a 35° talus, at two resolutions: unchanged to the bit.
    let tan20 = 20.0f64.to_radians().tan();
    for (a, resolution_m) in [(0.0, 1.0), (tan20, 1.0), (tan20, 4.0), (-tan20, 0.5)] {
        let (before, after) = before_and_after(
            &eroding(
                land("plane", a, a * 0.3),
                "terrain.erode_thermal@1",
                &[("iterations", int(12))],
            ),
            REGION,
            resolution_m,
        );
        assert!(after.same_bits(&before), "slope {a} at {resolution_m} m");
    }
}

#[test]
fn thermal_erosion_brings_slopes_down_to_the_talus_angle_and_keeps_the_material() {
    // A 60° plane slides nowhere (every cell gains what it loses), so use a spike: 30 m tall
    // on flat ground, far from the edge of the region.
    let params = [
        ("iterations", int(200)),
        ("talus_deg", f(35.0)),
        ("rate", f(1.0)),
    ];
    let (before, after) = before_and_after(
        &eroding(land("spike", 30.0, 0.0), "terrain.erode_thermal@1", &params),
        GridRect::new(-40, -40, 81, 81),
        1.0,
    );
    assert_eq!(steepest_step(&before), 30.0);
    let talus = 35.0f32.to_radians().tan();
    assert!(
        steepest_step(&after) <= talus * 1.02,
        "{} > {talus}",
        steepest_step(&after)
    );
    assert!(after.at(0, 0) < 5.0 && after.at(0, 0) > after.at(3, 0) && after.at(3, 0) > 0.0);
    // Nothing reached the edge, and what left the peak is all still there.
    assert_eq!(after.at(-40, -40), 0.0);
    assert!(
        (total(&after) - total(&before)).abs() < 1.0e-2,
        "{} vs {}",
        total(&after),
        total(&before)
    );
    // The pile is symmetric: the rule treats every direction alike.
    for d in 1..8 {
        assert_eq!(after.at(d, 0).to_bits(), after.at(-d, 0).to_bits());
        assert_eq!(after.at(d, 0).to_bits(), after.at(0, d).to_bits());
        assert_eq!(after.at(d, 0).to_bits(), after.at(0, -d).to_bits());
    }

    // More iterations erode more; no rate erodes nothing.
    let peak = |iterations: i64, rate: f64| {
        let params = [("iterations", int(iterations)), ("rate", f(rate))];
        before_and_after(
            &eroding(land("spike", 30.0, 0.0), "terrain.erode_thermal@1", &params),
            GridRect::new(-8, -8, 17, 17),
            1.0,
        )
        .1
        .at(0, 0)
    };
    assert!(peak(1, 0.5) < 30.0 && peak(4, 0.5) < peak(1, 0.5) && peak(16, 0.5) < peak(4, 0.5));
    assert_eq!(peak(8, 0.0), 30.0);
}

// ---------- hydraulic ----------

fn hydraulic(source: NodeInstance, params: &[(&str, ParamValue)], region: GridRect) -> GenOutput {
    let graph = eroding(source, "terrain.erode_hydraulic@1", params);
    run(
        &graph,
        &[
            pin(1, "height"),
            pin(2, "height"),
            pin(2, "sediment"),
            pin(2, "flow"),
        ],
        region,
        1.0,
    )
}

#[test]
fn rain_on_flat_ground_and_no_rain_at_all_change_nothing() {
    let region = GridRect::new(-10, -10, 20, 20);
    // Flat: the water has nowhere to go, so nothing moves.
    let out = hydraulic(land("plane", 0.0, 0.0), &[("iterations", int(10))], region);
    assert!(field(&out, &pin(2, "height")).same_bits(&field(&out, &pin(1, "height"))));
    assert!(field(&out, &pin(2, "flow"))
        .data()
        .iter()
        .all(|v| *v == 0.0));
    assert!(field(&out, &pin(2, "sediment"))
        .data()
        .iter()
        .all(|v| *v == 0.0));
    // Dry: no water, so no erosion, whatever the terrain.
    let out = hydraulic(
        noise(),
        &[("iterations", int(10)), ("rain", f(0.0))],
        region,
    );
    assert!(field(&out, &pin(2, "height")).same_bits(&field(&out, &pin(1, "height"))));
    // A rain mask of zero is the same as no rain.
    let mut graph = eroding(
        noise(),
        "terrain.erode_hydraulic@1",
        &[("iterations", int(10))],
    );
    graph
        .nodes
        .push(node(3, "mask.constant@1", &[("value", f(0.0))]));
    graph.edges.push(edge((3, "mask"), (2, "rain")));
    let (before, after) = before_and_after(&graph, region, 1.0);
    assert!(after.same_bits(&before));
}

#[test]
fn water_gathers_in_a_valley_cuts_it_and_drops_sediment() {
    // A V-shaped valley along z, level along its floor, so water pools there.
    let region = GridRect::new(-24, -24, 49, 48);
    let params = [
        ("iterations", int(40)),
        ("rain", f(0.5)),
        ("capacity", f(0.5)),
        ("evaporation", f(5.0)),
        ("flow_scale", f(2.0)),
        ("mask_scale_m", f(0.05)),
    ];
    let out = hydraulic(land("valley", 0.5, 0.0), &params, region);
    let (before, after) = (
        field(&out, &pin(1, "height")),
        field(&out, &pin(2, "height")),
    );
    let (flow, sediment) = (
        field(&out, &pin(2, "flow")),
        field(&out, &pin(2, "sediment")),
    );
    assert!(after.data().iter().all(|v| v.is_finite()));
    assert!(flow
        .data()
        .iter()
        .chain(sediment.data())
        .all(|v| (0.0..=1.0).contains(v)));

    // Water runs down both sides: soil leaves the slopes and settles where the water slows,
    // beside the valley floor. The two sides mirror each other (not to the bit: the sums run
    // left to right on both).
    for z in -20..20 {
        for x in [10, 14, 18] {
            assert!(
                after.at(x, z) < before.at(x, z) - 0.05,
                "slope ({x}, {z}) did not erode"
            );
        }
        for x in [2, 4, 6] {
            assert!(
                after.at(x, z) > before.at(x, z) + 0.05,
                "foot ({x}, {z}) gained nothing"
            );
        }
        for x in 1..20 {
            assert!(
                (after.at(x, z) - after.at(-x, z)).abs() < 0.02,
                "({x}, {z}) is lopsided"
            );
            assert!(
                (flow.at(x, z) - flow.at(-x, z)).abs() < 0.01,
                "({x}, {z}) flows lopsided"
            );
        }
        // Water moves on the slopes and stands still on the floor, where it pools.
        assert!(flow.at(12, z) > 0.05 && flow.at(0, z) < 0.01, "row {z}");
    }
    // The valley floor fills.
    assert!(after.at(0, 0) > before.at(0, 0) + 1.0);
    // A steeper valley moves water faster.
    let gentle = hydraulic(land("valley", 0.1, 0.1), &params, region);
    assert!(field(&gentle, &pin(2, "flow")).at(12, 0) < flow.at(12, 0));
    // The bed changed, by less per cell than the step limit allows over the run.
    let change: Vec<f32> = after
        .data()
        .iter()
        .zip(before.data())
        .map(|(a, b)| a - b)
        .collect();
    assert!(change.iter().any(|c| *c < -1.0e-4), "nothing eroded");
    assert!(change.iter().any(|c| *c > 1.0e-4), "nothing settled");
    assert!(change.iter().all(|c| c.abs() <= 40.0 * 0.25));
    // The sediment mask marks exactly the cells whose bed rose.
    for ((mask, c), index) in sediment.data().iter().zip(&change).zip(0..) {
        assert_eq!(*mask > 0.0, *c > 0.0, "cell {index}");
    }
    // More rain moves more soil.
    let moved = |rain: f64| {
        let out = hydraulic(
            land("valley", 0.5, 0.1),
            &[
                ("iterations", int(16)),
                ("rain", f(rain)),
                ("capacity", f(0.05)),
            ],
            region,
        );
        let (b, a) = (
            field(&out, &pin(1, "height")),
            field(&out, &pin(2, "height")),
        );
        a.data()
            .iter()
            .zip(b.data())
            .map(|(a, b)| f64::from((a - b).abs()))
            .sum::<f64>()
    };
    assert!(moved(0.5) > moved(0.05) && moved(0.05) > 0.0);
}

/// Soil is moved, never made or lost: in a pit surrounded by flat ground, where nothing can
/// enter or leave, the bed plus what is still suspended in the water adds up to the input.
#[test]
fn hydraulic_erosion_conserves_soil() {
    let region = GridRect::new(-22, -22, 45, 45);
    let params = [
        ("iterations", int(24)),
        ("rain", f(0.5)),
        ("capacity", f(0.5)),
        ("evaporation", f(5.0)),
    ];
    let graph = eroding(land("pit", 0.5, 16.0), "terrain.erode_hydraulic@1", &params);
    let out = run(
        &graph,
        &[pin(1, "height"), pin(2, "height"), pin(2, "suspended")],
        region,
        1.0,
    );
    let (before, after) = (
        field(&out, &pin(1, "height")),
        field(&out, &pin(2, "height")),
    );
    let suspended = field(&out, &pin(2, "suspended"));
    let moved: f64 = after
        .data()
        .iter()
        .zip(before.data())
        .map(|(a, b)| f64::from((a - b).abs()))
        .sum();
    assert!(moved > 100.0, "the pit barely eroded: {moved}");
    assert!(suspended.data().iter().all(|v| *v >= 0.0));
    let net = total(&after) + total(&suspended) - total(&before);
    assert!(
        net.abs() < 1.0e-4 * moved,
        "{net} of {moved} moved was made or lost"
    );
    // The flat ground around the pit is untouched.
    assert_eq!(after.at(-22, -22).to_bits(), before.at(-22, -22).to_bits());
    assert!(suspended.at(-22, -22) < 1.0e-4);
}

/// Pinned output: the CPU reference is what a GPU version must reproduce, so a change to
/// these hashes needs a person's approval and a version bump of the node.
#[test]
fn erosion_output_is_pinned() {
    let region = GridRect::new(-16, -16, 32, 32);
    let hex = |field: &Field| {
        field
            .content_hash()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let thermal = before_and_after(
        &eroding(
            noise(),
            "terrain.erode_thermal@1",
            &[("iterations", int(16)), ("talus_deg", f(12.0))],
        ),
        region,
        1.0,
    )
    .1;
    let hydraulic = before_and_after(
        &eroding(
            noise(),
            "terrain.erode_hydraulic@1",
            &[("iterations", int(16)), ("rain", f(0.5))],
        ),
        region,
        1.0,
    )
    .1;
    assert_eq!(
        (hex(&thermal).as_str(), hex(&hydraulic).as_str()),
        (
            "5641b3a358166ba60866f9d4229cf4cd3965a0f037eedcd6868f0455b4c3d416",
            "4cd2b6cc0b057236855a35ce29e6474da4a80e099d17b43f88ad2b7a988f158b"
        )
    );
}
