//! PROC-02: the errors a graph gets, and the first of them, are the same however the file
//! lists its nodes, edges and exposed parameters.

mod toys;

use euc_math::{Rng, StreamId};
use euc_procgen::{
    compile, diagnose, CompileOptions, EdgeId, ExposedParam, GraphMode, NodeInstance, ParamValue,
    Params, ProcError, ProcGraph,
};
use toys::{edge, node, node_with, registry};

fn exposed(name: &str) -> ExposedParam {
    ExposedParam {
        name: name.into(),
        default: ParamValue::Float(0.5),
        range: Some((0.0, 1.0)),
        unit: String::new(),
    }
}

fn height(id: u64, octaves: i64) -> NodeInstance {
    node_with(
        id,
        "t.height@1",
        Params::new().with("octaves", ParamValue::Int(octaves)),
    )
}

/// A graph with at least two errors of every group but structure and the cycle, listed so
/// that neither the nodes nor the edges are in the order the errors come in.
fn everything_wrong() -> (ProcGraph, CompileOptions) {
    let graph = ProcGraph {
        mode: GraphMode::RuntimeAllowed,
        params: vec![exposed("b_gain"), exposed("a_gain")],
        nodes: vec![
            // Two inputs taken twice over, `b` open.
            node(12, "t.blend@1"),
            // Open input.
            node(11, "t.slope@1"),
            // 9 and 10 are a cycle, and 9's output is the wrong type for 10's input.
            node(10, "t.blur@1"),
            node(9, "t.slope@1"),
            // `a` taken, `b` fed the wrong type, an output and an input that do not exist.
            node(8, "t.blend@1"),
            // Offline-only, and its input is open.
            node(7, "t.erode@1"),
            // Offline-only with a halo too large.
            node_with(
                6,
                "t.erode@1",
                Params::new().with("reach_m", ParamValue::Float(1.0e12)),
            ),
            // A halo too large.
            node_with(
                5,
                "t.blur@1",
                Params::new().with("radius_m", ParamValue::Float(1.0e9)),
            ),
            node(4, "t.missing@2"),
            node(3, "t.nothing@1"),
            // Out of range, and a parameter the type does not declare.
            node_with(
                2,
                "t.height@1",
                Params::new()
                    .with("octaves", ParamValue::Int(9))
                    .with("zz", ParamValue::Int(1)),
            ),
            height(1, 0),
        ],
        edges: vec![
            edge((10, "height"), (9, "height")),
            edge((9, "mask"), (10, "height")),
            edge((6, "height"), (12, "a")),
            edge((5, "height"), (12, "a")),
            edge((2, "height"), (8, "a")),
            edge((1, "height"), (8, "a")),
            edge((9, "mask"), (8, "b")),
            edge((1, "nope"), (8, "mask")),
            edge((1, "height"), (8, "zzz")),
            edge((2, "height"), (6, "height")),
            edge((1, "height"), (5, "height")),
        ],
        ..ProcGraph::default()
    };
    let options = CompileOptions {
        exposed: Params::new()
            .with("b_gain", ParamValue::Text("loud".into()))
            .with("a_gain", ParamValue::Float(7.0))
            .with("c_none", ParamValue::Float(0.1)),
        ..CompileOptions::default()
    };
    (graph, options)
}

/// The group an error is reported in (`diagnose`'s list), or 0 for a structure error.
fn group(error: &ProcError) -> u32 {
    match error {
        ProcError::BadResolution(_) | ProcError::Param { .. } => 1,
        ProcError::UnknownNode(_) => 2,
        ProcError::NodeParam { .. } => 3,
        ProcError::NodeFailed { .. } => 4,
        ProcError::UnknownPin { .. } | ProcError::PinType { .. } | ProcError::InputTaken { .. } => {
            5
        }
        ProcError::MissingInput { .. } => 6,
        ProcError::OfflineGraphAtRuntime | ProcError::OfflineNodeAtRuntime(_) => 7,
        ProcError::Cycle { .. } => 8,
        _ => 0,
    }
}

/// An error as text, with an edge's listing index replaced by the edge it names: the index
/// follows the listing, the edge does not.
fn named(graph: &ProcGraph, error: &ProcError) -> String {
    let edge = match error {
        ProcError::PinType { edge, .. }
        | ProcError::UnknownPin { edge, .. }
        | ProcError::InputTaken { edge, .. }
        | ProcError::DanglingEdge { edge, .. } => Some(*edge),
        _ => None,
    };
    match edge {
        Some(EdgeId(index)) => {
            let listed = &graph.edges[index as usize];
            format!("{error}").replace(&format!("{:?}", EdgeId(index)), "")
                + &format!(" [{} -> {}]", listed.from, listed.to)
        }
        None => format!("{error}"),
    }
}

fn shuffle<T>(items: &mut [T], rng: &mut Rng) {
    for at in (1..items.len()).rev() {
        items.swap(at, rng.range_u32(0..at as u32 + 1) as usize);
    }
}

fn shuffled(graph: &ProcGraph, rng: &mut Rng) -> ProcGraph {
    let mut graph = graph.clone();
    shuffle(&mut graph.nodes, rng);
    shuffle(&mut graph.edges, rng);
    shuffle(&mut graph.params, rng);
    graph
}

#[test]
fn the_errors_come_in_the_documented_groups() {
    let (graph, options) = everything_wrong();
    let errors = diagnose(&graph, &registry(), &options);
    let groups: Vec<u32> = errors.iter().map(group).collect();
    assert!(groups.is_sorted(), "{groups:?}\n{errors:#?}");
    for wanted in 1..=7 {
        assert!(
            groups.iter().filter(|g| **g == wanted).count() >= 2,
            "group {wanted} needs two errors to show an order: {errors:#?}"
        );
    }
    assert_eq!(groups.last(), Some(&8));
    let text: Vec<String> = errors.iter().map(|error| named(&graph, error)).collect();
    assert_eq!(
        text,
        [
            // 1. options: exposed parameters by name, then values for none.
            "parameter `a_gain`: 7 is outside 0 to 1",
            "parameter `b_gain`: want Float, found Text",
            "parameter `c_none`: the graph exposes no parameter of that name",
            // 2. unknown node types, by stable id.
            "node t.nothing@1 not registered",
            "node t.missing@2 not registered",
            // 3. node parameters, by stable id.
            "node 1, parameter `octaves`: 0 is outside 1 to 8",
            "node 2, parameter `octaves`: 9 is outside 1 to 8",
            "node 2, parameter `zz`: t.height@1 declares no such parameter",
            // 4. halos, by stable id.
            "node t.blur@1 failed: node 5 asks for a halo of 1000000000 m plus 0 samples, which is not between 0 and 1048576 samples",
            "node t.erode@1 failed: node 6 asks for a halo of 1000000000000 m plus 0 samples, which is not between 0 and 1048576 samples",
            // 5. edges, by (from, to).
            "edge : node 8 has no input pin named `zzz` [1.height -> 8.zzz]",
            "edge : node 1 has no output pin named `nope` [1.nope -> 8.mask]",
            "edge : input 8.a already has a source [2.height -> 8.a]",
            "edge : input 12.a already has a source [6.height -> 12.a]",
            "type mismatch on edge : Heightfield vs Mask [9.mask -> 8.b]",
            "type mismatch on edge : Heightfield vs Mask [9.mask -> 10.height]",
            // 6. open required inputs, by stable id.
            "node 7: required input `height` is not connected",
            "node 11: required input `height` is not connected",
            "node 12: required input `b` is not connected",
            // 7. mode, by stable id.
            "offline-only node t.erode@1 in runtime graph",
            "offline-only node t.erode@1 in runtime graph",
            // 8. the cycle.
            "the graph has a cycle through nodes [NodeStableId(9), NodeStableId(10)]",
        ],
        "{text:#?}"
    );
}

#[test]
fn the_errors_and_the_first_error_do_not_depend_on_the_listing() {
    let registry = registry();
    let (graph, options) = everything_wrong();
    let want: Vec<String> = diagnose(&graph, &registry, &options)
        .iter()
        .map(|error| named(&graph, error))
        .collect();
    let mut rng = Rng::stream(0x70726f63, StreamId::from_name("error_order"));
    let mut listings = std::collections::BTreeSet::new();
    for round in 0..300 {
        let listed = shuffled(&graph, &mut rng);
        listings.insert(
            listed
                .nodes
                .iter()
                .map(|node| node.stable_id)
                .collect::<Vec<_>>(),
        );
        assert_eq!(listed.content_hash(), graph.content_hash());
        let errors = diagnose(&listed, &registry, &options);
        let found: Vec<String> = errors.iter().map(|error| named(&listed, error)).collect();
        assert_eq!(found, want, "round {round}");
        assert_eq!(
            compile(&listed, &registry, &options),
            Err(errors[0].clone()),
            "round {round}"
        );
    }
    assert!(listings.len() > 250, "the listings were not shuffled");
}

/// Each group is the first to fail in turn: fixing the errors of the groups before it must
/// leave the same first error under every listing.
#[test]
fn the_first_error_of_each_group_does_not_depend_on_the_listing() {
    let registry = registry();
    let (mut graph, mut options) = everything_wrong();
    let mut rng = Rng::stream(0x70726f63, StreamId::from_name("first_error"));
    let mut firsts = Vec::new();
    // Each step removes what the group before reported.
    type Fix<'a> = &'a dyn Fn(&mut ProcGraph, &mut CompileOptions);
    let steps: [Fix; 7] = [
        &|_, _| {},
        &|_, options| options.exposed = Params::new(),
        &|graph, _| graph.nodes.retain(|n| ![3, 4].contains(&n.stable_id.0)),
        &|graph, _| {
            for node in &mut graph.nodes {
                if [1, 2].contains(&node.stable_id.0) {
                    node.params = Params::new();
                }
            }
        },
        &|graph, _| {
            for node in &mut graph.nodes {
                if [5, 6].contains(&node.stable_id.0) {
                    node.params = Params::new();
                }
            }
        },
        &|graph, _| {
            graph.edges.retain(|e| {
                let to = (e.to.node.0, e.to.pin.as_str());
                let from = (e.from.node.0, e.from.pin.as_str());
                !(to == (8, "zzz")
                    || from == (1, "nope")
                    || (from.0, to) == (2, (8, "a"))
                    || (from.0, to) == (6, (12, "a"))
                    || from == (9, "mask"))
            });
        },
        &|graph, _| {
            graph.edges.push(edge((1, "height"), (7, "height")));
            graph.edges.push(edge((1, "height"), (11, "height")));
            graph.edges.push(edge((1, "height"), (12, "b")));
            graph.edges.push(edge((1, "height"), (8, "b")));
            graph.edges.push(edge((1, "height"), (10, "height")));
        },
    ];
    for (step, fix) in steps.iter().enumerate() {
        fix(&mut graph, &mut options);
        let first = compile(&graph, &registry, &options).expect_err("still wrong");
        assert_eq!(group(&first), step as u32 + 1, "{first:?}");
        let want = named(&graph, &first);
        for round in 0..50 {
            let listed = shuffled(&graph, &mut rng);
            let found = compile(&listed, &registry, &options).expect_err("still wrong");
            assert_eq!(named(&listed, &found), want, "step {step} round {round}");
        }
        firsts.push(want);
    }
    assert_eq!(
        firsts,
        [
            "parameter `a_gain`: 7 is outside 0 to 1",
            "node t.nothing@1 not registered",
            "node 1, parameter `octaves`: 0 is outside 1 to 8",
            "node t.blur@1 failed: node 5 asks for a halo of 1000000000 m plus 0 samples, which is not between 0 and 1048576 samples",
            "edge : node 8 has no input pin named `zzz` [1.height -> 8.zzz]",
            "node 7: required input `height` is not connected",
            "offline-only node t.erode@1 in runtime graph",
        ]
    );
}

#[test]
fn an_offline_graph_at_runtime_is_a_mode_error_after_the_others() {
    let graph = ProcGraph {
        nodes: vec![node(2, "t.slope@1"), node(1, "t.nothing@1")],
        ..ProcGraph::default()
    };
    let options = CompileOptions {
        runtime: true,
        ..CompileOptions::default()
    };
    let errors = diagnose(&graph, &registry(), &options);
    assert_eq!(
        errors.iter().map(group).collect::<Vec<_>>(),
        [2, 6, 7],
        "{errors:?}"
    );
    assert_eq!(errors[2], ProcError::OfflineGraphAtRuntime);
}

#[test]
fn a_structure_error_does_not_depend_on_the_listing() {
    let registry = registry();
    let options = CompileOptions::default();
    let base = ProcGraph {
        nodes: vec![height(4, 1), height(2, 1), height(3, 1), height(1, 1)],
        ..ProcGraph::default()
    };
    let bad_ref = |id: u64, name: &str| {
        node_with(
            id,
            "t.height@1",
            Params::new().with("frequency", ParamValue::Exposed(name.into())),
        )
    };
    let cases: Vec<(&str, ProcGraph, &str)> = vec![
        (
            "two repeated ids",
            ProcGraph {
                nodes: vec![
                    height(4, 1),
                    height(2, 1),
                    height(4, 2),
                    height(1, 1),
                    height(2, 2),
                ],
                ..base.clone()
            },
            "two nodes have the stable id 2",
        ),
        (
            "edges to nowhere",
            ProcGraph {
                edges: vec![
                    edge((9, "height"), (1, "a")),
                    edge((3, "height"), (8, "a")),
                    edge((7, "height"), (6, "a")),
                    edge((1, "height"), (2, "a")),
                ],
                ..base.clone()
            },
            "edge  names node 8, which is not in the graph [3.height -> 8.a]",
        ),
        (
            "repeated and bad exposed parameters",
            ProcGraph {
                params: vec![
                    exposed("z"),
                    exposed("m"),
                    ExposedParam {
                        default: ParamValue::Exposed("m".into()),
                        ..exposed("k")
                    },
                    exposed("z"),
                    exposed("m"),
                ],
                ..base.clone()
            },
            "two exposed parameters are named `m`",
        ),
        (
            "a repeated name whose copies differ, one with an exposed default",
            ProcGraph {
                params: vec![
                    ExposedParam {
                        default: ParamValue::Exposed("x".into()),
                        ..exposed("a")
                    },
                    exposed("a"),
                ],
                ..base.clone()
            },
            "two exposed parameters are named `a`",
        ),
        (
            "an exposed default with no repeated name",
            ProcGraph {
                params: vec![
                    exposed("z"),
                    ExposedParam {
                        default: ParamValue::Exposed("m".into()),
                        ..exposed("k")
                    },
                    ExposedParam {
                        default: ParamValue::Exposed("m".into()),
                        ..exposed("q")
                    },
                    exposed("m"),
                ],
                ..base.clone()
            },
            "parameter `k`: an exposed parameter's default must be a value",
        ),
        (
            "references to exposed parameters that are not there",
            ProcGraph {
                nodes: vec![
                    bad_ref(4, "d"),
                    bad_ref(2, "b"),
                    height(3, 1),
                    bad_ref(1, "a"),
                ],
                ..base.clone()
            },
            "",
        ),
    ];
    let mut rng = Rng::stream(0x70726f63, StreamId::from_name("structure_order"));
    for (what, graph, want) in cases {
        let first = graph.check().expect_err(what);
        let first = named(&graph, &first);
        if want.is_empty() {
            assert!(first.contains("`a`"), "{what}: {first}");
        } else {
            assert_eq!(first, want, "{what}");
        }
        for round in 0..100 {
            let listed = shuffled(&graph, &mut rng);
            let found = listed.check().expect_err(what);
            assert_eq!(named(&listed, &found), first, "{what}, round {round}");
            // The compiler reports the structure error and nothing else.
            let errors = diagnose(&listed, &registry, &options);
            assert_eq!(
                errors,
                std::slice::from_ref(&found),
                "{what}, round {round}"
            );
            assert_eq!(compile(&listed, &registry, &options), Err(found));
        }
    }
}
