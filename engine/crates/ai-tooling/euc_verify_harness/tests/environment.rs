//! VER-39: the harness reads its environment. Tests cannot set variables in their own process
//! (other threads read it, and this crate forbids `unsafe`), so each test here reruns this test
//! binary with the variables set and one child test selected. A child test does nothing unless
//! [`CHILD`] is set, so a plain `cargo test` passes over it.

use std::path::Path;
use std::process::Command;

use euc_verify_harness::scratch_dir;

/// Set in a child's environment; a child test returns at once without it.
const CHILD: &str = "EUC_VERIFY_HARNESS_ENV_CHILD";

fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Runs the child test `name` in a new process of this binary with `env` set; returns its
/// output. Fails unless exactly that test ran and passed.
fn run_child(name: &str, env: &[(&str, &str)]) -> String {
    let (status, text) = child(name, env);
    assert!(status.success(), "child {name} failed:\n{text}");
    assert!(
        text.contains("1 passed"),
        "child {name} did not run:\n{text}"
    );
    text
}

/// Runs the child test `name` with `env` set; returns how it ended and its output.
fn child(name: &str, env: &[(&str, &str)]) -> (std::process::ExitStatus, String) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .env(CHILD, "1");
    // Variables the parent may have from the gate are not the child's.
    for key in [
        "EUC_FUZZ_SEED",
        "EUC_FUZZ_CASES",
        "EUC_FUZZ_SECONDS",
        "EUC_FUZZ_TARGET",
        "EUC_FUZZ_REPLAY",
        "EUC_FUZZ_HIDDEN",
        "EUC_FUZZ_TRACE",
        "EUC_HIDDEN_VARIANTS",
        "EUC_HIDDEN_VARIANTS_TOKEN",
        "EUC_HIDDEN_VARIANTS_POLICY",
        "EUC_VERIFY_PERF_SAMPLES",
        "EUC_VERIFY_BENCH_LOG",
        "EUC_VERIFY_INSTR_LOG",
        "EUC_VERIFY_TEST_LOG",
        "EUC_VERIFY_KEEP_SCRATCH",
    ] {
        command.env_remove(key);
    }
    for (key, value) in env {
        command.env(key, value);
    }
    let out = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status, text)
}

#[test]
fn the_fuzzer_reads_its_variables() {
    let out = run_child(
        "child_fuzzer",
        &[
            ("EUC_FUZZ_SEED", "0x10"),
            ("EUC_FUZZ_CASES", "3"),
            ("EUC_FUZZ_TARGET", "kept"),
        ],
    );
    // `run_or_panic` prints the report.
    assert!(out.contains("fuzz target kept: 3 inputs in "), "{out}");
}

#[test]
fn child_fuzzer() {
    use euc_verify_harness::fuzz::{Config, Fuzzer, Target};
    if !is_child() {
        return;
    }
    let config = Config::from_env();
    assert_eq!(
        (config.seed, config.cases, config.filter.as_deref()),
        (16, Some(3), Some("kept"))
    );
    let report = Fuzzer::new(None)
        .target(Target::new("kept", [vec![1u8]], |_| {}))
        .target(Target::new("other", [vec![1u8]], |_| {
            panic!("filtered out")
        }))
        .run();
    assert_eq!(report.runs.len(), 1);
    assert_eq!(
        (report.runs[0].target.as_str(), report.runs[0].cases),
        ("kept", 3)
    );
    assert!(
        report.hidden.contains("no store configured"),
        "{}",
        report.hidden
    );
    Fuzzer::new(None)
        .target(Target::new("kept", [vec![1u8]], |_| {}))
        .run_or_panic();
    let failing = std::panic::catch_unwind(|| {
        Fuzzer::new(None)
            .target(Target::new("kept", [vec![1u8]], |_| panic!("always")))
            .run_or_panic()
    });
    assert!(failing.is_err(), "a failed target fails run_or_panic");
}

#[test]
fn the_hidden_setup_reads_its_variables() {
    let store = scratch_dir("env_hidden_store");
    let address = format!("file://{}", store.display());
    run_child(
        "child_hidden",
        &[
            ("EUC_HIDDEN_VARIANTS", &address),
            ("EUC_HIDDEN_VARIANTS_POLICY", "1:Env Signer"),
        ],
    );
}

#[test]
fn child_hidden() {
    use euc_verify_harness::hidden::Setup;
    if !is_child() {
        return;
    }
    let setup = Setup::from_env();
    assert_eq!(
        setup.line(),
        "hidden variants: local folder store, policy version 1 signed by Env Signer"
    );
}

#[test]
fn the_bench_logs_and_sample_count_come_from_the_environment() {
    let dir = scratch_dir("env_bench");
    let bench_log = dir.join("bench.jsonl");
    let instr_log = dir.join("instr.jsonl");
    run_child(
        "child_bench",
        &[
            ("EUC_VERIFY_PERF_SAMPLES", "4"),
            ("EUC_VERIFY_BENCH_LOG", bench_log.to_str().unwrap()),
            ("EUC_VERIFY_INSTR_LOG", instr_log.to_str().unwrap()),
        ],
    );
    let bench = std::fs::read_to_string(&bench_log).unwrap();
    assert!(bench.starts_with("{\"bench\":\"env::bench_a\",\"unit\":\"ms\",\"samples\":["));
    let samples = bench
        .trim_end()
        .trim_end_matches("]}")
        .rsplit('[')
        .next()
        .unwrap();
    assert_eq!(samples.split(',').count(), 4, "{bench}");
    assert_eq!(
        std::fs::read_to_string(&instr_log).unwrap(),
        "{\"bench\":\"env::bench_i\",\"unit\":\"tick\",\"units\":1}\n"
    );
}

#[test]
fn child_bench() {
    use euc_verify_harness::bench;
    if !is_child() {
        return;
    }
    let _alone = bench::exclusive();
    assert_eq!(bench::sample_count(), 4);
    assert_eq!(bench::measure("env::bench_a", || ()).len(), 4);
    bench::count_from_here();
    bench::counted(|| ());
    assert_eq!(bench::record_counted("env::bench_i", "tick"), 1);
}

#[test]
fn the_test_log_comes_from_the_environment() {
    let dir = scratch_dir("env_test_log");
    let log = dir.join("tests.jsonl");
    run_child(
        "child_test_log",
        &[("EUC_VERIFY_TEST_LOG", log.to_str().unwrap())],
    );
    let text = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].starts_with("{\"test\":\"env::plain\","), "{text}");
    assert!(lines[1].starts_with("{\"test\":\"env::twice\","), "{text}");
    assert!(
        lines.iter().all(|l| l.ends_with("\"outcome\":\"pass\"}")),
        "{text}"
    );
}

#[test]
fn child_test_log() {
    use euc_verify_harness::{run_deterministic, run_test, TestMeta};
    if !is_child() {
        return;
    }
    let meta = TestMeta {
        name: "env::plain",
        tags: &[],
        invariant: None,
        deterministic: false,
        timeout_ms: None,
    };
    assert_eq!(run_test(&meta, || 3), 3);
    let twice = TestMeta {
        name: "env::twice",
        deterministic: true,
        ..meta
    };
    assert_eq!(run_deterministic(&twice, || 4), 4);
}

#[test]
fn a_kept_scratch_folder_stays_after_its_test() {
    let parent = scratch_dir("env_keep");
    let parent_text = parent.to_str().unwrap();
    for (keep, stays) in [("1", true), ("0", false)] {
        let out = run_child(
            "child_keep",
            &[
                ("EUC_VERIFY_KEEP_SCRATCH", keep),
                ("ENV_KEEP_PARENT", parent_text),
            ],
        );
        let line = out
            .lines()
            .find_map(|l| l.split_once("scratch at ").map(|(_, path)| path))
            .expect("the child names its folder");
        assert_eq!(
            Path::new(line).is_dir(),
            stays,
            "EUC_VERIFY_KEEP_SCRATCH={keep}"
        );
    }
}

#[test]
fn child_keep() {
    if !is_child() {
        return;
    }
    let parent = std::env::var("ENV_KEEP_PARENT").unwrap();
    let dir = euc_verify_harness::scratch_dir_in(Path::new(&parent), "kept");
    println!("scratch at {}", dir.display());
}

#[test]
fn an_input_past_the_hang_time_ends_the_run_with_its_reproducer() {
    let (status, out) = child(
        "child_hang",
        &[("EUC_FUZZ_HANG_S", "1"), ("EUC_FUZZ_CASES", "5")],
    );
    assert_eq!(status.code(), Some(101), "{out}");
    let line = out
        .lines()
        .find_map(|l| l.find("fuzz failure: target=slow ").map(|at| &l[at..]))
        .unwrap_or_else(|| panic!("no failure line:\n{out}"));
    assert!(line.contains(" case=1 kind=hang "), "{line}");
    assert!(out.contains("  ran past its time"), "{out}");
    let file = line.split("reproducer=").nth(1).unwrap();
    let kept = std::fs::read(file).expect("the watchdog wrote the input");
    assert_eq!(
        line.split(" len=")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap(),
        kept.len().to_string()
    );
    let _ = std::fs::remove_dir_all(Path::new(file).parent().unwrap());
    assert!(!out.contains("never reached"), "{out}");
}

#[test]
fn child_hang() {
    use euc_verify_harness::fuzz::{Fuzzer, Target};
    use std::sync::atomic::{AtomicU32, Ordering};
    if !is_child() {
        return;
    }
    static CALLS: AtomicU32 = AtomicU32::new(0);
    Fuzzer::new(None)
        .target(Target::new("slow", [vec![1u8, 2, 3]], |_| {
            if CALLS.fetch_add(1, Ordering::SeqCst) == 1 {
                std::thread::sleep(std::time::Duration::from_secs(30));
            }
        }))
        .run();
    println!("never reached");
}

#[test]
fn a_run_stops_its_watchdog() {
    run_child("child_watchdog_stops", &[]);
}

#[test]
fn child_watchdog_stops() {
    use euc_verify_harness::fuzz::{Fuzzer, Target};
    if !is_child() {
        return;
    }
    let watchdogs = || {
        std::fs::read_dir("/proc/self/task")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|task| {
                std::fs::read_to_string(task.path().join("comm"))
                    .is_ok_and(|name| name.trim() == "fuzz-watchdog")
            })
            .count()
    };
    for _ in 0..3 {
        Fuzzer::new(None)
            .target(Target::new("t", [vec![1u8]], |_| {}))
            .run();
    }
    // Where threads can be listed (Linux), none of the three runs left its watchdog behind.
    assert_eq!(watchdogs(), 0);
}

#[test]
fn time_between_inputs_is_not_a_hang() {
    run_child(
        "child_slow_fixup",
        &[("EUC_FUZZ_HANG_S", "1"), ("EUC_FUZZ_CASES", "3")],
    );
}

#[test]
fn child_slow_fixup() {
    use euc_verify_harness::fuzz::{Fuzzer, Target};
    use std::sync::atomic::{AtomicU32, Ordering};
    if !is_child() {
        return;
    }
    static FIXUPS: AtomicU32 = AtomicU32::new(0);
    // The fixup runs before an input is timed: a slow one after a quick input is no hang.
    let report = Fuzzer::new(None)
        .target(Target::new("quick", [vec![1u8]], |_| {}).fixup(|_| {
            if FIXUPS.fetch_add(1, Ordering::SeqCst) == 1 {
                std::thread::sleep(std::time::Duration::from_millis(2500));
            }
        }))
        .run();
    assert_eq!(report.runs[0].cases, 3);
    assert!(report.failures.is_empty(), "{report}");
}

#[test]
fn a_hidden_variant_that_hangs_prints_its_id_only() {
    let store = scratch_dir("env_hidden_hang");
    std::fs::create_dir_all(store.join("fuzz.stuck")).unwrap();
    let planted = b"STUCK-HIDDEN-VARIANT-551\x01\x02";
    std::fs::write(store.join("fuzz.stuck/a"), planted).unwrap();
    let address = format!("file://{}", store.display());
    let (status, out) = child(
        "child_hidden_hang",
        &[
            ("EUC_FUZZ_HANG_S", "1"),
            ("EUC_HIDDEN_VARIANTS", &address),
            ("EUC_HIDDEN_VARIANTS_POLICY", "1:Env Signer"),
        ],
    );
    assert_eq!(status.code(), Some(101), "{out}");
    assert!(
        out.contains("fuzz failure: target=stuck variant=fuzz.stuck#0 kind=hang\n"),
        "{out}"
    );
    assert!(!out.contains("STUCK-HIDDEN"), "{out}");
    // The guarded line only: no public failure line, no seed, no reproducer.
    assert!(
        !out.contains("seed=") && !out.contains("reproducer="),
        "{out}"
    );
    assert!(!out.contains(&store.display().to_string()), "{out}");
}

#[test]
fn child_hidden_hang() {
    use euc_verify_harness::fuzz::{Fuzzer, Target};
    if !is_child() {
        return;
    }
    Fuzzer::new(None)
        .target(Target::new("stuck", [vec![0u8]], |bytes| {
            if bytes.starts_with(b"STUCK") {
                std::thread::sleep(std::time::Duration::from_secs(30));
            }
        }))
        .run();
}
