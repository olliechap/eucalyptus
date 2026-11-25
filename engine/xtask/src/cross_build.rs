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
//! The pre-merge determinism step compares the ECS scene and the fixture; the networked scene,
//! a server and two predicting clients, runs nightly (`xtask determinism-net`), since its second
//! release build adds over a minute to every change.
//!
//! Every comparison is backed by a control. Each scene's A trace is run twice and must match
//! itself, so a difference between A and B is the build's and not the run's. The ECS scene's
//! test-only `cross-build-fixture` feature folds `TypeId`s into the state: built in A and B it
//! must differ, or the step can no longer catch a build-dependent result.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Ticks each trace covers.
pub const TICKS: u64 = 600;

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

/// The first line where two traces differ, as a sentence, or how many ticks they agree on.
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

/// Runs `scene`'s trace test with `features`, in build B when `variant` (its own target
/// directory `b_target`, codegen-units=1).
pub fn run(
    cargo: &OsStr,
    root: &Path,
    scene: &Scene,
    features: &[&str],
    b_target: Option<&Path>,
    out: &Path,
) -> Result<Trace, String> {
    let _ = std::fs::remove_file(out);
    let mut command = Command::new(cargo);
    command
        .args(args(scene, features))
        .current_dir(root)
        .env("EUC_DETERMINISM_TRACE", out)
        .env("EUC_DETERMINISM_TRACE_TICKS", TICKS.to_string())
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

/// A scene's verdict: its A trace twice (the control), then A against B.
pub fn check_scene(
    cargo: &OsStr,
    root: &Path,
    scene: &Scene,
    b_target: &Path,
    dir: &Path,
) -> Result<String, String> {
    let a = run(cargo, root, scene, &[], None, &dir.join("a.trace"))?;
    let again = run(cargo, root, scene, &[], None, &dir.join("a2.trace"))?;
    compare(&a.text, &again.text, TICKS)
        .map_err(|err| format!("{}: build A differs from itself: {err}", scene.name))?;
    let b = run(
        cargo,
        root,
        scene,
        scene.variant,
        Some(b_target),
        &dir.join("b.trace"),
    )?;
    compare(&a.text, &b.text, TICKS).map_err(|err| {
        format!(
            "{}: differs across builds (B adds {}, codegen-units=1): {err}",
            scene.name,
            scene.variant.join(", ")
        )
    })?;
    Ok(format!(
        "{}: same across builds over {TICKS} ticks (B adds {}, codegen-units=1); A {:.1} s, A again {:.1} s, B {:.1} s",
        scene.name,
        scene.variant.join(", "),
        a.took.as_secs_f64(),
        again.took.as_secs_f64(),
        b.took.as_secs_f64()
    ))
}

/// The fixture's verdict: with [`FIXTURE`], A matches itself and differs from B.
pub fn check_fixture(
    cargo: &OsStr,
    root: &Path,
    b_target: &Path,
    dir: &Path,
) -> Result<String, String> {
    let a = run(cargo, root, &ECS, &[FIXTURE], None, &dir.join("fa.trace"))?;
    let again = run(cargo, root, &ECS, &[FIXTURE], None, &dir.join("fa2.trace"))?;
    compare(&a.text, &again.text, TICKS).map_err(|err| {
        format!("the {FIXTURE} control failed: build A differs from itself: {err}")
    })?;
    let mut b_features = vec![FIXTURE];
    b_features.extend(ECS.variant);
    let b = run(
        cargo,
        root,
        &ECS,
        &b_features,
        Some(b_target),
        &dir.join("fb.trace"),
    )?;
    match compare(&a.text, &b.text, TICKS) {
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

/// Runs `scenes` and, with `fixture`, the fixture, then removes build B's directory and the
/// traces, whatever happened. The pre-merge determinism step runs [`ECS`] and the fixture;
/// `xtask determinism-net`, a nightly step, runs [`NET`], whose second release build of the
/// netcode stack is too slow for every change.
pub fn check(
    cargo: &OsStr,
    root: &Path,
    workspace_target: &Path,
    scenes: &[Scene],
    fixture: bool,
) -> Result<String, String> {
    let b_target = target_dir(workspace_target);
    let dir = workspace_target.join("determinism-traces");
    std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let start = Instant::now();
    let result = (|| -> Result<Vec<String>, String> {
        let mut lines = Vec::new();
        for scene in scenes {
            lines.push(check_scene(cargo, root, scene, &b_target, &dir)?);
        }
        if fixture {
            lines.push(check_fixture(cargo, root, &b_target, &dir)?);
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
        let a = "5 state 01 client0 aa sent0 10 client1 bb sent1 20 server_sent 30";
        let b = "5 state 01 client0 aa sent0 10 client1 bb sent1 21 server_sent 30";
        let err = compare(a, b, 1).unwrap_err();
        assert!(err.starts_with("diverged at tick 5 in sent1"), "{err}");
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

    #[test]
    fn build_b_has_its_own_target_directory() {
        assert_eq!(
            target_dir(Path::new("/x/target")),
            Path::new("/x/target/determinism-b")
        );
    }
}
