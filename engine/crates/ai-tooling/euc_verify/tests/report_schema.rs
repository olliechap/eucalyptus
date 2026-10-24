//! The gate report's JSON shape is a golden: agents and the studio read it. A change to the
//! shape is a reviewed change to `tests/goldens/gate_report.schema.json` (print the new one with
//! `cargo run -p euc_verify --bin euc-verify -- schema`), never written by the test.

use euc_verify::report::REPORT_SCHEMA;
use euc_verify::suite::{ChangedPath, ImpactHints, SelectionReason};
use euc_verify::{
    BuildRef, CrateGraph, GateId, GateKind, GateOutcome, GateRegistry, GateReport, GateResult,
    TestSuite, Trigger, Verdict,
};
use euc_verify_harness::euc_test;

const GOLDEN: &str = include_str!("goldens/gate_report.schema.json");

#[euc_test(tags = ["golden", "schema"])]
fn the_report_schema_matches_its_golden() {
    let golden: serde_json::Value = serde_json::from_str(GOLDEN).unwrap();
    assert_eq!(
        GateReport::json_schema(),
        golden,
        "the gate report's shape changed; review it and update the golden by hand"
    );
}

fn report() -> GateReport {
    let graph = CrateGraph::from_rows(&[("euc_a", "engine/a", &[])]);
    let gates = euc_verify::gate::parse_gates(
        "verify/gates/t.ron",
        r#"[(id: "gate.unit", kind: Unit, scope: (crates: ["*"], paths: ["docs"]), triggers: [PreMerge],
             owner: "qa-lead", timeout_s: 60, run: Cargo(["test", "{crates}"]))]"#,
    )
    .unwrap();
    let registry = GateRegistry::new(gates, graph).unwrap();
    let suite = TestSuite::impacted(
        &[
            ChangedPath::modified("engine/a/src/lib.rs"),
            ChangedPath::deleted("docs/x.md"),
        ],
        &ImpactHints::default(),
        Trigger::PreMerge,
        &registry,
    );
    assert!(suite
        .reason
        .iter()
        .any(|(_, why)| matches!(why, SelectionReason::Path { .. })));
    let mut report = GateReport {
        schema: REPORT_SCHEMA.into(),
        run_id: "R-1".into(),
        started_ms: 1,
        finished_ms: 2,
        suite,
        build: BuildRef {
            commit: "abc".into(),
            dirty: true,
            profile: "dev".into(),
        },
        results: vec![GateResult {
            gate: GateId::new("gate.unit"),
            kind: GateKind::Unit,
            outcome: GateOutcome::Fail,
            detail: "exited with 101".into(),
            attempts: 3,
            duration_ms: 10,
            command: vec!["cargo".into(), "test".into()],
            log: Some("gate.unit.log".into()),
            findings: vec!["F-2026-0001".into()],
        }],
        verdict: Verdict::Fail,
        hash: String::new(),
        signature: None,
        quarantined: Vec::new(),
    };
    report.seal();
    report
}

#[euc_test(tags = ["golden", "schema"])]
fn a_report_matches_the_schema_and_its_hash() {
    let report = report();
    let value: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
    GateReport::check_schema(&value).unwrap();
    assert!(report.hash_ok());
    let mut tampered = report.clone();
    tampered.verdict = Verdict::Pass;
    assert!(!tampered.hash_ok(), "a changed verdict breaks the hash");
    let mut broken = value.clone();
    broken["results"][0]["outcome"] = "maybe".into();
    assert!(GateReport::check_schema(&broken).is_err());
    let mut bad_reason = value;
    bad_reason["suite"]["reason"][0][1]["kind"] = "because".into();
    assert!(GateReport::check_schema(&bad_reason).is_err());
}

#[euc_test(tags = ["golden", "schema"])]
fn a_v1_report_without_quarantine_keeps_its_hash() {
    // A report with nothing quarantined writes no `quarantined` key, which is exactly a v1 report
    // sealed before the field existed: it reads back, matches the schema and its hash checks.
    let report = report();
    let json = report.to_json();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(value.get("quarantined").is_none(), "{json}");
    GateReport::check_schema(&value).unwrap();
    let read = GateReport::from_json(&json).unwrap();
    assert!(read.quarantined.is_empty());
    assert!(read.hash_ok());
}
