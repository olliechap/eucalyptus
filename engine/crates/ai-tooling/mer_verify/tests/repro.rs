//! A failing unit test becomes a finding whose repro command reruns it.

use std::fs;
use std::path::PathBuf;

use mer_verify::finding::{FindingStore, ReproBundle};
use mer_verify::gate::parse_gates;
use mer_verify::repro::repro;
use mer_verify::{
    BuildRef, CrateGraph, FindingDraft, FindingKind, GateOutcome, GateRegistry, GateRunner,
    Severity, TestSuite, Trigger, VerifySettings,
};
use mer_verify_harness::mer_test;

/// The failing test the gates below run, through this test binary.
#[test]
#[ignore = "run by the tests below as a failing unit test"]
fn helper_that_fails() {
    assert_eq!(1 + 1, 3, "the fixture fails on purpose");
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mer_verify_repro_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("engine")).unwrap();
    dir
}

fn this_binary() -> String {
    std::env::current_exe().unwrap().display().to_string()
}

#[mer_test(tags = ["findings", "repro"])]
fn a_failing_unit_test_becomes_a_finding_with_a_repro_command() {
    let root = temp("unit");
    let gates = format!(
        r#"[(id: "gate.unit", kind: Unit, scope: (always: true), triggers: [PreMerge], owner: "qa",
             timeout_s: 120, flake_policy: (retries: Some(0)),
             run: Exec(program: "{}", args: ["--exact", "helper_that_fails", "--ignored"]))]"#,
        this_binary().replace('\\', "\\\\")
    );
    let graph =
        CrateGraph::from_rows(&[("mer_verify", "engine/crates/ai-tooling/mer_verify", &[])]);
    let registry =
        GateRegistry::new(parse_gates("verify/gates/t.ron", &gates).unwrap(), graph).unwrap();
    let store = FindingStore::open(root.join("findings"), 200).unwrap();
    let runner = GateRunner::new(&root, registry, VerifySettings::default()).with_findings(store);
    let suite = TestSuite::all(Trigger::PreMerge, runner.registry());
    let report = runner.run(&suite, &BuildRef::default()).unwrap();
    assert_eq!(report.results[0].outcome, GateOutcome::Fail);
    assert_eq!(report.results[0].findings.len(), 1);
    let store = FindingStore::open(root.join("findings"), 200).unwrap();
    let finding = store.get(&report.results[0].findings[0]).unwrap().unwrap();
    assert_eq!(finding.kind, FindingKind::TestFailure);
    assert_eq!(finding.severity, Severity::High);
    assert_eq!(finding.suspected_crates, ["mer_verify"]);
    assert_eq!(
        finding.locations[0].file,
        "engine/crates/ai-tooling/mer_verify/tests/repro.rs"
    );
    assert!(finding
        .log
        .iter()
        .any(|line| line.contains("fails on purpose")));
    let bundle = finding.repro.as_ref().unwrap();
    assert_eq!(
        bundle.command,
        format!("cargo run -p xtask -- repro {}", finding.id)
    );
    assert_eq!(
        &bundle.rerun[1..],
        [
            "test",
            "-p",
            "mer_verify",
            "--",
            "helper_that_fails",
            "--exact"
        ]
    );
    // The same failure again counts against the same finding.
    let again = runner.run(&suite, &BuildRef::default()).unwrap();
    assert_eq!(again.results[0].findings, report.results[0].findings);
    let store = FindingStore::open(root.join("findings"), 200).unwrap();
    assert_eq!(store.get(&finding.id).unwrap().unwrap().occurrences, 2);
    let _ = fs::remove_dir_all(&root);
}

#[mer_test(tags = ["findings", "repro"])]
fn repro_reruns_the_findings_command_and_reports_it_failed_again() {
    let root = temp("rerun");
    let mut store = FindingStore::open(root.join("findings"), 200).unwrap();
    let mut draft = FindingDraft::new(
        FindingKind::TestFailure,
        "helper_that_fails failed",
        vec!["mer_verify".into(), "helper_that_fails".into()],
    );
    draft.repro = Some(ReproBundle {
        rerun: vec![
            this_binary(),
            "--exact".into(),
            "helper_that_fails".into(),
            "--ignored".into(),
        ],
        ..ReproBundle::default()
    });
    let (finding, _) = store.record(draft, &BuildRef::default()).unwrap();
    let outcome = repro(&root, &store, &finding.id).unwrap();
    assert!(outcome.reproduced(), "{outcome:?}");
    assert!(repro(&root, &store, "F-0000-0000").is_err());
    let _ = fs::remove_dir_all(&root);
}
