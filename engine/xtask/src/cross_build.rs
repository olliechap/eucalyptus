//! The determinism step's comparison across builds (VER-14). The double run compares two runs
//! of one binary, so a result that depends on how the binary was built (anything ordered by
//! `TypeId`, a type name or layout) gives the same answer twice. Here each scene's trace test
//! runs in two builds:
//!
//! - **A**, as the double run builds it: release, the workspace's target directory;
//! - **B**, with a behaviour-neutral feature set added (the crates' `tools` features), with
//!   `codegen-units=1`, in a target directory of its own that the step deletes afterwards.
//!
//! Two processes cannot step in lockstep, so each run writes a trace: a line per tick, the
//! tick first, then its hashes. The step compares the traces line by line and names the first
//! tick that differs. A trace shorter than the ticks asked for fails the step, so a test that
//! ran nothing cannot pass.
//!
//! The pre-merge determinism step compares the ECS scene and the fixture across builds, and runs
//! a hooked replay (its playback and its file's bytes, REPL-45) twice in build A, so a replay
//! that depends on the run fails every change. The nightly step (`xtask determinism-net`)
//! compares the networked scene (a server and two predicting clients) and the hooked replay
//! across builds, since each second release build adds a minute or more to every change. A
//! change to the replay recorder or reader (`euc_replication`'s `replay/` or `server/record.rs`)
//! runs `xtask determinism-net` before it merges.
//!
//! Every comparison is backed by a control. Each scene's A trace is run twice and must match
//! itself, so a difference between A and B is the build's and not the run's. The ECS scene's
//! test-only `cross-build-fixture` feature folds `TypeId`s into the state: built in A and B it
//! must differ, or the step can no longer catch a build-dependent result.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// One scene's trace test.
#[derive(Clone, Copy, Debug)]
pub struct Scene {
    pub name: &'static str,
    pub package: &'static str,
    pub test_target: &'static str,
    pub test: &'static str,
    /// What build B adds: behaviour-neutral features.
    pub variant: &'static [&'static str],
}

/// The headless ECS world.
pub const ECS: Scene = Scene {
    name: "euc_ecs headless world",
    package: "euc_ecs",
    test_target: "headless",
    test: "determinism_trace",
    variant: &["tools"],
};

/// A server and two predicting clients over the loopback link (NETC-27's shot scene).
pub const NET: Scene = Scene {
    name: "euc_netcode prediction scene",
    package: "euc_netcode",
    test_target: "prediction",
    test: "prediction_trace",
    variant: &["tools", "euc_replication/tools"],
};

/// A replay recorded with a keyframe source (REPL-41's hooked session), played back a tick at a
/// time and sought to each keyframe, then the version 2 file's bytes (REPL-45).
pub const REPLAY: Scene = Scene {
    name: "euc_replication hooked replay",
    package: "euc_replication",
    test_target: "keyframe_hooks",
    test: "hooked_replay_trace",
    variant: &["tools"],
};

/// The feature that must make A and B differ.
pub const FIXTURE: &str = "cross-build-fixture";

/// Build B's target directory, inside the workspace's.
pub fn target_dir(workspace_target: &Path) -> PathBuf {
    workspace_target.join("determinism-b")
}

/// The cargo arguments for one trace run.
pub fn args(scene: &Scene, features: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = ["test", "--release", "-p", scene.package, "--test"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    args.push(scene.test_target.into());
    if !features.is_empty() {
        args.push("--features".into());
        args.push(features.join(","));
    }
    for arg in ["--", "--ignored", "--exact", scene.test, "--nocapture"] {
        args.push(arg.into());
    }
    args
}

/// The first line where two traces differ, as a sentence, or how many ticks they agree on. The
/// traces must have the same number of lines: a trace with lines after the ticks (the replay's
/// seeks and file) cannot pass by stopping early.
pub fn compare(a: &str, b: &str, ticks: u64) -> Result<u64, String> {
    let (a_lines, b_lines): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    for (which, lines) in [("A", &a_lines), ("B", &b_lines)] {
        if (lines.len() as u64) < ticks {
            return Err(format!(
                "build {which}'s trace has {} ticks of {ticks}",
                lines.len()
            ));
        }
    }
    for (line_a, line_b) in a_lines.iter().zip(&b_lines) {
        if line_a != line_b {
            let tick = line_a.split_whitespace().next().unwrap_or("?");
            let what = differing_fields(line_a, line_b);
            return Err(format!(
                "diverged at tick {tick} in {what}\n  A: {line_a}\n  B: {line_b}"
            ));
        }
    }
    if a_lines.len() != b_lines.len() {
        return Err(format!(
            "build A's trace has {} lines and build B's {}",
            a_lines.len(),
            b_lines.len()
        ));
    }
    Ok(ticks)
}

/// Which fields of two trace lines differ. A line is the tick, then either one state hash (the
/// ECS scene) or `name value` pairs (the net scene).
fn differing_fields(a: &str, b: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (
        a.split_whitespace().collect(),
        b.split_whitespace().collect(),
    );
    if a.len() <= 2 && b.len() <= 2 {
        return "state".into();
    }
    let mut names = Vec::new();
    let mut i = 1;
    while i < a.len().max(b.len()) {
        if a.get(i + 1) != b.get(i + 1) || a.get(i) != b.get(i) {
            names.push(a.get(i).or(b.get(i)).copied().unwrap_or("?"));
        }
        i += 2;
    }
    if names.is_empty() {
        "the line".into()
    } else {
        names.join(", ")
    }
}

/// One finished trace run.
pub struct Trace {
    pub text: String,
    pub took: Duration,
}

/// One trace run: `scene`'s trace test with `features`, writing `ticks` lines to `out`, in build
/// B when `b_target` is given.
pub trait Runner {
    fn run(
        &mut self,
        scene: &Scene,
        features: &[&str],
        b_target: Option<&Path>,
        ticks: u64,
        out: &Path,
    ) -> Result<Trace, String>;
}

/// Runs the trace tests with cargo, from `root`.
pub struct Cargo<'a> {
    pub cargo: &'a OsStr,
    pub root: &'a Path,
}

impl Runner for Cargo<'_> {
    fn run(
        &mut self,
        scene: &Scene,
        features: &[&str],
        b_target: Option<&Path>,
        ticks: u64,
        out: &Path,
    ) -> Result<Trace, String> {
        let _ = std::fs::remove_file(out);
        let mut command = Command::new(self.cargo);
        command
            .args(args(scene, features))
            .current_dir(self.root)
            .env("EUC_DETERMINISM_TRACE", out)
            .env("EUC_DETERMINISM_TRACE_TICKS", ticks.to_string())
            .env("RUST_BACKTRACE", "0")
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        if let Some(target) = b_target {
            command
                .env("CARGO_TARGET_DIR", target)
                .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1");
        }
        let start = Instant::now();
        let status = command
            .status()
            .map_err(|err| format!("could not run cargo: {err}"))?;
        let took = start.elapsed();
        if !status.success() {
            return Err(format!(
                "{}'s trace test failed ({})",
                scene.name,
                args(scene, features).join(" ")
            ));
        }
        let text = std::fs::read_to_string(out)
            .map_err(|err| format!("{}: no trace at {}: {err}", scene.name, out.display()))?;
        Ok(Trace { text, took })
    }
}

/// The setting that sets how many ticks each trace covers.
pub const TICKS_KEY: &str = "verify.cross_build_ticks";

/// `verify.cross_build_ticks` as the project at `project` resolves it: its declared default and
/// anything saved in the project's `config/`.
pub fn ticks(project: &Path) -> Result<u64, String> {
    use euc_knowledge::settings::{load_catalogue, load_values, PROJECT_CONFIG_DIR};
    let loaded =
        load_catalogue(project).map_err(|err| format!("could not read the settings: {err}"))?;
    let (saved, _) = load_values(&project.join(PROJECT_CONFIG_DIR), &loaded.catalogue);
    let resolved = loaded.catalogue.resolve(&saved, None);
    resolved
        .get(TICKS_KEY)
        .and_then(|value| value.as_f64())
        .filter(|ticks| *ticks >= 1.0)
        .map(|ticks| ticks as u64)
        .ok_or_else(|| format!("{TICKS_KEY} is not declared"))
}

/// A scene's verdict: its A trace twice (the control), then A against B.
pub fn check_scene(
    runner: &mut dyn Runner,
    scene: &Scene,
    b_target: &Path,
    dir: &Path,
    ticks: u64,
) -> Result<String, String> {
    let a = runner.run(scene, &[], None, ticks, &dir.join("a.trace"))?;
    let again = runner.run(scene, &[], None, ticks, &dir.join("a2.trace"))?;
    compare(&a.text, &again.text, ticks)
        .map_err(|err| format!("{}: build A differs from itself: {err}", scene.name))?;
    let b = runner.run(
        scene,
        scene.variant,
        Some(b_target),
        ticks,
        &dir.join("b.trace"),
    )?;
    compare(&a.text, &b.text, ticks).map_err(|err| {
        format!(
            "{}: differs across builds (B adds {}, codegen-units=1): {err}",
            scene.name,
            scene.variant.join(", ")
        )
    })?;
    Ok(format!(
        "{}: same across builds over {ticks} ticks (B adds {}, codegen-units=1); A {:.1} s, A again {:.1} s, B {:.1} s",
        scene.name,
        scene.variant.join(", "),
        a.took.as_secs_f64(),
        again.took.as_secs_f64(),
        b.took.as_secs_f64()
    ))
}

/// A scene's verdict within build A: its trace twice, compared. The pre-merge step runs
/// [`REPLAY`] this way; the nightly step compares it across builds.
pub fn check_within(
    runner: &mut dyn Runner,
    scene: &Scene,
    dir: &Path,
    ticks: u64,
) -> Result<String, String> {
    let a = runner.run(scene, &[], None, ticks, &dir.join("a.trace"))?;
    let again = runner.run(scene, &[], None, ticks, &dir.join("a2.trace"))?;
    compare(&a.text, &again.text, ticks)
        .map_err(|err| format!("{}: build A differs from itself: {err}", scene.name))?;
    Ok(format!(
        "{}: same in two runs of build A over {ticks} ticks (across builds nightly); A {:.1} s, A again {:.1} s",
        scene.name,
        a.took.as_secs_f64(),
        again.took.as_secs_f64()
    ))
}

/// The fixture's verdict: with [`FIXTURE`], A matches itself and differs from B.
pub fn check_fixture(
    runner: &mut dyn Runner,
    b_target: &Path,
    dir: &Path,
    ticks: u64,
) -> Result<String, String> {
    let a = runner.run(&ECS, &[FIXTURE], None, ticks, &dir.join("fa.trace"))?;
    let again = runner.run(&ECS, &[FIXTURE], None, ticks, &dir.join("fa2.trace"))?;
    compare(&a.text, &again.text, ticks).map_err(|err| {
        format!("the {FIXTURE} control failed: build A differs from itself: {err}")
    })?;
    let mut b_features = vec![FIXTURE];
    b_features.extend(ECS.variant);
    let b = runner.run(
        &ECS,
        &b_features,
        Some(b_target),
        ticks,
        &dir.join("fb.trace"),
    )?;
    match compare(&a.text, &b.text, ticks) {
        Ok(_) => Err(format!(
            "the {FIXTURE} builds agree, so the step no longer catches a result that depends on the build"
        )),
        Err(err) if err.starts_with("diverged at tick ") => Ok(format!(
            "{FIXTURE} caught across builds: {}; fixture A {:.1} s, A again {:.1} s, B {:.1} s",
            err.lines().next().unwrap_or(&err),
            a.took.as_secs_f64(),
            again.took.as_secs_f64(),
            b.took.as_secs_f64()
        )),
        Err(err) => Err(format!("the {FIXTURE} comparison did not run: {err}")),
    }
}

/// Runs `scenes` across builds, `within` in build A only, and, with `fixture`, the fixture, then
/// removes build B's directory and the traces, whatever happened. The pre-merge determinism
/// step runs [`ECS`] and the fixture across builds and [`REPLAY`] within build A;
/// `xtask determinism-net`, a nightly step, runs [`NET`] and [`REPLAY`] across builds, whose
/// second release builds are too slow for every change.
///
/// The directories are removed when the step returns, pass or fail. A step killed from outside
/// (a ci timeout) leaves them; the next run removes a stale trace before writing it, and cargo
/// reuses build B's directory.
pub fn check(
    runner: &mut dyn Runner,
    workspace_target: &Path,
    scenes: &[Scene],
    within: &[Scene],
    fixture: bool,
    ticks: u64,
) -> Result<String, String> {
    let b_target = target_dir(workspace_target);
    let dir = workspace_target.join("determinism-traces");
    std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let start = Instant::now();
    let result = (|| -> Result<Vec<String>, String> {
        let mut lines = Vec::new();
        for scene in scenes {
            lines.push(check_scene(runner, scene, &b_target, &dir, ticks)?);
        }
        for scene in within {
            lines.push(check_within(runner, scene, &dir, ticks)?);
        }
        if fixture {
            lines.push(check_fixture(runner, &b_target, &dir, ticks)?);
        }
        Ok(lines)
    })();
    let cleaned = [&b_target, &dir]
        .iter()
        .map(|path| match std::fs::remove_dir_all(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("could not remove {}: {err}", path.display())),
        })
        .collect::<Result<Vec<()>, String>>();
    let mut lines = result?;
    cleaned?;
    lines.push(format!(
        "cross-build comparison took {:.0} s",
        start.elapsed().as_secs_f64()
    ));
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(lines: &[&str]) -> String {
        lines.join("\n") + "\n"
    }

    #[test]
    fn equal_traces_agree() {
        let t = trace(&["1 aa", "2 bb"]);
        assert_eq!(compare(&t, &t, 2), Ok(2));
    }

    #[test]
    fn the_first_differing_tick_is_named() {
        let a = trace(&["1 aa", "2 bb", "3 cc"]);
        let b = trace(&["1 aa", "2 bx", "3 cx"]);
        let err = compare(&a, &b, 3).unwrap_err();
        assert!(err.starts_with("diverged at tick 2 in state"), "{err}");
        assert!(err.contains("A: 2 bb") && err.contains("B: 2 bx"), "{err}");
    }

    #[test]
    fn a_net_line_names_the_field_that_differs() {
        let a = "5 state 01 client0 aa packets0 10 client1 bb packets1 20";
        let b = "5 state 01 client0 aa packets0 10 client1 bb packets1 21";
        let err = compare(a, b, 1).unwrap_err();
        assert!(err.starts_with("diverged at tick 5 in packets1"), "{err}");
    }

    #[test]
    fn a_short_or_empty_trace_fails() {
        let full = trace(&["1 aa", "2 bb"]);
        let err = compare(&full, &trace(&["1 aa"]), 2).unwrap_err();
        assert!(err.contains("build B's trace has 1 ticks of 2"), "{err}");
        let err = compare("", &full, 2).unwrap_err();
        assert!(err.contains("build A's trace has 0 ticks"), "{err}");
    }

    #[test]
    fn traces_of_different_lengths_fail() {
        let a = trace(&["1 aa", "2 bb", "seek1 cc", "end dd"]);
        let b = trace(&["1 aa", "2 bb", "seek1 cc"]);
        let err = compare(&a, &b, 2).unwrap_err();
        assert!(
            err.contains("build A's trace has 4 lines and build B's 3"),
            "{err}"
        );
    }

    #[test]
    fn build_b_adds_only_the_variant_features() {
        let a = args(&ECS, &[]);
        assert!(!a.iter().any(|s| s == "--features"), "{a:?}");
        let b = args(&NET, NET.variant);
        let at = b.iter().position(|s| s == "--features").unwrap();
        assert_eq!(b[at + 1], "tools,euc_replication/tools");
        assert!(b.ends_with(&[
            "--".into(),
            "--ignored".into(),
            "--exact".into(),
            "prediction_trace".into(),
            "--nocapture".into()
        ]));
        assert!(b.contains(&"--release".to_string()));
    }

    /// A runner that writes the traces it is given: `fixture_b` for the fixture's B build, the
    /// same trace for everything else. Build B makes its target directory, as cargo does.
    struct Fake {
        fixture_b: String,
        fail_b: bool,
    }

    const SAME: &str = "1 aa\n2 bb\n3 cc\n";

    impl Runner for Fake {
        fn run(
            &mut self,
            scene: &Scene,
            features: &[&str],
            b_target: Option<&Path>,
            _ticks: u64,
            out: &Path,
        ) -> Result<Trace, String> {
            if let Some(target) = b_target {
                std::fs::create_dir_all(target.join("release")).unwrap();
                if self.fail_b {
                    return Err(format!("{}'s trace test failed", scene.name));
                }
            }
            let text = if b_target.is_some() && features.contains(&FIXTURE) {
                self.fixture_b.clone()
            } else {
                SAME.to_string()
            };
            std::fs::write(out, &text).unwrap();
            Ok(Trace {
                text,
                took: Duration::ZERO,
            })
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc-cross-build-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_fixture_pair_that_matches_fails_the_step() {
        let target = temp("matching");
        let mut fake = Fake {
            fixture_b: SAME.into(),
            fail_b: false,
        };
        let err = check(&mut fake, &target, &[ECS], &[], true, 3).unwrap_err();
        assert!(err.contains("builds agree"), "{err}");
        assert!(!target_dir(&target).exists());
    }

    #[test]
    fn a_fixture_pair_that_differs_passes_and_cleans_up() {
        let target = temp("caught");
        let mut fake = Fake {
            fixture_b: "1 aa\n2 bx\n3 cx\n".into(),
            fail_b: false,
        };
        let verdict = check(&mut fake, &target, &[ECS], &[], true, 3).unwrap();
        assert!(
            verdict.contains("same across builds over 3 ticks"),
            "{verdict}"
        );
        assert!(
            verdict.contains("caught across builds: diverged at tick 2"),
            "{verdict}"
        );
        assert!(!target_dir(&target).exists());
        assert!(!target.join("determinism-traces").exists());
    }

    #[test]
    fn a_scene_within_build_a_builds_nothing_else() {
        let target = temp("within");
        let mut fake = Fake {
            fixture_b: String::new(),
            fail_b: true,
        };
        let verdict = check(&mut fake, &target, &[], &[REPLAY], false, 3).unwrap();
        assert!(
            verdict.contains("hooked replay: same in two runs of build A over 3 ticks"),
            "{verdict}"
        );
        assert!(!target_dir(&target).exists());
        assert!(!target.join("determinism-traces").exists());
    }

    #[test]
    fn build_b_is_removed_when_the_step_fails() {
        let target = temp("failing");
        let mut fake = Fake {
            fixture_b: String::new(),
            fail_b: true,
        };
        let err = check(&mut fake, &target, &[NET], &[], false, 3).unwrap_err();
        assert!(err.contains("trace test failed"), "{err}");
        assert!(!target_dir(&target).exists(), "build B's directory stayed");
        assert!(!target.join("determinism-traces").exists());
    }

    #[test]
    fn the_trace_length_is_a_project_setting() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert_eq!(ticks(&project), Ok(600));
    }

    #[test]
    fn build_b_has_its_own_target_directory() {
        assert_eq!(
            target_dir(Path::new("/x/target")),
            Path::new("/x/target/determinism-b")
        );
    }
}
