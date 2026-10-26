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
