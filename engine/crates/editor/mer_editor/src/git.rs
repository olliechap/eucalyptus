//! What changed in the working tree, read through `mer_collab`'s Git backend. Agents and people
//! both edit files, and this is where a person reviews the result. Reading here never touches the
//! network; sending and fetching happen only when a person presses Sync or Push.

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use mer_collab::{DiffLine, LineKind};
use mer_collab::{
    FileDiff, FileStatus, HeadInfo, LockInfo, LockMode, VcsError, VcsProvider, VcsRevision,
};
use mer_collab_vcs::{GitBackend, GitOptions};

/// The working tree compared with `HEAD`, with the branch, locks and remote around it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub branch: String,
    pub files: Vec<ChangedFile>,
    /// Why `git` could not answer, such as "not a git repository".
    pub error: Option<String>,
    pub head: HeadInfo,
    /// Local branches.
    pub branches: Vec<String>,
    /// The remote Sync and Push use, when there is one.
    pub remote: Option<String>,
    /// Every lock this clone knows of: its own record, and what the LFS server last said.
    pub locks: Vec<LockInfo>,
    pub lock_mode: Option<LockMode>,
    /// The `git lfs version` line, when Git LFS is installed.
    pub lfs: Option<String>,
    /// Patterns `.gitattributes` stores in Git LFS.
    pub lfs_patterns: Vec<String>,
    /// The name locks are taken under.
    pub person: String,
}

impl Changes {
    /// The lock on a file, by its path from the repository root.
    pub fn lock(&self, path: &str) -> Option<&LockInfo> {
        self.locks.iter().find(|lock| slash(&lock.path) == path)
    }

    /// The files as [`mer_collab`] reads them.
    pub fn statuses(&self) -> Vec<FileStatus> {
        self.files.iter().map(ChangedFile::to_status).collect()
    }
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
    fn of(status: &FileStatus) -> Self {
        Self {
            code: status.code(),
            path: slash(&status.path),
            from: status.from.as_deref().map(slash),
        }
    }

    fn to_status(&self) -> FileStatus {
        use mer_collab::Change;
        let letter = |byte: u8| match byte {
            b'M' => Some(Change::Modified),
            b'T' => Some(Change::TypeChanged),
            b'A' => Some(Change::Added),
            b'D' => Some(Change::Deleted),
            b'R' => Some(Change::Renamed),
            b'C' => Some(Change::Copied),
            b'U' => Some(Change::Conflicted),
            b'?' => Some(Change::Untracked),
            _ => None,
        };
        let code = self.code.as_bytes();
        FileStatus {
            path: PathBuf::from(&self.path),
            from: self.from.as_ref().map(PathBuf::from),
            staged: code
                .first()
                .copied()
                .filter(|c| *c != b'?')
                .and_then(letter),
            unstaged: code.get(1).copied().and_then(letter),
        }
    }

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

    /// True when every change to the file is in the index, ready to commit.
    pub fn staged(&self) -> bool {
        self.partly_staged() && self.code.as_bytes().get(1) == Some(&b' ')
    }

    /// True when some of its change is in the index.
    pub fn partly_staged(&self) -> bool {
        !matches!(self.code.as_bytes().first(), Some(b' ' | b'?') | None)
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

pub fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Why git could not answer, as a title and a hint a person can act on. git's own wording
/// stays out of the title.
pub fn plain_problem(raw: &str) -> (&'static str, String) {
    let lower = raw.to_lowercase();
    if lower.contains("not a git repository") || lower.contains("not inside a git repository") {
        (
            "This folder is not a git repository",
            "Changes reads git to show what agents and people edited. Run git init in the \
             project folder, or open the folder that holds the project's repository."
                .into(),
        )
    } else if lower.starts_with("git: ") || lower.contains("command was not found") {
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

/// Opens the repository that holds `root`, taking locks under `person` when one is given.
pub fn open(root: &Path, person: &str) -> Result<Arc<GitBackend>, String> {
    let options = GitOptions {
        person: Some(person.trim().to_string()).filter(|name| !name.is_empty()),
        ..GitOptions::default()
    };
    GitBackend::open_with(root, options)
        .map(Arc::new)
        .map_err(|err| err.to_string())
}

/// Reads status, branches, remote and locks. Stays on this machine.
pub fn status(vcs: Result<&GitBackend, &str>) -> Changes {
    let failed = |error: String| Changes {
        error: Some(error),
        ..Changes::default()
    };
    let vcs = match vcs {
        Ok(vcs) => vcs,
        Err(error) => return failed(error.to_string()),
    };
    let (head, files) = match vcs.snapshot() {
        Ok(found) => found,
        Err(err) => return failed(err.to_string()),
    };
    Changes {
        branch: head
            .branch
            .clone()
            .unwrap_or_else(|| "a detached commit".into()),
        files: files.iter().map(ChangedFile::of).collect(),
        error: None,
        head,
        branches: vcs.branches().unwrap_or_default(),
        remote: vcs.default_remote(),
        locks: vcs.locks().unwrap_or_default(),
        lock_mode: Some(vcs.lock_mode()),
        lfs: vcs.lfs_version().map(str::to_string),
        lfs_patterns: vcs.lfs_patterns(),
        person: vcs.person().to_string(),
    }
}

/// A file's diff as lines: text line by line, and a note for binary or very large files.
pub fn diff_lines(diff: Result<FileDiff, VcsError>) -> Vec<DiffLine> {
    match diff {
        Ok(FileDiff::Text(lines)) if !lines.is_empty() => lines,
        Ok(FileDiff::Text(_) | FileDiff::Same) => note("No text changes."),
        Ok(FileDiff::Binary { before, after, lfs }) => note(&format!(
            "A binary file{} changed: {}. The studio has no preview for this kind of file yet.",
            if lfs { " stored in Git LFS" } else { "" },
            sizes(before, after)
        )),
        Ok(FileDiff::TooLarge { before, after }) => note(&format!(
            "Too large to show here: {}.",
            sizes(before, after)
        )),
        Err(err) => note(&err.to_string()),
    }
}

/// `3.0 KB → 4.5 KB`, or `new, 4.5 KB`.
fn sizes(before: Option<u64>, after: Option<u64>) -> String {
    use crate::widgets::bytes;
    match (before, after) {
        (Some(before), Some(after)) => format!("{} → {}", bytes(before), bytes(after)),
        (None, Some(after)) => format!("new, {}", bytes(after)),
        (Some(before), None) => format!("deleted, was {}", bytes(before)),
        (None, None) => "no size on either side".into(),
    }
}

fn note(text: &str) -> Vec<DiffLine> {
    vec![DiffLine {
        kind: LineKind::Note,
        old: None,
        new: None,
        text: text.to_string(),
    }]
}

/// The diff of one file against `HEAD`. An untracked file shows as all added.
pub fn diff(vcs: &GitBackend, file: &ChangedFile) -> Vec<DiffLine> {
    diff_lines(vcs.diff(
        Path::new(&file.path),
        VcsRevision::Head,
        VcsRevision::Working,
    ))
}

/// The file as the last commit has it. `None` when the last commit does not have it, or there
/// is no commit yet.
pub fn at_head(vcs: &GitBackend, path: &str) -> Option<Vec<u8>> {
    vcs.read_at(Path::new(path), VcsRevision::Head).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(code: &str, path: &str) -> ChangedFile {
        ChangedFile {
            code: code.into(),
            path: path.into(),
            from: None,
        }
    }

    #[test]
    fn codes_read_as_states_and_back() {
        let words: Vec<&str> = [" D", "A ", "UU", "R ", "??", " M"]
            .iter()
            .map(|code| file(code, "a").status().word())
            .collect();
        assert_eq!(
            words,
            ["Deleted", "New file", "Conflict", "Renamed", "New file", "Changed"]
        );
        assert!(file("M ", "a").staged());
        assert!(!file("MM", "a").staged());
        assert!(file("MM", "a").partly_staged());
        assert!(!file("??", "a").partly_staged());
        let status = file("??", "notes/b c.md").to_status();
        assert_eq!(status.change(), mer_collab::Change::Untracked);
        assert_eq!(status.code(), "??");
        assert_eq!(file("RM", "x").to_status().code(), "RM");
        let named = file("??", "notes/b c.md");
        assert_eq!((named.folder(), named.name()), ("notes", "b c.md"));
    }

    #[test]
    fn git_problems_read_in_plain_words() {
        let (title, hint) =
            plain_problem("fatal: not a git repository (or any of the parent directories): .git");
        assert_eq!(title, "This folder is not a git repository");
        assert!(!hint.contains("fatal"));
        assert_eq!(
            plain_problem(&VcsError::NotARepository("/tmp/x".into()).to_string()).0,
            "This folder is not a git repository"
        );
        assert_eq!(
            plain_problem(&VcsError::ToolMissing("git".into()).to_string()).0,
            "Git is not installed"
        );
        let (title, hint) = plain_problem("fatal: something odd\nmore");
        assert_eq!(title, "Git could not read this folder");
        assert_eq!(hint, "Git said: something odd");
    }

    #[test]
    fn binary_diffs_say_their_sizes() {
        let lines = diff_lines(Ok(FileDiff::Binary {
            before: Some(3072),
            after: Some(4608),
            lfs: true,
        }));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.contains("Git LFS"), "{}", lines[0].text);
        assert!(lines[0].text.contains('→'));
    }

    #[test]
    fn this_repository_has_a_status_and_a_last_commit() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let vcs = open(&root, "").unwrap();
        let changes = status(Ok(&vcs));
        assert!(changes.error.is_none(), "{:?}", changes.error);
        assert!(!changes.branch.is_empty());
        assert!(changes.lock_mode.is_some());
        let bytes = at_head(&vcs, "engine/crates/editor/mer_editor/Cargo.toml").unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("mer_editor"));
        assert!(at_head(&vcs, "no/such/file.png").is_none());
    }
}
