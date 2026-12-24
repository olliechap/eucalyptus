//! The engine's MessageFormat 2 subset: an in-house parser and evaluator over ICU4X's plural
//! and number data (UI-11, reviews/ui11-ruling.md point 2).
//!
//! Supported:
//! - Simple messages: text with `{$var}`, `{$var :number opts}`, `{$var :integer opts}`,
//!   `{$var :string}`, quoted literals `{|text|}`, number literals `{5}` and the escapes
//!   `\{ \} \| \\`.
//! - Complex messages: `.input {$var :fn opts}` declarations, then a quoted pattern
//!   `{{…}}` or `.match $a $b` with variants. A key is a literal, a number (an exact match,
//!   which wins over a plural category) or `*`; exactly one all-`*` variant is required.
//! - `:number` and `:integer` options: `select` (`plural`, the default, `ordinal` or `exact`),
//!   `minimumFractionDigits`, `maximumFractionDigits` and `useGrouping` (`auto`, `never`).
//!
//! Rejected with an error, never read as text: `.local`, markup (`{#b}`), attributes, every
//! other function, and `{name}` without `$` ([`LocError::LegacyPlaceholder`]), the placeholder
//! form tables used before MF2, which MF2 would print as the literal "name".
//!
//! A message is parsed once, when its table is built, so formatting never parses. At run time a
//! missing argument draws `{$name}`, as MF2's fallback does, and the caller reports it.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::{LocArg, PluralCategory};

/// Why a message is not valid in the engine's MessageFormat 2 subset.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum LocError {
    #[error("syntax error at byte {offset}: {what}")]
    Syntax { offset: usize, what: String },
    #[error("{0} is not supported")]
    Unsupported(&'static str),
    #[error("unknown function :{0}")]
    UnknownFunction(String),
    #[error(":{function} does not take option {option} with that value")]
    BadOption { function: String, option: String },
    #[error("a .match needs exactly one variant whose keys are all *")]
    NoCatchAll,
    #[error("two variants of a .match have the same keys")]
    DuplicateVariant,
    #[error("{{{0}}} is a literal in MessageFormat 2: write {{${0}}} for an argument")]
    LegacyPlaceholder(String),
}

/// One parsed message.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    inputs: Vec<Input>,
    body: Body,
    variables: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Input {
    name: String,
    func: Func,
}

#[derive(Clone, Debug, PartialEq)]
enum Body {
    Pattern(Vec<Part>),
    /// Selectors are indices into the message's inputs.
    Match {
        selectors: Vec<usize>,
        variants: Vec<Variant>,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Text(String),
    Expr(Expr),
}

#[derive(Clone, Debug, PartialEq)]
struct Expr {
    operand: Operand,
    func: Option<Func>,
}

#[derive(Clone, Debug, PartialEq)]
enum Operand {
    Var(String),
    Literal(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FuncKind {
    Number,
    Integer,
    String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Select {
    Plural,
    Ordinal,
    Exact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Func {
    kind: FuncKind,
    select: Select,
    min_frac: Option<u8>,
    max_frac: Option<u8>,
    grouping: bool,
}

impl Func {
    fn new(kind: FuncKind) -> Self {
        Self {
            kind,
            select: Select::Plural,
            min_frac: None,
            max_frac: None,
            grouping: true,
        }
    }

    fn name(&self) -> &'static str {
        match self.kind {
            FuncKind::Number => "number",
            FuncKind::Integer => "integer",
            FuncKind::String => "string",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Variant {
    keys: Vec<Key>,
    pattern: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Literal(String),
    Star,
}

/// The locale data formatting needs: CLDR plural rules and decimal symbols. `number` is an
/// ASCII decimal (`-1234.50`), with its visible fraction digits.
pub(crate) trait NumberData {
    fn category(&self, number: &str, ordinal: bool) -> PluralCategory;
    fn format_number(&self, number: &str, grouping: bool) -> Option<String>;
}

impl Message {
    /// Parses one message. Every error carries what was wrong; nothing panics on any input.
    pub fn parse(source: &str) -> Result<Message, LocError> {
        Parser {
            src: source,
            pos: 0,
        }
        .message()
    }

    /// The variables the message reads, sorted, each once.
    pub fn variables(&self) -> &[String] {
        &self.variables
    }

    /// Formats into `out`. With `accent`, literal text is accented for the pseudo-locale and
    /// argument values are left alone. Returns false when an argument was missing (drawn as
    /// `{$name}`) or could not be read as the number its function asks for.
    pub(crate) fn format_into(
        &self,
        data: &dyn NumberData,
        args: &[(&str, LocArg)],
        accent: bool,
        out: &mut String,
    ) -> bool {
        let cx = Cx {
            msg: self,
            data,
            args,
            accent,
        };
        match &self.body {
            Body::Pattern(parts) => cx.pattern(parts, out),
            Body::Match {
                selectors,
                variants,
            } => {
                let (variant, ok) = cx.select(selectors, variants);
                cx.pattern(&variant.pattern, out) && ok
            }
        }
    }

    /// The longest literal text any variant can give, in characters (arguments excluded): what
    /// the lint checks against `max_chars`.
    pub(crate) fn literal_len(&self) -> usize {
        let len = |parts: &[Part]| -> usize {
            parts
                .iter()
                .map(|p| match p {
                    Part::Text(t) => t.chars().count(),
                    Part::Expr(Expr {
                        operand: Operand::Literal(l),
                        ..
                    }) => l.chars().count(),
                    Part::Expr(_) => 0,
                })
                .sum()
        };
        match &self.body {
            Body::Pattern(parts) => len(parts),
            Body::Match { variants, .. } => {
                variants.iter().map(|v| len(&v.pattern)).max().unwrap_or(0)
            }
        }
    }

    /// For each plural or ordinal selector of a `.match`: whether it is ordinal, and the
    /// categories its variants name. Exact-number keys and `*` are not categories.
    pub(crate) fn plural_selectors(&self) -> Vec<(bool, BTreeSet<PluralCategory>)> {
        let Body::Match {
            selectors,
            variants,
        } = &self.body
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (at, input) in selectors.iter().enumerate() {
            let func = self.inputs[*input].func;
            if func.kind == FuncKind::String || func.select == Select::Exact {
                continue;
            }
            let named = variants
                .iter()
                .filter_map(|v| match &v.keys[at] {
                    Key::Literal(l) => PluralCategory::from_name(l),
                    Key::Star => None,
                })
                .collect();
            out.push((func.select == Select::Ordinal, named));
        }
        out
    }
}

/// One formatting call's context.
struct Cx<'a> {
    msg: &'a Message,
    data: &'a dyn NumberData,
    args: &'a [(&'a str, LocArg)],
    accent: bool,
}

/// A selector's value once resolved.
enum Resolved {
    Number {
        text: String,
        value: f64,
        func: Func,
    },
    Text(String),
    Missing,
}

impl Cx<'_> {
    fn arg(&self, name: &str) -> Option<&LocArg> {
        self.args.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    fn declared(&self, name: &str) -> Option<Func> {
        self.msg
            .inputs
            .iter()
            .find(|i| i.name == name)
            .map(|i| i.func)
    }

    fn pattern(&self, parts: &[Part], out: &mut String) -> bool {
        let mut ok = true;
        for part in parts {
            match part {
                Part::Text(text) => self.text(text, out),
                Part::Expr(expr) => ok &= self.expr(expr, out),
            }
        }
        ok
    }

    fn text(&self, text: &str, out: &mut String) {
        if self.accent {
            out.extend(text.chars().map(accent));
        } else {
            out.push_str(text);
        }
    }

    fn expr(&self, expr: &Expr, out: &mut String) -> bool {
        let func = match &expr.operand {
            Operand::Var(name) => expr.func.or_else(|| self.declared(name)),
            Operand::Literal(_) => expr.func,
        };
        match (&expr.operand, func) {
            (Operand::Var(name), None) => match self.arg(name) {
                Some(value) => {
                    let _ = write!(out, "{value}");
                    true
                }
                None => {
                    let _ = write!(out, "{{${name}}}");
                    false
                }
            },
            (Operand::Literal(text), None) => {
                self.text(text, out);
                true
            }
            (operand, Some(func)) => match self.resolve(operand, func) {
                Resolved::Number { text, func, .. } => {
                    match self.data.format_number(&text, func.grouping) {
                        Some(shown) => out.push_str(&shown),
                        None => out.push_str(&text),
                    }
                    true
                }
                Resolved::Text(text) => {
                    match operand {
                        Operand::Literal(_) => self.text(&text, out),
                        Operand::Var(_) => out.push_str(&text),
                    }
                    true
                }
                Resolved::Missing => {
                    match operand {
                        Operand::Var(name) => {
                            let _ = write!(out, "{{${name}}}");
                        }
                        Operand::Literal(l) => {
                            let _ = write!(out, "{{|{l}|}}");
                        }
                    }
                    false
                }
            },
        }
    }

    fn resolve(&self, operand: &Operand, func: Func) -> Resolved {
        let literal;
        let value = match operand {
            Operand::Var(name) => match self.arg(name) {
                Some(v) => v,
                None => return Resolved::Missing,
            },
            Operand::Literal(l) => {
                literal = LocArg::Str(l.clone());
                &literal
            }
        };
        match func.kind {
            FuncKind::String => Resolved::Text(value.to_string()),
            FuncKind::Number | FuncKind::Integer => match decimal(value, func) {
                Some((text, value)) => Resolved::Number { text, value, func },
                None => Resolved::Missing,
            },
        }
    }

    /// MF2's selection: each selector ranks the keys it prefers; variants whose keys all match
    /// (or are `*`) are sorted by those ranks, selector by selector, and the first wins. The
    /// catch-all always matches, so a variant is always found.
    fn select<'v>(&self, selectors: &[usize], variants: &'v [Variant]) -> (&'v Variant, bool) {
        let mut ok = true;
        let resolved: Vec<Resolved> = selectors
            .iter()
            .map(|i| {
                let input = &self.msg.inputs[*i];
                let r = self.resolve(&Operand::Var(input.name.clone()), input.func);
                ok &= !matches!(r, Resolved::Missing);
                r
            })
            .collect();
        let mut best: Option<(&Variant, Vec<usize>)> = None;
        'variants: for variant in variants {
            let mut rank = Vec::with_capacity(resolved.len());
            for (key, value) in variant.keys.iter().zip(&resolved) {
                match key {
                    Key::Star => rank.push(usize::MAX),
                    Key::Literal(key) => match self.key_rank(key, value) {
                        Some(r) => rank.push(r),
                        None => continue 'variants,
                    },
                }
            }
            if best.as_ref().is_none_or(|(_, b)| rank < *b) {
                best = Some((variant, rank));
            }
        }
        let variant = best
            .map(|(v, _)| v)
            .or_else(|| variants.last())
            .expect("a parsed .match has a catch-all variant");
        (variant, ok)
    }

    /// How well `key` matches a selector's value: 0 for an exact match, 1 for the plural
    /// category, `None` for no match.
    fn key_rank(&self, key: &str, value: &Resolved) -> Option<usize> {
        match value {
            Resolved::Missing => None,
            Resolved::Text(text) => (text == key).then_some(0),
            Resolved::Number { text, value, func } => {
                if is_number_literal(key) && key.parse::<f64>().ok() == Some(*value) {
                    return Some(0);
                }
                let ordinal = match func.select {
                    Select::Exact => return None,
                    Select::Plural => false,
                    Select::Ordinal => true,
                };
                (self.data.category(text, ordinal).name() == key).then_some(1)
            }
        }
    }
}

/// The decimal a number function shows: `maximumFractionDigits` rounds (3 for `:number`, 0
/// for `:integer`), then trailing zeros go down to `minimumFractionDigits`. Also the value, for
/// exact keys.
fn decimal(value: &LocArg, func: Func) -> Option<(String, f64)> {
    let integer_only = func.kind == FuncKind::Integer;
    let max = if integer_only {
        0
    } else {
        func.max_frac.unwrap_or(3)
    };
    let min = func.min_frac.unwrap_or(0).min(max);
    let mut text = match value {
        LocArg::Int(v) => v.to_string(),
        LocArg::Float(v) => float_text(*v, max)?,
        LocArg::Str(s) => {
            let s = s.trim();
            match s.parse::<i64>() {
                Ok(v) => v.to_string(),
                Err(_) if is_number_literal(s) => float_text(s.parse().ok()?, max)?,
                Err(_) => return None,
            }
        }
    };
    let frac = text.find('.').map_or(0, |dot| text.len() - dot - 1);
    if frac < usize::from(min) {
        if frac == 0 {
            text.push('.');
        }
        text.extend(std::iter::repeat_n('0', usize::from(min) - frac));
    }
    if text
        .trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        text = text.trim_start_matches('-').to_string();
    }
    let parsed = text.parse::<f64>().ok()?;
    Some((text, parsed))
}

/// `n` as `:number` shows it by default (up to three fraction digits), for
/// [`super::Strings::plural_category`].
pub(crate) fn plain_decimal(n: f64) -> Option<String> {
    float_text(n, 3)
}

/// `v` rounded to `max` fraction digits, without trailing zeros.
fn float_text(v: f64, max: u8) -> Option<String> {
    if !v.is_finite() || v.abs() >= 1e18 {
        return None;
    }
    let mut text = format!("{v:.prec$}", prec = usize::from(max));
    if text.contains('.') {
        let kept = text.trim_end_matches('0').trim_end_matches('.').len();
        text.truncate(kept);
    }
    Some(text)
}

/// MF2's number-literal: `-? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [-+]? [0-9]+)?`.
fn is_number_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    let int_start = i;
    let n = digits(&mut i);
    if n == 0 || (n > 1 && b[int_start] == b'0') {
        return false;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        if digits(&mut i) == 0 {
            return false;
        }
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

/// The pseudo-locale's accented letter for `c`.
pub(crate) fn accent(c: char) -> char {
    match c {
        'a' => 'á',
        'e' => 'é',
        'i' => 'í',
        'o' => 'ö',
        'u' => 'ü',
        'A' => 'Å',
        'E' => 'É',
        'O' => 'Ö',
        'c' => 'ç',
        'n' => 'ñ',
        other => other,
    }
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// Characters an unquoted literal may hold: name characters and those of a number.
fn is_unquoted_char(c: char) -> bool {
    is_name_char(c) || c == '+'
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, s: &str) -> bool {
        if self.rest().starts_with(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    fn skip_ws(&mut self) -> bool {
        let start = self.pos;
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
        self.pos > start
    }

    fn err(&self, what: impl Into<String>) -> LocError {
        LocError::Syntax {
            offset: self.pos,
            what: what.into(),
        }
    }

    fn expect(&mut self, s: &str) -> Result<(), LocError> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(self.err(format!("expected {s}")))
        }
    }

    fn message(mut self) -> Result<Message, LocError> {
        let lead = self.rest().len() - self.rest().trim_start().len();
        let after = &self.rest()[lead..];
        let (inputs, body) = if after.starts_with('.') || after.starts_with("{{") {
            self.complex()?
        } else {
            (Vec::new(), Body::Pattern(self.pattern(false)?))
        };
        let mut variables = BTreeSet::new();
        for input in &inputs {
            variables.insert(input.name.clone());
        }
        let mut add = |parts: &[Part]| {
            for part in parts {
                if let Part::Expr(Expr {
                    operand: Operand::Var(v),
                    ..
                }) = part
                {
                    variables.insert(v.clone());
                }
            }
        };
        match &body {
            Body::Pattern(parts) => add(parts),
            Body::Match { variants, .. } => variants.iter().for_each(|v| add(&v.pattern)),
        }
        Ok(Message {
            inputs,
            body,
            variables: variables.into_iter().collect(),
        })
    }

    fn keyword(&mut self, word: &str) -> bool {
        let rest = self.rest();
        if rest.starts_with(word) && !rest[word.len()..].chars().next().is_some_and(is_name_char) {
            self.pos += word.len();
            true
        } else {
            false
        }
    }

    fn complex(&mut self) -> Result<(Vec<Input>, Body), LocError> {
        let mut inputs: Vec<Input> = Vec::new();
        let body = loop {
            self.skip_ws();
            if self.keyword(".input") {
                self.skip_ws();
                let at = self.pos;
                self.expect("{")?;
                let expr = self.expression()?;
                let (Operand::Var(name), Some(func)) = (expr.operand, expr.func) else {
                    return Err(LocError::Syntax {
                        offset: at,
                        what: ".input needs {$name :function}".into(),
                    });
                };
                if inputs.iter().any(|i| i.name == name) {
                    return Err(LocError::Syntax {
                        offset: at,
                        what: format!("${name} is declared twice"),
                    });
                }
                inputs.push(Input { name, func });
            } else if self.keyword(".local") {
                return Err(LocError::Unsupported(".local"));
            } else if self.keyword(".match") {
                break self.matcher(&inputs)?;
            } else if self.eat("{{") {
                break Body::Pattern(self.pattern(true)?);
            } else if self.peek() == Some('.') {
                return Err(self.err("unknown keyword"));
            } else {
                return Err(self.err("expected .input, .match or {{"));
            }
        };
        self.skip_ws();
        if self.peek().is_some() {
            return Err(self.err("text after the end of the message"));
        }
        Ok((inputs, body))
    }

    fn matcher(&mut self, inputs: &[Input]) -> Result<Body, LocError> {
        let mut selectors = Vec::new();
        loop {
            self.skip_ws();
            if !self.eat("$") {
                break;
            }
            let at = self.pos;
            let name = self.name()?;
            let Some(i) = inputs.iter().position(|i| i.name == name) else {
                return Err(LocError::Syntax {
                    offset: at,
                    what: format!("selector ${name} needs an .input declaration with a function"),
                });
            };
            selectors.push(i);
        }
        if selectors.is_empty() {
            return Err(self.err(".match needs at least one $selector"));
        }
        let mut variants: Vec<Variant> = Vec::new();
        let mut seen = BTreeSet::new();
        loop {
            self.skip_ws();
            if self.peek().is_none() {
                break;
            }
            let mut keys = Vec::with_capacity(selectors.len());
            while keys.len() < selectors.len() {
                self.skip_ws();
                keys.push(self.key()?);
            }
            self.skip_ws();
            self.expect("{{")?;
            let pattern = self.pattern(true)?;
            // A set, so a hostile file full of variants still loads in linear-log time.
            if !seen.insert(keys.clone()) {
                return Err(LocError::DuplicateVariant);
            }
            variants.push(Variant { keys, pattern });
        }
        if !variants
            .iter()
            .any(|v| v.keys.iter().all(|k| *k == Key::Star))
        {
            return Err(LocError::NoCatchAll);
        }
        Ok(Body::Match {
            selectors,
            variants,
        })
    }

    fn key(&mut self) -> Result<Key, LocError> {
        match self.peek() {
            Some('*') => {
                self.bump();
                Ok(Key::Star)
            }
            Some('|') => Ok(Key::Literal(self.quoted()?)),
            Some(c) if is_unquoted_char(c) => Ok(Key::Literal(self.unquoted())),
            _ => Err(self.err("expected a variant key")),
        }
    }

    fn name(&mut self) -> Result<String, LocError> {
        match self.peek() {
            Some(c) if is_name_start(c) => {}
            _ => return Err(self.err("expected a name")),
        }
        let start = self.pos;
        while self.peek().is_some_and(is_name_char) {
            self.bump();
        }
        Ok(self.src[start..self.pos].to_string())
    }

    fn unquoted(&mut self) -> String {
        let start = self.pos;
        while self.peek().is_some_and(is_unquoted_char) {
            self.bump();
        }
        self.src[start..self.pos].to_string()
    }

    /// `|…|` with `\|` and `\\` (and `\{`, `\}`) escapes; the opening bar is next.
    fn quoted(&mut self) -> Result<String, LocError> {
        self.expect("|")?;
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return Err(self.err("unclosed |literal|")),
                Some('|') => return Ok(out),
                Some('\\') => out.push(self.escape()?),
                Some(c) => out.push(c),
            }
        }
    }

    /// The character after a backslash.
    fn escape(&mut self) -> Result<char, LocError> {
        match self.peek() {
            Some(c @ ('\\' | '{' | '}' | '|')) => {
                self.bump();
                Ok(c)
            }
            _ => Err(self.err("bad escape: use \\{, \\}, \\| or \\\\")),
        }
    }

    /// Text and placeholders up to the end (simple) or `}}` (quoted).
    fn pattern(&mut self, quoted: bool) -> Result<Vec<Part>, LocError> {
        let mut parts = Vec::new();
        let mut text = String::new();
        loop {
            match self.peek() {
                None if quoted => return Err(self.err("unclosed {{pattern}}")),
                None => break,
                Some('}') if quoted && self.rest().starts_with("}}") => {
                    self.pos += 2;
                    break;
                }
                Some('}') => return Err(self.err("unescaped }: write \\}")),
                Some('\\') => {
                    self.bump();
                    text.push(self.escape()?);
                }
                Some('{') => {
                    self.bump();
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    parts.push(Part::Expr(self.expression()?));
                }
                Some(c) => {
                    self.bump();
                    text.push(c);
                }
            }
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Ok(parts)
    }

    /// A placeholder's inside; the opening brace has been read.
    fn expression(&mut self) -> Result<Expr, LocError> {
        self.skip_ws();
        let operand = match self.peek() {
            Some('$') => {
                self.bump();
                Operand::Var(self.name()?)
            }
            Some('|') => Operand::Literal(self.quoted()?),
            Some('#' | '/') => return Err(LocError::Unsupported("markup")),
            Some('@') => return Err(LocError::Unsupported("attributes")),
            Some(':') => return Err(self.err("a function needs an operand")),
            Some(c) if is_name_start(c) => {
                let name = self.unquoted();
                return Err(LocError::LegacyPlaceholder(name));
            }
            Some(c) if is_unquoted_char(c) => {
                let at = self.pos;
                let literal = self.unquoted();
                if !is_number_literal(&literal) {
                    return Err(LocError::Syntax {
                        offset: at,
                        what: format!("{literal} is not a number; quote text as |{literal}|"),
                    });
                }
                Operand::Literal(literal)
            }
            _ => return Err(self.err("expected $variable, |literal| or a number")),
        };
        self.skip_ws();
        let func = if self.eat(":") {
            Some(self.function()?)
        } else {
            None
        };
        self.skip_ws();
        if self.peek() == Some('@') {
            return Err(LocError::Unsupported("attributes"));
        }
        self.expect("}")?;
        Ok(Expr { operand, func })
    }

    /// A function name and its options; the colon has been read.
    fn function(&mut self) -> Result<Func, LocError> {
        let start = self.pos;
        while self.peek().is_some_and(|c| is_name_char(c) || c == ':') {
            self.bump();
        }
        let name = &self.src[start..self.pos];
        let mut func = match name {
            "number" => Func::new(FuncKind::Number),
            "integer" => Func::new(FuncKind::Integer),
            "string" => Func::new(FuncKind::String),
            "" => return Err(self.err("expected a function name")),
            other => return Err(LocError::UnknownFunction(other.to_string())),
        };
        loop {
            let spaced = self.skip_ws();
            match self.peek() {
                Some('}' | '@') | None => break,
                Some(_) if !spaced => return Err(self.err("expected a space before an option")),
                Some(_) => {}
            }
            let option = self.name()?;
            self.skip_ws();
            self.expect("=")?;
            self.skip_ws();
            let bad = || LocError::BadOption {
                function: func.name().to_string(),
                option: option.clone(),
            };
            let value = match self.peek() {
                Some('|') => self.quoted()?,
                Some('$') => return Err(bad()),
                Some(c) if is_unquoted_char(c) => self.unquoted(),
                _ => return Err(self.err("expected an option value")),
            };
            if func.kind == FuncKind::String {
                return Err(bad());
            }
            match (option.as_str(), value.as_str()) {
                ("select", "plural") => func.select = Select::Plural,
                ("select", "ordinal") => func.select = Select::Ordinal,
                ("select", "exact") => func.select = Select::Exact,
                ("minimumFractionDigits", digits) | ("maximumFractionDigits", digits) => {
                    let n = digits
                        .parse::<u8>()
                        .ok()
                        .filter(|n| *n <= 20)
                        .ok_or_else(bad)?;
                    if option.starts_with("min") {
                        func.min_frac = Some(n);
                    } else {
                        func.max_frac = Some(n);
                    }
                }
                ("useGrouping", "auto") => func.grouping = true,
                ("useGrouping", "never") => func.grouping = false,
                _ => return Err(bad()),
            }
        }
        Ok(func)
    }
}
