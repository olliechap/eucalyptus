//! The engine's script API (SCRIPT-22): the checked-in bindgen output is fresh, the same for
//! any registration order, and every engine function is callable from a graph; the reflected
//! wind functions give the `world.wind` node's bits; the WIT package (SCRIPT-21) holds every
//! engine function in its capability group and passes the checker.

use std::path::PathBuf;

use euc_ecs::{World, WorldDesc};
use euc_math::Vec3;
use euc_reflect::{Stability, TypeRegistry};
use euc_script::nodes::node_signature;
use euc_script::{
    lend_self, GraphCompiler, HostBindings, Literal, PinType, ScriptGraph, ScriptHost,
    ScriptModuleId, TickEnv, Value,
};
use euc_script_bindgen::{check_wit, wit_name, Bindgen, Generated, CAPABILITY_ATTR};
use euc_script_engine_api::{
    engine_registry, generate, ADOPTERS, API_DIR, ENGINE_API_TITLE, ENGINE_API_VERSION,
};
use euc_weather::{WindField, WindProfile, WorldClock};
use serde_json::Value as Json;

fn api_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(API_DIR)
}

fn generate_from(registry: &TypeRegistry) -> Generated {
    Bindgen::new(registry, ENGINE_API_VERSION)
        .with_title(ENGINE_API_TITLE)
        .generate()
}

#[test]
fn the_checked_in_api_is_fresh() {
    if let Err(stale) = generate().sync(&api_dir()) {
        panic!("{stale}");
    }
}

#[test]
fn the_wit_package_passes_the_checker() {
    let checked_in = std::fs::read_to_string(api_dir().join(Generated::WIT)).unwrap();
    if let Err(e) = check_wit(&checked_in) {
        panic!("{}: {e}", Generated::WIT);
    }
    assert!(checked_in.contains("package euc:game@0.1.0;"));
}

#[test]
fn every_engine_function_is_in_the_wit_package() {
    let registry = engine_registry();
    let bindgen = Bindgen::new(&registry, ENGINE_API_VERSION);
    let refused = bindgen.wit_refused();
    assert!(refused.is_empty(), "{refused:?}");
    let wit = bindgen.wit();
    for info in registry.functions() {
        let group = info
            .attr(CAPABILITY_ATTR)
            .flatten()
            .unwrap_or_else(|| panic!("{} has no capability group", info.path()));
        let name = wit_name(&info.path()).unwrap();
        // The function is declared inside its group's interface.
        let start = wit
            .find(&format!("\ninterface {group} {{"))
            .unwrap_or_else(|| panic!("no interface {group}"));
        let end = start + wit[start..].find("\n}\n").unwrap();
        assert!(
            wit[start..end].contains(&format!("    {name}: func(")),
            "{} is not in `{group}`",
            info.path()
        );
    }
}

#[test]
fn registration_order_does_not_change_the_output() {
    let mut reversed = TypeRegistry::new();
    for (_, register) in ADOPTERS.iter().rev() {
        register(&mut reversed).unwrap();
    }
    // Registering everything twice changes nothing either.
    for (_, register) in ADOPTERS {
        register(&mut reversed).unwrap();
    }
    assert_eq!(generate_from(&reversed).files(), generate().files());
}

#[test]
fn every_engine_function_is_graph_callable() {
    let registry = engine_registry();
    let bindgen = Bindgen::new(&registry, ENGINE_API_VERSION);
    let refused = bindgen.refused();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(
        bindgen.script_api().items().count(),
        registry.function_count()
    );
    let mut bindings = HostBindings::<World>::new(ENGINE_API_VERSION);
    let refused = bindings.add_registry(&registry, lend_self::<World>);
    assert!(refused.is_empty(), "{refused:?}");
}

/// The exact `Stable` items: promoting one changes this test, and its crate owner reviews it.
#[test]
fn stable_items_are_listed() {
    let registry = engine_registry();
    let mut stable: Vec<String> = registry
        .functions()
        .filter(|f| f.stability() == Stability::Stable)
        .map(|f| format!("fn {}", f.path()))
        .collect();
    stable.extend(
        registry
            .script_types()
            .filter(|t| t.stability() == Stability::Stable)
            .map(|t| format!("type {}", t.path())),
    );
    assert_eq!(stable, ["fn euc_weather::time::seconds"]);
    // Every reader is a pure node; only `revive` changes the world.
    let impure: Vec<String> = registry
        .functions()
        .filter(|f| f.attr("pure").is_none())
        .map(|f| f.path())
        .collect();
    assert_eq!(impure, ["euc_gameplay::damage::revive"]);
    assert!(registry
        .functions()
        .all(|f| f.stability() != Stability::Stable || f.since().is_some()));
}

fn pins(list: &[(String, PinType)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(name, ty)| (name.clone(), ty.name().to_string()))
        .collect()
}

fn json_pins(list: &Json) -> Vec<(String, String)> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["name"].as_str().unwrap().to_string(),
                p["type"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn descriptors_are_what_the_engine_bindings_give() {
    let registry = engine_registry();
    let mut bindings = HostBindings::<World>::new(ENGINE_API_VERSION);
    assert!(bindings
        .add_registry(&registry, lend_self::<World>)
        .is_empty());
    let generated = generate();
    let nodes: Json = serde_json::from_str(generated.file(Generated::NODES).unwrap()).unwrap();
    let nodes = nodes["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), registry.function_count());
    let mut g = ScriptGraph::new(ENGINE_API_VERSION);
    for node in nodes {
        let item = node["params"]["item"].as_str().unwrap();
        assert!(registry.function(item).is_some(), "{item}");
        let id = g.add_with("host.call", &[("item", text(item))]);
        let sig = node_signature(g.node(id).unwrap(), bindings.api(), &[]).unwrap();
        assert_eq!(pins(&sig.inputs), json_pins(&node["inputs"]), "{item}");
        assert_eq!(pins(&sig.outputs), json_pins(&node["outputs"]), "{item}");
    }
}

fn text(s: &str) -> Literal {
    Literal::Text(s.to_string())
}

/// tick -> v, s, g from the wind at variables `pos` and `alt`: through the `world.wind` node
/// when `reflected` is false, else through the reflected `euc_weather::wind::*` calls.
fn wind_graph(reflected: bool) -> ScriptGraph {
    let mut g = ScriptGraph::new(ENGINE_API_VERSION);
    g.add_variable("pos", PinType::Vec3, None);
    g.add_variable("alt", PinType::Float, None);
    g.add_variable("v", PinType::Vec3, None);
    g.add_variable("s", PinType::Float, None);
    g.add_variable("gust", PinType::Float, None);
    let tick = g.add("event.tick");
    let pos = g.add_with("var.get", &[("name", text("pos"))]);
    let alt = g.add_with("var.get", &[("name", text("alt"))]);
    let set_v = g.add_with("var.set", &[("name", text("v"))]);
    let set_s = g.add_with("var.set", &[("name", text("s"))]);
    let set_g = g.add_with("var.set", &[("name", text("gust"))]);
    g.connect(tick, "then", set_v, "in");
    g.connect(set_v, "then", set_s, "in");
    g.connect(set_s, "then", set_g, "in");
    if reflected {
        // Pure reflected reads, one per output, as the node gives all three at once.
        for (item, set) in [
            ("euc_weather::wind::velocity", set_v),
            ("euc_weather::wind::speed", set_s),
            ("euc_weather::wind::gust", set_g),
        ] {
            let call = g.add_with("host.call", &[("item", text(item))]);
            g.connect(pos, "value", call, "position");
            g.connect(alt, "value", call, "altitude_m");
            g.connect(call, "result", set, "value");
        }
    } else {
        let wind = g.add("world.wind");
        g.connect(pos, "value", wind, "position");
        g.connect(alt, "value", wind, "altitude");
        g.connect(wind, "velocity", set_v, "value");
        g.connect(wind, "speed", set_s, "value");
        g.connect(wind, "gust", set_g, "value");
    }
    g
}

fn outputs(host: &ScriptHost, id: ScriptModuleId) -> [Value; 3] {
    ["v", "s", "gust"].map(|name| host.variable(id, name).unwrap())
}

#[test]
fn world_wind_node_and_reflected_wind_agree() {
    let registry = engine_registry();
    let mut bindings = HostBindings::<World>::new(ENGINE_API_VERSION);
    assert!(bindings
        .add_registry(&registry, lend_self::<World>)
        .is_empty());
    let node = GraphCompiler::compile(&wind_graph(false), bindings.api()).unwrap();
    let reflected = GraphCompiler::compile(&wind_graph(true), bindings.api()).unwrap();
    let mut host = ScriptHost::new();
    let node_id = host.load_graph(&node).unwrap();
    let reflected_id = host.load_graph(&reflected).unwrap();

    let field = WindField::new(WindProfile {
        gust_strength: 0.5,
        turbulence_strength: 0.25,
        seed: 11,
        ..WindProfile::default()
    })
    .unwrap();
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(field.clone());
    let mut tick = 0;
    let mut windy = 0;
    for seconds in [0.0, 2.5, 97.125, 3_600.0, 86_400.0 * 40.0 + 0.75] {
        world.insert_resource(WorldClock::new(seconds, 1.0));
        for altitude in [0.0, 0.5, 3.0, 12.0, 150.0] {
            for x in [-1_250.5f32, 0.0, 33.25, 4_096.0] {
                let pos = Vec3::new(x, 20.0, x * 0.5 - 7.0);
                for id in [node_id, reflected_id] {
                    host.set_variable(id, "pos", Value::Vec3(pos)).unwrap();
                    host.set_variable(id, "alt", Value::Float(altitude))
                        .unwrap();
                }
                let env = TickEnv {
                    tick,
                    dt: 1.0 / 60.0,
                    game_seconds: seconds,
                    wind: Some(&field),
                };
                let report = host.tick(&mut world, &mut bindings, &env);
                assert!(report.faults.is_empty(), "{:?}", report.faults);
                tick += 1;
                let (a, b) = (outputs(&host, node_id), outputs(&host, reflected_id));
                assert_eq!(a, b, "at {pos:?}, {altitude} m, {seconds} s");
                if a[1] != Value::Float(0.0) {
                    windy += 1;
                }
            }
        }
    }
    assert!(windy > 0, "the sweep sampled some wind");
}
