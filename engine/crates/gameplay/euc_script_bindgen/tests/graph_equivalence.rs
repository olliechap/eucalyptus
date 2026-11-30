//! SCRIPT-06: the graph equivalence corpus. Every graph runs on the interpreter and on the Rust
//! the graph back end wrote for it (checked in under `graph_equivalence/compiled/`), over seeded
//! host values, events and variable writes, under every fault policy, with a normal and a tight
//! op budget, with and without wind; the two must agree on everything after every tick.
//!
//! SCRIPT-25: the compiled side runs with every register written back (the whole state must
//! match) and with only live registers written back, as a shipped build runs (everything
//! observable must match; `run.rs` says what that is), and loads the graph either from its
//! program or from its code alone.
//!
//! SCRIPT-27: op-bound logic graphs (`graph_equivalence/logic.rs`, code under
//! `graph_equivalence/logic/`) run the same way, with budgets that run out inside a charge
//! group, and the bench times them beside the corpus.
//!
//! The compiled code is kept fresh by `compiled_code_is_fresh` and `logic_code_is_fresh`:
//! `EUC_BLESS=1` rewrites it.

use std::path::{Path, PathBuf};

use euc_memory::CountingAllocator;
use euc_script::nodes::CORE_NODE_KINDS;
use euc_script::{
    DebugRequest, DebugResponse, FaultPolicy, GraphBackend, GraphCompiler, GraphProgram,
    HostBindings, PinType, RustEmit, ScriptHost, ScriptSettings, TickEnv, Value, WriteBack,
};
use euc_script_bindgen::{GeneratedGraphs, RustGraphs};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

#[path = "graph_equivalence/compiled/mod.rs"]
mod compiled;
#[path = "graph_equivalence/corpus.rs"]
mod corpus;
#[path = "graph_equivalence/logic.rs"]
mod logic;
#[path = "graph_equivalence/logic/mod.rs"]
mod logic_code;
#[path = "graph_equivalence/probe.rs"]
mod probe;
#[path = "graph_equivalence/run.rs"]
mod run;

use probe::{bindings, Probe};
use run::{run_both, Setup};

fn compiled_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/graph_equivalence/compiled")
}

/// Every corpus graph, compiled against the probe's bindings.
fn programs() -> Vec<(String, GraphProgram)> {
    compile_all(corpus::corpus())
}

/// Every logic graph, compiled against the probe's bindings.
fn logic_programs() -> Vec<(String, GraphProgram)> {
    compile_all(logic::graphs())
}

fn compile_all(graphs: Vec<(String, euc_script::ScriptGraph)>) -> Vec<(String, GraphProgram)> {
    let api = bindings().api().clone();
    graphs
        .into_iter()
        .map(|(name, graph)| {
            let program = GraphCompiler::compile(&graph, &api)
                .unwrap_or_else(|d| panic!("{name} does not compile: {d:?}"));
            (name, program)
        })
        .collect()
}

/// The emit options `RustGraphs` gives graph `name`.
fn emit_options(name: &str) -> RustEmit {
    let mut options =
        RustEmit::new(name, "crate::probe::Probe").with_local_crate(env!("CARGO_CRATE_NAME"));
    for info in probe::functions() {
        options = options.with_function(info);
    }
    options
}

/// The registers graph `name`'s code keeps only in locals.
fn locals(name: &str, program: &GraphProgram) -> Vec<euc_script::ir::Reg> {
    emit_options(name).local_registers(program)
}

/// The corpus as `RustGraphs` writes it.
fn generate(programs: &[(String, GraphProgram)]) -> GeneratedGraphs {
    let mut graphs =
        RustGraphs::new("crate::probe::Probe").with_local_crate(env!("CARGO_CRATE_NAME"));
    for info in probe::functions() {
        graphs = graphs.with_function(info);
    }
    for (name, program) in programs {
        graphs.add(name, program).unwrap();
    }
    graphs.generate()
}

#[test]
fn compiled_code_is_fresh() {
    let programs = programs();
    assert_eq!(programs.len(), corpus::SIZE);
    if let Err(stale) = generate(&programs).sync(&compiled_dir()) {
        panic!("{stale}");
    }
}

#[test]
fn logic_code_is_fresh() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/graph_equivalence/logic");
    if let Err(stale) = generate(&logic_programs()).sync(&dir) {
        panic!("{stale}");
    }
}

#[test]
fn emitting_twice_gives_the_same_text() {
    let programs = programs();
    assert_eq!(generate(&programs), generate(&programs));
    // And compiling the graph again gives the same program and text.
    assert_eq!(generate(&programs), generate(&self::programs()));
}

#[test]
fn emitted_code_has_no_unsafe() {
    for (name, text) in generate(&programs()).files() {
        if name == GeneratedGraphs::MOD {
            continue;
        }
        assert!(text.contains("#![forbid(unsafe_code)]"), "{name}");
        let unsafe_uses = text.matches("unsafe").count();
        assert_eq!(unsafe_uses, 1, "{name} says unsafe beyond its forbid");
    }
}

fn setups() -> Vec<Setup> {
    let mut out = Vec::new();
    for seed in 0..2 {
        for policy in [
            FaultPolicy::SkipThisTick,
            FaultPolicy::DisableModule,
            FaultPolicy::ReloadLastGood,
        ] {
            for max_ops in [100_000, 60] {
                for write_back in [WriteBack::All, WriteBack::Live] {
                    out.push(Setup {
                        seed,
                        ticks: 40,
                        policy,
                        max_ops,
                        wind: seed == 1,
                        write_back,
                        from_code: seed == 1,
                    });
                }
            }
        }
    }
    out
}

#[test]
fn every_graph_runs_the_same_on_both_back_ends() {
    let mut failures = Vec::new();
    for (name, program) in programs() {
        let locals = locals(&name, &program);
        for setup in setups() {
            if let Err(why) = run_both(&name, &program, setup, compiled::add_all, &locals) {
                failures.push(why);
                break;
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} graphs diverge:\n{}",
        failures.len(),
        corpus::SIZE,
        failures.join("\n")
    );
}

/// SCRIPT-27: the logic graphs agree on both back ends, with budgets that run out at every op
/// of a loop's first pass, so inside every charge group and at every terminator.
#[test]
fn logic_graphs_run_the_same_on_both_back_ends() {
    let mut failures = Vec::new();
    for (name, program) in logic_programs() {
        let locals = locals(&name, &program);
        for max_ops in (1..=40).chain([100_000]) {
            for write_back in [WriteBack::All, WriteBack::Live] {
                let setup = Setup {
                    seed: 0,
                    ticks: 6,
                    policy: FaultPolicy::SkipThisTick,
                    max_ops,
                    wind: false,
                    write_back,
                    from_code: max_ops % 2 == 0,
                };
                if let Err(why) = run_both(&name, &program, setup, logic_code::add_all, &locals) {
                    failures.push(format!("{why} (budget {max_ops}, {write_back:?})"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Ops and terminators of `programs`, and the charges their shipped code makes.
fn ops_and_charges(programs: &[(String, GraphProgram)]) -> (usize, usize) {
    let (mut ops, mut charges) = (0, 0);
    for (name, program) in programs {
        ops += program
            .blocks
            .iter()
            .map(|b| b.ops.len() + 1)
            .sum::<usize>();
        let text = GraphCompiler::emit_rust(program, &emit_options(name));
        // `f.charge()?` outside `if ALL` charges one op in both modes; an `if !ALL` charge is
        // a group's in shipped code.
        charges += text
            .lines()
            .map(str::trim)
            .filter(|l| *l == "f.charge()?;" || l.starts_with("if !ALL { f.charge_"))
            .count();
    }
    (ops, charges)
}

/// SCRIPT-27: shipped code charges the budget once per group of ops, not once per op. The
/// corpus's random graphs call the host often, and each call ends a group; the logic graphs
/// are mostly maths.
#[test]
fn charges_are_grouped() {
    let (ops, charges) = ops_and_charges(&programs());
    println!("corpus: {charges} charges for {ops} ops and terminators");
    assert!(charges * 4 < ops * 3, "corpus: {charges} charges for {ops}");
    let (ops, charges) = ops_and_charges(&logic_programs());
    println!("logic: {charges} charges for {ops} ops and terminators");
    assert!(charges * 3 < ops, "logic: {charges} charges for {ops}");
}

/// Each block's text in `text`, by block: what follows its `// Block <n>,` comment up to the
/// next one.
fn block_texts(text: &str) -> Vec<(u32, String)> {
    let mut blocks: Vec<(u32, String)> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("// Block ") {
            let n = rest.split(',').next().and_then(|n| n.parse().ok()).unwrap();
            blocks.push((n, String::new()));
        } else if let Some((_, body)) = blocks.last_mut() {
            body.push_str(trimmed);
            body.push('\n');
        }
    }
    blocks
}

/// Whether `text` uses `name` as a whole word.
fn uses(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        !word(text[..at].chars().next_back()) && !word(text[at + name.len()..].chars().next())
    })
}

/// SCRIPT-28: a register one block computes and a later block of the same run reads stays a
/// Rust local (it is not written back under `Live`), and the logic graphs' loops keep theirs.
#[test]
fn registers_cross_blocks_in_locals() {
    let mut crossing = 0;
    for (name, program) in logic_programs().into_iter().chain(programs()) {
        let text = GraphCompiler::emit_rust(&program, &emit_options(&name));
        let blocks = block_texts(&text);
        for reg in locals(&name, &program) {
            let local = format!("r{}", reg.0);
            let bound = |body: &str| {
                body.contains(&format!("let {local}:")) || body.contains(&format!("{local} = "))
            };
            let writers: Vec<u32> = blocks
                .iter()
                .filter(|(_, b)| bound(b))
                .map(|(n, _)| *n)
                .collect();
            if blocks
                .iter()
                .any(|(n, b)| !writers.contains(n) && uses(b, &local))
            {
                crossing += 1;
            }
        }
    }
    println!("{crossing} registers stay in locals across blocks");
    assert!(crossing > 0, "no register stays in a local across blocks");
    // `logic_float_loop`'s counter, computed in its first block and read by the next two.
    let program = logic_programs()
        .into_iter()
        .find(|(n, _)| n == "logic_float_loop")
        .unwrap()
        .1;
    let kept = locals("logic_float_loop", &program);
    let text = GraphCompiler::emit_rust(&program, &emit_options("logic_float_loop"));
    let blocks = block_texts(&text);
    let counter = kept
        .iter()
        .map(|r| format!("r{}", r.0))
        .find(|r| uses(&blocks[1].1, r) && blocks[0].1.contains(&format!("let {r}:")));
    assert!(
        counter.is_some(),
        "the loop counter is written back:\n{text}"
    );
}

/// SCRIPT-28: a block only a goto from one other block leads into is emitted inline after it,
/// so `run` has fewer arms than the program has blocks.
#[test]
fn successors_are_inlined() {
    for (label, set) in [("logic", logic_programs()), ("corpus", programs())] {
        let (mut blocks, mut arms) = (0, 0);
        for (name, program) in &set {
            let text = GraphCompiler::emit_rust(program, &emit_options(name));
            blocks += program.blocks.len();
            arms += text
                .lines()
                .map(str::trim)
                .filter(|l| {
                    l.strip_suffix(" => {")
                        .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
                })
                .count();
        }
        println!("{label}: {arms} arms for {blocks} blocks");
        assert!(arms < blocks, "{label}: {arms} arms for {blocks} blocks");
    }
}

#[test]
fn the_corpus_covers_every_node_kind() {
    let graphs = corpus::corpus();
    let used = corpus::kinds_used(&graphs);
    for (kind, _) in CORE_NODE_KINDS {
        assert!(used.contains_key(*kind), "no corpus graph uses {kind}");
    }
    for kind in ["host.get", "host.set"] {
        assert!(used.contains_key(kind), "no corpus graph uses {kind}");
    }
    let api = bindings();
    for item in api.api().items() {
        if matches!(item.kind, euc_script::ApiItemKind::Function { .. }) {
            let key = format!("host.call {}", item.name);
            assert!(
                used.contains_key(&key),
                "no corpus graph calls {}",
                item.name
            );
        }
    }
    // Every terminator and pin type, in the programs.
    let programs = programs();
    let mut terms = std::collections::BTreeSet::new();
    let mut types = std::collections::BTreeSet::new();
    for (_, p) in &programs {
        for block in &p.blocks {
            terms.insert(format!("{:?}", std::mem::discriminant(&block.term)));
        }
        for value in &p.registers {
            types.insert(value.ty().name());
        }
    }
    assert_eq!(terms.len(), 6, "terminators used: {terms:?}");
    assert_eq!(types.len(), 9, "pin types used: {types:?}");
}

#[test]
fn closures_and_overlapping_contexts_go_through_the_bindings() {
    let programs = programs();
    let (_, faults) = programs
        .iter()
        .find(|(n, _)| n == "fx_host_faults")
        .unwrap();
    let mut options = RustEmit::new("fx_host_faults", "crate::probe::Probe")
        .with_local_crate(env!("CARGO_CRATE_NAME"));
    for info in probe::functions() {
        options = options.with_function(info);
    }
    let direct = options.direct_items(faults);
    for item in [
        "probe::ratio",
        "probe::tag",
        "probe::scaled",
        "probe::bump",
        "probe::pick",
    ] {
        assert!(
            direct.iter().any(|d| d == item),
            "{item} is not called directly"
        );
    }
    for item in ["fx.fail", "fx.wrong", "probe::twice", "p.int"] {
        assert!(
            !direct.iter().any(|d| d == item),
            "{item} is called directly"
        );
    }
    let text = GraphCompiler::emit_rust(faults, &options);
    assert!(text.contains("crate::probe::api::ratio(a0, a1)"), "{text}");
    assert!(text.contains("call \"probe::twice\"\n"), "{text}");
    // A context parameter between script parameters keeps its place.
    let (_, direct_calls) = programs
        .iter()
        .find(|(n, _)| n == "fx_direct_calls")
        .unwrap();
    let text = GraphCompiler::emit_rust(direct_calls, &options);
    assert!(
        text.contains("crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx))"),
        "{text}"
    );
}

fn tick_all(host: &mut ScriptHost, probe: &mut Probe, b: &mut HostBindings<Probe>, n: u64) {
    let report = host.tick(probe, b, &TickEnv::fixed(n, 0.5));
    assert!(report.faults.is_empty(), "{:?}", report.faults);
}

fn program(name: &str) -> GraphProgram {
    programs().into_iter().find(|(n, _)| n == name).unwrap().1
}

#[test]
fn compiled_code_runs_only_when_asked_and_matching() {
    let program = program("fx_direct_calls");
    let mut b = bindings();
    compiled::add_all(&mut b);
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    let mut probe = Probe::default();
    // Outside Play the setting asks for compiled graphs, and the code is there.
    tick_all(&mut host, &mut probe, &mut b, 0);
    assert_eq!(host.module_backend(id), Some(GraphBackend::Compiled));
    assert_eq!(
        host.graph_backend(),
        (GraphBackend::Compiled, GraphBackend::Compiled)
    );
    // In Play with `interpret_in_pie` on, the interpreter.
    host.set_in_play(true);
    tick_all(&mut host, &mut probe, &mut b, 1);
    assert_eq!(host.module_backend(id), Some(GraphBackend::Interpreter));
    assert_eq!(
        host.graph_backend(),
        (GraphBackend::Interpreter, GraphBackend::Interpreter)
    );
    // `interpret_in_pie` off: compiled in Play too.
    host.set_settings(ScriptSettings {
        interpret_in_pie: false,
        ..ScriptSettings::default()
    });
    tick_all(&mut host, &mut probe, &mut b, 2);
    assert_eq!(host.module_backend(id), Some(GraphBackend::Compiled));
    // An edited graph has no code yet: it is interpreted until it is emitted again.
    let mut edited = corpus::corpus()
        .into_iter()
        .find(|(n, _)| n == "fx_direct_calls")
        .unwrap()
        .1;
    edited.add_variable("extra", PinType::Bool, None);
    let edited = GraphCompiler::compile(&edited, b.api()).unwrap();
    assert_ne!(edited.fingerprint(), program.fingerprint());
    host.reload_graph(id, &edited).unwrap();
    tick_all(&mut host, &mut probe, &mut b, 3);
    assert_eq!(host.module_backend(id), Some(GraphBackend::Interpreter));
    assert_eq!(
        host.graph_backend(),
        (GraphBackend::Compiled, GraphBackend::Interpreter)
    );
    // Back to the program the code was emitted from: compiled again.
    host.reload_graph(id, &program).unwrap();
    tick_all(&mut host, &mut probe, &mut b, 4);
    assert_eq!(host.module_backend(id), Some(GraphBackend::Compiled));
    // Without the code in the bindings, the interpreter.
    let mut bare = bindings();
    tick_all(&mut host, &mut probe, &mut bare, 5);
    assert_eq!(host.module_backend(id), Some(GraphBackend::Interpreter));
    // The asset id does not change the fingerprint.
    let mut moved = program.clone();
    moved.source.0 ^= 0x99;
    assert_eq!(moved.fingerprint(), program.fingerprint());
}

#[test]
fn switching_back_end_keeps_state() {
    for name in [
        "fx_latent_flow",
        "fx_variables",
        "fx_counted_loop",
        "rand_007",
        "rand_042",
    ] {
        let program = program(name);
        // The switching host writes back only live registers (SCRIPT-25), so the registers its
        // code keeps in locals are left out; every value a block or a later tick reads is in.
        let locals: Vec<usize> = locals(name, &program)
            .iter()
            .map(|r| r.0 as usize)
            .collect();
        // Faults skip the tick, so a module keeps running and keeps switching.
        let settings = ScriptSettings {
            fault_policy: FaultPolicy::SkipThisTick,
            ..ScriptSettings::default()
        };
        let mut reference = ScriptHost::with_settings(settings.clone());
        reference.set_in_play(true);
        let mut switching = ScriptHost::with_settings(settings);
        let (mut rb, mut sb) = (bindings(), bindings());
        compiled::add_all(&mut sb);
        let (ri, si) = (
            reference.load_graph(&program).unwrap(),
            switching.load_graph(&program).unwrap(),
        );
        let (mut rp, mut sp) = (Probe::default(), Probe::default());
        for tick in 0..30u64 {
            // Every third tick the switching host changes back end.
            switching.set_in_play(tick % 6 < 3);
            for event in ["e0", "e1", "e2"] {
                if tick % 4 == 1 {
                    reference.raise_custom(event);
                    switching.raise_custom(event);
                }
            }
            if tick % 5 == 2 {
                for host in [&mut reference, &mut switching] {
                    host.trigger_enter("t1", Some(probe::entity(tick as u32)));
                }
            }
            let env = TickEnv::fixed(tick, 0.25);
            let a = reference.tick(&mut rp, &mut rb, &env);
            let b = switching.tick(&mut sp, &mut sb, &env);
            assert_eq!(a.faults, b.faults, "{name} tick {tick}");
            let (ra, sa) = (
                reference.graph_state(ri).unwrap(),
                switching.graph_state(si).unwrap(),
            );
            assert!(
                ra.registers()
                    .iter()
                    .zip(sa.registers())
                    .enumerate()
                    .all(|(i, (x, y))| locals.contains(&i) || run::bits(x) == run::bits(y))
                    && ra
                        .variables()
                        .iter()
                        .zip(sa.variables())
                        .all(|(x, y)| run::bits(x) == run::bits(y))
                    && ra.slots() == sa.slots(),
                "{name} tick {tick}: state differs after a switch"
            );
            let expect = if tick % 6 < 3 {
                GraphBackend::Interpreter
            } else {
                GraphBackend::Compiled
            };
            if b.faults.is_empty() {
                assert_eq!(
                    switching.module_backend(si),
                    Some(expect),
                    "{name} tick {tick}"
                );
            }
        }
    }
}

#[test]
fn breakpoints_hit_in_compiled_code() {
    let program = program("fx_latent_flow");
    let (mut ib, mut cb) = (bindings(), bindings());
    compiled::add_all(&mut cb);
    let mut hosts = [ScriptHost::new(), ScriptHost::new()];
    hosts[0].set_in_play(true);
    let ids: Vec<_> = hosts
        .iter_mut()
        .map(|h| h.load_graph(&program).unwrap())
        .collect();
    // Break on the gate's do-once.
    let node = program
        .blocks
        .iter()
        .find(|b| matches!(b.term, euc_script::ir::IrTerm::DoOnce { reset: false, .. }))
        .unwrap()
        .node;
    for (host, id) in hosts.iter_mut().zip(&ids) {
        let r = host.debug(&DebugRequest::SetBreakpoint { module: id.0, node });
        assert!(!matches!(r, DebugResponse::Error { .. }), "{r:?}");
    }
    let (mut ip, mut cp) = (Probe::default(), Probe::default());
    let mut hits = 0;
    for tick in 0..12u64 {
        for host in hosts.iter_mut() {
            if tick % 3 == 0 {
                host.raise_custom("e0");
            }
        }
        let env = TickEnv::fixed(tick, 0.5);
        let [a, b] = &mut hosts;
        let ra = a.tick(&mut ip, &mut ib, &env);
        let rb = b.tick(&mut cp, &mut cb, &env);
        assert_eq!(b.module_backend(ids[1]), Some(GraphBackend::Compiled));
        assert_eq!(ra.paused, rb.paused, "tick {tick}");
        match (&ra.breakpoint, &rb.breakpoint) {
            (Some(x), Some(y)) => {
                hits += 1;
                assert_eq!((x.node, x.tick), (y.node, y.tick));
                assert_eq!(x.pins.len(), y.pins.len());
                for (p, q) in x.pins.iter().zip(&y.pins) {
                    assert_eq!(format!("{p:?}"), format!("{q:?}"));
                }
            }
            (None, None) => {}
            other => panic!("tick {tick}: hits differ: {other:?}"),
        }
        for host in hosts.iter_mut() {
            let r = host.debug(&DebugRequest::Continue);
            assert!(!matches!(r, DebugResponse::Error { .. }), "{r:?}");
        }
    }
    assert!(hits > 0, "the breakpoint never hit");
}

#[test]
fn direct_calls_allocate_nothing() {
    let program = program("fx_direct_calls");
    let mut b = bindings();
    compiled::add_all(&mut b);
    let mut host = ScriptHost::new();
    let id = host.load_graph(&program).unwrap();
    let mut probe = Probe::default();
    // Warm up outside the count: the first ticks resolve the bindings and find the code.
    for n in 0..3 {
        tick_all(&mut host, &mut probe, &mut b, n);
    }
    assert_eq!(host.module_backend(id), Some(GraphBackend::Compiled));
    let ((), allocations) = GLOBAL.measure(|| {
        for n in 3..103 {
            let report = host.tick(&mut probe, &mut b, &TickEnv::fixed(n, 0.5));
            assert!(report.faults.is_empty());
        }
    });
    assert_eq!(allocations, 0, "a compiled tick of direct calls allocated");
    assert!(matches!(host.variable(id, "x"), Some(Value::Float(x)) if x != 0.0));
}

#[test]
fn compiled_layouts_are_their_programs() {
    // The layout each module carries is what the host keeps of its program when it loads the
    // code alone (SCRIPT-25).
    let mut b = bindings();
    compiled::add_all(&mut b);
    for (name, program) in programs() {
        let code = b
            .compiled_graphs()
            .iter()
            .find(|c| c.name() == name)
            .unwrap_or_else(|| panic!("no code for {name}"));
        assert_eq!(code.fingerprint(), program.fingerprint(), "{name}");
        assert_eq!(
            code.layout().into_program(),
            program.layout_only(),
            "{name}: the code's layout is not its program's"
        );
    }
}

#[test]
fn most_results_stay_in_locals() {
    // Over the corpus, the registers compiled code keeps only in locals (SCRIPT-25), against
    // every register some op computes into a local.
    let (mut local, mut graphs_with) = (0usize, 0usize);
    let mut total = 0usize;
    for (name, program) in programs() {
        let n = locals(&name, &program).len();
        local += n;
        graphs_with += usize::from(n > 0);
        total += program.registers.len();
    }
    println!("{local} of {total} registers stay in locals, in {graphs_with} graphs");
    assert!(
        graphs_with * 2 > corpus::SIZE,
        "only {graphs_with} graphs keep a register in a local"
    );
    // A register an entry fills or a later block reads is always written back.
    let program = program("fx_latent_flow");
    let kept = locals("fx_latent_flow", &program);
    for entry in &program.entries {
        for out in &entry.outputs {
            assert!(!kept.contains(out), "entry output {out:?} kept in a local");
        }
    }
}

#[test]
fn live_write_back_leaves_locals_out_of_the_state() {
    // The same run with every register written back and with live ones only: observable state
    // agrees, and some local register's state differs (it was never written back).
    let mut differed = 0;
    for name in ["rand_007", "rand_042", "fx_variables", "fx_direct_calls"] {
        let program = program(name);
        let locals = locals(name, &program);
        let mut states = Vec::new();
        for write_back in [WriteBack::All, WriteBack::Live] {
            let mut b = bindings();
            compiled::add_all(&mut b);
            let mut host = ScriptHost::with_settings(ScriptSettings {
                fault_policy: FaultPolicy::SkipThisTick,
                ..ScriptSettings::default()
            });
            host.set_write_back(write_back);
            assert_eq!(host.write_back(), write_back);
            let id = host.load_graph(&program).unwrap();
            let mut probe = Probe::default();
            let mut faults = Vec::new();
            for n in 0..10 {
                host.raise_custom("e0");
                let report = host.tick(&mut probe, &mut b, &TickEnv::fixed(n, 0.5));
                faults.extend(report.faults.into_iter().map(|(_, m)| m));
            }
            assert_eq!(host.module_backend(id), Some(GraphBackend::Compiled));
            states.push((
                host.graph_state(id).unwrap().clone(),
                (probe.log.0.len(), faults),
            ));
        }
        let (all, live) = (&states[0], &states[1]);
        assert_eq!(all.1, live.1, "{name}: host calls or faults differ");
        assert_eq!(all.0.variables().len(), live.0.variables().len());
        for (i, (x, y)) in all.0.registers().iter().zip(live.0.registers()).enumerate() {
            let local = locals.iter().any(|r| r.0 as usize == i);
            if !local {
                assert_eq!(
                    run::bits(x),
                    run::bits(y),
                    "{name}: live register {i} differs"
                );
            } else if run::bits(x) != run::bits(y) {
                differed += 1;
            }
        }
    }
    assert!(differed > 0, "no local register was left out of the state");
}

#[test]
fn a_graph_loaded_from_its_code_runs_compiled_on_either_setting() {
    let program = program("fx_variables");
    let mut b = bindings();
    compiled::add_all(&mut b);
    let code = *b
        .compiled_graphs()
        .iter()
        .find(|c| c.name() == "fx_variables")
        .unwrap();
    let mut host = ScriptHost::new();
    // In Play the setting asks for the interpreter, but the module has no program to interpret.
    host.set_in_play(true);
    let id = host.load_compiled(&code).unwrap();
    assert_eq!(
        host.graph_program(id).map(|p| p.len()),
        Some(program.blocks.len()),
        "a layout keeps each block and no op"
    );
    let mut reference = ScriptHost::new();
    reference.set_in_play(true);
    let rid = reference.load_graph(&program).unwrap();
    let (mut probe, mut rprobe, mut rb) = (Probe::default(), Probe::default(), bindings());
    for n in 0..8 {
        tick_all(&mut host, &mut probe, &mut b, n);
        tick_all(&mut reference, &mut rprobe, &mut rb, n);
        assert_eq!(host.module_backend(id), Some(GraphBackend::Compiled));
        assert_eq!(
            reference.module_backend(rid),
            Some(GraphBackend::Interpreter)
        );
    }
    for var in &program.state_layout.variables {
        assert_eq!(
            host.variable(id, &var.name).map(|v| run::bits(&v)),
            reference.variable(rid, &var.name).map(|v| run::bits(&v)),
            "variable {}",
            var.name
        );
    }
    // Without the code in the bindings it faults, naming the fingerprint, and never interprets.
    let mut empty = bindings();
    let mut host = ScriptHost::new();
    let id = host.load_compiled(&code).unwrap();
    let report = host.tick(&mut Probe::default(), &mut empty, &TickEnv::fixed(0, 0.5));
    let fault = &report
        .faults
        .first()
        .expect("a module with no code faults")
        .1;
    assert!(
        fault.contains(&format!("{:#018x}", code.fingerprint()))
            && fault.contains("HostBindings::add_compiled"),
        "{fault}"
    );
    assert_eq!(host.stats(id).ops_total, 0);
}

/// A host per corpus graph, as the corpus runs them (so one graph's events do not run in the
/// others): on the interpreter, or on compiled code with `write_back`.
type Side = Vec<(ScriptHost, HostBindings<Probe>, Probe)>;

fn corpus_hosts(programs: &[(String, GraphProgram)], write_back: Option<WriteBack>) -> Side {
    hosts(programs, write_back, compiled::add_all)
}

/// One host per graph, interpreted (`None`) or compiled with `add` giving the code.
fn hosts(
    programs: &[(String, GraphProgram)],
    write_back: Option<WriteBack>,
    add: fn(&mut HostBindings<Probe>),
) -> Side {
    programs
        .iter()
        .map(|(name, program)| {
            let mut host = ScriptHost::with_settings(ScriptSettings {
                fault_policy: FaultPolicy::SkipThisTick,
                ..ScriptSettings::default()
            });
            let mut b = bindings();
            match write_back {
                None => host.set_in_play(true),
                Some(write_back) => {
                    add(&mut b);
                    host.set_write_back(write_back);
                }
            }
            host.load_graph_named(name, program).unwrap();
            (host, b, Probe::default())
        })
        .collect()
}

/// Seconds for `ticks` ticks of every corpus graph, each tick raising the corpus's events.
fn time_ticks(side: &mut Side, from: u64, ticks: u64) -> f64 {
    let started = std::time::Instant::now();
    for (host, b, probe) in side.iter_mut() {
        for t in from..from + ticks {
            host.raise_custom(["e0", "e1", "e2"][(t % 3) as usize]);
            host.trigger_enter("t1", Some(probe::entity(t as u32 % 4)));
            std::hint::black_box(host.tick(probe, b, &TickEnv::fixed(t, 1.0 / 30.0)));
            // The probe logs every host call: the same work on both sides, kept from growing.
            probe.log.0.clear();
        }
    }
    started.elapsed().as_secs_f64()
}

/// SCRIPT-25: the corpus's cost per tick on the interpreter against compiled code with only
/// live registers written back (what a shipped build runs), as a ratio: the module spec's
/// "Graph interpreter vs compiled Rust" budget. It times the graphs that run their warm-up
/// without a fault (about 80 of the 200): a graph that runs out of its op budget every tick
/// measures the fault path, which both back ends share. Also prints compiled code with every
/// register written back (the debug switch). SCRIPT-27: also times the op-bound logic graphs
/// (`graph_equivalence/logic.rs`), where a tick is the graph's own ops, and prints their ratio;
/// the recorded ratio stays the corpus's. Run it in release:
/// `cargo test --release -p euc_script_bindgen --test graph_equivalence
/// bench_graph_compiled_vs_interpreted -- --ignored --nocapture`.
#[test]
#[ignore = "a benchmark"]
fn bench_graph_compiled_vs_interpreted() {
    let _alone = euc_verify_harness::bench::exclusive();
    const TICKS: u64 = 40;
    // The graphs whose interpreted warm-up runs without a fault, in corpus order.
    let all_programs = programs();
    let mut probe_side = corpus_hosts(&all_programs, None);
    time_ticks(&mut probe_side, 0, TICKS);
    let programs: Vec<(String, GraphProgram)> = all_programs
        .iter()
        .zip(&probe_side)
        .filter(|(_, (host, _, _))| host.modules().all(|m| host.stats(m.id).faults == 0))
        .map(|(p, _)| p.clone())
        .collect();
    drop(probe_side);
    let logic = logic_programs();
    let mut sides = [
        corpus_hosts(&programs, None),
        corpus_hosts(&programs, Some(WriteBack::Live)),
        corpus_hosts(&programs, Some(WriteBack::All)),
        hosts(&logic, None, logic_code::add_all),
        hosts(&logic, Some(WriteBack::Live), logic_code::add_all),
    ];
    for side in &mut sides {
        time_ticks(side, 0, TICKS);
        assert!(
            side.iter()
                .all(|(host, _, _)| host.modules().all(|m| host.stats(m.id).faults == 0)),
            "a timed graph faulted"
        );
    }
    let (mut ratios, mut rows) = (Vec::new(), Vec::new());
    for sample in 0..euc_verify_harness::bench::sample_count() as u64 {
        let from = TICKS * (sample + 1);
        let row: Vec<f64> = sides
            .iter_mut()
            .map(|side| time_ticks(side, from, TICKS))
            .collect();
        ratios.push(row[0] / row[1]);
        rows.push(row);
    }
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let per_tick = |s: f64| s * 1e6 / TICKS as f64;
    let column = |i: usize| median(rows.iter().map(|r| r[i]).collect());
    let logic_ratio = median(rows.iter().map(|r| r[3] / r[4]).collect());
    println!(
        "{} of {} graphs (no fault) per tick: interpreted {:.1} us, compiled {:.1} us (live \
         write-back), {:.1} us (every register written back); interpreted / compiled {:.2}x, \
         full write-back / live {:.2}x",
        programs.len(),
        all_programs.len(),
        per_tick(column(0)),
        per_tick(column(1)),
        per_tick(column(2)),
        median(ratios.clone()),
        column(2) / column(1)
    );
    println!(
        "{} op-bound logic graphs per tick: interpreted {:.1} us, compiled {:.1} us (live \
         write-back); interpreted / compiled {:.2}x",
        logic.len(),
        per_tick(column(3)),
        per_tick(column(4)),
        logic_ratio
    );
    euc_verify_harness::bench::record(
        "euc_script::bench_graph_compiled_vs_interpreted",
        "",
        &ratios,
    );
}
