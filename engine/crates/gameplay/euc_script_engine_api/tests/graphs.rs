//! SCRIPT-06: graphs over every engine script API function, compiled to Rust that calls each
//! function by its Rust path with the ECS `World` lent as itself, give what the interpreter gives
//! through `FnInfo::call`: the same variables, registers, world changes and faults, over wind
//! positions and altitudes, clock times, entities and attribute indices. The compiled code is
//! checked in under `tests/graphs/` and kept fresh by `engine_graphs_are_fresh`; since SCRIPT-24
//! the graphs' sources are the set under `graphs/`, which `graphs()` builds.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_verify_harness::ScratchDir;

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::{AttributeDef, AttributeSet, AttributeSetDef, DamageTaker, LifeState};
use euc_math::Vec3;
use euc_script::{
    FaultPolicy, GraphBackend, GraphCompiler, GraphProgram, HostBindings, Literal, PinType,
    ScriptGraph, ScriptHost, ScriptSettings, TickEnv, Value, WriteBack,
};
use euc_script_engine_api::{
    build_engine_graphs, engine_bindings, engine_graph_set, engine_registry, engine_rust_graphs,
    ENGINE_API_VERSION,
};
use euc_weather::{WindField, WindProfile, WorldClock};

#[path = "graphs/mod.rs"]
mod compiled;

fn text(s: &str) -> Literal {
    Literal::Text(s.to_string())
}

fn bindings() -> HostBindings<World> {
    engine_bindings()
}

/// A pure call node of `item` with its inputs linked from `inputs`.
fn call(
    g: &mut ScriptGraph,
    item: &str,
    inputs: &[(&str, (euc_script::NodeId, &str))],
) -> euc_script::NodeId {
    let node = g.add_with("host.call", &[("item", text(item))]);
    for (pin, (src, src_pin)) in inputs {
        g.connect(*src, src_pin, node, pin);
    }
    node
}

/// Stores each `(variable, node)`'s `result` in order after `tick`.
fn store_all(g: &mut ScriptGraph, tick: euc_script::NodeId, stores: &[(&str, euc_script::NodeId)]) {
    let mut prev = (tick, "then");
    for (var, node) in stores {
        let set = g.add_with("var.set", &[("name", text(var))]);
        g.connect(prev.0, prev.1, set, "in");
        g.connect(*node, "result", set, "value");
        prev = (set, "then");
    }
}

/// The engine graphs: the wind, the clock, and damage and attributes.
fn graphs() -> Vec<(&'static str, ScriptGraph)> {
    let api = ENGINE_API_VERSION;
    let mut wind = ScriptGraph::new(api);
    wind.add_variable("pos", PinType::Vec3, None);
    wind.add_variable("alt", PinType::Float, None);
    for (name, ty) in [
        ("velocity", PinType::Vec3),
        ("speed", PinType::Float),
        ("gust", PinType::Float),
    ] {
        wind.add_variable(name, ty, None);
    }
    let tick = wind.add("event.tick");
    let pos = wind.add_with("var.get", &[("name", text("pos"))]);
    let alt = wind.add_with("var.get", &[("name", text("alt"))]);
    let mut stores = Vec::new();
    for name in ["velocity", "speed", "gust"] {
        let node = call(
            &mut wind,
            &format!("euc_weather::wind::{name}"),
            &[("position", (pos, "value")), ("altitude_m", (alt, "value"))],
        );
        stores.push((name, node));
    }
    store_all(&mut wind, tick, &stores);

    let mut clock = ScriptGraph::new(api);
    let mut stores = Vec::new();
    for (name, ty) in [
        ("seconds", PinType::Float),
        ("hour", PinType::Float),
        ("day_of_year", PinType::Int),
        ("year", PinType::Int),
    ] {
        clock.add_variable(name, ty, None);
        stores.push((
            name,
            call(&mut clock, &format!("euc_weather::time::{name}"), &[]),
        ));
    }
    let tick = clock.add("event.tick");
    store_all(&mut clock, tick, &stores);

    let mut damage = ScriptGraph::new(api);
    damage.add_variable("target", PinType::Entity, None);
    damage.add_variable("attribute", PinType::Int, Some(Literal::Int(1)));
    for (name, ty) in [
        ("health", PinType::Float),
        ("alive", PinType::Bool),
        ("current", PinType::Float),
        ("base", PinType::Float),
        ("revived", PinType::Bool),
    ] {
        damage.add_variable(name, ty, None);
    }
    let target = damage.add_with("var.get", &[("name", text("target"))]);
    let attribute = damage.add_with("var.get", &[("name", text("attribute"))]);
    let t = ("target", (target, "value"));
    let e = ("entity", (target, "value"));
    let a = ("attribute", (attribute, "value"));
    let alive = call(&mut damage, "euc_gameplay::damage::is_alive", &[t]);
    let stores = [
        ("alive", alive),
        (
            "health",
            call(&mut damage, "euc_gameplay::damage::health", &[t]),
        ),
        (
            "current",
            call(&mut damage, "euc_gameplay::attributes::current", &[e, a]),
        ),
        (
            "base",
            call(&mut damage, "euc_gameplay::attributes::base", &[e, a]),
        ),
    ];
    let tick = damage.add("event.tick");
    store_all(&mut damage, tick, &stores[..1]);
    // Revive the target when it is down, then read the rest.
    let branch = damage.add("flow.branch");
    let last = damage
        .nodes
        .iter()
        .rev()
        .find(|n| n.kind == "var.set")
        .unwrap()
        .id;
    damage.connect(last, "then", branch, "in");
    damage.connect(alive, "result", branch, "condition");
    let revive = damage.add_with(
        "host.call",
        &[("item", text("euc_gameplay::damage::revive"))],
    );
    damage.connect(branch, "false", revive, "in");
    damage.connect(target, "value", revive, "target");
    damage.set_default(revive, "health", Literal::Float(42.5));
    let revived = damage.add_with("var.set", &[("name", text("revived"))]);
    damage.connect(revive, "then", revived, "in");
    damage.connect(revive, "result", revived, "value");
    let rest = damage.add_with("event.custom", &[("name", text("read"))]);
    store_all(&mut damage, rest, &stores[1..]);
    let emit = damage.add_with("event.emit", &[("name", text("read"))]);
    damage.connect(branch, "true", emit, "in");
    damage.connect(revived, "then", emit, "in");
    vec![("clock", clock), ("damage", damage), ("wind", wind)]
}

/// The engine graphs as their checked-in sources compile them.
fn programs() -> Vec<(&'static str, GraphProgram)> {
    let set = engine_graph_set().unwrap();
    let b = bindings();
    ["clock", "damage", "wind"]
        .into_iter()
        .map(|name| {
            let path = set.source_path(name).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            let graph = ScriptGraph::load(&format!("{name}.mgraph"), &text).unwrap();
            (name, GraphCompiler::compile(&graph, b.api()).unwrap())
        })
        .collect()
}

fn runner(dir: &Path) -> StepRunner {
    StepRunner::new(Arc::new(
        DerivedDataCache::open(&dir.join("ddc"), 1 << 26).unwrap(),
    ))
}

fn scratch(name: &str) -> ScratchDir {
    euc_verify_harness::scratch_dir_in(
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join("euc_script_engine_api"),
        name,
    )
}

/// The graph sources are what [`graphs`] builds, the module is what they compile to, and the
/// module passes the shipping check. `EUC_BLESS=1` writes both, sources first.
#[test]
fn engine_graphs_are_fresh() {
    let set = engine_graph_set().unwrap();
    let bless = std::env::var("EUC_BLESS").as_deref() == Ok("1");
    for (name, graph) in graphs() {
        let path = set.source_path(name).unwrap();
        let text = graph.to_ron().unwrap();
        if bless && fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            fs::write(&path, &text).unwrap();
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            text,
            "{} is not what graphs() builds; rerun with EUC_BLESS=1",
            path.display()
        );
    }
    let dir = scratch("engine_graphs_fresh");
    let build = build_engine_graphs(&runner(&dir)).unwrap();
    // Every engine function is called directly.
    for (name, program) in programs() {
        let text = build.generated.file(&format!("{name}.rs")).unwrap();
        for item in &program.host_items {
            assert!(
                text.contains(&format!("call {item:?}, directly")),
                "{name}: {item}"
            );
        }
    }
    if let Err(stale) = build.generated.sync(&set.out_dir()) {
        panic!("{stale}");
    }
    assert_eq!(set.check_shipping(), Ok(3));
}

/// A binding change emits again only the graphs that use the item it changes.
#[test]
fn a_binding_change_emits_again_only_the_graphs_that_use_it() {
    let dir = scratch("engine_graphs_bindings");
    let runner = runner(&dir);
    let set = engine_graph_set().unwrap();
    let registry = engine_registry();
    let api = bindings();
    let first = set
        .build(engine_rust_graphs(&set, &registry), api.api(), &runner)
        .unwrap();
    assert_eq!(first.emitted(), 3);
    let moved = engine_rust_graphs(&set, &registry).with_rust_path(
        "euc_gameplay::damage::revive",
        "euc_gameplay::damage::revive",
    );
    let again = set.build(moved, api.api(), &runner).unwrap();
    let emitted: Vec<&str> = again
        .graphs
        .iter()
        .filter(|g| !g.cache_hit)
        .map(|g| g.name.as_str())
        .collect();
    assert_eq!(emitted, ["damage"]);
    assert!(again
        .generated
        .file("damage.rs")
        .unwrap()
        .contains("euc_gameplay::damage::revive("));
}

fn body() -> AttributeSetDef {
    let attr = |name: &str, default: f32| AttributeDef {
        name: name.into(),
        default,
        min: Some(0.0),
        max: Some(100.0),
    };
    AttributeSetDef {
        name: "body".into(),
        attributes: vec![attr("armour", 5.0), attr("health", 80.0)],
    }
}

/// A world with wind, a damage taker and a plain entity.
fn world() -> (World, [Option<Entity>; 4]) {
    let mut world = World::new(WorldDesc::default());
    let field = WindField::new(WindProfile {
        gust_strength: 0.5,
        turbulence_strength: 0.25,
        seed: 11,
        ..WindProfile::default()
    })
    .unwrap();
    world.insert_resource(field);
    let taker = world.spawn();
    world.insert(taker, AttributeSet::new(&body())).unwrap();
    world.insert(taker, DamageTaker::default()).unwrap();
    let plain = world.spawn();
    let gone = world.spawn();
    world.despawn(gone).unwrap();
    (world, [Some(taker), Some(plain), Some(gone), None])
}

fn bits(values: &[Value]) -> Vec<String> {
    values.iter().map(|v| format!("{v:?}")).collect()
}

#[test]
fn engine_functions_run_the_same_compiled() {
    let settings = ScriptSettings {
        fault_policy: FaultPolicy::SkipThisTick,
        ..ScriptSettings::default()
    };
    let rust = engine_rust_graphs(&engine_graph_set().unwrap(), &engine_registry());
    // Every register written back (the whole state agrees), then only live ones, as a shipped
    // build runs (SCRIPT-25): the registers the code keeps in locals are left out.
    for (write_back, (name, program)) in [WriteBack::All, WriteBack::Live]
        .into_iter()
        .flat_map(|w| programs().into_iter().map(move |p| (w, p)))
    {
        let locals: Vec<usize> = match write_back {
            WriteBack::All => Vec::new(),
            WriteBack::Live => rust
                .options(name)
                .local_registers(&program)
                .iter()
                .map(|r| r.0 as usize)
                .collect(),
        };
        let mut interp = ScriptHost::with_settings(settings.clone());
        interp.set_in_play(true);
        let mut comp = ScriptHost::with_settings(settings.clone());
        comp.set_write_back(write_back);
        let (mut ib, mut cb) = (bindings(), bindings());
        compiled::add_all(&mut cb);
        let (ii, ci) = (
            interp.load_graph(&program).unwrap(),
            comp.load_graph(&program).unwrap(),
        );
        let (mut iw, entities) = world();
        let (mut cw, _) = world();
        let mut tick = 0u64;
        let mut faults = 0;
        for seconds in [0.0, 2.5, 97.125, 3_600.0, 86_400.0 * 40.0 + 0.75] {
            for altitude in [0.0, 3.0, 150.0] {
                for x in [-1_250.5f32, 0.0, 33.25] {
                    for w in [&mut iw, &mut cw] {
                        // Now and then no clock, which the clock functions refuse.
                        if tick % 7 == 3 {
                            w.remove_resource::<WorldClock>();
                        } else {
                            w.insert_resource(WorldClock::new(seconds, 1.0));
                        }
                    }
                    for (host, id) in [(&mut interp, ii), (&mut comp, ci)] {
                        let mut set = |var: &str, v: Value| {
                            if euc_script::variable_type(&program, var).is_some() {
                                host.set_variable(id, var, v).unwrap();
                            }
                        };
                        set("pos", Value::Vec3(Vec3::new(x, 20.0, x * 0.5 - 7.0)));
                        set("alt", Value::Float(altitude));
                        set("target", Value::Entity(entities[(tick % 4) as usize]));
                        set("attribute", Value::Int((tick % 3) as i64));
                    }
                    if tick % 5 == 1 {
                        for w in [&mut iw, &mut cw] {
                            let taker = entities[0].unwrap();
                            let mut t = w.get::<DamageTaker>(taker).unwrap().clone();
                            t.state = LifeState::Dead;
                            w.insert(taker, t).unwrap();
                        }
                    }
                    let env = TickEnv::fixed(tick, 1.0 / 60.0);
                    let a = interp.tick(&mut iw, &mut ib, &env);
                    let b = comp.tick(&mut cw, &mut cb, &env);
                    let at = format!("graph {name} tick {tick} ({write_back:?})");
                    assert_eq!(
                        comp.module_backend(ci),
                        Some(GraphBackend::Compiled),
                        "{at}"
                    );
                    assert_eq!(a.faults, b.faults, "{at}");
                    faults += a.faults.len();
                    let (sa, sb) = (
                        interp.graph_state(ii).unwrap(),
                        comp.graph_state(ci).unwrap(),
                    );
                    assert_eq!(bits(sa.variables()), bits(sb.variables()), "{at}");
                    let observed = |s: &euc_script::GraphState| {
                        let mut v = bits(s.registers());
                        for i in &locals {
                            v[*i].clear();
                        }
                        v
                    };
                    assert_eq!(observed(sa), observed(sb), "{at}");
                    let taker = entities[0].unwrap();
                    assert_eq!(
                        format!("{:?}", iw.get::<DamageTaker>(taker)),
                        format!("{:?}", cw.get::<DamageTaker>(taker)),
                        "{at}"
                    );
                    assert_eq!(
                        format!("{:?}", iw.get::<AttributeSet>(taker)),
                        format!("{:?}", cw.get::<AttributeSet>(taker)),
                        "{at}"
                    );
                    let (xa, xb) = (interp.stats(ii), comp.stats(ci));
                    assert_eq!(
                        (xa.ops_total, xa.host_calls),
                        (xb.ops_total, xb.host_calls),
                        "{at}"
                    );
                    tick += 1;
                }
            }
        }
        // The fault paths ran too: no clock, no entity, a plain or despawned one, no attribute.
        if name != "wind" {
            assert!(faults > 0, "{name} never faulted");
        }
    }
}
