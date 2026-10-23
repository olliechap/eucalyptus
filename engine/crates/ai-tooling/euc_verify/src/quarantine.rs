//! Flake quarantine and repro retention.
//!
//! Every flake a gate shows on a run of the main line (a suite with no change under test) is
//! counted in `.eucalyptus/verify/flakes.json`. A gate whose flake policy allows quarantine and
//! that flakes `verify.quarantine_after` times within `verify.quarantine_window_days` is
//! quarantined: its flake finding becomes `Quarantined` and a follow-up task is filed. With no
//! task there is no quarantine. A quarantined gate still runs in every suite, a run that fails
//! every attempt still fails, and every report lists what is quarantined. Flakes on a change's
//! own suite are filed as findings but never counted, so a change cannot quarantine its own
//! failing test.
//!
//! Run folders, which hold the logs and artefacts findings point at, are deleted once they are
//! older than `verify.repro_retention_days`, and findings drop the evidence that pointed into
//! them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::finding::{write_atomic, FindingStore};
use crate::VerifyError;

/// Where flakes are counted, relative to the project root.
pub const FLAKES_FILE: &str = ".eucalyptus/verify/flakes.json";

const DAY_MS: u64 = 86_400_000;

/// Where quarantine files its follow-up task.
pub trait FollowUpBoard: Send + Sync {
    /// Files a task and returns its reference (`T-12`), or `None` when none was filed.
    fn file_follow_up(&self, title: &str, intent: &str) -> Option<String>;
}

/// No board: nothing is filed, so nothing is quarantined.
pub struct NoBoard;

impl FollowUpBoard for NoBoard {
    fn file_follow_up(&self, _title: &str, _intent: &str) -> Option<String> {
        None
    }
}

impl FollowUpBoard for euc_agents::TaskStore {
    fn file_follow_up(&self, title: &str, intent: &str) -> Option<String> {
        self.create(title, intent, euc_agents::TaskKind::Test, "euc-verify")
            .ok()
            .map(|task| format!("T-{}", task.id))
    }
}

/// A gate under quarantine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quarantine {
    pub gate: String,
    pub since_ms: u64,
    /// The flake finding.
    pub finding: String,
    /// The follow-up task.
    pub task: String,
    /// Flakes counted in the window when it was quarantined.
    pub flakes: u32,
    /// Tests that failed in the counted flakes, when the logs named them.
    pub tests: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct GateFlakes {
    /// When each counted flake happened, oldest first, within the window.
    at_ms: Vec<u64>,
    tests: Vec<String>,
    quarantine: Option<Quarantine>,
}

/// Flakes per gate, on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakeLedger {
    gates: BTreeMap<String, GateFlakes>,
}

impl FlakeLedger {
    /// Reads `path`; a missing file is an empty ledger.
    pub fn load(path: &Path) -> Result<Self, VerifyError> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|err| VerifyError::parse(path, err)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(VerifyError::io(path, err)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), VerifyError> {
        let text = serde_json::to_string_pretty(self).unwrap_or_default();
        write_atomic(path, text.as_bytes())
    }

    /// Counts a flake of `gate` at `now_ms` and forgets flakes older than the window. Returns
    /// the flakes in the window.
    pub fn record(&mut self, gate: &str, tests: &[String], now_ms: u64, window_days: u32) -> u32 {
        let entry = self.gates.entry(gate.to_string()).or_default();
        let since = now_ms.saturating_sub(u64::from(window_days) * DAY_MS);
        entry.at_ms.retain(|&at| at >= since);
        entry.at_ms.push(now_ms);
        for test in tests {
            if !entry.tests.contains(test) {
                entry.tests.push(test.clone());
            }
        }
        entry.at_ms.len() as u32
    }

    pub fn quarantined(&self, gate: &str) -> Option<&Quarantine> {
        self.gates.get(gate)?.quarantine.as_ref()
    }

    /// Every quarantine, by gate.
    pub fn quarantines(&self) -> Vec<Quarantine> {
        self.gates
            .values()
            .filter_map(|g| g.quarantine.clone())
            .collect()
    }

    fn quarantine(&mut self, quarantine: Quarantine) {
        let entry = self.gates.entry(quarantine.gate.clone()).or_default();
        entry.quarantine = Some(Quarantine {
            tests: entry.tests.clone(),
            ..quarantine
        });
    }

    /// Lifts a quarantine, once its follow-up is done. Its flake count starts again.
    pub fn release(&mut self, gate: &str) -> Option<Quarantine> {
        let entry = self.gates.get_mut(gate)?;
        entry.at_ms.clear();
        entry.quarantine.take()
    }
}

/// What a flake did to the ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlakeOutcome {
    /// On a change's own suite: filed, not counted.
    NotCounted,
    /// Counted; `of` more are needed for quarantine, or the policy does not quarantine.
    Counted { flakes: u32, of: u32 },
    /// Already quarantined.
    StillQuarantined(Quarantine),
    /// Quarantined now.
    Quarantined(Quarantine),
    /// Over the threshold, but no follow-up task was filed, so not quarantined.
    NoTask { flakes: u32 },
}

/// Inputs to [`judge_flake`].
pub struct Flake<'a> {
    pub gate: &'a str,
    /// The flake finding the run filed.
    pub finding: Option<&'a str>,
    pub tests: &'a [String],
    /// The run is a change's own suite.
    pub own_change: bool,
    /// The gate's flake policy allows quarantine.
    pub may_quarantine: bool,
    pub now_ms: u64,
    pub quarantine_after: u32,
    pub window_days: u32,
}

/// Counts a flake and quarantines its gate when it crosses the threshold.
pub fn judge_flake(
    ledger: &mut FlakeLedger,
    store: Option<&FindingStore>,
    board: &dyn FollowUpBoard,
    flake: Flake<'_>,
) -> Result<FlakeOutcome, VerifyError> {
    if flake.own_change {
        return Ok(FlakeOutcome::NotCounted);
    }
    let flakes = ledger.record(flake.gate, flake.tests, flake.now_ms, flake.window_days);
    if let Some(q) = ledger.quarantined(flake.gate) {
        return Ok(FlakeOutcome::StillQuarantined(q.clone()));
    }
    if !flake.may_quarantine || flakes < flake.quarantine_after {
        return Ok(FlakeOutcome::Counted {
            flakes,
            of: flake.quarantine_after,
        });
    }
    let Some(finding) = flake.finding else {
        return Ok(FlakeOutcome::NoTask { flakes });
    };
    let title = format!("Fix the flaky gate {}", flake.gate);
    let intent = format!(
        "{} flaked {flakes} times in {} days and is quarantined (finding {finding}). It still \
         runs in every suite, and a run that fails every attempt still fails. Find the cause, \
         fix it, and lift the quarantine.",
        flake.gate, flake.window_days
    );
    let Some(task) = board.file_follow_up(&title, &intent) else {
        return Ok(FlakeOutcome::NoTask { flakes });
    };
    if let Some(store) = store {
        store.set_status(finding, crate::finding::FindingStatus::Quarantined)?;
    }
    ledger.quarantine(Quarantine {
        gate: flake.gate.to_string(),
        since_ms: flake.now_ms,
        finding: finding.to_string(),
        task,
        flakes,
        tests: Vec::new(),
    });
    Ok(ledger
        .quarantined(flake.gate)
        .cloned()
        .map_or(FlakeOutcome::NoTask { flakes }, FlakeOutcome::Quarantined))
}

/// What [`prune_runs`] removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    pub runs: Vec<String>,
    /// Evidence paths dropped from findings.
    pub evidence: usize,
}

/// Deletes run folders (`R-<ms>`) in `runs_dir` started more than `retention_days` before
/// `now_ms`, and drops the evidence findings in `store` keep inside them.
pub fn prune_runs(
    runs_dir: &Path,
    store: Option<&FindingStore>,
    retention_days: u32,
    now_ms: u64,
) -> Result<Pruned, VerifyError> {
    let mut pruned = Pruned::default();
    let entries = match fs::read_dir(runs_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(pruned),
        Err(err) => return Err(VerifyError::io(runs_dir, err)),
    };
    let cutoff = now_ms.saturating_sub(u64::from(retention_days) * DAY_MS);
    let mut old: Vec<(String, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let started: u64 = name.strip_prefix("R-")?.parse().ok()?;
            (started < cutoff && e.path().is_dir()).then(|| (name, e.path()))
        })
        .collect();
    old.sort();
    for (name, path) in old {
        fs::remove_dir_all(&path).map_err(|err| VerifyError::io(&path, err))?;
        pruned.runs.push(name);
    }
    if let (Some(store), false) = (store, pruned.runs.is_empty()) {
        for mut finding in store.list()? {
            let before = finding.evidence.len();
            finding.evidence.retain(|item| {
                !pruned
                    .runs
                    .iter()
                    .any(|run| item.split('/').any(|part| part == run))
            });
            if finding.evidence.len() != before {
                pruned.evidence += before - finding.evidence.len();
                store.update(&finding)?;
            }
        }
    }
    Ok(pruned)
}
