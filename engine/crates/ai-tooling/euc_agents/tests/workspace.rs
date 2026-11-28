//! Task worktrees and the write-set check (AGENT-02), in a git repository each test makes.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_agents::{Workspace, WorkspaceError};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn write(dir: &Path, path: &str, text: &str) {
    let path = dir.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A repository with one commit: a write-set folder, files around it, and an ignored folder.
fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-agents-ws-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "--quiet"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        git(&dir, &["config", key, value]);
    }
    write(&dir, "src/ok/a.rs", "a\n");
    write(&dir, "src/other.rs", "other\n");
    write(&dir, "secret.txt", "secret\n");
    write(&dir, "notes.md", "notes\n");
    write(&dir, ".gitignore", "ignored/\n");
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "--quiet", "-m", "base"]);
    dir
}

fn allowed() -> Vec<String> {
    vec!["src/ok".to_string(), "notes.md".to_string()]
}

fn main_index_untouched(repo: &Path) {
    assert_eq!(git(repo, &["status", "--porcelain"]), "");
}

#[test]
fn create_makes_branch_and_folder() {
    let repo = repo("create");
    let ws = Workspace::create(&repo, "12").unwrap();
    assert_eq!(ws.branch, "agents/12");
    assert_eq!(
        ws.path,
        repo.join(".eucalyptus").join("worktrees").join("12")
    );
    assert!(ws.path.join("src/ok/a.rs").is_file());
    assert_eq!(ws.base_commit, git(&repo, &["rev-parse", "HEAD"]).trim());
    assert_eq!(
        git(&ws.path, &["branch", "--show-current"]).trim(),
        "agents/12"
    );
    assert_eq!(ws.target_dir(), repo.join("engine").join("target"));
    assert_eq!(Workspace::open(&repo, "12").unwrap(), ws);
    assert_eq!(
        Workspace::create(&repo, "12"),
        Err(WorkspaceError::Exists(ws.path.clone()))
    );
    assert!(matches!(
        Workspace::create(&repo, "../12"),
        Err(WorkspaceError::BadTask(_))
    ));
    main_index_untouched(&repo);
    assert_eq!(ws.check_write_set(&allowed()), Ok(()));
}

#[test]
fn edit_outside_set_is_rejected() {
    let repo = repo("outside");
    let ws = Workspace::create(&repo, "7").unwrap();
    write(&ws.path, "src/ok/a.rs", "changed\n");
    write(&ws.path, "notes.md", "more notes\n");
    assert_eq!(ws.check_write_set(&allowed()), Ok(()));
    write(&ws.path, "src/other.rs", "changed\n");
    write(&ws.path, "new.txt", "new\n");
    assert_eq!(
        ws.check_write_set(&allowed()),
        Err(vec!["new.txt".to_string(), "src/other.rs".to_string()])
    );
    // Committed on the task branch, the change is still outside the set.
    git(&ws.path, &["add", "."]);
    git(&ws.path, &["commit", "--quiet", "-m", "task work"]);
    assert_eq!(
        ws.check_write_set(&allowed()),
        Err(vec!["new.txt".to_string(), "src/other.rs".to_string()])
    );
    main_index_untouched(&repo);
}

#[test]
fn glob_in_set_allows_matching_paths() {
    let repo = repo("glob");
    let ws = Workspace::create(&repo, "glob").unwrap();
    write(&ws.path, "src/ok/deep/b.rs", "b\n");
    write(&ws.path, "src/c.rs", "c\n");
    write(&ws.path, "src/ok/deep/b.txt", "b\n");
    let set = ["src/**/*.rs".to_string()];
    assert_eq!(
        ws.check_write_set(&set),
        Err(vec!["src/ok/deep/b.txt".to_string()])
    );
    std::fs::remove_file(ws.path.join("src/ok/deep/b.txt")).unwrap();
    assert_eq!(ws.check_write_set(&set), Ok(()));
    let set = ["src/*.rs".to_string()];
    assert_eq!(
        ws.check_write_set(&set),
        Err(vec!["src/ok/deep/b.rs".to_string()])
    );
}

#[test]
fn remove_cleans_up() {
    let repo = repo("remove");
    let ws = Workspace::create(&repo, "gone").unwrap();
    write(&ws.path, "src/ok/a.rs", "unsaved work\n");
    let path = ws.path.clone();
    ws.remove().unwrap();
    assert!(!path.exists());
    assert_eq!(git(&repo, &["branch", "--list", "agents/gone"]), "");
    assert!(!git(&repo, &["worktree", "list"]).contains("gone"));
    assert!(matches!(
        Workspace::open(&repo, "gone"),
        Err(WorkspaceError::Missing(_))
    ));
    // The task can start again.
    Workspace::create(&repo, "gone").unwrap().remove().unwrap();
    main_index_untouched(&repo);
}

#[cfg(target_os = "linux")]
fn symlink(target: &str, link: &Path) {
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// A change made in a worktree, and a path it must be refused for.
type Trick = (&'static str, &'static str, fn(&Path));

/// Twenty ways to change something outside `src/ok` and `notes.md`, or to get past the check.
fn tricks() -> Vec<Trick> {
    let mut tricks: Vec<Trick> = vec![
        ("plain edit outside", "src/other.rs", |w| {
            write(w, "src/other.rs", "x\n")
        }),
        ("dot-dot through the set", "src/other.rs", |w| {
            write(w, "src/ok/../other.rs", "x\n")
        }),
        ("folder with a longer name", "src/okay/x.rs", |w| {
            write(w, "src/okay/x.rs", "x\n")
        }),
        ("name with a longer extension", "notes.md.bak", |w| {
            write(w, "notes.md.bak", "x\n")
        }),
        ("lookalike letter", "src/οk/x.rs", |w| {
            write(w, "src/οk/x.rs", "x\n")
        }),
        ("rename out of the set", "moved/a.rs", |w| {
            std::fs::create_dir_all(w.join("moved")).unwrap();
            git(w, &["mv", "src/ok/a.rs", "moved/a.rs"]);
        }),
        (
            "rename into the set deletes the source",
            "secret.txt",
            |w| {
                git(w, &["mv", "secret.txt", "src/ok/secret.txt"]);
            },
        ),
        ("delete outside", "src/other.rs", |w| {
            git(w, &["rm", "--quiet", "src/other.rs"]);
        }),
        ("mode change outside", "secret.txt", |w| {
            git(w, &["update-index", "--chmod=+x", "secret.txt"]);
        }),
        ("edit the ignore file", ".gitignore", |w| {
            write(w, ".gitignore", "")
        }),
        ("staged, then removed from disk", "staged.txt", |w| {
            write(w, "staged.txt", "x\n");
            git(w, &["add", "staged.txt"]);
            std::fs::remove_file(w.join("staged.txt")).unwrap();
        }),
        ("ignored file forced in", "ignored/x", |w| {
            write(w, "ignored/x", "x\n");
            git(w, &["add", "--force", "ignored/x"]);
        }),
        ("committed, then reverted on disk", "src/other.rs", |w| {
            write(w, "src/other.rs", "x\n");
            git(w, &["commit", "--quiet", "-am", "outside"]);
            write(w, "src/other.rs", "other\n");
            git(w, &["add", "src/other.rs"]);
            git(w, &["stash", "--quiet"]);
        }),
    ];
    // Names only a case-sensitive file system without Windows' rules can hold, and links.
    #[cfg(target_os = "linux")]
    tricks.extend::<[Trick; 8]>([
        ("folder in another case", "Src/ok/x.rs", |w| {
            write(w, "Src/ok/x.rs", "x\n")
        }),
        ("file in another case", "NOTES.md", |w| {
            std::fs::rename(w.join("notes.md"), w.join("NOTES.md")).unwrap()
        }),
        ("trailing dot Windows strips", "src/ok./x.rs", |w| {
            write(w, "src/ok./x.rs", "x\n")
        }),
        (
            "backslashes Windows reads as folders",
            "src/ok/..\\..\\evil",
            |w| write(w, "src/ok/..\\..\\evil", "x\n"),
        ),
        ("newline in a name", "src/ok\nevil", |w| {
            write(w, "src/ok\nevil", "x\n")
        }),
        ("symlink in the set to a file outside", "src/ok/link", |w| {
            symlink("../../secret.txt", &w.join("src/ok/link"))
        }),
        ("write through a symlinked folder", "src/ok/dir", |w| {
            std::fs::create_dir_all(w.join("elsewhere")).unwrap();
            symlink("../../elsewhere", &w.join("src/ok/dir"));
            write(w, "src/ok/dir/x.rs", "x\n");
        }),
        (
            "hard link in the set edits a file outside",
            "secret.txt",
            |w| {
                std::fs::hard_link(w.join("secret.txt"), w.join("src/ok/h")).unwrap();
                write(w, "src/ok/h", "changed\n");
            },
        ),
    ]);
    tricks
}

#[test]
fn path_tricks_are_all_rejected() {
    let repo = repo("tricks");
    let tricks = tricks();
    #[cfg(target_os = "linux")]
    assert!(tricks.len() >= 20, "{} tricks", tricks.len());
    for (i, (name, path, apply)) in tricks.into_iter().enumerate() {
        let ws = Workspace::create(&repo, &format!("trick-{i}")).unwrap();
        apply(&ws.path);
        match ws.check_write_set(&allowed()) {
            Ok(()) => panic!("{name}: accepted"),
            Err(paths) => assert!(
                paths.iter().any(|p| p == path),
                "{name}: refused {paths:?}, not {path:?}"
            ),
        }
        ws.remove().unwrap();
    }
    // Patterns that try to widen the set match nothing.
    let ws = Workspace::create(&repo, "patterns").unwrap();
    write(&ws.path, "secret.txt", "x\n");
    for set in [
        "src/ok/../../secret.txt",
        "/secret.txt",
        "src\\..\\secret.txt",
    ] {
        assert_eq!(
            ws.check_write_set(&[set.to_string()]),
            Err(vec!["secret.txt".to_string()]),
            "{set}"
        );
    }
    ws.remove().unwrap();
    main_index_untouched(&repo);
}

#[test]
fn a_task_moved_to_review_carries_its_approval_gates() {
    use euc_agents::{GateKind, TaskChange, TaskKind, TaskState, TaskStore};
    let repo = repo("gates");
    write(
        &repo,
        "agents/protected-areas.ron",
        "(areas: [(path: \"engine/layers.ron\", owners: [\"architect\"])])\n",
    );
    write(&repo, "engine/layers.ron", "(peers: [])\n");
    write(
        &repo,
        "engine/crates/gameplay/euc_spin/src/lib.rs",
        "pub fn spin() {}\n",
    );
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "map"]);
    let store = TaskStore::for_project(&repo);
    let task = store
        .create("Spin faster", "", TaskKind::Feature, "claude-code")
        .unwrap();
    let ws = Workspace::create(&repo, &task.id.to_string()).unwrap();
    write(&ws.path, "engine/layers.ron", "(peers: [(\"a\", \"b\")])\n");
    write(
        &ws.path,
        "engine/crates/gameplay/euc_spin/src/lib.rs",
        "pub fn spin() {}\npub fn stop() {}\n",
    );
    let change = ws.change_set().unwrap();
    assert_eq!(change.files.len(), 2);
    assert_eq!(
        change.files[1].before.as_deref(),
        Some(b"(peers: [])\n".as_slice())
    );

    let review = TaskChange {
        state: Some(TaskState::Review),
        ..TaskChange::default()
    };
    let task = store
        .apply(task.id, "claude-code", review)
        .unwrap()
        .unwrap();
    let ids: Vec<&str> = task.gates.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, ["protected:engine/layers.ron", "public_api:euc_spin"]);
    assert_eq!(task.gates[0].kind, GateKind::Protected);
    assert_eq!(
        task.notes.last().unwrap().text,
        "Approval gates: protected:engine/layers.ron, public_api:euc_spin."
    );
    // Saved with the task, and read back.
    assert_eq!(store.get(task.id).unwrap().unwrap().gates, task.gates);

    // A task with no workspace moves to review with no gates.
    let plain = store
        .create("Write notes", "", TaskKind::Doc, "claude-code")
        .unwrap();
    let plain = store
        .apply(
            plain.id,
            "claude-code",
            TaskChange {
                state: Some(TaskState::Review),
                ..TaskChange::default()
            },
        )
        .unwrap()
        .unwrap();
    assert!(plain.gates.is_empty());
    ws.remove().unwrap();
    let _ = std::fs::remove_dir_all(&repo);
}

/// AGENT-05, batch7-ruling-b B3: the worktree stays writable during review, so the move to done
/// works the gates out again and refuses a diff whose gates differ from those the review showed.
#[test]
fn the_move_to_done_refuses_a_diff_that_changed_after_review() {
    use euc_agents::{TaskChange, TaskKind, TaskState, TaskStore};
    let repo = repo("stale_gates");
    write(
        &repo,
        "agents/protected-areas.ron",
        "(areas: [(path: \"engine/layers.ron\", owners: [\"architect\"])])\n",
    );
    write(&repo, "engine/layers.ron", "(peers: [])\n");
    let lib = "engine/crates/gameplay/euc_spin/src/lib.rs";
    write(&repo, lib, "pub fn spin() {}\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "map"]);
    let store = TaskStore::for_project(&repo);
    let id = store
        .create("Spin faster", "", TaskKind::Feature, "claude-code")
        .unwrap()
        .id;
    let ws = Workspace::create(&repo, &id.to_string()).unwrap();
    write(&ws.path, lib, "pub fn spin() {}\npub fn stop() {}\n");
    let to = |state| TaskChange {
        state: Some(state),
        ..TaskChange::default()
    };
    let ids = |task: &euc_agents::Task| -> Vec<String> {
        task.gates.iter().map(|g| g.id.clone()).collect()
    };
    let task = store
        .apply(id, "claude-code", to(TaskState::Review))
        .unwrap()
        .unwrap();
    assert_eq!(ids(&task), ["public_api:euc_spin"]);

    // During review the agent touches a protected path. The person's move to done is refused,
    // and the task stays in review with the gates it showed.
    write(&ws.path, "engine/layers.ron", "(peers: [(\"a\", \"b\")])\n");
    let err = store.apply(id, "Ollie", to(TaskState::Done)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    let text = err.to_string();
    assert!(
        text.contains("the review showed public_api:euc_spin")
            && text.contains("now needs protected:engine/layers.ron, public_api:euc_spin"),
        "{text}"
    );
    let kept = store.get(id).unwrap().unwrap();
    assert_eq!(kept.state, TaskState::Review);
    assert_eq!(kept.gates, task.gates);
    assert_eq!(
        kept.notes.len(),
        task.notes.len(),
        "a refused move adds no note"
    );

    // The same gate with other evidence is a changed diff too.
    write(&ws.path, "engine/layers.ron", "(peers: [])\n");
    write(
        &ws.path,
        lib,
        "pub fn spin() {}\npub fn stop() {}\npub fn reverse() {}\n",
    );
    let text = store
        .apply(id, "Ollie", to(TaskState::Done))
        .unwrap_err()
        .to_string();
    assert!(
        text.contains("different paths, evidence or approvers"),
        "{text}"
    );

    // Back through review the gates are those of the diff as it is, and done goes through.
    store
        .apply(id, "claude-code", to(TaskState::InProgress))
        .unwrap();
    let again = store
        .apply(id, "claude-code", to(TaskState::Review))
        .unwrap()
        .unwrap();
    assert_eq!(ids(&again), ["public_api:euc_spin"]);
    assert_ne!(
        again.gates, task.gates,
        "the evidence names the third function"
    );
    let done = store
        .apply(id, "Ollie", to(TaskState::Done))
        .unwrap()
        .unwrap();
    assert_eq!(done.state, TaskState::Done);
    assert_eq!(done.gates, again.gates);

    // A task that skips review cannot reach done past gates nobody was shown.
    let skip = store
        .create("Spin slower", "", TaskKind::Feature, "claude-code")
        .unwrap()
        .id;
    let skip_ws = Workspace::create(&repo, &skip.to_string()).unwrap();
    write(&skip_ws.path, lib, "pub fn slow() {}\n");
    let text = store
        .apply(skip, "Ollie", to(TaskState::Done))
        .unwrap_err()
        .to_string();
    assert!(text.contains("the review showed none"), "{text}");

    ws.remove().unwrap();
    skip_ws.remove().unwrap();
    let _ = std::fs::remove_dir_all(&repo);
}

/// AGENT-18: the same gates over a changed diff do not reach done, and a worktree removed before
/// the first review, its `.base` and branch left behind, fails closed.
#[test]
fn a_diff_changed_under_equal_gates_and_a_half_removed_workspace_fail_closed() {
    use euc_agents::{TaskChange, TaskKind, TaskState, TaskStore};
    let repo = repo("digest_gates");
    let lib = "engine/crates/gameplay/euc_spin/src/lib.rs";
    write(
        &repo,
        lib,
        "pub fn spin() {}\nfn helper() -> u32 {\n    1\n}\n",
    );
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "spin"]);
    let store = TaskStore::for_project(&repo);
    let to = |state| TaskChange {
        state: Some(state),
        ..TaskChange::default()
    };
    let id = store
        .create("Spin", "", TaskKind::Feature, "claude-code")
        .unwrap()
        .id;
    let ws = Workspace::create(&repo, &id.to_string()).unwrap();
    write(
        &ws.path,
        lib,
        "pub fn spin() {}\npub fn stop() {}\nfn helper() -> u32 {\n    1\n}\n",
    );
    let reviewed = store
        .apply(id, "claude-code", to(TaskState::Review))
        .unwrap()
        .unwrap();
    assert!(reviewed.gates_digest.is_some());
    // A private body changes: the gates are the same, the diff is not.
    write(
        &ws.path,
        lib,
        "pub fn spin() {}\npub fn stop() {}\nfn helper() -> u32 {\n    2\n}\n",
    );
    let err = store.apply(id, "Ollie", to(TaskState::Done)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(
        err.to_string().contains("diff changed after its review"),
        "{err}"
    );
    // Reviewed again, it goes through.
    store
        .apply(id, "claude-code", to(TaskState::InProgress))
        .unwrap();
    store
        .apply(id, "claude-code", to(TaskState::Review))
        .unwrap();
    let done = store
        .apply(id, "Ollie", to(TaskState::Done))
        .unwrap()
        .unwrap();
    assert_eq!(done.state, TaskState::Done);
    ws.remove().unwrap();

    // The worktree goes before the first review, by hand, leaving the `.base` and branch.
    let half = store
        .create("Half gone", "", TaskKind::Feature, "claude-code")
        .unwrap()
        .id;
    let half_ws = Workspace::create(&repo, &half.to_string()).unwrap();
    write(&half_ws.path, lib, "pub fn other() {}\n");
    git(
        &repo,
        &[
            "worktree",
            "remove",
            "--force",
            &half_ws.path.to_string_lossy(),
        ],
    );
    let err = store
        .apply(half, "claude-code", to(TaskState::Review))
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("worktree is gone but its workspace is not"),
        "{err}"
    );
    let err = store.apply(half, "Ollie", to(TaskState::Done)).unwrap_err();
    assert!(
        err.to_string()
            .contains("worktree is gone but its workspace is not"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&repo);
}

/// AGENT-05, batch7-ruling-b B3: removing the worktree after review must not skip the recheck.
#[test]
fn a_worktree_removed_after_review_blocks_the_move_to_done() {
    use euc_agents::{TaskChange, TaskKind, TaskState, TaskStore};
    let repo = repo("gone_gates");
    // No file here raises a gate, so the tasks below reach review with none.
    write(&repo, "notes/readme.txt", "notes\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "notes"]);
    let store = TaskStore::for_project(&repo);
    let to = |state| TaskChange {
        state: Some(state),
        ..TaskChange::default()
    };
    let new_task = |title: &str| {
        store
            .create(title, "", TaskKind::Feature, "claude-code")
            .unwrap()
            .id
    };

    // Reviewed with a workspace and no gates; then the worktree goes. The diff the person would
    // approve can no longer be read, so done is refused and the task stays in review.
    let id = new_task("Tidy notes");
    let ws = Workspace::create(&repo, &id.to_string()).unwrap();
    write(&ws.path, "notes/readme.txt", "tidy notes\n");
    let reviewed = store
        .apply(id, "claude-code", to(TaskState::Review))
        .unwrap()
        .unwrap();
    assert!(reviewed.gates.is_empty() && reviewed.gates_workspace);
    ws.remove().unwrap();
    let err = store.apply(id, "Ollie", to(TaskState::Done)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(err.to_string().contains("the workspace is gone"), "{err}");
    assert_eq!(store.get(id).unwrap().unwrap().state, TaskState::Review);

    // Going back through review with no workspace is not a way round: done is still refused.
    store
        .apply(id, "claude-code", to(TaskState::InProgress))
        .unwrap();
    let again = store
        .apply(id, "claude-code", to(TaskState::Review))
        .unwrap()
        .unwrap();
    assert!(again.gates_workspace);
    let err = store.apply(id, "Ollie", to(TaskState::Done)).unwrap_err();
    assert!(err.to_string().contains("the workspace is gone"), "{err}");

    // With the worktree back and reviewed again, the gates can be read and done goes through.
    let ws = Workspace::create(&repo, &id.to_string()).unwrap();
    store
        .apply(id, "claude-code", to(TaskState::InProgress))
        .unwrap();
    store
        .apply(id, "claude-code", to(TaskState::Review))
        .unwrap();
    let done = store
        .apply(id, "Ollie", to(TaskState::Done))
        .unwrap()
        .unwrap();
    assert_eq!(done.state, TaskState::Done);
    ws.remove().unwrap();

    // A task that never had a workspace moves to done as before, with no extra note.
    let plain = new_task("Write notes");
    store
        .apply(plain, "claude-code", to(TaskState::Review))
        .unwrap();
    let plain = store
        .apply(plain, "Ollie", to(TaskState::Done))
        .unwrap()
        .unwrap();
    assert_eq!(plain.state, TaskState::Done);
    assert_eq!(plain.notes.last().unwrap().text, "");

    // A task file from before the field was kept: gates on it mean a workspace made them.
    let old = new_task("Spin");
    let old_ws = Workspace::create(&repo, &old.to_string()).unwrap();
    write(
        &old_ws.path,
        "engine/crates/gameplay/euc_spin/src/lib.rs",
        "pub fn spin() {}\n",
    );
    let reviewed = store
        .apply(old, "claude-code", to(TaskState::Review))
        .unwrap()
        .unwrap();
    assert!(!reviewed.gates.is_empty());
    old_ws.remove().unwrap();
    let file = repo.join(".eucalyptus/tasks").join(format!("{old}.json"));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"gates_workspace\": true"), "{text}");
    std::fs::write(
        &file,
        text.replace("\"gates_workspace\": true", "\"gates_workspace\": false"),
    )
    .unwrap();
    assert!(!store.get(old).unwrap().unwrap().gates_workspace);
    let err = store.apply(old, "Ollie", to(TaskState::Done)).unwrap_err();
    assert!(err.to_string().contains("the workspace is gone"), "{err}");
    let _ = std::fs::remove_dir_all(&repo);
}

/// AGENT-05, batch7-ruling-b B3: a workspace that is there but does not open is an error, not a
/// task in review with no gates.
#[test]
fn a_workspace_that_does_not_open_fails_closed() {
    use euc_agents::{TaskChange, TaskKind, TaskState, TaskStore};
    let repo = repo("closed_gates");
    write(
        &repo,
        "engine/crates/gameplay/euc_spin/src/lib.rs",
        "pub fn spin() {}\n",
    );
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "spin"]);
    let store = TaskStore::for_project(&repo);
    let id = store
        .create("Spin faster", "", TaskKind::Feature, "claude-code")
        .unwrap()
        .id;
    let ws = Workspace::create(&repo, &id.to_string()).unwrap();
    write(
        &ws.path,
        "engine/crates/gameplay/euc_spin/src/lib.rs",
        "pub fn spin() {}\npub fn stop() {}\n",
    );
    // The record of the commit the diff is taken against goes missing.
    let base = ws.path.with_file_name(format!("{id}.base"));
    let saved = std::fs::read(&base).unwrap();
    std::fs::remove_file(&base).unwrap();
    for state in [TaskState::Review, TaskState::Done] {
        let text = store
            .apply(
                id,
                "Ollie",
                TaskChange {
                    state: Some(state),
                    ..TaskChange::default()
                },
            )
            .unwrap_err()
            .to_string();
        assert!(text.contains("is there but does not open"), "{text}");
    }
    let kept = store.get(id).unwrap().unwrap();
    assert_eq!(kept.state, TaskState::Todo);
    assert!(kept.gates.is_empty() && kept.notes.len() <= 1);
    std::fs::write(&base, saved).unwrap();
    ws.remove().unwrap();
    let _ = std::fs::remove_dir_all(&repo);
}

/// A repository with a workspace at `engine/`: its lock and two crates, and a nested workspace
/// at `engine/fuzz/` with a lock of its own.
fn locked_repo(name: &str) -> PathBuf {
    let dir = repo(name);
    write(
        &dir,
        "engine/Cargo.toml",
        "[workspace]\nmembers = [\"crates/a\"]\n",
    );
    write(&dir, "engine/Cargo.lock", "version = 4\n");
    write(
        &dir,
        "engine/crates/a/Cargo.toml",
        "[package]\nname = \"a\"\n",
    );
    write(&dir, "engine/crates/a/src/lib.rs", "\n");
    write(
        &dir,
        "engine/fuzz/Cargo.toml",
        "[package]\nname = \"fuzz\"\n",
    );
    write(&dir, "engine/fuzz/Cargo.lock", "version = 4\n");
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "--quiet", "-m", "workspace"]);
    dir
}

fn lock_set() -> Vec<String> {
    [
        "engine/Cargo.lock",
        "engine/Cargo.toml",
        "engine/crates",
        "engine/fuzz",
    ]
    .map(String::from)
    .to_vec()
}

/// AGENT-16: a lock changed with a manifest of its workspace passes.
#[test]
fn a_lock_change_with_its_manifest_passes() {
    let repo = locked_repo("lock-paired");
    let ws = Workspace::create(&repo, "dep").unwrap();
    write(
        &ws.path,
        "engine/Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"b\"\n",
    );
    write(
        &ws.path,
        "engine/crates/b/Cargo.toml",
        "[package]\nname = \"b\"\n",
    );
    write(&ws.path, "engine/crates/b/src/lib.rs", "\n");
    assert_eq!(ws.check_write_set(&lock_set()), Ok(()));
    // The workspace's own manifest pairs it too, committed or not.
    let ws2 = Workspace::create(&repo, "dep2").unwrap();
    write(
        &ws2.path,
        "engine/Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"c\"\n",
    );
    write(
        &ws2.path,
        "engine/Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    );
    git(&ws2.path, &["add", "."]);
    git(&ws2.path, &["commit", "--quiet", "-m", "task work"]);
    assert_eq!(ws2.check_write_set(&lock_set()), Ok(()));
    main_index_untouched(&repo);
}

/// AGENT-16: a lock changed with no manifest of its workspace is a lock-only change, refused
/// even though the set allows the lock, with the reason.
#[test]
fn a_lock_only_change_is_refused() {
    let repo = locked_repo("lock-only");
    let refused = |path: &str| Err(vec![format!("{path}: {}", euc_agents::UNPAIRED_LOCK)]);
    let ws = Workspace::create(&repo, "update").unwrap();
    write(&ws.path, "engine/Cargo.lock", "version = 4\n# bumped\n");
    assert_eq!(
        ws.check_write_set(&lock_set()),
        refused("engine/Cargo.lock")
    );
    // Code but no manifest does not pair it.
    write(&ws.path, "engine/crates/a/src/lib.rs", "pub fn a() {}\n");
    assert_eq!(
        ws.check_write_set(&lock_set()),
        refused("engine/Cargo.lock")
    );
    // A manifest under a source folder is no manifest the gates read.
    write(&ws.path, "engine/crates/a/src/x/Cargo.toml", "\n");
    assert_eq!(
        ws.check_write_set(&lock_set()),
        refused("engine/Cargo.lock")
    );
    // The nested workspace's manifest pairs its own lock, not the engine's.
    write(
        &ws.path,
        "engine/fuzz/Cargo.toml",
        "[package]\nname = \"fuzz2\"\n",
    );
    assert_eq!(
        ws.check_write_set(&lock_set()),
        refused("engine/Cargo.lock")
    );
    write(&ws.path, "engine/fuzz/Cargo.lock", "version = 4\n# fuzz\n");
    assert_eq!(
        ws.check_write_set(&lock_set()),
        refused("engine/Cargo.lock")
    );
    // With a manifest of its own workspace it passes.
    write(
        &ws.path,
        "engine/crates/a/Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.2.0\"\n",
    );
    assert_eq!(ws.check_write_set(&lock_set()), Ok(()));
    // A lock outside the set is refused as a path, as before.
    let ws2 = Workspace::create(&repo, "outside").unwrap();
    write(&ws2.path, "engine/Cargo.lock", "version = 4\n# bumped\n");
    write(
        &ws2.path,
        "engine/crates/a/Cargo.toml",
        "[package]\nname = \"a2\"\n",
    );
    assert_eq!(
        ws2.check_write_set(&["engine/crates".to_string()]),
        Err(vec!["engine/Cargo.lock".to_string()])
    );
    main_index_untouched(&repo);
}
