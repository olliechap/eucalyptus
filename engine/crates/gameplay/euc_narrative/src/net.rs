//! The mission journal over the network (NARR-07): the server sends objective state, and a
//! client that joins late catches up to it.
//!
//! The server owns mission state. Its `narrative.replicate_journal` system
//! ([`add_journal_replication`]) keeps one replicated entity whose [`NetJournal`] is the
//! [`MissionJournal`] resource's progress: the mission's state, each objective's state and
//! count, the last checkpoint and the sequence tick. The component is on the reliable `event`
//! stream and its class ([`JOURNAL_CLASS`]) is global, so every client gets every change, and a
//! client that joins in progress gets the journal as it stands with the entity's spawn.
//!
//! A client never holds a [`MissionJournal`] and never evaluates the graph. Its
//! `narrative.follow_journal` system ([`add_journal_follow`]) reads the proxy's [`NetJournal`]
//! against the client's own copy of the mission's graph and keeps a [`ReplicatedJournal`]
//! resource for the HUD and the game. Nothing a client does reaches the server's journal: no
//! message here travels to the server.
//!
//! The wire carries no authored text or ids, only progress in the graph's objective order, so
//! both ends need the same cooked mission. The graph's content hash travels with the journal,
//! and a client whose copy differs (or is missing) gets [`JournalSync::GraphMismatch`] (or
//! [`JournalSync::UnknownMission`]) and no view, never a view of the wrong objectives.
//!
//! Clients hold the server's latest journal, not every value it passed through: changes within
//! a tick, or while a message is lost, arrive as one. A change sends the whole component, so
//! [`MissionJournal::sequence_tick`] is sent as the journal holds it and must stay a value that
//! changes rarely (the tick a sequence started), never a counter that advances every tick.
//!
//! Not replicated: branch answers ([`MissionJournal::choices`]), node states, and the seed.

use std::sync::Arc;

use euc_ecs::{Component, Entity, QueryState, Resource, SystemDesc, World};
use euc_reflect::Reflect;
use euc_replication::{
    NetClass, NetClassDesc, NetReplicate, RegistryError, Replicated, ReplicationRegistryBuilder,
};
use euc_transport::{BitError, BitReader, BitWriter, NetCodec};

use crate::quest::{
    invalid, CheckpointId, MissionId, MissionJournal, MissionState, Objective, ObjectiveId,
    ObjectiveState, QuestGraph,
};
use crate::save::GraphResolver;
use crate::NarrativeError;

/// The most objectives a replicated mission may have. A mission with more is not replicated
/// ([`JournalReplication::error`]).
pub const MAX_NET_OBJECTIVES: usize = 64;

/// The journal entity's replication class: global, so it reaches every client wherever they
/// stand.
pub const JOURNAL_CLASS: &str = "mission_journal";

/// [`JOURNAL_CLASS`]'s base priority: above the default 1, so a late joiner in a large join gets
/// the journal early in its catch-up queue (NARR-14).
pub const JOURNAL_PRIORITY: f32 = 4.0;

/// The server's system that keeps the journal entity.
pub const REPLICATE_JOURNAL_SYSTEM: &str = "narrative.replicate_journal";
/// A client's system that keeps [`ReplicatedJournal`].
pub const FOLLOW_JOURNAL_SYSTEM: &str = "narrative.follow_journal";

const LEN_BITS: u32 = 7;
const STATE_BITS: u32 = 2;
const COUNT_BITS: u32 = 16;

/// Each objective's state and count, in the graph's objective order. At most
/// [`MAX_NET_OBJECTIVES`]; the unused entries are always zero, so equal lists compare equal.
#[derive(Reflect, Clone, Debug, PartialEq, Eq)]
pub struct NetObjectives {
    len: u8,
    states: [u8; MAX_NET_OBJECTIVES],
    counts: [u16; MAX_NET_OBJECTIVES],
}

impl Default for NetObjectives {
    fn default() -> Self {
        Self {
            len: 0,
            states: [0; MAX_NET_OBJECTIVES],
            counts: [0; MAX_NET_OBJECTIVES],
        }
    }
}

impl NetObjectives {
    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Adds an objective; `false` when the list is full, or when its length is already past
    /// [`MAX_NET_OBJECTIVES`] (a reflected value can carry one).
    pub fn push(&mut self, state: ObjectiveState, count: u16) -> bool {
        let i = self.len();
        if i >= MAX_NET_OBJECTIVES {
            return false;
        }
        self.states[i] = objective_bits(state);
        self.counts[i] = count;
        self.len += 1;
        true
    }

    /// The `i`th objective's state and count. `None` for every `i` when the length is past
    /// [`MAX_NET_OBJECTIVES`]: such a list is invalid, and [`NetCodec::encode`] refuses it too.
    pub fn get(&self, i: usize) -> Option<(ObjectiveState, u16)> {
        (i < self.len() && self.len() <= MAX_NET_OBJECTIVES)
            .then(|| (objective_from_bits(self.states[i]), self.counts[i]))
    }
}

fn objective_bits(state: ObjectiveState) -> u8 {
    match state {
        ObjectiveState::Hidden => 0,
        ObjectiveState::Active => 1,
        ObjectiveState::Complete => 2,
        ObjectiveState::Failed => 3,
    }
}

/// Every two-bit value is a state.
fn objective_from_bits(bits: u8) -> ObjectiveState {
    match bits & 3 {
        0 => ObjectiveState::Hidden,
        1 => ObjectiveState::Active,
        2 => ObjectiveState::Complete,
        _ => ObjectiveState::Failed,
    }
}

fn mission_bits(state: MissionState) -> u8 {
    match state {
        MissionState::Inactive => 0,
        MissionState::Active => 1,
        MissionState::Succeeded => 2,
        MissionState::Failed => 3,
    }
}

fn mission_from_bits(bits: u8) -> MissionState {
    match bits & 3 {
        0 => MissionState::Inactive,
        1 => MissionState::Active,
        2 => MissionState::Succeeded,
        _ => MissionState::Failed,
    }
}

// Objective states and counts: no entity reference (REPL-38).
euc_transport::no_entity_refs!(NetObjectives);

/// A 7-bit length, then two state bits and 16 count bits for each objective.
impl NetCodec for NetObjectives {
    const MAX_BITS: u32 = LEN_BITS + MAX_NET_OBJECTIVES as u32 * (STATE_BITS + COUNT_BITS);

    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        if self.len() > MAX_NET_OBJECTIVES {
            return Err(BitError::OutOfRange);
        }
        w.write_bits(u64::from(self.len), LEN_BITS)?;
        for i in 0..self.len() {
            w.write_bits(u64::from(self.states[i] & 3), STATE_BITS)?;
            w.write_bits(u64::from(self.counts[i]), COUNT_BITS)?;
        }
        Ok(())
    }

    /// Refuses a length past [`MAX_NET_OBJECTIVES`].
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let len = r.read_bits(LEN_BITS)? as usize;
        if len > MAX_NET_OBJECTIVES {
            return Err(BitError::OutOfRange);
        }
        let mut out = Self::default();
        for i in 0..len {
            out.states[i] = r.read_bits(STATE_BITS)? as u8;
            out.counts[i] = r.read_bits(COUNT_BITS)? as u16;
        }
        out.len = len as u8;
        Ok(out)
    }
}

/// The journal's progress on the wire. Ids and hashes travel as `i64` bit patterns (reflection
/// has no `u64`).
#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, condition = All)]
pub struct NetJournal {
    /// The mission's asset id: its high and low halves.
    pub mission_hi: i64,
    pub mission_lo: i64,
    /// The cooked graph's content hash, eight little-endian bytes to a field.
    pub graph_0: i64,
    pub graph_1: i64,
    pub graph_2: i64,
    pub graph_3: i64,
    /// 0 inactive, 1 active, 2 succeeded, 3 failed.
    #[net(range = 0..=3)]
    pub state: u8,
    pub has_checkpoint: bool,
    /// 0 without a checkpoint.
    pub checkpoint: u32,
    pub has_sequence_tick: bool,
    /// 0 without a sequence tick.
    pub sequence_tick: i64,
    pub objectives: NetObjectives,
}

impl Component for NetJournal {}

impl NetJournal {
    /// The journal's progress. Refuses a mission with more than [`MAX_NET_OBJECTIVES`]
    /// objectives.
    pub fn capture(journal: &MissionJournal) -> Result<Self, NarrativeError> {
        let mut objectives = NetObjectives::default();
        for o in &journal.objectives {
            if !objectives.push(o.state, o.count) {
                return Err(too_many(journal.objectives.len()));
            }
        }
        let hash = journal.graph_hash();
        let word = |i: usize| {
            let mut b = [0u8; 8];
            b.copy_from_slice(&hash[i * 8..i * 8 + 8]);
            i64::from_le_bytes(b)
        };
        Ok(Self {
            mission_hi: (journal.mission.0 >> 64) as i64,
            mission_lo: journal.mission.0 as i64,
            graph_0: word(0),
            graph_1: word(1),
            graph_2: word(2),
            graph_3: word(3),
            state: mission_bits(journal.state),
            has_checkpoint: journal.checkpoint.is_some(),
            checkpoint: journal.checkpoint.unwrap_or(0),
            has_sequence_tick: journal.sequence_tick.is_some(),
            sequence_tick: journal.sequence_tick.unwrap_or(0) as i64,
            objectives,
        })
    }

    pub fn mission(&self) -> MissionId {
        MissionId::from_parts(self.mission_hi, self.mission_lo)
    }

    /// The content hash of the graph the server's journal runs on.
    pub fn graph_hash(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, word) in [self.graph_0, self.graph_1, self.graph_2, self.graph_3]
            .into_iter()
            .enumerate()
        {
            out[i * 8..i * 8 + 8].copy_from_slice(&word.to_le_bytes());
        }
        out
    }
}

/// Builds a [`MissionId`] from the wire's halves.
trait FromParts {
    fn from_parts(hi: i64, lo: i64) -> Self;
}

impl FromParts for MissionId {
    fn from_parts(hi: i64, lo: i64) -> Self {
        Self((u128::from(hi as u64) << 64) | u128::from(lo as u64))
    }
}

/// Registers [`NetJournal`] and the global [`JOURNAL_CLASS`]. The game's shared setup calls it
/// on both ends.
pub fn register_replication(builder: &mut ReplicationRegistryBuilder) -> Result<(), RegistryError> {
    builder.register::<NetJournal>()?;
    // A global class is relevant everywhere; its radius is unused but must be above 0.
    builder.register_class(
        NetClassDesc::new(JOURNAL_CLASS, 1.0)
            .with_global(true)
            .with_base_priority(JOURNAL_PRIORITY),
    )?;
    Ok(())
}

/// The server's journal replication: the class its entity spawns as, the entity while a
/// mission is under way, and why the journal is not being sent when it cannot be.
#[derive(Clone, Debug, PartialEq)]
pub struct JournalReplication {
    pub class: NetClass,
    pub entity: Option<Entity>,
    /// Set while the mission cannot be replicated (too many objectives); no entity exists then.
    pub error: Option<NarrativeError>,
    /// How many missions were refused for having too many objectives. Each is logged once.
    pub refused: u32,
    /// The mission and graph the cap was last checked for, and whether it passed: the check
    /// (and a refusal's log line and message) happens once per mission, not every tick.
    checked: Option<(MissionId, [u8; 32], bool)>,
}

impl Resource for JournalReplication {}

/// Adds the server's `narrative.replicate_journal` system. `class` is the registry's
/// [`JOURNAL_CLASS`]. Add it after the mission system, so a tick's progress is sent that tick.
/// Only the server adds it. A second call does nothing: the first call's entity and system
/// stay.
pub fn add_journal_replication(world: &mut World, class: NetClass) {
    if world.resource::<JournalReplication>().is_some() {
        return;
    }
    world.insert_resource(JournalReplication {
        class,
        entity: None,
        error: None,
        refused: 0,
        checked: None,
    });
    world.add_system_with(
        SystemDesc {
            name: REPLICATE_JOURNAL_SYSTEM,
            reads: &[],
            writes: &[],
        },
        replicate_journal,
    );
}

/// Makes the journal entity match the [`MissionJournal`] resource: spawned while there is one,
/// rewritten when its progress changed, despawned when the mission is gone. A tick on which
/// nothing changed allocates nothing.
pub fn replicate_journal(world: &mut World) {
    let Some(rep) = world.resource::<JournalReplication>() else {
        return;
    };
    let (class, held, checked) = (rep.class, rep.entity, rep.checked);
    let entity = held.filter(|&e| world.is_alive(e));
    let journal = world.resource::<MissionJournal>();
    // The cap, once for each mission and graph.
    let key = journal.map(|j| (j.mission, j.graph_hash()));
    let fits = match (key, checked) {
        (None, _) => None,
        (Some((m, g)), Some((cm, cg, fits))) if (m, g) == (cm, cg) => Some(fits),
        (Some((m, g)), _) => {
            let count = journal.map_or(0, |j| j.objectives.len());
            let fits = count <= MAX_NET_OBJECTIVES;
            let error = (!fits).then(|| {
                tracing::warn!(
                    mission = %format_args!("{:#034x}", m.0),
                    objectives = count,
                    max = MAX_NET_OBJECTIVES,
                    "mission journal not replicated: too many objectives"
                );
                too_many(count)
            });
            if let Some(rep) = world.resource_mut::<JournalReplication>() {
                rep.checked = Some((m, g, fits));
                rep.refused += u32::from(!fits);
                rep.error = error;
            }
            Some(fits)
        }
    };
    let net = match fits {
        Some(true) => world
            .resource::<MissionJournal>()
            .and_then(|j| NetJournal::capture(j).ok()),
        _ => None,
    };
    let entity = match net {
        Some(net) => {
            let entity = entity.unwrap_or_else(|| {
                let e = world.spawn();
                let _ = world.insert(
                    e,
                    NetReplicate {
                        class,
                        template: None,
                    },
                );
                e
            });
            if world.get::<NetJournal>(entity) != Some(&net) {
                let _ = world.insert(entity, net);
            }
            Some(entity)
        }
        None => {
            if let Some(e) = entity {
                let _ = world.despawn(e);
            }
            None
        }
    };
    if (entity != held || (fits.is_none() && checked.is_some()))
        && let Some(rep) = world.resource_mut::<JournalReplication>()
    {
        rep.entity = entity;
        if fits.is_none() {
            // The mission is gone: the next one is checked afresh.
            rep.checked = None;
            rep.error = None;
        }
    }
}

fn too_many(count: usize) -> NarrativeError {
    invalid(format!(
        "a replicated mission has at most {MAX_NET_OBJECTIVES} objectives, and this one has {count}"
    ))
}

/// The server's journal as a client sees it. Read-only: the server owns mission state.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplicatedJournal {
    pub mission: MissionId,
    pub state: MissionState,
    /// In the graph's order, with the client graph's text and the server's progress.
    pub objectives: Vec<Objective>,
    pub checkpoint: Option<CheckpointId>,
    pub sequence_tick: Option<u64>,
}

impl Resource for ReplicatedJournal {}

impl ReplicatedJournal {
    /// What a client holding `graph` shows for `net`; `None` when `graph` is not the graph the
    /// server's journal runs on.
    pub fn resolve(net: &NetJournal, graph: &QuestGraph) -> Option<Self> {
        let defs = graph.objectives();
        if graph.mission() != net.mission()
            || graph.content_hash() != net.graph_hash()
            || defs.len() != net.objectives.len()
        {
            return None;
        }
        let objectives = defs
            .iter()
            .enumerate()
            .map(|(i, def)| {
                let (state, count) = net.objectives.get(i)?;
                Some(Objective {
                    id: def.id,
                    text: def.text,
                    state,
                    count,
                    need: def.need,
                    optional: def.optional,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            mission: net.mission(),
            state: mission_from_bits(net.state),
            objectives,
            checkpoint: net.has_checkpoint.then_some(net.checkpoint),
            sequence_tick: net.has_sequence_tick.then_some(net.sequence_tick as u64),
        })
    }

    /// What a client in step with `journal` holds: the server side of the comparison.
    pub fn of(journal: &MissionJournal) -> Self {
        Self {
            mission: journal.mission,
            state: journal.state,
            objectives: journal.objectives.clone(),
            checkpoint: journal.checkpoint,
            sequence_tick: journal.sequence_tick,
        }
    }

    pub fn objective(&self, id: ObjectiveId) -> Option<&Objective> {
        self.objectives.iter().find(|o| o.id == id)
    }
}

/// Where a client's view of the journal stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalSync {
    /// The server has no mission under way, or its journal has not arrived yet.
    NoMission,
    /// [`ReplicatedJournal`] is the server's journal.
    Synced,
    /// The client has no graph for the server's mission.
    UnknownMission(MissionId),
    /// The client's graph for the mission is not the server's.
    GraphMismatch(MissionId),
}

/// A client's journal follower: how it finds graphs, and the last wire value it resolved.
pub struct JournalFollow {
    resolve: Box<GraphResolver>,
    pub sync: JournalSync,
    seen: Option<NetJournal>,
}

impl Resource for JournalFollow {}

impl JournalFollow {
    /// A follower that has seen nothing yet. Inserting one replaces a client's resolver.
    pub fn new(
        resolve: impl Fn(MissionId) -> Option<Arc<QuestGraph>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            resolve: Box::new(resolve),
            sync: JournalSync::NoMission,
            seen: None,
        }
    }
}

type JournalQuery = QueryState<(Entity, &'static NetJournal), ()>;

/// Adds a client's `narrative.follow_journal` system, which resolves missions through
/// `resolve`. Only clients add it. A second call replaces the resolver and adds no second
/// system.
pub fn add_journal_follow(
    world: &mut World,
    resolve: impl Fn(MissionId) -> Option<Arc<QuestGraph>> + Send + Sync + 'static,
) {
    let again = world.resource::<JournalFollow>().is_some();
    world.insert_resource(JournalFollow::new(resolve));
    if again {
        return;
    }
    // The system keeps its query, so a tick does not build one.
    let mut query: Option<JournalQuery> = None;
    world.add_system_with(
        SystemDesc {
            name: FOLLOW_JOURNAL_SYSTEM,
            reads: &[],
            writes: &[],
        },
        move |world: &mut World| {
            let query = query.get_or_insert_with(|| world.query());
            follow(world, query);
        },
    );
}

/// Makes [`ReplicatedJournal`] match the replicated [`NetJournal`]: present and current while
/// the server's journal resolves against the client's graph, absent otherwise. Does nothing
/// while the wire value is unchanged and resolved. The system [`add_journal_follow`] adds does
/// the same without building a query each tick.
pub fn follow_journal(world: &mut World) {
    let mut query = world.query();
    follow(world, &mut query);
}

fn follow(world: &mut World, query: &mut JournalQuery) {
    // One journal entity exists; were there ever two, the lowest entity wins on every client.
    let net = query
        .iter(world)
        .min_by_key(|(e, _)| e.to_bits())
        .map(|(_, n)| n.clone());
    let Some(follow) = world.resource::<JournalFollow>() else {
        return;
    };
    // An unresolved journal is tried again every tick: the client's copy of the mission may
    // load, or be replaced by the right one, after the journal arrived.
    if net == follow.seen && (net.is_none() || follow.sync == JournalSync::Synced) {
        return;
    }
    let (sync, view) = match &net {
        None => (JournalSync::NoMission, None),
        Some(n) => match (follow.resolve)(n.mission()) {
            None => (JournalSync::UnknownMission(n.mission()), None),
            Some(graph) => match ReplicatedJournal::resolve(n, &graph) {
                Some(view) => (JournalSync::Synced, Some(view)),
                None => (JournalSync::GraphMismatch(n.mission()), None),
            },
        },
    };
    match view {
        Some(view) => world.insert_resource(view),
        None => {
            world.remove_resource::<ReplicatedJournal>();
        }
    }
    if let Some(follow) = world.resource_mut::<JournalFollow>() {
        follow.sync = sync;
        follow.seen = net;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};

    fn round_trip(v: &NetObjectives) -> NetObjectives {
        let mut buf = [0u8; 256];
        let mut w = BitWriter::new(&mut buf);
        v.encode(&mut w).unwrap();
        let used = w.finish();
        NetObjectives::decode(&mut BitReader::new(&buf[..used])).unwrap()
    }

    #[test]
    fn objectives_round_trip_at_every_length() {
        let states = [
            ObjectiveState::Hidden,
            ObjectiveState::Active,
            ObjectiveState::Complete,
            ObjectiveState::Failed,
        ];
        let mut v = NetObjectives::default();
        assert_eq!(round_trip(&v), v);
        for i in 0..MAX_NET_OBJECTIVES {
            assert!(v.push(states[i % 4], (i as u16).wrapping_mul(1021)));
            let back = round_trip(&v);
            assert_eq!(back, v);
            assert_eq!(
                back.get(i),
                Some((states[i % 4], (i as u16).wrapping_mul(1021)))
            );
            assert_eq!(back.get(i + 1), None);
        }
        assert!(!v.push(ObjectiveState::Active, 1), "the 65th is refused");
        assert_eq!(v.len(), MAX_NET_OBJECTIVES);
        let mut buf = [0u8; 256];
        let mut w = BitWriter::new(&mut buf);
        v.encode(&mut w).unwrap();
        assert_eq!(
            w.finish(),
            (NetObjectives::MAX_BITS as usize).div_ceil(8),
            "a full list is exactly MAX_BITS"
        );
    }

    /// A reflected value can carry any `u8` length (NARR-14, C8): past the cap, nothing reads,
    /// nothing is added, and encoding refuses it, rather than indexing past the arrays.
    #[test]
    fn a_reflected_length_past_the_cap_is_invalid() {
        for len in [MAX_NET_OBJECTIVES as u8 + 1, 127, 200, u8::MAX] {
            let mut v = NetObjectives {
                len,
                ..NetObjectives::default()
            };
            for i in [
                0,
                MAX_NET_OBJECTIVES - 1,
                MAX_NET_OBJECTIVES,
                usize::from(len) - 1,
            ] {
                assert_eq!(v.get(i), None, "len {len}, index {i}");
            }
            assert!(!v.push(ObjectiveState::Active, 1));
            assert_eq!(v.len(), usize::from(len));
            let mut buf = [0u8; 256];
            assert_eq!(
                v.encode(&mut BitWriter::new(&mut buf)),
                Err(BitError::OutOfRange)
            );
        }
    }

    #[test]
    fn a_length_past_the_cap_is_refused() {
        for len in MAX_NET_OBJECTIVES as u64 + 1..1 << LEN_BITS {
            let mut buf = [0xffu8; 256];
            let mut w = BitWriter::new(&mut buf);
            w.write_bits(len, LEN_BITS).unwrap();
            let _ = w.finish();
            assert_eq!(
                NetObjectives::decode(&mut BitReader::new(&buf)),
                Err(BitError::OutOfRange),
                "length {len}"
            );
        }
    }

    #[test]
    fn no_bytes_panic_the_decoder_and_what_decodes_is_canonical() {
        let mut rng = Rng::stream(7, StreamId::from_name("narrative.net.fuzz"));
        for _ in 0..10_000 {
            let mut buf = [0u8; 150];
            let len = (rng.next_u32() % 150) as usize;
            for b in &mut buf[..len] {
                *b = rng.next_u32() as u8;
            }
            if let Ok(v) = NetObjectives::decode(&mut BitReader::new(&buf[..len])) {
                assert_eq!(round_trip(&v), v);
                assert!(v.states[v.len()..].iter().all(|&s| s == 0));
                assert!(v.counts[v.len()..].iter().all(|&c| c == 0));
            }
        }
    }

    #[test]
    fn a_full_journal_is_1755_bits() {
        assert_eq!(NetObjectives::MAX_BITS, 1_159);
        assert_eq!(NetJournal::MAX_BITS, 1_755);
    }

    #[test]
    fn mission_ids_and_states_survive_the_wire_halves() {
        for id in [
            0u128,
            1,
            u128::MAX,
            0x8000_0000_0000_0000_8000_0000_0000_0001,
        ] {
            let hi = (id >> 64) as i64;
            let lo = id as i64;
            assert_eq!(MissionId::from_parts(hi, lo).0, id);
        }
        for s in [
            MissionState::Inactive,
            MissionState::Active,
            MissionState::Succeeded,
            MissionState::Failed,
        ] {
            assert_eq!(mission_from_bits(mission_bits(s)), s);
        }
        for s in [
            ObjectiveState::Hidden,
            ObjectiveState::Active,
            ObjectiveState::Complete,
            ObjectiveState::Failed,
        ] {
            assert_eq!(objective_from_bits(objective_bits(s)), s);
        }
    }
}
