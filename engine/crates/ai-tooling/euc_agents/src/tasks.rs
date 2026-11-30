//! The task board: work that people and agents share.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Where a task is. Open tasks are `todo`, `in_progress` and `review`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Todo,
    InProgress,
    Review,
    Done,
    Cancelled,
}

impl TaskState {
    pub const ALL: [TaskState; 5] = [
        TaskState::Todo,
        TaskState::InProgress,
        TaskState::Review,
        TaskState::Done,
        TaskState::Cancelled,
    ];

    /// The wire name: `in_progress`.
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Todo => "todo",
            TaskState::InProgress => "in_progress",
            TaskState::Review => "review",
            TaskState::Done => "done",
            TaskState::Cancelled => "cancelled",
        }
    }

    /// The name people see: `In progress`.
    pub fn label(self) -> &'static str {
        match self {
            TaskState::Todo => "To do",
            TaskState::InProgress => "In progress",
            TaskState::Review => "In review",
            TaskState::Done => "Done",
            TaskState::Cancelled => "Cancelled",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == name)
    }

    pub fn is_open(self) -> bool {
        matches!(
            self,
            TaskState::Todo | TaskState::InProgress | TaskState::Review
        )
    }
}

/// What kind of work a task is. The kinds come from the agent-orchestration spec.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    #[default]
    Feature,
    Bug,
    Perf,
    Refactor,
    Test,
    Content,
    Doc,
    SpecChange,
    Interface,
    Revert,
}

impl TaskKind {
    pub const ALL: [TaskKind; 10] = [
        TaskKind::Feature,
        TaskKind::Bug,
        TaskKind::Perf,
        TaskKind::Refactor,
        TaskKind::Test,
        TaskKind::Content,
        TaskKind::Doc,
        TaskKind::SpecChange,
        TaskKind::Interface,
        TaskKind::Revert,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            TaskKind::Feature => "feature",
            TaskKind::Bug => "bug",
            TaskKind::Perf => "perf",
            TaskKind::Refactor => "refactor",
            TaskKind::Test => "test",
            TaskKind::Content => "content",
            TaskKind::Doc => "doc",
            TaskKind::SpecChange => "spec_change",
            TaskKind::Interface => "interface",
            TaskKind::Revert => "revert",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }
}

/// One entry in a task's history: a note, a state change, or both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskNote {
    pub at_ms: u64,
    /// A person (`studio`) or a harness (`claude-code`).
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Set when this entry moved the task to a new state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<TaskState>,
}

/// A piece of work on the board.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: u64,
    pub title: String,
    /// What should be true when the task is done, in plain language.
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub kind: TaskKind,
    pub state: TaskState,
    pub created_by: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// Where the task sits in the plan and who decides on it. Written into the task file
    /// beside the fields above.
    #[serde(flatten)]
    pub meta: TaskMeta,
    /// Results that back the work up: gates, tests, goldens, soak nights.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
    /// A person's accept or reject on single files of the change, such as one sprite of many.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<FileDecision>,
    /// Harness runs on the task, newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<TaskRun>,
    #[serde(default)]
    pub notes: Vec<TaskNote>,
    /// The approval gates the task's change needs, worked out from its workspace's diff when it
    /// moved to review. A person approves them by marking the task done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<crate::gates::ApprovalGate>,
    /// Whether the task had a workspace at any move to review, so `gates` came from a diff.
    /// It is never cleared: the move to done then needs the workspace to work the gates out
    /// again, and a later review without one does not lift that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gates_workspace: bool,
    /// The digest of the diff `gates` came from ([`crate::gates::change_digest`]): the move to
    /// done needs the diff unchanged, not only its gates (AGENT-18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gates_digest: Option<String>,
}

impl Task {
    /// The decision a person made on `path`, when there is one.
    pub fn decision(&self, path: &str) -> Option<&FileDecision> {
        self.decisions.iter().find(|decision| decision.path == path)
    }

    /// The person who marked the task done, from its history.
    pub fn approved_by(&self) -> Option<&str> {
        self.notes
            .iter()
            .rev()
            .find(|note| note.state == Some(TaskState::Done))
            .map(|note| note.author.as_str())
    }

    /// True when the last state change sent the task back from review.
    pub fn changes_requested(&self) -> bool {
        let mut moves = self.notes.iter().filter_map(|note| note.state);
        let last = moves.next_back();
        let before = moves.next_back();
        last == Some(TaskState::Todo) && before == Some(TaskState::Review)
            || last == Some(TaskState::InProgress) && before == Some(TaskState::Review)
    }
}

/// How much a person must look at a change before it merges: agent-orchestration's `RiskClass`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    /// Gates pass, it merges; sampled spot checks.
    #[default]
    Autonomous,
    /// A person reviews it before it merges.
    ReviewRequired,
    /// A named person approves it: protected areas, security, live changes.
    HumanRequired,
}

impl Risk {
    pub const ALL: [Risk; 3] = [Risk::Autonomous, Risk::ReviewRequired, Risk::HumanRequired];

    pub fn as_str(self) -> &'static str {
        match self {
            Risk::Autonomous => "autonomous",
            Risk::ReviewRequired => "review_required",
            Risk::HumanRequired => "human_required",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Risk::Autonomous => "Low risk",
            Risk::ReviewRequired => "Needs review",
            Risk::HumanRequired => "Needs a named person",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|risk| risk.as_str() == name)
    }

    fn is_default(&self) -> bool {
        *self == Risk::Autonomous
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Urgent,
}

impl Priority {
    pub const ALL: [Priority; 4] = [
        Priority::Low,
        Priority::Normal,
        Priority::High,
        Priority::Urgent,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
            Priority::Urgent => "urgent",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Priority::Low => "Low",
            Priority::Normal => "Normal",
            Priority::High => "High",
            Priority::Urgent => "Urgent",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|priority| priority.as_str() == name)
    }

    fn is_default(&self) -> bool {
        *self == Priority::Normal
    }
}

/// Where a task sits in the plan, and who works on and decides it. Every field is optional,
/// and an empty one is left out of the file. The names follow agent-orchestration's `Task`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskMeta {
    /// The game under `engine/games/` the task is for, such as `first-game`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub game: String,
    /// The roadmap milestone, such as `P1 M2`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub milestone: String,
    /// A place in the world: a region, district, cell or level.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub area: String,
    /// A place in the story: a chapter or mission.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chapter: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(skip_serializing_if = "Priority::is_default")]
    pub priority: Priority,
    #[serde(skip_serializing_if = "Risk::is_default")]
    pub risk: Risk,
    /// Where the task came from: a person, a roadmap milestone, a telemetry alert, a finding.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// Who works on it: a person's name or a harness id.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub assignee: String,
    /// Who may approve it: role names from `agents/people.ron`, or people's names. Empty means
    /// any person.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub approvers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<u64>,
    /// Spec sections the work answers to: `docs/game-engine/modules/core/kernel.md#ticks`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spec_refs: Vec<String>,
    /// Files the work changes or may change, relative to the project root. Globs allowed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub write_set: Vec<String>,
    /// Replays, captures, reports and links that go with the task.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
}

/// How a check ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Pass,
    Fail,
    #[default]
    Pending,
    Skipped,
}

impl CheckOutcome {
    pub const ALL: [CheckOutcome; 4] = [
        CheckOutcome::Pass,
        CheckOutcome::Fail,
        CheckOutcome::Pending,
        CheckOutcome::Skipped,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            CheckOutcome::Pass => "pass",
            CheckOutcome::Fail => "fail",
            CheckOutcome::Pending => "pending",
            CheckOutcome::Skipped => "skipped",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == name)
    }
}

/// One result that backs a task up: a verification gate, a test run, a golden, a soak night.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    /// Unique on the task; a check with the same name replaces the old one.
    pub name: String,
    pub outcome: CheckOutcome,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// A report, log or capture: a path relative to the project root, or a URL.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
    pub at_ms: u64,
    /// Who reported it, such as `claude-code` or `euc_verify`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
}

/// A person's decision on one file of a task's change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileDecision {
    pub path: String,
    pub accepted: bool,
    pub by: String,
    pub at_ms: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// One harness run on a task: agent-orchestration's `HarnessRun` without workspaces.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskRun {
    /// The harness id, such as `claude-code`.
    pub harness: String,
    pub started_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
    /// How it ended: `submitted`, `abandoned` or `stopped`, with a reason when there is one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub outcome: String,
}

/// A change to a task. Every field is optional; a state change and a note may go together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskChange {
    pub state: Option<TaskState>,
    pub note: Option<String>,
    pub title: Option<String>,
    pub intent: Option<String>,
    pub kind: Option<TaskKind>,
    /// Fields of [`TaskMeta`] to set, by their JSON names. A `null` or empty value clears one.
    pub meta: Option<serde_json::Map<String, serde_json::Value>>,
    /// Checks to add; one with the name of an existing check replaces it.
    pub checks: Vec<Check>,
    /// File decisions to record; one for a path already decided replaces it.
    pub decisions: Vec<FileDecision>,
    /// A run to start, or to update when the newest run has the same harness and start.
    pub run: Option<TaskRun>,
}

/// Tasks on disk: one JSON file per task in `<project>/.eucalyptus/tasks/<id>.json`.
///
/// The studio and every agent server read and write the same folder. Each write replaces
/// one task file atomically, after re-reading it, so writers rarely lose each other's
/// changes; two writers that change the same task in the same instant keep the later one.
/// The folder is git-ignored by default. A team that wants a shared board can commit it.
///
/// A store opened for a project approves a task's assets when a person marks it done
/// ([`crate::approve_task_assets`]): the move to done fails, and the task stays as it was,
/// when the batch cannot be approved. A task moved to review with a workspace gets the approval
/// gates its diff needs ([`crate::required_gates`]).
#[derive(Clone, Debug)]
pub struct TaskStore {
    dir: PathBuf,
    project: Option<PathBuf>,
}

impl TaskStore {
    pub const DIR: &'static str = ".eucalyptus/tasks";

    pub fn for_project(root: &Path) -> Self {
        Self {
            dir: root.join(Self::DIR),
            project: Some(root.to_path_buf()),
        }
    }

    /// A store in `dir` with no project, so marking a task done approves no assets.
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            project: None,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every task, by id. Files that do not parse are skipped.
    pub fn list(&self) -> io::Result<Vec<Task>> {
        let mut tasks: Vec<Task> = self
            .ids()?
            .into_iter()
            .filter_map(|id| self.get(id).ok().flatten())
            .collect();
        tasks.sort_by_key(|task| task.id);
        Ok(tasks)
    }

    pub fn get(&self, id: u64) -> io::Result<Option<Task>> {
        match fs::read(self.file(id)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// The person who marked the task `reference` names (`T-12`, `#12`, `12`) done, read from
    /// its file now. `None` while it is open, when no such task is on the board, or when what
    /// moved it to done was not a person ([`crate::is_person`]). This is the record a golden
    /// proposal on the task waits for before a person may approve it.
    pub fn done_by(&self, reference: &str) -> Option<String> {
        let task = self.get(crate::task_ref(reference)?).ok()??;
        if task.state != TaskState::Done {
            return None;
        }
        let by = task.approved_by()?.trim();
        crate::is_person(by).then(|| by.to_string())
    }

    pub fn create(
        &self,
        title: &str,
        intent: &str,
        kind: TaskKind,
        author: &str,
    ) -> io::Result<Task> {
        fs::create_dir_all(&self.dir)?;
        let mut id = self.ids()?.into_iter().max().unwrap_or(0) + 1;
        // Claim the id with an exclusive create, so two writers cannot take the same one.
        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.file(id))
            {
                Ok(_) => break,
                Err(err) if err.kind() == ErrorKind::AlreadyExists => id += 1,
                Err(err) => return Err(err),
            }
        }
        let now = unix_ms();
        let task = Task {
            id,
            title: title.trim().to_string(),
            intent: intent.trim().to_string(),
            kind,
            state: TaskState::Todo,
            created_by: author.to_string(),
            created_ms: now,
            updated_ms: now,
            meta: TaskMeta::default(),
            checks: Vec::new(),
            decisions: Vec::new(),
            runs: Vec::new(),
            notes: Vec::new(),
            gates: Vec::new(),
            gates_workspace: false,
            gates_digest: None,
        };
        self.write(&task)?;
        Ok(task)
    }

    /// Files a task with its plan fields set.
    pub fn create_with(
        &self,
        title: &str,
        intent: &str,
        kind: TaskKind,
        author: &str,
        meta: TaskMeta,
    ) -> io::Result<Task> {
        check_meta(&meta)?;
        let mut task = self.create(title, intent, kind, author)?;
        task.meta = meta;
        self.write(&task)?;
        Ok(task)
    }

    /// Applies `change` to the current file. `None` when there is no task `id`.
    pub fn apply(&self, id: u64, author: &str, change: TaskChange) -> io::Result<Option<Task>> {
        let Some(mut task) = self.get(id)? else {
            return Ok(None);
        };
        let now = unix_ms();
        if let Some(title) = change.title {
            task.title = title.trim().to_string();
        }
        if let Some(intent) = change.intent {
            task.intent = intent.trim().to_string();
        }
        if let Some(kind) = change.kind {
            task.kind = kind;
        }
        if let Some(fields) = change.meta {
            task.meta = merge_meta(&task.meta, fields)?;
        }
        for mut check in change.checks {
            if check.at_ms == 0 {
                check.at_ms = now;
            }
            if check.by.is_empty() {
                check.by = author.to_string();
            }
            task.checks.retain(|old| old.name != check.name);
            task.checks.push(check);
        }
        for mut decision in change.decisions {
            decision.at_ms = now;
            decision.by = author.to_string();
            task.decisions.retain(|old| old.path != decision.path);
            task.decisions.push(decision);
        }
        if let Some(run) = change.run {
            match task.runs.last_mut() {
                Some(last) if last.harness == run.harness && last.started_ms == run.started_ms => {
                    *last = run
                }
                _ => task.runs.push(run),
            }
        }
        let state = change.state.filter(|state| *state != task.state);
        let mut text = change
            .note
            .map(|note| note.trim().to_string())
            .unwrap_or_default();
        if let (Some(TaskState::Review), Some(project)) = (state, &self.project) {
            let review = crate::gates::review_change(project, task.id).map_err(io::Error::other)?;
            // Kept once set, so removing the worktree and going back through review is not a
            // way round the recheck at done.
            task.gates_workspace |= review.is_some();
            let gates_read = review.is_some();
            if let Some(review) = review {
                task.gates = review.gates;
                task.gates_digest = Some(review.digest);
            }
            if gates_read && let Some(line) = crate::gates::gates_note(&task.gates) {
                text = if text.is_empty() {
                    line
                } else {
                    format!("{text}\n{line}")
                };
            }
        }
        if let (Some(TaskState::Done), Some(project)) = (state, &self.project) {
            // The worktree stays writable during review, so the gates a person saw may be an
            // older diff's. Work them out again, before anything is approved, and refuse the
            // move when they differ. This only refuses: nothing here approves a gate.
            match crate::gates::review_change(project, task.id).map_err(io::Error::other)? {
                Some(now) => {
                    if let Some(reason) =
                        crate::gates::gates_changed(task.id, &task.gates, &now.gates)
                    {
                        return Err(io::Error::new(ErrorKind::PermissionDenied, reason));
                    }
                    // The same gates over another diff: still not the diff a person saw. A
                    // task reviewed before the digest was kept has none, and moves on its gates.
                    if task
                        .gates_digest
                        .as_ref()
                        .is_some_and(|seen| *seen != now.digest)
                    {
                        return Err(io::Error::new(
                            ErrorKind::PermissionDenied,
                            format!(
                                "task {}'s diff changed after its review, though it needs the \
                                 same approval gates. Move it back to in progress and to review \
                                 again, so a person approves the diff as it is",
                                task.id
                            ),
                        ));
                    }
                }
                // A task filed before `gates_workspace` was kept has it unset; gates on such
                // a task came from a workspace too.
                None if task.gates_workspace || !task.gates.is_empty() => {
                    return Err(io::Error::new(
                        ErrorKind::PermissionDenied,
                        format!(
                            "task {}'s approval gates were worked out from its workspace, and \
                             the workspace is gone, so they cannot be checked against the diff \
                             as it is now. Put the worktree back and move the task to \
                             review again",
                            task.id
                        ),
                    ));
                }
                // No workspace now and none at any review: there is no diff to gate.
                None => {}
            }
            let approval = crate::approval::approve_task_assets(project, &task, author)
                .map_err(|reason| io::Error::new(ErrorKind::PermissionDenied, reason))?;
            if let Some(line) = approval.note() {
                text = if text.is_empty() {
                    line
                } else {
                    format!("{text}\n{line}")
                };
            }
        }
        if state.is_some() || !text.is_empty() {
            task.notes.push(TaskNote {
                at_ms: now,
                author: author.to_string(),
                text,
                state,
            });
        }
        if let Some(state) = state {
            task.state = state;
        }
        task.updated_ms = now;
        self.write(&task)?;
        Ok(Some(task))
    }

    fn file(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn ids(&self) -> io::Result<Vec<u64>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        Ok(entries
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                if path.extension()?.to_str()? != "json" {
                    return None;
                }
                path.file_stem()?.to_str()?.parse().ok()
            })
            .collect())
    }

    /// Writes beside the file, then renames over it, so readers never see half a task.
    fn write(&self, task: &Task) -> io::Result<()> {
        let path = self.file(task.id);
        let temp = self
            .dir
            .join(format!(".{}.json.{}.tmp", task.id, std::process::id()));
        let mut bytes = serde_json::to_vec_pretty(task).map_err(io::Error::other)?;
        bytes.push(b'\n');
        {
            // Closed before the rename.
            let mut file = fs::File::create(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        fs::rename(&temp, &path)
    }
}

/// Sets the named fields of `meta`. A `null` value clears a field back to its default.
fn merge_meta(
    meta: &TaskMeta,
    fields: serde_json::Map<String, serde_json::Value>,
) -> io::Result<TaskMeta> {
    let mut value = serde_json::to_value(meta).map_err(io::Error::other)?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| io::Error::other("task fields are not an object"))?;
    for (key, field) in fields {
        if field.is_null() {
            object.remove(&key);
        } else {
            object.insert(key, field);
        }
    }
    let meta: TaskMeta = serde_json::from_value(value)
        .map_err(|err| io::Error::new(ErrorKind::InvalidInput, err))?;
    check_meta(&meta)?;
    Ok(meta)
}

/// Refuses fields no task may hold: a `game` that is not one plain folder name (AGENT-19).
fn check_meta(meta: &TaskMeta) -> io::Result<()> {
    if !meta.game.trim().is_empty() && !crate::approval::is_game_name(&meta.game) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!(
                "game `{}` is not a game's folder name: one name, with no `/`, `\\`, `.` or `..`",
                meta.game
            ),
        ));
    }
    Ok(())
}

pub(crate) fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> TaskStore {
        let dir = std::env::temp_dir().join(format!("euc_tasks_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        TaskStore::at(dir)
    }

    #[test]
    fn create_list_and_change_tasks() {
        let store = store("flow");
        assert!(store.list().unwrap().is_empty());
        let first = store
            .create(
                " Spin the box ",
                "The box turns once a second.",
                TaskKind::Feature,
                "studio",
            )
            .unwrap();
        let second = store
            .create("Fix the light", "", TaskKind::Bug, "studio")
            .unwrap();
        assert_eq!((first.id, second.id), (1, 2));
        assert_eq!(first.title, "Spin the box");
        let change = TaskChange {
            state: Some(TaskState::InProgress),
            note: Some("Starting with the system.".into()),
            ..TaskChange::default()
        };
        let moved = store.apply(1, "claude-code", change).unwrap().unwrap();
        assert_eq!(moved.state, TaskState::InProgress);
        assert_eq!(moved.notes.len(), 1);
        assert_eq!(moved.notes[0].state, Some(TaskState::InProgress));
        assert_eq!(moved.notes[0].author, "claude-code");
        let same = TaskChange {
            state: Some(TaskState::InProgress),
            ..TaskChange::default()
        };
        let unchanged = store.apply(1, "claude-code", same).unwrap().unwrap();
        assert_eq!(
            unchanged.notes.len(),
            1,
            "a no-op state change adds no entry"
        );
        assert!(store
            .apply(9, "x", TaskChange::default())
            .unwrap()
            .is_none());
        let tasks = store.list().unwrap();
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0], store.get(1).unwrap().unwrap());
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn plan_fields_checks_and_decisions_merge_into_the_file() {
        let store = store("meta");
        let task = store
            .create_with(
                "Ring sprites",
                "",
                TaskKind::Content,
                "Ollie",
                TaskMeta {
                    milestone: "P1 M2".into(),
                    approvers: vec!["art-lead".into()],
                    ..TaskMeta::default()
                },
            )
            .unwrap();
        let mut fields = serde_json::Map::new();
        fields.insert("area".into(), "ring".into());
        fields.insert("milestone".into(), serde_json::Value::Null);
        fields.insert("risk".into(), "human_required".into());
        let change = TaskChange {
            meta: Some(fields),
            checks: vec![Check {
                name: "goldens".into(),
                outcome: CheckOutcome::Fail,
                ..Check::default()
            }],
            decisions: vec![FileDecision {
                path: "art/coin.png".into(),
                accepted: false,
                note: "Too dark".into(),
                ..FileDecision::default()
            }],
            ..TaskChange::default()
        };
        let changed = store.apply(task.id, "Ollie", change).unwrap().unwrap();
        assert_eq!(changed.meta.area, "ring");
        assert_eq!(changed.meta.milestone, "", "null clears a field");
        assert_eq!(changed.meta.risk, Risk::HumanRequired);
        assert_eq!(changed.meta.approvers, ["art-lead"]);
        assert_eq!(changed.checks[0].by, "Ollie");
        assert_eq!(changed.decision("art/coin.png").unwrap().by, "Ollie");
        let again = TaskChange {
            checks: vec![Check {
                name: "goldens".into(),
                outcome: CheckOutcome::Pass,
                ..Check::default()
            }],
            ..TaskChange::default()
        };
        let changed = store.apply(task.id, "ci", again).unwrap().unwrap();
        assert_eq!(changed.checks.len(), 1, "same name replaces");
        assert_eq!(changed.checks[0].outcome, CheckOutcome::Pass);
        let text = fs::read_to_string(store.dir().join(format!("{}.json", task.id))).unwrap();
        assert!(
            text.contains("\"area\": \"ring\""),
            "fields sit beside the others"
        );
        assert!(!text.contains("\"labels\""), "empty fields are left out");
        let mut bad = serde_json::Map::new();
        bad.insert("risk".into(), "whenever".into());
        let refused = store.apply(
            task.id,
            "x",
            TaskChange {
                meta: Some(bad),
                ..TaskChange::default()
            },
        );
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::InvalidInput);
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn a_task_sent_back_from_review_says_so() {
        let store = store("back");
        let task = store.create("Coin", "", TaskKind::Feature, "a").unwrap();
        let moved = |state| {
            store
                .apply(
                    task.id,
                    "a",
                    TaskChange {
                        state: Some(state),
                        ..TaskChange::default()
                    },
                )
                .unwrap()
                .unwrap()
        };
        moved(TaskState::InProgress);
        assert!(!moved(TaskState::Review).changes_requested());
        assert!(moved(TaskState::Todo).changes_requested());
        assert!(!moved(TaskState::InProgress).changes_requested());
        let done = moved(TaskState::Review);
        assert_eq!(done.approved_by(), None);
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn done_by_names_the_person_who_marked_it_done() {
        let store = store("done_by");
        let task = store
            .create("Goldens", "", TaskKind::Test, "claude-code")
            .unwrap();
        let reference = format!("T-{}", task.id);
        let to = |state, author: &str| {
            let change = TaskChange {
                state: Some(state),
                ..TaskChange::default()
            };
            store.apply(task.id, author, change).unwrap().unwrap();
        };
        to(TaskState::Review, "claude-code");
        assert_eq!(store.done_by(&reference), None, "in review");
        to(TaskState::Done, "studio");
        assert_eq!(store.done_by(&reference), None, "the studio with no name");
        to(TaskState::Review, "Ollie");
        to(TaskState::Done, "Ollie");
        assert_eq!(store.done_by(&reference).as_deref(), Some("Ollie"));
        assert_eq!(
            store.done_by(&format!("#{}", task.id)).as_deref(),
            Some("Ollie")
        );
        assert_eq!(store.done_by("T-999"), None, "not on the board");
        assert_eq!(store.done_by("crane"), None);
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn ids_survive_gaps_and_junk_files() {
        let store = store("ids");
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.dir().join("7.json"), "not json").unwrap();
        fs::write(store.dir().join("notes.txt"), "x").unwrap();
        let task = store.create("Next", "", TaskKind::Doc, "studio").unwrap();
        assert_eq!(task.id, 8);
        assert_eq!(store.list().unwrap().len(), 1, "the broken file is skipped");
        let names = ["todo", "in_progress", "review", "done", "cancelled"];
        for (state, name) in TaskState::ALL.into_iter().zip(names) {
            assert_eq!(state.as_str(), name);
            assert_eq!(TaskState::parse(name), Some(state));
        }
        assert_eq!(TaskKind::parse("spec_change"), Some(TaskKind::SpecChange));
        fs::remove_dir_all(store.dir()).unwrap();
    }
}
