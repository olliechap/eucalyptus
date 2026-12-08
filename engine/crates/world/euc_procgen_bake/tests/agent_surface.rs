//! PROC-12: the `procgen_*` tools over a scratch project. A preview runs a graph in memory, the
//! result gives each output's numbers (and a PNG of a field), explain traces a generated point
//! back to its node, validate lists a broken graph's errors, and paths and regions are bounded.

#![cfg(feature = "tools")]

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::scratch;
use euc_agent_surface::{AgentSurface, Args, CallContext, ToolError, ToolOutput};
use euc_asset_pipeline::decode_png;
use euc_procgen::NodeRegistry;
use euc_procgen_bake::{ProcgenSurface, MAX_EVALS, MAX_PREVIEW_SAMPLES};
use serde_json::{json, Value};

const GRAPH: &str = "content/gen/hills.procgraph.ron";

/// A noise height field (node 1) and a Poisson point scatter (node 2).
const HILLS: &str = r#"(
    version: 1,
    mode: OfflineOnly,
    params: [],
    nodes: [
        (stable_id: 1, node_type: "terrain.noise@1", params: {
            "amplitude_m": Float(20.0),
            "octaves": Int(3),
            "wavelength_m": Float(200.0),
        }),
        (stable_id: 2, node_type: "scatter.poisson@1", params: {
            "spacing_m": Float(8.0),
        }),
    ],
    edges: [],
)"#;

/// An edge from a height field into a missing node's pin.
const BROKEN: &str = r#"(
    version: 1,
    mode: OfflineOnly,
    params: [],
    nodes: [
        (stable_id: 1, node_type: "terrain.noise@1", params: { "octaves": Text("many") }),
        (stable_id: 2, node_type: "terrain.no_such_node@1", params: {}),
    ],
    edges: [],
)"#;

fn registry() -> Arc<NodeRegistry> {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("built-in nodes");
    euc_procgen_nodes_offline::register(&mut registry).expect("offline nodes");
    Arc::new(registry)
}

fn project(name: &str) -> (PathBuf, ProcgenSurface) {
    let root = scratch(name);
    let full = root.join(GRAPH);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(&full, HILLS).unwrap();
    std::fs::write(root.join("content/gen/broken.procgraph.ron"), BROKEN).unwrap();
    let surface = ProcgenSurface::new(&root, registry());
    (root, surface)
}

fn call(surface: &mut ProcgenSurface, tool: &str, args: Value) -> Result<ToolOutput, ToolError> {
    surface.call(tool, Args(&args), &CallContext::new("test"))
}

fn value(surface: &mut ProcgenSurface, tool: &str, args: Value) -> Value {
    call(surface, tool, args.clone())
        .unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
        .value
}

fn invalid(result: Result<ToolOutput, ToolError>, pointer: &str) {
    match result {
        Err(ToolError::InvalidInput { pointer: p, .. }) => assert_eq!(p, pointer),
        other => panic!("expected invalid input at {pointer}, got {other:?}"),
    }
}

fn preview(surface: &mut ProcgenSurface, seed: u64) -> u64 {
    let run = value(
        surface,
        "procgen_preview",
        json!({
            "graph": GRAPH,
            "outputs": ["1.height", "2.points"],
            "bounds": { "min": [0, 0], "max": [64, 64] },
            "seed": seed,
        }),
    );
    run["eval_id"].as_u64().expect("eval_id")
}

fn output<'a>(result: &'a Value, pin: &str) -> &'a Value {
    result["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["pin"] == pin)
        .unwrap_or_else(|| panic!("no output {pin} in {result}"))
}

#[test]
fn the_tools_are_declared() {
    let (_, surface) = project("declared");
    let names: Vec<_> = surface.tools().into_iter().map(|t| t.name).collect();
    assert_eq!(
        names,
        [
            "procgen_nodes",
            "procgen_graph_get",
            "procgen_graph_validate",
            "procgen_preview",
            "procgen_result",
            "procgen_explain",
        ]
    );
}

#[test]
fn nodes_list_the_registered_types() {
    let (_, mut surface) = project("nodes");
    let all = value(&mut surface, "procgen_nodes", json!({}));
    let list = all["nodes"].as_array().expect("nodes");
    let text = all.to_string();
    assert!(
        text.contains("terrain.noise") && text.contains("scatter.poisson"),
        "{text}"
    );
    let roads = value(
        &mut surface,
        "procgen_nodes",
        json!({ "category": "roads" }),
    );
    let some = roads["nodes"].as_array().unwrap();
    assert!(!some.is_empty() && some.len() < list.len());
}

#[test]
fn graph_get_returns_the_graph_and_its_hash() {
    let (_, mut surface) = project("get");
    let got = value(&mut surface, "procgen_graph_get", json!({ "graph": GRAPH }));
    assert_eq!(got["json"]["nodes"].as_array().unwrap().len(), 2);
    assert!(got["content_hash"].is_string());
}

#[test]
fn validate_accepts_a_good_graph_and_lists_a_bad_one_s_errors() {
    let (_, mut surface) = project("validate");
    let good = value(
        &mut surface,
        "procgen_graph_validate",
        json!({ "graph": GRAPH }),
    );
    assert_eq!(good["ok"], true, "{good}");
    let bad = value(
        &mut surface,
        "procgen_graph_validate",
        json!({ "graph": "content/gen/broken.procgraph.ron" }),
    );
    assert_eq!(bad["ok"], false, "{bad}");
    assert!(!bad["errors"].as_array().unwrap().is_empty());
    // The JSON shape procgen_graph_get returns checks the same.
    let got = value(&mut surface, "procgen_graph_get", json!({ "graph": GRAPH }));
    let again = value(
        &mut surface,
        "procgen_graph_validate",
        json!({ "json": got["json"] }),
    );
    assert_eq!(again["ok"], true, "{again}");
}

#[test]
fn a_preview_gives_numbers_an_image_and_the_same_answer_twice() {
    let (_, mut surface) = project("preview");
    let first = preview(&mut surface, 7);
    let second = preview(&mut surface, 7);
    let a = value(&mut surface, "procgen_result", json!({ "eval_id": first }));
    let b = value(&mut surface, "procgen_result", json!({ "eval_id": second }));
    assert_eq!(a["outputs"], b["outputs"], "a run is deterministic");

    let height = output(&a, "1.height");
    assert_eq!(height["kind"], "heightfield");
    let detail = &height["detail"];
    assert!(detail["samples"].as_u64().unwrap() >= 64 * 64);
    assert!(detail["min"].as_f64().unwrap() < detail["max"].as_f64().unwrap());

    let points = output(&a, "2.points");
    assert_eq!(points["kind"], "points");
    assert!(points["detail"]["count"].as_u64().unwrap() > 0);

    let shown = call(
        &mut surface,
        "procgen_result",
        json!({ "eval_id": first, "image": "1.height" }),
    )
    .unwrap();
    let image = shown.images.first().expect("a PNG");
    let decoded = decode_png(&image.bytes).expect("decodes");
    assert!(decoded.width >= 64 && decoded.height >= 64);

    invalid(
        call(
            &mut surface,
            "procgen_result",
            json!({ "eval_id": first, "image": "2.points" }),
        ),
        "/image",
    );
    let other_seed = preview(&mut surface, 8);
    let c = value(
        &mut surface,
        "procgen_result",
        json!({ "eval_id": other_seed }),
    );
    assert_ne!(a["outputs"], c["outputs"], "the seed changes the result");
}

#[test]
fn a_tile_preview_covers_one_tile() {
    let (_, mut surface) = project("tile");
    let run = value(
        &mut surface,
        "procgen_preview",
        json!({ "graph": GRAPH, "outputs": ["1.height"], "tile": [1, -1], "resolution_m": 2.0 }),
    );
    let min = run["region"]["min_m"].as_array().unwrap().clone();
    let max = run["region"]["max_m"].as_array().unwrap().clone();
    assert!(
        min[0].as_f64().unwrap() > 0.0 && min[1].as_f64().unwrap() < 0.0,
        "{run}"
    );
    let width = max[0].as_f64().unwrap() - min[0].as_f64().unwrap();
    let depth = max[1].as_f64().unwrap() - min[1].as_f64().unwrap();
    assert_eq!(width, depth);
}

/// A tile whose samples would overflow an `i64` is refused, not wrapped or panicked on.
#[test]
fn a_tile_out_of_range_is_refused() {
    let (_, mut surface) = project("tile-range");
    for tile in [
        json!([i64::MAX, 0]),
        json!([0, i64::MIN]),
        json!([i64::MAX / 2, 1]),
    ] {
        invalid(
            call(
                &mut surface,
                "procgen_preview",
                json!({ "graph": GRAPH, "outputs": ["1.height"], "tile": tile }),
            ),
            "/tile",
        );
    }
}

/// A FIFO named as a graph opens without blocking and is refused by the handle check.
#[cfg(unix)]
#[test]
fn a_fifo_graph_is_refused_without_blocking() {
    let (root, mut surface) = project("fifo");
    let fifo = root.join("content/gen/pipe.procgraph.ron");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success());
    invalid(
        call(
            &mut surface,
            "procgen_graph_get",
            json!({ "graph": "content/gen/pipe.procgraph.ron" }),
        ),
        "/graph",
    );
}

#[test]
fn explain_traces_a_point_to_its_node() {
    let (_, mut surface) = project("explain");
    let id = preview(&mut surface, 3);
    let result = value(&mut surface, "procgen_result", json!({ "eval_id": id }));
    let first = &output(&result, "2.points")["detail"]["elements"][0];
    let element = first["id"].as_str().unwrap().to_string();
    let why = value(
        &mut surface,
        "procgen_explain",
        json!({ "element_id": element }),
    );
    assert_eq!(why["eval_id"], id);
    assert_eq!(why["output"], "2.points");
    assert_eq!(why["node"], 2);
    assert!(why["node_type"]
        .as_str()
        .unwrap()
        .starts_with("scatter.poisson"));
    assert_eq!(why["ground"], first["ground"]);
    assert_eq!(why["seed"], 3);
    assert!(why["params"].to_string().contains("spacing_m"), "{why}");

    match call(
        &mut surface,
        "procgen_explain",
        json!({ "element_id": "0123456789abcdef" }),
    ) {
        Err(ToolError::NotFound { .. }) => {}
        other => panic!("expected not found, got {other:?}"),
    }
    invalid(
        call(
            &mut surface,
            "procgen_explain",
            json!({ "element_id": "not hex" }),
        ),
        "/element_id",
    );
}

#[test]
fn only_the_last_runs_are_kept() {
    let (_, mut surface) = project("kept");
    let first = preview(&mut surface, 1);
    for seed in 0..MAX_EVALS as u64 {
        preview(&mut surface, 100 + seed);
    }
    match call(&mut surface, "procgen_result", json!({ "eval_id": first })) {
        Err(ToolError::NotFound { .. }) => {}
        other => panic!("expected the first run gone, got {other:?}"),
    }
}

#[test]
fn previews_are_bounded() {
    let (_, mut surface) = project("bounded");
    let side = (MAX_PREVIEW_SAMPLES as f64).sqrt() * 2.0;
    invalid(
        call(
            &mut surface,
            "procgen_preview",
            json!({ "graph": GRAPH, "outputs": ["1.height"], "bounds": { "min": [0, 0], "max": [side, side] } }),
        ),
        "/bounds",
    );
    invalid(
        call(
            &mut surface,
            "procgen_preview",
            json!({ "graph": GRAPH, "outputs": ["1.height"] }),
        ),
        "/bounds",
    );
    invalid(
        call(
            &mut surface,
            "procgen_preview",
            json!({ "graph": GRAPH, "outputs": ["9.height"], "bounds": { "min": [0, 0], "max": [8, 8] } }),
        ),
        "/outputs/0",
    );
}

#[test]
fn paths_stay_inside_the_project() {
    let (root, mut surface) = project("paths");
    invalid(
        call(
            &mut surface,
            "procgen_graph_get",
            json!({ "graph": "../x.procgraph.ron" }),
        ),
        "/graph",
    );
    invalid(
        call(
            &mut surface,
            "procgen_graph_get",
            json!({ "graph": "/etc/x.procgraph.ron" }),
        ),
        "/graph",
    );
    invalid(
        call(
            &mut surface,
            "procgen_graph_get",
            json!({ "graph": "content/gen/hills.txt" }),
        ),
        "/graph",
    );
    match call(
        &mut surface,
        "procgen_graph_get",
        json!({ "graph": "content/none.procgraph.ron" }),
    ) {
        Err(ToolError::NotFound { .. }) => {}
        other => panic!("expected not found, got {other:?}"),
    }
    #[cfg(unix)]
    {
        let outside = scratch("paths-outside");
        std::fs::write(outside.join("o.procgraph.ron"), HILLS).unwrap();
        std::os::unix::fs::symlink(
            outside.join("o.procgraph.ron"),
            root.join("content/gen/link.procgraph.ron"),
        )
        .unwrap();
        invalid(
            call(
                &mut surface,
                "procgen_graph_get",
                json!({ "graph": "content/gen/link.procgraph.ron" }),
            ),
            "/graph",
        );
        std::fs::create_dir_all(root.join("content/gen/dir.procgraph.ron")).unwrap();
        invalid(
            call(
                &mut surface,
                "procgen_graph_get",
                json!({ "graph": "content/gen/dir.procgraph.ron" }),
            ),
            "/graph",
        );
    }
}
