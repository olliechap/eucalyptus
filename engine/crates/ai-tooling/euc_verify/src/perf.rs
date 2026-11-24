//! Perf baselines and verdicts.
//!
//! A [`PerfBaseline`] is one benchmark's budget (target and hard limit, from its module's
//! "Performance budgets" table) and its baseline samples from `main`, kept in
//! `verify/baselines/<runner class>/<crate>.json` (a protected path). [`compare_perf`] judges new
//! samples: over the hard limit fails regardless of history; otherwise a Mann-Whitney U test
//! with p below `verify.perf_p_value` and a median change beyond `verify.perf_tolerance_pct`
//! is a regression or an improvement.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::finding::write_atomic;
use crate::VerifyError;

/// Baselines, relative to the project root. A protected path.
pub const BASELINES_DIR: &str = "verify/baselines";
/// The pinned runner class baselines are measured on. A machine of another class still meets
/// the hard limits from this class's files, but has no samples to compare against.
pub const REFERENCE_CLASS: &str = "reference";
/// The environment variable naming this machine's runner class.
pub const RUNNER_CLASS_ENV: &str = "EUC_VERIFY_RUNNER_CLASS";
/// The bench log the harness appends samples to (`euc_verify_harness::bench`).
pub const BENCH_LOG_ENV: &str = "EUC_VERIFY_BENCH_LOG";
/// The sample count passed to benchmarks.
pub const PERF_SAMPLES_ENV: &str = "EUC_VERIFY_PERF_SAMPLES";

/// This machine's runner class: `EUC_VERIFY_RUNNER_CLASS`, else [`REFERENCE_CLASS`].
pub fn runner_class() -> String {
    std::env::var(RUNNER_CLASS_ENV)
        .ok()
        .filter(|class| {
            crate::golden::GoldenKey::new("t", "v", "p", None, class.as_str())
                .validate()
                .is_ok()
        })
        .unwrap_or_else(|| REFERENCE_CLASS.to_string())
}

/// What a quantity measures. Values are kept in the dimension's base unit.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    /// Seconds.
    Time,
    /// Bytes.
    Bytes,
    /// Bytes per second.
    Rate,
    /// Bits per second.
    BitRate,
    Percent,
    Hertz,
    FramesPerSecond,
    /// A plain number, or a unit this parser does not know (kept in `unit`).
    Count,
}

/// A number with its unit, as a budget cell or a bench log states it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quantity {
    /// In the dimension's base unit.
    pub value: f64,
    pub dimension: Dimension,
    /// The unit as written, for people: `ms`, `MB`, `µs`.
    pub unit: String,
}

/// Words after a unit and `/` that make a rate per time, which [`Quantity::read_cell`] refuses
/// unless a `UNITS` name covers it (`MB/s`).
const TIME_WORDS: &[&str] = &[
    "s", "sec", "secs", "second", "seconds", "ms", "us", "µs", "μs", "ns", "min", "mins", "minute",
    "minutes", "h", "hr", "hour", "hours", "day", "days",
];

/// `(unit, dimension, factor to the base unit)`, longest first where prefixes overlap.
const UNITS: &[(&str, Dimension, f64)] = &[
    ("ns", Dimension::Time, 1e-9),
    ("µs", Dimension::Time, 1e-6),
    ("μs", Dimension::Time, 1e-6),
    ("us", Dimension::Time, 1e-6),
    ("ms", Dimension::Time, 1e-3),
    ("seconds", Dimension::Time, 1.0),
    ("second", Dimension::Time, 1.0),
    ("sec", Dimension::Time, 1.0),
    ("s", Dimension::Time, 1.0),
    ("minutes", Dimension::Time, 60.0),
    ("min", Dimension::Time, 60.0),
    ("hours", Dimension::Time, 3600.0),
    ("h", Dimension::Time, 3600.0),
    ("days", Dimension::Time, 86400.0),
    ("GiB/s", Dimension::Rate, 1_073_741_824.0),
    ("MiB/s", Dimension::Rate, 1_048_576.0),
    ("KiB/s", Dimension::Rate, 1024.0),
    ("GB/s", Dimension::Rate, 1e9),
    ("MB/s", Dimension::Rate, 1e6),
    ("KB/s", Dimension::Rate, 1e3),
    ("kB/s", Dimension::Rate, 1e3),
    ("B/s", Dimension::Rate, 1.0),
    ("Gbit/s", Dimension::BitRate, 1e9),
    ("Mbit/s", Dimension::BitRate, 1e6),
    ("kbit/s", Dimension::BitRate, 1e3),
    ("Gbps", Dimension::BitRate, 1e9),
    ("Mbps", Dimension::BitRate, 1e6),
    ("kbps", Dimension::BitRate, 1e3),
    ("GiB", Dimension::Bytes, 1_073_741_824.0),
    ("MiB", Dimension::Bytes, 1_048_576.0),
    ("KiB", Dimension::Bytes, 1024.0),
    ("GB", Dimension::Bytes, 1e9),
    ("MB", Dimension::Bytes, 1e6),
    ("KB", Dimension::Bytes, 1e3),
    ("kB", Dimension::Bytes, 1e3),
    ("B", Dimension::Bytes, 1.0),
    ("bytes", Dimension::Bytes, 1.0),
    ("%", Dimension::Percent, 1.0),
    ("kHz", Dimension::Hertz, 1e3),
    ("Hz", Dimension::Hertz, 1.0),
    ("fps", Dimension::FramesPerSecond, 1.0),
];

impl Quantity {
    /// `value` in `unit` (`"ms"`, `"MB"`): converted to the base unit. An unknown unit is a
    /// [`Dimension::Count`] with factor one.
    pub fn new(value: f64, unit: &str) -> Self {
        let unit = unit.trim();
        match UNITS.iter().find(|(name, _, _)| *name == unit) {
            Some((name, dimension, factor)) => Self {
                value: value * factor,
                dimension: dimension.clone(),
                unit: name.to_string(),
            },
            None => Self {
                value,
                dimension: Dimension::Count,
                unit: unit.to_string(),
            },
        }
    }

    /// The first number in a budget cell and the unit right after it: `"≤ 0.35 ms on 1 core"`
    /// is 0.35 ms, `"2,000"` is 2000, `"4.5 ms (triggers debris LOD)"` is 4.5 ms. Cells that
    /// offer alternatives (`"30 / 8 ns"`) or hold no number (`"—"`, `"Exact"`) give `None`.
    /// The first element of [`Quantity::parse_all`].
    pub fn parse_cell(cell: &str) -> Option<Self> {
        Self::parse_all(cell)?.into_iter().next()
    }

    /// Every number in a budget cell with the unit written after it, in order; `None` when
    /// the cell is refused ([`Quantity::read_cell`] says why).
    pub fn parse_all(cell: &str) -> Option<Vec<Self>> {
        Self::read_cell(cell).ok()
    }

    /// Every number in a budget cell with the unit written after it, in order, or why the
    /// cell is refused.
    ///
    /// - `**` is removed and tabs are spaces. A number straight after a letter (`p99`, `L2`,
    ///   `P3`) is a label and is skipped. `,` inside a number separates thousands.
    /// - A cell holding ` or `, or a `/` between two values (`1 ms / 2 ms`, `≤ 12 B / ≤ 25 B`,
    ///   `12/25 B`, after any `≤ ≥ < > =` and spaces), offers alternatives. A `/` before a word
    ///   is "per" (`≤ 0.05 ms / tick`, `4,096/tick`).
    /// - A range of two values (`2–4 ms`, `60-120 Hz`) gives neither number; a cell whose only
    ///   number is a range therefore reads as nothing.
    /// - The unit is the longest `UNITS` name after the number that is not followed by a
    ///   letter or a digit, or by a `/` that a letter does not follow. A unit followed by `/`
    ///   and a word is that unit per the word (`0.6 ms/tick`), unless the word is a time
    ///   (`1 GB/sec`, `2 ms/s`): such a rate is refused, as is a unit before `/` and a space.
    /// - Failing a unit, a `k` or `M` straight after the number and not followed by a letter
    ///   multiplies a count by 1,000 or 1,000,000 (`16k`, `25k/s`). Units are tried first, so
    ///   `kB`, `kHz` and `MB` are units.
    pub fn read_cell(cell: &str) -> Result<Vec<Self>, &'static str> {
        let cell = cell.replace("**", "").replace('\t', " ");
        let cell = cell.trim();
        if cell.contains(" or ") {
            return Err("it offers alternatives");
        }
        let label_at = |at: usize| {
            cell[..at]
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric())
        };
        let sign = |c: char| matches!(c, '≤' | '≥' | '<' | '>' | '=') || c.is_whitespace();
        // Alternatives anywhere in the cell: a `/` before a value (`1 ms typical / 5 ms worst`).
        if cell.match_indices('/').any(|(at, _)| {
            cell[at + 1..]
                .trim_start_matches(sign)
                .starts_with(|c: char| c.is_ascii_digit())
        }) {
            return Err("it offers alternatives");
        }
        let mut out = Vec::new();
        let mut pos = 0;
        let mut range_end = false;
        while let Some(offset) = cell[pos..].find(|c: char| c.is_ascii_digit()) {
            let start = pos + offset;
            let rest = &cell[start..];
            let end = rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
                .unwrap_or(rest.len());
            pos = start + end;
            let label = label_at(start);
            let tail = &rest[end..];
            // What follows the number, past spaces: a dash before a digit makes a range (labels
            // aside: `P3-4`). Alternatives (`/` before a value) are refused above, for the cell.
            let after_space = tail.trim_start();
            let dash = after_space
                .strip_prefix(['–', '-', '—'])
                .is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_ascii_digit()));
            let in_range = std::mem::replace(&mut range_end, dash);
            if label || in_range {
                continue;
            }
            if dash {
                // A range before the cell's first value would let a later number stand in for
                // it (`2–4 ms at 16 workers`); one after it is context (`≤ 2 ms at 60-120 Hz`).
                if out.is_empty() {
                    return Err("it is a range");
                }
                continue;
            }
            let number: String = rest[..end].chars().filter(|c| *c != ',').collect();
            let Ok(value) = number.trim_end_matches('.').parse::<f64>() else {
                continue;
            };
            let unit = UNITS
                .iter()
                .filter(|(name, _, _)| {
                    after_space.starts_with(name)
                        && !after_space[name.len()..]
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_alphanumeric())
                })
                .max_by_key(|(name, _, _)| name.len())
                .map(|(name, _, _)| *name);
            let quantity = match unit {
                Some(unit) => {
                    let past = &after_space[unit.len()..];
                    if let Some(per) = past.strip_prefix('/') {
                        let word: String = per.chars().take_while(|c| c.is_alphabetic()).collect();
                        if word.is_empty() {
                            return Err("a unit before `/` has no word after it");
                        }
                        if TIME_WORDS.contains(&word.as_str()) {
                            return Err("it is a rate per time that no unit names");
                        }
                    }
                    Self::new(value, unit)
                }
                None => {
                    let mut chars = tail.chars();
                    let scale = match chars.next() {
                        Some('k') => 1e3,
                        Some('M') => 1e6,
                        _ => 1.0,
                    };
                    if scale != 1.0 && !chars.next().is_some_and(|c| c.is_alphabetic()) {
                        Self::new(value * scale, "")
                    } else {
                        Self::new(value, "")
                    }
                }
            };
            out.push(quantity);
        }
        Ok(out)
    }

    /// Whether `other` measures the same thing in the same base unit.
    pub fn comparable(&self, other: &Quantity) -> bool {
        self.dimension == other.dimension
            && (self.dimension != Dimension::Count || self.unit == other.unit)
    }
}

/// One benchmark's budget and baseline samples.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerfBaseline {
    /// `crate::bench_name`; a second row naming the same bench gets `#2`.
    pub bench: String,
    /// The table's Metric cell.
    pub metric: String,
    /// The base unit values are in: `s`, `B`, `B/s`, `bit/s`, `%`, `Hz`, `fps`, or as written.
    pub unit: String,
    pub dimension: Dimension,
    pub target: Option<f64>,
    pub hard_limit: f64,
    /// Throughput-like budgets (`≥ 60 fps`): larger is better.
    #[serde(default)]
    pub higher_is_better: bool,
    /// Baseline samples from `main`, in the base unit. Empty until the perf role records them.
    #[serde(default)]
    pub samples: Vec<f64>,
    pub tolerance_pct: f64,
    /// The budget row this enforces: `docs/game-engine/modules/core/ecs.md#performance-budgets`.
    pub source_doc: String,
    /// The commit the samples come from, empty while there are none.
    #[serde(default)]
    pub updated_from: String,
}

/// One crate's baselines on one runner class.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BaselineFile {
    #[serde(rename = "crate")]
    pub krate: String,
    pub runner_class: String,
    pub baselines: Vec<PerfBaseline>,
}

impl BaselineFile {
    pub fn path(project_root: &Path, runner_class: &str, krate: &str) -> PathBuf {
        project_root
            .join(BASELINES_DIR)
            .join(runner_class)
            .join(format!("{krate}.json"))
    }

    /// The file, or `None` when it does not exist.
    pub fn load(path: &Path) -> Result<Option<Self>, VerifyError> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|err| VerifyError::parse(path, err)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(VerifyError::io(path, err)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), VerifyError> {
        let mut json =
            serde_json::to_string_pretty(self).map_err(|err| VerifyError::Perf(err.to_string()))?;
        json.push('\n');
        write_atomic(path, json.as_bytes())
    }
}

/// Every baseline under `<root>/verify/baselines/<class>/`, by bench.
pub fn load_baselines(
    project_root: &Path,
    runner_class: &str,
) -> Result<BTreeMap<String, PerfBaseline>, VerifyError> {
    let dir = project_root.join(BASELINES_DIR).join(runner_class);
    let mut out = BTreeMap::new();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(err) => return Err(VerifyError::io(&dir, err)),
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if let Some(file) = BaselineFile::load(&path)? {
            for baseline in file.baselines {
                out.insert(baseline.bench.clone(), baseline);
            }
        }
    }
    Ok(out)
}

/// What new samples mean against a baseline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum PerfVerdict {
    /// The median is past the hard limit. Fails whatever the history.
    HardLimitExceeded { median: f64, hard_limit: f64 },
    /// Worse than the baseline: p below the threshold and the median worse by more than the
    /// tolerance.
    Regressed { p: f64, pct: f64, median: f64 },
    /// Within the hard limit and not a significant change (or no baseline samples yet).
    Ok { median: f64, pct: Option<f64> },
    /// Better than the baseline by more than the tolerance, significantly.
    Improved { p: f64, pct: f64, median: f64 },
}

impl PerfVerdict {
    pub fn fails(&self) -> bool {
        matches!(
            self,
            PerfVerdict::HardLimitExceeded { .. } | PerfVerdict::Regressed { .. }
        )
    }
}

/// Judges `samples` (in the baseline's base unit) against `baseline`. `p_value` is
/// `verify.perf_p_value`; the tolerance is the baseline's.
pub fn compare_perf(baseline: &PerfBaseline, samples: &[f64], p_value: f64) -> PerfVerdict {
    let median = median(samples);
    let over = if baseline.higher_is_better {
        median < baseline.hard_limit
    } else {
        median > baseline.hard_limit
    };
    if over || !median.is_finite() {
        return PerfVerdict::HardLimitExceeded {
            median,
            hard_limit: baseline.hard_limit,
        };
    }
    if baseline.samples.len() < 2 || samples.len() < 2 {
        return PerfVerdict::Ok { median, pct: None };
    }
    let base = median_of(&baseline.samples);
    let pct = if base == 0.0 {
        0.0
    } else {
        (median - base) / base.abs() * 100.0
    };
    // "Worse" is larger, unless larger is better.
    let worse_pct = if baseline.higher_is_better { -pct } else { pct };
    let (p_greater, p_less) = mann_whitney(&baseline.samples, samples);
    let (p_worse, p_better) = if baseline.higher_is_better {
        (p_less, p_greater)
    } else {
        (p_greater, p_less)
    };
    if p_worse < p_value && worse_pct > baseline.tolerance_pct {
        PerfVerdict::Regressed {
            p: p_worse,
            pct: worse_pct,
            median,
        }
    } else if p_better < p_value && -worse_pct > baseline.tolerance_pct {
        PerfVerdict::Improved {
            p: p_better,
            pct: worse_pct,
            median,
        }
    } else {
        PerfVerdict::Ok {
            median,
            pct: Some(worse_pct),
        }
    }
}

/// The median of `values` (NaN for none).
pub fn median(values: &[f64]) -> f64 {
    median_of(values)
}

fn median_of(values: &[f64]) -> f64 {
    let mut sorted: Vec<f64> = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    match sorted.len() {
        0 => f64::NAN,
        n if n % 2 == 1 => sorted[n / 2],
        n => (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0,
    }
}

/// Mann-Whitney U test of `new` against `base`, by the normal approximation with a tie
/// correction and a continuity correction. Returns the one-sided p-values that `new` tends to be
/// greater, and that it tends to be less.
pub fn mann_whitney(base: &[f64], new: &[f64]) -> (f64, f64) {
    let (n1, n2) = (base.len() as f64, new.len() as f64);
    if base.is_empty() || new.is_empty() {
        return (1.0, 1.0);
    }
    let mut all: Vec<(f64, bool)> = base
        .iter()
        .map(|v| (*v, false))
        .chain(new.iter().map(|v| (*v, true)))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = all.len();
    let mut rank_new = 0.0;
    let mut ties = 0.0;
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j + 1 < n && all[j + 1].0 == all[i].0 {
            j += 1;
        }
        let rank = (i + j) as f64 / 2.0 + 1.0;
        let count = (j - i + 1) as f64;
        ties += count * count * count - count;
        rank_new += all[i..=j].iter().filter(|(_, is_new)| *is_new).count() as f64 * rank;
        i = j + 1;
    }
    let u_new = rank_new - n2 * (n2 + 1.0) / 2.0;
    let mean = n1 * n2 / 2.0;
    let total = n1 + n2;
    let variance = n1 * n2 / 12.0 * ((total + 1.0) - ties / (total * (total - 1.0)));
    if variance <= 0.0 {
        return (1.0, 1.0);
    }
    let sigma = variance.sqrt();
    let z_greater = (u_new - mean - 0.5) / sigma;
    let z_less = (mean - u_new - 0.5) / sigma;
    (upper_tail(z_greater), upper_tail(z_less))
}

/// P(Z > z) for a standard normal Z.
fn upper_tail(z: f64) -> f64 {
    0.5 * erfc(z / std::f64::consts::SQRT_2)
}

/// The complementary error function, to about 1.2e-7 relative (Numerical Recipes' `erfcc`).
fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let poly = -z * z - 1.265_512_23
        + t * (1.000_023_68
            + t * (0.374_091_96
                + t * (0.096_784_18
                    + t * (-0.186_288_06
                        + t * (0.278_868_07
                            + t * (-1.135_203_98
                                + t * (1.488_515_87 + t * (-0.822_152_23 + t * 0.170_872_77))))))));
    let r = t * poly.exp();
    if x >= 0.0 {
        r
    } else {
        2.0 - r
    }
}

/// One benchmark's samples from a bench log line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchSamples {
    pub bench: String,
    pub unit: String,
    pub samples: Vec<Option<f64>>,
}

impl BenchSamples {
    /// The samples in their dimension's base unit; a missing (non-finite) sample is infinity,
    /// which fails a hard limit.
    pub fn base_samples(&self) -> (Quantity, Vec<f64>) {
        let one = Quantity::new(1.0, &self.unit);
        let samples = self
            .samples
            .iter()
            .map(|v| v.map_or(f64::INFINITY, |v| v * one.value))
            .collect();
        (one, samples)
    }
}

/// Reads a bench log (one JSON object per line). Unreadable lines are skipped.
pub fn read_bench_log(text: &str) -> Vec<BenchSamples> {
    text.lines()
        .filter_map(|line| serde_json::from_str(line.trim()).ok())
        .collect()
}

/// A judged benchmark.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchVerdict {
    pub bench: String,
    pub verdict: Option<PerfVerdict>,
    /// Why there is no verdict, or what the verdict means, for people.
    pub detail: String,
    pub source_doc: Option<String>,
}

/// Judges every logged benchmark against `baselines` (this runner class) and `limits` (the
/// reference class, used for the hard limit when this class has no baseline). A benchmark
/// with no budget anywhere gets no verdict.
pub fn judge_benches(
    logged: &[BenchSamples],
    baselines: &BTreeMap<String, PerfBaseline>,
    limits: &BTreeMap<String, PerfBaseline>,
    p_value: f64,
) -> Vec<BenchVerdict> {
    logged
        .iter()
        .map(|bench| {
            let (unit, samples) = bench.base_samples();
            let found = baselines.get(&bench.bench).cloned().or_else(|| {
                limits.get(&bench.bench).cloned().map(|mut limit| {
                    // Another class's samples say nothing about this machine.
                    limit.samples.clear();
                    limit
                })
            });
            let Some(baseline) = found else {
                return BenchVerdict {
                    bench: bench.bench.clone(),
                    verdict: None,
                    detail: "no budget row names this benchmark".into(),
                    source_doc: None,
                };
            };
            if unit.dimension != baseline.dimension {
                return BenchVerdict {
                    bench: bench.bench.clone(),
                    verdict: None,
                    detail: format!(
                        "logged in {} but the budget is in {}",
                        bench.unit, baseline.unit
                    ),
                    source_doc: Some(baseline.source_doc),
                };
            }
            let verdict = compare_perf(&baseline, &samples, p_value);
            let detail = match &verdict {
                PerfVerdict::HardLimitExceeded { median, hard_limit } => format!(
                    "median {} is past the hard limit {}",
                    show(*median, &baseline.unit),
                    show(*hard_limit, &baseline.unit)
                ),
                PerfVerdict::Regressed { p, pct, median } => format!(
                    "median {} is {pct:.1}% worse than the baseline (p = {p:.4})",
                    show(*median, &baseline.unit)
                ),
                PerfVerdict::Improved { p, pct, median } => format!(
                    "median {} is {:.1}% better than the baseline (p = {p:.4})",
                    show(*median, &baseline.unit),
                    -pct
                ),
                PerfVerdict::Ok { median, .. } => format!(
                    "median {} within the hard limit {}",
                    show(*median, &baseline.unit),
                    show(baseline.hard_limit, &baseline.unit)
                ),
            };
            BenchVerdict {
                bench: bench.bench.clone(),
                verdict: Some(verdict),
                detail,
                source_doc: Some(baseline.source_doc),
            }
        })
        .collect()
}

/// A base-unit value for people: seconds as ms or µs when small.
fn show(value: f64, unit: &str) -> String {
    match unit {
        "s" if value.abs() < 1e-3 => format!("{:.3} µs", value * 1e6),
        "s" if value.abs() < 1.0 => format!("{:.3} ms", value * 1e3),
        _ => format!("{value:.4} {unit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn baseline(samples: Vec<f64>) -> PerfBaseline {
        PerfBaseline {
            bench: "euc_x::bench_y".into(),
            metric: "y".into(),
            unit: "s".into(),
            dimension: Dimension::Time,
            target: Some(0.010),
            hard_limit: 0.020,
            higher_is_better: false,
            samples,
            tolerance_pct: 5.0,
            source_doc: "docs/x.md#performance-budgets".into(),
            updated_from: String::new(),
        }
    }

    /// 15 samples spread evenly around `centre`, ±2%.
    fn around(centre: f64) -> Vec<f64> {
        (0..15)
            .map(|i| centre * (1.0 + (i as f64 - 7.0) * 0.003))
            .collect()
    }

    #[test]
    fn cells_parse_to_base_units() {
        let q = |cell: &str| Quantity::parse_cell(cell);
        let near = |cell: &str, value: f64| {
            let got = q(cell).unwrap().value;
            assert!((got - value).abs() <= 1e-12 * value.abs(), "{cell}: {got}");
        };
        near("≤ 0.35 ms on 1 core", 0.35e-3);
        assert_eq!(q("50 µs (equal)").unwrap().unit, "µs");
        near("4.5 ms (triggers debris LOD)", 4.5e-3);
        near("15 min p90", 900.0);
        assert_eq!(q("≤ 2,000").unwrap().value, 2000.0);
        assert_eq!(q("2,000").unwrap().dimension, Dimension::Count);
        near("≤ 256 MB", 256e6);
        assert_eq!(q("40 KiB/s").unwrap().dimension, Dimension::Rate);
        assert_eq!(q("≥ 60 fps").unwrap().dimension, Dimension::FramesPerSecond);
        assert_eq!(q("1 s").unwrap().value, 1.0);
        assert_eq!(q("2 sessions").unwrap().dimension, Dimension::Count);
        assert!(q("30 / 8 ns").is_none());
        assert!(q("—").is_none());
        assert!(q("p99 only").is_none());
        assert!(q("Exact").is_none());
    }

    #[test]
    fn budget_cells_tokenize() {
        let all = |cell: &str| Quantity::parse_all(cell);
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs().max(1e-30);
        let shape = |cell: &str, want: &[(f64, Dimension)]| {
            let got = all(cell).unwrap_or_else(|| panic!("{cell}: alternatives"));
            assert_eq!(got.len(), want.len(), "{cell}: {got:?}");
            for (q, (value, dimension)) in got.iter().zip(want) {
                assert!(close(q.value, *value), "{cell}: {got:?}");
                assert_eq!(&q.dimension, dimension, "{cell}: {got:?}");
            }
        };
        shape(
            "16k at ≤ 0.6 ms per tick",
            &[(16_000.0, Dimension::Count), (0.6e-3, Dimension::Time)],
        );
        shape(
            "≤ 4,096/tick within ≤ 0.35 ms",
            &[(4096.0, Dimension::Count), (0.35e-3, Dimension::Time)],
        );
        shape("25k/s", &[(25_000.0, Dimension::Count)]);
        assert_eq!(all("25k/s").unwrap()[0].unit, "");
        shape("≤ 2 kB", &[(2000.0, Dimension::Bytes)]);
        shape("≤ 1 MB", &[(1e6, Dimension::Bytes)]);
        shape("≥ 50k queries/s", &[(50_000.0, Dimension::Count)]);
        shape("≤ 20 kHz", &[(20e3, Dimension::Hertz)]);
        shape("2 Mbps", &[(2e6, Dimension::BitRate)]);
        shape("p99 ≤ 2 ms", &[(2e-3, Dimension::Time)]);
        shape("≤ 0.05 ms / tick", &[(0.05e-3, Dimension::Time)]);
        // A letter after `k` or `M` is a word, not a scale.
        shape("3 kittens", &[(3.0, Dimension::Count)]);
        assert!(all("≤ 150 ns / ≤ 200 ns").is_none());
        assert!(all("30 / 8 ns").is_none());
        assert!(all("1 ms or 2 ms").is_none());
        // Shapes the parser refuses rather than guesses at (reviews/ver12-pr314-review.md).
        assert!(all("<= 150 ns / <= 200 ns").is_none());
        assert!(all("≤ 150 ns\t/\t≤ 200 ns").is_none());
        assert!(all("12/25 B").is_none());
        assert!(all("2–4 ms").is_none());
        assert!(all("2 - 4 ms").is_none());
        shape("≤ 0.6 ms/tick", &[(0.6e-3, Dimension::Time)]);
        shape("40 KiB/s", &[(40.0 * 1024.0, Dimension::Rate)]);
        // B1: a unit per a time word is a rate no unit names; a bare `/` after a unit is unread.
        for cell in ["1 GB/sec", "10 B/second", "2 ms/s", "1 ms/µs", "1 ms/ tick"] {
            assert!(all(cell).is_none(), "{cell}");
        }
        // Ranges give neither number, with their own reason; a label is never half a range.
        assert_eq!(Quantity::read_cell("2–4 ms"), Err("it is a range"));
        shape("≤ 2 ms at 60-120 Hz", &[(2e-3, Dimension::Time)]);
        shape("≤ 1 ms (P3-4)", &[(1e-3, Dimension::Time)]);
        assert_eq!(
            Quantity::read_cell("12/25 B"),
            Err("it offers alternatives")
        );
        // B3: a `/` before a value anywhere in the cell is alternatives, not only after a value.
        for cell in [
            "1 ms typical / 5 ms worst",
            "1 ms p50 / 2 ms p99",
            "1–2 ms / 5 ms",
        ] {
            assert_eq!(
                Quantity::read_cell(cell),
                Err("it offers alternatives"),
                "{cell}"
            );
        }
        // B4: a range before the first value is refused, so no later number stands in for it.
        assert_eq!(
            Quantity::read_cell("2–4 ms at 16 workers"),
            Err("it is a range")
        );
        assert_eq!(all("—").unwrap(), []);
    }

    #[test]
    fn mann_whitney_matches_a_worked_example() {
        // Fully separated groups of five: U = 25, the most extreme value.
        let (greater, less) = mann_whitney(&[1.0, 2.0, 3.0, 4.0, 5.0], &[6.0, 7.0, 8.0, 9.0, 10.0]);
        // Normal approximation: z = (25 - 12.5 - 0.5) / sqrt(25 * 11 / 12) = 2.507.
        assert!((greater - 0.00609).abs() < 2e-4, "{greater}");
        assert!(less > 0.99);
        let (same, _) = mann_whitney(&[1.0; 15], &[1.0; 15]);
        assert_eq!(same, 1.0, "all ties: no evidence either way");
        assert!((erfc(0.0) - 1.0).abs() < 1e-7 && (erfc(1.0) - 0.157_299_2).abs() < 1e-6);
    }

    #[test]
    fn verdicts_follow_the_hard_limit_the_test_and_the_tolerance() {
        let base = baseline(around(0.010));
        assert_eq!(
            compare_perf(&base, &around(0.025), 0.01),
            PerfVerdict::HardLimitExceeded {
                median: median(&around(0.025)),
                hard_limit: 0.020
            }
        );
        assert!(matches!(
            compare_perf(&base, &around(0.0115), 0.01),
            PerfVerdict::Regressed { pct, p, .. } if pct > 14.0 && p < 0.001
        ));
        // 2% slower is significant but inside the 5% tolerance.
        assert!(matches!(
            compare_perf(&base, &around(0.0102), 0.01),
            PerfVerdict::Ok { pct: Some(pct), .. } if pct > 1.0 && pct < 5.0
        ));
        assert!(matches!(
            compare_perf(&base, &around(0.008), 0.01),
            PerfVerdict::Improved { pct, .. } if pct < -15.0
        ));
        // Ten percent slower but only three noisy samples: not significant.
        assert!(matches!(
            compare_perf(&base, &[0.009, 0.011, 0.013], 0.01),
            PerfVerdict::Ok { .. }
        ));
        // No baseline samples yet: only the hard limit applies.
        let fresh = baseline(Vec::new());
        assert!(matches!(
            compare_perf(&fresh, &around(0.019), 0.01),
            PerfVerdict::Ok { pct: None, .. }
        ));
        let mut throughput = baseline(around(100.0));
        throughput.higher_is_better = true;
        throughput.hard_limit = 50.0;
        assert!(compare_perf(&throughput, &around(40.0), 0.01).fails());
        assert!(matches!(
            compare_perf(&throughput, &around(80.0), 0.01),
            PerfVerdict::Regressed { .. }
        ));
    }

    #[test]
    fn bench_logs_judge_against_this_class_or_the_reference_limits() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = euc_verify_harness::bench::exclusive();
        let log = "{\"bench\":\"euc_x::bench_y\",\"unit\":\"ms\",\"samples\":[30,31,29]}\n\
                   not json\n\
                   {\"bench\":\"euc_x::bench_z\",\"unit\":\"ms\",\"samples\":[1]}\n";
        let logged = read_bench_log(log);
        assert_eq!(logged.len(), 2);
        let mut limits = BTreeMap::new();
        limits.insert("euc_x::bench_y".to_string(), baseline(around(0.010)));
        let verdicts = judge_benches(&logged, &BTreeMap::new(), &limits, 0.01);
        assert!(verdicts[0].verdict.as_ref().unwrap().fails());
        assert!(
            verdicts[0].detail.contains("30.000 ms"),
            "{}",
            verdicts[0].detail
        );
        assert!(verdicts[1].verdict.is_none());
    }
}
