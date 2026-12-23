//! PKG-07: packaging reads a gate report and the gate registry as data, through types of its own,
//! since it is a layer below this crate. These tests hold the two readings together.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use euc_package::cert::{
    gate_ids, CertBuild, CertPlatform, CertReport, CertStatus, Checklist, GateEvidence,
};
use euc_verify::gate::load_gates;
use euc_verify::quarantine::Quarantine;
use euc_verify::report::REPORT_SCHEMA;
use euc_verify::{
    BuildRef, GateId, GateKind, GateOutcome, GateReport, GateResult, TestSuite, Trigger,
};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn packaging_reads_a_real_gate_report() {
    let outcomes = [
        ("gate.pass", GateOutcome::Pass, CertStatus::Pass, "passed"),
        (
            "gate.flaky",
            GateOutcome::Flaky,
            CertStatus::Pass,
            "passed on a retry",
        ),
        ("gate.fail", GateOutcome::Fail, CertStatus::Fail, "failed"),
        (
            "gate.timed_out",
            GateOutcome::TimedOut,
            CertStatus::Fail,
            "timed out",
        ),
        (
            "gate.skipped",
            GateOutcome::Skipped,
            CertStatus::Fail,
            "was skipped",
        ),
    ];
    // A sixth outcome has to be judged here too.
    for (_, outcome, _, _) in outcomes {
        match outcome {
            GateOutcome::Pass
            | GateOutcome::Fail
            | GateOutcome::Flaky
            | GateOutcome::Skipped
            | GateOutcome::TimedOut => {}
        }
    }
    let results: Vec<GateResult> = outcomes
        .iter()
        .map(|(gate, outcome, _, _)| GateResult {
            gate: GateId::new(*gate),
            kind: GateKind::Unit,
            outcome: *outcome,
            detail: "why".into(),
            attempts: 1,
            duration_ms: 5,
            command: vec!["cargo".into()],
            log: None,
            findings: Vec::new(),
        })
        .collect();
    let mut report = GateReport {
        schema: REPORT_SCHEMA.into(),
        run_id: "R-7".into(),
        started_ms: 1,
        finished_ms: 2,
        suite: TestSuite {
            change: None,
            trigger: Trigger::Release,
            gates: results.iter().map(|result| result.gate.clone()).collect(),
            reason: Vec::new(),
            crates: Vec::new(),
            whole_workspace: true,
        },
        build: BuildRef {
            commit: COMMIT.into(),
            dirty: false,
            profile: "dev".into(),
        },
        verdict: GateReport::verdict_of(&results, Trigger::Release),
        results,
        hash: String::new(),
        signature: None,
        quarantined: vec![Quarantine {
            gate: "gate.flaky".into(),
            since_ms: 1,
            finding: "F-1".into(),
            task: "T-1".into(),
            flakes: 3,
            tests: Vec::new(),
        }],
    };
    report.seal();
    let read = |report: &GateReport| {
        GateEvidence::read("report.json", report.to_json().as_bytes(), COMMIT)
    };
    let evidence = read(&report).unwrap();
    assert_eq!(evidence.run_id, "R-7");

    let rows: Vec<String> = outcomes
        .iter()
        .map(|(gate, ..)| {
            format!(
                "(id: \"{gate}\", owner: \"qa-lead\", kind: Auto(gate: \"{gate}\"), text: \"t\", \
                 evidence: \"e\")"
            )
        })
        .collect();
    let list = Checklist::parse(&format!("(platform: Web, items: [{}])", rows.join(","))).unwrap();
    let gates: BTreeSet<String> = outcomes.iter().map(|(gate, ..)| gate.to_string()).collect();
    let cert = CertReport::evaluate(
        CertBuild {
            platform: CertPlatform::Web,
            key: "0".repeat(32),
            engine_commit: COMMIT.into(),
        },
        &[list],
        false,
        &gates,
        &[evidence],
        &[],
        &BTreeMap::new(),
    )
    .unwrap();
    for (gate, _, status, says) in outcomes {
        let row = cert.items.iter().find(|row| row.item.id == gate).unwrap();
        assert_eq!(row.status, status, "{gate}");
        assert!(row.detail.contains(says), "{gate}: {}", row.detail);
        assert_eq!(row.detail.contains("T-1"), gate == "gate.flaky");
    }

    // What makes a real report not count.
    let mut dirty = report.clone();
    dirty.build.dirty = true;
    assert!(read(&dirty).is_err());
    let mut partial = report.clone();
    partial.suite.whole_workspace = false;
    assert!(read(&partial).is_err());
}

#[test]
fn packaging_and_verification_agree_on_the_gate_ids() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let ours: BTreeSet<String> = load_gates(&project)
        .unwrap()
        .iter()
        .map(|gate| gate.id.as_str().to_string())
        .collect();
    assert!(!ours.is_empty());
    assert_eq!(gate_ids(&project).unwrap(), ours);
}
