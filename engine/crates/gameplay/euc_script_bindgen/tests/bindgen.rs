//! SCRIPT-05: bindgen's schemas, docs and node descriptors over generic fixtures. The goldens
//! are in `tests/goldens/`; `EUC_BLESS=1` rewrites them.

use euc_verify_harness::ScratchDir;
use std::path::{Path, PathBuf};

use euc_reflect::{fn_info, FnId, TypeRegistry};
use euc_script::graph::GraphNode;
use euc_script::nodes::node_signature;
use euc_script::{ApiVersion, GraphCompiler, HostBindings, Literal, PinType, ScriptGraph};
use euc_script_bindgen::{Bindgen, Generated, StaleWhy, NODES_FORMAT};
use serde_json::Value as Json;

const API: ApiVersion = ApiVersion::new(1, 2);

pub mod fixture {
    use euc_ecs::Entity;
    use euc_reflect::{script_api, Reflect};

    /// A level between two bounds.
    #[script_api(component, stability = "stable", since = "1.0")]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::Meter")]
    pub struct Meter {
        /// How full the meter is.
        pub value: f32,
        /// The most it holds | a bar in a doc.
        pub limit: f32,
    }

    /// The fixed clock.
    #[script_api(resource)]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::Clock")]
    pub struct Clock {
        pub ticks: i64,
    }

    #[script_api(event, stability = "internal")]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::Signal")]
    pub enum Signal {
        Started,
        Stopped { code: i32 },
    }

    #[deprecated(since = "1.1.0", note = "use Meter")]
    #[script_api(since = "0.9")]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::Gauge")]
    pub struct Gauge(pub f64);

    /// What the host lends to functions that ask for it.
    #[derive(Debug, Default)]
    pub struct Host {
        pub calls: u32,
    }

    #[derive(Debug)]
    pub struct Refused;

    impl std::fmt::Display for Refused {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("refused")
        }
    }

    #[script_api(call)]
    impl Meter {
        /// Fills the meter.
        pub fn fill(&mut self, amount: f32) {
            self.value = (self.value + amount).min(self.limit);
        }
    }

    /// Adds two numbers.
    #[script_api(
        call,
        path = "fixture::math::add",
        stability = "stable",
        since = "1.0",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn add(a: i64, b: i32) -> i64 {
        a.wrapping_add(i64::from(b))
    }

    /// Scales by a factor.
    #[script_api(call, path = "fixture::math::scale", attr(capability = "ecs-read"))]
    pub fn scale(x: f64, by: f32) -> f64 {
        x * f64::from(by)
    }

    /// Whether a small count is even.
    #[script_api(
        call,
        path = "fixture::math::even",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn even(n: u8) -> bool {
        n.is_multiple_of(2)
    }

    /// Counts a call on the host.
    #[script_api(call, path = "fixture::host::count", attr(capability = "ecs-write"))]
    pub fn count(target: Entity, #[script_api(context)] host: &mut Host) -> Option<Entity> {
        host.calls += 1;
        Some(target)
    }

    /// Divides, or fails on zero.
    #[script_api(call, path = "fixture::math::div", attr(capability = "ecs-read"))]
    pub fn div(a: i64, b: i64) -> Result<i64, Refused> {
        if b == 0 {
            Err(Refused)
        } else {
            Ok(a / b)
        }
    }

    /// Forgets an entity.
    #[deprecated(since = "1.1.0", note = "use count")]
    #[script_api(
        call,
        path = "fixture::host::forget",
        since = "0.9",
        attr(capability = "ecs-write")
    )]
    pub fn forget(target: Option<Entity>, flag: bool) {
        let _ = (target, flag);
    }

    #[script_api(
        call,
        path = "fixture::host::debug_dump",
        stability = "internal",
        attr(capability = "log")
    )]
    pub fn debug_dump() {}

    /// A name no pin carries.
    #[script_api(call, path = "fixture::text::named", attr(capability = "ui"))]
    pub fn named(name: String) -> i64 {
        name.len() as i64
    }

    #[script_api(call, path = "fixture::math::bump", attr(capability = "ecs-write"))]
    pub fn bump(v: &mut i64) {
        *v += 1;
    }

    /// Listed for tools, not callable.
    #[script_api(path = "fixture::math::listed", attr(capability = "ecs-read"))]
    pub fn listed(a: i64) -> i64 {
        a
    }

    /// Emits a signal.
    #[script_api(call, path = "fixture::events::emit", attr(capability = "events"))]
    pub fn emit(signal: Signal) {
        let _ = signal;
    }
}

type Step = fn(&mut TypeRegistry);

fn steps() -> Vec<Step> {
    #[allow(deprecated)]
    let gauge: Step = |r| {
        r.register_script_type::<fixture::Gauge>().unwrap();
    };
    #[allow(deprecated)]
    let forget: Step = |r| {
        r.register_fn(fn_info!(fixture::forget)).unwrap();
    };
    vec![
        |r| {
            r.register_script_type::<fixture::Meter>().unwrap();
        },
        |r| {
            r.register_script_type::<fixture::Clock>().unwrap();
        },
        |r| {
            r.register_script_type::<fixture::Signal>().unwrap();
        },
        gauge,
        |r| {
            r.register_methods::<fixture::Meter>().unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::add)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::scale)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::even)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::count)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::div)).unwrap();
        },
        forget,
        |r| {
            r.register_fn(fn_info!(fixture::debug_dump)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::named)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::bump)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::listed)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::emit)).unwrap();
        },
    ]
}

/// Everything the fixtures mark, registered in order or reversed.
fn registry(reversed: bool) -> TypeRegistry {
    let mut steps = steps();
    if reversed {
        steps.reverse();
    }
    let mut registry = TypeRegistry::new();
    for step in steps {
        step(&mut registry);
    }
    registry
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

/// A fresh, empty directory of this call's own under cargo's per-test scratch space, removed
/// when it drops (VER-35).
fn scratch(name: &str) -> ScratchDir {
    euc_verify_harness::scratch_dir_in(
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join("euc_script_bindgen"),
        name,
    )
}

fn nodes_json(bindgen: &Bindgen<'_>) -> Json {
    serde_json::from_str(&bindgen.nodes()).unwrap()
}

#[test]
fn the_goldens_match() {
    let registry = registry(false);
    let generated = Bindgen::new(&registry, API)
        .with_title("Fixture script API")
        .generate();
    if let Err(stale) = generated.sync(&goldens()) {
        panic!("{stale}");
    }
}

#[test]
fn schemas_are_the_reflection_export() {
    let registry = registry(false);
    let bindgen = Bindgen::new(&registry, API);
    assert_eq!(bindgen.schemas(), registry.schema_export().to_json());
    assert_eq!(
        bindgen.generate().file(Generated::SCHEMAS),
        Some(bindgen.schemas().as_str())
    );
}

#[test]
fn output_does_not_depend_on_registration_order() {
    let forward = registry(false);
    let backward = registry(true);
    assert_eq!(
        Bindgen::new(&forward, API).generate(),
        Bindgen::new(&backward, API).generate()
    );
}

#[test]
fn the_catalogue_is_what_add_registry_adds() {
    let registry = registry(true);
    let bindgen = Bindgen::new(&registry, API);
    let mut bindings = HostBindings::<fixture::Host>::new(API);
    let refused = bindings.add_registry(&registry, euc_script::lend_self::<fixture::Host>);
    assert_eq!(&bindgen.script_api(), bindings.api());
    // add_registry skips functions not marked `call` silently; bindgen lists them too.
    let ours: Vec<String> = bindgen
        .refused()
        .into_iter()
        .filter(|refusal| refusal.path != "fixture::math::listed")
        .map(|refusal| refusal.path)
        .collect();
    let theirs: Vec<String> = refused.into_iter().map(|(path, _)| path).collect();
    assert_eq!(ours, theirs);
}

#[test]
fn descriptor_pins_are_the_type_checkers() {
    let registry = registry(false);
    let bindgen = Bindgen::new(&registry, API);
    let api = bindgen.script_api();
    let doc = nodes_json(&bindgen);
    assert_eq!(doc["format"], NODES_FORMAT);
    assert_eq!(doc["api_version"], "1.2");
    let nodes = doc["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), api.items().count());
    for node in nodes {
        // The node as stored in a graph, rebuilt from the descriptor alone.
        let stored: GraphNode = serde_json::from_value(serde_json::json!({
            "id": 7,
            "kind": node["kind"],
            "params": node["params"],
        }))
        .unwrap();
        let signature = node_signature(&stored, &api, &[]).unwrap();
        let pins = |list: &[(String, PinType)]| -> Json {
            list.iter()
                .map(|(name, ty)| serde_json::json!({ "name": name, "type": ty.name() }))
                .collect()
        };
        assert_eq!(node["inputs"], pins(&signature.inputs), "{}", node["path"]);
        assert_eq!(
            node["outputs"],
            pins(&signature.outputs),
            "{}",
            node["path"]
        );
        assert_eq!(node["pure"], signature.pure);
    }
    let add = nodes
        .iter()
        .find(|node| node["path"] == "fixture::math::add")
        .unwrap();
    assert_eq!(add["pure"], true);
    assert_eq!(add["category"], "fixture::math");
    assert_eq!(add["stability"], "stable");
    assert_eq!(add["since"], "1.0");
    let count = nodes
        .iter()
        .find(|node| node["path"] == "fixture::host::count")
        .unwrap();
    // The context parameter has no pin.
    let inputs: Vec<&str> = count["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pin| pin["name"].as_str().unwrap())
        .collect();
    assert_eq!(inputs, ["in", "target"]);
}

#[test]
fn a_graph_built_from_descriptors_compiles() {
    let registry = registry(false);
    let bindgen = Bindgen::new(&registry, API);
    let api = bindgen.script_api();
    // A tick feeds `add` into `scale`, whose result `count` ignores: every edge typed by the
    // descriptors' pins.
    let mut graph = ScriptGraph::new(API);
    let text = |s: &str| Literal::Text(s.to_string());
    let tick = graph.add("event.tick");
    let add = graph.add_with("host.call", &[("item", text("fixture::math::add"))]);
    let scale = graph.add_with("host.call", &[("item", text("fixture::math::scale"))]);
    graph.set_default(add, "a", Literal::Int(1));
    graph.set_default(add, "b", Literal::Int(2));
    graph.set_default(scale, "by", Literal::Float(0.5));
    graph.connect(tick, "then", scale, "in");
    graph.connect(add, "result", scale, "x");
    if let Err(diagnostics) = GraphCompiler::compile(&graph, &api) {
        panic!("{diagnostics:?}");
    }
}

#[test]
fn refused_functions_say_why() {
    let registry = registry(false);
    let bindgen = Bindgen::new(&registry, API);
    let refused = bindgen.refused();
    let reason = |path: &str| {
        refused
            .iter()
            .find(|refusal| refusal.path == path)
            .map(|refusal| refusal.reason.clone())
            .unwrap_or_else(|| panic!("{path} was not refused"))
    };
    assert!(reason("fixture::Meter::fill").contains("method with `self`"));
    assert!(reason("fixture::math::bump").contains("`&mut`"));
    assert!(reason("fixture::text::named").contains("no pin carries"));
    assert!(reason("fixture::events::emit").contains("no pin carries"));
    assert!(reason("fixture::math::listed").contains("not marked `#[script_api(call)]`"));
    let paths: Vec<&str> = refused
        .iter()
        .map(|refusal| refusal.path.as_str())
        .collect();
    let mut sorted = paths.clone();
    sorted.sort_unstable();
    assert_eq!(paths, sorted, "refusals are in path order");
    let docs = bindgen.docs();
    assert!(docs.contains("Graphs: not callable: it is a method with `self`"));
    let nodes = nodes_json(&bindgen);
    assert_eq!(nodes["refused"].as_array().unwrap().len(), refused.len());
}

#[test]
fn ids_are_the_fn_ids() {
    let registry = registry(false);
    let nodes = nodes_json(&Bindgen::new(&registry, API));
    let entries = nodes["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .chain(nodes["refused"].as_array().unwrap());
    let mut seen = 0;
    for entry in entries {
        let path = entry["path"].as_str().unwrap();
        let id = FnId::of_path(path);
        assert_eq!(entry["id"], format!("{:016x}", id.0), "{path}");
        assert_eq!(
            entry["id"],
            registry.function(path).unwrap().id().to_string()
        );
        seen += 1;
    }
    assert_eq!(seen, registry.function_count());
}

#[test]
fn an_empty_registry_generates_empty_documents() {
    let registry = TypeRegistry::new();
    let bindgen = Bindgen::new(&registry, ApiVersion::new(0, 1));
    assert_eq!(
        bindgen.nodes(),
        "{\n  \"api_version\": \"0.1\",\n  \"format\": \"euc.script.node_descriptors\",\n  \"nodes\": [],\n  \"refused\": [],\n  \"version\": 1\n}\n"
    );
    let docs = bindgen.docs();
    assert!(docs.starts_with(euc_script_bindgen::BANNER));
    assert!(docs.contains("API version 0.1. 0 script types, 0 functions, 0 callable from graphs."));
    assert!(docs.ends_with("None.\n"));
    // An empty package still has its fixed shape: `types`, the nine groups and the world.
    let wit = bindgen.wit();
    assert!(wit.starts_with(euc_script_bindgen::WIT_BANNER));
    assert!(wit.contains("package euc:game@0.1.0;"));
    for group in euc_script_bindgen::CAPABILITY_GROUPS {
        assert!(wit.contains(&format!("interface {group} {{}}")), "{group}");
        assert!(wit.contains(&format!("    import {group};")), "{group}");
    }
    assert!(!wit.contains("Not in this package"));
    euc_script_bindgen::check_wit(&wit).unwrap();
    assert!(bindgen.wit_refused().is_empty());
}

#[test]
fn check_reports_missing_and_differing_files() {
    let registry = registry(false);
    let generated = Bindgen::new(&registry, API).generate();
    let dir = scratch("stale");
    let err = generated.check(&dir).unwrap_err();
    assert_eq!(err.files.len(), 4);
    assert!(err.files.iter().all(|file| file.why == StaleWhy::Missing));
    generated.write(&dir).unwrap();
    let docs = dir.join(Generated::DOCS);
    let text = std::fs::read_to_string(&docs).unwrap();
    let mut lines: Vec<&str> = text.lines().collect();
    lines[4] = "edited by hand";
    std::fs::write(&docs, lines.join("\n") + "\n").unwrap();
    let err = generated.check(&dir).unwrap_err();
    assert_eq!(err.files.len(), 1);
    assert_eq!(err.files[0].name, Generated::DOCS);
    assert_eq!(err.files[0].why, StaleWhy::Differs { line: 5 });
    let message = err.to_string();
    assert!(
        message.contains("script_api.md: differs from line 5"),
        "{message}"
    );
    assert!(message.contains("EUC_BLESS=1"), "{message}");
}

#[test]
fn write_then_check_is_clean() {
    let registry = registry(false);
    let generated = Bindgen::new(&registry, API).generate();
    let base = scratch("clean");
    let dir = base.join("nested");
    generated.write(&dir).unwrap();
    generated.check(&dir).unwrap();
    for (name, text) in generated.files() {
        assert_eq!(&std::fs::read_to_string(dir.join(name)).unwrap(), text);
        assert!(text.ends_with('\n') && !text.ends_with("\n\n"), "{name}");
        assert!(!text.contains('\r'), "{name}");
    }
}

#[test]
fn files_bindgen_does_not_write_are_ignored() {
    let registry = registry(false);
    let generated = Bindgen::new(&registry, API).generate();
    let dir = scratch("others");
    std::fs::write(dir.join("README.md"), "kept\n").unwrap();
    generated.write(&dir).unwrap();
    generated.check(&dir).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("README.md")).unwrap(),
        "kept\n"
    );
}
