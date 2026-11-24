//! Approving a task's assets: when a person marks a task done, the generated and third-party
//! content that is the task's batch is approved in the asset database, under that person's
//! name (agent-orchestration's review links). A release cook refuses that content until then.
//!
//! A task's batch is every source under a content folder whose current bytes have an
//! unapproved `Generated` or `ThirdParty` provenance entry and that either names the task
//! (`T-12`, `task-12`, `#12` or `12` in a generated entry) or lies in the task's `write_set`
//! or an accepted file decision. A file the person rejected stays out.

use std::path::{Path, PathBuf};

use euc_asset_db::{AssetDb, ContentHash, DbSettings, Origin, UserId};

use crate::harness::HARNESSES;
use crate::tasks::Task;

/// What approving a task's batch did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetApproval {
    /// Project-relative paths of the sources approved now.
    pub approved: Vec<String>,
}

impl AssetApproval {
    /// One line for the task's history, or `None` when nothing was approved.
    pub fn note(&self) -> Option<String> {
        let (first, rest) = match self.approved.as_slice() {
            [] => return None,
            [one] => return Some(format!("Approved the asset {one}.")),
            [first @ .., _] if self.approved.len() <= 5 => (first.join(", "), 0),
            _ => (self.approved[..5].join(", "), self.approved.len() - 5),
        };
        Some(if rest == 0 {
            format!(
                "Approved {} assets: {first} and {}.",
                self.approved.len(),
                self.approved.last().expect("more than one")
            )
        } else {
            format!(
                "Approved {} assets: {first} and {rest} more.",
                self.approved.len()
            )
        })
    }
}

/// True when `name` names a person who can approve: not empty, not the studio's stand-in for a
/// person with no name, and not a harness.
pub fn is_person(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && !name.eq_ignore_ascii_case("studio")
        && !HARNESSES.iter().any(|h| h.id.eq_ignore_ascii_case(name))
}

/// True when `game` names one game: a single plain folder name under `engine/games/`, never
/// empty, `.`, `..`, an absolute path or anything with a separator (AGENT-19). A task's game is
/// free text from whoever made the task, and it becomes part of the path approvals write under.
pub fn is_game_name(game: &str) -> bool {
    let game = game.trim();
    let mut parts = Path::new(game).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(_)), None)
    ) && !game.contains(['/', '\\', ':'])
}

/// The content folders, relative to the project root, that a task's assets can be in: the
/// task's game's `content/`, or every game's and the engine's when it names no game. A game that
/// is not a plain folder name ([`is_game_name`]) has none, and a folder whose real path is not
/// under its root (`engine/games/` for a game, `engine/` for the engine's) is left out.
pub fn content_folders(project: &Path, game: &str) -> Vec<String> {
    let mut folders = Vec::new();
    if !game.trim().is_empty() {
        if !is_game_name(game) {
            return folders;
        }
        folders.push(format!("engine/games/{}/content", game.trim()));
    } else {
        if let Ok(entries) = std::fs::read_dir(project.join("engine/games")) {
            let mut games: Vec<String> = entries
                .filter_map(Result::ok)
                .filter(|e| e.path().join("content").is_dir())
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|g| is_game_name(g))
                .collect();
            games.sort();
            folders.extend(
                games
                    .into_iter()
                    .map(|g| format!("engine/games/{g}/content")),
            );
        }
        folders.push("engine/content".into());
    }
    folders
        .into_iter()
        .filter(|folder| project.join(folder).is_dir())
        .filter(|folder| {
            let root = if folder.starts_with("engine/games/") {
                "engine/games"
            } else {
                "engine"
            };
            match (
                project.join(folder).canonicalize(),
                project.join(root).canonicalize(),
            ) {
                (Ok(real), Ok(root)) => real.starts_with(root),
                _ => false,
            }
        })
        .collect()
}

/// The task number a reference names: `T-12`, `task-12`, `#12` or `12`. Generated assets and
/// golden proposals name the task that reviews them this way.
pub fn task_ref(reference: &str) -> Option<u64> {
    let reference = reference.trim();
    let digits = reference
        .strip_prefix("T-")
        .or_else(|| reference.strip_prefix("t-"))
        .or_else(|| reference.strip_prefix("task-"))
        .or_else(|| reference.strip_prefix('#'))
        .unwrap_or(reference);
    digits.parse::<u64>().ok()
}

/// True when a generated entry's task names task `id`.
pub(crate) fn names_task(task: &str, id: u64) -> bool {
    task_ref(task) == Some(id)
}

/// `*` matches within one folder, `**` across folders. A pattern with no wildcard matches the
/// path itself and everything under it.
pub(crate) fn glob(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim().trim_start_matches("./");
    if !pattern.contains('*') {
        let pattern = pattern.trim_end_matches('/');
        return !pattern.is_empty()
            && (path == pattern || path.starts_with(&format!("{pattern}/")));
    }
    fn walk(pattern: &[u8], path: &[u8]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some((b'*', rest)) if rest.first() == Some(&b'*') => {
                let rest = rest[1..].strip_prefix(b"/").unwrap_or(&rest[1..]);
                (0..=path.len()).any(|skip| walk(rest, &path[skip..]))
            }
            Some((b'*', rest)) => (0..=path.len())
                .take_while(|&skip| !path[..skip].contains(&b'/'))
                .any(|skip| walk(rest, &path[skip..])),
            Some((first, rest)) => path.first() == Some(first) && walk(rest, &path[1..]),
        }
    }
    walk(pattern.as_bytes(), path.as_bytes())
}

/// One source of the batch: its database, id, current bytes and project-relative path.
struct Pending {
    folder: usize,
    id: euc_asset_db::AssetId,
    produced: ContentHash,
    path: String,
}

/// The sources `task`'s batch holds, project-relative, without approving them.
pub fn task_assets(project: &Path, task: &Task) -> Result<Vec<String>, String> {
    let folders = content_folders(project, &task.meta.game);
    let (_, pending) = collect(project, task, &folders)?;
    Ok(pending.into_iter().map(|p| p.path).collect())
}

fn collect(
    project: &Path,
    task: &Task,
    folders: &[String],
) -> Result<(Vec<AssetDb>, Vec<Pending>), String> {
    let mut dbs = Vec::new();
    let mut pending = Vec::new();
    for (index, folder) in folders.iter().enumerate() {
        let root: PathBuf = project.join(folder);
        let mut db = AssetDb::open(&root, DbSettings::default())
            .map_err(|err| format!("{folder}: {err}"))?;
        // Each source's current bytes; files unchanged since the last look are not read again
        // (ADB-06), so a batch of thousands is cheap to collect twice.
        db.refresh_source_hashes();
        let mut found: Vec<Pending> = Vec::new();
        for record in db.records().filter(|r| r.parent.is_none()) {
            let Some(rel) = &record.source_path else {
                continue;
            };
            let Some(produced) = record.source_hash else {
                continue;
            };
            let Some(entry) = record.provenance.for_hash(produced) else {
                continue;
            };
            if entry.approved_by.is_some() {
                continue;
            }
            let named = match &entry.origin {
                Origin::Generated { task: Some(t), .. } => names_task(t, task.id),
                Origin::Generated { .. } | Origin::ThirdParty { .. } => false,
                _ => continue,
            };
            let path = format!("{folder}/{rel}");
            let decision = task.decision(&path);
            if decision.is_some_and(|d| !d.accepted) {
                continue;
            }
            let listed = decision.is_some_and(|d| d.accepted)
                || task
                    .meta
                    .write_set
                    .iter()
                    .any(|pattern| glob(pattern, &path));
            if named || listed {
                found.push(Pending {
                    folder: index,
                    id: record.id,
                    produced,
                    path,
                });
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        pending.extend(found);
        dbs.push(db);
    }
    Ok((dbs, pending))
}

/// Approves `task`'s batch as `approver`. Refuses, approving nothing, when the batch is not
/// empty and `approver` is not a person, or when the asset database refuses an approval.
pub fn approve_task_assets(
    project: &Path,
    task: &Task,
    approver: &str,
) -> Result<AssetApproval, String> {
    let folders = content_folders(project, &task.meta.game);
    let (mut dbs, pending) = collect(project, task, &folders)?;
    if pending.is_empty() {
        return Ok(AssetApproval::default());
    }
    if !is_person(approver) {
        return Err(format!(
            "task {} approves {} assets, and an approval records a person: add your name in Settings first",
            task.id,
            pending.len()
        ));
    }
    let user = UserId::new(approver.trim());
    for (index, db) in dbs.iter_mut().enumerate() {
        let mine: Vec<&Pending> = pending.iter().filter(|p| p.folder == index).collect();
        if mine.is_empty() {
            continue;
        }
        let mut txn = db.write();
        for p in &mine {
            txn.approve(p.id, p.produced, user.clone());
        }
        txn.commit()
            .map_err(|err| format!("{}: {err}", folders[index]))?;
    }
    Ok(AssetApproval {
        approved: pending.into_iter().map(|p| p.path).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_names_globs_and_people() {
        assert!(names_task("T-12", 12));
        assert!(names_task("task-12", 12));
        assert!(names_task("#12", 12));
        assert!(names_task("12", 12));
        assert!(!names_task("T-120", 12));
        assert!(!names_task("crane", 12));
        assert_eq!(task_ref(" T-201 "), Some(201));
        assert_eq!(task_ref("T-"), None);
        let path = "engine/games/rooftop-run/content/meshes/hero/hero.glb";
        assert!(glob("engine/games/rooftop-run/content/meshes/**", path));
        assert!(glob("engine/games/rooftop-run/content/meshes/hero", path));
        assert!(glob("engine/games/*/content/meshes/hero/*.glb", path));
        assert!(!glob("engine/games/*/content/*.glb", path));
        assert!(!glob("", path));
        assert!(is_person("Ollie"));
        assert!(!is_person("studio"));
        assert!(!is_person(" "));
        assert!(!is_person("claude-code"));
        let one = AssetApproval {
            approved: vec!["a.png".into()],
        };
        assert_eq!(one.note().unwrap(), "Approved the asset a.png.");
        let two = AssetApproval {
            approved: vec!["a.png".into(), "b.png".into()],
        };
        assert_eq!(two.note().unwrap(), "Approved 2 assets: a.png and b.png.");
        let many = AssetApproval {
            approved: (0..7).map(|i| format!("{i}.png")).collect(),
        };
        assert_eq!(
            many.note().unwrap(),
            "Approved 7 assets: 0.png, 1.png, 2.png, 3.png, 4.png and 2 more."
        );
        assert!(AssetApproval::default().note().is_none());
    }

    use crate::tasks::{FileDecision, TaskChange, TaskKind, TaskMeta, TaskState, TaskStore};
    use euc_asset_db::{types, ImporterMeta, NewAsset, ProvenanceEntry};

    fn entry(bytes: &[u8], origin: Origin) -> ProvenanceEntry {
        ProvenanceEntry::new(ContentHash::of(bytes), origin, "CC0-1.0")
    }

    fn third_party() -> Origin {
        Origin::ThirdParty {
            source_url: "https://kenney.nl/assets/furniture-kit".into(),
            vendor: Some("kenney.nl".into()),
        }
    }

    #[test]
    fn marking_a_task_done_approves_its_batch_under_the_persons_name() {
        let project =
            std::env::temp_dir().join(format!("euc_agents_approve_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&project);
        let content = project.join("engine/games/demo/content");
        let files: [(&str, &[u8]); 4] = [
            ("props/chair.glb", b"chair"),
            ("props/stool.glb", b"stool"),
            ("art/crane.png", b"crane"),
            ("art/other.png", b"other"),
        ];
        for (rel, bytes) in files {
            let path = content.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let store = TaskStore::for_project(&project);
        let task = store
            .create_with(
                "Bring in the deck props",
                "",
                TaskKind::Content,
                "claude-code",
                TaskMeta {
                    game: "demo".into(),
                    write_set: vec!["engine/games/demo/content/props/**".into()],
                    ..TaskMeta::default()
                },
            )
            .unwrap();
        let generated = |task: &str| Origin::Generated {
            model: "image-gen".into(),
            model_version: "1".into(),
            prompt_hash: ContentHash::of(b"a crane"),
            backend: "claude-code".into(),
            task: Some(task.into()),
            run: None,
        };
        let mut db = AssetDb::open(&content, DbSettings::default()).unwrap();
        let mut txn = db.write();
        for (rel, origin, bytes) in [
            ("props/chair.glb", third_party(), b"chair".as_slice()),
            ("props/stool.glb", third_party(), b"stool".as_slice()),
            (
                "art/crane.png",
                generated(&format!("T-{}", task.id)),
                b"crane".as_slice(),
            ),
            ("art/other.png", generated("T-999"), b"other".as_slice()),
        ] {
            txn.create(NewAsset {
                path: rel.into(),
                type_id: types::SCENE.into(),
                importer: ImporterMeta::default(),
                provenance: vec![entry(bytes, origin)],
                ..NewAsset::default()
            });
        }
        txn.commit().unwrap();

        // The person turned down the stool, so it stays out of the batch.
        let reject = TaskChange {
            state: Some(TaskState::Review),
            decisions: vec![FileDecision {
                path: "engine/games/demo/content/props/stool.glb".into(),
                accepted: false,
                ..FileDecision::default()
            }],
            ..TaskChange::default()
        };
        store.apply(task.id, "Ollie", reject).unwrap();
        let reviewed = store.get(task.id).unwrap().unwrap();
        assert_eq!(
            task_assets(&project, &reviewed).unwrap(),
            [
                "engine/games/demo/content/art/crane.png",
                "engine/games/demo/content/props/chair.glb"
            ]
        );

        let done = || TaskChange {
            state: Some(TaskState::Done),
            note: Some("Approved in the studio.".into()),
            ..TaskChange::default()
        };
        // The studio with no name cannot approve, and the task stays in review.
        let refused = store.apply(task.id, "studio", done()).unwrap_err();
        assert!(refused.to_string().contains("add your name"), "{refused}");
        assert_eq!(
            store.get(task.id).unwrap().unwrap().state,
            TaskState::Review
        );

        let approved = store.apply(task.id, "Ollie", done()).unwrap().unwrap();
        assert_eq!(approved.state, TaskState::Done);
        let note = &approved.notes.last().unwrap().text;
        assert!(
            note.starts_with("Approved in the studio.\nApproved 2 assets"),
            "{note}"
        );
        let db = AssetDb::open(&content, DbSettings::default()).unwrap();
        let approver = |rel: &str| {
            db.get(db.by_path(rel).unwrap()).unwrap().provenance.entries[0]
                .approved_by
                .clone()
                .map(|u| u.as_str().to_string())
        };
        assert_eq!(approver("props/chair.glb").as_deref(), Some("Ollie"));
        assert_eq!(approver("art/crane.png").as_deref(), Some("Ollie"));
        assert_eq!(approver("props/stool.glb"), None);
        assert_eq!(approver("art/other.png"), None);

        // A task with nothing to approve is done as before, whoever marks it.
        let plain = store
            .create("Write the notes", "", TaskKind::Doc, "studio")
            .unwrap();
        let plain = store.apply(plain.id, "studio", done()).unwrap().unwrap();
        assert_eq!(plain.state, TaskState::Done);
        let _ = std::fs::remove_dir_all(&project);
    }

    /// A project with one unapproved third-party asset at `outside/content/x.glb`, beside
    /// `engine/games/` rather than under it, and a task whose write set covers everything.
    fn outside_asset(name: &str) -> (std::path::PathBuf, TaskStore, Task) {
        let project =
            std::env::temp_dir().join(format!("euc_agents_game_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&project);
        let outside = project.join("outside/content");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(project.join("engine/games/demo/content")).unwrap();
        std::fs::write(outside.join("x.glb"), b"x").unwrap();
        let mut db = AssetDb::open(&outside, DbSettings::default()).unwrap();
        let mut txn = db.write();
        txn.create(NewAsset {
            path: "x.glb".into(),
            type_id: types::SCENE.into(),
            importer: ImporterMeta::default(),
            provenance: vec![entry(b"x", third_party())],
            ..NewAsset::default()
        });
        txn.commit().unwrap();
        let store = TaskStore::for_project(&project);
        let mut task = store
            .create("Bring in props", "", TaskKind::Content, "claude-code")
            .unwrap();
        task.meta.write_set = vec!["**".into()];
        (project, store, task)
    }

    fn approved_outside(project: &Path) -> bool {
        let db = AssetDb::open(&project.join("outside/content"), DbSettings::default()).unwrap();
        db.get(db.by_path("x.glb").unwrap())
            .unwrap()
            .provenance
            .entries[0]
            .approved_by
            .is_some()
    }

    /// AGENT-19: a task's game is one folder name, so an approval never reaches a path outside
    /// `engine/games/`, whatever the game says.
    #[test]
    fn an_approval_never_leaves_engine_games() {
        let (project, _store, mut task) = outside_asset("escape");
        for game in [
            "../../outside",
            "demo/../../../outside",
            "demo\\..\\..\\..\\outside",
            &project.join("outside").display().to_string(),
        ] {
            task.meta.game = game.into();
            assert!(
                content_folders(&project, game).is_empty(),
                "{game:?} has no content folders"
            );
            let done = approve_task_assets(&project, &task, "Ollie").unwrap();
            assert!(done.approved.is_empty(), "{game:?} approved {done:?}");
            assert!(!approved_outside(&project), "{game:?}");
        }
        let _ = std::fs::remove_dir_all(&project);
    }

    /// AGENT-19: a game folder that is a link out of `engine/games/` is not a content folder.
    #[cfg(unix)]
    #[test]
    fn a_game_linked_out_of_engine_games_is_not_approved() {
        let (project, _store, mut task) = outside_asset("link");
        std::os::unix::fs::symlink(project.join("outside"), project.join("engine/games/linked"))
            .unwrap();
        for game in ["linked", ""] {
            task.meta.game = game.into();
            let done = approve_task_assets(&project, &task, "Ollie").unwrap();
            assert!(done.approved.is_empty(), "{game:?} approved {done:?}");
        }
        assert!(!approved_outside(&project));
        let _ = std::fs::remove_dir_all(&project);
    }

    /// AGENT-19: a task cannot be made or changed to hold a game that is not one folder name.
    #[test]
    fn a_task_game_must_be_one_folder_name() {
        let (project, store, task) = outside_asset("create");
        for game in ["..", ".", "a/b", "a\\b", "/etc", "../outside", "C:"] {
            let made = store.create_with(
                "Bring in props",
                "",
                TaskKind::Content,
                "claude-code",
                TaskMeta {
                    game: game.into(),
                    ..TaskMeta::default()
                },
            );
            assert_eq!(
                made.map(|t| t.meta.game).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput,
                "{game:?}"
            );
            let mut fields = serde_json::Map::new();
            fields.insert("game".into(), game.into());
            let changed = store.apply(
                task.id,
                "Ollie",
                TaskChange {
                    meta: Some(fields),
                    ..TaskChange::default()
                },
            );
            assert_eq!(
                changed.map(|t| t.map(|t| t.meta.game)).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput,
                "{game:?}"
            );
        }
        for game in ["demo", " demo ", "first-game", ""] {
            let made = store
                .create_with(
                    "Bring in props",
                    "",
                    TaskKind::Content,
                    "claude-code",
                    TaskMeta {
                        game: game.into(),
                        ..TaskMeta::default()
                    },
                )
                .unwrap();
            assert_eq!(made.meta.game, game);
        }
        assert_eq!(
            content_folders(&project, "demo"),
            ["engine/games/demo/content"]
        );
        let _ = std::fs::remove_dir_all(&project);
    }
}
