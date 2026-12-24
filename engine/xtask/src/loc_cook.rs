//! `xtask loc-cook` (UI-34): a game's string tables cooked for shipping. It reads the folders
//! `loc-check` reads, stops on any lint error before a byte is written, and writes one
//! `<tag>.mloc` a locale and `locales.ron` into `--out` (a game's `content/loc`, which its cook
//! then packs). The work is `euc_loc_tools`; this is the command line and the code scan.

use std::collections::BTreeMap;
use std::path::PathBuf;

use euc_loc_tools::{cook, read_strings, write, CookError, CookInput};

use crate::loc_check::code_ids;

pub const USAGE: &str = "cargo run -p xtask -- loc-cook --strings <dir> --out <dir> [--rust <dir>]... [--source <locale>] [--ids] [--allow-missing <locale>]... [--name <locale>=<name>]...";

/// What to cook and where to.
#[derive(Debug, Default)]
pub struct Args {
    pub strings: PathBuf,
    pub out: PathBuf,
    pub rust: Vec<PathBuf>,
    pub source: String,
    pub ids: bool,
    pub allow_missing: Vec<String>,
    pub names: BTreeMap<String, String>,
}

/// Why the command failed, and its exit code: 1 for tables that do not cook, 2 for a command
/// or a folder that is wrong, as `loc-check` has it.
#[derive(Debug)]
pub struct Failure {
    pub text: String,
    pub code: i32,
}

fn usage(what: &str) -> Failure {
    Failure {
        text: format!("loc-cook: {what}\n{USAGE}"),
        code: 2,
    }
}

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Self, Failure> {
        let mut out = Args {
            source: "en".into(),
            ..Args::default()
        };
        let (mut strings, mut folder) = (None, None);
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--ids" {
                out.ids = true;
                continue;
            }
            match (arg.as_str(), args.next()) {
                ("--strings", Some(dir)) => strings = Some(PathBuf::from(dir)),
                ("--out", Some(dir)) => folder = Some(PathBuf::from(dir)),
                ("--rust", Some(dir)) => out.rust.push(PathBuf::from(dir)),
                ("--source", Some(locale)) => out.source = locale,
                ("--allow-missing", Some(locale)) => out.allow_missing.push(locale),
                ("--name", Some(pair)) => match pair.split_once('=') {
                    Some((locale, name)) if !name.is_empty() => {
                        out.names.insert(locale.to_string(), name.to_string());
                    }
                    _ => return Err(usage(&format!("--name {pair} is not <locale>=<name>"))),
                },
                (other, _) => return Err(usage(&format!("unknown argument {other}"))),
            }
        }
        out.strings = strings.ok_or_else(|| usage("--strings is required"))?;
        out.out = folder.ok_or_else(|| usage("--out is required"))?;
        Ok(out)
    }
}

/// Cooks and writes. The lines to print: each warning, each stale file and the summary.
pub fn run(args: &Args) -> Result<Vec<String>, Failure> {
    let wrong = |e: String| Failure {
        text: format!("loc-cook: {e}"),
        code: 2,
    };
    let input = CookInput {
        locales: read_strings(&args.strings).map_err(|e| wrong(e.to_string()))?,
        source: args.source.clone(),
        code_ids: code_ids(&args.rust).map_err(wrong)?,
        ids: args.ids,
        allow_missing: args.allow_missing.clone(),
        names: args.names.clone(),
    };
    let failed = |e: CookError| {
        let mut text = String::new();
        if let CookError::Lint(issues) = &e {
            for issue in issues {
                text.push_str(&format!("{issue}\n"));
            }
        }
        let code = match e {
            CookError::NoSource(_) | CookError::NoLocale(_) | CookError::Write { .. } => 2,
            _ => 1,
        };
        text.push_str(&format!("loc cook failed: {e}"));
        Failure { text, code }
    };
    let output = cook(&input).map_err(failed)?;
    let report = write(&output, &args.out).map_err(failed)?;
    let mut lines: Vec<String> = output.warnings.iter().map(|w| w.to_string()).collect();
    lines.extend(report.stale.iter().map(|path| {
        format!(
            "warning: {} is no locale's table; delete it",
            path.display()
        )
    }));
    let bytes: usize = output.files.iter().map(|f| f.bytes.len()).sum();
    lines.push(format!(
        "loc cook ok: {} locales, {} source ids, {bytes} bytes; {} files written, {} unchanged, {} warnings",
        input.locales.len(),
        output.strings,
        report.written.len(),
        report.unchanged,
        lines.len()
    ));
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_ui_core::{LocKey, LocaleSet, Strings, UiError};

    fn args(list: &[&str]) -> Result<Args, Failure> {
        Args::parse(list.iter().map(|a| (*a).to_string()).collect())
    }

    #[test]
    fn loc_cook_builds_the_fixtures() {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(crate::loc_check::FIXTURES);
        let dir = euc_verify_harness::scratch_dir("loc_cook_builds_the_fixtures");
        let out = dir.path().join("content/loc");
        let (strings, folder) = (fixtures.display().to_string(), out.display().to_string());
        let parsed = args(&[
            "--strings",
            &strings,
            "--out",
            &folder,
            "--name",
            "fr=Français",
        ])
        .unwrap();
        let lines = run(&parsed).unwrap();
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(lines[0].contains("5 locales, 5 source ids"), "{}", lines[0]);
        assert!(lines[0].contains("6 files written, 0 unchanged"));

        let read = |name: &str| std::fs::read(out.join(name)).unwrap();
        let set = LocaleSet::from_ron(&String::from_utf8(read("locales.ron")).unwrap()).unwrap();
        let tags: Vec<&str> = set.locales().iter().map(|l| l.tag.as_str()).collect();
        assert_eq!(tags, ["ar", "en", "fr", "ja", "ru"]);
        assert_eq!(set.locales()[2].name, "Français");
        let mut loaded = Strings::new();
        set.switch::<UiError>(&mut loaded, "ru", &mut |name| Ok(read(name)))
            .unwrap();
        let text = loaded.format(LocKey::from_id("fixture.items"), &[("count", 3u32.into())]);
        assert!(text.starts_with("3 ") && !text.contains("items"), "{text}");

        // A code id no table has stops it.
        let rust = dir.path().join("src");
        std::fs::create_dir_all(&rust).unwrap();
        std::fs::write(
            rust.join("lib.rs"),
            "fn label() -> LocKey { LocKey::from_id(\"fixture.code\") }\n",
        )
        .unwrap();
        let failed = run(&Args {
            rust: vec![rust],
            ..parsed
        })
        .unwrap_err();
        assert_eq!(failed.code, 1);
        assert!(failed.text.contains("error: en fixture.code: missing"));
    }

    #[test]
    fn loc_cook_refuses_a_wrong_command() {
        assert!(args(&["--strings", "s"]).is_err());
        assert!(args(&["--strings", "s", "--out"]).is_err());
        assert!(args(&["--strings", "s", "--out", "o", "--name", "fr"]).is_err());
        let ok = args(&[
            "--ids",
            "--strings",
            "s",
            "--out",
            "o",
            "--allow-missing",
            "de",
        ])
        .unwrap();
        assert!(ok.ids && ok.allow_missing == ["de"] && ok.source == "en");
        let missing = run(&args(&["--strings", "/no/such/folder", "--out", "o"]).unwrap());
        assert_eq!(missing.unwrap_err().code, 2);
    }
}
