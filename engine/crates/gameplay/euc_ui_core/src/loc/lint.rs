//! The missing-key lint (UI-11): what a game's build checks across its string tables before it
//! ships. `xtask loc-check` runs it over a `strings/<locale>/` folder; a game's build can call
//! [`lint_tables`] itself.

use std::collections::BTreeSet;
use std::fmt;

use euc_reflect::LocKey;

use super::{normalise_locale, Cldr, PluralCategory, StringTable};

/// How bad an issue is: an error fails the check, a warning is printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LocSeverity {
    Error,
    Warning,
}

/// What is wrong with one id in one locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocIssueKind {
    /// An id the source table or the code names that this locale lacks.
    MissingKey,
    /// The message does not parse; the text says why.
    Syntax(String),
    /// A translation reads a variable the source message does not.
    UnknownVariable(String),
    /// The table's locale is not a valid BCP-47 tag.
    BadLocale,
    /// An id the source table lacks.
    StaleKey,
    /// An explicit plural `.match` that leaves one of the locale's categories to `*`.
    PluralCategoryNotCovered(PluralCategory),
    /// More literal text than the entry's `max_chars` (or the source entry's).
    TooLong { max: u32, len: usize },
}

impl LocIssueKind {
    pub fn severity(&self) -> LocSeverity {
        match self {
            LocIssueKind::MissingKey
            | LocIssueKind::Syntax(_)
            | LocIssueKind::UnknownVariable(_)
            | LocIssueKind::BadLocale => LocSeverity::Error,
            LocIssueKind::StaleKey
            | LocIssueKind::PluralCategoryNotCovered(_)
            | LocIssueKind::TooLong { .. } => LocSeverity::Warning,
        }
    }
}

/// One finding of [`lint_tables`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocIssue {
    /// The table's locale as written.
    pub locale: String,
    /// The string id; empty for an issue with the whole table ([`LocIssueKind::BadLocale`]).
    pub id: String,
    pub kind: LocIssueKind,
    pub severity: LocSeverity,
}

impl fmt::Display for LocIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.severity {
            LocSeverity::Error => "error",
            LocSeverity::Warning => "warning",
        };
        write!(f, "{level}: {} {}: ", self.locale, self.id)?;
        match &self.kind {
            LocIssueKind::MissingKey => write!(f, "missing"),
            LocIssueKind::Syntax(why) => write!(f, "{why}"),
            LocIssueKind::UnknownVariable(v) => {
                write!(f, "uses ${v}, which the source message does not")
            }
            LocIssueKind::BadLocale => write!(f, "not a BCP-47 locale tag"),
            LocIssueKind::StaleKey => write!(f, "not in the source table"),
            LocIssueKind::PluralCategoryNotCovered(c) => {
                write!(f, "plural category {} is left to *", c.name())
            }
            LocIssueKind::TooLong { max, len } => {
                write!(f, "{len} characters of text, over max_chars {max}")
            }
        }
    }
}

fn issue(locale: &str, id: &str, kind: LocIssueKind) -> LocIssue {
    LocIssue {
        locale: locale.to_string(),
        id: id.to_string(),
        severity: kind.severity(),
        kind,
    }
}

/// Checks a source table, its translations and the ids the code names. Errors: an id in the
/// source or the code that a locale lacks, a message that does not parse (kept by
/// [`StringTable::read_ron_lenient`]), a translation using a variable the source does not, and
/// a locale tag that is not valid. Warnings: an id the source lacks, an explicit plural `.match`
/// that leaves one of its locale's categories (other than `other`) to `*`, and literal text over
/// `max_chars`.
pub fn lint_tables(
    source: &StringTable,
    others: &[&StringTable],
    code_ids: &[&str],
) -> Vec<LocIssue> {
    let mut out = Vec::new();
    let source_ids: BTreeSet<&str> = source
        .ids()
        .chain(source.invalid().map(|(id, _)| id))
        .collect();
    let required: BTreeSet<&str> = source_ids
        .iter()
        .copied()
        .chain(code_ids.iter().copied())
        .collect();
    for (at, table) in std::iter::once(source)
        .chain(others.iter().copied())
        .enumerate()
    {
        let is_source = at == 0;
        let locale = table.locale.as_str();
        let tag = normalise_locale(locale);
        if tag.is_none() {
            out.push(issue(locale, "", LocIssueKind::BadLocale));
        }
        let cldr = Cldr::new(tag.as_deref().unwrap_or(locale));
        let invalid: BTreeSet<&str> = table.invalid().map(|(id, _)| id).collect();
        for (id, error) in table.invalid() {
            out.push(issue(locale, id, LocIssueKind::Syntax(error.to_string())));
        }
        for id in &required {
            if table.get(LocKey::from_id(id)).is_none() && !invalid.contains(id) {
                out.push(issue(locale, id, LocIssueKind::MissingKey));
            }
        }
        let mut ids: Vec<&str> = table.ids().collect();
        ids.sort_unstable();
        for id in ids {
            let key = LocKey::from_id(id);
            let (Some(entry), Some(message)) = (table.entry(key), table.message(key)) else {
                continue;
            };
            if !is_source {
                if !source_ids.contains(id) {
                    out.push(issue(locale, id, LocIssueKind::StaleKey));
                }
                if let Some(original) = source.message(key) {
                    for v in message.variables() {
                        if !original.variables().contains(v) {
                            out.push(issue(locale, id, LocIssueKind::UnknownVariable(v.clone())));
                        }
                    }
                }
            }
            for (ordinal, named) in message.plural_selectors() {
                for category in cldr.categories(ordinal) {
                    if category != PluralCategory::Other && !named.contains(&category) {
                        out.push(issue(
                            locale,
                            id,
                            LocIssueKind::PluralCategoryNotCovered(category),
                        ));
                    }
                }
            }
            let max = entry
                .max_chars
                .or_else(|| source.entry(key).and_then(|e| e.max_chars));
            if let Some(max) = max {
                let len = message.literal_len();
                if len > max as usize {
                    out.push(issue(locale, id, LocIssueKind::TooLong { max, len }));
                }
            }
        }
    }
    out
}
