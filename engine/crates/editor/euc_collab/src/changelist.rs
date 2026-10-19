//! Changelists: named groups of changed files with a description, the task they belong to, the
//! provenance trailers their commit carries, and their validation and review state.
//!
//! A person's changelists are kept in `.eucalyptus/changelists/<id>.ron` in the working tree
//! (`.meridian/changelists/` before the rename, moved on first use). The folder ignores itself,
//! so the files never show up as changes. An agent's work arrives as its own changelist, linked
//! to its task; it never mixes into a person's changelist.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::locks::write_atomic;
use crate::trailers;
use crate::CollabError;

/// People and agents are both participants (COLLAB-D1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParticipantKind {
    Human,
    Agent,
}

/// A participant's stable id, derived from their kind and name. Files write it as 32 hex digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticipantId(pub u128);

impl Serialize for ParticipantId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("{:032x}", self.0))
    }
}

impl<'de> Deserialize<'de> for ParticipantId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        u128::from_str_radix(&text, 16)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

impl ParticipantId {
    pub fn of(kind: ParticipantKind, name: &str) -> Self {
        let mut hash = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
        let tag = match kind {
            ParticipantKind::Human => b'h',
            ParticipantKind::Agent => b'a',
        };
        for byte in std::iter::once(tag).chain(name.trim().bytes()) {
            hash ^= u128::from(byte);
            hash = hash.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
        Self(hash)
    }
}

/// Who made a change.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Participant {
    pub id: ParticipantId,
    pub kind: ParticipantKind,
    /// A person's name, or an agent's harness, such as `claude-code`.
    pub display_name: String,
    /// The agent's run, an opaque id from agent orchestration. `None` for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_run: Option<String>,
}

impl Participant {
    pub fn human(name: &str) -> Self {
        Self {
            id: ParticipantId::of(ParticipantKind::Human, name),
            kind: ParticipantKind::Human,
            display_name: name.trim().to_string(),
            agent_run: None,
        }
    }

    pub fn agent(harness: &str, run: Option<&str>) -> Self {
        Self {
            id: ParticipantId::of(ParticipantKind::Agent, harness),
            kind: ParticipantKind::Agent,
            display_name: harness.trim().to_string(),
            agent_run: run.map(str::to_string),
        }
    }
}

/// A changelist's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ChangelistId(pub u64);

/// How bad a finding is. Errors block a submit; warnings do not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
}

/// Something a pre-submit check found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The check that found it, such as `locks` or `cargo test`.
    pub check: String,
    pub severity: Severity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// One or two plain sentences.
    pub message: String,
}

/// A finished validation: what it found, of which files, and when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Validation {
    pub findings: Vec<Finding>,
    /// [`crate::validate::fingerprint`] of the files it checked, to tell when they changed.
    pub fingerprint: u64,
    /// Unix seconds.
    pub at: u64,
}

/// Where a changelist's pre-submit checks stand.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValidationState {
    #[default]
    NotRun,
    Running,
    /// No errors; the findings are warnings.
    Passed(Validation),
    Failed(Validation),
}

impl ValidationState {
    /// The finished validation, passed or failed.
    pub fn done(&self) -> Option<&Validation> {
        match self {
            ValidationState::Passed(done) | ValidationState::Failed(done) => Some(done),
            _ => None,
        }
    }
}

/// Where a changelist's review stands. An agent's changelist is approved when a person marks
/// its task done; the task board is the one approval record.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewState {
    #[default]
    Draft,
    InReview,
    Approved {
        by: String,
    },
    ChangesRequested,
}

/// A named group of changed files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changelist {
    pub id: ChangelistId,
    /// The commit message without its trailers. The first line is the title.
    pub description: String,
    /// Relative to the repository root.
    pub files: Vec<PathBuf>,
    pub authors: Vec<Participant>,
    /// The task it belongs to, an opaque id from agent orchestration such as `12`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// `Eucalyptus-*` provenance trailers, as data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trailers: Vec<(String, String)>,
    #[serde(default)]
    pub validation: ValidationState,
    #[serde(default)]
    pub review: ReviewState,
}

impl Changelist {
    pub fn new(id: ChangelistId, description: &str) -> Self {
        Self {
            id,
            description: description.to_string(),
            files: Vec::new(),
            authors: Vec::new(),
            task: None,
            trailers: Vec::new(),
            validation: ValidationState::NotRun,
            review: ReviewState::Draft,
        }
    }

    /// The first line of the description.
    pub fn title(&self) -> &str {
        self.description.lines().next().unwrap_or("").trim()
    }

    /// True when an agent made it.
    pub fn is_agent(&self) -> bool {
        self.authors
            .iter()
            .any(|author| author.kind == ParticipantKind::Agent)
    }

    /// The commit message: the description, then the trailers.
    pub fn message(&self) -> Result<String, CollabError> {
        trailers::compose(&self.description, &self.trailers)
    }
}

/// Which changelist a changed file belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Home {
    /// A changelist that lists the file.
    Listed(ChangelistId),
    /// The changelist of the task that claims the file.
    Task(String),
    /// The default changelist: files nobody grouped.
    Default,
}

/// Sorts changed files into changelists. A person's changelist that lists a file comes first,
/// then the task whose write set claims it (`claim`), then the default changelist. A task's
/// stored changelist never lists files itself: its files are whatever its task claims.
pub fn arrange(
    changed: &[PathBuf],
    stored: &[Changelist],
    claim: impl Fn(&Path) -> Option<String>,
) -> BTreeMap<PathBuf, Home> {
    changed
        .iter()
        .map(|path| {
            let listed = stored
                .iter()
                .filter(|cl| cl.task.is_none())
                .find(|cl| cl.files.iter().any(|file| file == path));
            let home = match (listed, claim(path)) {
                (Some(cl), _) => Home::Listed(cl.id),
                (None, Some(task)) => Home::Task(task),
                (None, None) => Home::Default,
            };
            (path.clone(), home)
        })
        .collect()
}

/// Changelists on disk, one RON file each in `.eucalyptus/changelists/` of a working tree.
#[derive(Clone, Debug)]
pub struct ChangelistStore {
    dir: PathBuf,
}

impl ChangelistStore {
    /// Relative to the working tree's root.
    pub const DIR: &'static str = ".eucalyptus/changelists";
    /// Where studios kept them before the engine was renamed. Moved to [`Self::DIR`] when that
    /// does not exist yet.
    pub const OLD_DIR: &'static str = ".meridian/changelists";

    pub fn for_workdir(root: &Path) -> Self {
        let dir = root.join(Self::DIR);
        let old = root.join(Self::OLD_DIR);
        if !dir.exists() && old.is_dir() {
            if let Some(parent) = dir.parent() {
                let _ = fs::create_dir_all(parent);
            }
            // When the move fails (a file held open), keep using the old folder.
            if fs::rename(&old, &dir).is_err() {
                return Self { dir: old };
            }
            // The old folder held nothing else the studio wrote.
            let _ = old.parent().map(fs::remove_dir);
        }
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every changelist, by id. A file that does not read is skipped and named in the second
    /// list, so one broken file does not hide the rest.
    pub fn list(&self) -> (Vec<Changelist>, Vec<String>) {
        let mut found = Vec::new();
        let mut problems = Vec::new();
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return (found, problems);
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("ron") {
                continue;
            }
            match fs::read_to_string(&path)
                .map_err(|err| err.to_string())
                .and_then(|text| {
                    euc_reflect::from_ron::<Changelist>(&text).map_err(|err| err.to_string())
                }) {
                Ok(mut cl) => {
                    // A validation cut short by a closed studio did not finish.
                    if cl.validation == ValidationState::Running {
                        cl.validation = ValidationState::NotRun;
                    }
                    found.push(cl);
                }
                Err(err) => problems.push(format!("{} does not read: {err}", path.display())),
            }
        }
        found.sort_by_key(|cl| cl.id);
        (found, problems)
    }

    pub fn get(&self, id: ChangelistId) -> Option<Changelist> {
        let text = fs::read_to_string(self.file(id)).ok()?;
        euc_reflect::from_ron(&text).ok()
    }

    /// The stored changelist of a task, when there is one.
    pub fn for_task(&self, task: &str) -> Option<Changelist> {
        self.list()
            .0
            .into_iter()
            .find(|cl| cl.task.as_deref() == Some(task))
    }

    /// Makes a new changelist with the next free id.
    pub fn create(
        &self,
        description: &str,
        author: Participant,
    ) -> Result<Changelist, CollabError> {
        let next = self
            .list()
            .0
            .iter()
            .map(|cl| cl.id.0)
            .max()
            .unwrap_or(0)
            .max(self.highest_file_id())
            + 1;
        let mut cl = Changelist::new(ChangelistId(next), description);
        cl.authors.push(author);
        self.save(&cl)?;
        Ok(cl)
    }

    /// Writes a changelist, replacing the stored one with its id.
    pub fn save(&self, cl: &Changelist) -> Result<(), CollabError> {
        self.ready()?;
        let text = euc_reflect::to_ron(cl).map_err(|err| CollabError::Invalid(err.to_string()))?;
        write_atomic(&self.file(cl.id), text.as_bytes())?;
        Ok(())
    }

    /// Removes a changelist. Its files go back to the default changelist.
    pub fn delete(&self, id: ChangelistId) -> Result<(), CollabError> {
        match fs::remove_file(self.file(id)) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        }
    }

    /// Moves files into a person's changelist, or back to the default one with `None`. Each
    /// file belongs to one changelist, so it leaves any other that lists it.
    pub fn move_files(
        &self,
        files: &[PathBuf],
        to: Option<ChangelistId>,
    ) -> Result<(), CollabError> {
        let (stored, _) = self.list();
        if let Some(target) = to {
            match stored.iter().find(|cl| cl.id == target) {
                Some(cl) if cl.task.is_some() => {
                    return Err(CollabError::Invalid(
                        "a task's changelist holds the files its task claims; move files into a changelist of your own"
                            .into(),
                    ))
                }
                Some(_) => {}
                None => {
                    return Err(CollabError::Invalid(format!(
                        "changelist {} is gone",
                        target.0
                    )))
                }
            }
        }
        for mut cl in stored {
            let before = cl.files.len();
            cl.files.retain(|file| !files.contains(file));
            if Some(cl.id) == to {
                cl.files.extend(files.iter().cloned());
                cl.files.sort();
                cl.files.dedup();
            }
            if cl.files.len() != before || Some(cl.id) == to {
                cl.validation = ValidationState::NotRun;
                self.save(&cl)?;
            }
        }
        Ok(())
    }

    fn file(&self, id: ChangelistId) -> PathBuf {
        self.dir.join(format!("{}.ron", id.0))
    }

    fn highest_file_id(&self) -> u64 {
        fs::read_dir(&self.dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter_map(|entry| {
                        entry
                            .path()
                            .file_stem()
                            .and_then(|stem| stem.to_str())
                            .and_then(|stem| stem.parse::<u64>().ok())
                    })
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0)
    }

    /// Makes the folder, with a `.gitignore` that ignores everything in it, itself included.
    fn ready(&self) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let ignore = self.dir.join(".gitignore");
        if !ignore.exists() {
            fs::write(
                ignore,
                "# Local changelists, kept out of version control.\n*\n",
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-collab-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn changelists_round_trip_and_files_belong_to_one() {
        let root = temp("changelists");
        let store = ChangelistStore::for_workdir(&root);
        assert!(store.list().0.is_empty());
        let mut first = store
            .create("Rock textures", Participant::human("Sam"))
            .unwrap();
        let second = store
            .create("Wind sounds", Participant::human("Sam"))
            .unwrap();
        assert_eq!((first.id.0, second.id.0), (1, 2));
        assert!(root.join(".eucalyptus/changelists/.gitignore").is_file());
        first
            .trailers
            .push(("Eucalyptus-Task".into(), "T-4".into()));
        first.validation = ValidationState::Running;
        store.save(&first).unwrap();
        let rock = PathBuf::from("art/rock.png");
        store
            .move_files(std::slice::from_ref(&rock), Some(first.id))
            .unwrap();
        store
            .move_files(std::slice::from_ref(&rock), Some(second.id))
            .unwrap();
        let (listed, problems) = store.list();
        assert!(problems.is_empty());
        assert!(listed[0].files.is_empty());
        assert_eq!(listed[1].files, std::slice::from_ref(&rock));
        assert_eq!(
            listed[0].validation,
            ValidationState::NotRun,
            "a run cut short reads back as not run"
        );
        assert_eq!(listed[0].trailers[0].1, "T-4");
        store.move_files(std::slice::from_ref(&rock), None).unwrap();
        assert!(store.get(second.id).unwrap().files.is_empty());
        store.delete(first.id).unwrap();
        store.delete(first.id).unwrap();
        assert_eq!(store.list().0.len(), 1);
        fs::write(store.dir().join("9.ron"), "(oops").unwrap();
        let (listed, problems) = store.list();
        assert_eq!((listed.len(), problems.len()), (1, 1));
        assert_eq!(
            store
                .create("Next", Participant::human("Sam"))
                .unwrap()
                .id
                .0,
            10
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn people_lists_win_then_tasks_then_the_default() {
        let mut mine = Changelist::new(ChangelistId(3), "Mine");
        mine.files.push("art/a.png".into());
        let mut task = Changelist::new(ChangelistId(4), "Task");
        task.task = Some("12".into());
        task.files.push("art/b.png".into());
        let changed: Vec<PathBuf> = ["art/a.png", "art/b.png", "src/lib.rs"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let homes = arrange(&changed, &[mine, task], |path| {
            path.starts_with("art").then(|| "12".to_string())
        });
        assert_eq!(homes[Path::new("art/a.png")], Home::Listed(ChangelistId(3)));
        assert_eq!(homes[Path::new("art/b.png")], Home::Task("12".into()));
        assert_eq!(homes[Path::new("src/lib.rs")], Home::Default);
    }

    #[test]
    fn agents_are_participants_with_their_run() {
        let agent = Participant::agent("claude-code", Some("R-12-01"));
        assert_eq!(agent.kind, ParticipantKind::Agent);
        assert_ne!(agent.id, Participant::human("claude-code").id);
        let mut cl = Changelist::new(ChangelistId(1), "Dress the crane\n\nMore words.");
        assert_eq!(cl.title(), "Dress the crane");
        assert!(!cl.is_agent());
        cl.authors.push(agent);
        assert!(cl.is_agent());
    }

    #[test]
    fn moving_into_a_tasks_changelist_is_refused() {
        let root = temp("task-move");
        let store = ChangelistStore::for_workdir(&root);
        let mut cl = store.create("Task 5", Participant::human("Sam")).unwrap();
        cl.task = Some("5".into());
        store.save(&cl).unwrap();
        assert!(store.move_files(&["a.png".into()], Some(cl.id)).is_err());
        assert!(store
            .move_files(&["a.png".into()], Some(ChangelistId(99)))
            .is_err());
        assert_eq!(store.for_task("5").unwrap().id, cl.id);
        let _ = fs::remove_dir_all(&root);
    }

    /// Changelists from before the rename move to the new folder the first time it is opened.
    #[test]
    fn changelists_from_before_the_rename_move_over() {
        let root = temp("renamed");
        let old = root.join(ChangelistStore::OLD_DIR);
        fs::create_dir_all(&old).unwrap();
        let cl = Changelist::new(ChangelistId(4), "Old work");
        fs::write(old.join("4.ron"), euc_reflect::to_ron(&cl).unwrap()).unwrap();
        let store = ChangelistStore::for_workdir(&root);
        assert_eq!(store.dir(), root.join(ChangelistStore::DIR));
        assert_eq!(store.get(ChangelistId(4)).unwrap().description, "Old work");
        assert!(!old.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
