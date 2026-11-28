//! Who reads a setting: the engine crates whose source names its key (SET-13).
//!
//! A crate reads a setting when a `.rs` file under its `src/` holds the key as a string literal,
//! `"r.shadow.method"`. Any engine crate counts, not only the crates of the module that declares
//! the key: `gameplay.competitive` belongs to the gameplay framework, and the RHI and terrain
//! ground cover read it. [`SourceIndex`] reads every crate once and answers by key.
//!
//! A setting constant is a `&str` constant whose doc comment opens by naming its own value,
//!
//! ```text
//! /// `foliage.groundcover_distance_m` (live): how far ground cover grows around the camera.
//! pub const GROUND_COVER_DISTANCE: &str = "foliage.groundcover_distance_m";
//! ```
//!
//! which is how engine crates name the settings they read. [`SourceIndex::setting_constants`]
//! lists them, so the check can refuse one whose key no settings file declares.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// One engine crate's string literals, read from its `src/`.
#[derive(Debug, Default)]
struct CrateSource {
    /// Every literal that could be a setting key: lower-case letters, digits, `_`, `-` and at
    /// least one `.`.
    literals: BTreeSet<String>,
    /// Setting constants: the key and the file, relative to the project root.
    constants: Vec<(String, PathBuf)>,
}

/// A setting constant found in a crate's source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingConstant {
    /// The crate's folder name: `euc_terrain_render`.
    pub crate_name: String,
    /// The file, relative to the project root.
    pub file: PathBuf,
    /// The constant's value.
    pub key: String,
}

/// Every engine crate's source, indexed by the key-shaped literals it holds.
#[derive(Debug, Default)]
pub struct SourceIndex {
    crates: BTreeMap<String, CrateSource>,
}

impl SourceIndex {
    /// Reads `engine/crates/<group>/<crate>/src/**/*.rs` under `root`. A project with no
    /// `engine/crates` folder has an empty index.
    pub fn load(root: &Path) -> io::Result<Self> {
        let mut index = Self::default();
        let crates_dir = root.join("engine/crates");
        if !crates_dir.is_dir() {
            return Ok(index);
        }
        for group in sorted_dirs(&crates_dir)? {
            for krate in sorted_dirs(&group)? {
                let Some(name) = krate.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let mut source = CrateSource::default();
                read_sources(root, &krate.join("src"), &mut source);
                index.crates.insert(name.to_owned(), source);
            }
        }
        Ok(index)
    }

    /// The crates whose source names `key`, in name order.
    pub fn readers(&self, key: &str) -> Vec<&str> {
        self.crates
            .iter()
            .filter(|(_, source)| source.literals.contains(key))
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// Every setting constant in every crate, in crate order.
    pub fn setting_constants(&self) -> Vec<SettingConstant> {
        self.crates
            .iter()
            .flat_map(|(name, source)| {
                source
                    .constants
                    .iter()
                    .map(move |(key, file)| SettingConstant {
                        crate_name: name.clone(),
                        file: file.clone(),
                        key: key.clone(),
                    })
            })
            .collect()
    }
}

fn read_sources(root: &Path, dir: &Path, source: &mut CrateSource) {
    let Ok(entries) = sorted_entries(dir) else {
        return;
    };
    for path in entries {
        if path.is_dir() {
            read_sources(root, &path, source);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            source
                .literals
                .extend(key_literals(&text).map(str::to_owned));
            let file = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            source.constants.extend(
                setting_constants(&text)
                    .into_iter()
                    .map(|key| (key.to_owned(), file.clone())),
            );
        }
    }
}

fn is_key_char(c: u8) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.')
}

/// Every `"…"` in `text` whose inside is key-shaped. It looks at every quote, so it finds
/// `"key"` wherever `text.contains("\"key\"")` would, whatever comes before it.
fn key_literals(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    bytes
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'"')
        .filter_map(move |(start, _)| {
            let inner = start + 1;
            let len = bytes[inner..]
                .iter()
                .take_while(|b| is_key_char(**b))
                .count();
            let end = inner + len;
            (len > 0 && bytes.get(end) == Some(&b'"') && bytes[inner..end].contains(&b'.'))
                .then(|| &text[inner..end])
        })
}

/// The values of the setting constants in one file: a `const NAME: &str = "value";` line
/// whose doc comment's first line opens with `` /// `value` ``. Attribute and further doc
/// lines may sit between them.
fn setting_constants(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut first_doc: Option<&str> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(doc) = line.strip_prefix("///") {
            first_doc.get_or_insert(doc.trim_start());
            continue;
        }
        if line.starts_with("#[") {
            continue;
        }
        if let (Some(doc), Some(value)) = (first_doc, const_str_value(line))
            && doc
                .strip_prefix('`')
                .and_then(|rest| rest.strip_prefix(value))
                .is_some_and(|rest| rest.starts_with('`'))
        {
            found.push(value);
        }
        first_doc = None;
    }
    found
}

/// `value` from `[pub[(…)] ]const NAME: &str = "value";`.
fn const_str_value(line: &str) -> Option<&str> {
    let rest = match line.strip_prefix("pub") {
        Some(rest) if rest.starts_with('(') => rest.split_once(')')?.1.trim_start(),
        Some(rest) => rest.trim_start(),
        None => line,
    };
    let rest = rest.strip_prefix("const ")?;
    let (_, rest) = rest.split_once(':')?;
    let rest = rest.trim_start().strip_prefix("&str")?.trim_start();
    let rest = rest.strip_prefix('=')?.trim_start().strip_prefix('"')?;
    let value = rest.strip_suffix("\";")?;
    value.bytes().all(is_key_char).then_some(value)
}

fn sorted_entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();
    Ok(entries)
}

fn sorted_dirs(dir: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(sorted_entries(dir)?
        .into_iter()
        .filter(|path| path.is_dir())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_literals_are_found_after_any_text() {
        let text = r#"let c = '"'; f("a.b"); g("not a key"); h("x"); "r.shadow.method""#;
        let found: Vec<&str> = key_literals(text).collect();
        assert_eq!(found, ["a.b", "r.shadow.method"]);
    }

    #[test]
    fn a_setting_constant_is_a_str_const_whose_doc_names_its_value() {
        let text = "\
/// `demo.read` (live): read by the demo.
/// More words.
#[doc(hidden)]
pub(crate) const READ: &str = \"demo.read\";
/// `demo.other`: a doc naming another value.
pub const MISMATCH: &str = \"demo.read\";
/// The file name.
const FILE: &str = \"notices.json\";
const BARE: &str = \"demo.bare\";
";
        assert_eq!(setting_constants(text), ["demo.read"]);
    }
}
