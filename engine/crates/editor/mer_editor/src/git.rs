//! What changed in the working tree, from `git`. Agents and people both edit files, and this is
//! where a person reviews the result.

use std::path::Path;
use std::process::Command;

/// The working tree compared with `HEAD`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub branch: String,
    pub files: Vec<ChangedFile>,
    /// Why `git` could not answer, such as "not a git repository".
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// The two-letter porcelain code: `M `, ` M`, `??`, `R `, ...
    pub code: String,
    /// Relative to the repository root, with `/` separators.
    pub path: String,
}

impl ChangedFile {
    /// One letter and a word for the change: `("M", "Modified")`.
    pub fn status(&self) -> (&'static str, &'static str) {
        let code = self.code.trim();
        if code == "??" {
            return ("U", "Untracked");
        }
        match code.chars().next() {
            Some('A') => ("A", "Added"),
            Some('D') => ("D", "Deleted"),
            Some('R') => ("R", "Renamed"),
            Some('C') => ("C", "Copied"),
            Some('U') => ("!", "Conflict"),
            _ => ("M", "Modified"),
        }
    }
}

/// Runs `git status` in `root`.
pub fn status(root: &Path) -> Changes {
    let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|out| out.trim().to_string())
        .unwrap_or_default();
    match git(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    ) {
        Ok(out) => Changes {
            branch,
            files: parse_status(&out),
            error: None,
        },
        Err(error) => Changes {
            branch,
            files: Vec::new(),
            error: Some(error),
        },
    }
}

/// Parses `git status --porcelain=v1 -z`. A rename carries its old path as an extra field.
pub fn parse_status(out: &str) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    let mut fields = out.split('\0').filter(|field| !field.is_empty());
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        let code = field[..2].to_string();
        if code.starts_with('R') || code.starts_with('C') {
            fields.next();
        }
        files.push(ChangedFile {
            code,
            path: field[3..].to_string(),
        });
    }
    files
}

/// One line of a unified diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
    /// `@@ -1,4 +1,5 @@`
    Hunk,
    /// A note, such as "Binary file".
    Note,
}

/// Larger files are not shown inline.
const MAX_DIFF_BYTES: usize = 1 << 20;

/// The diff of one file against `HEAD`. An untracked file shows as all added.
pub fn diff(root: &Path, file: &ChangedFile) -> Vec<DiffLine> {
    if file.code == "??" {
        return match std::fs::read(root.join(&file.path)) {
            Ok(bytes) if bytes.len() > MAX_DIFF_BYTES => note("Too large to show here."),
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => text
                    .lines()
                    .enumerate()
                    .map(|(at, line)| DiffLine {
                        kind: LineKind::Added,
                        old: None,
                        new: Some(at as u32 + 1),
                        text: line.to_string(),
                    })
                    .collect(),
                Err(_) => note("Binary file."),
            },
            Err(err) => note(&err.to_string()),
        };
    }
    match git(root, &["diff", "HEAD", "--no-color", "--", &file.path]) {
        Ok(out) if out.len() > MAX_DIFF_BYTES => note("Too large to show here."),
        Ok(out) if out.trim().is_empty() => note("No text changes."),
        Ok(out) => parse_diff(&out),
        Err(error) => note(&error),
    }
}

/// Parses a unified diff, numbering lines from the hunk headers.
pub fn parse_diff(text: &str) -> Vec<DiffLine> {
    let (mut old, mut new) = (0u32, 0u32);
    let mut lines = Vec::new();
    let mut in_hunk = false;
    for line in text.lines() {
        if let Some(header) = line.strip_prefix("@@") {
            let mut ranges = header.split_whitespace();
            old = start_of(ranges.next());
            new = start_of(ranges.next());
            in_hunk = true;
            lines.push(DiffLine {
                kind: LineKind::Hunk,
                old: None,
                new: None,
                text: line.to_string(),
            });
        } else if !in_hunk {
            if line.starts_with("Binary files") {
                lines.extend(note("Binary file."));
            }
        } else if let Some(rest) = line.strip_prefix('+') {
            lines.push(DiffLine {
                kind: LineKind::Added,
                old: None,
                new: Some(new),
                text: rest.to_string(),
            });
            new += 1;
        } else if let Some(rest) = line.strip_prefix('-') {
            lines.push(DiffLine {
                kind: LineKind::Removed,
                old: Some(old),
                new: None,
                text: rest.to_string(),
            });
            old += 1;
        } else if line.starts_with('\\') {
            continue;
        } else {
            lines.push(DiffLine {
                kind: LineKind::Context,
                old: Some(old),
                new: Some(new),
                text: line.strip_prefix(' ').unwrap_or(line).to_string(),
            });
            old += 1;
            new += 1;
        }
    }
    lines
}

/// `-12,4` gives 12.
fn start_of(range: Option<&str>) -> u32 {
    range
        .and_then(|range| range[1..].split(',').next())
        .and_then(|start| start.parse().ok())
        .unwrap_or(1)
}

fn note(text: &str) -> Vec<DiffLine> {
    vec![DiffLine {
        kind: LineKind::Note,
        old: None,
        new: None,
        text: text.to_string(),
    }]
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|err| format!("git: {err}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reads_renames_and_untracked_files() {
        let files = parse_status(" M src/a.rs\0R  new.rs\0old.rs\0?? notes/b c.md\0");
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["src/a.rs", "new.rs", "notes/b c.md"]);
        assert_eq!(files[0].status(), ("M", "Modified"));
        assert_eq!(files[1].status(), ("R", "Renamed"));
        assert_eq!(files[2].status(), ("U", "Untracked"));
    }

    #[test]
    fn diff_lines_carry_old_and_new_numbers() {
        let lines = parse_diff(
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,3 +3,3 @@ fn x\n keep\n-old\n+new\n same\n\\ No newline at end of file\n",
        );
        let kinds: Vec<LineKind> = lines.iter().map(|line| line.kind).collect();
        assert_eq!(
            kinds,
            [
                LineKind::Hunk,
                LineKind::Context,
                LineKind::Removed,
                LineKind::Added,
                LineKind::Context
            ]
        );
        assert_eq!((lines[1].old, lines[1].new), (Some(3), Some(3)));
        assert_eq!((lines[2].old, lines[2].new), (Some(4), None));
        assert_eq!((lines[3].old, lines[3].new), (None, Some(4)));
        assert_eq!((lines[4].old, lines[4].new), (Some(5), Some(5)));
        assert_eq!(lines[2].text, "old");
    }

    #[test]
    fn this_repository_has_a_status() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let changes = status(&root);
        assert!(changes.error.is_none(), "{:?}", changes.error);
        assert!(!changes.branch.is_empty());
    }
}
