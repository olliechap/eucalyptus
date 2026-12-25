//! `xtask loc-lift` (UI-47): moves a game's UI text out of its code and into its string table.
//! A game that starts with `TextSource::Raw("Play".into())` runs this before it is translated:
//! each such literal becomes `TextSource::key("menu.play")`, and the text goes to the source
//! locale's table under that id.
//!
//! Without `--write` it only prints what it would do. Text with no letter in it (`100`, `:`) is
//! data and stays. Text built with `format!` is listed and left: its values have to become named
//! arguments, which needs a person's names. Code under `#[cfg(test)]` and `#[test]` is skipped.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use euc_loc_tools::read_strings;
use euc_ui_core::StringTable;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;

pub const USAGE: &str = "cargo run -p xtask -- loc-lift --rust <dir>... --strings <dir> [--source <locale>] [--prefix <id>] [--write]";

/// What to lift and where to.
#[derive(Debug, Default)]
pub struct Args {
    pub rust: Vec<PathBuf>,
    pub strings: PathBuf,
    pub source: String,
    /// Put in front of every id, such as `game`.
    pub prefix: String,
    pub write: bool,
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
            if arg == "--write" {
                out.write = true;
                continue;
            }
            match (arg.as_str(), args.next()) {
                ("--rust", Some(dir)) => out.rust.push(PathBuf::from(dir)),
                ("--strings", Some(dir)) => strings = Some(PathBuf::from(dir)),
                ("--source", Some(locale)) => out.source = locale,
                ("--prefix", Some(id)) if !slug(&id).is_empty() => out.prefix = slug(&id),
                (other, _) => return Err(format!("loc-lift: unknown argument {other}\n{USAGE}")),
            }
        }
        out.strings = strings.ok_or_else(|| format!("loc-lift: --strings is required\n{USAGE}"))?;
        if out.rust.is_empty() {
            return Err(format!("loc-lift: --rust is required\n{USAGE}"));
        }
        Ok(out)
    }
}

/// What one run did, or would do.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// Each new id with its text, as the table holds it.
    pub strings: BTreeMap<String, String>,
    /// Literals replaced.
    pub lifted: usize,
    /// `path:line` of each text that needs a person.
    pub left: Vec<String>,
    /// The table written, and the source files changed.
    pub wrote: Vec<PathBuf>,
}

/// One `TextSource::Raw(..)` with a literal in it.
struct Site {
    /// The whole call.
    at: Range<usize>,
    text: String,
}

#[derive(Default)]
struct Finder {
    sites: Vec<Site>,
    left: Vec<usize>,
}

fn is_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg") && a.parse_args::<syn::Ident>().is_ok_and(|i| i == "test"))
    })
}

/// The string literal in `"x"`, `"x".into()`, `"x".to_string()`, `"x".to_owned()` or
/// `String::from("x")`.
fn literal(expr: &syn::Expr) -> Option<String> {
    match expr {
        syn::Expr::Lit(lit) => match &lit.lit {
            syn::Lit::Str(s) => Some(s.value()),
            _ => None,
        },
        syn::Expr::MethodCall(call)
            if call.args.is_empty()
                && ["into", "to_string", "to_owned"]
                    .iter()
                    .any(|m| call.method == m) =>
        {
            literal(&call.receiver)
        }
        syn::Expr::Call(call)
            if call.args.len() == 1 && ends_with(&call.func, "String", "from") =>
        {
            literal(&call.args[0])
        }
        _ => None,
    }
}

/// Whether `func` is a path ending `outer::inner`.
fn ends_with(func: &syn::Expr, outer: &str, inner: &str) -> bool {
    let syn::Expr::Path(path) = func else {
        return false;
    };
    let mut names = path.path.segments.iter().rev().map(|s| &s.ident);
    names.next().is_some_and(|i| i == inner) && names.next().is_some_and(|i| i == outer)
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !is_test(&item.attrs) {
            syn::visit::visit_item_mod(self, item);
        }
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !is_test(&item.attrs) {
            syn::visit::visit_item_fn(self, item);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if call.args.len() == 1 && ends_with(&call.func, "TextSource", "Raw") {
            match (&call.args[0], literal(&call.args[0])) {
                (_, Some(text)) => {
                    if text.chars().any(char::is_alphabetic) {
                        self.sites.push(Site {
                            at: call.span().byte_range(),
                            text,
                        });
                    }
                    return;
                }
                (syn::Expr::Macro(m), None) if m.mac.path.is_ident("format") => {
                    self.left.push(call.span().start().line);
                    return;
                }
                _ => {}
            }
        }
        syn::visit::visit_expr_call(self, call);
    }

    /// The arguments of `vec![..]` and the like are read too when they are plain expressions.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if let Ok(args) =
            mac.parse_body_with(Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
        {
            for arg in &args {
                // The parsed copy lives only here, which the visitor's lifetime does not need.
                let mut inner = Finder::default();
                inner.visit_expr(arg);
                self.sites.append(&mut inner.sites);
                self.left.append(&mut inner.left);
            }
        }
    }
}

/// Text as an id's last part: its first five words in lower case, joined by `_`.
fn slug(text: &str) -> String {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(5)
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("_")
}

/// Plain text as a MessageFormat 2 message that prints it.
fn message(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '{' | '}') {
            out.push('\\');
        }
        out.push(c);
    }
    if text.trim_start().starts_with('.') {
        format!("{{{{{out}}}}}")
    } else {
        out
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("loc-lift: {}: {e}", dir.display());
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(failed)? {
        entries.push(entry.map_err(failed)?.path());
    }
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name != "target" && !name.starts_with('.') {
                rust_files(&path, out)?;
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Finds the text, and with [`Args::write`] writes the table and changes the code.
pub fn run(args: &Args) -> Result<Report, String> {
    let locale = args.strings.join(&args.source);
    let mut taken = BTreeSet::new();
    if args.strings.is_dir() {
        for folder in read_strings(&args.strings).map_err(|e| format!("loc-lift: {e}"))? {
            if folder.locale != args.source {
                continue;
            }
            let mut issues = Vec::new();
            let table = folder.table(&mut issues);
            if let Some(issue) = issues.first() {
                return Err(format!("loc-lift: fix the source table first: {issue}"));
            }
            taken.extend(table.ids().map(str::to_string));
        }
    }

    let mut report = Report::default();
    let mut changes: Vec<(PathBuf, String)> = Vec::new();
    let mut files = Vec::new();
    for dir in &args.rust {
        rust_files(dir, &mut files)?;
    }
    for path in files {
        let source = std::fs::read_to_string(&path)
            .map_err(|e| format!("loc-lift: {}: {e}", path.display()))?;
        let file =
            syn::parse_file(&source).map_err(|e| format!("loc-lift: {}: {e}", path.display()))?;
        let mut found = Finder::default();
        found.visit_file(&file);
        for line in &found.left {
            report.left.push(format!("{}:{line}", path.display()));
        }
        if found.sites.is_empty() {
            continue;
        }
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        let stem = match stem.as_deref() {
            // A module's or a crate's root file is named by its folder.
            Some("mod" | "lib" | "main") => path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| slug(&n.to_string_lossy()))
                .filter(|n| n != "src")
                .unwrap_or_else(|| "game".into()),
            Some(stem) => slug(stem),
            None => "game".into(),
        };
        let mut ids: BTreeMap<String, String> = BTreeMap::new();
        let mut text = source.clone();
        found.sites.sort_by_key(|s| s.at.start);
        let mut edits = Vec::new();
        for site in &found.sites {
            let id = ids
                .entry(site.text.clone())
                .or_insert_with(|| {
                    let words = slug(&site.text);
                    let words = if words.is_empty() { "text" } else { &words };
                    let base = [args.prefix.as_str(), &stem, words]
                        .into_iter()
                        .filter(|p| !p.is_empty())
                        .collect::<Vec<_>>()
                        .join(".");
                    let id = (1..)
                        .map(|n| match n {
                            1 => base.clone(),
                            n => format!("{base}_{n}"),
                        })
                        .find(|id| !taken.contains(id))
                        .unwrap_or_default();
                    taken.insert(id.clone());
                    id
                })
                .clone();
            // Keep how the code names the type (`euc_ui::TextSource::Raw`).
            let call = &source[site.at.clone()];
            let named = call.find("Raw").map_or("TextSource::", |i| &call[..i]);
            edits.push((site.at.clone(), format!("{named}key(\"{id}\")")));
            report.strings.insert(id, message(&site.text));
            report.lifted += 1;
        }
        for (at, with) in edits.into_iter().rev() {
            text.replace_range(at, &with);
        }
        changes.push((path, text));
    }

    let table = table_text(&report.strings)?;
    if args.write && report.lifted > 0 {
        std::fs::create_dir_all(&locale)
            .map_err(|e| format!("loc-lift: {}: {e}", locale.display()))?;
        let out = (1..)
            .map(|n| match n {
                1 => locale.join("lifted.ron"),
                n => locale.join(format!("lifted_{n}.ron")),
            })
            .find(|p| !p.exists())
            .unwrap_or_default();
        // The table first: code that names a missing id is worse than a table nobody reads.
        for (path, text) in std::iter::once((out, table)).chain(changes) {
            std::fs::write(&path, text)
                .map_err(|e| format!("loc-lift: {}: {e}", path.display()))?;
            report.wrote.push(path);
        }
    }
    Ok(report)
}

/// The table's file, read back to prove every message prints.
fn table_text(strings: &BTreeMap<String, String>) -> Result<String, String> {
    let mut out = String::from("// Lifted from the code by `xtask loc-lift`.\n{\n");
    for (id, text) in strings {
        out.push_str(&format!("    {id:?}: {text:?},\n"));
    }
    out.push_str("}\n");
    StringTable::from_ron("en", &out).map_err(|e| format!("loc-lift: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_moves_to_the_table_and_the_code_names_it() {
        let dir = std::env::temp_dir().join(format!("loc-lift-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("strings/en")).unwrap();
        std::fs::write(
            dir.join("strings/en/menu.ron"),
            r#"{"game.menu.quit": "Leave"}"#,
        )
        .unwrap();
        let code = r#"
use euc_ui::TextSource;
fn menu() -> Vec<TextSource> {
    // é keeps byte offsets honest.
    let a = TextSource::Raw("Play now!".into());
    let b = euc_ui::TextSource::Raw(String::from("Quit"));
    let rows = vec![TextSource::Raw("Play now!".to_string()), TextSource::Raw("{x} .5".to_owned())];
    let n = TextSource::Raw("100".into());
    let f = TextSource::Raw(format!("Wave {}", 3));
    let v = TextSource::Raw(name);
    rows
}
#[cfg(test)]
mod tests { fn t() { TextSource::Raw("Only a test".into()); } }
"#;
        std::fs::write(dir.join("src/menu.rs"), code).unwrap();
        let mut args = Args {
            rust: vec![dir.join("src")],
            strings: dir.join("strings"),
            source: "en".into(),
            prefix: "game".into(),
            write: false,
        };
        let dry = run(&args).unwrap();
        assert_eq!(dry.lifted, 4);
        assert_eq!(dry.left.len(), 1);
        assert!(dry.left[0].ends_with("menu.rs:9"), "{:?}", dry.left);
        assert!(dry.wrote.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join("src/menu.rs")).unwrap(),
            code
        );

        args.write = true;
        let report = run(&args).unwrap();
        assert_eq!(report.strings, dry.strings);
        let changed = std::fs::read_to_string(dir.join("src/menu.rs")).unwrap();
        for line in [
            r#"let a = TextSource::key("game.menu.play_now");"#,
            // The table already had `game.menu.quit`, with other text.
            r#"let b = euc_ui::TextSource::key("game.menu.quit_2");"#,
            r#"vec![TextSource::key("game.menu.play_now"), TextSource::key("game.menu.x_5")]"#,
            r#"TextSource::Raw("100".into())"#,
            r#"TextSource::Raw(format!("Wave {}", 3))"#,
            r#"TextSource::Raw("Only a test".into())"#,
        ] {
            assert!(changed.contains(line), "{line}\n{changed}");
        }
        // The game's own check accepts the result, and the text prints as it was.
        let table = std::fs::read_to_string(dir.join("strings/en/lifted.ron")).unwrap();
        let mut strings = euc_ui_core::Strings::new();
        strings.add(StringTable::from_ron("en", &table).unwrap());
        strings.set_locale("en").unwrap();
        let shown = strings.format(euc_ui_core::LocKey::from_id("game.menu.x_5"), &[]);
        assert_eq!(shown, "{x} .5");
        // Again: nothing is left to lift.
        assert_eq!(run(&args).unwrap().lifted, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_leading_dot_and_braces_are_escaped() {
        assert_eq!(message("a {b} \\"), "a \\{b\\} \\\\");
        assert_eq!(message(".input"), "{{.input}}");
    }
}
