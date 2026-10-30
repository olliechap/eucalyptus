//! Where a game in its own repository gets the engine (MCP-17): the engine's git URL and one
//! commit, checked before anything is written, and where in the file system the repository may
//! go.

use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::NewGameError;

/// The engine's repository, which a game in its own repository depends on by default.
pub const ENGINE_GIT: &str = "https://github.com/olliechap/eucalyptus";

/// URL schemes Cargo fetches a git dependency over.
const SCHEMES: &[&str] = &["https", "http", "ssh", "git", "file"];

/// Where a game in its own repository gets the engine: one git repository at one commit, the
/// `git` and `rev` of every engine line in its `[workspace.dependencies]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineRef {
    pub git: String,
    /// A full 40-character commit id.
    pub rev: String,
}

impl EngineRef {
    /// `rev` of the engine at `git`. Refuses anything but a full commit id, so every engine
    /// line of the game names the same commit, and any `git` but a URL Cargo can fetch that
    /// carries no credential and needs no escaping in TOML.
    pub fn new(git: &str, rev: &str) -> Result<Self, NewGameError> {
        let full = rev.len() == 40 && rev.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !full {
            return Err(NewGameError::Engine(format!(
                "`{rev}` is not a full commit id: give the 40 lower-case hex digits"
            )));
        }
        check_git_url(git).map_err(|why| NewGameError::Engine(format!("engine_git {why}")))?;
        Ok(Self {
            git: git.to_string(),
            rev: rev.to_string(),
        })
    }

    /// The commit the engine checkout at `root` is on, at `git`. It must be on a
    /// remote-tracking branch, so a new game never pins a commit nobody else can fetch.
    pub fn current(root: &Path, git: &str) -> Result<Self, NewGameError> {
        let head = run_git(root, &["rev-parse", "HEAD"]).ok_or_else(|| {
            NewGameError::Engine(format!(
                "{} is not a git checkout, so name the engine commit",
                root.display()
            ))
        })?;
        let remotes = run_git(
            root,
            &[
                "for-each-ref",
                "--contains",
                "HEAD",
                "--format=%(refname)",
                "refs/remotes",
            ],
        )
        .unwrap_or_default();
        if remotes.is_empty() {
            return Err(NewGameError::Engine(format!(
                "the engine checkout's commit {head} is on no remote branch, so a new game could not fetch it. Push it (or fetch, if it is pushed), or name a pushed commit, such as `git merge-base HEAD origin/main`"
            )));
        }
        Self::new(git, &head)
    }
}

/// Why `git` is not a URL a new game may name, or `Ok`.
pub(crate) fn check_git_url(git: &str) -> Result<(), String> {
    if git
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '"' || c == '\\')
    {
        return Err("may not hold spaces, quotes, backslashes or control characters".into());
    }
    if git.contains(['?', '#']) {
        return Err("may not have a query or fragment".into());
    }
    let Some((scheme, rest)) = git.split_once("://") else {
        return Err(format!(
            "`{git}` is not a URL: Cargo takes `https://`, `ssh://` or `file://` (for ssh, write `ssh://git@host/path`)"
        ));
    };
    let scheme = scheme.to_ascii_lowercase();
    if !SCHEMES.contains(&scheme.as_str()) {
        return Err(format!(
            "has the scheme `{scheme}`; use one of {}",
            SCHEMES.join(", ")
        ));
    }
    let authority = rest.split('/').next().unwrap_or_default();
    if let Some((userinfo, _)) = authority.rsplit_once('@') {
        // A token would be written into the game's manifest, game.ron and README.
        if userinfo.contains(':') || scheme.starts_with("http") {
            return Err(
                "may not carry a credential: give git one through its own configuration".into(),
            );
        }
    }
    Ok(())
}

/// The trimmed output of `git args` in `dir`, or `None` when it fails.
pub(crate) fn run_git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Refuses a commit the engine checkout at `root` does not have.
pub(crate) fn check_commit(root: &Path, rev: &str) -> Result<(), NewGameError> {
    run_git(root, &["cat-file", "-e", &format!("{rev}^{{commit}}")])
        .map(|_| ())
        .ok_or_else(|| {
            NewGameError::Engine(format!(
                "commit {rev} is not in the engine checkout at {}: fetch it first",
                root.display()
            ))
        })
}

/// `path` (relative to the project root) at `rev`, read from the engine's history rather than
/// the working tree, so a new game gets the file the commit it pins has. `None` when the commit
/// has no such file; check the commit itself first with [`check_commit`].
pub(crate) fn git_file(root: &Path, rev: &str, path: &str) -> Result<Option<String>, NewGameError> {
    let output = Command::new("git")
        .args(["show", &format!("{rev}:./{path}")])
        .current_dir(root)
        .output()
        .map_err(|err| NewGameError::Engine(format!("git show: {err}")))?;
    if !output.status.success() {
        return Ok(None);
    }
    String::from_utf8(output.stdout)
        .map(Some)
        .map_err(|_| NewGameError::Engine(format!("{path} at {rev} is not UTF-8")))
}

/// The engine checkout at `root` and every worktree of it: a game's repository goes in none of
/// them. Just `root` when it is not a git checkout.
pub fn engine_checkouts(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![resolved(root)];
    let listed = run_git(root, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    for line in listed.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            out.push(resolved(Path::new(path)));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Where a game's repository goes when none is named: a folder named `slug` beside the main
/// engine checkout, even when `root` is one of its worktrees.
pub fn default_repository(root: &Path, slug: &str) -> PathBuf {
    let main = run_git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .and_then(|common| Path::new(&common).parent().map(Path::to_path_buf))
    .unwrap_or_else(|| root.to_path_buf());
    let main = resolved(&main);
    main.parent().unwrap_or(&main).join(slug)
}

/// Refuses a repository inside the engine checkout at `root` or one of its worktrees.
pub fn check_outside_engine(root: &Path, repository: &Path) -> Result<(), NewGameError> {
    let target = resolved(repository);
    for checkout in engine_checkouts(root) {
        if target.starts_with(&checkout) {
            return Err(NewGameError::Engine(format!(
                "{} is inside the engine checkout {}; a game's repository goes outside it",
                repository.display(),
                checkout.display()
            )));
        }
    }
    Ok(())
}

/// `path` made absolute with `.` and `..` gone and symbolic links of the part that exists
/// followed, so two spellings of one folder compare equal.
fn resolved(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut clean = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            other => clean.push(other),
        }
    }
    let mut existing = clean.as_path();
    let mut rest = Vec::new();
    while !existing.exists() {
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return clean,
        }
    }
    let mut out = std::fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    // Windows' canonical form starts `\\?\`, which nobody types; keep the spelling given then.
    if out.to_string_lossy().starts_with(r"\\?\") {
        out = existing.to_path_buf();
    }
    for name in rest.into_iter().rev() {
        out.push(name);
    }
    out
}
