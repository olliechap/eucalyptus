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
    #[serde(default)]
    pub notes: Vec<TaskNote>,
}

/// A change to a task. Every field is optional; a state change and a note may go together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskChange {
    pub state: Option<TaskState>,
    pub note: Option<String>,
    pub title: Option<String>,
    pub intent: Option<String>,
}

/// Tasks on disk: one JSON file per task in `<project>/.eucalyptus/tasks/<id>.json`.
///
/// The studio and every agent server read and write the same folder. Each write replaces
/// one task file atomically, after re-reading it, so writers rarely lose each other's
/// changes; two writers that change the same task in the same instant keep the later one.
/// The folder is git-ignored by default. A team that wants a shared board can commit it.
#[derive(Clone, Debug)]
pub struct TaskStore {
    dir: PathBuf,
}

impl TaskStore {
    pub const DIR: &'static str = ".eucalyptus/tasks";

    pub fn for_project(root: &Path) -> Self {
        Self::at(root.join(Self::DIR))
    }

    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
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
            notes: Vec::new(),
        };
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
        let state = change.state.filter(|state| *state != task.state);
        let text = change
            .note
            .map(|note| note.trim().to_string())
            .unwrap_or_default();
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
        let mut file = fs::File::create(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &path)
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> TaskStore {
        let dir = std::env::temp_dir().join(format!("mer_tasks_{name}_{}", std::process::id()));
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
