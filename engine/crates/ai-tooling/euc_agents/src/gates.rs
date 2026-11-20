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

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use serde::{Deserialize, Serialize};

use crate::approval::glob;
use crate::plan::ProtectedAreas;

/// One file of a change: its project-relative path and its bytes before and after (`None` when
/// it did not exist on that side).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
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
        if path.ends_with(".rs") {
            rust_file(&mut gates, file);
        }
        manifest(&mut gates, file);
        docs(&mut gates, file);
    }
    gates.finish()
}

/// The gates of task `id`'s workspace diff against the project's protected-area map, or `None`
/// when the task has no workspace. A workspace that is there but does not open, or whose diff
/// cannot be read, is an error: a task never shows "no gates" because its gates could not be
/// worked out.
pub fn review_gates(
    project: &std::path::Path,
    id: u64,
) -> Result<Option<Vec<ApprovalGate>>, String> {
    let workspace = match crate::Workspace::open(project, &id.to_string()) {
        Ok(workspace) => workspace,
        Err(crate::WorkspaceError::Missing(_)) => return Ok(None),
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
    Ok(Some(required_gates(&change, &protected)))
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
        format!("the same gates ({is}) with different paths or evidence")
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
    let Ok(stream) = TokenStream::from_str(src) else {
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
