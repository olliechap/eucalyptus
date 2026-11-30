//! SCRIPT-25: a graph runs from its compiled code alone. This test runs with and without
//! euc_script's `interpreter` feature (`xtask test-no-default` builds euc_script without its
//! defaults, as a shipped game takes it): loaded from its code, a graph needs no program and no
//! interpreter; a program with no code runs interpreted only where the interpreter is built, and
//! faults, naming its fingerprint, where it is not.
//!
//! The code under `compiled_only/` is what `GraphCompiler::emit_rust` writes for [`graph`];
//! `EUC_BLESS=1` rewrites it.

use std::path::Path;

use euc_script::{
    GraphBackend, GraphCompiler, GraphProgram, HostBindings, Literal, PinType, RustEmit,
    ScriptGraph, ScriptHost, TickEnv, Value,
};

#[path = "compiled_only/door.rs"]
#[rustfmt::skip]
mod door;

/// The host context the graph is compiled for.
#[derive(Debug, Default, PartialEq)]
pub struct Game {
    height: f64,
    door_open: bool,
    log: Vec<i64>,
}

fn bindings() -> HostBindings<Game> {
    let mut host = HostBindings::new(euc_script::ApiVersion::new(1, 0));
    host.property("pawn.height", PinType::Float, |g: &Game| {
        Value::Float(g.height)
    })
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
    host
}

fn text(s: &str) -> Literal {
    Literal::Text(s.to_string())
}

/// Begin play opens the door after a 2-tick delay. Every tick counts up a variable, then logs
/// the tick when twice the pawn's height is over 1.
fn graph() -> ScriptGraph {
    let mut g = ScriptGraph::new(euc_script::ApiVersion::new(1, 0));
    g.add_variable("count", PinType::Int, Some(Literal::Int(0)));
    let begin = g.add("event.begin_play");
    let delay = g.add("flow.delay");
    g.set_default(delay, "ticks", Literal::Int(2));
    let open = g.add_with("host.set", &[("item", text("door.open"))]);
    g.set_default(open, "value", Literal::Bool(true));
    g.connect(begin, "then", delay, "in");
    g.connect(delay, "completed", open, "in");
    let tick = g.add("event.tick");
    let seq = g.add_with("flow.sequence", &[("outputs", Literal::Int(2))]);
    let get = g.add_with("var.get", &[("name", text("count"))]);
    let add = g.add("int.add");
    g.set_default(add, "b", Literal::Int(1));
    let set = g.add_with("var.set", &[("name", text("count"))]);
    let height = g.add_with("host.get", &[("item", text("pawn.height"))]);
    let twice = g.add("float.mul");
    g.set_default(twice, "b", Literal::Float(2.0));
    let over = g.add("cmp.gt");
    g.set_default(over, "b", Literal::Float(1.0));
    let branch = g.add("flow.branch");
    let log = g.add_with("host.call", &[("item", text("log"))]);
    g.connect(tick, "then", seq, "in");
    g.connect(seq, "then_0", set, "in");
    g.connect(get, "value", add, "a");
    g.connect(add, "result", set, "value");
    g.connect(seq, "then_1", branch, "in");
    g.connect(height, "value", twice, "a");
    g.connect(twice, "result", over, "a");
    g.connect(over, "result", branch, "condition");
    g.connect(branch, "true", log, "in");
    g.connect(tick, "tick", log, "value");
    g
}

fn program() -> GraphProgram {
    GraphCompiler::compile(&graph(), bindings().api()).unwrap()
}

/// Runs ticks `0..n`, the pawn's height rising, and returns the game and every fault.
fn run(host: &mut ScriptHost, b: &mut HostBindings<Game>, n: u64) -> (Game, Vec<String>) {
    let mut game = Game::default();
    let mut faults = Vec::new();
    for t in 0..n {
        game.height = t as f64 * 0.25;
        let report = host.tick(&mut game, b, &TickEnv::fixed(t, 0.5));
        faults.extend(report.faults.into_iter().map(|(_, m)| m));
    }
    (game, faults)
}

#[test]
fn compiled_code_is_fresh() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/compiled_only/door.rs");
    let text = GraphCompiler::emit_rust(&program(), &RustEmit::new("door", "crate::Game"));
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        std::fs::write(&path, &text).unwrap();
    }
    let found = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        found.replace("\r\n", "\n") == text,
        "{} is stale: rerun with EUC_BLESS=1",
        path.display()
    );
}

#[test]
fn a_graph_runs_from_its_code_alone() {
    let mut b = bindings();
    b.add_compiled(door::GRAPH);
    let mut host = ScriptHost::new();
    // In Play the setting asks for the interpreter; a module loaded from code runs its code.
    host.set_in_play(true);
    let id = host.load_compiled(&door::GRAPH).unwrap();
    let kept = host.graph_program(id).unwrap();
    assert!(
        kept.blocks.iter().all(|b| b.ops.is_empty()) && kept.source_map.is_empty(),
        "the module keeps a layout, not a program"
    );
    assert_eq!(kept, &program().layout_only());
    let (game, faults) = run(&mut host, &mut b, 8);
    assert!(faults.is_empty(), "{faults:?}");
    assert_eq!(host.module_backend(id), Some(GraphBackend::Compiled));
    assert_eq!(host.graph_backend().1, GraphBackend::Compiled);
    // Twice the height is over 1 from tick 3; the delay from tick 0 fires at tick 2.
    assert_eq!(game.log, vec![3, 4, 5, 6, 7]);
    assert!(game.door_open);
    assert_eq!(host.variable(id, "count"), Some(Value::Int(8)));
    let stats = host.stats(id);
    assert_eq!((stats.ticks, stats.faults), (8, 0));
}

#[test]
fn a_program_with_no_code_runs_only_where_the_interpreter_is_built() {
    let program = program();
    let mut b = bindings();
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    let (game, faults) = run(&mut host, &mut b, 8);
    if cfg!(feature = "interpreter") {
        assert!(faults.is_empty(), "{faults:?}");
        assert_eq!(host.module_backend(id), Some(GraphBackend::Interpreter));
        assert_eq!(game.log, vec![3, 4, 5, 6, 7]);
    } else {
        // A shipped build never interprets: the module faults (once, then is disabled) and
        // runs nothing.
        assert_eq!(faults.len(), 1, "{faults:?}");
        let fault = &faults[0];
        assert!(
            fault.contains(&format!("{:#018x}", program.fingerprint()))
                && fault.contains("no graph interpreter")
                && fault.contains("`interpreter` feature is off"),
            "{fault}"
        );
        assert_eq!(host.stats(id).ops_total, 0);
        assert!(game.log.is_empty());
    }
    // With its code in the bindings the same program runs compiled in either build.
    let mut b = bindings();
    b.add_compiled(door::GRAPH);
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    let (game, faults) = run(&mut host, &mut b, 8);
    assert!(faults.is_empty(), "{faults:?}");
    assert_eq!(host.module_backend(id), Some(GraphBackend::Compiled));
    assert_eq!(game.log, vec![3, 4, 5, 6, 7]);
}

#[cfg(feature = "interpreter")]
#[test]
fn the_debug_switch_writes_every_register_back() {
    use euc_script::WriteBack;
    let program = program();
    let locals = RustEmit::new("door", "crate::Game").local_registers(&program);
    assert!(
        !locals.is_empty(),
        "the comparison's registers stay in locals"
    );
    let mut reference = ScriptHost::new();
    reference.set_in_play(true);
    let rid = reference.load_graph(&program).unwrap();
    let (rgame, _) = run(&mut reference, &mut bindings(), 8);
    for write_back in [WriteBack::All, WriteBack::Live] {
        let mut b = bindings();
        b.add_compiled(door::GRAPH);
        let mut host = ScriptHost::new();
        host.set_write_back(write_back);
        let id = host.load_compiled(&door::GRAPH).unwrap();
        let (game, _) = run(&mut host, &mut b, 8);
        assert_eq!(game, rgame);
        let (r, c) = (
            reference.graph_state(rid).unwrap(),
            host.graph_state(id).unwrap(),
        );
        assert_eq!(r.variables(), c.variables());
        assert_eq!(r.slots(), c.slots());
        for (i, (x, y)) in r.registers().iter().zip(c.registers()).enumerate() {
            let local = locals.iter().any(|l| l.0 as usize == i);
            match write_back {
                WriteBack::All => assert_eq!(x, y, "register {i}"),
                WriteBack::Live if !local => assert_eq!(x, y, "live register {i}"),
                // Never written back: still its start value.
                WriteBack::Live => assert_eq!(*y, program.registers[i], "local register {i}"),
            }
        }
    }
}
