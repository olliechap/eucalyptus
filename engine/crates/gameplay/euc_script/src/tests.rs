// Most of these tests run graphs on the interpreter, a development feature (SCRIPT-25); a build
// without it runs the rest.
#![cfg_attr(not(feature = "interpreter"), allow(dead_code, unused_imports))]

use super::*;
use euc_ecs::{Component, Entity, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_weather::WindField;
use std::process::Command;

const API: ApiVersion = ApiVersion::new(1, 0);

/// A small game context for tests.
#[derive(Default)]
struct Game {
    height: f64,
    position: Vec3,
    wind_speed: f64,
    wind_velocity: Vec3,
    log: Vec<i64>,
    door_open: bool,
}

fn bindings() -> HostBindings<Game> {
    let mut host = HostBindings::new(API);
    host.property("pawn.height", PinType::Float, |g: &Game| {
        Value::Float(g.height)
    })
    .unwrap();
    host.property("pawn.position", PinType::Vec3, |g: &Game| {
        Value::Vec3(g.position)
    })
    .unwrap();
    host.property_mut(
        "wind.speed",
        PinType::Float,
        |g: &Game| Value::Float(g.wind_speed),
        |g: &mut Game, v| g.wind_speed = v.as_float().unwrap_or(0.0),
    )
    .unwrap();
    host.property_mut(
        "wind.velocity",
        PinType::Vec3,
        |g: &Game| Value::Vec3(g.wind_velocity),
        |g: &mut Game, v| g.wind_velocity = v.as_vec3().unwrap_or(Vec3::ZERO),
    )
    .unwrap();
    host.property_mut(
        "door.open",
        PinType::Bool,
        |g: &Game| Value::Bool(g.door_open),
        |g: &mut Game, v| g.door_open = v.as_bool().unwrap_or(false),
    )
    .unwrap();
    host.function(
        "log",
        &[("value", PinType::Int)],
        None,
        |g: &mut Game, args| {
            g.log.push(args[0].as_int().unwrap_or(-1));
            Ok(None)
        },
    )
    .unwrap();
    host.pure_function(
        "double",
        &[("value", PinType::Float)],
        PinType::Float,
        |_: &mut Game, args| Ok(Some(Value::Float(args[0].as_float().unwrap_or(0.0) * 2.0))),
    )
    .unwrap();
    host.function("fail", &[], None, |_: &mut Game, _| Err("no".into()))
        .unwrap();
    host
}

fn text(s: &str) -> Literal {
    Literal::Text(s.to_string())
}

fn run_ticks(
    host: &mut ScriptHost,
    game: &mut Game,
    b: &mut HostBindings<Game>,
    from: u64,
    count: u64,
) -> Vec<TickReport> {
    (from..from + count)
        .map(|t| host.tick(game, b, &TickEnv::fixed(t, 1.0 / 120.0)))
        .collect()
}

/// tick -> gate (closed at start) -> log(tick). Begin play opens the gate after a 3-tick delay;
/// a "close" event closes it; a do-once logs 100 the first time the gate passes.
fn gate_graph() -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    let begin = g.add("event.begin_play");
    let delay = g.add("flow.delay");
    g.set_default(delay, "ticks", Literal::Int(3));
    let gate = g.add("flow.gate");
    let tick = g.add("event.tick");
    let seq = g.add_with("flow.sequence", &[("outputs", Literal::Int(2))]);
    let log_tick = g.add_with("host.call", &[("item", text("log"))]);
    let once = g.add("flow.do_once");
    let log_once = g.add_with("host.call", &[("item", text("log"))]);
    g.set_default(log_once, "value", Literal::Int(100));
    let close = g.add_with("event.custom", &[("name", text("close"))]);
    g.connect(begin, "then", delay, "in");
    g.connect(delay, "completed", gate, "open");
    g.connect(tick, "then", gate, "enter");
    g.connect(gate, "exit", seq, "in");
    g.connect(seq, "then_0", log_tick, "in");
    g.connect(tick, "tick", log_tick, "value");
    g.connect(seq, "then_1", once, "in");
    g.connect(once, "completed", log_once, "in");
    g.connect(close, "then", gate, "close");
    g
}

#[cfg(feature = "interpreter")]
#[test]
fn gates_delays_and_flow_run_deterministically() {
    let run = || {
        let mut b = bindings();
        let program = GraphCompiler::compile(&gate_graph(), b.api()).unwrap();
        let mut host = ScriptHost::new();
        let id = host.load_graph(&program).unwrap();
        let mut game = Game::default();
        run_ticks(&mut host, &mut game, &mut b, 0, 6);
        host.raise_custom("close");
        run_ticks(&mut host, &mut game, &mut b, 6, 3);
        let stats = host.stats(id);
        (game.log, stats.ticks, stats.faults)
    };
    let (log, ticks, faults) = run();
    // The delay set at tick 0 fires at tick 3 and opens the gate before tick 3's handler runs.
    // The close event is handled at the start of tick 6.
    assert_eq!(log, vec![3, 100, 4, 5]);
    assert_eq!((ticks, faults), (9, 0));
    assert_eq!(run().0, log, "same inputs, same trace");
}

#[cfg(feature = "interpreter")]
#[test]
fn branch_math_variables_and_pure_host_calls() {
    let mut g = ScriptGraph::new(API);
    g.add_variable("count", PinType::Int, Some(Literal::Int(0)));
    let tick = g.add("event.tick");
    let get = g.add_with("var.get", &[("name", text("count"))]);
    let add = g.add("int.add");
    g.set_default(add, "b", Literal::Int(1));
    let set = g.add_with("var.set", &[("name", text("count"))]);
    let rem = g.add("int.rem");
    g.set_default(rem, "b", Literal::Int(2));
    let is_even = g.add("cmp.eq");
    g.set_default(is_even, "b", Literal::Int(0));
    let branch = g.add("flow.branch");
    let double = g.add_with("host.call", &[("item", text("double"))]);
    let to_int = g.add("float.round");
    let log = g.add_with("host.call", &[("item", text("log"))]);
    g.connect(tick, "then", set, "in");
    g.connect(get, "value", add, "a");
    g.connect(add, "result", set, "value");
    g.connect(set, "then", branch, "in");
    g.connect(set, "value", rem, "a");
    g.connect(rem, "result", is_even, "a");
    g.connect(is_even, "result", branch, "condition");
    g.connect(branch, "true", log, "in");
    g.connect(set, "value", double, "value");
    g.connect(double, "result", to_int, "value");
    g.connect(to_int, "result", log, "value");
    let mut b = bindings();
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    assert!(program
        .capabilities
        .0
        .contains(&HostCapability::CallFunction("double".into())));
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    let mut game = Game::default();
    run_ticks(&mut host, &mut game, &mut b, 0, 6);
    assert_eq!(game.log, vec![4, 8, 12]);
    assert_eq!(host.variable(id, "count"), Some(Value::Int(6)));
    host.set_variable(id, "count", Value::Int(41)).unwrap();
    assert!(host.set_variable(id, "count", Value::Bool(true)).is_err());
    run_ticks(&mut host, &mut game, &mut b, 6, 1);
    assert_eq!(game.log.last(), Some(&84));
}

#[test]
fn type_checker_reports_errors_by_node_and_pin() {
    let b = bindings();
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let branch = g.add("flow.branch");
    let height = g.add_with("host.get", &[("item", text("pawn.height"))]);
    let bogus = g.add("float.teleport");
    let set = g.add_with("host.set", &[("item", text("pawn.height"))]);
    let missing_var = g.add_with("var.get", &[("name", text("nope"))]);
    let a = g.add("float.add");
    let c = g.add("float.mul");
    let log = g.add_with("host.call", &[("item", text("log"))]);
    let log2 = g.add_with("host.call", &[("item", text("log"))]);
    g.set_default(log2, "value", Literal::Float(1.5));
    g.connect(tick, "then", branch, "in");
    // Float into Bool.
    g.connect(height, "value", branch, "condition");
    // Unknown pin, and a link from an input.
    g.connect(tick, "later", log, "in");
    g.connect(log, "value", branch, "in");
    // A pure loop.
    g.connect(a, "result", c, "a");
    g.connect(c, "result", a, "a");
    // Exec fan-out.
    g.connect(branch, "true", log, "in");
    g.connect(branch, "true", log2, "in");
    // Two links into one input.
    g.connect(tick, "dt", a, "b");
    g.connect(height, "value", a, "b");
    let diags = GraphCompiler::check(&g, b.api()).unwrap_err();
    let has = |node: NodeId, pin: Option<&str>, text: &str| {
        diags.iter().any(|d| {
            d.severity == Severity::Error
                && d.node == Some(node)
                && d.pin.as_ref().map(|p| p.0.as_str()) == pin
                && d.message.contains(text)
        })
    };
    assert!(
        has(branch, Some("condition"), "type mismatch: Float"),
        "{diags:#?}"
    );
    assert!(has(bogus, None, "unknown node kind"));
    assert!(has(set, None, "read-only"));
    assert!(has(missing_var, None, "no variable named nope"));
    assert!(has(tick, Some("later"), "no output pin"));
    assert!(has(log, Some("value"), "starts at an input"));
    assert!(has(a, None, "loop") || has(c, None, "loop"));
    assert!(has(branch, Some("true"), "more than one node"));
    assert!(has(a, Some("b"), "more than one link"));
    assert!(has(log2, Some("value"), "default is not a Int"));
    assert!(matches!(
        GraphCompiler::compile_or_error(&g, b.api()),
        Err(ScriptError::Graph(n)) if n >= 10
    ));
    // Graph-level errors and warnings.
    let mut newer = ScriptGraph::new(ApiVersion::new(1, 3));
    let orphan = newer.add_with("host.call", &[("item", text("log"))]);
    let diags = GraphCompiler::diagnostics(&newer, b.api());
    assert!(diags
        .iter()
        .any(|d| d.node.is_none() && d.message.contains("needs API 1.3")));
    assert!(diags
        .iter()
        .any(|d| d.node == Some(orphan) && d.severity == Severity::Warning));
}

#[test]
fn int_widens_to_float_but_not_back() {
    let b = bindings();
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let add = g.add("float.add");
    let set = g.add_with("host.set", &[("item", text("wind.speed"))]);
    g.connect(tick, "then", set, "in");
    g.connect(tick, "tick", add, "a");
    g.set_default(add, "b", Literal::Int(2));
    g.connect(add, "result", set, "value");
    assert!(GraphCompiler::check(&g, b.api()).is_ok());
    let log = g.add_with("host.call", &[("item", text("log"))]);
    g.connect(set, "then", log, "in");
    g.connect(add, "result", log, "value");
    let diags = GraphCompiler::check(&g, b.api()).unwrap_err();
    assert!(diags
        .iter()
        .any(|d| d.node == Some(log) && d.message.contains("Float output")));
}

/// tick -> set wind.speed and wind.velocity from world.wind at the pawn.
fn wind_graph() -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let pos = g.add_with("host.get", &[("item", text("pawn.position"))]);
    let height = g.add_with("host.get", &[("item", text("pawn.height"))]);
    let wind = g.add("world.wind");
    let speed = g.add_with("host.set", &[("item", text("wind.speed"))]);
    let velocity = g.add_with("host.set", &[("item", text("wind.velocity"))]);
    g.connect(pos, "value", wind, "position");
    g.connect(height, "value", wind, "altitude");
    g.connect(tick, "then", speed, "in");
    g.connect(wind, "speed", speed, "value");
    g.connect(speed, "then", velocity, "in");
    g.connect(wind, "velocity", velocity, "value");
    g
}

#[cfg(feature = "interpreter")]
#[test]
fn wind_node_matches_wind_field_samples() {
    let field = WindField::default();
    let mut b = bindings();
    let program = GraphCompiler::compile(&wind_graph(), b.api()).unwrap();
    assert!(program.capabilities.0.contains(&HostCapability::ReadWind));
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut game = Game {
        position: Vec3::new(12.0, 30.0, -7.0),
        ..Game::default()
    };
    let mut last = 0.0;
    for (i, h) in [1.0, 10.0, 40.0, 80.0].into_iter().enumerate() {
        game.height = h;
        let env = TickEnv {
            tick: i as u64,
            dt: 1.0 / 120.0,
            game_seconds: 3.25,
            wind: Some(&field),
        };
        host.tick(&mut game, &mut b, &env);
        let pos = WorldPos(DVec3::new(12.0, 30.0, -7.0));
        let expect = field.sample(pos, h as f32, 3.25);
        assert_eq!(game.wind_velocity, expect.velocity_m_s);
        assert_eq!(game.wind_speed, f64::from(expect.velocity_m_s.length()));
        assert!(game.wind_speed > last, "wind picks up with height");
        last = game.wind_speed;
    }
    // No field means calm air.
    host.tick(&mut game, &mut b, &TickEnv::fixed(9, 0.01));
    assert_eq!(game.wind_speed, 0.0);
}

/// v1 counts ticks in `count` (Int) and keeps `ratio` (Int) and `flag` (Bool).
fn counter_graph(step: i64, ratio_ty: PinType, flag_ty: PinType) -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    g.add_variable("count", PinType::Int, Some(Literal::Int(0)));
    g.add_variable("ratio", ratio_ty, None);
    g.add_variable("flag", flag_ty, None);
    let begin = g.add("event.begin_play");
    let gate = g.add("flow.gate");
    let tick = g.add("event.tick");
    let get = g.add_with("var.get", &[("name", text("count"))]);
    let add = g.add("int.add");
    g.set_default(add, "b", Literal::Int(step));
    let set = g.add_with("var.set", &[("name", text("count"))]);
    g.connect(begin, "then", gate, "open");
    g.connect(tick, "then", gate, "enter");
    g.connect(gate, "exit", set, "in");
    g.connect(get, "value", add, "a");
    g.connect(add, "result", set, "value");
    g
}

#[cfg(feature = "interpreter")]
#[test]
fn hot_reload_keeps_matching_state() {
    let mut b = bindings();
    let v1 =
        GraphCompiler::compile(&counter_graph(1, PinType::Int, PinType::Bool), b.api()).unwrap();
    let mut host = ScriptHost::new();
    let id = host.load_graph(&v1).unwrap();
    let mut game = Game::default();
    run_ticks(&mut host, &mut game, &mut b, 0, 5);
    host.set_variable(id, "ratio", Value::Int(3)).unwrap();
    assert_eq!(host.variable(id, "count"), Some(Value::Int(5)));

    // v2: step 10, ratio becomes a float, a new variable appears.
    let mut g2 = counter_graph(10, PinType::Float, PinType::Bool);
    g2.add_variable("extra", PinType::Float, Some(Literal::Float(0.5)));
    let v2 = GraphCompiler::compile(&g2, b.api()).unwrap();
    let report = host.reload_graph(id, &v2).unwrap();
    assert_eq!(report.kept, vec!["count".to_string(), "flag".to_string()]);
    assert_eq!(report.migrated, vec!["ratio".to_string()]);
    assert_eq!(report.added, vec!["extra".to_string()]);
    assert_eq!(report.node_states_kept, 1, "the open gate carries over");
    assert_eq!(host.variable(id, "ratio"), Some(Value::Float(3.0)));
    run_ticks(&mut host, &mut game, &mut b, 5, 2);
    // Begin play does not run again, and the gate is still open.
    assert_eq!(host.variable(id, "count"), Some(Value::Int(25)));
    assert_eq!(host.modules().next().unwrap().version, 2);

    // v3 turns `flag` into an Int: rejected by default, old graph keeps running.
    let v3 =
        GraphCompiler::compile(&counter_graph(1, PinType::Float, PinType::Int), b.api()).unwrap();
    assert!(matches!(
        host.reload_graph(id, &v3),
        Err(ScriptError::MigrationMissing { .. })
    ));
    run_ticks(&mut host, &mut game, &mut b, 7, 1);
    assert_eq!(host.variable(id, "count"), Some(Value::Int(35)));
    // With default_init the changed variable resets and the rest is kept.
    host.set_settings(ScriptSettings {
        migration_policy: MigrationPolicy::DefaultInit,
        ..ScriptSettings::default()
    });
    let report = host.reload_graph(id, &v3).unwrap();
    assert_eq!(report.reset, vec!["flag".to_string()]);
    assert_eq!(report.dropped, vec!["extra".to_string()]);
    assert_eq!(host.variable(id, "count"), Some(Value::Int(35)));
    // Hot reload off refuses.
    host.set_settings(ScriptSettings {
        hot_reload: false,
        ..ScriptSettings::default()
    });
    assert!(matches!(
        host.reload_graph(id, &v3),
        Err(ScriptError::HotReloadOff)
    ));
}

/// tick -> branch(true) -> var.set -> back to the branch: an endless exec loop.
fn endless_graph() -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    g.add_variable("n", PinType::Int, None);
    let tick = g.add("event.tick");
    let branch = g.add("flow.branch");
    g.set_default(branch, "condition", Literal::Bool(true));
    let get = g.add_with("var.get", &[("name", text("n"))]);
    let add = g.add("int.add");
    g.set_default(add, "b", Literal::Int(1));
    let set = g.add_with("var.set", &[("name", text("n"))]);
    g.connect(tick, "then", branch, "in");
    g.connect(branch, "true", set, "in");
    g.connect(get, "value", add, "a");
    g.connect(add, "result", set, "value");
    g.connect(set, "then", branch, "in");
    g
}

#[cfg(feature = "interpreter")]
#[test]
fn budgets_and_fault_policies() {
    let mut b = bindings();
    let endless = GraphCompiler::compile(&endless_graph(), b.api()).unwrap();
    let good =
        GraphCompiler::compile(&counter_graph(1, PinType::Int, PinType::Bool), b.api()).unwrap();
    let settings = |fault_policy| ScriptSettings {
        fault_policy,
        max_ops_per_tick: 1_000,
        ..ScriptSettings::default()
    };

    // Disable: one fault, then the module stays off and others keep running.
    let mut host = ScriptHost::with_settings(settings(FaultPolicy::DisableModule));
    let bad = host.load_graph(&endless).unwrap();
    let ok = host.load_graph(&good).unwrap();
    let mut game = Game::default();
    let reports = run_ticks(&mut host, &mut game, &mut b, 0, 3);
    assert_eq!(reports[0].faults.len(), 1);
    assert!(reports[0].faults[0].1.contains("budget"));
    assert!(reports[1].faults.is_empty());
    assert_eq!(host.stats(bad).faults, 1);
    assert!(matches!(
        host.modules().find(|m| m.id == bad).unwrap().status,
        ModuleStatus::Disabled { .. }
    ));
    assert_eq!(host.variable(ok, "count"), Some(Value::Int(3)));

    // Skip this tick: faults every tick but stays enabled.
    let mut host = ScriptHost::with_settings(settings(FaultPolicy::SkipThisTick));
    let bad = host.load_graph(&endless).unwrap();
    let reports = run_ticks(&mut host, &mut game, &mut b, 0, 3);
    assert!(reports.iter().all(|r| r.faults.len() == 1));
    assert_eq!(host.stats(bad).faults, 3);

    // Reload last good: a bad reload falls back to the version that ran cleanly.
    let mut host = ScriptHost::with_settings(settings(FaultPolicy::ReloadLastGood));
    let id = host.load_graph(&good).unwrap();
    run_ticks(&mut host, &mut game, &mut b, 0, 2);
    host.reload_graph(id, &endless).unwrap();
    let reports = run_ticks(&mut host, &mut game, &mut b, 2, 1);
    assert_eq!(reports[0].faults.len(), 1);
    assert_eq!(host.graph_program(id), Some(&good));
    run_ticks(&mut host, &mut game, &mut b, 3, 1);
    assert_eq!(host.variable(id, "count"), Some(Value::Int(3)));
    assert!(matches!(
        host.modules().next().unwrap().status,
        ModuleStatus::Running
    ));
}

#[cfg(feature = "interpreter")]
#[test]
fn host_faults_and_missing_bindings() {
    let mut b = bindings();
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let fail = g.add_with("host.call", &[("item", text("fail"))]);
    g.connect(tick, "then", fail, "in");
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    let mut game = Game::default();
    let reports = run_ticks(&mut host, &mut game, &mut b, 0, 1);
    assert!(reports[0].faults[0].1.contains("host item fail failed: no"));
    host.set_enabled(id, true);
    // A host without the item faults at resolve time.
    let mut empty: HostBindings<Game> = HostBindings::new(API);
    let reports = host.tick(&mut game, &mut empty, &TickEnv::fixed(1, 0.01));
    assert!(reports.faults[0].1.contains("not registered"));
    assert!(host.unload(id).is_ok());
    assert!(host.unload(id).is_err());
}

#[cfg(feature = "interpreter")]
#[test]
fn trigger_events_carry_the_other_entity() {
    let mut b = bindings();
    let mut g = ScriptGraph::new(API);
    let enter = g.add_with("event.trigger_enter", &[("trigger", text("plate"))]);
    let exit = g.add("event.trigger_exit");
    let valid = g.add("entity.valid");
    let open = g.add_with("host.set", &[("item", text("door.open"))]);
    let close = g.add_with("host.set", &[("item", text("door.open"))]);
    g.connect(enter, "then", open, "in");
    g.connect(enter, "other", valid, "entity");
    g.connect(valid, "result", open, "value");
    g.connect(exit, "then", close, "in");
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut game = Game::default();
    let mut world = World::new(WorldDesc::default());
    let pawn: Entity = world.spawn();
    host.trigger_enter("other_plate", Some(pawn));
    run_ticks(&mut host, &mut game, &mut b, 0, 1);
    assert!(!game.door_open, "a different trigger does not match");
    host.trigger_enter("plate", Some(pawn));
    let reports = run_ticks(&mut host, &mut game, &mut b, 1, 1);
    assert_eq!(reports[0].events_dispatched, 1);
    assert!(game.door_open);
    host.trigger_exit("anything", Some(pawn));
    run_ticks(&mut host, &mut game, &mut b, 2, 1);
    assert!(!game.door_open);
}

#[cfg(feature = "interpreter")]
#[test]
fn custom_events_raised_by_graphs_run_the_same_tick() {
    let mut b = bindings();
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let emit = g.add_with("event.emit", &[("name", text("ping"))]);
    let ping = g.add_with("event.custom", &[("name", text("ping"))]);
    let log = g.add_with("host.call", &[("item", text("log"))]);
    g.set_default(log, "value", Literal::Int(7));
    g.connect(tick, "then", emit, "in");
    g.connect(ping, "then", log, "in");
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut game = Game::default();
    run_ticks(&mut host, &mut game, &mut b, 0, 2);
    assert_eq!(game.log, vec![7, 7]);
}

/// A graph that logs `value` when `event` (`event.custom` or a trigger event, with `trigger`
/// for a named one) runs.
#[cfg(feature = "interpreter")]
fn logs_on(g: &mut ScriptGraph, kind: &str, name: Option<&str>, value: i64) {
    let event = match (kind, name) {
        ("event.custom", Some(name)) => g.add_with(kind, &[("name", text(name))]),
        (kind, Some(name)) => g.add_with(kind, &[("trigger", text(name))]),
        (kind, None) => g.add(kind),
    };
    let log = g.add_with("host.call", &[("item", text("log"))]);
    g.set_default(log, "value", Literal::Int(value));
    g.connect(event, "then", log, "in");
}

/// SCRIPT-28: events go to modules in load order and to each module's entries in entry order,
/// by index; a name raised before the graph that takes it is loaded still reaches it; an event
/// no graph takes runs nothing and is still counted.
#[cfg(feature = "interpreter")]
#[test]
fn events_dispatch_by_index_in_load_and_entry_order() {
    let mut b = bindings();
    let mut first = ScriptGraph::new(API);
    logs_on(&mut first, "event.trigger_enter", None, 1);
    logs_on(&mut first, "event.trigger_enter", Some("door"), 2);
    logs_on(&mut first, "event.trigger_enter", None, 3);
    logs_on(&mut first, "event.custom", Some("late"), 4);
    let tick = first.add("event.tick");
    let emit = first.add_with("event.emit", &[("name", text("ping"))]);
    first.connect(tick, "then", emit, "in");
    let mut second = ScriptGraph::new(API);
    logs_on(&mut second, "event.custom", Some("ping"), 10);
    logs_on(&mut second, "event.custom", Some("late"), 11);
    let compile = |g: &ScriptGraph| GraphCompiler::compile(g, b.api()).unwrap();
    let (first, second) = (compile(&first), compile(&second));
    let mut host = ScriptHost::new();
    let mut game = Game::default();
    // Raised before any graph names it.
    host.raise_custom("late");
    host.raise_custom("nobody");
    host.load_graph(&first).unwrap();
    host.load_graph(&second).unwrap();
    let reports = run_ticks(&mut host, &mut game, &mut b, 0, 1);
    // late (4 then 11, load order), nobody, then the tick's ping (10).
    assert_eq!(game.log, vec![4, 11, 10]);
    assert_eq!(reports[0].events_dispatched, 3);
    game.log.clear();
    host.trigger_enter("door", None);
    host.trigger_enter("window", None);
    host.trigger_exit("door", None);
    let reports = run_ticks(&mut host, &mut game, &mut b, 1, 1);
    // door: the any-trigger entries and the named one in entry order; window: any only.
    assert_eq!(game.log, vec![1, 2, 3, 1, 3, 10]);
    assert_eq!(reports[0].events_dispatched, 4);
}

#[test]
fn graph_asset_round_trips_through_ron() {
    let graph = gate_graph();
    let text = graph.to_ron().unwrap();
    let back = ScriptGraph::load("scripts/gate.mgraph", &text).unwrap();
    assert_eq!(back.nodes, graph.nodes);
    assert_eq!(back.links, graph.links);
    assert_eq!(
        back.source,
        euc_asset_db::AssetId::from_path("scripts/gate.mgraph")
    );
    let b = bindings();
    let program = GraphCompiler::compile(&back, b.api()).unwrap();
    assert_eq!(program.source, back.source);
    assert!(program
        .node_at(ir::IrLoc {
            block: ir::BlockId(0),
            op: 0
        })
        .is_some());
    let hand = r#"(
        graph_version: 1,
        api_version: (major: 1, minor: 0),
        variables: [(name: "speed", ty: Float, default: Some(2))],
        nodes: [
            (id: 1, kind: "event.tick"),
            (id: 2, kind: "var.set", params: {"name": "speed"}, pin_defaults: {"value": 4.5}),
            (id: 3, kind: "vec3.make", pin_defaults: {"x": 1, "y": 2.5}),
        ],
        links: [(from: (node: 1, pin: "then"), to: (node: 2, pin: "in"))],
    )"#;
    let parsed = ScriptGraph::from_ron(hand).unwrap();
    assert_eq!(
        parsed.nodes[1].pin_defaults[&PinId::from("value")],
        Literal::Float(4.5)
    );
    assert!(GraphCompiler::check(&parsed, b.api()).is_ok());
    assert!(matches!(
        ScriptGraph::from_ron("(graph_version: 9, api_version: (major: 1, minor: 0))"),
        Err(ScriptError::GraphVersion(9))
    ));
    assert!(matches!(
        ScriptGraph::from_ron("nope"),
        Err(ScriptError::Parse(_))
    ));
}

#[test]
fn settings_are_read_by_key() {
    use euc_reflect::settings::SettingValue;
    let settings = ScriptSettings::from_settings(|key| match key {
        "script.hot_reload" => Some(SettingValue::Bool(false)),
        "script.migration_policy" => Some(SettingValue::Text("default_init".into())),
        "script.fault_policy" => Some(SettingValue::Text("reload_last_good".into())),
        "script.graph.warn_ms" => Some(SettingValue::Float(0.5)),
        _ => None,
    });
    assert!(!settings.hot_reload);
    assert_eq!(settings.migration_policy, MigrationPolicy::DefaultInit);
    assert_eq!(settings.fault_policy, FaultPolicy::ReloadLastGood);
    assert_eq!(settings.graph_warn_ms, 0.5);
    assert_eq!(
        ScriptSettings::from_settings(|_| None),
        ScriptSettings::default()
    );
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Hit(i32);
impl Component for Hit {}

#[test]
fn hot_reload_swaps_the_dylib_and_keeps_ecs_state() {
    let dir = std::env::temp_dir().join(format!("eucalyptus-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let v1 = dir.join("game_v1.rs");
    let v2 = dir.join("game_v2.rs");
    std::fs::write(
        &v1,
        "#[no_mangle]\npub extern \"C\" fn euc_game_version() -> u32 { 1 }\n",
    )
    .unwrap();
    std::fs::write(
        &v2,
        "#[no_mangle]\npub extern \"C\" fn euc_game_version() -> u32 { 2 }\n",
    )
    .unwrap();
    let lib1 = dir.join("libgame_v1.so");
    let lib2 = dir.join("libgame_v2.so");
    compile_cdylib(&v1, &lib1);
    compile_cdylib(&v2, &lib2);

    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Hit>("Hit");
    let entity = world.spawn();
    world.insert(entity, Hit(7)).unwrap();
    let mut host = ScriptHost::new();
    assert_eq!(host.load_game(&lib1).unwrap(), 1);
    assert_eq!(host.loaded_version(), Some(1));
    assert_eq!(host.reload_preserving(&lib2, &mut world).unwrap(), 2);
    assert_eq!(host.loaded_version(), Some(2));
    assert_eq!(host.generation(), 2);
    assert!(host.preserved().unwrap().contains("Hit"));
    assert_eq!(world.get::<Hit>(entity).copied(), Some(Hit(7)));
    let native = host.modules().next().unwrap();
    assert_eq!((native.kind, native.version), (ModuleKind::Native, 2));
    assert!(host.load_game(&dir.join("missing.so")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A statically linked game: `step` points a tick, optionally panicking in `register`.
struct StaticGame {
    version: u32,
    step: i32,
    panics: bool,
}

impl GamePlugin for StaticGame {
    fn name(&self) -> &'static str {
        "static_game"
    }
    fn version(&self) -> u32 {
        self.version
    }
    fn register(&self, world: &mut World) {
        assert!(!self.panics, "register failed");
        world.register_reflected::<Hit>("Hit");
        let step = self.step;
        world.add_system("game.hit", move |world: &mut World| {
            let mut hits = world.query::<&mut Hit>();
            for hit in hits.iter_mut(world) {
                hit.0 += step;
            }
        });
    }
}

fn game(version: u32, step: i32, panics: bool) -> Box<dyn GamePlugin> {
    Box::new(StaticGame {
        version,
        step,
        panics,
    })
}

#[test]
fn static_plugin_registers_and_swaps_keeping_state() {
    let mut host = ScriptHost::new();
    let mut world = World::new(WorldDesc::default());
    let report = host.add_plugin(game(1, 1, false), &mut world).unwrap();
    assert_eq!((report.name.as_str(), report.version), ("static_game", 1));
    let e = world.spawn();
    world.insert(e, Hit(0)).unwrap();
    world.run_schedule();
    world.run_schedule();
    assert_eq!(world.get::<Hit>(e), Some(&Hit(2)));
    let report = host.add_plugin(game(2, 10, false), &mut world).unwrap();
    assert_eq!(report.types_restored, 1);
    assert_eq!(report.entities, 1);
    assert_eq!(host.plugin(), Some(("static_game", 2)));
    assert_eq!(world.get::<Hit>(e), Some(&Hit(2)), "state carried by name");
    world.run_schedule();
    assert_eq!(
        world.get::<Hit>(e),
        Some(&Hit(12)),
        "the new code runs, once"
    );
    let native = host.modules().next().unwrap();
    assert_eq!((native.kind, native.version), (ModuleKind::Native, 2));
}

struct OwnedBy;
impl euc_ecs::RelationKind for OwnedBy {
    const NAME: &'static str = "OwnedBy";
    const ON_DESPAWN: euc_ecs::DespawnPolicy = euc_ecs::DespawnPolicy::Cascade;
}

/// `known` registers the relation kind, as a plugin whose code relates entities does.
struct RelatingGame {
    known: bool,
}

impl GamePlugin for RelatingGame {
    fn name(&self) -> &'static str {
        "relating_game"
    }
    fn version(&self) -> u32 {
        1
    }
    fn register(&self, world: &mut World) {
        if self.known {
            world.register_relation::<OwnedBy>();
        }
    }
}

/// ECS-43: a swap rebuilds the world from its snapshot, relations included.
#[test]
fn a_swap_keeps_relations_of_kinds_the_new_plugin_registers() {
    let mut host = ScriptHost::new();
    let mut world = World::new(WorldDesc::default());
    let relating = |known| Box::new(RelatingGame { known });
    host.add_plugin(relating(true), &mut world).unwrap();
    let owner = world.spawn();
    let item = world.spawn();
    world
        .insert(item, euc_ecs::Relation::<OwnedBy>::new(owner))
        .unwrap();
    let report = host.add_plugin(relating(true), &mut world).unwrap();
    assert_eq!((report.types_restored, report.types_dropped.len()), (1, 0));
    assert_eq!(world.sources::<OwnedBy>(owner), &[item]);
    // A plugin without the kind loses it, and the report says so.
    let report = host.add_plugin(relating(false), &mut world).unwrap();
    assert_eq!(report.types_dropped, ["OwnedBy"]);
    assert_eq!(world.target::<OwnedBy>(item), None);
    assert!(world.is_alive(item));
}

#[test]
fn panicking_register_keeps_the_old_plugin_running() {
    let mut host = ScriptHost::new();
    let mut world = World::new(WorldDesc::default());
    host.add_plugin(game(1, 1, false), &mut world).unwrap();
    let e = world.spawn();
    world.insert(e, Hit(5)).unwrap();
    let err = host.add_plugin(game(2, 10, true), &mut world).unwrap_err();
    assert!(err.to_string().contains("register panicked"), "{err}");
    assert_eq!(host.plugin(), Some(("static_game", 1)));
    assert_eq!(world.get::<Hit>(e), Some(&Hit(5)));
    world.run_schedule();
    assert_eq!(
        world.get::<Hit>(e),
        Some(&Hit(6)),
        "the old system still runs, once"
    );
    // A first plugin that panics leaves nothing behind.
    let mut fresh_host = ScriptHost::new();
    let mut fresh = World::new(WorldDesc::default());
    assert!(fresh_host.add_plugin(game(1, 1, true), &mut fresh).is_err());
    assert_eq!(fresh_host.plugin(), None);
}

/// A game whose `register` adds its component and system and then panics, from its
/// `fail_from`th call on (counting from 0).
struct LateGame {
    calls: std::sync::atomic::AtomicU32,
    fail_from: u32,
}

impl GamePlugin for LateGame {
    fn name(&self) -> &'static str {
        "late_game"
    }
    fn version(&self) -> u32 {
        1
    }
    fn register(&self, world: &mut World) {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        world.register_reflected::<Late>("Late");
        world.add_system("late.hit", |world: &mut World| {
            let mut hits = world.query::<&mut Hit>();
            for hit in hits.iter_mut(world) {
                hit.0 += 100;
            }
        });
        assert!(call < self.fail_from, "register failed late");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Late(i32);
impl Component for Late {}

fn late_game(fail_from: u32) -> Box<dyn GamePlugin> {
    Box::new(LateGame {
        calls: std::sync::atomic::AtomicU32::new(0),
        fail_from,
    })
}

/// A world with the host's own `Hit` component, as a world setup builds it.
fn world_with_hit() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Hit>("Hit");
    world
}

#[test]
fn a_first_register_that_panics_late_leaves_none_of_its_code_in_the_world() {
    let mut host = ScriptHost::new();
    host.set_world_setup(world_with_hit);
    let mut world = world_with_hit();
    let e = world.spawn();
    world.insert(e, Hit(5)).unwrap();
    let err = host.add_plugin(late_game(0), &mut world).unwrap_err();
    assert!(err.to_string().contains("register panicked"), "{err}");
    assert_eq!(host.plugin(), None);
    assert!(host.modules().next().is_none());
    // What `register` added before it panicked is gone; a loaded library unloads after this.
    assert_eq!(world.system_names().count(), 0);
    assert_eq!(world.snapshot_names().collect::<Vec<_>>(), ["Hit"]);
    world.run_schedule();
    assert_eq!(
        world.get::<Hit>(e),
        Some(&Hit(5)),
        "state kept, no system ran"
    );
    // The world takes a good plugin afterwards, once.
    host.add_plugin(game(1, 1, false), &mut world).unwrap();
    world.run_schedule();
    assert_eq!(world.get::<Hit>(e), Some(&Hit(6)));
}

#[test]
fn a_rollback_whose_register_panics_leaves_no_plugin_and_none_of_its_code() {
    let mut host = ScriptHost::new();
    host.set_world_setup(world_with_hit);
    let mut world = world_with_hit();
    // Registers once, and panics late when the rollback registers it again.
    host.add_plugin(late_game(1), &mut world).unwrap();
    let e = world.spawn();
    world.insert(e, Hit(5)).unwrap();
    world.insert(e, Late(1)).unwrap();
    let err = host.add_plugin(game(2, 10, true), &mut world).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("static_game register panicked"), "{text}");
    assert!(text.contains("late_game register panicked"), "{text}");
    assert!(text.contains("none runs now"), "{text}");
    assert_eq!(host.plugin(), None);
    assert!(host.modules().next().is_none());
    assert_eq!(host.loaded_version(), None);
    assert_eq!(world.system_names().count(), 0);
    assert_eq!(world.snapshot_names().collect::<Vec<_>>(), ["Hit"]);
    world.run_schedule();
    assert_eq!(
        world.get::<Hit>(e),
        Some(&Hit(5)),
        "state kept, no system ran"
    );
    // With no plugin running, the next one is a first load again.
    host.add_plugin(game(3, 1, false), &mut world).unwrap();
    assert_eq!(host.plugin(), Some(("static_game", 3)));
    world.run_schedule();
    assert_eq!(world.get::<Hit>(e), Some(&Hit(6)));
}

#[test]
fn a_world_setup_that_panics_during_a_refused_load_leaves_a_world_that_runs() {
    // SCRIPT-14: the refusal replaces the world from the world setup, which panics, so the
    // load unwinds with what `register` added still in the caller's world. The plugin is
    // dropped by the unwind, which for a library leaks it instead of unloading it.
    let mut host = ScriptHost::new();
    host.set_world_setup(|| -> World { panic!("the world setup fails") });
    let mut world = world_with_hit();
    let e = world.spawn();
    world.insert(e, Hit(5)).unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        host.add_plugin(late_game(0), &mut world)
    }));
    assert!(
        caught.is_err(),
        "the world setup's panic unwinds out of the load"
    );
    assert_eq!(host.plugin(), None);
    assert!(host.modules().next().is_none());
    assert_eq!(world.system_names().collect::<Vec<_>>(), ["late.hit"]);
    world.run_schedule();
    assert_eq!(
        world.get::<Hit>(e),
        Some(&Hit(105)),
        "its system still runs"
    );
    // The world outlives the host.
    drop(host);
    world.run_schedule();
    assert_eq!(world.get::<Hit>(e), Some(&Hit(205)));
}

#[test]
fn unload_by_module_id_refuses_the_running_plugin() {
    let mut host = ScriptHost::new();
    host.set_world_setup(world_with_hit);
    let mut world = world_with_hit();
    host.add_plugin(game(1, 1, false), &mut world).unwrap();
    let id = host.modules().next().unwrap().id;
    let err = host.unload(id).unwrap_err();
    assert!(
        matches!(err, ScriptError::PluginNeedsWorld(found) if found == id),
        "{err}"
    );
    assert!(err.to_string().contains("unload_plugin"), "{err}");
    assert_eq!(
        host.plugin(),
        Some(("static_game", 1)),
        "the plugin still runs"
    );
    assert_eq!(host.modules().next().map(|m| m.id), Some(id));
    let e = world.spawn();
    world.insert(e, Hit(1)).unwrap();
    host.unload_plugin(&mut world).unwrap();
    assert_eq!(host.plugin(), None);
    assert!(host.modules().next().is_none());
    assert_eq!(world.system_names().count(), 0);
    assert_eq!(world.get::<Hit>(e), Some(&Hit(1)), "state kept by name");
    assert!(matches!(
        host.unload(id),
        Err(ScriptError::UnknownModule(_))
    ));
}

// Each version lives in its own module, as a moved type does: the pin keeps one path, so the
// swap migrates the column instead of dropping it (ECS-22).
mod score_v1 {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    #[reflect(path = "euc_script::tests::Score")]
    pub struct Score {
        pub points: i64,
        pub label: String,
    }
    impl euc_ecs::Component for Score {}
}

mod score_v2 {
    /// v1 with `points` renamed, `bonus` added with a default and `label` dropped on purpose.
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    #[reflect(path = "euc_script::tests::Score")]
    #[reflect(attr(removed = "label"))]
    pub struct Score {
        #[reflect(attr(renamed_from = "points"))]
        pub total: i64,
        #[reflect(default)]
        pub bonus: i32,
    }
    impl euc_ecs::Component for Score {}
}

mod score_v3 {
    /// v1 with a field added and no migration for it.
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    #[reflect(path = "euc_script::tests::Score")]
    pub struct Score {
        pub points: i64,
        pub label: String,
        pub streak: u32,
    }
    impl euc_ecs::Component for Score {}
}

/// A game whose `Score` layout changes between versions.
struct ScoreGame(u32);

impl GamePlugin for ScoreGame {
    fn name(&self) -> &'static str {
        "score_game"
    }
    fn version(&self) -> u32 {
        self.0
    }
    fn register(&self, world: &mut World) {
        match self.0 {
            1 => world.register_reflect::<score_v1::Score>(),
            2 => world.register_reflect::<score_v2::Score>(),
            _ => world.register_reflect::<score_v3::Score>(),
        }
    }
}

fn scored(host: &mut ScriptHost) -> (World, Entity) {
    let mut world = World::new(WorldDesc::default());
    host.add_plugin(Box::new(ScoreGame(1)), &mut world).unwrap();
    let e = world.spawn();
    world
        .insert(
            e,
            score_v1::Score {
                points: 42,
                label: "lap".into(),
            },
        )
        .unwrap();
    (world, e)
}

#[test]
fn swap_migrates_renamed_added_and_removed_fields() {
    let mut host = ScriptHost::new();
    let (mut world, e) = scored(&mut host);
    let report = host.add_plugin(Box::new(ScoreGame(2)), &mut world).unwrap();
    assert_eq!(
        world.get::<score_v2::Score>(e),
        Some(&score_v2::Score {
            total: 42,
            bonus: 0
        })
    );
    let [m] = report.migrations.as_slice() else {
        panic!("one migration: {:?}", report.migrations);
    };
    assert_eq!(m.type_name, "euc_script::tests::Score");
    assert_eq!(m.renamed, [("points".to_string(), "total".to_string())]);
    assert_eq!(m.added, ["bonus"]);
    assert_eq!(m.removed, ["label"]);
    assert!(m.lossy(), "dropping `label` is reported");
}

mod moved_a {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    pub struct Lap {
        pub n: u32,
    }
    impl euc_ecs::Component for Lap {}

    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    #[reflect(path = "euc_script::tests::Pinned")]
    pub struct Pinned {
        pub n: u32,
    }
    impl euc_ecs::Component for Pinned {}
}

mod moved_b {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    pub struct Lap {
        pub n: u32,
    }
    impl euc_ecs::Component for Lap {}

    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    #[reflect(path = "euc_script::tests::Pinned")]
    pub struct Pinned {
        pub n: u32,
    }
    impl euc_ecs::Component for Pinned {}
}

/// Version 1 keeps `Lap` and `Pinned` in `moved_a`; version 2 moves both to `moved_b`.
struct MovedGame(u32);

impl GamePlugin for MovedGame {
    fn name(&self) -> &'static str {
        "moved_game"
    }
    fn version(&self) -> u32 {
        self.0
    }
    fn register(&self, world: &mut World) {
        if self.0 == 1 {
            world.register_reflect::<moved_a::Lap>();
            world.register_reflect::<moved_a::Pinned>();
        } else {
            world.register_reflect::<moved_b::Lap>();
            world.register_reflect::<moved_b::Pinned>();
        }
    }
}

#[test]
fn pinned_path_survives_module_move() {
    let mut host = ScriptHost::new();
    let mut world = World::new(WorldDesc::default());
    host.add_plugin(Box::new(MovedGame(1)), &mut world).unwrap();
    let e = world.spawn();
    world.insert(e, moved_a::Lap { n: 3 }).unwrap();
    world.insert(e, moved_a::Pinned { n: 4 }).unwrap();
    let report = host.add_plugin(Box::new(MovedGame(2)), &mut world).unwrap();
    // The pinned type keeps its path, so its column is restored.
    assert_eq!(
        world.get::<moved_b::Pinned>(e),
        Some(&moved_b::Pinned { n: 4 })
    );
    // The unpinned one moved path: its column is dropped and named.
    assert_eq!(report.types_dropped, ["euc_script::tests::moved_a::Lap"]);
    assert_eq!(world.get::<moved_b::Lap>(e), None);
}

#[test]
fn swap_keeps_parent_links() {
    use euc_ecs::{ChildOf, Children};
    let mut host = ScriptHost::new();
    let (mut world, e) = scored(&mut host);
    let parent = world.spawn();
    let other = world.spawn();
    world.insert(e, ChildOf(parent)).unwrap();
    world.insert(other, ChildOf(parent)).unwrap();
    host.add_plugin(Box::new(ScoreGame(2)), &mut world).unwrap();
    assert_eq!(world.get::<ChildOf>(e), Some(&ChildOf(parent)));
    assert_eq!(
        world.get::<Children>(parent).map(|kids| kids.0.clone()),
        Some(vec![e, other])
    );
    world.despawn(parent).unwrap();
    assert!(
        !world.is_alive(e) && !world.is_alive(other),
        "the cascade survives the swap"
    );
}

/// A component holding entity references, the same in every version of [`AimGame`].
#[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
struct Aim {
    at: Option<Entity>,
}
impl Component for Aim {}

struct AimGame(u32);

impl GamePlugin for AimGame {
    fn name(&self) -> &'static str {
        "aim_game"
    }
    fn version(&self) -> u32 {
        self.0
    }
    fn register(&self, world: &mut World) {
        world.register_reflect::<Aim>();
    }
}

#[test]
fn swap_keeps_entity_refs() {
    let mut host = ScriptHost::new();
    let mut world = World::new(WorldDesc::default());
    host.add_plugin(Box::new(AimGame(1)), &mut world).unwrap();
    let ents: Vec<Entity> = (0..4).map(|_| world.spawn()).collect();
    world.insert(ents[0], Aim { at: Some(ents[1]) }).unwrap();
    world.insert(ents[1], Aim { at: None }).unwrap();
    world.insert(ents[2], Aim { at: Some(ents[3]) }).unwrap();
    // Out of index order, so the live world reuses slot 1 before slot 3.
    world.despawn(ents[3]).unwrap();
    world.despawn(ents[1]).unwrap();
    host.add_plugin(Box::new(AimGame(2)), &mut world).unwrap();
    assert_eq!(host.plugin(), Some(("aim_game", 2)));
    assert_eq!(world.get::<Aim>(ents[0]), Some(&Aim { at: Some(ents[1]) }));
    assert_eq!(
        world.get::<Aim>(ents[2]),
        Some(&Aim { at: Some(ents[3]) }),
        "a stale handle survives the swap"
    );
    let next = world.spawn();
    assert_eq!(
        (next.index(), next.generation()),
        (1, 2),
        "spawns after the swap match the live world"
    );
}

#[test]
fn missing_migration_refuses_the_swap_or_resets_by_policy() {
    let mut host = ScriptHost::new();
    let (mut world, e) = scored(&mut host);
    let err = host
        .add_plugin(Box::new(ScoreGame(3)), &mut world)
        .unwrap_err();
    assert!(
        matches!(&err, ScriptError::MigrationMissing { type_path } if type_path.contains("Score.streak")),
        "{err}"
    );
    assert_eq!(
        host.plugin(),
        Some(("score_game", 1)),
        "the old code keeps running"
    );
    assert_eq!(world.get::<score_v1::Score>(e).map(|s| s.points), Some(42));

    let mut host = ScriptHost::with_settings(ScriptSettings {
        migration_policy: MigrationPolicy::DefaultInit,
        ..ScriptSettings::default()
    });
    let (mut world, e) = scored(&mut host);
    let report = host.add_plugin(Box::new(ScoreGame(3)), &mut world).unwrap();
    assert_eq!(report.migrations[0].reset, ["streak"]);
    assert!(report.migrations[0].lossy());
    assert_eq!(
        world.get::<score_v3::Score>(e),
        Some(&score_v3::Score {
            points: 42,
            label: "lap".into(),
            streak: 0
        })
    );
}

#[test]
fn library_with_wrong_fingerprint_is_refused_and_nothing_changes() {
    let dir = std::env::temp_dir().join(format!("eucalyptus-plugin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let header = |fingerprint: [u8; 32], abi: u32| {
        format!(
            "#[repr(C)] pub struct H {{ m: u32, a: u32, f: [u8; 32] }}\n\
             #[no_mangle] pub static EUC_PLUGIN_HEADER: H = H {{ m: {}, a: {abi}, f: {fingerprint:?} }};\n",
            PLUGIN_MAGIC
        )
    };
    let mut other = BUILD_FINGERPRINT;
    other[0] ^= 1;
    let cases = [
        ("fingerprint", header(other, PLUGIN_ABI)),
        ("abi", header(BUILD_FINGERPRINT, PLUGIN_ABI + 1)),
        (
            "type",
            header(BUILD_FINGERPRINT, PLUGIN_ABI)
                + "#[no_mangle] pub fn euc_plugin_type_name() -> &'static str { \"dyn other::Plugin\" }\n",
        ),
        (
            "none",
            "#[no_mangle] pub extern \"C\" fn nothing() {}\n".to_string(),
        ),
        // SCRIPT-31: a library without the code pin link is refused before its entry point
        // runs, so no pin it makes can miss the host's registry.
        (
            "unlinked",
            header(BUILD_FINGERPRINT, PLUGIN_ABI)
                + &format!(
                    "#[no_mangle] pub fn euc_plugin_type_name() -> &'static str {{ {:?} }}\n",
                    std::any::type_name::<dyn GamePlugin>()
                ),
        ),
    ];
    let mut host = ScriptHost::new();
    let mut world = World::new(WorldDesc::default());
    host.add_plugin(game(1, 1, false), &mut world).unwrap();
    let e = world.spawn();
    world.insert(e, Hit(1)).unwrap();
    for (name, source) in cases {
        let src = dir.join(format!("{name}.rs"));
        let lib = dir.join(format!("lib{name}.so"));
        std::fs::write(&src, source).unwrap();
        compile_cdylib(&src, &lib);
        let err = host.swap_plugin(&lib, &mut world).unwrap_err();
        let text = err.to_string();
        match name {
            "fingerprint" => assert!(text.contains("fingerprint mismatch"), "{text}"),
            "abi" => assert!(text.contains("plugin ABI"), "{text}"),
            "type" => assert!(text.contains("does not return"), "{text}"),
            "unlinked" => assert!(text.contains("no euc_plugin_link_code_pins"), "{text}"),
            _ => assert!(text.contains("EUC_PLUGIN_HEADER"), "{text}"),
        }
        assert_eq!(host.plugin(), Some(("static_game", 1)));
        assert_eq!(
            world.get::<Hit>(e),
            Some(&Hit(1)),
            "{name}: the world is untouched"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn capture_and_generation_still_work() {
    let world = World::new(WorldDesc::default());
    let snap = world.snapshot_entities().unwrap();
    let mut host = ScriptHost::new();
    host.capture(&snap);
    assert_eq!(host.reload(), 1);
    assert_eq!(host.preserved(), Some(snap.as_str()));
}

fn compile_cdylib(src: &Path, out: &Path) {
    let status = Command::new("rustc")
        .arg("--crate-type")
        .arg("cdylib")
        .arg("-o")
        .arg(out)
        .arg(src)
        .status()
        .expect("rustc");
    assert!(status.success(), "rustc cdylib failed");
}

#[test]
fn every_core_kind_has_a_signature_with_its_default_params() {
    use crate::nodes::{default_params, node_signature, CORE_NODE_KINDS};
    let api = ScriptApi::new(ApiVersion::new(1, 0));
    let vars = vec![GraphVariable {
        name: "count".into(),
        ty: PinType::Int,
        default: None,
    }];
    for (kind, _) in CORE_NODE_KINDS {
        let mut graph = ScriptGraph::new(ApiVersion::new(1, 0));
        let mut params: Vec<(&str, Literal)> = default_params(kind);
        if kind.starts_with("var.") {
            params = vec![("name", text("count"))];
        }
        let id = graph.add_with(kind, &params);
        let node = graph.node(id).unwrap();
        let found = node_signature(node, &api, &vars);
        if kind.starts_with("host.") {
            assert!(found.is_err(), "{kind} needs an item of the host API");
        } else {
            let sig = found.unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert_eq!(
                sig.event,
                kind.starts_with("event.") && *kind != "event.emit"
            );
        }
    }
}

#[test]
fn graph_level_error_has_no_node() {
    let mut g = ScriptGraph::new(API);
    g.graph_version = GRAPH_VERSION + 1;
    g.add_variable("speed", PinType::Exec, None);
    let api = ScriptApi::new(API);
    let diags = GraphCompiler::diagnostics(&g, &api);
    let version = diags.iter().find(|d| d.message.contains("newer")).unwrap();
    assert_eq!(version.site(), DiagnosticSite::Graph);
    assert_eq!((version.node, version.pin.as_ref()), (None, None));
    assert!(
        version.to_string().starts_with("error: graph:"),
        "{version}"
    );
    let variable = diags.iter().find(|d| d.message.contains("Exec")).unwrap();
    assert_eq!(variable.site(), DiagnosticSite::Variable("speed".into()));
    assert!(variable.node.is_none());
}

#[test]
fn interpret_in_pie_picks_the_backend() {
    let off = ScriptSettings::from_settings(|key| {
        (key == INTERPRET_IN_PIE_KEY).then_some(SettingValue::Bool(false))
    });
    assert!(!off.interpret_in_pie);
    assert_eq!(off.graph_backend(true), GraphBackend::Compiled);
    let on = ScriptSettings::default();
    assert_eq!(on.graph_backend(true), GraphBackend::Interpreter);
    assert_eq!(on.graph_backend(false), GraphBackend::Compiled);
    let mut host = ScriptHost::with_settings(off);
    host.set_in_play(true);
    assert_eq!(
        host.graph_backend(),
        (GraphBackend::Compiled, GraphBackend::Interpreter)
    );
}

/// Runs the gate graph for nine executed ticks with the close event before tick 6, driving the
/// debugger with `drive` whenever a tick reports the host paused. Returns the log, the final
/// state and every breakpoint hit.
fn debugged_gate_run(
    breakpoints: &[NodeId],
    drive: &dyn Fn(&mut ScriptHost, usize),
) -> (Vec<i64>, GraphState, Vec<BreakpointHit>) {
    let mut b = bindings();
    let program = GraphCompiler::compile(&gate_graph(), b.api()).unwrap();
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    for node in breakpoints {
        host.set_breakpoint(id, *node).unwrap();
    }
    let mut game = Game::default();
    let (mut tick, mut pauses, mut hits, mut raised) = (0, 0, Vec::new(), false);
    while tick < 9 {
        // The game raises the event once; it waits in the queue while the host is paused.
        if tick == 6 && !raised {
            host.raise_custom("close");
            raised = true;
        }
        let report = host.tick(&mut game, &mut b, &TickEnv::fixed(tick, 1.0 / 120.0));
        if report.paused {
            drive(&mut host, pauses);
            pauses += 1;
            assert!(pauses < 100, "the debugger never let the host run");
            continue;
        }
        hits.extend(report.breakpoint);
        tick += 1;
    }
    (game.log, host.graph_state(id).unwrap().clone(), hits)
}

#[cfg(feature = "interpreter")]
#[test]
fn breakpoint_pauses_at_node() {
    let mut b = bindings();
    let program = GraphCompiler::compile(&gate_graph(), b.api()).unwrap();
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    // gate_graph's nodes in order: begin play 1, delay 2, gate 3, tick 4, sequence 5,
    // log(tick) 6, do-once 7, log(100) 8, close 9.
    let log_tick = NodeId(6);
    assert!(matches!(
        host.set_breakpoint(id, NodeId(1)),
        Err(ScriptError::NoBreakTarget(NodeId(1)))
    ));
    host.set_breakpoint(id, log_tick).unwrap();
    assert_eq!(host.breakpoints(id), vec![log_tick]);
    let mut game = Game::default();

    // The gate opens at tick 3: the first log pauses the host after that tick.
    let reports = run_ticks(&mut host, &mut game, &mut b, 0, 4);
    assert!(reports[..3]
        .iter()
        .all(|r| r.breakpoint.is_none() && !r.paused));
    let hit = reports[3].breakpoint.clone().expect("hit at tick 3");
    assert_eq!((hit.module, hit.node, hit.tick), (id.0, log_tick, 3));
    let value = hit.pins.iter().find(|p| p.pin == "value" && !p.output);
    assert_eq!(value.map(|p| p.value), Some(DebugValue::Int(3)));
    assert!(host.debug_paused());
    assert_eq!(host.breakpoint_hit(), Some(&hit));
    // The tick that hit ran to its end: the do-once after the log ran too.
    assert_eq!(game.log, vec![3, 100]);

    // Paused: ticks run nothing until the debugger steps.
    let held = host.tick(&mut game, &mut b, &TickEnv::fixed(4, 1.0 / 120.0));
    assert!(held.paused && held.breakpoint.is_none());
    assert_eq!(game.log, vec![3, 100]);
    let pins = host.pin_values(id, log_tick).unwrap();
    assert!(pins.contains(&PinValue {
        pin: "value".into(),
        output: false,
        value: DebugValue::Int(3),
    }));

    // Step runs tick 4, which hits again; without the breakpoint a step still pauses after it.
    host.debug_step();
    let stepped = host.tick(&mut game, &mut b, &TickEnv::fixed(4, 1.0 / 120.0));
    assert_eq!(stepped.breakpoint.map(|h| h.tick), Some(4));
    host.clear_breakpoint(id, log_tick).unwrap();
    host.debug_step();
    let stepped = host.tick(&mut game, &mut b, &TickEnv::fixed(5, 1.0 / 120.0));
    assert!(!stepped.paused && stepped.breakpoint.is_none());
    assert!(host.debug_paused() && host.breakpoint_hit().is_none());
    assert!(
        host.tick(&mut game, &mut b, &TickEnv::fixed(6, 1.0 / 120.0))
            .paused
    );
    host.debug_continue();
    run_ticks(&mut host, &mut game, &mut b, 6, 2);
    assert!(!host.debug_paused());
    assert_eq!(game.log, vec![3, 100, 4, 5, 6, 7]);
}

#[cfg(feature = "interpreter")]
#[test]
fn debugging_never_changes_results() {
    let (log, state, hits) = debugged_gate_run(&[], &|_, _| unreachable!());
    assert!(hits.is_empty());
    assert_eq!(log, vec![3, 100, 4, 5]);
    // Break on the logs and alternate step and continue at every pause.
    let drive = |host: &mut ScriptHost, pause: usize| {
        if pause.is_multiple_of(2) {
            host.debug_step();
        } else {
            host.debug_continue();
        }
    };
    let (debug_log, debug_state, hits) = debugged_gate_run(&[NodeId(6), NodeId(8)], &drive);
    assert_eq!(debug_log, log);
    assert_eq!(
        debug_state, state,
        "same state with and without the debugger"
    );
    assert_eq!(
        hits.iter().map(|h| (h.tick, h.node)).collect::<Vec<_>>(),
        vec![(3, NodeId(6)), (4, NodeId(6)), (5, NodeId(6))]
    );
}

#[cfg(feature = "interpreter")]
#[test]
fn debug_protocol_round_trips() {
    let mut b = bindings();
    let program = GraphCompiler::compile(&gate_graph(), b.api()).unwrap();
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    let mut game = Game::default();
    let ask = |host: &mut ScriptHost, json: &str| {
        let request: DebugRequest = serde_json::from_str(json).unwrap();
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(
            serde_json::from_str::<DebugRequest>(&text).unwrap(),
            request
        );
        let response = host.debug(&request);
        let text = serde_json::to_string(&response).unwrap();
        assert_eq!(
            serde_json::from_str::<DebugResponse>(&text).unwrap(),
            response,
            "{text}"
        );
        response
    };
    let set = format!(
        r#"{{"request":"set_breakpoint","module":{},"node":6}}"#,
        id.0
    );
    assert_eq!(ask(&mut host, &set), DebugResponse::Ok);
    assert_eq!(
        ask(
            &mut host,
            &format!(r#"{{"request":"breakpoints","module":{}}}"#, id.0)
        ),
        DebugResponse::Breakpoints {
            module: id.0,
            nodes: vec![NodeId(6)]
        }
    );
    let bad = ask(
        &mut host,
        r#"{"request":"set_breakpoint","module":99,"node":6}"#,
    );
    assert!(matches!(bad, DebugResponse::Error { .. }));
    let entry = format!(
        r#"{{"request":"set_breakpoint","module":{},"node":4}}"#,
        id.0
    );
    assert!(matches!(
        ask(&mut host, &entry),
        DebugResponse::Error { .. }
    ));

    run_ticks(&mut host, &mut game, &mut b, 0, 4);
    let DebugResponse::State {
        paused: true,
        stepping: false,
        hit: Some(hit),
    } = ask(&mut host, r#"{"request":"state"}"#)
    else {
        panic!("not paused on a hit");
    };
    assert_eq!((hit.node, hit.tick), (NodeId(6), 3));
    let pins = format!(r#"{{"request":"pins","module":{},"node":6}}"#, id.0);
    let DebugResponse::Pins { pins, .. } = ask(&mut host, &pins) else {
        panic!("no pins");
    };
    assert_eq!(pins, hit.pins);
    let vars = format!(r#"{{"request":"variables","module":{}}}"#, id.0);
    assert!(matches!(
        ask(&mut host, &vars),
        DebugResponse::Variables { .. }
    ));
    assert_eq!(ask(&mut host, r#"{"request":"step"}"#), DebugResponse::Ok);
    assert!(matches!(
        ask(&mut host, r#"{"request":"state"}"#),
        DebugResponse::State { stepping: true, .. }
    ));
    let clear = format!(
        r#"{{"request":"clear_breakpoint","module":{},"node":6}}"#,
        id.0
    );
    assert_eq!(ask(&mut host, &clear), DebugResponse::Ok);
    assert_eq!(
        ask(&mut host, r#"{"request":"continue"}"#),
        DebugResponse::Ok
    );
    assert_eq!(ask(&mut host, r#"{"request":"pause"}"#), DebugResponse::Ok);
    assert!(
        host.tick(&mut game, &mut b, &TickEnv::fixed(4, 1.0 / 120.0))
            .paused
    );
}

/// SCRIPT-06: compiled code finds its program by fingerprint, so the fingerprint follows every
/// op, register bit and name, and nothing that changes no result.
#[test]
fn program_fingerprint_follows_behaviour_only() {
    let b = bindings();
    let program = GraphCompiler::compile(&gate_graph(), b.api()).unwrap();
    let base = program.fingerprint();
    assert_eq!(base, program.clone().fingerprint());
    let mut moved = program.clone();
    moved.source.0 ^= 1;
    moved.pin_registers.clear();
    moved.capabilities = CapabilitySet::default();
    moved.max_args += 1;
    assert_eq!(moved.fingerprint(), base, "asset id and debugger table");
    let mut changed: Vec<GraphProgram> = Vec::new();
    let mut p = program.clone();
    let reg = p
        .registers
        .iter()
        .position(|v| matches!(v, Value::Int(_)))
        .unwrap();
    p.registers[reg] = match p.registers[reg] {
        Value::Int(n) => Value::Int(n ^ 1),
        v => v,
    };
    changed.push(p);
    let mut p = program.clone();
    let block = p.blocks.iter().position(|b| !b.ops.is_empty()).unwrap();
    p.blocks[block].ops.pop();
    changed.push(p);
    let mut p = program.clone();
    p.host_items[0].push('x');
    changed.push(p);
    let mut p = program.clone();
    p.source_map[0].1 = NodeId(p.source_map[0].1 .0 + 1);
    changed.push(p);
    let mut p = program.clone();
    p.api.minor += 1;
    changed.push(p);
    for (i, p) in changed.iter().enumerate() {
        assert_ne!(p.fingerprint(), base, "change {i}");
    }
    let mut float = program.clone();
    float.registers.push(Value::Float(-0.0));
    let negative = float.fingerprint();
    *float.registers.last_mut().unwrap() = Value::Float(0.0);
    assert_ne!(float.fingerprint(), negative, "a sign bit");
}
