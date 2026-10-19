//! Hard locks on files: what a lock looks like, which kind is in force, and the local lock
//! record used when no server can hold locks.
//!
//! A hard lock is exclusive. Git LFS keeps them on the remote when the remote offers its
//! locking API. Otherwise [`LocalLocks`] keeps them in the repository's shared git folder, so
//! every worktree of one clone (a person's checkout and their agents' worktrees) sees the same
//! locks. Another clone or another machine does not.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::vcs::VcsError;

/// Where a lock is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LockKind {
    /// A Git LFS lock on the remote. Everyone who uses that remote sees it.
    Lfs,
    /// A lock in this clone's local record. Only this machine sees it.
    Local,
}

impl LockKind {
    /// "LFS lock" or "local lock".
    pub fn label(self) -> &'static str {
        match self {
            LockKind::Lfs => "LFS lock",
            LockKind::Local => "local lock",
        }
    }
}

/// One lock.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LockInfo {
    /// Relative to the repository root.
    pub path: PathBuf,
    /// Who holds it, as the lock service names them.
    pub owner: String,
    /// When it was taken, in Unix seconds.
    pub since: Option<u64>,
    pub kind: LockKind,
    /// The server's id for it, for LFS locks.
    pub id: Option<String>,
    /// True when the person or agent asking holds it.
    pub mine: bool,
}

/// What asking for a lock gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockOutcome {
    Granted(LockInfo),
    /// Someone else has it.
    Held {
        by: String,
        since: Option<u64>,
        kind: LockKind,
    },
    /// The server said no, for this reason.
    Denied(String),
}

/// Why locks are local rather than on a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalWhy {
    /// The `git lfs` command is not installed.
    LfsMissing,
    /// The repository has no remote to keep locks on.
    NoRemote,
    /// The remote said it does not offer LFS locks.
    Unsupported { remote: String },
}

/// Which kind of lock a backend takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockMode {
    /// Git LFS locks on this remote.
    Lfs { remote: String },
    /// The local record, and why.
    Local(LocalWhy),
}

impl LockMode {
    pub fn kind(&self) -> LockKind {
        match self {
            LockMode::Lfs { .. } => LockKind::Lfs,
            LockMode::Local(_) => LockKind::Local,
        }
    }

    /// A few words for a badge: "LFS locks on origin", "Local locks".
    pub fn short(&self) -> String {
        match self {
            LockMode::Lfs { remote } => format!("LFS locks on {remote}"),
            LockMode::Local(_) => "Local locks".into(),
        }
    }

    /// One or two plain sentences on what the locks cover.
    pub fn describe(&self) -> String {
        let local = "Locks are kept on this machine only: every worktree of this clone sees them, \
                     other clones and machines do not.";
        match self {
            LockMode::Lfs { remote } => format!(
                "Locks are Git LFS locks on {remote}, so everyone who works with {remote} sees them."
            ),
            LockMode::Local(LocalWhy::LfsMissing) => {
                format!("{local} Install Git LFS to share locks through the remote.")
            }
            LockMode::Local(LocalWhy::NoRemote) => {
                format!("{local} This repository has no remote to keep shared locks on.")
            }
            LockMode::Local(LocalWhy::Unsupported { remote }) => {
                format!("{local} {remote} does not offer Git LFS locks.")
            }
        }
    }
}

/// One entry of the local lock record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockEntry {
    /// Relative to the repository root, `/`-separated.
    pub path: String,
    pub owner: String,
    /// Unix seconds.
    pub since: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    locks: Vec<LockEntry>,
}

/// The local lock record: a RON file every process on this machine reads and writes under a
/// short-lived lock file, so a person and their agents never both take one file.
#[derive(Clone, Debug)]
pub struct LocalLocks {
    file: PathBuf,
}

impl LocalLocks {
    /// The record's place inside the repository's shared git folder (`git rev-parse
    /// --git-common-dir`).
    pub const FILE: &'static str = "eucalyptus/locks.ron";
    /// Where the record was before the engine was renamed. Moved to [`Self::FILE`] when that
    /// does not exist yet, so locks taken then are kept.
    pub const OLD_FILE: &'static str = "meridian/locks.ron";

    /// The record in a git common folder.
    pub fn in_git_dir(common_dir: &Path) -> Self {
        let file = common_dir.join(Self::FILE);
        let old = common_dir.join(Self::OLD_FILE);
        if !file.exists() && old.is_file() {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            // When the move fails, keep the old record rather than lose its locks.
            if std::fs::rename(&old, &file).is_err() {
                return Self::at(old);
            }
        }
        Self::at(file)
    }

    pub fn at(file: PathBuf) -> Self {
        Self { file }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Every local lock.
    pub fn list(&self) -> Result<Vec<LockEntry>, VcsError> {
        Ok(self.read()?.locks)
    }

    /// The local locks as [`LockInfo`]s, marking those `me` holds.
    pub fn infos(&self, me: &str) -> Result<Vec<LockInfo>, VcsError> {
        Ok(self
            .list()?
            .into_iter()
            .map(|entry| LockInfo {
                mine: entry.owner == me,
                path: PathBuf::from(&entry.path),
                owner: entry.owner,
                since: Some(entry.since),
                kind: LockKind::Local,
                id: None,
            })
            .collect())
    }

    /// Takes `path` for `owner`. Taking a lock one already holds keeps it.
    pub fn lock(&self, path: &str, owner: &str) -> Result<LockOutcome, VcsError> {
        let owner = owner.trim();
        if owner.is_empty() {
            return Err(VcsError::BadName(
                "an empty name cannot hold a lock".to_string(),
            ));
        }
        self.change(|record| {
            if let Some(held) = record.locks.iter().find(|entry| entry.path == path) {
                return Ok(if held.owner == owner {
                    LockOutcome::Granted(info(held, true))
                } else {
                    LockOutcome::Held {
                        by: held.owner.clone(),
                        since: Some(held.since),
                        kind: LockKind::Local,
                    }
                });
            }
            let entry = LockEntry {
                path: path.to_string(),
                owner: owner.to_string(),
                since: now(),
            };
            let granted = info(&entry, true);
            record.locks.push(entry);
            record.locks.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(LockOutcome::Granted(granted))
        })
    }

    /// Gives `path` back. Someone else's lock stays unless `force`, which breaks it. Unlocking
    /// a file nobody holds does nothing.
    pub fn unlock(&self, path: &str, owner: &str, force: bool) -> Result<(), VcsError> {
        self.change(
            |record| match record.locks.iter().position(|entry| entry.path == path) {
                Some(at) if record.locks[at].owner != owner.trim() && !force => {
                    Err(VcsError::LockedBy {
                        path: PathBuf::from(path),
                        owner: record.locks[at].owner.clone(),
                    })
                }
                Some(at) => {
                    record.locks.remove(at);
                    Ok(())
                }
                None => Ok(()),
            },
        )
    }

    fn read(&self) -> Result<Record, VcsError> {
        match fs::read_to_string(&self.file) {
            Ok(text) if text.trim().is_empty() => Ok(Record::default()),
            Ok(text) => euc_reflect::from_ron(&text).map_err(|err| VcsError::Parse {
                what: "the local lock record",
                message: err.to_string(),
            }),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Record::default()),
            Err(err) => Err(err.into()),
        }
    }

    /// Reads, changes and writes the record while holding its lock file.
    fn change<T>(
        &self,
        apply: impl FnOnce(&mut Record) -> Result<T, VcsError>,
    ) -> Result<T, VcsError> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let _guard = FileGuard::take(&self.file.with_extension("ron.lock"))?;
        let mut record = self.read()?;
        let out = apply(&mut record)?;
        let text = euc_reflect::to_ron(&record).map_err(|err| VcsError::Parse {
            what: "the local lock record",
            message: err.to_string(),
        })?;
        write_atomic(&self.file, text.as_bytes())?;
        Ok(out)
    }
}

fn info(entry: &LockEntry, mine: bool) -> LockInfo {
    LockInfo {
        path: PathBuf::from(&entry.path),
        owner: entry.owner.clone(),
        since: Some(entry.since),
        kind: LockKind::Local,
        id: None,
        mine,
    }
}

/// A lock file held while the record changes. A lock file older than this is from a process
/// that died, and is taken over.
const STALE: Duration = Duration::from_secs(30);

struct FileGuard(PathBuf);

impl FileGuard {
    fn take(path: &Path) -> Result<Self, VcsError> {
        for _ in 0..200 {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
            {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self(path.to_path_buf()));
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(path)
                        .and_then(|meta| meta.modified())
                        .ok()
                        .and_then(|at| at.elapsed().ok())
                        .is_some_and(|age| age > STALE);
                    if stale {
                        let _ = fs::remove_file(path);
                    } else {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                Err(err) => return Err(err.into()),
            }
        }
        Err(VcsError::Failed {
            command: "taking a local lock".into(),
            message: format!("{} stayed busy", path.display()),
        })
    }
}

impl Drop for FileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Writes through a temporary file and a rename, so a reader never sees half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// Now, in Unix seconds.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// An in-memory table of file locks, for tests and tools that keep no record on disk.
#[derive(Clone, Debug, Default)]
pub struct LockTable {
    locks: Vec<FileLock>,
}

/// One entry of a [`LockTable`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileLock {
    pub path: String,
    pub owner: String,
}

impl LockTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// False when someone already holds `path`.
    pub fn lock(&mut self, path: impl Into<String>, owner: impl Into<String>) -> bool {
        let path = path.into();
        if self.locks.iter().any(|lock| lock.path == path) {
            return false;
        }
        self.locks.push(FileLock {
            path,
            owner: owner.into(),
        });
        true
    }

    pub fn unlock(&mut self, path: &str) -> bool {
        let before = self.locks.len();
        self.locks.retain(|lock| lock.path != path);
        self.locks.len() != before
    }

    pub fn owner(&self, path: &str) -> Option<&str> {
        self.locks
            .iter()
            .find(|lock| lock.path == path)
            .map(|lock| lock.owner.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-collab-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_local_record_gives_a_file_to_one_owner() {
        let dir = temp("local-locks");
        let record = LocalLocks::in_git_dir(&dir);
        assert!(record.list().unwrap().is_empty());
        let granted = record.lock("art/rock.mtex", "Sam").unwrap();
        assert!(matches!(granted, LockOutcome::Granted(ref info) if info.mine));
        assert!(matches!(
            record.lock("art/rock.mtex", "Sam").unwrap(),
            LockOutcome::Granted(_)
        ));
        match record.lock("art/rock.mtex", "Ollie").unwrap() {
            LockOutcome::Held { by, kind, .. } => {
                assert_eq!(by, "Sam");
                assert_eq!(kind, LockKind::Local);
            }
            other => panic!("{other:?}"),
        }
        // A second handle on the same file, as another worktree would have, sees the lock.
        let other = LocalLocks::in_git_dir(&dir);
        let seen = other.infos("Ollie").unwrap();
        assert_eq!(seen.len(), 1);
        assert!(!seen[0].mine);
        assert!(matches!(
            other.unlock("art/rock.mtex", "Ollie", false),
            Err(VcsError::LockedBy { .. })
        ));
        other.unlock("art/rock.mtex", "Sam", false).unwrap();
        assert!(record.list().unwrap().is_empty());
        record.lock("a.mmesh", "Sam").unwrap();
        record.unlock("a.mmesh", "Ollie", true).unwrap();
        assert!(record.list().unwrap().is_empty());
        assert!(record.lock("b.mmesh", "  ").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_record_says_so_and_a_stale_lock_file_is_taken_over() {
        let dir = temp("broken-locks");
        let record = LocalLocks::in_git_dir(&dir);
        fs::create_dir_all(record.file().parent().unwrap()).unwrap();
        fs::write(record.file(), "(locks: [oops").unwrap();
        assert!(matches!(record.list(), Err(VcsError::Parse { .. })));
        fs::remove_file(record.file()).unwrap();
        let stale = record.file().with_extension("ron.lock");
        fs::write(&stale, "1").unwrap();
        let old = SystemTime::now() - Duration::from_secs(120);
        fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(matches!(
            record.lock("x.mtex", "Sam").unwrap(),
            LockOutcome::Granted(_)
        ));
        assert!(!stale.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_in_memory_table_still_works() {
        let mut locks = LockTable::new();
        assert!(locks.lock("mesh.bin", "ollie"));
        assert!(!locks.lock("mesh.bin", "other"));
        assert_eq!(locks.owner("mesh.bin"), Some("ollie"));
        assert!(locks.unlock("mesh.bin"));
        assert!(!locks.unlock("mesh.bin"));
    }

    #[test]
    fn lock_modes_say_what_they_cover() {
        assert!(LockMode::Lfs {
            remote: "origin".into()
        }
        .describe()
        .contains("origin"));
        assert!(LockMode::Local(LocalWhy::LfsMissing)
            .describe()
            .contains("Install Git LFS"));
        assert_eq!(LockMode::Local(LocalWhy::NoRemote).kind(), LockKind::Local);
    }
}
