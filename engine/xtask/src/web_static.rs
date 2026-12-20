//! `xtask web --smoke --no-browser` (VER-55): a web build checked without a browser. The page's
//! module script must import a module in the folder, that module must export what the page
//! imports from it, every import of the wasm the module loads must be in the imports object the
//! module hands the wasm (`__wbg_get_imports`), and every export the module calls on the wasm
//! (`wasm.<name>`) must be one the wasm exports. Nothing runs: the wasm's import and export
//! sections are read from its bytes, and the JavaScript is read by a small tokenizer that knows
//! the shapes wasm-bindgen writes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// What kind of thing a wasm import or export is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasmKind {
    Func,
    Table,
    Memory,
    Global,
    Tag,
}

impl WasmKind {
    fn from_byte(byte: u8) -> Result<Self, String> {
        Ok(match byte {
            0 => Self::Func,
            1 => Self::Table,
            2 => Self::Memory,
            3 => Self::Global,
            4 => Self::Tag,
            other => return Err(format!("unknown import or export kind 0x{other:02x}")),
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Func => "function",
            Self::Table => "table",
            Self::Memory => "memory",
            Self::Global => "global",
            Self::Tag => "tag",
        }
    }
}

/// One import of a wasm module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmImport {
    pub module: String,
    pub name: String,
    pub kind: WasmKind,
}

/// A wasm module's imports and the names it exports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WasmInterface {
    pub imports: Vec<WasmImport>,
    pub exports: BTreeSet<String>,
}

/// Reads the import (2) and export (7) sections of a wasm binary, skipping every other section.
pub fn wasm_interface(bytes: &[u8]) -> Result<WasmInterface, String> {
    if bytes.len() < 8 || &bytes[..4] != b"\0asm" {
        return Err("not a wasm module (no \\0asm magic)".into());
    }
    if bytes[4..8] != [1, 0, 0, 0] {
        return Err(format!("wasm binary version {:?} is not 1", &bytes[4..8]));
    }
    let mut out = WasmInterface::default();
    let mut at = Reader {
        bytes,
        pos: 8,
        end: bytes.len(),
    };
    while at.pos < at.end {
        let id = at.byte()?;
        let len = at.u32()? as usize;
        let start = at.pos;
        let end = start
            .checked_add(len)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| format!("section {id} runs past the end of the module"))?;
        let mut section = Reader {
            bytes,
            pos: start,
            end,
        };
        match id {
            2 => {
                for _ in 0..section.u32()? {
                    let module = section.name()?;
                    let name = section.name()?;
                    let kind = WasmKind::from_byte(section.byte()?)?;
                    section.import_desc(kind)?;
                    out.imports.push(WasmImport { module, name, kind });
                }
            }
            7 => {
                for _ in 0..section.u32()? {
                    let name = section.name()?;
                    WasmKind::from_byte(section.byte()?)?;
                    section.u32()?;
                    out.exports.insert(name);
                }
            }
            _ => {}
        }
        at.pos = end;
    }
    Ok(out)
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    end: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, String> {
        if self.pos >= self.end {
            return Err("the wasm module ends inside a section".into());
        }
        self.pos += 1;
        Ok(self.bytes[self.pos - 1])
    }

    fn leb(&mut self, bits: u32) -> Result<u64, String> {
        let mut value = 0u64;
        let mut shift = 0;
        loop {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
            if shift >= bits + 7 {
                return Err("an over-long LEB128 number in the wasm module".into());
            }
        }
    }

    fn u32(&mut self) -> Result<u32, String> {
        u32::try_from(self.leb(32)?).map_err(|_| "a u32 over 32 bits in the wasm module".into())
    }

    fn name(&mut self) -> Result<String, String> {
        let len = self.u32()? as usize;
        let end = self
            .pos
            .checked_add(len)
            .filter(|&end| end <= self.end)
            .ok_or("a name runs past its section in the wasm module")?;
        let name = std::str::from_utf8(&self.bytes[self.pos..end])
            .map_err(|_| "a name in the wasm module is not UTF-8")?
            .to_string();
        self.pos = end;
        Ok(name)
    }

    /// A value or reference type: one byte, or a nullable/non-null reference and its heap type.
    fn value_type(&mut self) -> Result<(), String> {
        if matches!(self.byte()?, 0x63 | 0x64) {
            self.leb(33)?;
        }
        Ok(())
    }

    fn limits(&mut self) -> Result<(), String> {
        let flags = self.byte()?;
        self.leb(64)?;
        if flags & 1 != 0 {
            self.leb(64)?;
        }
        Ok(())
    }

    fn import_desc(&mut self, kind: WasmKind) -> Result<(), String> {
        match kind {
            WasmKind::Func => {
                self.u32()?;
            }
            WasmKind::Table => {
                self.value_type()?;
                self.limits()?;
            }
            WasmKind::Memory => self.limits()?,
            WasmKind::Global => {
                self.value_type()?;
                self.byte()?;
            }
            WasmKind::Tag => {
                self.byte()?;
                self.u32()?;
            }
        }
        Ok(())
    }
}

/// A JavaScript token: only what the checks need is told apart.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Ident(String),
    Str(String),
    /// A number, a regular expression or a template literal: a value the checks never read.
    Other,
    Punct(&'static str),
}

const PUNCTS: &[&str] = &[
    "===", "!==", "...", "**=", "==", "!=", "=>", "<=", ">=", "&&", "||", "??", "?.", "++", "--",
    "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**", "{", "}", "(", ")", "[", "]", ";", ",",
    "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "?", ":", "=", ".", "@", "#",
];

/// Splits JavaScript into tokens, dropping comments. A `/` starts a regular expression where a
/// value may start (after an operator, an opening bracket or a keyword such as `return`).
fn tokenize(src: &str) -> Vec<Tok> {
    let chars: Vec<char> = src.chars().collect();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if c == '"' || c == '\'' {
            let mut text = String::new();
            i += 1;
            while i < chars.len() && chars[i] != c {
                if chars[i] == '\\' {
                    i += 1;
                }
                if let Some(&ch) = chars.get(i) {
                    text.push(ch);
                }
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(text));
        } else if c == '`' {
            i = skip_template(&chars, i + 1);
            out.push(Tok::Other);
        } else if c == '/' && regex_may_start(out.last()) {
            i += 1;
            let mut class = false;
            while i < chars.len() && (class || chars[i] != '/') && chars[i] != '\n' {
                match chars[i] {
                    '\\' => i += 1,
                    '[' => class = true,
                    ']' => class = false,
                    _ => {}
                }
                i += 1;
            }
            i += 1;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            out.push(Tok::Other);
        } else if c.is_ascii_digit() {
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '.') {
                i += 1;
            }
            out.push(Tok::Other);
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            out.push(Tok::Ident(chars[start..i].iter().collect()));
        } else {
            let punct = PUNCTS.iter().find(|p| {
                p.chars()
                    .enumerate()
                    .all(|(k, pc)| chars.get(i + k) == Some(&pc))
            });
            match punct {
                Some(p) => {
                    i += p.chars().count();
                    out.push(Tok::Punct(p));
                }
                None => {
                    i += 1;
                    out.push(Tok::Other);
                }
            }
        }
    }
    out
}

/// Past a template literal whose opening backtick is before `i`, `${...}` included.
fn skip_template(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && chars[i] != '`' {
        if chars[i] == '\\' {
            i += 1;
        } else if chars[i] == '$' && chars.get(i + 1) == Some(&'{') {
            let mut depth = 0usize;
            i += 1;
            while i < chars.len() {
                match chars[i] {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    '`' => i = skip_template(chars, i + 1) - 1,
                    _ => {}
                }
                i += 1;
            }
        }
        i += 1;
    }
    i + 1
}

fn regex_may_start(prev: Option<&Tok>) -> bool {
    match prev {
        None => true,
        Some(Tok::Str(_) | Tok::Other) => false,
        Some(Tok::Ident(word)) => matches!(
            word.as_str(),
            "return"
                | "typeof"
                | "case"
                | "do"
                | "else"
                | "in"
                | "of"
                | "new"
                | "delete"
                | "void"
                | "throw"
                | "instanceof"
                | "yield"
                | "await"
        ),
        Some(Tok::Punct(p)) => !matches!(*p, ")" | "]" | "}" | "++" | "--"),
    }
}

fn is_punct(tok: Option<&Tok>, want: &str) -> bool {
    matches!(tok, Some(Tok::Punct(p)) if *p == want)
}

fn is_ident(tok: Option<&Tok>, want: &str) -> bool {
    matches!(tok, Some(Tok::Ident(word)) if word == want)
}

/// The index just past the bracket that closes the one at `open`.
fn matching(toks: &[Tok], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, tok) in toks.iter().enumerate().skip(open) {
        if let Tok::Punct(p) = tok {
            match *p {
                "{" | "(" | "[" => depth += 1,
                "}" | ")" | "]" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return i + 1;
                    }
                }
                _ => {}
            }
        }
    }
    toks.len()
}

/// Joins the parts of a binding path: never in a JavaScript name or an import module's name.
const SEP: char = '\u{1f}';

/// Objects built in an imports function, by binding path (`import0`, `imports.wbg`,
/// `<return>`), each with its keys and the paths its object-valued keys alias.
#[derive(Default, Debug)]
struct Objects {
    keys: BTreeMap<String, BTreeSet<String>>,
    aliases: BTreeMap<String, String>,
}

impl Objects {
    fn add_key(&mut self, path: &str, key: &str) {
        self.keys
            .entry(path.to_string())
            .or_default()
            .insert(key.to_string());
    }

    /// Reads the object literal whose `{` is at `open` as `path`; returns the index past it.
    fn literal(&mut self, toks: &[Tok], open: usize, path: &str) -> usize {
        let end = matching(toks, open);
        self.keys.entry(path.to_string()).or_default();
        let mut i = open + 1;
        while i + 1 < end {
            let key = match &toks[i] {
                Tok::Ident(k) | Tok::Str(k) => Some(k.clone()),
                _ => None,
            };
            let next = toks.get(i + 1);
            match key {
                Some(key) if is_punct(next, ":") => {
                    self.add_key(path, &key);
                    let child = format!("{path}{SEP}{key}");
                    let value = i + 2;
                    let after = |j: usize| is_punct(toks.get(j), ",") || j + 1 >= end;
                    if is_punct(toks.get(value), "{") {
                        let past = matching(toks, value);
                        if after(past) {
                            self.literal(toks, value, &child);
                        }
                    } else if let Some(Tok::Ident(target)) = toks.get(value)
                        && after(value + 1)
                    {
                        self.aliases.insert(child, target.clone());
                    }
                    i = skip_value(toks, value, end);
                }
                Some(key) if is_punct(next, "(") => {
                    // A method: `name(args) { body }`.
                    self.add_key(path, &key);
                    let past_args = matching(toks, i + 1);
                    i = if is_punct(toks.get(past_args), "{") {
                        matching(toks, past_args)
                    } else {
                        past_args
                    };
                    if is_punct(toks.get(i), ",") {
                        i += 1;
                    }
                }
                Some(key) if is_punct(next, ",") || i + 2 >= end => {
                    // Shorthand: `{ name }`.
                    self.add_key(path, &key);
                    self.aliases.insert(format!("{path}{SEP}{key}"), key);
                    i += 2;
                }
                _ => i = skip_value(toks, i, end),
            }
        }
        end
    }

    /// The keys of the object at `path`, following aliases.
    fn resolve(&self, path: &str) -> Option<&BTreeSet<String>> {
        let mut path = path.to_string();
        for _ in 0..16 {
            if let Some(keys) = self.keys.get(&path) {
                return Some(keys);
            }
            // An alias of this path, or of a prefix of it (`imports.wbg` under `imports`).
            let (head, tail) = match path.split_once(SEP) {
                Some((head, tail)) => (head.to_string(), Some(tail.to_string())),
                None => (path.clone(), None),
            };
            if let Some(target) = self.aliases.get(&path) {
                path = target.clone();
            } else {
                let target = self.aliases.get(&head)?;
                path = match tail {
                    Some(tail) => format!("{target}{SEP}{tail}"),
                    None => target.clone(),
                };
            }
        }
        None
    }
}

/// Past the value starting at `i`, to just after its `,`, or to `end`.
fn skip_value(toks: &[Tok], mut i: usize, end: usize) -> usize {
    while i < end {
        match &toks[i] {
            Tok::Punct("{" | "(" | "[") => i = matching(toks, i),
            Tok::Punct(",") => return i + 1,
            _ => i += 1,
        }
    }
    end
}

/// A dotted binding path at `i` (`a.b["c"]`), and the index past it.
fn path_at(toks: &[Tok], mut i: usize) -> Option<(String, usize)> {
    let Some(Tok::Ident(first)) = toks.get(i) else {
        return None;
    };
    let mut path = first.clone();
    i += 1;
    loop {
        if is_punct(toks.get(i), ".")
            && let Some(Tok::Ident(part)) = toks.get(i + 1)
        {
            path = format!("{path}{SEP}{part}");
            i += 2;
        } else if is_punct(toks.get(i), "[")
            && let Some(Tok::Str(part)) = toks.get(i + 1)
            && is_punct(toks.get(i + 2), "]")
        {
            path = format!("{path}{SEP}{part}");
            i += 3;
        } else {
            return Some((path, i));
        }
    }
}

/// The imports object a wasm-bindgen module gives the wasm: its keys are import modules, each
/// with the names it provides. Read from the body of `function __wbg_get_imports()`: objects
/// bound by `const x = {...}`, built by `x.y = ...` assignments, and the object it returns.
pub fn provided_imports(module_js: &str) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let toks = tokenize(module_js);
    let body = (0..toks.len())
        .find(|&i| {
            is_ident(toks.get(i), "function")
                && is_ident(toks.get(i + 1), "__wbg_get_imports")
                && is_punct(toks.get(i + 2), "(")
        })
        .and_then(|i| {
            let past_args = matching(&toks, i + 2);
            is_punct(toks.get(past_args), "{").then_some(past_args)
        })
        .ok_or(
            "the module has no `function __wbg_get_imports()`, which wasm-bindgen's glue builds \
             the wasm's imports in: is it wasm-bindgen's `--target web` output?",
        )?;
    let end = matching(&toks, body);
    let mut objects = Objects::default();
    let mut returned = false;
    let mut i = body + 1;
    while i < end {
        let declares =
            matches!(&toks[i], Tok::Ident(w) if w == "const" || w == "let" || w == "var");
        if declares
            && let Some(Tok::Ident(name)) = toks.get(i + 1)
            && is_punct(toks.get(i + 2), "=")
        {
            if is_punct(toks.get(i + 3), "{") {
                i = objects.literal(&toks, i + 3, name);
            } else {
                if let Some(Tok::Ident(target)) = toks.get(i + 3) {
                    objects.aliases.insert(name.clone(), target.clone());
                }
                i += 3;
            }
        } else if is_ident(toks.get(i), "return") {
            if is_punct(toks.get(i + 1), "{") {
                i = objects.literal(&toks, i + 1, "<return>");
                returned = true;
            } else if let Some((path, past)) = path_at(&toks, i + 1) {
                objects.aliases.insert("<return>".into(), path);
                returned = true;
                i = past;
            } else {
                i += 1;
            }
        } else if let Some((path, past)) = path_at(&toks, i)
            && path.contains(SEP)
            && is_punct(toks.get(past), "=")
        {
            let (parent, key) = path.rsplit_once(SEP).unwrap_or_default();
            let parent = resolved_path(&objects, parent);
            objects.add_key(&parent, key);
            let child = format!("{parent}{SEP}{key}");
            if is_punct(toks.get(past + 1), "{") {
                i = objects.literal(&toks, past + 1, &child);
            } else {
                i = past + 1;
            }
        } else if matches!(&toks[i], Tok::Punct("(" | "[")) {
            i = matching(&toks, i);
        } else {
            i += 1;
        }
    }
    if !returned {
        return Err("`__wbg_get_imports` returns no object the checks can read".into());
    }
    let modules = objects
        .resolve("<return>")
        .ok_or("`__wbg_get_imports` returns an object the checks cannot follow")?;
    let mut out = BTreeMap::new();
    for module in modules {
        let names = objects
            .resolve(&format!("<return>{SEP}{module}"))
            .cloned()
            .unwrap_or_default();
        out.insert(module.clone(), names);
    }
    Ok(out)
}

/// `path` with its first segment's alias followed, so `imports.wbg.x = ...` after
/// `const imports = {}` lands on the object `imports` names.
fn resolved_path(objects: &Objects, path: &str) -> String {
    let (head, tail) = path.split_once(SEP).unwrap_or((path, ""));
    let mut head = head.to_string();
    for _ in 0..16 {
        match objects.aliases.get(&head) {
            Some(target) if !objects.keys.contains_key(&head) => head = target.clone(),
            _ => break,
        }
    }
    if tail.is_empty() {
        head
    } else {
        format!("{head}{SEP}{tail}")
    }
}

/// The names the module reads from the wasm's exports: `wasm.<name>` and `wasm["<name>"]`, where
/// `wasm` is the binding wasm-bindgen's glue keeps `instance.exports` in.
pub fn called_exports(module_js: &str) -> BTreeSet<String> {
    let toks = tokenize(module_js);
    let mut out = BTreeSet::new();
    for i in 0..toks.len() {
        if !is_ident(toks.get(i), "wasm")
            || is_punct(i.checked_sub(1).and_then(|p| toks.get(p)), ".")
        {
            continue;
        }
        if is_punct(toks.get(i + 1), ".")
            && let Some(Tok::Ident(name)) = toks.get(i + 2)
        {
            out.insert(name.clone());
        } else if is_punct(toks.get(i + 1), "[")
            && let Some(Tok::Str(name)) = toks.get(i + 2)
            && is_punct(toks.get(i + 3), "]")
        {
            out.insert(name.clone());
        }
    }
    out
}

/// The names a JavaScript module exports (`default` among them).
pub fn module_exports(module_js: &str) -> BTreeSet<String> {
    let toks = tokenize(module_js);
    let mut out = BTreeSet::new();
    for i in 0..toks.len() {
        if !is_ident(toks.get(i), "export") {
            continue;
        }
        let mut j = i + 1;
        if is_ident(toks.get(j), "default") {
            out.insert("default".into());
            continue;
        }
        if is_punct(toks.get(j), "{") {
            let end = matching(&toks, j);
            let mut k = j + 1;
            while k + 1 < end {
                let local = &toks[k];
                let (name, past) = if is_ident(toks.get(k + 1), "as") {
                    (toks.get(k + 2), k + 3)
                } else {
                    (Some(local), k + 1)
                };
                if let Some(Tok::Ident(name) | Tok::Str(name)) = name {
                    out.insert(name.clone());
                }
                k = past;
                if is_punct(toks.get(k), ",") {
                    k += 1;
                }
            }
            continue;
        }
        if is_ident(toks.get(j), "async") {
            j += 1;
        }
        if matches!(toks.get(j), Some(Tok::Ident(w)) if ["function", "class", "const", "let", "var"].contains(&w.as_str()))
        {
            j += 1;
            if is_punct(toks.get(j), "*") {
                j += 1;
            }
            if let Some(Tok::Ident(name)) = toks.get(j) {
                out.insert(name.clone());
            }
        }
    }
    out
}

/// One static `import` of a module script: where from, and the names it takes (`default` for
/// a default import; none for a namespace or bare import).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsImport {
    pub from: String,
    pub names: Vec<String>,
}

/// The static imports of a module script.
pub fn module_imports(js: &str) -> Vec<JsImport> {
    let toks = tokenize(js);
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let starts = is_ident(toks.get(i), "import")
            && !is_punct(i.checked_sub(1).and_then(|p| toks.get(p)), ".")
            && !is_punct(toks.get(i + 1), "(")
            && !is_punct(toks.get(i + 1), ".");
        if !starts {
            i += 1;
            continue;
        }
        let mut names = Vec::new();
        let mut j = i + 1;
        loop {
            match toks.get(j) {
                Some(Tok::Str(from)) => {
                    out.push(JsImport {
                        from: from.clone(),
                        names,
                    });
                    break;
                }
                Some(Tok::Ident(word)) if word == "from" => {}
                Some(Tok::Punct("*")) => j += 2,
                Some(Tok::Punct("{")) => {
                    let end = matching(&toks, j);
                    let mut k = j + 1;
                    while k + 1 < end {
                        if let Some(Tok::Ident(name) | Tok::Str(name)) = toks.get(k) {
                            names.push(name.clone());
                        }
                        k += if is_ident(toks.get(k + 1), "as") {
                            3
                        } else {
                            1
                        };
                        if is_punct(toks.get(k), ",") {
                            k += 1;
                        }
                    }
                    j = end - 1;
                }
                Some(Tok::Ident(_)) => names.push("default".into()),
                Some(Tok::Punct(",")) => {}
                _ => break,
            }
            j += 1;
        }
        i = j + 1;
    }
    out
}

/// Checks a wasm module against the wasm-bindgen module that loads it: every import of the
/// wasm is provided, every export the module calls exists. Every miss is listed.
pub fn check_glue(wasm: &[u8], module_js: &str) -> Result<GlueCheck, String> {
    let interface = wasm_interface(wasm).map_err(|err| format!("the wasm: {err}"))?;
    let provided = provided_imports(module_js)?;
    let called = called_exports(module_js);
    let mut problems = Vec::new();
    for import in &interface.imports {
        match provided.get(&import.module) {
            None => problems.push(format!(
                "the wasm imports {} {:?} from module {:?}, which the JS's imports object has no entry for (it has {:?})",
                import.kind.name(),
                import.name,
                import.module,
                provided.keys().collect::<Vec<_>>()
            )),
            Some(names) if !names.contains(&import.name) => problems.push(format!(
                "the wasm imports {} {:?} from {:?}, which the JS does not provide",
                import.kind.name(),
                import.name,
                import.module
            )),
            Some(_) => {}
        }
    }
    for name in &called {
        if !interface.exports.contains(name) {
            problems.push(format!(
                "the JS calls wasm.{name}, which the wasm does not export"
            ));
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    Ok(GlueCheck {
        imports: interface.imports.len(),
        exports_called: called.len(),
    })
}

/// What [`check_glue`] checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlueCheck {
    pub imports: usize,
    pub exports_called: usize,
}

/// What [`check_site`] checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteCheck {
    pub module: String,
    pub wasm: String,
    pub glue: GlueCheck,
    pub page_imports: usize,
    pub snippets: usize,
    /// What does not fail the check: a page that names packages and pins none (IO-24).
    pub warnings: Vec<String>,
}

impl SiteCheck {
    pub fn line(&self) -> String {
        format!(
            "web smoke ok (no browser): {} provides all {} imports of {}, which exports all {} \
             names {} calls; the page's {} import(s) and {} snippet module(s) are in the folder. \
             Nothing was played: run the smoke with a Chromium for that",
            self.module,
            self.glue.imports,
            self.wasm,
            self.glue.exports_called,
            self.module,
            self.page_imports,
            self.snippets
        )
    }
}

/// The `<script type="module">` bodies of a page.
fn module_scripts(page: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = page;
    while let Some(open) = rest.find("<script") {
        let Some(tag_end) = rest[open..].find('>').map(|e| open + e + 1) else {
            break;
        };
        let tag = &rest[open..tag_end];
        let Some(close) = rest[tag_end..].find("</script>").map(|c| tag_end + c) else {
            break;
        };
        if tag.contains("type=\"module\"") || tag.contains("type='module'") {
            out.push(&rest[tag_end..close]);
        }
        rest = &rest[close..];
        rest = &rest["</script>".len()..];
    }
    out
}

/// A relative module specifier (`./x.js`, `x.js`, `./a/b.js`) under `base`, or why not.
fn local_file(base: &Path, spec: &str, root: &Path) -> Result<PathBuf, String> {
    if spec.contains("://") || spec.starts_with('/') || spec.starts_with("data:") {
        return Err(format!(
            "{spec:?} is not a file in the folder: a web build loads nothing from outside it"
        ));
    }
    let mut path = base.to_path_buf();
    for part in Path::new(spec).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(part) => path.push(part),
            Component::ParentDir => {
                if !path.pop() || !path.starts_with(root) {
                    return Err(format!("{spec:?} leaves the folder"));
                }
            }
            _ => return Err(format!("{spec:?} is not a relative path")),
        }
    }
    Ok(path)
}

/// Checks the web build in `dir` without a browser: the page's module script imports a module
/// in the folder that exports what the page imports, that module's own imports (wasm-bindgen's
/// snippets) are in the folder, and its wasm (the `.wasm` the module names) matches it by
/// [`check_glue`]. The page's package pins are checked as [`check_page`] checks them (IO-24).
pub fn check_site(dir: &Path) -> Result<SiteCheck, String> {
    let read =
        |path: &Path| fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()));
    let page = read(&dir.join("index.html"))?;
    let scripts = module_scripts(&page);
    if scripts.is_empty() {
        return Err("index.html has no <script type=\"module\">".into());
    }
    let mut problems = Vec::new();
    let mut module = None;
    let mut page_imports = 0;
    for script in scripts {
        for import in module_imports(script) {
            page_imports += 1;
            let path = match local_file(dir, &import.from, dir) {
                Ok(path) => path,
                Err(err) => {
                    problems.push(format!("index.html imports {err}"));
                    continue;
                }
            };
            let Ok(js) = fs::read_to_string(&path) else {
                problems.push(format!(
                    "index.html imports {:?}, which is not in {}",
                    import.from,
                    dir.display()
                ));
                continue;
            };
            let exports = module_exports(&js);
            for name in &import.names {
                if !exports.contains(name) {
                    problems.push(format!(
                        "index.html imports {} from {:?}, which does not export it",
                        if name == "default" {
                            "the default export".to_string()
                        } else {
                            format!("{name:?}")
                        },
                        import.from
                    ));
                }
            }
            if js.contains("__wbg_get_imports") && module.is_none() {
                module = Some((import.from.clone(), path, js));
            }
        }
    }
    let Some((name, path, js)) = module else {
        problems.push(
            "index.html imports no wasm-bindgen module (one holding `__wbg_get_imports`)".into(),
        );
        return Err(problems.join("\n"));
    };
    let base = path.parent().unwrap_or(dir).to_path_buf();
    let snippets = check_snippets(&name, &js, &base, dir, &mut problems);
    let wasm_name = match glue_wasm_name(&name, &js) {
        Ok(wasm_name) => wasm_name,
        Err(err) => {
            problems.push(err);
            return Err(problems.join("\n"));
        }
    };
    let wasm_path = local_file(&base, &wasm_name, dir)?;
    let wasm = fs::read(&wasm_path).map_err(|err| format!("{}: {err}", wasm_path.display()))?;
    let (tags, _) = page_parts(&page);
    let warnings = check_content_pins("index.html", &tags, dir, &mut problems);
    match check_glue(&wasm, &js) {
        Ok(glue) if problems.is_empty() => Ok(SiteCheck {
            module: name,
            wasm: wasm_name,
            glue,
            page_imports,
            snippets,
            warnings,
        }),
        Ok(_) => Err(problems.join("\n")),
        Err(err) => {
            problems.push(err);
            Err(problems.join("\n"))
        }
    }
}

/// Checks that every static import of the wasm-bindgen module `name` (its snippets) is a file
/// under `root`, resolved from `base`; returns how many there are.
fn check_snippets(
    name: &str,
    js: &str,
    base: &Path,
    root: &Path,
    problems: &mut Vec<String>,
) -> usize {
    let mut snippets = 0;
    for import in module_imports(js) {
        snippets += 1;
        match local_file(base, &import.from, root) {
            Ok(file) if file.is_file() => {}
            Ok(_) => problems.push(format!(
                "{name} imports {:?}, which is not in the folder",
                import.from
            )),
            Err(err) => problems.push(format!("{name} imports {err}")),
        }
    }
    snippets
}

/// The one `.wasm` file a wasm-bindgen module names as its default.
fn glue_wasm_name(name: &str, js: &str) -> Result<String, String> {
    let wasm_names: BTreeSet<String> = tokenize(js)
        .into_iter()
        .filter_map(|tok| match tok {
            Tok::Str(s) if s.ends_with(".wasm") => Some(s),
            _ => None,
        })
        .collect();
    match wasm_names.len() {
        1 => Ok(wasm_names.into_iter().next().unwrap_or_default()),
        0 => Err(format!("{name} names no .wasm file to load")),
        _ => Err(format!(
            "{name} names more than one .wasm file ({wasm_names:?}); the check cannot tell which it loads"
        )),
    }
}

/// One `<script>` of a page: whether it is a module, its `src`, and its inline body.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Script {
    module: bool,
    src: Option<String>,
    body: String,
}

/// One HTML start tag: its lower-case name and its attributes (names lower-case).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tag {
    name: String,
    attrs: BTreeMap<String, String>,
}

impl Tag {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }
}

/// Parses the attributes of a start tag's text after its name (`a="x" b='y' c=z d`).
fn tag_attrs(text: &str) -> BTreeMap<String, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut attrs = BTreeMap::new();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == '/') {
            i += 1;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() && !"=/>".contains(chars[i]) {
            i += 1;
        }
        let name: String = chars[start..i].iter().collect::<String>().to_lowercase();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if chars.get(i) == Some(&'=') {
            i += 1;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            match chars.get(i) {
                Some(&q) if q == '"' || q == '\'' => {
                    i += 1;
                    while i < chars.len() && chars[i] != q {
                        value.push(chars[i]);
                        i += 1;
                    }
                    i += 1;
                }
                _ => {
                    while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '>' {
                        value.push(chars[i]);
                        i += 1;
                    }
                }
            }
        }
        if name.is_empty() {
            i += 1;
        } else {
            attrs.insert(name, value.replace("&amp;", "&"));
        }
    }
    attrs
}

/// A page's start tags and its scripts, in order, skipping comments. A script's body is not
/// read for tags.
fn page_parts(page: &str) -> (Vec<Tag>, Vec<Script>) {
    let mut tags = Vec::new();
    let mut scripts = Vec::new();
    let mut rest = page;
    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |end| &rest[end + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else {
            break;
        };
        let inner = &rest[1..end];
        rest = &rest[end + 1..];
        let name_len = inner
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(inner.len());
        let name = inner[..name_len].to_lowercase();
        if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let tag = Tag {
            name,
            attrs: tag_attrs(&inner[name_len..]),
        };
        if tag.name == "script" {
            let close = rest.find("</script").unwrap_or(rest.len());
            scripts.push(Script {
                module: tag.attr("type") == Some("module"),
                src: tag.attr("src").map(str::to_string),
                body: rest[..close].to_string(),
            });
            rest = &rest[close..];
        }
        tags.push(tag);
    }
    (tags, scripts)
}

/// A local file a page or script names: `None` for a URL elsewhere (`https:`, `//host`, `data:`,
/// `blob:`, `#…`, `mailto:`, `javascript:`) or an empty one. Its query and fragment are dropped,
/// and a leading `/` is taken as the page's folder, the site's root.
fn local_ref(spec: &str) -> Option<String> {
    let spec = spec.trim();
    let lower = spec.to_ascii_lowercase();
    if spec.is_empty()
        || spec.starts_with('#')
        || spec.starts_with("//")
        || lower.contains("://")
        || ["data:", "blob:", "mailto:", "javascript:", "about:"]
            .iter()
            .any(|scheme| lower.starts_with(scheme))
    {
        return None;
    }
    let path = spec.split(['?', '#']).next().unwrap_or_default();
    let path = path.trim_start_matches('/');
    (!path.is_empty()).then(|| path.to_string())
}

/// The bindings one `import` declaration (or `await import(...)`) makes in a script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Bindings {
    from: String,
    /// `import x from`: the local name of the default export.
    default: Option<String>,
    /// `import * as ns from`, or `const ns = await import(...)`.
    namespace: Option<String>,
    /// `{ imported as local }` pairs, from a static import or a destructured dynamic one.
    named: Vec<(String, String)>,
    dynamic: bool,
}

/// The `{ a, b as c }` list of names between `open` and its closing brace: `(a, a), (b, c)`.
/// `as_word` is `as` for an import and `:` for a destructuring pattern.
fn name_list(toks: &[Tok], open: usize, as_word: &str) -> (Vec<(String, String)>, usize) {
    let end = matching(toks, open);
    let mut names = Vec::new();
    let mut k = open + 1;
    while k + 1 < end {
        let renamed = if as_word == ":" {
            is_punct(toks.get(k + 1), ":")
        } else {
            is_ident(toks.get(k + 1), as_word)
        };
        if let Some(Tok::Ident(name) | Tok::Str(name)) = toks.get(k) {
            let local = match (renamed, toks.get(k + 2)) {
                (true, Some(Tok::Ident(local))) => local.clone(),
                _ => name.clone(),
            };
            names.push((name.clone(), local));
        }
        k += if renamed { 3 } else { 1 };
        // Skip a default value in a pattern, up to the next comma.
        while k + 1 < end && !is_punct(toks.get(k), ",") {
            k += 1;
        }
        k += 1;
    }
    (names, end)
}

/// The import bindings of a script: static imports and `await import("…")` with a literal.
fn import_bindings(toks: &[Tok]) -> Vec<Bindings> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if !is_ident(toks.get(i), "import")
            || is_punct(i.checked_sub(1).and_then(|p| toks.get(p)), ".")
            || is_punct(toks.get(i + 1), ".")
        {
            i += 1;
            continue;
        }
        if is_punct(toks.get(i + 1), "(") {
            if let Some(Tok::Str(from)) = toks.get(i + 2) {
                let mut binding = Bindings {
                    from: from.clone(),
                    dynamic: true,
                    ..Bindings::default()
                };
                // `<pattern> = await import(` before it.
                let mut j = i;
                if j >= 1 && is_ident(toks.get(j - 1), "await") {
                    j -= 1;
                }
                if j >= 2 && is_punct(toks.get(j - 1), "=") {
                    match toks.get(j - 2) {
                        Some(Tok::Ident(local)) => binding.namespace = Some(local.clone()),
                        Some(Tok::Punct("}")) => {
                            let mut open = j - 2;
                            while open > 0 && !is_punct(toks.get(open), "{") {
                                open -= 1;
                            }
                            binding.named = name_list(toks, open, ":").0;
                        }
                        _ => {}
                    }
                }
                out.push(binding);
            }
            i += 2;
            continue;
        }
        let mut binding = Bindings::default();
        let mut j = i + 1;
        loop {
            match toks.get(j) {
                Some(Tok::Str(from)) => {
                    binding.from = from.clone();
                    out.push(binding);
                    break;
                }
                Some(Tok::Ident(word)) if word == "from" => {}
                Some(Tok::Punct("*")) => {
                    if let Some(Tok::Ident(local)) = toks.get(j + 2) {
                        binding.namespace = Some(local.clone());
                    }
                    j += 2;
                }
                Some(Tok::Punct("{")) => {
                    let (names, end) = name_list(toks, j, "as");
                    binding.named = names;
                    j = end - 1;
                }
                Some(Tok::Ident(local)) => binding.default = Some(local.clone()),
                Some(Tok::Punct(",")) => {}
                _ => break,
            }
            j += 1;
        }
        i = j + 1;
    }
    out
}

/// The names read off `object` in a script: `object.name` and `object["name"]`, where `object`
/// is not itself a property (`x.object`).
fn names_read_off(toks: &[Tok], object: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for i in 0..toks.len() {
        if !is_ident(toks.get(i), object)
            || is_punct(i.checked_sub(1).and_then(|p| toks.get(p)), ".")
        {
            continue;
        }
        let dot = is_punct(toks.get(i + 1), ".") || is_punct(toks.get(i + 1), "?.");
        if dot && let Some(Tok::Ident(name)) = toks.get(i + 2) {
            out.insert(name.clone());
        } else if is_punct(toks.get(i + 1), "[")
            && let Some(Tok::Str(name)) = toks.get(i + 2)
            && is_punct(toks.get(i + 3), "]")
        {
            out.insert(name.clone());
        }
    }
    out
}

/// The names a script binds to what a wasm-bindgen init function returns, the wasm's exports:
/// `x = init(…)`, `x = await init(…)`, and the same through a namespace (`ns.default(…)`,
/// `ns.initSync(…)`), where `inits` are the init functions' local names and `spaces` the
/// namespaces of the module.
fn export_bindings(
    toks: &[Tok],
    inits: &BTreeSet<String>,
    spaces: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for i in 0..toks.len() {
        let Some(Tok::Ident(local)) = toks.get(i) else {
            continue;
        };
        if !is_punct(toks.get(i + 1), "=") {
            continue;
        }
        let mut j = i + 2;
        if is_ident(toks.get(j), "await") {
            j += 1;
        }
        let called = match toks.get(j) {
            Some(Tok::Ident(f)) if inits.contains(f) => j + 1,
            Some(Tok::Ident(ns))
                if spaces.contains(ns)
                    && is_punct(toks.get(j + 1), ".")
                    && (is_ident(toks.get(j + 2), "default")
                        || is_ident(toks.get(j + 2), "initSync")) =>
            {
                j + 3
            }
            _ => continue,
        };
        if is_punct(toks.get(called), "(") {
            out.insert(local.clone());
        }
    }
    out
}

/// The literal URLs a script loads: `fetch("…")` (against the page), `new URL("…",
/// import.meta.url)` (against the script), and every string literal ending in `.wasm` (the
/// wasm handed to init; against the page unless it is in a `new URL`).
fn script_loads(toks: &[Tok]) -> (Vec<String>, Vec<String>) {
    let mut page = Vec::new();
    let mut script = Vec::new();
    let mut in_url = BTreeSet::new();
    for i in 0..toks.len() {
        if is_ident(toks.get(i), "new")
            && is_ident(toks.get(i + 1), "URL")
            && is_punct(toks.get(i + 2), "(")
            && let Some(Tok::Str(spec)) = toks.get(i + 3)
        {
            in_url.insert(i + 3);
            let meta = is_punct(toks.get(i + 4), ",")
                && is_ident(toks.get(i + 5), "import")
                && is_punct(toks.get(i + 6), ".")
                && is_ident(toks.get(i + 7), "meta");
            if meta {
                script.push(spec.clone());
            } else {
                page.push(spec.clone());
            }
        }
        if is_ident(toks.get(i), "fetch")
            && is_punct(toks.get(i + 1), "(")
            && let Some(Tok::Str(spec)) = toks.get(i + 2)
        {
            in_url.insert(i + 2);
            page.push(spec.clone());
        }
    }
    for (i, tok) in toks.iter().enumerate() {
        if let Tok::Str(spec) = tok
            && !in_url.contains(&i)
            && spec
                .split(['?', '#'])
                .next()
                .is_some_and(|s| s.ends_with(".wasm"))
        {
            page.push(spec.clone());
        }
    }
    (page, script)
}

/// What [`check_page`] checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageCheck {
    /// The wasm-bindgen module the page loads, as a path on disk.
    pub module: PathBuf,
    /// The wasm (or wasms) checked against the module.
    pub wasm: Vec<PathBuf>,
    pub glue: GlueCheck,
    /// Module scripts read (inline and `src`).
    pub scripts: usize,
    /// Imports (static and dynamic) the scripts make.
    pub imports: usize,
    /// Local files the page and its scripts name, each found.
    pub files: usize,
    /// Names the scripts read off a module namespace or import from a module.
    pub module_names: usize,
    /// Names the scripts read off the wasm's exports (what init returns).
    pub export_names: usize,
    /// What does not fail the check: a page that names packages and pins none (IO-24).
    pub warnings: Vec<String>,
}

impl PageCheck {
    pub fn line(&self, page: &Path) -> String {
        format!(
            "web page ok: {} ({} module script(s), {} import(s), {} file(s)) loads {} and {}; \
             every name it takes from a module ({}) is exported and every name it reads off the \
             wasm's exports ({}) is one; {} provides all {} imports of the wasm",
            page.display(),
            self.scripts,
            self.imports,
            self.files,
            self.module.display(),
            self.wasm
                .iter()
                .map(|w| w.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
            self.module_names,
            self.export_names,
            self.module.display(),
            self.glue.imports,
        )
    }
}

/// The `<meta name>` under which a page pins its packages (IO-24).
const CONTENT_DIGESTS_META: &str = crate::web::CONTENT_DIGESTS_META;

/// Checks a page's package pins (IO-24), each package URL resolved from `root`: when the page
/// carries an `euc-content-digests` meta, it must read (each entry a URL and 64 lowercase hex
/// digits, no URL given two digests), pin every package the page names (`euc-content` and each
/// `euc-content-variants` entry), and each digest must be that of the file in the folder; every
/// miss goes to `problems`. A page that names packages without the meta passes with the warning
/// returned: pinning a hand-written page is the game's choice.
fn check_content_pins(
    page_name: &str,
    tags: &[Tag],
    root: &Path,
    problems: &mut Vec<String>,
) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    let mut meta = None;
    for tag in tags.iter().filter(|tag| tag.name == "meta") {
        let content = tag.attr("content").unwrap_or_default();
        let urls: Vec<&str> = match tag.attr("name") {
            Some("euc-content") => content.split_whitespace().take(1).collect(),
            Some("euc-content-variants") => content
                .split(';')
                .filter_map(|entry| entry.split_whitespace().next())
                .collect(),
            Some(name) if name == CONTENT_DIGESTS_META => {
                meta = Some(content.to_string());
                Vec::new()
            }
            _ => Vec::new(),
        };
        for url in urls {
            if !named.iter().any(|n| n == url) {
                named.push(url.to_string());
            }
        }
    }
    let Some(meta) = meta else {
        if named.is_empty() {
            return Vec::new();
        }
        return vec![format!(
            "{page_name} names its content packages ({}) but pins none: without a \
             {CONTENT_DIGESTS_META} meta the client loads them unpinned (copy the meta `xtask web` \
             writes; docs/guide/web.md)",
            named.join(", ")
        )];
    };
    let mut pins: BTreeMap<String, euc_io::package::PackageDigest> = BTreeMap::new();
    for entry in meta.split(';') {
        let words: Vec<&str> = entry.split_whitespace().collect();
        match words[..] {
            [] => {}
            [url, hex] => match euc_io::package::PackageDigest::from_hex(hex) {
                Ok(digest) => {
                    if let Some(before) = pins.insert(url.to_string(), digest)
                        && before != digest
                    {
                        problems.push(format!(
                            "{page_name}'s {CONTENT_DIGESTS_META} meta pins {url} twice, to {before} and to {digest}"
                        ));
                    }
                }
                Err(_) => problems.push(format!(
                    "{page_name}'s {CONTENT_DIGESTS_META} meta gives {url} the digest {hex:?}, not 64 lowercase hex digits"
                )),
            },
            _ => problems.push(format!(
                "{page_name}'s {CONTENT_DIGESTS_META} meta has the entry {:?}, not a package URL and its digest",
                entry.trim()
            )),
        }
    }
    for url in &named {
        let Some(pin) = pins.get(url) else {
            problems.push(format!(
                "{page_name}'s {CONTENT_DIGESTS_META} meta does not pin {url}, which the page names"
            ));
            continue;
        };
        let Some(path) = local_ref(url).and_then(|rel| local_file(root, &rel, root).ok()) else {
            continue;
        };
        if !path.is_file() {
            // The missing file is a miss of its own.
            continue;
        }
        match euc_io::PackageReader::open(&path, euc_io::VerifyMode::Never)
            .and_then(|reader| Ok((reader.digest()?, reader.header().build_id)))
        {
            Ok((found, _)) if found == *pin => {}
            Ok((found, build)) => problems.push(format!(
                "{page_name} pins {url} to {pin}, but {} has digest {found} (build {build:032x})",
                path.display()
            )),
            Err(err) => problems.push(format!(
                "{page_name} pins {url}, but {} cannot be pinned: {err}",
                path.display()
            )),
        }
    }
    Vec::new()
}

/// Checks a game's own page (`--page`, VER-57) without a browser, every path read from the
/// page's folder as the site's root (a leading `/` included):
///
/// - every local file the page names (`src` and `href` of every tag but `<a>`, and the
///   `euc-content` and `euc-content-variants` metas), and every file its module scripts load by
///   a literal (`import`, `import("…")`, `fetch("…")`, `new URL("…", import.meta.url)` and any
///   `.wasm` literal) is there;
/// - every name a script imports from a module, destructures from `await import(…)` or reads
///   off a module namespace (`ns.name`) is one that module exports;
/// - exactly one wasm-bindgen module (one holding `__wbg_get_imports`) is imported, its own
///   snippet imports are there, and its wasm (the `.wasm` the page hands init, or the module's
///   default) matches it by [`check_glue`];
/// - every name a script reads off what init returns (`const w = await init(); w.name`) is one
///   that wasm exports;
/// - when the page pins its packages (`euc-content-digests`, IO-24), every package it names is
///   pinned and each pin is the digest of the file in the folder; a page that names packages
///   without pinning them gets a warning ([`PageCheck::warnings`]), not a miss.
///
/// Every miss is listed.
pub fn check_page(page_path: &Path) -> Result<PageCheck, String> {
    let read =
        |path: &Path| fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()));
    let html = read(page_path)?;
    let root = page_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let page_name = page_path.file_name().map_or_else(
        || page_path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let (tags, scripts) = page_parts(&html);
    let mut problems = Vec::new();
    let mut files = BTreeSet::new();
    let mut need =
        |base: &Path, spec: &str, by: &str, problems: &mut Vec<String>| -> Option<PathBuf> {
            let rel = local_ref(spec)?;
            match local_file(base, &rel, &root) {
                Ok(path) if path.is_file() => {
                    files.insert(path.clone());
                    Some(path)
                }
                Ok(path) => {
                    problems.push(format!(
                        "{by} names {spec:?}, which is not there ({})",
                        path.display()
                    ));
                    None
                }
                Err(err) => {
                    problems.push(format!("{by} names {err}"));
                    None
                }
            }
        };
    for tag in &tags {
        if tag.name != "a" {
            for attr in ["src", "href"] {
                if let Some(spec) = tag.attr(attr) {
                    need(
                        &root,
                        spec,
                        &format!("{page_name}'s <{}>", tag.name),
                        &mut problems,
                    );
                }
            }
        }
        if tag.name == "meta" {
            let content = tag.attr("content").unwrap_or_default();
            match tag.attr("name") {
                Some("euc-content") => {
                    need(
                        &root,
                        content,
                        &format!("{page_name}'s euc-content meta"),
                        &mut problems,
                    );
                }
                Some("euc-content-variants") => {
                    for entry in content.split(';') {
                        if let Some(url) = entry.split_whitespace().next() {
                            need(
                                &root,
                                url,
                                &format!("{page_name}'s euc-content-variants meta"),
                                &mut problems,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let warnings = check_content_pins(&page_name, &tags, &root, &mut problems);
    // Every module script, with the folder its own relative imports resolve from.
    let mut sources = Vec::new();
    for script in scripts.iter().filter(|s| s.module) {
        match &script.src {
            Some(src) => {
                let Some(path) = local_ref(src).and_then(|rel| local_file(&root, &rel, &root).ok())
                else {
                    continue;
                };
                if let Ok(body) = fs::read_to_string(&path) {
                    let base = path.parent().unwrap_or(&root).to_path_buf();
                    sources.push((path.display().to_string(), base, body));
                }
            }
            None => sources.push((
                format!("{page_name}'s module script"),
                root.clone(),
                script.body.clone(),
            )),
        }
    }
    if sources.is_empty() {
        problems.push(format!(
            "{page_name} has no <script type=\"module\"> to check"
        ));
        return Err(problems.join("\n"));
    }
    let mut glue: Option<(PathBuf, String)> = None;
    let mut wasm_loads = Vec::new();
    let mut wasm_reads: Vec<(String, String, String)> = Vec::new();
    let (mut imports, mut module_names, mut export_names) = (0, 0, 0);
    for (by, base, body) in &sources {
        let toks = tokenize(body);
        let mut inits = BTreeSet::new();
        let mut spaces = BTreeSet::new();
        for binding in import_bindings(&toks) {
            imports += 1;
            let Some(path) = need(base, &binding.from, by, &mut problems) else {
                continue;
            };
            let Ok(js) = fs::read_to_string(&path) else {
                continue;
            };
            let exports = module_exports(&js);
            let mut taken: Vec<String> =
                binding.named.iter().map(|(name, _)| name.clone()).collect();
            if binding.default.is_some() {
                taken.push("default".into());
            }
            if let Some(ns) = &binding.namespace {
                taken.extend(names_read_off(&toks, ns));
            }
            for name in &taken {
                module_names += 1;
                if !exports.contains(name) {
                    problems.push(format!(
                        "{by} takes {} from {:?}, which does not export it",
                        if name == "default" {
                            "the default export".to_string()
                        } else {
                            format!("{name:?}")
                        },
                        binding.from
                    ));
                }
            }
            if !js.contains("__wbg_get_imports") {
                continue;
            }
            inits.extend(binding.default.iter().cloned());
            inits.extend(
                binding
                    .named
                    .iter()
                    .filter(|(name, _)| name == "default" || name == "initSync")
                    .map(|(_, local)| local.clone()),
            );
            spaces.extend(binding.namespace.iter().cloned());
            match &glue {
                Some((first, _)) if *first != path => problems.push(format!(
                    "{by} imports a second wasm-bindgen module, {}, beside {}; the check takes one",
                    path.display(),
                    first.display()
                )),
                Some(_) => {}
                None => glue = Some((path, js)),
            }
        }
        let (page_loads, script_loads) = script_loads(&toks);
        for spec in &page_loads {
            if let Some(path) = need(&root, spec, by, &mut problems)
                && path.extension().is_some_and(|e| e == "wasm")
            {
                wasm_loads.push(path);
            }
        }
        for spec in &script_loads {
            if let Some(path) = need(base, spec, by, &mut problems)
                && path.extension().is_some_and(|e| e == "wasm")
            {
                wasm_loads.push(path);
            }
        }
        for local in export_bindings(&toks, &inits, &spaces) {
            for name in names_read_off(&toks, &local) {
                export_names += 1;
                wasm_reads.push((by.clone(), local.clone(), name));
            }
        }
    }
    let Some((module, js)) = glue else {
        problems.push(format!(
            "{page_name} imports no wasm-bindgen module (one holding `__wbg_get_imports`)"
        ));
        return Err(problems.join("\n"));
    };
    let module_name = module.display().to_string();
    let base = module.parent().unwrap_or(&root).to_path_buf();
    check_snippets(&module_name, &js, &base, &root, &mut problems);
    wasm_loads.sort();
    wasm_loads.dedup();
    if wasm_loads.is_empty() {
        match glue_wasm_name(&module_name, &js).and_then(|name| local_file(&base, &name, &root)) {
            Ok(path) => wasm_loads.push(path),
            Err(err) => problems.push(err),
        }
    }
    let mut glue_check = None;
    for wasm_path in &wasm_loads {
        let bytes = match fs::read(wasm_path) {
            Ok(bytes) => bytes,
            Err(err) => {
                problems.push(format!("{}: {err}", wasm_path.display()));
                continue;
            }
        };
        match check_glue(&bytes, &js) {
            Ok(check) => glue_check = Some(check),
            Err(err) => problems.push(format!(
                "{} against {}: {err}",
                wasm_path.display(),
                module.display()
            )),
        }
        if let Ok(interface) = wasm_interface(&bytes) {
            for (by, local, name) in &wasm_reads {
                if !interface.exports.contains(name) {
                    problems.push(format!(
                        "{by} reads {local}.{name} off the wasm's exports, which {} does not export",
                        wasm_path.display()
                    ));
                }
            }
        }
    }
    match glue_check {
        Some(glue) if problems.is_empty() => Ok(PageCheck {
            module,
            wasm: wasm_loads,
            glue,
            scripts: sources.len(),
            imports,
            files: files.len(),
            module_names,
            export_names,
            warnings,
        }),
        _ => Err(problems.join("\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leb(mut n: u32, out: &mut Vec<u8>) {
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    fn name(text: &str, out: &mut Vec<u8>) {
        leb(text.len() as u32, out);
        out.extend_from_slice(text.as_bytes());
    }

    fn section(id: u8, body: &[u8], out: &mut Vec<u8>) {
        out.push(id);
        leb(body.len() as u32, out);
        out.extend_from_slice(body);
    }

    /// A wasm module by hand: one function type, the imported functions, a memory and an
    /// externref table imported too, and the exported names (each a function or the memory).
    fn module(imports: &[(&str, &str)], exports: &[&str]) -> Vec<u8> {
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        // type section: one `() -> ()`.
        section(1, &[1, 0x60, 0, 0], &mut out);
        let mut body = Vec::new();
        leb(imports.len() as u32 + 1, &mut body);
        for (module, field) in imports {
            name(module, &mut body);
            name(field, &mut body);
            body.extend_from_slice(&[0, 0]);
        }
        name("env", &mut body);
        name("table", &mut body);
        body.extend_from_slice(&[1, 0x6f, 1, 2, 10]);
        section(2, &body, &mut out);
        // A memory of its own, with a max, then a custom section the reader must skip.
        section(5, &[1, 1, 17, 100], &mut out);
        let mut custom = Vec::new();
        name("producers", &mut custom);
        custom.extend_from_slice(&[0xff; 9]);
        section(0, &custom, &mut out);
        let mut body = Vec::new();
        leb(exports.len() as u32, &mut body);
        for export in exports {
            name(export, &mut body);
            if *export == "memory" {
                body.extend_from_slice(&[2, 0]);
            } else {
                body.extend_from_slice(&[0, 0]);
            }
        }
        section(7, &body, &mut out);
        out
    }

    /// A module as wasm-bindgen 0.2.130 writes it: the imports in `import0`, returned under the
    /// wasm's import module, and the exports read through `wasm`.
    const GLUE: &str = r#"
let wasm;
const re = /[{}"']\/x/g;
export class Thing {
    free() { wasm.__wbg_thing_free(this.__wbg_ptr, 0); }
}
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg_log_1: function(arg0) {
            console.log(`${arg0} {`);
        },
        __wbindgen_init_externref_table() {
            const table = wasm.__wbindgen_externrefs;
            table.set(0, undefined);
        },
    };
    import0["__wbg_cast_2"] = (a) => a / 2;
    return {
        __proto__: null,
        "./game_bg.js": import0,
        env: { table: new WebAssembly.Table({ initial: 2, element: "externref" }) },
    };
}
function __wbg_finalize_init(instance) {
    wasm = instance.exports;
    wasm["__wbindgen_start"]();
    return wasm;
}
async function __wbg_init(module_or_path) {
    module_or_path = new URL('game_bg.wasm', import.meta.url);
}
export { __wbg_init as default };
"#;

    const IMPORTS: [(&str, &str); 3] = [
        ("./game_bg.js", "__wbg_log_1"),
        ("./game_bg.js", "__wbindgen_init_externref_table"),
        ("./game_bg.js", "__wbg_cast_2"),
    ];
    const EXPORTS: [&str; 4] = [
        "memory",
        "__wbg_thing_free",
        "__wbindgen_externrefs",
        "__wbindgen_start",
    ];

    #[test]
    fn the_wasm_reader_lists_imports_and_exports() {
        let wasm = module(&IMPORTS, &EXPORTS);
        let interface = wasm_interface(&wasm).unwrap();
        assert_eq!(interface.imports.len(), 4);
        assert_eq!(interface.imports[3].kind, WasmKind::Table);
        assert_eq!(interface.imports[0].name, "__wbg_log_1");
        assert_eq!(
            interface.exports,
            EXPORTS.iter().map(|e| e.to_string()).collect()
        );
        assert!(wasm_interface(b"\0asm\x02\0\0\0").is_err());
        assert!(wasm_interface(&wasm[..wasm.len() - 3]).is_err());
    }

    #[test]
    fn the_glue_provides_every_import_and_calls_only_exports() {
        let provided = provided_imports(GLUE).unwrap();
        assert_eq!(
            provided["./game_bg.js"],
            [
                "__proto__",
                "__wbg_cast_2",
                "__wbg_log_1",
                "__wbindgen_init_externref_table"
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        );
        assert!(provided["env"].contains("table"));
        assert_eq!(
            called_exports(GLUE),
            [
                "__wbg_thing_free",
                "__wbindgen_externrefs",
                "__wbindgen_start"
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        );
        let check = check_glue(&module(&IMPORTS, &EXPORTS), GLUE).unwrap();
        assert_eq!(
            check,
            GlueCheck {
                imports: 4,
                exports_called: 3
            }
        );
    }

    #[test]
    fn a_missing_import_fails_and_names_it() {
        let mut imports = IMPORTS.to_vec();
        imports.push(("./game_bg.js", "__wbg_gone_3"));
        let err = check_glue(&module(&imports, &EXPORTS), GLUE).unwrap_err();
        assert_eq!(
            err,
            "the wasm imports function \"__wbg_gone_3\" from \"./game_bg.js\", which the JS does not provide"
        );
        let err = check_glue(&module(&[("wbg", "__wbg_log_1")], &EXPORTS), GLUE).unwrap_err();
        assert!(
            err.contains("from module \"wbg\", which the JS's imports object has no entry for"),
            "{err}"
        );
    }

    #[test]
    fn a_missing_export_fails_and_names_it() {
        let err = check_glue(&module(&IMPORTS, &EXPORTS[..3]), GLUE).unwrap_err();
        assert_eq!(
            err,
            "the JS calls wasm.__wbindgen_start, which the wasm does not export"
        );
    }

    #[test]
    fn the_older_imports_shape_is_read_too() {
        let glue = r#"
function __wbg_get_imports() {
    const imports = {};
    imports.wbg = {};
    imports.wbg.__wbg_log_1 = function(arg0) { console.log(arg0); };
    imports['wbg'].__wbindgen_throw = function(a, b) { throw new Error(a); };
    return imports;
}
"#;
        let provided = provided_imports(glue).unwrap();
        assert_eq!(provided.len(), 1);
        assert_eq!(provided["wbg"].len(), 2, "{provided:?}");
        assert!(provided_imports("function other() { return {}; }")
            .unwrap_err()
            .contains("__wbg_get_imports"));
    }

    #[test]
    fn the_page_and_module_imports_and_exports_are_read() {
        assert_eq!(
            module_exports(GLUE),
            ["Thing", "default"].iter().map(|s| s.to_string()).collect()
        );
        let page = "import init, { start as go } from \"./game.js\";\nimport * as ns from './x.js';\nimport './y.js';\nconst m = import.meta.url; import('./lazy.js');";
        assert_eq!(
            module_imports(page),
            vec![
                JsImport {
                    from: "./game.js".into(),
                    names: vec!["default".into(), "start".into()]
                },
                JsImport {
                    from: "./x.js".into(),
                    names: vec![]
                },
                JsImport {
                    from: "./y.js".into(),
                    names: vec![]
                },
            ]
        );
    }

    fn site(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc-web-static-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_site_is_checked_from_its_page() {
        let dir = site("ok");
        let page = crate::web::page("A game");
        fs::write(dir.join("index.html"), &page).unwrap();
        fs::write(dir.join("game.js"), GLUE).unwrap();
        fs::write(dir.join("game_bg.wasm"), module(&IMPORTS, &EXPORTS)).unwrap();
        let check = check_site(&dir).unwrap();
        assert_eq!(check.module, "./game.js");
        assert_eq!(check.wasm, "game_bg.wasm");
        assert_eq!(check.page_imports, 1);
        assert!(check.line().contains("no browser"), "{}", check.line());

        // A page whose module does not export what it imports, and a missing snippet.
        fs::write(
            dir.join("index.html"),
            page.replace("import init from", "import init, { run } from"),
        )
        .unwrap();
        fs::write(
            dir.join("game.js"),
            format!("import {{ x }} from './snippets/a/inline0.js';\n{GLUE}"),
        )
        .unwrap();
        let err = check_site(&dir).unwrap_err();
        assert!(
            err.contains("index.html imports \"run\" from \"./game.js\", which does not export it"),
            "{err}"
        );
        assert!(
            err.contains("imports \"./snippets/a/inline0.js\", which is not in the folder"),
            "{err}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A game's own page beside its build in `pkg/`, with a stylesheet, a second module script,
    /// a fetched level and an icon its script loads.
    const GAME_PAGE: &str = r#"<!doctype html>
<html><head>
<link rel="stylesheet" href="style.css">
<link rel="icon" href="data:,">
<link rel="preconnect" href="https://example.invalid">
<meta name="euc-content" content="pkg/content.mpak?v=1">
<!-- <script type="module" src="gone.js"></script> -->
</head><body>
<canvas id="game"></canvas>
<a href="elsewhere.html">credits</a>
<script type="module">
import init, { Thing } from "./pkg/game.js";
import * as glue from "./pkg/game.js";
const exports = await init({ module_or_path: "./pkg/game_bg.wasm" });
exports.__wbindgen_start();
const thing = new glue.Thing();
const level = await (await fetch("levels/one.json?v=2")).json();
</script>
<script type="module" src="./ui.js"></script>
</body></html>
"#;

    const GAME_UI: &str = r#"
import { Thing } from './pkg/game.js';
const { default: start } = await import('./pkg/game.js');
const icon = new URL('icon.png', import.meta.url);
"#;

    /// Writes the game page's folder; `skip` names files to leave out.
    fn game_page(name: &str, page: &str, skip: &[&str]) -> PathBuf {
        let dir = site(name);
        fs::create_dir_all(dir.join("pkg")).unwrap();
        fs::create_dir_all(dir.join("levels")).unwrap();
        let files: [(&str, Vec<u8>); 7] = [
            ("index.html", page.as_bytes().to_vec()),
            ("ui.js", GAME_UI.as_bytes().to_vec()),
            ("style.css", b"canvas { width: 100%; }".to_vec()),
            ("icon.png", b"png".to_vec()),
            ("levels/one.json", b"{}".to_vec()),
            ("pkg/game.js", GLUE.as_bytes().to_vec()),
            ("pkg/game_bg.wasm", module(&IMPORTS, &EXPORTS)),
        ];
        for (file, bytes) in files {
            if !skip.contains(&file) {
                fs::write(dir.join(file), bytes).unwrap();
            }
        }
        fs::write(dir.join("pkg/content.mpak"), b"mpak").unwrap();
        dir
    }

    /// IO-24: a game's page that pins its package passes when the pin is the file's digest, and
    /// is a miss when it is not, when a named package is left out, or when the meta is
    /// malformed; a page that names packages without the meta gets a warning, not a miss.
    #[test]
    fn a_game_pages_package_pins_are_checked() {
        let package = crate::web::fixture_package().unwrap();
        let digest =
            euc_io::PackageReader::from_bytes("p", package.clone(), euc_io::VerifyMode::Never)
                .unwrap()
                .digest()
                .unwrap();
        let url = "pkg/content.mpak?v=1";
        let with_meta = |content: &str| {
            GAME_PAGE.replace(
                "<!-- <script",
                &format!("<meta name=\"euc-content-digests\" content=\"{content}\">\n<!-- <script"),
            )
        };
        let pinned_page = |content: &str| {
            let dir = game_page("page-pins", &with_meta(content), &[]);
            fs::write(dir.join("pkg/content.mpak"), &package).unwrap();
            dir
        };
        let dir = pinned_page(&format!("{url} {digest}"));
        let check = check_page(&dir.join("index.html")).unwrap();
        assert!(check.warnings.is_empty(), "{:?}", check.warnings);

        let mut other = digest;
        other.0[0] ^= 1;
        let dir = pinned_page(&format!("{url} {other}"));
        let err = check_page(&dir.join("index.html")).unwrap_err();
        assert!(
            err.contains(&format!("pins {url} to {other}, but"))
                && err.contains(&format!("has digest {digest}")),
            "{err}"
        );
        let dir = pinned_page(&format!("other.mpak {digest}"));
        let err = check_page(&dir.join("index.html")).unwrap_err();
        assert!(err.contains(&format!("does not pin {url}")), "{err}");
        let dir = pinned_page(&format!("{url} {}", digest.to_hex().to_uppercase()));
        let err = check_page(&dir.join("index.html")).unwrap_err();
        assert!(err.contains("not 64 lowercase hex digits"), "{err}");
        let dir = pinned_page(&format!("{url} {digest}; {url} {other}"));
        let err = check_page(&dir.join("index.html")).unwrap_err();
        assert!(err.contains("pins pkg/content.mpak?v=1 twice"), "{err}");

        // Without the meta: a warning line, and the page passes.
        let dir = game_page("page-unpinned", GAME_PAGE, &[]);
        let check = check_page(&dir.join("index.html")).unwrap();
        assert_eq!(check.warnings.len(), 1);
        assert!(
            check.warnings[0].contains("pins none") && check.warnings[0].contains(url),
            "{:?}",
            check.warnings
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_game_page_that_holds_together_passes() {
        let dir = game_page("page-ok", GAME_PAGE, &[]);
        let page = dir.join("index.html");
        let check = check_page(&page).unwrap();
        assert_eq!(check.module, dir.join("pkg/game.js"));
        assert_eq!(check.wasm, vec![dir.join("pkg/game_bg.wasm")]);
        assert_eq!(check.scripts, 2);
        // Two static imports in the page, a static and a dynamic one in ui.js.
        assert_eq!(check.imports, 4);
        // style.css, ui.js, content.mpak, game.js, game_bg.wasm, one.json, icon.png.
        assert_eq!(check.files, 7, "{check:?}");
        // Thing, default, Thing (off the namespace); Thing and default in ui.js.
        assert_eq!(check.module_names, 5);
        assert_eq!(check.export_names, 1);
        assert!(
            check.line(&page).starts_with("web page ok"),
            "{}",
            check.line(&page)
        );

        // A page that hands init no wasm is checked against the module's own.
        let plain = GAME_PAGE.replace(r#"{ module_or_path: "./pkg/game_bg.wasm" }"#, "");
        fs::write(&page, plain).unwrap();
        assert_eq!(
            check_page(&page).unwrap().wasm,
            vec![dir.join("pkg/game_bg.wasm")]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_game_page_that_calls_a_missing_export_fails() {
        let page = GAME_PAGE
            .replace("exports.__wbindgen_start()", "exports.run_game()")
            .replace("new glue.Thing()", "new glue.Widget()")
            .replace("import init, { Thing }", "import init, { Thing, Gadget }");
        let dir = game_page("page-export", &page, &[]);
        let err = check_page(&dir.join("index.html")).unwrap_err();
        assert!(
            err.contains("reads exports.run_game off the wasm's exports, which")
                && err.contains("game_bg.wasm does not export"),
            "{err}"
        );
        assert!(
            err.contains("takes \"Widget\" from \"./pkg/game.js\", which does not export it"),
            "{err}"
        );
        assert!(
            err.contains("takes \"Gadget\" from \"./pkg/game.js\", which does not export it"),
            "{err}"
        );
        // The glue against a wasm that lacks what the glue calls fails too.
        fs::write(
            dir.join("pkg/game_bg.wasm"),
            module(&IMPORTS, &EXPORTS[..3]),
        )
        .unwrap();
        let err = check_page(&dir.join("index.html")).unwrap_err();
        assert!(err.contains("the JS calls wasm.__wbindgen_start"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_game_page_that_names_a_missing_file_fails() {
        let dir = game_page(
            "page-file",
            GAME_PAGE,
            &[
                "style.css",
                "levels/one.json",
                "icon.png",
                "pkg/game_bg.wasm",
            ],
        );
        let err = check_page(&dir.join("index.html")).unwrap_err();
        for missing in [
            "\"style.css\"",
            "\"levels/one.json?v=2\"",
            "\"icon.png\"",
            "\"./pkg/game_bg.wasm\"",
        ] {
            assert!(
                err.contains(&format!("names {missing}, which is not there")),
                "{missing}: {err}"
            );
        }
        // Commented-out tags, links and URLs elsewhere are not read.
        assert!(
            !err.contains("gone.js") && !err.contains("elsewhere.html"),
            "{err}"
        );
        // A missing module is named, and a page with no wasm-bindgen module says so.
        fs::remove_file(dir.join("pkg/game.js")).unwrap();
        let err = check_page(&dir.join("index.html")).unwrap_err();
        assert!(
            err.contains("names \"./pkg/game.js\", which is not there"),
            "{err}"
        );
        assert!(err.contains("imports no wasm-bindgen module"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_engine_page_passes_as_a_game_page() {
        let dir = site("page-engine");
        fs::write(dir.join("index.html"), crate::web::page("A game")).unwrap();
        fs::write(dir.join("game.js"), GLUE).unwrap();
        fs::write(dir.join("game_bg.wasm"), module(&IMPORTS, &EXPORTS)).unwrap();
        let check = check_page(&dir.join("index.html")).unwrap();
        assert_eq!(check.module, dir.join("game.js"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_tags_and_bindings_are_read() {
        let (tags, scripts) = page_parts(
            "<IMG SRC=a.png alt='x > y'><script type=module src=\"m.js\"></script><script>var a = '<b src=x>';</script>",
        );
        assert_eq!(tags[0].name, "img");
        assert_eq!(tags[0].attr("src"), Some("a.png"));
        assert_eq!(scripts.len(), 2);
        assert!(scripts[0].module && scripts[0].src.as_deref() == Some("m.js"));
        assert!(!scripts[1].module);
        assert_eq!(
            tags.len(),
            3,
            "a script's body is not read for tags: {tags:?}"
        );
        assert_eq!(local_ref("/pkg/a.js?x#y").as_deref(), Some("pkg/a.js"));
        for elsewhere in ["https://x/a.js", "//cdn/a.js", "data:,", "#top", "blob:x"] {
            assert_eq!(local_ref(elsewhere), None, "{elsewhere}");
        }
        let toks = tokenize(
            "import a, * as ns from './m.js'; import { b as c, d } from \"./n.js\"; const { e: f, g = 1 } = await import('./o.js'); const p = await import('./p.js');",
        );
        let bindings = import_bindings(&toks);
        assert_eq!(bindings[0].default.as_deref(), Some("a"));
        assert_eq!(bindings[0].namespace.as_deref(), Some("ns"));
        assert_eq!(
            bindings[1].named,
            vec![
                ("b".to_string(), "c".to_string()),
                ("d".to_string(), "d".to_string())
            ]
        );
        assert!(bindings[2].dynamic);
        assert_eq!(
            bindings[2].named,
            vec![
                ("e".to_string(), "f".to_string()),
                ("g".to_string(), "g".to_string())
            ]
        );
        assert_eq!(bindings[3].namespace.as_deref(), Some("p"));
    }
}
