//! PROC-05: the noise and mask nodes.

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_math::Vec2;
use euc_procgen::gate::{check_tiling, GateFailure};
use euc_procgen::{
    compile, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, Field, GenContext,
    GenSpline, GridRect, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry, NodeScope,
    NodeStableId, NodeTypeName, OutputElementId, ParamDesc, ParamValue, Params, PinData, PinDesc,
    PinRef, PinType, ProcCache, ProcError, ProcGraph, ProcNode, SplineClass, SplineSet,
    SplineVertex,
};

const SEED: u64 = 0x6e6f_6465;

fn ty(name: &str) -> NodeTypeName {
    NodeTypeName::parse(name).expect("node type")
}

/// `test.shape@1`: height fields with known derivatives, in world metres.
/// `plane`: `a·x + b·z`; `bowl`: `a·(x² + z²)`.
struct Shape;

impl ProcNode for Shape {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.shape@1"),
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
        let bowl = params.text("kind")? == "bowl";
        let field = Field::from_fn(ctx.region, |x, z| {
            let [wx, wz] = GridRect::world(x, z, ctx.resolution_m);
            (if bowl {
                a * (wx * wx + wz * wz)
            } else {
                a * wx + b * wz
            }) as f32
        });
        Ok(NodeOutputs::new().with("height", PinData::Heightfield(Arc::new(field))))
    }
}

/// `test.dots@1`: a mask that is 1 at the lattice samples nearest the world points in
/// `points` (a flat list `x, z, x, z, ...`) and 0 elsewhere.
struct Dots;

impl ProcNode for Dots {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.dots@1"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![ParamDesc::new("points", ParamValue::List(vec![]), "")],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let mut field = Field::new(ctx.region, 0.0);
        for pair in params.list("points")?.chunks(2) {
            let at = |v: &ParamValue| {
                (v.as_f64().expect("number") / f64::from(ctx.resolution_m)).round() as i64
            };
            field.set(at(&pair[0]), at(&pair[1]), 1.0);
        }
        Ok(NodeOutputs::new().with("mask", PinData::Mask(Arc::new(field))))
    }
}

fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("built-in nodes register");
    registry.register(Box::new(Shape)).expect("registers");
    registry.register(Box::new(Dots)).expect("registers");
    registry.register(Box::new(Lines)).expect("registers");
    registry
}

/// `test.lines@1`: a global node with two fixed roads across the gate's region, so a node
/// that reads splines has some.
struct Lines;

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
        let vertex = |x: f64, z: f64, width_m: f32| SplineVertex {
            pos: [x, 0.0, z],
            width_m,
            bank_rad: 0.0,
        };
        let line = |id: u64, points: Vec<SplineVertex>| GenSpline {
            id: OutputElementId(id),
            class: SplineClass::Road,
            tag: "road".into(),
            lanes_each_way: 1,
            speed_limit_mps: 10.0,
            points,
        };
        let set = SplineSet::new(
            ctx.region,
            ctx.resolution_m,
            vec![
                line(1, vec![vertex(-30.0, -20.0, 3.0), vertex(30.0, 25.0, 3.0)]),
                line(
                    2,
                    vec![
                        vertex(-12.0, 8.0, 2.0),
                        vertex(0.0, 2.0, 2.5),
                        vertex(9.0, 6.0, 4.0),
                    ],
                ),
            ],
        )?;
        Ok(NodeOutputs::new().with("splines", PinData::SplineSet(Arc::new(set))))
    }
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

fn t(value: &str) -> ParamValue {
    ParamValue::Text(value.into())
}

fn graph(nodes: Vec<NodeInstance>, edges: Vec<Edge>) -> ProcGraph {
    ProcGraph {
        nodes,
        edges,
        ..ProcGraph::default()
    }
}

fn request(output: PinRef, region: GridRect) -> EvalRequest {
    EvalRequest {
        outputs: vec![output],
        region,
        seed: SEED,
        mode: EvalMode::Offline,
    }
}

/// Runs `graph` at `resolution_m` and returns the one field asked for.
fn try_field(
    graph: &ProcGraph,
    output: PinRef,
    region: GridRect,
    resolution_m: f32,
) -> Result<Arc<Field>, ProcError> {
    let registry = registry();
    let options = CompileOptions {
        resolution_m,
        ..CompileOptions::default()
    };
    let compiled = compile(graph, &registry, &options)?;
    let out = Evaluator::new(
        &registry,
        ProcCache::new(),
        EvalConfig { tile_size_m: 16.0 },
    )
    .evaluate(
        &JobSystem::new(0),
        &compiled,
        &request(output.clone(), region),
    )?;
    Ok(Arc::clone(
        out.get(&output).and_then(PinData::field).expect("a field"),
    ))
}

fn field(graph: &ProcGraph, output: PinRef, region: GridRect) -> Arc<Field> {
    try_field(graph, output, region, 1.0).expect("runs")
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0e-4 * (1.0 + a.abs().max(b.abs()))
}

const REGION: GridRect = GridRect::new(-6, -3, 14, 11);

// ---------- registration ----------

#[test]
fn the_built_in_nodes_register_once_with_documented_parameters() {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("registers");
    let names: Vec<String> = registry.schemas().map(|d| d.name.to_string()).collect();
    assert_eq!(
        names,
        [
            "biome.classify@1",
            "biome.weight@1",
            "climate.moisture@1",
            "climate.temperature@1",
            "mask.blend@1",
            "mask.constant@1",
            "mask.curvature@1",
            "mask.distance@1",
            "mask.from_height@1",
            "mask.noise@1",
            "mask.remap@1",
            "mask.slope@1",
            "mask.splines@1",
            "points.anchors@1",
            "scatter.exclude@1",
            "scatter.filter@1",
            "scatter.merge@1",
            "scatter.place@1",
            "scatter.poisson@1",
            "source.height@1",
            "source.mask@1",
            "terrain.blend@1",
            "terrain.constant@1",
            "terrain.from_mask@1",
            "terrain.noise@1",
            "terrain.remap@1",
            "terrain.terrace@1",
        ]
    );
    for desc in registry.schemas() {
        assert!(!desc.category.is_empty(), "{}", desc.name);
        assert_eq!(desc.outputs.len(), 1, "{}", desc.name);
        for param in &desc.params {
            assert!(
                param.help.len() > 10,
                "{}: `{}` has no help",
                desc.name,
                param.name
            );
        }
        assert!(
            registry.get(&desc.name).expect("node").runtime_allowed(),
            "{}",
            desc.name
        );
    }
    assert!(matches!(
        euc_procgen::nodes::register(&mut registry),
        Err(ProcError::DuplicateType(_))
    ));
}

// ---------- the gate, for every node ----------

/// Every built-in node, fed by noise on every input, gives the same bits for any tiling, at
/// two resolutions. A node added to the library is covered without a new test.
#[test]
fn every_built_in_node_passes_the_tiling_gate() {
    let mut library = NodeRegistry::new();
    euc_procgen::nodes::register(&mut library).expect("registers");
    let registry = registry();
    let jobs = JobSystem::new(3);
    for desc in library.schemas() {
        // Source nodes read rasters supplied with the run; tests/sources.rs holds them to the
        // gate.
        if euc_procgen::is_source_node(&desc.name) {
            continue;
        }
        let mut nodes = vec![];
        let mut edges = vec![];
        for (index, input) in desc.inputs.iter().enumerate() {
            let source = 10 + index as u64;
            if input.name == "biome" {
                // A biome map is whole numbers: classify two noise masks to make one.
                for id in [20, 21] {
                    nodes.push(node(
                        id,
                        "mask.noise@1",
                        &[("wavelength_m", f(17.0)), ("contrast", f(3.0))],
                    ));
                }
                nodes.push(node(22, "biome.classify@1", &[]));
                edges.push(edge((20, "mask"), (22, "temperature")));
                edges.push(edge((21, "mask"), (22, "moisture")));
                edges.push(edge((22, "biome"), (1, "biome")));
                continue;
            }
            let (source_type, out) = match input.ty {
                PinType::Heightfield => ("terrain.noise@1", "height"),
                PinType::Mask => ("mask.noise@1", "mask"),
                PinType::PointSet => {
                    nodes.push(node(source, "scatter.poisson@1", &[("spacing_m", f(2.5))]));
                    edges.push(edge((source, "points"), (1, &input.name)));
                    continue;
                }
                PinType::SplineSet => {
                    nodes.push(node(source, "test.lines@1", &[]));
                    edges.push(edge((source, "splines"), (1, &input.name)));
                    continue;
                }
                other => panic!("{}: no source for a {other:?} input", desc.name),
            };
            nodes.push(node(
                source,
                source_type,
                &[("wavelength_m", f(23.0)), ("octaves", ParamValue::Int(3))],
            ));
            edges.push(edge((source, out), (1, &input.name)));
        }
        // Parameters that make each node do real work at this scale.
        let params: &[(&str, ParamValue)] = match desc.name.name() {
            "terrain.noise" | "mask.noise" => &[
                ("wavelength_m", f(19.0)),
                ("warp_m", f(7.0)),
                ("warp_wavelength_m", f(31.0)),
            ],
            "mask.distance" => &[("max_distance_m", f(5.0)), ("threshold", f(0.6))],
            "biome.weight" => &[("index", ParamValue::Int(5))],
            "scatter.poisson" => &[
                ("spacing_m", f(1.0)),
                ("avoid_radius_m", f(1.0)),
                ("exclude_level", f(0.9)),
            ],
            "scatter.exclude" => &[("radius_m", f(1.0))],
            "scatter.filter" => &[("min", f(0.45)), ("by_chance", ParamValue::Bool(true))],
            "mask.slope" => &[("min_deg", f(30.0)), ("max_deg", f(80.0))],
            "mask.splines" => &[("widen_m", f(0.5)), ("falloff_m", f(2.5))],
            "points.anchors" => &[(
                "points",
                ParamValue::List(vec![
                    ParamValue::List(vec![f(0.5), f(1.5)]),
                    ParamValue::List(vec![f(-5.0), f(3.0)]),
                    ParamValue::List(vec![f(7.25), f(-2.0)]),
                ]),
            )],
            "mask.curvature" => &[("mode", t("signed")), ("scale_m", f(0.2))],
            "terrain.terrace" => &[("step_m", f(15.0))],
            "terrain.blend" | "mask.blend" => &[("mode", t("multiply")), ("amount", f(0.75))],
            "mask.from_height" => &[
                ("in_min", f(-20.0)),
                ("in_max", f(20.0)),
                ("curve", t("smoothstep")),
            ],
            _ => &[],
        };
        nodes.push(node(1, &desc.name.to_string(), params));
        let graph = graph(nodes, edges);
        let output = pin(1, &desc.outputs[0].name);
        for resolution_m in [1.0, 0.5] {
            let options = CompileOptions {
                resolution_m,
                ..CompileOptions::default()
            };
            let region = GridRect::new(-17, -9, 37, 29);
            let out = check_tiling(
                &registry,
                &jobs,
                &graph,
                &options,
                &request(output.clone(), region),
                &[4096.0, 3.0, 8.0, 0.5 * 13.0],
            )
            .unwrap_or_else(|failure| panic!("{} at {resolution_m} m: {failure}", desc.name));
            // And the output is not trivially constant, except for the constants.
            match &out.outputs[0].1 {
                PinData::PointSet(set) => {
                    assert!(!set.is_empty(), "{}: {} points", desc.name, set.len())
                }
                PinData::Placements(set) => {
                    assert!(!set.is_empty(), "{}: {} placements", desc.name, set.len())
                }
                data => {
                    let values = data.field().expect("a field").data().to_vec();
                    let varies = values.iter().any(|v| v.to_bits() != values[0].to_bits());
                    assert_eq!(
                        varies,
                        !desc.name.name().ends_with("constant"),
                        "{}",
                        desc.name
                    );
                    assert!(values.iter().all(|v| v.is_finite()), "{}", desc.name);
                }
            }
        }
    }
}

#[test]
fn the_gate_reports_a_tile_dependent_node_and_a_failed_run() {
    /// Writes each sample's offset inside its piece: as tile-dependent as a node can be.
    struct Offsets;
    impl ProcNode for Offsets {
        fn desc(&self) -> NodeDesc {
            NodeDesc {
                name: ty("test.offsets@1"),
                category: "test".into(),
                inputs: vec![],
                outputs: vec![PinDesc::new("height", PinType::Heightfield)],
                params: vec![],
            }
        }
        fn evaluate(
            &self,
            ctx: &GenContext,
            _: &Params,
            _: &NodeInputs<'_>,
        ) -> Result<NodeOutputs, ProcError> {
            let field = Field::from_fn(ctx.region, |x, _| (x - ctx.region.x) as f32);
            Ok(NodeOutputs::new().with("height", PinData::Heightfield(Arc::new(field))))
        }
    }
    let mut registry = registry();
    registry.register(Box::new(Offsets)).expect("registers");
    let jobs = JobSystem::new(0);
    let bad = graph(vec![node(1, "test.offsets@1", &[])], vec![]);
    let req = request(pin(1, "height"), GridRect::new(0, 0, 16, 4));
    let failure = check_tiling(
        &registry,
        &jobs,
        &bad,
        &CompileOptions::default(),
        &req,
        &[64.0, 4.0],
    )
    .expect_err("differs");
    assert_eq!(
        failure,
        GateFailure::Differs {
            pin: "1.height".into(),
            tile_size_m: 4.0,
            reference_tile_size_m: 64.0
        }
    );
    assert!(failure.to_string().contains("depends on the tiling"));

    let broken = graph(
        vec![node(1, "terrain.noise@1", &[("basis", t("worley"))])],
        vec![],
    );
    assert!(matches!(
        check_tiling(&registry, &jobs, &broken, &CompileOptions::default(), &req, &[64.0, 4.0]),
        Err(GateFailure::Run { tile_size_m, error: ProcError::Param { .. } }) if tile_size_m == 64.0
    ));
    assert!(check_tiling(
        &registry,
        &jobs,
        &broken,
        &CompileOptions::default(),
        &req,
        &[]
    )
    .is_err());
}

// ---------- noise ----------

fn noise_graph(node_type: &str, params: &[(&str, ParamValue)]) -> ProcGraph {
    graph(vec![node(1, node_type, params)], vec![])
}

#[test]
fn one_octave_of_noise_is_the_math_crates_noise_at_the_world_position() {
    let params = [
        ("octaves", ParamValue::Int(1)),
        ("wavelength_m", f(32.0)),
        ("amplitude_m", f(50.0)),
        ("offset_m", f(5.0)),
    ];
    let ctx = GenContext {
        seed: SEED,
        node: NodeStableId(1),
        region: REGION,
        tile: None,
        resolution_m: 1.0,
        mode: EvalMode::Offline,
        sources: None,
    };
    let noise = euc_math::Noise::new(ctx.node_seed());
    for (basis, direct) in [
        (
            "perlin",
            (|n, p| n.perlin2(p)) as fn(&euc_math::Noise, Vec2) -> f32,
        ),
        ("simplex", |n, p| n.simplex2(p)),
        ("value", |n, p| n.value2(p)),
    ] {
        let mut with_basis = params.to_vec();
        with_basis.push(("basis", t(basis)));
        let out = field(
            &noise_graph("terrain.noise@1", &with_basis),
            pin(1, "height"),
            REGION,
        );
        let expected = Field::from_fn(REGION, |x, z| {
            let p = Vec2::new((x as f64 / 32.0) as f32, (z as f64 / 32.0) as f32);
            5.0 + 50.0 * (direct(&noise, p) / 1.0)
        });
        assert!(out.same_bits(&expected), "{basis}");
    }
}

#[test]
fn noise_depends_on_world_position_not_on_the_resolution() {
    for (node_type, out) in [("terrain.noise@1", "height"), ("mask.noise@1", "mask")] {
        let graph = noise_graph(
            node_type,
            &[
                ("wavelength_m", f(40.0)),
                ("warp_m", f(6.0)),
                ("fractal", t("ridged")),
            ],
        );
        let coarse =
            try_field(&graph, pin(1, out), GridRect::new(-4, -4, 8, 8), 1.0).expect("runs");
        let fine =
            try_field(&graph, pin(1, out), GridRect::new(-8, -8, 16, 16), 0.5).expect("runs");
        for z in -4..4 {
            for x in -4..4 {
                assert_eq!(
                    coarse.at(x, z).to_bits(),
                    fine.at(2 * x, 2 * z).to_bits(),
                    "{node_type} ({x}, {z})"
                );
            }
        }
    }
}

#[test]
fn noise_stays_in_range_and_every_setting_changes_it() {
    let region = GridRect::new(0, 0, 48, 48);
    let base = [("wavelength_m", f(24.0))];
    let height = field(
        &noise_graph(
            "terrain.noise@1",
            &[
                ("wavelength_m", f(24.0)),
                ("amplitude_m", f(100.0)),
                ("offset_m", f(50.0)),
            ],
        ),
        pin(1, "height"),
        region,
    );
    let (low, high) = height
        .data()
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    assert!((-50.0..=150.0).contains(&low) && (-50.0..=150.0).contains(&high));
    assert!(high - low > 40.0, "noise is nearly flat: {low}..{high}");

    let mask = field(
        &noise_graph(
            "mask.noise@1",
            &[("wavelength_m", f(24.0)), ("contrast", f(4.0))],
        ),
        pin(1, "mask"),
        region,
    );
    assert!(mask.data().iter().all(|v| (0.0..=1.0).contains(v)));
    assert!(
        mask.data().contains(&0.0) && mask.data().contains(&1.0),
        "contrast 4 should saturate"
    );

    let reference = field(
        &noise_graph("terrain.noise@1", &base),
        pin(1, "height"),
        region,
    );
    let variants: [(&str, ParamValue); 9] = [
        ("basis", t("simplex")),
        ("basis", t("value")),
        ("fractal", t("ridged")),
        ("fractal", t("billow")),
        ("octaves", ParamValue::Int(2)),
        ("lacunarity", f(3.0)),
        ("gain", f(0.25)),
        ("warp_m", f(10.0)),
        ("amplitude_m", f(10.0)),
    ];
    let mut seen = vec![reference.content_hash()];
    for (name, value) in variants {
        let out = field(
            &noise_graph("terrain.noise@1", &[base[0].clone(), (name, value.clone())]),
            pin(1, "height"),
            region,
        );
        assert!(
            !seen.contains(&out.content_hash()),
            "{name} = {value:?} changed nothing new"
        );
        seen.push(out.content_hash());
    }
    // No warp is exactly no warp, whatever the warp's wavelength.
    let unwarped = field(
        &noise_graph(
            "terrain.noise@1",
            &[base[0].clone(), ("warp_wavelength_m", f(7.0))],
        ),
        pin(1, "height"),
        region,
    );
    assert!(unwarped.same_bits(&reference));
    // Another stable id is another field.
    let mut other = noise_graph("terrain.noise@1", &base);
    other.nodes[0].stable_id = NodeStableId(2);
    assert!(!field(&other, pin(2, "height"), region).same_bits(&reference));
}

#[test]
fn noise_refuses_an_unknown_basis_or_fractal() {
    for (name, value) in [("basis", "worley"), ("fractal", "swiss")] {
        let result = try_field(
            &noise_graph("terrain.noise@1", &[(name, t(value))]),
            pin(1, "height"),
            REGION,
            1.0,
        );
        assert!(
            matches!(&result, Err(ProcError::Param { name: found, reason }) if found == name && reason.contains(value)),
            "{result:?}"
        );
    }
}

/// Pinned output: a change to these hashes is a change to every world built on these nodes,
/// and needs a person's approval and a version bump of the node.
#[test]
fn noise_output_is_pinned() {
    let region = GridRect::new(-32, -32, 64, 64);
    let hex = |field: &Field| {
        field
            .content_hash()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let terrain = field(
        &noise_graph(
            "terrain.noise@1",
            &[
                ("wavelength_m", f(48.0)),
                ("warp_m", f(12.0)),
                ("warp_wavelength_m", f(96.0)),
            ],
        ),
        pin(1, "height"),
        region,
    );
    let mask = field(
        &noise_graph(
            "mask.noise@1",
            &[
                ("wavelength_m", f(48.0)),
                ("basis", t("simplex")),
                ("fractal", t("ridged")),
            ],
        ),
        pin(1, "mask"),
        region,
    );
    assert_eq!(
        (hex(&terrain).as_str(), hex(&mask).as_str()),
        (
            "5e28c6b48c6f947b92b3560a3b8eb1579c107ae817faba3d058e606c6249e2af",
            "89a3f125d927823355e02d263c015dcb9c7460c795fb6f7e0f82a7a0bdfbe9e4"
        )
    );
}

// ---------- constants, remaps, blends, terraces ----------

fn constant(id: u64, value: f64) -> NodeInstance {
    node(id, "terrain.constant@1", &[("value_m", f(value))])
}

fn mask_constant(id: u64, value: f64) -> NodeInstance {
    node(id, "mask.constant@1", &[("value", f(value))])
}

fn all(field: &Field, value: f32) -> bool {
    field.rect() == REGION && field.data().iter().all(|v| close(*v, value))
}

#[test]
fn constants_fill_the_region() {
    assert!(all(
        &field(
            &graph(vec![constant(1, -12.5)], vec![]),
            pin(1, "height"),
            REGION
        ),
        -12.5
    ));
    assert!(all(
        &field(
            &graph(vec![mask_constant(1, 0.25)], vec![]),
            pin(1, "mask"),
            REGION
        ),
        0.25
    ));
}

fn remapped(node_type: &str, input: f64, params: &[(&str, ParamValue)]) -> Result<f32, ProcError> {
    let desc_in_mask = node_type == "mask.remap@1" || node_type == "terrain.from_mask@1";
    let source = if desc_in_mask {
        mask_constant(1, input)
    } else {
        constant(1, input)
    };
    let (in_pin, out_pin) = (
        if desc_in_mask { "mask" } else { "height" },
        if node_type.starts_with("mask") {
            "mask"
        } else {
            "height"
        },
    );
    let graph = graph(
        vec![source, node(2, node_type, params)],
        vec![edge((1, in_pin), (2, in_pin))],
    );
    try_field(&graph, pin(2, out_pin), GridRect::new(0, 0, 1, 1), 1.0).map(|field| field.at(0, 0))
}

#[test]
fn remap_maps_ranges_clamps_and_shapes() {
    let range = [
        ("in_min", f(10.0)),
        ("in_max", f(30.0)),
        ("out_min", f(100.0)),
        ("out_max", f(200.0)),
    ];
    let with = |extra: &[(&'static str, ParamValue)]| [&range[..], extra].concat();
    let remap = |input: f64, extra: &[(&'static str, ParamValue)]| {
        remapped("terrain.remap@1", input, &with(extra)).expect("runs")
    };
    assert!(close(remap(10.0, &[]), 100.0));
    assert!(close(remap(15.0, &[]), 125.0));
    assert!(close(remap(30.0, &[]), 200.0));
    // Clamped by default; a straight line when not.
    assert!(close(remap(50.0, &[]), 200.0));
    assert!(close(remap(0.0, &[]), 100.0));
    assert!(close(
        remap(50.0, &[("clamp", ParamValue::Bool(false))]),
        300.0
    ));
    assert!(close(
        remap(0.0, &[("clamp", ParamValue::Bool(false))]),
        50.0
    ));
    // Curves keep the ends and the middle and bend the quarters.
    for curve in ["smoothstep", "smootherstep"] {
        let shaped = |input: f64| remap(input, &[("curve", t(curve))]);
        assert!(
            close(shaped(10.0), 100.0) && close(shaped(20.0), 150.0) && close(shaped(30.0), 200.0),
            "{curve}"
        );
        assert!(shaped(15.0) < 125.0 && shaped(25.0) > 175.0, "{curve}");
    }
    assert!(close(
        remap(15.0, &[("curve", t("smoothstep"))]),
        100.0 + 100.0 * (0.25 * 0.25 * (3.0 - 0.5))
    ));
    // A curve needs clamp; an unknown curve is refused.
    assert!(matches!(
        remapped("terrain.remap@1", 0.0, &with(&[("curve", t("smoothstep")), ("clamp", ParamValue::Bool(false))])),
        Err(ProcError::Param { name, .. }) if name == "curve"
    ));
    assert!(remapped("terrain.remap@1", 0.0, &with(&[("curve", t("cubic"))])).is_err());
    // Equal ends are a step at that value.
    let step = [
        ("in_min", f(5.0)),
        ("in_max", f(5.0)),
        ("out_min", f(0.0)),
        ("out_max", f(1.0)),
    ];
    assert_eq!(remapped("terrain.remap@1", 4.999, &step), Ok(0.0));
    assert_eq!(remapped("terrain.remap@1", 5.0, &step), Ok(1.0));
    // An inverted output range inverts.
    let invert = [("out_min", f(1.0)), ("out_max", f(0.0))];
    assert!(close(
        remapped("mask.remap@1", 0.25, &invert).expect("runs"),
        0.75
    ));
}

#[test]
fn the_remap_family_converts_between_heights_and_masks() {
    // Defaults: 0..100 m is 0..1, and back.
    assert!(close(
        remapped("mask.from_height@1", 25.0, &[]).expect("runs"),
        0.25
    ));
    assert!(close(
        remapped("mask.from_height@1", 250.0, &[]).expect("runs"),
        1.0
    ));
    assert!(close(
        remapped("terrain.from_mask@1", 0.5, &[]).expect("runs"),
        50.0
    ));
    assert!(close(
        remapped("mask.remap@1", 0.5, &[]).expect("runs"),
        0.5
    ));
    assert!(close(
        remapped("terrain.remap@1", 42.0, &[]).expect("runs"),
        42.0
    ));
}

fn blended(mode: &str, a: f64, b: f64, amount: f64, mask: Option<f64>) -> f32 {
    let mut nodes = vec![
        constant(1, a),
        constant(2, b),
        node(
            3,
            "terrain.blend@1",
            &[("mode", t(mode)), ("amount", f(amount))],
        ),
    ];
    let mut edges = vec![edge((1, "height"), (3, "a")), edge((2, "height"), (3, "b"))];
    if let Some(mask) = mask {
        nodes.push(mask_constant(4, mask));
        edges.push(edge((4, "mask"), (3, "mask")));
    }
    field(
        &graph(nodes, edges),
        pin(3, "height"),
        GridRect::new(0, 0, 1, 1),
    )
    .at(0, 0)
}

#[test]
fn blend_combines_by_mode_amount_and_mask() {
    for (mode, expected) in [
        ("lerp", 3.0),
        ("add", 11.0),
        ("subtract", 5.0),
        ("multiply", 24.0),
        ("min", 3.0),
        ("max", 8.0),
    ] {
        assert!(
            close(blended(mode, 8.0, 3.0, 1.0, None), expected),
            "{mode}"
        );
        // No amount, or a mask of zero, leaves `a`.
        assert!(close(blended(mode, 8.0, 3.0, 0.0, None), 8.0), "{mode}");
        assert!(
            close(blended(mode, 8.0, 3.0, 1.0, Some(0.0)), 8.0),
            "{mode}"
        );
        // Half way by amount, by mask, and a quarter by both.
        let half = 8.0 + (expected - 8.0) * 0.5;
        assert!(close(blended(mode, 8.0, 3.0, 0.5, None), half), "{mode}");
        assert!(
            close(blended(mode, 8.0, 3.0, 1.0, Some(0.5)), half),
            "{mode}"
        );
        assert!(
            close(
                blended(mode, 8.0, 3.0, 0.5, Some(0.5)),
                8.0 + (expected - 8.0) * 0.25
            ),
            "{mode}"
        );
    }
    // Masks blend the same way.
    let masks = graph(
        vec![
            mask_constant(1, 0.8),
            mask_constant(2, 0.5),
            node(3, "mask.blend@1", &[("mode", t("multiply"))]),
        ],
        vec![edge((1, "mask"), (3, "a")), edge((2, "mask"), (3, "b"))],
    );
    assert!(all(&field(&masks, pin(3, "mask"), REGION), 0.4));
    let unknown = graph(
        vec![
            constant(1, 1.0),
            constant(2, 1.0),
            node(3, "terrain.blend@1", &[("mode", t("screen"))]),
        ],
        vec![edge((1, "height"), (3, "a")), edge((2, "height"), (3, "b"))],
    );
    assert!(try_field(&unknown, pin(3, "height"), REGION, 1.0).is_err());
}

fn terraced(height: f64, params: &[(&str, ParamValue)]) -> f32 {
    let graph = graph(
        vec![constant(1, height), node(2, "terrain.terrace@1", params)],
        vec![edge((1, "height"), (2, "height"))],
    );
    field(&graph, pin(2, "height"), GridRect::new(0, 0, 1, 1)).at(0, 0)
}

#[test]
fn terrace_steps_heights() {
    let hard = [("step_m", f(10.0)), ("sharpness", f(1.0))];
    assert!(close(terraced(37.0, &hard), 30.0));
    assert!(close(terraced(-3.0, &hard), -10.0));
    assert!(close(terraced(40.0, &hard), 40.0));
    // No sharpness leaves the terrain alone.
    let soft = [("step_m", f(10.0)), ("sharpness", f(0.0))];
    assert!(close(terraced(37.0, &soft), 37.0) && close(terraced(-3.0, &soft), -3.0));
    // Half flat: the first half of a step stays on the floor, the rest rises to the next.
    let half = [("step_m", f(10.0)), ("sharpness", f(0.5))];
    assert!(close(terraced(33.0, &half), 30.0));
    assert!(close(terraced(35.0, &half), 30.0));
    assert!(close(terraced(37.0, &half), 34.0));
    assert!(close(terraced(39.999, &half), 39.998));
    // The offset moves the floors.
    assert!(close(
        terraced(
            37.0,
            &[
                ("step_m", f(10.0)),
                ("sharpness", f(1.0)),
                ("offset_m", f(5.0))
            ]
        ),
        35.0
    ));
    // Terraces never rise above the terrain they cut or drop a whole step below it.
    for h in [-25.5, 0.0, 3.3, 99.9] {
        let out = terraced(h, &[("step_m", f(7.0))]);
        assert!(
            out <= h as f32 + 1.0e-3 && out > h as f32 - 7.0,
            "{h} became {out}"
        );
    }
}

// ---------- slope, curvature, distance ----------

fn shape(kind: &str, a: f64, b: f64) -> NodeInstance {
    node(
        1,
        "test.shape@1",
        &[("kind", t(kind)), ("a", f(a)), ("b", f(b))],
    )
}

fn slope_of(
    a: f64,
    b: f64,
    params: &[(&str, ParamValue)],
    resolution_m: f32,
) -> Result<Arc<Field>, ProcError> {
    let graph = graph(
        vec![shape("plane", a, b), node(2, "mask.slope@1", params)],
        vec![edge((1, "height"), (2, "height"))],
    );
    try_field(
        &graph,
        pin(2, "mask"),
        GridRect::new(-5, -5, 10, 10),
        resolution_m,
    )
}

#[test]
fn slope_measures_the_angle_of_a_plane() {
    let tan30 = 30.0f64.to_radians().tan();
    let band = [("min_deg", f(20.0)), ("max_deg", f(40.0))];
    // 30° is half way from 20° to 40°, whichever way the plane tilts, at any resolution.
    for (a, b) in [(tan30, 0.0), (0.0, -tan30), (tan30 * 0.6, tan30 * 0.8)] {
        for resolution_m in [1.0, 0.5, 4.0] {
            let mask = slope_of(a, b, &band, resolution_m).expect("runs");
            assert!(
                mask.data().iter().all(|v| (v - 0.5).abs() < 2.0e-3),
                "({a}, {b}) at {resolution_m} m: {:?}",
                mask.data()[0]
            );
        }
    }
    // Flat is 0, a cliff is 1, and the ends of the band are 0 and 1.
    assert!(slope_of(0.0, 0.0, &band, 1.0)
        .expect("runs")
        .data()
        .iter()
        .all(|v| *v == 0.0));
    assert!(slope_of(50.0, 0.0, &band, 1.0)
        .expect("runs")
        .data()
        .iter()
        .all(|v| *v == 1.0));
    assert!(slope_of(10.0f64.to_radians().tan(), 0.0, &band, 1.0)
        .expect("runs")
        .data()
        .iter()
        .all(|v| *v == 0.0));
    // Equal angles are a step.
    let step = [("min_deg", f(25.0)), ("max_deg", f(25.0))];
    assert!(slope_of(tan30, 0.0, &step, 1.0)
        .expect("runs")
        .data()
        .iter()
        .all(|v| *v == 1.0));
    assert!(slope_of(0.3, 0.0, &step, 1.0)
        .expect("runs")
        .data()
        .iter()
        .all(|v| *v == 0.0));
    assert!(matches!(
        slope_of(0.0, 0.0, &[("min_deg", f(40.0)), ("max_deg", f(20.0))], 1.0),
        Err(ProcError::Param { name, .. }) if name == "max_deg"
    ));
}

fn curvature_of(
    kind: &str,
    a: f64,
    params: &[(&str, ParamValue)],
    resolution_m: f32,
) -> Arc<Field> {
    let graph = graph(
        vec![shape(kind, a, 0.3), node(2, "mask.curvature@1", params)],
        vec![edge((1, "height"), (2, "height"))],
    );
    try_field(
        &graph,
        pin(2, "mask"),
        GridRect::new(-5, -5, 10, 10),
        resolution_m,
    )
    .expect("runs")
}

#[test]
fn curvature_tells_hollows_from_crests() {
    // A bowl a·(x² + z²) has a Laplacian of 4a everywhere; with a = 0.01 and scale 10, 0.4.
    let scale = ("scale_m", f(10.0));
    for resolution_m in [1.0, 0.5] {
        let concave = curvature_of(
            "bowl",
            0.01,
            &[("mode", t("concave")), scale.clone()],
            resolution_m,
        );
        assert!(
            concave.data().iter().all(|v| (v - 0.4).abs() < 5.0e-3),
            "{}",
            concave.data()[0]
        );
        let convex = curvature_of(
            "bowl",
            0.01,
            &[("mode", t("convex")), scale.clone()],
            resolution_m,
        );
        assert!(convex.data().iter().all(|v| *v == 0.0));
        let signed = curvature_of(
            "bowl",
            0.01,
            &[("mode", t("signed")), scale.clone()],
            resolution_m,
        );
        assert!(signed.data().iter().all(|v| (v - 0.3).abs() < 5.0e-3));
    }
    // A dome is the other way round, and saturates.
    let dome = curvature_of("bowl", -0.1, &[("mode", t("convex")), scale.clone()], 1.0);
    assert!(dome.data().iter().all(|v| *v == 1.0));
    assert!(
        curvature_of("bowl", -0.1, &[("mode", t("signed")), scale.clone()], 1.0)
            .data()
            .iter()
            .all(|v| *v == 1.0)
    );
    // A tilted plane has no curvature.
    for (mode, flat) in [("convex", 0.0), ("concave", 0.0), ("signed", 0.5)] {
        let plane = curvature_of("plane", 0.7, &[("mode", t(mode)), scale.clone()], 1.0);
        assert!(
            plane.data().iter().all(|v| (v - flat).abs() < 1.0e-3),
            "{mode}"
        );
    }
}

fn distance_graph(points: &[f64], params: &[(&str, ParamValue)]) -> ProcGraph {
    let points = ParamValue::List(points.iter().map(|v| f(*v)).collect());
    graph(
        vec![
            node(1, "test.dots@1", &[("points", points)]),
            node(2, "mask.distance@1", params),
        ],
        vec![edge((1, "mask"), (2, "mask"))],
    )
}

#[test]
fn distance_falls_off_with_the_exact_distance_to_the_nearest_set_sample() {
    let points = [2.0, 1.0, -7.0, 6.0, 30.0, 30.0];
    let params = [("max_distance_m", f(6.0))];
    for resolution_m in [1.0f32, 0.5] {
        let scale = (1.0 / resolution_m) as i64;
        let region = GridRect::new(
            -12 * scale,
            -8 * scale,
            24 * scale as u32,
            18 * scale as u32,
        );
        let out = try_field(
            &distance_graph(&points, &params),
            pin(2, "mask"),
            region,
            resolution_m,
        )
        .expect("runs");
        let expected = Field::from_fn(region, |x, z| {
            let [wx, wz] = GridRect::world(x, z, resolution_m);
            let nearest = points
                .chunks(2)
                .map(|p| ((wx - p[0]).powi(2) + (wz - p[1]).powi(2)).sqrt())
                .fold(f64::INFINITY, f64::min);
            1.0 - (nearest as f32).min(6.0) / 6.0
        });
        for (got, want) in out.data().iter().zip(expected.data()) {
            assert!(
                (got - want).abs() < 1.0e-5,
                "{got} vs {want} at {resolution_m} m"
            );
        }
        // 1 on the set samples, 0 beyond the reach, strictly between in between.
        assert_eq!(out.at(2 * scale, scale), 1.0);
        assert_eq!(out.at(11 * scale, -8 * scale), 0.0);
        assert!(out.at(3 * scale, scale) < 1.0 && out.at(3 * scale, scale) > 0.5);
    }
}

#[test]
fn distance_inverts_handles_an_empty_mask_and_limits_its_reach() {
    let region = GridRect::new(-4, -4, 12, 12);
    let near = field(
        &distance_graph(&[2.0, 1.0], &[("max_distance_m", f(4.0))]),
        pin(2, "mask"),
        region,
    );
    let far = field(
        &distance_graph(
            &[2.0, 1.0],
            &[
                ("max_distance_m", f(4.0)),
                ("invert", ParamValue::Bool(true)),
            ],
        ),
        pin(2, "mask"),
        region,
    );
    for (a, b) in near.data().iter().zip(far.data()) {
        assert!(close(a + b, 1.0));
    }
    // Nothing set: nothing is near.
    let empty = field(
        &distance_graph(&[], &[("max_distance_m", f(4.0))]),
        pin(2, "mask"),
        region,
    );
    assert!(empty.data().iter().all(|v| *v == 0.0));
    // The threshold decides what is set.
    let none = field(
        &distance_graph(
            &[2.0, 1.0],
            &[("max_distance_m", f(4.0)), ("threshold", f(1.5))],
        ),
        pin(2, "mask"),
        region,
    );
    assert!(none.data().iter().all(|v| *v == 0.0));
    let every = field(
        &distance_graph(
            &[2.0, 1.0],
            &[("max_distance_m", f(4.0)), ("threshold", f(0.0))],
        ),
        pin(2, "mask"),
        region,
    );
    assert!(every.data().iter().all(|v| *v == 1.0));
    // A reach of more than 2048 samples is refused with the reason.
    let wide = try_field(
        &distance_graph(&[], &[("max_distance_m", f(300.0))]),
        pin(2, "mask"),
        GridRect::new(0, 0, 2, 2),
        0.125,
    );
    assert!(
        matches!(&wide, Err(ProcError::Param { name, .. }) if name == "max_distance_m"),
        "{wide:?}"
    );
}
