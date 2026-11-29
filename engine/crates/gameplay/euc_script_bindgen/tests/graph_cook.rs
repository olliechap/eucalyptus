//! SCRIPT-24: a graph set's modules are cooked through the step runner's cache, so an
//! unchanged graph is a cache hit and an edited graph is the only one emitted again, and the
//! shipping check refuses a set whose compiled code is missing or stale, naming the graph and
//! the fingerprint its module came from.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_script::{ApiVersion, GraphCompiler, Literal, PinType, ScriptApi, ScriptGraph};
use euc_script_bindgen::{GraphSet, StaleShipped, GRAPHS_LOCK, GRAPHS_MANIFEST};
use euc_verify_harness::ScratchDir;

const API: ApiVersion = ApiVersion::new(1, 0);

fn scratch(name: &str) -> ScratchDir {
    euc_verify_harness::scratch_dir_in(
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join("euc_script_bindgen"),
        name,
    )
}

/// A graph that adds `step` to an `Int` counter every tick.
fn counter(step: i64) -> String {
    let mut g = ScriptGraph::new(API);
    g.add_variable("count", PinType::Int, Some(Literal::Int(0)));
    let tick = g.add("event.tick");
    let get = g.add_with("var.get", &[("name", Literal::Text("count".into()))]);
    let add = g.add("int.add");
    g.connect(get, "value", add, "a");
    g.set_default(add, "b", Literal::Int(step));
    let set = g.add_with("var.set", &[("name", Literal::Text("count".into()))]);
    g.connect(tick, "then", set, "in");
    g.connect(add, "result", set, "value");
    g.to_ron().unwrap()
}

/// A project with a manifest at `scripts/graphs.ron` listing `door` and `lift`, emitting into
/// `src/graphs`.
fn project(dir: &Path) -> GraphSet {
    let scripts = dir.join("scripts");
    fs::create_dir_all(&scripts).unwrap();
    fs::write(scripts.join("door.mgraph"), counter(1)).unwrap();
    fs::write(scripts.join("lift.mgraph"), counter(2)).unwrap();
    fs::write(
        scripts.join(GRAPHS_MANIFEST),
        r#"(
    context: "crate::GameCtx",
    out: "../src/graphs",
    content_root: Some(".."),
    graphs: { "door": "door.mgraph", "lift": "lift.mgraph" },
)
"#,
    )
    .unwrap();
    GraphSet::load(&scripts.join(GRAPHS_MANIFEST)).unwrap()
}

fn runner(dir: &Path) -> StepRunner {
    let ddc = DerivedDataCache::open(&dir.join("ddc"), 1 << 26).unwrap();
    StepRunner::new(Arc::new(ddc))
}

fn hits(build: &euc_script_bindgen::GraphBuild) -> Vec<(String, bool)> {
    build
        .graphs
        .iter()
        .map(|g| (g.name.clone(), g.cache_hit))
        .collect()
}

#[test]
fn an_unchanged_graph_is_a_cache_hit_and_an_edited_one_alone_is_emitted_again() {
    let dir = scratch("graph_cook_cache");
    let set = project(&dir);
    let runner = runner(&dir);
    let api = ScriptApi::new(API);
    let first = set.build(set.rust_graphs(), &api, &runner).unwrap();
    assert_eq!(
        hits(&first),
        [("door".into(), false), ("lift".into(), false)]
    );
    assert_eq!(first.emitted(), 2);
    // The cooked files are the bytes the uncached path writes.
    let mut uncached = set.rust_graphs();
    for name in ["door", "lift"] {
        let text = fs::read_to_string(set.source_path(name).unwrap()).unwrap();
        let graph = ScriptGraph::load(&format!("scripts/{name}.mgraph"), &text).unwrap();
        uncached
            .add(name, &GraphCompiler::compile(&graph, &api).unwrap())
            .unwrap();
    }
    let plain = uncached.generate();
    for (name, text) in plain.files() {
        if name != GRAPHS_LOCK {
            assert_eq!(first.generated.file(name), Some(text.as_str()), "{name}");
        }
    }
    // The module records the asset id of its path under the content root.
    let door = first.generated.file("door.rs").unwrap();
    let id = euc_asset_db::AssetId::from_path("scripts/door.mgraph");
    assert!(door.contains(&format!("{:032x}", id.0)), "{door}");

    let again = set.build(set.rust_graphs(), &api, &runner).unwrap();
    assert_eq!(hits(&again), [("door".into(), true), ("lift".into(), true)]);
    assert_eq!(again.generated, first.generated);

    fs::write(set.source_path("lift").unwrap(), counter(3)).unwrap();
    let edited = set.build(set.rust_graphs(), &api, &runner).unwrap();
    assert_eq!(
        hits(&edited),
        [("door".into(), true), ("lift".into(), false)]
    );
    assert_eq!(
        edited.generated.file("door.rs"),
        first.generated.file("door.rs")
    );
    assert_ne!(
        edited.generated.file("lift.rs"),
        first.generated.file("lift.rs")
    );
    let stats = runner.stats();
    assert_eq!((stats.cooked, stats.cached), (3, 3), "{stats:?}");
}

#[test]
fn the_emit_step_cooks_the_same_bytes_twice() {
    let dir = scratch("graph_cook_double");
    let set = project(&dir);
    let runner = runner(&dir).with_verify_pct(100).with_workers(3);
    let api = ScriptApi::new(API);
    let first = set.build(set.rust_graphs(), &api, &runner).unwrap();
    let again = set.build(set.rust_graphs(), &api, &runner).unwrap();
    assert_eq!(first.generated, again.generated);
    assert_eq!(runner.stats().mismatches, 0);
    assert!(runner.stats().verified >= 4, "{:?}", runner.stats());
}

fn stale(set: &GraphSet) -> Vec<StaleShipped> {
    set.check_shipping().unwrap_err().stale
}

#[test]
fn the_shipping_check_refuses_missing_and_stale_modules_by_graph_and_fingerprint() {
    let dir = scratch("graph_cook_ship");
    let set = project(&dir);
    let runner = runner(&dir);
    let api = ScriptApi::new(API);
    let out = set.out_dir();
    // Never built: the whole set is refused.
    let never = stale(&set);
    assert!(never[0].why.contains("never built"), "{never:?}");

    let build = set.build(set.rust_graphs(), &api, &runner).unwrap();
    build.generated.write(&out).unwrap();
    assert_eq!(set.check_shipping(), Ok(2));
    let lift_fp = format!(
        "{:#018x}",
        build
            .graphs
            .iter()
            .find(|g| g.name == "lift")
            .unwrap()
            .fingerprint
    );

    // An edited source: named with the fingerprint its module was emitted from.
    fs::write(set.source_path("lift").unwrap(), counter(5)).unwrap();
    let edited = set.check_shipping().unwrap_err();
    assert_eq!(edited.stale.len(), 1, "{edited}");
    assert_eq!(edited.stale[0].graph.as_deref(), Some("lift"));
    assert_eq!(
        edited.stale[0].fingerprint.as_deref(),
        Some(lift_fp.as_str())
    );
    let message = edited.to_string();
    assert!(
        message.contains(&format!(
            "graph `lift` (fingerprint {lift_fp}) (lift.mgraph) changed"
        )),
        "{message}"
    );
    assert!(
        message.contains("does not fall back to the interpreter"),
        "{message}"
    );

    // Built again, it passes; a module edited by hand or removed fails.
    set.build(set.rust_graphs(), &api, &runner)
        .unwrap()
        .generated
        .write(&out)
        .unwrap();
    assert_eq!(set.check_shipping(), Ok(2));
    let door = out.join("door.rs");
    let text = fs::read_to_string(&door).unwrap();
    fs::write(&door, text.replace("Generated", "Edited")).unwrap();
    assert!(stale(&set)[0].why.contains("door.rs is not the module"));
    fs::remove_file(&door).unwrap();
    assert!(stale(&set)[0].why.contains("door.rs is missing"));
    fs::write(&door, &text).unwrap();
    assert_eq!(set.check_shipping(), Ok(2));

    // CRLF line endings, as a Windows checkout may write them, are the same files.
    fs::write(&door, text.replace('\n', "\r\n")).unwrap();
    assert_eq!(set.check_shipping(), Ok(2));

    // A lock from another back end version, or a graph the manifest no longer lists.
    let lock_path = out.join(GRAPHS_LOCK);
    let lock = fs::read_to_string(&lock_path).unwrap();
    fs::write(
        &lock_path,
        lock.replace(
            &format!("emit_version: {}", euc_script::EMIT_VERSION),
            "emit_version: 0",
        ),
    )
    .unwrap();
    assert!(stale(&set)[0].why.contains("back end version 0"));
    fs::write(&lock_path, &lock).unwrap();
    let manifest = set.path().to_path_buf();
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, text.replace(r#", "lift": "lift.mgraph""#, "")).unwrap();
    let fewer = GraphSet::load(&manifest).unwrap();
    let why = stale(&fewer);
    assert_eq!(why[0].graph.as_deref(), Some("lift"));
    assert!(why[0].why.contains("no longer in the manifest"), "{why:?}");

    // A graph added to the manifest that was never built has no module.
    fs::write(
        &manifest,
        text.replace(
            r#""lift": "lift.mgraph""#,
            r#""lift": "lift.mgraph", "gate": "door.mgraph""#,
        ),
    )
    .unwrap();
    let more = GraphSet::load(&manifest).unwrap();
    let why = stale(&more);
    assert_eq!(why[0].graph.as_deref(), Some("gate"));
    assert!(why[0].why.contains("has no compiled module"), "{why:?}");
}

#[test]
fn a_graph_that_does_not_compile_fails_the_build_by_name() {
    let dir = scratch("graph_cook_bad");
    let set = project(&dir);
    fs::write(set.source_path("door").unwrap(), "not ron").unwrap();
    let err = set
        .build(set.rust_graphs(), &ScriptApi::new(API), &runner(&dir))
        .unwrap_err();
    assert!(err.starts_with("graph `door`"), "{err}");
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let call = g.add_with("host.call", &[("item", Literal::Text("game::nope".into()))]);
    g.connect(tick, "then", call, "in");
    fs::write(set.source_path("door").unwrap(), g.to_ron().unwrap()).unwrap();
    let err = set
        .build(set.rust_graphs(), &ScriptApi::new(API), &runner(&dir))
        .unwrap_err();
    assert!(err.contains("does not compile"), "{err}");
    assert!(GraphSet::parse(Path::new("graphs.ron"), "(context: \"x\")").is_err());
}
