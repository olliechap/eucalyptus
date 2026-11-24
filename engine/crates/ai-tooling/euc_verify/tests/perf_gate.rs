//! A synthetic benchmark over its budget fails the perf gate on the hard limit, and passes when
//! the limit allows it.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use euc_verify::finding::FindingStore;
use euc_verify::gate::parse_gates;
use euc_verify::perf::{BaselineFile, Dimension, PerfBaseline, REFERENCE_CLASS};
use euc_verify::{
    BuildRef, CrateGraph, FindingKind, GateOutcome, GateRegistry, GateRunner, TestSuite, Trigger,
    VerifySettings,
};
use euc_verify_harness::euc_test;

const BENCH: &str = "euc_verify::bench_synthetic_sleep";

/// The benchmark the gate runs, through this test binary: about 3 ms a sample.
#[test]
#[ignore = "a benchmark, run by the perf gate below"]
fn bench_synthetic_sleep() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    euc_verify_harness::bench::measure(BENCH, || std::thread::sleep(Duration::from_millis(3)));
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_verify_perf_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("engine")).unwrap();
    dir
}

fn budget(root: &std::path::Path, hard_limit_s: f64) {
    BaselineFile {
        krate: "euc_verify".into(),
        runner_class: REFERENCE_CLASS.into(),
        baselines: vec![PerfBaseline {
            bench: BENCH.into(),
            metric: "Synthetic sleep".into(),
            unit: "s".into(),
            dimension: Dimension::Time,
            target: Some(hard_limit_s / 2.0),
            hard_limit: hard_limit_s,
            higher_is_better: false,
            samples: Vec::new(),
            tolerance_pct: 5.0,
            source_doc: "docs/fixture.md#performance-budgets".into(),
            updated_from: String::new(),
        }],
    }
    .save(&BaselineFile::path(root, REFERENCE_CLASS, "euc_verify"))
    .unwrap();
}

#[euc_test(tags = ["perf"])]
fn an_over_budget_bench_fails_the_hard_limit() {
    let root = temp("hard");
    let gates = format!(
        r#"[(id: "gate.perf", kind: Perf, scope: (always: true), triggers: [Nightly], owner: "qa",
             timeout_s: 120, flake_policy: (retries: Some(0)),
             run: Exec(program: "{}", args: ["--exact", "bench_synthetic_sleep", "--ignored"]))]"#,
        std::env::current_exe()
            .unwrap()
            .display()
            .to_string()
            .replace('\\', "\\\\")
    );
    let graph =
        CrateGraph::from_rows(&[("euc_verify", "engine/crates/ai-tooling/euc_verify", &[])]);
    let registry =
        GateRegistry::new(parse_gates("verify/gates/t.ron", &gates).unwrap(), graph).unwrap();
    let settings = VerifySettings {
        perf_samples: 5,
        ..VerifySettings::default()
    };

    budget(&root, 0.001);
    let store = FindingStore::open(root.join("findings"), 200).unwrap();
    let runner = GateRunner::new(&root, registry.clone(), settings).with_findings(store);
    let suite = TestSuite::all(Trigger::Nightly, runner.registry());
    let report = runner.run(&suite, &BuildRef::default()).unwrap();
    let result = &report.results[0];
    assert_eq!(result.outcome, GateOutcome::Fail, "{}", result.detail);
    assert!(result.detail.contains("hard limit"), "{}", result.detail);
    let store = FindingStore::open(root.join("findings"), 200).unwrap();
    let finding = store.get(&result.findings[0]).unwrap().unwrap();
    assert_eq!(finding.kind, FindingKind::HardLimit);
    assert!(finding.message.contains(BENCH));
    assert_eq!(finding.suspected_crates, ["euc_verify"]);

    budget(&root, 1.0);
    let runner = GateRunner::new(&root, registry, settings);
    let report = runner.run(&suite, &BuildRef::default()).unwrap();
    let result = &report.results[0];
    assert_eq!(result.outcome, GateOutcome::Pass, "{}", result.detail);
    assert!(
        result.detail.contains("1 of 1 benchmarks within budget"),
        "{}",
        result.detail
    );
    fs::remove_dir_all(&root).unwrap();
}
