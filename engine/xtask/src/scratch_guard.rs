//! `xtask check-deps`' scratch path check (VER-35): no two tests share a scratch folder.
//!
//! Tests run in parallel threads of one process, and several test processes can share a
//! machine. A folder under the system temporary folder (or cargo's `CARGO_TARGET_TMPDIR`) is
//! shared when its name is fixed, and also when it is unique only per process and two tests
//! reach it: one test's clean-up then deletes the other's files mid-run. TERR-32's
//! `cook_to_runtime_round_trip` failed that way. The fix is `euc_verify_harness::scratch_dir`,
//! a folder per call removed on drop. This check reads the source and refuses three shapes:
//!
//! - **fixed**: the temporary folder joined with a string literal, in a statement with no
//!   process id or per-call number in it (`temp_dir().join("euc_x")`).
//! - **tmp**: a `"/tmp/…"` or `"/var/tmp/…"` string literal outside a comment.
//! - **shared**: in test code, a helper that is not a test, that builds a folder under the
//!   temporary folder unique per process at most (no `fetch_add`, `scratch_dir`, thread id,
//!   clock nanoseconds or `get_or_init`), and that two different tests reach with the same
//!   name, or that a test reaches with a name the check cannot follow (made in another helper
//!   from something other than a literal or that helper's own parameters).
//!
//! It is text, not a parser: braces in strings and macros can mislead it, so a site it gets
//! wrong goes in [`ALLOWED`] with why. Each entry must still match, so the list shrinks as
//! owners fix theirs. It reads every `.rs` file under `crates/` and `xtask/` in well under a
//! second.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Sites the check passes, as (path under `engine/`, rule, enclosing function, why). The
/// enclosing function is the helper for **shared** and the function holding the line
/// otherwise. Entries that say "owner to fix" are shared paths in crates another owner holds,
/// listed under VER-35's Still open: remove the entry with the fix. Each entry must still
/// match a site, or the check fails.
pub const ALLOWED: &[(&str, &str, &str, &str)] = &[
    // Owner to fix (MCP).
    (
        "crates/ai-tooling/euc_engine_mcp/tests/kernel.rs",
        "fixed",
        "engine_registry_lists_the_kernel_namespace",
        "owner to fix: the engine registry opens one fixed folder for every run at once",
    ),
    (
        "crates/ai-tooling/euc_engine_mcp/tests/physics.rs",
        "fixed",
        "engine_registry_lists_the_physics_namespace",
        "owner to fix: the engine registry opens one fixed folder for every run at once",
    ),
    (
        "crates/ai-tooling/euc_engine_mcp/tests/process.rs",
        "fixed",
        "built",
        "deliberate: the parent of per-process folders, which it sweeps of dead runs",
    ),
    // Owner to fix (online).
    (
        "crates/networking/euc_online/tests/agones.rs",
        "shared",
        "no_token",
        "owner to fix: a per-process path six tests expect to be missing, never written",
    ),
    // Owner to fix (packaging).
    (
        "crates/build-ops/euc_package/src/settings.rs",
        "fixed",
        "saved_values_override_defaults_and_bad_values_fail",
        "owner to fix: a fixed path the test expects to be missing, never written",
    ),
    // Strings that are never opened.
    (
        "crates/ai-tooling/euc_knowledge/src/new_game/tests.rs",
        "tmp",
        "a_folder_is_named_by_a_file_url",
        "a path turned into a URL string, never opened",
    ),
    (
        "xtask/src/starter.rs",
        "tmp",
        "a_folder_is_named_by_a_file_url",
        "a path turned into a URL string, never opened",
    ),
];

/// One site the check refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Path under `engine/`, with `/` separators.
    pub path: String,
    /// 1-based line.
    pub line: usize,
    /// `fixed`, `tmp` or `shared`.
    pub rule: &'static str,
    /// The enclosing function (the helper, for `shared`).
    pub func: String,
    pub detail: String,
}

/// Checks `crates/` and `xtask/` under `engine`. Returns how many files it read, or every site
/// it refuses and every [`ALLOWED`] entry that no longer matches.
pub fn check_scratch_paths(engine: &Path) -> Result<usize, String> {
    let mut files = Vec::new();
    for dir in ["crates", "xtask"] {
        collect(&engine.join(dir), &mut files)
            .map_err(|err| format!("scratch path check: {err}"))?;
    }
    files.sort();
    let mut found = Vec::new();
    for file in &files {
        let text =
            std::fs::read_to_string(file).map_err(|err| format!("{}: {err}", file.display()))?;
        let rel = file
            .strip_prefix(engine)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        // This file holds the shapes it looks for, as test text.
        if rel != "xtask/src/scratch_guard.rs" {
            found.extend(check_file(&rel, &text));
        }
    }
    let mut used = vec![false; ALLOWED.len()];
    let mut refused = Vec::new();
    for f in found {
        match ALLOWED
            .iter()
            .position(|(p, r, func, _)| *p == f.path && *r == f.rule && *func == f.func)
        {
            Some(i) => used[i] = true,
            None => refused.push(format!(
                "engine/{}:{} [{}] in `{}`: {}",
                f.path, f.line, f.rule, f.func, f.detail
            )),
        }
    }
    for (i, (path, rule, func, _)) in ALLOWED.iter().enumerate() {
        if !used[i] {
            refused.push(format!(
                "allow-list entry ({path}, {rule}, {func}) matches nothing: remove it from \
                 xtask/src/scratch_guard.rs"
            ));
        }
    }
    if refused.is_empty() {
        Ok(files.len())
    } else {
        Err(format!(
            "scratch path check failed (VER-35): these tests can share a scratch folder. Use \
             `euc_verify_harness::scratch_dir(name)`, a folder per call removed on drop.\n  {}",
            refused.join("\n  ")
        ))
    }
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if entry.file_type()?.is_dir() {
            if name != "target" && name != ".git" {
                collect(&path, files)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

/// The roots a scratch folder is made under.
const ROOTS: &[&str] = &["temp_dir()", "env!(\"CARGO_TARGET_TMPDIR\")"];

/// Text that makes a path unique per call, or made once per process on purpose.
const PER_CALL: &[&str] = &[
    "fetch_add",
    "scratch_dir",
    "thread::current",
    "nanos",
    "get_or_init",
];

/// How deep the check follows helpers that call helpers.
const MAX_DEPTH: usize = 6;

/// Every refused site in one file. `path` is relative to `engine/`.
pub fn check_file(path: &str, text: &str) -> Vec<Finding> {
    let has_root = ROOTS.iter().any(|r| text.contains(r));
    if !has_root && !text.contains("\"/tmp/") && !text.contains("\"/var/tmp/") {
        return Vec::new();
    }
    let src = Source::new(text);
    let mut out = Vec::new();
    // fixed
    for root in ROOTS {
        for at in find_all(text, root) {
            if src.in_comment(at) {
                continue;
            }
            let start = statement_start(text, at);
            let stmt = &text[start..statement_end(text, start)];
            let joins_literal = stmt
                .find(".join(")
                .is_some_and(|j| stmt[j + 6..].trim_start().starts_with('"'));
            if joins_literal && !stmt.contains("process::id") && !has_per_call(stmt) {
                out.push(src.finding(
                    path,
                    at,
                    "fixed",
                    "the temporary folder joined with a fixed name",
                ));
            }
        }
    }
    // tmp
    for pat in ["\"/tmp/", "\"/var/tmp/"] {
        for at in find_all(text, pat) {
            if !src.in_comment(at) {
                out.push(src.finding(path, at, "tmp", "a fixed /tmp path"));
            }
        }
    }
    // shared
    if has_root {
        let test_file = is_test_file(path);
        let first_cfg_test = text.find("#[cfg(test)]");
        for (index, func) in src.funcs.iter().enumerate() {
            let in_tests = test_file || first_cfg_test.is_some_and(|c| func.start > c);
            if func.test || !in_tests {
                continue;
            }
            let body = &text[func.start..func.end];
            let Some(root_at) = ROOTS.iter().filter_map(|r| body.find(r)).min() else {
                continue;
            };
            if has_per_call(body) {
                continue;
            }
            // The parameters used from the root's line on: what can tell two callers' folders
            // (or files in one folder) apart.
            let line_start = body[..root_at].rfind('\n').map_or(0, |i| i + 1);
            let rest = &body[line_start..];
            let path_params: Vec<usize> = (0..func.params.len())
                .filter(|&i| mentions(rest, &func.params[i]))
                .collect();
            let reached = src.reach(index, &path_params, 0);
            let mut by_key: BTreeMap<Vec<String>, BTreeSet<&str>> = BTreeMap::new();
            let mut unknown = None;
            for (test, keys) in &reached {
                if keys.iter().any(|k| *k == Key::Unknown) {
                    unknown.get_or_insert(*test);
                    continue;
                }
                if keys.iter().all(|k| matches!(k, Key::Lit(_))) {
                    let lits = keys
                        .iter()
                        .map(|k| match k {
                            Key::Lit(s) => s.clone(),
                            _ => unreachable!(),
                        })
                        .collect();
                    by_key.entry(lits).or_default().insert(test);
                }
            }
            let mut why = Vec::new();
            if let Some(test) = unknown {
                why.push(format!(
                    "`{test}` reaches it with a name made in a helper the check cannot follow"
                ));
            }
            for (key, tests) in &by_key {
                if tests.len() > 1 {
                    let tests: Vec<_> = tests.iter().copied().collect();
                    why.push(format!(
                        "tests {} reach it with the same name ({})",
                        tests.join(", "),
                        if key.is_empty() {
                            "no name".to_string()
                        } else {
                            key.join(", ")
                        }
                    ));
                }
            }
            if !why.is_empty() {
                out.push(Finding {
                    path: path.to_string(),
                    line: src.line_of(func.start),
                    rule: "shared",
                    func: func.name.clone(),
                    detail: format!("a folder unique per process at most: {}", why.join("; ")),
                });
            }
        }
    }
    out.sort_by(|a, b| (a.line, a.rule).cmp(&(b.line, b.rule)));
    out.dedup();
    out
}

/// The start of the statement holding `at`: just after the last `;`, `{` or `}` before it.
fn statement_start(text: &str, at: usize) -> usize {
    text[..at].rfind([';', '{', '}']).map_or(0, |i| i + 1)
}

fn has_per_call(text: &str) -> bool {
    PER_CALL.iter().any(|p| text.contains(p))
}

fn is_test_file(path: &str) -> bool {
    path.contains("/tests/")
        || path.contains("/benches/")
        || path.ends_with("/tests.rs")
        || path.ends_with("_tests.rs")
}

fn find_all<'a>(text: &'a str, pat: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(pat).map(|(i, _)| i)
}

/// The end of the statement starting at `at`: the next `;` at bracket depth 0, or the next
/// unmatched closing bracket.
fn statement_end(text: &str, at: usize) -> usize {
    let mut depth = 0i32;
    for (i, c) in text[at..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return at + i;
                }
            }
            ';' if depth == 0 => return at + i,
            _ => {}
        }
    }
    text.len()
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Whether `text` holds the identifier `name` on its own (`name`, `{name}`, `{name:?}`).
fn mentions(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + name.len()..].chars().next();
        !before.is_some_and(|c| is_ident(c) || c == '.') && !after.is_some_and(is_ident)
    })
}

/// What a test passes for one of a helper's path parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    /// The same text every time: a literal, or one built from literals.
    Lit(String),
    /// Computed in the test itself: the test's own business.
    Computed,
    /// Made in a helper from something the check cannot follow.
    Unknown,
}

/// A function in a file.
#[derive(Debug)]
struct Func {
    name: String,
    /// Byte offset of the line declaring it, and of the end of its body.
    start: usize,
    end: usize,
    decl_end: usize,
    test: bool,
    params: Vec<String>,
    /// The type of the `impl` block it is in, for an associated function.
    owner: Option<String>,
}

struct Source<'a> {
    text: &'a str,
    line_starts: Vec<usize>,
    funcs: Vec<Func>,
}

impl<'a> Source<'a> {
    fn new(text: &'a str) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        let mut src = Source {
            text,
            line_starts,
            funcs: Vec::new(),
        };
        src.funcs = src.parse_funcs();
        src
    }

    fn line_of(&self, at: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= at)
    }

    fn line_text(&self, line: usize) -> &'a str {
        let start = self.line_starts[line - 1];
        let end = self
            .line_starts
            .get(line)
            .map_or(self.text.len(), |e| e - 1);
        &self.text[start..end]
    }

    fn in_comment(&self, at: usize) -> bool {
        let start = self.line_starts[self.line_of(at) - 1];
        self.text[start..at].contains("//")
    }

    fn finding(&self, path: &str, at: usize, rule: &'static str, detail: &str) -> Finding {
        Finding {
            path: path.to_string(),
            line: self.line_of(at),
            rule,
            func: self
                .enclosing(at)
                .map_or_else(|| "-".to_string(), |i| self.funcs[i].name.clone()),
            detail: detail.to_string(),
        }
    }

    /// The innermost function whose body holds `at`.
    fn enclosing(&self, at: usize) -> Option<usize> {
        self.funcs
            .iter()
            .enumerate()
            .filter(|(_, f)| f.start <= at && at < f.end)
            .max_by_key(|(_, f)| f.start)
            .map(|(i, _)| i)
    }

    fn parse_funcs(&self) -> Vec<Func> {
        let mut out = Vec::new();
        for line in 1..=self.line_starts.len() {
            let text = self.line_text(line);
            let Some((name, after_name)) = fn_decl(text) else {
                continue;
            };
            let start = self.line_starts[line - 1];
            let open = start + after_name;
            let Some(params_end) = matching(self.text, open) else {
                continue;
            };
            let params = split_args(&self.text[open + 1..params_end])
                .into_iter()
                .filter_map(|p| {
                    let (name, _) = p.split_once(':')?;
                    let name = name.trim().trim_start_matches("mut ").trim();
                    (!name.is_empty()).then(|| name.to_string())
                })
                .collect();
            // The body: from the first `{` after the parameters, unless a `;` comes first.
            let rest = &self.text[params_end..];
            let brace = rest.find('{');
            let semi = rest.find(';');
            let end = match (brace, semi) {
                (Some(b), Some(s)) if s < b => params_end + s,
                (Some(b), _) => matching(self.text, params_end + b).unwrap_or(self.text.len()),
                (None, _) => self.text.len(),
            };
            out.push(Func {
                name: name.to_string(),
                start,
                end,
                decl_end: params_end,
                test: self.is_test(line),
                params,
                owner: self.owner(line),
            });
        }
        out
    }

    /// The type of the `impl` block around `line`: the nearest `impl` line above it indented
    /// less than it.
    fn owner(&self, line: usize) -> Option<String> {
        let text = self.line_text(line);
        let indent = text.len() - text.trim_start().len();
        if indent == 0 {
            return None;
        }
        for above in (1..line).rev() {
            let t = self.line_text(above);
            let trimmed = t.trim_start();
            if trimmed.is_empty() || t.len() - trimmed.len() >= indent {
                continue;
            }
            let rest = trimmed.strip_prefix("impl")?;
            let rest = match rest.find(" for ") {
                Some(f) => &rest[f + 5..],
                None if rest.starts_with('<') => {
                    let mut depth = 0;
                    let close = rest.char_indices().find(|&(_, c)| {
                        depth += match c {
                            '<' => 1,
                            '>' => -1,
                            _ => 0,
                        };
                        depth == 0
                    })?;
                    &rest[close.0 + 1..]
                }
                None => rest,
            };
            let rest = rest.trim_start();
            let end = rest.find(|c: char| !is_ident(c)).unwrap_or(rest.len());
            return (end > 0).then(|| rest[..end].to_string());
        }
        None
    }

    /// Whether the attributes above `line` make it a test.
    fn is_test(&self, line: usize) -> bool {
        for above in (1..line).rev() {
            let t = self.line_text(above).trim();
            if t.starts_with("#[") || t.starts_with("//") || t.ends_with(")]") || t.ends_with(']') {
                if t == "#[test]" || t.starts_with("#[euc_test") || t.ends_with("::test]") {
                    return true;
                }
                continue;
            }
            return false;
        }
        false
    }

    /// Each (test, keys) for every way a test reaches `func`, where keys are what it passes
    /// for the parameters at `idxs`.
    fn reach(&self, func: usize, idxs: &[usize], depth: usize) -> Vec<(&str, Vec<Key>)> {
        let f = &self.funcs[func];
        let mut out = Vec::new();
        for at in find_all(self.text, &f.name) {
            let open = at + f.name.len();
            if self.text[open..].chars().next() != Some('(') {
                continue;
            }
            let head = &self.text[..at];
            let called = match &f.owner {
                // `Type::name(` or `Self::name(`.
                Some(owner) => head.ends_with(&format!("{owner}::")) || head.ends_with("Self::"),
                None => !head
                    .chars()
                    .next_back()
                    .is_some_and(|c| is_ident(c) || c == '.' || c == ':'),
            };
            if !called || head.ends_with("fn ") {
                continue;
            }
            if (f.start..f.decl_end).contains(&at) {
                continue;
            }
            let Some(close) = matching(self.text, open) else {
                continue;
            };
            let args = split_args(&self.text[open + 1..close]);
            let arg = |i: usize| args.get(i).map_or("", |s| s.trim());
            let Some(caller) = self.enclosing(at) else {
                continue;
            };
            let c = &self.funcs[caller];
            if c.test {
                let keys = idxs
                    .iter()
                    .map(|&i| literal(arg(i)).map_or(Key::Computed, Key::Lit))
                    .collect();
                out.push((c.name.as_str(), keys));
                continue;
            }
            // Made once per process on purpose, such as a library built for every test.
            if caller == func || self.text[c.start..c.end].contains("get_or_init") {
                continue;
            }
            if depth >= MAX_DEPTH {
                out.push((c.name.as_str(), vec![Key::Unknown; idxs.len()]));
                continue;
            }
            let exprs: Vec<&str> = idxs.iter().map(|&i| arg(i)).collect();
            let needed: Vec<usize> = (0..c.params.len())
                .filter(|&j| exprs.iter().any(|e| mentions(e, &c.params[j])))
                .collect();
            for (test, ckeys) in self.reach(caller, &needed, depth + 1) {
                let value = |name: &str| {
                    needed
                        .iter()
                        .position(|&j| c.params[j] == name)
                        .map(|p| ckeys[p].clone())
                };
                let keys = exprs
                    .iter()
                    .map(|e| resolve(e, &c.params, &value))
                    .collect();
                out.push((test, keys));
            }
        }
        out
    }
}

/// A helper's argument `expr` in terms of what its caller's caller passed.
fn resolve(expr: &str, params: &[String], value: &dyn Fn(&str) -> Option<Key>) -> Key {
    let e = expr.trim().trim_start_matches('&').trim();
    if let Some(lit) = literal(e) {
        return Key::Lit(lit);
    }
    if params.iter().any(|p| p == e) {
        return value(e).unwrap_or(Key::Unknown);
    }
    for suffix in [".to_string()", ".as_str()", ".to_owned()"] {
        if let Some(inner) = e.strip_suffix(suffix) {
            return resolve(inner, params, value);
        }
    }
    // `format!("…{p}…")` with inline captures of parameters only.
    if let Some(inner) = e.strip_prefix("format!(").and_then(|s| s.strip_suffix(')')) {
        let inner = inner.trim();
        if inner.starts_with('"') && inner.ends_with('"') && inner.len() >= 2 {
            let template = &inner[1..inner.len() - 1];
            let mut out = String::new();
            let mut rest = template;
            while let Some(open) = rest.find('{') {
                out.push_str(&rest[..open]);
                let Some(close) = rest[open..].find('}') else {
                    return Key::Unknown;
                };
                let name = rest[open + 1..open + close].split(':').next().unwrap_or("");
                match value(name) {
                    Some(Key::Lit(v)) => out.push_str(&v),
                    Some(Key::Computed) => return Key::Computed,
                    _ => return Key::Unknown,
                }
                rest = &rest[open + close + 1..];
            }
            out.push_str(rest);
            return Key::Lit(out);
        }
    }
    Key::Unknown
}

/// The text of a string, number or `bool` literal, or `None`. An empty argument list is the
/// literal "".
fn literal(expr: &str) -> Option<String> {
    let e = expr.trim().trim_start_matches('&').trim();
    if e.is_empty() || e == "true" || e == "false" || e == "None" {
        return Some(e.to_string());
    }
    if e.len() >= 2 && e.starts_with('"') && e.ends_with('"') && !e[1..e.len() - 1].contains('"') {
        return Some(e[1..e.len() - 1].to_string());
    }
    if e.starts_with(|c: char| c.is_ascii_digit()) && e.chars().all(is_ident) {
        return Some(e.to_string());
    }
    None
}

/// A function's name and the offset of the `(` after it, if `line` declares one.
fn fn_decl(line: &str) -> Option<(&str, usize)> {
    let mut rest = line.trim_start();
    for prefix in [
        "pub(crate) ",
        "pub(super) ",
        "pub ",
        "const ",
        "async ",
        "unsafe ",
        "extern \"C\" ",
    ] {
        rest = rest.strip_prefix(prefix).unwrap_or(rest);
    }
    let rest = rest.strip_prefix("fn ")?;
    let end = rest.find(|c: char| !is_ident(c))?;
    let name = &rest[..end];
    let after = &rest[end..];
    let paren = if after.starts_with('<') {
        after.find('(')?
    } else if after.starts_with('(') {
        0
    } else {
        return None;
    };
    let offset = line.len() - after.len() + paren;
    Some((name, offset))
}

/// The offset of the bracket that closes the one at `open`.
fn matching(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut prev = '\0';
    for (i, c) in text[open..].char_indices() {
        if in_str {
            if c == '"' && prev != '\\' {
                in_str = false;
            }
            prev = if prev == '\\' && c == '\\' { '\0' } else { c };
            continue;
        }
        match c {
            '"' => in_str = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
        prev = c;
    }
    None
}

/// `a, f(b, c), "d,e"` split at its top-level commas.
fn split_args(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut prev = '\0';
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if in_str {
            if c == '"' && prev != '\\' {
                in_str = false;
            }
            prev = if prev == '\\' && c == '\\' { '\0' } else { c };
            continue;
        }
        match c {
            '"' => in_str = true,
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        prev = c;
    }
    if !text[start..].trim().is_empty() || !out.is_empty() {
        out.push(&text[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(path: &str, text: &str) -> Vec<(String, &'static str, usize)> {
        check_file(path, text)
            .into_iter()
            .map(|f| (f.func, f.rule, f.line))
            .collect()
    }

    #[test]
    fn a_fixed_name_under_the_temporary_folder_is_found() {
        let text = r#"
fn helper() {
    let a = std::env::temp_dir().join("euc_fixed");
    let b = std::env::temp_dir().join(format!("euc_{}", std::process::id()));
    let c = std::env::temp_dir()
        .join("euc_root")
        .join(format!("{}-{n}", std::process::id()));
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("euc_target");
    // let e = std::env::temp_dir().join("in a comment");
    let f = "/tmp/euc";
}
"#;
        assert_eq!(
            rules("crates/x/src/lib.rs", text),
            [
                ("helper".to_string(), "fixed", 3),
                ("helper".to_string(), "fixed", 8),
                ("helper".to_string(), "tmp", 10),
            ]
        );
    }

    /// TERR-32's shape: a per-process folder made in a helper that three tests reach through
    /// another helper with the same argument.
    #[test]
    fn a_per_process_folder_two_tests_reach_is_found() {
        let text = r#"
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-baked-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn cook(workers: usize) -> Cooked {
    let dir = scratch(&format!("cache{workers}"));
    bake(&dir)
}

#[test]
fn one() { cook(1); cook(4); }

#[test]
fn two() { let _ = cook(1); }
"#;
        let found = check_file("crates/x/tests/a.rs", text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            (found[0].rule, found[0].func.as_str(), found[0].line),
            ("shared", "scratch", 2)
        );
        assert!(found[0].detail.contains("one, two"), "{}", found[0].detail);
        assert!(found[0].detail.contains("cache1"), "{}", found[0].detail);
        // Outside test code the same helper is not the check's business.
        assert!(check_file("crates/x/src/a.rs", text).is_empty());
    }

    #[test]
    fn distinct_names_and_per_call_folders_pass() {
        let text = r#"
fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("euc-{name}-{}", std::process::id()))
}

/// Passes its own name through.
fn pair(name: &str, write: bool) -> (PathBuf, PathBuf) {
    (scratch(&format!("{name}-local")), scratch(&format!("{name}-share")))
}

fn fresh(name: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!("{name}-{}-{}", std::process::id(), N.fetch_add(1, Relaxed)))
}

fn once() -> &'static Path {
    static D: OnceLock<PathBuf> = OnceLock::new();
    D.get_or_init(|| scratch("lib"))
}

#[test]
fn a() { scratch("a"); pair("p", true); fresh("same"); once(); }

#[test]
fn b() { scratch("b"); scratch("b"); pair("q", false); fresh("same"); once(); }

#[test]
fn c() { for name in ["x", "y"] { scratch(name); } }
"#;
        let found = check_file("crates/x/tests/a.rs", text);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_fixed_helper_two_tests_call_and_a_name_it_cannot_follow_are_found() {
        let text = r#"
#[cfg(test)]
mod tests {
    fn root() -> PathBuf {
        std::env::temp_dir().join(format!("euc_root_{}", std::process::id()))
    }

    fn dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("euc_{name}_{}", std::process::id()))
    }

    fn setup(world: &World) -> PathBuf {
        dir(&world.name())
    }

    #[test]
    fn a() { root(); setup(&w()); }

    #[euc_test(tags = ["x"])]
    fn b() { root(); }
}
"#;
        let found: Vec<_> = check_file("crates/x/src/lib.rs", text)
            .into_iter()
            .map(|f| (f.func, f.rule))
            .collect();
        assert_eq!(
            found,
            [
                ("root".to_string(), "shared"),
                ("dir".to_string(), "shared")
            ]
        );
    }

    #[test]
    fn the_workspace_has_no_shared_scratch_folder() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        match check_scratch_paths(&engine) {
            Ok(files) => assert!(files > 1000, "only {files} files read"),
            Err(err) => panic!("{err}"),
        }
    }
}
