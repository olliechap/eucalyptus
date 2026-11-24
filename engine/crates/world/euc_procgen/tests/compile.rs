//! PROC-02: the graph compiler.

mod toys;

use euc_math::{Rng, StreamId};
use euc_procgen::{
    compile, diagnose, CompileOptions, CompiledGraph, EdgeId, ExposedParam, GraphMode,
    NodeStableId, ParamValue, Params, PinType, ProcError, ProcGraph,
};
use toys::{edge, node, node_with, pin, registry, ty};

fn options() -> CompileOptions {
    CompileOptions::default()
}

fn ids(compiled: &CompiledGraph) -> Vec<u64> {
    compiled.nodes().iter().map(|node| node.id.0).collect()
}

/// height(1) → blur(2) → slope(3); height(4) → blend(5).b; blur(2) → blend(5).a;
/// slope(3) → blend(5).mask.
fn diamond() -> ProcGraph {
    ProcGraph {
        nodes: vec![
            node(5, "t.blend@1"),
            node(3, "t.slope@1"),
            node(4, "t.height@1"),
            node_with(
                2,
                "t.blur@1",
                Params::new().with("radius_m", ParamValue::Float(10.0)),
            ),
            node(1, "t.height@1"),
        ],
        edges: vec![
            edge((1, "height"), (2, "height")),
            edge((2, "height"), (3, "height")),
            edge((2, "height"), (5, "a")),
            edge((4, "height"), (5, "b")),
            edge((3, "mask"), (5, "mask")),
        ],
        ..ProcGraph::default()
    }
}

#[test]
fn nodes_come_out_sources_first_with_ties_by_stable_id() {
    let graph = diamond();
    let compiled = compile(&graph, &registry(), &options()).expect("compiles");
    assert_eq!(ids(&compiled), [1, 2, 3, 4, 5]);
    for (at, node) in compiled.nodes().iter().enumerate() {
        assert_eq!(compiled.index_of(node.id), Some(at));
        for source in node.inputs.iter().flatten() {
            assert!(source.node < at, "node {} reads a later node", node.id);
        }
    }
    let blend = compiled.node(NodeStableId(5)).expect("blend");
    // a, b, mask connected; the optional `amount` left open.
    assert_eq!(
        blend
            .inputs
            .iter()
            .map(|s| s.map(|s| s.node))
            .collect::<Vec<_>>(),
        [Some(1), Some(3), Some(2), None]
    );
    assert_eq!(compiled.graph_hash(), graph.content_hash());
    assert_eq!(compiled.mode(), GraphMode::OfflineOnly);

    // The order and the keys do not depend on how the file lists nodes and edges.
    let mut shuffled = graph.clone();
    shuffled.nodes.rotate_left(2);
    shuffled.edges.reverse();
    let again = compile(&shuffled, &registry(), &options()).expect("compiles");
    assert_eq!(again, compiled);
}

#[test]
fn parameters_resolve_to_defaults_graph_values_and_exposed_values() {
    let mut graph = diamond();
    graph.params.push(ExposedParam {
        name: "rough".into(),
        default: ParamValue::Float(0.25),
        range: Some((0.0, 1.0)),
        unit: String::new(),
    });
    graph.nodes[4].params = Params::new()
        .with("frequency", ParamValue::Exposed("rough".into()))
        // A whole number for a number parameter is stored as a number.
        .with("octaves", ParamValue::Int(6))
        .with(
            "stops",
            ParamValue::List(vec![
                ParamValue::Exposed("rough".into()),
                ParamValue::Int(2),
            ]),
        );
    graph.nodes[3].params = Params::new().with("radius_m", ParamValue::Int(3));

    let compiled = compile(&graph, &registry(), &options()).expect("compiles");
    let height = &compiled.node(NodeStableId(1)).expect("node").params;
    assert_eq!(height.get("frequency"), Some(&ParamValue::Float(0.25)));
    assert_eq!(height.get("octaves"), Some(&ParamValue::Int(6)));
    assert_eq!(height.get("label"), Some(&ParamValue::Text(String::new())));
    assert_eq!(height.get("ridged"), Some(&ParamValue::Bool(false)));
    assert_eq!(
        height.get("stops"),
        Some(&ParamValue::List(vec![
            ParamValue::Float(0.25),
            ParamValue::Int(2)
        ]))
    );
    let blur = &compiled.node(NodeStableId(2)).expect("node").params;
    assert_eq!(blur.get("radius_m"), Some(&ParamValue::Float(3.0)));

    // A run may set an exposed parameter.
    let set = CompileOptions {
        exposed: Params::new().with("rough", ParamValue::Int(1)),
        ..options()
    };
    let compiled = compile(&graph, &registry(), &set).expect("compiles");
    let height = &compiled.node(NodeStableId(1)).expect("node").params;
    assert_eq!(height.get("frequency"), Some(&ParamValue::Float(1.0)));
}

#[test]
fn parameter_errors_name_the_node_and_parameter() {
    let cases: Vec<(&str, ParamValue)> = vec![
        ("octaves", ParamValue::Float(2.0)), // a number is not a whole number
        ("octaves", ParamValue::Int(9)),     // out of range
        ("frequency", ParamValue::Text("x".into())),
        ("frequency", ParamValue::Float(f64::NAN)),
        ("frequency", ParamValue::Float(f64::INFINITY)),
        ("ridged", ParamValue::Int(1)),
        ("stops", ParamValue::Float(1.0)),
        ("octave", ParamValue::Int(2)), // not declared
        ("frequency", ParamValue::Exposed("gone".into())),
    ];
    for (name, value) in cases {
        let mut graph = diamond();
        graph.nodes[4].params = Params::new().with(name, value.clone());
        // `check` would refuse the unknown exposed name first; the compiler must cope with a
        // graph that skipped it only through `compile` itself, so both orders are errors.
        let result = compile(&graph, &registry(), &options());
        match (&result, &value) {
            (Err(ProcError::Param { name: found, .. }), ParamValue::Exposed(_)) => {
                assert_eq!(found, name)
            }
            (
                Err(ProcError::NodeParam {
                    node, name: found, ..
                }),
                _,
            ) => {
                assert_eq!((*node, found.as_str()), (NodeStableId(1), name));
            }
            other => panic!("{name} = {value:?}: {other:?}"),
        }
    }

    // Options: an exposed value of the wrong kind, out of range, or for no parameter.
    let mut graph = diamond();
    graph.params.push(ExposedParam {
        name: "rough".into(),
        default: ParamValue::Float(0.25),
        range: Some((0.0, 1.0)),
        unit: String::new(),
    });
    for (name, value) in [
        ("rough", ParamValue::Text("x".into())),
        ("rough", ParamValue::Float(1.5)),
        ("smooth", ParamValue::Float(0.5)),
    ] {
        let set = CompileOptions {
            exposed: Params::new().with(name, value),
            ..options()
        };
        assert!(
            matches!(compile(&graph, &registry(), &set), Err(ProcError::Param { name: found, .. }) if found == name),
            "{name}"
        );
    }
}

#[test]
fn edge_errors_name_the_edge() {
    let registry = registry();
    // A mask into a height input.
    let mut graph = diamond();
    graph.edges[3] = edge((3, "mask"), (5, "b"));
    assert_eq!(
        compile(&graph, &registry, &options()),
        Err(ProcError::PinType {
            edge: EdgeId(3),
            expected: PinType::Heightfield,
            found: PinType::Mask
        })
    );

    // Pins that do not exist, and an input used as a source.
    let mut graph = diamond();
    graph.edges[0] = edge((1, "heights"), (2, "height"));
    assert_eq!(
        compile(&graph, &registry, &options()),
        Err(ProcError::UnknownPin {
            edge: EdgeId(0),
            pin: pin(1, "heights"),
            output: true
        })
    );
    let mut graph = diamond();
    graph.edges[0] = edge((1, "height"), (2, "in"));
    assert_eq!(
        compile(&graph, &registry, &options()),
        Err(ProcError::UnknownPin {
            edge: EdgeId(0),
            pin: pin(2, "in"),
            output: false
        })
    );
    let mut graph = diamond();
    graph.edges.push(edge((5, "a"), (3, "height")));
    assert!(matches!(
        compile(&graph, &registry, &options()),
        Err(ProcError::UnknownPin {
            edge: EdgeId(5),
            output: true,
            ..
        })
    ));

    // Two sources for one input.
    let mut graph = diamond();
    graph.edges.push(edge((4, "height"), (5, "a")));
    assert_eq!(
        compile(&graph, &registry, &options()),
        Err(ProcError::InputTaken {
            edge: EdgeId(5),
            pin: pin(5, "a")
        })
    );
}

#[test]
fn a_required_input_must_be_connected_and_an_optional_one_need_not() {
    let mut graph = diamond();
    graph.edges.remove(3); // blend.b
    assert_eq!(
        compile(&graph, &registry(), &options()),
        Err(ProcError::MissingInput {
            node: NodeStableId(5),
            pin: "b".into()
        })
    );
    let mut graph = diamond();
    graph.edges.remove(4); // blend.mask is optional
    let compiled = compile(&graph, &registry(), &options()).expect("compiles");
    assert_eq!(
        compiled.node(NodeStableId(5)).expect("blend").inputs[2],
        None
    );
}

#[test]
fn an_unregistered_node_type_is_reported() {
    let mut graph = diamond();
    graph.nodes[1] = node(3, "t.slope@2");
    assert_eq!(
        compile(&graph, &registry(), &options()),
        Err(ProcError::UnknownNode(ty("t.slope@2")))
    );
}

#[test]
fn a_cycle_is_reported_with_its_nodes() {
    let registry = registry();
    // A node wired to itself.
    let graph = ProcGraph {
        nodes: vec![node(7, "t.blur@1")],
        edges: vec![edge((7, "height"), (7, "height"))],
        ..ProcGraph::default()
    };
    assert_eq!(
        compile(&graph, &registry, &options()),
        Err(ProcError::Cycle {
            nodes: vec![NodeStableId(7)]
        })
    );

    // 1 → 9 → 4 → 6 → 9, with 8 downstream of the loop: the loop is 4, 6, 9 in edge order.
    let graph = ProcGraph {
        nodes: vec![
            node(1, "t.height@1"),
            node(9, "t.blend@1"),
            node(4, "t.blur@1"),
            node(6, "t.blur@1"),
            node(8, "t.slope@1"),
        ],
        edges: vec![
            edge((1, "height"), (9, "a")),
            edge((9, "height"), (4, "height")),
            edge((4, "height"), (6, "height")),
            edge((6, "height"), (9, "b")),
            edge((6, "height"), (8, "height")),
        ],
        ..ProcGraph::default()
    };
    assert_eq!(
        compile(&graph, &registry, &options()),
        Err(ProcError::Cycle {
            nodes: vec![NodeStableId(4), NodeStableId(6), NodeStableId(9)]
        })
    );
}

#[test]
fn mode_checks() {
    let registry = registry();
    let mut graph = ProcGraph {
        nodes: vec![node(1, "t.height@1"), node(2, "t.erode@1")],
        edges: vec![edge((1, "height"), (2, "height"))],
        ..ProcGraph::default()
    };
    // Offline: any node may be used.
    let compiled = compile(&graph, &registry, &options()).expect("compiles offline");
    assert!(
        !compiled
            .node(NodeStableId(2))
            .expect("erode")
            .runtime_allowed
    );
    // An offline graph cannot be compiled for a running game.
    let runtime = CompileOptions {
        runtime: true,
        ..options()
    };
    assert_eq!(
        compile(&graph, &registry, &runtime),
        Err(ProcError::OfflineGraphAtRuntime)
    );
    // A graph marked for runtime may not hold an offline-only node, even in an offline compile.
    graph.mode = GraphMode::RuntimeAllowed;
    for opts in [options(), runtime.clone()] {
        assert_eq!(
            compile(&graph, &registry, &opts),
            Err(ProcError::OfflineNodeAtRuntime(ty("t.erode@1")))
        );
    }
    graph.nodes[1] = node(2, "t.blur@1");
    assert!(compile(&graph, &registry, &runtime).is_ok());
}

#[test]
fn halos_round_up_to_samples_and_propagate_upstream() {
    // At 2 m: blur(10 m) = 5 samples, slope = 1 sample, blend = 0.
    let opts = CompileOptions {
        resolution_m: 2.0,
        ..options()
    };
    let compiled = compile(&diamond(), &registry(), &opts).expect("compiles");
    let halos: Vec<u32> = compiled.nodes().iter().map(|node| node.halo).collect();
    assert_eq!(halos, [0, 5, 1, 0, 0]);
    assert_eq!(compiled.resolution_m(), 2.0);

    // For the blend's output: the blend and what it reads need no margin, but the slope it
    // reads has a halo of 1, so the blur must cover 1 more sample and the blur's source 6.
    assert_eq!(
        compiled.margins(&[pin(5, "height")]).expect("margins"),
        [Some(6), Some(1), Some(0), Some(0), Some(0)]
    );
    // For the blur's output alone its source needs the blur's own halo and no more.
    assert_eq!(
        compiled.margins(&[pin(2, "height")]).expect("margins"),
        [Some(5), Some(0), None, None, None]
    );
    // For the slope's output alone the same holds, and the second height node and the blend
    // are not needed.
    assert_eq!(
        compiled.margins(&[pin(3, "mask")]).expect("margins"),
        [Some(6), Some(1), Some(0), None, None]
    );
    // Two outputs: each node takes the larger need.
    assert_eq!(
        compiled
            .margins(&[pin(3, "mask"), pin(4, "height")])
            .expect("margins"),
        [Some(6), Some(1), Some(0), Some(0), None]
    );
    assert!(compiled.margins(&[pin(3, "height")]).is_err());
    assert!(compiled.margins(&[pin(77, "height")]).is_err());

    // 10 m at 3 m rounds up to 4 samples; a fractional metre still costs a whole sample.
    let coarse = CompileOptions {
        resolution_m: 3.0,
        ..options()
    };
    let compiled = compile(&diamond(), &registry(), &coarse).expect("compiles");
    assert_eq!(compiled.node(NodeStableId(2)).expect("blur").halo, 4);

    // A chain adds up: three blurs of 4 m and a slope at 1 m need 13 samples at the source.
    let chain = ProcGraph {
        nodes: vec![
            node(1, "t.height@1"),
            node(2, "t.blur@1"),
            node(3, "t.blur@1"),
            node(4, "t.blur@1"),
            node(5, "t.slope@1"),
        ],
        edges: (1..5)
            .map(|n| edge((n, "height"), (n + 1, "height")))
            .collect(),
        ..ProcGraph::default()
    };
    let compiled = compile(&chain, &registry(), &options()).expect("compiles");
    assert_eq!(
        compiled.margins(&[pin(5, "mask")]).expect("margins"),
        [Some(13), Some(9), Some(5), Some(1), Some(0)]
    );
}

#[test]
fn a_bad_halo_or_resolution_is_refused() {
    let mut graph = diamond();
    graph.nodes[3].params = Params::new().with("radius_m", ParamValue::Float(1.0e9));
    assert!(matches!(
        compile(&graph, &registry(), &options()),
        Err(ProcError::NodeFailed { .. })
    ));
    for resolution_m in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let opts = CompileOptions {
            resolution_m,
            ..options()
        };
        assert!(
            matches!(
                compile(&diamond(), &registry(), &opts),
                Err(ProcError::BadResolution(_))
            ),
            "{resolution_m}"
        );
    }
}

#[test]
fn a_node_key_changes_with_what_the_node_depends_on_and_nothing_else() {
    let registry = registry();
    let base = compile(&diamond(), &registry, &options()).expect("compiles");
    let key =
        |compiled: &CompiledGraph, id: u64| compiled.node(NodeStableId(id)).expect("node").key;

    // A parameter of node 4 changes node 4 and its reader 5, and nothing else.
    let mut graph = diamond();
    graph.nodes[2].params = Params::new().with("octaves", ParamValue::Int(2));
    let changed = compile(&graph, &registry, &options()).expect("compiles");
    for id in [1, 2, 3] {
        assert_eq!(key(&changed, id), key(&base, id), "node {id}");
    }
    for id in [4, 5] {
        assert_ne!(key(&changed, id), key(&base, id), "node {id}");
    }

    // Writing a default out in full changes nothing.
    let mut graph = diamond();
    graph.nodes[2].params = Params::new().with("octaves", ParamValue::Int(4));
    let same = compile(&graph, &registry, &options()).expect("compiles");
    assert_eq!(same.nodes(), base.nodes());

    // An unrelated node, a moved node and the resolution change no key.
    let mut graph = diamond();
    graph.nodes.push(node(0, "t.const@1"));
    graph.layout.insert(NodeStableId(1), (5.0, 5.0));
    let coarse = CompileOptions {
        resolution_m: 8.0,
        ..options()
    };
    let more = compile(&graph, &registry, &coarse).expect("compiles");
    for id in 1..=5 {
        assert_eq!(key(&more, id), key(&base, id), "node {id}");
    }

    // Two nodes of one type with the same parameters still differ: the stable id seeds them.
    assert_ne!(key(&base, 1), key(&base, 4));
    // Which output a reader takes is part of its key.
    let erode = |pin_name: &str| {
        let graph = ProcGraph {
            nodes: vec![
                node(1, "t.height@1"),
                node(2, "t.erode@1"),
                node(3, "t.blend@1"),
            ],
            edges: vec![
                edge((1, "height"), (2, "height")),
                edge((1, "height"), (3, "a")),
                edge((2, "height"), (3, "b")),
                edge((2, pin_name), (3, "mask")),
            ],
            ..ProcGraph::default()
        };
        compile(&graph, &registry, &options())
    };
    assert!(erode("flow").is_ok());
    assert!(matches!(erode("height"), Err(ProcError::PinType { .. })));
    assert_eq!(format!("{}", key(&base, 1)).len(), 64);
}

#[test]
fn diagnose_lists_every_error_in_a_fixed_order() {
    let mut graph = diamond();
    graph.nodes[4].params = Params::new().with("octaves", ParamValue::Int(0)); // node 1
    graph.nodes[1] = node(3, "t.nothing@1");
    graph.edges[3] = edge((4, "height"), (5, "mask")); // wrong type, leaves b open
    graph.edges.push(edge((5, "height"), (2, "height"))); // second source and a cycle
    let errors = diagnose(&graph, &registry(), &options());
    let kinds: Vec<&str> = errors
        .iter()
        .map(|err| match err {
            ProcError::UnknownNode(_) => "unknown node",
            ProcError::NodeParam { .. } => "param",
            ProcError::PinType { .. } => "type",
            ProcError::InputTaken { .. } => "taken",
            ProcError::MissingInput { .. } => "missing",
            ProcError::Cycle { .. } => "cycle",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        ["unknown node", "param", "type", "taken", "missing", "cycle"]
    );
    assert_eq!(
        compile(&graph, &registry(), &options()),
        Err(errors[0].clone())
    );
    assert!(diagnose(&diamond(), &registry(), &options()).is_empty());

    // A structure error stops the rest: nothing else can be trusted.
    let mut graph = diamond();
    graph.nodes[0].stable_id = NodeStableId(1);
    assert_eq!(
        diagnose(&graph, &registry(), &options()),
        [ProcError::DuplicateNode(NodeStableId(1))]
    );
}

const TYPES: [&str; 7] = [
    "t.const@1",
    "t.height@1",
    "t.blur@1",
    "t.slope@1",
    "t.blend@1",
    "t.erode@1",
    "t.rivers@1",
];
const PINS: [&str; 8] = [
    "value", "height", "mask", "a", "b", "amount", "flow", "nope",
];

/// Random graphs wired with no regard for the rules. The compiler never panics, and a graph
/// it accepts is sound: ordered, typed, with every required input connected once.
#[test]
fn random_wiring_never_panics_and_accepted_graphs_are_sound() {
    let registry = registry();
    let mut rng = Rng::stream(0x70726f63, StreamId::from_name("random_wiring"));
    let (mut accepted, mut cycles, mut rejected) = (0, 0, 0);
    for round in 0..4000 {
        let count = 1 + rng.range_u32(0..7) as u64;
        let mut graph = ProcGraph::default();
        if rng.chance(0.3) {
            graph.mode = GraphMode::RuntimeAllowed;
        }
        for id in 0..count {
            let mut node_type = TYPES[rng.range_u32(0..TYPES.len() as u32) as usize];
            if rng.chance(0.02) {
                node_type = "t.unknown@1";
            }
            graph.nodes.push(node(id * 3 + 1, node_type));
        }
        if rng.chance(0.03) {
            graph.nodes[0].stable_id = graph.nodes[count as usize - 1].stable_id;
        }
        for _ in 0..rng.range_u32(0..(count as u32 * 2 + 1)) {
            let pick = |rng: &mut Rng| {
                graph.nodes[rng.range_u32(0..count as u32) as usize]
                    .stable_id
                    .0
            };
            let (mut from, to) = (pick(&mut rng), pick(&mut rng));
            if rng.chance(0.02) {
                from = 999;
            }
            let pin_name = |rng: &mut Rng| PINS[rng.range_u32(0..PINS.len() as u32) as usize];
            graph
                .edges
                .push(edge((from, pin_name(&mut rng)), (to, pin_name(&mut rng))));
        }
        let opts = CompileOptions {
            runtime: rng.chance(0.2),
            resolution_m: [1.0, 0.5, 7.0][rng.range_u32(0..3) as usize],
            ..options()
        };
        let errors = diagnose(&graph, &registry, &opts);
        let result = compile(&graph, &registry, &opts);
        assert_eq!(result.is_ok(), errors.is_empty(), "round {round}");
        match result {
            Err(err) => {
                assert_eq!(err, errors[0], "round {round}");
                cycles += usize::from(errors.iter().any(|e| matches!(e, ProcError::Cycle { .. })));
                rejected += 1;
            }
            Ok(compiled) => {
                accepted += 1;
                assert_sound(&graph, &compiled, round);
            }
        }
    }
    // The generator must reach all three outcomes, or the test checks nothing.
    assert!(
        accepted > 50 && cycles > 50 && rejected > 1000,
        "{accepted} {cycles} {rejected}"
    );
}

fn assert_sound(graph: &ProcGraph, compiled: &CompiledGraph, round: usize) {
    assert_eq!(compiled.nodes().len(), graph.nodes.len(), "round {round}");
    let mut edges_used = 0;
    for (at, node) in compiled.nodes().iter().enumerate() {
        assert_eq!(node.inputs.len(), node.desc.inputs.len());
        for (input, source) in node.desc.inputs.iter().zip(&node.inputs) {
            match source {
                Some(source) => {
                    assert!(source.node < at, "round {round}: not sources first");
                    let upstream = &compiled.nodes()[source.node];
                    assert_eq!(
                        upstream.desc.outputs[source.output].ty, input.ty,
                        "round {round}"
                    );
                    edges_used += 1;
                }
                None => assert!(!input.required, "round {round}: open required input"),
            }
        }
        for param in &node.desc.params {
            assert!(node.params.get(&param.name).is_some());
        }
        if graph.mode == GraphMode::RuntimeAllowed {
            assert!(node.runtime_allowed);
        }
    }
    assert_eq!(
        edges_used,
        graph.edges.len(),
        "round {round}: an edge was dropped"
    );
    let margins = compiled
        .margins(&[toys::pin(
            compiled.nodes().last().expect("a node").id.0,
            &compiled.nodes().last().expect("a node").desc.outputs[0].name,
        )])
        .expect("margins");
    assert_eq!(margins.len(), compiled.nodes().len());
}

/// A graph of `count` nodes that is valid by construction: a noise source, then blurs, slopes
/// and blends that read only earlier nodes.
fn valid_graph(count: u64, rng: &mut Rng) -> ProcGraph {
    let mut graph = ProcGraph::default();
    let mut heights: Vec<u64> = Vec::new();
    let mut masks: Vec<u64> = Vec::new();
    // Ids in a scrambled order, so the topological order is not the listing order.
    let id_of = |n: u64| 1 + (n * 7919) % (count * 4 + 1);
    for n in 0..count {
        let id = id_of(n);
        let pick = |from: &[u64], rng: &mut Rng| from[rng.range_u32(0..from.len() as u32) as usize];
        match if heights.is_empty() {
            0
        } else {
            rng.range_u32(0..5)
        } {
            0 => {
                graph.nodes.push(node(id, "t.height@1"));
                heights.push(id);
            }
            1 | 2 => {
                graph.nodes.push(node(id, "t.blur@1"));
                graph
                    .edges
                    .push(edge((pick(&heights, rng), "height"), (id, "height")));
                heights.push(id);
            }
            3 => {
                graph.nodes.push(node(id, "t.slope@1"));
                graph
                    .edges
                    .push(edge((pick(&heights, rng), "height"), (id, "height")));
                masks.push(id);
            }
            _ => {
                graph.nodes.push(node(id, "t.blend@1"));
                graph
                    .edges
                    .push(edge((pick(&heights, rng), "height"), (id, "a")));
                graph
                    .edges
                    .push(edge((pick(&heights, rng), "height"), (id, "b")));
                if !masks.is_empty() {
                    graph
                        .edges
                        .push(edge((pick(&masks, rng), "mask"), (id, "mask")));
                }
                heights.push(id);
            }
        }
    }
    graph
}

#[test]
fn random_valid_graphs_compile_and_a_planted_cycle_is_found() {
    let registry = registry();
    let mut rng = Rng::stream(0x70726f63, StreamId::from_name("valid_graphs"));
    for round in 0..300 {
        let count = 2 + u64::from(rng.range_u32(0..40));
        let mut graph = valid_graph(count, &mut rng);
        let compiled = compile(&graph, &registry, &options())
            .unwrap_or_else(|err| panic!("round {round}: {err}"));
        assert_sound(&graph, &compiled, round);

        // Wire the last height-producing node back into the first blur, if there is one whose
        // input can be re-pointed: that closes a loop whenever the blur is upstream of it.
        let Some(blur) = graph
            .nodes
            .iter()
            .find(|n| n.node_type == ty("t.blur@1"))
            .map(|n| n.stable_id)
        else {
            continue;
        };
        let at = graph
            .edges
            .iter()
            .position(|e| e.to.node == blur)
            .expect("the blur has a source");
        graph.edges[at].from = toys::pin(blur.0, "height");
        assert_eq!(
            compile(&graph, &registry, &options()),
            Err(ProcError::Cycle { nodes: vec![blur] }),
            "round {round}"
        );
    }
}

#[test]
fn the_bench_graph_compiles() {
    let mut rng = Rng::stream(1, StreamId::from_name("bench_compile"));
    let graph = valid_graph(500, &mut rng);
    let compiled = compile(&graph, &registry(), &options()).expect("compiles");
    assert_eq!(compiled.nodes().len(), 500);
}

/// The module spec's budget: compiling a 500-node graph takes 20 ms at most (hard limit 50).
/// Run it optimised: `cargo test --release -p euc_procgen --test compile -- --ignored --nocapture`.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_compile() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut rng = Rng::stream(1, StreamId::from_name("bench_compile"));
    let graph = valid_graph(500, &mut rng);
    let registry = registry();
    euc_verify_harness::bench::measure("euc_procgen::bench_compile", || {
        compile(&graph, &registry, &options()).map(|compiled| compiled.nodes().len())
    });
}
