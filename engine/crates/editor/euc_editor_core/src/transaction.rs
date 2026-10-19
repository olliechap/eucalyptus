//! Transactions: every edit as field-level patches with their inverses, on per-document undo
//! stacks.
//!
//! A command's edits land in one [`Transaction`]. [`TransactionManager`] keeps, for every
//! document and author, an undo stack and a redo stack. Undo is author-scoped (EDSHELL-D9): a
//! person's `Ctrl Z` takes back their own last step, never an agent's or a collaborator's. When
//! someone else has since changed the same values, the step cannot simply be taken back, so the
//! undo is recorded as a new transaction that puts the old values back, visible to everyone.
//!
//! - **Merge keys**: commits with the same key, author and document within the merge window
//!   (`editor.tx_merge_window_ms`, 500 ms) of the last one become one step, so a slider drag is
//!   one undo.
//! - **Groups**: an agent run's transactions share a group, undone in one call.
//! - **Staged**: an agent's transactions wait for review. They are applied, so they show, but sit
//!   outside the undo stacks until a person accepts them; rejecting takes them back.
//! - **Remote**: [`TransactionManager::apply_remote`] applies a collaborator's transaction and
//!   records it, outside the local stacks.
//! - **Budget**: undo history is capped by memory (`editor.undo_budget_mb`); the oldest steps
//!   drop off the bottom of the stacks and stay in the journal.
//!
//! The manager never reads the world itself. It goes through a [`TxStore`], which the studio,
//! the world editor and tests implement.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use euc_reflect::{Patch, Path, Value};
use serde::{Deserialize, Serialize};

use crate::error::EditorError;
use crate::ids::{Author, DocumentId, ParticipantId, TxGroupId, TxId};
use crate::journal::{Journal, JournalRecord};

/// What a patch applies to. JSON tags each with `kind`:
/// `{"kind": "setting", "key": "editor.max_fps"}`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TxTarget {
    /// One component of an entity, by the entity's GUID.
    Entity { entity: u64, component: String },
    /// An asset's data, by its id or project path.
    Asset { id: String },
    /// A setting's saved value; `game` names the game for game settings.
    Setting {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<String>,
    },
}

impl TxTarget {
    pub fn asset(id: impl Into<String>) -> Self {
        Self::Asset { id: id.into() }
    }

    pub fn setting(key: impl Into<String>, game: Option<String>) -> Self {
        Self::Setting {
            key: key.into(),
            game,
        }
    }
}

impl fmt::Display for TxTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TxTarget::Entity { entity, component } => write!(f, "entity {entity} {component}"),
            TxTarget::Asset { id } => write!(f, "asset {id}"),
            TxTarget::Setting { key, game: None } => write!(f, "setting {key}"),
            TxTarget::Setting {
                key,
                game: Some(game),
            } => write!(f, "setting {key} in {game}"),
        }
    }
}

/// One undoable change.
#[derive(Clone, Debug, PartialEq)]
pub enum TxOp {
    /// A patch to a target, and the patch that undoes it.
    Patch {
        target: TxTarget,
        forward: Patch,
        inverse: Patch,
    },
    /// Entities created from a snapshot; undo removes them.
    Spawn {
        entities: Vec<u64>,
        snapshot: Value,
    },
    /// Entities removed, with a snapshot that brings them back with the same ids.
    Despawn {
        entities: Vec<u64>,
        snapshot: Value,
    },
    AssetCreate {
        id: String,
        content: Value,
    },
    AssetDelete {
        id: String,
        backup: Value,
    },
    AssetRename {
        id: String,
        from: String,
        to: String,
    },
}

/// Where transactions read and write. The studio, the world editor and tests implement it.
pub trait TxStore {
    /// The target's current value.
    fn read(&self, target: &TxTarget) -> Result<Value, EditorError>;
    /// Replaces the target's value. A store may store a canonical form; callers read it back.
    fn write(&mut self, target: &TxTarget, value: Value) -> Result<(), EditorError>;

    /// A snapshot of entities, for despawn and its undo.
    fn snapshot(&self, _entities: &[u64]) -> Result<Value, EditorError> {
        Err(unsupported("entities"))
    }
    fn spawn(&mut self, _entities: &[u64], _snapshot: &Value) -> Result<(), EditorError> {
        Err(unsupported("entities"))
    }
    fn despawn(&mut self, _entities: &[u64]) -> Result<(), EditorError> {
        Err(unsupported("entities"))
    }
    fn create_asset(&mut self, _id: &str, _content: &Value) -> Result<(), EditorError> {
        Err(unsupported("assets"))
    }
    fn delete_asset(&mut self, _id: &str) -> Result<(), EditorError> {
        Err(unsupported("assets"))
    }
    fn rename_asset(&mut self, _id: &str, _to: &str) -> Result<(), EditorError> {
        Err(unsupported("assets"))
    }
}

fn unsupported(what: &str) -> EditorError {
    EditorError::Store(format!("this editor does not hold {what} yet"))
}

/// What an op touches, kept after its ops are dropped, to tell when two changes meet.
#[derive(Clone, Debug, PartialEq)]
enum Touch {
    Path(TxTarget, Path),
    Entity(u64),
    Asset(String),
}

impl Touch {
    fn overlaps(&self, other: &Touch) -> bool {
        match (self, other) {
            (Touch::Path(a, p), Touch::Path(b, q)) => a == b && p.overlaps(q),
            (Touch::Path(TxTarget::Entity { entity, .. }, _), Touch::Entity(e))
            | (Touch::Entity(e), Touch::Path(TxTarget::Entity { entity, .. }, _)) => entity == e,
            (Touch::Path(TxTarget::Asset { id }, _), Touch::Asset(a))
            | (Touch::Asset(a), Touch::Path(TxTarget::Asset { id }, _)) => id == a,
            (Touch::Entity(a), Touch::Entity(b)) => a == b,
            (Touch::Asset(a), Touch::Asset(b)) => a == b,
            _ => false,
        }
    }
}

/// Everything `ops` touch, without repeats.
fn touches(ops: &[TxOp]) -> Vec<Touch> {
    let mut all: Vec<Touch> = Vec::new();
    for touch in ops.iter().flat_map(TxOp::touches) {
        if !all.contains(&touch) {
            all.push(touch);
        }
    }
    all
}

fn meet(a: &[Touch], b: &[Touch]) -> bool {
    a.iter()
        .any(|mine| b.iter().any(|theirs| mine.overlaps(theirs)))
}

impl TxOp {
    /// Applies the op forward, or its inverse.
    pub fn apply(&self, store: &mut dyn TxStore, forward: bool) -> Result<(), EditorError> {
        match (self, forward) {
            (
                TxOp::Patch {
                    target,
                    forward: f,
                    inverse,
                },
                dir,
            ) => {
                let patch = if dir { f } else { inverse };
                let mut value = store.read(target)?;
                patch
                    .apply(&mut value)
                    .map_err(|error| EditorError::Store(format!("{target}: {error}")))?;
                store.write(target, value)
            }
            (TxOp::Spawn { entities, snapshot }, true)
            | (TxOp::Despawn { entities, snapshot }, false) => store.spawn(entities, snapshot),
            (TxOp::Spawn { entities, .. }, false) | (TxOp::Despawn { entities, .. }, true) => {
                store.despawn(entities)
            }
            (TxOp::AssetCreate { id, content }, true)
            | (
                TxOp::AssetDelete {
                    id,
                    backup: content,
                },
                false,
            ) => store.create_asset(id, content),
            (TxOp::AssetCreate { id, .. }, false) | (TxOp::AssetDelete { id, .. }, true) => {
                store.delete_asset(id)
            }
            (TxOp::AssetRename { id, to, .. }, true) => store.rename_asset(id, to),
            (TxOp::AssetRename { id, from, .. }, false) => store.rename_asset(id, from),
        }
    }

    fn touches(&self) -> Vec<Touch> {
        match self {
            TxOp::Patch {
                target,
                forward,
                inverse,
            } => forward
                .paths()
                .chain(inverse.paths())
                .map(|path| Touch::Path(target.clone(), path.clone()))
                .collect(),
            TxOp::Spawn { entities, .. } | TxOp::Despawn { entities, .. } => {
                entities.iter().map(|e| Touch::Entity(*e)).collect()
            }
            TxOp::AssetCreate { id, .. }
            | TxOp::AssetDelete { id, .. }
            | TxOp::AssetRename { id, .. } => vec![Touch::Asset(id.clone())],
        }
    }

    /// True when the two ops change the same value, so their order matters.
    pub fn overlaps(&self, other: &TxOp) -> bool {
        meet(&self.touches(), &other.touches())
    }

    /// Roughly what the op keeps in memory, for the undo budget.
    pub fn bytes(&self) -> usize {
        let value = |value: &Value| euc_reflect::to_binary(value).len();
        64 + match self {
            TxOp::Patch {
                forward, inverse, ..
            } => value(&forward.to_value()) + value(&inverse.to_value()),
            TxOp::Spawn { snapshot, .. } | TxOp::Despawn { snapshot, .. } => value(snapshot),
            TxOp::AssetCreate { content, .. } => value(content),
            TxOp::AssetDelete { backup, .. } => value(backup),
            TxOp::AssetRename { from, to, .. } => from.len() + to.len(),
        }
    }

    /// One line for people: `setting editor.max_fps /`.
    pub fn describe(&self) -> String {
        match self {
            TxOp::Patch {
                target, forward, ..
            } => {
                let paths: Vec<String> = forward.paths().map(Path::to_string).collect();
                if paths.iter().all(|p| p == "/") {
                    target.to_string()
                } else {
                    format!("{target} {}", paths.join(", "))
                }
            }
            TxOp::Spawn { entities, .. } => format!("spawn {} entities", entities.len()),
            TxOp::Despawn { entities, .. } => format!("despawn {} entities", entities.len()),
            TxOp::AssetCreate { id, .. } => format!("create asset {id}"),
            TxOp::AssetDelete { id, .. } => format!("delete asset {id}"),
            TxOp::AssetRename { from, to, .. } => format!("rename asset {from} to {to}"),
        }
    }
}

/// Where a transaction stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TxState {
    /// Applied, and on its author's undo stack unless older than the undo memory keeps.
    Done,
    /// Taken back, and on its author's redo stack until they make a new change.
    Undone,
    /// Applied and waiting for a person to accept or reject it.
    Staged,
    /// Staged, then rejected and taken back.
    Rejected,
    /// Taken back by a later transaction, because someone else had changed the same values.
    Superseded,
    /// Applied by a command that cannot be undone.
    Permanent,
}

impl TxState {
    /// True while the transaction's changes are in the store. A superseded transaction's
    /// changes were taken back by the transaction that replaced it.
    pub fn applied(self) -> bool {
        matches!(self, TxState::Done | TxState::Staged | TxState::Permanent)
    }

    pub fn label(self) -> &'static str {
        match self {
            TxState::Done => "Done",
            TxState::Undone => "Undone",
            TxState::Staged => "Waiting for review",
            TxState::Rejected => "Rejected",
            TxState::Superseded => "Put back",
            TxState::Permanent => "Cannot be undone",
        }
    }
}

/// One undoable unit: a command's edits.
#[derive(Clone, Debug)]
pub struct Transaction {
    pub id: TxId,
    pub label: String,
    pub author: Author,
    pub document: DocumentId,
    /// Empty once the transaction left every stack, or the undo memory dropped it.
    pub ops: Vec<TxOp>,
    pub merge_key: Option<u64>,
    pub group: Option<TxGroupId>,
    /// Unix milliseconds of the commit, and of the last commit merged into it.
    pub time_ms: u64,
    pub last_ms: u64,
    /// How many later commits merged into this one.
    pub merged: u32,
    pub state: TxState,
    /// Applied from another participant's editor.
    pub remote: bool,
    /// Where the transaction sits in the order of events, to find what happened after it.
    seq: u64,
    /// The ops were dropped to keep undo memory within budget.
    evicted: bool,
    bytes: usize,
    /// A one-line list of what changed, up to four lines, kept after the ops are gone.
    targets: Vec<String>,
    op_count: usize,
    /// What the ops touched, kept after the ops are gone to spot later conflicts.
    touched: Vec<Touch>,
}

impl Transaction {
    /// A transaction from another editor, to pass to [`TransactionManager::apply_remote`].
    pub fn remote(
        label: impl Into<String>,
        author: Author,
        document: DocumentId,
        ops: Vec<TxOp>,
    ) -> Self {
        let mut tx = Self::new(label.into(), author, document, ops, 0);
        tx.remote = true;
        tx
    }

    fn new(label: String, author: Author, document: DocumentId, ops: Vec<TxOp>, now: u64) -> Self {
        let targets = ops.iter().take(4).map(TxOp::describe).collect();
        let touched = touches(&ops);
        let op_count = ops.len();
        Self {
            id: TxId(0),
            label,
            author,
            document,
            ops,
            merge_key: None,
            group: None,
            time_ms: now,
            last_ms: now,
            merged: 0,
            state: TxState::Done,
            remote: false,
            seq: 0,
            evicted: false,
            bytes: 0,
            targets,
            op_count,
            touched,
        }
    }

    pub fn summary(&self) -> TransactionSummary {
        TransactionSummary {
            id: self.id,
            label: self.label.clone(),
            author: self.author.clone(),
            document: self.document.clone(),
            time_ms: self.time_ms,
            last_ms: self.last_ms,
            state: self.state,
            ops: self.op_count,
            merged: self.merged,
            group: self.group,
            remote: self.remote,
            evicted: self.evicted,
            targets: self.targets.clone(),
        }
    }
}

/// A transaction as the history lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TransactionSummary {
    pub id: TxId,
    pub label: String,
    pub author: Author,
    pub document: DocumentId,
    pub time_ms: u64,
    pub last_ms: u64,
    pub state: TxState,
    pub ops: usize,
    pub merged: u32,
    pub group: Option<TxGroupId>,
    pub remote: bool,
    /// Older than the undo memory keeps, so it can no longer be undone.
    pub evicted: bool,
    /// What it changed, up to four lines.
    pub targets: Vec<String>,
}

/// Which transactions [`TransactionManager::history`] lists.
#[derive(Clone, Debug, Default)]
pub struct HistoryFilter {
    pub document: Option<DocumentId>,
    pub author: Option<ParticipantId>,
    /// Only transactions committed at or after this Unix time in milliseconds.
    pub since_ms: Option<u64>,
    /// At most this many, newest first.
    pub limit: Option<usize>,
}

/// Staged transactions waiting for review, by group.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StagedGroup {
    pub group: TxGroupId,
    pub author: Author,
    pub transactions: Vec<TransactionSummary>,
}

/// What an undo or redo did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoOutcome {
    /// The step was taken back (or redone) as it was.
    Applied(TxId),
    /// Someone else had changed the same values since, so a new transaction put the old values
    /// back: `original` is now [`TxState::Superseded`], `new` is the change everyone sees.
    Replaced { original: TxId, new: TxId },
}

impl UndoOutcome {
    /// The transaction the person now sees at the top of the history.
    pub fn id(self) -> TxId {
        match self {
            UndoOutcome::Applied(id) => id,
            UndoOutcome::Replaced { new, .. } => new,
        }
    }
}

/// Something that happened to the history, for panels that follow it.
#[derive(Clone, Debug, PartialEq)]
pub enum TxEvent {
    Committed(TxId),
    Merged(TxId),
    Undone(TxId),
    Redone(TxId),
    Accepted(TxId),
    Rejected(TxId),
    Remote(TxId),
}

/// Where the time comes from: the system clock, or a manual one for tests.
#[derive(Clone, Debug, Default)]
pub enum Clock {
    #[default]
    System,
    Manual(Arc<AtomicU64>),
}

impl Clock {
    /// A manual clock at `start_ms`, and the handle that moves it.
    pub fn manual(start_ms: u64) -> (Clock, Arc<AtomicU64>) {
        let at = Arc::new(AtomicU64::new(start_ms));
        (Clock::Manual(Arc::clone(&at)), at)
    }

    pub fn now_ms(&self) -> u64 {
        match self {
            Clock::System => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_millis() as u64),
            Clock::Manual(at) => at.load(Ordering::Relaxed),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Stack {
    undo: Vec<TxId>,
    redo: Vec<TxId>,
}

/// Every document's undo and redo stacks, the staged transactions and the history.
pub struct TransactionManager {
    txs: BTreeMap<TxId, Transaction>,
    /// Every kept transaction in commit order, oldest first.
    order: Vec<TxId>,
    stacks: BTreeMap<(DocumentId, ParticipantId), Stack>,
    staged: Vec<TxId>,
    runs: BTreeMap<String, TxGroupId>,
    next_id: u64,
    next_group: u64,
    seq: u64,
    merge_window_ms: u64,
    budget_bytes: usize,
    used_bytes: usize,
    history_cap: usize,
    clock: Clock,
    journal: Option<Journal>,
    events: Vec<TxEvent>,
}

impl Default for TransactionManager {
    fn default() -> Self {
        Self::new()
    }
}

/// The merge window when no setting says otherwise: `editor.tx_merge_window_ms`.
pub const DEFAULT_MERGE_WINDOW_MS: u64 = 500;
/// The undo memory when no setting says otherwise: `editor.undo_budget_mb`.
pub const DEFAULT_UNDO_BUDGET_MB: u64 = 512;

impl TransactionManager {
    pub fn new() -> Self {
        Self {
            txs: BTreeMap::new(),
            order: Vec::new(),
            stacks: BTreeMap::new(),
            staged: Vec::new(),
            runs: BTreeMap::new(),
            next_id: 1,
            next_group: 1,
            seq: 0,
            merge_window_ms: DEFAULT_MERGE_WINDOW_MS,
            budget_bytes: (DEFAULT_UNDO_BUDGET_MB as usize) << 20,
            used_bytes: 0,
            history_cap: 10_000,
            clock: Clock::System,
            journal: None,
            events: Vec::new(),
        }
    }

    /// Commits with the same merge key closer together than this become one step.
    pub fn set_merge_window_ms(&mut self, ms: u64) {
        self.merge_window_ms = ms;
    }

    pub fn merge_window_ms(&self) -> u64 {
        self.merge_window_ms
    }

    /// How much memory undo history may keep. Older steps drop off the bottom of the stacks.
    pub fn set_undo_budget_bytes(&mut self, bytes: usize) {
        self.budget_bytes = bytes;
        self.enforce_budget();
    }

    /// Memory the stacks and staged transactions keep now, roughly.
    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// How many transactions the history keeps. Older ones are forgotten once they are on no
    /// stack.
    pub fn set_history_cap(&mut self, cap: usize) {
        self.history_cap = cap.max(1);
    }

    /// Appends every commit, undo and redo to `journal`.
    pub fn set_journal(&mut self, journal: Journal) {
        self.journal = Some(journal);
    }

    pub fn journal(&self) -> Option<&Journal> {
        self.journal.as_ref()
    }

    /// Starts a transaction. Push the ops already applied to the store, then commit.
    pub fn begin(
        &mut self,
        label: impl Into<String>,
        author: Author,
        document: DocumentId,
    ) -> TxBuilder<'_> {
        TxBuilder {
            manager: self,
            label: label.into(),
            author,
            document,
            ops: Vec::new(),
            merge_key: None,
            group: None,
            staged: false,
            permanent: false,
        }
    }

    /// The group every transaction of an agent run shares.
    pub fn group_for_run(&mut self, run: &str) -> TxGroupId {
        if let Some(group) = self.runs.get(run) {
            return *group;
        }
        let group = self.new_group();
        self.runs.insert(run.to_string(), group);
        group
    }

    /// A fresh group id.
    pub fn new_group(&mut self) -> TxGroupId {
        let group = TxGroupId(self.next_group);
        self.next_group += 1;
        group
    }

    pub fn get(&self, id: TxId) -> Option<&Transaction> {
        self.txs.get(&id)
    }

    /// Events since the last call, oldest first.
    pub fn take_events(&mut self) -> Vec<TxEvent> {
        std::mem::take(&mut self.events)
    }

    /// The step `who`'s undo would take back in `document`.
    pub fn next_undo(&self, document: &DocumentId, who: ParticipantId) -> Option<&Transaction> {
        let stack = self.stacks.get(&(document.clone(), who))?;
        stack.undo.last().and_then(|id| self.txs.get(id))
    }

    /// The step `who`'s redo would apply again in `document`.
    pub fn next_redo(&self, document: &DocumentId, who: ParticipantId) -> Option<&Transaction> {
        let stack = self.stacks.get(&(document.clone(), who))?;
        stack.redo.last().and_then(|id| self.txs.get(id))
    }

    /// Transactions newest first.
    pub fn history(&self, filter: &HistoryFilter) -> Vec<TransactionSummary> {
        let limit = filter.limit.unwrap_or(usize::MAX);
        self.order
            .iter()
            .rev()
            .filter_map(|id| self.txs.get(id))
            .filter(|tx| filter.document.as_ref().is_none_or(|d| *d == tx.document))
            .filter(|tx| filter.author.is_none_or(|a| a == tx.author.id))
            .filter(|tx| filter.since_ms.is_none_or(|since| tx.time_ms >= since))
            .take(limit)
            .map(Transaction::summary)
            .collect()
    }

    /// Staged transactions by group, oldest group first.
    pub fn staged_groups(&self) -> Vec<StagedGroup> {
        let mut groups: Vec<StagedGroup> = Vec::new();
        for id in &self.staged {
            let Some(tx) = self.txs.get(id) else {
                continue;
            };
            let group = tx.group.unwrap_or(TxGroupId(0));
            match groups.iter_mut().find(|g| g.group == group) {
                Some(found) => found.transactions.push(tx.summary()),
                None => groups.push(StagedGroup {
                    group,
                    author: tx.author.clone(),
                    transactions: vec![tx.summary()],
                }),
            }
        }
        groups
    }

    /// The ops of a staged group's transactions, for review.
    pub fn staged_ops(&self, group: TxGroupId) -> Vec<(TransactionSummary, Vec<TxOp>)> {
        self.staged
            .iter()
            .filter_map(|id| self.txs.get(id))
            .filter(|tx| tx.group == Some(group))
            .map(|tx| (tx.summary(), tx.ops.clone()))
            .collect()
    }

    fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn stack(&mut self, document: &DocumentId, who: ParticipantId) -> &mut Stack {
        self.stacks.entry((document.clone(), who)).or_default()
    }

    fn record(&mut self, record: JournalRecord) {
        if let Some(journal) = &mut self.journal {
            if let Err(error) = journal.append(&record) {
                tracing::warn!(target: "euc.editor.journal", %error, "The undo journal could not be written");
            }
        }
    }

    fn commit(&mut self, mut pending: Pending) -> Result<TxId, EditorError> {
        if pending.ops.is_empty() {
            return Err(EditorError::NothingChanged);
        }
        let now = self.now();
        // An agent run's transactions share its group; staged work always has one.
        pending.group = match (pending.group, &pending.author.agent_run) {
            (Some(group), _) => Some(group),
            (None, Some(run)) => {
                let run = run.clone();
                Some(self.group_for_run(&run))
            }
            (None, None) if pending.staged => Some(self.new_group()),
            (None, None) => None,
        };
        if let Some(id) = self.try_merge(&pending, now) {
            return Ok(id);
        }
        let id = TxId(self.next_id);
        self.next_id += 1;
        let mut tx = Transaction::new(
            pending.label,
            pending.author,
            pending.document,
            pending.ops,
            now,
        );
        tx.id = id;
        tx.merge_key = pending.merge_key;
        tx.group = pending.group;
        tx.seq = self.next_seq();
        tx.bytes = tx.ops.iter().map(TxOp::bytes).sum();
        tx.state = if pending.staged {
            TxState::Staged
        } else if pending.permanent {
            TxState::Permanent
        } else {
            TxState::Done
        };
        let (document, who) = (tx.document.clone(), tx.author.id);
        self.record(JournalRecord::commit(&tx));
        match tx.state {
            TxState::Staged => {
                self.used_bytes += tx.bytes;
                self.staged.push(id);
            }
            TxState::Done => {
                self.used_bytes += tx.bytes;
                // A new step ends what could be redone.
                let redo = std::mem::take(&mut self.stack(&document, who).redo);
                self.stack(&document, who).undo.push(id);
                for old in redo {
                    self.free(old);
                }
            }
            _ => {
                tx.ops.clear();
                tx.bytes = 0;
            }
        }
        self.txs.insert(id, tx);
        self.order.push(id);
        self.events.push(TxEvent::Committed(id));
        self.enforce_budget();
        self.trim_history();
        Ok(id)
    }

    /// Folds `pending` into the top of its stack when the merge rules allow.
    fn try_merge(&mut self, pending: &Pending, now: u64) -> Option<TxId> {
        let key = pending.merge_key?;
        if pending.staged || pending.permanent {
            return None;
        }
        let stack = self
            .stacks
            .get(&(pending.document.clone(), pending.author.id))?;
        if !stack.redo.is_empty() {
            return None;
        }
        let top = *stack.undo.last()?;
        let window = self.merge_window_ms;
        let tx = self.txs.get_mut(&top)?;
        let fits = tx.merge_key == Some(key)
            && tx.state == TxState::Done
            && !tx.evicted
            && tx.group == pending.group
            && now.saturating_sub(tx.last_ms) <= window;
        if !fits {
            return None;
        }
        let before = tx.bytes;
        tx.ops = merge_ops(std::mem::take(&mut tx.ops), pending.ops.clone());
        tx.bytes = tx.ops.iter().map(TxOp::bytes).sum();
        let after = tx.bytes;
        tx.targets = tx.ops.iter().take(4).map(TxOp::describe).collect();
        tx.op_count = tx.ops.len();
        tx.touched = touches(&tx.ops);
        tx.last_ms = now;
        tx.merged += 1;
        tx.label = pending.label.clone();
        let record = JournalRecord::merge(tx, &pending.ops);
        self.used_bytes = self.used_bytes.saturating_sub(before) + after;
        self.record(record);
        self.events.push(TxEvent::Merged(top));
        self.enforce_budget();
        Some(top)
    }

    /// Takes back `who`'s last step in `document`.
    pub fn undo(
        &mut self,
        document: &DocumentId,
        who: ParticipantId,
        store: &mut dyn TxStore,
    ) -> Result<UndoOutcome, EditorError> {
        self.step(document, who, store, false)
    }

    /// Applies `who`'s last undone step in `document` again.
    pub fn redo(
        &mut self,
        document: &DocumentId,
        who: ParticipantId,
        store: &mut dyn TxStore,
    ) -> Result<UndoOutcome, EditorError> {
        self.step(document, who, store, true)
    }

    fn step(
        &mut self,
        document: &DocumentId,
        who: ParticipantId,
        store: &mut dyn TxStore,
        redo: bool,
    ) -> Result<UndoOutcome, EditorError> {
        let top = self.stacks.get(&(document.clone(), who)).and_then(|stack| {
            if redo {
                stack.redo.last().copied()
            } else {
                stack.undo.last().copied()
            }
        });
        let Some(id) = top else {
            return Err(if redo {
                EditorError::NothingToRedo(document.clone())
            } else {
                EditorError::NothingToUndo(document.clone())
            });
        };
        let tx = self.txs.get(&id).ok_or(EditorError::UnknownTx(id))?;
        let (seq, ops) = (tx.seq, tx.ops.clone());
        let clash = self.overlapping_since(seq, &tx.touched, &[id], Some((document, who)));
        let outcome = if clash.is_empty() {
            apply_ops(store, &ops, redo)?;
            let seq = self.next_seq();
            if let Some(tx) = self.txs.get_mut(&id) {
                tx.state = if redo { TxState::Done } else { TxState::Undone };
                tx.seq = seq;
                // Only the step just committed takes merges; a step undone or redone is closed.
                tx.merge_key = None;
            }
            let stack = self.stack(document, who);
            if redo {
                stack.redo.pop();
                stack.undo.push(id);
            } else {
                stack.undo.pop();
                stack.redo.push(id);
            }
            let kind = if redo { "redo" } else { "undo" };
            self.record(JournalRecord::event(kind, id));
            self.events.push(if redo {
                TxEvent::Redone(id)
            } else {
                TxEvent::Undone(id)
            });
            UndoOutcome::Applied(id)
        } else {
            let new = self.replace(id, redo, store)?;
            let stack = self.stack(document, who);
            if redo {
                stack.redo.pop();
            } else {
                stack.undo.pop();
            }
            UndoOutcome::Replaced { original: id, new }
        };
        Ok(outcome)
    }

    /// Takes back every applied transaction of `group`, newest first: "undo everything this
    /// agent run did". Staged ones are rejected. Refuses, changing nothing, when someone outside
    /// the group has since changed the same values. Returns how many it took back.
    pub fn undo_group(
        &mut self,
        group: TxGroupId,
        store: &mut dyn TxStore,
    ) -> Result<usize, EditorError> {
        let members: Vec<TxId> = self
            .order
            .iter()
            .filter(|id| {
                self.txs.get(id).is_some_and(|tx| {
                    tx.group == Some(group)
                        && matches!(tx.state, TxState::Done | TxState::Staged)
                        && !tx.evicted
                })
            })
            .copied()
            .collect();
        if members.is_empty() {
            return Err(EditorError::UnknownGroup(group));
        }
        self.take_back(&members, store, TxState::Undone)?;
        Ok(members.len())
    }

    /// Accepts a staged group: its transactions join their authors' undo history.
    pub fn accept(&mut self, group: TxGroupId) -> Result<usize, EditorError> {
        let members: Vec<TxId> = self
            .staged
            .iter()
            .filter(|id| self.txs.get(id).is_some_and(|tx| tx.group == Some(group)))
            .copied()
            .collect();
        if members.is_empty() {
            return Err(EditorError::UnknownGroup(group));
        }
        for id in &members {
            let Some(tx) = self.txs.get_mut(id) else {
                continue;
            };
            tx.state = TxState::Done;
            let (document, who) = (tx.document.clone(), tx.author.id);
            self.stack(&document, who).undo.push(*id);
            self.record(JournalRecord::event("accept", *id));
            self.events.push(TxEvent::Accepted(*id));
        }
        self.staged.retain(|id| !members.contains(id));
        Ok(members.len())
    }

    /// Rejects a staged group: takes its transactions back, newest first. Refuses, changing
    /// nothing, when someone has since changed the same values.
    pub fn reject(
        &mut self,
        group: TxGroupId,
        store: &mut dyn TxStore,
    ) -> Result<usize, EditorError> {
        let members: Vec<TxId> = self
            .staged
            .iter()
            .filter(|id| self.txs.get(id).is_some_and(|tx| tx.group == Some(group)))
            .copied()
            .collect();
        if members.is_empty() {
            return Err(EditorError::UnknownGroup(group));
        }
        self.take_back(&members, store, TxState::Rejected)?;
        Ok(members.len())
    }

    /// Applies a collaborator's transaction and records it. It joins no local stack.
    pub fn apply_remote(
        &mut self,
        mut tx: Transaction,
        store: &mut dyn TxStore,
    ) -> Result<TxId, EditorError> {
        if tx.ops.is_empty() {
            return Err(EditorError::NothingChanged);
        }
        apply_ops(store, &tx.ops, true)?;
        let id = TxId(self.next_id);
        self.next_id += 1;
        let now = self.now();
        tx.id = id;
        tx.remote = true;
        tx.state = TxState::Done;
        tx.time_ms = now;
        tx.last_ms = now;
        tx.seq = self.next_seq();
        tx.targets = tx.ops.iter().take(4).map(TxOp::describe).collect();
        tx.op_count = tx.ops.len();
        tx.touched = touches(&tx.ops);
        self.record(JournalRecord::commit(&tx));
        // What it touched is kept to spot conflicts; the history keeps the summary.
        tx.ops.clear();
        tx.bytes = 0;
        self.txs.insert(id, tx);
        self.order.push(id);
        self.events.push(TxEvent::Remote(id));
        self.trim_history();
        Ok(id)
    }

    /// Takes back `members` (in commit order), newest first, after checking nobody outside them
    /// changed the same values since. Leaves them in `state`, off every stack.
    fn take_back(
        &mut self,
        members: &[TxId],
        store: &mut dyn TxStore,
        state: TxState,
    ) -> Result<(), EditorError> {
        for id in members {
            let tx = self.txs.get(id).ok_or(EditorError::UnknownTx(*id))?;
            let clash = self.overlapping_since(tx.seq, &tx.touched, members, None);
            if let Some(other) = clash.first().and_then(|other| self.txs.get(other)) {
                return Err(EditorError::Conflict(format!(
                    "{} changed the same values after \u{201c}{}\u{201d} ({}). Undo that first.",
                    other.author.name, tx.label, other.label
                )));
            }
        }
        let mut done: Vec<TxId> = Vec::new();
        for id in members.iter().rev() {
            let ops = self
                .txs
                .get(id)
                .map(|tx| tx.ops.clone())
                .unwrap_or_default();
            if let Err(error) = apply_ops(store, &ops, false) {
                // Put back the ones already taken back, so nothing is half done.
                for undone in done.iter().rev() {
                    let ops = self
                        .txs
                        .get(undone)
                        .map(|tx| tx.ops.clone())
                        .unwrap_or_default();
                    let _ = apply_ops(store, &ops, true);
                }
                return Err(error);
            }
            done.push(*id);
        }
        for id in members {
            let seq = self.next_seq();
            let Some(tx) = self.txs.get_mut(id) else {
                continue;
            };
            tx.state = state;
            tx.seq = seq;
            let (document, who) = (tx.document.clone(), tx.author.id);
            let stack = self.stack(&document, who);
            stack.undo.retain(|other| other != id);
            stack.redo.retain(|other| other != id);
            self.staged.retain(|other| other != id);
            self.free(*id);
            let kind = if state == TxState::Rejected {
                "reject"
            } else {
                "undo"
            };
            self.record(JournalRecord::event(kind, *id));
            self.events.push(if state == TxState::Rejected {
                TxEvent::Rejected(*id)
            } else {
                TxEvent::Undone(*id)
            });
        }
        Ok(())
    }

    /// Applied transactions after `seq`, other than `except`, that touch what `touched` does.
    /// With `stack`, that author's own steps in that document are left out: they sit on the
    /// same undo stack, in order.
    fn overlapping_since(
        &self,
        seq: u64,
        touched: &[Touch],
        except: &[TxId],
        stack: Option<(&DocumentId, ParticipantId)>,
    ) -> Vec<TxId> {
        self.txs
            .values()
            .filter(|tx| tx.seq > seq && tx.state.applied() && !except.contains(&tx.id))
            .filter(|tx| {
                !stack.is_some_and(|(document, who)| {
                    tx.state == TxState::Done
                        && !tx.remote
                        && tx.author.id == who
                        && tx.document == *document
                })
            })
            .filter(|tx| meet(touched, &tx.touched))
            .map(|tx| tx.id)
            .collect()
    }

    /// Records the undo (`redo == false`) or redo of `id` as a new transaction against what the
    /// store holds now, because someone else changed the same values in between.
    fn replace(
        &mut self,
        id: TxId,
        redo: bool,
        store: &mut dyn TxStore,
    ) -> Result<TxId, EditorError> {
        let original = self.txs.get(&id).ok_or(EditorError::UnknownTx(id))?.clone();
        let order: Vec<&TxOp> = if redo {
            original.ops.iter().collect()
        } else {
            original.ops.iter().rev().collect()
        };
        let mut ops = Vec::new();
        for op in order {
            let result = match op {
                TxOp::Patch {
                    target,
                    forward,
                    inverse,
                } => {
                    let patch = if redo { forward } else { inverse };
                    restore(store, target, patch)
                }
                other => other
                    .apply(store, redo)
                    .map(|()| Some(reversed(other, redo))),
            };
            match result {
                Ok(Some(op)) => ops.push(op),
                Ok(None) => {}
                Err(error) => {
                    let _ = apply_ops(store, &ops, false);
                    return Err(EditorError::Conflict(format!(
                        "\u{201c}{}\u{201d} cannot be {} because others changed the same values: {error}",
                        original.label,
                        if redo { "redone" } else { "undone" }
                    )));
                }
            }
        }
        let label = format!("{} {}", if redo { "Redo" } else { "Undo" }, original.label);
        let mut tx = Transaction::new(
            label,
            original.author.clone(),
            original.document.clone(),
            ops,
            self.now(),
        );
        let new = TxId(self.next_id);
        self.next_id += 1;
        tx.id = new;
        tx.seq = self.next_seq();
        tx.state = TxState::Permanent;
        self.record(JournalRecord::commit(&tx));
        tx.ops.clear();
        self.txs.insert(new, tx);
        self.order.push(new);
        if let Some(old) = self.txs.get_mut(&id) {
            old.state = TxState::Superseded;
        }
        self.free(id);
        self.events.push(TxEvent::Committed(new));
        self.trim_history();
        Ok(new)
    }

    /// Drops a transaction's ops once it is on no stack and not staged.
    fn free(&mut self, id: TxId) {
        if let Some(tx) = self.txs.get_mut(&id) {
            self.used_bytes = self.used_bytes.saturating_sub(tx.bytes);
            tx.bytes = 0;
            tx.ops.clear();
        }
    }

    /// Drops the oldest undo steps until the stacks fit the budget.
    fn enforce_budget(&mut self) {
        while self.used_bytes > self.budget_bytes {
            let oldest = self
                .stacks
                .iter()
                .filter_map(|(key, stack)| {
                    let id = *stack.undo.first()?;
                    Some((self.txs.get(&id)?.seq, key.clone(), id))
                })
                .min_by_key(|(seq, _, _)| *seq);
            let Some((_, key, id)) = oldest else {
                break;
            };
            if let Some(stack) = self.stacks.get_mut(&key) {
                stack.undo.remove(0);
            }
            self.free(id);
            if let Some(tx) = self.txs.get_mut(&id) {
                tx.evicted = true;
            }
            tracing::debug!(target: "euc.editor.undo", tx = id.0, "Dropped the oldest undo step to stay within the undo memory");
        }
    }

    /// Forgets the oldest transactions on no stack once the history is over its cap.
    fn trim_history(&mut self) {
        if self.order.len() <= self.history_cap {
            return;
        }
        let keep: std::collections::BTreeSet<TxId> = self
            .stacks
            .values()
            .flat_map(|stack| stack.undo.iter().chain(&stack.redo))
            .chain(&self.staged)
            .copied()
            .collect();
        let excess = self.order.len() - self.history_cap;
        let mut dropped = 0;
        let txs = &mut self.txs;
        self.order.retain(|id| {
            if dropped < excess && !keep.contains(id) {
                txs.remove(id);
                dropped += 1;
                false
            } else {
                true
            }
        });
    }
}

/// The op that undoes `op` once it has been applied in direction `forward`.
fn reversed(op: &TxOp, forward: bool) -> TxOp {
    match (op, forward) {
        (TxOp::Spawn { entities, snapshot }, false)
        | (TxOp::Despawn { entities, snapshot }, true) => TxOp::Despawn {
            entities: entities.clone(),
            snapshot: snapshot.clone(),
        },
        (TxOp::Spawn { entities, snapshot }, true)
        | (TxOp::Despawn { entities, snapshot }, false) => TxOp::Spawn {
            entities: entities.clone(),
            snapshot: snapshot.clone(),
        },
        (TxOp::AssetCreate { id, content }, false)
        | (
            TxOp::AssetDelete {
                id,
                backup: content,
            },
            true,
        ) => TxOp::AssetDelete {
            id: id.clone(),
            backup: content.clone(),
        },
        (TxOp::AssetCreate { id, content }, true)
        | (
            TxOp::AssetDelete {
                id,
                backup: content,
            },
            false,
        ) => TxOp::AssetCreate {
            id: id.clone(),
            content: content.clone(),
        },
        (TxOp::AssetRename { id, from, to }, true) => TxOp::AssetRename {
            id: id.clone(),
            from: from.clone(),
            to: to.clone(),
        },
        (TxOp::AssetRename { id, from, to }, false) => TxOp::AssetRename {
            id: id.clone(),
            from: to.clone(),
            to: from.clone(),
        },
        (patch @ TxOp::Patch { .. }, _) => patch.clone(),
    }
}

/// Applies `patch` to what `target` holds now and returns the op that records it.
fn restore(
    store: &mut dyn TxStore,
    target: &TxTarget,
    patch: &Patch,
) -> Result<Option<TxOp>, EditorError> {
    let now = store.read(target)?;
    let mut next = now.clone();
    patch
        .apply(&mut next)
        .map_err(|error| EditorError::Store(error.to_string()))?;
    store.write(target, next)?;
    let next = store.read(target)?;
    let forward = Patch::diff(&now, &next);
    if forward.is_empty() {
        return Ok(None);
    }
    Ok(Some(TxOp::Patch {
        target: target.clone(),
        inverse: Patch::diff(&next, &now),
        forward,
    }))
}

/// Applies ops in order (forward) or their inverses in reverse order. All or nothing: on an
/// error the ops already applied are put back.
pub(crate) fn apply_ops(
    store: &mut dyn TxStore,
    ops: &[TxOp],
    forward: bool,
) -> Result<(), EditorError> {
    let order: Vec<&TxOp> = if forward {
        ops.iter().collect()
    } else {
        ops.iter().rev().collect()
    };
    for (done, op) in order.iter().enumerate() {
        if let Err(error) = op.apply(store, forward) {
            for back in order[..done].iter().rev() {
                if let Err(again) = back.apply(store, !forward) {
                    tracing::error!(target: "euc.editor.undo", error = %again, "A partly applied step could not be put back");
                }
            }
            return Err(error);
        }
    }
    Ok(())
}

/// Merges a later commit's ops into an earlier one's. Sets on the same target compact, so a
/// long drag keeps one set per field; anything else is kept in order.
fn merge_ops(old: Vec<TxOp>, new: Vec<TxOp>) -> Vec<TxOp> {
    let only_sets = |ops: &[TxOp]| {
        ops.iter().all(|op| match op {
            TxOp::Patch {
                forward, inverse, ..
            } => forward
                .ops
                .iter()
                .chain(&inverse.ops)
                .all(|op| matches!(op, euc_reflect::PatchOp::Set { .. })),
            _ => false,
        })
    };
    if !only_sets(&old) || !only_sets(&new) {
        let mut ops = old;
        ops.extend(new);
        return ops;
    }
    let mut merged = old;
    for op in new {
        let TxOp::Patch {
            target,
            forward,
            inverse,
        } = op
        else {
            continue;
        };
        let found = merged.iter_mut().find_map(|existing| match existing {
            TxOp::Patch {
                target: t,
                forward: f,
                inverse: i,
            } if *t == target => Some((f, i)),
            _ => None,
        });
        match found {
            Some((old_forward, old_inverse)) => {
                // Forward: the old sets the new ones do not overwrite, then the new ones.
                let mut ops: Vec<_> = old_forward
                    .ops
                    .drain(..)
                    .filter(|a| !forward.paths().any(|b| a.path().starts_with(b)))
                    .collect();
                ops.extend(forward.ops);
                old_forward.ops = ops;
                // Inverse: the new inverse runs first, then the old one, which restores the
                // oldest values; drop new-inverse sets the old inverse overwrites.
                let mut ops: Vec<_> = inverse
                    .ops
                    .into_iter()
                    .filter(|a| !old_inverse.paths().any(|b| a.path().starts_with(b)))
                    .collect();
                ops.append(&mut old_inverse.ops);
                old_inverse.ops = ops;
            }
            None => merged.push(TxOp::Patch {
                target,
                forward,
                inverse,
            }),
        }
    }
    merged
}

struct Pending {
    label: String,
    author: Author,
    document: DocumentId,
    ops: Vec<TxOp>,
    merge_key: Option<u64>,
    group: Option<TxGroupId>,
    staged: bool,
    permanent: bool,
}

/// A transaction being built. Its ops are already applied to the store; committing records them.
pub struct TxBuilder<'a> {
    manager: &'a mut TransactionManager,
    label: String,
    author: Author,
    document: DocumentId,
    ops: Vec<TxOp>,
    merge_key: Option<u64>,
    group: Option<TxGroupId>,
    staged: bool,
    permanent: bool,
}

impl TxBuilder<'_> {
    /// Commits with this key close together become one step.
    pub fn merge_key(mut self, key: u64) -> Self {
        self.merge_key = Some(key);
        self
    }

    pub fn group(mut self, group: TxGroupId) -> Self {
        self.group = Some(group);
        self
    }

    /// Holds the transaction for review instead of putting it on the undo stack.
    pub fn staged(mut self) -> Self {
        self.staged = true;
        self
    }

    /// Records the transaction without an undo step, for commands that cannot be undone.
    pub fn permanent(mut self) -> Self {
        self.permanent = true;
        self
    }

    pub fn push(&mut self, op: TxOp) {
        self.ops.push(op);
    }

    pub fn extend(&mut self, ops: impl IntoIterator<Item = TxOp>) {
        self.ops.extend(ops);
    }

    /// Records the transaction. A transaction with no ops is an error, since nothing changed.
    pub fn commit(self) -> Result<TxId, EditorError> {
        let pending = Pending {
            label: self.label,
            author: self.author,
            document: self.document,
            ops: self.ops,
            merge_key: self.merge_key,
            group: self.group,
            staged: self.staged,
            permanent: self.permanent,
        };
        self.manager.commit(pending)
    }
}
