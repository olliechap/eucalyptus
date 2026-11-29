//! `xtask test-no-default` (BUILD-34): every workspace crate with a `default` feature list has its
//! tests built with `--no-default-features`, one Cargo invocation per crate, so a test that needs
//! a default feature cannot land without saying so. Games and trimmed builds (a browser client, a
//! dedicated server, a shipped build checked by `check-ship-features`) take these crates without
//! their defaults.
//!
//! The crates come from `cargo metadata`, so a new crate with defaults is covered with nothing to
//! register. Each is built on its own because testing crates together unifies their features
//! through dev-dependencies, which hides exactly this breakage (APIPE-41). Each crate's tests are
//! run too, so a test that compiles but needs a default feature at run time fails here, except
//! for the crates `--build-only` names, whose trimmed tests are only built (for a suite too slow
//! to run twice in one ci run). A crate whose trimmed build is deliberately
//! unsupported, or broken and waiting for its owner, is listed in [`ALLOWED`] with its reason;
//! an entry that no longer applies (the crate builds, has no defaults, or is gone) fails the check,
//! as VER-35's allow-list does.

use std::path::Path;

use serde_json::Value;

/// Crates whose tests may fail to build without default features: (crate, reason).
pub const ALLOWED: &[(&str, &str)] = &[];

/// What the check does with one crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub crate_name: String,
    /// Run the tests, not only build them (false for a `--build-only` crate).
    pub run: bool,
    /// Listed in [`ALLOWED`]: a failure is expected, a pass is a stale entry.
    pub allowed: bool,
}

impl Job {
    /// The arguments after `cargo`.
    pub fn cargo_args(&self) -> Vec<String> {
        let mut args = vec![
            "test".to_string(),
            "-p".to_string(),
            self.crate_name.clone(),
            "--no-default-features".to_string(),
        ];
        if !self.run {
            args.push("--no-run".to_string());
        }
        args
    }
}

/// The workspace members of a `cargo metadata` document whose `default` feature list is not
/// empty, sorted.
pub fn crates_with_defaults(metadata: &Value) -> Vec<String> {
    let mut names: Vec<String> = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| {
            p["features"]["default"]
                .as_array()
                .is_some_and(|d| !d.is_empty())
        })
        .filter_map(|p| p["name"].as_str().map(str::to_string))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// One job per crate with defaults. Refuses a `--build-only` crate or an allow-list entry that
/// names no crate with defaults.
pub fn plan(
    crates: &[String],
    allowed: &[(&str, &str)],
    build_only: &[String],
) -> Result<Vec<Job>, String> {
    let mut errors = Vec::new();
    for name in build_only {
        if !crates.contains(name) {
            errors.push(format!(
                "--build-only {name}: not a workspace crate with default features"
            ));
        }
    }
    for (name, _) in allowed {
        if !crates.iter().any(|c| c == name) {
            errors.push(format!(
                "allow-list entry {name} names no workspace crate with default features: remove \
                 it from xtask/src/no_default.rs"
            ));
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(crates
        .iter()
        .map(|name| Job {
            crate_name: name.clone(),
            run: !build_only.contains(name),
            allowed: allowed.iter().any(|(a, _)| a == name),
        })
        .collect())
}

/// The verdict over every job's result (`true`: Cargo passed). A crate not allowed that failed,
/// and an allowed crate that passed, fail the check.
pub fn verdict(results: &[(Job, bool)]) -> Result<String, String> {
    let mut refused = Vec::new();
    let mut expected = Vec::new();
    for (job, passed) in results {
        match (job.allowed, passed) {
            (false, false) => refused.push(format!(
                "{}: `cargo {}` failed. Gate the tests that need a default feature on it \
                 (`#[cfg(feature = \"...\")]`), or list the crate in xtask/src/no_default.rs \
                 with its reason",
                job.crate_name,
                job.cargo_args().join(" ")
            )),
            (true, true) => refused.push(format!(
                "allow-list entry {} matches nothing: its tests build without default features \
                 now, so remove it from xtask/src/no_default.rs",
                job.crate_name
            )),
            (true, false) => expected.push(job.crate_name.clone()),
            (false, true) => {}
        }
    }
    if !refused.is_empty() {
        return Err(format!(
            "no-default-features check failed (BUILD-34):\n  {}",
            refused.join("\n  ")
        ));
    }
    let ran = results.iter().filter(|(j, _)| j.run).count();
    let mut line = format!(
        "test-no-default ok: {} crates with default features built without them, {ran} run",
        results.len() - expected.len()
    );
    if !expected.is_empty() {
        line.push_str(&format!(
            "; allow-listed and failing as listed: {}",
            expected.join(", ")
        ));
    }
    Ok(line)
}

/// Parses `[--build-only <crate>[,<crate>...]]...`.
pub fn parse_args(args: &[String]) -> Result<Vec<String>, String> {
    let mut build_only = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--build-only" => match args.next() {
                Some(list) => build_only.extend(
                    list.split(',')
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                ),
                None => return Err("--build-only needs a crate".to_string()),
            },
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(build_only)
}

/// Runs the check in the workspace at `root`, with `cargo` as the Cargo to exec.
pub fn check(root: &Path, cargo: &std::ffi::OsStr, args: &[String]) -> Result<String, String> {
    let build_only = parse_args(args)?;
    let metadata = crate::server::local_metadata(root)?;
    let jobs = plan(&crates_with_defaults(&metadata), ALLOWED, &build_only)?;
    let mut results = Vec::new();
    for job in jobs {
        let args = job.cargo_args();
        println!(
            "test-no-default: cargo {}{}",
            args.join(" "),
            if job.allowed { " (allow-listed)" } else { "" }
        );
        let passed = std::process::Command::new(cargo)
            .args(&args)
            .current_dir(root)
            .status()
            .map_err(|err| format!("could not start cargo: {err}"))?
            .success();
        results.push((job, passed));
    }
    verdict(&results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata() -> Value {
        serde_json::json!({"packages": [
            {"name": "b_lib", "features": {"default": ["x"], "x": []}},
            {"name": "a_lib", "features": {"default": ["y"], "y": []}},
            {"name": "plain", "features": {}},
            {"name": "empty_default", "features": {"default": []}},
        ]})
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_crates_with_a_default_list_are_checked() {
        assert_eq!(
            crates_with_defaults(&metadata()),
            names(&["a_lib", "b_lib"])
        );
    }

    #[test]
    fn each_crate_is_its_own_invocation_built_or_run() {
        let jobs = plan(&names(&["a_lib", "b_lib"]), &[], &names(&["b_lib"])).unwrap();
        assert_eq!(
            jobs[0].cargo_args(),
            names(&["test", "-p", "a_lib", "--no-default-features"])
        );
        assert_eq!(
            jobs[1].cargo_args(),
            names(&["test", "-p", "b_lib", "--no-default-features", "--no-run"])
        );
    }

    #[test]
    fn a_failing_crate_fails_the_check_by_name() {
        let jobs = plan(&names(&["a_lib", "b_lib"]), &[], &[]).unwrap();
        let err = verdict(&[(jobs[0].clone(), false), (jobs[1].clone(), true)]).unwrap_err();
        assert!(err.contains("a_lib: `cargo test -p a_lib"), "{err}");
        assert!(!err.contains("b_lib"), "{err}");
        let ok = verdict(&[(jobs[0].clone(), true), (jobs[1].clone(), true)]).unwrap();
        assert!(ok.contains("2 crates"), "{ok}");
    }

    #[test]
    fn an_allowed_crate_may_fail_but_not_pass() {
        let allowed = [("a_lib", "owner to fix")];
        let jobs = plan(&names(&["a_lib", "b_lib"]), &allowed, &[]).unwrap();
        let ok = verdict(&[(jobs[0].clone(), false), (jobs[1].clone(), true)]).unwrap();
        assert!(ok.contains("failing as listed: a_lib"), "{ok}");
        let err = verdict(&[(jobs[0].clone(), true), (jobs[1].clone(), true)]).unwrap_err();
        assert!(
            err.contains("allow-list entry a_lib matches nothing"),
            "{err}"
        );
    }

    #[test]
    fn an_entry_or_build_only_naming_no_crate_with_defaults_is_refused() {
        let crates = names(&["a_lib"]);
        let err = plan(&crates, &[("plain", "gone")], &[]).unwrap_err();
        assert!(err.contains("allow-list entry plain names no"), "{err}");
        let err = plan(&crates, &[], &names(&["plain"])).unwrap_err();
        assert!(err.contains("--build-only plain"), "{err}");
    }

    #[test]
    fn the_arguments_parse() {
        assert_eq!(
            parse_args(&names(&["--build-only", "a,b", "--build-only", "c"])).unwrap(),
            names(&["a", "b", "c"])
        );
        assert!(parse_args(&names(&["--build-only"])).is_err());
        assert!(parse_args(&names(&["--all"])).is_err());
    }

    /// Every allow-list entry has a reason.
    #[test]
    fn every_entry_has_a_reason() {
        for (name, reason) in ALLOWED {
            assert!(!reason.trim().is_empty(), "{name} has no reason");
        }
    }

    /// The workspace as it stands: the plan reads with the real allow-list.
    #[test]
    fn the_workspace_plan_reads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let metadata = crate::server::local_metadata(&root).unwrap();
        let crates = crates_with_defaults(&metadata);
        assert!(
            crates.iter().any(|c| c == "euc_asset_pipeline"),
            "{crates:?}"
        );
        plan(&crates, ALLOWED, &[]).unwrap();
    }
}
