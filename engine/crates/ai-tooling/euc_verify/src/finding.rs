//! Findings: every failure as something an agent can fix without asking, with a one-command
//! repro, deduplicated by signature.
//!
//! Findings live in `<project>/.eucalyptus/findings/`, one JSON file each, with `index.json`
//! mapping signatures to ids. A finding whose signature is already known is not filed again:
//! the known one counts another occurrence and keeps the new evidence.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::gate::GateId;
use crate::report::BuildRef;
use crate::runner::unix_ms;
use crate::VerifyError;

/// Where findings live, relative to the project root.
pub const FINDINGS_DIR: &str = ".eucalyptus/findings";

/// What went wrong. Written in snake case; scenario files may also name kinds as in Rust
/// (`Crash`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    #[serde(alias = "Crash")]
    Crash,
    #[serde(alias = "Assert")]
    Assert,
    #[serde(alias = "TestFailure")]
    TestFailure,
    /// A gate failed without a finer finding: a build, a lint, a timeout.
    #[serde(alias = "GateFailure")]
    GateFailure,
    #[serde(alias = "GoldenMismatch")]
    GoldenMismatch,
    #[serde(alias = "Nondeterminism")]
    Nondeterminism,
    #[serde(alias = "PerfRegression")]
    PerfRegression,
    #[serde(alias = "HardLimit")]
    HardLimit,
    /// A scenario assertion or a bot objective (a round that did not land) was not met.
    #[serde(alias = "ScenarioAssertion")]
    ScenarioAssertion,
    #[serde(alias = "Stuck")]
    Stuck,
    #[serde(alias = "FallThrough")]
    FallThrough,
    #[serde(alias = "OutOfBounds")]
    OutOfBounds,
    #[serde(alias = "PhysicsExplosion")]
    PhysicsExplosion,
    #[serde(alias = "SoftLock")]
    SoftLock,
    #[serde(alias = "Exploit")]
    Exploit,
    #[serde(alias = "Economy")]
    Economy,
    #[serde(alias = "Hitch")]
    Hitch,
    #[serde(alias = "MemoryGrowth")]
    MemoryGrowth,
    #[serde(alias = "Visual")]
    Visual,
    #[serde(alias = "NetBudget")]
    NetBudget,
    #[serde(alias = "FuzzCrash")]
    FuzzCrash,
    #[serde(alias = "Flake")]
    Flake,
    /// Tests too weak for the code they cover: mutation testing let more than
    /// `verify.mutation_survival_max` of the mutants in changed code survive (VER-37).
    #[serde(alias = "Test")]
    Test,
}

impl FindingKind {
    /// The severity the spec gives this kind.
    pub fn default_severity(self) -> Severity {
        use FindingKind::*;
        match self {
            Crash | Assert | Nondeterminism | HardLimit | FuzzCrash => Severity::Blocker,
            TestFailure | GateFailure | ScenarioAssertion | Stuck | FallThrough | OutOfBounds
            | PhysicsExplosion | SoftLock | Exploit | Economy | NetBudget | Test => Severity::High,
            GoldenMismatch | PerfRegression | Hitch | MemoryGrowth | Visual => Severity::Medium,
            Flake => Severity::Low,
        }
    }

    pub fn as_str(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default()
    }
}

/// How bad it is. Blockers and Highs become task requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Blocker,
    High,
    Medium,
    Low,
}

/// Where a finding stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    Open,
    /// A task on the board covers it.
    Triaged(u64),
    /// Fixed in this commit.
    Fixed(String),
    WontFix(String),
    Quarantined,
}

/// A place in the source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    /// Relative to the project root.
    pub file: String,
    pub line: u32,
}

/// Everything needed to see the failure again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReproBundle {
    pub build: BuildRef,
    pub scenario: Option<String>,
    /// The engine-mcp session config, when the failure came from a session.
    pub session_config: Option<String>,
    /// The session call log, when there is one.
    pub call_log: Option<String>,
    /// The nearest snapshot, when there is one.
    pub snapshot: Option<String>,
    pub at_tick: Option<u64>,
    /// What a person or agent types: `cargo run -p xtask -- repro F-2026-0042`.
    pub command: String,
    /// What that command runs, from the engine folder.
    pub rerun: Vec<String>,
    /// Roughly how long the rerun takes, in seconds.
    pub expected_runtime_s: u64,
}

/// One finding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// `F-2026-0042`.
    pub id: String,
    pub kind: FindingKind,
    pub severity: Severity,
    pub message: String,
    pub gate: Option<GateId>,
    pub suspected_crates: Vec<String>,
    pub locations: Vec<Location>,
    /// World position in metres, for findings that happen somewhere in a world.
    pub world_pos: Option<[f64; 3]>,
    pub repro: Option<ReproBundle>,
    /// Logs, frames and reports: paths relative to the project root.
    pub evidence: Vec<String>,
    /// The last relevant log lines, capped by `verify.finding_log_lines`.
    pub log: Vec<String>,
    /// Hex hash of what makes two findings the same.
    pub signature: String,
    pub occurrences: u32,
    pub first_seen: BuildRef,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    pub status: FindingStatus,
}

/// A finding before it is filed: what a gate, detector or checker reports.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingDraft {
    pub kind: FindingKind,
    /// `None` takes the kind's default.
    pub severity: Option<Severity>,
    pub message: String,
    pub gate: Option<GateId>,
    pub suspected_crates: Vec<String>,
    pub locations: Vec<Location>,
    pub world_pos: Option<[f64; 3]>,
    pub evidence: Vec<String>,
    pub log: Vec<String>,
    /// What identifies the failure across runs: the test name, the detector and place, the
    /// scenario. Hashed with the kind into the signature.
    pub identity: Vec<String>,
    /// The rerun command and its context. Its `command` is filled in when it is filed.
    pub repro: Option<ReproBundle>,
}

impl FindingDraft {
    pub fn new(kind: FindingKind, message: impl Into<String>, identity: Vec<String>) -> Self {
        Self {
            kind,
            severity: None,
            message: message.into(),
            gate: None,
            suspected_crates: Vec::new(),
            locations: Vec::new(),
            world_pos: None,
            evidence: Vec::new(),
            log: Vec::new(),
            identity,
            repro: None,
        }
    }

    /// The dedupe signature: the kind and the identity, hashed.
    pub fn signature(&self) -> String {
        let mut text = self.kind.as_str();
        for part in &self.identity {
            text.push('\u{1f}');
            text.push_str(part);
        }
        blake3::hash(text.as_bytes()).to_hex()[..32].to_string()
    }
}

/// Whether a draft became a new finding or counted against a known one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recorded {
    New,
    Duplicate,
}

/// The repro command for a finding id.
pub fn repro_command(id: &str) -> String {
    format!("cargo run -p xtask -- repro {id}")
}

/// Signatures to ids, in memory. The store keeps one, and dedupe is a lookup in it.
#[derive(Clone, Debug, Default)]
pub struct FindingIndex {
    by_signature: HashMap<String, String>,
    next: u32,
}

impl FindingIndex {
    pub fn get(&self, signature: &str) -> Option<&str> {
        self.by_signature.get(signature).map(String::as_str)
    }

    pub fn insert(&mut self, signature: String, id: String) {
        self.by_signature.insert(signature, id);
    }

    pub fn len(&self) -> usize {
        self.by_signature.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_signature.is_empty()
    }

    /// A fresh id for the year of `now_ms`.
    pub fn next_id(&mut self, now_ms: u64) -> String {
        self.next += 1;
        format!("F-{}-{:04}", year_of(now_ms), self.next)
    }
}

/// Findings on disk.
#[derive(Clone, Debug)]
pub struct FindingStore {
    dir: PathBuf,
    index: FindingIndex,
    /// Log lines kept per finding.
    log_lines: usize,
}

#[derive(Serialize, Deserialize, Default)]
struct IndexFile {
    next: u32,
    signatures: Vec<(String, String)>,
}

impl FindingStore {
    /// The project's store, keeping `log_lines` log lines per finding.
    pub fn for_project(project_root: &Path, log_lines: usize) -> Result<Self, VerifyError> {
        Self::open(project_root.join(FINDINGS_DIR), log_lines)
    }

    pub fn open(dir: impl Into<PathBuf>, log_lines: usize) -> Result<Self, VerifyError> {
        let dir = dir.into();
        let mut index = FindingIndex::default();
        let path = dir.join("index.json");
        match fs::read_to_string(&path) {
            Ok(text) => {
                let file: IndexFile =
                    serde_json::from_str(&text).map_err(|err| VerifyError::parse(&path, err))?;
                index.next = file.next;
                for (signature, id) in file.signatures {
                    index.insert(signature, id);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(VerifyError::io(&path, err)),
        }
        Ok(Self {
            dir,
            index,
            log_lines,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Files `draft`, or counts it against the finding with the same signature.
    pub fn record(
        &mut self,
        draft: FindingDraft,
        build: &BuildRef,
    ) -> Result<(Finding, Recorded), VerifyError> {
        let signature = draft.signature();
        let now = unix_ms();
        let keep = self.log_lines;
        let trimmed = |mut log: Vec<String>| {
            if log.len() > keep {
                log.drain(..log.len() - keep);
            }
            log
        };
        if let Some(id) = self.index.get(&signature).map(str::to_string)
            && let Some(mut finding) = self.get(&id)?
        {
            finding.occurrences += 1;
            finding.last_seen_ms = now;
            for item in draft.evidence {
                if !finding.evidence.contains(&item) {
                    finding.evidence.push(item);
                }
            }
            if !draft.log.is_empty() {
                finding.log = trimmed(draft.log);
            }
            self.write(&finding)?;
            return Ok((finding, Recorded::Duplicate));
        }
        let id = self.index.next_id(now);
        let repro = draft.repro.map(|mut repro| {
            repro.command = repro_command(&id);
            repro
        });
        let finding = Finding {
            id: id.clone(),
            kind: draft.kind,
            severity: draft
                .severity
                .unwrap_or_else(|| draft.kind.default_severity()),
            message: draft.message,
            gate: draft.gate,
            suspected_crates: draft.suspected_crates,
            locations: draft.locations,
            world_pos: draft.world_pos,
            repro,
            evidence: draft.evidence,
            log: trimmed(draft.log),
            signature: signature.clone(),
            occurrences: 1,
            first_seen: build.clone(),
            first_seen_ms: now,
            last_seen_ms: now,
            status: FindingStatus::Open,
        };
        self.write(&finding)?;
        self.index.insert(signature, id);
        self.write_index()?;
        Ok((finding, Recorded::New))
    }

    pub fn get(&self, id: &str) -> Result<Option<Finding>, VerifyError> {
        if !valid_id(id) {
            return Ok(None);
        }
        let path = self.dir.join(format!("{id}.json"));
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|err| VerifyError::parse(&path, err)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(VerifyError::io(&path, err)),
        }
    }

    /// Every finding, oldest first. Files that do not read are skipped.
    pub fn list(&self) -> Result<Vec<Finding>, VerifyError> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(VerifyError::io(&self.dir, err)),
        };
        let mut out: Vec<Finding> = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_string();
                let id = name.strip_suffix(".json")?;
                self.get(id).ok().flatten()
            })
            .collect();
        out.sort_by(|a, b| (a.first_seen_ms, &a.id).cmp(&(b.first_seen_ms, &b.id)));
        Ok(out)
    }

    /// Changes a finding's status.
    pub fn set_status(&self, id: &str, status: FindingStatus) -> Result<Finding, VerifyError> {
        let mut finding = self
            .get(id)?
            .ok_or_else(|| VerifyError::UnknownFinding(id.to_string()))?;
        finding.status = status;
        self.write(&finding)?;
        Ok(finding)
    }

    /// Writes back a finding read from this store.
    pub fn update(&self, finding: &Finding) -> Result<(), VerifyError> {
        if !valid_id(&finding.id) {
            return Err(VerifyError::UnknownFinding(finding.id.clone()));
        }
        self.write(finding)
    }

    fn write(&self, finding: &Finding) -> Result<(), VerifyError> {
        let path = self.dir.join(format!("{}.json", finding.id));
        let text = serde_json::to_string_pretty(finding).unwrap_or_default();
        write_atomic(&path, text.as_bytes())
    }

    fn write_index(&self) -> Result<(), VerifyError> {
        let mut signatures: Vec<(String, String)> = self
            .index
            .by_signature
            .iter()
            .map(|(signature, id)| (signature.clone(), id.clone()))
            .collect();
        signatures.sort();
        let file = IndexFile {
            next: self.index.next,
            signatures,
        };
        let text = serde_json::to_string(&file).unwrap_or_default();
        write_atomic(&self.dir.join("index.json"), text.as_bytes())
    }
}

/// `F-2026-0042`: only these names are read, so an id cannot point outside the folder.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id.starts_with("F-")
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), VerifyError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|err| VerifyError::io(dir, err))?;
    }
    let temp = path.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&temp, bytes).map_err(|err| VerifyError::io(&temp, err))?;
    fs::rename(&temp, path).map_err(|err| VerifyError::io(path, err))
}

/// The calendar year of a Unix time in milliseconds (proleptic Gregorian, UTC).
pub fn year_of(unix_ms: u64) -> i64 {
    // Howard Hinnant's days-to-civil.
    let days = (unix_ms / 86_400_000) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    yoe + era * 400 + i64::from(month <= 2)
}

/// One failed test from `cargo test` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedTest {
    /// The package, when the output names it.
    pub package: Option<String>,
    /// How to select the test binary: `--lib`, `--test name`, `--bin name` or `--doc`.
    pub target: Vec<String>,
    /// The test's path inside its binary: `suite::tests::a_case`.
    pub name: String,
    /// Where it panicked, relative to the engine folder.
    pub panic_at: Option<(String, u32)>,
    /// Its captured output.
    pub output: Vec<String>,
}

/// Reads the failed tests out of `cargo test` output.
pub fn parse_test_failures(log: &str) -> Vec<FailedTest> {
    let mut failed: Vec<FailedTest> = Vec::new();
    let mut target: Vec<String> = Vec::new();
    let mut package: Option<String> = None;
    let mut current: Option<usize> = None;
    for line in log.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Running ") {
            // `unittests src/lib.rs (/t/debug/deps/euc_x-0123)` or `tests/a.rs (/t/.../a-0123)`.
            let (what, binary) = rest.split_once(" (").unwrap_or((rest, ""));
            let binary = binary
                .trim_end_matches(')')
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default();
            let stem = binary
                .rsplit_once('-')
                .map(|(stem, _)| stem)
                .unwrap_or(binary);
            let source = what.strip_prefix("unittests ").unwrap_or(what);
            (target, package) = if source.ends_with("src/lib.rs") {
                (vec!["--lib".into()], Some(stem.to_string()))
            } else if let Some(name) = source
                .strip_prefix("tests/")
                .and_then(|name| name.strip_suffix(".rs"))
            {
                (vec!["--test".into(), name.to_string()], None)
            } else if source.contains("src/bin/") || source.ends_with("src/main.rs") {
                (vec!["--bin".into(), stem.to_string()], None)
            } else {
                (Vec::new(), None)
            };
            current = None;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Doc-tests ") {
            target = vec!["--doc".into()];
            package = Some(rest.trim().to_string());
            current = None;
            continue;
        }
        if let Some(name) = trimmed
            .strip_prefix("test ")
            .and_then(|rest| rest.strip_suffix(" ... FAILED"))
        {
            failed.push(FailedTest {
                package: package.clone(),
                target: target.clone(),
                name: name.to_string(),
                panic_at: None,
                output: Vec::new(),
            });
            continue;
        }
        if let Some(name) = trimmed
            .strip_prefix("---- ")
            .and_then(|rest| rest.strip_suffix(" stdout ----"))
        {
            current = failed.iter().rposition(|test| test.name == name);
            continue;
        }
        if trimmed == "failures:" || trimmed.starts_with("test result:") {
            current = None;
            continue;
        }
        if let Some(index) = current {
            let test = &mut failed[index];
            if test.panic_at.is_none()
                && let Some(place) = trimmed
                    .split(" panicked at ")
                    .nth(1)
                    .map(|place| place.trim_end_matches(':'))
            {
                let mut parts = place.rsplitn(3, ':');
                let _column = parts.next();
                let line = parts.next().and_then(|line| line.parse().ok());
                if let (Some(line), Some(file)) = (line, parts.next()) {
                    test.panic_at = Some((file.replace('\\', "/"), line));
                }
            }
            test.output.push(line.to_string());
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc_verify_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn years_come_from_unix_time() {
        assert_eq!(year_of(0), 1970);
        // 2026-10-16T00:00:00Z.
        assert_eq!(year_of(1_792_108_800_000), 2026);
        // 2024-12-31T23:59:59Z and 2025-01-01T00:00:00Z.
        assert_eq!(year_of(1_735_689_599_000), 2024);
        assert_eq!(year_of(1_735_689_600_000), 2025);
    }

    #[test]
    fn a_second_occurrence_counts_instead_of_filing() {
        let dir = temp("dedupe");
        let mut store = FindingStore::open(&dir, 3).unwrap();
        let mut draft = FindingDraft::new(
            FindingKind::TestFailure,
            "a_case failed",
            vec!["euc_a".into(), "tests::a_case".into()],
        );
        draft.log = (0..10).map(|i| format!("line {i}")).collect();
        draft.evidence = vec!["run1.log".into()];
        let (first, recorded) = store.record(draft.clone(), &BuildRef::default()).unwrap();
        assert_eq!(recorded, Recorded::New);
        assert_eq!(first.severity, Severity::High);
        assert_eq!(first.log, ["line 7", "line 8", "line 9"]);
        let mut again = draft.clone();
        again.evidence = vec!["run2.log".into()];
        // A reopened store dedupes from its index file.
        let mut store = FindingStore::open(&dir, 3).unwrap();
        let (second, recorded) = store.record(again, &BuildRef::default()).unwrap();
        assert_eq!(recorded, Recorded::Duplicate);
        assert_eq!(second.id, first.id);
        assert_eq!(second.occurrences, 2);
        assert_eq!(second.evidence, ["run1.log", "run2.log"]);
        assert_eq!(store.list().unwrap().len(), 1, "no second row");
        let mut other = draft;
        other.identity = vec!["euc_a".into(), "tests::b_case".into()];
        let (third, recorded) = store.record(other, &BuildRef::default()).unwrap();
        assert_eq!(recorded, Recorded::New);
        assert_ne!(third.id, first.id);
        assert!(store.get("../index").unwrap().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dedupe_against_100k_signatures_is_a_lookup() {
        let mut index = FindingIndex::default();
        for i in 0..100_000u32 {
            let draft = FindingDraft::new(FindingKind::Stuck, "", vec![i.to_string()]);
            index.insert(draft.signature(), format!("F-2026-{i}"));
        }
        let probe = FindingDraft::new(FindingKind::Stuck, "", vec!["99999".into()]);
        let started = std::time::Instant::now();
        let found = index.get(&probe.signature()).map(str::to_string);
        // The spec's hard limit is 50 ms; a lookup is far under it even in a debug build.
        assert!(started.elapsed().as_millis() < 50);
        assert_eq!(found.as_deref(), Some("F-2026-99999"));
        assert_eq!(index.len(), 100_000);
    }

    const LOG: &str = "\
   Compiling euc_a v0.1.0
     Running unittests src/lib.rs (/t/debug/deps/euc_a-0123abcd)

running 2 tests
test tests::fine ... ok
test tests::broken ... FAILED

failures:

---- tests::broken stdout ----

thread 'tests::broken' panicked at crates/core/euc_a/src/lib.rs:42:9:
assertion `left == right` failed
  left: 1
 right: 2

failures:
    tests::broken

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out

     Running tests/flow.rs (/t/debug/deps/flow-99887766)

running 1 test
test a_flow ... FAILED

failures:

---- a_flow stdout ----
thread 'a_flow' panicked at crates/core/euc_a/tests/flow.rs:7:5:
nope
";

    #[test]
    fn failed_tests_come_out_of_cargo_output() {
        let failed = parse_test_failures(LOG);
        assert_eq!(failed.len(), 2);
        assert_eq!(failed[0].package.as_deref(), Some("euc_a"));
        assert_eq!(failed[0].target, ["--lib"]);
        assert_eq!(failed[0].name, "tests::broken");
        assert_eq!(
            failed[0].panic_at,
            Some(("crates/core/euc_a/src/lib.rs".into(), 42))
        );
        assert!(failed[0].output.iter().any(|line| line.contains("left: 1")));
        assert_eq!(failed[1].package, None);
        assert_eq!(failed[1].target, ["--test", "flow"]);
        assert_eq!(
            failed[1].panic_at,
            Some(("crates/core/euc_a/tests/flow.rs".into(), 7))
        );
    }
}
