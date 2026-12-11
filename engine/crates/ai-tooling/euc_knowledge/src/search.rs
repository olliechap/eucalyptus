//! Spec, symbol and decision search (MCP-12): a lexical index over the engine's own text.
//!
//! [`SearchIndex::load`] reads, under an engine checkout's root:
//!
//! - **Spec sections**: every `##` to `####` section of the Markdown under
//!   `docs/game-engine/modules/` (module specs) and `docs/game-engine/build/` (build specs),
//!   with the module's path, the heading, its anchor and its text.
//! - **Decisions**: every row of a design-decision table in the module specs, whose first cell
//!   is a decision id such as `EMCP-D7`, with the decision, its rationale and the alternatives.
//! - **Public symbols**: every `pub` item (`fn`, `struct`, `enum`, `trait`, `type`, `const`,
//!   `static`, `mod`) declared in a `src/` file of a crate under `engine/crates/`,
//!   read line by line from the source, with its crate, kind, file and line. This is a lexical
//!   read, not a compile: a `pub` item inside a private module is listed too.
//!
//! Search is lexical, as the module spec requires (README D13: no model ranks results). A query
//! is split into lower-case words; a hit must hold every word; it scores more where a word is
//! in a heading, id or name than in body text. Results come in score order, then by path and
//! line, so the same index and query give the same list.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::MODULES_DIR;

/// The build specs' folder, from the repository root.
pub const BUILD_DIR: &str = "docs/game-engine/build";
/// The engine's crates, from the repository root.
pub const CRATES_DIR: &str = "engine/crates";
/// The most characters of a section's text an index keeps.
const MAX_SECTION_CHARS: usize = 8192;
/// The largest file the index reads (4 MiB); larger ones are skipped.
const MAX_FILE_BYTES: u64 = 4 << 20;
/// The most files the index reads.
const MAX_FILES: usize = 20_000;

/// One section of a spec: from its heading to the next heading of the same or a higher level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecSection {
    /// The file, from the root, with `/`: `docs/game-engine/modules/core/ecs.md`.
    pub path: String,
    /// The file's title (its `#` heading).
    pub title: String,
    pub heading: String,
    /// The heading as a GitHub anchor: `#public-api-sketch`.
    pub anchor: String,
    /// The heading's line, from 1.
    pub line: usize,
    pub text: String,
}

/// One row of a design-decision table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionRow {
    /// Such as `EMCP-D7`.
    pub id: String,
    pub decision: String,
    pub rationale: String,
    pub alternatives: String,
    pub path: String,
    pub line: usize,
}

/// One `pub` item of an engine crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicSymbol {
    pub crate_name: String,
    /// `fn`, `struct`, `enum`, `trait`, `type`, `const`, `static` or `mod`.
    pub kind: &'static str,
    pub name: String,
    pub path: String,
    pub line: usize,
    /// The declaration's line, trimmed.
    pub signature: String,
}

/// A search result and its score.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit<'a, T> {
    pub score: u32,
    pub item: &'a T,
}

/// The index [`SearchIndex::load`] reads.
#[derive(Clone, Debug, Default)]
pub struct SearchIndex {
    sections: Vec<SpecSection>,
    decisions: Vec<DecisionRow>,
    symbols: Vec<PublicSymbol>,
}

impl SearchIndex {
    /// Reads the specs and crates under `root`, an engine checkout. A root without them gives
    /// an empty index of that kind; a file that does not read is skipped.
    pub fn load(root: &Path) -> io::Result<Self> {
        let mut index = Self::default();
        for dir in [MODULES_DIR, BUILD_DIR] {
            for path in files(&root.join(dir), "md") {
                let Some(text) = read(&path) else { continue };
                let rel = relative(root, &path);
                index.add_spec(&rel, &text);
            }
        }
        for path in files(&root.join(CRATES_DIR), "rs") {
            let rel = relative(root, &path);
            let Some(crate_name) = crate_of(&rel) else {
                continue;
            };
            let Some(text) = read(&path) else { continue };
            index.add_source(&crate_name, &rel, &text);
        }
        Ok(index)
    }

    /// Adds one Markdown file's sections and, from a module spec, its decision rows.
    pub fn add_spec(&mut self, path: &str, text: &str) {
        let title = text
            .lines()
            .find_map(|l| l.strip_prefix("# "))
            .unwrap_or(path)
            .trim()
            .to_string();
        let mut current: Option<SpecSection> = None;
        let mut in_fence = false;
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                in_fence = !in_fence;
            }
            let heading = (!in_fence).then(|| heading_of(line)).flatten();
            if let Some(heading) = heading {
                if let Some(done) = current.take() {
                    self.sections.push(done);
                }
                current = Some(SpecSection {
                    path: path.to_string(),
                    title: title.clone(),
                    anchor: format!("#{}", anchor(heading)),
                    heading: heading.to_string(),
                    line: i + 1,
                    text: String::new(),
                });
                continue;
            }
            if let Some(section) = current.as_mut()
                && section.text.len() < MAX_SECTION_CHARS
            {
                section.text.push_str(line);
                section.text.push('\n');
            }
            if path.starts_with(MODULES_DIR)
                && !in_fence
                && let Some(row) = decision_row(path, i + 1, line)
            {
                self.decisions.push(row);
            }
        }
        if let Some(done) = current {
            self.sections.push(done);
        }
    }

    /// Adds one Rust file's `pub` items.
    pub fn add_source(&mut self, crate_name: &str, path: &str, text: &str) {
        for (i, line) in text.lines().enumerate() {
            if let Some((kind, name)) = public_item(line) {
                self.symbols.push(PublicSymbol {
                    crate_name: crate_name.to_string(),
                    kind,
                    name,
                    path: path.to_string(),
                    line: i + 1,
                    signature: line.trim().chars().take(200).collect(),
                });
            }
        }
    }

    pub fn sections(&self) -> &[SpecSection] {
        &self.sections
    }

    pub fn decisions(&self) -> &[DecisionRow] {
        &self.decisions
    }

    pub fn symbols(&self) -> &[PublicSymbol] {
        &self.symbols
    }

    /// Spec sections holding every word of `query`, best first. `path` keeps only files whose
    /// path holds it, such as `modules/core` or `build/`.
    pub fn search_specs(&self, query: &str, path: Option<&str>) -> Vec<Hit<'_, SpecSection>> {
        let words = words(query);
        rank(
            self.sections
                .iter()
                .filter(|s| path.is_none_or(|p| s.path.contains(p)))
                .filter_map(|s| {
                    let head = format!("{} {}", s.title, s.heading).to_lowercase();
                    score(&words, &[(&head, 5), (&s.text.to_lowercase(), 1)]).map(|n| (n, s))
                }),
            |s| (s.path.clone(), s.line),
        )
    }

    /// Decision rows holding every word of `query`; an id matches whole (`emcp-d7`).
    pub fn search_decisions(&self, query: &str) -> Vec<Hit<'_, DecisionRow>> {
        let words = words(query);
        rank(
            self.decisions.iter().filter_map(|d| {
                let id = d.id.to_lowercase();
                if words.len() == 1 && words[0] == id {
                    return Some((1000, d));
                }
                let body =
                    format!("{} {} {}", d.decision, d.rationale, d.alternatives).to_lowercase();
                score(&words, &[(&id, 10), (&body, 1)]).map(|n| (n, d))
            }),
            |d| (d.path.clone(), d.line),
        )
    }

    /// Public symbols whose name, crate or path holds every word of `query`; an exact name
    /// comes first. `kind` keeps one kind, `crate_name` one crate.
    pub fn search_symbols(
        &self,
        query: &str,
        kind: Option<&str>,
        crate_name: Option<&str>,
    ) -> Vec<Hit<'_, PublicSymbol>> {
        let words = words(query);
        let whole = query.trim().to_lowercase();
        rank(
            self.symbols
                .iter()
                .filter(|s| kind.is_none_or(|k| s.kind == k))
                .filter(|s| crate_name.is_none_or(|c| s.crate_name == c))
                .filter_map(|s| {
                    let name = s.name.to_lowercase();
                    let exact = if name == whole { 100 } else { 0 };
                    let place = format!("{} {}", s.crate_name, s.path).to_lowercase();
                    score(&words, &[(&name, 10), (&place, 1)]).map(|n| (n + exact, s))
                }),
            |s| (s.path.clone(), s.line),
        )
    }
}

/// The lower-case words of a query: letters, digits and `_`, at least one character.
fn words(query: &str) -> Vec<String> {
    let mut out: Vec<String> = query
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .map(|w| w.trim_matches('-').to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The score of a text in weighted fields when every word is in one of them, else `None`.
/// Each word counts at most 5 times per field. An empty query matches nothing.
fn score(words: &[String], fields: &[(&str, u32)]) -> Option<u32> {
    if words.is_empty() {
        return None;
    }
    let mut total = 0u32;
    for word in words {
        let mut found = 0u32;
        for (text, weight) in fields {
            let n = text.matches(word.as_str()).take(5).count() as u32;
            found += n * weight;
        }
        if found == 0 {
            return None;
        }
        total += found;
    }
    Some(total)
}

fn rank<'a, T, K: Ord>(
    hits: impl Iterator<Item = (u32, &'a T)>,
    key: impl Fn(&T) -> K,
) -> Vec<Hit<'a, T>> {
    let mut out: Vec<Hit<'a, T>> = hits.map(|(score, item)| Hit { score, item }).collect();
    out.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| key(a.item).cmp(&key(b.item)))
    });
    out
}

fn heading_of(line: &str) -> Option<&str> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if !(2..=4).contains(&hashes) {
        return None;
    }
    line[hashes..]
        .strip_prefix(' ')
        .map(str::trim)
        .filter(|h| !h.is_empty())
}

/// A heading's GitHub anchor: lower case, spaces to `-`, punctuation other than `-` and `_`
/// dropped.
pub fn anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

fn is_decision_id(cell: &str) -> bool {
    let Some((prefix, number)) = cell.rsplit_once("-D") else {
        return false;
    };
    let digits = number.trim_end_matches(|c: char| c.is_ascii_lowercase());
    !prefix.is_empty()
        && prefix
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
        && prefix.starts_with(|c: char| c.is_ascii_uppercase())
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
}

fn decision_row(path: &str, line_no: usize, line: &str) -> Option<DecisionRow> {
    let line = line.trim();
    let inner = line.strip_prefix('|')?.strip_suffix('|')?;
    let cells: Vec<&str> = inner.split('|').map(str::trim).collect();
    let id = cells.first()?.trim_matches('*');
    if !is_decision_id(id) {
        return None;
    }
    let cell = |i: usize| cells.get(i).map(|c| c.to_string()).unwrap_or_default();
    Some(DecisionRow {
        id: id.to_string(),
        decision: cell(1),
        rationale: cell(2),
        alternatives: cell(3),
        path: path.to_string(),
        line: line_no,
    })
}

const KINDS: [(&str, &str); 8] = [
    ("fn ", "fn"),
    ("struct ", "struct"),
    ("enum ", "enum"),
    ("trait ", "trait"),
    ("type ", "type"),
    ("const ", "const"),
    ("static ", "static"),
    ("mod ", "mod"),
];

/// The kind and name of a `pub` item declared on this line: `pub fn spawn(` gives
/// `("fn", "spawn")`. `pub(crate)` and other restricted items are not public.
fn public_item(line: &str) -> Option<(&'static str, String)> {
    let mut rest = line.trim_start().strip_prefix("pub ")?;
    for qualifier in ["async ", "const ", "unsafe ", "extern \"C\" "] {
        if let Some(after) = rest.strip_prefix(qualifier)
            && KINDS.iter().any(|(k, _)| after.starts_with(k))
        {
            rest = after;
        }
    }
    let (kind, name_start) = KINDS
        .iter()
        .find_map(|(prefix, kind)| rest.strip_prefix(prefix).map(|r| (*kind, r)))?;
    let name: String = name_start
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some((kind, name))
}

/// The crate a source file belongs to: `engine/crates/core/euc_ecs/src/world.rs` gives
/// `euc_ecs`. Files outside a crate's `src/` (tests, benches, examples) have none.
fn crate_of(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let src = parts.iter().position(|p| *p == "src")?;
    (src >= 1).then(|| parts[src - 1].to_string())
}

/// Every file with `ext` under `dir`, sorted, skipping `target` folders and links.
fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if entry.file_name() != "target" {
                    stack.push(path);
                }
            } else if meta.is_file()
                && meta.len() <= MAX_FILE_BYTES
                && path.extension().is_some_and(|e| e == ext)
            {
                out.push(path);
                if out.len() >= MAX_FILES {
                    out.sort();
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "# Widgets\n\n## Purpose\n\nWidgets spin on the fixed tick.\n\n```text\n## not a heading\n```\n\n## Design decisions\n\n| ID | Decision | Rationale | Alternatives rejected |\n|---|---|---|---|\n| WID-D1 | Spin clockwise | Matches the sun | Anticlockwise |\n| WID-D2 | No sprockets | Fewer parts | Sprockets |\n\n### Spin rate\n\nThe spin rate is a setting.\n";

    fn index() -> SearchIndex {
        let mut index = SearchIndex::default();
        index.add_spec("docs/game-engine/modules/core/widgets.md", SPEC);
        index.add_source(
            "euc_widgets",
            "engine/crates/core/euc_widgets/src/lib.rs",
            "pub struct Widget;\npub(crate) fn hidden() {}\n    pub fn spin(&mut self) {}\npub const fn rate() -> u32 { 1 }\npub use other::Thing;\nfn private() {}\npub mod spin_tests;\n",
        );
        index
    }

    #[test]
    fn sections_split_at_headings_outside_code() {
        let index = index();
        let headings: Vec<&str> = index
            .sections()
            .iter()
            .map(|s| s.heading.as_str())
            .collect();
        assert_eq!(headings, ["Purpose", "Design decisions", "Spin rate"]);
        let purpose = &index.sections()[0];
        assert_eq!(purpose.title, "Widgets");
        assert_eq!(purpose.anchor, "#purpose");
        assert_eq!(purpose.line, 3);
        assert!(purpose.text.contains("## not a heading"));
        assert_eq!(anchor("Public API sketch (v2)"), "public-api-sketch-v2");
    }

    #[test]
    fn spec_search_needs_every_word_and_ranks_headings_first() {
        let index = index();
        let hits = index.search_specs("spin rate", None);
        assert_eq!(hits[0].item.heading, "Spin rate");
        assert!(index
            .search_specs("spin sprockets", None)
            .iter()
            .all(|h| h.item.heading == "Design decisions"));
        assert!(index.search_specs("", None).is_empty());
        assert!(index.search_specs("spin", Some("build/")).is_empty());
        assert!(index.search_specs("quasar", None).is_empty());
    }

    #[test]
    fn decision_rows_are_found_by_id_and_text() {
        let index = index();
        let ids: Vec<&str> = index.decisions().iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["WID-D1", "WID-D2"]);
        let by_id = index.search_decisions("wid-d2");
        assert_eq!(by_id[0].item.decision, "No sprockets");
        assert_eq!(by_id[0].item.line, 16);
        let by_text = index.search_decisions("sun");
        assert_eq!(by_text.len(), 1);
        assert_eq!(by_text[0].item.id, "WID-D1");
        assert!(is_decision_id("EMCP-D12"));
        assert!(is_decision_id("A2-D3b"));
        assert!(!is_decision_id("ID"));
        assert!(!is_decision_id("-D1"));
        assert!(!is_decision_id("WID-Dx"));
    }

    #[test]
    fn symbols_are_public_items_with_exact_names_first() {
        let index = index();
        let names: Vec<(&str, &str)> = index
            .symbols()
            .iter()
            .map(|s| (s.kind, s.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("struct", "Widget"),
                ("fn", "spin"),
                ("fn", "rate"),
                ("mod", "spin_tests")
            ]
        );
        let hits = index.search_symbols("spin", None, None);
        assert_eq!(hits[0].item.name, "spin");
        assert_eq!(hits[1].item.name, "spin_tests");
        assert_eq!(index.search_symbols("spin", Some("mod"), None).len(), 1);
        assert!(index
            .search_symbols("spin", None, Some("euc_other"))
            .is_empty());
        assert_eq!(
            crate_of("engine/crates/core/euc_ecs/src/a/b.rs").as_deref(),
            Some("euc_ecs")
        );
        assert_eq!(crate_of("engine/crates/core/euc_ecs/tests/a.rs"), None);
    }

    /// The engine's own checkout: the real specs and crates index, and known items are found.
    #[test]
    fn the_engine_checkout_indexes() {
        let index = SearchIndex::load(crate::engine_checkout()).unwrap();
        assert!(index.sections().len() > 500);
        assert!(index.decisions().len() > 100);
        assert!(index.symbols().len() > 1000);
        let emcp = index.search_decisions("EMCP-D7");
        assert_eq!(emcp.len(), 1);
        assert!(emcp[0].item.path.ends_with("ai-tooling/engine-mcp.md"));
        let symbols = index.search_symbols("SearchIndex", Some("struct"), None);
        assert_eq!(symbols[0].item.crate_name, "euc_knowledge");
        let specs = index.search_specs("resource subscriptions", Some("modules/"));
        assert!(!specs.is_empty());
    }
}
