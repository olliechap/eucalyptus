//! The cook: source tables linted, then written as one `.mloc` a locale and `locales.ron`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use euc_reflect::{LocKey, LocKeyCollision, LocKeySet};
use euc_ui_core::{
    lint_tables, normalise_locale, LocIssue, LocIssueKind, LocSeverity, StringTable, Strings,
    UiError,
};
use serde::Serialize;

use crate::LocaleFiles;

/// The language list's file name, beside the tables.
pub const LOCALES_FILE: &str = "locales.ron";

/// The string id that names a language in its own table, when [`CookInput::names`] does not.
pub const NAME_ID: &str = "locale.name";

/// What to cook.
#[derive(Clone, Debug, Default)]
pub struct CookInput {
    pub locales: Vec<LocaleFiles>,
    /// The source locale's tag.
    pub source: String,
    /// The ids the game's code names, which every locale must have.
    pub code_ids: Vec<String>,
    /// Write string ids into the tables, for playtest builds: a missing key then draws its id.
    pub ids: bool,
    /// Locales still being translated: a string they lack is a warning. The source is never
    /// excused.
    pub allow_missing: Vec<String>,
    /// Languages' own names by locale, over the string [`NAME_ID`].
    pub names: BTreeMap<String, String>,
}

/// One file to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookedFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// A cook that passed the lint.
#[derive(Clone, Debug, PartialEq)]
pub struct CookOutput {
    /// `<tag>.mloc` for each locale in tag order, then [`LOCALES_FILE`].
    pub files: Vec<CookedFile>,
    /// What the lint found that does not stop a build.
    pub warnings: Vec<LocIssue>,
    /// Strings in the source table.
    pub strings: usize,
}

/// Why nothing was cooked.
#[derive(thiserror::Error, Debug)]
pub enum CookError {
    #[error("no source locale folder {0}")]
    NoSource(String),
    /// `--allow-missing` or `--name` for a locale there is no folder for.
    #[error("no locale folder {0}")]
    NoLocale(String),
    #[error("the folders {first} and {second} are both the locale {tag}")]
    SameLocale {
        tag: String,
        first: String,
        second: String,
    },
    #[error(transparent)]
    Collision(#[from] LocKeyCollision),
    /// Every issue the lint found, at least one of them an error.
    #[error("{} errors in the string tables", errors(.0))]
    Lint(Vec<LocIssue>),
    #[error("{locale}: {error}")]
    Table { locale: String, error: UiError },
    #[error("{LOCALES_FILE}: {0}")]
    Index(ron::Error),
    #[error("{}: {error}", path.display())]
    Write {
        path: PathBuf,
        error: std::io::Error,
    },
}

fn errors(issues: &[LocIssue]) -> usize {
    issues
        .iter()
        .filter(|i| i.severity == LocSeverity::Error)
        .count()
}

/// `locales.ron`, which `euc_ui_core::LocaleSet::from_ron` reads.
#[derive(Serialize)]
struct Locales {
    source: String,
    locales: Vec<Locale>,
}

#[derive(Serialize)]
struct Locale {
    tag: String,
    name: String,
    strings: usize,
    bytes: usize,
}

/// A tag in its normal form, or as written when it is not valid (the lint reports that).
fn normal(tag: &str) -> String {
    normalise_locale(tag).unwrap_or_else(|| tag.to_string())
}

/// Cooks the tables without touching any file. One lint error, or two ids with one key, and
/// nothing is cooked.
pub fn cook(input: &CookInput) -> Result<CookOutput, CookError> {
    let mut issues = Vec::new();
    // By normalised tag, so the output does not depend on the folders' order.
    let mut tables: BTreeMap<String, StringTable> = BTreeMap::new();
    for files in &input.locales {
        let table = files.table(&mut issues);
        let tag = normal(&files.locale);
        if let Some(first) = tables.get(&tag) {
            return Err(CookError::SameLocale {
                tag,
                first: first.locale.clone(),
                second: files.locale.clone(),
            });
        }
        tables.insert(tag, table);
    }
    let source_tag = normal(&input.source);
    let source = tables
        .get(&source_tag)
        .ok_or_else(|| CookError::NoSource(input.source.clone()))?;
    let known = |tag: &String| {
        let normal = normal(tag);
        if tables.contains_key(&normal) {
            Ok(normal)
        } else {
            Err(CookError::NoLocale(tag.clone()))
        }
    };
    let excused = input
        .allow_missing
        .iter()
        .map(known)
        .collect::<Result<Vec<_>, _>>()?;
    let names = input
        .names
        .iter()
        .map(|(tag, name)| Ok((known(tag)?, name.as_str())))
        .collect::<Result<BTreeMap<_, _>, CookError>>()?;

    let mut keys = LocKeySet::new();
    for id in &input.code_ids {
        keys.insert(id, "code")?;
    }
    for table in tables.values() {
        for id in table.ids().chain(table.invalid().map(|(id, _)| id)) {
            keys.insert(id, &table.locale)?;
        }
    }

    let others: Vec<&StringTable> = tables
        .iter()
        .filter(|(tag, _)| **tag != source_tag)
        .map(|(_, table)| table)
        .collect();
    let code: Vec<&str> = input.code_ids.iter().map(String::as_str).collect();
    issues.extend(lint_tables(source, &others, &code));
    for issue in &mut issues {
        let tag = normal(&issue.locale);
        if issue.kind == LocIssueKind::MissingKey && tag != source_tag && excused.contains(&tag) {
            issue.severity = LocSeverity::Warning;
        }
    }
    if errors(&issues) > 0 {
        return Err(CookError::Lint(issues));
    }

    let mut files = Vec::with_capacity(tables.len() + 1);
    let mut locales = Vec::with_capacity(tables.len());
    for (tag, table) in &tables {
        let bytes = table.to_mloc(input.ids).map_err(|error| CookError::Table {
            locale: tag.clone(),
            error,
        })?;
        let name = names.get(tag).map(|name| (*name).to_string());
        locales.push(Locale {
            tag: tag.clone(),
            name: name
                .or_else(|| own_name(table))
                .unwrap_or_else(|| tag.clone()),
            strings: table.len(),
            bytes: bytes.len(),
        });
        files.push(CookedFile {
            name: format!("{tag}.mloc"),
            bytes,
        });
    }
    let index = ron::ser::to_string_pretty(
        &Locales {
            source: source_tag.clone(),
            locales,
        },
        // `\n` on every host, so the file is the same bytes.
        ron::ser::PrettyConfig::new().new_line("\n"),
    )
    .map_err(CookError::Index)?;
    files.push(CookedFile {
        name: LOCALES_FILE.to_string(),
        bytes: format!("{index}\n").into_bytes(),
    });
    Ok(CookOutput {
        files,
        warnings: issues,
        strings: source.len(),
    })
}

/// The language's own name from its table's [`NAME_ID`] string, as the string would draw.
fn own_name(table: &StringTable) -> Option<String> {
    let key = LocKey::from_id(NAME_ID);
    let mut one = StringTable::new(table.locale.as_str());
    one.insert(NAME_ID, table.get(key)?).ok()?;
    let mut strings = Strings::new();
    strings.add(one);
    Some(strings.get(key)).filter(|name| !name.is_empty())
}

/// What [`write()`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteReport {
    /// Files written: new, or with other bytes than before.
    pub written: Vec<PathBuf>,
    /// Files that already held these bytes and were left alone.
    pub unchanged: usize,
    /// `.mloc` files in the folder this cook did not make, for a language that is gone. They are
    /// reported and not deleted.
    pub stale: Vec<PathBuf>,
}

/// Writes a cook's files into `out`, making the folder. Each goes through a temporary file and a
/// rename, the language list last, and a file that already holds its bytes is not touched.
pub fn write(output: &CookOutput, out: &Path) -> Result<WriteReport, CookError> {
    let failed = |path: &Path| {
        let path = path.to_path_buf();
        move |error| CookError::Write { path, error }
    };
    std::fs::create_dir_all(out).map_err(failed(out))?;
    let mut report = WriteReport::default();
    for file in &output.files {
        let path = out.join(&file.name);
        if std::fs::read(&path).is_ok_and(|old| old == file.bytes) {
            report.unchanged += 1;
            continue;
        }
        // Hidden, so an asset scan that runs meanwhile passes it over.
        let temp = out.join(format!(".{}.{}.tmp", file.name, std::process::id()));
        let written =
            std::fs::write(&temp, &file.bytes).and_then(|()| std::fs::rename(&temp, &path));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&temp);
            return Err(CookError::Write { path, error });
        }
        report.written.push(path);
    }
    for entry in std::fs::read_dir(out).map_err(failed(out))? {
        let path = entry.map_err(failed(out))?.path();
        let name = path.file_name().map(|n| n.to_string_lossy());
        if path.extension().is_some_and(|e| e == "mloc")
            && !output
                .files
                .iter()
                .any(|f| name.as_deref() == Some(&f.name))
        {
            report.stale.push(path);
        }
    }
    report.stale.sort();
    Ok(report)
}
