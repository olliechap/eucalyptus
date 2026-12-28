//! The repository's nightly gates list the ten-minute combat bot soak (BEH-21), the
//! full-length streaming cases (VER-28) and the save bench (GAME-83), and a run of the soak gate records its result in the
//! report.

use std::fs;
use std::path::PathBuf;

use euc_verify::{
    BuildRef, GateId, GateKind, GateOutcome, GateRegistry, GateRun, GateRunner, TestSuite, Trigger,
    VerifySettings,
};

const SOAK_GATE: &str = "gate.bot_soak";
const SOAK_TEST: &str = "bot_soak_ten_minutes";
const STREAMING_GATE: &str = "gate.streaming_full";
const STREAMING_TEST: &str = "the_full_length_cases_meet_the_target";
const SAVE_GATE: &str = "gate.perf_save";
const SAVE_TEST: &str = "bench_save_snapshot";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

#[test]
fn the_nightly_gates_run_the_bot_soak() {
    assert_nightly_gate(
        SOAK_GATE,
        GateKind::Soak,
        &["--release", "euc_gameplay_weapons", "arena", "--ignored"],
        "engine/crates/gameplay/euc_gameplay_weapons/tests/arena.rs",
        SOAK_TEST,
    );
}

/// VER-28: the full-length streaming cases run nightly, never on a change, and print their
/// verdicts (`--nocapture`, so a passing run's log has them too).
#[test]
fn the_nightly_gates_run_the_full_length_streaming_cases() {
    assert_nightly_gate(
        STREAMING_GATE,
        GateKind::Soak,
        &[
            "--release",
            "euc_verify_bots",
            "streaming",
            "--ignored",
            "--nocapture",
        ],
        "engine/crates/ai-tooling/euc_verify_bots/tests/streaming.rs",
        STREAMING_TEST,
    );
}

/// GAME-83: the save bench needs a feature that `gate.perf` does not turn on, so it has a gate of
/// its own. A Perf gate whose filter matches nothing passes, so the test it names is checked here.
#[test]
fn the_nightly_gates_run_the_save_bench() {
    assert_nightly_gate(
        SAVE_GATE,
        GateKind::Perf,
        &[
            "--release",
            "euc_gameplay",
            "world",
            "bench_save",
            "--ignored",
            "--nocapture",
        ],
        "engine/crates/gameplay/euc_gameplay/tests/bench_save.rs",
        SAVE_TEST,
    );
}

/// `gate` is a gate of `kind` that runs at Nightly and Release and never PreMerge, its cargo
/// command has every one of `want` and `--exact` `test`, and `test` is an ignored top-level
/// test declared once in `file`.
fn assert_nightly_gate(gate_id: &str, kind: GateKind, want: &[&str], file: &str, test: &str) {
    let root = repo_root();
    let registry = GateRegistry::load(&root).unwrap();
    let id = GateId::new(gate_id);
    let gate = registry.get(&id).unwrap();
    assert_eq!(gate.kind, kind);
    assert!(gate.runs_at(Trigger::Nightly) && gate.runs_at(Trigger::Release));
    for trigger in [Trigger::SelfCheck, Trigger::PreMerge, Trigger::MergeQueue] {
        assert!(
            !gate.runs_at(trigger),
            "{gate_id} is nightly, not on every change"
        );
    }
    let GateRun::Cargo(args) = &gate.run else {
        panic!("{gate_id} runs cargo");
    };
    for want in want.iter().chain(&["--exact", test]) {
        assert!(
            args.iter().any(|a| a == want),
            "{gate_id} runs {args:?}, without {want}"
        );
    }
    assert!(TestSuite::all(Trigger::Nightly, &registry)
        .gates
        .contains(&id));

    // The test it names is there once, at the top level of its file, so `--exact` matches
    // exactly it and can never match nothing and pass; and it carries its own #[test] and
    // #[ignore], so only the gate runs it.
    let source = fs::read_to_string(root.join(file)).unwrap();
    let decl = format!("fn {test}()");
    let lines: Vec<&str> = source.lines().collect();
    let found: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].trim_start().starts_with(&decl))
        .collect();
    assert_eq!(found.len(), 1, "{test} is declared once in {file}");
    let at = found[0];
    assert!(
        lines[at].starts_with(&decl),
        "{test} is a top-level test, not inside a module, so --exact names it"
    );
    let attributes: Vec<&str> = lines[..at]
        .iter()
        .rev()
        .take_while(|l| l.starts_with("#["))
        .copied()
        .collect();
    assert!(
        attributes.contains(&"#[test]"),
        "{test} carries its own #[test], got {attributes:?}"
    );
    assert!(
        attributes.iter().any(|a| a.starts_with("#[ignore")),
        "{test} must stay #[ignore]d, got {attributes:?}"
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

/// VER-48: `--except` leaves the named gates out of the suite (the long nightly gates run in
/// steps of their own), and an unknown gate is refused rather than ignored.
#[test]
fn except_leaves_the_named_gates_out() {
    let root = repo_root();
    let suite = |extra: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_euc-verify"))
            .args(["suite", "--trigger", "nightly", "--all", "--root"])
            .arg(&root)
            .args(extra)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    let (ok, all) = suite(&[]);
    assert!(ok);
    for long in ["gate.fuzz", "gate.mutation", "gate.cargo_fuzz"] {
        assert!(all.contains(&format!("\"{long}\"")), "{long} runs nightly");
    }
    let (ok, rest) = suite(&["--except", "gate.fuzz", "--except", "gate.mutation"]);
    assert!(ok);
    assert!(!rest.contains("\"gate.fuzz\"") && !rest.contains("\"gate.mutation\""));
    assert!(rest.contains("\"gate.cargo_fuzz\"") && rest.contains("\"gate.unit\""));
    let (ok, _) = suite(&["--except", "gate.no_such_gate"]);
    assert!(!ok, "an unknown --except gate is refused");
}
