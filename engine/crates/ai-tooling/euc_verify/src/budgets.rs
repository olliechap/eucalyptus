//! `budgets-sync`: every landed module's "Performance budgets" table, as perf baselines.
//!
//! A row whose "How measured" cell names a benchmark (`` `bench_*` ``) and whose hard limit is a
//! number becomes a [`PerfBaseline`] for `<crate>::<bench>` in
//! `verify/baselines/<class>/<crate>.json`, where the crate is the first one the spec's
//! `Crate(s)` row names. `--check` fails when a row has no baseline, when a baseline's limits
//! differ from its row, or when a baseline has no row. `--write` brings the files in line and
//! keeps recorded samples. Rows measured another way (a trace, CI wall time) or whose limit is
//! not a single number are listed, not enforced here.
//!
//! The target is read by unit (VER-12), from the numbers [`Quantity::parse_all`] finds in the
//! cell (`16k`, `25k/s` and `50k` are counts scaled by `k` or `M`). Against a hard limit that is
//! a count with no unit (`3×`, `8,000`), the target is the cell's only number, and it must have
//! no unit. Against a hard limit with a unit, it is the first number in a comparable unit, so
//! `16k at ≤ 0.6 ms per tick` against `1.0 ms` is 0.6 ms. A number without a unit never takes
//! the hard limit's. A target that cannot be read is `None`, the row is still enforced on its
//! hard limit, and the reason is a note in [`SyncReport::target_notes`] that never fails the
//! check.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::perf::{BaselineFile, Dimension, PerfBaseline, Quantity};
use crate::VerifyError;

/// The heading budgets live under.
pub const BUDGETS_HEADING: &str = "Performance budgets";

/// One row of a budgets table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BudgetRow {
    /// The spec, relative to the project root.
    pub doc: String,
    pub krate: String,
    pub metric: String,
    pub target: String,
    pub hard_limit: String,
    pub how_measured: String,
    /// `crate::bench_name`, when the row names a benchmark.
    pub bench: Option<String>,
}

impl BudgetRow {
    /// The baseline this row asks for, or why it has none.
    pub fn baseline(&self, tolerance_pct: f64) -> Result<PerfBaseline, String> {
        self.baseline_and_note(tolerance_pct)
            .map(|(baseline, _)| baseline)
    }

    /// Whether this row's hard limit cell gives no single number.
    fn hard_limit_unread(&self) -> bool {
        Quantity::parse_cell(&self.hard_limit).is_none()
    }

    /// The baseline, and why its target was not read when it was refused.
    fn baseline_and_note(
        &self,
        tolerance_pct: f64,
    ) -> Result<(PerfBaseline, Option<String>), String> {
        let bench = self
            .bench
            .clone()
            .ok_or_else(|| "measured without a benchmark".to_string())?;
        let hard = Quantity::parse_cell(&self.hard_limit)
            .ok_or_else(|| format!("hard limit {:?} is not a single number", self.hard_limit))?;
        let (target, note) = match read_target(&self.target, &hard) {
            Ok(target) => (Some(target.value), None),
            Err(why) => (None, Some(why)),
        };
        let higher_is_better = {
            let t = self.target.trim_start();
            t.starts_with('≥') || t.starts_with(">=")
        };
        Ok((
            PerfBaseline {
                bench,
                metric: self.metric.clone(),
                unit: base_unit(&hard),
                dimension: hard.dimension.clone(),
                target,
                hard_limit: hard.value,
                higher_is_better,
                samples: Vec::new(),
                tolerance_pct,
                source_doc: format!("{}#performance-budgets", self.doc),
                updated_from: String::new(),
            },
            note,
        ))
    }
}

/// The target rule (VER-12). When the hard limit is a count with no unit (`3×`, `8,000`,
/// `25k/s`), the target is the cell's only number, and it must have no unit. When the hard
/// limit has a unit, the target is the first number whose unit is comparable to it. A number
/// without a unit never takes the hard limit's unit. Anything else is refused, with why.
fn read_target(cell: &str, hard: &Quantity) -> Result<Quantity, String> {
    let numbers = Quantity::read_cell(cell)?;
    if hard.dimension == Dimension::Count && hard.unit.is_empty() {
        return match numbers.as_slice() {
            [only] if only.dimension == Dimension::Count && only.unit.is_empty() => {
                Ok(only.clone())
            }
            [] => Err("it holds no number".into()),
            [_] => Err("its number has a unit and the hard limit has none".into()),
            _ => Err("it holds several numbers and the hard limit has no unit".into()),
        };
    }
    numbers
        .into_iter()
        .find(|q| q.comparable(hard))
        .ok_or_else(|| {
            format!(
                "no number in it is in the hard limit's unit ({})",
                hard.unit
            )
        })
}

fn base_unit(q: &Quantity) -> String {
    match q.dimension {
        Dimension::Time => "s".into(),
        Dimension::Bytes => "B".into(),
        Dimension::Rate => "B/s".into(),
        Dimension::BitRate => "bit/s".into(),
        Dimension::Percent => "%".into(),
        Dimension::Hertz => "Hz".into(),
        Dimension::FramesPerSecond => "fps".into(),
        Dimension::Count => q.unit.clone(),
    }
}

/// The rows of the "Performance budgets" table in `text`. Tables with other headers are
/// ignored; a header row must start `| Metric | Target | Hard limit |`.
pub fn parse_budget_table(doc: &str, krate: &str, text: &str) -> Vec<BudgetRow> {
    let mut rows = Vec::new();
    let mut in_section = false;
    let mut columns: Option<[usize; 4]> = None;
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            in_section = heading.trim() == BUDGETS_HEADING;
            columns = None;
            continue;
        }
        if !in_section {
            continue;
        }
        let Some(cells) = cells(line) else {
            columns = None;
            continue;
        };
        let lower: Vec<String> = cells.iter().map(|c| c.to_lowercase()).collect();
        if let (Some(metric), Some(target), Some(hard)) = (
            lower.iter().position(|c| c == "metric"),
            lower.iter().position(|c| c == "target"),
            lower.iter().position(|c| c == "hard limit"),
        ) {
            let how = lower
                .iter()
                .position(|c| c.starts_with("how measured"))
                .unwrap_or(usize::MAX);
            columns = Some([metric, target, hard, how]);
            continue;
        }
        if cells
            .iter()
            .all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
        {
            continue;
        }
        let Some([metric, target, hard, how]) = columns else {
            continue;
        };
        let get = |i: usize| cells.get(i).map(|c| c.to_string()).unwrap_or_default();
        let how_measured = get(how);
        let bench = how_measured
            .split('`')
            .skip(1)
            .step_by(2)
            .find(|name| {
                name.starts_with("bench_")
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
            .map(|name| {
                let id = format!("{krate}::{name}");
                let count = seen.entry(id.clone()).or_insert(0);
                *count += 1;
                if *count == 1 {
                    id
                } else {
                    format!("{id}#{count}")
                }
            });
        rows.push(BudgetRow {
            doc: doc.to_string(),
            krate: krate.to_string(),
            metric: get(metric),
            target: get(target),
            hard_limit: get(hard),
            how_measured,
            bench,
        });
    }
    rows
}

/// `| a | b |` as `["a", "b"]`.
fn cells(line: &str) -> Option<Vec<&str>> {
    let inner = line.trim().strip_prefix('|')?.strip_suffix('|')?;
    Some(inner.split('|').map(str::trim).collect())
}

/// Every landed module's budget rows: specs whose status says they are started, under their
/// first crate.
pub fn landed_rows(project_root: &Path) -> Result<Vec<BudgetRow>, VerifyError> {
    let specs = euc_knowledge::load_modules(project_root)
        .map_err(|err| VerifyError::io(&project_root.join(euc_knowledge::MODULES_DIR), err))?;
    let mut rows = Vec::new();
    for spec in specs {
        if !spec.started() {
            continue;
        }
        let Some(krate) = spec.crates.first() else {
            continue;
        };
        let path = project_root.join(&spec.path);
        let text = std::fs::read_to_string(&path).map_err(|err| VerifyError::io(&path, err))?;
        let doc = spec.path.to_string_lossy().replace('\\', "/");
        rows.extend(parse_budget_table(&doc, krate, &text));
    }
    Ok(rows)
}

/// What a sync found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncReport {
    /// Rows enforced by a baseline.
    pub enforced: usize,
    /// Rows not enforced here, with why: `doc: metric: reason`.
    pub unenforced: Vec<String>,
    /// What does not match: a missing or stale baseline, or a baseline without a row.
    pub problems: Vec<String>,
    /// Files written by `--write`.
    pub written: Vec<String>,
    /// Targets not read, as `doc: bench: target "cell" not read: reason`. They never fail
    /// the check.
    #[serde(default)]
    pub target_notes: Vec<String>,
    /// Bench rows whose hard limit is not read, as `doc: bench: hard limit "cell" not read`.
    /// They are not enforced here and never fail the check; a row that had a baseline and
    /// loses its hard limit still fails, as an orphan baseline.
    #[serde(default)]
    pub limit_notes: Vec<String>,
}

/// Compares the baseline files of `runner_class` with the budget rows; with `write`, rewrites
/// the files to match (keeping samples and their commit).
pub fn budgets_sync(
    project_root: &Path,
    rows: &[BudgetRow],
    runner_class: &str,
    tolerance_pct: f64,
    write: bool,
) -> Result<SyncReport, VerifyError> {
    let mut report = SyncReport::default();
    let mut wanted: BTreeMap<String, Vec<PerfBaseline>> = BTreeMap::new();
    for row in rows {
        match row.baseline_and_note(tolerance_pct) {
            Ok((baseline, note)) => {
                if let Some(why) = note {
                    report.target_notes.push(format!(
                        "{}: {}: target {:?} not read: {why}",
                        row.doc, baseline.bench, row.target
                    ));
                }
                report.enforced += 1;
                wanted.entry(row.krate.clone()).or_default().push(baseline);
            }
            Err(why) => {
                if let Some(bench) = &row.bench
                    && row.hard_limit_unread()
                {
                    report.limit_notes.push(format!(
                        "{}: {bench}: hard limit {:?} not read",
                        row.doc, row.hard_limit
                    ));
                }
                report
                    .unenforced
                    .push(format!("{}: {}: {why}", row.doc, row.metric))
            }
        }
    }
    // Crates with a file but no rows any more.
    let dir = project_root
        .join(crate::perf::BASELINES_DIR)
        .join(runner_class);
    let mut crates: BTreeSet<String> = wanted.keys().cloned().collect();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                crates.insert(stem.to_string());
            }
        }
    }
    for krate in crates {
        let path = BaselineFile::path(project_root, runner_class, &krate);
        let existing = BaselineFile::load(&path)?;
        let have: BTreeMap<String, PerfBaseline> = existing
            .iter()
            .flat_map(|file| file.baselines.iter().cloned())
            .map(|b| (b.bench.clone(), b))
            .collect();
        let rows = wanted.remove(&krate).unwrap_or_default();
        let mut next = Vec::new();
        let mut changed = existing.is_none() && !rows.is_empty();
        for mut row in rows {
            match have.get(&row.bench) {
                None => {
                    report
                        .problems
                        .push(format!("{}: no baseline ({})", row.bench, row.source_doc));
                    changed = true;
                }
                Some(old) => {
                    if !same_limits(old, &row) {
                        report.problems.push(format!(
                            "{}: the baseline's limits differ from {}",
                            row.bench, row.source_doc
                        ));
                        changed = true;
                    }
                    if old.dimension == row.dimension {
                        row.samples = old.samples.clone();
                        row.updated_from = old.updated_from.clone();
                    }
                }
            }
            next.push(row);
        }
        let row_benches: BTreeSet<&String> = next.iter().map(|b| &b.bench).collect();
        for bench in have.keys() {
            if !row_benches.contains(bench) {
                report.problems.push(format!(
                    "{bench}: a baseline in {} with no budget row",
                    path.display()
                ));
                changed = true;
            }
        }
        if write && changed {
            if next.is_empty() {
                std::fs::remove_file(&path).map_err(|err| VerifyError::io(&path, err))?;
            } else {
                BaselineFile {
                    krate: krate.clone(),
                    runner_class: runner_class.to_string(),
                    baselines: next,
                }
                .save(&path)?;
            }
            report.written.push(
                path.strip_prefix(project_root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    if write {
        report.problems.clear();
    }
    Ok(report)
}

fn same_limits(a: &PerfBaseline, b: &PerfBaseline) -> bool {
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1e-30);
    a.dimension == b.dimension
        && a.unit == b.unit
        && close(a.hard_limit, b.hard_limit)
        && match (a.target, b.target) {
            (Some(x), Some(y)) => close(x, y),
            (None, None) => true,
            _ => false,
        }
        && a.higher_is_better == b.higher_is_better
        && a.metric == b.metric
        && a.source_doc == b.source_doc
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "# X\n\n## Performance budgets\n\nIntro.\n\n\
| Metric | Target | Hard limit | How measured |\n|---|---|---|---|\n\
| Spawn 100k | ≤ 3 ms | 6 ms | `bench_spawn_batch` |\n\
| Same, cold | ≤ 4 ms | 8 ms | `bench_spawn_batch` |\n\
| Frame | ≤ 1.5 ms | 2.5 ms | Tracy `euc.x` |\n\
| Noise | ≤ 15 ns / ≤ 4 ns | 30 / 8 ns | `bench_noise` |\n\
| Throughput | ≥ 60 fps | 30 fps | `bench_fps` |\n\n## Next\n\n\
| Metric | Target | Hard limit | How measured |\n|---|---|---|---|\n| Other | 1 ms | 2 ms | `bench_other` |\n";

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc_verify_budgets_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn only_the_budgets_table_is_read_and_repeated_benches_are_numbered() {
        let rows = parse_budget_table("docs/x.md", "euc_x", SPEC);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].bench.as_deref(), Some("euc_x::bench_spawn_batch"));
        assert_eq!(rows[1].bench.as_deref(), Some("euc_x::bench_spawn_batch#2"));
        assert_eq!(rows[2].bench, None);
        let first = rows[0].baseline(5.0).unwrap();
        assert!((first.hard_limit - 6e-3).abs() < 1e-15);
        assert!((first.target.unwrap() - 3e-3).abs() < 1e-15);
        assert_eq!(first.unit, "s");
        assert!(rows[2].baseline(5.0).is_err(), "a trace is not a bench");
        assert!(rows[3].baseline(5.0).is_err(), "two limits in one cell");
        assert!(rows[4].baseline(5.0).unwrap().higher_is_better);
    }

    #[test]
    fn check_finds_missing_stale_and_orphan_baselines_and_write_fixes_them() {
        let root = temp("sync");
        let rows = parse_budget_table("docs/x.md", "euc_x", SPEC);
        let report = budgets_sync(&root, &rows, "reference", 5.0, false).unwrap();
        assert_eq!(report.enforced, 3);
        assert_eq!(report.unenforced.len(), 2);
        assert_eq!(report.problems.len(), 3, "{:?}", report.problems);
        let written = budgets_sync(&root, &rows, "reference", 5.0, true).unwrap();
        assert_eq!(written.written, ["verify/baselines/reference/euc_x.json"]);
        assert!(budgets_sync(&root, &rows, "reference", 5.0, false)
            .unwrap()
            .problems
            .is_empty());

        // Samples recorded on main survive a sync; a changed limit is stale; a removed row is an
        // orphan.
        let path = BaselineFile::path(&root, "reference", "euc_x");
        let mut file = BaselineFile::load(&path).unwrap().unwrap();
        file.baselines[0].samples = vec![0.003, 0.0031];
        file.baselines[0].hard_limit = 7e-3;
        file.save(&path).unwrap();
        let mut fewer = rows.clone();
        fewer.remove(4);
        let report = budgets_sync(&root, &fewer, "reference", 5.0, false).unwrap();
        assert_eq!(report.problems.len(), 2, "{:?}", report.problems);
        budgets_sync(&root, &fewer, "reference", 5.0, true).unwrap();
        let file = BaselineFile::load(&path).unwrap().unwrap();
        assert_eq!(file.baselines.len(), 2);
        assert!((file.baselines[0].hard_limit - 6e-3).abs() < 1e-15);
        assert_eq!(file.baselines[0].samples, [0.003, 0.0031]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// One budgets table of `(target, hard limit)` rows, each measured by its own bench.
    fn fixture(rows: &[(&str, &str)]) -> Vec<BudgetRow> {
        let mut spec = String::from(
            "# X\n\n## Performance budgets\n\n| Metric | Target | Hard limit | How measured |\n|---|---|---|---|\n",
        );
        for (i, (target, hard)) in rows.iter().enumerate() {
            spec.push_str(&format!("| Row {i} | {target} | {hard} | `bench_{i}` |\n"));
        }
        parse_budget_table("docs/x.md", "euc_x", &spec)
    }

    #[test]
    fn targets_take_the_hard_limits_unit() {
        let cases: &[(&str, &str, Option<f64>)] = &[
            ("16k at ≤ 0.6 ms per tick", "1.0 ms", Some(0.6e-3)),
            ("≤ 4,096/tick within ≤ 0.35 ms", "0.5 ms", Some(0.35e-3)),
            ("≤ 0.35 ms for ≤ 4,096 rays/tick", "0.5 ms", Some(0.35e-3)),
            ("≤ 2× platform cost", "3×", Some(2.0)),
            ("≤ 1.6× slower", "2.5×", Some(1.6)),
            ("≤ 20× slower", "40×", Some(20.0)),
            ("4,000", "8,000", Some(4000.0)),
            ("2,000", "4,000", Some(2000.0)),
            ("≥ 50k queries/s", "25k/s", Some(50_000.0)),
            ("4 at 16", "1 ms", None),
            ("≤ 2 MB", "1 ms", None),
            ("≤ 3", "6 ms", None),
            ("≥ 60 fps", "30 fps", Some(60.0)),
        ];
        let pairs: Vec<(&str, &str)> = cases.iter().map(|(t, h, _)| (*t, *h)).collect();
        let rows = fixture(&pairs);
        assert_eq!(rows.len(), cases.len());
        for (row, (target, hard, want)) in rows.iter().zip(cases) {
            let baseline = row.baseline(5.0).unwrap();
            let hard_limit = Quantity::parse_cell(hard).unwrap().value;
            assert!(
                (baseline.hard_limit - hard_limit).abs() <= 1e-12 * hard_limit,
                "{target}"
            );
            match (baseline.target, want) {
                (Some(got), Some(want)) => {
                    assert!((got - want).abs() <= 1e-12 * want, "{target}: {got}")
                }
                (None, None) => {}
                (got, want) => panic!("{target} against {hard}: {got:?}, wanted {want:?}"),
            }
        }
        assert_eq!(rows[8].baseline(5.0).unwrap().hard_limit, 25_000.0);
        assert!(rows[12].baseline(5.0).unwrap().higher_is_better);

        let root = temp("targets");
        budgets_sync(&root, &rows, "reference", 5.0, true).unwrap();
        let report = budgets_sync(&root, &rows, "reference", 5.0, false).unwrap();
        assert!(
            report.problems.is_empty(),
            "notes alone are no problem: {report:?}"
        );
        assert_eq!(
            report.enforced,
            cases.len(),
            "a refused target keeps its hard limit"
        );
        assert_eq!(
            report.target_notes,
            [
                "docs/x.md: euc_x::bench_9: target \"4 at 16\" not read: no number in it is in the hard limit's unit (ms)",
                "docs/x.md: euc_x::bench_10: target \"≤ 2 MB\" not read: no number in it is in the hard limit's unit (ms)",
                "docs/x.md: euc_x::bench_11: target \"≤ 3\" not read: no number in it is in the hard limit's unit (ms)",
            ]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_bench_row_whose_hard_limit_is_not_read_is_a_note() {
        let rows = fixture(&[("≤ 1 ms", "1–2 ms"), ("≤ 1 ms", "2 ms")]);
        let root = temp("limits");
        budgets_sync(&root, &rows, "reference", 5.0, true).unwrap();
        let report = budgets_sync(&root, &rows, "reference", 5.0, false).unwrap();
        assert!(report.problems.is_empty(), "{report:?}");
        assert_eq!((report.enforced, report.unenforced.len()), (1, 1));
        assert_eq!(
            report.limit_notes,
            ["docs/x.md: euc_x::bench_0: hard limit \"1–2 ms\" not read"]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_landed_target_is_past_its_hard_limit() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        for row in landed_rows(&root).unwrap() {
            let Ok(baseline) = row.baseline(5.0) else {
                continue;
            };
            let Some(target) = baseline.target else {
                continue;
            };
            let within = if baseline.higher_is_better {
                target >= baseline.hard_limit
            } else {
                target <= baseline.hard_limit
            };
            assert!(
                within,
                "{}: {}: target {:?} reads {target} {}, past the hard limit {:?} ({})",
                row.doc,
                baseline.bench,
                row.target,
                baseline.unit,
                row.hard_limit,
                baseline.hard_limit
            );
        }
    }

    #[test]
    fn the_project_specs_parse() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let rows = landed_rows(&root).unwrap();
        assert!(rows.len() > 50, "{} rows", rows.len());
        let flip = rows
            .iter()
            .find(|row| row.bench.as_deref() == Some("euc_verify::bench_flip"))
            .expect("the verification spec's FLIP row");
        let baseline = flip.baseline(5.0).unwrap();
        assert!((baseline.hard_limit - 0.4).abs() < 1e-12);
        assert!((baseline.target.unwrap() - 0.15).abs() < 1e-12);
        let read = |bench: &str| {
            rows.iter()
                .find(|row| row.bench.as_deref() == Some(bench))
                .unwrap_or_else(|| panic!("{bench}"))
                .baseline(5.0)
                .unwrap()
        };
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b;
        let projectiles = read("euc_gameplay::bench_projectiles");
        assert!(
            close(projectiles.target.unwrap(), 0.6e-3),
            "{projectiles:?}"
        );
        let nav = read("euc_nav::bench_path_throughput");
        assert_eq!((nav.target, nav.hard_limit), (Some(50_000.0), 25_000.0));
        let weather = read("euc_weather::bench_regions");
        assert!(close(weather.target.unwrap(), 0.05e-3), "{weather:?}");
    }
}
