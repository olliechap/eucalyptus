//! `xtask loc-check` (UI-11): the missing-key lint over a game's string tables, the check a
//! game's build runs. `--strings` is a folder of locale folders (`strings/<locale>/*.ron`,
//! each named by its BCP-47 tag); `--source` names the source locale (`en` by default); every
//! `--rust` folder adds the ids its code passes to `LocKey::from_id` and `TextSource::key`
//! (REFL-06's scan). Every issue `euc_ui_core::lint_tables` finds is printed, and any error
//! fails the check. `xtask check-deps` (and so `ci`) runs it over the engine's fixture tables.

use std::path::{Path, PathBuf};

use euc_loc_tools::{read_strings, ReadError};
use euc_ui_core::{lint_tables, LocIssue, LocSeverity, StringTable};

pub const USAGE: &str =
    "cargo run -p xtask -- loc-check --strings <dir> [--rust <dir>]... [--source <locale>]";

/// The fixture tables `check-deps` lints, under the workspace root.
pub const FIXTURES: &str = "crates/gameplay/euc_ui_core/tests/fixtures/strings";

/// What to check.
#[derive(Debug, Default)]
pub struct Args {
    pub strings: PathBuf,
    pub rust: Vec<PathBuf>,
    pub source: String,
}

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Args {
            source: "en".into(),
            ..Args::default()
        };
        let mut strings = None;
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match (arg.as_str(), args.next()) {
                ("--strings", Some(dir)) => strings = Some(PathBuf::from(dir)),
                ("--rust", Some(dir)) => out.rust.push(PathBuf::from(dir)),
                ("--source", Some(locale)) => out.source = locale,
                (other, _) => return Err(format!("loc-check: unknown argument {other}\n{USAGE}")),
            }
        }
        out.strings =
            strings.ok_or_else(|| format!("loc-check: --strings is required\n{USAGE}"))?;
        Ok(out)
    }
}

/// Everything one check found.
#[derive(Debug)]
pub struct Report {
    pub issues: Vec<LocIssue>,
    pub locales: usize,
    pub ids: usize,
    pub code_ids: usize,
}

impl Report {
    pub fn errors(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == LocSeverity::Error)
            .count()
    }
}

/// The ids the code under each of `dirs` names (REFL-06's scan), in key order.
pub fn code_ids(dirs: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut scan = euc_knowledge::loc_ids::LocIdScan::new();
    for dir in dirs {
        scan.scan_rust(dir, dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(scan.keys.iter().map(|(_, site)| site.id.clone()).collect())
}

/// Runs the lint.
pub fn run(args: &Args) -> Result<Report, String> {
    let folders = read_strings(&args.strings).map_err(|e| match e {
        ReadError::Root { .. } => format!("loc-check: {e}"),
        ReadError::Inside { .. } => e.to_string(),
    })?;
    let mut issues = Vec::new();
    let mut source = None;
    let mut others = Vec::new();
    for folder in &folders {
        let table = folder.table(&mut issues);
        if folder.locale == args.source {
            source = Some(table);
        } else {
            others.push(table);
        }
    }
    let source = source.ok_or_else(|| {
        format!(
            "loc-check: no source locale folder {} under {}",
            args.source,
            args.strings.display()
        )
    })?;
    let code = code_ids(&args.rust).map_err(|e| format!("loc-check: {e}"))?;
    let code: Vec<&str> = code.iter().map(String::as_str).collect();
    let refs: Vec<&StringTable> = others.iter().collect();
    issues.extend(lint_tables(&source, &refs, &code));
    Ok(Report {
        issues,
        locales: folders.len(),
        ids: source.len(),
        code_ids: code.len(),
    })
}

/// The one-line summary.
pub fn summary(report: &Report) -> String {
    format!(
        "{} locales, {} source ids, {} ids from code; {} errors, {} warnings",
        report.locales,
        report.ids,
        report.code_ids,
        report.errors(),
        report.issues.len() - report.errors()
    )
}

/// `check-deps`' step: the engine's fixture tables lint without an error.
pub fn check_fixtures(root: &Path) -> Result<(), String> {
    let args = Args {
        strings: root.join(FIXTURES),
        source: "en".into(),
        ..Args::default()
    };
    let report = run(&args)?;
    if report.errors() == 0 {
        return Ok(());
    }
    let mut lines: Vec<String> = report.issues.iter().map(|i| i.to_string()).collect();
    lines.push(format!("loc check failed: {}", summary(&report)));
    Err(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_ui_core::LocIssueKind;

    fn workspace() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    #[test]
    fn loc_check_passes_on_the_fixtures() {
        let args = Args::parse(vec![
            "--strings".into(),
            workspace().join(FIXTURES).display().to_string(),
        ])
        .unwrap();
        let report = run(&args).unwrap();
        assert_eq!(report.locales, 5);
        assert_eq!(report.ids, 5);
        assert!(report.issues.is_empty(), "{:#?}", report.issues);
        check_fixtures(&workspace()).unwrap();
    }

    #[test]
    fn loc_check_fails_on_a_missing_key() {
        let dir = euc_verify_harness::scratch_dir("loc_check_fails_on_a_missing_key");
        let strings = dir.path().join("strings");
        for (locale, text) in [
            ("en", r#"{"demo.a": "A", "demo.b": "B {$n :integer}"}"#),
            ("fr", r#"{"demo.a": "A"}"#),
        ] {
            std::fs::create_dir_all(strings.join(locale)).unwrap();
            std::fs::write(strings.join(locale).join("demo.ron"), text).unwrap();
        }
        let rust = dir.path().join("src");
        std::fs::create_dir_all(&rust).unwrap();
        std::fs::write(
            rust.join("lib.rs"),
            "fn label() -> LocKey { LocKey::from_id(\"demo.code\") }\n",
        )
        .unwrap();
        let args = Args::parse(vec![
            "--strings".into(),
            strings.display().to_string(),
            "--rust".into(),
            rust.display().to_string(),
        ])
        .unwrap();
        let report = run(&args).unwrap();
        let missing: Vec<(&str, &str)> = report
            .issues
            .iter()
            .filter(|i| i.kind == LocIssueKind::MissingKey)
            .map(|i| (i.locale.as_str(), i.id.as_str()))
            .collect();
        assert_eq!(
            missing,
            [("en", "demo.code"), ("fr", "demo.b"), ("fr", "demo.code")]
        );
        assert_eq!(report.errors(), 3);
        assert!(Args::parse(vec!["--rust".into(), "x".into()]).is_err());
        let no_source = Args {
            source: "de".into(),
            ..args
        };
        assert!(run(&no_source).is_err());
    }
}
