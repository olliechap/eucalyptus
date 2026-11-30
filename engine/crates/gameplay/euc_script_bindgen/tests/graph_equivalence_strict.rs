//! SCRIPT-06: the graph equivalence corpus in strict math mode (`euc_math::det`), where the
//! interpreter and compiled code must agree and the results must be the same bits on every
//! platform: a hash of every graph's final state and host record is pinned in
//! `goldens/graph_equivalence_strict.txt` (`EUC_BLESS=1` rewrites it). Its own test binary,
//! because strict mode is process-wide.

use std::path::Path;

use euc_script::{FaultPolicy, GraphCompiler, Value, WriteBack};

#[allow(dead_code)]
#[path = "graph_equivalence/compiled/mod.rs"]
mod compiled;
#[allow(dead_code)]
#[path = "graph_equivalence/corpus.rs"]
mod corpus;
#[allow(dead_code)]
#[path = "graph_equivalence/probe.rs"]
mod probe;
#[allow(dead_code)]
#[path = "graph_equivalence/run.rs"]
mod run;

/// FNV-1a 64.
struct Fnv(u64);

impl Fnv {
    fn eat(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn value(&mut self, v: &Value) {
        let (tag, words) = run::bits(v);
        self.eat(&[tag]);
        for w in words {
            self.eat(&w.to_le_bytes());
        }
    }
}

#[test]
fn strict_results_agree_and_are_pinned() {
    euc_math::det::set_strict(true);
    let api = probe::bindings().api().clone();
    let mut lines = Vec::new();
    let mut failures = Vec::new();
    for (name, graph) in corpus::corpus() {
        let program = GraphCompiler::compile(&graph, &api).unwrap();
        let setup = run::Setup {
            seed: 3,
            ticks: 32,
            policy: FaultPolicy::SkipThisTick,
            max_ops: 100_000,
            wind: true,
            // The whole state, as the interpreter leaves it (SCRIPT-25).
            write_back: WriteBack::All,
            from_code: false,
        };
        match run::run_both(&name, &program, setup, compiled::add_all, &[]) {
            Ok((state, probe)) => {
                let mut h = Fnv(0xcbf2_9ce4_8422_2325);
                for v in state
                    .registers()
                    .iter()
                    .chain(state.variables())
                    .chain(&probe.props)
                {
                    h.value(v);
                }
                h.eat(format!("{:?}", state.slots()).as_bytes());
                for entry in &probe.log.0 {
                    h.eat(entry.what.as_bytes());
                    for v in &entry.values {
                        h.value(v);
                    }
                }
                h.eat(&probe.counter.to_le_bytes());
                lines.push(format!("{name} {:016x}", h.0));
            }
            Err(why) => failures.push(why),
        }
    }
    euc_math::det::set_strict(false);
    assert!(
        failures.is_empty(),
        "in strict mode:\n{}",
        failures.join("\n")
    );
    let text = format!(
        "# SCRIPT-06: FNV-1a of each corpus graph's final state and host record, strict math.\n{}\n",
        lines.join("\n")
    );
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/graph_equivalence_strict.txt");
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        std::fs::write(&path, &text).unwrap();
    }
    let pinned = std::fs::read_to_string(&path).unwrap_or_default();
    if pinned != text {
        let first = pinned
            .lines()
            .zip(text.lines())
            .find(|(a, b)| a != b)
            .map_or("(lengths differ)".to_string(), |(a, b)| {
                format!("pinned {a}, now {b}")
            });
        panic!(
            "strict results differ from {}: {first}; rerun with EUC_BLESS=1 if the change is meant",
            path.display()
        );
    }
}
