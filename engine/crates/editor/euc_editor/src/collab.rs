//! Version-control work the studio does for a person: staging, locks, sync, push, branches,
//! checks and commits, through `euc_collab`. Each runs on its own thread, one at a time, and only
//! when the person presses a button; the result comes back as a toast. Sync, push and LFS locks
//! are the only calls that reach the network.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Duration;

use euc_agents::{Task, TaskState};
use euc_collab::trailers::{run_ref, task_ref};
use euc_collab::{
    standard_checks, validate, Changelist, ChangelistId, ChangelistStore, CheckContext,
    CollabPolicy, LockInfo, LockOutcome, Participant, Provenance, ReviewState, Severity, SyncScope,
    Validation, ValidationState, VcsProvider, VcsRevision,
};

use euc_collab_vcs::GitBackend;

use crate::studio::Studio;

/// Something a person asked version control to do.
#[derive(Clone, Debug)]
pub enum Job {
    Stage(Vec<PathBuf>),
    Unstage(Vec<PathBuf>),
    Lock(PathBuf),
    Unlock(PathBuf),
    /// Asks the LFS server for everyone's locks.
    RefreshLocks,
    /// Fetches and brings the branch up to date.
    Sync,
    Push(String),
    Switch(String),
    NewBranch(String),
    /// Runs the pre-submit checks without committing.
    Check(Changelist),
    /// Checks, commits, and pushes when `push` is set. `stored` deletes the changelist file
    /// once its files are committed.
    Submit {
        cl: Changelist,
        push: bool,
        stored: bool,
    },
}

impl Job {
    /// What the studio says while it runs: "Syncing", "Locking rock.mtex".
    pub fn label(&self) -> String {
        let name = |path: &PathBuf| {
            path.file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
        };
        let count = |paths: &[PathBuf]| match paths {
            [one] => name(one),
            many => format!("{} files", many.len()),
        };
        match self {
            Job::Stage(paths) => format!("Staging {}", count(paths)),
            Job::Unstage(paths) => format!("Unstaging {}", count(paths)),
            Job::Lock(path) => format!("Locking {}", name(path)),
            Job::Unlock(path) => format!("Unlocking {}", name(path)),
            Job::RefreshLocks => "Asking the server for locks".into(),
            Job::Sync => "Syncing".into(),
            Job::Push(branch) => format!("Pushing {branch}"),
            Job::Switch(branch) => format!("Switching to {branch}"),
            Job::NewBranch(branch) => format!("Making {branch}"),
            Job::Check(_) => "Checking the changelist".into(),
            Job::Submit { push: true, .. } => "Committing and pushing".into(),
            Job::Submit { .. } => "Committing".into(),
        }
    }
}

/// How a job ended.
pub enum Done {
    Said(String),
    /// The checks ran; with errors the commit did not happen.
    Checked(Validation, Option<String>),
}

pub struct Running {
    pub label: String,
    receiver: Receiver<Result<Done, String>>,
}

/// The job running now and the last checks' findings.
#[derive(Default)]
pub struct Jobs {
    pub running: Option<Running>,
    /// The last checks, and the files they covered.
    pub checked: Option<(Vec<PathBuf>, ValidationState)>,
}

/// Starts a job, unless one is running.
pub fn start(studio: &mut Studio, job: Job) {
    if let Some(running) = &studio.changes.jobs.running {
        let text = format!("Wait for {} to finish.", running.label.to_lowercase());
        studio.toast_failure(text);
        return;
    }
    let vcs = match studio.project.open_vcs() {
        Ok(vcs) => vcs,
        Err(error) => {
            studio.toast_failure(crate::git::plain_problem(&error).0);
            return;
        }
    };
    let label = job.label();
    let policy = studio.project.policy.clone();
    let locks = studio.project.changes.locks.clone();
    let patterns = studio.project.changes.lfs_patterns.clone();
    let lfs = studio.project.changes.lfs.is_some();
    let (send, receiver) = channel();
    std::thread::spawn(move || {
        let context = Context {
            policy,
            locks,
            patterns: lfs.then_some(patterns),
        };
        let _ = send.send(run(vcs.as_ref(), job, &context));
    });
    studio.changes.jobs.running = Some(Running { label, receiver });
}

/// Takes in a finished job: a toast, fresh status, and the checks' findings. Called every frame.
pub fn poll(ctx: &egui::Context, studio: &mut Studio) {
    let Some(running) = &studio.changes.jobs.running else {
        return;
    };
    let result = match running.receiver.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        Err(TryRecvError::Disconnected) => Err(format!("{} stopped part way.", running.label)),
    };
    let was_check = running.label.starts_with("Checking");
    studio.changes.jobs.running = None;
    match result {
        Ok(Done::Said(text)) => studio.toast(text),
        Ok(Done::Checked(validation, committed)) => {
            let files = studio.changes.checking.clone();
            let errors = validation
                .findings
                .iter()
                .filter(|finding| finding.severity == Severity::Error)
                .count();
            let state = if errors == 0 {
                ValidationState::Passed(validation)
            } else {
                ValidationState::Failed(validation)
            };
            studio.changes.jobs.checked = Some((files, state));
            match committed {
                Some(text) => {
                    studio.changes.message.clear();
                    studio.changes.jobs.checked = None;
                    studio.toast(text);
                }
                None if errors > 0 => studio.toast_failure(format!(
                    "{}{errors} {} to fix first.",
                    if was_check {
                        "The checks found "
                    } else {
                        "Not committed: "
                    },
                    if errors == 1 { "problem" } else { "problems" }
                )),
                None => studio.toast("The checks passed."),
            }
        }
        Err(error) => studio.toast_failure(error),
    }
    studio.project.refresh_changes();
}

struct Context {
    policy: CollabPolicy,
    locks: Vec<LockInfo>,
    patterns: Option<Vec<String>>,
}

fn run(git: &GitBackend, job: Job, cx: &Context) -> Result<Done, String> {
    let said = |text: String| Ok(Done::Said(text));
    let fail = |err: euc_collab::VcsError| err.to_string();
    match job {
        Job::Stage(paths) => {
            git.stage(&paths).map_err(fail)?;
            said(format!("Staged {}.", plural(paths.len(), "file")))
        }
        Job::Unstage(paths) => {
            git.unstage(&paths).map_err(fail)?;
            said(format!("Unstaged {}.", plural(paths.len(), "file")))
        }
        Job::Lock(path) => match git.lock(&path).map_err(fail)? {
            LockOutcome::Granted(lock) => said(format!(
                "Locked {} ({}).",
                path.display(),
                lock.kind.label()
            )),
            LockOutcome::Held { by, kind, .. } => Err(format!(
                "{} is already locked by {by} ({}).",
                path.display(),
                kind.label()
            )),
            LockOutcome::Denied(why) => Err(format!("The server did not lock it: {why}")),
        },
        Job::Unlock(path) => {
            git.unlock(&path).map_err(fail)?;
            said(format!("Unlocked {}.", path.display()))
        }
        Job::RefreshLocks => {
            let locks = git.refresh_locks().map_err(fail)?;
            said(format!("{} on the server.", plural(locks.len(), "lock")))
        }
        Job::Sync => {
            let report = git
                .sync(VcsRevision::Latest, &SyncScope::All)
                .map_err(fail)?;
            said(report.summary)
        }
        Job::Push(branch) => {
            git.push(&branch).map_err(fail)?;
            said(format!("Pushed {branch}."))
        }
        Job::Switch(branch) => {
            git.switch(&branch).map_err(fail)?;
            said(format!("On {branch} now."))
        }
        Job::NewBranch(branch) => {
            git.create_branch(&branch, VcsRevision::Head)
                .map_err(fail)?;
            git.switch(&branch).map_err(fail)?;
            said(format!("Made {branch} and switched to it."))
        }
        Job::Check(cl) => Ok(Done::Checked(check(git, &cl, cx)?, None)),
        Job::Submit { cl, push, stored } => {
            let validation = check(git, &cl, cx)?;
            if validation
                .findings
                .iter()
                .any(|finding| finding.severity == Severity::Error)
            {
                return Ok(Done::Checked(validation, None));
            }
            let id = match git.submit(&cl).map_err(fail)? {
                VcsRevision::Id(id) => id.chars().take(8).collect(),
                _ => String::new(),
            };
            if stored {
                let _ = ChangelistStore::for_workdir(git.root()).delete(cl.id);
            }
            let mut text = format!("Committed {id}: {}.", cl.title());
            if push {
                let branch = git
                    .head()
                    .ok()
                    .and_then(|head| head.branch)
                    .ok_or("Committed, but not pushed: no branch is checked out.")?;
                match git.push(&branch) {
                    Ok(()) => text = format!("Committed {id} and pushed {branch}."),
                    Err(err) => {
                        return Ok(Done::Checked(
                            validation,
                            Some(format!("Committed {id}, but the push failed: {err}")),
                        ))
                    }
                }
            }
            Ok(Done::Checked(validation, Some(text)))
        }
    }
}

fn check(git: &GitBackend, cl: &Changelist, cx: &Context) -> Result<Validation, String> {
    let status = git.status(&[]).map_err(|err| err.to_string())?;
    let context = CheckContext {
        root: git.root(),
        changelist: cl,
        status: &status,
        locks: &cx.locks,
        policy: &cx.policy,
        me: git.person(),
        lfs_patterns: cx.patterns.as_deref(),
    };
    match validate(&context, &standard_checks(&cx.policy), |_, _| {}) {
        ValidationState::Passed(done) | ValidationState::Failed(done) => Ok(done),
        _ => Err("The checks did not finish.".into()),
    }
}

/// A file's source-control badges with their colours: changed, new, locked by you, locked by
/// someone else.
pub fn badges(
    p: &crate::theme::Palette,
    source: &euc_collab::SourceState,
) -> Vec<(String, egui::Color32)> {
    use euc_collab::{Change, LockState};
    let mut out = Vec::new();
    match source.change {
        Some(Change::Added | Change::Untracked) => out.push(("New".to_string(), p.accent)),
        Some(Change::Deleted) => out.push(("Deleted".to_string(), p.danger)),
        Some(Change::Conflicted) => out.push(("Conflict".to_string(), p.danger)),
        Some(_) => out.push(("Changed".to_string(), p.review)),
        None => {}
    }
    match &source.lock {
        Some(LockState::Mine(_)) => out.push(("Locked by you".to_string(), p.running)),
        Some(LockState::Theirs { owner, .. }) => out.push((format!("Locked by {owner}"), p.danger)),
        None => {}
    }
    out
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

/// A changelist for a task's files: the task's title, its provenance trailers, and the agent
/// that ran it as an author. Approved when a person marked the task done.
pub fn task_changelist(task: &Task, person: &str, files: Vec<PathBuf>) -> Changelist {
    let mut cl = Changelist::new(
        ChangelistId(0),
        &format!("{}\n\nTask {}.", task.title, task_ref(&task.id.to_string())),
    );
    cl.task = Some(task.id.to_string());
    cl.files = files;
    cl.authors.push(Participant::human(person));
    let id = task.id.to_string();
    let last_run = task.runs.last();
    let approved_by = (task.state == TaskState::Done)
        .then(|| {
            task.notes
                .iter()
                .rev()
                .find(|note| note.state == Some(TaskState::Done))
                .map(|note| note.author.clone())
        })
        .flatten();
    let run = last_run.map(|_| run_ref(&id, task.runs.len()));
    if let Some(last) = last_run {
        cl.authors
            .push(Participant::agent(&last.harness, run.as_deref()));
    }
    if let Some(by) = &approved_by {
        cl.review = ReviewState::Approved { by: by.clone() };
    }
    cl.trailers = Provenance {
        task: id,
        run,
        harness: last_run.map(|run| run.harness.clone()),
        approved_by,
    }
    .trailers();
    cl
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agents::{TaskKind, TaskMeta, TaskNote, TaskRun};

    #[test]
    fn a_done_tasks_changelist_carries_its_provenance() {
        let task = Task {
            id: 12,
            title: "Dress the crane".into(),
            intent: String::new(),
            kind: TaskKind::Feature,
            state: TaskState::Done,
            created_by: "Sam".into(),
            created_ms: 0,
            updated_ms: 0,
            meta: TaskMeta::default(),
            checks: Vec::new(),
            decisions: Vec::new(),
            runs: vec![TaskRun {
                harness: "claude-code".into(),
                ..TaskRun::default()
            }],
            notes: vec![TaskNote {
                at_ms: 1,
                author: "Ollie".into(),
                text: "Looks right".into(),
                state: Some(TaskState::Done),
            }],
        };
        let cl = task_changelist(&task, "Ollie", vec!["art/crane.ron".into()]);
        assert!(cl.is_agent());
        assert_eq!(cl.review, ReviewState::Approved { by: "Ollie".into() });
        let message = cl.message().unwrap();
        assert!(message.starts_with("Dress the crane"));
        assert!(message.contains("Eucalyptus-Task: T-12"));
        assert!(message.contains("Eucalyptus-Run: R-12-01"));
        assert!(message.contains("Eucalyptus-Harness: claude-code"));
        assert!(message.contains("Eucalyptus-Approved-By: human:Ollie (task T-12)"));
        assert_eq!(
            Job::Lock("art/rock.mtex".into()).label(),
            "Locking rock.mtex"
        );
    }
}
