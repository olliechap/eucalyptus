//! What source control says about each file, for badges, and whether the editor may write it.
//!
//! Every write the studio makes over a project file goes through [`check_write`]: a file that
//! needs a hard lock and is locked by someone else is refused, with who holds it. This is the
//! editor-side enforcement of hard locks (invariant 4), on top of what the server enforces.

use std::collections::HashMap;
use std::path::Path;

use crate::locks::{LockInfo, LockKind};
use crate::paths::slash;
use crate::policy::CollabPolicy;
use crate::vcs::{Change, FileStatus};
use crate::CollabError;

/// Who holds a file's lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockState {
    Mine(LockKind),
    Theirs { owner: String, kind: LockKind },
}

/// A file's source-control state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceState {
    /// What changed since the last commit, if anything.
    pub change: Option<Change>,
    /// True when all of the change is staged.
    pub staged: bool,
    pub lock: Option<LockState>,
    /// True when the hard-lock patterns cover it.
    pub needs_lock: bool,
}

impl SourceState {
    /// A short word for a badge: `New`, `Changed`, `Locked by you`, `Locked by Sam`.
    pub fn badges(&self) -> Vec<String> {
        let mut out = Vec::new();
        match self.change {
            Some(Change::Added | Change::Untracked) => out.push("New".to_string()),
            Some(Change::Deleted) => out.push("Deleted".to_string()),
            Some(Change::Conflicted) => out.push("Conflict".to_string()),
            Some(_) => out.push("Changed".to_string()),
            None => {}
        }
        match &self.lock {
            Some(LockState::Mine(_)) => out.push("Locked by you".to_string()),
            Some(LockState::Theirs { owner, .. }) => out.push(format!("Locked by {owner}")),
            None => {}
        }
        out
    }
}

/// Every changed or locked file's state, by `/`-separated path.
#[derive(Clone, Debug, Default)]
pub struct SourceStates {
    by_path: HashMap<String, SourceState>,
    policy: CollabPolicy,
}

impl SourceStates {
    pub fn new(status: &[FileStatus], locks: &[LockInfo], policy: &CollabPolicy) -> Self {
        let mut by_path: HashMap<String, SourceState> = HashMap::new();
        for file in status {
            let state = by_path.entry(slash(&file.path)).or_default();
            state.change = Some(file.change());
            state.staged = file.fully_staged();
        }
        for lock in locks {
            let state = by_path.entry(slash(&lock.path)).or_default();
            state.lock = Some(if lock.mine {
                LockState::Mine(lock.kind)
            } else {
                LockState::Theirs {
                    owner: lock.owner.clone(),
                    kind: lock.kind,
                }
            });
        }
        for (path, state) in by_path.iter_mut() {
            state.needs_lock = policy.hard_locked(Path::new(path));
        }
        Self {
            by_path,
            policy: policy.clone(),
        }
    }

    /// The state of any file, changed or not.
    pub fn get(&self, path: &str) -> SourceState {
        self.by_path
            .get(path)
            .cloned()
            .unwrap_or_else(|| SourceState {
                needs_lock: self.policy.hard_locked(Path::new(path)),
                ..SourceState::default()
            })
    }

    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }
}

/// Whether the editor may write `path`: refused when it needs a hard lock and someone else
/// holds one on it. A file nobody has locked may be written; submitting it still needs the
/// lock (see [`crate::validate::LockCheck`]).
pub fn check_write(
    path: &Path,
    policy: &CollabPolicy,
    locks: &[LockInfo],
) -> Result<(), CollabError> {
    if !policy.hard_locked(path) {
        return Ok(());
    }
    let wanted = slash(path);
    match locks.iter().find(|lock| slash(&lock.path) == wanted) {
        Some(lock) if !lock.mine => Err(CollabError::LockedBy {
            path: path.to_path_buf(),
            owner: lock.owner.clone(),
            kind: lock.kind,
        }),
        _ => Ok(()),
    }
}

/// Writes `bytes` to `root/path` after [`check_write`], through a temporary file.
pub fn write_guarded(
    root: &Path,
    path: &Path,
    bytes: &[u8],
    policy: &CollabPolicy,
    locks: &[LockInfo],
) -> Result<(), CollabError> {
    crate::paths::repo_path(path)?;
    check_write(path, policy, locks)?;
    let full = root.join(path);
    if let Some(dir) = full.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::locks::write_atomic(&full, bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(path: &str, owner: &str, mine: bool) -> LockInfo {
        LockInfo {
            path: path.into(),
            owner: owner.into(),
            since: None,
            kind: LockKind::Local,
            id: None,
            mine,
        }
    }

    #[test]
    fn badges_say_what_changed_and_who_holds_the_lock() {
        let policy = CollabPolicy::default();
        let status = [
            FileStatus {
                path: "art/new.mtex".into(),
                from: None,
                staged: None,
                unstaged: Some(Change::Untracked),
            },
            FileStatus {
                path: "art/old.png".into(),
                from: None,
                staged: Some(Change::Modified),
                unstaged: None,
            },
        ];
        let locks = [
            lock("art/new.mtex", "Sam", true),
            lock("art/rock.mtex", "Ollie", false),
        ];
        let states = SourceStates::new(&status, &locks, &policy);
        assert_eq!(
            states.get("art/new.mtex").badges(),
            ["New", "Locked by you"]
        );
        assert!(states.get("art/new.mtex").needs_lock);
        assert_eq!(states.get("art/old.png").badges(), ["Changed"]);
        assert!(states.get("art/old.png").staged);
        assert_eq!(states.get("art/rock.mtex").badges(), ["Locked by Ollie"]);
        assert!(states.get("art/untouched.mmesh").badges().is_empty());
        assert!(states.get("art/untouched.mmesh").needs_lock);
        assert_eq!(states.len(), 3);
    }

    #[test]
    fn the_editor_refuses_to_write_over_someone_elses_lock() {
        let root = std::env::temp_dir().join(format!("mer-collab-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let policy = CollabPolicy::default();
        let locks = [
            lock("art/rock.mtex", "Ollie", false),
            lock("art/mine.mtex", "Sam", true),
        ];
        match write_guarded(&root, Path::new("art/rock.mtex"), b"x", &policy, &locks) {
            Err(CollabError::LockedBy { owner, kind, .. }) => {
                assert_eq!(owner, "Ollie");
                assert_eq!(kind, LockKind::Local);
            }
            other => panic!("{other:?}"),
        }
        assert!(!root.join("art/rock.mtex").exists());
        write_guarded(&root, Path::new("art/mine.mtex"), b"x", &policy, &locks).unwrap();
        write_guarded(&root, Path::new("art/free.mtex"), b"x", &policy, &locks).unwrap();
        write_guarded(
            &root,
            Path::new("notes/rock.mtex.txt"),
            b"x",
            &policy,
            &locks,
        )
        .unwrap();
        assert!(write_guarded(&root, Path::new("../escape.txt"), b"x", &policy, &locks).is_err());
        assert_eq!(std::fs::read(root.join("art/mine.mtex")).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&root);
    }
}
