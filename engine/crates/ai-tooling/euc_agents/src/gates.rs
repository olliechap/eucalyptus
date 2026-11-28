//! The approval gate engine (AGENT-05): the approval gates a change needs, worked out from its
//! diff and the protected-area map, never from what an agent says about it. A task moved to
//! review with a workspace gets its gates written on it ([`crate::TaskStore::apply`]); a person
//! approves them by marking the task done. The engine only reports gates.
//!
//! | Gate | Raised by | Approvers |
//! |---|---|---|
//! | `protected:<area>` | a path under an area of `agents/protected-areas.ron` | the area's owners |
//! | `public_api:<crate>` | a public item of a crate added, removed or changed | `architect` |
//! | `unsafe` | a new or changed `unsafe` block, fn, impl or trait, or the `unsafe_code` lint touched | any person, with Miri or loom evidence |
//! | `dependency` | a dependency table of a `Cargo.toml`, or `Cargo.lock`, changed | `licence-owner` |
//! | `licence` | a `license` field, `deny.toml`, or a licence file changed | `licence-owner` |
//! | `budget` | a budget or threshold row of a spec table, or a budget or baseline file, changed | any person |
//! | `spec` | a module spec under `docs/game-engine/` changed beyond a typo (more than 4 words) | `architect` |
//! | `security` | crypto, auth or secret handling added, or a parser added to a network crate | `security` |
//!
//! The public API is read with `syn`: every `pub` item of each changed file under a crate's
//! `src/` (not `src/bin/`), with its module path from the file's place and its doc comments
//! left out. A struct's private fields, function bodies and constants' values are not API.
//! Visibility through private modules is not followed, so a `pub` item in a private module
//! counts as public (a false positive, never a miss). A file that does not parse falls back to
//! its changed `pub` lines.
//!
//! Code can reach a crate from a file not ending in `.rs`, through `#[path = "x.txt"] mod x;`,
//! `include!`, `include_str!` or `include_bytes!` (AGENT-18). A changed file a changed `.rs`
//! file names that way is scanned for `unsafe` and security as Rust, and raises the naming
//! crate's `public_api` gate, since its items are not read as API; adding, removing or changing
//! such a name raises it too. Source over [`SCAN_MAX_BYTES`] or nested deeper than
//! [`NEST_MAX`] is never parsed (a parser's recursion could overflow the stack): it is line
//! scanned, and a file over the size is not read at all and raises every gate its kind of file
//! could, with the evidence that it was not read.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use serde::{Deserialize, Serialize};

use crate::approval::glob;
use crate::plan::ProtectedAreas;

/// The largest file side the engine reads (AGENT-18). A larger one is not read, and the file
/// raises every gate its kind of file could, so a reviewer looks at it by hand.
pub const SCAN_MAX_BYTES: u64 = 4 << 20;

/// The deepest `(`, `[` or `{` nesting the engine hands to `syn` or walks (AGENT-18). Deeper
/// source is line scanned, so balanced delimiters cannot overflow the stack.
pub const NEST_MAX: usize = 128;

/// One file of a change: its project-relative path and its bytes before and after (`None` when
/// it did not exist on that side).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
    /// A side was over [`SCAN_MAX_BYTES`], so neither was read (AGENT-18).
    pub oversized: bool,
}

impl FileChange {
    fn text(side: &Option<Vec<u8>>) -> Option<&str> {
        side.as_deref().and_then(|b| std::str::from_utf8(b).ok())
    }

    /// The text before, or empty when the file was added or is not text.
    pub fn before_text(&self) -> &str {
        Self::text(&self.before).unwrap_or("")
    }

    pub fn after_text(&self) -> &str {
        Self::text(&self.after).unwrap_or("")
    }
}

/// A change: the files it touches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeSet {
    pub files: Vec<FileChange>,
}

/// What raised a gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
    Protected,
    PublicApi,
    Unsafe,
    Dependency,
    Licence,
    Budget,
    Spec,
    Security,
}

impl GateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Protected => "protected",
            Self::PublicApi => "public_api",
            Self::Unsafe => "unsafe",
            Self::Dependency => "dependency",
            Self::Licence => "licence",
            Self::Budget => "budget",
            Self::Spec => "spec",
            Self::Security => "security",
        }
    }
}

/// An approval a change needs before it merges.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalGate {
    /// `kind`, or `kind:key` for gates kept apart by area or crate: `protected:engine/layers.ron`,
    /// `public_api:euc_agents`.
    pub id: String,
    pub kind: GateKind,
    /// Roles from `agents/people.ron`, or people's names; any one may approve. Empty: any person.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvers: Vec<String>,
    /// The changed paths that raised it.
    pub paths: Vec<String>,
    /// What the detector saw, one line each: the API items that changed, the unsafe blocks
    /// added, the dependency lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

/// Evidence lines kept per gate; the rest are counted.
const EVIDENCE_MAX: usize = 12;

/// Words a spec edit may change and still be a typo fix.
const TYPO_WORDS: usize = 4;

#[derive(Default)]
struct Gates(BTreeMap<String, ApprovalGate>);

impl Gates {
    fn raise(
        &mut self,
        kind: GateKind,
        key: Option<&str>,
        approvers: &[&str],
        path: &str,
        evidence: impl IntoIterator<Item = String>,
    ) {
        let id = match key {
            Some(key) => format!("{}:{key}", kind.as_str()),
            None => kind.as_str().to_string(),
        };
        let gate = self.0.entry(id.clone()).or_insert_with(|| ApprovalGate {
            id,
            kind,
            approvers: approvers.iter().map(|a| a.to_string()).collect(),
            paths: Vec::new(),
            evidence: Vec::new(),
        });
        if !gate.paths.iter().any(|p| p == path) {
            gate.paths.push(path.to_string());
        }
        gate.evidence.extend(evidence);
    }

    fn finish(self) -> Vec<ApprovalGate> {
        let mut gates: Vec<ApprovalGate> = self.0.into_values().collect();
        for gate in &mut gates {
            gate.paths.sort();
            gate.evidence.dedup();
            if gate.evidence.len() > EVIDENCE_MAX {
                let more = gate.evidence.len() - EVIDENCE_MAX;
                gate.evidence.truncate(EVIDENCE_MAX);
                gate.evidence.push(format!("and {more} more"));
            }
        }
        gates.sort_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
        gates
    }
}

/// The gates `change` needs, sorted by kind then id.
pub fn required_gates(change: &ChangeSet, protected: &ProtectedAreas) -> Vec<ApprovalGate> {
    let mut gates = Gates::default();
    let included = included_files(change);
    for file in &change.files {
        let path = file.path.as_str();
        for area in &protected.areas {
            if glob(&area.path, path) {
                let owners: Vec<&str> = area.owners.iter().map(String::as_str).collect();
                gates.raise(
                    GateKind::Protected,
                    Some(&area.path),
                    &owners,
                    path,
                    (!area.why.is_empty()).then(|| area.why.clone()),
                );
            }
        }
        if file.oversized {
            unread(&mut gates, file, included.get(path));
            continue;
        }
        if path.ends_with(".rs") {
            rust_file(&mut gates, file);
        } else if let Some(by) = included.get(path) {
            included_file(&mut gates, file, by);
        } else {
            unclaimed_file(&mut gates, file);
        }
        manifest(&mut gates, file);
        docs(&mut gates, file);
    }
    gates.finish()
}

/// A file over [`SCAN_MAX_BYTES`]: every gate its kind of file could raise, unread.
fn unread(gates: &mut Gates, file: &FileChange, included_by: Option<&String>) {
    let path = file.path.as_str();
    let why = format!(
        "over {} MiB, so not read: review it by hand",
        SCAN_MAX_BYTES >> 20
    );
    // Any file, in a crate's folder (beside `Cargo.toml` too) or in none, may be Rust some
    // include names in a shape the parser does not see, so it fails closed, a known kind too: an
    // unread doc or manifest cannot be token scanned (AGENT-21, AGENT-22).
    {
        let owner = included_by.map_or(path, String::as_str);
        let krate = crate_of(owner).unwrap_or_else(|| owner.to_string());
        gates.raise(
            GateKind::PublicApi,
            Some(&krate),
            &["architect"],
            path,
            [why.clone()],
        );
        gates.raise(GateKind::Unsafe, None, &[], path, [why.clone()]);
        gates.raise(GateKind::Security, None, &["security"], path, [why.clone()]);
    }
    let name = file_name(path);
    if name == "Cargo.toml" || name == "Cargo.lock" {
        gates.raise(
            GateKind::Dependency,
            None,
            &["licence-owner"],
            path,
            [why.clone()],
        );
    }
    let upper = name.to_ascii_uppercase();
    if name == "deny.toml"
        || name == "Cargo.toml"
        || ["LICENSE", "LICENCE", "COPYING"]
            .iter()
            .any(|l| upper.starts_with(l))
    {
        gates.raise(
            GateKind::Licence,
            None,
            &["licence-owner"],
            path,
            [why.clone()],
        );
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("budget") || lower.contains("baseline") {
        gates.raise(GateKind::Budget, None, &[], path, [why.clone()]);
    }
    if path.starts_with("docs/game-engine/") && path.ends_with(".md") {
        gates.raise(GateKind::Spec, None, &["architect"], path, [why.clone()]);
        gates.raise(GateKind::Budget, None, &[], path, [why]);
    }
}

/// The crate a path is in: the folder before its `src/`, `tests/`, `benches/` or `examples/`.
fn crate_of(path: &str) -> Option<String> {
    ["/src/", "/tests/", "/benches/", "/examples/"]
        .iter()
        .filter_map(|dir| path.split_once(dir))
        .map(|(root, _)| root.rsplit('/').next().unwrap_or(root).to_string())
        .find(|krate| !krate.is_empty())
}

/// Changed files that are not `.rs` but that a changed `.rs` file names through `#[path]`
/// (also under `cfg_attr`), `include!`, `include_str!` or `include_bytes!`, on either side, each
/// with the first `.rs` file naming it. A name that cannot be resolved (`env!` other than a
/// leading `env!("CARGO_MANIFEST_DIR")`, a macro, a path out of the project), and every file that
/// is line scanned, fails closed: every changed file in the change that is not `.rs`, in any
/// crate or none, counts as named (AGENT-20).
fn included_files(change: &ChangeSet) -> BTreeMap<String, String> {
    let changed: BTreeSet<&str> = change.files.iter().map(|f| f.path.as_str()).collect();
    let mut out = BTreeMap::new();
    for file in change.files.iter().filter(|f| f.path.ends_with(".rs")) {
        for side in [file.before_text(), file.after_text()] {
            for (_, name) in inclusions(side) {
                match name.and_then(|name| resolve(&file.path, &name)) {
                    Some(target) => {
                        if !target.ends_with(".rs") && changed.contains(target.as_str()) {
                            out.entry(target).or_insert_with(|| file.path.clone());
                        }
                    }
                    None => {
                        for other in &changed {
                            if !other.ends_with(".rs") {
                                out.entry(other.to_string())
                                    .or_insert_with(|| file.path.clone());
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// The folder of the crate a path is in, with its trailing `/`: what comes before its `src/`,
/// `tests/`, `benches/` or `examples/`.
fn crate_root(path: &str) -> Option<&str> {
    ["/src/", "/tests/", "/benches/", "/examples/"]
        .iter()
        .filter_map(|dir| path.find(dir).map(|at| &path[..=at]))
        .min_by_key(|root| root.len())
}

/// What [`path_tokens`] puts first for a leading `env!("CARGO_MANIFEST_DIR")`: a NUL, which a
/// string literal the scan reads never holds.
const MANIFEST_DIR: &str = "\0CARGO_MANIFEST_DIR";

/// `name` relative to the folder of the `.rs` file at `from` (or to its crate's folder, for a
/// name that starts with [`MANIFEST_DIR`] then `/`), with `.` and `..` resolved; `None` for an
/// absolute name, one that climbs out of the project, a crate folder that cannot be found, or a
/// [`MANIFEST_DIR`] not followed by `/`.
fn resolve(from: &str, name: &str) -> Option<String> {
    let (from, name) = match name.strip_prefix(MANIFEST_DIR) {
        // Only a `/` ends the crate's folder: `"_evil/…"` names a sibling folder (AGENT-20).
        Some(rest) => (
            format!("{}Cargo.toml", crate_root(from)?),
            rest.strip_prefix('/')?,
        ),
        None => (from.to_string(), name),
    };
    if name.starts_with('/') || name.contains('\\') || name.contains(':') || name.contains('\0') {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Every `#[path = "…"]` (also inside `#[cfg_attr(…, path = "…")]`), `include!`,
/// `include_str!` and `include_bytes!` in `src`: the form and the path, from one string literal
/// or a `concat!` of string literals (the first part may be `env!("CARGO_MANIFEST_DIR")`), or
/// `None` for a path that is neither (`env!`, a macro). Read from tokens, or from lines when the
/// source does not tokenise or is too deep. The line scan is a degraded mode: it always adds one
/// `None`, so a line-scanned file fails closed whatever its lines say (AGENT-20).
fn inclusions(src: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    match tokens_of(src) {
        Some(stream) => walk_inclusions(stream, &mut out, 0),
        None => {
            out.push(("line scan".to_string(), None));
            for line in src.lines() {
                let code = line.split("//").next().unwrap_or("");
                for form in ["include!", "include_str!", "include_bytes!", "#[path"] {
                    if code.contains(form) {
                        let name = code.split('"').nth(1).map(str::to_string);
                        let plain = code.matches('"').count() == 2
                            && code.matches('!').count() <= usize::from(form != "#[path");
                        out.push((
                            form.trim_start_matches("#[").to_string(),
                            name.filter(|_| plain),
                        ));
                    }
                }
                if code.contains("cfg_attr") && code.contains("path") {
                    out.push(("path".to_string(), None));
                }
            }
        }
    }
    out
}

/// A string literal's text, for a plain literal with no escapes.
fn string_literal(t: Option<&TokenTree>) -> Option<String> {
    match t {
        Some(TokenTree::Literal(l)) => {
            let text = l.to_string();
            text.strip_prefix('"')
                .and_then(|t| t.strip_suffix('"'))
                .filter(|t| !t.contains('\\') && !t.contains('\0'))
                .map(str::to_string)
        }
        _ => None,
    }
}

/// The path that `tokens` spell: one string literal, or `concat!(…)` of string literals whose first
/// part may be `env!("CARGO_MANIFEST_DIR")`, spelt with [`MANIFEST_DIR`] (AGENT-20).
fn path_tokens(tokens: &[TokenTree]) -> Option<String> {
    match tokens {
        [one] => string_literal(Some(one)),
        [TokenTree::Ident(id), TokenTree::Punct(bang), TokenTree::Group(g)]
            if id == "concat" && bang.as_char() == '!' =>
        {
            let parts: Vec<TokenTree> = g.stream().into_iter().collect();
            let mut path = String::new();
            let split = parts.split(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','));
            for (i, part) in split.enumerate() {
                match part {
                    [] => {}
                    [one] => path.push_str(&string_literal(Some(one))?),
                    [TokenTree::Ident(env), TokenTree::Punct(bang), TokenTree::Group(arg)]
                        if i == 0
                            && env == "env"
                            && bang.as_char() == '!'
                            && arg.delimiter() == Delimiter::Parenthesis
                            && string_literal(arg.stream().into_iter().next().as_ref())
                                .is_some_and(|v| v == "CARGO_MANIFEST_DIR")
                            && arg.stream().into_iter().count() == 1 =>
                    {
                        path.push_str(MANIFEST_DIR)
                    }
                    _ => return None,
                }
            }
            Some(path)
        }
        _ => None,
    }
}

/// The `path = …` attributes inside the attribute tokens `attr`: `path = "…"` itself, or each
/// one in a `cfg_attr(condition, …)`, nested too (AGENT-20).
fn path_attributes(attr: &[TokenTree], out: &mut Vec<(String, Option<String>)>, depth: usize) {
    if depth > NEST_MAX {
        return;
    }
    match attr {
        [TokenTree::Ident(id), TokenTree::Punct(eq), rest @ ..]
            if id == "path" && eq.as_char() == '=' =>
        {
            out.push(("path".to_string(), path_tokens(rest)));
        }
        [TokenTree::Ident(id), TokenTree::Group(g)]
            if id == "cfg_attr" && g.delimiter() == Delimiter::Parenthesis =>
        {
            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
            // The first part is the condition; each other part is an attribute.
            for part in inner
                .split(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','))
                .skip(1)
            {
                path_attributes(part, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn walk_inclusions(stream: TokenStream, out: &mut Vec<(String, Option<String>)>, depth: usize) {
    if depth > NEST_MAX {
        return;
    }
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (i, tree) in tokens.iter().enumerate() {
        match tree {
            TokenTree::Ident(id)
                if matches!(
                    id.to_string().as_str(),
                    "include" | "include_str" | "include_bytes"
                ) && matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!') =>
            {
                let name = match tokens.get(i + 2) {
                    Some(TokenTree::Group(g)) => {
                        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                        path_tokens(&inner)
                    }
                    _ => None,
                };
                out.push((format!("{id}!"), name));
            }
            TokenTree::Group(g) if g.delimiter() == Delimiter::Bracket => {
                let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                let before = out.len();
                path_attributes(&inner, out, depth + 1);
                if out.len() == before {
                    walk_inclusions(g.stream(), out, depth + 1);
                }
            }
            TokenTree::Group(g) => walk_inclusions(g.stream(), out, depth + 1),
            _ => {}
        }
    }
}

/// A non-`.rs` file a changed `.rs` file names: scanned as Rust for `unsafe` and security, and
/// the naming crate's API gate raised, since its items are not read.
fn included_file(gates: &mut Gates, file: &FileChange, by: &str) {
    let path = file.path.as_str();
    let krate = crate_of(by).unwrap_or_else(|| by.to_string());
    gates.raise(
        GateKind::PublicApi,
        Some(&krate),
        &["architect"],
        path,
        [format!(
            "{path} is compiled into {krate} from {by}; its items are not read as API"
        )],
    );
    unsafe_and_security(gates, file);
}

/// A changed file that is not `.rs` and that no include the parser read names (AGENT-21). Any
/// include shape the parser does not follow (`#[path]` in an inline `mod`, a renamed `include!`,
/// `r#include!`, an include in an unchanged file) can compile it as Rust, so it fails closed: unless
/// it is a kind the gates read another way ([`known_kind`]: manifests and docs), every side with
/// text is scanned for `unsafe` and security as an included file is, whether or not it parses. A
/// trailing-token payload (`unsafe { … }; junk`, which rustc compiles under
/// `#[allow(incomplete_include)]`) parses as neither a file nor an expression, so a parse result
/// may not decide the scan; source that does not tokenise is line scanned (`unsafe_spans`). The
/// parser only narrows: a side that parses as a Rust file holding items raises its crate's API gate
/// (the path's own, when it is in no crate). A side too deeply nested to parse fails closed. Data
/// that says `unsafe` therefore raises the `unsafe` gate: that is the trade the ruling chose.
fn unclaimed_file(gates: &mut Gates, file: &FileChange) {
    let path = file.path.as_str();
    if known_kind(path) {
        known_file(gates, file);
        return;
    }
    let krate = crate_of(path).unwrap_or_else(|| path.to_string());
    let (before, after) = (file.before_text(), file.after_text());
    if nesting(before) > NEST_MAX || nesting(after) > NEST_MAX {
        let why =
            format!("{path} is too deeply nested to read; if Rust includes it, review it by hand");
        gates.raise(
            GateKind::PublicApi,
            Some(&krate),
            &["architect"],
            path,
            [why.clone()],
        );
        gates.raise(GateKind::Unsafe, None, &[], path, [why]);
        return;
    }
    let items = |src: &str| syn::parse_file(src).is_ok_and(|f| !f.items.is_empty());
    if before != after && (items(before) || items(after)) {
        gates.raise(
            GateKind::PublicApi,
            Some(&krate),
            &["architect"],
            path,
            [format!(
                "{path} reads as Rust items that no include the gates parsed names; if {krate} \
                 includes it, they are API"
            )],
        );
    }
    unsafe_and_security(gates, file);
}

/// A file that is not `.rs` whose kind the gates read another way, so an unclaimed change to it is
/// not line scanned (AGENT-21), only token scanned ([`known_file`]): crate manifests and Markdown
/// docs outside a crate's source folders, and the workspace files (the lock, `deny.toml`,
/// `rust-toolchain.toml`) only in a folder in [`WORKSPACE_ROOTS`]. rustc includes a file whatever
/// its name, and the gates read no manifest or doc under `src/`, `tests/`, `benches/` or
/// `examples/` (in any letter case, which is one folder on macOS and Windows) and no workspace
/// file anywhere else, so `src/notes.md`, `Src/notes.md`, `src/x/Cargo.toml` or a nested
/// `Cargo.lock` is scanned like any other unclaimed file (AGENT-22).
fn known_kind(path: &str) -> bool {
    let name = file_name(path);
    if matches!(name, "Cargo.lock" | "deny.toml" | "rust-toolchain.toml") {
        let folder = &path[..path.len() - name.len()];
        return WORKSPACE_ROOTS.contains(&folder);
    }
    (path.ends_with(".md") || name == "Cargo.toml") && !in_source_folder(path)
}

/// The folders, with their trailing `/`, where the repository keeps a workspace's lock,
/// `deny.toml` or `rust-toolchain.toml`: the repository root, the engine's workspace and the fuzz
/// workspace. A test checks every tracked one is in a folder listed here (AGENT-22).
pub const WORKSPACE_ROOTS: &[&str] = &["", "engine/", "engine/fuzz/"];

/// Whether a path has a `src`, `tests`, `benches` or `examples` folder in it, at any depth and
/// in any letter case.
pub(crate) fn in_source_folder(path: &str) -> bool {
    let mut folders = path.split('/');
    folders.next_back();
    folders.any(|f| {
        ["src", "tests", "benches", "examples"]
            .iter()
            .any(|dir| f.eq_ignore_ascii_case(dir))
    })
}

/// An unclaimed change to a known kind ([`known_kind`]), read as Rust whenever it lexes
/// (AGENT-22). Any include can compile a doc or manifest as Rust, from an unchanged file too,
/// wherever it is (a crate-root `README.md`, `data/Cargo.toml`); a payload that compiles lexes,
/// so each side that tokenises is scanned for new `unsafe` tokens, and one that parses as a Rust
/// file with items raises its crate's API gate, as for any unclaimed file. Markdown with a
/// backtick or a lone quote, and prose, do not lex, and TOML and locks lex but hold no `unsafe`
/// token (`unsafe_code` is one identifier), so only the line scan is dropped: a known kind is not
/// read line by line for `unsafe` or for the security words, which every lock bump naming
/// `rustls` would raise. A side too deeply nested to tokenise fails closed.
fn known_file(gates: &mut Gates, file: &FileChange) {
    let path = file.path.as_str();
    let krate = crate_of(path).unwrap_or_else(|| path.to_string());
    let (before, after) = (file.before_text(), file.after_text());
    if before == after {
        return;
    }
    if nesting(before) > NEST_MAX || nesting(after) > NEST_MAX {
        let why =
            format!("{path} is too deeply nested to read; if Rust includes it, review it by hand");
        gates.raise(
            GateKind::PublicApi,
            Some(&krate),
            &["architect"],
            path,
            [why.clone()],
        );
        gates.raise(GateKind::Unsafe, None, &[], path, [why]);
        return;
    }
    let items = |src: &str| syn::parse_file(src).is_ok_and(|f| !f.items.is_empty());
    if items(before) || items(after) {
        gates.raise(
            GateKind::PublicApi,
            Some(&krate),
            &["architect"],
            path,
            [format!(
                "{path} reads as Rust items that no include the gates parsed names; if {krate} \
                 includes it, they are API"
            )],
        );
    }
    let spans = |src: &str| {
        let mut out = Vec::new();
        if let Some(stream) = tokens_of(src) {
            walk_unsafe(stream, &mut out);
        }
        out
    };
    let mut old = count(spans(before));
    let mut fresh = Vec::new();
    for span in spans(after) {
        match old.get_mut(&span) {
            Some(n) if *n > 0 => *n -= 1,
            _ => fresh.push(span),
        }
    }
    if !fresh.is_empty() {
        let mut evidence: Vec<String> = fresh.iter().map(|u| format!("+ {}", clip(u))).collect();
        evidence.push(format!(
            "{path} lexes as Rust; if an include compiles it, attach Miri or loom evidence"
        ));
        gates.raise(GateKind::Unsafe, None, &[], path, evidence);
    }
}

/// Source the engine may parse: within [`SCAN_MAX_BYTES`] and [`NEST_MAX`], tokenised.
fn tokens_of(src: &str) -> Option<TokenStream> {
    if src.len() as u64 > SCAN_MAX_BYTES || nesting(src) > NEST_MAX {
        return None;
    }
    TokenStream::from_str(src).ok()
}

/// The deepest `(`, `[` and `{` nesting in `src`, counting every one, in strings and comments
/// too: an overcount only sends a file to the line scan.
fn nesting(src: &str) -> usize {
    let (mut depth, mut max) = (0usize, 0usize);
    for b in src.bytes() {
        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                max = max.max(depth);
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

/// The gates of task `id`'s workspace diff against the project's protected-area map, or `None`
/// when the task has no workspace. A workspace that is there but does not open, or whose diff
/// cannot be read, is an error: a task never shows "no gates" because its gates could not be
/// worked out.
pub fn review_gates(
    project: &std::path::Path,
    id: u64,
) -> Result<Option<Vec<ApprovalGate>>, String> {
    Ok(review_change(project, id)?.map(|review| review.gates))
}

/// A task's gates, and a digest of the diff they came from (AGENT-18).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateReview {
    pub gates: Vec<ApprovalGate>,
    /// blake3 of every changed path and both sides' bytes, in path order: equal gates over a
    /// different diff have a different digest.
    pub digest: String,
}

/// The digest of a change: each file's path, whether it was read, and both sides' bytes, each
/// length-prefixed so no two changes run together into one.
pub fn change_digest(change: &ChangeSet) -> String {
    let mut files: Vec<&FileChange> = change.files.iter().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hasher = blake3::Hasher::new();
    let mut put = |bytes: Option<&[u8]>| match bytes {
        Some(bytes) => {
            hasher.update(&[1]);
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        None => {
            hasher.update(&[0]);
        }
    };
    for file in files {
        put(Some(file.path.as_bytes()));
        put(Some(&[u8::from(file.oversized)]));
        put(file.before.as_deref());
        put(file.after.as_deref());
    }
    hasher.finalize().to_hex().to_string()
}

/// [`review_gates`] with the diff's digest. A task whose worktree is gone but whose `.base` file
/// or branch remains had a workspace: that is an error, never "no workspace" (AGENT-18).
pub fn review_change(project: &std::path::Path, id: u64) -> Result<Option<GateReview>, String> {
    let workspace = match crate::Workspace::open(project, &id.to_string()) {
        Ok(workspace) => workspace,
        Err(crate::WorkspaceError::Missing(_)) => {
            let left = crate::Workspace::leftovers(project, &id.to_string());
            if left.is_empty() {
                return Ok(None);
            }
            return Err(format!(
                "task {id}'s worktree is gone but its workspace is not ({}), so its approval \
                 gates cannot be worked out. Put the worktree back, or remove the workspace \
                 whole",
                left.join(", ")
            ));
        }
        Err(err) => {
            return Err(format!(
                "task {id}'s workspace is there but does not open, so its approval gates cannot \
                 be worked out: {err}"
            ));
        }
    };
    let change = workspace.change_set().map_err(|err| {
        format!(
            "task {id}'s diff cannot be read, so its approval gates cannot be worked out: {err}"
        )
    })?;
    let protected = ProtectedAreas::load(project)?;
    Ok(Some(GateReview {
        gates: required_gates(&change, &protected),
        digest: change_digest(&change),
    }))
}

/// Why a task whose review showed `shown` cannot move to done when its diff now needs `now`,
/// or `None` when they are the same gates with the same paths and evidence.
pub fn gates_changed(id: u64, shown: &[ApprovalGate], now: &[ApprovalGate]) -> Option<String> {
    if shown == now {
        return None;
    }
    let ids = |gates: &[ApprovalGate]| {
        if gates.is_empty() {
            "none".to_string()
        } else {
            gates
                .iter()
                .map(|g| g.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    let (was, is) = (ids(shown), ids(now));
    let what = if was == is {
        format!("the same gates ({is}) with different paths, evidence or approvers")
    } else {
        format!("the review showed {was}, and the diff now needs {is}")
    };
    Some(format!(
        "task {id}'s diff changed after its approval gates were worked out: {what}. Move it back \
         to in progress and to review again, so a person approves the gates of the diff as it is"
    ))
}

/// One line for the task's history naming the gates, or `None` when there are none.
pub fn gates_note(gates: &[ApprovalGate]) -> Option<String> {
    if gates.is_empty() {
        return None;
    }
    let ids: Vec<&str> = gates.iter().map(|g| g.id.as_str()).collect();
    Some(format!("Approval gates: {}.", ids.join(", ")))
}

// ---------- Rust sources: public API, unsafe, security ----------

fn rust_file(gates: &mut Gates, file: &FileChange) {
    let (before, after) = (file.before_text(), file.after_text());
    let path = file.path.as_str();
    if let Some((krate, module)) = crate_module(path) {
        let api = match (public_items(before, &module), public_items(after, &module)) {
            (Some(old), Some(new)) => {
                let removed = old.difference(&new).map(|i| format!("- {i}"));
                let added = new.difference(&old).map(|i| format!("+ {i}"));
                removed.chain(added).collect::<Vec<_>>()
            }
            // A side that does not parse: its changed `pub` lines stand in.
            _ => {
                let (added, removed) = changed_lines(before, after);
                removed
                    .iter()
                    .map(|l| format!("- {}", l.trim()))
                    .chain(added.iter().map(|l| format!("+ {}", l.trim())))
                    .filter(|l| l[2..].starts_with("pub ") || l[2..].starts_with("pub("))
                    .filter(|l| {
                        !l[2..].starts_with("pub(crate)") && !l[2..].starts_with("pub(super)")
                    })
                    .collect()
            }
        };
        if !api.is_empty() {
            gates.raise(GateKind::PublicApi, Some(&krate), &["architect"], path, api);
        }
    }

    // A name added, removed or changed for code or data outside the `.rs` files (AGENT-18).
    let names = |src: &str| -> Vec<String> {
        inclusions(src)
            .into_iter()
            .map(|(form, name)| {
                let name = name.map(|n| n.replace(MANIFEST_DIR, "$CARGO_MANIFEST_DIR"));
                format!("{form}({})", name.as_deref().unwrap_or("not a literal"))
            })
            .collect()
    };
    let (old, new) = (names(before), names(after));
    let named = diff_multiset(&old, &new);
    if !named.is_empty() {
        let krate = crate_of(path).unwrap_or_else(|| path.to_string());
        gates.raise(
            GateKind::PublicApi,
            Some(&krate),
            &["architect"],
            path,
            named,
        );
    }

    unsafe_and_security(gates, file);
}

/// The `unsafe` and security gates of a file read as Rust.
fn unsafe_and_security(gates: &mut Gates, file: &FileChange) {
    let (before, after) = (file.before_text(), file.after_text());
    let path = file.path.as_str();
    let fresh = new_unsafe(before, after);
    let (added, removed) = changed_lines(before, after);
    let lint = added
        .iter()
        .chain(&removed)
        .any(|l| l.contains("unsafe_code"));
    if !fresh.is_empty() || lint {
        let mut evidence: Vec<String> = fresh.iter().map(|u| format!("+ {}", clip(u))).collect();
        if lint {
            evidence.push("the `unsafe_code` lint changed".into());
        }
        evidence.push("attach Miri or loom evidence".into());
        gates.raise(GateKind::Unsafe, None, &[], path, evidence);
    }

    let security = security_lines(path, &added);
    if !security.is_empty() {
        gates.raise(
            GateKind::Security,
            None,
            &["security"],
            path,
            security
                .into_iter()
                .map(|l| format!("+ {}", clip(l.trim()))),
        );
    }
}

/// The crate and module prefix of a source file under a crate's `src/`: `("euc_agents",
/// "crate::gates::")`. `None` for tests, benches, examples, binaries and build scripts.
fn crate_module(path: &str) -> Option<(String, String)> {
    let (root, rel) = path.split_once("/src/")?;
    let krate = root.rsplit('/').next()?.to_string();
    if rel.starts_with("bin/") || krate.is_empty() {
        return None;
    }
    let rel = rel.strip_suffix(".rs")?;
    let mut parts: Vec<&str> = rel.split('/').collect();
    if matches!(parts.last(), Some(&"lib") | Some(&"mod") | Some(&"main")) {
        parts.pop();
    }
    let mut module = String::from("crate::");
    for part in parts {
        module.push_str(part);
        module.push_str("::");
    }
    Some((krate, module))
}

/// Every public item of a source file, as one normalised line each.
fn public_items(src: &str, module: &str) -> Option<BTreeSet<String>> {
    // `syn` recurses on nesting: deep or huge source takes the line fallback (AGENT-18).
    if src.len() as u64 > SCAN_MAX_BYTES || nesting(src) > NEST_MAX {
        return None;
    }
    let file = syn::parse_file(src).ok()?;
    let mut out = BTreeSet::new();
    items(&file.items, module, &mut out);
    Some(out)
}

fn public(vis: &syn::Visibility) -> bool {
    matches!(vis, syn::Visibility::Public(_))
}

fn no_docs(attrs: &mut Vec<syn::Attribute>) {
    attrs.retain(|a| !a.path().is_ident("doc"));
}

fn tokens(t: &impl ToTokens) -> String {
    t.to_token_stream().to_string()
}

fn fields(fields: &mut syn::Fields, all: bool) {
    let list = match fields {
        syn::Fields::Named(f) => &mut f.named,
        syn::Fields::Unnamed(f) => &mut f.unnamed,
        syn::Fields::Unit => return,
    };
    let kept: syn::punctuated::Punctuated<syn::Field, syn::Token![,]> = list
        .iter()
        .filter(|f| all || public(&f.vis))
        .cloned()
        .map(|mut f| {
            no_docs(&mut f.attrs);
            f
        })
        .collect();
    *list = kept;
}

fn items(list: &[syn::Item], module: &str, out: &mut BTreeSet<String>) {
    use syn::Item;
    for item in list {
        let line = match item {
            Item::Fn(f) if public(&f.vis) => tokens(&f.sig),
            Item::Struct(s) if public(&s.vis) => {
                let mut s = s.clone();
                no_docs(&mut s.attrs);
                fields(&mut s.fields, false);
                tokens(&s)
            }
            Item::Union(u) if public(&u.vis) => {
                let mut u = u.clone();
                no_docs(&mut u.attrs);
                let mut named = syn::Fields::Named(u.fields.clone());
                fields(&mut named, false);
                if let syn::Fields::Named(n) = named {
                    u.fields = n;
                }
                tokens(&u)
            }
            Item::Enum(e) if public(&e.vis) => {
                let mut e = e.clone();
                no_docs(&mut e.attrs);
                for v in &mut e.variants {
                    no_docs(&mut v.attrs);
                    fields(&mut v.fields, true);
                }
                tokens(&e)
            }
            Item::Trait(t) if public(&t.vis) => {
                let mut t = t.clone();
                no_docs(&mut t.attrs);
                for i in &mut t.items {
                    match i {
                        syn::TraitItem::Fn(f) => {
                            no_docs(&mut f.attrs);
                            f.default = None;
                            f.semi_token = Some(Default::default());
                        }
                        syn::TraitItem::Const(c) => {
                            no_docs(&mut c.attrs);
                            c.default = None;
                        }
                        syn::TraitItem::Type(ty) => no_docs(&mut ty.attrs),
                        _ => {}
                    }
                }
                tokens(&t)
            }
            Item::Type(t) if public(&t.vis) => {
                let mut t = t.clone();
                no_docs(&mut t.attrs);
                tokens(&t)
            }
            Item::Const(c) if public(&c.vis) => format!("const {}: {}", c.ident, tokens(&c.ty)),
            Item::Static(s) if public(&s.vis) => format!(
                "static {}{}: {}",
                if matches!(s.mutability, syn::StaticMutability::Mut(_)) {
                    "mut "
                } else {
                    ""
                },
                s.ident,
                tokens(&s.ty)
            ),
            Item::Use(u) if public(&u.vis) => format!("use {}", tokens(&u.tree)),
            Item::Macro(m) if m.attrs.iter().any(|a| a.path().is_ident("macro_export")) => {
                match &m.ident {
                    Some(name) => format!("macro {name}"),
                    None => continue,
                }
            }
            Item::Mod(m) if public(&m.vis) => {
                let inner = format!("{module}{}::", m.ident);
                if let Some((_, content)) = &m.content {
                    items(content, &inner, out);
                }
                format!("mod {}", m.ident)
            }
            Item::Impl(i) => {
                impl_items(i, module, out);
                continue;
            }
            _ => continue,
        };
        out.insert(format!("{module}{line}"));
    }
}

fn impl_items(i: &syn::ItemImpl, module: &str, out: &mut BTreeSet<String>) {
    let ty = tokens(&i.self_ty);
    let generics = tokens(&i.generics);
    if let Some((bang, path, _)) = &i.trait_ {
        // A trait implemented is API; its items are the trait's.
        let not = if bang.is_some() { "!" } else { "" };
        out.insert(format!(
            "{module}impl {generics} {not}{} for {ty}",
            tokens(path)
        ));
        return;
    }
    for item in &i.items {
        let line = match item {
            syn::ImplItem::Fn(f) if public(&f.vis) => tokens(&f.sig),
            syn::ImplItem::Const(c) if public(&c.vis) => {
                format!("const {}: {}", c.ident, tokens(&c.ty))
            }
            syn::ImplItem::Type(t) if public(&t.vis) => format!("type {}", tokens(&t.ty)),
            _ => continue,
        };
        out.insert(format!("{module}impl {generics} {ty} {{ {line} }}"));
    }
}

/// `unsafe` blocks, fns, impls and traits in `after` that `before` does not have, as tokens.
fn new_unsafe(before: &str, after: &str) -> Vec<String> {
    let mut old = count(unsafe_spans(before));
    let mut fresh = Vec::new();
    for span in unsafe_spans(after) {
        match old.get_mut(&span) {
            Some(n) if *n > 0 => *n -= 1,
            _ => fresh.push(span),
        }
    }
    fresh
}

fn count(spans: Vec<String>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for s in spans {
        *out.entry(s).or_insert(0) += 1;
    }
    out
}

/// Each `unsafe` and what it covers: the tokens from the keyword through the next brace group
/// or `;`. Comments and strings are not tokens, so they never count. Source that does not
/// tokenise falls back to its lines that say `unsafe`.
fn unsafe_spans(src: &str) -> Vec<String> {
    let Some(stream) = tokens_of(src) else {
        return src
            .lines()
            .filter(|l| {
                l.split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|w| w == "unsafe")
            })
            .map(|l| l.trim().to_string())
            .collect();
    };
    let mut out = Vec::new();
    walk_unsafe(stream, &mut out);
    out
}

fn walk_unsafe(stream: TokenStream, out: &mut Vec<String>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (i, tree) in tokens.iter().enumerate() {
        match tree {
            TokenTree::Ident(id) if id == "unsafe" => {
                let mut span = TokenStream::new();
                for t in &tokens[i..] {
                    span.extend([t.clone()]);
                    match t {
                        TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => break,
                        TokenTree::Punct(p) if p.as_char() == ';' => break,
                        _ => {}
                    }
                }
                out.push(span.to_string());
            }
            TokenTree::Group(g) => walk_unsafe(g.stream(), out),
            _ => {}
        }
    }
}

/// Crates whose parsers read what the network sends.
const NETWORK_CRATES: &[&str] = &[
    "euc_net_",
    "euc_transport",
    "euc_replication",
    "euc_online",
    "euc_anticheat",
];

/// Words that mark crypto, authentication or secrets.
const SECURITY_WORDS: &[&str] = &[
    "crypto",
    "cipher",
    "encrypt",
    "decrypt",
    "hmac",
    "aes",
    "chacha20",
    "poly1305",
    "ed25519",
    "x25519",
    "rustls",
    "openssl",
    "tls",
    "password",
    "passwd",
    "auth",
    "authenticate",
    "authorization",
    "bearer",
    "api_key",
    "access_token",
    "auth_token",
    "session_token",
    "private_key",
    "secret",
];

fn security_lines<'a>(path: &str, added: &[&'a str]) -> Vec<&'a str> {
    let network = path
        .split('/')
        .any(|part| NETWORK_CRATES.iter().any(|c| part.starts_with(c)));
    added
        .iter()
        .copied()
        .filter(|line| {
            let code = line.split("//").next().unwrap_or("");
            let words: Vec<String> = code
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase)
                .collect();
            let crypto = words.iter().any(|w| SECURITY_WORDS.contains(&w.as_str()));
            let parser = network
                && code.contains("fn ")
                && words.iter().any(|w| {
                    w.starts_with("parse")
                        || w.starts_with("decode")
                        || w.starts_with("deserialize")
                        || w == "from_bytes"
                        || w.starts_with("read_")
                });
            crypto || parser
        })
        .collect()
}

// ---------- Manifests: dependencies and licences ----------

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn manifest(gates: &mut Gates, file: &FileChange) {
    let path = file.path.as_str();
    let name = file_name(path);
    let upper = name.to_ascii_uppercase();
    if upper.starts_with("LICENSE") || upper.starts_with("LICENCE") || upper.starts_with("COPYING")
    {
        gates.raise(
            GateKind::Licence,
            None,
            &["licence-owner"],
            path,
            ["a licence file changed".to_string()],
        );
    }
    if name == "deny.toml" {
        gates.raise(
            GateKind::Licence,
            None,
            &["licence-owner"],
            path,
            ["the allowed licences may have changed".to_string()],
        );
    }
    if name == "Cargo.lock" {
        gates.raise(
            GateKind::Dependency,
            None,
            &["licence-owner"],
            path,
            ["the lockfile changed".to_string()],
        );
    }
    if name != "Cargo.toml" {
        return;
    }
    let (added, removed) = changed_lines(file.before_text(), file.after_text());
    let lint: Vec<String> = removed
        .iter()
        .map(|l| format!("- {}", l.trim()))
        .chain(added.iter().map(|l| format!("+ {}", l.trim())))
        .filter(|l| l.contains("unsafe_code"))
        .collect();
    if !lint.is_empty() {
        gates.raise(GateKind::Unsafe, None, &[], path, lint);
    }
    let (old, new) = (
        toml_lines(file.before_text()),
        toml_lines(file.after_text()),
    );
    let deps = |lines: &[(String, String)]| -> Vec<String> {
        lines
            .iter()
            .filter(|(section, _)| dependency_section(section))
            .map(|(section, line)| format!("[{section}] {line}"))
            .collect()
    };
    let changed = diff_multiset(&deps(&old), &deps(&new));
    if !changed.is_empty() {
        gates.raise(
            GateKind::Dependency,
            None,
            &["licence-owner"],
            path,
            changed,
        );
    }
    let licence = |lines: &[(String, String)]| -> Vec<String> {
        lines
            .iter()
            .filter(|(_, line)| {
                let key = line.split('=').next().unwrap_or("").trim();
                key == "license" || key == "license-file" || key == "license.workspace"
            })
            .map(|(section, line)| format!("[{section}] {line}"))
            .collect()
    };
    let changed = diff_multiset(&licence(&old), &licence(&new));
    if !changed.is_empty() {
        gates.raise(GateKind::Licence, None, &["licence-owner"], path, changed);
    }
}

/// Each meaningful line of a TOML file with the table it is in.
fn toml_lines(text: &str) -> Vec<(String, String)> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split(" #").next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            // A `[dependencies.foo]` header is itself a dependency line.
            out.push((section.clone(), String::new()));
            continue;
        }
        out.push((section.clone(), line.to_string()));
    }
    out
}

fn dependency_section(section: &str) -> bool {
    section.split('.').any(|part| {
        part.trim_matches('\'')
            .trim_matches('"')
            .ends_with("dependencies")
    })
}

// ---------- Docs: specs and budgets ----------

/// Words in a table row that make it a budget or a threshold.
const BUDGET_WORDS: &[&str] = &[
    "budget",
    "budgets",
    "ms",
    "µs",
    "us",
    "ns",
    "mb",
    "mib",
    "kib",
    "kb",
    "gb",
    "gib",
    "fps",
    "hz",
    "limit",
    "threshold",
    "max",
    "min",
    "p95",
    "p99",
];

fn docs(gates: &mut Gates, file: &FileChange) {
    let path = file.path.as_str();
    let lower = file_name(path).to_ascii_lowercase();
    if lower.contains("budget") || lower.contains("baseline") {
        gates.raise(
            GateKind::Budget,
            None,
            &[],
            path,
            ["a budget or baseline file changed".to_string()],
        );
    }
    if !(path.starts_with("docs/game-engine/") && path.ends_with(".md")) {
        return;
    }
    let (before, after) = (file.before_text(), file.after_text());
    let (added, removed) = changed_lines(before, after);
    let budget: Vec<String> = removed
        .iter()
        .map(|l| format!("- {}", clip(l.trim())))
        .chain(added.iter().map(|l| format!("+ {}", clip(l.trim()))))
        .filter(|l| {
            l[2..].starts_with('|')
                && l[2..]
                    .split(|c: char| !c.is_alphanumeric() && c != 'µ')
                    .any(|w| BUDGET_WORDS.contains(&w.to_lowercase().as_str()))
                && l[2..].chars().any(|c| c.is_ascii_digit())
        })
        .collect();
    if !budget.is_empty() {
        gates.raise(GateKind::Budget, None, &[], path, budget);
    }
    let words = |t: &str| -> Vec<String> {
        t.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let changed = diff_multiset(&words(before), &words(after)).len();
    if changed > TYPO_WORDS {
        gates.raise(
            GateKind::Spec,
            None,
            &["architect"],
            path,
            [format!("{changed} words changed")],
        );
    }
}

// ---------- Helpers ----------

/// Lines added and removed, as multisets: a moved line is neither.
fn changed_lines<'a>(before: &'a str, after: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
    let mut old: BTreeMap<&str, usize> = BTreeMap::new();
    for l in before.lines() {
        *old.entry(l).or_insert(0) += 1;
    }
    let mut added = Vec::new();
    for l in after.lines() {
        match old.get_mut(l) {
            Some(n) if *n > 0 => *n -= 1,
            _ => added.push(l),
        }
    }
    let mut new: BTreeMap<&str, usize> = BTreeMap::new();
    for l in after.lines() {
        *new.entry(l).or_insert(0) += 1;
    }
    let mut removed = Vec::new();
    for l in before.lines() {
        match new.get_mut(l) {
            Some(n) if *n > 0 => *n -= 1,
            _ => removed.push(l),
        }
    }
    (added, removed)
}

/// The entries one side has more of than the other, `- ` removed and `+ ` added.
fn diff_multiset(old: &[String], new: &[String]) -> Vec<String> {
    let mut left: BTreeMap<&str, isize> = BTreeMap::new();
    for o in old {
        *left.entry(o).or_insert(0) += 1;
    }
    for n in new {
        *left.entry(n).or_insert(0) -= 1;
    }
    let removed = left
        .iter()
        .filter(|(_, n)| **n > 0)
        .flat_map(|(l, n)| std::iter::repeat_n(format!("- {l}"), *n as usize));
    let added = left
        .iter()
        .filter(|(_, n)| **n < 0)
        .flat_map(|(l, n)| std::iter::repeat_n(format!("+ {l}"), n.unsigned_abs()));
    removed.chain(added).collect()
}

fn clip(line: &str) -> String {
    const MAX: usize = 160;
    if line.chars().count() <= MAX {
        line.to_string()
    } else {
        let cut: String = line.chars().take(MAX).collect();
        format!("{cut}…")
    }
}
