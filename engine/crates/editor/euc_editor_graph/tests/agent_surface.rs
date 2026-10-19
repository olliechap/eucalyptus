//! Contract tests: the `graph.*` commands as agent tools through the shell's `EditorSurface`
//! (`editor_cmd_graph_<verb>`). An agent's edits are its own, staged for a person's review, and
//! undo as one run; a person's edits undo one at a time; reads change nothing.

use std::sync::{Arc, Mutex};

use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_editor_core::surface::command_tool;
use euc_editor_core::{EditorCore, EditorSession, EditorSurface};
use euc_editor_graph::math::MathAdapter;
use euc_editor_graph::{
    graph_document, Graph, GraphDoc, GraphDocs, GraphDomainAdapter, GraphPlugin, NodeId, TOP,
};
use serde_json::{json, Value as Json};

const ASSET: &str = "content/graphs/sum.mtestgraph";

type Session = Arc<Mutex<EditorSession<GraphDocs>>>;

fn setup(grants: Grants) -> (Registry, Session) {
    let mut core = EditorCore::new();
    core.add_plugin(&GraphPlugin).unwrap();
    let docs = GraphDocs::new(None);
    docs.insert(ASSET, &MathAdapter::new().starter());
    let session = Arc::new(Mutex::new(EditorSession::new(
        core,
        docs,
        graph_document(ASSET),
    )));
    let mut registry = Registry::new(grants.clone());
    registry
        .register(EditorSurface::new(Arc::clone(&session), grants))
        .unwrap();
    (registry, session)
}

fn call(registry: &mut Registry, tool: &str, args: Json, who: &str) -> Json {
    match registry.call(tool, &args, &CallContext::new(who)) {
        Ok(out) => out.value,
        Err(error) => panic!("{tool} failed: {error:?}"),
    }
}

fn graph(session: &Session) -> Graph {
    session.lock().unwrap().store.graph(ASSET).unwrap()
}

fn output(session: &Session) -> NodeId {
    graph(session)
        .doc
        .nodes
        .iter()
        .find(|n| n.kind == "math.output")
        .unwrap()
        .id
}

const TOOLS: [&str; 13] = [
    "graph.open",
    "graph.describe",
    "graph.catalogue",
    "graph.domains",
    "graph.add_node",
    "graph.link",
    "graph.set_value",
    "graph.edit",
    "graph.validate",
    "graph.diff",
    "graph.layout",
    "graph.explain",
    "graph.apply_changes",
];

#[test]
fn every_graph_command_in_scope_is_an_editor_tool_that_needs_editor_drive() {
    let (mut registry, _) = setup(Grants::all());
    for id in TOOLS {
        let name = command_tool(id);
        let tool = registry
            .tool(&name)
            .unwrap_or_else(|| panic!("no tool {name}"));
        assert_eq!(tool.permission, Permission::EditorDrive, "{name}");
        assert_eq!(
            tool.input["type"], "object",
            "{name} has an argument schema"
        );
    }
    let listed = call(
        &mut registry,
        "editor_list_commands",
        json!({"filter": "graph"}),
        "claude-code",
    );
    let ids: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    for id in ["graph.layout", "graph.explain", "graph.apply_changes"] {
        assert!(ids.contains(&id), "{id} is listed: {ids:?}");
    }
}

#[test]
fn an_agent_builds_a_graph_its_edits_are_staged_and_only_a_person_accepts_them() {
    let (mut registry, session) = setup(Grants::all());
    let agent = "claude-code";
    let opened = call(
        &mut registry,
        "editor_cmd_graph_open",
        json!({"asset": ASSET}),
        agent,
    );
    assert_eq!(opened["result"]["domain"], "test.math");
    let kinds = call(
        &mut registry,
        "editor_cmd_graph_catalogue",
        json!({"domain": "test.math"}),
        agent,
    );
    assert!(kinds["result"].to_string().contains("math.add"));

    let add = |registry: &mut Registry, kind: &str| -> u64 {
        let out = call(
            registry,
            "editor_invoke",
            json!({"id": "graph.add_node", "args": {"asset": ASSET, "kind": kind, "pos": [0, 0]}, "run": "sum-1"}),
            agent,
        );
        assert_eq!(out["staged"], true, "agent edits wait for review");
        out["result"]["new_node_ids"][0].as_u64().unwrap()
    };
    let a = add(&mut registry, "math.constant");
    let sum = add(&mut registry, "math.add");
    let out = output(&session).0;
    for (from, from_pin, to, to_pin) in [(a, "value", sum, "a"), (sum, "sum", out, "result")] {
        call(
            &mut registry,
            "editor_invoke",
            json!({"id": "graph.link", "args": {"asset": ASSET, "from": from, "from_pin": from_pin, "to": to, "to_pin": to_pin}, "run": "sum-1"}),
            agent,
        );
    }
    call(
        &mut registry,
        "editor_invoke",
        json!({"id": "graph.set_value", "args": {"asset": ASSET, "node": a, "path": "value", "value": 3}, "run": "sum-1"}),
        agent,
    );
    call(
        &mut registry,
        "editor_invoke",
        json!({"id": "graph.layout", "args": {"asset": ASSET}, "run": "sum-1"}),
        agent,
    );
    assert_eq!(graph(&session).doc.nodes.len(), 3, "staged changes show");

    let problems = call(
        &mut registry,
        "editor_cmd_graph_validate",
        json!({"asset": ASSET}),
        agent,
    );
    assert_eq!(problems["result"], json!([]));
    let text = call(
        &mut registry,
        "editor_cmd_graph_describe",
        json!({"asset": ASSET, "format": "text"}),
        agent,
    );
    assert!(text["result"]["text"]
        .as_str()
        .unwrap()
        .contains("math.add"));
    let diff = call(
        &mut registry,
        "editor_cmd_graph_diff",
        json!({"asset": ASSET}),
        agent,
    );
    assert!(diff["result"]["summary"]
        .as_str()
        .unwrap()
        .contains("2 nodes added"));

    let staged = call(&mut registry, "editor_stage_list", json!({}), agent);
    let group = staged[0]["group_id"].as_u64().unwrap();
    assert_eq!(staged[0]["author"]["name"], agent);
    assert_eq!(staged[0]["tx_count"], 6);
    let accept = registry.call(
        "editor_cmd_stage_accept",
        &json!({"group": group}),
        &CallContext::new(agent),
    );
    assert!(
        matches!(accept, Err(ToolError::Failed(ref m)) if m.contains("Only a person")),
        "{accept:?}"
    );
    // The agent takes its whole run back in one step.
    call(&mut registry, "editor_undo", json!({"group": group}), agent);
    assert_eq!(graph(&session).doc.nodes.len(), 1);
}

#[test]
fn a_person_through_the_surface_undoes_one_edit_at_a_time_and_reads_change_nothing() {
    let (mut registry, session) = setup(Grants::all());
    let person = "studio";
    let added = call(
        &mut registry,
        "editor_cmd_graph_add_node",
        json!({"asset": ASSET, "kind": "math.constant", "pos": [500, 500]}),
        person,
    );
    assert_eq!(added["staged"], false);
    let id = NodeId(added["result"]["new_node_ids"][0].as_u64().unwrap());
    let laid = call(
        &mut registry,
        "editor_cmd_graph_layout",
        json!({"asset": ASSET, "sweeps": 4}),
        person,
    );
    assert!(laid["tx_id"].as_u64().is_some());
    let placed = graph(&session).doc.node(id).unwrap().pos;
    assert_ne!(placed, [500.0, 500.0]);

    let before = call(&mut registry, "editor_history", json!({}), person);
    let explained = call(
        &mut registry,
        "editor_cmd_graph_explain",
        json!({"asset": ASSET, "nodes": [id.0]}),
        person,
    );
    let text = explained["result"]["text"].as_str().unwrap();
    assert!(text.contains("node kinds") && text.contains("math.constant"));
    assert_eq!(
        explained["tx_id"],
        Json::Null,
        "a read is not a transaction"
    );
    call(
        &mut registry,
        "editor_cmd_graph_describe",
        json!({"asset": ASSET}),
        person,
    );
    assert_eq!(
        call(&mut registry, "editor_history", json!({}), person),
        before
    );

    call(
        &mut registry,
        "editor_undo",
        json!({"document": format!("graph:{ASSET}")}),
        person,
    );
    assert_eq!(
        graph(&session).doc.node(id).unwrap().pos,
        [500.0, 500.0],
        "the layout, then"
    );
    call(&mut registry, "editor_undo", json!({}), person);
    assert!(graph(&session).doc.node(id).is_none(), "the add");

    let bad = registry.call(
        "editor_cmd_graph_link",
        &json!({"asset": ASSET, "from": 1, "from_pin": "x", "to": 2, "to_pin": "y"}),
        &CallContext::new(person),
    );
    assert!(matches!(bad, Err(ToolError::Failed(_))), "{bad:?}");
    let missing = registry.call(
        "editor_cmd_graph_layout",
        &json!({"sweeps": 4}),
        &CallContext::new(person),
    );
    assert!(
        matches!(missing, Err(ToolError::InvalidInput { .. })),
        "{missing:?}"
    );
}

#[test]
fn a_proposal_applies_onto_later_edits_and_is_refused_when_it_no_longer_fits() {
    let (mut registry, session) = setup(Grants::all());
    let person = "studio";
    // The base is the graph when the request was filed; the proposal adds a constant to it.
    let base = graph(&session).doc;
    let (new_id, patch) = graph(&session)
        .add_node_in("math.constant", [-200.0, 0.0], TOP)
        .unwrap();
    let mut value = base.to_value();
    patch.apply(&mut value).unwrap();
    let proposal_doc = GraphDoc::from_value(&value).unwrap();
    {
        let session = session.lock().unwrap();
        session.store.insert("req/graph.mtestgraph", &base);
        session
            .store
            .insert("req/proposal.mtestgraph", &proposal_doc);
    }
    // Meanwhile the person added a node of their own.
    let mine = call(
        &mut registry,
        "editor_cmd_graph_add_node",
        json!({"asset": ASSET, "kind": "math.add", "pos": [100, 300]}),
        person,
    );
    let mine = NodeId(mine["result"]["new_node_ids"][0].as_u64().unwrap());
    let applied = call(
        &mut registry,
        "editor_cmd_graph_apply_changes",
        json!({"asset": ASSET, "base": "req/graph.mtestgraph", "changed": "req/proposal.mtestgraph"}),
        person,
    );
    assert_eq!(applied["result"]["summary"], "1 node added");
    let now = graph(&session);
    assert!(now.doc.node(new_id).is_some() && now.doc.node(mine).is_some());
    call(&mut registry, "editor_undo", json!({}), person);
    assert!(graph(&session).doc.node(new_id).is_none(), "one undo step");

    // A proposal that changes a node the person deleted no longer fits.
    let out = output(&session);
    let mut moved = base.clone();
    moved.nodes[0].comment = "the answer".into();
    session
        .lock()
        .unwrap()
        .store
        .insert("req/proposal.mtestgraph", &moved);
    call(
        &mut registry,
        "editor_cmd_graph_remove",
        json!({"asset": ASSET, "nodes": [out.0]}),
        person,
    );
    let before = graph(&session).doc;
    let refused = registry.call(
        "editor_cmd_graph_apply_changes",
        &json!({"asset": ASSET, "base": "req/graph.mtestgraph", "changed": "req/proposal.mtestgraph"}),
        &CallContext::new(person),
    );
    assert!(
        matches!(refused, Err(ToolError::Failed(ref m)) if m.contains("no longer fit")),
        "{refused:?}"
    );
    assert_eq!(graph(&session).doc, before, "a refusal changes nothing");
}

#[test]
fn a_read_only_server_cannot_drive_graph_tools() {
    let (mut registry, _) = setup(Grants::read_only());
    let denied = registry.call(
        "editor_cmd_graph_describe",
        &json!({"asset": ASSET}),
        &CallContext::new("codex"),
    );
    assert!(
        matches!(denied, Err(ToolError::PermissionDenied { .. })),
        "{denied:?}"
    );
}
