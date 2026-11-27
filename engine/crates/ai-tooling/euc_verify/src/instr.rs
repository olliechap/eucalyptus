//! The instruction-count report for hot-path benches (VER-16): a report, not a gate.
//!
//! A bench wraps each measured unit in `euc_verify_harness::bench::counted`, opens the count
//! after its warm-up and records how many units it counted. [`run`] builds the bench's test
//! binary in release and runs the bench alone under valgrind's callgrind, which counts guest
//! instructions (`Ir`) only inside the harness's marker function
//! (`--collect-atstart=no --toggle-collect=<marker>`), then divides that count by the units.
//! Callgrind's count does not depend on the host's load, steal or clock, and needs no kernel
//! permission, so it works in cloud containers where hardware counters cannot be read. It is
//! the count of the CPU valgrind emulates, so a figure is compared with figures from the same
//! valgrind version. Where valgrind is not installed (macOS, Windows) each bench reports
//! [`InstrOutcome::NoValgrind`] and the run still succeeds.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::VerifyError;

/// The harness's marker function as a callgrind symbol pattern; the same as
/// `euc_verify_harness::bench::COUNTED_REGION_SYMBOL` (a test ties the two).
pub const COUNTED_REGION_SYMBOL: &str = "*euc_verify_harness*bench*counted_region*";
/// The environment variable the harness appends counted units to.
pub const INSTR_LOG_ENV: &str = "EUC_VERIFY_INSTR_LOG";
/// How far apart, in percent of the lowest, one bench's per-unit figures over repeated runs on
/// one tree may be before `--repeat` fails. Callgrind's count is deterministic apart from thread
/// interleaving inside the counted region, so the spread is far below this.
pub const REPEAT_TOLERANCE_PCT: f64 = 1.0;
/// Where the runs' callgrind files, instruction logs and output go, under the project root.
pub const OUT_DIR: &str = "engine/target/instr";

/// One bench: a `#[test]` in a package's integration-test target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstrBench {
    /// The package, e.g. `euc_replication`.
    pub package: String,
    /// The integration-test target, e.g. `bench`.
    pub test: String,
    /// The test's name, e.g. `bench_replay_append`.
    pub name: String,
}

impl InstrBench {
    /// `PACKAGE:TEST:NAME`.
    pub fn parse(spec: &str) -> Option<Self> {
        let mut parts = spec.split(':');
        let (package, test, name) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() || [package, test, name].iter().any(|p| p.trim().is_empty()) {
            return None;
        }
        Some(Self {
            package: package.trim().into(),
            test: test.trim().into(),
            name: name.trim().into(),
        })
    }

    /// `package::name`, as the harness names a bench.
    pub fn label(&self) -> String {
        format!("{}::{}", self.package, self.name)
    }
}

/// The benches the report covers when none is named: TRAN-23's plan ruling names
/// `bench_replay_append` (the recorder's tick) and `bench_repl_16x60` (the server's
/// replication tick). A named constant, not a setting: which benches are covered is an engine
/// developer's choice that moves with the code (settings.md §9).
pub const COVERED: &[(&str, &str, &str)] = &[
    ("euc_replication", "bench", "bench_replay_append"),
    ("euc_replication", "bench", "bench_repl_16x60"),
];

/// [`COVERED`] as benches.
pub fn covered() -> Vec<InstrBench> {
    COVERED
        .iter()
        .map(|(package, test, name)| InstrBench {
            package: (*package).into(),
            test: (*test).into(),
            name: (*name).into(),
        })
        .collect()
}

/// One run of one bench under callgrind.
#[derive(Clone, Debug, PartialEq)]
pub struct InstrRun {
    /// Instructions callgrind counted inside the marker.
    pub instructions: u64,
    /// Units the bench counted.
    pub units: u64,
    /// What a unit is (`tick`, `frame`, ...).
    pub unit: String,
}

impl InstrRun {
    /// Instructions per unit.
    pub fn per_unit(&self) -> f64 {
        self.instructions as f64 / self.units.max(1) as f64
    }
}

/// What the report found for one bench.
#[derive(Clone, Debug, PartialEq)]
pub enum InstrOutcome {
    /// Every run's count.
    Counted(Vec<InstrRun>),
    /// valgrind is not installed on this host: no count.
    NoValgrind,
    /// The bench could not be built or run, or counted nothing.
    Failed(String),
}

/// One bench's line in the report.
#[derive(Clone, Debug, PartialEq)]
pub struct InstrResult {
    /// The bench.
    pub bench: InstrBench,
    /// Its runs, or why there are none.
    pub outcome: InstrOutcome,
}

impl InstrResult {
    /// The spread of the per-unit figure over the runs, in percent of the lowest; `None` with
    /// fewer than two runs.
    pub fn spread_pct(&self) -> Option<f64> {
        match &self.outcome {
            InstrOutcome::Counted(runs) if runs.len() > 1 => Some(spread_pct(
                &runs.iter().map(InstrRun::per_unit).collect::<Vec<_>>(),
            )),
            _ => None,
        }
    }

    /// The line a person reads.
    pub fn line(&self, valgrind: Option<&str>) -> String {
        let label = self.bench.label();
        match &self.outcome {
            InstrOutcome::NoValgrind => {
                format!("{label}: instructions n/a: valgrind not found on this host")
            }
            InstrOutcome::Failed(why) => format!("{label}: failed: {why}"),
            InstrOutcome::Counted(runs) => {
                let first = &runs[0];
                let mut line = format!(
                    "{label}: {} instructions a {} over {} {}s ({} counted; callgrind, {})",
                    grouped(first.per_unit().round() as u64),
                    first.unit,
                    first.units,
                    first.unit,
                    grouped(first.instructions),
                    valgrind.unwrap_or("valgrind")
                );
                if runs.len() > 1 {
                    let each: Vec<String> = runs
                        .iter()
                        .map(|r| grouped(r.per_unit().round() as u64))
                        .collect();
                    line.push_str(&format!(
                        "; {} runs: {}, spread {:.3}%",
                        runs.len(),
                        each.join(", "),
                        self.spread_pct().unwrap_or(0.0)
                    ));
                }
                line
            }
        }
    }
}

/// The whole report.
#[derive(Clone, Debug, PartialEq)]
pub struct InstrReport {
    /// valgrind's version line, when it is installed.
    pub valgrind: Option<String>,
    /// One per bench, in the order asked.
    pub results: Vec<InstrResult>,
}

impl InstrReport {
    /// Whether every bench ran (or valgrind is missing) and, with repeats, every spread is
    /// within [`REPEAT_TOLERANCE_PCT`].
    pub fn passed(&self) -> bool {
        self.results.iter().all(|r| {
            !matches!(r.outcome, InstrOutcome::Failed(_))
                && r.spread_pct().is_none_or(|s| s <= REPEAT_TOLERANCE_PCT)
        })
    }

    /// One JSON object a line per run: bench, unit, units, instructions, per_unit, valgrind.
    pub fn json_lines(&self) -> String {
        let mut out = String::new();
        for result in &self.results {
            let bench = serde_json::Value::from(result.bench.label());
            let valgrind = serde_json::Value::from(self.valgrind.clone());
            match &result.outcome {
                InstrOutcome::Counted(runs) => {
                    for run in runs {
                        let line = serde_json::json!({
                            "bench": bench,
                            "unit": run.unit,
                            "units": run.units,
                            "instructions": run.instructions,
                            "per_unit": run.per_unit(),
                            "valgrind": valgrind,
                        });
                        out.push_str(&line.to_string());
                        out.push('\n');
                    }
                }
                InstrOutcome::NoValgrind => {
                    let line = serde_json::json!({ "bench": bench, "instructions": null,
                        "why": "valgrind not found" });
                    out.push_str(&line.to_string());
                    out.push('\n');
                }
                InstrOutcome::Failed(why) => {
                    let line = serde_json::json!({ "bench": bench, "instructions": null,
                        "why": why });
                    out.push_str(&line.to_string());
                    out.push('\n');
                }
            }
        }
        out
    }
}

/// `(max - min) / min` in percent; 0 for an empty slice or a zero minimum.
pub fn spread_pct(values: &[f64]) -> f64 {
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if values.is_empty() || min <= 0.0 {
        return 0.0;
    }
    (max - min) / min * 100.0
}

/// The instructions a callgrind output file counted: its `totals:` line, else its `summary:`
/// line, the first event (`Ir`, callgrind's default and only event here).
pub fn callgrind_total(text: &str) -> Option<u64> {
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse().ok())
    };
    field("totals:").or_else(|| field("summary:"))
}

/// The units and unit a bench's instruction log holds: the sum of its lines' `units` and the
/// last line's `unit`. `None` when it has no valid line.
pub fn logged_units(text: &str) -> Option<(u64, String)> {
    let mut found = None;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        let units = value.get("units")?.as_u64()?;
        let unit = value.get("unit")?.as_str()?.to_string();
        let total = found.as_ref().map_or(0, |(n, _)| *n) + units;
        found = Some((total, unit));
    }
    found
}

/// `1234567` as `1,234,567`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// valgrind's version line (`valgrind-3.22.0`), or `None` when it is not installed.
pub fn valgrind_version() -> Option<String> {
    let out = Command::new("valgrind").arg("--version").output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Builds `bench`'s test target in release and returns its executable and its package's
/// folder (where `cargo test` runs it).
fn build(root: &Path, bench: &InstrBench) -> Result<(PathBuf, PathBuf), String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "test",
            "--release",
            "--no-run",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(root.join("engine/Cargo.toml"))
        .args(["-p", &bench.package, "--test", &bench.test])
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| format!("could not run cargo: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo could not build {}'s test {}",
            bench.package, bench.test
        ));
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["reason"] == "compiler-artifact" && v["profile"]["test"] == true)
        .filter(|v| v["target"]["name"] == bench.test.as_str())
        .find_map(|v| {
            let exe = PathBuf::from(v["executable"].as_str()?);
            let dir = Path::new(v["manifest_path"].as_str()?)
                .parent()?
                .to_path_buf();
            Some((exe, dir))
        })
        .ok_or_else(|| format!("cargo built no test binary named {}", bench.test))
}

/// Runs `bench` once under callgrind, writing its files as `<out>/<name>.<run>.*`.
fn run_once(
    exe: &Path,
    dir: &Path,
    bench: &InstrBench,
    out: &Path,
    run: usize,
) -> Result<InstrRun, String> {
    let file = |suffix: &str| out.join(format!("{}.{}.{run}.{suffix}", bench.package, bench.name));
    let (callgrind, log, output) = (file("callgrind"), file("units.jsonl"), file("log"));
    for file in [&callgrind, &log] {
        let _ = std::fs::remove_file(file);
    }
    let output_file =
        std::fs::File::create(&output).map_err(|e| format!("{}: {e}", output.display()))?;
    let status = Command::new("valgrind")
        .args([
            "--tool=callgrind",
            "--collect-atstart=no",
            &format!("--toggle-collect={COUNTED_REGION_SYMBOL}"),
        ])
        .arg(format!("--callgrind-out-file={}", callgrind.display()))
        .arg(exe)
        .args([
            "--exact",
            &bench.name,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(INSTR_LOG_ENV, &log)
        .current_dir(dir)
        .stdout(
            output_file
                .try_clone()
                .map_err(|e| format!("{}: {e}", output.display()))?,
        )
        .stderr(output_file)
        .status()
        .map_err(|e| format!("could not run valgrind: {e}"))?;
    if !status.success() {
        return Err(format!(
            "the bench failed under callgrind; see {}",
            output.display()
        ));
    }
    let counted = std::fs::read_to_string(&callgrind)
        .ok()
        .and_then(|t| callgrind_total(&t))
        .ok_or_else(|| format!("callgrind wrote no total; see {}", output.display()))?;
    let (units, unit) = std::fs::read_to_string(&log)
        .ok()
        .and_then(|t| logged_units(&t))
        .ok_or_else(|| {
            format!(
                "the bench recorded no counted units (it must call bench::record_counted); see {}",
                output.display()
            )
        })?;
    if units == 0 || counted == 0 {
        return Err(format!(
            "{units} units and {counted} instructions counted: the bench never entered \
             bench::counted with the count open; see {}",
            output.display()
        ));
    }
    Ok(InstrRun {
        instructions: counted,
        units,
        unit,
    })
}

/// Runs each bench `repeat` times under callgrind and reports. With `out`, also writes the
/// report's JSON lines there. `progress` gets a line as each run starts.
pub fn run(
    root: &Path,
    benches: &[InstrBench],
    repeat: usize,
    out: Option<&Path>,
    mut progress: impl FnMut(&str),
) -> Result<InstrReport, VerifyError> {
    let valgrind = valgrind_version();
    let dir = root.join(OUT_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| VerifyError::io(&dir, e))?;
    let mut results = Vec::new();
    for bench in benches {
        let outcome = if valgrind.is_none() {
            InstrOutcome::NoValgrind
        } else {
            match build(root, bench) {
                Err(why) => InstrOutcome::Failed(why),
                Ok((exe, package_dir)) => {
                    let mut runs = Vec::new();
                    let mut failed = None;
                    for k in 0..repeat.max(1) {
                        progress(&format!(
                            "{}: run {} of {} under callgrind",
                            bench.label(),
                            k + 1,
                            repeat.max(1)
                        ));
                        match run_once(&exe, &package_dir, bench, &dir, k) {
                            Ok(r) => runs.push(r),
                            Err(why) => {
                                failed = Some(why);
                                break;
                            }
                        }
                    }
                    match failed {
                        Some(why) => InstrOutcome::Failed(why),
                        None => InstrOutcome::Counted(runs),
                    }
                }
            }
        };
        results.push(InstrResult {
            bench: bench.clone(),
            outcome,
        });
    }
    let report = InstrReport { valgrind, results };
    if let Some(path) = out {
        let mut file = std::fs::File::create(path).map_err(|e| VerifyError::io(path, e))?;
        file.write_all(report.json_lines().as_bytes())
            .map_err(|e| VerifyError::io(path, e))?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_and_log_names_match_the_harness() {
        assert_eq!(
            COUNTED_REGION_SYMBOL,
            euc_verify_harness::bench::COUNTED_REGION_SYMBOL
        );
        assert_eq!(INSTR_LOG_ENV, euc_verify_harness::bench::INSTR_LOG_ENV);
    }

    #[test]
    fn callgrind_totals_and_summaries_parse() {
        let file = "# callgrind format\nversion: 1\ncmd: x\nevents: Ir\nsummary: 912\n\nfn=(1) a\n\
                    3 4\ntotals: 1234567\n";
        assert_eq!(callgrind_total(file), Some(1_234_567));
        assert_eq!(callgrind_total("events: Ir\nsummary: 77\n"), Some(77));
        assert_eq!(callgrind_total("events: Ir\nfn=a\n1 2\n"), None);
        assert_eq!(callgrind_total("totals: lots\n"), None);
    }

    #[test]
    fn the_instruction_log_parses() {
        let log = "{\"bench\":\"p::b\",\"unit\":\"tick\",\"units\":900}\n\n\
                   {\"bench\":\"p::b\",\"unit\":\"tick\",\"units\":100}\n";
        assert_eq!(logged_units(log), Some((1000, "tick".into())));
        assert_eq!(logged_units(""), None);
        assert_eq!(logged_units("{\"bench\":\"p::b\"}\n"), None);
    }

    #[test]
    fn a_bench_parses_from_package_test_name() {
        let b = InstrBench::parse("euc_replication:bench:bench_repl_16x60").unwrap();
        assert_eq!(b.label(), "euc_replication::bench_repl_16x60");
        assert_eq!(b.test, "bench");
        for bad in ["a:b", "a:b:c:d", "a::c", ""] {
            assert_eq!(InstrBench::parse(bad), None, "{bad}");
        }
        assert_eq!(covered().len(), COVERED.len());
    }

    #[test]
    fn the_spread_and_the_verdict() {
        assert_eq!(spread_pct(&[]), 0.0);
        assert!((spread_pct(&[100.0, 100.5, 99.5]) - 1.005_025).abs() < 1e-4);
        let bench = InstrBench::parse("p:t:b").unwrap();
        let run = |instructions| InstrRun {
            instructions,
            units: 10,
            unit: "tick".into(),
        };
        let steady = InstrResult {
            bench: bench.clone(),
            outcome: InstrOutcome::Counted(vec![run(10_000), run(10_050)]),
        };
        let line = steady.line(Some("valgrind-3.22.0"));
        assert!(
            line.starts_with("p::b: 1,000 instructions a tick over 10 ticks"),
            "{line}"
        );
        assert!(line.contains("spread 0.500%"), "{line}");
        let mut report = InstrReport {
            valgrind: Some("valgrind-3.22.0".into()),
            results: vec![steady],
        };
        assert!(report.passed());
        assert_eq!(report.json_lines().lines().count(), 2);
        report.results.push(InstrResult {
            bench: bench.clone(),
            outcome: InstrOutcome::Counted(vec![run(10_000), run(10_200)]),
        });
        assert!(!report.passed(), "a 2% spread fails the repeat check");
        let missing = InstrReport {
            valgrind: None,
            results: vec![InstrResult {
                bench,
                outcome: InstrOutcome::NoValgrind,
            }],
        };
        assert!(missing.passed(), "no valgrind is a report, not a failure");
        assert!(missing.results[0].line(None).contains("n/a"));
    }
}
