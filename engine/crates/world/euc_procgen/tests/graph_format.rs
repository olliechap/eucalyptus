//! PROC-01: the graph asset's file format, structure checks, content hash and reflection.

use euc_math::{Rng, StreamId};
use euc_procgen::{
    Edge, EdgeId, ExposedParam, GraphMode, NodeInstance, NodeStableId, NodeTypeName, ParamValue,
    Params, PinRef, ProcError, ProcGraph,
};
use euc_reflect::{FromReflect, Reflect};

fn node(id: u64, ty: &str, params: Params) -> NodeInstance {
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: NodeTypeName::parse(ty).expect("node type"),
        params,
    }
}

fn edge(from: (u64, &str), to: (u64, &str)) -> Edge {
    Edge {
        from: PinRef::new(NodeStableId(from.0), from.1),
        to: PinRef::new(NodeStableId(to.0), to.1),
    }
}

/// A graph that uses every kind of parameter value and every optional part of the format.
fn sample() -> ProcGraph {
    let mut graph = ProcGraph {
        mode: GraphMode::RuntimeAllowed,
        params: vec![
            ExposedParam {
                name: "roughness".into(),
                default: ParamValue::Float(0.5),
                range: Some((0.0, 1.0)),
                unit: String::new(),
            },
            ExposedParam {
                name: "label".into(),
                default: ParamValue::Text("ridge".into()),
                range: None,
                unit: String::new(),
            },
        ],
        nodes: vec![
            node(
                // An id above i64::MAX must survive every encoding.
                u64::MAX - 3,
                "terrain.noise@1",
                Params::new()
                    .with("gain", ParamValue::Exposed("roughness".into()))
                    .with("octaves", ParamValue::Int(5))
                    .with("ridged", ParamValue::Bool(true))
                    .with("frequency", ParamValue::Float(0.0125)),
            ),
            node(
                2,
                "terrain.terrace@12",
                Params::new().with(
                    "steps",
                    ParamValue::List(vec![
                        ParamValue::Float(0.25),
                        ParamValue::Int(-3),
                        ParamValue::List(vec![ParamValue::Text("a \"b\"\n".into())]),
                        ParamValue::Exposed("label".into()),
                    ]),
                ),
            ),
            node(3, "mask.slope@1", Params::new()),
        ],
        edges: vec![
            edge((u64::MAX - 3, "height"), (2, "height")),
            edge((2, "height"), (3, "height")),
        ],
        ..ProcGraph::default()
    };
    graph.layout.insert(NodeStableId(2), (240.0, -16.5));
    graph.layout.insert(NodeStableId(u64::MAX - 3), (0.0, 0.0));
    graph
}

#[test]
fn graph_ron_round_trip() {
    let graph = sample();
    let text = graph.to_ron().expect("writes");
    let back = ProcGraph::from_ron(&text).expect("reads");
    assert_eq!(back, graph);
    // Writing is stable: the same graph gives the same text, with `\n` line endings.
    assert_eq!(back.to_ron().expect("writes"), text);
    assert!(!text.contains('\r'));
}

#[test]
fn the_documented_file_reads() {
    let text = r#"(
        version: 1,
        mode: OfflineOnly,
        params: [(name: "roughness", default: Float(0.5), range: Some((0.0, 1.0)), unit: "")],
        nodes: [
            (stable_id: 1, node_type: "terrain.noise@1", params: {"gain": Exposed("roughness")}),
            (stable_id: 2, node_type: "terrain.terrace@1", params: {"steps": Int(6)}),
        ],
        edges: [(from: (1, "height"), to: (2, "height"))],
        layout: {1: (0.0, 0.0), 2: (240.0, 0.0)},
    )"#;
    let graph = ProcGraph::from_ron(text).expect("reads");
    assert_eq!(graph.mode, GraphMode::OfflineOnly);
    assert_eq!(graph.nodes.len(), 2);
    assert_eq!(graph.nodes[1].node_type.name(), "terrain.terrace");
    assert_eq!(graph.nodes[1].node_type.version(), 1);
    assert_eq!(graph.nodes[1].params.i64("steps"), Ok(6));
    assert_eq!(graph.edges, vec![edge((1, "height"), (2, "height"))]);
    assert_eq!(graph.layout[&NodeStableId(2)], (240.0, 0.0));
    assert_eq!(
        graph.exposed("roughness").map(|p| p.range),
        Some(Some((0.0, 1.0)))
    );

    // The optional parts may be left out.
    let small = ProcGraph::from_ron(r#"(version: 1, nodes: [(stable_id: 9, node_type: "a.b@2")])"#)
        .expect("reads");
    assert_eq!(small.mode, GraphMode::OfflineOnly);
    assert!(small.edges.is_empty() && small.params.is_empty() && small.layout.is_empty());
    assert!(small.node(NodeStableId(9)).is_some() && small.node(NodeStableId(1)).is_none());
}

#[test]
fn layout_is_not_in_the_content_hash() {
    let graph = sample();
    let mut moved = graph.clone();
    moved.layout.insert(NodeStableId(3), (1.0, 2.0));
    moved.layout.remove(&NodeStableId(2));
    assert_eq!(moved.content_hash(), graph.content_hash());
}

#[test]
fn listing_order_is_not_in_the_content_hash() {
    let graph = sample();
    let mut shuffled = graph.clone();
    shuffled.nodes.reverse();
    shuffled.edges.reverse();
    shuffled.params.reverse();
    assert_ne!(shuffled, graph);
    assert_eq!(shuffled.content_hash(), graph.content_hash());
}

#[test]
fn every_generating_change_changes_the_content_hash() {
    let graph = sample();
    let base = graph.content_hash();
    let changed = |edit: &dyn Fn(&mut ProcGraph)| {
        let mut copy = graph.clone();
        edit(&mut copy);
        copy.content_hash()
    };
    let hashes = [
        changed(&|g| g.mode = GraphMode::OfflineOnly),
        changed(&|g| g.nodes[0].params.set("octaves", ParamValue::Int(6))),
        // A whole number and the same number as a float are different values.
        changed(&|g| g.nodes[0].params.set("octaves", ParamValue::Float(5.0))),
        changed(&|g| g.nodes[2].node_type = NodeTypeName::parse("mask.slope@2").expect("type")),
        changed(&|g| g.nodes[2].stable_id = NodeStableId(4)),
        changed(&|g| g.edges[1].to.pin = "other".into()),
        changed(&|g| {
            g.edges.pop();
        }),
        changed(&|g| g.params[0].default = ParamValue::Float(0.25)),
        changed(&|g| g.params[0].range = None),
    ];
    for (index, hash) in hashes.iter().enumerate() {
        assert_ne!(*hash, base, "edit {index} left the hash unchanged");
        assert!(
            hashes[..index].iter().all(|other| other != hash),
            "edit {index} collides with an earlier edit"
        );
    }
    assert_eq!(format!("{base}").len(), 64);
}

#[test]
fn a_newer_or_zero_version_is_refused() {
    for version in [0, ProcGraph::FORMAT_VERSION + 1] {
        let text = format!("(version: {version}, nodes: [])");
        assert!(
            matches!(ProcGraph::from_ron(&text), Err(ProcError::Format(_))),
            "version {version}"
        );
    }
}

#[test]
fn an_unknown_field_is_refused() {
    let text = r#"(version: 1, nodes: [], nodez: [])"#;
    assert!(matches!(
        ProcGraph::from_ron(text),
        Err(ProcError::Format(_))
    ));
    let text = r#"(version: 1, nodes: [(stable_id: 1, node_type: "a@1", parms: {})])"#;
    assert!(matches!(
        ProcGraph::from_ron(text),
        Err(ProcError::Format(_))
    ));
}

#[test]
fn structure_errors_name_what_is_wrong() {
    let mut graph = sample();
    graph.nodes[2].stable_id = NodeStableId(2);
    assert_eq!(
        graph.check(),
        Err(ProcError::DuplicateNode(NodeStableId(2)))
    );

    let mut graph = sample();
    graph.edges.push(edge((3, "mask"), (77, "in")));
    assert_eq!(
        graph.check(),
        Err(ProcError::DanglingEdge {
            edge: EdgeId(2),
            node: NodeStableId(77)
        })
    );
    // The same check runs on load.
    assert_eq!(
        ProcGraph::from_ron(&graph.to_ron().expect("writes")),
        graph.check().map(|()| graph.clone())
    );

    let mut graph = sample();
    graph.params[1].name = "roughness".into();
    assert_eq!(
        graph.check(),
        Err(ProcError::DuplicateParam("roughness".into()))
    );

    let mut graph = sample();
    graph.params[0].default = ParamValue::List(vec![ParamValue::Exposed("label".into())]);
    assert!(matches!(graph.check(), Err(ProcError::Param { name, .. }) if name == "roughness"));

    let mut graph = sample();
    graph.nodes[0]
        .params
        .set("gain", ParamValue::Exposed("missing".into()));
    assert!(matches!(graph.check(), Err(ProcError::Param { name, .. }) if name == "gain"));

    assert_eq!(sample().check(), Ok(()));
}

#[test]
fn node_type_names_parse_and_reject() {
    let name = NodeTypeName::parse("terrain.erode_hydraulic@3").expect("parses");
    assert_eq!(
        (name.name(), name.version(), name.namespace()),
        ("terrain.erode_hydraulic", 3, "terrain")
    );
    assert_eq!(name.to_string(), "terrain.erode_hydraulic@3");
    assert_eq!(
        NodeTypeName::new("noise", 0).expect("new").to_string(),
        "noise@0"
    );
    for bad in [
        "",
        "noise",
        "@1",
        "noise@",
        "noise@x",
        "noise@-1",
        "noise@+1",
        "Noise@1",
        "a b@1",
        "a@1@2",
        ".a@1",
        "a.@1",
        "a..b@1",
        "noise@99999999999",
    ] {
        assert_eq!(
            NodeTypeName::parse(bad),
            Err(ProcError::BadNodeType(bad.to_string())),
            "{bad:?}"
        );
    }
}

#[test]
fn reflect_value_and_binary_round_trip() {
    let graph = sample();
    let value = graph.to_value();
    assert_eq!(ProcGraph::from_value(&value).expect("from value"), graph);
    let bytes = euc_reflect::to_binary(&value);
    let decoded = euc_reflect::from_binary(&bytes).expect("decodes");
    assert_eq!(ProcGraph::from_value(&decoded).expect("from binary"), graph);
    // A value of the wrong shape is an error.
    assert!(ProcGraph::from_value(&euc_reflect::Value::I32(1)).is_err());
}

/// Seeded mutations of a valid file: every one reads or errors, none panics, and whatever
/// reads passes the structure check and writes back.
#[test]
fn mutated_graph_text_never_panics() {
    let text = sample().to_ron().expect("writes");
    let bytes = text.as_bytes();
    let mut rng = Rng::stream(0x70726f63, StreamId::from_name("graph_text_fuzz"));
    let alphabet = b"()[]{},:\"@.-0123456789aEfInt \n";
    let mut read = 0;
    for _ in 0..3000 {
        let mut mutated = bytes.to_vec();
        for _ in 0..=rng.range_u32(0..3) {
            let at = rng.range_u32(0..mutated.len() as u32) as usize;
            match rng.range_u32(0..4) {
                0 => mutated.truncate(at),
                1 => {
                    mutated.remove(at);
                }
                2 => mutated[at] = alphabet[rng.range_u32(0..alphabet.len() as u32) as usize],
                _ => mutated.insert(
                    at,
                    alphabet[rng.range_u32(0..alphabet.len() as u32) as usize],
                ),
            }
            if mutated.is_empty() {
                break;
            }
        }
        let Ok(mutated) = String::from_utf8(mutated) else {
            continue;
        };
        if let Ok(graph) = ProcGraph::from_ron(&mutated) {
            read += 1;
            assert_eq!(graph.check(), Ok(()));
            let again = ProcGraph::from_ron(&graph.to_ron().expect("writes")).expect("reads");
            // NaN never appears (the alphabet cannot spell it), so equality holds.
            assert_eq!(again, graph);
        }
    }
    assert!(read > 0, "no mutation survived, so the test checks nothing");
}
