//! [`GitBackend`]: [`VcsProvider`] over the `git` and `git lfs` command lines.
//!
//! Every call runs `git` with an argument list, never through a shell, after checking each path
//! stays inside the working tree and each name is one Git accepts. Pathspecs are literal, so a
//! file name is never read as a pattern. Git never prompts: a call that needs a password the
//! credential helper does not have fails with Git's message instead of waiting.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

use euc_collab::locks::now;
use euc_collab::paths::{attribute_pattern_ok, repo_path};
use euc_collab::vcs::MAX_TEXT_DIFF;
use euc_collab::{
    Change, ChangeRef, Changelist, DiffLine, EventCursor, FileDiff, FileStatus, ForgeEvent,
    HeadInfo, LineKind, LocalLocks, LocalWhy, LockInfo, LockKind, LockMode, LockOutcome,
    MergeStatus, RevisionInfo, ShelfId, SyncReport, SyncScope, VcsCaps, VcsError, VcsProvider,
    VcsRevision,
};

use crate::lfs::{self, CachedLock, LfsCache};
use crate::parse;

/// How to run `git`: which program, extra environment, and who takes local locks.
#[derive(Clone, Debug, Default)]
pub struct GitOptions {
    /// The `git` program. `None` finds `git` on `PATH`.
    pub program: Option<PathBuf>,
    /// Set for every `git` command, after the backend's own (`GIT_TERMINAL_PROMPT=0`).
    pub env: Vec<(OsString, OsString)>,
    /// The name local locks are taken under. `None` uses `git config user.name`.
    pub person: Option<String>,
}

/// A Git working tree, with Git LFS when it is installed.
pub struct GitBackend {
    root: PathBuf,
    common_dir: PathBuf,
    program: PathBuf,
    env: Vec<(OsString, OsString)>,
    person: String,
    lfs: OnceLock<Option<String>>,
}

impl GitBackend {
    /// Opens the repository that holds `dir`.
    pub fn open(dir: &Path) -> Result<Self, VcsError> {
        Self::open_with(dir, GitOptions::default())
    }

    pub fn open_with(dir: &Path, options: GitOptions) -> Result<Self, VcsError> {
        let program = options.program.unwrap_or_else(|| PathBuf::from("git"));
        let probe = Self {
            root: dir.to_path_buf(),
            common_dir: dir.to_path_buf(),
            program,
            env: options.env,
            person: String::new(),
            lfs: OnceLock::new(),
        };
        let out = probe
            .run_in(
                dir,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--show-toplevel",
                    "--git-common-dir",
                ],
            )
            .map_err(|err| match err {
                VcsError::Failed { message, .. }
                    if message.to_lowercase().contains("not a git repository") =>
                {
                    VcsError::NotARepository(dir.to_path_buf())
                }
                VcsError::Failed { message, .. }
                    if message.contains("this operation must be run in a work tree") =>
                {
                    VcsError::NotARepository(dir.to_path_buf())
                }
                other => other,
            })?;
        let text = String::from_utf8_lossy(&out);
        let mut lines = text.lines();
        let root = PathBuf::from(lines.next().unwrap_or_default().trim());
        let common = PathBuf::from(lines.next().unwrap_or_default().trim());
        let common_dir = if common.is_absolute() {
            common
        } else {
            root.join(common)
        };
        let mut backend = Self {
            root,
            common_dir,
            ..probe
        };
        backend.person = match options.person.filter(|name| !name.trim().is_empty()) {
            Some(name) => name.trim().to_string(),
            None => backend
                .config("user.name")
                .unwrap_or_else(|| "someone".to_string()),
        };
        Ok(backend)
    }

    /// Makes a new repository in `dir` and opens it.
    pub fn init(dir: &Path, options: GitOptions) -> Result<Self, VcsError> {
        fs::create_dir_all(dir)?;
        let probe = Self {
            root: dir.to_path_buf(),
            common_dir: dir.join(".git"),
            program: options
                .program
                .clone()
                .unwrap_or_else(|| PathBuf::from("git")),
            env: options.env.clone(),
            person: String::new(),
            lfs: OnceLock::new(),
        };
        probe.run_in(dir, &["init", "--quiet"])?;
        Self::open_with(dir, options)
    }

    /// The branch and every changed file, from one `git status`.
    pub fn snapshot(&self) -> Result<(HeadInfo, Vec<FileStatus>), VcsError> {
        let out = self.run(&[
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
        ])?;
        Ok(parse::status_v2(&out))
    }

    /// The name local locks are taken under.
    pub fn person(&self) -> &str {
        &self.person
    }

    /// The repository's shared git folder: every worktree of the clone has the same one.
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// The `git lfs version` line, when Git LFS is installed.
    pub fn lfs_version(&self) -> Option<&str> {
        self.lfs
            .get_or_init(|| {
                self.run(&["lfs", "version"])
                    .ok()
                    .map(|out| String::from_utf8_lossy(&out).trim().to_string())
            })
            .as_deref()
    }

    /// Patterns the root `.gitattributes` stores in LFS, each with whether it is lockable.
    pub fn lfs_attributes(&self) -> Vec<(String, bool)> {
        fs::read_to_string(self.root.join(".gitattributes"))
            .map(|text| parse::lfs_attributes(&text))
            .unwrap_or_default()
    }

    /// The patterns the root `.gitattributes` stores in LFS.
    pub fn lfs_patterns(&self) -> Vec<String> {
        self.lfs_attributes()
            .into_iter()
            .map(|(pattern, _)| pattern)
            .collect()
    }

    /// Stores files matching `patterns` in Git LFS as lockable, through `git lfs track`, which
    /// writes `.gitattributes`. Sets up LFS in this repository first when it is not. Returns
    /// the patterns it added; ones already tracked are skipped.
    pub fn track_in_lfs(&self, patterns: &[String]) -> Result<Vec<String>, VcsError> {
        if self.lfs_version().is_none() {
            return Err(VcsError::LfsMissing);
        }
        for pattern in patterns {
            if !attribute_pattern_ok(pattern) {
                return Err(VcsError::BadName(pattern.clone()));
            }
        }
        if self.config("filter.lfs.process").is_none() {
            self.run(&["lfs", "install", "--local"])?;
        }
        let known = self.lfs_attributes();
        let mut added = Vec::new();
        for pattern in patterns {
            if known
                .iter()
                .any(|(tracked, lockable)| tracked == pattern && *lockable)
            {
                continue;
            }
            self.run(&["lfs", "track", "--lockable", pattern])?;
            added.push(pattern.clone());
        }
        Ok(added)
    }

    /// Remote names.
    pub fn remotes(&self) -> Vec<String> {
        self.run(&["remote"])
            .map(|out| {
                String::from_utf8_lossy(&out)
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The remote the current branch follows, else `origin`, else the only remote.
    pub fn default_remote(&self) -> Option<String> {
        let remotes = self.remotes();
        let branch = self.head().ok().and_then(|head| head.branch);
        if let Some(remote) = branch
            .and_then(|branch| self.config(&format!("branch.{branch}.remote")))
            .filter(|remote| remotes.contains(remote))
        {
            return Some(remote);
        }
        if remotes.iter().any(|remote| remote == "origin") {
            return Some("origin".into());
        }
        (remotes.len() == 1).then(|| remotes[0].clone())
    }

    /// One `git config` value.
    pub fn config(&self, key: &str) -> Option<String> {
        self.run(&["config", "--get", key])
            .ok()
            .map(|out| String::from_utf8_lossy(&out).trim().to_string())
            .filter(|value| !value.is_empty())
    }

    fn command_in(&self, dir: &Path) -> Command {
        let mut command = Command::new(&self.program);
        command
            .arg("-C")
            .arg(dir)
            .arg("--literal-pathspecs")
            .args(["-c", "core.quotepath=false"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null());
        for (key, value) in &self.env {
            command.env(key, value);
        }
        command
    }

    fn finish(
        &self,
        args: &[&OsStr],
        output: std::io::Result<Output>,
    ) -> Result<Vec<u8>, VcsError> {
        let label = || {
            let words: Vec<String> = args
                .iter()
                .take(2)
                .map(|arg| arg.to_string_lossy().into_owned())
                .filter(|word| !word.starts_with('-'))
                .collect();
            format!("git {}", words.join(" "))
        };
        let output = output.map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                VcsError::ToolMissing("git".into())
            } else {
                VcsError::Io(err)
            }
        })?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            let mut message = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if message.is_empty() {
                message = String::from_utf8_lossy(&output.stdout).trim().to_string();
            }
            Err(VcsError::Failed {
                command: label(),
                message: plain(&message),
            })
        }
    }

    fn run_in<S: AsRef<OsStr>>(&self, dir: &Path, args: &[S]) -> Result<Vec<u8>, VcsError> {
        let args: Vec<&OsStr> = args.iter().map(AsRef::as_ref).collect();
        let output = self.command_in(dir).args(&args).output();
        self.finish(&args, output)
    }

    fn run<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<Vec<u8>, VcsError> {
        self.run_in(&self.root, args)
    }

    fn run_with_input<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        input: &[u8],
    ) -> Result<Vec<u8>, VcsError> {
        let args: Vec<&OsStr> = args.iter().map(AsRef::as_ref).collect();
        let mut command = self.command_in(&self.root);
        command
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = command.spawn().and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(input)?;
            }
            child.wait_with_output()
        });
        self.finish(&args, output)
    }

    /// `git <args> -- <paths>`, with each path checked first.
    fn run_paths(&self, args: &[&str], paths: &[PathBuf]) -> Result<Vec<u8>, VcsError> {
        let mut all: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        all.push("--".into());
        for path in paths {
            all.push(repo_path(path)?);
        }
        self.run(&all)
    }

    /// The commit a revision names, for `git`'s arguments.
    fn rev(&self, rev: &VcsRevision) -> Result<String, VcsError> {
        match rev {
            VcsRevision::Head => Ok("HEAD".into()),
            VcsRevision::Latest => Ok("@{upstream}".into()),
            VcsRevision::Id(id) => {
                let id = id.trim();
                let ok = !id.is_empty()
                    && !id.starts_with('-')
                    && !id.contains(':')
                    && id.chars().all(|c| !c.is_whitespace() && !c.is_control());
                if ok {
                    Ok(id.to_string())
                } else {
                    Err(VcsError::BadName(id.to_string()))
                }
            }
            VcsRevision::Staged | VcsRevision::Working => Err(VcsError::BadName(
                "the staging area and the working tree are not commits".into(),
            )),
        }
    }

    fn has_commits(&self) -> bool {
        self.run(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .is_ok()
    }

    /// Git's empty tree, for comparing with nothing.
    fn empty_tree(&self) -> Result<String, VcsError> {
        let out = self.run_with_input(&["hash-object", "-t", "tree", "--stdin"], b"")?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    /// The size of `path` at a revision, `None` where it does not exist.
    fn size_at(&self, path: &str, rev: &VcsRevision) -> Option<u64> {
        let spec = match rev {
            VcsRevision::Working => {
                return fs::metadata(self.root.join(path))
                    .ok()
                    .map(|meta| meta.len())
            }
            VcsRevision::Staged => format!(":{path}"),
            other => format!("{}:{path}", self.rev(other).ok()?),
        };
        // The blob may be an LFS pointer; then the real size is in it.
        let blob = self.run(&["cat-file", "blob", &spec]).ok()?;
        Some(parse::lfs_pointer(&blob).map_or(blob.len() as u64, |(_, size)| size))
    }

    /// True when `path` is in the index.
    fn tracked(&self, path: &str) -> bool {
        self.run(&["ls-files", "--error-unmatch", "--", path])
            .is_ok()
    }

    /// Reads a Git LFS object from this clone's store, without the network.
    fn lfs_object(&self, oid: &str) -> Option<Vec<u8>> {
        if oid.len() < 5 || !oid.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        fs::read(
            self.common_dir
                .join("lfs/objects")
                .join(&oid[..2])
                .join(&oid[2..4])
                .join(oid),
        )
        .ok()
    }

    /// The remote LFS locks go to, or why there is none.
    fn lock_remote(&self) -> Result<String, LocalWhy> {
        if self.lfs_version().is_none() {
            return Err(LocalWhy::LfsMissing);
        }
        let remote = self.default_remote().ok_or(LocalWhy::NoRemote)?;
        let url = self
            .config(&format!("remote.{remote}.url"))
            .unwrap_or_default();
        let lfs_url = self.config("lfs.url");
        // A folder or file:// remote has no LFS server to keep locks, unless lfs.url names one.
        let local = lfs_url.is_none()
            && (url.starts_with('/')
                || url.starts_with("file:")
                || url.starts_with('.')
                || Path::new(&url).is_absolute());
        let cache = LfsCache::read(&self.common_dir);
        if local || cache.unsupported.contains(&url) {
            return Err(LocalWhy::Unsupported { remote });
        }
        Ok(remote)
    }

    /// Takes a lock in the local record. Git LFS keeps lockable files read-only until they are
    /// locked, so a granted lock makes the file writable, as `git lfs lock` does.
    fn lock_locally(&self, file: &str) -> Result<LockOutcome, VcsError> {
        let outcome = self.local_locks().lock(file, &self.person)?;
        if matches!(outcome, LockOutcome::Granted(_)) {
            let _ = make_writable(&self.root.join(file));
        }
        Ok(outcome)
    }

    fn local_locks(&self) -> LocalLocks {
        LocalLocks::in_git_dir(&self.common_dir)
    }

    fn mark_unsupported(&self, remote: &str) {
        let url = self
            .config(&format!("remote.{remote}.url"))
            .unwrap_or_default();
        let mut cache = LfsCache::read(&self.common_dir);
        if !cache.unsupported.contains(&url) {
            cache.unsupported.push(url);
            let _ = cache.write(&self.common_dir);
        }
    }

    /// Keeps the cached list of remote locks in step after this backend took or gave one back.
    fn cache_lock(&self, path: &str, lock: Option<LockInfo>) {
        let mut cache = LfsCache::read(&self.common_dir);
        cache.locks.retain(|cached| cached.path != path);
        if let Some(lock) = lock {
            cache.locks.push(CachedLock::of(&lock));
        }
        let _ = cache.write(&self.common_dir);
    }

    /// Asks the remote who holds `path`.
    fn lfs_holder(&self, remote: &str, path: &str) -> Option<LockInfo> {
        let out = self
            .run(&[
                "lfs",
                "locks",
                "--json",
                &format!("--remote={remote}"),
                &format!("--path={path}"),
            ])
            .ok()?;
        lfs::parse_locks(&out)
            .into_iter()
            .find(|lock| lock.path == path)
            .map(|lock| lock.info(false))
    }

    /// The text diff for a file `git diff` does not know yet: every line added.
    fn untracked_diff(&self, path: &str) -> Result<FileDiff, VcsError> {
        let bytes = fs::read(self.root.join(path))?;
        let size = Some(bytes.len() as u64);
        if parse::looks_binary(&bytes) {
            return Ok(FileDiff::Binary {
                before: None,
                after: size,
                lfs: false,
            });
        }
        if bytes.len() > MAX_TEXT_DIFF {
            return Ok(FileDiff::TooLarge {
                before: None,
                after: size,
            });
        }
        match String::from_utf8(bytes) {
            Ok(text) => Ok(FileDiff::Text(
                text.lines()
                    .enumerate()
                    .map(|(at, line)| DiffLine {
                        kind: LineKind::Added,
                        old: None,
                        new: Some(at as u32 + 1),
                        text: line.to_string(),
                    })
                    .collect(),
            )),
            Err(_) => Ok(FileDiff::Binary {
                before: None,
                after: size,
                lfs: false,
            }),
        }
    }
}

/// Lets the owner write the file, leaving everyone else's permissions as they are.
fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut perms = fs::metadata(path)?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(perms.mode() | 0o200);
    }
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(path, perms)
}

/// Git's message without its `fatal:` and `error:` prefixes and hint lines.
fn plain(message: &str) -> String {
    let lines: Vec<&str> = message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("hint:"))
        .map(|line| {
            line.trim_start_matches("fatal:")
                .trim_start_matches("error:")
                .trim()
        })
        .collect();
    lines.join("\n")
}

impl VcsProvider for GitBackend {
    fn name(&self) -> &'static str {
        "git-lfs"
    }

    fn capabilities(&self) -> VcsCaps {
        VcsCaps {
            exclusive_lock: matches!(self.lock_mode(), LockMode::Lfs { .. }),
            shelving: false,
            sparse: false,
            streams: false,
            staging: true,
            forge: false,
        }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn head(&self) -> Result<HeadInfo, VcsError> {
        let out = self.run(&[
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=no",
        ])?;
        Ok(parse::status_v2(&out).0)
    }

    fn status(&self, paths: &[PathBuf]) -> Result<Vec<FileStatus>, VcsError> {
        let out = self.run_paths(
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                "--untracked-files=all",
            ],
            paths,
        )?;
        Ok(parse::status_v2(&out).1)
    }

    fn diff(&self, path: &Path, a: VcsRevision, b: VcsRevision) -> Result<FileDiff, VcsError> {
        let file = repo_path(path)?;
        if a == b {
            return Ok(FileDiff::Same);
        }
        // Comparing something with the working tree or index of a file Git does not track yet.
        if matches!(b, VcsRevision::Working)
            && !matches!(a, VcsRevision::Id(_) | VcsRevision::Latest)
            && !self.tracked(&file)
        {
            return if self.root.join(&file).exists() {
                self.untracked_diff(&file)
            } else {
                Ok(FileDiff::Same)
            };
        }
        // Git compares an older side with a newer one; ask in that order and flip the answer.
        let order = |rev: &VcsRevision| match rev {
            VcsRevision::Working => 3,
            VcsRevision::Staged => 2,
            _ => 1,
        };
        let (old, new, flip) = if order(&a) > order(&b) {
            (b.clone(), a.clone(), true)
        } else {
            (a.clone(), b.clone(), false)
        };
        let base = |rev: &VcsRevision| -> Result<String, VcsError> {
            if *rev == VcsRevision::Head && !self.has_commits() {
                self.empty_tree()
            } else {
                self.rev(rev)
            }
        };
        let mut args: Vec<String> = vec![
            "diff".into(),
            "--no-color".into(),
            "--no-ext-diff".into(),
            "--no-textconv".into(),
        ];
        match (&old, &new) {
            (VcsRevision::Staged, VcsRevision::Working) => {}
            (rev, VcsRevision::Staged) => {
                args.push("--cached".into());
                args.push(base(rev)?);
            }
            (rev, VcsRevision::Working) => args.push(base(rev)?),
            (one, two) => {
                args.push(base(one)?);
                args.push(base(two)?);
            }
        }
        if flip {
            args.push("-R".into());
        }
        args.push("--".into());
        args.push(file.clone());
        let out = self.run(&args)?;
        if out.is_empty() {
            return Ok(FileDiff::Same);
        }
        let (before, after) = if flip { (&b, &a) } else { (&a, &b) };
        let sizes = || (self.size_at(&file, before), self.size_at(&file, after));
        if out.len() > MAX_TEXT_DIFF {
            let (before, after) = sizes();
            return Ok(FileDiff::TooLarge { before, after });
        }
        let text = String::from_utf8_lossy(&out);
        if text
            .lines()
            .take_while(|line| !line.starts_with("@@"))
            .any(|line| line.starts_with("Binary files") || line.starts_with("GIT binary patch"))
        {
            let (before, after) = sizes();
            return Ok(FileDiff::Binary {
                before,
                after,
                lfs: false,
            });
        }
        let lines = parse::lines_or_pointer(&text);
        match lines {
            parse::DiffText::Lines(lines) => Ok(FileDiff::Text(lines)),
            parse::DiffText::Pointer { before, after } => Ok(FileDiff::Binary {
                before,
                after,
                lfs: true,
            }),
        }
    }

    fn log(&self, path: Option<&Path>, limit: usize) -> Result<Vec<RevisionInfo>, VcsError> {
        if !self.has_commits() {
            return Ok(Vec::new());
        }
        let mut args: Vec<String> = vec![
            "log".into(),
            "-z".into(),
            parse::LOG_FORMAT.into(),
            format!("--max-count={}", limit.max(1)),
        ];
        if let Some(path) = path {
            args.push("--".into());
            args.push(repo_path(path)?);
        }
        Ok(parse::log(&self.run(&args)?))
    }

    fn changes_in(&self, rev: &VcsRevision) -> Result<Vec<FileStatus>, VcsError> {
        let id = self.rev(rev)?;
        let parents = self.run(&["rev-list", "--parents", "-n", "1", &id, "--"])?;
        let parents = String::from_utf8_lossy(&parents);
        let has_parent = parents.split_whitespace().count() > 1;
        let out = if has_parent {
            self.run(&[
                "diff",
                "--name-status",
                "-z",
                "-M",
                "--no-ext-diff",
                &format!("{id}^1"),
                &id,
                "--",
            ])?
        } else {
            self.run(&[
                "diff-tree",
                "-r",
                "-z",
                "--name-status",
                "--no-commit-id",
                "-M",
                "--root",
                &id,
                "--",
            ])?
        };
        Ok(parse::name_status(&out))
    }

    fn read_at(&self, path: &Path, rev: VcsRevision) -> Result<Vec<u8>, VcsError> {
        let file = repo_path(path)?;
        let spec = match &rev {
            VcsRevision::Working => return Ok(fs::read(self.root.join(&file))?),
            VcsRevision::Staged => format!(":{file}"),
            other => format!("{}:{file}", self.rev(other)?),
        };
        let blob = self.run(&["cat-file", "blob", &spec])?;
        match parse::lfs_pointer(&blob) {
            None => Ok(blob),
            Some((oid, _)) => self.lfs_object(&oid).ok_or_else(|| VcsError::Failed {
                command: "git lfs".into(),
                message: format!(
                    "{file} is stored in Git LFS and this version is not on this machine yet. Sync fetches it."
                ),
            }),
        }
    }

    fn stage(&self, paths: &[PathBuf]) -> Result<(), VcsError> {
        if paths.is_empty() {
            return Ok(());
        }
        self.run_paths(&["add", "-A"], paths).map(drop)
    }

    fn unstage(&self, paths: &[PathBuf]) -> Result<(), VcsError> {
        if paths.is_empty() {
            return Ok(());
        }
        if self.has_commits() {
            self.run_paths(&["reset", "--quiet", "HEAD"], paths)
                .map(drop)
        } else {
            self.run_paths(
                &["rm", "--cached", "-r", "--quiet", "--ignore-unmatch"],
                paths,
            )
            .map(drop)
        }
    }

    fn discard(&self, paths: &[PathBuf]) -> Result<(), VcsError> {
        let mut known = Vec::new();
        let mut fresh = Vec::new();
        for path in paths {
            let file = repo_path(path)?;
            let in_head = self.has_commits()
                && self
                    .run(&["cat-file", "-e", &format!("HEAD:{file}")])
                    .is_ok();
            if in_head {
                known.push(path.clone());
            } else {
                fresh.push((path.clone(), file));
            }
        }
        if !known.is_empty() {
            self.run_paths(&["checkout", "--no-overlay", "--quiet", "HEAD"], &known)?;
        }
        for (path, file) in fresh {
            if self.tracked(&file) {
                self.run_paths(&["rm", "--cached", "--quiet", "--ignore-unmatch"], &[path])?;
            }
            match fs::remove_file(self.root.join(&file)) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
                _ => {}
            }
        }
        Ok(())
    }

    fn sync(&self, to: VcsRevision, scope: &SyncScope) -> Result<SyncReport, VcsError> {
        if matches!(scope, SyncScope::Paths(_)) {
            return Err(VcsError::Unsupported(
                "syncing only some folders needs a sparse checkout, which arrives later",
            ));
        }
        let remote = self.default_remote().ok_or(VcsError::NoRemote)?;
        self.run(&["fetch", "--prune", "--quiet", &remote])?;
        let head = self.head()?;
        let target = match &to {
            VcsRevision::Latest | VcsRevision::Head => match &head.upstream {
                Some(upstream) => upstream.clone(),
                None => {
                    let guess = head
                        .branch
                        .as_ref()
                        .map(|branch| format!("{remote}/{branch}"))
                        .filter(|guess| {
                            self.run(&["rev-parse", "--verify", "--quiet", guess])
                                .is_ok()
                        });
                    match guess {
                        Some(guess) => guess,
                        None => {
                            return Ok(SyncReport {
                                remote: Some(remote.clone()),
                                before: head.commit.clone(),
                                after: head.commit,
                                summary: format!(
                                    "Fetched from {remote}. This branch is not on {remote} yet, so there was nothing to bring in."
                                ),
                                ..SyncReport::default()
                            });
                        }
                    }
                }
            },
            other => self.rev(other)?,
        };
        let count = |range: &str| -> usize {
            self.run(&["rev-list", "--count", range])
                .ok()
                .and_then(|out| String::from_utf8_lossy(&out).trim().parse().ok())
                .unwrap_or(0)
        };
        let incoming = if head.commit.is_some() {
            count(&format!("HEAD..{target}"))
        } else {
            count(&target)
        };
        let mut report = SyncReport {
            remote: Some(remote.clone()),
            before: head.commit.clone(),
            after: head.commit.clone(),
            commits: incoming,
            ..SyncReport::default()
        };
        if incoming == 0 {
            report.summary = format!("Up to date with {target}.");
            return Ok(report);
        }
        let fast_forward = head.commit.is_none()
            || self
                .run(&["merge-base", "--is-ancestor", "HEAD", &target])
                .is_ok();
        let merged = if fast_forward {
            self.run(&["merge", "--ff-only", "--autostash", "--quiet", &target])
        } else {
            self.run(&["merge", "--no-edit", "--autostash", "--quiet", &target])
        };
        let conflicts: Vec<PathBuf> = self
            .status(&[])
            .unwrap_or_default()
            .into_iter()
            .filter(|file| file.change() == Change::Conflicted)
            .map(|file| file.path)
            .collect();
        if let Err(err) = merged {
            if conflicts.is_empty() {
                return Err(err);
            }
        }
        report.after = self.head().ok().and_then(|head| head.commit);
        let plural = if incoming == 1 { "commit" } else { "commits" };
        report.summary = if conflicts.is_empty() {
            format!("Brought in {incoming} {plural} from {target}.")
        } else {
            format!(
                "Brought in {incoming} {plural} from {target}; {} {} in conflict and need{} fixing before the next submit.",
                conflicts.len(),
                if conflicts.len() == 1 { "file is" } else { "files are" },
                if conflicts.len() == 1 { "s" } else { "" }
            )
        };
        report.conflicts = conflicts;
        Ok(report)
    }

    fn lock_mode(&self) -> LockMode {
        match self.lock_remote() {
            Ok(remote) => LockMode::Lfs { remote },
            Err(why) => LockMode::Local(why),
        }
    }

    fn lock(&self, path: &Path) -> Result<LockOutcome, VcsError> {
        let file = repo_path(path)?;
        // A local lock someone else took (before LFS, or from another worktree) still counts.
        if let Some(held) = self
            .local_locks()
            .infos(&self.person)?
            .into_iter()
            .find(|lock| lock.path == Path::new(&file) && !lock.mine)
        {
            return Ok(LockOutcome::Held {
                by: held.owner,
                since: held.since,
                kind: LockKind::Local,
            });
        }
        let remote = match self.lock_remote() {
            Ok(remote) => remote,
            Err(_) => return self.lock_locally(&file),
        };
        match self.run(&[
            "lfs",
            "lock",
            "--json",
            &format!("--remote={remote}"),
            &file,
        ]) {
            Ok(out) => {
                let info = lfs::parse_lock(&out)
                    .map(|lock| lock.info(true))
                    .unwrap_or_else(|| LockInfo {
                        path: PathBuf::from(&file),
                        owner: self.person.clone(),
                        since: Some(now()),
                        kind: LockKind::Lfs,
                        id: None,
                        mine: true,
                    });
                self.cache_lock(&file, Some(info.clone()));
                Ok(LockOutcome::Granted(info))
            }
            Err(VcsError::Failed { message, .. }) if lfs::says_held(&message) => {
                match self.lfs_holder(&remote, &file) {
                    Some(holder) => {
                        self.cache_lock(&file, Some(holder.clone()));
                        Ok(LockOutcome::Held {
                            by: holder.owner,
                            since: holder.since,
                            kind: LockKind::Lfs,
                        })
                    }
                    None => Ok(LockOutcome::Denied(message)),
                }
            }
            Err(VcsError::Failed { message, .. }) if lfs::says_unsupported(&message) => {
                self.mark_unsupported(&remote);
                self.lock_locally(&file)
            }
            Err(err) => Err(err),
        }
    }

    fn unlock(&self, path: &Path) -> Result<(), VcsError> {
        let file = repo_path(path)?;
        let local = self.local_locks();
        let held_locally = local.list()?.iter().any(|entry| entry.path == file);
        if held_locally {
            return local.unlock(&file, &self.person, false);
        }
        let Ok(remote) = self.lock_remote() else {
            return Ok(());
        };
        self.run(&["lfs", "unlock", &format!("--remote={remote}"), &file])
            .map_err(|err| match err {
                VcsError::Failed { message, .. } if message.to_lowercase().contains("owned by") => {
                    VcsError::LockedBy {
                        path: PathBuf::from(&file),
                        owner: self
                            .lfs_holder(&remote, &file)
                            .map_or_else(|| "someone else".into(), |lock| lock.owner),
                    }
                }
                other => other,
            })?;
        self.cache_lock(&file, None);
        Ok(())
    }

    fn locks(&self) -> Result<Vec<LockInfo>, VcsError> {
        let mut all = self.local_locks().infos(&self.person)?;
        if matches!(self.lock_mode(), LockMode::Lfs { .. }) {
            let cache = LfsCache::read(&self.common_dir);
            for cached in cache.locks {
                if !all.iter().any(|lock| lock.path == Path::new(&cached.path)) {
                    all.push(cached.info());
                }
            }
        }
        all.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(all)
    }

    fn refresh_locks(&self) -> Result<Vec<LockInfo>, VcsError> {
        let Ok(remote) = self.lock_remote() else {
            return self.locks();
        };
        let remote_flag = format!("--remote={remote}");
        let listed = match self.run(&["lfs", "locks", "--verify", "--json", &remote_flag]) {
            Ok(out) => parse_verified_infos(&out),
            Err(VcsError::Failed { message, .. }) if lfs::says_unsupported(&message) => {
                // Some servers list locks but cannot say whose they are.
                match self.run(&["lfs", "locks", "--json", &remote_flag]) {
                    Ok(out) => Some(
                        lfs::parse_locks(&out)
                            .iter()
                            .map(|lock| {
                                let mine = lock.owner_name() == self.person;
                                lock.info(mine)
                            })
                            .collect(),
                    ),
                    Err(VcsError::Failed { message, .. }) if lfs::says_unsupported(&message) => {
                        self.mark_unsupported(&remote);
                        return self.locks();
                    }
                    Err(err) => return Err(err),
                }
            }
            Err(err) => return Err(err),
        };
        let locks: Vec<LockInfo> = listed.unwrap_or_default();
        let mut cache = LfsCache::read(&self.common_dir);
        cache.locks = locks.iter().map(CachedLock::of).collect();
        cache.checked = Some(now());
        cache.write(&self.common_dir)?;
        self.locks()
    }

    fn shelve(&self, _cl: &Changelist) -> Result<ShelfId, VcsError> {
        Err(VcsError::Unsupported(
            "Git keeps no shelf on the server; shelving arrives with the depot backend",
        ))
    }

    fn submit(&self, cl: &Changelist) -> Result<VcsRevision, VcsError> {
        if cl.files.is_empty() {
            return Err(VcsError::NothingToCommit);
        }
        let message = cl
            .message()
            .map_err(|err| VcsError::Invalid(err.to_string()))?;
        let mut paths: Vec<PathBuf> = Vec::new();
        for path in &cl.files {
            repo_path(path)?;
            paths.push(path.clone());
        }
        // Only changed files can be named. A rename commits as the old path going and the new
        // one coming, whichever of the two the changelist lists.
        let changed: Vec<FileStatus> = self
            .status(&[])?
            .into_iter()
            .filter(|file| {
                paths.contains(&file.path)
                    || file.from.as_ref().is_some_and(|from| paths.contains(from))
            })
            .collect();
        let mut commit: Vec<PathBuf> = Vec::new();
        for path in changed.iter().flat_map(FileStatus::paths) {
            if !commit.contains(&path) {
                commit.push(path);
            }
        }
        if commit.is_empty() {
            return Err(VcsError::NothingToCommit);
        }
        // Files with edits the index does not have yet are added first.
        let unstaged: Vec<PathBuf> = changed
            .iter()
            .filter(|file| file.unstaged.is_some())
            .map(|file| file.path.clone())
            .collect();
        self.stage(&unstaged)?;
        let paths = commit;
        let mut args: Vec<String> = vec![
            "commit".into(),
            "--quiet".into(),
            "--only".into(),
            "--cleanup=whitespace".into(),
            "--file=-".into(),
            "--".into(),
        ];
        for path in &paths {
            args.push(repo_path(path)?);
        }
        self.run_with_input(&args, message.as_bytes())
            .map_err(|err| match err {
                VcsError::Failed { message, .. }
                    if message.contains("nothing to commit")
                        || message.contains("no changes added") =>
                {
                    VcsError::NothingToCommit
                }
                other => other,
            })?;
        let id = self.run(&["rev-parse", "HEAD"])?;
        Ok(VcsRevision::Id(
            String::from_utf8_lossy(&id).trim().to_string(),
        ))
    }

    fn branches(&self) -> Result<Vec<String>, VcsError> {
        let out = self.run(&["for-each-ref", "--format=%(refname:short)", "refs/heads"])?;
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    fn switch(&self, branch: &str) -> Result<(), VcsError> {
        let branch = checked_branch(self, branch)?;
        self.run(&["switch", "--quiet", &branch]).map(drop)
    }

    fn create_branch(&self, name: &str, from: VcsRevision) -> Result<(), VcsError> {
        let name = checked_branch(self, name)?;
        let from = self.rev(&from)?;
        if !self.has_commits() {
            return Err(VcsError::Unsupported(
                "make a first commit before making a branch",
            ));
        }
        self.run(&["branch", "--quiet", &name, &from]).map(drop)
    }

    fn push(&self, branch: &str) -> Result<(), VcsError> {
        let branch = checked_branch(self, branch)?;
        let configured = self
            .config(&format!("branch.{branch}.remote"))
            .filter(|remote| self.remotes().contains(remote));
        let remote = configured
            .clone()
            .or_else(|| self.default_remote())
            .ok_or(VcsError::NoRemote)?;
        let mut args = vec!["push", "--quiet"];
        if configured.is_none() {
            args.push("--set-upstream");
        }
        args.push(&remote);
        args.push(&branch);
        self.run(&args).map(drop)
    }

    fn open_change(
        &self,
        _branch: &str,
        _title: &str,
        _body: &str,
        _trailers: &[(String, String)],
    ) -> Result<ChangeRef, VcsError> {
        Err(VcsError::Unsupported(FORGE))
    }

    fn enqueue_merge(&self, _change: &ChangeRef) -> Result<(), VcsError> {
        Err(VcsError::Unsupported(FORGE))
    }

    fn merge_status(&self, _change: &ChangeRef) -> Result<MergeStatus, VcsError> {
        Err(VcsError::Unsupported(FORGE))
    }

    fn revert(&self, commit: VcsRevision) -> Result<VcsRevision, VcsError> {
        let id = self.rev(&commit)?;
        self.run(&["revert", "--no-edit", &id])?;
        let head = self.run(&["rev-parse", "HEAD"])?;
        Ok(VcsRevision::Id(
            String::from_utf8_lossy(&head).trim().to_string(),
        ))
    }

    fn events(&self, _since: EventCursor) -> Result<(Vec<ForgeEvent>, EventCursor), VcsError> {
        Err(VcsError::Unsupported(FORGE))
    }
}

const FORGE: &str = "pull requests and the merge queue need a forge connection, which arrives with agent orchestration's merge queue";

fn parse_verified_infos(out: &[u8]) -> Option<Vec<LockInfo>> {
    let (ours, theirs) = lfs::parse_verified(out)?;
    Some(
        ours.iter()
            .map(|lock| lock.info(true))
            .chain(theirs.iter().map(|lock| lock.info(false)))
            .collect(),
    )
}

/// A branch name Git accepts, checked by Git itself.
fn checked_branch(git: &GitBackend, name: &str) -> Result<String, VcsError> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') || name.contains(char::is_whitespace) {
        return Err(VcsError::BadName(name.to_string()));
    }
    git.run(&["check-ref-format", "--branch", name])
        .map(|out| String::from_utf8_lossy(&out).trim().to_string())
        .map_err(|_| VcsError::BadName(name.to_string()))
}
