//! The repository's nightly gates list the ten-minute combat bot soak (BEH-21), and a run of
//! that gate records its result in the report.

use std::fs;
use std::path::PathBuf;

use euc_verify::{
    BuildRef, GateId, GateKind, GateOutcome, GateRegistry, GateRun, GateRunner, TestSuite, Trigger,
    VerifySettings,
};

const SOAK_GATE: &str = "gate.bot_soak";
const SOAK_TEST: &str = "bot_soak_ten_minutes";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

#[test]
fn the_nightly_gates_run_the_bot_soak() {
    let root = repo_root();
    let registry = GateRegistry::load(&root).unwrap();
    let id = GateId::new(SOAK_GATE);
    let gate = registry.get(&id).unwrap();
    assert_eq!(gate.kind, GateKind::Soak);
    assert!(gate.runs_at(Trigger::Nightly) && gate.runs_at(Trigger::Release));
    assert!(
        !gate.runs_at(Trigger::PreMerge),
        "the soak is nightly, not on every change"
    );
    let GateRun::Cargo(args) = &gate.run else {
        panic!("{SOAK_GATE} runs cargo");
    };
    for want in [
        "--release",
        "euc_gameplay_weapons",
        "arena",
        "--ignored",
        SOAK_TEST,
    ] {
        assert!(
            args.iter().any(|a| a == want),
            "{SOAK_GATE} runs {args:?}, without {want}"
        );
    }
    assert!(TestSuite::all(Trigger::Nightly, &registry)
        .gates
        .contains(&id));

    // The test it names is there, and ignored, so only the gate runs it.
    let arena =
        fs::read_to_string(root.join("engine/crates/gameplay/euc_gameplay_weapons/tests/arena.rs"))
            .unwrap();
    let at = arena
        .find(&format!("fn {SOAK_TEST}()"))
        .expect("the soak test is in arena.rs");
    let attributes = &arena[arena[..at].rfind("///").unwrap_or(0)..at];
    assert!(
        attributes.contains("#[ignore"),
        "{SOAK_TEST} must stay #[ignore]d"
    );
}

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("euc_verify_nightly_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("engine")).unwrap();
    dir
}

/// The soak gate as the repository defines it, with its command swapped for one that passes or
/// fails at once, run by the runner: the report records its outcome either way.
#[test]
fn a_bot_soak_run_records_its_result() {
    let registry = GateRegistry::load(&repo_root()).unwrap();
    let soak = registry.get(&GateId::new(SOAK_GATE)).unwrap().clone();
    for (exit, want) in [(0, GateOutcome::Pass), (1, GateOutcome::Fail)] {
        let root = temp(&format!("soak{exit}"));
        let mut gate = soak.clone();
        gate.run = quick_exit(exit);
        let registry = GateRegistry::new(vec![gate], registry.crates().clone()).unwrap();
        let runner = GateRunner::new(&root, registry, VerifySettings::default());
        let report = runner
            .run(
                &TestSuite::all(Trigger::Nightly, runner.registry()),
                &BuildRef::default(),
            )
            .unwrap();
        let result = report
            .results
            .iter()
            .find(|r| r.gate.as_str() == SOAK_GATE)
            .expect("the report has the soak's result");
        assert_eq!(result.outcome, want, "{}", result.detail);
        assert_eq!(result.kind, GateKind::Soak);
        let _ = fs::remove_dir_all(&root);
    }
}

/// A command that exits with `code` on every platform.
fn quick_exit(code: i32) -> GateRun {
    let (program, args) = if cfg!(windows) {
        ("cmd", vec!["/C".to_string(), format!("exit {code}")])
    } else {
        ("sh", vec!["-c".to_string(), format!("exit {code}")])
    };
    GateRun::Exec {
        program: program.into(),
        args,
    }
}
