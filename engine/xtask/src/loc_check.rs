//! `xtask loc-check` (UI-11): the missing-key lint over a game's string tables, the check a
//! game's build runs. `--strings` is a folder of locale folders (`strings/<locale>/*.ron`,
//! each named by its BCP-47 tag); `--source` names the source locale (`en` by default); every
//! `--rust` folder adds the ids its code passes to `LocKey::from_id` and `TextSource::key`
//! (REFL-06's scan). Every issue `euc_ui_core::lint_tables` finds is printed, and any error
//! fails the check. `xtask check-deps` (and so `ci`) runs it over the engine's fixture tables.

use std::path::{Path, PathBuf};

use euc_ui_core::{lint_tables, LocIssue, LocIssueKind, LocSeverity, StringTable};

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

/// Every `.ron` file under `dir`, sorted.
fn ron_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut entries: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            ron_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "ron") {
            out.push(path);
        }
    }
    Ok(())
}

/// One locale folder as one table. A file that is not a RON map of ids, or ids that collide,
/// is an error issue naming the file; entries that are not valid messages are kept for the lint.
fn read_locale(
    dir: &Path,
    locale: &str,
    issues: &mut Vec<LocIssue>,
) -> Result<StringTable, String> {
    let mut table = StringTable::new(locale);
    let mut files = Vec::new();
    ron_files(dir, &mut files)?;
    for file in files {
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        if let Err(err) = table.read_ron_lenient(&text) {
            let kind = LocIssueKind::Syntax(err.to_string());
            issues.push(LocIssue {
                locale: locale.to_string(),
                id: file.display().to_string(),
                severity: kind.severity(),
                kind,
            });
        }
    }
    Ok(table)
}

/// Runs the lint.
pub fn run(args: &Args) -> Result<Report, String> {
    let read = std::fs::read_dir(&args.strings)
        .map_err(|e| format!("loc-check: {}: {e}", args.strings.display()))?;
    let mut folders: Vec<PathBuf> = read
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    folders.sort();
    let mut issues = Vec::new();
    let mut source = None;
    let mut others = Vec::new();
    for folder in &folders {
        let locale = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let table = read_locale(folder, &locale, &mut issues)?;
        if locale == args.source {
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
    let mut scan = euc_knowledge::loc_ids::LocIdScan::new();
    for dir in &args.rust {
        scan.scan_rust(dir, dir)
            .map_err(|e| format!("loc-check: {}: {e}", dir.display()))?;
    }
    let code: Vec<String> = scan.keys.iter().map(|(_, site)| site.id.clone()).collect();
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
