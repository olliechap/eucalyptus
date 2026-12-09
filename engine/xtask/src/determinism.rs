//! The determinism step (VER-01). It runs the headless world in `euc_ecs`'s `tests/headless.rs`
//! twice in lockstep through `euc_verify`'s determinism checker, in release mode, for
//! `verify.determinism_smoke_ticks` ticks, and fails when the runs differ. It then runs the same
//! test with the test-only `determinism-fixture` feature, which must diverge, so the step is
//! known to still catch a divergence. The real run compares the serial run twice: with a run on
//! N threads, and with a run whose pool starts each wave's jobs in a seeded shuffled order
//! (VER-24); both must hold. Then the headless world's trace is compared across two builds of
//! its test, and the `cross-build-fixture` must differ across them (VER-14,
//! [`crate::cross_build`]). A replay recorded with a keyframe source, its playback and its
//! version 2 file's bytes, is compared across two processes of build A here, and across builds
//! by the nightly `xtask determinism-net` (REPL-45).

use std::process::{Command, Stdio};

const TEST: &str = "determinism::determinism";

/// The cargo arguments for one run of the determinism test.
fn test_args(fixture: bool) -> Vec<&'static str> {
    let mut args = vec!["test", "--release", "-p", "euc_ecs", "--test", "headless"];
    if fixture {
        args.extend(["--features", "determinism-fixture"]);
    }
    args.extend(["--", "--include-ignored", "--exact", TEST, "--nocapture"]);
    args
}

/// The checker's one-line summaries in a run's output, in order.
fn summaries(output: &str) -> Vec<&str> {
    output
        .lines()
        .filter(|line| {
            line.contains(": deterministic over ") || line.contains(": diverged at tick ")
        })
        .collect()
}

/// The first summary in a run's output.
fn summary(output: &str) -> Option<&str> {
    summaries(output).into_iter().next()
}

/// The words in the shuffled comparison's scenario name.
const SHUFFLED: &str = "shuffled wave order";

/// One finished run: whether cargo succeeded, and what the test printed.
struct RunOutput {
    passed: bool,
    stdout: String,
}

/// The step's verdict from the real run and the fixture run: the real run must hold and the
/// fixture run must diverge with a report.
fn judge(real: &RunOutput, fixture: &RunOutput) -> Result<String, String> {
    let lines = summaries(&real.stdout);
    if let Some(line) = lines
        .iter()
        .find(|line| line.contains(": diverged at tick "))
    {
        return Err(format!("determinism check failed: {line}"));
    }
    let threads = lines.iter().find(|line| !line.contains(SHUFFLED));
    let shuffled = lines.iter().find(|line| line.contains(SHUFFLED));
    let (true, Some(threads), Some(shuffled)) = (real.passed, threads, shuffled) else {
        return Err(format!(
            "the determinism test did not run both comparisons to a result:\n{}",
            real.stdout
        ));
    };
    let held = format!("{threads}\n{shuffled}");
    let caught = summary(&fixture.stdout).filter(|line| line.contains(": diverged at tick "));
    match (fixture.passed, caught) {
        (false, Some(line)) => {
            // The test's line on how the second run was scheduled, shown so the log says what
            // was compared.
            let mut verdict = held;
            for line in real.stdout.lines().filter(|line| {
                line.starts_with("second run: ") || line.starts_with("shuffled run: ")
            }) {
                verdict.push('\n');
                verdict.push_str(line);
            }
            Ok(format!("{verdict}\nfixture caught: {line}"))
        }
        (true, _) => Err(
            "the determinism-fixture run held, so the checker no longer catches a divergence"
                .into(),
        ),
        (false, None) => Err(format!(
            "the determinism-fixture run failed without a divergence report:\n{}",
            fixture.stdout
        )),
    }
}

/// Runs both, then the comparison across builds (VER-14, [`crate::cross_build`]), and prints
/// the verdict. The first run builds `euc_ecs`'s test dependencies in release mode, which takes
/// a few minutes once.
pub fn run(
    cargo: &std::ffi::OsStr,
    root: &std::path::Path,
    workspace_target: &std::path::Path,
) -> Result<String, String> {
    let within = run_double(cargo, root)?;
    let ticks = crate::cross_build::ticks(&root.join(".."))?;
    let mut runner = crate::cross_build::Cargo { cargo, root };
    let across = crate::cross_build::check(
        &mut runner,
        workspace_target,
        &[crate::cross_build::ECS],
        &[crate::cross_build::REPLAY],
        true,
        ticks,
    )?;
    Ok(format!("{within}\n{across}"))
}

/// The double run and its fixture (VER-01, VER-24).
fn run_double(cargo: &std::ffi::OsStr, root: &std::path::Path) -> Result<String, String> {
    let real = Command::new(cargo)
        .args(test_args(false))
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|err| format!("could not run cargo: {err}"))?;
    let real = RunOutput {
        passed: real.status.success(),
        stdout: String::from_utf8_lossy(&real.stdout).into_owned(),
    };
    // The fixture run is expected to panic, so its output is kept and shown only on surprise.
    let fixture = Command::new(cargo)
        .args(test_args(true))
        .current_dir(root)
        .env("RUST_BACKTRACE", "0")
        .output()
        .map_err(|err| format!("could not run cargo: {err}"))?;
    let mut fixture_out = String::from_utf8_lossy(&fixture.stdout).into_owned();
    if !fixture.status.success() && summary(&fixture_out).is_none() {
        fixture_out.push_str(&String::from_utf8_lossy(&fixture.stderr));
    }
    let fixture = RunOutput {
        passed: fixture.status.success(),
        stdout: fixture_out,
    };
    judge(&real, &fixture)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD: &str = "running 1 test\n\
        euc_ecs headless world (seed 7): deterministic over 1000 ticks with 1 and 4 workers\n\
        euc_ecs headless world (seed 7), shuffled wave order (seed 0x5eed0024): deterministic \
        over 1000 ticks with 1 and 4 workers\n\
        test determinism::determinism ... ok\n";
    const DIVERGED: &str = "running 1 test\n\
        euc_ecs headless world (seed 7): diverged at tick 1 between 1 and 4 workers in Pos \
        (entities 0), written by integrate, fixture.nondeterministic\n\
        test determinism::determinism ... FAILED\n";

    fn out(passed: bool, stdout: &str) -> RunOutput {
        RunOutput {
            passed,
            stdout: stdout.into(),
        }
    }

    #[test]
    fn only_the_fixture_run_enables_the_fixture() {
        assert!(!test_args(false).contains(&"determinism-fixture"));
        assert!(test_args(true).contains(&"determinism-fixture"));
        assert!(test_args(true).contains(&"--release"));
        assert!(test_args(true).ends_with(&["--exact", TEST, "--nocapture"]));
    }

    #[test]
    fn a_held_run_and_a_caught_fixture_pass() {
        let verdict = judge(&out(true, HELD), &out(false, DIVERGED)).unwrap();
        assert!(
            verdict.contains("deterministic over 1000 ticks"),
            "{verdict}"
        );
        assert!(verdict.contains("fixture caught: "), "{verdict}");
    }

    #[test]
    fn the_second_runs_schedule_is_shown() {
        let held = format!(
            "{HELD}second run: parallel executor, 4 threads, waves [[\"a\", \"b\"]]\n\
             shuffled run: seed 0x5eed0024, waves [[\"a\", \"b\"]]\n"
        );
        let verdict = judge(&out(true, &held), &out(false, DIVERGED)).unwrap();
        let lines: Vec<&str> = verdict.lines().collect();
        assert_eq!(lines.len(), 5, "{verdict}");
        assert!(lines[1].contains("shuffled wave order"), "{verdict}");
        assert!(
            lines[2].starts_with("second run: parallel executor, 4 threads"),
            "{verdict}"
        );
        assert!(lines[3].starts_with("shuffled run: seed"), "{verdict}");
    }

    /// VER-24: the shuffled comparison must run and hold too.
    #[test]
    fn a_run_without_the_shuffled_comparison_fails_the_step() {
        let threads_only = "euc_ecs headless world (seed 7): deterministic over 1000 ticks \
            with 1 and 4 workers\ntest determinism::determinism ... ok\n";
        let err = judge(&out(true, threads_only), &out(false, DIVERGED)).unwrap_err();
        assert!(err.contains("did not run both comparisons"), "{err}");
        let shuffled_diverged = "euc_ecs headless world (seed 7): deterministic over 1000 \
            ticks with 1 and 4 workers\neuc_ecs headless world (seed 7), shuffled wave order \
            (seed 0x5eed0024): diverged at tick 3 between 1 and 4 workers in OrderSeen \
            (entities 1000)\n";
        let err = judge(&out(false, shuffled_diverged), &out(false, DIVERGED)).unwrap_err();
        assert!(err.contains("shuffled wave order"), "{err}");
        assert!(err.contains("diverged at tick 3"), "{err}");
    }

    #[test]
    fn a_divergent_run_fails_the_step_and_names_the_tick() {
        let err = judge(&out(false, DIVERGED), &out(false, DIVERGED)).unwrap_err();
        assert!(err.contains("diverged at tick 1"), "{err}");
        assert!(err.contains("in Pos"), "{err}");
    }

    #[test]
    fn a_fixture_that_holds_fails_the_step() {
        let err = judge(&out(true, HELD), &out(true, HELD)).unwrap_err();
        assert!(err.contains("no longer catches a divergence"), "{err}");
    }

    #[test]
    fn a_run_that_never_reports_fails_the_step() {
        let err = judge(&out(false, "error[E0425]"), &out(false, DIVERGED)).unwrap_err();
        assert!(err.contains("did not run both comparisons"), "{err}");
        let err = judge(&out(true, HELD), &out(false, "error[E0425]")).unwrap_err();
        assert!(err.contains("without a divergence report"), "{err}");
    }
}
