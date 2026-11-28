//! The registry's schema export (REFL-18): types, script types and functions as one JSON
//! document in path order, over generic fixtures. `EUC_BLESS=1` rewrites the golden.

use euc_reflect::{
    fn_info, FnId, Reflect, SchemaExport, ScriptTypeId, TypeRegistry, JSON_SCHEMA_DIALECT,
};
use serde_json::Value as Json;

pub mod fixture {
    use euc_reflect::{script_api, Reflect};

    /// A level between two bounds.
    #[script_api(stability = "stable", since = "0.4", attr(group = "meters"))]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    pub struct Meter {
        /// How full the meter is.
        #[reflect(hint(range(min = 0, max = 100), step = 5, unit = "pct"))]
        pub value: f32,
        #[reflect(default, hint(read_only, tooltip = "Upper bound"))]
        pub limit: f32,
    }

    #[script_api(resource)]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::Clock", version = 2)]
    pub struct Clock {
        pub ticks: i64,
    }

    #[script_api(event, stability = "internal")]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    pub enum Signal {
        Started,
        Stopped { code: i32 },
    }

    /// A tree node: holds itself through a list.
    #[derive(Reflect, Clone, Debug, PartialEq, Default)]
    pub struct Node {
        pub label: String,
        pub children: Vec<Node>,
        pub weight: Option<f64>,
    }

    #[derive(Reflect, Clone, Debug, PartialEq)]
    pub struct Pair(pub bool, pub Node);

    /// Something to call on a host the engine lends.
    #[derive(Debug, Default)]
    pub struct Host {
        pub calls: u32,
    }

    #[script_api(stability = "stable", since = "0.4", call)]
    impl Meter {
        /// Fills the meter by `amount`, up to its limit.
        pub fn fill(&mut self, amount: f32) {
            self.value = (self.value + amount).min(self.limit);
        }

        /// How full, from 0 to 1.
        #[script_api(stability = "experimental")]
        pub fn ratio(&self) -> f32 {
            self.value / self.limit
        }
    }

    /// Adds two numbers.
    #[script_api(stability = "stable", since = "0.4", attr(pure))]
    pub fn add(a: i64, b: i64) -> i64 {
        a + b
    }

    /// Counts a tree's nodes.
    #[script_api(path = "fixture::tree::count", call)]
    pub fn count(root: &Node, label: &str) -> i64 {
        let _ = label;
        1 + root
            .children
            .iter()
            .map(|child| count(child, ""))
            .sum::<i64>()
    }

    #[deprecated(since = "0.5.0", note = "use add")]
    #[script_api(since = "0.2")]
    pub fn sum(values: Vec<i64>) -> Option<i64> {
        Some(values.iter().sum())
    }

    #[script_api(call)]
    pub fn parse(text: String, #[script_api(context)] host: &mut Host) -> Result<Pair, String> {
        host.calls += 1;
        if text.is_empty() {
            return Err("empty".into());
        }
        Ok(Pair(true, Node::default()))
    }

    #[script_api]
    pub fn emit(signal: Signal) {
        let _ = signal;
    }
}

use fixture::{Clock, Meter, Signal};

/// Everything the fixtures mark, registered in the order given.
fn registry(reversed: bool) -> TypeRegistry {
    type Step = fn(&mut TypeRegistry);
    let mut steps: Vec<Step> = vec![
        |r| {
            r.register_script_type::<Meter>().unwrap();
        },
        |r| {
            r.register_script_type::<Clock>().unwrap();
        },
        |r| {
            r.register_script_type::<Signal>().unwrap();
        },
        |r| r.register_methods::<Meter>().unwrap(),
        |r| {
            r.register_fn(fn_info!(fixture::add)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::count)).unwrap();
        },
        |r| {
            #[allow(deprecated)]
            r.register_fn(fn_info!(fixture::sum)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::parse)).unwrap();
        },
        |r| {
            r.register_fn(fn_info!(fixture::emit)).unwrap();
        },
        |r| r.register::<f32>(),
    ];
    if reversed {
        steps.reverse();
    }
    let mut registry = TypeRegistry::new();
    for step in steps {
        step(&mut registry);
    }
    registry
}

fn export(registry: &TypeRegistry) -> Json {
    serde_json::from_str(&registry.schema_export().to_json()).unwrap()
}

fn paths(list: &Json) -> Vec<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap())
        .collect()
}

fn function<'a>(doc: &'a Json, path: &str) -> &'a Json {
    doc["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["path"] == path)
        .unwrap_or_else(|| panic!("no function {path}"))
}

#[test]
fn the_export_matches_its_golden() {
    let text = registry(false).schema_export().to_json();
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/schema_export.json");
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::write(&golden, &text).unwrap();
    }
    let expected = std::fs::read_to_string(&golden)
        .expect("tests/goldens/schema_export.json is missing; run with EUC_BLESS=1");
    assert_eq!(
        text, expected,
        "the schema export changed; if that is intended, bump SchemaExport::VERSION for a \
         shape change and rerun with EUC_BLESS=1"
    );
}

#[test]
fn the_same_registry_exports_the_same_bytes_whatever_the_registration_order() {
    let forward = registry(false).schema_export().to_json();
    assert_eq!(forward, registry(true).schema_export().to_json());
    assert_eq!(forward, registry(false).schema_export().to_json());
    assert!(forward.ends_with("}\n"));
}

#[test]
fn the_document_names_its_format_and_version() {
    let doc = export(&registry(false));
    assert_eq!(doc["format"], SchemaExport::FORMAT);
    assert_eq!(doc["version"], SchemaExport::VERSION);
    assert_eq!(SchemaExport::VERSION, 1);
}

#[test]
fn functions_and_script_types_list_in_path_order() {
    let registry = registry(true);
    let doc = export(&registry);
    let functions = paths(&doc["functions"]);
    let expected: Vec<String> = registry.functions().map(|f| f.path()).collect();
    assert_eq!(functions, expected);
    let mut sorted = functions.clone();
    sorted.sort_unstable();
    assert_eq!(functions, sorted);
    assert_eq!(
        functions,
        [
            "fixture::tree::count",
            "schema_export::fixture::Meter::fill",
            "schema_export::fixture::Meter::ratio",
            "schema_export::fixture::add",
            "schema_export::fixture::emit",
            "schema_export::fixture::parse",
            "schema_export::fixture::sum",
        ]
    );
    assert_eq!(
        paths(&doc["script_types"]),
        [
            "fixture::Clock",
            "schema_export::fixture::Meter",
            "schema_export::fixture::Signal"
        ]
    );
    let types = paths(&doc["types"]);
    let mut sorted = types.clone();
    sorted.sort_unstable();
    assert_eq!(types, sorted);
}

#[test]
fn a_function_entry_carries_its_path_id_signature_and_attrs() {
    let doc = export(&registry(false));
    let add = function(&doc, "schema_export::fixture::add");
    let info = fn_info!(fixture::add);
    assert_eq!(add["id"], info.id().to_string());
    assert_eq!(
        add["id"],
        FnId::of_path("schema_export::fixture::add").to_string()
    );
    assert_eq!(add["name"], "add");
    assert_eq!(add["owner"], Json::Null);
    assert_eq!(add["receiver"], "none");
    assert_eq!(add["signature"], info.signature());
    assert_eq!(add["stability"], "stable");
    assert_eq!(add["since"], "0.4");
    assert_eq!(add["doc"], "Adds two numbers.");
    assert_eq!(add["deprecated"], Json::Null);
    assert_eq!(add["fallible"], false);
    assert_eq!(add["callable"], false);
    assert_eq!(
        add["attrs"],
        serde_json::json!([
            { "key": "stability", "value": "stable" },
            { "key": "since", "value": "0.4" },
            { "key": "pure", "value": null },
        ])
    );
    assert_eq!(
        add["params"],
        serde_json::json!([
            { "name": "a", "type": "i64", "pass": "value", "schema": { "type": "integer" } },
            { "name": "b", "type": "i64", "pass": "value", "schema": { "type": "integer" } },
        ])
    );
    assert_eq!(
        add["returns"],
        serde_json::json!({ "type": "i64", "schema": { "type": "integer" } })
    );
}

#[test]
fn parameters_carry_their_types_schemas() {
    let doc = export(&registry(false));
    let node_ref = SchemaExport::schema_id(<fixture::Node as Reflect>::type_info());
    let count = function(&doc, "fixture::tree::count");
    assert_eq!(count["params"][0]["pass"], "ref");
    assert_eq!(
        count["params"][0]["schema"],
        serde_json::json!({ "$ref": node_ref })
    );
    // `&str` is recorded as `String` passed by `Ref`.
    assert_eq!(count["params"][1]["type"], "String");
    assert_eq!(count["params"][1]["pass"], "ref");
    assert_eq!(count["callable"], true);

    let sum = function(&doc, "schema_export::fixture::sum");
    assert_eq!(sum["params"][0]["type"], "Vec<i64>");
    assert_eq!(
        sum["params"][0]["schema"],
        serde_json::json!({ "type": "array", "items": { "type": "integer" } })
    );
    assert_eq!(sum["returns"]["type"], "Option<i64>");
    assert_eq!(
        sum["returns"]["schema"]["oneOf"][0]["properties"]["variant"]["const"],
        "Some"
    );
    assert_eq!(
        sum["deprecated"],
        serde_json::json!({ "since": "0.5.0", "note": "use add" })
    );

    let emit = function(&doc, "schema_export::fixture::emit");
    assert_eq!(emit["returns"], Json::Null);
    assert_eq!(
        emit["params"][0]["schema"]["$ref"],
        SchemaExport::schema_id(<Signal as Reflect>::type_info())
    );
}

#[test]
fn methods_fallible_returns_and_context_are_exported() {
    let doc = export(&registry(false));
    let fill = function(&doc, "schema_export::fixture::Meter::fill");
    assert_eq!(fill["owner"], "schema_export::fixture::Meter");
    assert_eq!(fill["receiver"], "mut");
    assert_eq!(fill["callable"], true);
    assert_eq!(fill["stability"], "stable");
    let ratio = function(&doc, "schema_export::fixture::Meter::ratio");
    assert_eq!(ratio["receiver"], "ref");
    assert_eq!(ratio["stability"], "experimental");

    let parse = function(&doc, "schema_export::fixture::parse");
    assert_eq!(parse["fallible"], true);
    assert_eq!(
        parse["signature"],
        "schema_export::fixture::parse(text: String) -> Result<schema_export::fixture::Pair>"
    );
    assert_eq!(parse["params"].as_array().unwrap().len(), 1);
    assert_eq!(
        parse["context"],
        serde_json::json!([{ "name": "host", "type": "Host", "pass": "mut" }])
    );
}

#[test]
fn a_script_type_entry_carries_its_kind_id_and_schema() {
    let doc = export(&registry(false));
    let clock = &doc["script_types"][0];
    assert_eq!(clock["path"], "fixture::Clock");
    assert_eq!(
        clock["id"],
        ScriptTypeId::of_path("fixture::Clock").to_string()
    );
    assert_eq!(clock["kind"], "resource");
    assert_eq!(clock["stability"], "experimental");
    assert_eq!(clock["since"], Json::Null);
    assert_eq!(
        clock["schema"],
        serde_json::json!({ "$ref": "euc://schema/fixture::Clock/2" })
    );

    let meter = &doc["script_types"][1];
    assert_eq!(meter["kind"], "value");
    assert_eq!(meter["stability"], "stable");
    assert_eq!(meter["since"], "0.4");
    assert_eq!(meter["doc"], "A level between two bounds.");
    assert_eq!(
        meter["attrs"][2],
        serde_json::json!({ "key": "group", "value": "meters" })
    );

    let signal = &doc["script_types"][2];
    assert_eq!(signal["kind"], "event");
    assert_eq!(signal["stability"], "internal");
}

#[test]
fn type_schemas_are_json_schema_with_stable_ids_and_hints() {
    let doc = export(&registry(false));
    let types = doc["types"].as_array().unwrap();
    let meter = types
        .iter()
        .find(|entry| entry["path"] == "schema_export::fixture::Meter")
        .unwrap();
    assert_eq!(meter["kind"], "struct");
    let schema = &meter["schema"];
    assert_eq!(schema["$schema"], JSON_SCHEMA_DIALECT);
    assert_eq!(
        schema["$id"],
        "euc://schema/schema_export::fixture::Meter/1"
    );
    assert_eq!(schema["title"], "Meter");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["required"], serde_json::json!(["value"]));
    let value = &schema["properties"]["value"];
    assert_eq!(value["type"], "number");
    assert_eq!(value["minimum"], 0.0);
    assert_eq!(value["maximum"], 100.0);
    assert_eq!(value["x-euc-step"], 5.0);
    assert_eq!(value["x-euc-unit"], "pct");
    assert_eq!(value["description"], "How full the meter is.");
    let limit = &schema["properties"]["limit"];
    assert_eq!(limit["readOnly"], true);
    assert_eq!(limit["description"], "Upper bound");

    let signal = types
        .iter()
        .find(|entry| entry["path"] == "schema_export::fixture::Signal")
        .unwrap();
    assert_eq!(signal["kind"], "enum");
    let variants = signal["schema"]["oneOf"].as_array().unwrap();
    assert_eq!(variants[0]["properties"]["variant"]["const"], "Started");
    assert_eq!(variants[0]["properties"]["payload"]["type"], "null");
    assert_eq!(
        variants[1]["properties"]["payload"]["properties"]["code"]["type"],
        "integer"
    );
}

#[test]
fn every_ref_resolves_to_a_listed_type_and_a_type_that_holds_itself_is_listed_once() {
    let doc = export(&registry(false));
    let ids: Vec<&str> = doc["types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["schema"]["$id"].as_str().unwrap())
        .collect();
    let mut refs = Vec::new();
    collect_refs(&doc, &mut refs);
    assert!(!refs.is_empty());
    for target in &refs {
        assert!(ids.contains(&target.as_str()), "`{target}` is not listed");
    }
    // `Node` and `Pair` are reached only through function signatures; `Node` holds itself.
    let node = "euc://schema/schema_export::fixture::Node/1";
    assert_eq!(ids.iter().filter(|id| **id == node).count(), 1);
    assert!(ids.contains(&"euc://schema/schema_export::fixture::Pair/1"));
    // A registered primitive is listed as itself; containers are never listed.
    assert!(ids.contains(&"euc://schema/f32/1"));
    assert!(!ids.iter().any(|id| id.starts_with("euc://schema/Vec/")));
}

fn collect_refs(value: &Json, out: &mut Vec<String>) {
    match value {
        Json::Object(map) => {
            if let Some(Json::String(target)) = map.get("$ref") {
                out.push(target.clone());
            }
            map.values().for_each(|inner| collect_refs(inner, out));
        }
        Json::Array(items) => items.iter().for_each(|inner| collect_refs(inner, out)),
        _ => {}
    }
}
