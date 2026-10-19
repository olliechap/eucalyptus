//! The version-control seam: [`VcsProvider`] and the data it speaks in. Backends live in their
//! own crates (`euc_collab_vcs` holds Git and LFS), so the studio calls one trait (COLLAB-D3).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::changelist::Changelist;
use crate::locks::{LockInfo, LockMode, LockOutcome};

/// A point in history, or one of the two places changes wait before a commit.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VcsRevision {
    /// The last commit on the current branch.
    Head,
    /// What is staged for the next commit (Git's index).
    Staged,
    /// The files on disk.
    Working,
    /// The tip of the branch the current one follows, as of the last sync.
    Latest,
    /// A commit, by its full or short id, or a branch or tag name.
    Id(String),
}

/// What a backend can do. The studio greys out what a backend lacks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VcsCaps {
    /// Exclusive locks the server enforces, such as Git LFS locks or a depot's exclusive open.
    pub exclusive_lock: bool,
    /// Shelving changes on the server without submitting them.
    pub shelving: bool,
    /// Checking out only some folders.
    pub sparse: bool,
    /// Depot streams.
    pub streams: bool,
    /// A staging area between the files on disk and the next commit.
    pub staging: bool,
    /// Pull requests and a merge queue on a forge.
    pub forge: bool,
}

/// How a file differs between two places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Change {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    /// A file became a link, or the other way round.
    TypeChanged,
    /// On disk and not tracked yet.
    Untracked,
    /// A merge left both sides in the file.
    Conflicted,
}

/// One changed file. Paths are relative to the repository root and use `/`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileStatus {
    pub path: PathBuf,
    /// The path before a rename or copy.
    pub from: Option<PathBuf>,
    /// The change staged for the next commit, compared with the last commit.
    pub staged: Option<Change>,
    /// The change on disk that is not staged.
    pub unstaged: Option<Change>,
}

impl FileStatus {
    /// What happened to the file overall, staged or not.
    pub fn change(&self) -> Change {
        match (self.staged, self.unstaged) {
            (Some(Change::Conflicted), _) | (_, Some(Change::Conflicted)) => Change::Conflicted,
            (_, Some(Change::Untracked)) => Change::Untracked,
            (Some(Change::Added), _) => Change::Added,
            (Some(Change::Deleted), _) | (_, Some(Change::Deleted)) => Change::Deleted,
            (Some(Change::Renamed), _) => Change::Renamed,
            (Some(Change::Copied), _) => Change::Copied,
            (Some(change), _) | (None, Some(change)) => change,
            (None, None) => Change::Modified,
        }
    }

    /// True when all of the file's change is staged.
    pub fn fully_staged(&self) -> bool {
        self.staged.is_some() && self.unstaged.is_none()
    }

    /// Git's two-letter short-status code: `M `, ` M`, `??`, `R `, `UU`.
    pub fn code(&self) -> String {
        if self.unstaged == Some(Change::Untracked) {
            return "??".into();
        }
        if self.change() == Change::Conflicted {
            return "UU".into();
        }
        let letter = |change: Option<Change>| match change {
            None => ' ',
            Some(Change::Added) => 'A',
            Some(Change::Modified) => 'M',
            Some(Change::Deleted) => 'D',
            Some(Change::Renamed) => 'R',
            Some(Change::Copied) => 'C',
            Some(Change::TypeChanged) => 'T',
            Some(Change::Untracked) => '?',
            Some(Change::Conflicted) => 'U',
        };
        format!("{}{}", letter(self.staged), letter(self.unstaged))
    }

    /// The path, and the path before a rename, as `/` strings.
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut out = vec![self.path.clone()];
        out.extend(self.from.clone());
        out
    }
}

/// The current branch and how it stands against the branch it follows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeadInfo {
    /// The branch name. `None` when no branch is checked out (a detached commit).
    pub branch: Option<String>,
    /// The commit id. `None` before the first commit.
    pub commit: Option<String>,
    /// The branch it follows on a remote, such as `origin/main`.
    pub upstream: Option<String>,
    /// Commits here that the upstream lacks, as of the last fetch.
    pub ahead: u32,
    /// Commits on the upstream not here yet, as of the last fetch.
    pub behind: u32,
}

/// One line of a text diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// The line number before.
    pub old: Option<u32>,
    /// The line number after.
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
    /// A remark such as "No newline at end of file".
    Note,
}

/// How one file differs between two revisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDiff {
    /// Line by line.
    Text(Vec<DiffLine>),
    /// A binary file changed. Sizes in bytes; `None` on the side where the file is absent.
    /// `lfs` is true when the file is stored in Git LFS.
    Binary {
        before: Option<u64>,
        after: Option<u64>,
        lfs: bool,
    },
    /// Too large to show line by line.
    TooLarge {
        before: Option<u64>,
        after: Option<u64>,
    },
    /// No difference.
    Same,
}

/// Larger diffs and files are not shown line by line.
pub const MAX_TEXT_DIFF: usize = 1 << 20;

/// Parses a unified diff, numbering lines from the hunk headers.
pub fn parse_unified_diff(text: &str) -> Vec<DiffLine> {
    let (mut old, mut new) = (0u32, 0u32);
    let mut lines = Vec::new();
    let mut in_hunk = false;
    for line in text.lines() {
        if let Some(header) = line.strip_prefix("@@") {
            let mut ranges = header.split_whitespace();
            old = hunk_start(ranges.next());
            new = hunk_start(ranges.next());
            in_hunk = true;
            lines.push(DiffLine {
                kind: LineKind::Hunk,
                old: None,
                new: None,
                text: line.to_string(),
            });
        } else if !in_hunk || line.starts_with("diff --git ") {
            in_hunk = false;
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
fn hunk_start(range: Option<&str>) -> u32 {
    range
        .and_then(|range| range.get(1..))
        .and_then(|range| range.split(',').next())
        .and_then(|start| start.parse().ok())
        .unwrap_or(1)
}

/// One commit in the history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RevisionInfo {
    /// The full commit id.
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// When it was made, in Unix seconds.
    pub time: u64,
    /// The first line of the message.
    pub summary: String,
    /// The whole message, trailers included.
    pub message: String,
    /// `Key: value` lines at the end of the message, such as `Eucalyptus-Task: T-12`.
    pub trailers: Vec<(String, String)>,
}

impl RevisionInfo {
    /// The first trailer named `key`, ignoring case.
    pub fn trailer(&self, key: &str) -> Option<&str> {
        self.trailers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.as_str())
    }

    /// The first seven characters of the id.
    pub fn short_id(&self) -> &str {
        self.id.get(..7).unwrap_or(&self.id)
    }
}

/// What to bring up to date.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncScope {
    /// Everything.
    #[default]
    All,
    /// Only these folders, for a sparse checkout. Not offered by every backend.
    Paths(Vec<PathBuf>),
}

/// What a sync did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// The remote it fetched from.
    pub remote: Option<String>,
    /// The commit before and after.
    pub before: Option<String>,
    pub after: Option<String>,
    /// Commits it brought in.
    pub commits: usize,
    /// Files a merge left in conflict.
    pub conflicts: Vec<PathBuf>,
    /// One plain sentence, such as "Brought in 3 commits from origin/main."
    pub summary: String,
}

/// A shelved changelist, by the backend's id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShelfId(pub String);

/// A change opened on a forge, such as a pull request.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChangeRef(pub String);

/// Where a change stands in a forge's merge queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeStatus {
    Queued,
    Merged(String),
    Failed(String),
}

/// Where a forge event stream was read up to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventCursor(pub String);

/// Something that happened on a forge: a queue result or a review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeEvent {
    pub change: ChangeRef,
    pub what: String,
}

/// Why a version-control operation failed, in words a person can act on.
#[derive(thiserror::Error, Debug)]
pub enum VcsError {
    #[error("the {0} command was not found; install it and make sure it is on PATH")]
    ToolMissing(String),
    #[error("{0} is not inside a git repository")]
    NotARepository(PathBuf),
    #[error("{command} failed: {message}")]
    Failed { command: String, message: String },
    #[error("{0} is not a path inside the repository")]
    BadPath(String),
    #[error("{0} is not a usable name")]
    BadName(String),
    #[error("{0}")]
    Invalid(String),
    #[error("there is nothing to commit in those files")]
    NothingToCommit,
    #[error("no remote is set up, so there is nowhere to send or fetch changes")]
    NoRemote,
    #[error("Git LFS is not installed")]
    LfsMissing,
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("{path} is locked by {owner}")]
    LockedBy { path: PathBuf, owner: String },
    #[error("could not read {what}: {message}")]
    Parse { what: &'static str, message: String },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// A version-control system as the studio sees it. Git and LFS are the v1 backend; a
/// Perforce-class depot implements the same trait later, after a person approves its licence.
///
/// Calls that talk to a server ([`sync`](Self::sync), [`push`](Self::push),
/// [`lock`](Self::lock), [`unlock`](Self::unlock), [`refresh_locks`](Self::refresh_locks))
/// run only when a person or an agent asks for them. Every other call stays on this machine.
pub trait VcsProvider: Send + Sync {
    /// `git-lfs` or `depot`.
    fn name(&self) -> &'static str;
    fn capabilities(&self) -> VcsCaps;
    /// The repository's top folder on disk.
    fn root(&self) -> &Path;
    /// The current branch and how far it is from its upstream.
    fn head(&self) -> Result<HeadInfo, VcsError>;
    /// Changed files, all of them when `paths` is empty.
    fn status(&self, paths: &[PathBuf]) -> Result<Vec<FileStatus>, VcsError>;
    /// How `path` differs from `a` to `b`.
    fn diff(&self, path: &Path, a: VcsRevision, b: VcsRevision) -> Result<FileDiff, VcsError>;
    /// Newest first, at most `limit`, only commits that touch `path` when given.
    fn log(&self, path: Option<&Path>, limit: usize) -> Result<Vec<RevisionInfo>, VcsError>;
    /// The files one commit changed, compared with its first parent.
    fn changes_in(&self, rev: &VcsRevision) -> Result<Vec<FileStatus>, VcsError>;
    /// The file's bytes at a revision.
    fn read_at(&self, path: &Path, rev: VcsRevision) -> Result<Vec<u8>, VcsError>;
    /// Stages whole files for the next commit, deletions included.
    fn stage(&self, paths: &[PathBuf]) -> Result<(), VcsError>;
    /// Takes files out of the next commit, keeping their changes on disk.
    fn unstage(&self, paths: &[PathBuf]) -> Result<(), VcsError>;
    /// Throws away the changes to files, staged and on disk, back to the last commit. A file
    /// the last commit lacks is deleted.
    fn discard(&self, paths: &[PathBuf]) -> Result<(), VcsError>;
    /// Fetches, then brings the current branch up to `to` (usually [`VcsRevision::Latest`]).
    fn sync(&self, to: VcsRevision, scope: &SyncScope) -> Result<SyncReport, VcsError>;
    /// Which kind of lock [`lock`](Self::lock) takes, and why.
    fn lock_mode(&self) -> LockMode;
    /// Takes an exclusive lock on a file.
    fn lock(&self, path: &Path) -> Result<LockOutcome, VcsError>;
    /// Gives a lock back. Only the holder can.
    fn unlock(&self, path: &Path) -> Result<(), VcsError>;
    /// Locks as last seen, without asking the server.
    fn locks(&self) -> Result<Vec<LockInfo>, VcsError>;
    /// Asks the server for every lock, then returns them.
    fn refresh_locks(&self) -> Result<Vec<LockInfo>, VcsError>;
    /// Keeps a changelist on the server without submitting it.
    fn shelve(&self, cl: &Changelist) -> Result<ShelfId, VcsError>;
    /// Commits exactly the changelist's files with its description and trailers.
    fn submit(&self, cl: &Changelist) -> Result<VcsRevision, VcsError>;
    /// Local branch names.
    fn branches(&self) -> Result<Vec<String>, VcsError>;
    /// Switches to a branch, keeping changes on disk where they do not clash.
    fn switch(&self, branch: &str) -> Result<(), VcsError>;
    /// Makes a branch at `from` without switching to it.
    fn create_branch(&self, name: &str, from: VcsRevision) -> Result<(), VcsError>;
    /// Sends a branch to the remote.
    fn push(&self, branch: &str) -> Result<(), VcsError>;
    /// Opens a pull request or review on the forge.
    fn open_change(
        &self,
        branch: &str,
        title: &str,
        body: &str,
        trailers: &[(String, String)],
    ) -> Result<ChangeRef, VcsError>;
    fn enqueue_merge(&self, change: &ChangeRef) -> Result<(), VcsError>;
    fn merge_status(&self, change: &ChangeRef) -> Result<MergeStatus, VcsError>;
    /// Makes a new commit that undoes `commit`.
    fn revert(&self, commit: VcsRevision) -> Result<VcsRevision, VcsError>;
    /// Webhook-style forge events (queue results, review state) since a cursor.
    fn events(&self, since: EventCursor) -> Result<(Vec<ForgeEvent>, EventCursor), VcsError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_lines_carry_old_and_new_numbers() {
        let lines = parse_unified_diff(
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
        assert_eq!(lines[2].text, "old");
    }

    #[test]
    fn status_codes_and_overall_change() {
        let file = |staged, unstaged| FileStatus {
            path: "a.png".into(),
            from: None,
            staged,
            unstaged,
        };
        assert_eq!(file(None, Some(Change::Untracked)).code(), "??");
        assert_eq!(file(Some(Change::Modified), None).code(), "M ");
        assert_eq!(
            file(Some(Change::Added), Some(Change::Modified)).change(),
            Change::Added
        );
        assert_eq!(
            file(None, Some(Change::Conflicted)).change(),
            Change::Conflicted
        );
        assert!(file(Some(Change::Modified), None).fully_staged());
        assert!(!file(Some(Change::Modified), Some(Change::Modified)).fully_staged());
    }
}
