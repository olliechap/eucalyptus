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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChangedFile {
    /// The two-letter porcelain code: `M `, ` M`, `??`, `R `, ...
    pub code: String,
    /// Relative to the repository root, with `/` separators.
    pub path: String,
    /// The path before a rename or copy.
    pub from: Option<String>,
}

/// What happened to a file since the last commit, in the words people use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Status {
    New,
    Changed,
    Deleted,
    Renamed,
    Copied,
    /// A merge left both sides in the file.
    Conflict,
}

impl Status {
    pub const ALL: [Status; 6] = [
        Status::New,
        Status::Changed,
        Status::Deleted,
        Status::Renamed,
        Status::Copied,
        Status::Conflict,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Status::New => "New file",
            Status::Changed => "Changed",
            Status::Deleted => "Deleted",
            Status::Renamed => "Renamed",
            Status::Copied => "Copied",
            Status::Conflict => "Conflict",
        }
    }

    /// For counts: "3 new", "2 changed".
    pub fn short(self) -> &'static str {
        match self {
            Status::New => "new",
            Status::Changed => "changed",
            Status::Deleted => "deleted",
            Status::Renamed => "renamed",
            Status::Copied => "copied",
            Status::Conflict => "in conflict",
        }
    }
}

impl ChangedFile {
    /// What happened to the file. Untracked and added files are both new.
    pub fn status(&self) -> Status {
        let code = self.code.as_bytes();
        let (index, tree) = (
            code.first().copied().unwrap_or(b' '),
            code.get(1).copied().unwrap_or(b' '),
        );
        match (index, tree) {
            (b'U', _) | (_, b'U') | (b'D', b'D') | (b'A', b'A') => Status::Conflict,
            (b'?', _) | (b'A', _) => Status::New,
            (b'D', _) | (_, b'D') => Status::Deleted,
            (b'R', _) => Status::Renamed,
            (b'C', _) => Status::Copied,
            _ => Status::Changed,
        }
    }

    /// The file's name, after the last `/`.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// The folder it is in, empty at the top.
    pub fn folder(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }
}

/// Why git could not answer, as a title and a hint a person can act on. git's own wording
/// stays out of the title.
pub fn plain_problem(raw: &str) -> (&'static str, String) {
    let lower = raw.to_lowercase();
    if lower.contains("not a git repository") {
        (
            "This folder is not a git repository",
            "Changes reads git to show what agents and people edited. Run git init in the \
             project folder, or open the folder that holds the project's repository."
                .into(),
        )
    } else if lower.starts_with("git: ") {
        (
            "Git is not installed",
            "Changes needs the git command. Install git, make sure it is on PATH, then press \
             Look again."
                .into(),
        )
    } else if lower.contains("dubious ownership") {
        (
            "Git does not trust this folder",
            "Another user owns it. Mark it safe with git config --global --add \
             safe.directory and the folder's path."
                .into(),
        )
    } else {
        let detail = raw
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim()
            .trim_start_matches("fatal:")
            .trim_start_matches("error:")
            .trim();
        (
            "Git could not read this folder",
            format!("Git said: {detail}"),
        )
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
        let from = if code.starts_with('R') || code.starts_with('C') {
            fields.next().map(str::to_string)
        } else {
            None
        };
        files.push(ChangedFile {
            code,
            path: field[3..].to_string(),
            from,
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
pub const MAX_DIFF_BYTES: usize = 1 << 20;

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

/// The file as the last commit has it. `None` when the last commit does not have it, or there
/// is no commit yet.
pub fn at_head(root: &Path, path: &str) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("HEAD:{path}")])
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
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
        assert_eq!(files[0].status(), Status::Changed);
        assert_eq!(files[1].status(), Status::Renamed);
        assert_eq!(files[1].from.as_deref(), Some("old.rs"));
        assert_eq!(files[2].status(), Status::New);
        assert_eq!(files[2].status().word(), "New file");
        assert_eq!((files[2].folder(), files[2].name()), ("notes", "b c.md"));
        let more = parse_status(" D gone.png\0A  added.wav\0UU both.ron\0");
        let words: Vec<&str> = more.iter().map(|file| file.status().word()).collect();
        assert_eq!(words, ["Deleted", "New file", "Conflict"]);
    }

    #[test]
    fn git_problems_read_in_plain_words() {
        let (title, hint) =
            plain_problem("fatal: not a git repository (or any of the parent directories): .git");
        assert_eq!(title, "This folder is not a git repository");
        assert!(!hint.contains("fatal"));
        assert_eq!(
            plain_problem("git: No such file or directory (os error 2)").0,
            "Git is not installed"
        );
        let (title, hint) = plain_problem("fatal: something odd\nmore");
        assert_eq!(title, "Git could not read this folder");
        assert_eq!(hint, "Git said: something odd");
    }

    #[test]
    fn the_last_commit_has_this_crate() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let bytes = at_head(&root, "engine/crates/editor/mer_editor/Cargo.toml").unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("mer_editor"));
        assert!(at_head(&root, "no/such/file.png").is_none());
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
