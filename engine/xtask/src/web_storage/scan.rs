//! The web storage step's source scans (VER-42, reviews/p4w-pr914-review.md C2, C3, N1): which
//! lines of a crate are test code, how test code makes GPU devices, where the test constructors
//! are called, and which render features a crate implements.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// VER-51 condition 4a: the pipeline helpers of [`super::CRATES`] and `euc_rhi` that other files
/// call, as (file, function, the index of the argument that becomes a pipeline's label), so
/// check 2 reads the label at their calls. A helper a file only calls itself, function or
/// closure, is found in that file. `the_listed_helpers_are_the_trees` keeps this list equal to
/// what `changed::helpers` finds.
pub const LABEL_HELPERS: &[(&str, &str, usize)] = &[
    (
        "crates/rendering/euc_lighting/src/gpu.rs",
        "fullscreen_pipeline",
        2,
    ),
    (
        "crates/rendering/euc_lighting/src/gpu.rs",
        "fullscreen_pipeline_targets",
        2,
    ),
];

/// Test-only features: code behind them is test code (`euc_renderer`'s `test-scene`, the
/// engine's `test-support`).
const TEST_FEATURES: &[&str] = &["test-scene", "test-support"];

// ---------- cfg predicates ----------

#[derive(Debug, PartialEq)]
enum Pred {
    Word(String),
    Pair(String, String),
    All(Vec<Pred>),
    Any(Vec<Pred>),
    Not(Box<Pred>),
}

fn parse_pred(text: &str) -> Option<(Pred, &str)> {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    let (word, rest) = text.split_at(end);
    let rest = rest.trim_start();
    if let Some(rest) = rest.strip_prefix('=') {
        let rest = rest.trim_start().strip_prefix('"')?;
        let close = rest.find('"')?;
        return Some((
            Pred::Pair(word.to_string(), rest[..close].to_string()),
            &rest[close + 1..],
        ));
    }
    if let Some(mut rest) = rest.strip_prefix('(') {
        let mut list = Vec::new();
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix(')') {
                rest = after;
                break;
            }
            let (pred, after) = parse_pred(rest)?;
            list.push(pred);
            rest = after.trim_start();
            if let Some(after) = rest.strip_prefix(',') {
                rest = after;
            }
        }
        let pred = match word {
            "all" => Pred::All(list),
            "any" => Pred::Any(list),
            "not" if list.len() == 1 => Pred::Not(Box::new(list.pop()?)),
            _ => return None,
        };
        return Some((pred, rest));
    }
    Some((Pred::Word(word.to_string()), rest))
}

fn implies_test(pred: &Pred) -> bool {
    match pred {
        Pred::Word(word) => word == "test",
        Pred::Pair(key, value) => key == "feature" && TEST_FEATURES.contains(&value.as_str()),
        Pred::All(list) => list.iter().any(implies_test),
        Pred::Any(list) => !list.is_empty() && list.iter().all(implies_test),
        Pred::Not(_) => false,
    }
}

/// Whether an attribute is a `#[cfg(...)]` that holds only in tests or under a test-only
/// feature: `cfg(test)`, `cfg(all(test, ...))`, `cfg(feature = "test-support")`; not
/// `cfg(any(test, feature = "tools"))` or `cfg(not(test))`.
pub fn test_only_cfg(attr: &str) -> bool {
    let Some(inner) = attr
        .trim()
        .strip_prefix("#[cfg(")
        .and_then(|rest| rest.trim_end().strip_suffix(")]"))
    else {
        return false;
    };
    match parse_pred(inner) {
        Some((pred, rest)) if rest.trim().is_empty() => implies_test(&pred),
        _ => false,
    }
}

// ---------- Items ----------

/// Where the item starting at byte `start` ends (its `;` or closing brace), skipping strings,
/// character literals and comments.
fn item_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
                continue;
            }
            b'r' if matches!(bytes.get(i + 1), Some(b'"') | Some(b'#'))
                && (i == 0 || !is_ident(bytes[i - 1])) =>
            {
                let hashes = bytes[i + 1..].iter().take_while(|b| **b == b'#').count();
                if bytes.get(i + 1 + hashes) == Some(&b'"') {
                    let close = format!("\"{}", "#".repeat(hashes));
                    let from = i + 2 + hashes;
                    i = text[from..]
                        .find(&close)
                        .map_or(bytes.len(), |at| from + at + close.len());
                    continue;
                }
            }
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' => {
                // A character literal ('{', '\'', '\u{7b}'), not a lifetime.
                if bytes.get(i + 1) == Some(&b'\\') {
                    if let Some(at) = text[i + 2..].find('\'') {
                        i += 2 + at;
                    }
                } else if bytes.get(i + 2) == Some(&b'\'') {
                    i += 2;
                }
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            b';' if depth == 0 => return i + 1,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// One source file: its text and which lines (0-based) are test code.
#[derive(Clone, Debug)]
pub struct Source {
    pub path: PathBuf,
    pub text: String,
    pub test: Vec<bool>,
}

impl Source {
    /// The test lines, numbered from 1.
    pub fn test_lines(&self) -> impl Iterator<Item = (usize, &str)> {
        self.text
            .lines()
            .enumerate()
            .filter(|(i, _)| self.test.get(*i).copied().unwrap_or(false))
            .map(|(i, line)| (i + 1, line))
    }

    /// The other lines, numbered from 1.
    pub fn code_lines(&self) -> impl Iterator<Item = (usize, &str)> {
        self.text
            .lines()
            .enumerate()
            .filter(|(i, _)| !self.test.get(*i).copied().unwrap_or(false))
            .map(|(i, line)| (i + 1, line))
    }

    /// The test code with other lines blanked, so byte offsets still give line numbers.
    pub fn test_text(&self) -> String {
        self.text
            .lines()
            .enumerate()
            .map(|(i, line)| {
                if self.test.get(i).copied().unwrap_or(false) {
                    line.to_string()
                } else {
                    String::new()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// An out-of-line `mod name;` and the `#[path]` it was given.
#[derive(Debug, PartialEq)]
pub struct ModDecl {
    pub name: String,
    pub path: Option<String>,
    /// Declared under a test-only cfg, or inside test code.
    pub test: bool,
}

/// A file's test-only regions (line ranges, 0-based, inclusive) and its out-of-line module
/// declarations.
pub type Regions = (Vec<(usize, usize)>, Vec<ModDecl>);

/// The [`Regions`] of a file.
pub fn regions(text: &str) -> Regions {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let line_of = |at: usize| line_starts.partition_point(|start| *start <= at) - 1;
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut mods = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if !trimmed.starts_with("#[") {
            i += 1;
            continue;
        }
        // An item's attributes, each possibly over several lines.
        let first = i;
        let mut attrs = Vec::new();
        while i < lines.len() && lines[i].trim_start().starts_with("#[") {
            let mut attr = String::new();
            let mut depth = 0i32;
            loop {
                let line = lines[i].trim();
                attr.push_str(line);
                depth += line.matches('[').count() as i32 - line.matches(']').count() as i32;
                i += 1;
                if depth <= 0 || i >= lines.len() {
                    break;
                }
            }
            attrs.push(attr);
            while i < lines.len() && lines[i].trim_start().starts_with("///") {
                i += 1;
            }
        }
        if i >= lines.len() {
            break;
        }
        let test = attrs.iter().any(|attr| test_only_cfg(attr));
        let start = line_starts[i];
        let end = item_end(text, start);
        if test {
            // Skip the whole item: it is test code.
            found.push((first, line_of(end.saturating_sub(1))));
            i = line_of(end.saturating_sub(1)).max(i) + 1;
        } else {
            // Look inside it: a test module can sit in any module or impl.
            i += 1;
        }
    }
    // Every out-of-line `mod name;`: test code when under a test-only cfg (its attributes are
    // in a found region with it) or inside a test region.
    for (index, line) in lines.iter().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(at) = words.iter().position(|w| *w == "mod") else {
            continue;
        };
        if !words[..at].iter().all(|w| w.starts_with("pub")) || words.len() != at + 2 {
            continue;
        }
        let Some(name) = words[at + 1].strip_suffix(';') else {
            continue;
        };
        // Its attributes: the `#[...]` lines just above.
        let path = lines[..index]
            .iter()
            .rev()
            .take_while(|l| l.trim_start().starts_with("#[") || l.trim_start().starts_with("///"))
            .find_map(|attr| {
                let rest = attr
                    .trim()
                    .strip_prefix("#[path")?
                    .trim_start()
                    .strip_prefix('=')?;
                let rest = rest.trim().strip_prefix('"')?;
                Some(rest[..rest.find('"')?].to_string())
            });
        mods.push(ModDecl {
            name: name.to_string(),
            path,
            test: found.iter().any(|(a, b)| (*a..=*b).contains(&index)),
        });
    }
    (found, mods)
}

/// The file `decl`, declared in `from`, lives in.
fn module_file(from: &Path, decl: &ModDecl) -> Vec<PathBuf> {
    let dir = from.parent().unwrap_or(Path::new(""));
    if let Some(path) = &decl.path {
        return vec![dir.join(path)];
    }
    let owns_dir = matches!(
        from.file_name().and_then(OsStr::to_str),
        Some("mod.rs" | "lib.rs" | "main.rs")
    ) || dir.file_name() == Some(OsStr::new("tests"))
        || dir.file_name() == Some(OsStr::new("benches"));
    let base = if owns_dir {
        dir.to_path_buf()
    } else {
        dir.join(from.file_stem().unwrap_or_default())
    };
    vec![
        base.join(format!("{}.rs", decl.name)),
        base.join(&decl.name).join("mod.rs"),
    ]
}

pub fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if path.file_name() != Some(OsStr::new("target")) {
                rust_files(&path, out);
            }
        } else if path.extension() == Some(OsStr::new("rs")) {
            out.push(path);
        }
    }
}

/// Reads a crate's sources and marks its test code: all of `tests/` and `benches/`, items
/// under a test-only cfg, and every file declared as a module from test code, out of line
/// included.
pub fn read_crate(dir: &Path) -> Vec<Source> {
    let mut paths = Vec::new();
    rust_files(dir, &mut paths);
    let files: Vec<(PathBuf, String)> = paths
        .into_iter()
        .filter_map(|path| Some((path.clone(), std::fs::read_to_string(&path).ok()?)))
        .collect();
    sources(dir, files)
}

/// [`read_crate`] over sources already read (`files` paths under `dir`).
pub fn sources(dir: &Path, files: Vec<(PathBuf, String)>) -> Vec<Source> {
    let scanned: Vec<Regions> = files.iter().map(|(_, text)| regions(text)).collect();
    let mut whole: BTreeSet<PathBuf> = files
        .iter()
        .filter(|(path, _)| {
            path.strip_prefix(dir)
                .ok()
                .and_then(|rel| rel.components().next())
                .is_some_and(|first| {
                    first.as_os_str() == OsStr::new("tests")
                        || first.as_os_str() == OsStr::new("benches")
                })
        })
        .map(|(path, _)| path.clone())
        .collect();
    // To a fixed point: a module declared from test code, or from a file that is all test
    // code, is all test code.
    loop {
        let before = whole.len();
        for ((path, _), (_, mods)) in files.iter().zip(&scanned) {
            let all = whole.contains(path);
            for decl in mods.iter().filter(|decl| all || decl.test) {
                for candidate in module_file(path, decl) {
                    if files.iter().any(|(p, _)| *p == candidate) {
                        whole.insert(candidate);
                    }
                }
            }
        }
        if whole.len() == before {
            break;
        }
    }
    files
        .into_iter()
        .zip(scanned)
        .map(|((path, text), (found, _))| {
            let count = text.lines().count();
            let all = whole.contains(&path);
            let test = (0..count)
                .map(|line| all || found.iter().any(|(a, b)| (*a..=*b).contains(&line)))
                .collect();
            Source { path, text, test }
        })
        .collect()
}

// ---------- K2: test devices take the profile ----------

const MAKERS: &[&str] = &["headless_with(", "create_device(", "create_device_async("];

/// The text from `open` (a `(` or `{`) to its match.
fn enclosed(text: &str, open: usize) -> &str {
    let (o, c) = if text.as_bytes()[open] == b'(' {
        (b'(', b')')
    } else {
        (b'{', b'}')
    };
    let mut depth = 0;
    for (i, b) in text.bytes().enumerate().skip(open) {
        if b == o {
            depth += 1;
        } else if b == c {
            depth -= 1;
            if depth == 0 {
                return &text[open..=i];
            }
        }
    }
    &text[open..]
}

fn line_at(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// Whether the desc variable `name` is given a `for_test()` desc in `text` before `at`, or is
/// a function's `DeviceDesc` parameter (whose callers' descs are checked where they are made).
fn bound_for_test(text: &str, name: &str, at: usize) -> bool {
    let before = &text[..at];
    let param = [
        format!("{name}: &DeviceDesc"),
        format!("{name}: DeviceDesc"),
        format!("{name}: &euc_rhi::DeviceDesc"),
    ];
    if param.iter().any(|p| before.contains(p.as_str())) {
        return true;
    }
    let lets = [
        format!("let {name} "),
        format!("let mut {name} "),
        format!("let {name}:"),
        format!("let mut {name}:"),
    ];
    let Some(bound) = lets.iter().filter_map(|l| before.rfind(l.as_str())).max() else {
        return false;
    };
    let rest = &before[bound..];
    let end = rest.find(";\n").map_or(rest.len(), |at| at + 1);
    rest[..end].contains("for_test()")
}

/// K2 for one file's test code: each way it makes a GPU device without the test constructors.
/// `Device::headless()`; a `DeviceDesc::default()` used as a value (a field read is fine); a
/// `DeviceDesc { .. }` literal not based on `DeviceDesc::for_test()`; and a call to
/// `headless_with`, `create_device` or `create_device_async` whose desc is not seen to come
/// from `for_test()`.
pub fn devices_skipping_the_profile(source: &Source) -> Vec<(usize, String)> {
    let text = source.test_text();
    let mut found = Vec::new();
    let mut flag = |at: usize, why: &str| {
        let line = line_at(&text, at);
        let shown = text.lines().nth(line - 1).unwrap_or("").trim();
        found.push((line, format!("{shown} ({why})")));
    };
    for (at, _) in text.match_indices("Device::headless()") {
        flag(at, "Device::headless()");
    }
    for (at, hit) in text.match_indices("DeviceDesc::default()") {
        if !text[at + hit.len()..].starts_with('.') {
            flag(at, "DeviceDesc::default()");
        }
    }
    // A file that imports another crate's `DeviceDesc` (euc_platform's input devices) names
    // the RHI's as `euc_rhi::DeviceDesc`.
    let other_desc = source.text.split(';').any(|item| {
        let item = item.trim_start();
        item.starts_with("use ")
            && item
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|w| w == "DeviceDesc")
            && !["use euc_rhi", "use crate", "use super"]
                .iter()
                .any(|own| item.starts_with(own))
    });
    for (at, hit) in text.match_indices("DeviceDesc") {
        if other_desc && !text[..at].ends_with("euc_rhi::") {
            continue;
        }
        let after = text[at + hit.len()..].trim_start_matches([' ', '\t']);
        if !after.starts_with('{') {
            continue;
        }
        let prefix = text[..at].trim_end();
        if prefix.ends_with("->") || prefix.ends_with("impl") || prefix.ends_with("for") {
            continue;
        }
        if at > 0 && is_ident(text.as_bytes()[at - 1]) {
            continue;
        }
        let open = at + hit.len() + (text[at + hit.len()..].len() - after.len());
        let body = enclosed(&text, open);
        if !body.contains("..DeviceDesc::for_test()")
            && !body.contains("..euc_rhi::DeviceDesc::for_test()")
        {
            flag(
                at,
                "a DeviceDesc literal not based on DeviceDesc::for_test()",
            );
        }
    }
    for maker in MAKERS {
        for (at, hit) in text.match_indices(maker) {
            if at > 0 && is_ident(text.as_bytes()[at - 1]) {
                continue;
            }
            if text[..at].trim_end().ends_with("fn") {
                continue;
            }
            let args = enclosed(&text, at + hit.len() - 1);
            if args.contains("for_test()") {
                continue;
            }
            // The desc is the last argument.
            let inner = args.trim_start_matches('(').trim_end_matches(')');
            let last = inner.rsplit(',').next().unwrap_or("").trim();
            let name = last.trim_start_matches('&').trim();
            let plain = !name.is_empty() && name.bytes().all(is_ident);
            if plain && bound_for_test(&text, name, at) {
                continue;
            }
            flag(
                at,
                "a device made from a desc not seen to come from DeviceDesc::for_test()",
            );
        }
    }
    // One finding a line: a call on a bad literal is found twice.
    found.sort();
    found.dedup_by_key(|(line, _)| *line);
    found
}

// ---------- N1: the test constructors stay in test code ----------

const TEST_CONSTRUCTORS: &[&str] = &[
    "DeviceDesc::for_test(",
    "Device::for_test(",
    "Device::headless_for_test(",
];

/// N1 for one file: a call to a test constructor outside test code and the test-only features.
pub fn test_constructors_outside_tests(source: &Source) -> Vec<(usize, String)> {
    source
        .code_lines()
        .filter(|(_, line)| {
            let code = line.split("//").next().unwrap_or("");
            TEST_CONSTRUCTORS.iter().any(|c| code.contains(c))
        })
        .map(|(n, line)| (n, line.trim().to_string()))
        .collect()
}

// ---------- G2: render features ----------

/// G2: each `impl RenderFeature for <Type>` outside test code, as `<crate>::<Type>`.
pub fn render_features(krate: &str, sources: &[Source]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for source in sources {
        for (_, line) in source.code_lines() {
            let line = line.trim_start();
            if !line.starts_with("impl") {
                continue;
            }
            let Some(at) = line.find("RenderFeature for ") else {
                continue;
            };
            let before = &line[..at];
            if !(before.ends_with(' ') || before.ends_with("::") || before.ends_with('>')) {
                continue;
            }
            let rest = &line[at + "RenderFeature for ".len()..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                found.insert(format!("{krate}::{name}"));
            }
        }
    }
    found
}

// ---------- G1: crates that make renderers ----------

/// A workspace package as `cargo metadata` gives it: its name, directory, and its normal
/// dependencies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub dir: PathBuf,
    pub normal_deps: BTreeSet<String>,
}

/// The workspace's packages from `cargo metadata --no-deps --format-version 1`.
pub fn packages(metadata: &serde_json::Value) -> Vec<Package> {
    let Some(list) = metadata["packages"].as_array() else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|p| {
            let name = p["name"].as_str()?.to_string();
            let dir = PathBuf::from(p["manifest_path"].as_str()?)
                .parent()?
                .to_path_buf();
            let normal_deps = p["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|d| d["kind"].is_null())
                .filter_map(|d| Some(d["name"].as_str()?.to_string()))
                .collect();
            Some(Package {
                name,
                dir,
                normal_deps,
            })
        })
        .collect()
}

/// Whether a crate's test code makes a GPU device.
pub fn tests_make_devices(sources: &[Source]) -> bool {
    const MAKES: &[&str] = &[
        "headless_for_test(",
        "Device::for_test(",
        "Device::headless(",
        "headless_with(",
        "create_device(",
        "create_device_async(",
    ];
    sources.iter().any(|source| {
        source
            .test_lines()
            .any(|(_, line)| MAKES.iter().any(|m| line.contains(m)))
    })
}

/// G1: the packages with a normal dependency on `euc_renderer` whose tests make a device and
/// that neither `known` nor `exempt` names.
pub fn unknown_renderer_crates(
    packages: &[Package],
    known: &[&str],
    exempt: &BTreeMap<String, String>,
    read: impl Fn(&Path) -> Vec<Source>,
) -> Vec<String> {
    packages
        .iter()
        .filter(|p| p.normal_deps.contains("euc_renderer"))
        .filter(|p| !known.contains(&p.name.as_str()) && !exempt.contains_key(&p.name))
        .filter(|p| tests_make_devices(&read(&p.dir)))
        .map(|p| p.name.clone())
        .collect()
}
