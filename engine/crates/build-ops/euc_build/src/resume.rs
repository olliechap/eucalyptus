//! Resuming `xtask ci` from a step (VER-47).
//!
//! A full run takes about two hours in a cloud container, and a container restart kills it
//! partway. Each run on a clean tree records the steps that pass in a [`StageRecord`], stamped
//! with HEAD and the tree ([`CiStamp`]), and with each step's log. A later run with
//! `--resume` (from the first step not passed) or `--resume-from-stage <name>` skips the steps
//! already passed at the same stamp and runs the rest in the pipeline's order. Nothing resumes
//! at another HEAD, another tree, a dirty tree, another pipeline or other options. A resumed
//! run's last line says so and names the logs of the steps it did not run again
//! ([`crate::CiReport::ok_line`]). Whether a resumed run meets the merge rule is a person's call.

use serde::{Deserialize, Serialize};

use crate::ci::CiPipeline;

/// Where `xtask ci` records the steps that passed, relative to the engine workspace.
pub const STAGES_PATH: &str = "target/ci/stages.json";
/// Where `xtask ci` keeps each step's log, `<run>/<n>-<step>.log`, relative to the workspace.
pub const LOGS_DIR: &str = "target/ci/logs";

/// What a run checked: a commit, its tree, and a working tree with nothing changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiStamp {
    pub head: String,
    pub tree: String,
}

impl CiStamp {
    /// The stamp of a run at `head` and `tree`. A working tree whose `git status --porcelain`
    /// is not empty has none: what it checked is not a commit.
    pub fn new(head: &str, tree: &str, porcelain: &str) -> Result<Self, String> {
        if !porcelain.trim().is_empty() {
            return Err(format!(
                "the working tree has changes ({} paths), so the run is not stamped",
                porcelain.lines().filter(|l| !l.trim().is_empty()).count()
            ));
        }
        let (head, tree) = (head.trim(), tree.trim());
        if head.is_empty() || tree.is_empty() {
            return Err("git did not name HEAD and its tree".into());
        }
        Ok(Self {
            head: head.to_string(),
            tree: tree.to_string(),
        })
    }

    fn short(&self) -> &str {
        &self.head[..self.head.len().min(12)]
    }
}

/// A step that passed at the record's stamp, and its log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassedStage {
    pub name: String,
    pub log: String,
    pub duration_ms: u64,
}

/// The steps that passed at one stamp, across the runs there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageRecord {
    pub pipeline: String,
    pub stamp: CiStamp,
    /// What else changes what a step checks: `--affected` and its base, the allowed missing
    /// tools. A resume with other options is refused.
    pub options: String,
    pub passed: Vec<PassedStage>,
}

impl StageRecord {
    /// An empty record: a fresh run starts one.
    pub fn new(pipeline: &str, stamp: CiStamp, options: &str) -> Self {
        Self {
            pipeline: pipeline.to_string(),
            stamp,
            options: options.to_string(),
            passed: Vec::new(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| format!("the step record does not read: {e}"))
    }

    /// Records that `name` passed, with its log; a step passed again keeps its latest log.
    pub fn pass(&mut self, name: &str, log: &str, duration_ms: u64) {
        self.passed.retain(|stage| stage.name != name);
        self.passed.push(PassedStage {
            name: name.to_string(),
            log: log.to_string(),
            duration_ms,
        });
    }

    fn passed(&self, name: &str) -> Option<&PassedStage> {
        self.passed.iter().find(|stage| stage.name == name)
    }
}

/// Where a resume starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResumeFrom {
    /// From the first step, in the pipeline's order, that has not passed at this stamp.
    FirstNotPassed,
    /// From this step; every step before it must have passed at this stamp.
    Stage(String),
}

/// A run's options text (VER-47): with `--affected`, its base as given and the commit it resolved
/// to when the run started (VER-53), so a resume after the ref moved is refused; then the tools
/// the run may go without, sorted; then `--test-jobs`, when given (BUILD-51).
pub fn ci_options(
    affected_base: Option<(&str, &str)>,
    allow_missing: &[String],
    test_jobs: Option<usize>,
) -> String {
    let mut allowed = allow_missing.to_vec();
    allowed.sort();
    allowed.dedup();
    let mut options = match affected_base {
        Some((base, commit)) => format!(
            "--affected --base {base} at {}; allow missing: {}",
            commit.trim(),
            allowed.join(",")
        ),
        None => format!("allow missing: {}", allowed.join(",")),
    };
    if let Some(jobs) = test_jobs {
        options.push_str(&format!("; test jobs: {jobs}"));
    }
    options
}

/// The `--affected` base an options text records, and the commit it resolved to.
fn affected_base(options: &str) -> Option<(&str, &str)> {
    let rest = options.strip_prefix("--affected --base ")?;
    let (base, rest) = rest.split_once(" at ")?;
    let (commit, _) = rest.split_once(';')?;
    Some((base, commit))
}

/// The steps a resumed run does not run again, one entry a step in the pipeline's order:
/// `Some` with the step's earlier pass, or `None` for a step this run runs. Refused when the
/// record is for another pipeline, stamp or options, or a step before the start has not passed.
/// A record whose `--affected` base resolved to another commit than this run's is refused
/// naming both commits (VER-53).
pub fn resume_plan(
    pipeline: &CiPipeline,
    record: &StageRecord,
    stamp: &CiStamp,
    options: &str,
    from: &ResumeFrom,
) -> Result<Vec<Option<PassedStage>>, String> {
    if record.pipeline != pipeline.id {
        return Err(format!(
            "the record is for pipeline {}, not {}",
            record.pipeline, pipeline.id
        ));
    }
    if record.stamp.head != stamp.head {
        return Err(format!(
            "the record is for HEAD {}, and HEAD is {}",
            record.stamp.short(),
            stamp.short()
        ));
    }
    if record.stamp.tree != stamp.tree {
        return Err(format!(
            "the record is for tree {}, and the tree is {}",
            record.stamp.tree, stamp.tree
        ));
    }
    if let (Some((was_ref, was)), Some((now_ref, now))) =
        (affected_base(&record.options), affected_base(options))
        && was_ref == now_ref
        && was != now
    {
        return Err(format!(
            "the record's run took its affected set from {was_ref} at {was}, and {now_ref} is \
             now {now}; run without --resume"
        ));
    }
    if record.options != options {
        return Err(format!(
            "the record's run had options \"{}\", and this one has \"{}\"",
            record.options, options
        ));
    }
    let start = match from {
        ResumeFrom::FirstNotPassed => pipeline
            .steps
            .iter()
            .position(|step| record.passed(&step.name).is_none())
            .unwrap_or(pipeline.steps.len()),
        ResumeFrom::Stage(name) => {
            let at = pipeline
                .steps
                .iter()
                .position(|step| &step.name == name)
                .ok_or_else(|| format!("the pipeline has no step {name}"))?;
            if let Some(missing) = pipeline.steps[..at]
                .iter()
                .find(|step| record.passed(&step.name).is_none())
            {
                return Err(format!(
                    "{} comes before {name} and has not passed at this stamp",
                    missing.name
                ));
            }
            at
        }
    };
    Ok(pipeline
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            (index < start)
                .then(|| record.passed(&step.name).cloned())
                .flatten()
        })
        .collect())
}

/// A step's log file name under its run's directory: `07-clippy-2d-client.log`.
pub fn log_name(index: usize, step: &str) -> String {
    let slug: String = step
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    format!("{index:02}-{slug}.log")
}

/// The note a resumed run's last line carries: where it resumed and the logs of the steps it
/// did not run again.
pub fn resumed_note(stamp: &CiStamp, skipped: &[PassedStage]) -> String {
    let logs: Vec<&str> = skipped.iter().map(|stage| stage.log.as_str()).collect();
    format!(
        "resumed at {}: {} steps passed earlier at this commit and tree, not run again; their logs: {}",
        stamp.short(),
        skipped.len(),
        logs.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipeline() -> CiPipeline {
        CiPipeline::from_ron(
            r#"(id: "ci.pre-merge", steps: [
                (name: "lockfile", step: Xtask(["check-lockfile"])),
                (name: "format", step: Cargo(["fmt"])),
                (name: "clippy", step: Cargo(["clippy"])),
                (name: "test", step: Cargo(["test"])),
                (name: "cargo deny", step: Cargo(["deny"]), requires: Some("deny")),
            ])"#,
        )
        .unwrap()
    }

    fn stamp() -> CiStamp {
        CiStamp::new("a1b2c3d4e5f6a7b8\n", "f00d\n", "").unwrap()
    }

    fn recorded(passed: &[&str]) -> StageRecord {
        let mut record = StageRecord::new("ci.pre-merge", stamp(), "");
        for name in passed {
            record.pass(name, &format!("target/ci/logs/1/{name}.log"), 5);
        }
        record
    }

    fn runs(plan: &[Option<PassedStage>]) -> Vec<bool> {
        plan.iter().map(Option::is_none).collect()
    }

    #[test]
    fn a_resume_at_the_same_stamp_skips_the_steps_that_passed() {
        // Killed during "test": it and the steps after it run.
        let record =
            StageRecord::from_json(&recorded(&["lockfile", "format", "clippy"]).to_json()).unwrap();
        let plan = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            "",
            &ResumeFrom::FirstNotPassed,
        )
        .unwrap();
        assert_eq!(runs(&plan), [false, false, false, true, true]);
        assert_eq!(plan[2].as_ref().unwrap().log, "target/ci/logs/1/clippy.log");
        // From a named step: the ones before it passed, so it and the rest run.
        let plan = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            "",
            &ResumeFrom::Stage("clippy".into()),
        )
        .unwrap();
        assert_eq!(runs(&plan), [false, false, true, true, true]);
        // Everything passed: nothing runs.
        let all = recorded(&["lockfile", "format", "clippy", "test", "cargo deny"]);
        let plan =
            resume_plan(&pipeline(), &all, &stamp(), "", &ResumeFrom::FirstNotPassed).unwrap();
        assert_eq!(runs(&plan), [false; 5]);
    }

    #[test]
    fn a_resume_runs_in_the_pipelines_order() {
        // Passed out of order (an earlier run with another order, or a record edited): only the
        // leading run of passed steps in the pipeline's order is skipped.
        let record = recorded(&["clippy", "lockfile"]);
        let plan = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            "",
            &ResumeFrom::FirstNotPassed,
        )
        .unwrap();
        assert_eq!(runs(&plan), [false, true, true, true, true]);
        let error = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            "",
            &ResumeFrom::Stage("test".into()),
        )
        .unwrap_err();
        assert!(error.contains("format comes before test"), "{error}");
        let error = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            "",
            &ResumeFrom::Stage("bench".into()),
        )
        .unwrap_err();
        assert!(error.contains("no step bench"), "{error}");
    }

    #[test]
    fn a_resume_at_another_head_tree_or_dirty_tree_is_refused() {
        let record = recorded(&["lockfile", "format"]);
        let other_head = CiStamp::new("ffff", "f00d", "").unwrap();
        let error = resume_plan(
            &pipeline(),
            &record,
            &other_head,
            "",
            &ResumeFrom::FirstNotPassed,
        )
        .unwrap_err();
        assert!(error.contains("HEAD"), "{error}");
        let other_tree = CiStamp::new("a1b2c3d4e5f6a7b8", "beef", "").unwrap();
        let error = resume_plan(
            &pipeline(),
            &record,
            &other_tree,
            "",
            &ResumeFrom::FirstNotPassed,
        )
        .unwrap_err();
        assert!(error.contains("tree"), "{error}");
        // A dirty tree has no stamp to resume at.
        let error = CiStamp::new("a1b2", "f00d", " M engine/src/lib.rs\n?? new.rs\n").unwrap_err();
        assert!(error.contains("2 paths"), "{error}");
        assert!(CiStamp::new("", "f00d", "").is_err());
        // Another pipeline or other options.
        let mut nightly = pipeline();
        nightly.id = "ci.nightly".into();
        assert!(resume_plan(&nightly, &record, &stamp(), "", &ResumeFrom::FirstNotPassed).is_err());
        let error = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            "--affected --base origin/main",
            &ResumeFrom::FirstNotPassed,
        )
        .unwrap_err();
        assert!(error.contains("options"), "{error}");
    }

    /// VER-53: `--affected --base origin/main` is recorded with the commit it resolved to, so a
    /// resume after origin/main moved, whose affected set would differ, is refused naming both
    /// commits; the same base resumes; a run without `--affected` is as before.
    #[test]
    fn a_resume_whose_affected_base_moved_is_refused() {
        let at = |commit| ci_options(Some(("origin/main", commit)), &["deny".to_string()], None);
        let mut record = recorded(&["lockfile", "format"]);
        record.options = at("1111aaaa\n");
        assert_eq!(
            record.options,
            "--affected --base origin/main at 1111aaaa; allow missing: deny"
        );
        let error = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            &at("2222bbbb"),
            &ResumeFrom::FirstNotPassed,
        )
        .unwrap_err();
        assert!(
            error.contains("origin/main at 1111aaaa") && error.contains("now 2222bbbb"),
            "{error}"
        );
        let plan = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            &at("1111aaaa"),
            &ResumeFrom::FirstNotPassed,
        )
        .unwrap();
        assert_eq!(runs(&plan), [false, false, true, true, true]);
        // Another base is other options, as before.
        let other = ci_options(Some(("HEAD~1", "1111aaaa")), &["deny".to_string()], None);
        let error = resume_plan(
            &pipeline(),
            &record,
            &stamp(),
            &other,
            &ResumeFrom::FirstNotPassed,
        )
        .unwrap_err();
        assert!(error.contains("options"), "{error}");
        // Without --affected nothing is resolved.
        assert_eq!(
            ci_options(None, &["deny".into(), "deny".into()], None),
            "allow missing: deny"
        );
        // BUILD-51: a run with several test programs at once is not resumed as one without.
        assert_eq!(
            ci_options(None, &["deny".into()], Some(4)),
            "allow missing: deny; test jobs: 4"
        );
    }

    #[test]
    fn a_step_passed_again_keeps_one_entry_and_logs_are_named_by_step() {
        let mut record = recorded(&["format"]);
        record.pass("format", "target/ci/logs/2/01-format.log", 9);
        assert_eq!(record.passed.len(), 1);
        assert_eq!(record.passed[0].log, "target/ci/logs/2/01-format.log");
        assert_eq!(
            log_name(7, "clippy 2d client wasm32"),
            "07-clippy-2d-client-wasm32.log"
        );
        assert_eq!(log_name(12, "test (debug info)"), "12-test-debug-info.log");
        let note = resumed_note(&stamp(), &record.passed);
        assert_eq!(
            note,
            "resumed at a1b2c3d4e5f6: 1 steps passed earlier at this commit and tree, not run again; their logs: target/ci/logs/2/01-format.log"
        );
    }
}
