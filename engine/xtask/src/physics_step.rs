//! `xtask test-physics-step` (PHYS-11c): the tests that depend on how bodies are moved, once more on the backend's step. A game
//! chooses that step with `physics.backend: rapier`, so a change that breaks it stops a merge as one to the in-house step does.
//! What takes a release build to see is run on both, for the tests of a whole run are a debug build.
//!
//! By hand it runs all of them. `ci --affected` names the crates that the change reaches in [`CRATES_VAR`], and what none of
//! them is in is left out.

use std::path::Path;
use std::process::Command;

pub const USAGE: &str = "cargo run -p xtask -- test-physics-step";

/// What `ci --affected` tests, with commas between. Not set in a whole run.
pub const CRATES_VAR: &str = "EUC_CI_CRATES";
/// How many test programs `ci --test-jobs` runs at once.
pub const JOBS_VAR: &str = "EUC_CI_TEST_JOBS";

/// What makes the tests' worlds take the step it names (`euc_physics`' feature `test-faults`): `in-house`, or this one.
pub const STEP: &str = "EUC_PHYSICS_STEP";
const BACKEND: &str = "backend";

/// `euc_physics` is among the packages of each, or its feature that reads [`STEP`] would be off in the others.
const BOTH: [&str; 4] = ["-p", "euc_physics", "-p", "euc_vehicles"];

/// What the change reaches: whether `xtask` runs it (`cargo` does otherwise), on which step, and its arguments.
fn commands(crates: Option<&str>, jobs: &str) -> Vec<(bool, &'static str, Vec<String>)> {
    let reaches = |any: &[&str]| {
        crates.is_none_or(|crates| crates.split(',').any(|name| any.contains(&name.trim())))
    };
    let mut found = Vec::new();
    let mut add = |is_own: bool, step: &'static str, args: &[&[&str]]| {
        let args = args.concat().into_iter().map(str::to_string).collect();
        found.push((is_own, step, args));
    };
    if reaches(&["euc_physics", "euc_vehicles"]) {
        add(true, BACKEND, &[&["test-jobs", jobs], &BOTH]);
    }
    if reaches(&["euc_physics"]) {
        // Too few bodies in a debug build to see one in hundreds that sinks or gets through.
        let tests = ["--test", "beside", "--test", "unreached"];
        for step in [BACKEND, "in-house"] {
            add(false, step, &[&["test", "--release"], &BOTH, &tests]);
        }
    }
    if reaches(&["euc_physics", "euc_netcode", "euc_gameplay_net"]) {
        // Rolling back, and driving over a link. `detection` fails if the worlds are not on the step.
        let on = ["-p", "euc_netcode", "-p", "euc_gameplay_net"];
        let tests =
            ["prediction", "vehicle", "vehicle_world", "detection"].map(|name| ["--test", name]);
        add(false, BACKEND, &[&["test"], &BOTH, &on, &tests.concat()]);
    }
    found
}

pub fn run(root: &Path) -> Result<(), String> {
    let crates = std::env::var(CRATES_VAR).ok();
    let jobs = std::env::var(JOBS_VAR).unwrap_or_else(|_| "1".to_string());
    let commands = commands(crates.as_deref(), &jobs);
    if commands.is_empty() {
        println!("test-physics-step: the change reaches none of its crates, so nothing was run");
        return Ok(());
    }
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    for (is_own, step, args) in commands {
        println!("test-physics-step: {} with {STEP}={step}", args.join(" "));
        let program = if is_own { own.as_os_str() } else { &cargo };
        let status = Command::new(program)
            .args(&args)
            .env(STEP, step)
            .current_dir(root)
            .status()
            .map_err(|e| format!("{}: {e}", args.join(" ")))?;
        if !status.success() {
            return Err(format!("{} failed with {STEP}={step}", args.join(" ")));
        }
    }
    println!("test-physics-step ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(crates: Option<&str>) -> Vec<String> {
        commands(crates, "3")
            .into_iter()
            .map(|(_, step, args)| format!("{step}: {}", args.join(" ")))
            .collect()
    }

    /// What debug builds optimise keeps its debug assertions and overflow checks (BUILD-52): the workspace manifest sets
    /// the level of single crates and nothing else.
    #[test]
    fn what_debug_builds_optimise_keeps_its_checks() {
        let manifest = include_str!("../../Cargo.toml");
        let manifest: toml_edit::DocumentMut = manifest.parse().unwrap();
        let profiles = manifest["profile"].as_table_like().unwrap();
        let names: Vec<_> = profiles.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["dev"]);
        let dev = profiles.get("dev").unwrap().as_table_like().unwrap();
        let keys: Vec<_> = dev.iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["package"]);
        let crates = dev.get("package").unwrap().as_table_like().unwrap();
        for (name, set) in crates.iter() {
            let keys: Vec<_> = set.as_table_like().unwrap().iter().collect();
            assert!(
                name != "*" && keys.len() == 1 && keys[0].0 == "opt-level",
                "{name}"
            );
        }
    }

    #[test]
    fn a_change_runs_what_it_reaches() {
        let suites = "backend: test-jobs 3 -p euc_physics -p euc_vehicles";
        let beside = "test --release -p euc_physics -p euc_vehicles --test beside \
                      --test unreached";
        let net =
            "backend: test -p euc_physics -p euc_vehicles -p euc_netcode -p euc_gameplay_net \
                   --test prediction --test vehicle --test vehicle_world --test detection";
        let both = ["backend", "in-house"].map(|step| format!("{step}: {beside}"));
        let all = [suites, &both[0], &both[1], net];
        assert_eq!(told(None), all);
        assert_eq!(told(Some("euc_math,euc_physics")), all);
        assert_eq!(told(Some("euc_vehicles,xtask")), [suites]);
        assert_eq!(told(Some("euc_netcode")), [net]);
        assert!(told(Some("euc_physics_format,xtask")).is_empty());
        assert!(told(Some("")).is_empty());
    }
}
