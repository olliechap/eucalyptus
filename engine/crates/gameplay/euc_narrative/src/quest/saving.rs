//! The journal's save blob. Progress is named by the mission's authored ids (nodes, edges as
//! `(from, to)` node ids, objectives), not by position, so a save outlives a patch to the
//! mission: a blob made against the same graph loads exactly, and one made against an older
//! cut of the mission is matched up by id and repaired (see [`MissionJournal::from_save_bytes`]).
//!
//! Layout, little-endian: `MJNL`, version `u16`, mission `u128`, graph hash `[u8; 32]`, seed
//! `u64`, state `u8`, checkpoint and sequence tick (a presence byte, then the value), the branch
//! answers, the progress tables, then one entry per checkpoint snapshot (checkpoint id, the
//! checkpoint node's id, its progress tables, the answers it had seen and the node ids it had
//! queued). Progress tables are every node `(id, state)`, every edge `(from, to, off)` and every
//! objective `(id, state, count)`, in graph order.

use std::collections::BTreeMap;

use super::{
    invalid, put_u32, put_u64, CheckpointId, ChoiceId, MissionId, MissionJournal, MissionState,
    NodeId, NodeState, ObjectiveId, ObjectiveState, QuestEffect, QuestGraph, QuestNodeKind, Reader,
    Snapshot, JOURNAL_VERSION,
};
use crate::NarrativeError;
use euc_asset_db::AssetId;

const JOURNAL_MAGIC: &[u8; 4] = b"MJNL";

/// How a saved journal came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadKind {
    /// Saved against this exact graph.
    Exact,
    /// The mission changed since the save; progress was matched up by id and carried over.
    Patched,
    /// The changed mission could not take the saved progress, so play went back to the newest
    /// checkpoint it could take.
    FromCheckpoint(CheckpointId),
    /// Nothing saved fits the changed mission, so it starts again.
    FromStart,
}

/// A loaded journal, how it was loaded, and the effects the load set off (a patched mission can
/// latch new nodes; a fallback replays from its checkpoint or the start). Gameplay applies the
/// effects as it would after an event.
#[derive(Clone, Debug)]
pub struct JournalLoad {
    pub journal: MissionJournal,
    pub kind: LoadKind,
    pub effects: Vec<QuestEffect>,
}

/// Progress keyed by authored id, as saved.
#[derive(Default)]
struct Tables {
    nodes: Vec<(NodeId, NodeState)>,
    edges: Vec<(NodeId, NodeId, bool)>,
    objectives: Vec<(ObjectiveId, ObjectiveState, u16)>,
}

struct SavedSnapshot {
    checkpoint: CheckpointId,
    node: NodeId,
    tables: Tables,
    choices: u32,
    queued: Vec<NodeId>,
}

struct Saved {
    mission: MissionId,
    graph: [u8; 32],
    seed: u64,
    state: MissionState,
    checkpoint: Option<CheckpointId>,
    sequence_tick: Option<u64>,
    choices: Vec<(ChoiceId, u32)>,
    tables: Tables,
    snapshots: Vec<SavedSnapshot>,
}

/// Progress laid out on a graph, by index.
struct Mapped {
    nodes: Vec<NodeState>,
    edge_off: Vec<bool>,
    objectives: Vec<(ObjectiveState, u16)>,
}

impl MissionJournal {
    /// The journal as a save blob (see the module docs for the layout).
    pub fn to_save_bytes(&self) -> Vec<u8> {
        let mut w = Vec::new();
        w.extend_from_slice(JOURNAL_MAGIC);
        w.extend_from_slice(&JOURNAL_VERSION.to_le_bytes());
        w.extend_from_slice(&self.mission.0.to_le_bytes());
        w.extend_from_slice(&self.graph);
        put_u64(&mut w, self.seed);
        w.push(mission_state_byte(self.state));
        put_opt(&mut w, self.checkpoint.map(u64::from), 4);
        put_opt(&mut w, self.sequence_tick, 8);
        put_u32(&mut w, self.choices.len() as u32);
        for &(choice, option) in &self.choices {
            put_u32(&mut w, choice);
            put_u32(&mut w, option);
        }
        let objectives: Vec<_> = self.objectives.iter().map(|o| (o.state, o.count)).collect();
        self.put_tables(&mut w, &self.nodes, &self.edge_off, &objectives);
        put_u32(&mut w, self.snapshots.len() as u32);
        for s in &self.snapshots {
            put_u32(&mut w, s.checkpoint);
            put_u32(&mut w, self.node_ids[s.node as usize]);
            self.put_tables(&mut w, &s.nodes, &s.edge_off, &s.objectives);
            put_u32(&mut w, s.choices);
            put_u32(&mut w, s.queued.len() as u32);
            for &t in &s.queued {
                put_u32(&mut w, self.node_ids[t as usize]);
            }
        }
        w
    }

    fn put_tables(
        &self,
        w: &mut Vec<u8>,
        nodes: &[NodeState],
        edge_off: &[bool],
        objectives: &[(ObjectiveState, u16)],
    ) {
        put_u32(w, nodes.len() as u32);
        for (&id, &state) in self.node_ids.iter().zip(nodes) {
            put_u32(w, id);
            w.push(node_state_byte(state));
        }
        put_u32(w, edge_off.len() as u32);
        for (&(from, to), &off) in self.edge_ids.iter().zip(edge_off) {
            put_u32(w, from);
            put_u32(w, to);
            w.push(u8::from(off));
        }
        put_u32(w, objectives.len() as u32);
        for (o, &(state, count)) in self.objectives.iter().zip(objectives) {
            put_u32(w, o.id);
            w.push(objective_state_byte(state));
            w.extend_from_slice(&count.to_le_bytes());
        }
    }

    /// The mission a save blob belongs to, read without loading it.
    pub fn saved_mission(bytes: &[u8]) -> Result<MissionId, NarrativeError> {
        let mut r = Reader(bytes);
        read_header(&mut r)
    }

    /// Reads a blob from [`MissionJournal::to_save_bytes`] against the mission's graph. A blob
    /// saved against this exact graph loads as it was; damage, a newer version or another
    /// mission is an error. A blob saved against an earlier cut of the same mission never
    /// fails: progress is matched up by authored id (ids the mission dropped are dropped, new
    /// nodes start dormant, and nodes behind latched ones are weighed again). If the result does
    /// not hold together (an armed node that no longer waits on anything, a completed objective
    /// node whose objective is not complete, or play left with nothing armed), it goes back to
    /// the newest saved checkpoint that does, and failing that to the mission's start.
    pub fn from_save_bytes(
        graph: &QuestGraph,
        bytes: &[u8],
    ) -> Result<JournalLoad, NarrativeError> {
        let saved = read_saved(bytes).ok_or_else(|| invalid("damaged saved journal"))??;
        if saved.mission != graph.mission() {
            return Err(invalid(format!(
                "saved journal is for mission {:032x}, not {:032x}",
                saved.mission.0,
                graph.mission().0
            )));
        }
        if saved.graph == graph.content_hash {
            let journal = exact(graph, &saved).ok_or_else(|| invalid("damaged saved journal"))?;
            return Ok(JournalLoad {
                journal,
                kind: LoadKind::Exact,
                effects: Vec::new(),
            });
        }
        Ok(patched(graph, &saved))
    }

    /// Whether this journal can carry on: the start latched, armed nodes are ones that wait on
    /// an event, latched objective nodes have their objective complete, and, when `waiting`,
    /// something is armed while the mission is active.
    fn holds_together(&self, graph: &QuestGraph, waiting: bool) -> bool {
        if self.state != MissionState::Active {
            return true;
        }
        if self.nodes[graph.start as usize] != NodeState::Latched {
            return false;
        }
        let mut armed = false;
        for (i, &state) in self.nodes.iter().enumerate() {
            let kind = graph.parts.nodes[i].1;
            match (state, kind) {
                (NodeState::Armed, QuestNodeKind::Objective { .. }) => {
                    let slot = graph.objective_slot[i] as usize;
                    if self.objectives[slot].state == ObjectiveState::Hidden {
                        return false;
                    }
                    armed = true;
                }
                (
                    NodeState::Armed,
                    QuestNodeKind::Trigger { .. } | QuestNodeKind::Branch { .. },
                ) => armed = true,
                (NodeState::Armed, _) => return false,
                (NodeState::Latched, QuestNodeKind::Objective { .. }) => {
                    let slot = graph.objective_slot[i] as usize;
                    if self.objectives[slot].state != ObjectiveState::Complete {
                        return false;
                    }
                }
                _ => {}
            }
        }
        armed || !waiting
    }
}

/// The blob against the graph it was saved with: every table must line up with the graph.
fn exact(graph: &QuestGraph, saved: &Saved) -> Option<MissionJournal> {
    let mut j = base(graph, saved);
    let m = map_exact(&j, &saved.tables)?;
    j.nodes = m.nodes;
    j.edge_off = m.edge_off;
    for (o, (state, count)) in j.objectives.iter_mut().zip(m.objectives) {
        o.state = state;
        o.count = count;
    }
    let mut seen = Vec::new();
    for s in &saved.snapshots {
        let node = j.node_ids.iter().position(|&id| id == s.node)? as u32;
        // One snapshot per checkpoint node, of the checkpoint it names, with no more answers
        // than the journal has.
        if graph.parts.nodes[node as usize].1 != QuestNodeKind::Checkpoint(s.checkpoint)
            || seen.contains(&node)
            || s.choices as usize > saved.choices.len()
        {
            return None;
        }
        seen.push(node);
        let m = map_exact(&j, &s.tables)?;
        let queued = s
            .queued
            .iter()
            .map(|&q| j.node_ids.iter().position(|&id| id == q).map(|i| i as u32))
            .collect::<Option<Vec<_>>>()?;
        j.snapshots.push(Snapshot {
            checkpoint: s.checkpoint,
            node,
            nodes: m.nodes,
            edge_off: m.edge_off,
            objectives: m.objectives,
            choices: s.choices,
            queued,
        });
    }
    Some(j)
}

/// The blob against a changed graph: by id, then the newest checkpoint that fits, then the
/// start.
fn patched(graph: &QuestGraph, saved: &Saved) -> JournalLoad {
    let lookup = Lookup::new(graph);
    let known: BTreeMap<(NodeId, NodeId), ()> = saved
        .tables
        .edges
        .iter()
        .map(|&(f, t, _)| ((f, t), ()))
        .collect();
    let mut snapshots = Vec::new();
    for s in &saved.snapshots {
        let Some(node) = lookup.node(s.node) else {
            continue;
        };
        let QuestNodeKind::Checkpoint(checkpoint) = graph.parts.nodes[node as usize].1 else {
            continue;
        };
        if snapshots.iter().any(|k: &Snapshot| k.node == node) {
            // Only the newest snapshot of a checkpoint counts.
            snapshots.retain(|k: &Snapshot| k.node != node);
        }
        let m = lookup.map(graph, &s.tables, &known);
        let mut queued: Vec<u32> = s.queued.iter().filter_map(|&q| lookup.node(q)).collect();
        queued.sort_unstable();
        queued.dedup();
        snapshots.push(Snapshot {
            checkpoint,
            node,
            nodes: m.nodes,
            edge_off: m.edge_off,
            objectives: m.objectives,
            choices: s.choices.min(saved.choices.len() as u32),
            queued,
        });
    }

    // Progress as saved, carried over by id.
    let mut j = base(graph, saved);
    let m = lookup.map(graph, &saved.tables, &known);
    j.nodes = m.nodes;
    j.edge_off = m.edge_off;
    for (o, (state, count)) in j.objectives.iter_mut().zip(m.objectives) {
        o.state = state;
        o.count = count;
    }
    j.snapshots = snapshots.clone();
    let mut effects = Vec::new();
    if j.state == MissionState::Active {
        for i in 0..j.nodes.len() as u32 {
            if j.nodes[i as usize] == NodeState::Latched {
                j.queue_successors(graph, i);
            }
        }
        j.settle(graph, &mut effects);
    }
    // A save that had stalled (a gate behind a branch not taken) may stay stalled.
    let was_waiting = saved.tables.nodes.iter().any(|n| n.1 == NodeState::Armed);
    if j.holds_together(graph, was_waiting) {
        return JournalLoad {
            journal: j,
            kind: LoadKind::Patched,
            effects,
        };
    }

    // Back to the newest checkpoint that still holds.
    for k in (0..snapshots.len()).rev() {
        let mut j = base(graph, saved);
        j.state = MissionState::Active;
        j.snapshots = snapshots[..=k].to_vec();
        let mut effects = Vec::new();
        let checkpoint = snapshots[k].checkpoint;
        if j.restore(graph, checkpoint, &mut effects).is_ok() && j.holds_together(graph, true) {
            return JournalLoad {
                journal: j,
                kind: LoadKind::FromCheckpoint(checkpoint),
                effects,
            };
        }
    }

    // Then the start.
    let mut j = MissionJournal::new(graph, saved.seed);
    let mut effects = Vec::new();
    if saved.state != MissionState::Inactive {
        j.state = MissionState::Active;
        j.latch(graph, graph.start);
        j.settle(graph, &mut effects);
    }
    JournalLoad {
        journal: j,
        kind: LoadKind::FromStart,
        effects,
    }
}

/// A fresh journal on `graph` with the saved scalars.
fn base(graph: &QuestGraph, saved: &Saved) -> MissionJournal {
    let mut j = MissionJournal::new(graph, saved.seed);
    j.state = saved.state;
    j.checkpoint = saved.checkpoint;
    j.sequence_tick = saved.sequence_tick;
    j.choices.clear();
    j.choices.extend_from_slice(&saved.choices);
    j
}

fn map_exact(j: &MissionJournal, t: &Tables) -> Option<Mapped> {
    let lines_up = t.nodes.len() == j.node_ids.len()
        && t.nodes.iter().zip(&j.node_ids).all(|(s, &id)| s.0 == id)
        && t.edges.len() == j.edge_ids.len()
        && t.edges
            .iter()
            .zip(&j.edge_ids)
            .all(|(s, &(f, to))| (s.0, s.1) == (f, to))
        && t.objectives.len() == j.objectives.len()
        && t.objectives
            .iter()
            .zip(&j.objectives)
            .all(|(s, o)| s.0 == o.id);
    // A count past its objective's need is damage: play would overflow it.
    let counts_fit = t
        .objectives
        .iter()
        .zip(&j.objectives)
        .all(|(s, o)| s.2 <= o.need);
    (lines_up && counts_fit).then(|| Mapped {
        nodes: t.nodes.iter().map(|n| n.1).collect(),
        edge_off: t.edges.iter().map(|e| e.2).collect(),
        objectives: t.objectives.iter().map(|o| (o.1, o.2)).collect(),
    })
}

/// Authored id to graph index.
struct Lookup {
    nodes: BTreeMap<NodeId, u32>,
    edges: BTreeMap<(NodeId, NodeId), u32>,
    objectives: BTreeMap<ObjectiveId, u32>,
}

impl Lookup {
    fn new(graph: &QuestGraph) -> Self {
        let ids = &graph.parts.nodes;
        Self {
            nodes: ids
                .iter()
                .enumerate()
                .map(|(i, n)| (n.0, i as u32))
                .collect(),
            edges: graph
                .parts
                .edges
                .iter()
                .enumerate()
                .map(|(e, &(f, t))| ((ids[f as usize].0, ids[t as usize].0), e as u32))
                .collect(),
            objectives: graph
                .objectives()
                .iter()
                .enumerate()
                .map(|(slot, o)| (o.id, slot as u32))
                .collect(),
        }
    }

    fn node(&self, id: NodeId) -> Option<u32> {
        self.nodes.get(&id).copied()
    }

    /// Saved progress laid onto a changed graph. Ids it no longer has are dropped; new nodes
    /// are dormant and new objectives hidden. A branch that had already chosen keeps its new
    /// edges off, since its answer was one of the edges it had (`known`).
    fn map(
        &self,
        graph: &QuestGraph,
        t: &Tables,
        known: &BTreeMap<(NodeId, NodeId), ()>,
    ) -> Mapped {
        let mut nodes = vec![NodeState::Dormant; graph.parts.nodes.len()];
        for &(id, state) in &t.nodes {
            if let Some(i) = self.node(id) {
                nodes[i as usize] = state;
            }
        }
        let mut edge_off = vec![false; graph.parts.edges.len()];
        for &(f, to, off) in &t.edges {
            if let Some(&e) = self.edges.get(&(f, to)) {
                edge_off[e as usize] = off;
            }
        }
        for (&ids, &e) in &self.edges {
            let from = graph.parts.edges[e as usize].0 as usize;
            if !known.contains_key(&ids)
                && nodes[from] == NodeState::Latched
                && matches!(graph.parts.nodes[from].1, QuestNodeKind::Branch { .. })
            {
                edge_off[e as usize] = true;
            }
        }
        let defs = graph.objectives();
        let mut objectives = vec![(ObjectiveState::Hidden, 0); defs.len()];
        for &(id, state, count) in &t.objectives {
            if let Some(&slot) = self.objectives.get(&id) {
                objectives[slot as usize] = (state, count.min(defs[slot as usize].need));
            }
        }
        // An armed objective node shows its objective, even one the save never saw.
        for (i, &state) in nodes.iter().enumerate() {
            if state == NodeState::Armed
                && let QuestNodeKind::Objective { .. } = graph.parts.nodes[i].1
            {
                let o = &mut objectives[graph.objective_slot[i] as usize];
                if o.0 == ObjectiveState::Hidden {
                    o.0 = ObjectiveState::Active;
                }
            }
        }
        Mapped {
            nodes,
            edge_off,
            objectives,
        }
    }
}

fn read_header(r: &mut Reader) -> Result<MissionId, NarrativeError> {
    let damaged = || invalid("damaged saved journal");
    if r.take::<4>().ok_or_else(damaged)? != *JOURNAL_MAGIC {
        return Err(invalid("not a saved journal"));
    }
    let version = r.u16().ok_or_else(damaged)?;
    if version > JOURNAL_VERSION {
        return Err(NarrativeError::BadVersion(version));
    }
    Ok(AssetId(u128::from_le_bytes(r.take().ok_or_else(damaged)?)))
}

/// `None` for damage; the inner error for a wrong header.
fn read_saved(bytes: &[u8]) -> Option<Result<Saved, NarrativeError>> {
    let mut r = Reader(bytes);
    let mission = match read_header(&mut r) {
        Ok(m) => m,
        Err(e) => return Some(Err(e)),
    };
    let graph = r.take::<32>()?;
    let seed = r.u64()?;
    let state = mission_state(r.u8()?)?;
    let checkpoint = read_opt(&mut r, 4)?.map(|c| c as u32);
    let sequence_tick = read_opt(&mut r, 8)?;
    let n = r.count(8)?;
    let mut choices = Vec::with_capacity(n);
    for _ in 0..n {
        choices.push((r.u32()?, r.u32()?));
    }
    let tables = read_tables(&mut r)?;
    let n = r.count(24)?;
    let mut snapshots = Vec::with_capacity(n);
    for _ in 0..n {
        let checkpoint = r.u32()?;
        let node = r.u32()?;
        let tables = read_tables(&mut r)?;
        let choices = r.u32()?;
        let q = r.count(4)?;
        let mut queued = Vec::with_capacity(q);
        for _ in 0..q {
            queued.push(r.u32()?);
        }
        snapshots.push(SavedSnapshot {
            checkpoint,
            node,
            tables,
            choices,
            queued,
        });
    }
    if !r.0.is_empty() {
        return None;
    }
    Some(Ok(Saved {
        mission,
        graph,
        seed,
        state,
        checkpoint,
        sequence_tick,
        choices,
        tables,
        snapshots,
    }))
}

fn read_tables(r: &mut Reader) -> Option<Tables> {
    let mut t = Tables::default();
    let n = r.count(5)?;
    for _ in 0..n {
        t.nodes.push((r.u32()?, node_state(r.u8()?)?));
    }
    let n = r.count(9)?;
    for _ in 0..n {
        t.edges.push((r.u32()?, r.u32()?, r.bool()?));
    }
    let n = r.count(7)?;
    for _ in 0..n {
        let id = r.u32()?;
        let state = objective_state(r.u8()?)?;
        t.objectives.push((id, state, r.u16()?));
    }
    Some(t)
}

fn put_opt(w: &mut Vec<u8>, v: Option<u64>, width: usize) {
    match v {
        None => w.push(0),
        Some(v) => {
            w.push(1);
            w.extend_from_slice(&v.to_le_bytes()[..width]);
        }
    }
}

fn read_opt(r: &mut Reader, width: usize) -> Option<Option<u64>> {
    if !r.bool()? {
        return Some(None);
    }
    Some(Some(match width {
        4 => u64::from(r.u32()?),
        _ => r.u64()?,
    }))
}

fn mission_state_byte(s: MissionState) -> u8 {
    match s {
        MissionState::Inactive => 0,
        MissionState::Active => 1,
        MissionState::Succeeded => 2,
        MissionState::Failed => 3,
    }
}

fn mission_state(b: u8) -> Option<MissionState> {
    Some(match b {
        0 => MissionState::Inactive,
        1 => MissionState::Active,
        2 => MissionState::Succeeded,
        3 => MissionState::Failed,
        _ => return None,
    })
}

fn node_state_byte(s: NodeState) -> u8 {
    match s {
        NodeState::Dormant => 0,
        NodeState::Armed => 1,
        NodeState::Latched => 2,
    }
}

fn node_state(b: u8) -> Option<NodeState> {
    Some(match b {
        0 => NodeState::Dormant,
        1 => NodeState::Armed,
        2 => NodeState::Latched,
        _ => return None,
    })
}

fn objective_state_byte(s: ObjectiveState) -> u8 {
    match s {
        ObjectiveState::Hidden => 0,
        ObjectiveState::Active => 1,
        ObjectiveState::Complete => 2,
        ObjectiveState::Failed => 3,
    }
}

fn objective_state(b: u8) -> Option<ObjectiveState> {
    Some(match b {
        0 => ObjectiveState::Hidden,
        1 => ObjectiveState::Active,
        2 => ObjectiveState::Complete,
        3 => ObjectiveState::Failed,
        _ => return None,
    })
}
