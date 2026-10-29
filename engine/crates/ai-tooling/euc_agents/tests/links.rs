//! Review links (AGENT-06): a task lists the assets it reviews and what other crates link to it.

use euc_agents::{
    task_links, FileDecision, LinkKind, LinkSource, LinkState, TaskChange, TaskKind, TaskLink,
    TaskMeta, TaskState, TaskStore,
};
use euc_asset_db::{
    types, AssetDb, ContentHash, DbSettings, ImporterMeta, NewAsset, Origin, ProvenanceEntry,
};

fn project(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_agents_links_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn generated(task: &str) -> Origin {
    Origin::Generated {
        model: "image-gen".into(),
        model_version: "1".into(),
        prompt_hash: ContentHash::of(b"prompt"),
        backend: "claude-code".into(),
        task: Some(task.into()),
        run: None,
    }
}

/// A source that links one proposal to task 1 and nothing else.
struct Proposals;

impl LinkSource for Proposals {
    fn links(&self, task: u64) -> Result<Vec<TaskLink>, String> {
        Ok(if task == 1 {
            vec![TaskLink {
                kind: LinkKind::GoldenProposal,
                id: "P-1".into(),
                summary: "fixtures.box".into(),
                state: LinkState::Pending,
            }]
        } else {
            Vec::new()
        })
    }
}

#[test]
fn asset_review_links_to_task() {
    let project = project("assets");
    let content = project.join("engine/games/demo/content");
    let files: [(&str, &[u8], Origin); 5] = [
        ("art/crane.png", b"crane", generated("T-1")),
        ("art/stork.png", b"stork", generated("#1")),
        (
            "art/agent.png",
            b"agent",
            Origin::Agent {
                role: "dresser".into(),
                run: "task-1".into(),
                task: Some("task-1".into()),
            },
        ),
        ("art/other.png", b"other", generated("T-2")),
        (
            "props/chair.glb",
            b"chair",
            Origin::ThirdParty {
                source_url: "https://example.org/chair".into(),
                vendor: None,
            },
        ),
    ];
    for (rel, bytes, _) in &files {
        let path = content.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let store = TaskStore::for_project(&project);
    let task = store
        .create_with(
            "Bring in the birds",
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
    assert_eq!(task.id, 1);
    let mut db = AssetDb::open(&content, DbSettings::default()).unwrap();
    let mut txn = db.write();
    for (rel, bytes, origin) in files {
        txn.create(NewAsset {
            path: rel.into(),
            type_id: types::SCENE.into(),
            importer: ImporterMeta::default(),
            provenance: vec![ProvenanceEntry::new(
                ContentHash::of(bytes),
                origin,
                "CC0-1.0",
            )],
            ..NewAsset::default()
        });
    }
    txn.commit().unwrap();
    drop(db);

    // The person turns the stork down on the task.
    store
        .apply(
            task.id,
            "Ollie",
            TaskChange {
                state: Some(TaskState::Review),
                decisions: vec![FileDecision {
                    path: "engine/games/demo/content/art/stork.png".into(),
                    accepted: false,
                    by: "Ollie".into(),
                    note: "wrong bird".into(),
                    ..FileDecision::default()
                }],
                ..TaskChange::default()
            },
        )
        .unwrap();
    let task = store.get(task.id).unwrap().unwrap();
    let links = task_links(&project, &task, &[]).unwrap();
    let assets: Vec<(&str, &LinkState)> = links
        .of_kind(LinkKind::Asset)
        .map(|l| (l.id.as_str(), &l.state))
        .collect();
    assert_eq!(
        assets,
        [
            (
                "engine/games/demo/content/art/agent.png",
                &LinkState::Pending
            ),
            (
                "engine/games/demo/content/art/crane.png",
                &LinkState::Pending
            ),
            (
                "engine/games/demo/content/art/stork.png",
                &LinkState::Rejected {
                    by: "Ollie".into(),
                    reason: "wrong bird".into()
                }
            ),
            // Third-party, in the write set.
            (
                "engine/games/demo/content/props/chair.glb",
                &LinkState::Pending
            ),
        ]
    );
    // Another task's asset is not listed.
    assert!(!links.items.iter().any(|l| l.id.ends_with("other.png")));

    // Marking the task done approves the batch; the links then say who approved each, and the
    // links themselves approved nothing before that.
    let done = store
        .apply(
            task.id,
            "Ollie",
            TaskChange {
                state: Some(TaskState::Done),
                ..TaskChange::default()
            },
        )
        .unwrap()
        .unwrap();
    let links = task_links(&project, &done, &[]).unwrap();
    let approved = |id: &str| {
        links
            .items
            .iter()
            .find(|l| l.id.ends_with(id))
            .map(|l| l.state.clone())
    };
    let ollie = Some(LinkState::Approved { by: "Ollie".into() });
    assert_eq!(approved("crane.png"), ollie);
    assert!(matches!(
        approved("stork.png"),
        Some(LinkState::Rejected { .. })
    ));
    assert_eq!(approved("chair.glb"), ollie);
    // Agent-made sources are not part of the batch a done task approves: still pending.
    assert_eq!(approved("agent.png"), Some(LinkState::Pending));
    assert_eq!(links.pending().count(), 1, "{:?}", links.items);
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn task_lists_linked_items() {
    let project = project("sources");
    std::fs::create_dir_all(&project).unwrap();
    let store = TaskStore::for_project(&project);
    let task = store
        .create("Approve the box golden", "", TaskKind::Test, "claude-code")
        .unwrap();
    let links = task_links(&project, &task, &[&Proposals]).unwrap();
    assert_eq!(links.task, task.id);
    assert_eq!(links.items.len(), 1);
    assert_eq!(links.items[0].kind, LinkKind::GoldenProposal);
    assert_eq!(links.pending().count(), 1);
    let other = store
        .create("Something else", "", TaskKind::Test, "claude-code")
        .unwrap();
    assert!(task_links(&project, &other, &[&Proposals])
        .unwrap()
        .items
        .is_empty());
    let _ = std::fs::remove_dir_all(&project);
}
