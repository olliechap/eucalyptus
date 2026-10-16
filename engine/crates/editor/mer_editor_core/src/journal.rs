//! The transaction journal: every commit, undo and redo appended to a file as it happens.
//!
//! One file per studio session in `<project>/.eucalyptus/journal/<session>.mtj`, beside the
//! studio's other project files (the spec's `.meridian/journal/` predates that folder). Each
//! record is `[u32 length][payload][u64 checksum]`, little-endian: the payload is a
//! `mer_reflect` binary [`Value`], and the checksum is FNV-1a over the payload, so a record cut
//! short by a crash is found and dropped when the file is read. Replaying a journal after a
//! crash is still to do; reading one back is here and tested.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use mer_reflect::{Patch, Value};

use crate::error::EditorError;
use crate::ids::{Author, DocumentId, TxId};
use crate::transaction::{Transaction, TxOp, TxTarget};

/// The journal folder inside a project.
pub const JOURNAL_DIR: &str = ".eucalyptus/journal";

/// One journal entry.
#[derive(Clone, Debug, PartialEq)]
pub struct JournalRecord {
    /// `commit`, `merge`, `undo`, `redo`, `accept` or `reject`.
    pub kind: String,
    pub tx: TxId,
    pub time_ms: u64,
    /// Set on `commit` and `merge`.
    pub author: Option<Author>,
    pub document: Option<DocumentId>,
    pub label: Option<String>,
    /// A commit's ops, or the ops a merge added.
    pub ops: Vec<TxOp>,
}

impl JournalRecord {
    pub fn commit(tx: &Transaction) -> Self {
        Self {
            kind: "commit".into(),
            tx: tx.id,
            time_ms: tx.time_ms,
            author: Some(tx.author.clone()),
            document: Some(tx.document.clone()),
            label: Some(tx.label.clone()),
            ops: tx.ops.clone(),
        }
    }

    pub fn merge(tx: &Transaction, added: &[TxOp]) -> Self {
        Self {
            kind: "merge".into(),
            tx: tx.id,
            time_ms: tx.last_ms,
            author: Some(tx.author.clone()),
            document: Some(tx.document.clone()),
            label: Some(tx.label.clone()),
            ops: added.to_vec(),
        }
    }

    /// An undo, redo, accept or reject of `tx`.
    pub fn event(kind: &str, tx: TxId) -> Self {
        Self {
            kind: kind.into(),
            tx,
            time_ms: now_ms(),
            author: None,
            document: None,
            label: None,
            ops: Vec::new(),
        }
    }

    pub fn to_value(&self) -> Value {
        let text = |text: &Option<String>| text.clone().map_or(Value::Unit, Value::Str);
        Value::Struct {
            name: "JournalRecord".into(),
            fields: vec![
                ("kind".into(), Value::Str(self.kind.clone())),
                ("tx".into(), Value::I64(self.tx.0 as i64)),
                ("time_ms".into(), Value::I64(self.time_ms as i64)),
                (
                    "author".into(),
                    text(
                        &self
                            .author
                            .as_ref()
                            .and_then(|a| serde_json::to_string(a).ok()),
                    ),
                ),
                (
                    "document".into(),
                    text(&self.document.as_ref().map(|d| d.0.clone())),
                ),
                ("label".into(), text(&self.label)),
                (
                    "ops".into(),
                    Value::List(self.ops.iter().map(op_to_value).collect()),
                ),
            ],
        }
    }

    pub fn from_value(value: &Value) -> Result<Self, EditorError> {
        let bad = |what: &str| EditorError::Journal(format!("a record has no valid {what}"));
        let text = |name: &str| match value.field(name) {
            Some(Value::Str(text)) => Ok(Some(text.clone())),
            Some(Value::Unit) | None => Ok(None),
            Some(_) => Err(bad(name)),
        };
        let number = |name: &str| match value.field(name) {
            Some(Value::I64(n)) => Ok(*n as u64),
            _ => Err(bad(name)),
        };
        let author = match text("author")? {
            Some(json) => Some(serde_json::from_str(&json).map_err(|_| bad("author"))?),
            None => None,
        };
        let ops = match value.field("ops") {
            Some(Value::List(ops)) => ops.iter().map(op_from_value).collect::<Result<_, _>>()?,
            _ => return Err(bad("ops")),
        };
        Ok(Self {
            kind: text("kind")?.ok_or_else(|| bad("kind"))?,
            tx: TxId(number("tx")?),
            time_ms: number("time_ms")?,
            author,
            document: text("document")?.map(DocumentId),
            label: text("label")?,
            ops,
        })
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

fn entities_value(entities: &[u64]) -> Value {
    Value::List(entities.iter().map(|e| Value::I64(*e as i64)).collect())
}

fn variant(name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Enum {
        variant: name.into(),
        payload: Box::new(Value::Struct {
            name: name.into(),
            fields: fields
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect(),
        }),
    }
}

/// An op as a reflected value, for the journal and for collaboration.
pub fn op_to_value(op: &TxOp) -> Value {
    match op {
        TxOp::Patch {
            target,
            forward,
            inverse,
        } => variant(
            "Patch",
            vec![
                (
                    "target",
                    Value::Str(serde_json::to_string(target).unwrap_or_default()),
                ),
                ("forward", forward.to_value()),
                ("inverse", inverse.to_value()),
            ],
        ),
        TxOp::Spawn { entities, snapshot } => variant(
            "Spawn",
            vec![
                ("entities", entities_value(entities)),
                ("snapshot", snapshot.clone()),
            ],
        ),
        TxOp::Despawn { entities, snapshot } => variant(
            "Despawn",
            vec![
                ("entities", entities_value(entities)),
                ("snapshot", snapshot.clone()),
            ],
        ),
        TxOp::AssetCreate { id, content } => variant(
            "AssetCreate",
            vec![("id", Value::Str(id.clone())), ("content", content.clone())],
        ),
        TxOp::AssetDelete { id, backup } => variant(
            "AssetDelete",
            vec![("id", Value::Str(id.clone())), ("backup", backup.clone())],
        ),
        TxOp::AssetRename { id, from, to } => variant(
            "AssetRename",
            vec![
                ("id", Value::Str(id.clone())),
                ("from", Value::Str(from.clone())),
                ("to", Value::Str(to.clone())),
            ],
        ),
    }
}

/// Reads back an op written by [`op_to_value`].
pub fn op_from_value(value: &Value) -> Result<TxOp, EditorError> {
    let bad = |what: &str| EditorError::Journal(format!("an op has no valid {what}"));
    let Value::Enum { variant, payload } = value else {
        return Err(bad("kind"));
    };
    let field = |name: &str| payload.field(name).ok_or_else(|| bad(name));
    let text = |name: &str| match field(name)? {
        Value::Str(text) => Ok(text.clone()),
        _ => Err(bad(name)),
    };
    let entities = || match field("entities")? {
        Value::List(items) => items
            .iter()
            .map(|item| match item {
                Value::I64(e) => Ok(*e as u64),
                _ => Err(bad("entities")),
            })
            .collect::<Result<Vec<u64>, _>>(),
        _ => Err(bad("entities")),
    };
    let patch = |name: &str| {
        Patch::from_value(field(name)?).map_err(|error| EditorError::Journal(error.to_string()))
    };
    Ok(match variant.as_str() {
        "Patch" => TxOp::Patch {
            target: serde_json::from_str::<TxTarget>(&text("target")?)
                .map_err(|_| bad("target"))?,
            forward: patch("forward")?,
            inverse: patch("inverse")?,
        },
        "Spawn" => TxOp::Spawn {
            entities: entities()?,
            snapshot: field("snapshot")?.clone(),
        },
        "Despawn" => TxOp::Despawn {
            entities: entities()?,
            snapshot: field("snapshot")?.clone(),
        },
        "AssetCreate" => TxOp::AssetCreate {
            id: text("id")?,
            content: field("content")?.clone(),
        },
        "AssetDelete" => TxOp::AssetDelete {
            id: text("id")?,
            backup: field("backup")?.clone(),
        },
        "AssetRename" => TxOp::AssetRename {
            id: text("id")?,
            from: text("from")?,
            to: text("to")?,
        },
        _ => return Err(bad("kind")),
    })
}

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// An append-only journal file. It is created on the first record.
pub struct Journal {
    path: PathBuf,
    file: Option<File>,
}

/// What [`Journal::read`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct JournalRead {
    pub records: Vec<JournalRecord>,
    /// The last record was cut short or damaged, and was dropped.
    pub torn: bool,
}

impl Journal {
    /// The journal for a new session in `project`, named by the time it started.
    pub fn for_session(project: &Path) -> Self {
        let name = format!("{:013}-{}.mtj", now_ms(), std::process::id());
        Self::at(project.join(JOURNAL_DIR).join(name))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            file: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one record in a single write.
    pub fn append(&mut self, record: &JournalRecord) -> Result<(), EditorError> {
        let error = |error: std::io::Error| {
            EditorError::Journal(format!("{}: {error}", self.path.display()))
        };
        if self.file.is_none() {
            if let Some(parent) = self.path.parent() {
                fs::create_dir_all(parent).map_err(error)?;
            }
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
                .map_err(error)?;
            self.file = Some(file);
        }
        let payload = mer_reflect::to_binary(&record.to_value());
        let len = u32::try_from(payload.len())
            .map_err(|_| EditorError::Journal("a record is larger than 4 GB".into()))?;
        let mut bytes = Vec::with_capacity(payload.len() + 12);
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes.extend_from_slice(&payload);
        bytes.extend_from_slice(&checksum(&payload).to_le_bytes());
        if let Some(file) = &mut self.file {
            file.write_all(&bytes).map_err(error)?;
        }
        Ok(())
    }

    /// Reads a journal file. A damaged or cut-short record ends the read and sets `torn`.
    pub fn read(path: &Path) -> Result<JournalRead, EditorError> {
        let bytes = fs::read(path)
            .map_err(|error| EditorError::Journal(format!("{}: {error}", path.display())))?;
        Ok(Self::parse(&bytes))
    }

    /// Reads records from journal bytes.
    pub fn parse(bytes: &[u8]) -> JournalRead {
        let mut records = Vec::new();
        let mut at = 0;
        let torn = loop {
            if at == bytes.len() {
                break false;
            }
            let Some(len) = bytes
                .get(at..at + 4)
                .and_then(|raw| raw.try_into().ok())
                .map(|raw: [u8; 4]| u32::from_le_bytes(raw) as usize)
            else {
                break true;
            };
            let start = at + 4;
            let Some(payload) = bytes.get(start..start + len) else {
                break true;
            };
            let Some(sum) = bytes
                .get(start + len..start + len + 8)
                .and_then(|raw| raw.try_into().ok())
                .map(u64::from_le_bytes)
            else {
                break true;
            };
            if sum != checksum(payload) {
                break true;
            }
            let record = mer_reflect::from_binary(payload)
                .ok()
                .and_then(|value| JournalRecord::from_value(&value).ok());
            match record {
                Some(record) => records.push(record),
                None => break true,
            }
            at = start + len + 8;
        };
        JournalRead { records, torn }
    }

    /// Deletes all but the newest `keep` journals in `project`. Returns how many it deleted.
    pub fn prune(project: &Path, keep: usize) -> usize {
        let Ok(entries) = fs::read_dir(project.join(JOURNAL_DIR)) else {
            return 0;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "mtj"))
            .collect();
        // Names start with the session's start time, so they sort oldest first.
        files.sort();
        let excess = files.len().saturating_sub(keep);
        files
            .into_iter()
            .take(excess)
            .filter(|path| fs::remove_file(path).is_ok())
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_reflect::Path as FieldPath;

    fn sample_ops() -> Vec<TxOp> {
        let before = Value::I64(144);
        let after = Value::I64(60);
        vec![
            TxOp::Patch {
                target: TxTarget::setting("editor.max_fps", None),
                forward: Patch::diff(&before, &after),
                inverse: Patch::diff(&after, &before),
            },
            TxOp::Despawn {
                entities: vec![7, 9],
                snapshot: Value::List(vec![Value::Str("lamp".into())]),
            },
            TxOp::AssetRename {
                id: "a1".into(),
                from: "rock.glb".into(),
                to: "boulder.glb".into(),
            },
        ]
    }

    #[test]
    fn records_round_trip_and_a_torn_tail_is_dropped() {
        let dir = std::env::temp_dir().join(format!(
            "mer_editor_core_journal_{}_{}",
            std::process::id(),
            now_ms()
        ));
        let path = dir.join("session.mtj");
        let mut journal = Journal::at(&path);
        let commit = JournalRecord {
            kind: "commit".into(),
            tx: TxId(1),
            time_ms: 1000,
            author: Some(Author::agent("claude-code", Some("run-1".into()))),
            document: Some(DocumentId::new("settings")),
            label: Some("Set Frame rate cap".into()),
            ops: sample_ops(),
        };
        journal.append(&commit).unwrap();
        journal
            .append(&JournalRecord::event("undo", TxId(1)))
            .unwrap();
        let read = Journal::read(&path).unwrap();
        assert!(!read.torn);
        assert_eq!(read.records.len(), 2);
        assert_eq!(read.records[0], commit);
        assert_eq!(read.records[1].kind, "undo");

        // A crash in the middle of a write leaves part of a record.
        let mut bytes = fs::read(&path).unwrap();
        let whole = bytes.len();
        let head = bytes[..10].to_vec();
        bytes.extend_from_slice(&head);
        let read = Journal::parse(&bytes);
        assert!(read.torn);
        assert_eq!(read.records.len(), 2);
        // A flipped bit in the last record is caught by the checksum.
        bytes.truncate(whole);
        let last = whole - 9;
        bytes[last] ^= 1;
        let read = Journal::parse(&bytes);
        assert!(read.torn);
        assert_eq!(read.records.len(), 1);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ops_survive_the_value_form() {
        for op in sample_ops() {
            assert_eq!(op_from_value(&op_to_value(&op)).unwrap(), op);
        }
        let nested = TxOp::Patch {
            target: TxTarget::Entity {
                entity: 3,
                component: "Transform".into(),
            },
            forward: Patch::new(vec![mer_reflect::PatchOp::Set {
                path: FieldPath::root().field("translation").index(1),
                value: Value::F32(2.5),
            }]),
            inverse: Patch::new(vec![mer_reflect::PatchOp::Set {
                path: FieldPath::root().field("translation").index(1),
                value: Value::F32(0.0),
            }]),
        };
        assert_eq!(op_from_value(&op_to_value(&nested)).unwrap(), nested);
        assert!(op_from_value(&Value::I32(1)).is_err());
    }

    #[test]
    fn prune_keeps_the_newest_sessions() {
        let dir = std::env::temp_dir().join(format!(
            "mer_editor_core_prune_{}_{}",
            std::process::id(),
            now_ms()
        ));
        let journals = dir.join(JOURNAL_DIR);
        fs::create_dir_all(&journals).unwrap();
        for name in ["0001-1.mtj", "0002-1.mtj", "0003-1.mtj", "notes.txt"] {
            fs::write(journals.join(name), b"").unwrap();
        }
        assert_eq!(Journal::prune(&dir, 2), 1);
        assert!(!journals.join("0001-1.mtj").exists());
        assert!(journals.join("0003-1.mtj").exists());
        assert!(journals.join("notes.txt").exists());
        fs::remove_dir_all(&dir).ok();
    }
}
