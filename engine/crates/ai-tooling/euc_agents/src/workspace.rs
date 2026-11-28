//! Task workspaces: one git worktree per task, and the write-set check at submission (AGENT-02).
//!
//! [`Workspace::create`] adds a worktree at `.eucalyptus/worktrees/<task>` on a new branch
//! `agents/<task>`, at the repository's current commit. The harness works there, and builds into
//! the main checkout's `engine/target` through `CARGO_TARGET_DIR`, so the first build of a small
//! change is incremental. [`Workspace::check_write_set`] lists every path the task changed since
//! that commit (committed, staged, edited or new) that its write set does not allow, and
//! [`Workspace::remove`] deletes the worktree and its branch.
//!
//! Everything goes through the `git` program; there is no git library. Nothing here pushes, and
//! nothing touches the main worktree's index: `git` runs with `GIT_DIR`, `GIT_INDEX_FILE` and
//! `GIT_WORK_TREE` cleared, so a hook's environment cannot point it at another index.
//!
//! A path is refused, whatever the write set says, when it is not UTF-8, is absolute, holds a
//! `..`, `.`, empty or `.git` component, a backslash, a colon or a control character, or a name
//! ending in a dot or space (which Windows strips), when it is or was a symlink or a submodule,
//! or when a folder on its way is a symlink. Write-set patterns follow the plan's rules (a path
//! with no wildcard covers everything under it, `*` stays within a name, `**` spans folders) and
//! match case-sensitively; a pattern that is absolute or holds `..` or a backslash matches
//! nothing.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::gates::in_source_folder;
use crate::plan::{components, wildcard};

/// A workspace's lock file name.
const LOCK: &str = "Cargo.lock";

/// Why a lock the write set allows is still refused (AGENT-16).
pub const UNPAIRED_LOCK: &str = "a lock changes only with a Cargo.toml of its workspace; a \
     lock-only change (cargo update) is a person's task, not an implementation task";

/// The last component of a path as git prints it.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Where worktrees go, from the repository root. `.eucalyptus/` is git-ignored.
pub const WORKTREE_DIR: &str = ".eucalyptus/worktrees";

/// The prefix of a task's branch.
pub const BRANCH_PREFIX: &str = "agents/";

/// A task's git worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub task: String,
    pub path: PathBuf,
    pub branch: String,
    /// The repository the worktree belongs to.
    pub repo: PathBuf,
    /// The commit the branch started at, which the write-set check diffs against.
    pub base_commit: String,
}

/// Why a workspace could not be made, found or removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceError {
    /// The task id cannot name a folder and a branch.
    BadTask(String),
    /// A worktree for the task is already there.
    Exists(PathBuf),
    /// No worktree for the task.
    Missing(PathBuf),
    /// A `git` command failed.
    Git {
        command: String,
        message: String,
    },
    Io(String),
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadTask(task) => write!(
                f,
                "task id {task:?} must be 1 to 64 letters, digits, '-', '_' or '.', not starting with '-' or '.'"
            ),
            Self::Exists(path) => write!(f, "a workspace is already at {}", path.display()),
            Self::Missing(path) => write!(f, "no workspace at {}", path.display()),
            Self::Git { command, message } => write!(f, "git {command}: {message}"),
            Self::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for WorkspaceError {}

fn valid_task(task: &str) -> bool {
    !task.is_empty()
        && task.len() <= 64
        && !task.starts_with(['-', '.'])
        && !task.ends_with(".lock")
        && !task.contains("..")
        && task
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Runs `git` in `dir` and returns what it printed.
fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, WorkspaceError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| WorkspaceError::Git {
            command: args.join(" "),
            message: e.to_string(),
        })?;
    if !output.status.success() {
        return Err(WorkspaceError::Git {
            command: args.join(" "),
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(output.stdout)
}

fn io(what: &str, path: &Path, error: std::io::Error) -> WorkspaceError {
    WorkspaceError::Io(format!("could not {what} {}: {error}", path.display()))
}

impl Workspace {
    fn at(repo: &Path, task: &str) -> Result<(PathBuf, PathBuf), WorkspaceError> {
        if !valid_task(task) {
            return Err(WorkspaceError::BadTask(task.to_string()));
        }
        let dir = WORKTREE_DIR
            .split('/')
            .fold(repo.to_path_buf(), |dir, part| dir.join(part));
        Ok((dir.join(task), dir.join(format!("{task}.base"))))
    }

    /// Adds a worktree for `task` at the current commit of the repository at `repo`.
    pub fn create(repo: &Path, task: &str) -> Result<Workspace, WorkspaceError> {
        let (path, base_file) = Self::at(repo, task)?;
        if path.exists() || base_file.exists() {
            return Err(WorkspaceError::Exists(path));
        }
        let base_commit = String::from_utf8_lossy(&git(repo, &["rev-parse", "--verify", "HEAD"])?)
            .trim()
            .to_string();
        let dir = path.parent().unwrap_or(repo);
        std::fs::create_dir_all(dir).map_err(|e| io("make", dir, e))?;
        // The folder stays out of `git status` even where `.eucalyptus/` is not ignored.
        let ignore = dir.join(".gitignore");
        if !ignore.exists() {
            std::fs::write(&ignore, "*\n").map_err(|e| io("write", &ignore, e))?;
        }
        let branch = format!("{BRANCH_PREFIX}{task}");
        let target = path.to_string_lossy().into_owned();
        git(
            repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                &branch,
                &target,
                &base_commit,
            ],
        )?;
        std::fs::write(&base_file, format!("{base_commit}\n"))
            .map_err(|e| io("write", &base_file, e))?;
        Ok(Workspace {
            task: task.to_string(),
            path,
            branch,
            repo: repo.to_path_buf(),
            base_commit,
        })
    }

    /// The workspace [`Workspace::create`] made for `task` earlier.
    pub fn open(repo: &Path, task: &str) -> Result<Workspace, WorkspaceError> {
        let (path, base_file) = Self::at(repo, task)?;
        if !path.is_dir() {
            return Err(WorkspaceError::Missing(path));
        }
        let base_commit = std::fs::read_to_string(&base_file)
            .map_err(|e| io("read", &base_file, e))?
            .trim()
            .to_string();
        Ok(Workspace {
            task: task.to_string(),
            path,
            branch: format!("{BRANCH_PREFIX}{task}"),
            repo: repo.to_path_buf(),
            base_commit,
        })
    }

    /// The build folder the worktree shares with the main checkout, for `CARGO_TARGET_DIR`.
    pub fn target_dir(&self) -> PathBuf {
        self.repo.join("engine").join("target")
    }

    /// Every path changed since the base commit, in the worktree's history, index, files and new
    /// files, with whether it is or was a symlink or submodule.
    fn changes(&self) -> Result<Vec<(Vec<u8>, bool)>, WorkspaceError> {
        let mut changes = Vec::new();
        for cached in [false, true] {
            let mut args = vec!["diff", "--raw", "-z", "--no-renames", "--no-ext-diff"];
            if cached {
                args.push("--cached");
            }
            args.push(&self.base_commit);
            let out = git(&self.path, &args)?;
            let mut fields = out.split(|&b| b == 0).filter(|f| !f.is_empty());
            while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
                // `:<old mode> <new mode> <old id> <new id> <status>`.
                let meta = String::from_utf8_lossy(meta);
                let special = meta
                    .trim_start_matches(':')
                    .split(' ')
                    .take(2)
                    .any(|mode| mode == "120000" || mode == "160000");
                changes.push((path.to_vec(), special));
            }
        }
        let out = git(
            &self.path,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )?;
        for path in out.split(|&b| b == 0).filter(|f| !f.is_empty()) {
            changes.push((path.to_vec(), false));
        }
        Ok(changes)
    }

    /// The change since the base commit: every changed path with its bytes at the base commit
    /// and in the worktree now. Symlinks and submodules are listed with no bytes.
    pub fn change_set(&self) -> Result<crate::gates::ChangeSet, WorkspaceError> {
        let mut paths: Vec<(String, bool)> = self
            .changes()?
            .into_iter()
            .map(|(raw, special)| (String::from_utf8_lossy(&raw).into_owned(), special))
            .collect();
        paths.sort();
        paths.dedup_by(|a, b| a.0 == b.0);
        let mut files = Vec::new();
        for (path, special) in paths {
            // A side over the scan limit is not read: the gate engine gates it unread (AGENT-18).
            let oversized = !special
                && path_problem(&path).is_none()
                && (self.base_size(&path) > crate::gates::SCAN_MAX_BYTES
                    || (!self.through_symlink(&path)
                        && std::fs::metadata(self.path.join(&path))
                            .is_ok_and(|meta| meta.len() > crate::gates::SCAN_MAX_BYTES)));
            let (before, after) = if special || oversized || path_problem(&path).is_some() {
                (None, None)
            } else {
                let before = git(
                    &self.path,
                    &["show", &format!("{}:{path}", self.base_commit)],
                )
                .ok();
                let after = if self.through_symlink(&path) {
                    None
                } else {
                    std::fs::read(self.path.join(&path)).ok()
                };
                (before, after)
            };
            files.push(crate::gates::FileChange {
                path,
                before,
                after,
                oversized,
            });
        }
        Ok(crate::gates::ChangeSet { files })
    }

    /// The size of `path` at the base commit, or 0 when it was not there.
    fn base_size(&self, path: &str) -> u64 {
        git(
            &self.path,
            &["cat-file", "-s", &format!("{}:{path}", self.base_commit)],
        )
        .ok()
        .and_then(|out| String::from_utf8_lossy(&out).trim().parse().ok())
        .unwrap_or(0)
    }

    /// What is left of `task`'s workspace when its worktree is gone: its `.base` file and its
    /// branch, each named if there (AGENT-18). Either means the task had a workspace.
    pub fn leftovers(repo: &Path, task: &str) -> Vec<String> {
        let Ok((_, base_file)) = Self::at(repo, task) else {
            return Vec::new();
        };
        let mut left = Vec::new();
        if base_file.exists() {
            left.push(base_file.display().to_string());
        }
        let branch = format!("refs/heads/{BRANCH_PREFIX}{task}");
        if git(repo, &["rev-parse", "--verify", "--quiet", &branch]).is_ok() {
            left.push(format!("branch {BRANCH_PREFIX}{task}"));
        }
        left
    }

    /// Whether a folder on the way to `path`, or the file itself, is a symlink on disk.
    fn through_symlink(&self, path: &str) -> bool {
        let mut at = self.path.clone();
        path.split('/').any(|part| {
            at.push(part);
            at.symlink_metadata()
                .is_ok_and(|meta| meta.file_type().is_symlink())
        })
    }

    /// The paths changed since the base commit that `allowed` does not allow, sorted. `Err` holds
    /// them, or what went wrong when the diff could not be read: either way the submission is
    /// refused.
    ///
    /// A changed `Cargo.lock` the set allows is still refused unless the diff also changes a
    /// manifest of the same workspace ([`Self::lock_paired`]): a lock changes only with its
    /// `Cargo.toml`, and a lock-only change (`cargo update`) is a person's task, not an
    /// implementation task (AGENT-16). Its entry is `<path>: ` and the reason, so the person sees
    /// why.
    pub fn check_write_set(&self, allowed: &[String]) -> Result<(), Vec<String>> {
        let changes = self.changes().map_err(|e| vec![e.to_string()])?;
        let paths: Vec<&str> = changes
            .iter()
            .filter_map(|(raw, _)| std::str::from_utf8(raw).ok())
            .collect();
        let mut offending: Vec<String> = changes
            .iter()
            .filter_map(|(raw, special)| {
                let Ok(path) = std::str::from_utf8(raw) else {
                    return Some(String::from_utf8_lossy(raw).into_owned());
                };
                let refused = *special
                    || path_problem(path).is_some()
                    || !allowed.iter().any(|pattern| covers(pattern, path))
                    || self.through_symlink(path);
                if refused {
                    Some(path.to_string())
                } else if file_name(path) == LOCK && !self.lock_paired(path, &paths) {
                    Some(format!("{path}: {UNPAIRED_LOCK}"))
                } else {
                    None
                }
            })
            .collect();
        offending.sort();
        offending.dedup();
        if offending.is_empty() {
            Ok(())
        } else {
            Err(offending)
        }
    }

    /// Whether `changed` holds a manifest of the workspace whose lock is `lock`: a `Cargo.toml`
    /// under the lock's folder, outside a `src`, `tests`, `benches` or `examples` folder (where
    /// the gates read no manifest), with no `Cargo.lock` in the worktree in a folder between the
    /// two (which would make it another workspace's).
    fn lock_paired(&self, lock: &str, changed: &[&str]) -> bool {
        let root = &lock[..lock.len() - LOCK.len()];
        changed.iter().any(|manifest| {
            let Some(inner) = manifest.strip_prefix(root) else {
                return false;
            };
            if file_name(manifest) != "Cargo.toml" || in_source_folder(manifest) {
                return false;
            }
            let mut folder = self.path.join(root);
            let mut parts: Vec<&str> = inner.split('/').collect();
            parts.pop();
            !parts.iter().any(|part| {
                folder.push(part);
                folder.join(LOCK).exists()
            })
        })
    }

    /// Deletes the worktree, with any work in it, and its branch.
    pub fn remove(self) -> Result<(), WorkspaceError> {
        let path = self.path.to_string_lossy().into_owned();
        git(
            &self.repo,
            &["worktree", "remove", "--force", "--force", &path],
        )?;
        git(&self.repo, &["branch", "--quiet", "-D", &self.branch])?;
        let (_, base_file) = Self::at(&self.repo, &self.task)?;
        match std::fs::remove_file(&base_file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io("remove", &base_file, e)),
            _ => Ok(()),
        }
    }
}

/// Why `path`, as git prints it, is refused whatever the write set says.
pub fn path_problem(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return Some("empty");
    }
    if path.starts_with('/') {
        return Some("absolute");
    }
    if path.contains('\\') {
        return Some("backslash");
    }
    if path.contains(':') {
        return Some("colon, a Windows drive or stream");
    }
    if path.chars().any(char::is_control) {
        return Some("control character");
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Some("empty, '.' or '..' component");
        }
        if part.eq_ignore_ascii_case(".git") {
            return Some(".git");
        }
        if part.ends_with(['.', ' ']) {
            return Some("name ending in a dot or space");
        }
    }
    None
}

/// Whether the write-set `pattern` allows `path`. Case-sensitive.
pub fn covers(pattern: &str, path: &str) -> bool {
    if pattern.starts_with('/')
        || pattern.contains('\\')
        || pattern.split('/').any(|part| part == "..")
    {
        return false;
    }
    let pattern = components(pattern);
    let path: Vec<&str> = path.split('/').collect();
    matches(&pattern, &path)
}

fn matches(pattern: &[&str], path: &[&str]) -> bool {
    match (pattern.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            matches(&pattern[1..], path) || (!path.is_empty() && matches(pattern, &path[1..]))
        }
        (None, Some(_)) | (Some(_), None) => false,
        (Some(name), Some(part)) => {
            let fits = if name.contains('*') {
                wildcard(name, part)
            } else {
                name == part
            };
            fits && matches(&pattern[1..], &path[1..])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert!(covers("src/ok", "src/ok/a.rs"));
        assert!(covers("notes.md", "notes.md"));
        assert!(!covers("notes.md", "notes.md.bak"));
        assert!(covers("src/**/*.rs", "src/a/b/c.rs"));
        assert!(covers("src/*.rs", "src/c.rs"));
        assert!(!covers("src/*.rs", "src/a/c.rs"));
        assert!(!covers("src/ok", "src/okay/a.rs"));
        assert!(!covers("src/ok", "Src/ok/a.rs"));
        assert!(!covers("src/ok/../..", "x"));
        assert!(!covers("/src", "src/a"));
        assert!(!covers("src\\ok", "src/ok/a"));
        assert_eq!(path_problem("a/b.rs"), None);
        assert!(path_problem("a/../b").is_some());
        assert!(path_problem("a/.GIT/config").is_some());
    }

    #[test]
    fn task_ids() {
        for good in ["12", "T-12", "ui_02", "a.b"] {
            assert!(valid_task(good), "{good}");
        }
        for bad in [
            "",
            "-x",
            ".x",
            "a/b",
            "a..b",
            "x.lock",
            "a b",
            "ü",
            &"x".repeat(65),
        ] {
            assert!(!valid_task(bad), "{bad}");
        }
    }
}
