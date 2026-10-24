//! `GateReport`: the result of running a suite, as JSON for agents and Markdown for people.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::gate::{GateId, GateKind, Trigger};
use crate::suite::TestSuite;
use crate::VerifyError;

/// The `schema` field of every report this version writes.
pub const REPORT_SCHEMA: &str = "euc_verify.gate_report.v1";

/// The build a suite ran against.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildRef {
    /// The git commit, or empty outside a repository.
    pub commit: String,
    /// True when the working tree had uncommitted changes.
    pub dirty: bool,
    /// The cargo profile: `dev` or `release`.
    pub profile: String,
}

impl BuildRef {
    /// The project's current commit and whether its tree is dirty.
    pub fn current(project_root: &Path) -> Self {
        let commit = crate::gate::git(project_root, &["rev-parse", "HEAD"])
            .map(|text| text.trim().to_string())
            .unwrap_or_default();
        let dirty = crate::gate::git(project_root, &["status", "--porcelain"])
            .map(|text| !text.trim().is_empty())
            .unwrap_or(false);
        Self {
            commit,
            dirty,
            profile: "dev".into(),
        }
    }
}

/// How one gate ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateOutcome {
    Pass,
    Fail,
    /// Failed, then passed on a retry. Counts as a pass and files a flake finding.
    Flaky,
    /// Not run, with the reason in [`GateResult::detail`].
    Skipped,
    TimedOut,
}

/// One gate's result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GateResult {
    pub gate: GateId,
    pub kind: GateKind,
    pub outcome: GateOutcome,
    /// Why it failed or was skipped, in one line.
    pub detail: String,
    pub attempts: u32,
    pub duration_ms: u64,
    /// The command line run, if any.
    pub command: Vec<String>,
    /// The log, relative to the report's folder.
    pub log: Option<String>,
    /// Findings this gate filed or added to.
    pub findings: Vec<String>,
}

/// The suite's overall answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
}

/// The report of one suite run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GateReport {
    /// [`REPORT_SCHEMA`].
    pub schema: String,
    pub run_id: String,
    pub started_ms: u64,
    pub finished_ms: u64,
    pub suite: TestSuite,
    pub build: BuildRef,
    pub results: Vec<GateResult>,
    pub verdict: Verdict,
    /// BLAKE3 of the report's JSON with `hash` and `signature` empty, in hex.
    pub hash: String,
    /// A detached runner signature. Runner keys do not exist yet, so this is `None`.
    pub signature: Option<String>,
    /// Every gate under quarantine when the run finished, with its finding and task. Left out of
    /// the JSON when empty, so a v1 report sealed before quarantine existed keeps its hash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quarantined: Vec<crate::quarantine::Quarantine>,
}

impl GateReport {
    /// The verdict for `results` at `trigger`: any failure or timeout fails it, and at a
    /// release a skipped gate fails it too, because a release never passes on a gate that did
    /// not run.
    pub fn verdict_of(results: &[GateResult], trigger: Trigger) -> Verdict {
        let failed = results.iter().any(|result| {
            matches!(result.outcome, GateOutcome::Fail | GateOutcome::TimedOut)
                || (trigger == Trigger::Release && result.outcome == GateOutcome::Skipped)
        });
        if failed {
            Verdict::Fail
        } else {
            Verdict::Pass
        }
    }

    /// Fills [`GateReport::hash`].
    pub fn seal(&mut self) {
        self.hash = self.content_hash();
    }

    /// True when the hash matches the content.
    pub fn hash_ok(&self) -> bool {
        self.hash == self.content_hash()
    }

    fn content_hash(&self) -> String {
        let mut unsealed = self.clone();
        unsealed.hash.clear();
        unsealed.signature = None;
        let bytes = serde_json::to_vec(&unsealed).unwrap_or_default();
        blake3::hash(&bytes).to_hex().to_string()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<Self, VerifyError> {
        serde_json::from_str(text).map_err(|err| VerifyError::parse("gate report", err))
    }

    /// Writes `report.json` and `summary.md` into `dir`. Returns the report's path.
    pub fn write(&self, dir: &Path) -> Result<PathBuf, VerifyError> {
        fs::create_dir_all(dir).map_err(|err| VerifyError::io(dir, err))?;
        let path = dir.join("report.json");
        fs::write(&path, self.to_json()).map_err(|err| VerifyError::io(&path, err))?;
        let summary = dir.join("summary.md");
        fs::write(&summary, self.markdown()).map_err(|err| VerifyError::io(&summary, err))?;
        Ok(path)
    }

    /// A short summary for people: the verdict, then a row per gate.
    pub fn markdown(&self) -> String {
        let verdict = match self.verdict {
            Verdict::Pass => "pass",
            Verdict::Fail => "fail",
        };
        let mut out = format!(
            "# Gate report {}\n\n{} at {} ({}{}). Verdict: **{verdict}**.\n\n| Gate | Outcome | Time | Detail |\n|---|---|---|---|\n",
            self.run_id,
            self.suite.trigger.as_str(),
            if self.build.commit.is_empty() {
                "no commit"
            } else {
                &self.build.commit
            },
            self.build.profile,
            if self.build.dirty { ", uncommitted changes" } else { "" },
        );
        for q in &self.quarantined {
            out.insert_str(
                out.find("| Gate |").unwrap_or(out.len()),
                &format!(
                    "Quarantined: `{}` since {} ({} flakes, finding {}, task {}).\n\n",
                    q.gate, q.since_ms, q.flakes, q.finding, q.task
                ),
            );
        }
        for result in &self.results {
            let outcome = serde_json::to_value(result.outcome)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default();
            out.push_str(&format!(
                "| `{}` | {outcome} | {:.1} s | {} |\n",
                result.gate,
                result.duration_ms as f64 / 1000.0,
                result.detail.replace('|', "\\|"),
            ));
        }
        out
    }

    /// The JSON Schema every report matches, for agents and for the schema golden test.
    pub fn json_schema() -> Value {
        let string = json!({ "type": "string" });
        let strings = json!({ "type": "array", "items": { "type": "string" } });
        let count = json!({ "type": "integer", "minimum": 0 });
        let changed = json!({
            "type": "object",
            "required": ["path", "kind"],
            "properties": {
                "path": string,
                "kind": { "enum": ["added", "modified", "deleted"] }
            },
            "additionalProperties": false
        });
        let kinds: Vec<Value> = [
            "Build",
            "Lint",
            "Unit",
            "Property",
            "Concurrency",
            "Miri",
            "Golden",
            "Determinism",
            "Perf",
            "Scenario",
            "Bot",
            "NetSoak",
            "Soak",
            "Fuzz",
            "Visual",
            "SurfaceContract",
            "DocFreshness",
            "Mutation",
        ]
        .into_iter()
        .map(Value::from)
        .collect();
        let triggers: Vec<Value> = [
            "SelfCheck",
            "PreMerge",
            "MergeQueue",
            "Nightly",
            "Weekly",
            "Release",
        ]
        .into_iter()
        .map(Value::from)
        .collect();
        json!({
            "type": "object",
            "required": ["schema", "run_id", "started_ms", "finished_ms", "suite", "build", "results", "verdict", "hash", "signature"],
            "properties": {
                "schema": { "enum": [REPORT_SCHEMA] },
                "run_id": string,
                "started_ms": count,
                "finished_ms": count,
                "suite": {
                    "type": "object",
                    "required": ["change", "trigger", "gates", "reason", "crates", "whole_workspace"],
                    "properties": {
                        "change": {
                            "type": ["object", "null"],
                            "required": ["base", "paths"],
                            "properties": {
                                "base": { "type": ["string", "null"] },
                                "paths": { "type": "array", "items": changed }
                            },
                            "additionalProperties": false
                        },
                        "trigger": { "enum": triggers },
                        "gates": strings,
                        "reason": {
                            "type": "array",
                            "items": {
                                "type": "array",
                                "minItems": 2,
                                "maxItems": 2,
                                "prefixItems": [string, reason_schema()]
                            }
                        },
                        "crates": strings,
                        "whole_workspace": { "type": "boolean" }
                    },
                    "additionalProperties": false
                },
                "build": {
                    "type": "object",
                    "required": ["commit", "dirty", "profile"],
                    "properties": { "commit": string, "dirty": { "type": "boolean" }, "profile": string },
                    "additionalProperties": false
                },
                "results": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["gate", "kind", "outcome", "detail", "attempts", "duration_ms", "command", "log", "findings"],
                        "properties": {
                            "gate": string,
                            "kind": { "enum": kinds },
                            "outcome": { "enum": ["pass", "fail", "flaky", "skipped", "timed_out"] },
                            "detail": string,
                            "attempts": count,
                            "duration_ms": count,
                            "command": strings,
                            "log": { "type": ["string", "null"] },
                            "findings": strings
                        },
                        "additionalProperties": false
                    }
                },
                "verdict": { "enum": ["pass", "fail"] },
                "hash": { "type": "string", "minLength": 64, "maxLength": 64 },
                "signature": { "type": ["string", "null"] },
                "quarantined": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["gate", "since_ms", "finding", "task", "flakes", "tests"],
                        "properties": {
                            "gate": string,
                            "since_ms": count,
                            "finding": string,
                            "task": string,
                            "flakes": count,
                            "tests": strings
                        },
                        "additionalProperties": false
                    }
                }
            },
            "additionalProperties": false
        })
    }

    /// Checks a report's JSON against [`GateReport::json_schema`].
    pub fn check_schema(value: &Value) -> Result<(), VerifyError> {
        let schema = Self::json_schema();
        euc_agent_surface::validate(&schema, value)
            .map_err(|err| VerifyError::parse("gate report", err))?;
        // The small validator has no `prefixItems`, so each `[gate, reason]` pair is checked here.
        let reasons = value["suite"]["reason"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for pair in reasons {
            euc_agent_surface::validate(&json!({ "type": "string" }), &pair[0])
                .and_then(|_| euc_agent_surface::validate(&reason_schema(), &pair[1]))
                .map_err(|err| VerifyError::parse("gate report reason", err))?;
        }
        Ok(())
    }
}

/// The JSON shape of a [`SelectionReason`](crate::suite::SelectionReason).
fn reason_schema() -> Value {
    let string = json!({ "type": "string" });
    json!({
        "type": "object",
        "required": ["kind"],
        "properties": {
            "kind": { "enum": ["always_on", "all", "changed", "reverse_dependency", "path", "gate_file_changed", "workspace"] },
            "crate": string, "of": string, "path": string, "glob": string, "file": string
        },
        "additionalProperties": false
    })
}
