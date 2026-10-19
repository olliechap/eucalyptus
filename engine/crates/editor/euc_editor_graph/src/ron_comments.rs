//! Comments in a domain's RON file, kept through open, edit and save.
//!
//! A domain file is a struct of fields, some of them lists of items (nodes, links). Saving
//! writes the file again from the graph, so the comments a person wrote would be lost. Here
//! each comment is tied to what it belongs to: the file's top or end, a field, an item by a key
//! the domain gives it (a node's id, not its place in the list), or the end of a list. A comment
//! on the same line after an item or field stays at the end of that line. A comment inside an
//! item or a field's value goes just before it. Writing the file puts every comment back at its
//! spot; a comment whose item was deleted goes to the end of that list, so none is lost.

use serde::{Deserialize, Serialize};

/// Where a comment sits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Spot {
    /// Before the file's struct.
    Header,
    /// After it.
    Footer,
    /// Inside the struct, after its last field.
    End,
    /// Before a field, or at the end of its line.
    Field(String),
    /// Before an item of a list field, or at the end of its line.
    Item { list: String, key: String },
    /// Inside a list, after its last item.
    ListEnd(String),
}

/// One comment, with its text as written (`// ...` or `/* ... */`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileComment {
    pub at: Spot,
    pub text: String,
    /// At the end of its line rather than on a line of its own.
    #[serde(default)]
    pub trailing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Open(u8),
    Close(u8),
    Comma,
    Colon,
    Atom,
    Comment,
}

#[derive(Clone, Copy, Debug)]
struct Tok {
    kind: Kind,
    start: usize,
    end: usize,
}

fn tokens(text: &str) -> Vec<Tok> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let atom_byte = |b: u8| !b.is_ascii_whitespace() && !b"()[]{},:\"'".contains(&b) && b != b'/';
    while i < bytes.len() {
        let b = bytes[i];
        let start = i;
        let kind = match b {
            b if b.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                Kind::Comment
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let mut depth = 0;
                while i < bytes.len() {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                Kind::Comment
            }
            b'"' | b'\'' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(bytes.len());
                Kind::Atom
            }
            b'r' if matches!(bytes.get(i + 1), Some(b'"' | b'#')) => {
                // A raw string: r"..." or r#"..."#.
                let mut j = i + 1;
                let mut hashes = 0;
                while bytes.get(j) == Some(&b'#') {
                    hashes += 1;
                    j += 1;
                }
                if bytes.get(j) == Some(&b'"') {
                    j += 1;
                    loop {
                        if j >= bytes.len() {
                            break;
                        }
                        if bytes[j] == b'"'
                            && bytes[j + 1..]
                                .iter()
                                .take(hashes)
                                .filter(|c| **c == b'#')
                                .count()
                                == hashes
                        {
                            j += 1 + hashes;
                            break;
                        }
                        j += 1;
                    }
                    i = j.min(bytes.len());
                } else {
                    i = j;
                }
                Kind::Atom
            }
            b'(' | b'[' | b'{' => {
                i += 1;
                Kind::Open(b)
            }
            b')' | b']' | b'}' => {
                i += 1;
                Kind::Close(b)
            }
            b',' => {
                i += 1;
                Kind::Comma
            }
            b':' => {
                i += 1;
                Kind::Colon
            }
            _ => {
                i += 1;
                while i < bytes.len() && atom_byte(bytes[i]) {
                    i += 1;
                }
                Kind::Atom
            }
        };
        out.push(Tok {
            kind,
            start,
            end: i,
        });
    }
    out
}

#[derive(Debug, Default)]
struct List {
    /// Each item's first and last byte (exclusive), and the end after its comma.
    items: Vec<(usize, usize, usize)>,
    close: usize,
}

#[derive(Debug)]
struct Field {
    name: String,
    start: usize,
    value_start: usize,
    value_end: usize,
    /// After the field's comma, or its value's end.
    after: usize,
    list: Option<List>,
}

#[derive(Debug, Default)]
struct Shape {
    open: Option<usize>,
    close: Option<usize>,
    fields: Vec<Field>,
}

/// Skips one value from `at`: tokens up to a comma or closing bracket at its own level.
/// Returns the index after it and the end byte of its last token.
fn skip_value(toks: &[Tok], mut at: usize) -> (usize, usize) {
    let mut depth = 0usize;
    let mut end = toks.get(at).map_or(0, |t| t.start);
    while let Some(t) = toks.get(at) {
        match t.kind {
            Kind::Open(_) => depth += 1,
            Kind::Close(_) if depth == 0 => break,
            Kind::Close(_) => depth -= 1,
            Kind::Comma if depth == 0 => break,
            _ => {}
        }
        end = t.end;
        at += 1;
    }
    (at, end)
}

fn shape(text: &str) -> Shape {
    let toks: Vec<Tok> = tokens(text)
        .into_iter()
        .filter(|t| t.kind != Kind::Comment)
        .collect();
    let mut shape = Shape::default();
    let Some(open) = toks.iter().position(|t| t.kind == Kind::Open(b'(')) else {
        return shape;
    };
    shape.open = Some(toks[open].start);
    let mut at = open + 1;
    while let Some(t) = toks.get(at) {
        match t.kind {
            Kind::Close(_) => {
                shape.close = Some(t.start);
                break;
            }
            Kind::Atom if toks.get(at + 1).is_some_and(|c| c.kind == Kind::Colon) => {
                let name = text[t.start..t.end].to_string();
                let start = t.start;
                let value_at = at + 2;
                let value_start = toks.get(value_at).map_or(t.end, |v| v.start);
                let list = if toks.get(value_at).map(|v| v.kind) == Some(Kind::Open(b'[')) {
                    let mut list = List::default();
                    let mut i = value_at + 1;
                    while let Some(item) = toks.get(i) {
                        if item.kind == Kind::Close(b']') {
                            list.close = item.start;
                            break;
                        }
                        let (next, end) = skip_value(&toks, i);
                        let after = match toks.get(next) {
                            Some(c) if c.kind == Kind::Comma => c.end,
                            _ => end,
                        };
                        list.items.push((item.start, end, after));
                        i = if toks.get(next).is_some_and(|c| c.kind == Kind::Comma) {
                            next + 1
                        } else {
                            next
                        };
                        if i == next && toks.get(i).map(|c| c.kind) != Some(Kind::Close(b']')) {
                            break;
                        }
                    }
                    Some(list)
                } else {
                    None
                };
                let (next, value_end) = skip_value(&toks, value_at);
                let after = match toks.get(next) {
                    Some(c) if c.kind == Kind::Comma => c.end,
                    _ => value_end,
                };
                shape.fields.push(Field {
                    name,
                    start,
                    value_start,
                    value_end,
                    after,
                    list,
                });
                at = if toks.get(next).is_some_and(|c| c.kind == Kind::Comma) {
                    next + 1
                } else {
                    next
                };
            }
            _ => at += 1,
        }
    }
    shape
}

fn same_line(text: &str, from: usize, to: usize) -> bool {
    from <= to && !text[from..to].contains('\n')
}

/// Every comment in `text` and where it belongs. `key` names a list's item by its place:
/// `key("nodes", 2)` might be the third node's id. An item `key` cannot name keeps its place
/// as its key.
pub fn collect(text: &str, key: impl Fn(&str, usize) -> Option<String>) -> Vec<FileComment> {
    let shape = shape(text);
    let item_key = |list: &str, index: usize| key(list, index).unwrap_or(index.to_string());
    tokens(text)
        .into_iter()
        .filter(|t| t.kind == Kind::Comment)
        .map(|t| {
            let o = t.start;
            let comment = |at: Spot, trailing: bool| FileComment {
                at,
                text: text[t.start..t.end].trim_end().to_string(),
                trailing,
            };
            let (Some(open), Some(close)) = (shape.open, shape.close) else {
                return comment(Spot::Header, false);
            };
            if o < open {
                return comment(Spot::Header, false);
            }
            if o > close {
                return comment(Spot::Footer, false);
            }
            if let Some(f) = shape
                .fields
                .iter()
                .find(|f| f.start <= o && o < f.value_end)
            {
                let Some(list) = f.list.as_ref().filter(|_| o > f.value_start) else {
                    return comment(Spot::Field(f.name.clone()), false);
                };
                if let Some(k) = list.items.iter().position(|i| i.0 <= o && o < i.1) {
                    return comment(
                        Spot::Item {
                            list: f.name.clone(),
                            key: item_key(&f.name, k),
                        },
                        false,
                    );
                }
                let prev = list.items.iter().rposition(|i| i.1 <= o);
                if let Some(p) = prev.filter(|p| same_line(text, list.items[*p].1, o)) {
                    return comment(
                        Spot::Item {
                            list: f.name.clone(),
                            key: item_key(&f.name, p),
                        },
                        true,
                    );
                }
                return match list.items.iter().position(|i| i.0 > o) {
                    Some(n) => comment(
                        Spot::Item {
                            list: f.name.clone(),
                            key: item_key(&f.name, n),
                        },
                        false,
                    ),
                    None => comment(Spot::ListEnd(f.name.clone()), false),
                };
            }
            let prev = shape.fields.iter().rev().find(|f| f.value_end <= o);
            if let Some(p) = prev.filter(|p| same_line(text, p.value_end, o)) {
                return comment(Spot::Field(p.name.clone()), true);
            }
            match shape.fields.iter().find(|f| f.start > o) {
                Some(next) => comment(Spot::Field(next.name.clone()), false),
                None => comment(Spot::End, false),
            }
        })
        .collect()
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |n| n + 1)
}

fn indent_of(text: &str, at: usize) -> &str {
    let start = line_start(text, at);
    let line = &text[start..];
    &line[..line.len() - line.trim_start().len()]
}

/// Puts `comments` back into `text`, a file written from the graph. `index` finds a list's
/// item by its key; an item it cannot find puts the comment at the end of that list.
pub fn insert(
    text: &str,
    comments: &[FileComment],
    index: impl Fn(&str, &str) -> Option<usize>,
) -> String {
    if comments.is_empty() {
        return text.to_string();
    }
    let shape = shape(text);
    let mut out: Vec<(usize, usize, String)> = Vec::new();
    let field = |name: &str| shape.fields.iter().find(|f| f.name == name);
    // Before the line holding `at`, or just before `at` when the line starts with other text.
    // `indent` is the comment's indent when `at` is a closing bracket, whose line is less
    // indented than what it closes; otherwise the comment takes the indent of `at`'s line.
    let before = |at: usize, body: &str, indent: &str, close: bool| -> (usize, String) {
        let start = line_start(text, at);
        let own = &text[start..at];
        match (own.trim().is_empty(), close) {
            (true, true) => (start, format!("{indent}{body}\n")),
            (true, false) => (start, format!("{own}{body}\n")),
            (false, true) => (at, format!("\n{indent}{body}\n{}", indent_of(text, at))),
            (false, false) => (at, format!("\n{indent}{body}\n{indent}")),
        }
    };
    // At the end of the line holding `after`, or on a line of its own when other text follows.
    let trailing = |after: usize, body: &str, indent: &str| -> (usize, String) {
        let end = text[after..].find('\n').map_or(text.len(), |n| after + n);
        if text[after..end].trim().is_empty() {
            (end, format!(" {body}"))
        } else {
            (after, format!(" {body}\n{indent}"))
        }
    };
    let end_of_struct = |body: &str| -> (usize, String) {
        match shape.close {
            Some(close) => {
                let inner = format!("{}    ", indent_of(text, close));
                before(close, body, &inner, true)
            }
            None => (text.len(), format!("\n{body}\n")),
        }
    };
    for (seq, c) in comments.iter().enumerate() {
        let body = c.text.as_str();
        let (at, piece) = match &c.at {
            Spot::Header => (0, format!("{body}\n")),
            Spot::Footer => {
                let sep = if text.ends_with('\n') { "" } else { "\n" };
                (text.len(), format!("{sep}{body}\n"))
            }
            Spot::End => end_of_struct(body),
            Spot::Field(name) => match field(name) {
                Some(f) if c.trailing => trailing(f.after, body, indent_of(text, f.start)),
                Some(f) => before(f.start, body, indent_of(text, f.start), false),
                None => end_of_struct(body),
            },
            Spot::Item { list, key } => {
                let found = field(list).and_then(|f| f.list.as_ref().map(|l| (f, l)));
                match found {
                    Some((f, l)) => {
                        let item = index(list, key).and_then(|k| l.items.get(k));
                        let inner = format!("{}    ", indent_of(text, f.start));
                        match item {
                            Some(item) if c.trailing => trailing(item.2, body, &inner),
                            Some(item) => before(item.0, body, &inner, false),
                            None => before(l.close, body, &inner, true),
                        }
                    }
                    None => end_of_struct(body),
                }
            }
            Spot::ListEnd(list) => {
                match field(list).and_then(|f| f.list.as_ref().map(|l| (f, l))) {
                    Some((f, l)) => {
                        let inner = format!("{}    ", indent_of(text, f.start));
                        before(l.close, body, &inner, true)
                    }
                    None => end_of_struct(body),
                }
            }
        };
        out.push((at, seq, piece));
    }
    out.sort_by_key(|(at, seq, _)| (*at, *seq));
    let mut result =
        String::with_capacity(text.len() + out.iter().map(|o| o.2.len()).sum::<usize>());
    let mut from = 0;
    for (at, _, piece) in out {
        result.push_str(&text[from..at]);
        result.push_str(&piece);
        from = at;
    }
    result.push_str(&text[from..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const HAND: &str = r#"// The top.
// Two lines of it.
(
    version: 1, // which format
    /* the nodes */
    nodes: [
        // first
        (id: 7, name: "a // not a comment"),
        (id: 9, /* inside */ name: "b"), // after b
        // at the end of the nodes
    ],
    links: [],
    // the last word
)
// below
"#;

    /// The same file as the graph writes it, with the nodes reordered.
    const WRITTEN: &str = r#"(
    version: 1,
    nodes: [
        (
            id: 9,
            name: "b",
        ),
        (
            id: 7,
            name: "a // not a comment",
        ),
    ],
    links: [],
)
"#;

    fn key(list: &str, index: usize) -> Option<String> {
        (list == "nodes").then(|| ["7", "9"][index].to_string())
    }

    #[test]
    fn every_comment_finds_its_spot_and_strings_are_not_comments() {
        let found = collect(HAND, key);
        let spots: Vec<(&Spot, &str, bool)> = found
            .iter()
            .map(|c| (&c.at, c.text.as_str(), c.trailing))
            .collect();
        let item = |k: &str| Spot::Item {
            list: "nodes".into(),
            key: k.into(),
        };
        assert_eq!(
            spots,
            vec![
                (&Spot::Header, "// The top.", false),
                (&Spot::Header, "// Two lines of it.", false),
                (&Spot::Field("version".into()), "// which format", true),
                (&Spot::Field("nodes".into()), "/* the nodes */", false),
                (&item("7"), "// first", false),
                (&item("9"), "/* inside */", false),
                (&item("9"), "// after b", true),
                (
                    &Spot::ListEnd("nodes".into()),
                    "// at the end of the nodes",
                    false
                ),
                (&Spot::End, "// the last word", false),
                (&Spot::Footer, "// below", false),
            ]
        );
    }

    #[test]
    fn comments_go_back_to_their_items_wherever_the_items_moved() {
        let found = collect(HAND, key);
        let written = insert(WRITTEN, &found, |list, key| {
            (list == "nodes").then(|| ["9", "7"].iter().position(|k| *k == key))?
        });
        for c in &found {
            assert!(written.contains(&c.text), "{} is kept", c.text);
        }
        // Reading the written file finds the same comments at the same spots.
        let again = collect(&written, |list, index| {
            (list == "nodes").then(|| ["9", "7"][index].to_string())
        });
        let mut a = found.clone();
        let mut b = again.clone();
        a.sort_by(|x, y| x.text.cmp(&y.text));
        b.sort_by(|x, y| x.text.cmp(&y.text));
        assert_eq!(a, b, "{written}");
        assert!(written.starts_with("// The top.\n// Two lines of it.\n("));
        assert!(written.contains("    version: 1, // which format\n"));
        assert!(written.contains("        // first\n        (\n            id: 7,"));
        assert!(written.ends_with(")\n// below\n"));
        // Writing it a second time changes nothing.
        let twice = insert(WRITTEN, &again, |list, key| {
            (list == "nodes").then(|| ["9", "7"].iter().position(|k| *k == key))?
        });
        assert_eq!(twice, written);
    }

    #[test]
    fn a_comment_whose_item_is_gone_moves_to_the_end_of_its_list() {
        let comments = vec![FileComment {
            at: Spot::Item {
                list: "nodes".into(),
                key: "42".into(),
            },
            text: "// the deleted node".into(),
            trailing: false,
        }];
        let written = insert(WRITTEN, &comments, |_, _| None);
        assert!(
            written.contains("        ),\n        // the deleted node\n    ],"),
            "{written}"
        );
        let empty = insert("(\n    nodes: [],\n)\n", &comments, |_, _| None);
        assert!(empty.contains("// the deleted node"));
        assert_eq!(
            collect(&empty, |_, _| None)[0].at,
            Spot::ListEnd("nodes".into()),
            "{empty}"
        );
    }
}
