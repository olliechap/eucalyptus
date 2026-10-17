//! A [`Value`] as RON text and back, written the same way every time.
//!
//! Actor files must give small, stable diffs (invariant 4), so the writer is canonical: struct
//! fields keep their order, map keys are sorted by the caller, floats print as the shortest text
//! that reads back to the same bits, and indentation is fixed. The reader takes the subset the
//! writer produces, so `read(write(v)) == v` for every value the editor stores and
//! `write(read(text)) == text` for every file it wrote.
//!
//! | Value | Text |
//! |---|---|
//! | `Struct { name, fields }` | `Name(field: value, ...)`, or `(field: value)` without a name |
//! | `Enum { variant, Unit }` | `Variant` |
//! | `Enum { variant, payload }` | `Variant(payload)` |
//! | `List` | `[a, b]` |
//! | `Str` | `"text"` with `\"`, `\\`, `\n`, `\t` and `\u{..}` escapes |
//! | `I32`, `I64` | `12`, `-3` (read back as `I64`) |
//! | `F32`, `F64` | `1.0`, `0.25`, `1e-7`, `inf`, `NaN` (read back as `F64`) |
//! | `Bool` | `true`, `false` |
//! | `Unit` | `()` |
//!
//! Number kinds a component declares (`F32`, `I32`) come back through
//! [`crate::component::conform`].

use mer_reflect::Value;

/// Why a file did not read.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("line {line}, column {column}: {message}")]
pub struct RonError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// Writes `value` as indented RON.
pub fn write(value: &Value) -> String {
    let mut out = String::new();
    write_value(value, 0, &mut out);
    out
}

/// A float as the shortest text that reads back to the same `f64`.
pub fn float_text(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let text = format!("{v:?}");
    if text.contains('.') || text.contains('e') || text.contains("inf") {
        text
    } else {
        format!("{text}.0")
    }
}

fn indent(level: usize, out: &mut String) {
    for _ in 0..level {
        out.push_str("    ");
    }
}

/// True when the value fits on one line: no structs or lists inside lists of structs.
fn is_flat(value: &Value) -> bool {
    match value {
        Value::List(items) => items.len() <= 8 && items.iter().all(is_scalar),
        Value::Struct { fields, .. } => fields.is_empty(),
        Value::Enum { payload, .. } => is_flat(payload),
        _ => true,
    }
}

fn is_scalar(value: &Value) -> bool {
    !matches!(
        value,
        Value::List(_) | Value::Struct { .. } | Value::Enum { .. }
    ) || matches!(value, Value::Enum { payload, .. } if matches!(**payload, Value::Unit))
}

fn write_value(value: &Value, level: usize, out: &mut String) {
    match value {
        Value::Unit => out.push_str("()"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::I32(v) => out.push_str(&v.to_string()),
        Value::I64(v) => out.push_str(&v.to_string()),
        Value::F32(v) => out.push_str(&float_text(f64::from(*v))),
        Value::F64(v) => out.push_str(&float_text(*v)),
        Value::Str(text) => write_str(text, out),
        Value::List(items) => {
            if items.is_empty() {
                out.push_str("[]");
            } else if is_flat(value) {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write_value(item, level, out);
                }
                out.push(']');
            } else {
                out.push_str("[\n");
                for item in items {
                    indent(level + 1, out);
                    write_value(item, level + 1, out);
                    out.push_str(",\n");
                }
                indent(level, out);
                out.push(']');
            }
        }
        Value::Struct { name, fields } => {
            out.push_str(name);
            if fields.is_empty() {
                out.push_str("()");
                return;
            }
            out.push_str("(\n");
            for (field, item) in fields {
                indent(level + 1, out);
                out.push_str(field);
                out.push_str(": ");
                write_value(item, level + 1, out);
                out.push_str(",\n");
            }
            indent(level, out);
            out.push(')');
        }
        Value::Enum { variant, payload } => {
            out.push_str(variant);
            if !matches!(**payload, Value::Unit) {
                out.push('(');
                write_value(payload, level, out);
                out.push(')');
            }
        }
    }
}

fn write_str(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// True when `text` can be a field or type name in the files: a letter, `_` or `@`, then
/// letters, digits, `_`, `@`, `.` and `::`, as in `Transform` or `game.Spinner`.
pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    if !chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '@')
    {
        return false;
    }
    let rest = text.replace("::", "");
    !text.ends_with(':')
        && rest
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '@' || c == '.')
}

/// Reads one value from RON text. Comments (`//` and `/* */`) are skipped.
pub fn read(text: &str) -> Result<Value, RonError> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        at: 0,
    };
    let value = parser.value(0)?;
    parser.skip_space()?;
    if parser.at < parser.chars.len() {
        return Err(parser.error("unexpected text after the value"));
    }
    Ok(value)
}

/// Deep enough for any file the editor writes; deeper input is refused, not overflowed.
const MAX_DEPTH: usize = 64;

struct Parser {
    chars: Vec<char>,
    at: usize,
}

impl Parser {
    fn error(&self, message: impl Into<String>) -> RonError {
        let mut line = 1;
        let mut column = 1;
        for c in self.chars.iter().take(self.at) {
            if *c == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        RonError {
            line,
            column,
            message: message.into(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn skip_space(&mut self) -> Result<(), RonError> {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => self.at += 1,
                Some('/') if self.chars.get(self.at + 1) == Some(&'/') => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                Some('/') if self.chars.get(self.at + 1) == Some(&'*') => {
                    self.at += 2;
                    loop {
                        match self.peek() {
                            None => return Err(self.error("a comment is not closed")),
                            Some('*') if self.chars.get(self.at + 1) == Some(&'/') => {
                                self.at += 2;
                                break;
                            }
                            _ => self.at += 1,
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn expect(&mut self, wanted: char) -> Result<(), RonError> {
        self.skip_space()?;
        if self.peek() == Some(wanted) {
            self.at += 1;
            Ok(())
        } else {
            Err(self.error(format!("expected `{wanted}`")))
        }
    }

    fn ident(&mut self) -> String {
        let start = self.at;
        loop {
            match self.peek() {
                Some(c) if c.is_alphanumeric() || c == '_' || c == '@' || c == '.' => self.at += 1,
                Some(':') if self.chars.get(self.at + 1) == Some(&':') => self.at += 2,
                _ => break,
            }
        }
        self.chars[start..self.at].iter().collect()
    }

    /// After `(`: true when the next tokens are `ident :`, so this is a struct body.
    fn struct_ahead(&mut self) -> Result<bool, RonError> {
        self.skip_space()?;
        let save = self.at;
        if self.peek() == Some(')') {
            return Ok(true);
        }
        let name = self.ident();
        self.skip_space()?;
        let is_field = !name.is_empty() && self.peek() == Some(':');
        self.at = save;
        Ok(is_field)
    }

    fn fields(&mut self, depth: usize) -> Result<Vec<(String, Value)>, RonError> {
        let mut fields = Vec::new();
        loop {
            self.skip_space()?;
            if self.peek() == Some(')') {
                self.at += 1;
                return Ok(fields);
            }
            let name = self.ident();
            if name.is_empty() {
                return Err(self.error("expected a field name"));
            }
            self.expect(':')?;
            let value = self.value(depth + 1)?;
            if fields.iter().any(|(n, _)| *n == name) {
                return Err(self.error(format!("field `{name}` appears twice")));
            }
            fields.push((name, value));
            self.skip_space()?;
            match self.peek() {
                Some(',') => self.at += 1,
                Some(')') => {}
                _ => return Err(self.error("expected `,` or `)`")),
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, RonError> {
        if depth > MAX_DEPTH {
            return Err(self.error("the value nests too deeply"));
        }
        self.skip_space()?;
        match self.peek() {
            None => Err(self.error("expected a value")),
            Some('"') => self.string().map(Value::Str),
            Some('[') => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_space()?;
                    if self.peek() == Some(']') {
                        self.at += 1;
                        return Ok(Value::List(items));
                    }
                    items.push(self.value(depth + 1)?);
                    self.skip_space()?;
                    match self.peek() {
                        Some(',') => self.at += 1,
                        Some(']') => {}
                        _ => return Err(self.error("expected `,` or `]`")),
                    }
                }
            }
            Some('(') => {
                self.at += 1;
                self.skip_space()?;
                if self.peek() == Some(')') {
                    // `()` is the unit value; an empty anonymous struct reads back as it too.
                    self.at += 1;
                    return Ok(Value::Unit);
                }
                if self.struct_ahead()? {
                    let fields = self.fields(depth)?;
                    Ok(Value::Struct {
                        name: String::new(),
                        fields,
                    })
                } else {
                    // `()` is handled by struct_ahead; anything else here is a tuple, which the
                    // editor never writes.
                    Err(self.error("tuples are not supported; use a list `[..]`"))
                }
            }
            Some(c) if c == '-' || c == '+' || c.is_ascii_digit() || c == '.' => self.number(),
            Some(c) if c.is_alphabetic() || c == '_' => {
                let name = self.ident();
                match name.as_str() {
                    "true" => return Ok(Value::Bool(true)),
                    "false" => return Ok(Value::Bool(false)),
                    "inf" => return Ok(Value::F64(f64::INFINITY)),
                    "NaN" => return Ok(Value::F64(f64::NAN)),
                    _ => {}
                }
                self.skip_space()?;
                if self.peek() != Some('(') {
                    return Ok(Value::Enum {
                        variant: name,
                        payload: Box::new(Value::Unit),
                    });
                }
                self.at += 1;
                if self.struct_ahead()? {
                    let fields = self.fields(depth)?;
                    return Ok(Value::Struct { name, fields });
                }
                let payload = self.value(depth + 1)?;
                self.expect(')')?;
                Ok(Value::Enum {
                    variant: name,
                    payload: Box::new(payload),
                })
            }
            Some(c) => Err(self.error(format!("unexpected `{c}`"))),
        }
    }

    fn string(&mut self) -> Result<String, RonError> {
        self.at += 1;
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err(self.error("a string is not closed")),
                Some('"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some('\\') => {
                    self.at += 1;
                    let escaped = self
                        .peek()
                        .ok_or_else(|| self.error("a string ends in `\\`"))?;
                    self.at += 1;
                    match escaped {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        '0' => out.push('\0'),
                        'u' => {
                            self.expect('{')?;
                            let start = self.at;
                            while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                                self.at += 1;
                            }
                            let hex: String = self.chars[start..self.at].iter().collect();
                            self.expect('}')?;
                            let c = u32::from_str_radix(&hex, 16)
                                .ok()
                                .and_then(char::from_u32)
                                .ok_or_else(|| self.error("a bad `\\u{..}` escape"))?;
                            out.push(c);
                        }
                        other => return Err(self.error(format!("unknown escape `\\{other}`"))),
                    }
                }
                Some(c) => {
                    out.push(c);
                    self.at += 1;
                }
            }
        }
    }

    fn number(&mut self) -> Result<Value, RonError> {
        let start = self.at;
        if matches!(self.peek(), Some('-' | '+')) {
            self.at += 1;
        }
        if self.chars[self.at..].starts_with(&['i', 'n', 'f']) {
            self.at += 3;
            let negative = self.chars[start] == '-';
            return Ok(Value::F64(if negative {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }));
        }
        let mut float = false;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '_' {
                self.at += 1;
            } else if c == '.' || c == 'e' || c == 'E' {
                float = true;
                self.at += 1;
                if (c == 'e' || c == 'E') && matches!(self.peek(), Some('-' | '+')) {
                    self.at += 1;
                }
            } else {
                break;
            }
        }
        let text: String = self.chars[start..self.at]
            .iter()
            .filter(|c| **c != '_')
            .collect();
        if float {
            text.parse::<f64>()
                .map(Value::F64)
                .map_err(|_| self.error(format!("`{text}` is not a number")))
        } else {
            text.parse::<i64>()
                .map(Value::I64)
                .or_else(|_| {
                    // Hashes and GUIDs above i64::MAX are stored as their bit pattern.
                    text.parse::<u64>().map(|v| Value::I64(v as i64))
                })
                .map_err(|_| self.error(format!("`{text}` is not a whole number")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(name: &str, fields: Vec<(&str, Value)>) -> Value {
        Value::Struct {
            name: name.into(),
            fields: fields
                .into_iter()
                .map(|(n, v)| (n.to_string(), v))
                .collect(),
        }
    }

    #[test]
    fn values_round_trip_exactly() {
        let value = s(
            "Actor",
            vec![
                ("guid", Value::I64(-6_148_914_691_236_517_206)),
                ("name", Value::Str("Crate \"A\"\n\\ ünï".into())),
                (
                    "position",
                    Value::List(vec![Value::F64(0.1), Value::F64(-1e-7), Value::F64(1.0e15)]),
                ),
                ("on", Value::Bool(true)),
                ("nothing", Value::Unit),
                (
                    "shape",
                    Value::Enum {
                        variant: "Box".into(),
                        payload: Box::new(Value::Unit),
                    },
                ),
                (
                    "parent",
                    Value::Enum {
                        variant: "Some".into(),
                        payload: Box::new(Value::I64(7)),
                    },
                ),
                ("empty", s("Marker", vec![])),
                ("anon", s("", vec![("a", Value::List(vec![]))])),
                (
                    "nested",
                    Value::List(vec![s("T", vec![("x", Value::F64(f64::INFINITY))])]),
                ),
            ],
        );
        let text = write(&value);
        let back = read(&text).unwrap();
        assert!(mer_reflect::patch::same(&back, &value), "{text}");
        assert_eq!(write(&back), text);
    }

    #[test]
    fn floats_keep_their_bits() {
        for v in [0.1, 1.0 / 3.0, -2.5e-300, 123456.789, 0.0, -0.0, 1e21] {
            let text = float_text(v);
            let Value::F64(back) = read(&text).unwrap() else {
                panic!("{text}")
            };
            assert_eq!(back.to_bits(), v.to_bits(), "{text}");
        }
    }

    #[test]
    fn bad_text_is_an_error_not_a_panic() {
        for text in [
            "",
            "(",
            "Foo(a: 1, a: 2)",
            "[1, 2",
            "\"open",
            "(1, 2)",
            "@",
            "Foo(a 1)",
            "1.2.3",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
        let deep = "[".repeat(200) + &"]".repeat(200);
        assert!(read(&deep).is_err());
        let commented = "// hi\nFoo( /* x */ a: 1, )";
        assert!(read(commented).is_ok());
    }
}
