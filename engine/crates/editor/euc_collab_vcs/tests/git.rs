//! The Git backend on temporary repositories. Each test makes its own folder under the system
//! temporary folder, runs `git` with no global or system configuration, and removes the folder.
//! Tests that need `git` skip when it is not installed; tests that need Git LFS skip without it.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use euc_collab::{
    check_write, Change, Changelist, ChangelistId, CollabError, CollabPolicy, FileDiff, LineKind,
    LocalWhy, LockKind, LockMode, LockOutcome, Provenance, SourceStates, SyncScope, VcsError,
    VcsProvider, VcsRevision,
};
use euc_collab_vcs::{GitBackend, GitOptions};

/// A temporary folder, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "euc-collab-vcs-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // LFS makes lockable files read-only; make everything writable so it can go.
        fn writable(dir: &Path) {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if let Ok(meta) = fs::symlink_metadata(&path) {
                        let mut perms = meta.permissions();
                        #[allow(clippy::permissions_set_readonly_false)]
                        perms.set_readonly(false);
                        let _ = fs::set_permissions(&path, perms);
                        if meta.is_dir() {
                            writable(&path);
                        }
                    }
                }
            }
        }
        writable(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git_installed() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success())
}

fn lfs_installed() -> bool {
    Command::new("git")
        .args(["lfs", "version"])
        .output()
        .is_ok_and(|out| out.status.success())
}

/// Environment that keeps the person's own Git configuration out of the tests.
fn env(person: &str, ceiling: &Path) -> Vec<(OsString, OsString)> {
    let email = format!("{}@example.invalid", person.to_lowercase());
    [
        ("GIT_CONFIG_GLOBAL", "/dev/null".to_string()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        ("GIT_CONFIG_COUNT", "2".into()),
        ("GIT_CONFIG_KEY_0", "init.defaultBranch".into()),
        ("GIT_CONFIG_VALUE_0", "main".into()),
        ("GIT_CONFIG_KEY_1", "commit.gpgsign".into()),
        ("GIT_CONFIG_VALUE_1", "false".into()),
        ("GIT_AUTHOR_NAME", person.into()),
        ("GIT_AUTHOR_EMAIL", email.clone()),
        ("GIT_COMMITTER_NAME", person.into()),
        ("GIT_COMMITTER_EMAIL", email),
        (
            "GIT_CEILING_DIRECTORIES",
            ceiling.to_string_lossy().into_owned(),
        ),
        ("NO_PROXY", "127.0.0.1,localhost".into()),
        ("no_proxy", "127.0.0.1,localhost".into()),
    ]
    .into_iter()
    .map(|(key, value)| (OsString::from(key), OsString::from(value)))
    .collect()
}

fn options(person: &str, ceiling: &Path) -> GitOptions {
    GitOptions {
        program: None,
        env: env(person, ceiling),
        person: Some(person.into()),
    }
}

/// Runs `git` directly in `dir`, for setup the backend does not offer (clone, bare init).
fn git(dir: &Path, ceiling: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .envs(env("Setup", ceiling))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write(root: &Path, path: &str, bytes: &[u8]) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, bytes).unwrap();
}

fn changelist(description: &str, files: &[&str]) -> Changelist {
    let mut cl = Changelist::new(ChangelistId(1), description);
    cl.files = files.iter().map(PathBuf::from).collect();
    cl
}

fn binary(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(seed)).collect()
}

fn paths_of(status: &[euc_collab::FileStatus]) -> Vec<String> {
    status
        .iter()
        .map(|file| file.path.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn status_diff_commit_log_and_read_round_trip() {
    if !git_installed() {
        eprintln!("skipped: git is not installed");
        return;
    }
    let temp = Temp::new("round-trip");
    let root = temp.path().join("repo");
    let repo = GitBackend::init(&root, options("Sam", temp.path())).unwrap();
    assert_eq!(repo.name(), "git-lfs");
    assert!(repo.capabilities().staging);
    assert!(repo.log(None, 10).unwrap().is_empty());

    write(&root, "notes/plan.txt", b"one\ntwo\nthree\n");
    let rock = binary(3000, 7);
    write(&root, "art/rock.mtex", &rock);
    let status = repo.status(&[]).unwrap();
    assert_eq!(paths_of(&status), ["art/rock.mtex", "notes/plan.txt"]);
    assert!(status.iter().all(|file| file.change() == Change::Untracked));

    // A new file's diff is every line added; a new binary file says only its size.
    match repo
        .diff(
            Path::new("notes/plan.txt"),
            VcsRevision::Head,
            VcsRevision::Working,
        )
        .unwrap()
    {
        FileDiff::Text(lines) => {
            assert_eq!(lines.len(), 3);
            assert!(lines.iter().all(|line| line.kind == LineKind::Added));
        }
        other => panic!("expected text, got {other:?}"),
    }
    assert_eq!(
        repo.diff(
            Path::new("art/rock.mtex"),
            VcsRevision::Head,
            VcsRevision::Working
        )
        .unwrap(),
        FileDiff::Binary {
            before: None,
            after: Some(3000),
            lfs: false
        }
    );

    // Stage and unstage before the first commit.
    repo.stage(&["notes/plan.txt".into()]).unwrap();
    let staged = repo.status(&["notes/plan.txt".into()]).unwrap();
    assert_eq!(staged[0].staged, Some(Change::Added));
    assert_eq!(staged[0].code(), "A ");
    repo.unstage(&["notes/plan.txt".into()]).unwrap();
    assert_eq!(
        repo.status(&["notes/plan.txt".into()]).unwrap()[0].change(),
        Change::Untracked
    );

    // Commit both with provenance trailers.
    let mut cl = changelist(
        "Add the plan and the rock\n\nFirst pass.",
        &["notes/plan.txt", "art/rock.mtex"],
    );
    cl.trailers = Provenance {
        task: "12".into(),
        run: Some("R-12-01".into()),
        harness: Some("claude-code".into()),
        approved_by: Some("Sam".into()),
    }
    .trailers();
    let first = repo.submit(&cl).unwrap();
    assert!(repo.status(&[]).unwrap().is_empty());
    let log = repo.log(None, 10).unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(VcsRevision::Id(log[0].id.clone()), first);
    assert_eq!(log[0].summary, "Add the plan and the rock");
    assert_eq!(log[0].author, "Sam");
    assert_eq!(log[0].trailer("Eucalyptus-Task"), Some("T-12"));
    assert_eq!(log[0].trailer("Eucalyptus-Run"), Some("R-12-01"));
    assert_eq!(
        log[0].trailer("Eucalyptus-Approved-By"),
        Some("human:Sam (task T-12)")
    );
    let changed = repo.changes_in(&first).unwrap();
    assert_eq!(paths_of(&changed), ["art/rock.mtex", "notes/plan.txt"]);
    assert!(changed
        .iter()
        .all(|file| file.staged == Some(Change::Added)));
    let head = repo.head().unwrap();
    assert_eq!(head.branch.as_deref(), Some("main"));
    assert_eq!(head.commit.as_deref(), Some(log[0].id.as_str()));

    // Change both, then read them back at each revision.
    write(&root, "notes/plan.txt", b"one\n2\nthree\nfour\n");
    write(&root, "art/rock.mtex", &binary(4500, 11));
    match repo
        .diff(
            Path::new("notes/plan.txt"),
            VcsRevision::Head,
            VcsRevision::Working,
        )
        .unwrap()
    {
        FileDiff::Text(lines) => {
            let removed: Vec<&str> = lines
                .iter()
                .filter(|line| line.kind == LineKind::Removed)
                .map(|line| line.text.as_str())
                .collect();
            let added: Vec<&str> = lines
                .iter()
                .filter(|line| line.kind == LineKind::Added)
                .map(|line| line.text.as_str())
                .collect();
            assert_eq!(removed, ["two"]);
            assert_eq!(added, ["2", "four"]);
            let two = lines.iter().find(|line| line.text == "two").unwrap();
            assert_eq!(two.old, Some(2));
        }
        other => panic!("expected text, got {other:?}"),
    }
    // Asked the other way round, the same change reads backwards.
    match repo
        .diff(
            Path::new("notes/plan.txt"),
            VcsRevision::Working,
            VcsRevision::Head,
        )
        .unwrap()
    {
        FileDiff::Text(lines) => assert!(lines
            .iter()
            .any(|line| line.kind == LineKind::Added && line.text == "two")),
        other => panic!("expected text, got {other:?}"),
    }
    assert_eq!(
        repo.diff(
            Path::new("art/rock.mtex"),
            VcsRevision::Head,
            VcsRevision::Working
        )
        .unwrap(),
        FileDiff::Binary {
            before: Some(3000),
            after: Some(4500),
            lfs: false
        }
    );
    assert_eq!(
        repo.diff(
            Path::new("art/rock.mtex"),
            VcsRevision::Staged,
            VcsRevision::Head
        )
        .unwrap(),
        FileDiff::Same
    );
    assert_eq!(
        repo.read_at(Path::new("notes/plan.txt"), VcsRevision::Head)
            .unwrap(),
        b"one\ntwo\nthree\n"
    );
    assert_eq!(
        repo.read_at(
            Path::new("art/rock.mtex"),
            VcsRevision::Id(log[0].id.clone())
        )
        .unwrap(),
        rock
    );
    assert_eq!(
        repo.read_at(Path::new("notes/plan.txt"), VcsRevision::Working)
            .unwrap(),
        b"one\n2\nthree\nfour\n"
    );

    // Staging shows in the diff between the index and HEAD.
    repo.stage(&["notes/plan.txt".into()]).unwrap();
    assert!(matches!(
        repo.diff(
            Path::new("notes/plan.txt"),
            VcsRevision::Head,
            VcsRevision::Staged
        )
        .unwrap(),
        FileDiff::Text(_)
    ));
    assert_eq!(
        repo.diff(
            Path::new("notes/plan.txt"),
            VcsRevision::Staged,
            VcsRevision::Working
        )
        .unwrap(),
        FileDiff::Same
    );
    repo.unstage(&["notes/plan.txt".into()]).unwrap();
    assert_eq!(
        repo.status(&["notes/plan.txt".into()]).unwrap()[0].code(),
        " M"
    );

    // Discard puts a tracked file back and removes a new one.
    write(&root, "notes/scratch.txt", b"throwaway\n");
    repo.discard(&["notes/plan.txt".into(), "notes/scratch.txt".into()])
        .unwrap();
    assert_eq!(
        fs::read(root.join("notes/plan.txt")).unwrap(),
        b"one\ntwo\nthree\n"
    );
    assert!(!root.join("notes/scratch.txt").exists());
    assert_eq!(paths_of(&repo.status(&[]).unwrap()), ["art/rock.mtex"]);

    // History for one file, and a second commit's changes.
    let second = repo
        .submit(&changelist("Rework the rock", &["art/rock.mtex"]))
        .unwrap();
    assert_eq!(
        repo.log(Some(Path::new("art/rock.mtex")), 10)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        repo.log(Some(Path::new("notes/plan.txt")), 10)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(repo.log(None, 1).unwrap().len(), 1);
    let changed = repo.changes_in(&second).unwrap();
    assert_eq!(paths_of(&changed), ["art/rock.mtex"]);
    assert_eq!(changed[0].staged, Some(Change::Modified));

    // Revert makes a new commit that undoes one.
    repo.revert(second).unwrap();
    assert_eq!(fs::read(root.join("art/rock.mtex")).unwrap(), rock);
    assert_eq!(repo.log(None, 10).unwrap().len(), 3);
}

#[test]
fn submit_commits_only_the_changelist_and_follows_renames() {
    if !git_installed() {
        eprintln!("skipped: git is not installed");
        return;
    }
    let temp = Temp::new("submit");
    let root = temp.path().join("repo");
    let repo = GitBackend::init(&root, options("Sam", temp.path())).unwrap();
    write(&root, "a.txt", b"a\n");
    write(&root, "b.txt", b"b\n");
    write(
        &root,
        "old name.txt",
        b"same words\nin a file\nthat moves\n",
    );
    repo.submit(&changelist("Start", &["a.txt", "b.txt", "old name.txt"]))
        .unwrap();

    // Nothing changed in the listed file.
    assert!(matches!(
        repo.submit(&changelist("Nothing", &["a.txt"])),
        Err(VcsError::NothingToCommit)
    ));
    assert!(matches!(
        repo.submit(&changelist("Empty", &[])),
        Err(VcsError::NothingToCommit)
    ));
    // A description is needed; paths must stay inside the repository.
    assert!(matches!(
        repo.submit(&changelist("   ", &["a.txt"])),
        Err(VcsError::Invalid(_)) | Err(VcsError::NothingToCommit)
    ));
    assert!(matches!(
        repo.submit(&changelist("Escape", &["../outside.txt"])),
        Err(VcsError::BadPath(_))
    ));

    // Two changed files; the changelist takes one, even when the other is staged.
    write(&root, "a.txt", b"a2\n");
    write(&root, "b.txt", b"b2\n");
    repo.stage(&["b.txt".into()]).unwrap();
    repo.submit(&changelist("Change a", &["a.txt"])).unwrap();
    let left = repo.status(&[]).unwrap();
    assert_eq!(paths_of(&left), ["b.txt"]);
    assert_eq!(left[0].staged, Some(Change::Modified));
    let last = &repo.log(None, 1).unwrap()[0];
    assert_eq!(last.summary, "Change a");

    // A rename staged in the index commits as one change when the changelist names the new path.
    git(&root, temp.path(), &["mv", "old name.txt", "new name.txt"]);
    let status = repo.status(&[]).unwrap();
    let moved = status
        .iter()
        .find(|file| file.path == Path::new("new name.txt"))
        .unwrap();
    assert_eq!(moved.change(), Change::Renamed);
    assert_eq!(moved.from.as_deref(), Some(Path::new("old name.txt")));
    let moved = repo
        .submit(&changelist("Rename the file", &["new name.txt"]))
        .unwrap();
    let changed = repo.changes_in(&moved).unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].staged, Some(Change::Renamed));
    assert_eq!(changed[0].from.as_deref(), Some(Path::new("old name.txt")));
    assert_eq!(paths_of(&repo.status(&[]).unwrap()), ["b.txt"]);

    // A deleted file commits too.
    fs::remove_file(root.join("a.txt")).unwrap();
    repo.submit(&changelist("Remove a", &["a.txt"])).unwrap();
    assert_eq!(paths_of(&repo.status(&[]).unwrap()), ["b.txt"]);

    // Bad paths are refused before git runs.
    assert!(matches!(
        repo.diff(
            Path::new("/etc/passwd"),
            VcsRevision::Head,
            VcsRevision::Working
        ),
        Err(VcsError::BadPath(_))
    ));
    assert!(matches!(
        repo.stage(&[".git/config".into()]),
        Err(VcsError::BadPath(_))
    ));
    assert!(matches!(
        repo.read_at(Path::new("a.txt"), VcsRevision::Id("--output=x".into())),
        Err(VcsError::BadName(_))
    ));
}

#[test]
fn branches_are_made_and_switched() {
    if !git_installed() {
        eprintln!("skipped: git is not installed");
        return;
    }
    let temp = Temp::new("branches");
    let root = temp.path().join("repo");
    let repo = GitBackend::init(&root, options("Sam", temp.path())).unwrap();
    assert!(matches!(
        repo.create_branch("too-soon", VcsRevision::Head),
        Err(VcsError::Unsupported(_))
    ));
    write(&root, "a.txt", b"a\n");
    repo.submit(&changelist("Start", &["a.txt"])).unwrap();

    repo.create_branch("feature/crane", VcsRevision::Head)
        .unwrap();
    assert_eq!(repo.branches().unwrap(), ["feature/crane", "main"]);
    repo.switch("feature/crane").unwrap();
    assert_eq!(
        repo.head().unwrap().branch.as_deref(),
        Some("feature/crane")
    );
    write(&root, "crane.txt", b"crane\n");
    repo.submit(&changelist("Add the crane", &["crane.txt"]))
        .unwrap();
    repo.switch("main").unwrap();
    assert!(!root.join("crane.txt").exists());
    repo.switch("feature/crane").unwrap();
    assert!(root.join("crane.txt").exists());

    for bad in ["", "-f", "two words", "a..b", "ends.lock", "nope~1"] {
        assert!(
            matches!(
                repo.create_branch(bad, VcsRevision::Head),
                Err(VcsError::BadName(_))
            ),
            "{bad:?} should be refused"
        );
    }
    assert!(repo.switch("no-such-branch").is_err());
    assert!(matches!(repo.push("main"), Err(VcsError::NoRemote)));
    assert!(matches!(
        repo.sync(VcsRevision::Latest, &SyncScope::All),
        Err(VcsError::NoRemote)
    ));
    assert!(matches!(
        repo.shelve(&changelist("x", &["a.txt"])),
        Err(VcsError::Unsupported(_))
    ));
}

#[test]
fn sync_and_push_between_two_clones() {
    if !git_installed() {
        eprintln!("skipped: git is not installed");
        return;
    }
    let temp = Temp::new("sync");
    let remote = temp.path().join("remote.git");
    fs::create_dir_all(&remote).unwrap();
    git(&remote, temp.path(), &["init", "--bare", "--quiet"]);

    let sam_root = temp.path().join("sam");
    let sam = GitBackend::init(&sam_root, options("Sam", temp.path())).unwrap();
    git(
        &sam_root,
        temp.path(),
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    write(&sam_root, "level.ron", b"(name: \"one\")\n");
    sam.submit(&changelist("Start the level", &["level.ron"]))
        .unwrap();
    // The first push sets the upstream.
    sam.push("main").unwrap();
    let head = sam.head().unwrap();
    assert_eq!(head.upstream.as_deref(), Some("origin/main"));
    assert_eq!(head.ahead, 0);
    assert_eq!(sam.default_remote().as_deref(), Some("origin"));

    git(
        temp.path(),
        temp.path(),
        &["clone", "--quiet", remote.to_str().unwrap(), "ollie"],
    );
    let ollie_root = temp.path().join("ollie");
    let ollie = GitBackend::open_with(&ollie_root, options("Ollie", temp.path())).unwrap();
    let report = ollie.sync(VcsRevision::Latest, &SyncScope::All).unwrap();
    assert_eq!(report.commits, 0);
    assert!(report.summary.starts_with("Up to date"));

    // Sam sends a change; Ollie's sync brings it in as a fast-forward.
    write(&sam_root, "level.ron", b"(name: \"two\")\n");
    sam.submit(&changelist("Rename the level", &["level.ron"]))
        .unwrap();
    assert_eq!(sam.head().unwrap().ahead, 1);
    sam.push("main").unwrap();
    let report = ollie.sync(VcsRevision::Latest, &SyncScope::All).unwrap();
    assert_eq!(report.commits, 1);
    assert!(report.conflicts.is_empty());
    assert_ne!(report.before, report.after);
    assert_eq!(
        fs::read(ollie_root.join("level.ron")).unwrap(),
        b"(name: \"two\")\n"
    );

    // Both commit different files; Ollie's sync merges, with Ollie's unsaved edit kept.
    write(&sam_root, "sam.txt", b"sam\n");
    sam.submit(&changelist("Sam's file", &["sam.txt"])).unwrap();
    sam.push("main").unwrap();
    write(&ollie_root, "ollie.txt", b"ollie\n");
    ollie
        .submit(&changelist("Ollie's file", &["ollie.txt"]))
        .unwrap();
    write(&ollie_root, "level.ron", b"(name: \"draft\")\n");
    let report = ollie.sync(VcsRevision::Latest, &SyncScope::All).unwrap();
    assert_eq!(report.commits, 1);
    assert!(ollie_root.join("sam.txt").exists());
    assert_eq!(
        fs::read(ollie_root.join("level.ron")).unwrap(),
        b"(name: \"draft\")\n"
    );
    let merge = &ollie.log(None, 1).unwrap()[0];
    assert_eq!(merge.parents.len(), 2);
    ollie.discard(&["level.ron".into()]).unwrap();
    ollie.push("main").unwrap();
    let report = sam.sync(VcsRevision::Latest, &SyncScope::All).unwrap();
    assert_eq!(report.commits, 2);
    assert!(sam_root.join("ollie.txt").exists());

    // Both change the same line: the sync reports the conflict instead of failing.
    write(&sam_root, "level.ron", b"(name: \"sam\")\n");
    sam.submit(&changelist("Sam's name", &["level.ron"]))
        .unwrap();
    sam.push("main").unwrap();
    write(&ollie_root, "level.ron", b"(name: \"ollie\")\n");
    ollie
        .submit(&changelist("Ollie's name", &["level.ron"]))
        .unwrap();
    let report = ollie.sync(VcsRevision::Latest, &SyncScope::All).unwrap();
    assert_eq!(report.conflicts, [PathBuf::from("level.ron")]);
    assert!(report.summary.contains("conflict"));
    let status = ollie.status(&[]).unwrap();
    assert_eq!(status[0].change(), Change::Conflicted);
    assert_eq!(status[0].code(), "UU");

    // A branch that is not on the remote yet syncs to nothing and pushes with an upstream.
    sam.create_branch("feature/sky", VcsRevision::Head).unwrap();
    sam.switch("feature/sky").unwrap();
    let report = sam.sync(VcsRevision::Latest, &SyncScope::All).unwrap();
    assert_eq!(report.commits, 0);
    sam.push("feature/sky").unwrap();
    assert_eq!(
        sam.head().unwrap().upstream.as_deref(),
        Some("origin/feature/sky")
    );
    assert!(matches!(
        sam.sync(VcsRevision::Latest, &SyncScope::Paths(vec!["art".into()])),
        Err(VcsError::Unsupported(_))
    ));
}

#[test]
fn local_locks_are_shared_by_clones_of_one_folder_and_enforced() {
    if !git_installed() {
        eprintln!("skipped: git is not installed");
        return;
    }
    let temp = Temp::new("local-locks");
    let root = temp.path().join("repo");
    let sam = GitBackend::init(&root, options("Sam", temp.path())).unwrap();
    let ollie = GitBackend::open_with(&root, options("Ollie", temp.path())).unwrap();
    assert_eq!(sam.person(), "Sam");
    // No remote: the lock record is local, and the studio can say why.
    let mode = sam.lock_mode();
    if lfs_installed() {
        assert_eq!(mode, LockMode::Local(LocalWhy::NoRemote));
    } else {
        assert_eq!(mode, LockMode::Local(LocalWhy::LfsMissing));
    }
    assert!(!sam.capabilities().exclusive_lock);
    assert!(mode.describe().contains("this machine"));

    write(&root, "art/rock.mtex", &binary(64, 3));
    match sam.lock(Path::new("art/rock.mtex")).unwrap() {
        LockOutcome::Granted(lock) => {
            assert_eq!(lock.owner, "Sam");
            assert_eq!(lock.kind, LockKind::Local);
            assert!(lock.mine);
        }
        other => panic!("expected a lock, got {other:?}"),
    }
    match ollie.lock(Path::new("art/rock.mtex")).unwrap() {
        LockOutcome::Held { by, kind, .. } => {
            assert_eq!(by, "Sam");
            assert_eq!(kind, LockKind::Local);
        }
        other => panic!("expected the lock to be held, got {other:?}"),
    }
    let theirs = ollie.locks().unwrap();
    assert_eq!(theirs.len(), 1);
    assert!(!theirs[0].mine);
    assert!(sam.locks().unwrap()[0].mine);
    assert_eq!(ollie.refresh_locks().unwrap().len(), 1);

    // The studio refuses to write over it for Ollie and says who holds it; Sam may.
    let policy = CollabPolicy::default();
    match check_write(Path::new("art/rock.mtex"), &policy, &theirs) {
        Err(CollabError::LockedBy { owner, kind, .. }) => {
            assert_eq!(owner, "Sam");
            assert_eq!(kind, LockKind::Local);
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(check_write(Path::new("art/rock.mtex"), &policy, &sam.locks().unwrap()).is_ok());
    assert!(check_write(Path::new("notes.txt"), &policy, &theirs).is_ok());
    let states = SourceStates::new(&ollie.status(&[]).unwrap(), &theirs, &policy);
    assert_eq!(
        states.get("art/rock.mtex").badges(),
        ["New", "Locked by Sam"]
    );
    let states = SourceStates::new(&sam.status(&[]).unwrap(), &sam.locks().unwrap(), &policy);
    assert_eq!(
        states.get("art/rock.mtex").badges(),
        ["New", "Locked by you"]
    );

    // Only the holder gives it back.
    assert!(matches!(
        ollie.unlock(Path::new("art/rock.mtex")),
        Err(VcsError::LockedBy { .. })
    ));
    sam.unlock(Path::new("art/rock.mtex")).unwrap();
    assert!(ollie.locks().unwrap().is_empty());
    assert!(matches!(
        ollie.lock(Path::new("art/rock.mtex")).unwrap(),
        LockOutcome::Granted(_)
    ));
    assert!(matches!(
        ollie.lock(Path::new("../outside.mtex")),
        Err(VcsError::BadPath(_))
    ));
}

#[test]
fn a_missing_git_lfs_is_reported_and_skipped() {
    if !git_installed() {
        eprintln!("skipped: git is not installed");
        return;
    }
    let Some(git_path) = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join("git"))
            .find(|candidate| candidate.is_file())
    }) else {
        eprintln!("skipped: git is not on PATH as a file");
        return;
    };
    let temp = Temp::new("no-lfs");
    let empty_bin = temp.path().join("bin");
    fs::create_dir_all(&empty_bin).unwrap();
    // `git` itself by its full path, with a PATH where `git-lfs` cannot be found.
    let mut opts = options("Sam", temp.path());
    opts.program = Some(git_path);
    opts.env
        .push(("PATH".into(), empty_bin.clone().into_os_string()));
    let root = temp.path().join("repo");
    let repo = GitBackend::init(&root, opts).unwrap();
    assert_eq!(repo.lfs_version(), None);
    assert_eq!(repo.lock_mode(), LockMode::Local(LocalWhy::LfsMissing));
    assert!(matches!(
        repo.track_in_lfs(&["*.mtex".into()]),
        Err(VcsError::LfsMissing)
    ));
    assert!(repo.lfs_patterns().is_empty());
    write(&root, "art/rock.mtex", &binary(100, 5));
    assert!(matches!(
        repo.lock(Path::new("art/rock.mtex")).unwrap(),
        LockOutcome::Granted(_)
    ));
    repo.submit(&changelist("Add the rock", &["art/rock.mtex"]))
        .unwrap();
    assert_eq!(
        repo.read_at(Path::new("art/rock.mtex"), VcsRevision::Head)
            .unwrap()
            .len(),
        100
    );
}

#[test]
fn git_lfs_tracks_patterns_and_diffs_pointers_by_size() {
    if !git_installed() || !lfs_installed() {
        eprintln!("skipped: git or git lfs is not installed");
        return;
    }
    let temp = Temp::new("lfs");
    let root = temp.path().join("repo");
    let repo = GitBackend::init(&root, options("Sam", temp.path())).unwrap();
    assert!(repo.lfs_version().unwrap().starts_with("git-lfs/"));
    assert!(matches!(
        repo.track_in_lfs(&["bad pattern\n".into()]),
        Err(VcsError::BadName(_))
    ));
    let added = repo
        .track_in_lfs(&["*.mtex".into(), "terrain/**".into()])
        .unwrap();
    assert_eq!(added, ["*.mtex", "terrain/**"]);
    // Tracking again adds nothing.
    assert!(repo.track_in_lfs(&["*.mtex".into()]).unwrap().is_empty());
    assert_eq!(repo.lfs_patterns(), ["*.mtex", "terrain/**"]);
    assert!(repo.lfs_attributes().iter().all(|(_, lockable)| *lockable));

    let rock = binary(5000, 13);
    write(&root, "art/rock.mtex", &rock);
    repo.submit(&changelist(
        "Track art in LFS",
        &[".gitattributes", "art/rock.mtex"],
    ))
    .unwrap();
    // The commit holds a pointer; reading it gives the real bytes from this clone's store.
    let pointer = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["cat-file", "blob", "HEAD:art/rock.mtex"])
        .envs(env("Sam", temp.path()))
        .output()
        .unwrap()
        .stdout;
    assert!(pointer.starts_with(b"version https://git-lfs.github.com/spec/"));
    assert_eq!(
        repo.read_at(Path::new("art/rock.mtex"), VcsRevision::Head)
            .unwrap(),
        rock
    );

    // LFS may keep lockable files read-only until they are locked; with no lock server here
    // the local lock makes the file writable.
    assert!(matches!(
        repo.lock(Path::new("art/rock.mtex")).unwrap(),
        LockOutcome::Granted(_)
    ));
    assert!(!fs::metadata(root.join("art/rock.mtex"))
        .unwrap()
        .permissions()
        .readonly());
    write(&root, "art/rock.mtex", &binary(7000, 17));
    assert_eq!(
        repo.diff(
            Path::new("art/rock.mtex"),
            VcsRevision::Head,
            VcsRevision::Working
        )
        .unwrap(),
        FileDiff::Binary {
            before: Some(5000),
            after: Some(7000),
            lfs: true
        }
    );
}

/// A minimal Git LFS lock server on 127.0.0.1, for the lock calls only. The first path segment
/// names the person (`/sam/locks`), since the tests send no credentials.
mod lfs_server {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct Lock {
        id: u32,
        path: String,
        owner: String,
    }

    #[derive(Default)]
    struct State {
        locks: Vec<Lock>,
        next: u32,
    }

    /// Starts the server; returns its base URL.
    pub fn start() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = state.clone();
                std::thread::spawn(move || {
                    let _ = serve(stream, &state);
                });
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    fn json(lock: &Lock) -> String {
        format!(
            r#"{{"id":"{}","path":"{}","owner":{{"name":"{}"}},"locked_at":"2026-01-02T03:04:05Z"}}"#,
            lock.id, lock.path, lock.owner
        )
    }

    fn field(body: &str, key: &str) -> Option<String> {
        let start = body.find(&format!("\"{key}\""))?;
        let rest = &body[start + key.len() + 2..];
        let rest = rest.trim_start().strip_prefix(':')?.trim_start();
        let rest = rest.strip_prefix('"')?;
        Some(rest[..rest.find('"')?].to_string())
    }

    fn serve(stream: TcpStream, state: &Mutex<State>) -> std::io::Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        loop {
            let mut request = String::new();
            if reader.read_line(&mut request)? == 0 {
                return Ok(());
            }
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line)?;
                let line = line.trim();
                if line.is_empty() {
                    break;
                }
                if let Some((key, value)) = line.split_once(':') {
                    if key.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body)?;
            let body = String::from_utf8_lossy(&body).into_owned();
            let mut parts = request.split_whitespace();
            let method = parts.next().unwrap_or("");
            let target = parts.next().unwrap_or("");
            let path = target.split('?').next().unwrap_or("");
            let query = target.split_once('?').map_or("", |(_, query)| query);
            let mut segments = path.trim_start_matches('/').split('/');
            let person = segments.next().unwrap_or("").to_string();
            let rest: Vec<&str> = segments
                .skip_while(|s| *s == "info" || *s == "lfs")
                .collect();
            let (status, reply) = {
                let mut state = state.lock().unwrap();
                handle(&mut state, method, &rest, query, &body, &person)
            };
            let reason = match status {
                200 => "OK",
                201 => "Created",
                403 => "Forbidden",
                404 => "Not Found",
                _ => "Conflict",
            };
            let mut stream = reader.get_ref();
            write!(
                stream,
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/vnd.git-lfs+json\r\nContent-Length: {}\r\n\r\n{reply}",
                reply.len()
            )?;
            stream.flush()?;
        }
    }

    fn handle(
        state: &mut State,
        method: &str,
        rest: &[&str],
        query: &str,
        body: &str,
        person: &str,
    ) -> (u16, String) {
        let owner = match person {
            "sam" => "Sam",
            "ollie" => "Ollie",
            _ => "someone",
        };
        let mine = |lock: &&Lock| lock.owner == owner;
        let list = |locks: Vec<&Lock>| locks.into_iter().map(json).collect::<Vec<_>>().join(",");
        match (method, rest) {
            ("POST", ["locks"]) => {
                let path = field(body, "path").unwrap_or_default();
                if let Some(held) = state.locks.iter().find(|lock| lock.path == path) {
                    return (
                        409,
                        format!(
                            r#"{{"lock":{},"message":"already created lock"}}"#,
                            json(held)
                        ),
                    );
                }
                state.next += 1;
                let lock = Lock {
                    id: state.next,
                    path,
                    owner: owner.into(),
                };
                let reply = format!(r#"{{"lock":{}}}"#, json(&lock));
                state.locks.push(lock);
                (201, reply)
            }
            ("GET", ["locks"]) => {
                let wanted = query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix("path="))
                    .map(|path| path.replace("%2F", "/"));
                let locks: Vec<&Lock> = state
                    .locks
                    .iter()
                    .filter(|lock| wanted.as_ref().is_none_or(|path| *path == lock.path))
                    .collect();
                (200, format!(r#"{{"locks":[{}]}}"#, list(locks)))
            }
            ("POST", ["locks", "verify"]) => {
                let ours = state.locks.iter().filter(mine).collect();
                let theirs = state.locks.iter().filter(|lock| !mine(lock)).collect();
                (
                    200,
                    format!(
                        r#"{{"ours":[{}],"theirs":[{}],"next_cursor":""}}"#,
                        list(ours),
                        list(theirs)
                    ),
                )
            }
            ("POST", ["locks", id, "unlock"]) => {
                let Some(at) = state
                    .locks
                    .iter()
                    .position(|lock| lock.id.to_string() == *id)
                else {
                    return (404, r#"{"message":"no such lock"}"#.into());
                };
                if state.locks[at].owner != owner && !body.contains("\"force\":true") {
                    return (
                        403,
                        format!(
                            r#"{{"message":"lock is owned by {}"}}"#,
                            state.locks[at].owner
                        ),
                    );
                }
                let lock = state.locks.remove(at);
                (200, format!(r#"{{"lock":{}}}"#, json(&lock)))
            }
            _ => (404, r#"{"message":"not found"}"#.into()),
        }
    }
}

#[test]
fn git_lfs_locks_go_to_a_server_that_offers_them() {
    if !git_installed() || !lfs_installed() {
        eprintln!("skipped: git or git lfs is not installed");
        return;
    }
    let server = lfs_server::start();
    let temp = Temp::new("lfs-locks");
    let remote = temp.path().join("remote.git");
    fs::create_dir_all(&remote).unwrap();
    git(&remote, temp.path(), &["init", "--bare", "--quiet"]);
    let open = |person: &str| {
        let root = temp.path().join(person.to_lowercase());
        let repo = GitBackend::init(&root, options(person, temp.path())).unwrap();
        git(
            &root,
            temp.path(),
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(
            &root,
            temp.path(),
            &[
                "config",
                "lfs.url",
                &format!("{server}/{}/info/lfs", person.to_lowercase()),
            ],
        );
        repo
    };
    let sam = open("Sam");
    let ollie = open("Ollie");
    assert_eq!(
        sam.lock_mode(),
        LockMode::Lfs {
            remote: "origin".into()
        }
    );
    assert!(sam.capabilities().exclusive_lock);

    match sam.lock(Path::new("art/rock.mtex")).unwrap() {
        LockOutcome::Granted(lock) => {
            assert_eq!(lock.kind, LockKind::Lfs);
            assert_eq!(lock.owner, "Sam");
            assert!(lock.mine);
            assert!(lock.id.is_some());
        }
        other => panic!("expected an LFS lock, got {other:?}"),
    }
    match ollie.lock(Path::new("art/rock.mtex")).unwrap() {
        LockOutcome::Held { by, kind, .. } => {
            assert_eq!(by, "Sam");
            assert_eq!(kind, LockKind::Lfs);
        }
        other => panic!("expected the lock to be held, got {other:?}"),
    }
    // Ollie's view of the remote's locks, after asking it.
    let theirs = ollie.refresh_locks().unwrap();
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0].owner, "Sam");
    assert!(!theirs[0].mine);
    // Without asking again, the last answer is kept.
    assert_eq!(ollie.locks().unwrap(), theirs);
    let ours = sam.refresh_locks().unwrap();
    assert!(ours[0].mine);
    assert!(matches!(
        check_write(
            Path::new("art/rock.mtex"),
            &CollabPolicy::default(),
            &theirs
        ),
        Err(CollabError::LockedBy { .. })
    ));

    assert!(ollie.unlock(Path::new("art/rock.mtex")).is_err());
    sam.unlock(Path::new("art/rock.mtex")).unwrap();
    assert!(sam.locks().unwrap().is_empty());
    assert!(ollie.refresh_locks().unwrap().is_empty());
    assert!(matches!(
        ollie.lock(Path::new("art/rock.mtex")).unwrap(),
        LockOutcome::Granted(_)
    ));
}

#[test]
fn a_folder_that_is_not_a_repository_says_so() {
    if !git_installed() {
        eprintln!("skipped: git is not installed");
        return;
    }
    let temp = Temp::new("not-a-repo");
    let plain = temp.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    assert!(matches!(
        GitBackend::open_with(&plain, options("Sam", temp.path())),
        Err(VcsError::NotARepository(_))
    ));
    let missing = GitOptions {
        program: Some(temp.path().join("no-such-git")),
        ..options("Sam", temp.path())
    };
    assert!(matches!(
        GitBackend::open_with(&plain, missing),
        Err(VcsError::ToolMissing(_))
    ));
}
