//! Flake quarantine on the main line, and repro retention.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use euc_verify::finding::{FindingStatus, FindingStore};
use euc_verify::quarantine::{prune_runs, FollowUpBoard};
use euc_verify::suite::{ChangedPath, ImpactHints};
use euc_verify::{
    BuildRef, CrateGraph, GateOutcome, GateRegistry, GateRunner, TestSuite, Trigger, Verdict,
    VerifySettings,
};

const DAY: u64 = 86_400_000;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_quarantine_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("engine")).unwrap();
    dir
}

/// A gate that fails on its first attempt and passes on the retry, every run, unless `hard`
/// exists, when it fails every attempt.
fn registry(root: &Path) -> GateRegistry {
    let toggle = root.join("toggle").display().to_string();
    let hard = root.join("hard").display().to_string();
    let script = format!(
        "if [ -e {hard} ]; then exit 1; fi; if [ -e {toggle} ]; then rm {toggle}; exit 0; else : > {toggle}; exit 1; fi"
    );
    let text = format!(
        r#"[(id: "gate.flaky", kind: Unit, scope: (always: true), triggers: [PreMerge, Nightly],
             owner: "qa", timeout_s: 60, flake_policy: (retries: Some(1), quarantine: true),
             run: Exec(program: "sh", args: ["-c", {script:?}]))]"#
    );
    let gates = euc_verify::gate::parse_gates("verify/gates/t.ron", &text).unwrap();
    GateRegistry::new(gates, CrateGraph::from_rows(&[("euc_a", "engine/a", &[])])).unwrap()
}

static NOW: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    NOW.load(Ordering::SeqCst)
}

/// The board as a task folder, as the binary files it.
fn board(root: &Path) -> euc_agents::TaskStore {
    euc_agents::TaskStore::at(root.join("tasks"))
}

fn runner(root: &Path) -> GateRunner {
    let store = FindingStore::for_project(root, 50).unwrap();
    GateRunner::new(root, registry(root), VerifySettings::default())
        .with_findings(store)
        .with_board(board(root))
        .with_clock(now)
}

fn nightly(registry: &GateRegistry) -> TestSuite {
    TestSuite::all(Trigger::Nightly, registry)
}

fn build() -> BuildRef {
    BuildRef {
        commit: "abc".into(),
        dirty: false,
        profile: "dev".into(),
    }
}

/// The tests share the clock, so they run one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn flaky_test_quarantined_after_threshold() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = temp("threshold");
    let runner = runner(&root);
    let suite = nightly(runner.registry());
    // Two flakes, then a week passes: they leave the window.
    NOW.store(100 * DAY, Ordering::SeqCst);
    for _ in 0..2 {
        NOW.fetch_add(1000, Ordering::SeqCst);
        let report = runner.run(&suite, &build()).unwrap();
        assert_eq!(report.results[0].outcome, GateOutcome::Flaky);
        assert!(report.quarantined.is_empty());
    }
    NOW.fetch_add(8 * DAY, Ordering::SeqCst);
    let mut details = Vec::new();
    for _ in 0..3 {
        NOW.fetch_add(1000, Ordering::SeqCst);
        let report = runner.run(&suite, &build()).unwrap();
        details.push(report.results[0].detail.clone());
        assert_eq!(report.verdict, Verdict::Pass, "a flake still passes");
    }
    assert!(details[0].contains("1 of 3 flakes"), "{details:?}");
    assert!(details[1].contains("2 of 3 flakes"), "{details:?}");
    assert!(details[2].contains("quarantined now (T-1)"), "{details:?}");
    let quarantined = runner.quarantined().unwrap();
    assert_eq!(quarantined.len(), 1);
    let q = &quarantined[0];
    assert_eq!(
        (q.gate.as_str(), q.task.as_str(), q.flakes),
        ("gate.flaky", "T-1", 3)
    );
    // Its finding is quarantined, and its task is on the board.
    let store = FindingStore::for_project(&root, 50).unwrap();
    assert_eq!(
        store.get(&q.finding).unwrap().unwrap().status,
        FindingStatus::Quarantined
    );
    let task = board(&root).get(1).unwrap().unwrap();
    assert!(task.title.contains("gate.flaky"), "{}", task.title);
    // Every later report shows it.
    NOW.fetch_add(1000, Ordering::SeqCst);
    let report = runner.run(&suite, &build()).unwrap();
    assert_eq!(report.quarantined, quarantined);
    assert!(report.results[0].detail.contains("quarantined (T-1)"));
    assert!(report.markdown().contains("Quarantined: `gate.flaky`"));
    assert_eq!(
        board(&root).list().unwrap().len(),
        1,
        "one task, not one per flake"
    );
    // No board, no quarantine.
    let bare = temp("no_board");
    struct Refuses;
    impl FollowUpBoard for Refuses {
        fn file_follow_up(&self, _: &str, _: &str) -> Option<String> {
            None
        }
    }
    let refusing = GateRunner::new(&bare, registry(&bare), VerifySettings::default())
        .with_findings(FindingStore::for_project(&bare, 50).unwrap())
        .with_board(Refuses)
        .with_clock(now);
    for _ in 0..3 {
        NOW.fetch_add(1000, Ordering::SeqCst);
        refusing.run(&suite, &build()).unwrap();
    }
    assert!(refusing.quarantined().unwrap().is_empty());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&bare);
}

#[test]
fn quarantine_never_hides_a_hard_failure() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = temp("hard");
    let runner = runner(&root);
    let suite = nightly(runner.registry());
    NOW.store(200 * DAY, Ordering::SeqCst);
    for _ in 0..3 {
        NOW.fetch_add(1000, Ordering::SeqCst);
        runner.run(&suite, &build()).unwrap();
    }
    assert_eq!(runner.quarantined().unwrap().len(), 1);
    fs::write(root.join("hard"), "").unwrap();
    NOW.fetch_add(1000, Ordering::SeqCst);
    let report = runner.run(&suite, &build()).unwrap();
    assert_eq!(report.results[0].outcome, GateOutcome::Fail);
    assert_eq!(
        report.verdict,
        Verdict::Fail,
        "a quarantined gate that fails still fails"
    );
    assert_eq!(
        report.quarantined.len(),
        1,
        "and the report says it is quarantined"
    );
    // A change's own suite never counts toward quarantine (invariant 1).
    let other = temp("own_change");
    let runner = self::runner(&other);
    let change = TestSuite::impacted(
        &[ChangedPath::modified("engine/a/src/lib.rs")],
        &ImpactHints::default(),
        Trigger::PreMerge,
        runner.registry(),
    );
    assert!(change.change.is_some() && change.gates.iter().any(|g| g.as_str() == "gate.flaky"));
    for _ in 0..5 {
        NOW.fetch_add(1000, Ordering::SeqCst);
        let report = runner.run(&change, &build()).unwrap();
        assert!(
            report.results[0].detail.contains("not counted"),
            "{}",
            report.results[0].detail
        );
    }
    assert!(runner.quarantined().unwrap().is_empty());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&other);
}

#[test]
fn old_repro_bundles_pruned() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = temp("retention");
    let runner = runner(&root);
    let suite = nightly(runner.registry());
    NOW.store(300 * DAY, Ordering::SeqCst);
    let old = runner.run(&suite, &build()).unwrap();
    let store = FindingStore::for_project(&root, 50).unwrap();
    let finding = &old.results[0].findings[0];
    let evidence = store.get(finding).unwrap().unwrap().evidence;
    assert!(
        evidence.iter().any(|e| e.contains(&old.run_id)),
        "{evidence:?}"
    );
    // 91 days later, the next run deletes the old run's folder and the evidence pointing at it.
    NOW.fetch_add(91 * DAY, Ordering::SeqCst);
    let new = runner.run(&suite, &build()).unwrap();
    let runs = root.join(euc_verify::runner::RUNS_DIR);
    assert!(!runs.join(&old.run_id).exists());
    assert!(runs.join(&new.run_id).exists());
    let kept = store.get(finding).unwrap().unwrap();
    assert!(
        kept.evidence.iter().all(|e| !e.contains(&old.run_id)),
        "{:?}",
        kept.evidence
    );
    assert!(kept.evidence.iter().any(|e| e.contains(&new.run_id)));
    // A run inside the window stays.
    let pruned = prune_runs(&runs, Some(&store), 90, now() + 89 * DAY).unwrap();
    assert!(pruned.runs.is_empty());
    let _ = fs::remove_dir_all(&root);
}
