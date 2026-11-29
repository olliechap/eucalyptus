//! `xtask check-deps`' decoded-count reservation check (TERR-30): a decoder does not reserve
//! memory for a count it has just read from its input before checking that count.
//!
//! Saves, mods, cooked files and downloads are untrusted. A reader that reads a `u32` count
//! and passes it straight to `Vec::with_capacity` reserves what the count claims, not what the
//! bytes hold: a 1 MB `MTED` log claiming a million edits reserved about 100 MB before its
//! first tag failed. The fix is to check the count against the bytes left (at the smallest
//! encoded item) or a hard cap first, and to reserve no more than the bytes left hold.
//!
//! This check reads the source and refuses one shape: a `let` that binds a name to a value
//! read from input (a 32- or 64-bit reader call such as `r.u32()?`, or `from_le_bytes`, with
//! a `?` on the line; an 8- or 16-bit count is capped by its type), followed within a few lines by `with_capacity(name)`,
//! `reserve(name)`, `reserve_exact(name)`, `resize(name, ..)` or `vec![..; name]`, with no line
//! between that compares the name (`name >`, `< name`, `!=`, `==`) or calls `min(`. A read
//! passed straight in (`with_capacity(r.u32()? as usize)`) is refused too.
//!
//! It is text, not a parser: it does not follow a count through a struct field or a helper,
//! so it catches the pattern as it is usually written, not every way to write it. A site it
//! gets wrong goes in [`ALLOWED`] with why; each entry must still match, so the list shrinks.
//! It skips `tests/` and `benches/` folders, whose inputs are their own.

use std::path::{Path, PathBuf};

/// Sites the check passes, as (path under `engine/`, the name, why). Each entry must still
/// match a site, or the check fails.
pub const ALLOWED: &[(&str, &str, &str)] = &[];

/// How many lines after the `let` an allocation still counts as fed by it.
const WINDOW: usize = 12;

/// Calls that read a value from input. An 8- or 16-bit read is left out: its type caps the
/// count at 65,535, which is the reader's own cap to choose.
const READS: &[&str] = &[
    ".u32()",
    ".u64()",
    ".i32()",
    ".i64()",
    ".varint()",
    ".read_u32()",
    ".read_u64()",
    ".read_varint()",
    "from_le_bytes(",
    "from_be_bytes(",
];

/// Allocations sized by their first argument (`vec![x; n]` is read apart).
const ALLOCS: &[&str] = &["with_capacity(", ".reserve(", ".reserve_exact(", ".resize("];

/// One refused site.
#[derive(Debug, PartialEq)]
pub struct Finding {
    /// Path under `engine/`, with `/` separators.
    pub path: String,
    /// 1-based line of the allocation.
    pub line: usize,
    /// The count's name, or the read itself when it is passed straight in.
    pub name: String,
}

/// Checks `crates/` and `xtask/` under `engine`. Returns how many files it read, or every site
/// it refuses and every [`ALLOWED`] entry that no longer matches.
pub fn check_reservations(engine: &Path) -> Result<usize, String> {
    let mut files = Vec::new();
    for dir in ["crates", "xtask"] {
        collect(&engine.join(dir), &mut files)
            .map_err(|err| format!("reservation check: {err}"))?;
    }
    files.sort();
    let mut found = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(engine)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        // This file holds the shapes it looks for, as test text.
        if rel == "xtask/src/reserve_guard.rs" {
            continue;
        }
        let text =
            std::fs::read_to_string(file).map_err(|err| format!("{}: {err}", file.display()))?;
        found.extend(check_file(&rel, &text));
    }
    let mut used = vec![false; ALLOWED.len()];
    let mut refused = Vec::new();
    for f in found {
        match ALLOWED
            .iter()
            .position(|(p, name, _)| *p == f.path && *name == f.name)
        {
            Some(i) => used[i] = true,
            None => refused.push(format!(
                "engine/{}:{}: memory reserved for `{}`, read from input and not checked first",
                f.path, f.line, f.name
            )),
        }
    }
    for (i, (path, name, _)) in ALLOWED.iter().enumerate() {
        if !used[i] {
            refused.push(format!(
                "allow-list entry ({path}, {name}) matches nothing: remove it from \
                 xtask/src/reserve_guard.rs"
            ));
        }
    }
    if refused.is_empty() {
        Ok(files.len())
    } else {
        Err(format!(
            "reservation check failed (TERR-30): check a decoded count against the bytes left \
             (at the smallest encoded item) or a hard cap before reserving for it.\n  {}",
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
            if name != "target" && name != ".git" && name != "tests" && name != "benches" {
                collect(&path, files)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

/// Whether `line` reads a value from input and can fail (`?`).
fn reads_input(line: &str) -> bool {
    line.contains('?') && READS.iter().any(|r| line.contains(r))
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Whether `name` occurs in `text` as a whole word.
fn word_at(text: &str, name: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find(name) {
        let at = from + i;
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        if !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char) {
            out.push(at);
        }
        from = at + name.len();
    }
    out
}

/// Whether `line` compares `name` or clamps something with `min(`.
fn checks(line: &str, name: &str) -> bool {
    if line.contains("min(") {
        return true;
    }
    word_at(line, name).into_iter().any(|at| {
        let before = line[..at].trim_end();
        let after = line[at + name.len()..].trim_start();
        let after = after.strip_prefix("as usize").unwrap_or(after).trim_start();
        ["<", ">", "!=", "=="]
            .iter()
            .any(|op| after.starts_with(op) || before.ends_with(op))
            && !after.starts_with("=>")
            && !after.starts_with("->")
    })
}

/// The names a `let` on `line` binds to a read, if it reads input.
fn bound_read(line: &str) -> Vec<String> {
    let t = line.trim_start();
    let Some(rest) = t.strip_prefix("let ") else {
        return Vec::new();
    };
    let Some(eq) = rest.find('=') else {
        return Vec::new();
    };
    let (pattern, value) = (&rest[..eq], &rest[eq + 1..]);
    if !reads_input(value) {
        return Vec::new();
    }
    pattern
        .split(|c: char| !is_ident_char(c))
        .filter(|w| !w.is_empty() && *w != "mut" && *w != "_" && !w.starts_with(char::is_numeric))
        .filter(|w| {
            w.chars()
                .next()
                .is_some_and(|c| c.is_lowercase() || c == '_')
        })
        .map(str::to_owned)
        .collect()
}

/// The size argument of each allocation on `line`: the text of the first argument, or what
/// follows `;` in a `vec![x; n]`.
fn alloc_sizes(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for alloc in ALLOCS {
        let mut from = 0;
        while let Some(i) = line[from..].find(alloc) {
            let start = from + i + alloc.len();
            out.push(first_arg(&line[start..]));
            from = start;
        }
    }
    let mut from = 0;
    while let Some(i) = line[from..].find("vec![") {
        let start = from + i + 5;
        let body = first_arg_until(&line[start..], ']');
        if let Some(semi) = body.rfind(';') {
            out.push(body[semi + 1..].trim().to_owned());
        }
        from = start;
    }
    out
}

fn first_arg(text: &str) -> String {
    let arg = first_arg_until(text, ')');
    match arg.find(',') {
        Some(comma) if !arg[..comma].contains('(') => arg[..comma].trim().to_owned(),
        _ => arg.trim().to_owned(),
    }
}

/// `text` up to the `close` that ends the bracket it starts inside.
fn first_arg_until(text: &str, close: char) -> String {
    let mut depth = 0i32;
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            c if c == close && depth == 0 => return text[..i].to_owned(),
            _ => {}
        }
    }
    text.to_owned()
}

/// The bare name a size argument is, if it is one (`n`, `n as usize`, `usize::from(n)`).
fn size_name(arg: &str) -> Option<&str> {
    let arg = arg.trim();
    let arg = arg.strip_suffix("as usize").unwrap_or(arg).trim();
    let arg = arg
        .strip_prefix("usize::from(")
        .and_then(|a| a.strip_suffix(')'))
        .unwrap_or(arg)
        .trim();
    (!arg.is_empty() && arg.chars().all(is_ident_char) && !arg.starts_with(char::is_numeric))
        .then_some(arg)
}

/// Every refused site in one file. `path` is relative to `engine/`.
pub fn check_file(path: &str, text: &str) -> Vec<Finding> {
    if !ALLOCS.iter().any(|a| text.contains(a)) && !text.contains("vec![") {
        return Vec::new();
    }
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.find("//").map_or(l, |c| &l[..c]))
        .collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        for arg in alloc_sizes(line) {
            if reads_input(&arg) {
                out.push(Finding {
                    path: path.to_owned(),
                    line: i + 1,
                    name: arg.clone(),
                });
                continue;
            }
            let Some(name) = size_name(&arg) else {
                continue;
            };
            // The nearest `let` above that binds the name.
            let first = i.saturating_sub(WINDOW);
            let Some(j) = (first..=i).rev().find(|&j| {
                lines[j].trim_start().starts_with("let ")
                    && lines[j]
                        .trim_start()
                        .strip_prefix("let ")
                        .and_then(|r| r.split('=').next())
                        .is_some_and(|p| !word_at(p, name).is_empty())
            }) else {
                continue;
            };
            if !bound_read(lines[j]).iter().any(|n| n == name) {
                continue;
            }
            let value = lines[j].split_once('=').map_or("", |(_, v)| v);
            if checks(value, name) || lines[j + 1..i].iter().any(|l| checks(l, name)) {
                continue;
            }
            out.push(Finding {
                path: path.to_owned(),
                line: i + 1,
                name: name.to_owned(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<(String, usize)> {
        check_file("x.rs", text)
            .into_iter()
            .map(|f| (f.name, f.line))
            .collect()
    }

    #[test]
    fn an_unchecked_count_feeding_a_reservation_is_found() {
        let text = "
fn decode(r: &mut Reader) -> Result<Vec<u32>, E> {
    let count = r.u32()? as usize;
    let mut out = Vec::with_capacity(count);
    let n = r.u64()? as usize;
    let mut raw = vec![0u8; n];
    let small = usize::from(r.u16()?);
    let mut fine = Vec::with_capacity(small);
    let len = u32::from_le_bytes(take(4)?.try_into().unwrap());
    out.reserve(len as usize);
    let direct = Vec::<u8>::with_capacity(r.u32()? as usize);
    Ok(out)
}
";
        assert_eq!(
            names(text),
            vec![
                ("count".to_owned(), 4),
                ("n".to_owned(), 6),
                ("len".to_owned(), 10),
                ("r.u32()? as usize".to_owned(), 11),
            ]
        );
    }

    #[test]
    fn a_checked_or_capped_count_passes() {
        let text = "
fn decode(r: &mut Reader) -> Result<Vec<u32>, E> {
    let count = r.u32()? as usize;
    if count > r.left() / 4 {
        return Err(bad());
    }
    let mut out = Vec::with_capacity(count);
    let n = r.count(4)?;
    let mut more = Vec::with_capacity(n);
    let k = r.u16()? as usize;
    let mut capped = Vec::with_capacity(k.min(left / 8));
    let m = r.u32()? as usize;
    if MAX < m { return Err(bad()); }
    let mut a = vec![0; m];
    let len = items.len();
    let mut b = Vec::with_capacity(len);
    Ok(out)
}
";
        assert_eq!(names(text), Vec::<(String, usize)>::new());
    }

    #[test]
    fn a_count_far_above_its_allocation_or_in_a_comment_is_not_followed() {
        let mut text = String::from("fn f(r: &mut R) {\n    let count = r.u32()? as usize;\n");
        for _ in 0..WINDOW + 1 {
            text.push_str("    step();\n");
        }
        text.push_str("    let v = Vec::with_capacity(count);\n");
        text.push_str("    // let n = r.u32()?; Vec::with_capacity(n);\n}\n");
        assert_eq!(names(&text), Vec::<(String, usize)>::new());
    }

    #[test]
    fn the_engine_passes() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        check_reservations(&engine).unwrap();
    }
}
