//! VER-51 (`reviews/ver51-design-ruling.md`): what a change touches, for the web storage step.
//!
//! - [`Diff`]: the lines a change adds, from `git diff <merge-base>` against the working tree,
//!   with untracked `.rs` files whole (condition 1).
//! - [`fn_items`]: a file's functions, their spans and whether each is a `#[test]`, so changed
//!   hunks map to the tests they touch and to the helpers they change (conditions 2 and 3).
//! - [`label_sites`]: where non-test code names a pipeline's label (a `label:` field of a
//!   `RenderPipelineDesc` or `ComputePipelineDesc` literal, the first argument of
//!   `RenderPipelineDesc::new`, and the label argument of a helper that passes its own parameter
//!   there), and what the label is: a literal (directly, through `.into()`, `.to_string()` or
//!   `String::from`, or through a same-file `const`/`static` `&str`), a `format!` with a static
//!   prefix, or dynamic (condition 4).
//! - [`test_prefix_literals`]: string literals beginning `test.` (condition 6).
//!
//! The scan works on text with string contents and comments blanked ([`mask`]), so a brace or a
//! `fn` in a string never counts, and reads literal values back from the original text at the
//! same offsets.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::scan::Source;

/// The text with string-literal contents, char literals and comments replaced by spaces
/// (newlines kept), so byte offsets and line numbers match the original.
pub fn mask(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for b in &mut out[from..to.min(bytes.len())] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    };
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let end = text[i..].find('\n').map_or(bytes.len(), |at| i + at);
                blank(&mut out, i, end);
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = text[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |at| i + 2 + at + 2);
                blank(&mut out, i, end);
                i = end;
            }
            b'r' if matches!(bytes.get(i + 1), Some(b'"' | b'#'))
                && (i == 0 || !ident(bytes[i - 1])) =>
            {
                let hashes = bytes[i + 1..].iter().take_while(|b| **b == b'#').count();
                if bytes.get(i + 1 + hashes) == Some(&b'"') {
                    let close = format!("\"{}", "#".repeat(hashes));
                    let from = i + 2 + hashes;
                    let end = text[from..]
                        .find(&close)
                        .map_or(bytes.len(), |at| from + at);
                    blank(&mut out, from, end);
                    i = end + close.len();
                } else {
                    i += 1;
                }
            }
            b'"' => {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] != b'"' {
                    j += if bytes[j] == b'\\' { 2 } else { 1 };
                }
                blank(&mut out, i + 1, j);
                i = j + 1;
            }
            b'\'' => {
                // A char literal ('{', '\'', '\u{7b}'), not a lifetime.
                if bytes.get(i + 1) == Some(&b'\\') {
                    if let Some(at) = text[i + 2..].find('\'') {
                        blank(&mut out, i + 1, i + 2 + at);
                        i += 3 + at;
                        continue;
                    }
                } else if bytes.get(i + 2) == Some(&b'\'') {
                    blank(&mut out, i + 1, i + 2);
                    i += 3;
                    continue;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect()
}

/// The 1-based line of byte `at`.
fn line_of(starts: &[usize], at: usize) -> usize {
    starts.partition_point(|start| *start <= at)
}

/// The byte after the bracket that closes the one at `open` (`(`, `[` or `{`), in masked text.
fn close_of(masked: &[u8], open: usize) -> usize {
    let mut depth = 0i32;
    for (i, b) in masked.iter().enumerate().skip(open) {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    masked.len()
}

/// The end of an expression starting at `from`: the first `,` or closing bracket at depth 0.
fn expr_end(masked: &[u8], from: usize) -> usize {
    let mut depth = 0i32;
    for (i, b) in masked.iter().enumerate().skip(from) {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return i,
            b')' | b']' | b'}' => depth -= 1,
            b',' | b';' if depth == 0 => return i,
            _ => {}
        }
    }
    masked.len()
}

/// The arguments of the call whose `(` is at `open`: each argument's byte span.
fn args_of(masked: &[u8], open: usize) -> Vec<(usize, usize)> {
    let close = close_of(masked, open).saturating_sub(1);
    let mut out = Vec::new();
    let mut from = open + 1;
    while from < close {
        let end = expr_end(masked, from).min(close);
        out.push((from, end));
        from = end + 1;
    }
    out
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// One function: its name, parameter names, the lines it spans (1-based, attributes included)
/// and whether it is a test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FnItem {
    pub name: String,
    pub params: Vec<String>,
    pub first: usize,
    pub last: usize,
    /// `#[test]` (or another `…::test]` attribute).
    pub test: bool,
    /// `#[ignore…]`.
    pub ignored: bool,
    /// Takes `self`.
    pub method: bool,
    /// The body's bytes in the original text.
    pub body: (usize, usize),
}

/// Every function with a body in `text`.
pub fn fn_items(text: &str) -> Vec<FnItem> {
    let masked = mask(text);
    let m = masked.as_bytes();
    let starts = line_starts(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (at, _) in masked.match_indices("fn ") {
        if at > 0 && is_ident(m[at - 1]) {
            continue;
        }
        let name_from = at + 3;
        let name_len = m[name_from..].iter().take_while(|b| is_ident(**b)).count();
        if name_len == 0 {
            continue;
        }
        let name = masked[name_from..name_from + name_len].to_string();
        let Some(paren) = masked[name_from..].find('(').map(|p| name_from + p) else {
            continue;
        };
        let params_end = close_of(m, paren);
        let method = args_of(m, paren).first().is_some_and(|(a, b)| {
            let first = masked[*a..*b].trim();
            first
                .trim_start_matches(['&', ' '])
                .trim_start_matches("mut ")
                .starts_with("self")
                || first.starts_with("&'")
        });
        let params = args_of(m, paren)
            .into_iter()
            .filter_map(|(a, b)| {
                let p = masked[a..b].trim();
                let p = p.trim_start_matches("mut ");
                let colon = p.find(':')?;
                let name = p[..colon].trim();
                (!name.is_empty() && name != "self" && name.bytes().all(is_ident))
                    .then(|| name.to_string())
            })
            .collect();
        // The body: the first `{` before any `;` (a declaration has none).
        let rest = &masked[params_end..];
        // A `;` inside brackets (`-> [f32; 3]`) is a type's, not the end of a declaration.
        let semi = {
            let mut depth = 0i32;
            rest.bytes().position(|b| {
                match b {
                    b'[' | b'(' => depth += 1,
                    b']' | b')' => depth -= 1,
                    _ => {}
                }
                b == b';' && depth == 0
            })
        };
        let (Some(brace), semi) = (rest.find('{'), semi) else {
            continue;
        };
        if semi.is_some_and(|s| s < brace) {
            continue;
        }
        let open = params_end + brace;
        let end = close_of(m, open);
        // Attributes and docs just above.
        let fn_line = line_of(&starts, at);
        let mut first = fn_line;
        let mut test = false;
        let mut ignored = false;
        while first > 1 {
            let above = lines[first - 2].trim();
            if above.starts_with("#[") || above.starts_with("///") || above.ends_with(")]") {
                if above.starts_with("#[test]") || above.ends_with("::test]") {
                    test = true;
                }
                if above.starts_with("#[ignore") {
                    ignored = true;
                }
                first -= 1;
            } else {
                break;
            }
        }
        out.push(FnItem {
            name,
            params,
            first,
            last: line_of(&starts, end.saturating_sub(1)),
            test,
            ignored,
            method,
            body: (open, end),
        });
    }
    out
}

/// What a pipeline's label is, as far as the source says.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LabelExpr {
    /// A literal, directly or through a `const`/`static` of the crate.
    Literal(String),
    /// A `format!` whose text before its first `{` is this.
    Prefix(String),
    /// The enclosing function's or closure's parameter at this index (it is a helper).
    Param(usize),
    /// Anything else: shown as written.
    Dynamic(String),
}

/// A place the source names a pipeline's label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelSite {
    /// 1-based.
    pub line: usize,
    pub expr: LabelExpr,
    /// The enclosing function or closure.
    pub within: Option<String>,
    /// Whether that is a closure or a method (a helper of its file alone).
    pub local_only: bool,
    /// The label expression as written, `&`, `.into()` and the like stripped.
    pub raw: String,
}

/// The `const`/`static` `&str` values of `text`.
pub fn str_consts(text: &str) -> BTreeMap<String, String> {
    let masked = mask(text);
    let mut out = BTreeMap::new();
    for keyword in ["const ", "static "] {
        for (at, _) in masked.match_indices(keyword) {
            if at > 0 && is_ident(masked.as_bytes()[at - 1]) {
                continue;
            }
            let rest = &masked[at + keyword.len()..];
            let name_len = rest.bytes().take_while(|b| is_ident(*b)).count();
            let name = &rest[..name_len];
            let after = rest[name_len..].trim_start();
            if name.is_empty() || !after.starts_with(':') {
                continue;
            }
            let (Some(eq), Some(semi)) = (rest.find('='), rest.find(';')) else {
                continue;
            };
            if semi < eq || !rest[name_len..eq].contains("str") {
                continue;
            }
            let from = at + keyword.len() + eq + 1;
            let value = text[from..at + keyword.len() + semi].trim();
            if let Some(lit) = literal(value) {
                out.insert(name.to_string(), lit);
            }
        }
    }
    out
}

/// A plain string literal's value.
fn literal(expr: &str) -> Option<String> {
    let expr = expr.trim();
    let inner = expr.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.contains('"')).then(|| inner.replace("\\\"", "\""))
}

/// Strips `&`, `.into()`, `.to_string()`, `.to_owned()` and `String::from(..)`.
fn unwrap_expr(expr: &str) -> &str {
    let mut expr = expr.trim();
    loop {
        let before = expr;
        expr = expr.trim_start_matches('&').trim();
        for suffix in [".into()", ".to_string()", ".to_owned()"] {
            if let Some(e) = expr.strip_suffix(suffix) {
                expr = e.trim();
            }
        }
        if let Some(inner) = expr
            .strip_prefix("String::from(")
            .and_then(|e| e.strip_suffix(')'))
        {
            expr = inner.trim();
        }
        if expr == before {
            return expr;
        }
    }
}

fn classify(expr: &str, consts: &BTreeMap<String, String>, params: &[String]) -> LabelExpr {
    let expr = unwrap_expr(expr);
    if let Some(lit) = literal(expr) {
        return LabelExpr::Literal(lit);
    }
    if let Some(text) = expr
        .strip_prefix("format!(")
        .and_then(|e| e.strip_suffix(')'))
        .and_then(|args| args.trim_start().strip_prefix('"'))
    {
        let prefix: String = text
            .chars()
            .take_while(|c| *c != '{' && *c != '"')
            .collect();
        return if prefix.is_empty() {
            LabelExpr::Dynamic(expr.to_string())
        } else {
            LabelExpr::Prefix(prefix)
        };
    }
    let name = expr.rsplit("::").next().unwrap_or(expr);
    if !name.is_empty() && name.bytes().all(is_ident) {
        if let Some(index) = params.iter().position(|p| p == name) {
            return LabelExpr::Param(index);
        }
        if let Some(value) = consts.get(name) {
            return LabelExpr::Literal(value.clone());
        }
    }
    LabelExpr::Dynamic(expr.to_string())
}

/// A function or a `let name = |..| ..` closure: what a label's parameter belongs to.
#[derive(Clone, Debug)]
struct Scope {
    name: String,
    params: Vec<String>,
    body: (usize, usize),
    local_only: bool,
}

/// `let name = |a: T, b| body` and `let name = move |..| body` in masked text.
fn closures(masked: &str) -> Vec<Scope> {
    let m = masked.as_bytes();
    let mut out = Vec::new();
    for (at, _) in masked.match_indices("let ") {
        if at > 0 && is_ident(m[at - 1]) {
            continue;
        }
        let rest = &masked[at + 4..];
        let name_len = rest.bytes().take_while(|b| is_ident(*b)).count();
        if name_len == 0 {
            continue;
        }
        let after = rest[name_len..].trim_start();
        let Some(after) = after.strip_prefix('=') else {
            continue;
        };
        let after_trim = after.trim_start();
        let after_trim = after_trim
            .strip_prefix("move")
            .unwrap_or(after_trim)
            .trim_start();
        if !after_trim.starts_with('|') {
            continue;
        }
        let open = masked.len() - after_trim.len();
        let Some(close) = masked[open + 1..].find('|').map(|c| open + 1 + c) else {
            continue;
        };
        let params = masked[open + 1..close]
            .split(',')
            .filter_map(|p| {
                let p = p.trim().trim_start_matches("mut ");
                let name = p.split(':').next()?.trim();
                (!name.is_empty() && name.bytes().all(is_ident)).then(|| name.to_string())
            })
            .collect();
        let end = expr_end(m, close + 1);
        out.push(Scope {
            name: rest[..name_len].to_string(),
            params,
            body: (close + 1, end),
            local_only: true,
        });
    }
    out
}

/// The innermost scope containing byte `at`.
fn within(scopes: &[Scope], at: usize) -> Option<&Scope> {
    scopes
        .iter()
        .filter(|f| f.body.0 <= at && at < f.body.1)
        .min_by_key(|f| f.body.1 - f.body.0)
}

/// The pipeline desc types whose `label` field and `new(label, ..)` name a label.
pub const DESC_TYPES: &[&str] = &["GraphicsPipelineDesc", "ComputePipelineDesc"];

/// Every place `text` names a pipeline's label: the desc types' `label:` fields and
/// `GraphicsPipelineDesc::new`, and calls of `helpers` (name and label index). A function or
/// closure this file defines shadows a helper of that name from elsewhere. `consts` are the
/// crate's `&str` constants; the file's own win.
pub fn label_sites(
    text: &str,
    helpers: &BTreeMap<String, usize>,
    consts: &BTreeMap<String, String>,
) -> Vec<LabelSite> {
    let masked = mask(text);
    let m = masked.as_bytes();
    let starts = line_starts(text);
    let mut scopes: Vec<Scope> = fn_items(text)
        .into_iter()
        .map(|f| Scope {
            name: f.name,
            params: f.params,
            body: f.body,
            local_only: f.method,
        })
        .collect();
    scopes.extend(closures(&masked));
    let mut consts = consts.clone();
    consts.extend(str_consts(text));
    // `label:` inside a desc literal.
    let mut sites: Vec<(usize, (usize, usize))> = Vec::new();
    for (at, _) in masked.match_indices("label:") {
        if (at > 0 && is_ident(m[at - 1])) || m.get(at + 6) == Some(&b':') {
            continue;
        }
        // The innermost open brace before it, and the path before that brace.
        let mut depth = 0i32;
        let mut open = None;
        for i in (0..at).rev() {
            match m[i] {
                b'}' | b')' | b']' => depth += 1,
                b'{' | b'(' | b'[' if depth > 0 => depth -= 1,
                b'{' => {
                    open = Some(i);
                    break;
                }
                b'(' | b'[' => break,
                _ => {}
            }
        }
        let Some(open) = open else { continue };
        let before = masked[..open].trim_end();
        let path_len = before
            .bytes()
            .rev()
            .take_while(|b| is_ident(*b) || *b == b':')
            .count();
        let path = &before[before.len() - path_len..];
        let name = path.rsplit("::").next().unwrap_or(path);
        if !DESC_TYPES.contains(&name) || before[..before.len() - path_len].ends_with("struct ") {
            continue;
        }
        let from = at + "label:".len();
        sites.push((at, (from, expr_end(m, from))));
    }
    // `GraphicsPipelineDesc::new(label, ..)`, each helper's label argument, and the file's own
    // helpers (functions and closures), to a fixed point.
    let defined: BTreeSet<&str> = scopes.iter().map(|s| s.name.as_str()).collect();
    let mut calls: BTreeMap<String, usize> = helpers
        .iter()
        .filter(|(n, _)| !defined.contains(n.as_str()))
        .map(|(n, i)| (n.clone(), *i))
        .collect();
    calls.insert("GraphicsPipelineDesc::new".into(), 0);
    let mut searched: BTreeSet<String> = BTreeSet::new();
    loop {
        let fresh: Vec<(String, usize)> = calls
            .iter()
            .filter(|(n, _)| !searched.contains(*n))
            .map(|(n, i)| (n.clone(), *i))
            .collect();
        if fresh.is_empty() {
            break;
        }
        for (name, index) in fresh {
            searched.insert(name.clone());
            let needle = format!("{name}(");
            for (at, _) in masked.match_indices(&needle) {
                let called = if helpers.contains_key(&name) && !defined.contains(name.as_str()) {
                    // A helper from elsewhere, by any path (the caller saw the file call it).
                    at == 0 || !(is_ident(m[at - 1]) || m[at - 1] == b'.')
                } else {
                    free_call(&masked, at, &name)
                };
                if !called {
                    continue;
                }
                let open = at + needle.len() - 1;
                if let Some(span) = args_of(m, open).get(index) {
                    sites.push((at, *span));
                }
            }
        }
        for (at, span) in &sites {
            let Some(f) = within(&scopes, *at) else {
                continue;
            };
            if let LabelExpr::Param(i) = classify(&text[span.0..span.1], &consts, &f.params) {
                calls.entry(f.name.clone()).or_insert(i);
            }
        }
    }
    let mut out: Vec<LabelSite> = sites
        .into_iter()
        .map(|(at, span)| {
            let f = within(&scopes, at);
            let params = f.map(|f| f.params.clone()).unwrap_or_default();
            LabelSite {
                line: line_of(&starts, span.0),
                expr: classify(&text[span.0..span.1], &consts, &params),
                within: f.map(|f| f.name.clone()),
                local_only: f.is_some_and(|f| f.local_only),
                raw: unwrap_expr(&text[span.0..span.1]).to_string(),
            }
        })
        .collect();
    out.sort_by_key(|s| s.line);
    out.dedup();
    out
}

/// Whether the `name(` at `at` calls a function of that name: not a method (`.name(`), not a
/// definition (`fn name(`), and through a path only as `Self::`, `self::`, `super::`,
/// `crate::…::` or the desc type itself.
fn free_call(masked: &str, at: usize, name: &str) -> bool {
    let m = masked.as_bytes();
    if name.contains("::") {
        return at == 0 || !is_ident(m[at - 1]);
    }
    if at > 0 && (is_ident(m[at - 1]) || m[at - 1] == b'.') {
        return false;
    }
    let before = masked[..at].trim_end();
    if before.ends_with("fn") && !before.ends_with("_fn") {
        return false;
    }
    if !masked[..at].ends_with("::") {
        return true;
    }
    let path: String = masked[..at - 2]
        .bytes()
        .rev()
        .take_while(|b| is_ident(*b) || *b == b':')
        .map(char::from)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let last = path.rsplit("::").next().unwrap_or(&path);
    matches!(last, "Self" | "self" | "super" | "crate") || path.starts_with("crate::")
}

/// A helper other files call: a function whose parameter at `index` becomes a label.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Helper {
    pub file: PathBuf,
    pub name: String,
    pub index: usize,
}

impl Helper {
    /// How another file names the module: the file's stem, or its directory's for `mod.rs`.
    fn stem(&self) -> String {
        let stem = self
            .file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned());
        match stem.as_deref() {
            Some("mod") => self
                .file
                .parent()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            _ => stem.unwrap_or_default(),
        }
    }
}

/// The helpers of `cross` that `source` calls, by name.
pub fn applicable(source: &Source, cross: &[Helper]) -> BTreeMap<String, usize> {
    let masked = mask(&source.text);
    cross
        .iter()
        .filter(|h| h.file != source.path && calls_from_elsewhere(&masked, &h.stem(), &h.name))
        .map(|h| (h.name.clone(), h.index))
        .collect()
}

/// A file's own helpers: each function (not closure or method) of its non-test code whose
/// parameter becomes a label, given the helpers it calls from elsewhere.
fn file_helpers(source: &Source, cross: &[Helper]) -> BTreeMap<String, usize> {
    let mut found = BTreeMap::new();
    for site in label_sites(&source.text, &applicable(source, cross), &BTreeMap::new()) {
        if site.local_only || source.test.get(site.line - 1).copied().unwrap_or(false) {
            continue;
        }
        if let (LabelExpr::Param(index), Some(name)) = (&site.expr, &site.within) {
            found.entry(name.clone()).or_insert(*index);
        }
    }
    found
}

/// Whether masked text calls `name` from module `stem`: as `stem::name(`, or as a free `name(`
/// under a `use` that names both.
fn calls_from_elsewhere(masked: &str, stem: &str, name: &str) -> bool {
    if masked.contains(&format!("{stem}::{name}(")) {
        return true;
    }
    let imported = masked.split(';').any(|statement| {
        let statement = statement.trim_start();
        (statement.starts_with("use ") || statement.starts_with("pub use "))
            && names(statement, name)
            && names(statement, stem)
    });
    imported
        && masked
            .match_indices(&format!("{name}("))
            .any(|(at, _)| free_call(masked, at, name))
}

/// The helpers other files call (condition 4a), to a fixed point. Helpers a file calls only
/// itself are found per file by [`label_sites`].
pub fn helpers(sources: &[Source]) -> Vec<Helper> {
    let mut cross: Vec<Helper> = Vec::new();
    loop {
        let before = cross.len();
        for source in sources {
            for (name, index) in file_helpers(source, &cross) {
                let helper = Helper {
                    file: source.path.clone(),
                    name,
                    index,
                };
                if cross.contains(&helper) {
                    continue;
                }
                let stem = helper.stem();
                let elsewhere = sources.iter().any(|other| {
                    other.path != source.path
                        && calls_from_elsewhere(&mask(&other.text), &stem, &helper.name)
                });
                if elsewhere {
                    cross.push(helper);
                }
            }
        }
        if cross.len() == before {
            cross.sort();
            return cross;
        }
    }
}

/// String literals beginning `test.` in `text`'s lines that `keep` accepts: 1-based line and
/// the literal.
pub fn test_prefix_literals(text: &str, keep: impl Fn(usize) -> bool) -> Vec<(usize, String)> {
    let starts = line_starts(text);
    let masked = mask(text);
    let m = masked.as_bytes();
    let mut out = Vec::new();
    for (at, b) in m.iter().enumerate() {
        // A literal's opening quote survives masking; its contents do not.
        if *b != b'"' || text.as_bytes().get(at + 1..at + 6) != Some(b"test.") {
            continue;
        }
        // An opening quote: the masked text after it is blank up to the closing one.
        if m.get(at + 1) != Some(&b' ') {
            continue;
        }
        let line = line_of(&starts, at);
        if !keep(line) {
            continue;
        }
        let end = text[at + 1..].find('"').map_or(text.len(), |e| at + 1 + e);
        out.push((line, text[at + 1..end].to_string()));
    }
    out
}

// ---------- The diff ----------

/// The lines a change adds (1-based), by file, and the files it adds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// The merge-base's commit.
    pub base: String,
    pub added_lines: BTreeMap<PathBuf, BTreeSet<usize>>,
    pub added_files: BTreeSet<PathBuf>,
}

impl Diff {
    /// `git diff -U0` output: the new side's lines of each hunk.
    pub fn parse(base: &str, root: &Path, unified: &str) -> Diff {
        let mut diff = Diff {
            base: base.to_string(),
            ..Diff::default()
        };
        let mut file: Option<PathBuf> = None;
        for line in unified.lines() {
            if let Some(path) = line.strip_prefix("+++ ") {
                file = path.strip_prefix("b/").map(|p| root.join(p));
            } else if line.starts_with("--- /dev/null") {
                // The next +++ is an added file.
                file = None;
                diff.added_files.insert(PathBuf::new());
            } else if let (Some(hunk), Some(path)) = (line.strip_prefix("@@ "), &file) {
                let new = hunk.split_whitespace().find(|w| w.starts_with('+'));
                let Some(new) = new.map(|w| &w[1..]) else {
                    continue;
                };
                let (start, count) = match new.split_once(',') {
                    Some((s, c)) => (s.parse().unwrap_or(0), c.parse().unwrap_or(0)),
                    None => (new.parse().unwrap_or(0), 1),
                };
                let lines = diff.added_lines.entry(path.clone()).or_default();
                lines.extend(start..start + count);
            }
        }
        // Each `--- /dev/null` marked an added file before its `+++`.
        diff.added_files.remove(&PathBuf::new());
        let mut pending = false;
        let mut file_added = BTreeSet::new();
        for line in unified.lines() {
            if line.starts_with("--- /dev/null") {
                pending = true;
            } else if let Some(path) = line.strip_prefix("+++ b/") {
                if pending {
                    file_added.insert(root.join(path));
                }
                pending = false;
            }
        }
        diff.added_files = file_added;
        diff
    }

    /// The diff of the working tree against `merge-base(base, HEAD)`, with untracked `.rs` files
    /// under `paths` (relative to `root`) as added. Fails when git cannot resolve `base`.
    pub fn read(root: &Path, base: &str, paths: &[PathBuf]) -> Result<Diff, String> {
        let git = |args: &[&str]| -> Result<String, String> {
            let out = Command::new("git")
                .args(args)
                .current_dir(root)
                .output()
                .map_err(|e| format!("git: {e}"))?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let merge_base = git(&["merge-base", base, "HEAD"])
            .map_err(|e| {
                format!("web-storage: cannot resolve the base {base:?} ({e}); pass --base <ref>")
            })?
            .trim()
            .to_string();
        let top = PathBuf::from(git(&["rev-parse", "--show-toplevel"])?.trim());
        let top = top.canonicalize().unwrap_or(top);
        // Paths come back spelled as `root` spells them (xtask's root is `xtask/..`), so they
        // match the scanned sources'.
        let canonical = root
            .canonicalize()
            .map_err(|e| format!("{}: {e}", root.display()))?;
        let respell = |path: PathBuf| -> PathBuf {
            match path.strip_prefix(&canonical) {
                Ok(rest) => root.join(rest),
                Err(_) => path,
            }
        };
        let rel: Vec<String> = paths
            .iter()
            .filter_map(|p| {
                canonical
                    .join(p)
                    .strip_prefix(&top)
                    .ok()
                    .map(|r| format!(":(top){}", r.to_string_lossy()))
            })
            .collect();
        if rel.len() != paths.len() {
            return Err(format!(
                "web-storage: the crates are not under the repository at {}",
                top.display()
            ));
        }
        let mut args = vec![
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            merge_base.as_str(),
            "--",
        ];
        args.extend(rel.iter().map(String::as_str));
        let unified = git(&args)?;
        let parsed = Diff::parse(&merge_base, &top, &unified);
        let mut diff = Diff {
            base: parsed.base,
            added_lines: parsed
                .added_lines
                .into_iter()
                .map(|(path, lines)| (respell(path), lines))
                .collect(),
            added_files: parsed.added_files.into_iter().map(respell).collect(),
        };
        let mut args = vec![
            "ls-files",
            "--others",
            "--exclude-standard",
            "--full-name",
            "--",
        ];
        args.extend(rel.iter().map(String::as_str));
        for file in git(&args)?.lines().filter(|f| f.ends_with(".rs")) {
            let path = respell(top.join(file));
            let count = std::fs::read_to_string(&path)
                .map(|t| t.lines().count())
                .unwrap_or(0);
            diff.added_lines
                .entry(path.clone())
                .or_default()
                .extend(1..=count);
            diff.added_files.insert(path);
        }
        Ok(diff)
    }

    pub fn lines(&self, path: &Path) -> Option<&BTreeSet<usize>> {
        self.added_lines.get(path)
    }
}

// ---------- Which tests a change reaches ----------

/// A test function a change reaches, by its file and name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TestFn {
    pub file: PathBuf,
    pub name: String,
}

/// The tests a change reaches in one crate's sources.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reached {
    /// Tests whose body a hunk touches, and every test of an added test file.
    pub direct: BTreeSet<TestFn>,
    /// Tests reached only through a changed helper, with the helper.
    pub indirect: BTreeMap<TestFn, String>,
}

/// Condition 2 and 3 over a crate's sources: changed `#[test]` bodies, tests of added files,
/// and the tests that name a changed test-code helper (to a fixed point), or, for a changed
/// test line in no function, the tests of its file. A changed `pub fn` of test code under
/// `src/` (test-support code other crates call) also reaches the tests of `others` that name it.
pub fn reached(sources: &[Source], others: &[Source], diff: &Diff) -> Reached {
    let mut out = Reached::default();
    let items: Vec<(&Source, Vec<FnItem>)> =
        sources.iter().map(|s| (s, fn_items(&s.text))).collect();
    let is_test_line = |s: &Source, line: usize| s.test.get(line - 1).copied().unwrap_or(false);
    let mut helpers: BTreeSet<String> = BTreeSet::new();
    let mut shared: BTreeSet<String> = BTreeSet::new();
    let mut whole_files: BTreeSet<PathBuf> = BTreeSet::new();
    for (source, fns) in &items {
        let added_file = diff.added_files.contains(&source.path);
        let Some(lines) = diff.lines(&source.path) else {
            continue;
        };
        for f in fns {
            if f.test
                && !f.ignored
                && (added_file || lines.range(f.first..=f.last).next().is_some())
                && is_test_line(source, f.first)
            {
                out.direct.insert(TestFn {
                    file: source.path.clone(),
                    name: f.name.clone(),
                });
            }
        }
        let text_lines: Vec<&str> = source.text.lines().collect();
        let named = named_items(&source.text);
        for line in lines {
            if !is_test_line(source, *line) {
                continue;
            }
            // A blank or comment-only line changes no test.
            let code = text_lines.get(line - 1).map_or("", |l| l.trim());
            if code.is_empty() || code.starts_with("//") {
                continue;
            }
            // The innermost function holding the line.
            let holder = fns
                .iter()
                .filter(|f| f.first <= *line && *line <= f.last)
                .min_by_key(|f| f.last - f.first);
            // Not in a function: a named item (a fixture const, a type, a `use`) maps, like a
            // helper, to the tests that name it (review C6).
            let item = holder
                .is_none()
                .then(|| named.iter().find(|i| i.first <= *line && *line <= i.last))
                .flatten()
                // A glob `use` names nothing to follow: its file falls back whole.
                .filter(|i| !i.names.is_empty());
            if let Some(item) = item {
                let in_src = source.path.components().any(|c| c.as_os_str() == "src");
                for name in &item.names {
                    helpers.insert(name.clone());
                    if in_src && item.public {
                        shared.insert(name.clone());
                    }
                }
                continue;
            }
            match holder {
                Some(f) if f.test => {}
                Some(f) => {
                    helpers.insert(f.name.clone());
                    let in_src = source.path.components().any(|c| c.as_os_str() == "src");
                    let declared = source
                        .text
                        .lines()
                        .skip(f.first - 1)
                        .take(f.last + 1 - f.first)
                        .find(|l| l.contains(&format!("fn {}", f.name)))
                        .unwrap_or("");
                    if in_src && declared.trim_start().starts_with("pub") {
                        shared.insert(f.name.clone());
                    }
                }
                None => {
                    whole_files.insert(source.path.clone());
                }
            }
        }
    }
    // Tests that name a changed helper, following helpers that name helpers.
    let mut reached_by: BTreeMap<String, String> =
        helpers.iter().map(|h| (h.clone(), h.clone())).collect();
    loop {
        let before = reached_by.len();
        for (source, fns) in &items {
            for f in fns
                .iter()
                .filter(|f| !f.test && is_test_line(source, f.first))
            {
                if reached_by.contains_key(&f.name) {
                    continue;
                }
                let body = &source.text[f.body.0..f.body.1];
                if let Some(origin) = reached_by
                    .iter()
                    .find(|(h, _)| names(body, h))
                    .map(|(_, o)| o.clone())
                {
                    reached_by.insert(f.name.clone(), origin);
                }
            }
        }
        if reached_by.len() == before {
            break;
        }
    }
    for (source, fns) in &items {
        for f in fns.iter().filter(|f| f.test && !f.ignored) {
            if !is_test_line(source, f.first) {
                continue;
            }
            let test = TestFn {
                file: source.path.clone(),
                name: f.name.clone(),
            };
            if out.direct.contains(&test) {
                continue;
            }
            if whole_files.contains(&source.path) {
                out.indirect.insert(test, shown_file(&source.path));
                continue;
            }
            let body = &source.text[f.body.0..f.body.1];
            if let Some((_, origin)) = reached_by.iter().find(|(h, _)| names(body, h)) {
                out.indirect.insert(test, origin.clone());
            }
        }
    }
    for source in others {
        for f in fn_items(&source.text)
            .iter()
            .filter(|f| f.test && !f.ignored)
        {
            if !is_test_line(source, f.first) {
                continue;
            }
            let body = &source.text[f.body.0..f.body.1];
            if let Some(origin) = shared.iter().find(|h| names(body, h)) {
                out.indirect
                    .entry(TestFn {
                        file: source.path.clone(),
                        name: f.name.clone(),
                    })
                    .or_insert_with(|| origin.clone());
            }
        }
    }
    out
}

fn shown_file(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether `body` names the identifier `name` as a whole word.
/// A named item outside any function: its lines and the names it brings in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedItem {
    pub first: usize,
    pub last: usize,
    pub names: Vec<String>,
    pub public: bool,
}

/// The `const`, `static`, `struct`, `enum` and `type` items of `text` and its `use` lines, with
/// their 1-based line spans (on the masked text, so a fixture string's braces do not count).
pub fn named_items(text: &str) -> Vec<NamedItem> {
    let masked = mask(text);
    let bytes = masked.as_bytes();
    let line_of = |at: usize| masked[..at].matches('\n').count() + 1;
    let mut out = Vec::new();
    let mut at = 0;
    for line in masked.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let mut words = line.split_whitespace().peekable();
        let mut public = false;
        while let Some(w) = words.peek() {
            if *w == "pub" || w.starts_with("pub(") {
                public = true;
                words.next();
            } else {
                break;
            }
        }
        let Some(keyword) = words.next() else {
            continue;
        };
        if !["const", "static", "struct", "enum", "type", "use"].contains(&keyword) {
            continue;
        }
        // The item ends at its `;` or its closing brace, at depth 0.
        let mut depth = 0i32;
        let mut end = None;
        for (i, b) in bytes.iter().enumerate().skip(start) {
            match b {
                b'{' | b'(' | b'[' => depth += 1,
                b'}' | b')' | b']' => {
                    depth -= 1;
                    if depth == 0 && *b == b'}' && keyword != "use" {
                        let rest = masked[i + 1..].trim_start();
                        if !rest.starts_with(';') && keyword != "const" && keyword != "static" {
                            end = Some(i);
                            break;
                        }
                    }
                }
                b';' if depth == 0 => {
                    end = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            continue;
        };
        let statement = &masked[start..=end];
        let names = if keyword == "use" {
            use_names(statement)
        } else {
            let mut rest = words.skip_while(|w| *w == "mut");
            rest.next()
                .map(|w| {
                    w.chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect::<String>()
                })
                .filter(|n| !n.is_empty() && n != "_")
                .into_iter()
                .collect()
        };
        out.push(NamedItem {
            first: line_of(start),
            last: line_of(end),
            names,
            public,
        });
    }
    out
}

/// The names a `use` statement brings in: each leaf's last segment or its `as` name.
fn use_names(statement: &str) -> Vec<String> {
    let body = statement
        .trim()
        .trim_end_matches(';')
        .split_once("use ")
        .map_or("", |(_, b)| b);
    let mut out = Vec::new();
    for leaf in body.split(['{', '}', ',']) {
        let leaf = leaf.trim();
        let name = match leaf.split_once(" as ") {
            Some((_, alias)) => alias.trim(),
            None => leaf.rsplit("::").next().unwrap_or("").trim(),
        };
        if !name.is_empty() && name != "*" && name != "self" && name != "_" {
            out.push(name.to_string());
        }
    }
    out
}

fn names(body: &str, name: &str) -> bool {
    body.match_indices(name).any(|(at, _)| {
        let before = at.checked_sub(1).map(|i| body.as_bytes()[i]);
        let after = body.as_bytes().get(at + name.len());
        !before.is_some_and(is_ident) && !after.is_some_and(|b| is_ident(*b))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELPERS_SRC: &str = r#"
const PASS: &str = "post.const_pass";
fn compute(device: &Device, label: &str, source: &str) -> Pipeline {
    device.create(PipelineDesc::Compute(ComputePipelineDesc {
        label: label.to_string(),
        shader: source,
    }))
}
fn wrap(ctx: &Ctx, name: &str) -> Pipeline {
    compute(ctx.device, name, SRC)
}
fn build(device: &Device) {
    let a = compute(device, "post.literal", SRC);
    let b = wrap(ctx, "post.wrapped");
    let c = compute(device, &format!("post.fmt_{}", 3), SRC);
    let d = GraphicsPipelineDesc::new(PASS, vs);
    let g = GraphicsPipelineDesc::new(other::OUTER, vs);
    let local = |name: &str, src: &str| {
        create(PipelineDesc::Compute(ComputePipelineDesc { label: name.into(), shader: src }))
    };
    let h = local("post.closure", &format!("{consts}{SRC}"));
    let e = ComputePipelineDesc { label: String::from("post.from"), shader: s };
    let f = compute(device, &names[i], SRC);
    // label: "not.a.label" in a comment
    let s = "label: { fake";
}
"#;

    #[test]
    fn masking_blanks_strings_and_comments_and_keeps_offsets() {
        let text = "let a = \"{fn x}\"; // fn y {\nlet b = r#\"fn z\"#; let c = '{';";
        let m = mask(text);
        assert_eq!(m.len(), text.len());
        assert!(!m.contains("fn"));
        assert!(!m.contains('{'));
        assert_eq!(m.lines().count(), 2);
    }

    #[test]
    fn functions_are_found_with_their_spans_and_tests() {
        let text = "fn helper(a: u32, mut b: &str) -> u32 {\n    a\n}\n\n#[test]\n#[ignore = \"slow\"]\nfn slow() {\n    helper(1, \"}\");\n}\n#[test]\nfn quick() {}\nfn decl();\nfn array() -> [f32; 3] {\n    [0.0; 3]\n}\n";
        let items = fn_items(text);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].name, "helper");
        assert_eq!(items[0].params, ["a", "b"]);
        assert_eq!((items[0].first, items[0].last), (1, 3));
        assert!(!items[0].test);
        assert_eq!(items[1].name, "slow");
        assert!(items[1].test && items[1].ignored);
        assert_eq!((items[1].first, items[1].last), (5, 9));
        assert!(items[2].test && !items[2].ignored);
        // A `;` in an array return type does not make the function a declaration.
        assert_eq!(items[3].name, "array");
        assert_eq!((items[3].first, items[3].last), (13, 15));
    }

    #[test]
    fn labels_are_read_through_literals_consts_helpers_and_format() {
        let a = Source {
            path: PathBuf::from("src/gpu.rs"),
            text: HELPERS_SRC.to_string(),
            test: vec![false; HELPERS_SRC.lines().count()],
        };
        let b = Source {
            path: PathBuf::from("src/other.rs"),
            text: "use crate::gpu::wrap;\nfn f() { wrap(ctx, \"post.elsewhere\"); gpu::compute(d, \"post.by_path\", s); x.wrap(1, 2); }\n".to_string(),
            test: vec![false; 2],
        };
        let cross = super::helpers(&[a.clone(), b.clone()]);
        assert_eq!(
            cross
                .iter()
                .map(|h| (h.name.as_str(), h.index))
                .collect::<Vec<_>>(),
            [("compute", 1), ("wrap", 1)]
        );
        let elsewhere = label_sites(&b.text, &applicable(&b, &cross), &BTreeMap::new());
        assert_eq!(
            elsewhere
                .iter()
                .map(|s| s.expr.clone())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([
                LabelExpr::Literal("post.elsewhere".into()),
                LabelExpr::Literal("post.by_path".into())
            ])
        );
        let helpers = BTreeMap::new();
        let consts = BTreeMap::from([("OUTER".to_string(), "post.outer".to_string())]);
        let sites = label_sites(HELPERS_SRC, &helpers, &consts);
        let exprs: BTreeSet<LabelExpr> = sites.iter().map(|s| s.expr.clone()).collect();
        for want in [
            LabelExpr::Literal("post.literal".into()),
            LabelExpr::Literal("post.wrapped".into()),
            LabelExpr::Literal("post.const_pass".into()),
            LabelExpr::Literal("post.from".into()),
            LabelExpr::Literal("post.outer".into()),
            LabelExpr::Literal("post.closure".into()),
            LabelExpr::Prefix("post.fmt_".into()),
            LabelExpr::Param(1),
            LabelExpr::Dynamic("names[i]".into()),
        ] {
            assert!(exprs.contains(&want), "{want:?} in {exprs:?}");
        }
        assert!(!exprs.contains(&LabelExpr::Literal("not.a.label".into())));
        // The closure's source argument is not read as a label.
        assert!(!exprs
            .iter()
            .any(|e| matches!(e, LabelExpr::Dynamic(d) if d.contains("consts"))));
        // A closure is its file's helper, not the crate's.
        assert!(sites
            .iter()
            .any(|s| s.local_only && s.expr == LabelExpr::Param(0)));
    }

    #[test]
    fn test_prefixed_literals_are_found_only_on_kept_lines() {
        let text =
            "let a = \"test.one\";\nlet b = \"tests.no\";\nlet c = \"test.two\"; // \"test.no\"\n";
        assert_eq!(
            test_prefix_literals(text, |_| true),
            vec![(1, "test.one".to_string()), (3, "test.two".to_string())]
        );
        assert_eq!(
            test_prefix_literals(text, |l| l != 1),
            vec![(3, "test.two".to_string())]
        );
    }

    #[test]
    fn a_unified_diff_gives_added_lines_and_files() {
        let unified = "diff --git a/x/a.rs b/x/a.rs\n--- a/x/a.rs\n+++ b/x/a.rs\n@@ -3,0 +4,2 @@ fn f\n+a\n+b\n@@ -9 +11 @@\n-c\n+d\n@@ -20,2 +21,0 @@\n-gone\ndiff --git a/x/new.rs b/x/new.rs\n--- /dev/null\n+++ b/x/new.rs\n@@ -0,0 +1,3 @@\n+1\n+2\n+3\n";
        let diff = Diff::parse("m", Path::new("/r"), unified);
        assert_eq!(
            diff.added_lines[Path::new("/r/x/a.rs")],
            BTreeSet::from([4, 5, 11])
        );
        assert_eq!(
            diff.added_files,
            BTreeSet::from([PathBuf::from("/r/x/new.rs")])
        );
        assert_eq!(
            diff.added_lines[Path::new("/r/x/new.rs")],
            BTreeSet::from([1, 2, 3])
        );
    }

    /// The diff of this repository reads, and its paths are spelled as the root given.
    #[test]
    fn the_diff_reads_and_spells_paths_as_its_root() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let dir = root.join("xtask/src/web_storage");
        let probe = dir.join("ver51_untracked_probe.rs");
        std::fs::write(&probe, "fn a() {}\nfn b() {}\n").unwrap();
        let diff = Diff::read(&root, "HEAD", &[PathBuf::from("xtask/src/web_storage")]);
        let _ = std::fs::remove_file(&probe);
        let diff = diff.unwrap();
        assert_eq!(diff.base.len(), 40);
        assert!(diff.added_files.contains(&probe), "{:?}", diff.added_files);
        assert_eq!(diff.added_lines[&probe], BTreeSet::from([1, 2]));
        assert!(Diff::read(&root, "no-such-ref-ver51", &[]).is_err());
    }

    fn source(path: &str, text: &str) -> Source {
        Source {
            path: PathBuf::from(path),
            text: text.to_string(),
            test: vec![true; text.lines().count()],
        }
    }

    #[test]
    fn changed_tests_and_helpers_reach_their_tests() {
        let text = "fn fixture() -> u32 {\n    1\n}\nfn wrapper() -> u32 {\n    fixture()\n}\n#[test]\nfn uses_wrapper() {\n    wrapper();\n}\n#[test]\nfn changed() {\n    let x = 2;\n}\n#[test]\nfn untouched() {}\n";
        let s = source("/c/tests/a.rs", text);
        let diff = Diff {
            base: "m".into(),
            added_lines: BTreeMap::from([(
                PathBuf::from("/c/tests/a.rs"),
                BTreeSet::from([2, 13]),
            )]),
            added_files: BTreeSet::new(),
        };
        let r = reached(std::slice::from_ref(&s), &[], &diff);
        let names = |set: Vec<&TestFn>| set.into_iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(r.direct.iter().collect()), ["changed"]);
        assert_eq!(names(r.indirect.keys().collect()), ["uses_wrapper"]);
        assert_eq!(r.indirect.values().next().unwrap(), "fixture");
        // A blank line or a comment outside any function reaches nothing.
        let appended = format!("{text}\n/// A new test.\n#[test]\nfn added() {{}}\n");
        let s2 = source("/c/tests/a.rs", &appended);
        let first_new = text.lines().count() + 1;
        let diff = Diff {
            base: "m".into(),
            added_lines: BTreeMap::from([(
                PathBuf::from("/c/tests/a.rs"),
                (first_new..=first_new + 3).collect(),
            )]),
            added_files: BTreeSet::new(),
        };
        let r = reached(std::slice::from_ref(&s2), &[], &diff);
        assert_eq!(names(r.direct.iter().collect()), ["added"]);
        assert!(r.indirect.is_empty());
        // An added file runs every test in it.
        let diff = Diff {
            base: "m".into(),
            added_lines: BTreeMap::from([(PathBuf::from("/c/tests/a.rs"), (1..=16).collect())]),
            added_files: BTreeSet::from([PathBuf::from("/c/tests/a.rs")]),
        };
        let r = reached(std::slice::from_ref(&s), &[], &diff);
        assert_eq!(
            names(r.direct.iter().collect()),
            ["changed", "untouched", "uses_wrapper"]
        );
    }
    /// Review C6: a changed fixture const, type or `use` reaches only the tests that name it;
    /// a line in no named item (a macro call) falls back to its whole file.
    #[test]
    fn a_changed_fixture_item_reaches_only_the_tests_that_name_it() {
        let text = "use std::collections::{BTreeMap as Map, BTreeSet};
                    const SHADER: &str = \"@compute fn main() { let a = 1; }\n\";
                    struct Probe {
    hits: u32,
}
                    some_macro!();
                    #[test]
fn compiles_the_shader() {
    let _ = SHADER;
}
                    #[test]
fn probes() {
    let _ = Probe { hits: 0 };
}
                    #[test]
fn maps() {
    let _: Map<u8, u8> = Map::new();
}
                    #[test]
fn other() {}
";
        let items = named_items(text);
        let spans: Vec<(usize, usize, Vec<String>)> = items
            .iter()
            .map(|i| (i.first, i.last, i.names.clone()))
            .collect();
        assert_eq!(
            spans,
            [
                (1, 1, vec!["Map".to_string(), "BTreeSet".to_string()]),
                (2, 3, vec!["SHADER".to_string()]),
                (4, 6, vec!["Probe".to_string()]),
            ]
        );
        let s = source("/c/tests/a.rs", text);
        let reach = |lines: &[usize]| {
            let diff = Diff {
                base: "m".into(),
                added_lines: BTreeMap::from([(
                    PathBuf::from("/c/tests/a.rs"),
                    lines.iter().copied().collect(),
                )]),
                added_files: BTreeSet::new(),
            };
            let r = reached(std::slice::from_ref(&s), &[], &diff);
            r.indirect
                .keys()
                .map(|t| t.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(reach(&[2]), ["compiles_the_shader"]);
        assert_eq!(reach(&[5]), ["probes"]);
        assert_eq!(reach(&[1]), ["maps"]);
        assert_eq!(
            reach(&[7]),
            ["compiles_the_shader", "maps", "other", "probes"]
        );
    }
}
