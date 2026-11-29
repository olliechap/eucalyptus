//! The gate runner: runs a suite's gates as processes with timeouts and retries, and writes a
//! [`GateReport`].
//!
//! Gates run one after another from the engine folder. Each attempt's output goes to
//! `<run>/<gate>.log`, and tests that use `#[euc_test]` write their records to
//! `<run>/<gate>.tests.jsonl`. Runs land in `<project>/.eucalyptus/verify/runs/<run id>/`.
//!
//! A perf gate's benchmarks append samples to `<run>/<gate>.bench.jsonl`; once the process
//! passes, the samples are judged against `verify/baselines/` ([`crate::perf`]) and a hard limit
//! or a regression fails the gate with a finding per benchmark. A gate with shots writes
//! screenshots into `<run>/<gate>.shots/`; once it passes, they are compared with their image
//! goldens ([`crate::shots`]).

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use std::sync::{Mutex, PoisonError};

use crate::finding::{
    parse_test_failures, write_atomic, FindingDraft, FindingKind, FindingStatus, FindingStore,
    Location, Recorded, ReproBundle,
};
use crate::gate::{Gate, GateKind, GateRegistry, GateRun, SHOTS_ARG};
use crate::golden::{FsGoldenStore, NoTasksDone, GPU_CLASS_ENV};
use crate::hidden::GateHidden;
use crate::perf::{
    judge_benches, load_baselines, read_bench_log, runner_class, PerfVerdict, BENCH_LOG_ENV,
    PERF_SAMPLES_ENV, REFERENCE_CLASS,
};
use crate::quarantine::{
    judge_flake, prune_runs, Flake, FlakeLedger, FlakeOutcome, FollowUpBoard, NoBoard, FLAKES_FILE,
};
use crate::report::{BuildRef, GateOutcome, GateReport, GateResult, REPORT_SCHEMA};
use crate::settings::VerifySettings;
use crate::shots::{compare_shots, machine_gpu_class, shot_comparator};
use crate::suite::TestSuite;
use crate::VerifyError;
use euc_verify_harness::hidden::Setup;

/// Where runs are written, relative to the project root.
pub const RUNS_DIR: &str = ".eucalyptus/verify/runs";

/// Milliseconds since the Unix epoch.
pub fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// What one process run of a gate gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub passed: bool,
    pub timed_out: bool,
    /// The exit code, when the process exited on its own.
    pub code: Option<i32>,
}

/// Runs gates.
pub struct GateRunner {
    project_root: PathBuf,
    registry: GateRegistry,
    settings: VerifySettings,
    runs_dir: PathBuf,
    findings: Option<Mutex<FindingStore>>,
    board: Box<dyn FollowUpBoard>,
    flakes_file: PathBuf,
    clock: fn() -> u64,
    hidden: Option<Setup>,
}

impl GateRunner {
    pub fn new(project_root: &Path, registry: GateRegistry, settings: VerifySettings) -> Self {
        Self {
            project_root: project_root.to_path_buf(),
            registry,
            settings,
            runs_dir: project_root.join(RUNS_DIR),
            findings: None,
            board: Box::new(NoBoard),
            flakes_file: project_root.join(FLAKES_FILE),
            clock: unix_ms,
            hidden: None,
        }
    }

    /// Hidden variants from `setup` rather than the gate host's environment (VER-38).
    pub fn with_hidden(mut self, setup: Setup) -> Self {
        self.hidden = Some(setup);
        self
    }

    /// Files quarantine follow-up tasks on `board`. Without one, nothing is quarantined.
    pub fn with_board(mut self, board: impl FollowUpBoard + 'static) -> Self {
        self.board = Box::new(board);
        self
    }

    /// Counts flakes in `path` rather than [`FLAKES_FILE`].
    pub fn with_flakes_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.flakes_file = path.into();
        self
    }

    /// Reads the time for flake windows and retention from `clock`, in Unix milliseconds.
    pub fn with_clock(mut self, clock: fn() -> u64) -> Self {
        self.clock = clock;
        self
    }

    /// Every gate under quarantine now.
    pub fn quarantined(&self) -> Result<Vec<crate::quarantine::Quarantine>, VerifyError> {
        Ok(FlakeLedger::load(&self.flakes_file)?.quarantines())
    }

    /// Files a finding for every failure, flake and failed test into `store`.
    pub fn with_findings(mut self, store: FindingStore) -> Self {
        self.findings = Some(Mutex::new(store));
        self
    }

    /// Writes runs somewhere else than [`RUNS_DIR`].
    pub fn with_runs_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.runs_dir = dir.into();
        self
    }

    pub fn registry(&self) -> &GateRegistry {
        &self.registry
    }

    pub fn settings(&self) -> &VerifySettings {
        &self.settings
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    /// Runs every gate of `suite` and writes the report into a new run folder. A gate that
    /// cannot start fails; it is never skipped silently.
    pub fn run(&self, suite: &TestSuite, build: &BuildRef) -> Result<GateReport, VerifyError> {
        let started_ms = (self.clock)();
        {
            let store = self
                .findings
                .as_ref()
                .map(|s| s.lock().unwrap_or_else(PoisonError::into_inner));
            prune_runs(
                &self.runs_dir,
                store.as_deref(),
                self.settings.repro_retention_days,
                started_ms,
            )?;
        }
        let run_id = format!("R-{started_ms}");
        let dir = self.runs_dir.join(&run_id);
        fs::create_dir_all(&dir).map_err(|err| VerifyError::io(&dir, err))?;
        let mut ledger = FlakeLedger::load(&self.flakes_file)?;
        let mut results = Vec::new();
        // The store is looked at only when a gate of the suite declares hidden variants.
        let mut from_env = None;
        let mut guarded = Vec::new();
        for id in &suite.gates {
            let gate = self.registry.get(id)?;
            let hidden = if gate.hidden_variants {
                let setup = match &self.hidden {
                    Some(setup) => setup,
                    None => from_env.get_or_insert_with(Setup::from_env),
                };
                crate::hidden::prepare(setup, gate)
            } else {
                Ok(GateHidden::off())
            };
            let (mut result, drafts, hidden) = match hidden {
                Ok(hidden) => {
                    let (result, drafts) = self.run_gate(gate, suite, &dir, &hidden);
                    (result, drafts, hidden)
                }
                Err(err) => (
                    self.unrun(gate, err.to_string()),
                    Vec::new(),
                    GateHidden::off(),
                ),
            };
            result.findings = self.file_findings(gate, &result, &dir, build, drafts, &hidden)?;
            if result.outcome == GateOutcome::Flaky {
                self.count_flake(&mut ledger, gate, suite, &dir, &mut result)?;
            } else if let Some(q) = ledger.quarantined(gate.id.as_str()) {
                result.detail = join_detail(&result.detail, &format!("quarantined ({})", q.task));
            }
            results.push(result);
            if hidden.guard().is_some() {
                guarded.push(hidden);
            }
        }
        ledger.save(&self.flakes_file)?;
        let mut report = GateReport {
            schema: REPORT_SCHEMA.into(),
            run_id,
            started_ms,
            finished_ms: unix_ms(),
            suite: suite.clone(),
            build: build.clone(),
            verdict: GateReport::verdict_of(&results, suite.trigger),
            results,
            hash: String::new(),
            signature: None,
            quarantined: ledger.quarantines(),
        };
        report.seal();
        // Fail closed: a report that holds a hidden variant is not written (VER-38).
        if !guarded.is_empty() {
            let json = serde_json::to_string(&report)
                .map_err(|err| VerifyError::Hidden(err.to_string()))?;
            for hidden in &guarded {
                if let Err(leak) = hidden.check(&json) {
                    return Err(VerifyError::Hidden(format!(
                        "the report of run {} held {leak}; it was not written",
                        report.run_id
                    )));
                }
            }
        }
        report.write(&dir)?;
        Ok(report)
    }

    /// A failed result for a gate that could not start.
    fn unrun(&self, gate: &Gate, detail: String) -> GateResult {
        GateResult {
            gate: gate.id.clone(),
            kind: gate.kind,
            outcome: GateOutcome::Fail,
            detail,
            attempts: 0,
            duration_ms: 0,
            command: Vec::new(),
            log: None,
            findings: Vec::new(),
        }
    }

    /// Counts a flaky gate's flake and notes the quarantine it is under, or goes under.
    fn count_flake(
        &self,
        ledger: &mut FlakeLedger,
        gate: &Gate,
        suite: &TestSuite,
        dir: &Path,
        result: &mut GateResult,
    ) -> Result<(), VerifyError> {
        let first = fs::read_to_string(dir.join(format!("{}.log", gate.id))).unwrap_or_default();
        let tests: Vec<String> = parse_test_failures(&first)
            .into_iter()
            .map(|t| t.name)
            .collect();
        let store = self
            .findings
            .as_ref()
            .map(|s| s.lock().unwrap_or_else(PoisonError::into_inner));
        let outcome = judge_flake(
            ledger,
            store.as_deref(),
            &*self.board,
            Flake {
                gate: gate.id.as_str(),
                finding: result.findings.first().map(String::as_str),
                tests: &tests,
                own_change: suite.change.is_some(),
                may_quarantine: gate.flake_policy.quarantine,
                now_ms: (self.clock)(),
                quarantine_after: self.settings.quarantine_after,
                window_days: self.settings.quarantine_window_days,
            },
        )?;
        let note = match outcome {
            FlakeOutcome::NotCounted => {
                "not counted toward quarantine: a change's own suite".into()
            }
            FlakeOutcome::Counted { flakes, of } if gate.flake_policy.quarantine => {
                format!("{flakes} of {of} flakes toward quarantine")
            }
            FlakeOutcome::Counted { flakes, .. } => format!("{flakes} flakes in the window"),
            FlakeOutcome::StillQuarantined(q) => format!("quarantined ({})", q.task),
            FlakeOutcome::Quarantined(q) => format!("quarantined now ({})", q.task),
            FlakeOutcome::NoTask { flakes } => {
                format!("{flakes} flakes, but no follow-up task was filed, so not quarantined")
            }
        };
        result.detail = join_detail(&result.detail, &note);
        Ok(())
    }

    /// The program and arguments a gate runs in `suite`, or why it is skipped.
    pub fn command(&self, gate: &Gate, suite: &TestSuite) -> Result<Vec<String>, String> {
        match &gate.run {
            GateRun::External => Err("results come from another step".into()),
            GateRun::Exec { program, args } => Ok(std::iter::once(program.clone())
                .chain(args.iter().cloned())
                .collect()),
            GateRun::Cargo(args) => {
                let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
                let mut out = vec![cargo];
                for arg in args {
                    if arg != "{crates}" {
                        out.push(arg.clone());
                        continue;
                    }
                    let every = gate.scope.crates.is_empty()
                        || gate.scope.crates.iter().any(|name| name == "*");
                    if suite.whole_workspace && every {
                        out.push("--workspace".into());
                        continue;
                    }
                    let crates: Vec<&String> = suite
                        .crates
                        .iter()
                        .filter(|krate| every || gate.scope.covers_crate(krate))
                        .collect();
                    if crates.is_empty() {
                        return Err("no crate in its scope changed".into());
                    }
                    for krate in crates {
                        out.push("-p".into());
                        out.push(krate.clone());
                    }
                }
                Ok(out)
            }
        }
    }

    /// Runs one gate. Returns its result and, when a check after the process failed it (a perf
    /// verdict), the findings that check drafted.
    fn run_gate(
        &self,
        gate: &Gate,
        suite: &TestSuite,
        dir: &Path,
        hidden: &GateHidden,
    ) -> (GateResult, Vec<FindingDraft>) {
        let (mut result, mut drafts) = self.run_gate_process(gate, suite, dir, hidden);
        let withheld = hidden.scrub_run(dir, gate);
        if !withheld.is_empty() {
            let what = withheld
                .iter()
                .map(|(file, leak)| format!("{file} held {leak}"))
                .collect::<Vec<_>>()
                .join("; ");
            result.outcome = GateOutcome::Fail;
            result.detail = join_detail(&result.detail, &format!("output withheld: {what}"));
            drafts = vec![GateHidden::withheld_draft(gate, &what)];
        }
        if let Some(line) = hidden.line() {
            result.detail = join_detail(&result.detail, line);
        }
        (result, drafts)
    }

    fn run_gate_process(
        &self,
        gate: &Gate,
        suite: &TestSuite,
        dir: &Path,
        hidden: &GateHidden,
    ) -> (GateResult, Vec<FindingDraft>) {
        let started = Instant::now();
        let mut result = GateResult {
            gate: gate.id.clone(),
            kind: gate.kind,
            outcome: GateOutcome::Skipped,
            detail: String::new(),
            attempts: 0,
            duration_ms: 0,
            command: Vec::new(),
            log: None,
            findings: Vec::new(),
        };
        let command = match self.command(gate, suite) {
            Ok(command) => command,
            Err(why) => {
                result.detail = why;
                return (result, Vec::new());
            }
        };
        let shots_dir = dir.join(format!("{}.shots", gate.id));
        let command = match &gate.shots {
            Some(_) => with_display(
                command
                    .into_iter()
                    .map(|arg| arg.replace(SHOTS_ARG, &shots_dir.display().to_string()))
                    .collect(),
            ),
            None => command,
        };
        result.command = command.clone();
        let bench_log = dir.join(format!("{}.bench.jsonl", gate.id));
        // A capture a gate's process writes lands in the run, and is kept with it (DIAG-07).
        let mut env = vec![(
            CAPTURE_DIR_ENV.to_string(),
            captures_dir(dir, gate).display().to_string(),
        )];
        if gate.kind == GateKind::Perf {
            env.push((BENCH_LOG_ENV.to_string(), bench_log.display().to_string()));
            env.push((
                PERF_SAMPLES_ENV.to_string(),
                self.settings.perf_samples.to_string(),
            ));
        }
        let mut drafts = Vec::new();
        let retries = gate
            .flake_policy
            .retries
            .unwrap_or(self.settings.flake_retries);
        let mut failures = 0;
        for attempt in 0..=retries {
            result.attempts = attempt + 1;
            // Each attempt gets its own log, so a retry does not mix with the failure before it.
            let log_name = match attempt {
                0 => format!("{}.log", gate.id),
                n => format!("{}.retry{n}.log", gate.id),
            };
            let log = dir.join(&log_name);
            result.log = Some(log_name);
            let tests = dir.join(format!("{}.tests.jsonl", gate.id));
            let _ = fs::remove_file(&bench_log);
            if gate.shots.is_some() {
                // Screenshots from a failed attempt are not compared.
                let _ = fs::remove_dir_all(&shots_dir);
                if let Err(err) = fs::create_dir_all(&shots_dir) {
                    result.outcome = GateOutcome::Fail;
                    result.detail = format!("could not make {}: {err}", shots_dir.display());
                    break;
                }
            }
            let judged = gate.kind == GateKind::Perf || gate.shots.is_some();
            match self.spawn(
                &command,
                gate.timeout(),
                &log,
                &tests,
                &env,
                hidden.removed_env(),
            ) {
                Ok(run) if run.passed && judged => {
                    // A verdict on the output is not retried: a perf run's samples already are
                    // repeats, and a golden that differs differs again.
                    let verdict = if gate.kind == GateKind::Perf {
                        self.judge_perf(gate, &result, &bench_log, dir)
                    } else {
                        self.judge_shots(gate, &result, &shots_dir, dir)
                    };
                    match verdict {
                        Ok((detail, failed)) if failed.is_empty() => {
                            result.outcome = GateOutcome::Pass;
                            result.detail = detail;
                        }
                        Ok((detail, failed)) => {
                            result.outcome = GateOutcome::Fail;
                            result.detail = detail;
                            drafts = failed;
                        }
                        Err(err) => {
                            result.outcome = GateOutcome::Fail;
                            result.detail = format!("could not judge the output: {err}");
                        }
                    }
                    break;
                }
                Ok(run) if run.passed => {
                    result.outcome = if failures == 0 {
                        GateOutcome::Pass
                    } else {
                        GateOutcome::Flaky
                    };
                    result.detail = if failures == 0 {
                        String::new()
                    } else {
                        format!("failed {failures} time(s), then passed")
                    };
                    break;
                }
                Ok(run) if run.timed_out => {
                    result.outcome = GateOutcome::TimedOut;
                    result.detail = format!("took longer than {} s", gate.timeout_s);
                    break;
                }
                Ok(run) => {
                    failures += 1;
                    result.outcome = GateOutcome::Fail;
                    result.detail = match run.code {
                        Some(code) => format!("exited with {code}"),
                        None => "stopped by a signal".into(),
                    };
                }
                Err(err) => {
                    result.outcome = GateOutcome::Fail;
                    result.detail = format!("could not run: {err}");
                    break;
                }
            }
        }
        result.duration_ms = started.elapsed().as_millis() as u64;
        (result, drafts)
    }

    /// Compares a gate's screenshots with their goldens on this machine's platform and GPU
    /// class. Writes `<gate>.shots.json`, and the golden and heatmap of each failed compare
    /// under `<gate>.compare/`. Returns a summary and the findings of a failure.
    fn judge_shots(
        &self,
        gate: &Gate,
        result: &GateResult,
        shots_dir: &Path,
        dir: &Path,
    ) -> Result<(String, Vec<FindingDraft>), VerifyError> {
        let Some(shots) = &gate.shots else {
            return Ok((String::new(), Vec::new()));
        };
        let Some(gpu) = machine_gpu_class() else {
            let detail = format!(
                "no GPU adapter names this machine's GPU class for {}; set {GPU_CLASS_ENV}",
                shots.test
            );
            let mut draft = FindingDraft::new(
                FindingKind::GateFailure,
                format!("{}: {detail}", gate.id),
                vec![gate.id.to_string(), "(no GPU class)".into()],
            );
            draft.gate = Some(gate.id.clone());
            return Ok((detail, vec![draft]));
        };
        let store =
            FsGoldenStore::new(&self.project_root, NoTasksDone).with_settings(self.settings);
        let comparator = shot_comparator(&self.settings, gate);
        let evidence = dir.join(format!("{}.compare", gate.id));
        let report = compare_shots(&store, shots, shots_dir, &gpu, &comparator, Some(&evidence))?;
        let path = dir.join(format!("{}.shots.json", gate.id));
        let json = serde_json::to_string_pretty(&report)
            .map_err(|err| VerifyError::Golden(err.to_string()))?;
        write_atomic(&path, json.as_bytes())?;
        if report.passed() {
            return Ok((report.summary(), Vec::new()));
        }
        let relative = |p: &Path| self.relative(p);
        let mut drafts = report.findings(gate, &relative);
        for draft in &mut drafts {
            draft.evidence.push(self.relative(&path));
            draft.repro = Some(rerun(&result.command, gate.timeout_s));
        }
        Ok((report.summary(), drafts))
    }

    /// Judges a perf gate's logged samples against `verify/baselines/` for this runner class,
    /// falling back to the reference class's hard limits. Writes `<gate>.perf.json`. Returns a
    /// summary and one finding draft per failing benchmark.
    fn judge_perf(
        &self,
        gate: &Gate,
        result: &GateResult,
        bench_log: &Path,
        dir: &Path,
    ) -> Result<(String, Vec<FindingDraft>), VerifyError> {
        let text = fs::read_to_string(bench_log).unwrap_or_default();
        let logged = read_bench_log(&text);
        if logged.is_empty() {
            return Ok(("no benchmarks ran".into(), Vec::new()));
        }
        let class = runner_class();
        let baselines = load_baselines(&self.project_root, &class)?;
        let limits = load_baselines(&self.project_root, REFERENCE_CLASS)?;
        let verdicts = judge_benches(&logged, &baselines, &limits, self.settings.perf_p_value);
        let path = dir.join(format!("{}.perf.json", gate.id));
        let json = serde_json::to_string_pretty(&verdicts)
            .map_err(|err| VerifyError::Perf(err.to_string()))?;
        write_atomic(&path, json.as_bytes())?;
        let mut drafts = Vec::new();
        let mut failed = Vec::new();
        for verdict in &verdicts {
            let Some(outcome) = &verdict.verdict else {
                continue;
            };
            if !outcome.fails() {
                continue;
            }
            let kind = match outcome {
                PerfVerdict::HardLimitExceeded { .. } => FindingKind::HardLimit,
                _ => FindingKind::PerfRegression,
            };
            failed.push(format!("{}: {}", verdict.bench, verdict.detail));
            let mut draft = FindingDraft::new(
                kind,
                format!("{} on {class}: {}", verdict.bench, verdict.detail),
                vec![verdict.bench.clone(), class.clone()],
            );
            draft.gate = Some(gate.id.clone());
            draft.suspected_crates = verdict
                .bench
                .split("::")
                .next()
                .map(str::to_string)
                .into_iter()
                .collect();
            draft.evidence = vec![self.relative(&path)];
            draft.log = verdict
                .source_doc
                .iter()
                .map(|doc| format!("budget: {doc}"))
                .collect();
            draft.repro = Some(rerun(&result.command, gate.timeout_s));
            drafts.push(draft);
        }
        let judged = verdicts.iter().filter(|v| v.verdict.is_some()).count();
        let detail = if failed.is_empty() {
            format!(
                "{judged} of {} benchmarks within budget on {class}",
                verdicts.len()
            )
        } else {
            failed.join("; ")
        };
        Ok((detail, drafts))
    }

    /// Files findings for a gate that failed, timed out or flaked. Returns their ids.
    fn file_findings(
        &self,
        gate: &Gate,
        result: &GateResult,
        dir: &Path,
        build: &BuildRef,
        drafted: Vec<FindingDraft>,
        hidden: &GateHidden,
    ) -> Result<Vec<String>, VerifyError> {
        let Some(store) = &self.findings else {
            return Ok(Vec::new());
        };
        if matches!(result.outcome, GateOutcome::Pass | GateOutcome::Skipped) {
            return Ok(Vec::new());
        }
        let log_path = result.log.as_ref().map(|name| dir.join(name));
        let log_text = log_path
            .as_ref()
            .and_then(|path| fs::read_to_string(path).ok())
            .unwrap_or_default();
        let evidence: Vec<String> = log_path.iter().map(|path| self.relative(path)).collect();
        let mut drafts = if drafted.is_empty() {
            findings_for(gate, result, &log_text, &self.registry, evidence)
        } else {
            drafted
        };
        let captures = captures_dir(dir, gate);
        if holds_capture(&captures) {
            let captures = self.relative(&captures);
            for draft in &mut drafts {
                draft.evidence.push(captures.clone());
            }
        }
        // Fail closed: a draft that holds a hidden variant is filed as a withheld finding.
        for draft in &mut drafts {
            if let Err(leak) = hidden.check_draft(draft) {
                *draft = GateHidden::withheld_draft(gate, &format!("a finding held {leak}"));
            }
        }
        let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ids = Vec::new();
        for mut draft in drafts {
            if let Some(repro) = &mut draft.repro {
                repro.build = build.clone();
            }
            let task_log = draft.log.clone();
            let (finding, recorded) = store.record(draft, build)?;
            // A new `Test` finding (mutation testing) becomes a task to strengthen the tests;
            // a repeat counts on the finding that already has one.
            if finding.kind == FindingKind::Test
                && recorded == Recorded::New
                && let Some(krate) = finding.suspected_crates.first()
            {
                let intent = crate::mutation::task_intent(&finding.id, &task_log, krate);
                let title = format!("Strengthen {krate}'s tests: {}", finding.id);
                if let Some(task) = self.board.file_follow_up(&title, &intent)
                    && let Some(number) = task.strip_prefix("T-").and_then(|n| n.parse().ok())
                {
                    store.set_status(&finding.id, FindingStatus::Triaged(number))?;
                }
            }
            ids.push(finding.id);
        }
        Ok(ids)
    }

    /// `path` relative to the project root when it is inside it.
    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.project_root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// One process run with its output written to `log`.
    pub fn attempt(
        &self,
        command: &[String],
        timeout: Duration,
        log: &Path,
        tests: &Path,
    ) -> Result<Attempt, VerifyError> {
        self.attempt_with_env(command, timeout, log, tests, &[])
    }

    /// [`Self::attempt`] with extra environment variables.
    pub fn attempt_with_env(
        &self,
        command: &[String],
        timeout: Duration,
        log: &Path,
        tests: &Path,
        env: &[(String, String)],
    ) -> Result<Attempt, VerifyError> {
        self.spawn(command, timeout, log, tests, env, &[])
    }

    /// [`Self::attempt_with_env`] with variables taken out of the process's environment.
    fn spawn(
        &self,
        command: &[String],
        timeout: Duration,
        log: &Path,
        tests: &Path,
        env: &[(String, String)],
        remove: &[&str],
    ) -> Result<Attempt, VerifyError> {
        let (program, args) = command
            .split_first()
            .ok_or_else(|| VerifyError::tool("gate", "empty command"))?;
        let out = File::create(log).map_err(|err| VerifyError::io(log, err))?;
        let err = out.try_clone().map_err(|err| VerifyError::io(log, err))?;
        let mut child = Command::new(program);
        for name in remove {
            child.env_remove(name);
        }
        let mut child = child
            .args(args)
            .current_dir(self.project_root.join("engine"))
            .env("CARGO_TERM_COLOR", "never")
            .env(euc_verify_harness_env(), tests)
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
            .map_err(|err| VerifyError::tool(program, err))?;
        wait_with_timeout(&mut child, timeout, program)
    }
}

/// The findings a finished gate files: one per failed test when the log names them, else one
/// for the gate; a flake files a flake finding.
pub fn findings_for(
    gate: &Gate,
    result: &GateResult,
    log: &str,
    registry: &GateRegistry,
    evidence: Vec<String>,
) -> Vec<FindingDraft> {
    if result.outcome == GateOutcome::Flaky {
        let mut draft = FindingDraft::new(
            FindingKind::Flake,
            format!("{} {}", gate.id, result.detail),
            vec![gate.id.to_string()],
        );
        draft.gate = Some(gate.id.clone());
        draft.evidence = evidence;
        draft.repro = Some(rerun(&result.command, gate.timeout_s));
        return vec![draft];
    }
    let packages: Vec<&str> = result
        .command
        .windows(2)
        .filter(|pair| pair[0] == "-p")
        .map(|pair| pair[1].as_str())
        .collect();
    let mut drafts = Vec::new();
    if gate.kind == GateKind::Mutation && result.outcome == GateOutcome::Fail {
        drafts = crate::mutation::findings(gate, log, &evidence);
    }
    if matches!(gate.kind, GateKind::Unit | GateKind::Property)
        && result.outcome == GateOutcome::Fail
    {
        for test in parse_test_failures(log) {
            let from_panic = test.panic_at.as_ref().and_then(|(file, _)| {
                registry
                    .crates()
                    .crate_of(&format!("engine/{file}"))
                    .map(str::to_string)
            });
            let krate = test
                .package
                .clone()
                .or(from_panic)
                .or_else(|| (packages.len() == 1).then(|| packages[0].to_string()));
            let Some(krate) = krate else {
                continue;
            };
            let cargo = match &gate.run {
                GateRun::Cargo(_) => result.command.first().cloned(),
                _ => None,
            }
            .unwrap_or_else(|| std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
            let mut command = vec![cargo, "test".into(), "-p".into(), krate.clone()];
            command.extend(test.target.iter().cloned());
            command.push("--".into());
            command.push(test.name.clone());
            if test.target.first().map(String::as_str) != Some("--doc") {
                command.push("--exact".into());
            }
            let mut draft = FindingDraft::new(
                FindingKind::TestFailure,
                format!("{krate}: test {} failed", test.name),
                vec![krate.clone(), test.target.join(" "), test.name.clone()],
            );
            draft.gate = Some(gate.id.clone());
            draft.suspected_crates = vec![krate];
            draft.locations = test
                .panic_at
                .iter()
                .map(|(file, line)| Location {
                    file: format!("engine/{file}"),
                    line: *line,
                })
                .collect();
            draft.log = test.output;
            draft.evidence = evidence.clone();
            draft.repro = Some(rerun(&command, 120));
            drafts.push(draft);
        }
    }
    if drafts.is_empty() {
        // A bot or scenario that ran and failed missed an objective (a round that did not land);
        // its last words say which.
        let objective = matches!(gate.kind, GateKind::Bot | GateKind::Scenario)
            && result.outcome == GateOutcome::Fail;
        let (kind, message) = if objective {
            let said =
                log.lines().rev().map(str::trim).find(|line| {
                    !line.is_empty() && !line.starts_with("error: process didn't exit")
                });
            (
                FindingKind::ScenarioAssertion,
                match said {
                    Some(line) => format!("{} failed: {line}", gate.id),
                    None => format!("{} failed: {}", gate.id, result.detail),
                },
            )
        } else {
            (
                FindingKind::GateFailure,
                format!("{} failed: {}", gate.id, result.detail),
            )
        };
        let mut draft = FindingDraft::new(kind, message, vec![gate.id.to_string()]);
        draft.gate = Some(gate.id.clone());
        draft.suspected_crates = packages.iter().map(|p| p.to_string()).collect();
        draft.log = log.lines().map(str::to_string).collect();
        draft.evidence = evidence;
        draft.repro = Some(rerun(&result.command, gate.timeout_s));
        drafts.push(draft);
    }
    drafts
}

/// A gate that takes screenshots opens a window. On Linux with no display it runs under
/// `xvfb-run` when that is installed; otherwise as it is, and fails if it cannot open one.
fn with_display(command: Vec<String>) -> Vec<String> {
    let headless = cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none();
    if !headless || !on_path("xvfb-run") {
        return command;
    }
    ["xvfb-run", "-a", "-s", "-screen 0 1920x1080x24"]
        .into_iter()
        .map(str::to_string)
        .chain(command)
        .collect()
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
        .unwrap_or(false)
}

fn join_detail(detail: &str, note: &str) -> String {
    if detail.is_empty() {
        note.to_string()
    } else {
        format!("{detail}; {note}")
    }
}

fn rerun(command: &[String], expected_runtime_s: u64) -> ReproBundle {
    ReproBundle {
        rerun: command.to_vec(),
        expected_runtime_s,
        ..ReproBundle::default()
    }
}

/// Diagnostics' capture folder variable (`euc_diagnostics::CAPTURE_DIR_ENV`), named here so
/// this crate does not link diagnostics.
pub const CAPTURE_DIR_ENV: &str = "EUC_DIAG_CAPTURE_DIR";
/// Diagnostics' capture manifest (`euc_diagnostics::CAPTURE_MANIFEST`).
const CAPTURE_MANIFEST: &str = "capture.json";

/// Where a gate's captures go in a run: `<run>/<gate>.captures/`.
pub fn captures_dir(run: &Path, gate: &Gate) -> PathBuf {
    run.join(format!("{}.captures", gate.id))
}

/// Whether `dir` holds at least one finished capture.
fn holds_capture(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|entry| entry.path().join(CAPTURE_MANIFEST).is_file())
    })
}

/// The harness's test log variable, named here so this crate does not link the harness.
fn euc_verify_harness_env() -> &'static str {
    "EUC_VERIFY_TEST_LOG"
}

/// Waits for `child`, killing it after `timeout`.
pub(crate) fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout: Duration,
    program: &str,
) -> Result<Attempt, VerifyError> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(Attempt {
                    passed: status.success(),
                    timed_out: false,
                    code: status.code(),
                })
            }
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Attempt {
                    passed: false,
                    timed_out: true,
                    code: None,
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(err) => return Err(VerifyError::tool(program, err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::{parse_gates, GateId, Trigger};
    use crate::graph::CrateGraph;
    use crate::report::Verdict;
    use crate::suite::{ChangedPath, ImpactHints};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc_verify_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("engine")).unwrap();
        dir
    }

    fn gates(text: &str) -> GateRegistry {
        let graph = CrateGraph::from_rows(&[
            ("euc_a", "engine/a", &[]),
            ("euc_b", "engine/b", &["euc_a"]),
        ]);
        GateRegistry::new(parse_gates("verify/gates/t.ron", text).unwrap(), graph).unwrap()
    }

    const GATES: &str = r#"[
        (id: "gate.pass", kind: Lint, scope: (always: true), triggers: [PreMerge], owner: "qa",
         timeout_s: 120, run: Cargo(["--version"])),
        (id: "gate.fail", kind: Unit, scope: (crates: ["euc_b"]), triggers: [PreMerge], owner: "qa",
         timeout_s: 120, flake_policy: (retries: Some(1)), run: Cargo(["no-such-subcommand", "{crates}"])),
        (id: "gate.ci", kind: Fuzz, scope: (always: true), triggers: [PreMerge], owner: "qa",
         timeout_s: 1, run: External),
    ]"#;

    #[test]
    fn crates_expand_per_scope_and_skip_when_none_changed() {
        let root = temp("expand");
        let runner = GateRunner::new(&root, gates(GATES), VerifySettings::default());
        let gate = runner
            .registry()
            .get(&GateId::new("gate.fail"))
            .unwrap()
            .clone();
        let suite = TestSuite::impacted(
            &[ChangedPath::modified("engine/a/src/lib.rs")],
            &ImpactHints::default(),
            Trigger::PreMerge,
            runner.registry(),
        );
        let command = runner.command(&gate, &suite).unwrap();
        assert_eq!(&command[1..], ["no-such-subcommand", "-p", "euc_b"]);
        let docs = TestSuite::impacted(
            &[ChangedPath::modified("docs/x.md")],
            &ImpactHints::default(),
            Trigger::PreMerge,
            runner.registry(),
        );
        assert_eq!(
            runner.command(&gate, &docs).unwrap_err(),
            "no crate in its scope changed"
        );
        let all = TestSuite::all(Trigger::PreMerge, runner.registry());
        assert_eq!(
            &runner.command(&gate, &all).unwrap()[1..],
            ["no-such-subcommand", "-p", "euc_b"]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_run_writes_a_report_with_each_outcome() {
        let root = temp("run");
        let runner = GateRunner::new(&root, gates(GATES), VerifySettings::default());
        let suite = TestSuite::impacted(
            &[ChangedPath::modified("engine/b/src/lib.rs")],
            &ImpactHints::default(),
            Trigger::PreMerge,
            runner.registry(),
        );
        let report = runner.run(&suite, &BuildRef::default()).unwrap();
        let outcome = |id: &str| {
            report
                .results
                .iter()
                .find(|r| r.gate.as_str() == id)
                .unwrap()
                .clone()
        };
        assert_eq!(outcome("gate.pass").outcome, GateOutcome::Pass);
        let failed = outcome("gate.fail");
        assert_eq!(failed.outcome, GateOutcome::Fail);
        assert_eq!(failed.attempts, 2, "one retry from the gate's flake policy");
        assert_eq!(outcome("gate.ci").outcome, GateOutcome::Skipped);
        assert_eq!(report.verdict, Verdict::Fail);
        assert!(report.hash_ok());
        let dir = root.join(RUNS_DIR).join(&report.run_id);
        let written = fs::read_to_string(dir.join("report.json")).unwrap();
        assert_eq!(GateReport::from_json(&written).unwrap(), report);
        assert!(fs::read_to_string(dir.join("gate.pass.log"))
            .unwrap()
            .contains("cargo"));
        assert!(fs::read_to_string(dir.join("summary.md"))
            .unwrap()
            .contains("Verdict: **fail**"));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_bot_that_misses_its_objective_files_a_scenario_finding_in_its_own_words() {
        let registry = gates(
            r#"[(id: "gate.bot.game.tier2", kind: Bot, scope: (crates: ["b"]),
                 triggers: [PreMerge], owner: "qa", timeout_s: 60,
                 run: Cargo(["run", "-q", "-p", "b", "--", "--headless", "--bot", "--round", "2"]))]"#,
        );
        let gate = registry.gates()[0].clone();
        let result = GateResult {
            gate: gate.id.clone(),
            kind: gate.kind,
            outcome: GateOutcome::Fail,
            detail: "exited with 1".into(),
            attempts: 1,
            duration_ms: 10,
            command: vec!["cargo".into(), "run".into(), "-p".into(), "b".into()],
            log: Some("gate.bot.game.tier2.log".into()),
            findings: Vec::new(),
        };
        let log = "Tier two: did not land in 10800 ticks (slabs 3)\n\
                   rooftop-run: a round did not land\n\n";
        let drafts = findings_for(&gate, &result, log, &registry, Vec::new());
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].kind, FindingKind::ScenarioAssertion);
        assert_eq!(
            drafts[0].message,
            "gate.bot.game.tier2 failed: rooftop-run: a round did not land"
        );
        assert!(drafts[0].log[0].contains("did not land in 10800 ticks"));
        assert_eq!(drafts[0].identity, ["gate.bot.game.tier2"]);
        // A bot gate that timed out is a gate failure, not a missed objective.
        let timed_out = GateResult {
            outcome: GateOutcome::TimedOut,
            ..result
        };
        let drafts = findings_for(&gate, &timed_out, log, &registry, Vec::new());
        assert_eq!(drafts[0].kind, FindingKind::GateFailure);
    }

    /// The module spec's acceptance row (Anti-gaming): a mutation gate whose weak fixture suite
    /// lets more than 20% of its mutants survive files a `Test` finding naming every survivor,
    /// and one task; the same survivors the next night count on that finding, with no new task
    /// (VER-37).
    #[cfg(unix)]
    #[test]
    fn a_weak_mutation_suite_files_a_test_finding_and_a_task() {
        let root = temp("mutation");
        fs::write(root.join("mutants.log"), crate::mutation::tests::LOG).unwrap();
        let registry = gates(&format!(
            r#"[(id: "gate.mutation", kind: Mutation, scope: (always: true), triggers: [Nightly],
                 owner: "qa", timeout_s: 60, flake_policy: (retries: Some(0)),
                 run: Exec(program: "sh", args: ["-c", "cat '{}'; exit 1"]))]"#,
            root.join("mutants.log").display()
        ));
        let store = FindingStore::for_project(&root, 50).unwrap();
        let runner = GateRunner::new(&root, registry, VerifySettings::default())
            .with_findings(store)
            .with_board(euc_agents::TaskStore::for_project(&root));
        let suite = TestSuite::all(Trigger::Nightly, runner.registry());
        let report = runner.run(&suite, &BuildRef::default()).unwrap();
        assert_eq!(report.results[0].outcome, GateOutcome::Fail);
        assert_eq!(
            report.results[0].findings.len(),
            1,
            "one weak crate, one finding"
        );
        let findings = FindingStore::for_project(&root, 50)
            .unwrap()
            .list()
            .unwrap();
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.kind, FindingKind::Test);
        assert_eq!(finding.severity, crate::finding::Severity::High);
        assert_eq!(finding.suspected_crates, ["fixture_weak"]);
        assert!(finding.message.contains("6 of 8"), "{}", finding.message);
        let lines: Vec<u32> = finding.locations.iter().map(|l| l.line).collect();
        assert_eq!(lines, [3, 7, 6]);
        assert!(finding.log.iter().any(|l| l.contains("`n % 2` -> `n * 2`")));
        let rerun = &finding.repro.as_ref().unwrap().rerun;
        assert!(rerun.ends_with(&["--crate".to_string(), "fixture_weak".to_string()]));
        let tasks = euc_agents::TaskStore::for_project(&root).list().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].kind, euc_agents::TaskKind::Test);
        assert!(tasks[0].title.contains("fixture_weak"));
        // The task lists every survivor, one a line (a mutation run found this untested).
        for wanted in [
            "- survived: engine/crates/g/fixture_weak/src/lib.rs:3 cmp `sum > max` -> `sum <= max`\n",
            "- survived: engine/crates/g/fixture_weak/src/lib.rs:7 arith `n % 2` -> `n * 2`\n",
        ] {
            assert!(tasks[0].intent.contains(wanted), "{}", tasks[0].intent);
        }
        assert!(tasks[0].intent.contains(&finding.id));
        assert_eq!(
            finding.gate.as_ref().map(|g| g.as_str()),
            Some("gate.mutation")
        );
        assert_eq!(finding.status, FindingStatus::Triaged(tasks[0].id));
        // The next night: the same survivors, one finding seen twice, still one task.
        runner.run(&suite, &BuildRef::default()).unwrap();
        let findings = FindingStore::for_project(&root, 50)
            .unwrap()
            .list()
            .unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].occurrences, 2);
        assert_eq!(
            euc_agents::TaskStore::for_project(&root)
                .list()
                .unwrap()
                .len(),
            1
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A mutation run within the limit passes and files nothing; one that fails without a weak
    /// suite (a build error) is a gate failure.
    #[cfg(unix)]
    #[test]
    fn a_passing_mutation_gate_files_nothing() {
        let root = temp("mutation_pass");
        let registry = gates(
            r#"[(id: "gate.mutation", kind: Mutation, scope: (always: true), triggers: [Nightly],
                 owner: "qa", timeout_s: 60, flake_policy: (retries: Some(0)),
                 run: Exec(program: "sh", args: ["-c",
                   "echo 'mutation suite: euc_a survival 0.10 (1 of 10 survived, 0 unviable, 0 not run) within 0.20'"]))]"#,
        );
        let gate = registry.gates()[0].clone();
        let store = FindingStore::for_project(&root, 50).unwrap();
        let runner = GateRunner::new(&root, registry.clone(), VerifySettings::default())
            .with_findings(store)
            .with_board(euc_agents::TaskStore::for_project(&root));
        let report = runner
            .run(
                &TestSuite::all(Trigger::Nightly, runner.registry()),
                &BuildRef::default(),
            )
            .unwrap();
        assert_eq!(report.results[0].outcome, GateOutcome::Pass);
        assert!(FindingStore::for_project(&root, 50)
            .unwrap()
            .list()
            .unwrap()
            .is_empty());
        let failed = GateResult {
            gate: gate.id.clone(),
            kind: gate.kind,
            outcome: GateOutcome::Fail,
            detail: "exited with 1".into(),
            attempts: 1,
            duration_ms: 10,
            command: vec!["cargo".into(), "run".into()],
            log: None,
            findings: Vec::new(),
        };
        let drafts = findings_for(
            &gate,
            &failed,
            "error: could not compile",
            &registry,
            Vec::new(),
        );
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].kind, FindingKind::GateFailure);
        let _ = fs::remove_dir_all(&root);
    }

    /// A gate's process finds the capture folder in its environment, and what it writes there
    /// stays in the run and is named on the gate's findings (DIAG-07).
    #[cfg(unix)]
    #[test]
    fn a_gate_writes_its_captures_into_the_run() {
        let root = temp("captures");
        let registry = gates(
            r#"[(id: "gate.capture", kind: Perf, scope: (always: true), triggers: [Nightly],
                 owner: "qa", timeout_s: 60, flake_policy: (retries: Some(0)),
                 run: Exec(program: "sh", args: ["-c",
                   "mkdir -p \"$EUC_DIAG_CAPTURE_DIR/1-gate\" && echo '{}' > \"$EUC_DIAG_CAPTURE_DIR/1-gate/capture.json\" && exit 3"]))]"#,
        );
        let store = FindingStore::for_project(&root, 50).unwrap();
        let runner =
            GateRunner::new(&root, registry, VerifySettings::default()).with_findings(store);
        let report = runner
            .run(
                &TestSuite::all(Trigger::Nightly, runner.registry()),
                &BuildRef::default(),
            )
            .unwrap();
        assert_eq!(report.results[0].outcome, GateOutcome::Fail);
        let run = root.join(RUNS_DIR).join(&report.run_id);
        assert!(run
            .join("gate.capture.captures/1-gate/capture.json")
            .is_file());
        let findings = FindingStore::for_project(&root, 50)
            .unwrap()
            .list()
            .unwrap();
        let wanted = format!("{RUNS_DIR}/{}/gate.capture.captures", report.run_id);
        assert!(
            findings.iter().any(|f| f.evidence.contains(&wanted)),
            "{findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_slow_gate_times_out() {
        let root = temp("timeout");
        // Something that takes 30 seconds on each system: Windows has no `sleep`.
        let (program, args) = if cfg!(windows) {
            ("ping", r#""-n", "31", "127.0.0.1""#)
        } else {
            ("sleep", r#""30""#)
        };
        let registry = gates(&format!(
            r#"[(id: "gate.slow", kind: Soak, scope: (always: true), triggers: [Nightly], owner: "qa",
                timeout_s: 1, run: Exec(program: "{program}", args: [{args}]))]"#
        ));
        let runner = GateRunner::new(&root, registry, VerifySettings::default());
        let report = runner
            .run(
                &TestSuite::all(Trigger::Nightly, runner.registry()),
                &BuildRef::default(),
            )
            .unwrap();
        assert_eq!(report.results[0].outcome, GateOutcome::TimedOut);
        assert!(report.results[0].duration_ms < 10_000);
        let _ = fs::remove_dir_all(&root);
    }
}
