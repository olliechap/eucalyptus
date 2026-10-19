//! Readers for what `git` prints. Each takes the command's bytes and returns plain data, so they
//! are tested without a repository.

use std::path::PathBuf;

use euc_collab::trailers;
use euc_collab::vcs::parse_unified_diff;
use euc_collab::{Change, DiffLine, FileStatus, HeadInfo, LineKind, RevisionInfo};

/// One status letter from `git status --porcelain=v2` or `git diff --name-status`.
fn change(letter: u8) -> Option<Change> {
    match letter {
        b'M' => Some(Change::Modified),
        b'T' => Some(Change::TypeChanged),
        b'A' => Some(Change::Added),
        b'D' => Some(Change::Deleted),
        b'R' => Some(Change::Renamed),
        b'C' => Some(Change::Copied),
        b'U' => Some(Change::Conflicted),
        _ => None,
    }
}

/// Reads `git status --porcelain=v2 -z --branch`: the branch headers and every changed file.
pub fn status_v2(out: &[u8]) -> (HeadInfo, Vec<FileStatus>) {
    let text = String::from_utf8_lossy(out);
    let mut head = HeadInfo::default();
    let mut files = Vec::new();
    let mut fields = text.split('\0');
    while let Some(field) = fields.next() {
        if field.is_empty() {
            continue;
        }
        if let Some(header) = field.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" if value != "(initial)" => head.commit = Some(value.to_string()),
                "branch.head" if value != "(detached)" => head.branch = Some(value.to_string()),
                "branch.upstream" => head.upstream = Some(value.to_string()),
                "branch.ab" => {
                    for part in value.split_whitespace() {
                        if let Some(n) = part.strip_prefix('+') {
                            head.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = part.strip_prefix('-') {
                            head.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let kind = field.as_bytes()[0];
        match kind {
            b'1' | b'2' => {
                // `1 XY sub mH mI mW hH hI path`; `2` adds a score field and the old path.
                let count = if kind == b'1' { 9 } else { 10 };
                let parts: Vec<&str> = field.splitn(count, ' ').collect();
                if parts.len() < count {
                    continue;
                }
                let xy = parts[1].as_bytes();
                let from = if kind == b'2' {
                    fields.next().map(PathBuf::from)
                } else {
                    None
                };
                files.push(FileStatus {
                    path: PathBuf::from(parts[count - 1]),
                    from,
                    staged: xy.first().copied().and_then(change),
                    unstaged: xy.get(1).copied().and_then(change),
                });
            }
            b'u' => {
                let parts: Vec<&str> = field.splitn(11, ' ').collect();
                if let Some(path) = parts.get(10) {
                    files.push(FileStatus {
                        path: PathBuf::from(path),
                        from: None,
                        staged: Some(Change::Conflicted),
                        unstaged: Some(Change::Conflicted),
                    });
                }
            }
            b'?' => {
                if let Some(path) = field.get(2..) {
                    files.push(FileStatus {
                        path: PathBuf::from(path),
                        from: None,
                        staged: None,
                        unstaged: Some(Change::Untracked),
                    });
                }
            }
            _ => {}
        }
    }
    (head, files)
}

/// Reads `git diff --name-status -z` (and `diff-tree`'s): a letter, then the path, or for a
/// rename or copy the old path and the new one.
pub fn name_status(out: &[u8]) -> Vec<FileStatus> {
    let text = String::from_utf8_lossy(out);
    let mut fields = text.split('\0').filter(|field| !field.is_empty());
    let mut files = Vec::new();
    while let Some(code) = fields.next() {
        let letter = code.as_bytes()[0];
        let Some(change) = change(letter) else {
            continue;
        };
        let (from, path) = if matches!(letter, b'R' | b'C') {
            (fields.next().map(PathBuf::from), fields.next())
        } else {
            (None, fields.next())
        };
        if let Some(path) = path {
            files.push(FileStatus {
                path: PathBuf::from(path),
                from,
                staged: Some(change),
                unstaged: None,
            });
        }
    }
    files
}

/// Separates fields of [`LOG_FORMAT`].
const UNIT: char = '\u{1f}';

/// `git log` format for [`log`]: id, parents, author, email, time, then the raw message.
pub const LOG_FORMAT: &str = "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%B";

/// Reads `git log -z` in [`LOG_FORMAT`].
pub fn log(out: &[u8]) -> Vec<RevisionInfo> {
    let text = String::from_utf8_lossy(out);
    text.split('\0')
        .filter(|record| !record.trim().is_empty())
        .filter_map(|record| {
            let parts: Vec<&str> = record.trim_start_matches('\n').splitn(6, UNIT).collect();
            if parts.len() < 6 {
                return None;
            }
            let message = parts[5].trim_end().to_string();
            let (_, trailers) = trailers::parse(&message);
            Some(RevisionInfo {
                id: parts[0].to_string(),
                parents: parts[1].split_whitespace().map(str::to_string).collect(),
                author: parts[2].to_string(),
                email: parts[3].to_string(),
                time: parts[4].parse().unwrap_or(0),
                summary: message.lines().next().unwrap_or("").to_string(),
                message,
                trailers,
            })
        })
        .collect()
}

/// The `oid` and `size` of a Git LFS pointer file, when `bytes` is one.
pub fn lfs_pointer(bytes: &[u8]) -> Option<(String, u64)> {
    if bytes.len() > 1024 || !bytes.starts_with(b"version https://git-lfs.github.com/spec/") {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut oid = None;
    let mut size = None;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("oid sha256:") {
            oid = Some(value.trim().to_string());
        } else if let Some(value) = line.strip_prefix("size ") {
            size = value.trim().parse().ok();
        }
    }
    Some((oid?, size?))
}

/// Patterns in a `.gitattributes` file that send files to Git LFS, each with whether it is
/// marked `lockable`.
pub fn lfs_attributes(text: &str) -> Vec<(String, bool)> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pattern = words.next()?;
            let attrs: Vec<&str> = words.collect();
            attrs
                .contains(&"filter=lfs")
                .then(|| (pattern.to_string(), attrs.contains(&"lockable")))
        })
        .collect()
}

/// What a `git diff` of one file said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffText {
    Lines(Vec<DiffLine>),
    /// The file is a Git LFS pointer, so only its sizes changed in the diff.
    Pointer {
        before: Option<u64>,
        after: Option<u64>,
    },
}

/// Reads a unified diff, noticing when the file is a Git LFS pointer.
pub fn lines_or_pointer(text: &str) -> DiffText {
    let lines = parse_unified_diff(text);
    let body: Vec<&DiffLine> = lines
        .iter()
        .filter(|line| line.kind != LineKind::Hunk && line.kind != LineKind::Note)
        .collect();
    let pointer_line = |text: &str| {
        text.starts_with("version https://git-lfs.github.com/spec/")
            || text.starts_with("oid sha256:")
            || text.starts_with("size ")
    };
    if body.is_empty() || !body.iter().all(|line| pointer_line(&line.text)) {
        return DiffText::Lines(lines);
    }
    let size = |keep: LineKind| {
        body.iter()
            .filter(|line| line.kind == keep || line.kind == LineKind::Context)
            .find_map(|line| line.text.strip_prefix("size "))
            .and_then(|value| value.trim().parse().ok())
    };
    DiffText::Pointer {
        before: size(LineKind::Removed),
        after: size(LineKind::Added),
    }
}

/// True when bytes look binary the way Git decides: a NUL in the first 8000.
pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|byte| *byte == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reads_branch_headers_renames_conflicts_and_new_files() {
        let out = b"# branch.oid 1234abcd\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 aaa bbb src/a b.rs\0\
2 R. N... 100644 100644 100644 aaa bbb R100 new.rs\0old.rs\0\
u UU N... 100644 100644 100644 100644 a b c both.ron\0\
1 A. N... 000000 100644 100644 000 bbb added.wav\0\
? art/new.png\0";
        let (head, files) = status_v2(out);
        assert_eq!(head.branch.as_deref(), Some("main"));
        assert_eq!(head.commit.as_deref(), Some("1234abcd"));
        assert_eq!(head.upstream.as_deref(), Some("origin/main"));
        assert_eq!((head.ahead, head.behind), (2, 1));
        let paths: Vec<String> = files
            .iter()
            .map(|file| file.path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            paths,
            [
                "src/a b.rs",
                "new.rs",
                "both.ron",
                "added.wav",
                "art/new.png"
            ]
        );
        assert_eq!(files[0].code(), " M");
        assert_eq!(files[1].code(), "R ");
        assert_eq!(
            files[1].from.as_deref(),
            Some(std::path::Path::new("old.rs"))
        );
        assert_eq!(files[2].change(), Change::Conflicted);
        assert_eq!(files[3].change(), Change::Added);
        assert_eq!(files[4].code(), "??");
        let (head, files) = status_v2(b"# branch.oid (initial)\0# branch.head (detached)\0");
        assert_eq!(head, HeadInfo::default());
        assert!(files.is_empty());
    }

    #[test]
    fn name_status_reads_renames() {
        let files = name_status(b"M\0a.txt\0R087\0old.png\0new.png\0D\0gone.wav\0");
        assert_eq!(files.len(), 3);
        assert_eq!(files[1].path, PathBuf::from("new.png"));
        assert_eq!(files[1].from, Some(PathBuf::from("old.png")));
        assert_eq!(files[2].staged, Some(Change::Deleted));
    }

    #[test]
    fn log_reads_messages_and_trailers() {
        let out = "abc123\u{1f}p1 p2\u{1f}Sam\u{1f}sam@x\u{1f}1700000000\u{1f}Dress the crane\n\nBody.\n\nEucalyptus-Task: T-12\nEucalyptus-Harness: claude-code\n\0\ndef456\u{1f}\u{1f}Ollie\u{1f}o@x\u{1f}1600000000\u{1f}First\n\0";
        let revs = log(out.as_bytes());
        assert_eq!(revs.len(), 2);
        assert_eq!(revs[0].parents, ["p1", "p2"]);
        assert_eq!(revs[0].summary, "Dress the crane");
        assert_eq!(revs[0].trailer("eucalyptus-task"), Some("T-12"));
        assert_eq!(revs[0].short_id(), "abc123");
        assert!(revs[1].parents.is_empty());
        assert_eq!(revs[1].time, 1_600_000_000);
    }

    #[test]
    fn lfs_pointers_and_attributes() {
        let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 12345\n";
        let (oid, size) = lfs_pointer(pointer).unwrap();
        assert_eq!(size, 12345);
        assert!(oid.starts_with("4d7a"));
        assert!(lfs_pointer(b"plain text").is_none());
        let attrs = lfs_attributes(
            "# comment\n*.mtex filter=lfs diff=lfs merge=lfs -text lockable\n*.png filter=lfs diff=lfs merge=lfs -text\n*.txt text\n",
        );
        assert_eq!(
            attrs,
            [("*.mtex".to_string(), true), ("*.png".to_string(), false)]
        );
        let pointer_diff = "diff --git a/r.mtex b/r.mtex\n--- a/r.mtex\n+++ b/r.mtex\n@@ -1,3 +1,3 @@\n version https://git-lfs.github.com/spec/v1\n-oid sha256:aaaa\n-size 10\n+oid sha256:bbbb\n+size 20\n";
        assert_eq!(
            lines_or_pointer(pointer_diff),
            DiffText::Pointer {
                before: Some(10),
                after: Some(20)
            }
        );
        let new_pointer = "@@ -0,0 +1,3 @@\n+version https://git-lfs.github.com/spec/v1\n+oid sha256:bbbb\n+size 20\n";
        assert_eq!(
            lines_or_pointer(new_pointer),
            DiffText::Pointer {
                before: None,
                after: Some(20)
            }
        );
        assert!(matches!(
            lines_or_pointer("@@ -1 +1 @@\n-a\n+b\n"),
            DiffText::Lines(lines) if lines.len() == 3
        ));
        assert!(looks_binary(b"PNG\0\x01"));
        assert!(!looks_binary(b"(a: 1)"));
    }
}
