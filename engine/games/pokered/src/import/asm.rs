//! Reads the disassembly's source as lines of labels, macros and arguments. Only what the
//! importer needs: data tables written with macros (`db`, `dw`, `map_const`, `text`), never
//! code.

use std::collections::HashMap;

/// One line of source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    /// A global label on this line (`Name:` or `Name::`), without the colons.
    pub label: Option<String>,
    /// A local label (`.Name:`), with its dot.
    pub local: Option<String>,
    /// The macro or directive, as written (`db`, `text`, `map_const`, `INCBIN`).
    pub op: String,
    /// Its arguments, split on commas outside strings, trimmed.
    pub args: Vec<String>,
}

impl Line {
    pub fn arg(&self, i: usize) -> &str {
        self.args.get(i).map(String::as_str).unwrap_or("")
    }
}

/// Splits source into lines: comments dropped, `\` continuations joined.
pub fn parse(src: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut pending = String::new();
    for raw in src.lines() {
        let text = strip_comment(raw);
        let trimmed_end = text.trim_end();
        if let Some(cont) = trimmed_end.strip_suffix('\\') {
            pending.push_str(cont);
            pending.push(' ');
            continue;
        }
        pending.push_str(trimmed_end);
        let line = std::mem::take(&mut pending);
        if let Some(parsed) = parse_line(&line) {
            out.push(parsed);
        }
    }
    out
}

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_str = !in_str,
            ';' if !in_str => return &line[..i],
            _ => {}
        }
    }
    line
}

fn parse_line(line: &str) -> Option<Line> {
    if line.trim().is_empty() {
        return None;
    }
    let mut out = Line::default();
    let mut rest = line;
    // A label starts in the first column.
    if !line.starts_with(char::is_whitespace) {
        let end = line
            .find(':')
            .filter(|&i| !line[..i].contains(char::is_whitespace));
        match end {
            Some(i) => {
                let name = &line[..i];
                if let Some(local) = name.strip_prefix('.') {
                    out.local = Some(format!(".{local}"));
                } else {
                    out.label = Some(name.to_string());
                }
                rest = line[i..].trim_start_matches(':');
            }
            None => {
                // A directive at column 0, such as `MACRO name` or `DEF X EQU 1`.
            }
        }
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(out);
    }
    let (op, args) = match rest.find(char::is_whitespace) {
        Some(i) => (&rest[..i], rest[i..].trim()),
        None => (rest, ""),
    };
    out.op = op.to_string();
    out.args = split_args(args);
    Some(out)
}

/// Splits on commas outside double quotes.
pub fn split_args(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    if args.trim().is_empty() {
        return out;
    }
    let mut cur = String::new();
    let mut in_str = false;
    for c in args.chars() {
        match c {
            '"' => {
                in_str = !in_str;
                cur.push(c);
            }
            ',' if !in_str => out.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// The text inside a quoted argument, or the argument as it is.
pub fn unquote(arg: &str) -> &str {
    arg.trim()
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(arg.trim())
}

/// A number in any of the disassembly's forms: `12`, `-5`, `$1f`, `%0101`.
pub fn number(arg: &str) -> Option<i64> {
    let s = arg.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, s),
    };
    let v = if let Some(hex) = s.strip_prefix('$') {
        i64::from_str_radix(hex, 16).ok()?
    } else if let Some(bin) = s.strip_prefix('%') {
        i64::from_str_radix(bin, 2).ok()?
    } else {
        s.parse().ok()?
    };
    Some(if neg { -v } else { v })
}

/// Every global label in `lines` with the lines under it, up to the next global label.
/// A label alone on its line followed directly by another (shared data, as in
/// `RedsHouse1_Coll::` then `RedsHouse2_Coll::`) gets the lines of the next.
pub fn label_bodies(lines: &[Line]) -> HashMap<String, Vec<Line>> {
    let mut out: HashMap<String, Vec<Line>> = HashMap::new();
    let mut waiting: Vec<String> = Vec::new();
    let mut body: Vec<Line> = Vec::new();
    let flush =
        |out: &mut HashMap<String, Vec<Line>>, waiting: &mut Vec<String>, body: &mut Vec<Line>| {
            if !body.is_empty() || !waiting.is_empty() {
                for name in waiting.drain(..) {
                    out.insert(name, body.clone());
                }
                body.clear();
            }
        };
    for line in lines {
        if let Some(label) = &line.label {
            if !body.is_empty() {
                flush(&mut out, &mut waiting, &mut body);
            }
            waiting.push(label.clone());
            if !line.op.is_empty() {
                let mut l = line.clone();
                l.label = None;
                body.push(l);
            }
        } else {
            body.push(line.clone());
        }
    }
    flush(&mut out, &mut waiting, &mut body);
    out
}

/// The lines under local label `name` in `body`, up to the next local label.
pub fn local_body<'a>(body: &'a [Line], name: &str) -> &'a [Line] {
    let Some(start) = body.iter().position(|l| l.local.as_deref() == Some(name)) else {
        return &[];
    };
    let mut end = start + 1;
    while end < body.len() && body[end].local.is_none() {
        end += 1;
    }
    let first = if body[start].op.is_empty() {
        start + 1
    } else {
        start
    };
    &body[first.min(end)..end]
}

/// Constants from `const_def` / `const` / `const_next` / `const_skip` lines, in order, with
/// their values.
pub fn consts(lines: &[Line]) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    let mut value = 0i64;
    let mut step = 1i64;
    for line in lines {
        match line.op.as_str() {
            "const_def" => {
                value = line.args.first().and_then(|a| number(a)).unwrap_or(0);
                step = line.args.get(1).and_then(|a| number(a)).unwrap_or(1);
            }
            "const" | "const_export" => {
                out.push((line.arg(0).to_string(), value));
                value += step;
            }
            "const_skip" => value += step * line.args.first().and_then(|a| number(a)).unwrap_or(1),
            "const_next" => value = line.args.first().and_then(|a| number(a)).unwrap_or(value),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_into_labels_ops_and_args() {
        let src = "Name::  INCBIN \"a,b.2bpp\" ; comment\n\
                   .Local:\n\
                   \tdb  1, $1f, %11 ; x\n\
                   \ttmhm A, B, \\\n\
                   \t     C\n\
                   MACRO foo\n";
        let lines = parse(src);
        assert_eq!(lines[0].label.as_deref(), Some("Name"));
        assert_eq!(lines[0].op, "INCBIN");
        assert_eq!(unquote(lines[0].arg(0)), "a,b.2bpp");
        assert_eq!(lines[1].local.as_deref(), Some(".Local"));
        assert_eq!(lines[2].args, ["1", "$1f", "%11"]);
        assert_eq!(lines[3].args, ["A", "B", "C"]);
        assert_eq!(lines[4].op, "MACRO");
        assert_eq!(number("$1f"), Some(31));
        assert_eq!(number("-5"), Some(-5));
        assert_eq!(number("%11"), Some(3));
    }

    #[test]
    fn shared_labels_get_the_same_body() {
        let lines = parse("A::\nB::\n\tdb 1\nC::\n\tdb 2\n");
        let bodies = label_bodies(&lines);
        assert_eq!(bodies["A"], bodies["B"]);
        assert_eq!(bodies["B"][0].args, ["1"]);
        assert_eq!(bodies["C"][0].args, ["2"]);
    }

    #[test]
    fn constants_count_up() {
        let lines = parse("\tconst_def\n\tconst A\n\tconst B\n\tconst_next 20\n\tconst C\n");
        assert_eq!(
            consts(&lines),
            [
                ("A".to_string(), 0),
                ("B".to_string(), 1),
                ("C".to_string(), 20)
            ]
        );
    }
}
