//! A checker for WIT text (SCRIPT-21), so the generated package is validated without WASM
//! tooling.
//!
//! It parses the single-package subset bindgen writes and that a hand-written file of the same
//! shape uses: `package` with a version, `interface`s holding `use`, `type` aliases, `record`,
//! `variant`, `enum`, `flags` and functions, and `world`s that `import` or `export` interfaces and
//! `export` functions over primitive types;
//! `//` and `/* */` comments (doc comments included). Anything else (resources, foreign
//! packages, `include`, gates such as `@since`, nested packages) is reported as unsupported
//! rather than accepted unchecked.
//!
//! It checks: identifiers (kebab-case words, each starting with a letter and all lower or all
//! upper case, `%` before a keyword), names unique in their scope, every named type defined in
//! its interface or brought in by `use`, `use` naming an interface of the package and types in
//! it, world items naming interfaces, records, variants, enums and flags with at least one
//! member and unique member names, tuples with at least one element, `result<_, E>` shapes, and
//! no type that holds itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::wit::KEYWORDS;

/// Why WIT text failed the check, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WitError {
    /// The 1-based line.
    pub line: usize,
    pub message: String,
}

impl fmt::Display for WitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for WitError {}

/// Checks WIT text; see the module docs for what it accepts and checks.
pub fn check_wit(text: &str) -> Result<(), WitError> {
    let tokens = lex(text)?;
    let file = Parser {
        tokens,
        at: 0,
        end_line: text.lines().count().max(1),
    }
    .file()?;
    check(&file)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    /// An identifier as written, and whether it had a `%`.
    Ident(String, bool),
    /// A run of digits.
    Number(String),
    Punct(&'static str),
}

#[derive(Clone, Debug)]
struct Token {
    tok: Tok,
    line: usize,
}

fn err<T>(line: usize, message: impl Into<String>) -> Result<T, WitError> {
    Err(WitError {
        line,
        message: message.into(),
    })
}

fn lex(text: &str) -> Result<Vec<Token>, WitError> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '\n' => {
                line += 1;
                i += 1;
            }
            ' ' | '\t' | '\r' => i += 1,
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                let start = line;
                let mut depth = 0usize;
                loop {
                    if i >= chars.len() {
                        return err(start, "a block comment is not closed");
                    }
                    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                        depth += 1;
                        i += 2;
                    } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        if chars[i] == '\n' {
                            line += 1;
                        }
                        i += 1;
                    }
                }
            }
            '-' if chars.get(i + 1) == Some(&'>') => {
                tokens.push(Token {
                    tok: Tok::Punct("->"),
                    line,
                });
                i += 2;
            }
            '{' | '}' | '(' | ')' | '<' | '>' | ',' | ';' | ':' | '.' | '=' | '@' | '/' | '*' => {
                let punct = match ch {
                    '{' => "{",
                    '}' => "}",
                    '(' => "(",
                    ')' => ")",
                    '<' => "<",
                    '>' => ">",
                    ',' => ",",
                    ';' => ";",
                    ':' => ":",
                    '.' => ".",
                    '=' => "=",
                    '@' => "@",
                    '/' => "/",
                    _ => "*",
                };
                tokens.push(Token {
                    tok: Tok::Punct(punct),
                    line,
                });
                i += 1;
            }
            '0'..='9' => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                tokens.push(Token {
                    tok: Tok::Number(chars[start..i].iter().collect()),
                    line,
                });
            }
            '%' | 'a'..='z' | 'A'..='Z' | '_' => {
                let escaped = ch == '%';
                if escaped {
                    i += 1;
                }
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_alphanumeric() || chars[i] == '-' || chars[i] == '_')
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                if word.is_empty() {
                    return err(line, "`%` must be followed by an identifier");
                }
                tokens.push(Token {
                    tok: Tok::Ident(word, escaped),
                    line,
                });
            }
            other => return err(line, format!("unexpected character `{other}`")),
        }
    }
    Ok(tokens)
}

/// Whether `name` is a valid WIT identifier word sequence (without its `%`).
fn valid_identifier(name: &str) -> Result<(), String> {
    for word in name.split('-') {
        let Some(first) = word.chars().next() else {
            return Err(format!("`{name}` has an empty word"));
        };
        if !first.is_ascii_alphabetic() {
            return Err(format!(
                "a word of `{name}` starts with `{first}`, not a letter"
            ));
        }
        if !word.chars().all(|ch| ch.is_ascii_alphanumeric()) {
            return Err(format!(
                "`{name}` holds a character other than letters, digits and `-`"
            ));
        }
        let lower = word.chars().all(|ch| !ch.is_ascii_uppercase());
        let upper = word.chars().all(|ch| !ch.is_ascii_lowercase());
        if !lower && !upper {
            return Err(format!(
                "the word `{word}` of `{name}` mixes upper and lower case"
            ));
        }
    }
    Ok(())
}

/// A type as written.
#[derive(Clone, Debug)]
enum Ty {
    Prim,
    Named(String, usize),
    List(Box<Ty>),
    Option(Box<Ty>),
    Result(Option<Box<Ty>>, Option<Box<Ty>>),
    Tuple(Vec<Ty>),
}

impl Ty {
    fn named<'a>(&'a self, out: &mut Vec<(&'a str, usize)>) {
        match self {
            Ty::Prim => {}
            Ty::Named(name, line) => out.push((name, *line)),
            Ty::List(inner) | Ty::Option(inner) => inner.named(out),
            Ty::Result(ok, error) => {
                for inner in [ok, error].into_iter().flatten() {
                    inner.named(out);
                }
            }
            Ty::Tuple(items) => items.iter().for_each(|item| item.named(out)),
        }
    }
}

#[derive(Clone, Debug)]
enum Item {
    Use {
        from: String,
        names: Vec<(String, String, usize)>, // (name in `from`, local name, line)
        line: usize,
    },
    Type {
        name: String,
        /// The types it holds.
        holds: Vec<Ty>,
        line: usize,
    },
    Func {
        name: String,
        types: Vec<Ty>,
        line: usize,
    },
}

#[derive(Clone, Debug)]
struct Interface {
    name: String,
    line: usize,
    items: Vec<Item>,
}

#[derive(Clone, Debug)]
struct World {
    name: String,
    line: usize,
    /// `(interface, line)` for each `import` or `export` of an interface.
    refs: Vec<(String, usize)>,
    /// `(name, types, line)` for each function the world exports itself.
    funcs: Vec<(String, Vec<Ty>, usize)>,
}

#[derive(Clone, Debug, Default)]
struct File {
    interfaces: Vec<Interface>,
    worlds: Vec<World>,
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    end_line: usize,
}

const PRIMS: &[&str] = &[
    "bool", "s8", "s16", "s32", "s64", "u8", "u16", "u32", "u64", "f32", "f64", "char", "string",
];

impl Parser {
    fn line(&self) -> usize {
        self.tokens
            .get(self.at)
            .map(|token| token.line)
            .unwrap_or(self.end_line)
    }

    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.at).map(|token| &token.tok)
    }

    fn peek_keyword(&self, keyword: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(word, false)) if word == keyword)
    }

    fn peek_punct(&self, punct: &str) -> bool {
        matches!(self.peek(), Some(Tok::Punct(p)) if *p == punct)
    }

    fn describe(&self) -> String {
        match self.peek() {
            None => "the end of the text".to_string(),
            Some(Tok::Ident(word, true)) => format!("`%{word}`"),
            Some(Tok::Ident(word, false)) | Some(Tok::Number(word)) => format!("`{word}`"),
            Some(Tok::Punct(punct)) => format!("`{punct}`"),
        }
    }

    fn punct(&mut self, punct: &str) -> Result<(), WitError> {
        if self.peek_punct(punct) {
            self.at += 1;
            Ok(())
        } else {
            err(
                self.line(),
                format!("expected `{punct}`, found {}", self.describe()),
            )
        }
    }

    fn keyword(&mut self, keyword: &str) -> Result<(), WitError> {
        if self.peek_keyword(keyword) {
            self.at += 1;
            Ok(())
        } else {
            err(
                self.line(),
                format!("expected `{keyword}`, found {}", self.describe()),
            )
        }
    }

    /// An identifier naming something: valid, and escaped when it is a keyword.
    fn ident(&mut self) -> Result<(String, usize), WitError> {
        let line = self.line();
        match self.peek().cloned() {
            Some(Tok::Ident(word, escaped)) => {
                if let Err(why) = valid_identifier(&word) {
                    return err(line, format!("not a WIT identifier: {why}"));
                }
                if !escaped && KEYWORDS.contains(&word.as_str()) {
                    return err(line, format!("`{word}` is a keyword: write `%{word}`"));
                }
                self.at += 1;
                Ok((word, line))
            }
            _ => err(
                line,
                format!("expected an identifier, found {}", self.describe()),
            ),
        }
    }

    fn file(mut self) -> Result<File, WitError> {
        let mut file = File::default();
        if self.peek_keyword("package") {
            self.package()?;
        }
        while self.peek().is_some() {
            if self.peek_keyword("interface") {
                file.interfaces.push(self.interface()?);
            } else if self.peek_keyword("world") {
                file.worlds.push(self.world()?);
            } else if self.peek_keyword("package") {
                return err(self.line(), "a second `package`: one package per file");
            } else {
                return err(
                    self.line(),
                    format!("expected `interface` or `world`, found {}", self.describe()),
                );
            }
        }
        Ok(file)
    }

    fn package(&mut self) -> Result<(), WitError> {
        self.keyword("package")?;
        self.ident()?;
        self.punct(":")?;
        self.ident()?;
        if self.peek_punct("@") {
            self.at += 1;
            self.version()?;
        }
        self.punct(";")
    }

    /// `MAJOR.MINOR.PATCH`, digits only, no leading zeros.
    fn version(&mut self) -> Result<(), WitError> {
        for part in 0..3 {
            if part > 0 {
                if !self.peek_punct(".") {
                    return err(
                        self.line(),
                        format!(
                            "a package version is `MAJOR.MINOR.PATCH`; found {}",
                            self.describe()
                        ),
                    );
                }
                self.at += 1;
            }
            let line = self.line();
            match self.peek().cloned() {
                Some(Tok::Number(digits)) => {
                    if digits.len() > 1 && digits.starts_with('0') {
                        return err(line, format!("version part `{digits}` has a leading zero"));
                    }
                    self.at += 1;
                }
                _ => {
                    return err(
                        line,
                        format!(
                            "a package version is `MAJOR.MINOR.PATCH`; found {}",
                            self.describe()
                        ),
                    )
                }
            }
        }
        if self.peek_punct("-") || matches!(self.peek(), Some(Tok::Ident(..))) {
            return err(
                self.line(),
                "pre-release and build versions are not supported",
            );
        }
        Ok(())
    }

    fn interface(&mut self) -> Result<Interface, WitError> {
        self.keyword("interface")?;
        let (name, line) = self.ident()?;
        self.punct("{")?;
        let mut items = Vec::new();
        while !self.peek_punct("}") {
            if self.peek().is_none() {
                return err(line, format!("interface `{name}` is not closed"));
            }
            items.push(self.interface_item()?);
        }
        self.punct("}")?;
        Ok(Interface { name, line, items })
    }

    fn interface_item(&mut self) -> Result<Item, WitError> {
        let line = self.line();
        let keyword = match self.peek() {
            Some(Tok::Ident(word, false)) => word.clone(),
            _ => String::new(),
        };
        match keyword.as_str() {
            "use" => self.use_item(),
            "type" => {
                self.at += 1;
                let (name, line) = self.ident()?;
                self.punct("=")?;
                let ty = self.ty()?;
                self.punct(";")?;
                Ok(Item::Type {
                    name,
                    holds: vec![ty],
                    line,
                })
            }
            "record" => {
                self.at += 1;
                let (name, line) = self.ident()?;
                let holds = self.members(&name, "record", |p| {
                    p.punct(":")?;
                    p.ty().map(Some)
                })?;
                Ok(Item::Type { name, holds, line })
            }
            "variant" => {
                self.at += 1;
                let (name, line) = self.ident()?;
                let holds = self.members(&name, "variant", |p| {
                    if p.peek_punct("(") {
                        p.at += 1;
                        let ty = p.ty()?;
                        p.punct(")")?;
                        Ok(Some(ty))
                    } else {
                        Ok(None)
                    }
                })?;
                Ok(Item::Type { name, holds, line })
            }
            "enum" | "flags" => {
                self.at += 1;
                let (name, line) = self.ident()?;
                let holds = self.members(&name, &keyword, |_| Ok(None))?;
                Ok(Item::Type { name, holds, line })
            }
            "resource" | "include" => err(
                line,
                format!("`{keyword}` is not supported by this checker"),
            ),
            _ => {
                if self.peek_punct("@") {
                    return err(
                        line,
                        "feature gates (`@since`, `@unstable`) are not supported by this checker",
                    );
                }
                let (name, line) = self.ident()?;
                self.punct(":")?;
                let types = self.func()?;
                self.punct(";")?;
                Ok(Item::Func { name, types, line })
            }
        }
    }

    /// `{ member, member, }` with at least one member and unique names; each member's own part
    /// after its name comes from `rest`.
    fn members(
        &mut self,
        owner: &str,
        what: &str,
        mut rest: impl FnMut(&mut Self) -> Result<Option<Ty>, WitError>,
    ) -> Result<Vec<Ty>, WitError> {
        let open = self.line();
        self.punct("{")?;
        let mut seen = BTreeSet::new();
        let mut holds = Vec::new();
        while !self.peek_punct("}") {
            let (name, line) = self.ident()?;
            if !seen.insert(name.clone()) {
                return err(line, format!("`{name}` appears twice in {what} `{owner}`"));
            }
            holds.extend(rest(self)?);
            if !self.peek_punct("}") {
                self.punct(",")?;
            }
        }
        if seen.is_empty() {
            return err(
                open,
                format!("{what} `{owner}` has no members, and WIT needs one"),
            );
        }
        self.punct("}")?;
        Ok(holds)
    }

    fn func(&mut self) -> Result<Vec<Ty>, WitError> {
        self.keyword("func")?;
        self.punct("(")?;
        let mut seen = BTreeSet::new();
        let mut types = Vec::new();
        while !self.peek_punct(")") {
            let (name, line) = self.ident()?;
            if !seen.insert(name.clone()) {
                return err(line, format!("parameter `{name}` appears twice"));
            }
            self.punct(":")?;
            types.push(self.ty()?);
            if !self.peek_punct(")") {
                self.punct(",")?;
            }
        }
        self.punct(")")?;
        if self.peek_punct("->") {
            self.at += 1;
            types.push(self.ty()?);
        }
        Ok(types)
    }

    fn use_item(&mut self) -> Result<Item, WitError> {
        let line = self.line();
        self.keyword("use")?;
        let (from, _) = self.ident()?;
        if self.peek_punct(":") || self.peek_punct("/") || self.peek_punct("@") {
            return err(
                line,
                "`use` from another package is not supported by this checker",
            );
        }
        self.punct(".")?;
        self.punct("{")?;
        let mut names = Vec::new();
        while !self.peek_punct("}") {
            let (name, line) = self.ident()?;
            let local = if self.peek_keyword("as") {
                self.at += 1;
                self.ident()?.0
            } else {
                name.clone()
            };
            names.push((name, local, line));
            if !self.peek_punct("}") {
                self.punct(",")?;
            }
        }
        if names.is_empty() {
            return err(line, "`use` names nothing");
        }
        self.punct("}")?;
        self.punct(";")?;
        Ok(Item::Use { from, names, line })
    }

    fn ty(&mut self) -> Result<Ty, WitError> {
        let line = self.line();
        let (word, escaped) = match self.peek().cloned() {
            Some(Tok::Ident(word, escaped)) => (word, escaped),
            _ => return err(line, format!("expected a type, found {}", self.describe())),
        };
        if escaped {
            let (name, line) = self.ident()?;
            return Ok(Ty::Named(name, line));
        }
        match word.as_str() {
            prim if PRIMS.contains(&prim) => {
                self.at += 1;
                Ok(Ty::Prim)
            }
            "list" | "option" => {
                self.at += 1;
                self.punct("<")?;
                let inner = Box::new(self.ty()?);
                self.punct(">")?;
                Ok(if word == "list" {
                    Ty::List(inner)
                } else {
                    Ty::Option(inner)
                })
            }
            "result" => {
                self.at += 1;
                if !self.peek_punct("<") {
                    return Ok(Ty::Result(None, None));
                }
                self.at += 1;
                let ok = if matches!(self.peek(), Some(Tok::Ident(word, false)) if word == "_") {
                    self.at += 1;
                    if !self.peek_punct(",") {
                        return err(
                            self.line(),
                            "`result<_>` needs an error type: `result<_, E>`",
                        );
                    }
                    None
                } else {
                    Some(Box::new(self.ty()?))
                };
                let error = if self.peek_punct(",") {
                    self.at += 1;
                    Some(Box::new(self.ty()?))
                } else {
                    None
                };
                self.punct(">")?;
                Ok(Ty::Result(ok, error))
            }
            "tuple" => {
                self.at += 1;
                self.punct("<")?;
                let mut items = Vec::new();
                while !self.peek_punct(">") {
                    items.push(self.ty()?);
                    if !self.peek_punct(">") {
                        self.punct(",")?;
                    }
                }
                if items.is_empty() {
                    return err(line, "`tuple<>` is empty, and WIT needs one element");
                }
                self.punct(">")?;
                Ok(Ty::Tuple(items))
            }
            _ => {
                let (name, line) = self.ident()?;
                Ok(Ty::Named(name, line))
            }
        }
    }

    fn world(&mut self) -> Result<World, WitError> {
        self.keyword("world")?;
        let (name, line) = self.ident()?;
        self.punct("{")?;
        let mut refs = Vec::new();
        let mut funcs = Vec::new();
        while !self.peek_punct("}") {
            if self.peek().is_none() {
                return err(line, format!("world `{name}` is not closed"));
            }
            let export = self.peek_keyword("export");
            if export || self.peek_keyword("import") {
                self.at += 1;
                let (target, at) = self.ident()?;
                if self.peek_punct(":") {
                    self.at += 1;
                    if !export || !self.peek_keyword("func") {
                        return err(
                            at,
                            "a named world item is supported by this checker only as an exported function",
                        );
                    }
                    let types = self.func()?;
                    self.punct(";")?;
                    funcs.push((target, types, at));
                    continue;
                }
                self.punct(";")?;
                refs.push((target, at));
            } else {
                return err(
                    self.line(),
                    format!("expected `import` or `export`, found {}", self.describe()),
                );
            }
        }
        self.punct("}")?;
        Ok(World {
            name,
            line,
            refs,
            funcs,
        })
    }
}

/// Where a name in an interface comes from: defined there, or used from another interface.
#[derive(Clone, Debug)]
enum Origin {
    Defined(Vec<Ty>),
    Used { from: String, name: String },
    Func,
}

fn check(file: &File) -> Result<(), WitError> {
    let mut top: BTreeMap<&str, usize> = BTreeMap::new();
    for (name, line) in file
        .interfaces
        .iter()
        .map(|i| (i.name.as_str(), i.line))
        .chain(file.worlds.iter().map(|w| (w.name.as_str(), w.line)))
    {
        if top.insert(name, line).is_some() {
            return err(line, format!("`{name}` is defined twice in the package"));
        }
    }
    // Every interface's scope.
    let mut scopes: BTreeMap<&str, BTreeMap<String, Origin>> = BTreeMap::new();
    for interface in &file.interfaces {
        let mut scope = BTreeMap::new();
        for item in &interface.items {
            let (entries, line): (Vec<(String, Origin)>, usize) = match item {
                Item::Use { from, names, line } => (
                    names
                        .iter()
                        .map(|(name, local, _)| {
                            (
                                local.clone(),
                                Origin::Used {
                                    from: from.clone(),
                                    name: name.clone(),
                                },
                            )
                        })
                        .collect(),
                    *line,
                ),
                Item::Type { name, holds, line } => {
                    (vec![(name.clone(), Origin::Defined(holds.clone()))], *line)
                }
                Item::Func { name, line, .. } => (vec![(name.clone(), Origin::Func)], *line),
            };
            for (name, origin) in entries {
                if scope.insert(name.clone(), origin).is_some() {
                    return err(
                        line,
                        format!(
                            "`{name}` is defined twice in interface `{}`",
                            interface.name
                        ),
                    );
                }
            }
        }
        scopes.insert(&interface.name, scope);
    }
    // `use` targets.
    for interface in &file.interfaces {
        for item in &interface.items {
            if let Item::Use { from, names, line } = item {
                if from == &interface.name {
                    return err(*line, format!("interface `{from}` uses itself"));
                }
                let Some(target) = scopes.get(from.as_str()) else {
                    return err(
                        *line,
                        format!("`use {from}`: no interface `{from}` in the package"),
                    );
                };
                for (name, _, line) in names {
                    match target.get(name) {
                        Some(Origin::Defined(_)) | Some(Origin::Used { .. }) => {}
                        Some(Origin::Func) => {
                            return err(
                                *line,
                                format!("`{name}` in `{from}` is a function, not a type"),
                            )
                        }
                        None => {
                            return err(*line, format!("interface `{from}` has no type `{name}`"))
                        }
                    }
                }
            }
        }
    }
    // Named types resolve in their interface, and to a type.
    for interface in &file.interfaces {
        let scope = &scopes[interface.name.as_str()];
        for item in &interface.items {
            let types: &[Ty] = match item {
                Item::Type { holds, .. } => holds,
                Item::Func { types, .. } => types,
                Item::Use { .. } => &[],
            };
            let mut named = Vec::new();
            for ty in types {
                ty.named(&mut named);
            }
            for (name, line) in named {
                match scope.get(name) {
                    Some(Origin::Defined(_)) | Some(Origin::Used { .. }) => {}
                    Some(Origin::Func) => {
                        return err(line, format!("`{name}` is a function, not a type"))
                    }
                    None => {
                        return err(
                            line,
                            format!("no type `{name}` in interface `{}`", interface.name),
                        )
                    }
                }
            }
        }
    }
    // No type holds itself: follow every definition through `use` to where it is defined.
    let resolve = |interface: &str, name: &str| -> Option<(String, String)> {
        let mut at = (interface.to_string(), name.to_string());
        for _ in 0..=scopes.len() {
            match scopes.get(at.0.as_str())?.get(&at.1)? {
                Origin::Defined(_) => return Some(at),
                Origin::Used { from, name } => at = (from.clone(), name.clone()),
                Origin::Func => return None,
            }
        }
        None // a `use` cycle
    };
    for interface in &file.interfaces {
        for item in &interface.items {
            if let Item::Type { name, line, .. } = item {
                let start = (interface.name.clone(), name.clone());
                let mut stack = vec![start.clone()];
                let mut seen = BTreeSet::new();
                while let Some(at) = stack.pop() {
                    if !seen.insert(at.clone()) {
                        continue;
                    }
                    let Some(Origin::Defined(holds)) =
                        scopes.get(at.0.as_str()).and_then(|scope| scope.get(&at.1))
                    else {
                        continue;
                    };
                    let mut named = Vec::new();
                    for ty in holds {
                        ty.named(&mut named);
                    }
                    for (inner, _) in named {
                        let Some(target) = resolve(&at.0, inner) else {
                            return err(
                                *line,
                                format!("`{inner}` does not lead to a type definition"),
                            );
                        };
                        if target == start {
                            return err(*line, format!("type `{name}` holds itself"));
                        }
                        stack.push(target);
                    }
                }
            }
        }
    }
    // Worlds name interfaces, each once.
    for world in &file.worlds {
        let mut seen = BTreeSet::new();
        for (target, line) in &world.refs {
            if !scopes.contains_key(target.as_str()) {
                return err(
                    *line,
                    format!(
                        "world `{}`: no interface `{target}` in the package",
                        world.name
                    ),
                );
            }
            if !seen.insert(target) {
                return err(
                    *line,
                    format!("world `{}` names `{target}` twice", world.name),
                );
            }
        }
        // A world has no scope of types here (no `use`), so its functions take primitives and
        // the types built from them.
        for (name, types, line) in &world.funcs {
            if !seen.insert(name) {
                return err(
                    *line,
                    format!("world `{}` names `{name}` twice", world.name),
                );
            }
            let mut named = Vec::new();
            types.iter().for_each(|ty| ty.named(&mut named));
            if let Some((ty, line)) = named.first() {
                return err(*line, format!("no type `{ty}` in world `{}`", world.name));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_follow_the_kebab_rules() {
        assert!(valid_identifier("euc-math-vec3").is_ok());
        assert!(valid_identifier("HTTP-server").is_ok());
        assert!(valid_identifier("a-2d").is_err());
        assert!(valid_identifier("a--b").is_err());
        assert!(valid_identifier("Mixed").is_err());
        assert!(valid_identifier("a_b").is_err());
    }
}
