//! Framework tests over the toy `test.math` domain: edits as patches in shell transactions,
//! undo and redo, link rules, conversions, reroutes, comments and stable ids.

use mer_agent_surface::Grants;
use mer_editor_core::{Author, EditorCore, Invoked, TxOp, TxTarget};
use mer_reflect::Value;
use serde_json::{json, Value as Json};

use crate::math::evaluate;
use crate::*;

pub(crate) const ASSET: &str = "content/graphs/sum.mtestgraph";

pub(crate) struct Session {
    pub core: EditorCore,
    pub docs: GraphDocs,
}

impl Session {
    pub fn new() -> Self {
        let mut core = EditorCore::new();
        core.add_plugin(&GraphPlugin).unwrap();
        let docs = GraphDocs::new(None);
        docs.insert(ASSET, &math::MathAdapter::new().starter());
        Self { core, docs }
    }

    pub fn run(&mut self, id: &str, args: Json) -> Result<Invoked, mer_editor_core::EditorError> {
        let mut args = args;
        if args.get("asset").is_none()
            && id.starts_with("graph.")
            && id != "graph.domains"
            && id != "graph.catalogue"
        {
            args["asset"] = json!(ASSET);
        }
        let document = graph_document(ASSET);
        self.core.invoke_by_id(
            id,
            &args,
            &Author::local("tester"),
            &Grants::all(),
            &mut self.docs,
            document,
            false,
        )
    }

    pub fn ok(&mut self, id: &str, args: Json) -> Json {
        match self.run(id, args) {
            Ok(invoked) => invoked.result,
            Err(error) => panic!("{id} failed: {error}"),
        }
    }

    pub fn add(&mut self, kind: &str, pos: [f32; 2]) -> NodeId {
        let result = self.ok("graph.add_node", json!({"kind": kind, "pos": pos}));
        NodeId(result["new_node_ids"][0].as_u64().unwrap())
    }

    pub fn link(&mut self, from: NodeId, from_pin: &str, to: NodeId, to_pin: &str) -> Json {
        self.ok(
            "graph.link",
            json!({"from": from.0, "from_pin": from_pin, "to": to.0, "to_pin": to_pin}),
        )
    }

    pub fn graph(&self) -> Graph {
        self.docs.graph(ASSET).unwrap()
    }

    pub fn output(&self) -> NodeId {
        self.graph()
            .doc
            .nodes
            .iter()
            .find(|n| n.kind == "math.output")
            .unwrap()
            .id
    }

    pub fn bytes(&self) -> Vec<u8> {
        mer_reflect::to_binary(&self.docs.value(ASSET).unwrap())
    }

    pub fn undo(&mut self) {
        self.run("edit.undo", json!({})).unwrap();
    }

    pub fn redo(&mut self) {
        self.run("edit.redo", json!({})).unwrap();
    }
}

#[test]
fn edits_are_patches_in_one_transaction_each_and_undo_back_to_the_same_bytes() {
    let mut s = Session::new();
    let original = s.bytes();
    let a = s.add("math.constant", [0.0, 0.0]);
    let b = s.add("math.constant", [0.0, 100.0]);
    let add = s.add("math.add", [150.0, 50.0]);
    s.link(a, "value", add, "a");
    s.link(b, "value", add, "b");
    let out = s.output();
    s.link(add, "sum", out, "result");
    s.ok(
        "graph.set_value",
        json!({"node": b, "path": "value", "value": 4}),
    );
    assert_eq!(evaluate(&s.graph().doc), Some(5.0));

    let history = s
        .core
        .transactions
        .history(&mer_editor_core::HistoryFilter::default());
    assert_eq!(history.len(), 7, "one transaction per edit");
    for summary in &history {
        let tx = s.core.transactions.get(summary.id).unwrap();
        assert_eq!(tx.document, graph_document(ASSET));
        for op in &tx.ops {
            assert!(
                matches!(op, TxOp::Patch { target: TxTarget::Asset { id }, .. } if id == ASSET),
                "graph edits are reflected patches on the asset"
            );
        }
    }

    let edited = s.bytes();
    for _ in 0..7 {
        s.undo();
    }
    assert_eq!(s.bytes(), original, "undo-all returns the original bytes");
    for _ in 0..7 {
        s.redo();
    }
    assert_eq!(s.bytes(), edited, "redo-all returns the edited bytes");
}

#[test]
fn bad_links_are_refused_with_a_reason() {
    let mut s = Session::new();
    let v = s.add("math.vector", [0.0, 0.0]);
    let int = s.add("math.int", [0.0, 100.0]);
    let len = s.add("math.length", [200.0, 0.0]);
    let add = s.add("math.add", [400.0, 0.0]);
    let graph = s.graph();

    let refused = graph.can_connect(&PinRef::output(v, "value"), &PinRef::input(add, "a"));
    assert_eq!(
        refused,
        Compat::Incompatible("Vec3 does not fit Float".into())
    );
    let error = s
        .run(
            "graph.link",
            json!({"from": v.0, "from_pin": "value", "to": add.0, "to_pin": "a"}),
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("Vec3 does not fit Float"),
        "{error}"
    );

    let backwards = graph.can_connect(&PinRef::input(add, "a"), &PinRef::output(v, "value"));
    assert!(!backwards.allowed());
    let missing = graph.can_connect(&PinRef::output(v, "nope"), &PinRef::input(len, "v"));
    assert!(!missing.allowed());
    let own = graph.can_connect(&PinRef::output(add, "sum"), &PinRef::input(add, "a"));
    assert!(!own.allowed(), "no self links in a dataflow graph");

    // A loop: add -> multiply -> add.
    let mul = s.add("math.multiply", [600.0, 0.0]);
    s.link(add, "sum", mul, "a");
    let cycle = s
        .graph()
        .can_connect(&PinRef::output(mul, "product"), &PinRef::input(add, "b"));
    assert!(matches!(cycle, Compat::Incompatible(why) if why.contains("loop")));
    let _ = int;
}

#[test]
fn implicit_conversions_are_inserted_where_the_domain_allows() {
    let mut s = Session::new();
    let int = s.add("math.int", [0.0, 0.0]);
    let add = s.add("math.add", [300.0, 0.0]);
    s.ok(
        "graph.set_value",
        json!({"node": int, "path": "/params/value", "value": 3}),
    );
    assert_eq!(
        s.graph()
            .can_connect(&PinRef::output(int, "value"), &PinRef::input(add, "a")),
        Compat::Convert("math.to_float".into())
    );
    let result = s.link(int, "value", add, "a");
    let conversion = NodeId(result["conversions"][0].as_u64().unwrap());
    let graph = s.graph();
    let node = graph.doc.node(conversion).unwrap();
    assert_eq!(node.kind, "math.to_float");
    assert_eq!(node.pos, [150.0, 0.0], "halfway between the two nodes");
    assert_eq!(graph.doc.links.len(), 2);
    let out = s.output();
    s.link(add, "sum", out, "result");
    assert_eq!(evaluate(&s.graph().doc), Some(3.0));
    s.undo();
    s.undo();
    assert!(
        s.graph().doc.node(conversion).is_none(),
        "the conversion goes with its link in one undo step"
    );
}

#[test]
fn an_input_that_takes_one_link_loses_its_old_one() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    let b = s.add("math.constant", [0.0, 100.0]);
    let out = s.output();
    s.link(a, "value", out, "result");
    s.link(b, "value", out, "result");
    let graph = s.graph();
    let into: Vec<&DocLink> = graph.doc.links.iter().filter(|l| l.to == out).collect();
    assert_eq!(into.len(), 1);
    assert_eq!(into[0].from, b);
    s.undo();
    assert_eq!(
        s.graph().doc.links[0].from,
        a,
        "undo brings the old link back"
    );
}

#[test]
fn node_ids_are_stable_and_never_reused() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    let b = s.add("math.constant", [50.0, 0.0]);
    s.ok("graph.move", json!({"node": a.0, "pos": [10.0, 10.0]}));
    s.ok("graph.remove", json!({"nodes": [a.0]}));
    let graph = s.graph();
    assert_eq!(graph.doc.node(b).unwrap().pos, [50.0, 0.0]);
    let mut seen = std::collections::BTreeSet::from([a, b]);
    for _ in 0..50 {
        let id = s.add("math.constant", [0.0, 0.0]);
        assert!(
            seen.insert(id),
            "a removed node's id is not handed out again"
        );
    }
}

#[test]
fn batches_name_new_nodes_and_undo_as_one_step() {
    let mut s = Session::new();
    let before = s.bytes();
    let out = s.output();
    let result = s.ok(
        "graph.edit",
        json!({"ops": [
            {"op": "add_node", "kind": "math.constant", "name": "x", "pos": [0, 0], "params": {"value": 2}},
            {"op": "add_node", "kind": "math.multiply", "name": "m", "pos": [200, 0]},
            {"op": "link", "from": "$x", "from_pin": "value", "to": "$m", "to_pin": "a"},
            {"op": "link", "from": "$x", "from_pin": "value", "to": "$m", "to_pin": "b"},
            {"op": "link", "from": "$m", "from_pin": "product", "to": out.0, "to_pin": "result"},
            {"op": "comment", "text": "Squares x", "rect": [-20, -40, 400, 160]},
        ]}),
    );
    assert_eq!(result["new_node_ids"].as_array().unwrap().len(), 3);
    assert_eq!(result["diagnostics"], json!([]));
    let graph = s.graph();
    assert_eq!(evaluate(&graph.doc), Some(4.0));
    assert_eq!(graph.doc.comments[0].text, "Squares x");
    assert_eq!(
        graph.doc.nodes[1].param("value"),
        Some(&Value::F32(2.0)),
        "given parameters keep the kind's number type"
    );
    s.undo();
    assert_eq!(s.bytes(), before);

    let error = s
        .run(
            "graph.edit",
            json!({"ops": [
                {"op": "add_node", "kind": "math.constant", "name": "x"},
                {"op": "link", "from": "$x", "from_pin": "value", "to": "$nope", "to_pin": "a"},
            ]}),
        )
        .unwrap_err();
    assert!(error.to_string().contains("op 1"), "{error}");
    assert_eq!(s.bytes(), before, "a failed batch changes nothing");
}

#[test]
fn bad_values_are_refused_and_change_nothing() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    let before = s.bytes();
    let error = s
        .run(
            "graph.set_value",
            json!({"node": a.0, "path": "value", "value": "lots"}),
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("value takes a number"),
        "{error}"
    );
    assert!(s
        .run(
            "graph.set_value",
            json!({"node": a.0, "path": "/kind", "value": "math.add"}),
        )
        .is_err());
    assert!(s
        .run("graph.add_node", json!({"kind": "math.nothing"}))
        .is_err());
    assert_eq!(s.bytes(), before);
}

#[test]
fn reroutes_route_wires_and_keep_their_meaning() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    let r = s.add(REROUTE, [100.0, 80.0]);
    let out = s.output();
    s.link(a, "value", r, "in");
    s.link(r, "out", out, "result");
    let graph = s.graph();
    let reroute = graph.doc.node(r).unwrap();
    assert_eq!(
        graph.pins(reroute).outputs[0].ty,
        PinType::Float,
        "takes its source's type"
    );
    assert_eq!(evaluate(&graph.doc), Some(1.0));
    assert!(
        graph.validate_all().is_empty(),
        "{:?}",
        graph.validate_all()
    );
    let v = s.add("math.vector", [0.0, 200.0]);
    let len = s.add("math.length", [200.0, 200.0]);
    let refused = s
        .graph()
        .can_connect(&PinRef::output(r, "out"), &PinRef::input(len, "v"));
    assert!(
        matches!(refused, Compat::Convert(kind) if kind == "math.splat"),
        "a Float through a reroute still converts to Vec3"
    );
    let _ = v;
}

#[test]
fn the_compat_cache_answers_once_per_document_change() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    let add = s.add("math.add", [200.0, 0.0]);
    let graph = s.graph();
    let mut cache = CompatCache::default();
    let generation = s.docs.generation(ASSET);
    let from = PinRef::output(a, "value");
    let targets = cache.targets(&graph, generation, &from).clone();
    assert_eq!(targets[&PinRef::input(add, "a")], Compat::Ok);
    assert_eq!(
        targets[&PinRef::input(s.output(), "vector")],
        Compat::Convert("math.splat".into())
    );
    assert_eq!(cache.len(), 1);
    cache.targets(&graph, generation, &from);
    assert_eq!(cache.len(), 1, "cached");
    s.ok("graph.move", json!({"node": a.0, "pos": [5.0, 5.0]}));
    cache.targets(
        &s.graph(),
        s.docs.generation(ASSET),
        &PinRef::input(add, "b"),
    );
    assert_eq!(cache.len(), 1, "a change clears the cache");
}

#[test]
fn reads_describe_the_graph_for_agents() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    let out = s.output();
    s.link(a, "value", out, "result");
    let opened = s.ok("graph.open", json!({}));
    assert_eq!(opened["domain"], "test.math");
    assert_eq!(opened["nodes"], 2);
    assert_eq!(opened["errors"], 0);
    let described = s.ok("graph.describe", json!({}));
    assert_eq!(described["links"][0]["from"], a.0);
    assert_eq!(described["nodes"][1]["outputs"][0]["type"], "Float");
    let text = s.ok("graph.describe", json!({"format": "text"}));
    assert!(text["text"].as_str().unwrap().contains("math.constant"));
    let catalogue = s.ok("graph.catalogue", json!({"domain": "test.math"}));
    assert_eq!(catalogue.as_array().unwrap().len(), math::MathOp::ALL.len());
    assert!(catalogue[0]["params_schema"]["properties"]["value"].is_object());
    let domains = s.ok("graph.domains", json!({}));
    assert!(domains
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["domain"] == "test.math"));
    s.ok("graph.remove", json!({"nodes": [a.0]}));
    let problems = s.ok("graph.validate", json!({}));
    assert_eq!(problems, json!([]), "the output's inputs are optional");
}

#[test]
fn moves_close_together_are_one_undo_step() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    for x in 1..10 {
        s.ok(
            "graph.move",
            json!({"node": a.0, "pos": [x as f32 * 10.0, 0.0]}),
        );
    }
    assert_eq!(s.graph().doc.node(a).unwrap().pos, [90.0, 0.0]);
    s.undo();
    assert_eq!(
        s.graph().doc.node(a).unwrap().pos,
        [0.0, 0.0],
        "one drag, one undo"
    );
}

#[test]
fn files_round_trip_through_the_adapter() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    let out = s.output();
    s.link(a, "value", out, "result");
    assert!(s.docs.is_dirty(ASSET));
    let text = s.docs.export(ASSET).unwrap();
    let back = GraphDocs::import(ASSET, &text).unwrap();
    assert_eq!(back, s.graph().doc);
    s.docs.mark_saved(ASSET);
    assert!(!s.docs.is_dirty(ASSET));
}

#[test]
fn layout_is_one_undo_step_keeps_unselected_nodes_and_lays_out_files_with_no_positions() {
    let mut s = Session::new();
    let a = s.add("math.constant", [0.0, 0.0]);
    let b = s.add("math.constant", [10.0, 0.0]);
    let add = s.add("math.add", [20.0, 0.0]);
    let out = s.output();
    s.link(a, "value", add, "a");
    s.link(b, "value", add, "b");
    s.link(add, "sum", out, "result");
    let before = s.bytes();
    let result = s.ok("graph.layout", json!({"sweeps": 8}));
    assert!(result["moved"].as_u64().unwrap() >= 3);
    let graph = s.graph();
    let rect = |id: NodeId| geometry::node_shape(&graph, graph.doc.node(id).unwrap()).rect;
    assert!(rect(a).right() < rect(add).x && rect(b).right() < rect(add).x);
    assert!(rect(add).right() < rect(out).x, "links run left to right");
    assert!(!rect(a).intersects(&rect(b)));
    s.undo();
    assert_eq!(s.bytes(), before, "one undo step");
    s.redo();

    let kept = s.graph().doc.node(out).unwrap().pos;
    s.ok("graph.layout", json!({"nodes": [a.0, b.0, add.0]}));
    assert_eq!(
        s.graph().doc.node(out).unwrap().pos,
        kept,
        "unselected nodes stay"
    );
    assert!(s.run("graph.layout", json!({"graph": "missing"})).is_err());

    let all = [a, b, add, out];
    let ops: Vec<Json> = all
        .iter()
        .map(|id| json!({"op": "move", "node": id.0, "pos": [5.0, 5.0]}))
        .collect();
    s.ok("graph.edit", json!({"ops": ops}));
    let text = s.docs.export(ASSET).unwrap();
    let opened = GraphDocs::import(ASSET, &text).unwrap();
    let positions: Vec<[f32; 2]> = opened.nodes.iter().map(|n| n.pos).collect();
    assert!(
        !layout::unplaced(&positions),
        "a file with no layout opens laid out"
    );
}

/// A 500-node layered graph lays out without overlaps; the spec's budget is 100 ms in release.
#[test]
fn a_large_graph_lays_out() {
    let items: Vec<layout::Item> = (0..500)
        .map(|i| layout::Item {
            size: [150.0, 60.0 + (i % 4) as f32 * 20.0],
        })
        .collect();
    let mut edges = Vec::new();
    for i in 1..500usize {
        edges.push(((i * 7919 + 13) % i, i));
        if i % 3 == 0 {
            edges.push(((i * 104_729 + 7) % i, i));
        }
    }
    let started = std::time::Instant::now();
    let p = layout::layered(&items, &edges, layout::DEFAULT_SWEEPS);
    let took = started.elapsed();
    for &(a, b) in &edges {
        assert!(p[a][0] < p[b][0]);
    }
    for i in 0..p.len() {
        for j in i + 1..p.len() {
            let x = p[i][0] == p[j][0];
            let (top, bottom) = if p[i][1] <= p[j][1] { (i, j) } else { (j, i) };
            assert!(
                !x || p[top][1] + items[top].size[1] <= p[bottom][1],
                "{i} and {j} overlap"
            );
        }
    }
    eprintln!("500 nodes laid out in {took:?} (debug build)");
}

/// Random edit sequences on random graphs: undoing every step gives back the original bytes,
/// and redoing every step gives back the edited bytes. Edits that are refused change nothing.
#[test]
fn random_edit_sequences_undo_to_the_original_bytes() {
    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            if n == 0 {
                0
            } else {
                (self.0 % n as u64) as usize
            }
        }
        fn float(&mut self) -> f32 {
            self.below(4001) as f32 * 0.5 - 1000.0
        }
    }
    let kinds = [
        "math.constant",
        "math.int",
        "math.vector",
        "math.add",
        "math.length",
        "math.split",
    ];
    let pins = [
        "value", "a", "b", "v", "sum", "length", "x", "result", "vector",
    ];
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut total = 0;
    for case in 0..250 {
        let mut s = Session::new();
        // A random starting graph, built before any transaction.
        let mut start = s.graph().doc;
        for at in 0..rng.below(6) {
            start.nodes.push(
                DocNode::new(
                    NodeId(100 + at as u64),
                    kinds[rng.below(kinds.len())],
                    [rng.float(), rng.float()],
                )
                .with_params(Value::Unit),
            );
        }
        start.nodes.retain(|n| n.kind != "math.constant");
        s.docs.insert(ASSET, &start);
        let original = s.bytes();
        let mut steps = 0;
        for _ in 0..12 {
            let doc = s.graph().doc;
            let any = |rng: &mut Rng| doc.nodes.get(rng.below(doc.nodes.len())).map(|n| n.id.0);
            let args = match rng.below(8) {
                0 | 1 => Some(("graph.add_node", json!({"kind": kinds[rng.below(kinds.len())], "pos": [rng.float(), rng.float()]}))),
                2 => any(&mut rng).map(|id| ("graph.remove", json!({"nodes": [id]}))),
                3 | 4 => match (any(&mut rng), any(&mut rng)) {
                    (Some(a), Some(b)) => Some(("graph.link", json!({"from": a, "from_pin": pins[rng.below(pins.len())], "to": b, "to_pin": pins[rng.below(pins.len())]}))),
                    _ => None,
                },
                5 => any(&mut rng).map(|id| ("graph.move", json!({"node": id, "pos": [rng.float(), rng.float()]}))),
                6 => any(&mut rng).map(|id| ("graph.set_value", json!({"node": id, "path": "/comment", "value": format!("note {}", rng.below(5))}))),
                _ => Some(("graph.comment", json!({"text": "box", "rect": [rng.float(), rng.float(), 200.0, 100.0]}))),
            };
            let Some((id, args)) = args else { continue };
            let before = s.bytes();
            match s.run(id, args) {
                Ok(invoked) if invoked.tx.is_some() => steps += 1,
                Ok(_) => {}
                Err(_) => assert_eq!(
                    s.bytes(),
                    before,
                    "case {case}: a refused {id} changed nothing"
                ),
            }
        }
        total += steps;
        let edited = s.bytes();
        let mut undone = 0;
        while s
            .run("edit.undo", json!({}))
            .is_ok_and(|i| i.undone.is_some())
        {
            undone += 1;
            assert!(undone <= steps, "case {case}: more undo steps than edits");
        }
        assert_eq!(
            s.bytes(),
            original,
            "case {case}: undo-all gives back the original bytes"
        );
        while s
            .run("edit.redo", json!({}))
            .is_ok_and(|i| i.undone.is_some())
        {}
        assert_eq!(
            s.bytes(),
            edited,
            "case {case}: redo-all gives back the edited bytes"
        );
    }
    assert!(total > 1000, "the sequences made {total} edits");
}

/// `graph.diff` compares the open graph with its file, or two graph files.
#[test]
fn graph_diff_reports_changes_since_saved() {
    let mut s = Session::new();
    let none = s.ok("graph.diff", json!({}));
    assert_eq!(none["summary"], "no changes");
    let a = s.add("math.constant", [0.0, 0.0]);
    let out = s.output();
    s.link(a, "value", out, "result");
    let result = s.ok("graph.diff", json!({}));
    assert_eq!(result["added"].as_array().unwrap().len(), 1);
    assert_eq!(result["links_added"].as_array().unwrap().len(), 1);
    assert!(result["summary"]
        .as_str()
        .unwrap()
        .contains("1 nodes added"));
    let other = "content/graphs/other.mtestgraph";
    s.docs.insert(other, &math::MathAdapter::new().starter());
    let between = s.ok("graph.diff", json!({"asset_a": other, "asset_b": ASSET}));
    assert!(between["summary"].as_str().unwrap().contains("nodes added"));
    assert!(s.run("graph.diff", json!({"asset_a": other})).is_err());
}
