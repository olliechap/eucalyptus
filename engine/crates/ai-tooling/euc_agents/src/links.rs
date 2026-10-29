//! Review links (AGENT-06): everything waiting on a task's review, in one list for the studio's
//! task page and `tasks_get`.
//!
//! Items carry the task they are reviewed under: a generated or agent-made asset names it in
//! its provenance (`T-12`), a verification golden proposal in its `task`. [`task_links`] lists
//! a task's [`TaskLinks`]: its assets from the content folders' asset databases, and whatever
//! each [`LinkSource`] reports. A source is how a crate this one does not depend on adds its
//! items: `euc_verify` implements it for its golden store, as `euc_verify` depends on this crate
//! and not the other way round. `euc_engine_mcp`'s `tasks_get` lists them, with `FsGoldenStore`
//! as a source.
//!
//! A link never approves anything. Marking the task done stays the one approval record: it
//! approves the task's asset batch ([`crate::approve_task_assets`]) and is what a golden
//! proposal waits for before a person may approve it.

use std::path::Path;

use euc_asset_db::{AssetDb, ContentHash, DbSettings, Origin};

use crate::approval::{content_folders, glob, names_task};
use crate::tasks::Task;

/// What kind of item a link is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LinkKind {
    /// An asset source under a content folder, by project-relative path.
    Asset,
    /// A verification golden proposal, by proposal id.
    GoldenProposal,
}

impl LinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::GoldenProposal => "golden_proposal",
        }
    }
}

/// Where a linked item's review stands.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkState {
    Pending,
    Approved { by: String },
    Rejected { by: String, reason: String },
}

/// One item reviewed under a task.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TaskLink {
    pub kind: LinkKind,
    /// The asset's project-relative path or the proposal's id.
    pub id: String,
    /// One line for the task page: the golden key, or what made the asset.
    pub summary: String,
    pub state: LinkState,
}

/// Items another crate links to tasks. `links` returns those that name task `task`.
pub trait LinkSource {
    fn links(&self, task: u64) -> Result<Vec<TaskLink>, String>;
}

/// A task's linked items, sorted by kind and id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskLinks {
    pub task: u64,
    pub items: Vec<TaskLink>,
}

impl TaskLinks {
    /// The items still waiting on a person.
    pub fn pending(&self) -> impl Iterator<Item = &TaskLink> {
        self.items.iter().filter(|l| l.state == LinkState::Pending)
    }

    pub fn of_kind(&self, kind: LinkKind) -> impl Iterator<Item = &TaskLink> {
        self.items.iter().filter(move |l| l.kind == kind)
    }
}

/// Every item linked to `task`: its assets, then what each source reports.
pub fn task_links(
    project: &Path,
    task: &Task,
    sources: &[&dyn LinkSource],
) -> Result<TaskLinks, String> {
    let mut items = asset_links(project, task)?;
    for source in sources {
        items.extend(source.links(task.id)?);
    }
    items.sort();
    items.dedup_by(|a, b| a.kind == b.kind && a.id == b.id);
    Ok(TaskLinks {
        task: task.id,
        items,
    })
}

/// The task's assets: every source whose provenance names the task (in a `Generated` or
/// `Agent` entry), and every generated or third-party source the task lists by its write set
/// or an accepted file decision (its batch, [`crate::approve_task_assets`]). Its state is that
/// entry's: approved by a person, or pending; a file the person turned down on the task is
/// rejected.
pub fn asset_links(project: &Path, task: &Task) -> Result<Vec<TaskLink>, String> {
    let mut found = Vec::new();
    for folder in content_folders(project, &task.meta.game) {
        let root = project.join(&folder);
        let db = AssetDb::open_read_only(&root, DbSettings::default())
            .map_err(|err| format!("{folder}: {err}"))?;
        for record in db.records().filter(|r| r.parent.is_none()) {
            let Some(rel) = &record.source_path else {
                continue;
            };
            let path = format!("{folder}/{rel}");
            let named = record.provenance.entries.iter().rev().find(|entry| {
                matches!(
                    &entry.origin,
                    Origin::Generated { task: Some(t), .. } | Origin::Agent { task: Some(t), .. }
                        if names_task(t, task.id)
                )
            });
            let listed = || {
                let decision = task.decision(&path);
                decision.is_some_and(|d| d.accepted)
                    || (decision.is_none() && task.meta.write_set.iter().any(|p| glob(p, &path)))
            };
            let batch = || {
                let bytes = std::fs::read(root.join(rel)).ok()?;
                record
                    .provenance
                    .for_hash(ContentHash::of(&bytes))
                    .filter(|e| {
                        matches!(
                            e.origin,
                            Origin::Generated { .. } | Origin::ThirdParty { .. }
                        )
                    })
            };
            let Some(entry) = named.or_else(|| listed().then(batch).flatten()) else {
                if task.decision(&path).is_some_and(|d| !d.accepted) && batch().is_some() {
                    found.push(rejected(task, path, String::new()));
                }
                continue;
            };
            let summary = match &entry.origin {
                Origin::Generated { model, backend, .. } => {
                    format!("generated by {model} through {backend}")
                }
                Origin::Agent { role, .. } => format!("made by the {role} agent"),
                Origin::ThirdParty { source_url, .. } => format!("third party, from {source_url}"),
                _ => String::new(),
            };
            if task.decision(&path).is_some_and(|d| !d.accepted) {
                found.push(rejected(task, path, summary));
                continue;
            }
            let state = match &entry.approved_by {
                Some(user) => LinkState::Approved {
                    by: user.as_str().to_string(),
                },
                None => LinkState::Pending,
            };
            found.push(TaskLink {
                kind: LinkKind::Asset,
                id: path,
                summary,
                state,
            });
        }
    }
    found.sort();
    Ok(found)
}

/// A file the person turned down on `task`.
fn rejected(task: &Task, path: String, summary: String) -> TaskLink {
    let decision = task.decision(&path);
    TaskLink {
        kind: LinkKind::Asset,
        state: LinkState::Rejected {
            by: decision.map(|d| d.by.clone()).unwrap_or_default(),
            reason: decision.map(|d| d.note.clone()).unwrap_or_default(),
        },
        id: path,
        summary,
    }
}
