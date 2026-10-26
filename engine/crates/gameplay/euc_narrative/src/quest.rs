//! Missions (NARR-02): a mission's objectives and its [`QuestGraph`], cooked from a RON
//! [`QuestSource`] with a cycle check, and the [`MissionJournal`] that plays it.
//!
//! The graph is a DAG of latching nodes. A node arms when a predecessor latches along an enabled
//! edge, then latches on the event its predicate names (objectives count events up to their
//! need); gates latch on their predecessors; checkpoints and ends latch as soon as they arm. The
//! journal keeps a dirty queue: an event touches only the armed nodes that subscribed to it, and
//! a latch dirties only its successors, popped in topological order so a gate is weighed once.
//! An event nobody subscribed to costs one index lookup.
//!
//! Effects are a closed enum, written out on the event that latches their node, in node-id
//! order. The journal applies none of them: gameplay, world partition and the sequencer read
//! them as events.
//!
//! Reaching a checkpoint keeps a snapshot of the journal as it stood when the checkpoint latched;
//! [`MissionJournal::restore`] rewinds to it and plays on from there. The journal saves as a
//! versioned blob ([`MissionJournal::to_save_bytes`]) that gameplay's save files carry
//! ([`crate::save`]).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt;

use euc_asset_db::AssetId;
use euc_math::StreamId;
use euc_reflect::LocKey;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::NarrativeError;

/// The quest source format this build reads.
pub const QUEST_VERSION: u16 = 1;
/// The cooked `.mqst` format this build reads.
pub const MQST_VERSION: u16 = 1;
const MQST_MAGIC: &[u8; 4] = b"MQST";
/// The saved journal format this build reads.
pub const JOURNAL_VERSION: u16 = 1;
const JOURNAL_MAGIC: &[u8; 4] = b"MJNL";

pub type MissionId = AssetId;
pub type ObjectiveId = u32;
pub type ChoiceId = u32;
pub type NodeId = u32;
pub type CheckpointId = u32;

/// A name a quest refers to: a trigger volume, an item, a tag, a sequence, a data layer. The
/// 64-bit hash of the name; sources may write the name or the number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QuestKey(pub u64);

impl QuestKey {
    pub const fn from_name(name: &str) -> Self {
        Self(StreamId::from_name(name).0)
    }
}

impl Serialize for QuestKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for QuestKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct KeyVisitor;
        impl Visitor<'_> for KeyVisitor {
            type Value = QuestKey;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a name or a 64-bit key")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<QuestKey, E> {
                Ok(QuestKey::from_name(v))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<QuestKey, E> {
                Ok(QuestKey(v))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<QuestKey, E> {
                u64::try_from(v)
                    .map(QuestKey)
                    .map_err(|_| E::custom("negative key"))
            }
        }
        d.deserialize_any(KeyVisitor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MissionState {
    Inactive,
    Active,
    Succeeded,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ObjectiveState {
    Hidden,
    Active,
    Complete,
    Failed,
}

/// What a failed mission does. The journal records it; retry is NARR-03 and GAME-11.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailurePolicy {
    /// Retry from the last checkpoint.
    #[default]
    Checkpoint,
    /// Retry from the start.
    Restart,
    /// No retry.
    Abandon,
}

/// A mission, as gameplay sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Mission {
    pub id: MissionId,
    pub title: LocKey,
    /// The data layer the mission's content lives on.
    pub layer: Option<QuestKey>,
    pub failure: FailurePolicy,
    pub state: MissionState,
}

/// An objective as authored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObjectiveDef {
    pub id: ObjectiveId,
    pub text: LocKey,
    /// Events to count before it completes; 1 for a one-shot objective.
    #[serde(default = "one")]
    pub need: u16,
    #[serde(default)]
    pub optional: bool,
}

fn one() -> u16 {
    1
}

/// An objective's progress in the journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Objective {
    pub id: ObjectiveId,
    pub text: LocKey,
    pub state: ObjectiveState,
    pub count: u16,
    pub need: u16,
    pub optional: bool,
}

/// What a node waits for. Matches the [`QuestEvent`] of the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Predicate {
    /// A trigger volume entered.
    Overlap(QuestKey),
    /// An interaction prompt used.
    Interact(QuestKey),
    /// The player holds at least `at_least` of an item. An objective counts the held amount
    /// against its need instead.
    Item { item: QuestKey, at_least: u32 },
    /// A time-of-day window opened.
    Clock(QuestKey),
    /// The weather turned to a state.
    Weather(QuestKey),
    /// A conversation finished.
    DialogueFinished(QuestKey),
    /// Any other gameplay event, by name.
    Event(QuestKey),
}

/// Something that happened in the world, fed to [`MissionJournal::apply_event`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestEvent {
    /// Starts the mission: latches the start node.
    Start,
    Overlap(QuestKey),
    Interact(QuestKey),
    /// The player now holds `count` of an item.
    Item {
        item: QuestKey,
        count: u32,
    },
    Clock(QuestKey),
    Weather(QuestKey),
    DialogueFinished(QuestKey),
    Event(QuestKey),
    /// The player answered a branch.
    Chose {
        choice: ChoiceId,
        option: u32,
    },
}

impl euc_ecs::Event for QuestEvent {}

/// The closed set of things a mission does to the world, raised when their node latches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestEffect {
    /// Through gameplay's authority-only `Inventories::give`.
    GiveItem {
        item: QuestKey,
        count: u32,
    },
    SetTag {
        tag: QuestKey,
        on: bool,
    },
    StartSequence(QuestKey),
    /// A population override, by name.
    PushOverride(QuestKey),
    SetLayer {
        layer: QuestKey,
        loaded: bool,
    },
    /// The journal reached a checkpoint; gameplay writes the save.
    Checkpoint(CheckpointId),
    FailMission,
}

impl euc_ecs::Event for QuestEffect {}

/// How a gate weighs its predecessors' edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gate {
    All,
    Any,
    /// At least `n` of them.
    Count(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestNodeKind {
    /// Latches on [`QuestEvent::Start`]. Exactly one per graph.
    Start,
    /// Shows the objective when it arms; latches when its count reaches the need.
    Objective {
        objective: ObjectiveId,
        on: Predicate,
    },
    /// Latches on its predicate.
    Trigger { on: Predicate },
    /// Latches when enough incoming edges come from latched nodes.
    Gate(Gate),
    /// Latches on [`QuestEvent::Chose`] for its choice; option `i` follows its `i`th outgoing
    /// edge (in source order) and disables the others.
    Branch { choice: ChoiceId },
    /// Latches on arming and raises [`QuestEffect::Checkpoint`].
    Checkpoint(CheckpointId),
    /// Latches on arming: the mission succeeds.
    Succeed,
    /// Latches on arming: the mission fails.
    Fail,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestNode {
    pub id: NodeId,
    pub kind: QuestNodeKind,
    #[serde(default)]
    pub effects: Vec<QuestEffect>,
    /// Where graph tools draw it. Not cooked.
    #[serde(default)]
    pub editor_pos: Option<[f32; 2]>,
}

/// A mission as authored (`.mquest`, RON).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestSource {
    pub version: u16,
    pub title: LocKey,
    #[serde(default)]
    pub layer: Option<QuestKey>,
    #[serde(default)]
    pub failure: FailurePolicy,
    #[serde(default)]
    pub objectives: Vec<ObjectiveDef>,
    pub nodes: Vec<QuestNode>,
    /// `(from, to)` node ids. A branch's options follow its edges in this order.
    pub edges: Vec<(NodeId, NodeId)>,
}

impl QuestSource {
    pub fn from_ron(text: &str) -> Result<Self, NarrativeError> {
        euc_reflect::from_ron(text).map_err(|e| NarrativeError::Parse(e.to_string()))
    }

    pub fn to_ron(&self) -> Result<String, NarrativeError> {
        euc_reflect::to_ron(self).map_err(|e| NarrativeError::Parse(e.to_string()))
    }

    /// Checks the source and builds the graph for mission `id`.
    pub fn cook(&self, id: MissionId) -> Result<QuestGraph, NarrativeError> {
        if self.version > QUEST_VERSION {
            return Err(NarrativeError::BadVersion(self.version));
        }
        let index: BTreeMap<NodeId, u32> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id, i as u32))
            .collect();
        if index.len() != self.nodes.len() {
            return Err(invalid("two nodes share an id"));
        }
        let mut edges = Vec::with_capacity(self.edges.len());
        for &(from, to) in &self.edges {
            match (index.get(&from), index.get(&to)) {
                (Some(&f), Some(&t)) => edges.push((f, t)),
                _ => return Err(invalid(format!("edge {from} -> {to} names a missing node"))),
            }
        }
        let parts = Parts {
            id,
            title: self.title,
            layer: self.layer,
            failure: self.failure,
            objectives: self.objectives.clone(),
            nodes: self
                .nodes
                .iter()
                .map(|n| (n.id, n.kind, n.effects.clone()))
                .collect(),
            edges,
        };
        QuestGraph::build(parts)
    }
}

fn invalid(what: impl Into<String>) -> NarrativeError {
    NarrativeError::Invalid(what.into())
}

/// What the cooked file holds; everything else is rebuilt from it at load.
#[derive(Clone, Debug, PartialEq)]
struct Parts {
    id: MissionId,
    title: LocKey,
    layer: Option<QuestKey>,
    failure: FailurePolicy,
    objectives: Vec<ObjectiveDef>,
    /// Id, kind and effects, in source order. Graph indices are positions here.
    nodes: Vec<(NodeId, QuestNodeKind, Vec<QuestEffect>)>,
    /// `(from, to)` node indices, in source order.
    edges: Vec<(u32, u32)>,
}

/// A predicate index key: which event, of which name.
type EventKey = (u8, u64);

fn predicate_key(p: &Predicate) -> EventKey {
    match *p {
        Predicate::Overlap(k) => (0, k.0),
        Predicate::Interact(k) => (1, k.0),
        Predicate::Item { item, .. } => (2, item.0),
        Predicate::Clock(k) => (3, k.0),
        Predicate::Weather(k) => (4, k.0),
        Predicate::DialogueFinished(k) => (5, k.0),
        Predicate::Event(k) => (6, k.0),
    }
}

fn event_key(e: &QuestEvent) -> Option<EventKey> {
    Some(match *e {
        QuestEvent::Start => return None,
        QuestEvent::Overlap(k) => (0, k.0),
        QuestEvent::Interact(k) => (1, k.0),
        QuestEvent::Item { item, .. } => (2, item.0),
        QuestEvent::Clock(k) => (3, k.0),
        QuestEvent::Weather(k) => (4, k.0),
        QuestEvent::DialogueFinished(k) => (5, k.0),
        QuestEvent::Event(k) => (6, k.0),
        QuestEvent::Chose { choice, .. } => (7, u64::from(choice)),
    })
}

fn subscription(kind: &QuestNodeKind) -> Option<EventKey> {
    match kind {
        QuestNodeKind::Objective { on, .. } | QuestNodeKind::Trigger { on } => {
            Some(predicate_key(on))
        }
        QuestNodeKind::Branch { choice } => Some((7, u64::from(*choice))),
        _ => None,
    }
}

/// A cooked mission graph: immutable, shared by every journal that plays it.
#[derive(Clone, Debug, PartialEq)]
pub struct QuestGraph {
    parts: Parts,
    start: u32,
    /// Outgoing edges per node: `succ[out_at[i]..out_at[i + 1]]`, as edge indices.
    out_at: Vec<u32>,
    succ: Vec<u32>,
    /// Incoming edges per node, as edge indices.
    in_at: Vec<u32>,
    pred: Vec<u32>,
    /// Each node's place in topological order.
    rank: Vec<u32>,
    /// Sorted `(event, node)` pairs: who wakes on what.
    index: Vec<(EventKey, u32)>,
    /// Each objective's slot in the journal, by node.
    objective_slot: Vec<u32>,
    content_hash: [u8; 32],
}

const NO_SLOT: u32 = u32::MAX;

impl QuestGraph {
    fn build(parts: Parts) -> Result<Self, NarrativeError> {
        let n = parts.nodes.len();
        let starts: Vec<usize> = (0..n)
            .filter(|&i| parts.nodes[i].1 == QuestNodeKind::Start)
            .collect();
        let [start] = starts[..] else {
            return Err(invalid(format!("{} start nodes; need one", starts.len())));
        };
        let mut seen_edges = BTreeSet::new();
        for &(f, t) in &parts.edges {
            if f as usize >= n || t as usize >= n {
                return Err(invalid("edge past the node table"));
            }
            if f == t {
                return Err(NarrativeError::Cycle(parts.nodes[f as usize].0));
            }
            if !seen_edges.insert((f, t)) {
                return Err(invalid(format!(
                    "edge {} -> {} twice",
                    parts.nodes[f as usize].0, parts.nodes[t as usize].0
                )));
            }
        }
        let (out_at, succ) = csr(n, parts.edges.iter().map(|e| e.0));
        let (in_at, pred) = csr(n, parts.edges.iter().map(|e| e.1));
        let degree_in = |i: usize| in_at[i + 1] - in_at[i];
        let degree_out = |i: usize| out_at[i + 1] - out_at[i];

        // Kahn's sort; whatever is left sits on a cycle.
        let mut left: Vec<u32> = (0..n).map(degree_in).collect();
        let mut ready: BinaryHeap<Reverse<u32>> = (0..n as u32)
            .filter(|&i| left[i as usize] == 0)
            .map(Reverse)
            .collect();
        let mut rank = vec![u32::MAX; n];
        let mut next = 0;
        while let Some(Reverse(i)) = ready.pop() {
            rank[i as usize] = next;
            next += 1;
            for &e in &succ[out_at[i as usize] as usize..out_at[i as usize + 1] as usize] {
                let t = parts.edges[e as usize].1;
                left[t as usize] -= 1;
                if left[t as usize] == 0 {
                    ready.push(Reverse(t));
                }
            }
        }
        if let Some(i) = rank.iter().position(|&r| r == u32::MAX) {
            return Err(NarrativeError::Cycle(parts.nodes[i].0));
        }

        // Everything is reachable from the start.
        let mut reached = vec![false; n];
        let mut stack = vec![start as u32];
        reached[start] = true;
        while let Some(i) = stack.pop() {
            for &e in &succ[out_at[i as usize] as usize..out_at[i as usize + 1] as usize] {
                let t = parts.edges[e as usize].1;
                if !std::mem::replace(&mut reached[t as usize], true) {
                    stack.push(t);
                }
            }
        }
        if let Some(i) = reached.iter().position(|r| !r) {
            return Err(invalid(format!(
                "node {} is not reachable from the start",
                parts.nodes[i].0
            )));
        }

        let mut objective_ids = BTreeMap::new();
        for (slot, o) in parts.objectives.iter().enumerate() {
            if o.need == 0 {
                return Err(invalid(format!("objective {} needs 0", o.id)));
            }
            if objective_ids.insert(o.id, slot as u32).is_some() {
                return Err(invalid(format!("objective {} twice", o.id)));
            }
        }
        let mut objective_slot = vec![NO_SLOT; n];
        let mut used_objectives = BTreeSet::new();
        let mut checkpoints = BTreeSet::new();
        for (i, (id, kind, _)) in parts.nodes.iter().enumerate() {
            let bad = |why: &str| invalid(format!("node {id}: {why}"));
            match *kind {
                QuestNodeKind::Start if degree_in(i) > 0 => return Err(bad("start has inputs")),
                QuestNodeKind::Objective { objective, .. } => {
                    let Some(&slot) = objective_ids.get(&objective) else {
                        return Err(bad("names a missing objective"));
                    };
                    if !used_objectives.insert(objective) {
                        return Err(bad("objective already has a node"));
                    }
                    objective_slot[i] = slot;
                }
                QuestNodeKind::Gate(gate) => {
                    let inputs = degree_in(i);
                    if inputs == 0 {
                        return Err(bad("gate has no inputs"));
                    }
                    if let Gate::Count(need) = gate
                        && (need == 0 || need > inputs)
                    {
                        return Err(bad("gate count out of range"));
                    }
                }
                QuestNodeKind::Branch { .. } if degree_out(i) == 0 => {
                    return Err(bad("branch has no options"));
                }
                QuestNodeKind::Checkpoint(c) if !checkpoints.insert(c) => {
                    return Err(bad("checkpoint id twice"));
                }
                QuestNodeKind::Succeed | QuestNodeKind::Fail if degree_out(i) > 0 => {
                    return Err(bad("an end has outputs"));
                }
                _ => {}
            }
        }

        let mut index: Vec<(EventKey, u32)> = parts
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, (_, kind, _))| subscription(kind).map(|k| (k, i as u32)))
            .collect();
        index.sort_unstable();
        let mut graph = Self {
            parts,
            start: start as u32,
            out_at,
            succ,
            in_at,
            pred,
            rank,
            index,
            objective_slot,
            content_hash: [0; 32],
        };
        graph.content_hash = *blake3::hash(&graph.body()).as_bytes();
        Ok(graph)
    }

    pub fn mission(&self) -> MissionId {
        self.parts.id
    }

    pub fn title(&self) -> LocKey {
        self.parts.title
    }

    pub fn layer(&self) -> Option<QuestKey> {
        self.parts.layer
    }

    pub fn failure(&self) -> FailurePolicy {
        self.parts.failure
    }

    pub fn objectives(&self) -> &[ObjectiveDef] {
        &self.parts.objectives
    }

    pub fn node_count(&self) -> usize {
        self.parts.nodes.len()
    }

    /// Node ids in the order the evaluator weighs them.
    pub fn topological_order(&self) -> Vec<NodeId> {
        let mut order: Vec<(u32, NodeId)> = self
            .rank
            .iter()
            .zip(&self.parts.nodes)
            .map(|(r, n)| (*r, n.0))
            .collect();
        order.sort_unstable();
        order.into_iter().map(|(_, id)| id).collect()
    }

    /// Blake3 of the cooked body: the mission's replay id.
    pub fn content_hash(&self) -> [u8; 32] {
        self.content_hash
    }

    /// The `.mqst` bytes: magic, version, the body's blake3, then the body (mission header,
    /// objectives, node table with effects, edge table). Topological order and the predicate
    /// index are rebuilt at load.
    pub fn to_bytes(&self) -> Vec<u8> {
        let body = self.body();
        let mut out = Vec::with_capacity(body.len() + 38);
        out.extend_from_slice(MQST_MAGIC);
        out.extend_from_slice(&MQST_VERSION.to_le_bytes());
        out.extend_from_slice(&self.content_hash);
        out.extend_from_slice(&body);
        out
    }

    /// Reads `.mqst` bytes, refusing a wrong magic, a newer version, a body that does not match
    /// its hash, and anything the cook would refuse.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NarrativeError> {
        if bytes.len() < 38 || &bytes[..4] != MQST_MAGIC {
            return Err(NarrativeError::Parse("not a cooked mission".into()));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version > MQST_VERSION {
            return Err(NarrativeError::BadVersion(version));
        }
        let body = &bytes[38..];
        if blake3::hash(body).as_bytes() != &bytes[6..38] {
            return Err(NarrativeError::Parse("cooked mission hash mismatch".into()));
        }
        let mut r = Reader(body);
        let parts = read_parts(&mut r)
            .filter(|_| r.0.is_empty())
            .ok_or_else(|| NarrativeError::Parse("cooked mission truncated or long".into()))?;
        Self::build(parts)
    }

    fn body(&self) -> Vec<u8> {
        let p = &self.parts;
        let mut w = Vec::new();
        w.extend_from_slice(&p.id.0.to_le_bytes());
        put_u64(&mut w, p.title.0);
        match p.layer {
            Some(k) => {
                w.push(1);
                put_u64(&mut w, k.0);
            }
            None => w.push(0),
        }
        w.push(match p.failure {
            FailurePolicy::Checkpoint => 0,
            FailurePolicy::Restart => 1,
            FailurePolicy::Abandon => 2,
        });
        put_u32(&mut w, p.objectives.len() as u32);
        for o in &p.objectives {
            put_u32(&mut w, o.id);
            put_u64(&mut w, o.text.0);
            w.extend_from_slice(&o.need.to_le_bytes());
            w.push(u8::from(o.optional));
        }
        put_u32(&mut w, p.nodes.len() as u32);
        for (id, kind, effects) in &p.nodes {
            put_u32(&mut w, *id);
            put_kind(&mut w, kind);
            put_u32(&mut w, effects.len() as u32);
            for e in effects {
                put_effect(&mut w, e);
            }
        }
        put_u32(&mut w, p.edges.len() as u32);
        for (f, t) in &p.edges {
            put_u32(&mut w, *f);
            put_u32(&mut w, *t);
        }
        w
    }

    fn out_edges(&self, i: u32) -> &[u32] {
        &self.succ[self.out_at[i as usize] as usize..self.out_at[i as usize + 1] as usize]
    }

    fn in_edges(&self, i: u32) -> &[u32] {
        &self.pred[self.in_at[i as usize] as usize..self.in_at[i as usize + 1] as usize]
    }

    fn subscribers(&self, key: EventKey) -> impl Iterator<Item = u32> + '_ {
        let at = self.index.partition_point(|(k, _)| *k < key);
        self.index[at..]
            .iter()
            .take_while(move |(k, _)| *k == key)
            .map(|(_, i)| *i)
    }
}

/// Compressed rows: for each node, the edges whose `end` it is.
fn csr(n: usize, ends: impl Iterator<Item = u32> + Clone) -> (Vec<u32>, Vec<u32>) {
    let mut at = vec![0u32; n + 1];
    for e in ends.clone() {
        at[e as usize + 1] += 1;
    }
    for i in 0..n {
        at[i + 1] += at[i];
    }
    let mut fill = at.clone();
    let mut rows = vec![0u32; at[n] as usize];
    for (edge, e) in ends.enumerate() {
        rows[fill[e as usize] as usize] = edge as u32;
        fill[e as usize] += 1;
    }
    (at, rows)
}

fn put_u32(w: &mut Vec<u8>, v: u32) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(w: &mut Vec<u8>, v: u64) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_predicate(w: &mut Vec<u8>, p: &Predicate) {
    let (tag, key) = predicate_key(p);
    w.push(tag);
    put_u64(w, key);
    if let Predicate::Item { at_least, .. } = p {
        put_u32(w, *at_least);
    }
}

fn put_kind(w: &mut Vec<u8>, kind: &QuestNodeKind) {
    match *kind {
        QuestNodeKind::Start => w.push(0),
        QuestNodeKind::Objective { objective, on } => {
            w.push(1);
            put_u32(w, objective);
            put_predicate(w, &on);
        }
        QuestNodeKind::Trigger { on } => {
            w.push(2);
            put_predicate(w, &on);
        }
        QuestNodeKind::Gate(gate) => {
            w.push(3);
            match gate {
                Gate::All => w.push(0),
                Gate::Any => w.push(1),
                Gate::Count(n) => {
                    w.push(2);
                    put_u32(w, n);
                }
            }
        }
        QuestNodeKind::Branch { choice } => {
            w.push(4);
            put_u32(w, choice);
        }
        QuestNodeKind::Checkpoint(c) => {
            w.push(5);
            put_u32(w, c);
        }
        QuestNodeKind::Succeed => w.push(6),
        QuestNodeKind::Fail => w.push(7),
    }
}

fn put_effect(w: &mut Vec<u8>, e: &QuestEffect) {
    match *e {
        QuestEffect::GiveItem { item, count } => {
            w.push(0);
            put_u64(w, item.0);
            put_u32(w, count);
        }
        QuestEffect::SetTag { tag, on } => {
            w.push(1);
            put_u64(w, tag.0);
            w.push(u8::from(on));
        }
        QuestEffect::StartSequence(k) => {
            w.push(2);
            put_u64(w, k.0);
        }
        QuestEffect::PushOverride(k) => {
            w.push(3);
            put_u64(w, k.0);
        }
        QuestEffect::SetLayer { layer, loaded } => {
            w.push(4);
            put_u64(w, layer.0);
            w.push(u8::from(loaded));
        }
        QuestEffect::Checkpoint(c) => {
            w.push(5);
            put_u32(w, c);
        }
        QuestEffect::FailMission => w.push(6),
    }
}

/// Reads untrusted cooked bytes; every read is bounds-checked.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    fn bool(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
    fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }
    fn key(&mut self) -> Option<QuestKey> {
        self.u64().map(QuestKey)
    }
    /// A count that the rest of the input could hold, at `min` bytes an item.
    fn count(&mut self, min: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n.checked_mul(min)? <= self.0.len()).then_some(n)
    }
}

fn read_predicate(r: &mut Reader) -> Option<Predicate> {
    let tag = r.u8()?;
    let key = r.key()?;
    Some(match tag {
        0 => Predicate::Overlap(key),
        1 => Predicate::Interact(key),
        2 => Predicate::Item {
            item: key,
            at_least: r.u32()?,
        },
        3 => Predicate::Clock(key),
        4 => Predicate::Weather(key),
        5 => Predicate::DialogueFinished(key),
        6 => Predicate::Event(key),
        _ => return None,
    })
}

fn read_kind(r: &mut Reader) -> Option<QuestNodeKind> {
    Some(match r.u8()? {
        0 => QuestNodeKind::Start,
        1 => QuestNodeKind::Objective {
            objective: r.u32()?,
            on: read_predicate(r)?,
        },
        2 => QuestNodeKind::Trigger {
            on: read_predicate(r)?,
        },
        3 => QuestNodeKind::Gate(match r.u8()? {
            0 => Gate::All,
            1 => Gate::Any,
            2 => Gate::Count(r.u32()?),
            _ => return None,
        }),
        4 => QuestNodeKind::Branch { choice: r.u32()? },
        5 => QuestNodeKind::Checkpoint(r.u32()?),
        6 => QuestNodeKind::Succeed,
        7 => QuestNodeKind::Fail,
        _ => return None,
    })
}

fn read_effect(r: &mut Reader) -> Option<QuestEffect> {
    Some(match r.u8()? {
        0 => QuestEffect::GiveItem {
            item: r.key()?,
            count: r.u32()?,
        },
        1 => QuestEffect::SetTag {
            tag: r.key()?,
            on: r.bool()?,
        },
        2 => QuestEffect::StartSequence(r.key()?),
        3 => QuestEffect::PushOverride(r.key()?),
        4 => QuestEffect::SetLayer {
            layer: r.key()?,
            loaded: r.bool()?,
        },
        5 => QuestEffect::Checkpoint(r.u32()?),
        6 => QuestEffect::FailMission,
        _ => return None,
    })
}

fn read_parts(r: &mut Reader) -> Option<Parts> {
    let id = AssetId(u128::from_le_bytes(r.take()?));
    let title = LocKey(r.u64()?);
    let layer = if r.bool()? { Some(r.key()?) } else { None };
    let failure = match r.u8()? {
        0 => FailurePolicy::Checkpoint,
        1 => FailurePolicy::Restart,
        2 => FailurePolicy::Abandon,
        _ => return None,
    };
    let objectives = (0..r.count(15)?)
        .map(|_| {
            Some(ObjectiveDef {
                id: r.u32()?,
                text: LocKey(r.u64()?),
                need: r.u16()?,
                optional: r.bool()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let nodes = (0..r.count(9)?)
        .map(|_| {
            let id = r.u32()?;
            let kind = read_kind(r)?;
            let effects = (0..r.count(1)?)
                .map(|_| read_effect(r))
                .collect::<Option<Vec<_>>>()?;
            Some((id, kind, effects))
        })
        .collect::<Option<Vec<_>>>()?;
    let edges = (0..r.count(8)?)
        .map(|_| Some((r.u32()?, r.u32()?)))
        .collect::<Option<Vec<_>>>()?;
    Some(Parts {
        id,
        title,
        layer,
        failure,
        objectives,
        nodes,
        edges,
    })
}

fn put_opt_u32(w: &mut Vec<u8>, v: Option<u32>) {
    match v {
        Some(v) => {
            w.push(1);
            put_u32(w, v);
        }
        None => w.push(0),
    }
}

fn mission_state_byte(s: MissionState) -> u8 {
    match s {
        MissionState::Inactive => 0,
        MissionState::Active => 1,
        MissionState::Succeeded => 2,
        MissionState::Failed => 3,
    }
}

fn objective_state_byte(s: ObjectiveState) -> u8 {
    match s {
        ObjectiveState::Hidden => 0,
        ObjectiveState::Active => 1,
        ObjectiveState::Complete => 2,
        ObjectiveState::Failed => 3,
    }
}

fn put_objectives(w: &mut Vec<u8>, objectives: &[(ObjectiveState, u16)]) {
    put_u32(w, objectives.len() as u32);
    for &(state, count) in objectives {
        w.push(objective_state_byte(state));
        w.extend_from_slice(&count.to_le_bytes());
    }
}

fn put_nodes(w: &mut Vec<u8>, nodes: &[NodeState]) {
    put_u32(w, nodes.len() as u32);
    w.extend(nodes.iter().map(|n| match n {
        NodeState::Dormant => 0u8,
        NodeState::Armed => 1,
        NodeState::Latched => 2,
    }));
}

fn put_bools(w: &mut Vec<u8>, bools: &[bool]) {
    put_u32(w, bools.len() as u32);
    w.extend(bools.iter().map(|b| u8::from(*b)));
}

impl Reader<'_> {
    fn opt_u32(&mut self) -> Option<Option<u32>> {
        Some(if self.bool()? {
            Some(self.u32()?)
        } else {
            None
        })
    }

    /// A table that must hold exactly `len` items.
    fn exactly(&mut self, len: usize) -> Option<()> {
        (self.u32()? as usize == len).then_some(())
    }

    fn objectives(&mut self, need: &[ObjectiveDef]) -> Option<Vec<(ObjectiveState, u16)>> {
        self.exactly(need.len())?;
        need.iter()
            .map(|def| {
                let state = match self.u8()? {
                    0 => ObjectiveState::Hidden,
                    1 => ObjectiveState::Active,
                    2 => ObjectiveState::Complete,
                    3 => ObjectiveState::Failed,
                    _ => return None,
                };
                let count = self.u16()?;
                (count <= def.need).then_some((state, count))
            })
            .collect()
    }

    fn nodes(&mut self, len: usize) -> Option<Vec<NodeState>> {
        self.exactly(len)?;
        (0..len)
            .map(|_| match self.u8()? {
                0 => Some(NodeState::Dormant),
                1 => Some(NodeState::Armed),
                2 => Some(NodeState::Latched),
                _ => None,
            })
            .collect()
    }

    fn bools(&mut self, len: usize) -> Option<Vec<bool>> {
        self.exactly(len)?;
        (0..len).map(|_| self.bool()).collect()
    }
}

fn read_journal(r: &mut Reader, graph: &QuestGraph) -> Option<MissionJournal> {
    let n = graph.node_count();
    let m = graph.parts.edges.len();
    let mission = AssetId(u128::from_le_bytes(r.take()?));
    let mut j = MissionJournal::new(graph, r.u64()?);
    j.mission = mission;
    j.state = match r.u8()? {
        0 => MissionState::Inactive,
        1 => MissionState::Active,
        2 => MissionState::Succeeded,
        3 => MissionState::Failed,
        _ => return None,
    };
    j.checkpoint = r.opt_u32()?;
    j.sequence_tick = if r.bool()? { Some(r.u64()?) } else { None };
    for (o, (state, count)) in j
        .objectives
        .iter_mut()
        .zip(r.objectives(graph.objectives())?)
    {
        o.state = state;
        o.count = count;
    }
    j.choices = (0..r.count(8)?)
        .map(|_| Some((r.u32()?, r.u32()?)))
        .collect::<Option<_>>()?;
    j.nodes = r.nodes(n)?;
    j.edge_off = r.bools(m)?;
    j.snapshots = (0..r.count(8)?)
        .map(|_| {
            let checkpoint = r.u32()?;
            let node = r.u32()?;
            let ok =
                graph.parts.nodes.get(node as usize)?.1 == QuestNodeKind::Checkpoint(checkpoint);
            let snap = Snapshot {
                checkpoint,
                node,
                nodes: r.nodes(n)?,
                edge_off: r.bools(m)?,
                objectives: r.objectives(graph.objectives())?,
                choices: r.u32()?,
                queued: (0..r.count(4)?)
                    .map(|_| r.u32().filter(|&q| (q as usize) < n))
                    .collect::<Option<_>>()?,
            };
            (ok && snap.choices as usize <= j.choices.len()).then_some(snap)
        })
        .collect::<Option<_>>()?;
    Some(j)
}

/// A node's progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeState {
    /// No predecessor has latched along an enabled edge yet.
    Dormant,
    /// Waiting for its event.
    Armed,
    Latched,
}

/// One mission's progress: the source of truth gameplay saves and replication sends.
/// Allocation-free once made: the queues are sized to the graph.
#[derive(Clone, Debug)]
pub struct MissionJournal {
    pub mission: MissionId,
    pub seed: u64,
    pub state: MissionState,
    pub objectives: Vec<Objective>,
    /// Branch answers, in the order they were given.
    pub choices: Vec<(ChoiceId, u32)>,
    /// The last checkpoint reached.
    pub checkpoint: Option<CheckpointId>,
    pub sequence_tick: Option<u64>,
    graph: [u8; 32],
    nodes: Vec<NodeState>,
    /// Edges a branch turned off.
    edge_off: Vec<bool>,
    /// Nodes to weigh, by topological rank.
    dirty: BinaryHeap<Reverse<(u32, u32)>>,
    queued: Vec<bool>,
    /// Nodes latched by the event being applied.
    latched: Vec<u32>,
    /// One per checkpoint reached, oldest first.
    snapshots: Vec<Snapshot>,
}

/// The journal as it stood when a checkpoint node latched, before its successors were queued.
#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    checkpoint: CheckpointId,
    node: u32,
    nodes: Vec<NodeState>,
    edge_off: Vec<bool>,
    objectives: Vec<(ObjectiveState, u16)>,
    choices: u32,
    /// Nodes waiting in the dirty queue, sorted.
    queued: Vec<u32>,
}

impl euc_ecs::Resource for MissionJournal {}

impl MissionJournal {
    pub fn new(graph: &QuestGraph, seed: u64) -> Self {
        let n = graph.node_count();
        Self {
            mission: graph.mission(),
            seed,
            state: MissionState::Inactive,
            objectives: graph
                .objectives()
                .iter()
                .map(|o| Objective {
                    id: o.id,
                    text: o.text,
                    state: ObjectiveState::Hidden,
                    count: 0,
                    need: o.need,
                    optional: o.optional,
                })
                .collect(),
            choices: Vec::with_capacity(
                graph
                    .parts
                    .nodes
                    .iter()
                    .filter(|n| matches!(n.1, QuestNodeKind::Branch { .. }))
                    .count(),
            ),
            checkpoint: None,
            sequence_tick: None,
            graph: graph.content_hash(),
            nodes: vec![NodeState::Dormant; n],
            edge_off: vec![false; graph.parts.edges.len()],
            dirty: BinaryHeap::with_capacity(n),
            queued: vec![false; n],
            latched: Vec::with_capacity(n),
            snapshots: Vec::new(),
        }
    }

    /// The journal as a save blob: magic, version, the graph's content hash, the mission and
    /// seed, then progress (mission state, last checkpoint, sequence tick, objectives, choices,
    /// node states, branch-disabled edges) and the checkpoint snapshots.
    pub fn to_save_bytes(&self) -> Vec<u8> {
        let mut w = Vec::new();
        w.extend_from_slice(JOURNAL_MAGIC);
        w.extend_from_slice(&JOURNAL_VERSION.to_le_bytes());
        w.extend_from_slice(&self.graph);
        w.extend_from_slice(&self.mission.0.to_le_bytes());
        put_u64(&mut w, self.seed);
        w.push(mission_state_byte(self.state));
        put_opt_u32(&mut w, self.checkpoint);
        match self.sequence_tick {
            Some(t) => {
                w.push(1);
                put_u64(&mut w, t);
            }
            None => w.push(0),
        }
        let objectives: Vec<_> = self.objectives.iter().map(|o| (o.state, o.count)).collect();
        put_objectives(&mut w, &objectives);
        put_u32(&mut w, self.choices.len() as u32);
        for &(c, o) in &self.choices {
            put_u32(&mut w, c);
            put_u32(&mut w, o);
        }
        put_nodes(&mut w, &self.nodes);
        put_bools(&mut w, &self.edge_off);
        put_u32(&mut w, self.snapshots.len() as u32);
        for snap in &self.snapshots {
            put_u32(&mut w, snap.checkpoint);
            put_u32(&mut w, snap.node);
            put_nodes(&mut w, &snap.nodes);
            put_bools(&mut w, &snap.edge_off);
            put_objectives(&mut w, &snap.objectives);
            put_u32(&mut w, snap.choices);
            put_u32(&mut w, snap.queued.len() as u32);
            for &q in &snap.queued {
                put_u32(&mut w, q);
            }
        }
        w
    }

    /// Reads a save blob for `graph`, refusing a wrong magic, a newer version, another graph's
    /// journal, and tables that do not fit the graph.
    pub fn from_save_bytes(graph: &QuestGraph, bytes: &[u8]) -> Result<Self, NarrativeError> {
        if bytes.len() < 6 || &bytes[..4] != JOURNAL_MAGIC {
            return Err(NarrativeError::Parse("not a saved journal".into()));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version > JOURNAL_VERSION {
            return Err(NarrativeError::BadVersion(version));
        }
        let mut r = Reader(&bytes[6..]);
        let bad = || NarrativeError::Parse("saved journal does not fit its graph".into());
        if r.take::<32>() != Some(graph.content_hash) {
            return Err(invalid("saved journal belongs to another graph"));
        }
        let mut j = read_journal(&mut r, graph).ok_or_else(bad)?;
        if !r.0.is_empty() || j.mission != graph.mission() {
            return Err(bad());
        }
        j.graph = graph.content_hash;
        Ok(j)
    }

    /// Checkpoints that [`MissionJournal::restore`] can go back to, oldest first.
    pub fn checkpoints(&self) -> impl Iterator<Item = CheckpointId> + '_ {
        self.snapshots.iter().map(|s| s.checkpoint)
    }

    /// Rewinds to the journal as it stood when `checkpoint` was reached, then plays on from
    /// there as the original event did, appending effects: the mission's data layer reloads
    /// first, then the effects of every node past the checkpoint that latches again. Later
    /// checkpoints are forgotten. A failed or finished mission is active again.
    pub fn restore(
        &mut self,
        graph: &QuestGraph,
        checkpoint: CheckpointId,
        out: &mut Vec<QuestEffect>,
    ) -> Result<(), NarrativeError> {
        if graph.content_hash != self.graph {
            return Err(invalid("journal belongs to another graph"));
        }
        let Some(k) = self
            .snapshots
            .iter()
            .rposition(|s| s.checkpoint == checkpoint)
        else {
            return Err(invalid(format!("checkpoint {checkpoint} not reached")));
        };
        self.snapshots.truncate(k + 1);
        let snap = &self.snapshots[k];
        self.nodes.copy_from_slice(&snap.nodes);
        self.edge_off.copy_from_slice(&snap.edge_off);
        for (o, &(state, count)) in self.objectives.iter_mut().zip(&snap.objectives) {
            o.state = state;
            o.count = count;
        }
        self.choices.truncate(snap.choices as usize);
        self.state = MissionState::Active;
        self.checkpoint = Some(checkpoint);
        self.dirty.clear();
        self.queued.fill(false);
        self.latched.clear();
        for &t in &snap.queued {
            self.queued[t as usize] = true;
            self.dirty.push(Reverse((graph.rank[t as usize], t)));
        }
        let node = snap.node;
        if let Some(layer) = graph.layer() {
            out.push(QuestEffect::SetLayer {
                layer,
                loaded: true,
            });
        }
        self.queue_successors(graph, node);
        self.settle(graph, out);
        Ok(())
    }

    /// The mission as gameplay shows it.
    pub fn mission(&self, graph: &QuestGraph) -> Mission {
        Mission {
            id: self.mission,
            title: graph.title(),
            layer: graph.layer(),
            failure: graph.failure(),
            state: self.state,
        }
    }

    pub fn node(&self, graph: &QuestGraph, id: NodeId) -> Option<NodeState> {
        let i = graph.parts.nodes.iter().position(|n| n.0 == id)?;
        Some(self.nodes[i])
    }

    pub fn objective(&self, id: ObjectiveId) -> Option<&Objective> {
        self.objectives.iter().find(|o| o.id == id)
    }

    /// Applies one event and appends the effects of every node it latched, in node-id order
    /// (each node's own effects in authored order). Events before [`QuestEvent::Start`] and
    /// after the mission ends do nothing.
    pub fn apply_event(
        &mut self,
        graph: &QuestGraph,
        event: QuestEvent,
        out: &mut Vec<QuestEffect>,
    ) -> Result<(), NarrativeError> {
        if graph.content_hash != self.graph {
            return Err(invalid("journal belongs to another graph"));
        }
        match (self.state, event) {
            (MissionState::Inactive, QuestEvent::Start) => {
                self.state = MissionState::Active;
                self.latch(graph, graph.start);
            }
            (MissionState::Active, _) => {
                let Some(key) = event_key(&event) else {
                    return Ok(());
                };
                for i in graph.subscribers(key) {
                    if self.nodes[i as usize] == NodeState::Armed {
                        self.on_event(graph, i, &event);
                    }
                }
            }
            _ => return Ok(()),
        }
        self.settle(graph, out);
        Ok(())
    }

    /// Weighs the dirty queue empty, then writes the effects.
    fn settle(&mut self, graph: &QuestGraph, out: &mut Vec<QuestEffect>) {
        while let Some(Reverse((_, i))) = self.dirty.pop() {
            self.queued[i as usize] = false;
            self.weigh(graph, i);
        }
        self.finish(graph, out);
    }

    fn on_event(&mut self, graph: &QuestGraph, i: u32, event: &QuestEvent) {
        let kind = graph.parts.nodes[i as usize].1;
        match (kind, *event) {
            (QuestNodeKind::Objective { .. }, _) => {
                let o = &mut self.objectives[graph.objective_slot[i as usize] as usize];
                o.count = match *event {
                    QuestEvent::Item { count, .. } => count.min(u32::from(o.need)) as u16,
                    _ => (o.count + 1).min(o.need),
                };
                if o.count >= o.need {
                    o.state = ObjectiveState::Complete;
                    self.latch(graph, i);
                }
            }
            (QuestNodeKind::Trigger { on }, _) => {
                let hit = match (on, *event) {
                    (Predicate::Item { at_least, .. }, QuestEvent::Item { count, .. }) => {
                        count >= at_least
                    }
                    _ => true,
                };
                if hit {
                    self.latch(graph, i);
                }
            }
            (QuestNodeKind::Branch { choice }, QuestEvent::Chose { option, .. }) => {
                let edges = graph.out_edges(i);
                let Some(&keep) = edges.get(option as usize) else {
                    return;
                };
                for &e in edges {
                    self.edge_off[e as usize] = e != keep;
                }
                self.choices.push((choice, option));
                self.latch(graph, i);
            }
            _ => {}
        }
    }

    fn latch(&mut self, graph: &QuestGraph, i: u32) {
        self.nodes[i as usize] = NodeState::Latched;
        self.latched.push(i);
        if let QuestNodeKind::Checkpoint(checkpoint) = graph.parts.nodes[i as usize].1 {
            let mut queued: Vec<u32> = self.dirty.iter().map(|r| r.0 .1).collect();
            queued.sort_unstable();
            self.snapshots.push(Snapshot {
                checkpoint,
                node: i,
                nodes: self.nodes.clone(),
                edge_off: self.edge_off.clone(),
                objectives: self.objectives.iter().map(|o| (o.state, o.count)).collect(),
                choices: self.choices.len() as u32,
                queued,
            });
        }
        self.queue_successors(graph, i);
    }

    fn queue_successors(&mut self, graph: &QuestGraph, i: u32) {
        for &e in graph.out_edges(i) {
            if self.edge_off[e as usize] {
                continue;
            }
            let t = graph.parts.edges[e as usize].1;
            if self.nodes[t as usize] == NodeState::Dormant
                && !std::mem::replace(&mut self.queued[t as usize], true)
            {
                self.dirty.push(Reverse((graph.rank[t as usize], t)));
            }
        }
    }

    /// A dormant node one of whose predecessors just latched.
    fn weigh(&mut self, graph: &QuestGraph, i: u32) {
        if self.nodes[i as usize] != NodeState::Dormant {
            return;
        }
        let kind = graph.parts.nodes[i as usize].1;
        if let QuestNodeKind::Gate(gate) = kind {
            let inputs = graph.in_edges(i);
            let live = inputs
                .iter()
                .filter(|&&e| {
                    !self.edge_off[e as usize]
                        && self.nodes[graph.parts.edges[e as usize].0 as usize]
                            == NodeState::Latched
                })
                .count() as u32;
            let open = match gate {
                Gate::All => live == inputs.len() as u32,
                Gate::Any => live >= 1,
                Gate::Count(need) => live >= need,
            };
            if open {
                self.latch(graph, i);
            }
            return;
        }
        match kind {
            QuestNodeKind::Checkpoint(_) | QuestNodeKind::Succeed | QuestNodeKind::Fail => {
                self.latch(graph, i);
            }
            QuestNodeKind::Objective { .. } => {
                self.nodes[i as usize] = NodeState::Armed;
                let o = &mut self.objectives[graph.objective_slot[i as usize] as usize];
                if o.state == ObjectiveState::Hidden {
                    o.state = ObjectiveState::Active;
                }
            }
            _ => self.nodes[i as usize] = NodeState::Armed,
        }
    }

    /// Writes the latched nodes' effects in node-id order, then settles the mission: a fail
    /// node or a `FailMission` effect wins over a succeed node on the same event.
    fn finish(&mut self, graph: &QuestGraph, out: &mut Vec<QuestEffect>) {
        let nodes = &graph.parts.nodes;
        self.latched.sort_unstable_by_key(|&i| nodes[i as usize].0);
        let (mut failed, mut succeeded) = (false, false);
        for &i in &self.latched {
            let (_, kind, effects) = &nodes[i as usize];
            match *kind {
                QuestNodeKind::Checkpoint(c) => {
                    self.checkpoint = Some(c);
                    out.push(QuestEffect::Checkpoint(c));
                }
                QuestNodeKind::Succeed => succeeded = true,
                QuestNodeKind::Fail => failed = true,
                _ => {}
            }
            failed |= effects.contains(&QuestEffect::FailMission);
            out.extend_from_slice(effects);
        }
        self.latched.clear();
        if failed || succeeded {
            self.state = if failed {
                MissionState::Failed
            } else {
                MissionState::Succeeded
            };
            for o in &mut self.objectives {
                if o.state == ObjectiveState::Active {
                    o.state = ObjectiveState::Failed;
                }
            }
        }
    }
}
