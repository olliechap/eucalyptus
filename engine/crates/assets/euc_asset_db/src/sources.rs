//! A game's source list: the per-file record of downloaded content that sits beside the files
//! (`assets.json`), imported into the database as `ThirdParty` provenance and checked against
//! it.
//!
//! The list stays the file a person reads and edits beside `CREDITS.md`; the database holds
//! the same facts as provenance entries on each file's `.meta`, where validation and the
//! task board's approval can use them. [`AssetDb::import_source_list`] writes the entries and
//! [`AssetDb::check_source_list`] reports every place the two disagree, so a test can keep
//! them consistent.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::{AssetDb, NewAsset};
use crate::id::{AssetId, ContentHash};
use crate::provenance::{is_spdx_expression, Origin, ProvenanceEntry};
use crate::record::ImporterMeta;
use crate::AssetDbError;

/// The name a game's source list has beside its content.
pub const SOURCE_LIST_FILE: &str = "assets.json";

/// One downloaded file: where it came from, who made it and under what licence.
///
/// Fields the database does not use (joints, clips, loudness) are kept in the list and
/// ignored here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceFile {
    /// Content-relative path.
    pub path: String,
    /// `model`, `sound`, `texture`, `icon`, `font`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub what: String,
    /// The page or pages it came from, joined by ` | ` when there are several.
    pub source_url: String,
    #[serde(default)]
    pub download_url: String,
    pub author: String,
    /// The licence as the source names it (`CC0 1.0 Universal`) or an SPDX expression.
    pub licence: String,
    /// Where the source states the licence.
    #[serde(default)]
    pub licence_stated: String,
    /// Lowercase hex SHA-256 of the file.
    pub sha256: String,
    pub bytes: u64,
    #[serde(default)]
    pub changes: String,
    #[serde(default)]
    pub notes: String,
}

/// A source list: `generated` is the day the list was made (`2026-10-16`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceList {
    pub generated: String,
    #[serde(default)]
    pub set: String,
    pub files: Vec<SourceFile>,
}

/// What an import wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceImport {
    /// Files that had no `.meta` and now have one.
    pub created: Vec<AssetId>,
    /// Files that had a `.meta` and gained an entry for their current bytes.
    pub appended: Vec<AssetId>,
    /// Files whose current bytes already had the same entry.
    pub unchanged: usize,
}

/// SPDX identifiers for the licence names sources use. An SPDX expression passes through.
pub fn spdx_for_licence_name(name: &str) -> Option<String> {
    let known = match name.trim() {
        "CC0 1.0 Universal" | "CC0 1.0" | "CC0" | "Creative Commons Zero v1.0 Universal" => {
            Some("CC0-1.0")
        }
        "SIL Open Font License 1.1" | "SIL OFL 1.1" | "OFL 1.1" => Some("OFL-1.1"),
        "CC BY 4.0" | "Creative Commons Attribution 4.0 International" => Some("CC-BY-4.0"),
        "CC BY 3.0" | "Creative Commons Attribution 3.0 Unported" => Some("CC-BY-3.0"),
        _ => None,
    };
    match known {
        Some(id) => Some(id.to_string()),
        None if is_spdx_expression(name.trim()) => Some(name.trim().to_string()),
        None => None,
    }
}

impl SourceList {
    pub fn parse(text: &str, what: &str) -> Result<Self, AssetDbError> {
        serde_json::from_str(text).map_err(|err| AssetDbError::BadMeta {
            path: what.to_string(),
            reason: err.to_string(),
        })
    }

    pub fn load(path: &Path) -> Result<Self, AssetDbError> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| AssetDbError::Io(format!("{}: {err}", path.display())))?;
        Self::parse(&text, &path.display().to_string())
    }

    /// Midnight UTC of `generated`, in Unix milliseconds: the time every imported entry
    /// carries, so importing the same list twice writes the same `.meta`.
    pub fn generated_unix_ms(&self) -> Result<u64, AssetDbError> {
        parse_day(&self.generated).ok_or_else(|| AssetDbError::BadMeta {
            path: SOURCE_LIST_FILE.into(),
            reason: format!("`generated` is not a YYYY-MM-DD day: {}", self.generated),
        })
    }

    /// The provenance entry the list gives `file` for the bytes `produced`.
    pub fn entry(
        &self,
        file: &SourceFile,
        produced: ContentHash,
    ) -> Result<ProvenanceEntry, AssetDbError> {
        let licence =
            spdx_for_licence_name(&file.licence).ok_or_else(|| AssetDbError::BadMeta {
                path: file.path.clone(),
                reason: format!(
                    "licence `{}` has no SPDX identifier; add it to the source list's mapping or write the SPDX id",
                    file.licence
                ),
            })?;
        let mut entry = ProvenanceEntry::new(
            produced,
            Origin::ThirdParty {
                source_url: file.source_url.trim().to_string(),
                vendor: vendor_of(&file.source_url),
            },
            licence,
        );
        let author = file.author.trim();
        entry.attribution = (!author.is_empty()).then(|| author.to_string());
        entry.at_unix_ms = self.generated_unix_ms()?;
        Ok(entry)
    }
}

/// The site a source URL is on, without `www.`: `kenney.nl`, `quaternius.itch.io`.
pub fn vendor_of(source_url: &str) -> Option<String> {
    let first = source_url.split(['|', ' ']).find(|part| !part.is_empty())?;
    let rest = first
        .strip_prefix("https://")
        .or_else(|| first.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Days since 1970-01-01 for a proleptic Gregorian day (Howard Hinnant's `days_from_civil`).
fn parse_day(text: &str) -> Option<u64> {
    let mut parts = text.trim().split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    // `YYYY`: a year of more digits overflows the arithmetic below.
    if parts.next().is_some()
        || !(0..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
    {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days).ok()?.checked_mul(86_400_000)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The facts of an entry the list decides, for comparing an entry with the list.
fn same_facts(a: &ProvenanceEntry, b: &ProvenanceEntry) -> bool {
    a.produced == b.produced
        && a.origin == b.origin
        && a.licence == b.licence
        && a.attribution == b.attribution
}

impl AssetDb {
    /// Writes the list's provenance into the database: every listed file gets a `.meta`
    /// (created with `type_of(path)` when it has none) holding a `ThirdParty` entry for its
    /// current bytes. Entries already there are left as they are, approvals included.
    ///
    /// Each file's size and SHA-256 are checked against the list first; any mismatch, or a
    /// licence with no SPDX identifier, fails the import before a `.meta` is written.
    pub fn import_source_list(
        &mut self,
        list: &SourceList,
        type_of: &dyn Fn(&str) -> (String, ImporterMeta),
    ) -> Result<SourceImport, AssetDbError> {
        let root = self
            .root()
            .map(Path::to_path_buf)
            .ok_or_else(|| AssetDbError::Io("the database has no content folder".into()))?;
        let mut problems = Vec::new();
        let mut planned = Vec::new();
        let mut seen = BTreeSet::new();
        for file in &list.files {
            if !seen.insert(file.path.as_str()) {
                problems.push(format!("{} is listed twice", file.path));
                continue;
            }
            let bytes = match std::fs::read(root.join(&file.path)) {
                Ok(bytes) => bytes,
                Err(err) => {
                    problems.push(format!("{}: {err}", file.path));
                    continue;
                }
            };
            if let Some(problem) = byte_mismatch(file, &bytes) {
                problems.push(problem);
                continue;
            }
            match list.entry(file, ContentHash::of(&bytes)) {
                Ok(entry) => planned.push((file, entry)),
                Err(err) => problems.push(err.to_string()),
            }
        }
        if !problems.is_empty() {
            return Err(AssetDbError::BadMeta {
                path: SOURCE_LIST_FILE.into(),
                reason: problems.join("; "),
            });
        }
        // A file whose `.meta` arrived after the open keeps its id (ADB-16), and an outside
        // edit of a known one counts in the comparison below (ADB-17).
        let paths: Vec<String> = planned.iter().map(|(file, _)| file.path.clone()).collect();
        self.adopt_sidecars(&paths);
        let existing: Vec<Option<(AssetId, Vec<ProvenanceEntry>)>> = planned
            .iter()
            .map(|(file, _)| {
                let record = self.by_path(&file.path).and_then(|id| self.get(id))?;
                record
                    .importer
                    .is_some()
                    .then(|| (record.id, record.provenance.entries.clone()))
            })
            .collect();
        let mut import = SourceImport::default();
        let mut txn = self.write();
        let mut hashes = Vec::new();
        for ((file, entry), existing) in planned.into_iter().zip(existing) {
            let produced = entry.produced;
            match existing {
                Some((id, provenance)) => {
                    let matches = provenance
                        .iter()
                        .rev()
                        .find(|old| old.produced == produced)
                        .is_some_and(|old| same_facts(old, &entry));
                    if matches {
                        import.unchanged += 1;
                    } else {
                        txn.append_provenance(id, entry);
                        import.appended.push(id);
                    }
                    hashes.push((id, produced));
                }
                None => {
                    let (type_id, importer) = type_of(&file.path);
                    let mut tags = vec!["third-party".to_string()];
                    if !file.kind.trim().is_empty() {
                        tags.push(file.kind.trim().to_string());
                    }
                    tags.sort();
                    let id = txn.create(NewAsset {
                        path: file.path.clone(),
                        type_id,
                        importer,
                        tags,
                        description: (!file.what.trim().is_empty())
                            .then(|| file.what.trim().to_string()),
                        budget: None,
                        provenance: vec![entry],
                    });
                    import.created.push(id);
                    hashes.push((id, produced));
                }
            }
        }
        txn.commit()?;
        for (id, hash) in hashes {
            self.set_source_hash(id, hash);
        }
        Ok(import)
    }

    /// Every place the database and the list disagree, as lines for a person: a listed file
    /// whose size or SHA-256 changed, that has no `.meta`, or whose entry for its current
    /// bytes is not the list's; and a file with third-party provenance the list does not
    /// name. Empty when they agree.
    pub fn check_source_list(&self, list: &SourceList) -> Vec<String> {
        let Some(root) = self.root().map(Path::to_path_buf) else {
            return vec!["the database has no content folder".into()];
        };
        let mut problems = Vec::new();
        let mut listed = BTreeSet::new();
        for file in &list.files {
            listed.insert(file.path.as_str());
            let bytes = match std::fs::read(root.join(&file.path)) {
                Ok(bytes) => bytes,
                Err(err) => {
                    problems.push(format!("{}: {err}", file.path));
                    continue;
                }
            };
            if let Some(problem) = byte_mismatch(file, &bytes) {
                problems.push(problem);
                continue;
            }
            let Some(record) = self.by_path(&file.path).and_then(|id| self.get(id)) else {
                problems.push(format!("{} has no .meta in the asset database", file.path));
                continue;
            };
            let produced = ContentHash::of(&bytes);
            let expected = match list.entry(file, produced) {
                Ok(entry) => entry,
                Err(err) => {
                    problems.push(err.to_string());
                    continue;
                }
            };
            match record.provenance.for_hash(produced) {
                None => problems.push(format!(
                    "{} has no provenance entry for its current bytes",
                    file.path
                )),
                Some(entry) if !same_facts(entry, &expected) => problems.push(format!(
                    "{}: the database says {} ({}, {}), the list says {} ({}, {})",
                    file.path,
                    origin_words(&entry.origin),
                    entry.licence,
                    entry.attribution.as_deref().unwrap_or("no attribution"),
                    origin_words(&expected.origin),
                    expected.licence,
                    expected.attribution.as_deref().unwrap_or("no attribution"),
                )),
                Some(_) => {}
            }
        }
        let mut unlisted: BTreeMap<String, ()> = BTreeMap::new();
        for record in self.records() {
            let Some(path) = &record.source_path else {
                continue;
            };
            if record.parent.is_none()
                && !listed.contains(path.as_str())
                && record
                    .provenance
                    .entries
                    .iter()
                    .any(|entry| matches!(entry.origin, Origin::ThirdParty { .. }))
            {
                unlisted.insert(path.clone(), ());
            }
        }
        problems.extend(unlisted.into_keys().map(|path| {
            format!("{path} has third-party provenance but is not in {SOURCE_LIST_FILE}")
        }));
        problems
    }
}

fn byte_mismatch(file: &SourceFile, bytes: &[u8]) -> Option<String> {
    if bytes.len() as u64 != file.bytes {
        return Some(format!(
            "{} is {} bytes; the list says {}",
            file.path,
            bytes.len(),
            file.bytes
        ));
    }
    let actual = sha256_hex(bytes);
    if !actual.eq_ignore_ascii_case(file.sha256.trim()) {
        return Some(format!(
            "{} has SHA-256 {actual}; the list says {}",
            file.path, file.sha256
        ));
    }
    None
}

fn origin_words(origin: &Origin) -> String {
    match origin {
        Origin::ThirdParty { source_url, vendor } => format!(
            "third-party from {source_url}{}",
            vendor
                .as_deref()
                .map(|vendor| format!(" ({vendor})"))
                .unwrap_or_default()
        ),
        other => format!("{:?}", other.kind()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_vendors() {
        assert_eq!(parse_day("1970-01-01"), Some(0));
        assert_eq!(parse_day("2000-03-01"), Some(951_868_800_000));
        assert_eq!(parse_day("2026-10-16"), Some(1_792_108_800_000));
        assert_eq!(parse_day("2026-13-01"), None);
        assert_eq!(parse_day("16/10/2026"), None);
        assert_eq!(parse_day("9999-12-31"), Some(253_402_214_400_000));
        // VER-07 `assetdb_source_list`: a year past four digits overflowed the day arithmetic
        // and panicked in a debug build; it is refused.
        assert_eq!(parse_day("2026666666666-10-16"), None);
        assert_eq!(parse_day("10000-01-01"), None);
        let list: SourceList = SourceList::parse(
            r#"{"generated":"2026666666666-10-16","set":"","files":[]}"#,
            "x",
        )
        .unwrap();
        assert!(list.generated_unix_ms().is_err());
        assert_eq!(
            vendor_of("https://www.kenney.nl/assets/furniture-kit").as_deref(),
            Some("kenney.nl")
        );
        assert_eq!(
            vendor_of("https://quaternius.itch.io/a | https://kenney.nl/b").as_deref(),
            Some("quaternius.itch.io")
        );
        assert_eq!(vendor_of("a shop"), None);
        assert_eq!(
            spdx_for_licence_name("CC0 1.0 Universal").as_deref(),
            Some("CC0-1.0")
        );
        assert_eq!(
            spdx_for_licence_name("SIL Open Font License 1.1").as_deref(),
            Some("OFL-1.1")
        );
        assert_eq!(spdx_for_licence_name("MIT").as_deref(), Some("MIT"));
        assert_eq!(spdx_for_licence_name("free for any use"), None);
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
