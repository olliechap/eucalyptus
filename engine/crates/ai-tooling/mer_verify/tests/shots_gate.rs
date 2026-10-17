//! A screenshot gate through the runner: a fixture "game" writes its shots into `{shots}`; with
//! no goldens the gate fails and names the shots to propose; once a person approves them it
//! passes; a changed shot fails with a heatmap as evidence.

use std::fs;
use std::path::{Path, PathBuf};

use mer_verify::finding::FindingStore;
use mer_verify::gate::parse_gates;
use mer_verify::golden::NoTasksDone;
use mer_verify::shots::{compare_shots, machine_gpu_class, propose_shots, shot_comparator};
use mer_verify::{
    BuildRef, CrateGraph, FindingKind, FsGoldenStore, GateId, GateOutcome, GateRegistry,
    GateRunner, GoldenStore, Image, Principal, TaskBoard, TestSuite, Trigger, VerifySettings,
};
use mer_verify_harness::mer_test;

/// The shots folder the runner passed: the argument that ends in `.shots`.
fn shots_dir() -> PathBuf {
    PathBuf::from(
        std::env::args()
            .find(|arg| arg.ends_with(".shots"))
            .expect("the gate passes {shots}"),
    )
}

fn write_shots(dir: &Path, sky: u8) {
    let image = |shade: u8| Image::new(16, 16, [shade, sky, 200, 255].repeat(256)).unwrap();
    image(30).save_png(&dir.join("r1-a-cage.png")).unwrap();
    image(160).save_png(&dir.join("r1-l-result.png")).unwrap();
}

#[test]
#[ignore = "the fixture game the gates below run"]
fn helper_takes_shots() {
    write_shots(&shots_dir(), 120);
}

#[test]
#[ignore = "the fixture game the gates below run, after an art change"]
fn helper_takes_changed_shots() {
    write_shots(&shots_dir(), 20);
}

struct Done;
impl TaskBoard for Done {
    fn done_by(&self, _task: &str) -> Option<String> {
        Some("ollie".into())
    }
}

fn registry(helper: &str) -> GateRegistry {
    let gates = format!(
        r#"[(id: "gate.golden.fixture", kind: Golden, scope: (always: true), triggers: [Nightly],
             owner: "qa", timeout_s: 120, flake_policy: (retries: Some(0)),
             run: Exec(program: "{}", args: ["--exact", "{helper}", "--ignored", "{{shots}}"]),
             shots: Some((test: "fixture.tier1", config: "debug-16x16",
                          expect: ["r1-a-cage", "r1-l-result"])))]"#,
        std::env::current_exe()
            .unwrap()
            .display()
            .to_string()
            .replace('\\', "\\\\")
    );
    let graph =
        CrateGraph::from_rows(&[("mer_verify", "engine/crates/ai-tooling/mer_verify", &[])]);
    GateRegistry::new(parse_gates("verify/gates/t.ron", &gates).unwrap(), graph).unwrap()
}

#[mer_test(tags = ["golden", "shots"])]
fn a_shot_gate_fails_without_goldens_and_passes_once_a_person_approves() {
    let root = std::env::temp_dir().join(format!("mer_verify_shots_gate_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("engine")).unwrap();
    let run = |helper: &str| {
        let store = FindingStore::open(root.join("findings"), 200).unwrap();
        let runner = GateRunner::new(&root, registry(helper), VerifySettings::default())
            .with_findings(store);
        let suite = TestSuite::all(Trigger::Nightly, runner.registry());
        runner.run(&suite, &BuildRef::default()).unwrap()
    };
    let findings = || FindingStore::open(root.join("findings"), 200).unwrap();

    let report = run("helper_takes_shots");
    let result = &report.results[0];
    assert_eq!(result.outcome, GateOutcome::Fail, "{}", result.detail);
    let Some(gpu) = machine_gpu_class() else {
        // No adapter to name the GPU class: the gate says so instead of comparing.
        assert!(
            result.detail.contains("MER_VERIFY_GPU_CLASS"),
            "{}",
            result.detail
        );
        fs::remove_dir_all(&root).unwrap();
        return;
    };
    assert!(
        result.detail.contains("no golden: r1-a-cage, r1-l-result"),
        "{}",
        result.detail
    );
    let finding = findings().get(&result.findings[0]).unwrap().unwrap();
    assert_eq!(finding.kind, FindingKind::GoldenMismatch);
    assert!(finding
        .message
        .contains("propose-shots --gate gate.golden.fixture"));

    // An agent proposes the shots of that run; a person approves them once the task is done.
    let gate = registry("helper_takes_shots")
        .get(&GateId::new("gate.golden.fixture"))
        .unwrap()
        .clone();
    let shots = gate.shots.clone().unwrap();
    let dir = root
        .join(".eucalyptus/verify/runs")
        .join(&report.run_id)
        .join("gate.golden.fixture.shots");
    let store = FsGoldenStore::new(&root, NoTasksDone);
    let comparator = shot_comparator(&VerifySettings::default(), &gate);
    let compared = compare_shots(&store, &shots, &dir, &gpu, &comparator, None).unwrap();
    let agent = Principal::Agent("claude".into());
    let proposed = propose_shots(&store, &compared, &shots, &agent, "T-9").unwrap();
    assert_eq!(proposed.len(), 2);
    let approver = FsGoldenStore::new(&root, Done);
    for (_, id) in &proposed {
        assert!(approver.approve(id, &agent).is_err());
        approver
            .approve(id, &Principal::Human("ollie".into()))
            .unwrap();
    }

    let report = run("helper_takes_shots");
    let result = &report.results[0];
    assert_eq!(result.outcome, GateOutcome::Pass, "{}", result.detail);
    assert!(
        result.detail.contains("2 of 2 screenshots match"),
        "{}",
        result.detail
    );

    let report = run("helper_takes_changed_shots");
    let result = &report.results[0];
    assert_eq!(result.outcome, GateOutcome::Fail, "{}", result.detail);
    assert_eq!(result.findings.len(), 2, "one finding per changed shot");
    let finding = findings().get(&result.findings[0]).unwrap().unwrap();
    assert_eq!(finding.kind, FindingKind::GoldenMismatch);
    assert!(
        finding.message.contains("r1-a-cage differs"),
        "{}",
        finding.message
    );
    assert!(finding
        .evidence
        .iter()
        .any(|path| path.ends_with("r1-a-cage/heatmap.png")));
    assert!(finding
        .repro
        .as_ref()
        .unwrap()
        .rerun
        .iter()
        .any(|a| a.ends_with(".shots")));
    fs::remove_dir_all(&root).unwrap();
}
