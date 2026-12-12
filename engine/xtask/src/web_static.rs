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
/// [`check_glue`].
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
    let mut snippets = 0;
    for import in module_imports(&js) {
        snippets += 1;
        match local_file(&base, &import.from, dir) {
            Ok(file) if file.is_file() => {}
            Ok(_) => problems.push(format!(
                "{name} imports {:?}, which is not in the folder",
                import.from
            )),
            Err(err) => problems.push(format!("{name} imports {err}")),
        }
    }
    let wasm_names: BTreeSet<String> = tokenize(&js)
        .into_iter()
        .filter_map(|tok| match tok {
            Tok::Str(s) if s.ends_with(".wasm") => Some(s),
            _ => None,
        })
        .collect();
    let wasm_name = match wasm_names.len() {
        1 => wasm_names.into_iter().next().unwrap_or_default(),
        0 => {
            problems.push(format!("{name} names no .wasm file to load"));
            return Err(problems.join("\n"));
        }
        _ => {
            problems.push(format!(
                "{name} names more than one .wasm file ({wasm_names:?}); the check cannot tell which it loads"
            ));
            return Err(problems.join("\n"));
        }
    };
    let wasm_path = local_file(&base, &wasm_name, dir)?;
    let wasm = fs::read(&wasm_path).map_err(|err| format!("{}: {err}", wasm_path.display()))?;
    match check_glue(&wasm, &js) {
        Ok(glue) if problems.is_empty() => Ok(SiteCheck {
            module: name,
            wasm: wasm_name,
            glue,
            page_imports,
            snippets,
        }),
        Ok(_) => Err(problems.join("\n")),
        Err(err) => {
            problems.push(err);
            Err(problems.join("\n"))
        }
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
}
