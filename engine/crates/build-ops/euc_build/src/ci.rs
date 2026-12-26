//! The CI graph as data: a pipeline's ordered steps, read from RON, run in order until one
//! fails, and recorded in a [`CiReport`].
//!
//! This crate does not run anything itself. [`run_pipeline`] hands each step to the caller's
//! runner (`xtask ci` execs cargo, itself, the verify binary or the packaging command), so the
//! order, the stop at the first failure, the skips and the report are the same wherever the
//! steps run. Verification is reached by exec only, never by a crate dependency (invariant 4).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use euc_reflect::settings::{SettingValue, Values};
use serde::{Deserialize, Serialize};

/// The pre-merge pipeline, relative to the engine workspace.
pub const PRE_MERGE: &str = "ci/pre-merge.ron";
/// The default pipeline's id, the one in [`PRE_MERGE`]: its run ends with a bare `ci ok`, and
/// any other pipeline's names itself (BUILD-27).
pub const PRE_MERGE_ID: &str = "ci.pre-merge";
/// The nightly pipeline: every gate at the Nightly trigger, through euc-verify.
pub const NIGHTLY: &str = "ci/nightly.ron";
/// Where `xtask ci` writes its report, relative to the engine workspace.
pub const REPORT_PATH: &str = "target/ci/report.json";

/// What one step runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CiStep {
    /// `cargo <args>` in the workspace.
    Cargo(Vec<String>),
    /// `xtask <args>`: one of the workspace's own checks.
    Xtask(Vec<String>),
    /// The verify binary, `euc-verify <args>`, by exec.
    Verify(Vec<String>),
    /// The packaging command, `xtask package <args>`, by exec.
    Package(Vec<String>),
}

impl PipelineStep {
    /// How long the step may run: its own `timeout_min`, else `settings.step_timeout_min` for a
    /// verify or package step, else no limit.
    pub fn time_limit(&self, settings: &CiSettings) -> Option<std::time::Duration> {
        self.timeout_min
            .or(matches!(self.step, CiStep::Verify(_) | CiStep::Package(_))
                .then_some(settings.step_timeout_min))
            .map(|min| std::time::Duration::from_secs(u64::from(min) * 60))
    }
}

/// A named step and when it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineStep {
    /// What the log and the report call it: `clippy`.
    pub name: String,
    pub step: CiStep,
    /// A cargo subcommand the step needs (`deny`). Without it the step is skipped and the report
    /// says why.
    #[serde(default)]
    pub requires: Option<String>,
    /// With `--affected` and `build.affected_tests` on, a cargo step runs only for the crates a
    /// change reaches, as `-p` arguments after its first argument.
    #[serde(default)]
    pub affected: bool,
    /// The step's time limit in minutes; `None` is [`CiSettings::step_timeout_min`] for verify
    /// and package steps and no limit for the rest.
    #[serde(default)]
    pub timeout_min: Option<u32>,
}

/// A pipeline: its id and its steps in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiPipeline {
    pub id: String,
    pub steps: Vec<PipelineStep>,
}

impl CiPipeline {
    pub fn from_ron(text: &str) -> Result<Self, String> {
        let pipeline: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        let mut names = BTreeSet::new();
        for step in &pipeline.steps {
            if !names.insert(step.name.as_str()) {
                return Err(format!("step {} is named twice", step.name));
            }
            if step.affected && !matches!(step.step, CiStep::Cargo(_)) {
                return Err(format!(
                    "step {}: only a cargo step can be affected",
                    step.name
                ));
            }
        }
        Ok(pipeline)
    }

    /// Reads `path` under the engine workspace.
    pub fn load(workspace: &Path, path: &str) -> Result<Self, String> {
        let text = fs::read_to_string(workspace.join(path)).map_err(|e| format!("{path}: {e}"))?;
        Self::from_ron(&text).map_err(|e| format!("{path}: {e}"))
    }
}

/// How a step ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Passed,
    Failed,
    /// Not run: a tool is missing, or no crate a change reaches has tests.
    Skipped,
    /// Not run because an earlier step failed.
    NotRun,
    /// Not run again: it passed in an earlier run at the same commit and tree (VER-47).
    Resumed,
}

/// What a runner says about one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepOutcome {
    pub status: StepStatus,
    /// Why it failed or was skipped.
    pub message: Option<String>,
    pub duration_ms: u64,
}

impl StepOutcome {
    pub fn passed(duration_ms: u64) -> Self {
        Self {
            status: StepStatus::Passed,
            message: None,
            duration_ms,
        }
    }

    pub fn failed(message: impl Into<String>, duration_ms: u64) -> Self {
        Self {
            status: StepStatus::Failed,
            message: Some(message.into()),
            duration_ms,
        }
    }

    /// A step a resumed run does not run again; `log` is its earlier run's log (VER-47).
    pub fn resumed(log: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Resumed,
            message: Some(log.into()),
            duration_ms: 0,
        }
    }

    pub fn skipped(message: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Skipped,
            message: Some(message.into()),
            duration_ms: 0,
        }
    }
}

/// One step in the report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiStepResult {
    pub name: String,
    pub status: StepStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub duration_ms: u64,
}

/// What a pipeline run did, step by step. `ok` is true when no step failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiReport {
    pub pipeline: String,
    /// The main run's debug setting, as [`debug_setting`] words it (BUILD-20): a run with debug
    /// info off can pass where a debug-on build fails, so the report says which it was.
    #[serde(default)]
    pub debug: String,
    pub steps: Vec<CiStepResult>,
    /// Checks outside the steps that this run went without, each with why, as the last line
    /// names them: `Vulkan validation layer, not installed (--allow-missing vk-validation)`
    /// (BUILD-40).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_checks: Vec<String>,
    pub ok: bool,
    /// Why this run's tests ran one at a time (`RUST_TEST_THREADS=1`), when they did, as in
    /// `validation layer 1.3.275 < 1.4.304` (RHI-40). The last line names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests_serial: Option<String>,
    /// What an `--affected` run tested, as in `18 of 121 crates since origin/main` (BUILD-51). The
    /// last line names it, so such a run is not taken for a full one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affected: Option<String>,
    /// How many of the main test step's programs ran at once, when the run was asked for more
    /// than cargo's one (`--test-jobs`, BUILD-51). The last line names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_jobs: Option<usize>,
    /// For a resumed run, where it resumed and the logs of the steps it did not run again
    /// ([`crate::resume::resumed_note`], VER-47).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed: Option<String>,
}

/// The crates whose behaviour depends on debug info or the binary's layout, which ci also tests
/// with the profiles' own debug setting in a target directory of their own (BUILD-20).
pub const DEBUG_SENSITIVE_CRATES: [&str; 5] = [
    "euc_package",
    "euc_diagnostics",
    "euc_platform",
    "euc_telemetry",
    "euc_anticheat_integrity",
];

/// The environment variables that set the dev and test profiles' debug info.
pub const DEBUG_VARS: [&str; 2] = ["CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG"];

/// The report header's debug line, from the values of [`DEBUG_VARS`] in the run's environment:
/// `debug: CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`, with `unset` for one not set,
/// or `debug: profile defaults` when neither is.
pub fn debug_setting(dev: Option<&str>, test: Option<&str>) -> String {
    if dev.is_none() && test.is_none() {
        return "debug: profile defaults".to_string();
    }
    let [dev_var, test_var] = DEBUG_VARS;
    format!(
        "debug: {dev_var}={} {test_var}={}",
        dev.unwrap_or("unset"),
        test.unwrap_or("unset")
    )
}

impl CiReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The step that failed, if one did.
    pub fn failed_step(&self) -> Option<&CiStepResult> {
        self.steps.iter().find(|s| s.status == StepStatus::Failed)
    }

    /// The run's last line when nothing failed: `ci ok`, naming every skipped step and why, as
    /// in `ci ok (skipped: cargo deny, not installed)` (BUILD-19), and the pipeline when it is
    /// not the default ([`PRE_MERGE_ID`]), as in `ci ok (pipeline ci.nightly)` or
    /// `ci ok (pipeline ci.nightly; skipped: ...)` (BUILD-27). The default pipeline's line with
    /// nothing skipped is exactly `ci ok`. Skipped checks outside the steps
    /// ([`CiReport::skipped_checks`], BUILD-40) come after the steps.
    /// A run whose tests ran one at a time says why after a resume note, as in
    /// `ci ok (tests serial: validation layer 1.3.275 < 1.4.304)` (RHI-40).
    pub fn ok_line(&self) -> String {
        let skipped: Vec<String> = self
            .steps
            .iter()
            .filter(|s| s.status == StepStatus::Skipped)
            .map(|s| match &s.message {
                Some(why) => format!("{}, {why}", s.name),
                None => s.name.clone(),
            })
            .chain(self.skipped_checks.iter().cloned())
            .collect();
        let mut notes = Vec::new();
        if self.pipeline != PRE_MERGE_ID {
            notes.push(format!("pipeline {}", self.pipeline));
        }
        if let Some(resumed) = &self.resumed {
            notes.push(resumed.clone());
        }
        if let Some(tested) = &self.affected {
            notes.push(format!("tested {tested}"));
        }
        if let Some(why) = &self.tests_serial {
            notes.push(format!("tests serial: {why}"));
        }
        if let Some(jobs) = self.test_jobs {
            notes.push(format!("test programs at once: {jobs}"));
        }
        if !skipped.is_empty() {
            notes.push(format!("skipped: {}", skipped.join("; ")));
        }
        if notes.is_empty() {
            "ci ok".to_string()
        } else {
            format!("ci ok ({})", notes.join("; "))
        }
    }
}

/// The cargo-deny version `CONTRIBUTING.md` installs and `.github/workflows/engine.yml` pins.
pub const RECOMMENDED_DENY: &str = "0.20.2";

/// The cargo-vet version `CONTRIBUTING.md` installs and `.github/workflows/engine.yml` pins
/// (BUILD-48). Pinned, not only a floor: a cargo-vet with a newer store version refuses the store.
pub const RECOMMENDED_VET: &str = "0.10.5";

/// The command that installs a step's `requires` tool: cargo-deny at `RECOMMENDED_DENY`,
/// cargo-vet at `RECOMMENDED_VET`, any other tool at its latest.
pub fn install_hint(tool: &str) -> String {
    match tool {
        "deny" => format!("cargo install cargo-deny --locked --version {RECOMMENDED_DENY}"),
        "vet" => format!("cargo install cargo-vet --locked --version {RECOMMENDED_VET}"),
        _ => format!("cargo install cargo-{tool} --locked"),
    }
}

/// The oldest version of a step's `requires` tool that counts as installed: cargo-deny 0.20, the
/// schema `deny.toml` is written against (BUILD-19), and cargo-vet 0.10.5 (BUILD-48). Other tools
/// have no floor.
pub fn tool_floor(tool: &str) -> Option<(u32, u32, u32)> {
    match tool {
        "deny" => Some((0, 20, 0)),
        "vet" => Some((0, 10, 5)),
        _ => None,
    }
}

/// Whether `cargo <tool> --version` printed a version the step can use: `None` when it is, else
/// why not (`not installed`, or `0.18.9, older than 0.20.0`). `output` is `None` when the
/// command did not run or failed.
pub fn tool_missing(tool: &str, output: Option<&str>) -> Option<String> {
    let Some(output) = output else {
        return Some("not installed".to_string());
    };
    let floor = tool_floor(tool)?;
    let version = output
        .split_whitespace()
        .find_map(|word| parse_version(word.trim_start_matches('v')));
    match version {
        Some(v) if v >= floor => None,
        Some((a, b, c)) => Some(format!(
            "{a}.{b}.{c}, older than {}.{}.{}",
            floor.0, floor.1, floor.2
        )),
        None => Some(format!("its version is unreadable: {}", output.trim())),
    }
}

fn parse_version(word: &str) -> Option<(u32, u32, u32)> {
    let mut parts = word.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts
        .next()
        .map(|p| p.split(|c: char| !c.is_ascii_digit()).next().unwrap_or(""))
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

/// Runs the steps in order with `run`, stopping at the first that fails; the steps after it are
/// recorded as not run.
pub fn run_pipeline(
    pipeline: &CiPipeline,
    run: &mut dyn FnMut(&PipelineStep) -> StepOutcome,
) -> CiReport {
    let mut steps = Vec::with_capacity(pipeline.steps.len());
    let mut ok = true;
    for step in &pipeline.steps {
        if !ok {
            steps.push(CiStepResult {
                name: step.name.clone(),
                status: StepStatus::NotRun,
                message: None,
                duration_ms: 0,
            });
            continue;
        }
        let outcome = run(step);
        ok = outcome.status != StepStatus::Failed;
        steps.push(CiStepResult {
            name: step.name.clone(),
            status: outcome.status,
            message: outcome.message,
            duration_ms: outcome.duration_ms,
        });
    }
    CiReport {
        pipeline: pipeline.id.clone(),
        debug: String::new(),
        steps,
        skipped_checks: Vec::new(),
        ok,
        tests_serial: None,
        affected: None,
        test_jobs: None,
        resumed: None,
    }
}

/// The CI settings from the project's build-system values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CiSettings {
    /// `build.affected_tests`: `--affected` tests only the crates a change reaches.
    pub affected_tests: bool,
    /// `build.pre_merge_timeout_min`: the longest a verify or package step may run.
    pub step_timeout_min: u32,
}

impl Default for CiSettings {
    fn default() -> Self {
        Self {
            affected_tests: true,
            step_timeout_min: 15,
        }
    }
}

impl CiSettings {
    /// The project's saved build-system values, relative to the project root.
    pub const CONFIG_PATH: &'static str = "config/build-system.ron";

    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        if let Some(SettingValue::Bool(on)) = values.get("build.affected_tests") {
            out.affected_tests = *on;
        }
        if let Some(min) = values
            .get("build.pre_merge_timeout_min")
            .and_then(SettingValue::as_f64)
            .filter(|v| v.is_finite())
        {
            out.step_timeout_min = min.clamp(1.0, 240.0) as u32;
        }
        out
    }

    /// Reads [`Self::CONFIG_PATH`] under the project root; the defaults when it is missing or
    /// does not read.
    pub fn load(project: &Path) -> Self {
        fs::read_to_string(project.join(Self::CONFIG_PATH))
            .ok()
            .and_then(|text| Values::from_ron(&text).ok())
            .map(|values| Self::from_values(&values))
            .unwrap_or_default()
    }
}

/// A workspace member for the affected-crate selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    /// Its folder relative to the repository root: `engine/crates/core/euc_math`.
    pub dir: String,
    /// Other members its normal and build dependencies name.
    pub deps: Vec<String>,
    /// Other members only its tests, examples and benches depend on.
    pub dev_deps: Vec<String>,
}

/// Minutes a verify step gets on top of its gates' `timeout_s`: the build before the first gate
/// and the report after the last (VER-48).
pub const GATE_STEP_MARGIN_MIN: u32 = 30;

/// One gate as a pipeline's time limits see it: read from the project's `verify/gates/*.ron`,
/// every other field left to euc_verify, which owns the format.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct GateTime {
    pub id: String,
    /// Trigger names as the gate file spells them: `Nightly`, `PreMerge`.
    pub triggers: Vec<String>,
    pub timeout_s: u64,
}

#[derive(Deserialize)]
struct GateTimeRaw {
    id: String,
    triggers: Vec<TriggerName>,
    timeout_s: u64,
}

#[derive(Deserialize, Debug)]
enum TriggerName {
    SelfCheck,
    PreMerge,
    MergeQueue,
    Nightly,
    Weekly,
    Release,
}

impl GateTime {
    /// Every gate in `project/verify/gates/*.ron`, in file then list order.
    pub fn load(project: &Path) -> Result<Vec<Self>, String> {
        let dir = project.join("verify/gates");
        let mut files: Vec<_> = fs::read_dir(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "ron"))
            .collect();
        files.sort();
        let mut gates = Vec::new();
        for file in files {
            let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let raw: Vec<GateTimeRaw> =
                ron::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
            gates.extend(raw.into_iter().map(|g| GateTime {
                id: g.id,
                triggers: g.triggers.iter().map(|t| format!("{t:?}")).collect(),
                timeout_s: g.timeout_s,
            }));
        }
        Ok(gates)
    }
}

/// The gate file's name for a `--trigger` value: `nightly` is `Nightly`.
fn trigger_name(arg: &str) -> Option<&'static str> {
    Some(match arg {
        "self-check" => "SelfCheck",
        "pre-merge" => "PreMerge",
        "merge-queue" => "MergeQueue",
        "nightly" => "Nightly",
        "weekly" => "Weekly",
        "release" => "Release",
        _ => return None,
    })
}

/// Problems with a pipeline's verify-step time limits (VER-48): a `run --all` or `run --only`
/// step runs its gates one after another, so its limit must be at least the sum of their
/// `timeout_s` plus [`GATE_STEP_MARGIN_MIN`], or a long gate cuts off the gates after it. A
/// step that selects by change has no fixed gate set and is not checked. A gate named in
/// `--only` or `--except` that no gate file has is a problem too.
pub fn step_limit_problems(
    pipeline: &CiPipeline,
    gates: &[GateTime],
    settings: &CiSettings,
) -> Vec<String> {
    let mut problems = Vec::new();
    for step in &pipeline.steps {
        let CiStep::Verify(args) = &step.step else {
            continue;
        };
        if args.first().map(String::as_str) != Some("run") {
            continue;
        }
        let mut trigger = "self-check";
        let (mut all, mut only, mut except) = (false, Vec::new(), Vec::new());
        let mut it = args.iter().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--trigger" => trigger = it.next().map_or("", String::as_str),
                "--only" => only.extend(it.next()),
                "--except" => except.extend(it.next()),
                "--all" => all = true,
                _ => {}
            }
        }
        if !all && only.is_empty() {
            continue;
        }
        let Some(trigger) = trigger_name(trigger) else {
            problems.push(format!("{}: unknown trigger {trigger}", pipeline.id));
            continue;
        };
        for id in only.iter().chain(&except) {
            if !gates.iter().any(|g| &g.id == *id) {
                problems.push(format!(
                    "{} step {:?}: no gate {id}",
                    pipeline.id, step.name
                ));
            }
        }
        let total_s: u64 = gates
            .iter()
            .filter(|g| g.triggers.iter().any(|t| t == trigger))
            .filter(|g| (only.is_empty() || only.contains(&&g.id)) && !except.contains(&&g.id))
            .map(|g| g.timeout_s)
            .sum();
        let need_min = total_s.div_ceil(60) + u64::from(GATE_STEP_MARGIN_MIN);
        let limit_min = step
            .time_limit(settings)
            .map_or(u64::MAX, |limit| limit.as_secs() / 60);
        if limit_min < need_min {
            problems.push(format!(
                "{} step {:?}: timeout_min {limit_min} is below its gates' timeout_s \
                 ({} min) plus {GATE_STEP_MARGIN_MIN} min; raise it, or give a long gate a \
                 step of its own with --only and leave it out here with --except",
                pipeline.id,
                step.name,
                total_s.div_ceil(60)
            ));
        }
    }
    problems
}

/// The members whose folders hold `path`, which is relative to the repository root. A member may
/// lie inside another, as a fixture crate does, and the outer one's tests use it.
pub fn owners_of<'a>(members: &'a [Member], path: &str) -> impl Iterator<Item = &'a Member> {
    members
        .iter()
        .filter(move |m| path.starts_with(&format!("{}/", m.dir.trim_end_matches('/'))))
}

/// The members whose tests a change to the members `changed` reaches: those, every member built
/// on one of them (a normal or build dependency, directly or not), and every member whose tests
/// use one of those (a dev-dependency). A dev-dependency goes no further: what is built on a
/// crate does not see what that crate's tests use (BUILD-51).
pub fn affected_crates(members: &[Member], changed: &BTreeSet<String>) -> BTreeSet<String> {
    let mut built_on: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for member in members {
        for dep in &member.deps {
            built_on.entry(dep).or_default().push(&member.name);
        }
    }
    let mut hit = changed.clone();
    let mut stack: Vec<String> = hit.iter().cloned().collect();
    while let Some(name) = stack.pop() {
        for user in built_on.get(name.as_str()).into_iter().flatten() {
            if hit.insert(user.to_string()) {
                stack.push(user.to_string());
            }
        }
    }
    let testers: Vec<String> = members
        .iter()
        .filter(|m| m.dev_deps.iter().any(|dep| hit.contains(dep)))
        .map(|m| m.name.clone())
        .collect();
    hit.extend(testers);
    hit
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_debug_line_names_the_main_runs_setting() {
        assert_eq!(debug_setting(None, None), "debug: profile defaults");
        assert_eq!(
            debug_setting(Some("0"), Some("0")),
            "debug: CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0"
        );
        assert_eq!(
            debug_setting(Some("line-tables-only"), None),
            "debug: CARGO_PROFILE_DEV_DEBUG=line-tables-only CARGO_PROFILE_TEST_DEBUG=unset"
        );
    }

    #[test]
    fn the_debug_sensitive_crates_are_the_build_specs() {
        assert_eq!(
            DEBUG_SENSITIVE_CRATES,
            [
                "euc_package",
                "euc_diagnostics",
                "euc_platform",
                "euc_telemetry",
                "euc_anticheat_integrity"
            ]
        );
    }

    use super::*;

    #[test]
    fn cargo_deny_below_0_20_counts_as_missing() {
        assert_eq!(tool_missing("deny", Some("cargo-deny 0.20.2\n")), None);
        assert_eq!(tool_missing("deny", Some("cargo-deny 1.0.0")), None);
        assert_eq!(
            tool_missing("deny", Some("cargo-deny 0.18.9")).as_deref(),
            Some("0.18.9, older than 0.20.0")
        );
        assert_eq!(tool_missing("deny", None).as_deref(), Some("not installed"));
        assert!(tool_missing("deny", Some("cargo-deny")).is_some());
        // A tool with no floor only has to run.
        assert_eq!(tool_missing("fuzz", Some("cargo-fuzz 0.1.0")), None);
        assert_eq!(install_hint("fuzz"), "cargo install cargo-fuzz --locked");
        // The recommended version clears the floor, and the hint installs it.
        assert_eq!(
            tool_missing("deny", Some(&format!("cargo-deny {RECOMMENDED_DENY}"))),
            None
        );
        assert_eq!(
            install_hint("deny"),
            "cargo install cargo-deny --locked --version 0.20.2"
        );
        // cargo-vet has a floor too (BUILD-48).
        assert_eq!(
            tool_missing("vet", Some(&format!("cargo-vet {RECOMMENDED_VET}"))),
            None
        );
        assert_eq!(
            tool_missing("vet", Some("cargo-vet 0.10.4")).as_deref(),
            Some("0.10.4, older than 0.10.5")
        );
        assert_eq!(
            install_hint("vet"),
            "cargo install cargo-vet --locked --version 0.10.5"
        );
    }

    #[test]
    fn the_ok_line_names_every_skipped_step() {
        let pipeline = CiPipeline {
            id: PRE_MERGE_ID.into(),
            steps: vec![step("fmt"), step("cargo deny"), step("miri")],
        };
        let report = run_pipeline(&pipeline, &mut |s| match s.name.as_str() {
            "cargo deny" => StepOutcome::skipped("not installed"),
            "miri" => StepOutcome::skipped("Miri is not installed"),
            _ => StepOutcome::passed(1),
        });
        assert!(report.ok);
        assert_eq!(
            report.ok_line(),
            "ci ok (skipped: cargo deny, not installed; miri, Miri is not installed)"
        );
        let mut report = run_pipeline(&pipeline, &mut |_| StepOutcome::passed(1));
        assert_eq!(report.ok_line(), "ci ok");
        // BUILD-40: a check outside the steps that was let go is named too.
        report
            .skipped_checks
            .push("Vulkan validation layer, not installed (--allow-missing vk-validation)".into());
        assert_eq!(
            report.ok_line(),
            "ci ok (skipped: Vulkan validation layer, not installed (--allow-missing vk-validation))"
        );
        // VER-47: a resumed run says so; the steps it did not run again are not "skipped".
        let mut report = run_pipeline(&pipeline, &mut |s| match s.name.as_str() {
            "fmt" => StepOutcome::resumed("target/ci/logs/1/00-fmt.log"),
            _ => StepOutcome::passed(1),
        });
        assert!(report.ok);
        assert_eq!(report.steps[0].status, StepStatus::Resumed);
        report.resumed = Some("resumed at abc: 1 steps".into());
        assert_eq!(report.ok_line(), "ci ok (resumed at abc: 1 steps)");
        // RHI-40: a run whose tests ran one at a time names it, after the resume note.
        report.tests_serial = Some("validation layer 1.3.275 < 1.4.304".into());
        assert_eq!(
            report.ok_line(),
            "ci ok (resumed at abc: 1 steps; tests serial: validation layer 1.3.275 < 1.4.304)"
        );
        report.resumed = None;
        assert_eq!(
            report.ok_line(),
            "ci ok (tests serial: validation layer 1.3.275 < 1.4.304)"
        );
        let json = report.to_json();
        assert!(json.contains("\"tests_serial\""), "{json}");
        let back: CiReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back.tests_serial, report.tests_serial);
        // BUILD-51: so does a run that was asked to run several test programs at once.
        report.test_jobs = Some(4);
        assert_eq!(
            report.ok_line(),
            "ci ok (tests serial: validation layer 1.3.275 < 1.4.304; test programs at once: 4)"
        );
        // An affected run is never plain `ci ok`.
        (report.tests_serial, report.test_jobs) = (None, None);
        report.affected = Some("18 of 121 crates since origin/main".into());
        assert_eq!(
            report.ok_line(),
            "ci ok (tested 18 of 121 crates since origin/main)"
        );
    }

    #[test]
    fn a_non_default_pipeline_run_ends_with_its_id() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        // The default is told apart by id, and the default file carries it.
        let pre_merge = CiPipeline::load(&workspace, PRE_MERGE).unwrap();
        assert_eq!(pre_merge.id, PRE_MERGE_ID);
        let report = run_pipeline(&pre_merge, &mut |_| StepOutcome::passed(1));
        assert_eq!(report.ok_line(), "ci ok");

        let nightly = CiPipeline::load(&workspace, NIGHTLY).unwrap();
        let report = run_pipeline(&nightly, &mut |_| StepOutcome::passed(1));
        assert!(report.ok);
        assert_eq!(report.ok_line(), "ci ok (pipeline ci.nightly)");

        // Both notices in one parenthesis: the pipeline first, then every skipped step.
        let pipeline = CiPipeline {
            id: "ci.custom".into(),
            steps: vec![step("fmt"), step("cargo deny"), step("web smoke")],
        };
        let report = run_pipeline(&pipeline, &mut |s| match s.name.as_str() {
            "cargo deny" => StepOutcome::skipped("not installed"),
            "web smoke" => StepOutcome::skipped("no Chromium"),
            _ => StepOutcome::passed(1),
        });
        assert_eq!(
            report.ok_line(),
            "ci ok (pipeline ci.custom; skipped: cargo deny, not installed; web smoke, no Chromium)"
        );
    }

    fn step(name: &str) -> PipelineStep {
        PipelineStep {
            name: name.into(),
            step: CiStep::Cargo(vec![name.into()]),
            requires: None,
            affected: false,
            timeout_min: None,
        }
    }

    #[test]
    fn a_failing_step_stops_the_run_and_is_recorded() {
        let pipeline = CiPipeline::from_ron(
            r#"(id: "fixture", steps: [
                (name: "fmt", step: Cargo(["fmt"])),
                (name: "deny", step: Cargo(["deny", "check"]), requires: Some("deny")),
                (name: "clippy", step: Cargo(["clippy"])),
                (name: "test", step: Cargo(["test"]), affected: true),
                (name: "layers", step: Xtask(["check-deps"])),
            ])"#,
        )
        .unwrap();
        let mut ran = Vec::new();
        let report = run_pipeline(&pipeline, &mut |s| {
            ran.push(s.name.clone());
            match s.name.as_str() {
                "deny" => StepOutcome::skipped("cargo-deny is not installed"),
                "clippy" => StepOutcome::failed("2 warnings", 40),
                _ => StepOutcome::passed(10),
            }
        });
        assert_eq!(
            ran,
            ["fmt", "deny", "clippy"],
            "nothing runs after the failure"
        );
        assert!(!report.ok);
        let statuses: Vec<StepStatus> = report.steps.iter().map(|s| s.status).collect();
        assert_eq!(
            statuses,
            [
                StepStatus::Passed,
                StepStatus::Skipped,
                StepStatus::Failed,
                StepStatus::NotRun,
                StepStatus::NotRun
            ]
        );
        let failed = report.failed_step().unwrap();
        assert_eq!(failed.name, "clippy");
        assert_eq!(failed.message.as_deref(), Some("2 warnings"));
        let json: CiReport = serde_json::from_str(&report.to_json()).unwrap();
        assert_eq!(json, report);
    }

    #[test]
    fn a_pipeline_with_a_package_step_packs_after_its_checks() {
        // A game repository's pipeline: test, then a sideload pack of the game with a dev key.
        let pipeline = CiPipeline::from_ron(
            r#"(id: "game.release", steps: [
                (name: "test", step: Cargo(["test"])),
                (name: "sideload", step: Package(["--game", "my_game", "--out", "target/pkg",
                    "--key", "../keys/dev.key", "--store", "sideload"])),
            ])"#,
        )
        .unwrap();
        let package = &pipeline.steps[1];
        assert_eq!(
            package.step,
            CiStep::Package(
                [
                    "--game",
                    "my_game",
                    "--out",
                    "target/pkg",
                    "--key",
                    "../keys/dev.key",
                    "--store",
                    "sideload"
                ]
                .map(String::from)
                .to_vec()
            )
        );
        let settings = CiSettings::default();
        assert_eq!(
            package.time_limit(&settings),
            Some(std::time::Duration::from_secs(15 * 60)),
            "a package step gets build.pre_merge_timeout_min"
        );
        assert_eq!(pipeline.steps[0].time_limit(&settings), None);
        let mut ran = Vec::new();
        let report = run_pipeline(&pipeline, &mut |s| {
            ran.push(s.name.clone());
            match s.name.as_str() {
                "test" => StepOutcome::failed("1 test failed", 5),
                _ => StepOutcome::passed(5),
            }
        });
        assert_eq!(ran, ["test"], "a failed test never packs");
        assert_eq!(report.failed_step().unwrap().name, "test");
    }

    #[test]
    fn a_clean_run_is_ok() {
        let pipeline = CiPipeline {
            id: "p".into(),
            steps: vec![step("a"), step("b")],
        };
        let report = run_pipeline(&pipeline, &mut |_| StepOutcome::passed(1));
        assert!(report.ok && report.failed_step().is_none());
    }

    #[test]
    fn bad_pipelines_are_refused() {
        let twice =
            r#"(id: "p", steps: [(name: "a", step: Cargo([])), (name: "a", step: Cargo([]))])"#;
        assert!(CiPipeline::from_ron(twice).unwrap_err().contains("twice"));
        let verify = r#"(id: "p", steps: [(name: "v", step: Verify([]), affected: true)])"#;
        assert!(CiPipeline::from_ron(verify).is_err());
    }

    #[test]
    fn the_nightly_pipeline_runs_every_nightly_gate_the_starter_check_and_the_web_steps() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let pipeline = CiPipeline::load(&workspace, NIGHTLY).unwrap();
        assert_eq!(pipeline.steps.len(), 8);
        assert_eq!(
            pipeline.steps[0].step,
            CiStep::Verify(
                [
                    "run",
                    "--trigger",
                    "nightly",
                    "--all",
                    "--except",
                    "gate.fuzz",
                    "--except",
                    "gate.mutation",
                    "--except",
                    "gate.cargo_fuzz"
                ]
                .map(String::from)
                .to_vec()
            )
        );
        // The long gates in steps and limits of their own (VER-48).
        for (i, gate, limit) in [
            (1, "gate.fuzz", 210),
            (2, "gate.mutation", 240),
            (3, "gate.cargo_fuzz", 90),
        ] {
            assert_eq!(
                pipeline.steps[i].step,
                CiStep::Verify(
                    ["run", "--trigger", "nightly", "--only", gate]
                        .map(String::from)
                        .to_vec()
                )
            );
            assert_eq!(pipeline.steps[i].timeout_min, Some(limit));
        }
        // Every step's limit covers its gates (the check `xtask check-plan` runs).
        let gates = GateTime::load(&workspace.join("..")).unwrap();
        assert_eq!(
            step_limit_problems(&pipeline, &gates, &CiSettings::default()),
            Vec::<String>::new()
        );
        // The networked scene compared across two builds (VER-14).
        assert_eq!(
            pipeline.steps[4].step,
            CiStep::Xtask(vec!["determinism-net".to_string()])
        );
        assert_eq!(pipeline.steps[4].timeout_min, Some(30));
        // Each starter against this engine commit, skipped when it cannot be fetched (MCP-21).
        assert_eq!(
            pipeline.steps[5].step,
            CiStep::Xtask(
                ["starter-check", "2d_top_down", "--skip-offline"]
                    .map(String::from)
                    .to_vec()
            )
        );
        // The 3D fixture on WebGPU in headless Chromium (VER-32).
        assert_eq!(
            pipeline.steps[6].step,
            CiStep::Xtask(vec!["web-3d".to_string()])
        );
        assert_eq!(pipeline.steps[6].timeout_min, Some(20));
        // A browser client beside native clients in the UDP net soak (VER-34).
        assert_eq!(pipeline.steps[7].name, "net soak web");
        assert_eq!(
            pipeline.steps[7].step,
            CiStep::Xtask(
                [
                    "soak",
                    "net",
                    "--transport",
                    "udp",
                    "--clients",
                    "3",
                    "--web-clients",
                    "1",
                    "--minutes",
                    "3",
                    "--seed",
                    "1"
                ]
                .map(String::from)
                .to_vec()
            )
        );
        assert_eq!(pipeline.steps[7].timeout_min, Some(30));
    }

    fn gate(id: &str, triggers: &[&str], timeout_s: u64) -> GateTime {
        GateTime {
            id: id.into(),
            triggers: triggers.iter().map(|t| t.to_string()).collect(),
            timeout_s,
        }
    }

    #[test]
    fn a_step_whose_limit_is_below_its_gates_sum_is_a_problem() {
        let gates = [
            gate("gate.unit", &["PreMerge", "Nightly"], 3600),
            gate("gate.fuzz", &["Nightly"], 10800),
            gate("gate.fmt", &["PreMerge"], 300),
        ];
        let pipeline =
            |steps: &str| CiPipeline::from_ron(&format!("(id: \"p\", steps: [{steps}])")).unwrap();
        let settings = CiSettings::default();
        // Both nightly gates in one step: 60 + 180 + 30 minutes are needed.
        let one = pipeline(
            r#"(name: "g", step: Verify(["run", "--trigger", "nightly", "--all"]), timeout_min: Some(269))"#,
        );
        let problems = step_limit_problems(&one, &gates, &settings);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("timeout_min 269") && problems[0].contains("(240 min)"));
        let enough = pipeline(
            r#"(name: "g", step: Verify(["run", "--trigger", "nightly", "--all"]), timeout_min: Some(270))"#,
        );
        assert!(step_limit_problems(&enough, &gates, &settings).is_empty());
        // Split: the rest needs 90, the long gate 210; a verify step with no limit of its
        // own gets build.pre_merge_timeout_min (15) and fails.
        let split = pipeline(
            r#"(name: "rest", step: Verify(["run", "--trigger", "nightly", "--all", "--except", "gate.fuzz"]), timeout_min: Some(90)),
               (name: "fuzz", step: Verify(["run", "--trigger", "nightly", "--only", "gate.fuzz"]), timeout_min: Some(210)),
               (name: "short", step: Verify(["run", "--trigger", "nightly", "--only", "gate.unit"]))"#,
        );
        let problems = step_limit_problems(&split, &gates, &settings);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("\"short\""));
        // An unknown gate is named; a step that selects by change is not checked.
        let unknown = pipeline(
            r#"(name: "x", step: Verify(["run", "--trigger", "nightly", "--all", "--except", "gate.nope"]), timeout_min: Some(999)),
               (name: "by change", step: Verify(["run", "--trigger", "pre-merge"]))"#,
        );
        let problems = step_limit_problems(&unknown, &gates, &settings);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("no gate gate.nope"));
    }

    #[test]
    fn the_pre_merge_pipeline_reads() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let pipeline = CiPipeline::load(&workspace, PRE_MERGE).unwrap();
        let names: Vec<&str> = pipeline.steps.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "lockfile",
                "format",
                "clippy",
                "clippy 2d client",
                "clippy 2d client wasm32",
                "clippy browser net client wasm32",
                "clippy 3d net client wasm32",
                "clippy client gameplay-vfx",
                "clippy no opus",
                "clippy online dev auth",
                "clippy telemetry net",
                "clippy telemetry debuginfo",
                "clippy diagnostics tracy",
                "clippy ui materials",
                "clippy ui mono-font",
                "clippy 2d client mono-font",
                "clippy iso png",
                "clippy gameplay world saves",
                "build the session child",
                "test",
                "test in-house physics step",
                "foliage forest_dense gate",
                "test with debug info",
                "clippy memory without leak sampling",
                "test transport without tools",
                "test 2d client",
                "test client gameplay-vfx",
                "test no mesh cook",
                "test no mesh cook with opus",
                "test mesh cook without opus",
                "test without default features",
                "test online dev auth",
                "test telemetry net",
                "test telemetry debuginfo",
                "test diagnostics tracy",
                "test ui materials",
                "test ui mono-font",
                "test 2d client panel sample",
                "test iso png",
                "test gameplay world saves",
                "test cell arenas web memory",
                "web storage",
                "determinism",
                "miri",
                "loom",
                "layer check",
                "server check",
                "det math check",
                "code pin check",
                "test-hooks check",
                "feature-gated tests check",
                "proto check",
                "settings check",
                "build plan check",
                "provenance check",
                "rustdoc",
                "fuzz clippy",
                "budgets check",
                "browser smoke",
                "browser smoke package",
                "browser net smoke",
                "clippy browser crates wasm32",
                "wasm tests",
                "cargo deny",
                "supply chain check",
                "cargo vet"
            ]
        );
        assert!(pipeline.steps.iter().any(|s| s.affected));
        // BUILD-20: the debug-info step runs xtask's, after the main tests.
        let debug = pipeline
            .steps
            .iter()
            .find(|s| s.name == "test with debug info")
            .unwrap();
        assert_eq!(debug.step, CiStep::Xtask(vec!["debug-test".to_string()]));
        // VER-70: the fixture's web release is played too, with a limit.
        let package = pipeline
            .steps
            .iter()
            .find(|s| s.name == "browser smoke package")
            .unwrap();
        let args = ["web", "--smoke", "--package"].map(String::from);
        assert_eq!(package.step, CiStep::Xtask(args.to_vec()));
        assert_eq!(package.timeout_min, Some(15));
    }

    #[test]
    fn the_report_carries_the_debug_line() {
        let pipeline =
            CiPipeline::from_ron(r#"(id: "p", steps: [(name: "a", step: Cargo([]))])"#).unwrap();
        let mut report = run_pipeline(&pipeline, &mut |_| StepOutcome::passed(1));
        report.debug = debug_setting(Some("0"), Some("0"));
        let json = report.to_json();
        assert!(
            json.contains(
                r#""debug": "debug: CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0""#
            ),
            "{json}"
        );
        // An older report without the line still reads.
        let old: CiReport =
            serde_json::from_str(r#"{"pipeline": "p", "steps": [], "ok": true}"#).unwrap();
        assert_eq!(old.debug, "");
    }

    fn member(name: &str, deps: &[&str], dev_deps: &[&str]) -> Member {
        let strings = |names: &[&str]| names.iter().map(|d| d.to_string()).collect();
        Member {
            name: name.into(),
            dir: format!("engine/crates/{name}"),
            deps: strings(deps),
            dev_deps: strings(dev_deps),
        }
    }

    #[test]
    fn a_path_belongs_to_every_member_whose_folder_holds_it() {
        let members = [
            member("euc_math", &[], &[]),
            member("euc_math_extra", &[], &[]),
            member("euc_math/fixtures/plugin", &[], &[]),
        ];
        let owners =
            |path| -> Vec<&str> { owners_of(&members, path).map(|m| m.name.as_str()).collect() };
        assert_eq!(owners("engine/crates/euc_math/src/lib.rs"), ["euc_math"]);
        assert_eq!(
            owners("engine/crates/euc_math_extra/src/lib.rs"),
            ["euc_math_extra"]
        );
        assert_eq!(
            owners("engine/crates/euc_math/fixtures/plugin/src/lib.rs"),
            ["euc_math", "euc_math/fixtures/plugin"]
        );
        assert!(owners("engine/Cargo.toml").is_empty());
    }

    #[test]
    fn affected_follows_what_is_built_on_a_crate_then_the_tests_that_use_it() {
        // The harness tests with the UI, as euc_verify_harness does with much of the engine.
        let members = [
            member("math", &[], &["harness"]),
            member("ecs", &["math"], &["harness"]),
            member("ui", &["ecs"], &[]),
            member("audio", &[], &["harness"]),
            member("harness", &[], &["ui"]),
        ];
        let set =
            |names: &[&str]| -> BTreeSet<String> { names.iter().map(|n| n.to_string()).collect() };
        let affected = |names: &[&str]| affected_crates(&members, &set(names));
        assert_eq!(affected(&["math"]), set(&["math", "ecs", "ui", "harness"]));
        // The harness's own tests use the UI, but the harness others link does not change.
        assert_eq!(affected(&["ui"]), set(&["ui", "harness"]));
        assert_eq!(
            affected(&["harness"]),
            set(&["harness", "math", "ecs", "audio"])
        );
        assert_eq!(affected(&[]), set(&[]));
    }

    #[test]
    fn settings_read() {
        let values = Values::from_ron(
            r#"{ "build.affected_tests": false, "build.pre_merge_timeout_min": 999 }"#,
        )
        .unwrap();
        assert_eq!(
            CiSettings::from_values(&values),
            CiSettings {
                affected_tests: false,
                step_timeout_min: 240
            }
        );
        assert_eq!(
            CiSettings::from_values(&Values::new()),
            CiSettings::default()
        );
    }
}
