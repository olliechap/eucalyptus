//! Goldens in the studio: the goldens the verification gates compare against and the
//! proposals that would change them, read through `euc_verify`'s store from `goldens/` and
//! `verify/golden-proposals/`.
//!
//! A proposal names the task a person reviews it on. The task board is the one approval
//! record (VER-D3): a proposal is approved only once a person has marked its task done, and
//! only by a person. [`Board`] gives the store that record from `euc_agents`' task files, and
//! [`approve`] and [`reject`] are what the Goldens page's buttons do.

use std::path::Path;

use euc_agents::{is_person, task_ref, TaskStore};
use euc_verify::golden::NoTasksDone;
use euc_verify::{
    FsGoldenStore, GoldenEntry, GoldenStore, Principal, Proposal, TaskBoard, VerifySettings,
};

/// The task board as the golden store reads it: who marked a task done, when a person did.
pub struct Board(TaskStore);

impl Board {
    pub fn for_project(root: &Path) -> Self {
        Self(TaskStore::for_project(root))
    }
}

impl TaskBoard for Board {
    fn done_by(&self, task: &str) -> Option<String> {
        self.0.done_by(task)
    }
}

/// The project's golden store, approving against its task board, with its image thresholds.
pub fn store(root: &Path) -> FsGoldenStore {
    FsGoldenStore::new(root, Board::for_project(root)).with_settings(VerifySettings::load(root))
}

/// Every approved golden and every proposal, as the studio last read them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Goldens {
    /// Oldest first.
    pub proposals: Vec<Proposal>,
    /// By key.
    pub approved: Vec<GoldenEntry>,
    /// Why the folders did not read, when they did not.
    pub error: Option<String>,
}

impl Goldens {
    /// Reads both folders. Runs on a background thread.
    pub fn scan(root: &Path) -> Self {
        let store = FsGoldenStore::new(root, NoTasksDone);
        let mut out = Self::default();
        match store.proposals() {
            Ok(proposals) => out.proposals = proposals,
            Err(err) => out.error = Some(err.to_string()),
        }
        match store.entries() {
            Ok(approved) => out.approved = approved,
            Err(err) => out.error = Some(err.to_string()),
        }
        out
    }

    /// Proposals waiting for a person.
    pub fn pending(&self) -> usize {
        self.proposals.iter().filter(|p| p.is_pending()).count()
    }

    /// The proposals on task `id`, oldest first.
    pub fn of_task(&self, id: u64) -> impl Iterator<Item = &Proposal> {
        self.proposals
            .iter()
            .filter(move |p| task_ref(&p.task) == Some(id))
    }
}

/// Approves the proposals `ids` as `person`, through the store: each becomes the golden for its
/// key, with an approval record naming the person, the time, its task and the approvals it
/// replaced. Refused, writing nothing more, at the first proposal whose task no person has
/// marked done. Returns how many it approved.
pub fn approve(root: &Path, ids: &[String], person: &str) -> Result<usize, String> {
    let person = person.trim();
    if !is_person(person) {
        return Err(
            "approving a golden records who did it: add your name in Settings first".into(),
        );
    }
    let store = store(root);
    let by = Principal::Human(person.to_string());
    for (done, id) in ids.iter().enumerate() {
        if let Err(err) = store.approve(id, &by) {
            return Err(match done {
                0 => err.to_string(),
                n => format!("approved {n}, then stopped: {err}"),
            });
        }
    }
    Ok(ids.len())
}

/// Closes the proposal `id` as `person` without changing its golden. It leaves the queue, and
/// its file keeps the reason.
pub fn reject(root: &Path, id: &str, person: &str, reason: &str) -> Result<(), String> {
    let person = if person.trim().is_empty() {
        "studio"
    } else {
        person.trim()
    };
    let reason = if reason.trim().is_empty() {
        "Rejected in the studio."
    } else {
        reason.trim()
    };
    store(root)
        .reject(id, &Principal::Human(person.to_string()), reason)
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agents::{TaskChange, TaskKind, TaskState};
    use euc_verify::{Artefact, Comparator, GoldenKey, Image};

    fn key(variant: &str) -> GoldenKey {
        GoldenKey::new(
            "fixture.tier1",
            variant,
            "linux",
            Some("lavapipe"),
            "debug-8x8",
        )
    }

    #[test]
    fn a_person_approves_goldens_only_after_marking_their_task_done() {
        let root = std::env::temp_dir().join(format!("euc_editor_goldens_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let tasks = TaskStore::for_project(&root);
        let task = tasks
            .create(
                "Approve the first goldens",
                "",
                TaskKind::Test,
                "claude-code",
            )
            .unwrap();
        let reference = format!("T-{}", task.id);
        let agent = Principal::Agent("claude-code".into());
        let image = |shade: u8| Artefact::Image(Image::filled(8, 8, [shade, shade, shade, 255]));
        let proposals = store(&root);
        let first = proposals
            .propose(&key("a"), &image(40), &agent, &reference)
            .unwrap();
        let second = proposals
            .propose(&key("b"), &image(200), &agent, &reference)
            .unwrap();
        let scan = Goldens::scan(&root);
        assert_eq!(scan.pending(), 2);
        assert_eq!(scan.of_task(task.id).count(), 2);
        assert!(scan.approved.is_empty());

        // Nobody has marked the task done: refused, and nothing changes.
        let ids = [first.clone(), second.clone()];
        let refused = approve(&root, &ids, "Ollie").unwrap_err();
        assert!(refused.contains("not done"), "{refused}");
        assert_eq!(Goldens::scan(&root).pending(), 2);
        // The studio with no name, or an agent's name, never approves.
        assert!(approve(&root, &ids, "studio").is_err());
        assert!(approve(&root, &ids, "claude-code").is_err());
        let done = |author: &str| {
            let change = TaskChange {
                state: Some(TaskState::Done),
                ..TaskChange::default()
            };
            tasks.apply(task.id, author, change).unwrap().unwrap();
        };
        done("studio");
        assert!(
            approve(&root, &ids, "Ollie").is_err(),
            "done with no name is not a person's record"
        );

        tasks
            .apply(
                task.id,
                "Ollie",
                TaskChange {
                    state: Some(TaskState::Review),
                    ..TaskChange::default()
                },
            )
            .unwrap();
        done("Ollie");
        reject(&root, &second, "Ollie", "Too dark").unwrap();
        assert_eq!(approve(&root, &ids[..1], "Ollie"), Ok(1));
        assert!(
            approve(&root, &ids[1..], "Ollie").is_err(),
            "a rejected one stays out"
        );

        let scan = Goldens::scan(&root);
        assert_eq!(scan.pending(), 0);
        assert_eq!(scan.approved.len(), 1);
        let entry = &scan.approved[0];
        assert_eq!(entry.approved_by, "Ollie");
        assert_eq!(entry.task, reference);
        assert_eq!(entry.proposal, first);
        let compared = store(&root)
            .compare(
                &key("a"),
                &image(40),
                &Comparator::image(&VerifySettings::default(), Vec::new()),
            )
            .unwrap();
        assert!(compared.passed, "{}", compared.detail);
        let _ = std::fs::remove_dir_all(&root);
    }
}
