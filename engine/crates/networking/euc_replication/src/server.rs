//! The server core: NetEntity ids, the per-client views, baselines and deltas (REPL-04), the
//! full-state oracle (REPL-03), ownership and the owner slot (REPL-08), and RPCs (REPL-05).

mod record;

pub(crate) use record::replay_shutdown_wait;
pub use record::{ReplayStatus, REPLAY_SHUTDOWN_FLOOR, REPLAY_SHUTDOWN_WAIT};

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use euc_asset_db::AssetId;
use euc_ecs::{ComponentId, Entity, World};
use euc_kernel::JobSystem;
use euc_transport::{
    AckState, BitReader, BitWriter, ChannelId, Connection, ConnectionId, DisconnectReason,
    Endpoint, MessageId, SendError, TransportEvents, MAX_PACKETS_PER_FLUSH,
};

use crate::agreed::{self, AgreedSettings};
use crate::gather::Gatherer;
use crate::history::{StateBuf, StateHistory};
use crate::priority::{self, Budget, Candidate};
use crate::records::{
    Base, ByEntity, Facts, Hot, Reliable, Table, Views, FACTS_VALUES, OWNS, SAME_TEAM, SWEEP_TICKS,
};
use crate::relevancy::{
    ClientRelevancy, Erased, Relevancy, RelevancyExplanation, RelevancyRequests,
};
use crate::relevancy::{Link, PassScratch};
use crate::rpc::{
    clear_rejected, count_rejected, prune_rejection_totals, push_rejected, Buckets,
    MAX_RECORDED_REJECTIONS,
};
use crate::state::{JoinStatus, ReplicatedState, SendReport};
use crate::wire::{
    self, varuint_bits, Enc, Hello, DYNAMIC_INDEX_LIMIT, KIND_DESPAWN, KIND_EVENT_STATE,
    KIND_HELLO, KIND_NACK, KIND_OWNERSHIP, KIND_RPC, KIND_SNAPSHOT, KIND_SPAWN, KIND_SPAWN_BATCH,
    MAX_NACK, MAX_OWNER_SLOT, RPC_HEADER_BITS, SNAPSHOT_FIXED_BITS, WIRE_VERSION,
};
use crate::{
    ByteCount, ClientReplicationStats, ClientView, ComponentNetId, NetClass, NetEntity, NetId,
    NetOrigin, NetRelevancyParent, NetReplicate, NetTeam, NetViews, Owner, OwnerChange,
    RelevancyMode, RelevancyPolicy, ReplicationChannels, ReplicationCondition, ReplicationConfig,
    ReplicationError, ReplicationRegistry, Rpc, RpcDirection, RpcRejectReason, RpcRejected,
    RpcStats, StreamKind, ViewPoint, MAX_PARENT_DEPTH, MAX_QUEUED_RPCS, MAX_RPC_BYTES,
};

/// The tick rate a server's `Hello` carries until [`ReplicationServer::set_tick_rate`].
const DEFAULT_TICK_RATE: u16 = 60;

/// Owned entities per client per tick that resend every tick until acked; the rest resend on
/// loss. REPL-07's accumulator replaces the cap.
const OWNED_RESEND_CAP: usize = 8;
/// How long an `events` message a client has not been given may wait before the connection
/// ends with [`DisconnectReason::Timeout`] (REPL-33, A4): `net.timeout_s`'s default. The probe
/// is one undelivered message, re-armed with the last one sent when it is delivered, so the
/// oldest undelivered message ends the connection within twice this.
/// Transport resends a reliable unit at least once a second, so an honest connection does not
/// stall for this long; a path that drops one size of datagram, or a dead or hostile peer, does,
/// and every later `Despawn`, `Ownership` and RPC is stuck behind it.
const RELIABLE_STALL_TIMEOUT_S: u64 = 10;

/// The share of a joining client's available budget its catch-up batches may spend in one send
/// (REPL-10): three quarters. The rest stays for the snapshots of what the client already
/// holds, so a join does not freeze what is on screen. A constant, not a setting: REPL-13 needs
/// a join rate above the steady budget and decides the knob's shape then.
const JOIN_SHARE: (u64, u64) = (3, 4);

/// The most bytes of a client's catch-up batches that may be unacked at once: half of
/// transport's default unacked cap (`net.reliable_unacked_cap_kb`, 64), so `events` is never
/// refused behind a join, and what a client that acks nothing can hold on the server.
const JOIN_IN_FLIGHT_BYTES: usize = 32 * 1024;

/// The share of one send's budget a client's enters may spend as `Spawn`s on `events`
/// (REPL-31): one half. Past it, in weight order, the rest go through the catch-up path as a
/// join's do, so a teleport into a dense area is paced under the budget instead of put on
/// `events` in debt. The client's own entities and [`crate::EnterPromptly`] ones always go on
/// `events`, and the first of the others always goes. A constant, not a setting (the
/// 2026-12-15 ruling); with data it may be set anywhere in [1/4, 1].
const MASS_ENTER_SHARE: (u64, u64) = (1, 2);

/// Seconds a catch-up batch may stay unacked before the join is given up and the client
/// disconnected: `net.timeout_s`'s default. It bounds how long a client that acks nothing
/// holds its batches and the indices of entities that despawned in flight.
const JOIN_ACK_TIMEOUT_S: u64 = 10;

/// One entity a catch-up batch carried, until the batch is acked.
#[derive(Debug)]
struct JoinEntry {
    net: NetEntity,
    /// The `owned` bit the entry carried.
    owned: bool,
    /// The values the entry carried: the view's stored ones once the batch is acked, so the
    /// next `EventState` walk sends exactly what changed in flight.
    reliable: Reliable,
}

/// A catch-up batch in flight.
#[derive(Debug)]
struct JoinFlight {
    id: MessageId,
    tick: u64,
    bytes: usize,
    entries: Vec<JoinEntry>,
}

/// A client's join in progress (REPL-10). The entities relevant at its first send are queued
/// here and go in `SpawnBatch`es on `blob`, under a share of its budget; each counts as spawned
/// when its batch is acked. For one view an entity is in exactly one state: queued, in flight,
/// spawned, or none of them.
#[derive(Debug, Default)]
struct Join {
    /// Whether the first walk has queued the catch-up set. Later enters are `Spawn`s on
    /// `events`.
    started: bool,
    /// The queue, in send order: owned first, then by weight, then by NetEntity. An entry
    /// whose state is no longer queued is skipped when it is reached.
    queue: VecDeque<NetEntity>,
    /// Queued entities (`None`) and ones in flight (their batch's `seq`).
    state: BTreeMap<NetEntity, Option<u32>>,
    /// How many are queued.
    queued: u32,
    flights: VecDeque<JoinFlight>,
    in_flight_bytes: usize,
    /// The next batch's `seq`.
    seq: u32,
    /// Whether the batch with `remaining` 0 has gone: the join's last, or a later round's.
    closed: bool,
    /// Catch-up rounds a mass enter opened after the join closed (REPL-31).
    rounds: u32,
    /// The ticks of the first walk and of the last batch's ack.
    began: Option<u64>,
    done: Option<u64>,
    batches: u32,
    entries: u32,
    bytes: u64,
    overdrafts: u32,
    /// The least the budget held after a send's batches, none an overdraft, in bits (C6).
    least_budget_bits: Option<i64>,
}

impl Join {
    fn in_flight(&self, net: NetEntity) -> bool {
        matches!(self.state.get(&net), Some(Some(_)))
    }

    /// Takes a queued entity out of the queue's count; its queue entry is skipped later.
    fn unqueue(&mut self, net: NetEntity) {
        if self.state.get(&net) == Some(&None) {
            self.state.remove(&net);
            self.queued -= 1;
        }
    }
}

/// Where a parented entity's chain leads (REPL-26).
enum Root {
    Found(NetEntity),
    Pending,
    Missing,
    Cycle,
}

/// The clients an ownership note concerns: the current owner, the new one, and one a replaced
/// or cancelled change had named.
type Concerned = [Option<ConnectionId>; 3];

/// How the server sends snapshot state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendMode {
    /// Deltas against acked baselines (REPL-04).
    #[default]
    Delta,
    /// Every spawned entity's whole filtered state every tick: the oracle (REPL-03's behaviour on
    /// the v2 wire). Shares no state with `Delta`'s gather or history.
    FullState,
}

/// The server's record of a replicated entity.
#[derive(Debug)]
struct Record {
    entity: Entity,
    class: NetClass,
    template: Option<AssetId>,
    /// The entity's `Owner`, as last gathered.
    owner: Option<ConnectionId>,
    /// Its `NetTeam`, as last gathered (REPL-06).
    team: Option<NetTeam>,
    /// It held [`crate::EnterPromptly`] when it got its NetEntity (REPL-31).
    prompt: bool,
}

/// Snapshot bits a client was sent, by class and by component (REPL-11). The bits of a body
/// that belong to no one component (its count, masks and flags) count to its class only. Grown
/// once to the registry's size, then only added to.
#[derive(Debug, Default)]
struct Bandwidth {
    by_class: Vec<u64>,
    by_component: Vec<u64>,
    /// Bits by entity index, with the id they count for (REPL-37): a reused index starts over.
    /// Under `tools` only (PR #630 review S3): 16 bytes a slot up to the highest index sent to
    /// the client, about 1 MB a client at 60,000 indices, so a shipping server keeps none.
    #[cfg(feature = "tools")]
    by_entity: Vec<(NetEntity, u64)>,
}

impl Bandwidth {
    fn add(&mut self, net: NetEntity, class: Option<NetClass>, body: Body, parts: &[(u16, u32)]) {
        #[cfg(feature = "tools")]
        {
            let i = net.index() as usize;
            if self.by_entity.len() <= i {
                self.by_entity.resize(i + 1, (NetEntity::from_bits(0), 0));
            }
            let slot = &mut self.by_entity[i];
            if slot.0 != net {
                *slot = (net, 0);
            }
            slot.1 += u64::from(body.bits);
        }
        #[cfg(not(feature = "tools"))]
        let _ = net;
        if let Some(c) = class {
            let i = usize::from(c.index());
            if self.by_class.len() <= i {
                self.by_class.resize(i + 1, 0);
            }
            self.by_class[i] += u64::from(body.bits);
        }
        let (start, len) = (body.parts.0 as usize, body.parts.1 as usize);
        for &(id, bits) in parts.get(start..start + len).unwrap_or(&[]) {
            let i = usize::from(id);
            if self.by_component.len() <= i {
                self.by_component.resize(i + 1, 0);
            }
            self.by_component[i] += u64::from(bits);
        }
    }
}

/// One connection's view: what transport has accepted for it.
#[derive(Debug, Default)]
struct ClientState {
    /// Snapshot bits sent by class and component, for tools (REPL-11).
    bandwidth: Bandwidth,
    hello_sent: bool,
    /// The server `Hello`'s message, until transport acks it.
    hello_id: Option<MessageId>,
    hello_acked: bool,
    hello_ok: bool,
    /// Its spawned entities' records (REPL-21).
    spawned: Views,
    /// Entities whose `pending` flag is set, unordered, possibly repeated.
    queue: Vec<NetEntity>,
    /// The byte budget (REPL-07), and whether transport has been told the peak.
    budget: Budget,
    budget_told: bool,
    /// The index of the last unchanged owned entity sent past the cap: the next send's turn
    /// starts after it.
    owned_turn: Option<u32>,
    /// Entries the last send wrote, which sizes the next send's ordering.
    last_written: usize,
    /// Entities the budget held back, by the tick their age counts from (`covered`, or birth),
    /// the oldest first. Each has its `pending` flag set, as queued ones do, and
    /// is held at most once.
    backlog: Vec<(u64, NetEntity)>,
    /// The relevancy epoch the slots' cached weights were last checked against.
    seen_epoch: u32,
    /// Sends, sends that hit the budget, bytes and snapshot entities sent, for
    /// [`ReplicationServer::client_stats`].
    sends: u64,
    saturated: u64,
    /// Entities `judge` added this send only because they were unsettled.
    unsettled_judged: Vec<NetEntity>,
    /// Spawned entities whose `Spawn` the client has not been given yet, with its message,
    /// sorted by entity (REPL-33). A snapshot sent while an entity is listed makes no baseline:
    /// the client may have dropped it before the `Spawn` applied.
    undelivered: Vec<(NetEntity, MessageId)>,
    /// An `events` message not yet delivered, with its send tick: its age bounds how long
    /// `events` has stalled (REPL-33, A4).
    stall_probe: Option<(MessageId, u64)>,
    /// The last `events` message sent, with its send tick: the next probe when the probe is
    /// delivered (REPL-33's review F2).
    last_events: Option<(MessageId, u64)>,
    /// This send's `Despawn`s, for [`forget_gone`]; empty between sends.
    gone: Vec<NetEntity>,
    bytes: u64,
    sent_entities: u64,
    /// Snapshot messages in flight, oldest first, by `MessageId`.
    flights: VecDeque<Flight>,
    /// The flights' entities, in flight order; `members[0]` is entity number `member_base`.
    members: VecDeque<Member>,
    member_base: u64,
    /// `SnapshotNack` entities honoured this tick.
    nacked: usize,
    /// The snapshot limit, in bits, `oversize` was judged against.
    sized_for: u64,
    /// Entities the next `EventState` walk must look at although nothing about them changed
    /// (delta mode): new ones, and ones a refused write skipped. Unordered, possibly repeated.
    dirty: Vec<NetEntity>,
    /// Whether the view has walked the table once. After that its `Despawn`s and `Spawn`s come
    /// from each send's retired and new entities and `pending_*` (REPL-20).
    walked: bool,
    /// `Despawn`s a refused or failed write held back, sorted.
    pending_despawn: Vec<NetEntity>,
    /// `Spawn`s a refused or failed write held back, sorted.
    pending_spawn: Vec<NetEntity>,
    /// Entities whose `Spawn` fits no message (REPL-10): counted, logged once and not encoded
    /// again until their state, facts or owner change, or they come back into view. Sorted.
    parked: Vec<NetEntity>,
    /// The join in progress, and its counts after it.
    join: Join,
    /// Owned entities sent last tick whose `covered` went back to `acked`: candidates again
    /// until acked (at most [`OWNED_RESEND_CAP`]).
    resend: Vec<NetEntity>,
    /// The spawned entities this client owns, sorted: a candidate in every snapshot to it
    /// (REPL-24).
    owned: Vec<NetEntity>,
    /// Entities whose `Ownership` a refused write held back, or a `Spawn` owes. Unordered,
    /// possibly repeated.
    ownership: Vec<NetEntity>,
    /// Netcode's owner slot for the next send (REPL-08), and whether it is set.
    slot: Vec<u8>,
    slot_set: bool,
    /// The `SnapshotMsg`s that carried the owner slot and are not settled yet, with their send
    /// ticks, oldest first; at most [`SLOT_FLIGHTS`] (NETC-32).
    slot_flights: VecDeque<(MessageId, u64)>,
    /// The send tick of the newest acked `SnapshotMsg` that carried the owner slot.
    slot_acked: Option<u64>,
    /// `ToClient` RPCs for the next send, encoded, with their reliability (REPL-05).
    rpc_out: Vec<(bool, Vec<u8>)>,
    /// The rate-limit buckets of the `ToServer` RPCs this client has sent.
    buckets: Buckets,
    /// Rejections recorded in `RpcRejections` since it was last emptied.
    rejections_recorded: usize,
    /// Whether a reliable multicast copy was dropped for a full queue, and warned about.
    warned_multicast: bool,
    /// Its view point, team and relevant set (REPL-06).
    rel: ClientRelevancy,
}

/// A `Multicast` RPC for the next send.
#[derive(Debug)]
struct Multicast {
    /// The RPC's id.
    id: u16,
    about: NetEntity,
    reliable: bool,
    bytes: Vec<u8>,
}

/// A `SnapshotMsg` in flight.
#[derive(Clone, Copy, Debug)]
struct Flight {
    id: MessageId,
    tick: u64,
    /// Its first member, counted from the client's first member ever.
    start: u64,
    len: u32,
    done: bool,
}

/// An entity a `SnapshotMsg` carried.
#[derive(Clone, Copy, Debug)]
struct Member {
    net: NetEntity,
    full: bool,
    facts: Facts,
    /// A nack dropped this delta: its ack no longer makes a baseline.
    dropped: bool,
}

/// One entity's encoded state this tick, before per-client filtering (the full-state mode).
struct Gathered {
    components: Vec<(ComponentNetId, Enc)>,
}

/// What a send to one connection did.
enum Put {
    Sent(MessageId),
    Blocked,
    TooBig,
    Closed,
    Failed,
}

/// One encoded entity body in this tick's arena.
#[derive(Clone, Copy, Debug)]
struct Body {
    start: usize,
    bits: u32,
    empty: bool,
    /// Its bits per component in the scratch `parts` (REPL-11): `(start, len)`.
    parts: (u32, u32),
}

/// A serialise-once cache entry: (NetEntity, baseline tick or full, facts) to a body.
#[derive(Clone, Copy, Debug)]
struct Cached {
    base: Option<u64>,
    facts: Facts,
    body: Body,
    next: u32,
}

const NO_ENTRY: u32 = u32::MAX;

/// An entity placed in the message being built.
#[derive(Clone, Copy, Debug)]
struct Planned {
    offset: u64,
    net: NetEntity,
    body: Body,
    full: bool,
    facts: Facts,
    /// Written only because the entity was unsettled (`SendReport::unsettled_records`).
    unsettled: bool,
}

/// Scratch reused across ticks, so a steady send allocates nothing.
#[derive(Debug, Default)]
struct Scratch {
    /// This send's sampled snapshot digests (REPL-47), moved into the rings after it.
    #[cfg(feature = "tools")]
    digests: Vec<crate::digest::SnapshotDigest>,
    #[cfg(feature = "tools")]
    digest_state: StateBuf,
    nets: Vec<NetEntity>,
    spawns: Vec<NetEntity>,
    /// A send's enters as the mass-enter share orders them (REPL-31): not prompt, then by
    /// weight, the NetEntity and the `Spawn`'s bits.
    enters: Vec<(bool, std::cmp::Reverse<u8>, NetEntity, u64)>,
    /// A view's dirty entities this send, sorted.
    dirty: Vec<NetEntity>,
    candidates: Vec<NetEntity>,
    /// The candidates as the selection sees them (REPL-07), and unchanged owned ones.
    ranked: Vec<Candidate>,
    idle: Vec<Candidate>,
    /// The backlog's arrivals this send, a merge buffer, and priorities for the cut.
    arrivals: Vec<(u64, NetEntity)>,
    merged: Vec<(u64, NetEntity)>,
    best: priority::Best,
    counts: Vec<u32>,
    /// The slots of `candidates`, in step.
    slots: Vec<u32>,
    /// This tick's changed entities the client's backlog holds, with their slots.
    held_changed: Vec<(NetEntity, u32)>,
    plan: Vec<Planned>,
    offsets: Vec<u64>,
    msg: Vec<u8>,
    arena: Vec<u8>,
    /// Each body's bits per component, `(component index, bits)`, cleared with `arena`
    /// (REPL-11's bandwidth by component).
    parts: Vec<(u16, u32)>,
    base: StateBuf,
    target: StateBuf,
    cache: Vec<Cached>,
    /// Per entry of the tick's change list, its first cache entry.
    heads: Vec<u32>,
    /// Entities whose `Ownership` goes to the client being sent to.
    owned: Vec<NetEntity>,
    /// The view's resent owned entities, during its send.
    resent: Vec<NetEntity>,
    /// Clients whose join timed out this send (REPL-10): disconnected after the sends.
    timed_out: Vec<ConnectionId>,
    /// The entries of the catch-up batch being built: the entity, its `spawn_msgs` slot and
    /// its `owned` bit.
    picked: Vec<(NetEntity, u32, bool)>,
    /// By NetEntity index: its position in this tick's change list, when `tick` is this one.
    change_pos: Vec<ChangePos>,
    /// This tick's `Spawn`s, encoded once per (NetEntity, facts) and shared by every client
    /// with those facts (REPL-20): the message and the components it carries.
    spawn_msgs: Vec<SpawnMsg>,
    /// By NetEntity index: this tick's `spawn_msgs` entries.
    spawn_at: Vec<FactsAt>,
    /// This tick's filtered state per (NetEntity, facts), shared by every client with those
    /// facts (REPL-20, keyed on the whole facts value since REPL-06), and by NetEntity index
    /// its entries.
    facts_bufs: Vec<FactsState>,
    facts_used: usize,
    state_at: Vec<FactsAt>,
}

impl Scratch {
    /// Empties the last send's and lays out this one's cache: one head per changed entity, and
    /// more as other entities are encoded (REPL-07: a waiting entity is encoded once per base
    /// and facts for every client too).
    fn begin(&mut self, changes: &[NetEntity], indices: usize, tick: u64) {
        self.heads.clear();
        self.heads.resize(changes.len(), NO_ENTRY);
        if self.change_pos.len() < indices {
            self.change_pos.resize(indices, ChangePos::default());
        }
        for (pos, net) in changes.iter().enumerate() {
            if let Some(c) = self.change_pos.get_mut(net.index() as usize) {
                *c = ChangePos {
                    tick,
                    net: net.to_bits(),
                    pos: pos as u32,
                };
            }
        }
        self.cache.clear();
        self.arena.clear();
        self.parts.clear();
        self.spawn_msgs.clear();
        self.facts_used = 0;
        self.timed_out.clear();
        #[cfg(feature = "tools")]
        self.digests.clear();
    }
}

/// What one job of a send keeps to itself: its serialise-once cache and its counts (REPL-12).
/// Clients of one band share encodes; two bands that need the same body each encode it.
#[derive(Debug, Default)]
struct Band {
    scratch: Scratch,
    report: SendReport,
}

/// A client this send goes to.
struct ClientSend<'a> {
    conn: &'a mut Connection,
    /// `None` while the list is made, for a connection nothing is sent to.
    view: Option<&'a mut ClientState>,
}

/// A band and the clients it sends to.
struct BandWork<'a, 'b> {
    band: &'a mut Band,
    sends: &'a mut [ClientSend<'b>],
}

/// The fewest clients worth a job of their own: a client's send takes tens of microseconds, and
/// a smaller band shares fewer encodes.
const CLIENTS_PER_BAND: usize = 8;

/// How many bands `clients` are split into: one for each thread of `jobs` and this one, of at
/// least [`CLIENTS_PER_BAND`] clients.
pub(crate) fn bands(jobs: Option<&JobSystem>, clients: usize) -> usize {
    let threads = jobs.map_or(1, |j| j.worker_count() + 1);
    threads.min(clients / CLIENTS_PER_BAND).max(1)
}

/// `v` emptied, as a list of another type with the same layout: std collects in place, so the
/// room is kept.
pub(crate) fn recycle<T, U>(mut v: Vec<T>) -> Vec<U> {
    v.clear();
    v.into_iter().map(|_| unreachable!()).collect()
}

/// Per NetEntity index, a tick's cache entries for each value of the facts.
#[derive(Clone, Copy, Debug, Default)]
struct FactsAt {
    tick: u64,
    net: u32,
    /// By the whole facts value: the entry, or [`NO_ENTRY`].
    slot: [u32; FACTS_VALUES],
}

/// The entry for (`net`, `facts`) at `tick`, if one was made.
fn facts_get(at: &[FactsAt], tick: u64, net: NetEntity, facts: Facts) -> Option<u32> {
    at.get(net.index() as usize)
        .filter(|a| a.tick == tick && a.net == net.to_bits())
        .map(|a| a.slot[usize::from(facts)])
        .filter(|&slot| slot != NO_ENTRY)
}

/// Records `slot` as the entry for (`net`, `facts`) at `tick`.
fn facts_set(at: &mut Vec<FactsAt>, tick: u64, net: NetEntity, facts: Facts, slot: u32) {
    let i = net.index() as usize;
    if at.len() <= i {
        at.resize(i + 1, FactsAt::default());
    }
    let a = &mut at[i];
    if a.tick != tick || a.net != net.to_bits() {
        *a = FactsAt {
            tick,
            net: net.to_bits(),
            slot: [NO_ENTRY; FACTS_VALUES],
        };
    }
    a.slot[usize::from(facts)] = slot;
}

/// An entity's `Spawn` for one value of the facts, this tick.
#[derive(Debug)]
struct SpawnMsg {
    /// `None` when the entity has no state this tick or the message failed to encode.
    msg: Option<Vec<u8>>,
    /// The bits of the message after its kind and tick: a `SpawnBatch` entry's body.
    body_bits: u32,
    comps: Vec<(ComponentNetId, Enc)>,
}

/// An entity's state filtered for one value of the facts, this tick, and whether it is too big
/// for a `SnapshotMsg`.
#[derive(Debug, Default)]
struct FactsState {
    state: StateBuf,
    present: bool,
    /// The snapshot components' entity body, in bits, for the oversize verdict.
    body_bits: u64,
}

/// An entity's place in a tick's change list, for the serialise-once cache.
#[derive(Clone, Copy, Debug, Default)]
struct ChangePos {
    tick: u64,
    net: u32,
    pos: u32,
}

/// The server core. Tests and MCP-10 drive it directly; [`crate::ReplicationPlugin`] drives it
/// from the kernel's `NetReceive` and `NetSend` phases.
///
/// Every live entity with [`NetReplicate`] gets a [`NetEntity`]: the lowest free dynamic index
/// (below 2^21, which REPL-18 reserves above for level-placed entities), with the generation
/// bumped on reuse. An index is freed once every live client's view has accepted its
/// `Despawn`. The NetEntity table is the authority and [`NetId`] mirrors it: `send` restores a
/// `NetId` that game code changed or removed. A changed `NetReplicate` is a `Despawn` and a
/// `Spawn` under a new NetEntity.
///
/// In [`SendMode::Delta`] (the default) a send gathers only what changed (ECS-11 changes, ECS-19
/// removals) into a state history shared by every client, and sends each client deltas against
/// the newest state it acknowledged, resending only on loss. [`SendMode::FullState`] is the
/// oracle: every spawned entity's whole state every tick.
pub struct ReplicationServer {
    registry: Arc<ReplicationRegistry>,
    channels: ReplicationChannels,
    mode: SendMode,
    ring_ticks: u16,
    /// Per component, by net id.
    meta: Vec<(StreamKind, ReplicationCondition)>,
    tick_rate: u16,
    /// `repl.replay.headroom_s`: a recording's default headroom (REPL-36).
    replay_headroom_s: u16,
    /// `repl.replay.keyframe_ext_max_bytes`: each keyframe source's cap per keyframe (REPL-41).
    replay_keyframe_ext_max_bytes: u32,
    /// Keyframe sources, `(id, name, source)` in ascending id order (REPL-41).
    keyframe_sources: Vec<(u64, String, crate::KeyframeSource)>,
    /// One code pin per keyframe source, so a plugin host refuses to unmap the library a
    /// source's code lives in while this server holds it (SCRIPT-31).
    keyframe_pins: Vec<euc_kernel::code_pin::CodePin>,
    /// Set when a recording starts: no source is added after.
    keyframe_hooks_closed: bool,
    /// REPL-47: when to digest a sent snapshot, and the digests by connection.
    #[cfg(feature = "tools")]
    digest_sampler: Option<crate::digest::DigestSampler>,
    #[cfg(feature = "tools")]
    digests: BTreeMap<ConnectionId, crate::digest::DigestRing>,
    table: Table<Record>,
    by_entity: ByEntity,
    /// Per index, the generation of the latest NetEntity there.
    generations: Vec<u16>,
    free: BTreeSet<u32>,
    /// Despawned ids some view still holds.
    retired: BTreeSet<NetEntity>,
    /// The NetEntities this send retired, sorted.
    retired_now: Vec<NetEntity>,
    clients: BTreeMap<ConnectionId, ClientState>,
    last_sent: Option<u64>,
    /// See [`Self::budget_deferred_total`].
    deferred_total: u64,
    /// The send tick of the last `raise_older` sweep over the views' ticks (REPL-21).
    swept: u64,
    dropped_messages: u64,
    /// Entities a failure was logged for, so each is logged once.
    logged: BTreeSet<u64>,
    // Delta mode.
    gatherer: Gatherer,
    history: StateHistory,
    /// The owner's history (REPL-25): the exact encodings of `owner_exact` components on
    /// entities with an owner, kept on the same ticks as `history` and read only for the
    /// entity's owner. Empty when no component is `owner_exact`.
    exact: StateHistory,
    /// Per component: whether it is `owner_exact` with an exact codec.
    exact_ids: Vec<bool>,
    /// Entities with `NetReplicate` and no NetEntity (no free index, or an unknown class),
    /// tried again each send.
    parked: Vec<Entity>,
    /// NetEntities `assign` created this send, sorted.
    new: Vec<(NetEntity, Entity)>,
    /// The same, in the order `create` made them (REPL-38): the replay recorder gives its own
    /// ids in this order, which depends on the world alone.
    created: Vec<NetEntity>,
    /// Named by [`Self::assign_ahead`]: new to the next gather.
    ahead: Vec<(NetEntity, Entity)>,
    /// The NetEntities this send changed: snapshot state, facts or new, sorted.
    changes: Vec<NetEntity>,
    /// Of those, the ones whose `Owner` changed, sorted.
    owner_changes: Vec<NetEntity>,
    /// Counted in `receive`, reported by the next `send`.
    nacks: u32,
    nacks_dropped: u32,
    refused_before: u64,
    /// The job pool the sends and the relevancy pass are split over (REPL-12).
    jobs: Option<Arc<JobSystem>>,
    pass: PassScratch,
    /// At least one; a send uses [`bands`] of them.
    bands: Vec<Band>,
    /// A `SnapshotNack`'s entities, while it is read.
    nack: Vec<NetEntity>,
    /// Empty between sends, kept for their room.
    sends: Vec<ClientSend<'static>>,
    work: Vec<BandWork<'static, 'static>>,
    // Ownership (REPL-08).
    owner_change: Option<ComponentId>,
    /// `None` until the first `receive`.
    owner_last: Option<u64>,
    /// Scheduled changes, by entity bits: the entity, the new owner and the effective tick.
    pending_owner: BTreeMap<u64, (Entity, Option<ConnectionId>, u64)>,
    /// The same by effective tick; stale entries are skipped when they come up.
    owner_schedule: BTreeSet<(u64, u64)>,
    /// Ownership the next send must tell clients about: scheduled, replaced and cancelled
    /// changes (`receive`) and applied ones (the gather).
    owner_notes: Vec<(Entity, Concerned)>,
    /// This send's notes by NetEntity, sorted.
    owner_notes_net: Vec<(NetEntity, Concerned)>,
    /// Scratch for `OwnerChange` records.
    owner_seen: Vec<Entity>,
    // RPCs (REPL-05).
    /// The tick of the last `receive`, which RPCs sent after it carry.
    rpc_tick: u64,
    rpc_multicast: Vec<Multicast>,
    rpc_stats: RpcStats,
    /// RPC ids whose inbox has arrivals, to empty next.
    rpc_filled: Vec<u16>,
    /// Whether `receive` leaves the inboxes for [`Self::clear_rpc_inboxes`] (the plugin).
    rpc_hold: bool,
    // Relevancy (REPL-06).
    relevancy: Relevancy,
    /// `force_relevant` requests still running: `(entity, client, until_tick)`, sorted.
    forced: Vec<(Entity, ConnectionId, u64)>,
    /// Scratch for the full refresh.
    refresh: Vec<NetEntity>,
    /// Entities with a `NetRelevancyParent` (REPL-26), and the tick each became pending, if it
    /// is; `links_dirty` asks for them to be resolved again at the next send.
    linked: Vec<(NetEntity, Option<u64>)>,
    links_dirty: bool,
    /// Entities whose missing parent was warned about.
    warned_links: BTreeSet<u64>,
    /// Entities whose `NetTeam` changed this send, sorted.
    team_changes: Vec<NetEntity>,
    // Priorities and the budget (REPL-07).
    /// `repl.budget_kbps_avg` and `repl.budget_kbps_peak`, in bytes a second.
    budget_avg: u32,
    budget_peak: u32,
    /// `repl.change_boost`, in sixteenths.
    boost: u64,
    /// Per class: the ticks after which an entity is due (`min_hz`) and under which it is not
    /// sent again (`max_hz`).
    class_times: Vec<(u32, u32)>,
    /// Per component, by net id: its priority, quantised, and its `max_hz` gap in ticks.
    comp_prio: Vec<(u8, u32)>,
    /// By NetEntity index, as of each entity's last change: what judging a candidate reads,
    /// kept server-wide (not per client) so a send reads one entry, not the history.
    ent_prio: Vec<EntInfo>,
    /// The replay recording, while one runs (REPL-09).
    recorder: Option<Box<record::Recorder>>,
    /// Joins given up because a catch-up batch was never acked (REPL-10).
    join_timeouts: u64,
}

/// One entity's facts for priorities and the reliable step, as of its last change (REPL-07).
#[derive(Clone, Copy, Debug)]
struct EntInfo {
    /// Whose entry this is: another generation at the same index reads the history instead.
    net: Option<NetEntity>,
    /// The highest priority of its snapshot components, quantised, and their largest
    /// `max_hz` gap in ticks.
    q: u8,
    gap: u32,
    /// An upper bound on its snapshot body in bits for any facts (lever 3).
    bound: u32,
    /// The history's birth and newest snapshot change ticks.
    born: u64,
    changed: u64,
}

impl EntInfo {
    const NONE: EntInfo = EntInfo {
        net: None,
        q: priority::UNIT,
        gap: 0,
        bound: u32::MAX,
        born: 0,
        changed: 0,
    };
}

impl std::fmt::Debug for ReplicationServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplicationServer")
            .field("mode", &self.mode)
            .field("entities", &self.table.len())
            .field("clients", &self.clients.len())
            .field("last_sent", &self.last_sent)
            .finish_non_exhaustive()
    }
}

impl ReplicationServer {
    /// [`Self::with_config`] with the default [`ReplicationConfig`].
    pub fn new(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels) -> Self {
        Self::with_config(registry, channels, &ReplicationConfig::default())
    }

    /// A server keeping `config.ring_ticks` ticks of state history (`repl.ring_ticks`).
    pub fn with_config(
        registry: Arc<ReplicationRegistry>,
        channels: ReplicationChannels,
        config: &ReplicationConfig,
    ) -> Self {
        let meta = registry
            .components()
            .map(|c| (c.desc.stream, c.desc.condition))
            .collect();
        let ring_ticks = config
            .ring_ticks
            .clamp(*wire::RING_TICKS.start(), *wire::RING_TICKS.end());
        let history = StateHistory::new(
            registry
                .components()
                .map(|c| (c.max_bits, c.desc.stream == StreamKind::Snapshot)),
            ring_ticks,
        );
        let exact_ids: Vec<bool> = registry.components().map(|c| c.exact.is_some()).collect();
        let exact = StateHistory::new(
            registry.components().map(|c| {
                (
                    c.exact.map_or(c.max_bits, |x| x.max_bits),
                    c.desc.stream == StreamKind::Snapshot,
                )
            }),
            ring_ticks,
        );
        let rpc_stats = RpcStats::new(registry.rpcs().map(|r| r.name));
        let relevancy = Relevancy::new(
            &registry,
            config.relevancy,
            config.relevancy_hysteresis,
            config.despawn_grace_s,
            DEFAULT_TICK_RATE,
        );
        Self {
            gatherer: Gatherer::new(&registry),
            history,
            exact,
            exact_ids,
            registry,
            channels,
            mode: SendMode::Delta,
            ring_ticks,
            meta,
            tick_rate: DEFAULT_TICK_RATE,
            replay_headroom_s: config.replay_headroom_s,
            replay_keyframe_ext_max_bytes: config.replay_keyframe_ext_max_bytes,
            keyframe_sources: Vec::new(),
            keyframe_pins: Vec::new(),
            keyframe_hooks_closed: false,
            #[cfg(feature = "tools")]
            digest_sampler: None,
            #[cfg(feature = "tools")]
            digests: BTreeMap::new(),
            table: Table::default(),
            by_entity: ByEntity::default(),
            generations: Vec::new(),
            free: BTreeSet::new(),
            retired: BTreeSet::new(),
            retired_now: Vec::new(),
            clients: BTreeMap::new(),
            last_sent: None,
            deferred_total: 0,
            swept: 0,
            dropped_messages: 0,
            logged: BTreeSet::new(),
            parked: Vec::new(),
            new: Vec::new(),
            created: Vec::new(),
            ahead: Vec::new(),
            changes: Vec::new(),
            owner_changes: Vec::new(),
            nacks: 0,
            nacks_dropped: 0,
            refused_before: 0,
            jobs: None,
            pass: PassScratch::default(),
            bands: vec![Band::default()],
            nack: Vec::new(),
            sends: Vec::new(),
            work: Vec::new(),
            owner_change: None,
            owner_last: None,
            pending_owner: BTreeMap::new(),
            owner_schedule: BTreeSet::new(),
            owner_notes: Vec::new(),
            owner_notes_net: Vec::new(),
            owner_seen: Vec::new(),
            rpc_tick: 0,
            rpc_multicast: Vec::new(),
            rpc_stats,
            rpc_filled: Vec::new(),
            rpc_hold: false,
            relevancy,
            forced: Vec::new(),
            refresh: Vec::new(),
            linked: Vec::new(),
            links_dirty: false,
            warned_links: BTreeSet::new(),
            team_changes: Vec::new(),
            budget_avg: u32::from(config.budget_kbps_avg) * 1024,
            budget_peak: u32::from(config.budget_kbps_peak.max(config.budget_kbps_avg)) * 1024,
            boost: priority::boost_num(config.change_boost),
            class_times: Vec::new(),
            comp_prio: Vec::new(),
            ent_prio: Vec::new(),
            recorder: None,
            join_timeouts: 0,
        }
        .with_times()
    }

    /// Recomputes the class and component times for the tick rate.
    fn with_times(mut self) -> Self {
        self.set_times();
        self
    }

    fn set_times(&mut self) {
        let hz = f64::from(self.tick_rate.max(1));
        let ticks = |per_s: f64| -> u32 {
            if per_s.is_finite() && per_s > 0.0 {
                (hz / per_s).clamp(0.0, f64::from(u32::MAX)) as u32
            } else {
                u32::MAX
            }
        };
        self.class_times = self
            .registry
            .classes()
            .map(|(_, d)| {
                let due = ticks(f64::from(d.min_hz)).max(1);
                let gap = ticks(f64::from(d.max_hz));
                (due, if gap == u32::MAX { 0 } else { gap })
            })
            .collect();
        self.comp_prio = self
            .registry
            .components()
            .map(|c| {
                let gap = c.desc.max_hz.map_or(0, |m| ticks(f64::from(m)));
                (priority::quantise(f64::from(c.desc.priority)), gap)
            })
            .collect();
    }

    /// The per-client byte budget (`repl.budget_kbps_avg` and `repl.budget_kbps_peak`, in KB a
    /// second): for benchmarks and tests that lift it.
    #[doc(hidden)]
    pub fn set_budget_kbps(&mut self, avg: u32, peak: u32) {
        self.budget_avg = avg.saturating_mul(1024);
        self.budget_peak = peak.max(avg).saturating_mul(1024);
    }

    /// For tests: how many of `connection`'s entities have a `Spawn` not yet delivered
    /// (REPL-33).
    #[doc(hidden)]
    pub fn undelivered_spawns(&self, connection: ConnectionId) -> usize {
        self.clients
            .get(&connection)
            .map_or(0, |v| v.undelivered.len())
    }

    /// For tests and goldens: calls `f` with each entity `connection` holds and is relevant
    /// to that needs a send, and its age in ticks (REPL-07's priority age: since the state it
    /// was last sent, or since birth).
    #[doc(hidden)]
    pub fn held_ages(&self, connection: ConnectionId, mut f: impl FnMut(NetEntity, u64)) {
        let Some(view) = self.clients.get(&connection) else {
            return;
        };
        let tick = self.last_sent.unwrap_or(0);
        for h in view.spawned.iter() {
            let net = h.net();
            if !view.rel.is_relevant(net) {
                continue;
            }
            let latest = self.history.changed_tick(net).unwrap_or(0);
            match h.covered(tick) {
                Some(c) if latest > c.tick => f(net, tick - c.tick),
                Some(_) => {}
                None => f(
                    net,
                    tick.saturating_sub(self.history.born(net).unwrap_or(tick)),
                ),
            }
        }
    }

    /// For tests: the entities the snapshots sent to `connection` at `tick` carried, while
    /// those snapshots are in flight; and the entities its queue and backlog hold (stale copies
    /// in the backlog not counted), sorted.
    #[doc(hidden)]
    pub fn sent_at(&self, connection: ConnectionId, tick: u64) -> (Vec<NetEntity>, Vec<NetEntity>) {
        let Some(view) = self.clients.get(&connection) else {
            return (Vec::new(), Vec::new());
        };
        let mut nets = Vec::new();
        for f in view.flights.iter().filter(|f| f.tick == tick) {
            let first = (f.start - view.member_base) as usize;
            nets.extend(
                view.members
                    .iter()
                    .skip(first)
                    .take(f.len as usize)
                    .map(|m| m.net),
            );
        }
        let mut waiting: Vec<NetEntity> = view
            .queue
            .iter()
            .copied()
            .chain(view.backlog.iter().map(|b| b.1))
            .filter(|&n| view.spawned.get(n).is_some_and(|h| h.pending()))
            .collect();
        waiting.sort_unstable();
        waiting.dedup();
        (nets, waiting)
    }

    /// One client's replication numbers, for tools (REPL-07 fills the staleness and the budget
    /// saturation). Bytes by class and component are snapshot bodies' bytes a second, averaged
    /// over the client's sends, largest first (REPL-11).
    pub fn client_stats(&self, connection: ConnectionId) -> Option<ClientReplicationStats> {
        let view = self.clients.get(&connection)?;
        let tick = self.last_sent.unwrap_or(0);
        let hz = f32::from(self.tick_rate.max(1));
        let mut stale = 0u64;
        let mut held = 0u64;
        for h in view.spawned.iter() {
            if !view.rel.is_relevant(h.net()) {
                continue;
            }
            held += 1;
            let latest = self.history.changed_tick(h.net()).unwrap_or(0);
            if let Some(c) = h.covered(tick)
                && latest > c.tick
            {
                stale += tick - c.tick;
            } else if h.covered(tick).is_none() {
                stale += tick.saturating_sub(self.history.born(h.net()).unwrap_or(tick));
            }
        }
        let per_send = |n: f64| {
            if view.sends == 0 {
                0.0
            } else {
                n / view.sends as f64 * f64::from(hz)
            }
        };
        Some(ClientReplicationStats {
            relevant_entities: view.rel.relevant.len() as u32,
            mean_staleness_ms: if held == 0 {
                0.0
            } else {
                stale as f32 / held as f32 * 1000.0 / hz
            },
            budget_saturation: if view.sends == 0 {
                0.0
            } else {
                view.saturated as f32 / view.sends as f32
            },
            bytes_per_s: per_send(view.bytes as f64) as u32,
            sent_entities_per_s: per_send(view.sent_entities as f64) as f32,
            bytes_by_class: named(
                &view.bandwidth.by_class,
                |i| {
                    u16::try_from(i)
                        .ok()
                        .and_then(|i| self.registry.class_desc(NetClass::new(i)))
                        .map(|c| c.name.clone())
                },
                per_send,
            ),
            bytes_by_component: named(
                &view.bandwidth.by_component,
                |i| {
                    u16::try_from(i)
                        .ok()
                        .and_then(|i| self.registry.component(ComponentNetId::new(i)))
                        .map(|c| c.name.to_string())
                },
                per_send,
            ),
            #[cfg(feature = "tools")]
            bytes_by_entity_top20: top_entities(&view.bandwidth.by_entity, per_send),
            #[cfg(not(feature = "tools"))]
            bytes_by_entity_top20: Vec::new(),
        })
    }

    /// The last verdict a relevancy policy gave `net` for `connection`, and which policy and
    /// tick (REPL-37); `None` for an unknown connection or a pair no policy has judged.
    #[cfg(feature = "tools")]
    pub fn last_relevancy_verdict(
        &self,
        connection: ConnectionId,
        net: NetEntity,
    ) -> Option<crate::LastVerdict> {
        self.clients.get(&connection)?.rel.last_verdict(net)
    }

    /// Leaves the RPC inboxes and rejections to [`Self::clear_rpc_inboxes`] instead of each
    /// `receive`: the plugin's mode, where `receive` runs every frame and ticks do not.
    pub(crate) fn hold_rpc_inboxes(&mut self) {
        self.rpc_hold = true;
    }

    /// Empties every [`crate::RpcInbox`] with arrivals and [`crate::RpcRejections`].
    pub(crate) fn clear_rpc_inboxes(&mut self, world: &mut World) {
        for id in self.rpc_filled.drain(..) {
            if let Some(rpc) = self.registry.rpc(id) {
                rpc.deliver.clear(world);
            }
        }
        clear_rejected(world);
        prune_rejection_totals(world, |id| self.clients.contains_key(&id));
        for view in self.clients.values_mut() {
            view.rejections_recorded = 0;
        }
    }

    /// Picks the send mode. Set it before the first send; switching later starts every client's
    /// baselines over.
    pub fn set_mode(&mut self, mode: SendMode) {
        if mode != self.mode {
            self.mode = mode;
            for view in self.clients.values_mut() {
                reset_baselines(view);
            }
        }
    }

    pub fn mode(&self) -> SendMode {
        self.mode
    }

    /// The tick rate the server's `Hello` announces; the plugin sets it from the kernel clock.
    /// REPL-47 (`tools`): digest every `SnapshotMsg` sent at a tick divisible by the sampler's
    /// `every_ticks`, or none (`None`, the default).
    #[cfg(feature = "tools")]
    pub fn set_digest_sampler(&mut self, sampler: Option<crate::digest::DigestSampler>) {
        self.digest_sampler = sampler;
        for &id in self.clients.keys() {
            self.digests
                .entry(id)
                .or_insert_with(crate::digest::DigestRing::new);
        }
    }

    /// The last [`crate::DIGEST_RING`] snapshot digests sent to `connection`, oldest first.
    #[cfg(feature = "tools")]
    pub fn snapshot_digests(
        &self,
        connection: ConnectionId,
    ) -> impl Iterator<Item = &crate::digest::SnapshotDigest> + '_ {
        self.digests
            .get(&connection)
            .into_iter()
            .flat_map(|r| r.iter())
    }

    pub fn set_tick_rate(&mut self, hz: u16) {
        self.tick_rate = hz;
        self.relevancy.set_tick_rate(hz);
        self.set_times();
    }

    /// Splits each send's per-client work, and the relevancy pass before it, over `jobs` and the
    /// calling thread (REPL-12). Every client gets the same bytes either way; only what each
    /// split-off job counts for itself changes: [`SendReport::cache_hits`], and
    /// [`SendReport::encode_errors`] for a `Spawn` that fails to encode.
    /// [`crate::ReplicationPlugin`] gives the app's pool; without one, and with a pool of no
    /// workers, a send runs on the calling thread alone.
    ///
    /// While a send waits for its jobs, the calling thread runs other jobs queued on this pool.
    /// `ReplicationPlugin` holds the server, world and endpoint locks then, so no job on the pool
    /// may take any of them.
    pub fn set_jobs(&mut self, jobs: Option<Arc<JobSystem>>) {
        self.jobs = jobs;
    }

    /// How the server picks each client's entities (REPL-06); `Spatial` unless the config said
    /// otherwise. Set it before the first send.
    pub fn set_relevancy_mode(&mut self, mode: RelevancyMode) {
        self.relevancy.mode = mode;
    }

    pub fn relevancy_mode(&self) -> RelevancyMode {
        self.relevancy.mode
    }

    /// Sets where `connection` looks from, for the next send on. In plugin mode the
    /// `NetViews` resource is copied in before each send and overwrites this; call it directly
    /// only when driving the core yourself. A client with no view sees no placed entity. An
    /// entry is kept for any connection id given, until the next send's reconcile drops one that
    /// is not connected (the relevancy measurement relies on that).
    pub fn set_view(&mut self, connection: ConnectionId, view: Option<ViewPoint>) {
        self.clients.entry(connection).or_default().rel.view = view;
    }

    /// Sets `connection`'s team, for `TeamOnly` components; `None` matches no entity. A change
    /// sends the client full state for every entity it holds.
    pub fn set_team(&mut self, connection: ConnectionId, team: Option<NetTeam>) {
        let rel = &mut self.clients.entry(connection).or_default().rel;
        if rel.team != team {
            rel.team = team;
            rel.team_changed = true;
        }
    }

    /// Copies every client's view point and team from `views`: the plugin does this before each
    /// send when the world has [`NetViews`].
    pub fn apply_views(&mut self, views: &NetViews) {
        for (&id, client) in &mut self.clients {
            let rel = &mut client.rel;
            rel.view = views.view(id);
            let team = views.team(id);
            if rel.team != team {
                rel.team = team;
                rel.team_changed = true;
            }
        }
    }

    /// Adds a policy after the ones already added; every client's candidates go through each in
    /// order. Whenever it is added, it judges every candidate at its first send, so an entity it
    /// drops leaves at that send; after that, new candidates at once and the rest on its cadence.
    ///
    /// The policy's code is pinned ([`euc_kernel::code_pin`]) while this server holds it, so a
    /// plugin host refuses to unload the plugin it came from until the server is dropped
    /// (SCRIPT-32). The pin is on `Erased<P>`, whose code is compiled with `P` in the caller's
    /// crate, as is a policy queued through [`crate::ReplicationCommandsExt::add_relevancy_policy`].
    pub fn add_policy(&mut self, policy: impl RelevancyPolicy) {
        self.relevancy.add_policy(Box::new(Erased(policy)));
    }

    /// The policies' names, in the order they judge.
    pub fn policies(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.relevancy.policy_names()
    }

    /// `connection`'s relevancy as of the last send, for tools and policies.
    pub fn client_view(&self, connection: ConnectionId) -> Option<ClientView<'_>> {
        let state = self.clients.get(&connection)?;
        Some(Relevancy::client_view(connection, &state.rel))
    }

    /// Why `net` is or is not relevant to `connection` as of the last send (REPL-11's
    /// `repl_explain_relevancy`); `None` for an unknown connection or entity.
    pub fn explain_relevancy(
        &self,
        connection: ConnectionId,
        net: NetEntity,
    ) -> Option<RelevancyExplanation> {
        let state = self.clients.get(&connection)?;
        self.relevancy.explain(connection, &state.rel, net)
    }

    /// The tick of the newest state `connection` has acknowledged or has in flight for `net`
    /// (its priority baseline), `None` before the first; for tools.
    pub fn covered_tick(&self, connection: ConnectionId, net: NetEntity) -> Option<u64> {
        let view = self.clients.get(&connection)?;
        let tick = self.last_sent.unwrap_or(0);
        view.spawned.get(net)?.covered(tick).map(|c| c.tick)
    }

    /// The send tick of the newest `SnapshotMsg` that carried `connection`'s owner slot and
    /// that the client acked, `None` before the first (NETC-32: netcode drops the hit confirms
    /// such a snapshot carried). Read-only.
    pub fn slot_acked_tick(&self, connection: ConnectionId) -> Option<u64> {
        self.clients.get(&connection)?.slot_acked
    }

    /// The tick of the last send, `None` before the first.
    pub fn last_send_tick(&self) -> Option<u64> {
        self.last_sent
    }

    /// The updates the clients' byte budgets have put off, over every send: each
    /// [`SendReport::budget_deferred`] added up.
    pub fn budget_deferred_total(&self) -> u64 {
        self.deferred_total
    }

    /// The registry this server replicates.
    pub fn registry(&self) -> &ReplicationRegistry {
        &self.registry
    }

    /// Whether `net` is relevant to `connection` as of the last send, in grace included.
    pub fn is_relevant(&self, connection: ConnectionId, net: NetEntity) -> bool {
        self.clients
            .get(&connection)
            .is_some_and(|c| c.rel.is_relevant(net))
    }

    /// Whether a `Multicast` RPC about `net` queued now would reach `connection` at the next
    /// send, judged as of the last send: whether `connection` has `net` spawned and `net` is
    /// relevant to it (grace included), the predicate `multicast` delivery uses. Unlike
    /// [`Self::is_relevant`] it needs the entity spawned there, so it is false while a `Spawn`
    /// is held back (REPL-10's join budget) and while a held-back `Despawn` keeps an entity that
    /// is no longer relevant. Read-only (VOX-08d).
    pub fn multicast_reaches(&self, connection: ConnectionId, net: NetEntity) -> bool {
        self.clients
            .get(&connection)
            .is_some_and(|c| multicast_relevant(c, net))
    }

    /// Every entity a `multicast` queued now would reach on `connection`, in ascending
    /// `NetEntity` order: the client's relevant set (grace included) filtered to what is spawned
    /// there, so exactly the nets [`Self::multicast_reaches`] is true for. `None` for a
    /// connection that is not a client. Read-only and allocates nothing; `euc_voxel_net`'s sync
    /// pass merge-walks it and relies on both the order and the allocation (VOX-12).
    pub fn multicast_reached(
        &self,
        connection: ConnectionId,
    ) -> Option<impl Iterator<Item = NetEntity> + '_> {
        self.clients.get(&connection).map(|c| {
            c.rel
                .relevant
                .iter()
                .copied()
                .filter(move |&net| sendable(c, net))
        })
    }

    /// The RPCs waiting in `connection`'s queue for the next send: its `ToClient` RPCs and the
    /// reliable multicast copies that backpressure held back, at most [`MAX_QUEUED_RPCS`].
    /// `None` for a connection that is not a client. Read-only (VOX-08d).
    pub fn queued_rpcs(&self, connection: ConnectionId) -> Option<usize> {
        self.clients.get(&connection).map(|c| c.rpc_out.len())
    }

    /// Whether `net` is dormant: unchanged for its class's `dormancy_after_s`, and nothing about
    /// it waits to go to any client (newer state than a client's covered state, or a pending
    /// spawn). REPL-07 leaves dormant entities out of priority.
    pub fn is_dormant(&self, net: NetEntity) -> bool {
        let Some(tick) = self.last_sent else {
            return false;
        };
        if self.table.get(&net).is_none() || !self.relevancy.quiet(net, tick) {
            return false;
        }
        let latest = self
            .history
            .changed_tick(net)
            .unwrap_or(0)
            .max(self.exact.changed_tick(net).unwrap_or(0));
        self.clients.values().all(|c| {
            if c.pending_spawn.contains(&net) {
                return false;
            }
            match c.spawned.get(net) {
                Some(sp) => sp.covered(tick).is_some_and(|b| b.tick >= latest),
                None => !c.rel.is_relevant(net),
            }
        })
    }

    /// The newest sent tick's encoded state; `None` before the first send, and in
    /// [`SendMode::FullState`], which keeps no history.
    pub fn snapshot(&self) -> Option<Snapshot<'_>> {
        if self.mode != SendMode::Delta {
            return None;
        }
        let tick = self.last_sent?;
        Some(Snapshot {
            history: &self.history,
            table: &self.table,
            tick,
        })
    }

    /// Applies disconnects, reconciles with `Endpoint::connections()`, reads `Hello`s, applies
    /// transport's acks and losses to the snapshot baselines, reads `SnapshotNack`s, and
    /// receives RPCs. A client message of a server kind (`Spawn`, `Despawn`, `EventState`,
    /// `Ownership`) is a protocol error and disconnects the client; other client messages are
    /// dropped and counted. No client message changes ownership. Then schedules new
    /// [`OwnerChange`]s and applies the ones due at `tick`, before that tick's simulation.
    /// `Err` only for `WrongWorld`.
    ///
    /// **RPCs.** It first empties the [`crate::RpcInbox`]es and [`crate::RpcRejections`] the
    /// previous `receive` filled (under the plugin, only once a tick has run since). Each `Rpc` message from a client is then checked in order: a
    /// known id, a `ToServer` RPC, at most [`MAX_RPC_BYTES`] of payload on the channel of the
    /// RPC's reliability, the connection's rate limit for that RPC (a token bucket of
    /// `MAX_PER_SECOND` per second with a burst of [`crate::SERVER_BURST_SECONDS`] times that,
    /// refilled by `tick`), a payload that
    /// decodes to its end (ranges included), then the validator. An RPC that passes goes into
    /// `RpcInbox<R>` with `tick`, so gameplay reads it during this tick. One that fails goes
    /// into `RpcRejections` (at most [`crate::MAX_RECORDED_REJECTIONS`] per connection between
    /// two emptyings) and [`Self::rpc_stats`] (always); its bytes are dropped. The first four
    /// failures are protocol errors that disconnect the client after the rejection is recorded;
    /// a rate limit or a validator refusal never disconnects.
    pub fn receive(
        &mut self,
        world: &mut World,
        endpoint: &mut Endpoint,
        events: &TransportEvents,
        tick: u64,
    ) -> Result<(), ReplicationError> {
        self.registry.check_world(world)?;
        if !self.rpc_hold {
            self.clear_rpc_inboxes(world);
        }
        self.rpc_tick = tick;
        for (id, _) in &events.disconnected {
            self.clients.remove(id);
        }
        self.reconcile(world, endpoint, tick);
        for view in self.clients.values_mut() {
            view.nacked = 0;
        }
        // Every baseline tick is at or before the newest tick sent.
        let now = self.last_sent.unwrap_or(0);
        for &(id, msg) in &events.acked {
            if let Some(view) = self.clients.get_mut(&id) {
                if view.hello_id == Some(msg) {
                    view.hello_acked = true;
                }
                settle_slot(view, msg, true);
                settle(view, msg, true, now);
            }
        }
        for &(id, msg) in &events.lost {
            if let Some(view) = self.clients.get_mut(&id) {
                settle_slot(view, msg, false);
                settle(view, msg, false, now);
            }
        }
        let mut refused: Vec<(ConnectionId, ReplicationError)> = Vec::new();
        for m in &events.messages {
            if !self.channels.contains(m.channel)
                || refused.iter().any(|(id, _)| *id == m.connection)
            {
                continue;
            }
            let Some(view) = self.clients.get_mut(&m.connection) else {
                self.dropped_messages += 1;
                continue;
            };
            if m.channel == self.channels.blob {
                // A client sends nothing on `blob` (REPL-10).
                self.dropped_messages += 1;
                refused.push((m.connection, wire::protocol("a client message on `blob`")));
                continue;
            }
            if view.hello_ok {
                let kind = m.payload.first().copied();
                if m.channel == self.channels.events && kind == Some(KIND_HELLO) {
                    refused.push((m.connection, wire::protocol("a second `Hello`")));
                } else if (m.channel == self.channels.events
                    || m.channel == self.channels.rpc_unreliable)
                    && kind == Some(KIND_RPC)
                {
                    let (id, outcome) = receive_rpc(
                        &self.registry,
                        &mut view.buckets,
                        world,
                        m.connection,
                        m.channel == self.channels.events,
                        &m.payload,
                        tick,
                        self.tick_rate,
                    );
                    self.rpc_stats
                        .count(id, outcome.map_err(|(reason, _)| reason));
                    match outcome {
                        Ok(()) => {
                            if let Some(id) = id
                                && !self.rpc_filled.contains(&id)
                            {
                                self.rpc_filled.push(id);
                            }
                        }
                        Err((reason, disconnect)) => {
                            let name = id
                                .and_then(|id| self.registry.rpc(id))
                                .map_or("unknown", |r| r.name);
                            count_rejected(world, m.connection, reason, disconnect);
                            if view.rejections_recorded < MAX_RECORDED_REJECTIONS {
                                view.rejections_recorded += 1;
                                push_rejected(
                                    world,
                                    RpcRejected {
                                        from: m.connection,
                                        rpc: name,
                                        reason,
                                        disconnected: disconnect,
                                    },
                                );
                            }
                            if disconnect {
                                self.rpc_stats.disconnects += 1;
                                refused.push((
                                    m.connection,
                                    wire::protocol("a client RPC that breaks the protocol"),
                                ));
                            }
                        }
                    }
                } else if m.channel == self.channels.events
                    && matches!(
                        kind,
                        Some(
                            KIND_SPAWN
                                | KIND_DESPAWN
                                | KIND_EVENT_STATE
                                | KIND_OWNERSHIP
                                | KIND_SPAWN_BATCH
                        )
                    )
                {
                    refused.push((
                        m.connection,
                        wire::protocol("a server message kind from a client"),
                    ));
                } else if m.channel == self.channels.snapshot
                    && self.mode == SendMode::Delta
                    && m.payload.first() == Some(&KIND_NACK)
                {
                    let nack = &mut self.nack;
                    match wire::read_nack(&m.payload, nack) {
                        Ok(_) => {
                            for &net in nack.iter() {
                                if view.nacked >= MAX_NACK || !view.spawned.contains(net) {
                                    self.nacks_dropped += 1;
                                    continue;
                                }
                                view.nacked += 1;
                                self.nacks += 1;
                                on_nack(view, net);
                            }
                        }
                        Err(_) => self.nacks_dropped += 1,
                    }
                } else {
                    // Unknown kinds, and anything else on a channel that does not take it.
                    self.dropped_messages += 1;
                }
                continue;
            }
            if m.channel != self.channels.events {
                self.dropped_messages += 1;
                continue;
            }
            let checked = Hello::decode(&m.payload).and_then(|h| {
                self.registry
                    .check_remote(h.schema_hash, h.class_table_hash)?;
                agreed::check(&AgreedSettings::of(world), &h.settings)?;
                Ok(h)
            });
            match checked {
                Ok(_) => view.hello_ok = true,
                Err(e) => refused.push((m.connection, e)),
            }
        }
        for (id, error) in refused {
            tracing::warn!(
                connection = id.0,
                %error,
                local_schema = format_args!("{:#x}", self.registry.schema_hash()),
                local_class_table = format_args!("{:#x}", self.registry.class_table_hash()),
                local_version = WIRE_VERSION,
                "replication refused a client"
            );
            endpoint.disconnect(id, DisconnectReason::ProtocolError);
            self.clients.remove(&id);
        }
        self.free_retired();
        self.schedule_owners(world, tick);
        Ok(())
    }

    /// Writes netcode's owner slot (at most 64 bytes) into `connection`'s first `SnapshotMsg` of
    /// the next send, then clears it. With nothing else to send, an empty `SnapshotMsg` carries
    /// it. Nothing goes before the client acks the server's `Hello`. An unknown connection is
    /// ignored.
    pub fn set_owner_slot(
        &mut self,
        connection: ConnectionId,
        bytes: &[u8],
    ) -> Result<(), ReplicationError> {
        if bytes.len() > MAX_OWNER_SLOT {
            return Err(wire::protocol("an owner slot over 64 bytes"));
        }
        if let Some(view) = self.clients.get_mut(&connection) {
            view.slot.clear();
            view.slot.extend_from_slice(bytes);
            view.slot_set = true;
        }
        Ok(())
    }

    /// Reads new, replaced and cancelled [`OwnerChange`]s into the schedule, noting each for
    /// the clients concerned, then applies the changes due at `tick`.
    fn schedule_owners(&mut self, world: &mut World, tick: u64) {
        let id = *self.owner_change.get_or_insert_with(|| {
            let id = world.component_id_of::<OwnerChange>().unwrap_or_else(|| {
                world.register_component::<OwnerChange>("euc_replication::OwnerChange", false)
            });
            world.track_removals(id);
            id
        });
        let now = world.advance_change_tick();
        let mut seen = std::mem::take(&mut self.owner_seen);
        seen.clear();
        let mut rescan = true;
        if let Some(last) = self.owner_last {
            if let Ok(records) = world.removals_since(last) {
                rescan = false;
                seen.extend(records.filter(|r| r.component == id).map(|r| r.entity));
            }
            seen.extend(world.changed_since(id, last));
        }
        self.owner_last = Some(now);
        if rescan {
            // The first receive, or lost removal records: every known change is checked, and
            // every `OwnerChange` read.
            seen.extend(self.pending_owner.values().map(|(e, _, _)| *e));
            seen.extend(
                world
                    .query::<(Entity, &OwnerChange)>()
                    .iter(world)
                    .map(|(e, _)| e),
            );
        }
        seen.sort_unstable_by_key(|e| e.to_bits());
        seen.dedup();
        for &e in &seen {
            let current = world.get::<Owner>(e).map(|o| o.0);
            let change = world.get::<OwnerChange>(e).copied();
            let known = self.pending_owner.get(&e.to_bits()).copied();
            match change {
                Some(c) => {
                    let at = c.at_tick.max(tick);
                    if known.is_some_and(|(_, owner, a)| owner == c.owner && a == at) {
                        continue;
                    }
                    self.pending_owner.insert(e.to_bits(), (e, c.owner, at));
                    self.owner_schedule.insert((at, e.to_bits()));
                    self.owner_notes
                        .push((e, [current, c.owner, known.and_then(|k| k.1)]));
                }
                None => {
                    if let Some((_, owner, _)) = self.pending_owner.remove(&e.to_bits()) {
                        self.owner_notes.push((e, [current, owner, None]));
                    }
                }
            }
        }
        self.owner_seen = seen;
        while let Some(&(at, bits)) = self.owner_schedule.first() {
            if at > tick {
                break;
            }
            self.owner_schedule.pop_first();
            let Some(&(e, owner, a)) = self.pending_owner.get(&bits) else {
                continue;
            };
            if a != at {
                continue;
            }
            self.pending_owner.remove(&bits);
            if !world.is_alive(e) {
                continue;
            }
            let written = match owner {
                Some(c) => world.insert(e, Owner(c)),
                None => world.remove::<Owner>(e),
            };
            if let Err(error) = written.and_then(|()| world.remove::<OwnerChange>(e)) {
                tracing::warn!(entity = %e.agent_id(), %error, "replication could not apply an owner change");
            }
        }
    }

    /// Assigns ids, gathers, diffs each live client's view and sends; does nothing for a tick
    /// already sent. `Err` only for `WrongWorld`: a failure for one entity or client is counted
    /// and logged once per entity, and the tick goes on.
    pub fn send(
        &mut self,
        world: &mut World,
        endpoint: &mut Endpoint,
        tick: u64,
    ) -> Result<SendReport, ReplicationError> {
        self.registry.check_world(world)?;
        let mut report = SendReport::default();
        if self.last_sent.is_some_and(|t| tick <= t) {
            return Ok(report);
        }
        // The views hold ticks as their low 32 bits: raise old ones before they can alias,
        // reading them against the last send, before this tick moves `now`.
        if let Some(prev) = self.last_sent
            && tick - self.swept >= SWEEP_TICKS
        {
            for view in self.clients.values_mut() {
                view.spawned.raise_older(prev, tick - SWEEP_TICKS);
            }
            self.swept = tick;
        }
        self.last_sent = Some(tick);
        self.retired_now.clear();
        self.reconcile(world, endpoint, tick);
        report.nacks = std::mem::take(&mut self.nacks);
        report.nacks_dropped = std::mem::take(&mut self.nacks_dropped);
        let full = match self.mode {
            SendMode::Delta => {
                self.gather_delta(world, tick, &mut report);
                None
            }
            SendMode::FullState => {
                self.begin_assign();
                self.assign_full(world, &mut report);
                self.end_assign();
                Some(self.gather_full(world, &mut report))
            }
        };
        report.entities = u32::try_from(self.table.len()).unwrap_or(u32::MAX);
        self.new.sort_unstable_by_key(|(n, _)| *n);
        self.retired_now.sort_unstable();
        self.update_relevancy(world, tick, full.is_some(), &mut report);
        self.owner_notes_net.clear();
        for (e, concerned) in self.owner_notes.drain(..) {
            if let Some(net) = self.by_entity.get(e) {
                self.owner_notes_net.push((net, concerned));
            }
        }
        self.owner_notes_net.sort_unstable_by_key(|(n, _)| *n);
        // Each changed entity's component priority and rate cap (REPL-07).
        for &net in &self.changes {
            let i = net.index() as usize;
            if self.ent_prio.len() <= i {
                self.ent_prio.resize(i + 1, EntInfo::NONE);
            }
            let mut q: Option<u8> = None;
            let mut gap = 0u32;
            // Each listed component costs its value and at most a 24-bit id gap, however
            // facts filter the list; the count's varuint is no longer than all of them.
            let mut body = 0u64;
            let mut count = 0u64;
            for (id, bits, _) in self.history.components_at(net, tick) {
                if let Some(&(cq, cg)) = self.comp_prio.get(usize::from(id.index())) {
                    q = Some(q.map_or(cq, |q| q.max(cq)));
                    gap = gap.max(cg);
                }
                if self
                    .meta
                    .get(usize::from(id.index()))
                    .is_some_and(|m| m.0 == StreamKind::Snapshot)
                {
                    body += 24 + u64::from(bits);
                    count += 1;
                }
            }
            let bound = body + wire::varuint_bits(count);
            self.ent_prio[i] = match self.history.born(net) {
                Some(born) => EntInfo {
                    net: Some(net),
                    q: q.unwrap_or(priority::UNIT),
                    gap,
                    bound: u32::try_from(bound).unwrap_or(u32::MAX),
                    born,
                    changed: self.history.changed_tick(net).unwrap_or(0),
                },
                None => EntInfo::NONE,
            };
        }
        let source = match &full {
            Some(current) => Source::Full(current),
            None => Source::History(&self.history),
        };
        let logged = Mutex::new(std::mem::take(&mut self.logged));
        let resync = self.mode == SendMode::Delta && self.gatherer.changes.resync;
        let mut stalled = Vec::new();
        // Each client with its connection, both in id order. The checks that end a client's send
        // before it starts are made here; the sends themselves touch only their own pair.
        let mut sends: Vec<ClientSend<'_>> = recycle(std::mem::take(&mut self.sends));
        let open = endpoint.connections_mut();
        sends.extend(open.map(|conn| ClientSend { conn, view: None }));
        sends.sort_unstable_by_key(|s| s.conn.id());
        let mut open = sends.iter_mut().peekable();
        for (&id, view) in self.clients.iter_mut() {
            while open.next_if(|s| s.conn.id() < id).is_some() {}
            let Some(send) = open.next_if(|s| s.conn.id() == id) else {
                view.walked = false;
                continue;
            };
            let conn = &*send.conn;
            if !conn.is_connected() || !view.hello_ok {
                // This pass's enters and leaves are not sent: the next send walks again.
                view.walked = false;
                continue;
            }
            if !view.hello_acked
                && let Some(hello) = view.hello_id
                && conn.is_acked(hello) == AckState::Acked
            {
                view.hello_acked = true;
            }
            let delivered_below = conn.delivered_below(self.channels.events);
            if stalled_events(delivered_below, view, tick, self.tick_rate) {
                stalled.push(id);
                continue;
            }
            resolve_spawns(delivered_below, view, &mut report);
            report.clients += 1;
            send.view = Some(view);
        }
        sends.retain(|s| s.view.is_some());
        // REPL-12: the clients in bands, one job each. A client's messages depend on nothing
        // another client's send wrote, so they are the same bytes however many bands there are.
        let count = bands(self.jobs.as_deref(), sends.len());
        if self.bands.len() < count {
            self.bands.resize_with(count, Band::default);
        }
        let indices = self.generations.len();
        let changes = &self.changes;
        let run = |band: &mut Band, sends: &mut [ClientSend<'_>]| {
            band.report = SendReport::default();
            band.scratch.begin(changes, indices, tick);
            let mut cx = SendCtx {
                registry: &self.registry,
                channels: self.channels,
                meta: &self.meta,
                table: &self.table,
                source,
                history: &self.history,
                exact: &self.exact,
                exact_ids: &self.exact_ids,
                changes: &self.changes,
                event_changes: &self.gatherer.event_changed,
                owner_changes: &self.owner_changes,
                owner_notes: &self.owner_notes_net,
                pending_owner: &self.pending_owner,
                resync,
                retired_now: &self.retired_now,
                ring: u64::from(self.ring_ticks),
                logged: &logged,
                scratch: &mut band.scratch,
                tick,
                id: ConnectionId(0),
                team: None,
                tick_rate: self.tick_rate,
                boost: self.boost,
                budget_avg: self.budget_avg,
                budget_peak: self.budget_peak,
                class_times: &self.class_times,
                ent_prio: &self.ent_prio,
                comp_max: self
                    .comp_prio
                    .iter()
                    .map(|c| c.0)
                    .max()
                    .unwrap_or(priority::UNIT),
                #[cfg(feature = "tools")]
                digest: self.digest_sampler,
                min_due: self
                    .class_times
                    .iter()
                    .map(|c| c.0)
                    .min()
                    .unwrap_or(u32::MAX),
            };
            for s in sends {
                let Some(view) = s.view.as_deref_mut() else {
                    continue;
                };
                cx.id = s.conn.id();
                cx.team = view.rel.team;
                send_client(&mut cx, s.conn, view, &mut band.report);
            }
        };
        match self.jobs.as_deref() {
            Some(jobs) if count > 1 => {
                let each = sends.len().div_ceil(count);
                let mut work: Vec<BandWork<'_, '_>> = recycle(std::mem::take(&mut self.work));
                work.extend(
                    (self.bands.iter_mut().zip(sends.chunks_mut(each)))
                        .map(|(band, sends)| BandWork { band, sends }),
                );
                jobs.parallel_chunks_mut(&mut work, 1, |_, work| {
                    for w in work {
                        run(w.band, w.sends);
                    }
                });
                self.work = recycle(work);
            }
            _ => run(&mut self.bands[0], &mut sends),
        }
        self.sends = recycle(sends);
        self.logged = logged.into_inner().unwrap_or_else(PoisonError::into_inner);
        for band in &self.bands[..count] {
            report.add(&band.report);
        }
        // A join whose batch was never acked ends with the connection (REPL-10).
        #[cfg(feature = "tools")]
        for d in (self.bands[..count].iter_mut()).flat_map(|b| b.scratch.digests.drain(..)) {
            self.digests
                .entry(d.connection)
                .or_insert_with(crate::digest::DigestRing::new)
                .push(d);
        }
        for id in (self.bands[..count].iter_mut()).flat_map(|b| b.scratch.timed_out.drain(..)) {
            tracing::warn!(
                connection = id.0,
                "replication: a join's catch-up batch was not acked in {JOIN_ACK_TIMEOUT_S} s; \
                 disconnecting"
            );
            endpoint.disconnect(id, DisconnectReason::Timeout);
            self.clients.remove(&id);
            self.join_timeouts += 1;
            report.join_timeouts += 1;
        }
        // The replay log (REPL-09): after every client's send, so recording cannot change one,
        // and before the multicast queue is emptied.
        if self.mode == SendMode::Delta {
            self.record_tick(world, tick);
        }
        self.flush_rpcs(endpoint, &mut report);
        for view in self.clients.values_mut() {
            view.slot_set = false;
        }
        for id in stalled {
            tracing::warn!(
                connection = id.0,
                timeout_s = RELIABLE_STALL_TIMEOUT_S,
                "replication ended a client: an `events` message went undelivered too long"
            );
            endpoint.disconnect(id, DisconnectReason::Timeout);
            self.clients.remove(&id);
            report.reliable_stalls += 1;
        }
        self.free_retired();
        self.deferred_total += u64::from(report.budget_deferred);
        Ok(report)
    }

    /// Brings relevancy up to date with this send's entities, origins, teams, owners, changes
    /// and requests, then runs the pass that gives every client its `entered` and `left`.
    fn update_relevancy(
        &mut self,
        world: &mut World,
        tick: u64,
        full: bool,
        report: &mut SendReport,
    ) {
        self.team_changes.clear();
        let mut nets = std::mem::take(&mut self.refresh);
        nets.clear();
        if full || self.gatherer.changes.resync {
            nets.extend(self.table.keys().copied());
        } else {
            nets.extend(self.new.iter().map(|(n, _)| *n));
            for &e in &self.gatherer.changes.placed {
                if let Some(net) = self.by_entity.get(e) {
                    nets.push(net);
                }
            }
            nets.extend_from_slice(&self.owner_changes);
            nets.sort_unstable();
            nets.dedup();
        }
        for &net in &nets {
            self.refresh_one(world, net, tick);
        }
        if !nets.is_empty() {
            self.links_dirty = true;
        }
        self.refresh = nets;
        self.resolve_links(world, tick);
        // A team change is a facts change: full state to every client holding the entity.
        if !self.team_changes.is_empty() {
            self.team_changes.sort_unstable();
            self.changes.extend_from_slice(&self.team_changes);
            self.changes.sort_unstable();
            self.changes.dedup();
            self.owner_changes.extend_from_slice(&self.team_changes);
            self.owner_changes.sort_unstable();
            self.owner_changes.dedup();
        }
        for &net in &self.changes {
            self.relevancy.touch(net, tick);
        }
        // `force_relevant` and `wake` requests.
        if let Some(req) = world.resource_mut::<RelevancyRequests>() {
            // Policies a plugin queued: after the server's, in queued order, judging every
            // candidate at this send.
            for policy in req.policies.drain(..) {
                self.relevancy.add_policy(policy);
            }
            for (e, c, until) in req.force.drain(..) {
                match self
                    .forced
                    .binary_search_by_key(&(e.to_bits(), c), |(fe, fc, _)| (fe.to_bits(), *fc))
                {
                    Ok(i) => self.forced[i].2 = until,
                    Err(i) => self.forced.insert(i, (e, c, until)),
                }
            }
            for e in req.wake.drain(..) {
                if let Some(net) = self.by_entity.get(e) {
                    self.relevancy.touch(net, tick);
                }
            }
        }
        self.forced
            .retain(|(e, _, until)| *until >= tick && world.is_alive(*e));
        self.relevancy.forced.clear();
        for &(e, c, until) in &self.forced {
            if let Some(net) = self.by_entity.get(e) {
                self.relevancy.forced.push((c, net, until));
            }
        }
        self.relevancy.forced.sort_unstable();
        // A client's team change: every entity it holds goes again with its new facts.
        for view in self.clients.values_mut() {
            if std::mem::take(&mut view.rel.team_changed) {
                let ClientState {
                    spawned,
                    queue,
                    dirty,
                    ..
                } = view;
                for i in 0..spawned.len() {
                    let hot = spawned.hot_mut(i);
                    let net = hot.net();
                    dirty.push(net);
                    enqueue(queue, hot, net);
                }
            }
        }
        let pass = self.relevancy.pass(
            tick,
            world,
            self.jobs.as_deref(),
            &mut self.pass,
            &mut self.clients,
            |c| &mut c.rel,
        );
        report.relevancy_enters = pass.enters;
        report.relevancy_leaves = pass.leaves;
        report.relevant = pass.relevant;
        report.relevancy_visits = pass.visits;
        report.relevancy_dropped = pass.dropped;
        report.no_view = pass.no_view;
        report.withheld_unplaced = self.relevancy.withheld_unplaced();
        report.dormant = self.relevancy.quiet_count(tick);
    }

    /// The relevancy pass alone over every client's state, for benchmarks: no gather and no
    /// send, so its enters and leaves are dropped. Returns the grid members visited and the
    /// relevant entities, summed over clients.
    #[doc(hidden)]
    pub fn bench_relevancy_pass(&mut self, world: &World, tick: u64) -> (u32, u32) {
        let pass = self.relevancy.pass(
            tick,
            world,
            self.jobs.as_deref(),
            &mut self.pass,
            &mut self.clients,
            |c| &mut c.rel,
        );
        (pass.visits, pass.relevant)
    }

    /// Reads one entity's origin, team and owner into relevancy and its record.
    fn refresh_one(&mut self, world: &World, net: NetEntity, tick: u64) {
        let Some(rec) = self.table.get_mut(&net) else {
            return;
        };
        let origin = world.get::<NetOrigin>(rec.entity).map(|o| o.0 .0);
        let team = world.get::<NetTeam>(rec.entity).copied();
        if team != rec.team {
            let new = self.new.binary_search_by_key(&net, |(n, _)| *n).is_ok();
            rec.team = team;
            if !new {
                self.team_changes.push(net);
            }
        }
        let linked = world.get::<NetRelevancyParent>(rec.entity).is_some();
        if self.relevancy.has(net) {
            self.relevancy.set_origin(net, origin);
            self.relevancy.set_owner(net, rec.owner);
        } else {
            self.relevancy
                .add(net, rec.entity, rec.class, origin, rec.owner, tick);
        }
        match (linked, self.linked.binary_search_by_key(&net, |l| l.0)) {
            (true, Err(i)) => self.linked.insert(i, (net, None)),
            (false, Ok(i)) => {
                self.linked.remove(i);
                self.relevancy.set_link(net, None);
            }
            _ => {}
        }
    }

    /// Resolves every parented entity's root (REPL-26) when entities, origins or parents
    /// changed, or one is pending: the relevancy pass never walks a chain.
    fn resolve_links(&mut self, world: &World, tick: u64) {
        let pending = self.linked.iter().any(|l| l.1.is_some());
        if self.linked.is_empty() || !(self.links_dirty || pending) {
            return;
        }
        self.links_dirty = false;
        let grace = self.relevancy.grace_ticks();
        let mut linked = std::mem::take(&mut self.linked);
        for (net, since) in &mut linked {
            let net = *net;
            let Some(child) = self.table.get(&net).map(|r| r.entity) else {
                continue;
            };
            let link = match self.root_of(world, child) {
                Root::Found(root) if root != net => Some(Link::Root(root)),
                Root::Pending => {
                    let from = *since.get_or_insert(tick);
                    if tick.saturating_sub(from) <= grace {
                        Some(Link::Pending)
                    } else {
                        self.warn_link(child, "a parent never got a NetEntity");
                        None
                    }
                }
                Root::Found(_) | Root::Cycle => {
                    self.warn_link(child, "a parent chain loops back or is deeper than 4");
                    None
                }
                Root::Missing => {
                    self.warn_link(child, "a parent is not replicated or is gone");
                    None
                }
            };
            if !matches!(link, Some(Link::Pending)) {
                *since = None;
            }
            self.relevancy.set_link(net, link);
        }
        self.linked = linked;
    }

    /// Follows `child`'s parents to its root.
    fn root_of(&self, world: &World, child: Entity) -> Root {
        let mut at = child;
        let mut root = None;
        for depth in 0..=MAX_PARENT_DEPTH {
            let Some(NetRelevancyParent(parent)) = world.get::<NetRelevancyParent>(at).copied()
            else {
                return root.map_or(Root::Missing, Root::Found);
            };
            if depth == MAX_PARENT_DEPTH || parent == child {
                return Root::Cycle;
            }
            match self.by_entity.get(parent) {
                Some(net) => root = Some(net),
                None if world.is_alive(parent) && world.get::<NetReplicate>(parent).is_some() => {
                    return Root::Pending;
                }
                // A later link that leads nowhere ends the chain at the last root found.
                None => return root.map_or(Root::Missing, Root::Found),
            }
            at = parent;
        }
        Root::Cycle
    }

    fn warn_link(&mut self, child: Entity, why: &str) {
        if self.warned_links.insert(child.to_bits()) {
            tracing::warn!(
                entity = child.to_bits(),
                "{why}: the entity follows the ordinary relevancy rules (REPL-26)"
            );
        }
    }

    /// Queues a `ToClient` RPC for `connection`, sent in the next [`Self::send`] after that
    /// tick's `Spawn`s, with the tick of the last `receive`. Refused when `R` is not registered
    /// (`RpcNotRegistered`), not `ToClient` (`RpcWrongDirection`), over [`MAX_RPC_BYTES`]
    /// (`RpcTooLarge`), for a connection that is not a client (`RpcNotConnected`), and past
    /// [`MAX_QUEUED_RPCS`] queued for it (`RpcQueueFull`). A reliable RPC transport refuses for
    /// backpressure stays queued for the next send; an unreliable one is dropped and counted.
    pub fn send_rpc_to<R: Rpc>(
        &mut self,
        connection: ConnectionId,
        rpc: R,
    ) -> Result<(), ReplicationError> {
        let (id, reliable) = self.outgoing::<R>(RpcDirection::ToClient)?;
        let view = self
            .clients
            .get_mut(&connection)
            .ok_or(ReplicationError::RpcNotConnected)?;
        if view.rpc_out.len() >= MAX_QUEUED_RPCS {
            return Err(ReplicationError::RpcQueueFull);
        }
        let bytes = encode_rpc(self.rpc_tick, id, None, &rpc)?;
        view.rpc_out.push((reliable, bytes));
        Ok(())
    }

    /// Queues a `Multicast` RPC about `about`, sent in the next [`Self::send`] to every client
    /// for which `about` is relevant then: one whose view has it spawned, checked after that
    /// send's relevancy pass, `Spawn`s and `Despawn`s (`multicast_relevant`), so a client the
    /// entity is not relevant to never gets it. Refused as [`Self::send_rpc_to`] is, the queue
    /// being [`MAX_QUEUED_RPCS`] for all clients together. A reliable copy transport refuses for
    /// backpressure waits in that client's queue, in order, as a `ToClient` RPC does, and is
    /// dropped and counted only past [`MAX_QUEUED_RPCS`]; any other refused copy is dropped and
    /// counted.
    pub fn multicast<R: Rpc>(&mut self, about: NetEntity, rpc: R) -> Result<(), ReplicationError> {
        let (id, reliable) = self.outgoing::<R>(RpcDirection::Multicast)?;
        if self.rpc_multicast.len() >= MAX_QUEUED_RPCS {
            return Err(ReplicationError::RpcQueueFull);
        }
        let bytes = encode_rpc(self.rpc_tick, id, Some(about), &rpc)?;
        self.rpc_multicast.push(Multicast {
            id,
            about,
            reliable,
            bytes,
        });
        Ok(())
    }

    /// `R`'s id and reliability, when it is registered and goes `direction`.
    fn outgoing<R: Rpc>(&self, direction: RpcDirection) -> Result<(u16, bool), ReplicationError> {
        let id = self
            .registry
            .rpc_id::<R>()
            .ok_or(ReplicationError::RpcNotRegistered { name: R::NAME })?;
        if R::DIRECTION != direction {
            return Err(ReplicationError::RpcWrongDirection { name: R::NAME });
        }
        Ok((id, R::RELIABLE))
    }

    /// What RPC receive has accepted, rejected and disconnected for since the server started.
    pub fn rpc_stats(&self) -> &RpcStats {
        &self.rpc_stats
    }

    /// The rate-limit buckets held over every client: one per client and `ToServer` RPC it has
    /// sent, freed when the client goes.
    pub fn rpc_buckets(&self) -> usize {
        self.clients.values().map(|v| v.buckets.len()).sum()
    }

    /// Writes each ready client's queued RPCs, then the multicasts relevant to it.
    fn flush_rpcs(&mut self, endpoint: &mut Endpoint, report: &mut SendReport) {
        let channel = |reliable: bool| {
            if reliable {
                self.channels.events
            } else {
                self.channels.rpc_unreliable
            }
        };
        let tick = self.last_sent.unwrap_or(0);
        for (&id, view) in self.clients.iter_mut() {
            let Some(conn) = endpoint.connection_mut(id) else {
                continue;
            };
            if !conn.is_connected() || !view.hello_ok || !view.hello_sent {
                continue;
            }
            let bytes_at_start = report.bytes;
            let mut kept = 0;
            let mut blocked = false;
            for i in 0..view.rpc_out.len() {
                let (reliable, ref bytes) = view.rpc_out[i];
                if blocked && reliable {
                    view.rpc_out.swap(kept, i);
                    kept += 1;
                    continue;
                }
                match put(conn, channel(reliable), bytes, report) {
                    Put::Sent(msg) => {
                        if reliable {
                            arm_probe(view, msg, tick);
                        }
                        report.rpcs += 1;
                    }
                    Put::Blocked if reliable => {
                        blocked = true;
                        view.rpc_out.swap(kept, i);
                        kept += 1;
                    }
                    _ => report.rpcs_dropped += 1,
                }
            }
            view.rpc_out.truncate(kept);
            for m in &self.rpc_multicast {
                if !multicast_relevant(view, m.about) {
                    continue;
                }
                // A reliable copy behind a blocked one waits in order, as a `ToClient` RPC does.
                let put = if blocked && m.reliable {
                    Put::Blocked
                } else {
                    put(conn, channel(m.reliable), &m.bytes, report)
                };
                match put {
                    Put::Sent(msg) => {
                        if m.reliable {
                            arm_probe(view, msg, tick);
                        }
                        report.rpcs += 1;
                    }
                    Put::Blocked if m.reliable => {
                        blocked = true;
                        if view.rpc_out.len() < MAX_QUEUED_RPCS {
                            view.rpc_out.push((true, m.bytes.clone()));
                        } else {
                            report.rpcs_dropped += 1;
                            if !view.warned_multicast {
                                view.warned_multicast = true;
                                tracing::warn!(
                                    connection = id.0,
                                    "replication dropped a reliable multicast RPC: the \
                                     client's RPC queue is full"
                                );
                            }
                        }
                    }
                    _ => report.rpcs_dropped += 1,
                }
            }
            // RPCs are reliable writes too: charged to the budget, never deferred (REPL-07).
            let rpc_bytes = report.bytes - bytes_at_start;
            report.budget_bytes += rpc_bytes;
            view.budget
                .charge(rpc_bytes * 8, self.tick_rate, self.budget_peak);
            view.bytes += rpc_bytes;
        }
        self.rpc_multicast.clear();
    }

    pub fn net_entity(&self, entity: Entity) -> Option<NetEntity> {
        self.by_entity.get(entity)
    }

    /// What `connection` should hold now: its spawned entities and their filtered components.
    /// `None` when the connection is unknown; empty until its `Hello` passes.
    pub fn view(&self, world: &World, connection: ConnectionId) -> Option<ReplicatedState> {
        let view = self.clients.get(&connection)?;
        let mut state = ReplicatedState::default();
        if !view.hello_ok {
            return Some(state);
        }
        // By the relevance verdict, never by what was sent: a lost `Spawn` shows (REPL-06).
        for net in &view.rel.relevant {
            let Some(rec) = self.table.get(net) else {
                continue;
            };
            if !world.is_alive(rec.entity) {
                continue;
            }
            let owner = world.get::<Owner>(rec.entity).map(|o| o.0);
            let team = world.get::<NetTeam>(rec.entity).copied();
            let facts = facts_of(owner, team, connection, view.rel.team);
            state.add(&self.registry, world, *net, rec.entity, |id| {
                passes(self.meta[usize::from(id.index())].1, facts)
            });
        }
        Some(state)
    }

    /// A client's join in progress (REPL-10), or how it went: what is still queued and in
    /// flight, and what it has cost. `None` for an unknown connection.
    pub fn join_status(&self, connection: ConnectionId) -> Option<JoinStatus> {
        let view = self.clients.get(&connection)?;
        let j = &view.join;
        Some(JoinStatus {
            queued: j.queued,
            in_flight: j.flights.iter().map(|f| f.entries.len() as u32).sum(),
            in_flight_bytes: j.in_flight_bytes as u32,
            parked: view.parked.len() as u32,
            batches: j.batches,
            entries: j.entries,
            bytes: j.bytes,
            overdrafts: j.overdrafts,
            least_budget_bits: j.least_budget_bits,
            began_tick: j.began,
            done_tick: j.done,
            rounds: j.rounds,
        })
    }

    /// Joins given up because a catch-up batch was never acked: each disconnected its client
    /// with `Timeout` (REPL-10).
    pub fn join_timeouts(&self) -> u64 {
        self.join_timeouts
    }

    /// For tests: whether the server's `Hello` to `connection` has been acked, the gate for its
    /// snapshots and its join's batches; `None` for a connection it does not hold (TRAN-31
    /// review F1). Read-only.
    #[doc(hidden)]
    pub fn hello_acked(&self, connection: ConnectionId) -> Option<bool> {
        self.clients.get(&connection).map(|view| view.hello_acked)
    }

    /// For tests: the entities queued for, and in flight to, `connection` in its join, the ones
    /// it holds as spawned and the ones parked, each sorted. An entity is in at most one
    /// (REPL-10 review F2).
    #[doc(hidden)]
    pub fn join_states(&self, connection: ConnectionId) -> [Vec<NetEntity>; 4] {
        let Some(view) = self.clients.get(&connection) else {
            return Default::default();
        };
        let of = |flying: bool| {
            view.join
                .state
                .iter()
                .filter(|(_, s)| s.is_some() == flying)
                .map(|(n, _)| *n)
                .collect()
        };
        let mut spawned: Vec<NetEntity> = view.spawned.iter().map(Hot::net).collect();
        spawned.sort_unstable();
        [of(false), of(true), spawned, view.parked.clone()]
    }

    /// Client messages dropped undecoded: after a client's `Hello`, those of an unknown kind or
    /// on a channel that does not take their kind, and anything on another channel before it.
    pub fn dropped_client_messages(&self) -> u64 {
        self.dropped_messages
    }

    /// Connections whose `Hello` passed, in id order: the ones `send` writes to (what
    /// `SendReport::clients` counts).
    pub fn clients(&self) -> impl Iterator<Item = ConnectionId> + '_ {
        self.clients
            .iter()
            .filter(|(_, v)| v.hello_ok)
            .map(|(id, _)| *id)
    }

    /// Drops state for connections that are gone, adds connected ones, and sends each new one
    /// the server's `Hello`.
    fn reconcile(&mut self, world: &World, endpoint: &mut Endpoint, tick: u64) {
        self.clients.retain(|id, _| {
            endpoint
                .connection(*id)
                .is_some_and(Connection::is_connected)
        });
        for c in endpoint.connections() {
            if c.is_connected() && !self.clients.contains_key(&c.id()) {
                self.clients.insert(c.id(), ClientState::default());
            }
        }
        let mut hello = None;
        for (id, view) in &mut self.clients {
            if view.hello_sent {
                continue;
            }
            let bytes = hello.get_or_insert_with(|| {
                Hello {
                    version: WIRE_VERSION,
                    schema_hash: self.registry.schema_hash(),
                    class_table_hash: self.registry.class_table_hash(),
                    tick_rate: self.tick_rate,
                    server_tick: tick,
                    ring_ticks: self.ring_ticks,
                    settings: AgreedSettings::of(world),
                }
                .encode()
            });
            if let Some(conn) = endpoint.connection_mut(*id)
                && let Ok(msg) = conn.send(self.channels.events, bytes)
            {
                view.hello_sent = true;
                view.hello_id = Some(msg);
            }
        }
        self.free_retired();
    }

    /// The delta mode's gather: change records, then `assign` from them, then the encodes.
    fn gather_delta(&mut self, world: &mut World, tick: u64, report: &mut SendReport) {
        let mut clock = GatherClock::start();
        self.owner_changes.clear();
        self.history.begin_tick(tick);
        let any_exact = self.exact_ids.contains(&true);
        if any_exact {
            self.exact.begin_tick(tick);
        }
        self.gatherer.gather(world, &self.registry);
        clock.lap(0);
        self.begin_assign();
        let resync = self.gatherer.changes.resync;
        if resync {
            report.resyncs += 1;
            self.assign_full(world, report);
            for (net, rec) in self.table.iter_mut() {
                let owner = world.get::<Owner>(rec.entity).map(|o| o.0);
                if owner != rec.owner {
                    self.owner_notes
                        .push((rec.entity, [rec.owner, owner, None]));
                    self.owner_changes.push(*net);
                }
                rec.owner = owner;
            }
        } else {
            let mut touched = std::mem::take(&mut self.gatherer.changes.touched);
            touched.append(&mut self.parked);
            touched.sort_unstable_by_key(|e| e.to_bits());
            touched.dedup();
            self.assign_from(world, &touched, report);
            touched.clear();
            self.gatherer.changes.touched = touched;
        }
        self.end_assign();
        self.new.sort_unstable_by_key(|(n, _)| *n);
        for &(net, _) in &self.new {
            self.history.spawn(net);
            if any_exact {
                self.exact.spawn(net);
            }
        }
        clock.lap(1);
        let by_entity = &self.by_entity;
        let logged = &mut self.logged;
        let encoded = self.gatherer.encode(
            world,
            &self.registry,
            |e| by_entity.get(e),
            &self.new,
            self.table.iter().map(|(n, r)| (*n, r.entity)),
            &mut self.history,
            any_exact.then_some(&mut self.exact),
            |entity, component, e| {
                if logged.insert(entity.to_bits()) {
                    tracing::warn!(
                        entity = %entity.agent_id(),
                        component,
                        "replication could not encode a component: {e}"
                    );
                }
            },
        );
        report.encoded = encoded.encoded;
        report.encode_errors += encoded.errors;
        clock.lap(2);
        let refused = self.history.refused();
        report.history_refused = u32::try_from(refused - self.refused_before).unwrap_or(u32::MAX);
        self.refused_before = refused;
        // This send's changes: snapshot state, facts and new entities.
        self.changes.clear();
        self.changes.extend_from_slice(&self.gatherer.changed);
        if !resync {
            let owners = std::mem::take(&mut self.gatherer.changes.owners);
            for &e in &owners {
                if let Some(net) = self.by_entity.get(e)
                    && let Some(rec) = self.table.get_mut(&net)
                {
                    let owner = world.get::<Owner>(e).map(|o| o.0);
                    if owner != rec.owner {
                        self.owner_notes.push((e, [rec.owner, owner, None]));
                        rec.owner = owner;
                        self.changes.push(net);
                        self.owner_changes.push(net);
                    }
                }
            }
            self.gatherer.changes.owners = owners;
        }
        self.changes.extend(self.new.iter().map(|(n, _)| *n));
        self.changes.sort_unstable();
        self.changes.dedup();
        self.owner_changes.sort_unstable();
        self.owner_changes.dedup();
        // An entity that gained or lost its owner without a component change: its exact
        // encodings start or stop here (REPL-25).
        if any_exact {
            for &net in &self.owner_changes {
                if let Some(rec) = self.table.get(&net) {
                    self.gatherer.encode_exact(
                        world,
                        &self.registry,
                        net,
                        rec.entity,
                        &mut self.exact,
                    );
                }
            }
        }
        clock.lap(3);
    }

    /// Gives everything with a `NetReplicate` that has no name one now, before this tick's gather:
    /// what the game writes until then can refer to it (GAME-79). For a server that has no clients:
    /// what is gone since the last gather is retired here, between two sends.
    pub(crate) fn assign_ahead(&mut self, world: &mut World) {
        let stale = self.table.keys().copied();
        let stale: Vec<NetEntity> = stale.filter(|net| self.is_stale(world, *net)).collect();
        for net in stale {
            self.retire(world, net);
        }
        let unassigned: Vec<(Entity, NetClass, Option<AssetId>)> = world
            .entities()
            .filter(|e| !self.by_entity.contains(*e))
            .filter_map(|e| {
                let replicate = world.get::<NetReplicate>(e)?;
                Some((e, replicate.class, replicate.template))
            })
            .collect();
        self.new.clear();
        // What it cannot name is refused again, and counted, by the gather.
        let mut report = SendReport::default();
        for (entity, class, template) in unassigned {
            self.create(world, entity, class, template, &mut report);
        }
        for &(net, entity) in &self.new {
            restore_net_id(world, entity, net);
        }
        self.ahead.append(&mut self.new);
    }

    /// Starts a gather's list of new entities, with those named ahead of it.
    fn begin_assign(&mut self) {
        self.new.clear();
        self.created.clear();
        self.new.append(&mut self.ahead);
        self.created.extend(self.new.iter().map(|(net, _)| *net));
    }

    /// Takes out of the new entities those named ahead of the gather that are gone since.
    fn end_assign(&mut self) {
        let table = &self.table;
        self.new.retain(|(net, _)| table.get(net).is_some());
    }

    /// Re-examines `entities` (sorted by bits, deduplicated): retires stale NetEntities, assigns
    /// new ones, restores `NetId`s. The rest of the table is untouched.
    fn assign_from(&mut self, world: &mut World, entities: &[Entity], report: &mut SendReport) {
        for &entity in entities {
            if let Some(net) = self.by_entity.get(entity)
                && self.is_stale(world, net)
            {
                self.retire(world, net);
            }
        }
        for &entity in entities {
            if self.by_entity.contains(entity) || !world.is_alive(entity) {
                continue;
            }
            if let Some((class, template)) = world
                .get::<NetReplicate>(entity)
                .map(|nr| (nr.class, nr.template))
            {
                self.create(world, entity, class, template, report);
            }
        }
        // An entity with no NetEntity (it lost `NetReplicate`, or names a class the registry
        // does not hold) loses its `NetId`.
        for &entity in entities {
            match self.by_entity.get(entity) {
                Some(net) => restore_net_id(world, entity, net),
                None => {
                    if world.is_alive(entity)
                        && world.get::<NetId>(entity).is_some()
                        && let Err(e) = world.remove::<NetId>(entity)
                    {
                        tracing::warn!("replication could not remove a stale `NetId`: {e}");
                    }
                }
            }
        }
    }

    /// REPL-03's full scan: retires stale NetEntities, assigns every unassigned entity with
    /// `NetReplicate`, and restores every `NetId`.
    fn assign_full(&mut self, world: &mut World, report: &mut SendReport) {
        let stale: Vec<NetEntity> = self
            .table
            .keys()
            .copied()
            .filter(|n| self.is_stale(world, *n))
            .collect();
        let mut left = Vec::new();
        for net in stale {
            if let Some(entity) = self.retire(world, net) {
                left.push(entity);
            }
        }
        self.free_retired();
        self.parked.clear();
        let unassigned: Vec<(Entity, NetClass, Option<AssetId>)> = world
            .entities()
            .filter(|e| !self.by_entity.contains(*e))
            .filter_map(|e| {
                world
                    .get::<NetReplicate>(e)
                    .map(|nr| (e, nr.class, nr.template))
            })
            .collect();
        for (entity, class, template) in unassigned {
            self.create(world, entity, class, template, report);
        }
        // A stale entity that got no new id (it lost `NetReplicate`, or names a class the
        // registry does not hold) loses its `NetId`; one that was reassigned gets its new one
        // below.
        for entity in left {
            if !self.by_entity.contains(entity)
                && world.get::<NetId>(entity).is_some()
                && let Err(e) = world.remove::<NetId>(entity)
            {
                tracing::warn!("replication could not remove a stale `NetId`: {e}");
            }
        }
        for (net, rec) in self.table.iter() {
            restore_net_id(world, rec.entity, *net);
        }
    }

    fn is_stale(&self, world: &World, net: NetEntity) -> bool {
        self.table.get(&net).is_some_and(|r| {
            !world.is_alive(r.entity)
                || world
                    .get::<NetReplicate>(r.entity)
                    .is_none_or(|nr| nr.class != r.class || nr.template != r.template)
        })
    }

    /// Takes `net` out of the table; returns its entity when it is still alive.
    fn retire(&mut self, world: &World, net: NetEntity) -> Option<Entity> {
        let rec = self.table.remove(&net)?;
        self.retired_now.push(net);
        self.by_entity.remove(rec.entity);
        self.logged.remove(&rec.entity.to_bits());
        self.retired.insert(net);
        self.history.despawn(net);
        self.exact.despawn(net);
        self.relevancy.remove(net);
        if let Ok(i) = self.linked.binary_search_by_key(&net, |l| l.0) {
            self.linked.remove(i);
        }
        self.warned_links.remove(&rec.entity.to_bits());
        self.links_dirty = true;
        world.is_alive(rec.entity).then_some(rec.entity)
    }

    /// Gives `entity` a NetEntity, or parks it: no free index, or a class the registry does not
    /// hold (counted every send, logged once).
    fn create(
        &mut self,
        world: &World,
        entity: Entity,
        class: NetClass,
        template: Option<AssetId>,
        report: &mut SendReport,
    ) {
        if self.registry.class_desc(class).is_none() {
            report.encode_errors += 1;
            self.parked.push(entity);
            if self.logged.insert(entity.to_bits()) {
                tracing::warn!(
                    entity = %entity.agent_id(),
                    class = class.index(),
                    "a `NetReplicate` names a class the registry does not hold; not replicated"
                );
            }
            return;
        }
        let Some(net) = self.allocate() else {
            report.waiting += 1;
            self.parked.push(entity);
            if self.logged.insert(entity.to_bits()) {
                tracing::warn!(
                    entity = %entity.agent_id(),
                    "no dynamic NetEntity index is free; the entity waits"
                );
            }
            return;
        };
        self.logged.remove(&entity.to_bits());
        self.table.insert(
            net,
            Record {
                entity,
                class,
                template,
                owner: world.get::<Owner>(entity).map(|o| o.0),
                team: world.get::<NetTeam>(entity).copied(),
                prompt: world.get::<crate::EnterPromptly>(entity).is_some(),
            },
        );
        self.by_entity.insert(entity, net);
        self.new.push((net, entity));
        self.created.push(net);
    }

    /// The lowest free index with its next generation, else a new index below 2^21.
    fn allocate(&mut self) -> Option<NetEntity> {
        if let Some(index) = self.free.pop_first() {
            let slot = self.generations.get_mut(index as usize)?;
            *slot = (*slot + 1) & ((1 << NetEntity::GENERATION_BITS) - 1);
            return NetEntity::new(index, *slot);
        }
        let index = u32::try_from(self.generations.len()).ok()?;
        if index >= DYNAMIC_INDEX_LIMIT {
            return None;
        }
        self.generations.push(0);
        NetEntity::new(index, 0)
    }

    fn free_retired(&mut self) {
        let clients = &self.clients;
        let free = &mut self.free;
        self.retired.retain(|net| {
            // An entity in flight to a joining client is held too: its `Despawn` follows the
            // batch's ack, and its index is not reused before that (REPL-10).
            let held = clients
                .values()
                .any(|v| v.spawned.contains(*net) || v.join.in_flight(*net));
            if !held {
                free.insert(net.index());
            }
            held
        });
    }

    /// REPL-03's gather: every live replicated entity's encoded components, once per tick.
    fn gather_full(
        &mut self,
        world: &World,
        report: &mut SendReport,
    ) -> BTreeMap<NetEntity, Gathered> {
        let mut out = BTreeMap::new();
        for (net, rec) in self.table.iter_mut() {
            let owner = world.get::<Owner>(rec.entity).map(|o| o.0);
            if owner != rec.owner {
                self.owner_notes
                    .push((rec.entity, [rec.owner, owner, None]));
            }
            rec.owner = owner;
            let mut components = Vec::new();
            for c in self.registry.components() {
                match Enc::new(c.max_bits, |w| (c.encode[0])(world, rec.entity, w)) {
                    Ok(Some(enc)) => components.push((c.net_id, enc)),
                    Ok(None) => {}
                    Err(e) => {
                        report.encode_errors += 1;
                        if self.logged.insert(rec.entity.to_bits()) {
                            tracing::warn!(
                                entity = %rec.entity.agent_id(),
                                component = c.name,
                                "replication could not encode a component: {e}"
                            );
                        }
                    }
                }
            }
            out.insert(*net, Gathered { components });
        }
        out
    }
}

fn restore_net_id(world: &mut World, entity: Entity, net: NetEntity) {
    if world.get::<NetId>(entity) != Some(&NetId(net))
        && let Err(e) = world.insert(entity, NetId(net))
    {
        tracing::warn!("replication could not restore a `NetId`: {e}");
    }
}

/// Forgets every baseline and flight, and queues every spawned entity.
fn reset_baselines(view: &mut ClientState) {
    view.flights.clear();
    view.members.clear();
    view.queue.clear();
    for sp in view.spawned.iter_mut() {
        sp.set_acked(None);
        sp.set_covered(None);
        sp.set_pending(true);
        view.queue.push(sp.net());
    }
}

/// Adds `net` to, or removes it from, a view's sorted owned list.
fn set_owned(owned: &mut Vec<NetEntity>, net: NetEntity, on: bool) {
    match (owned.binary_search(&net), on) {
        (Err(at), true) => owned.insert(at, net),
        (Ok(at), false) => {
            owned.remove(at);
        }
        _ => {}
    }
}

/// Queues `net` for the next send.
fn enqueue(view_queue: &mut Vec<NetEntity>, sp: &mut Hot, net: NetEntity) {
    if !sp.pending() {
        sp.set_pending(true);
        view_queue.push(net);
    }
}

/// Queues `net` for the next send even if the budget holds it (REPL-07): its `covered` moved,
/// so its place in the backlog is wrong, and judging it from the queue makes that copy stale.
/// The send's marks drop a second copy in the queue.
fn requeue(view_queue: &mut Vec<NetEntity>, sp: &mut Hot, net: NetEntity) {
    sp.set_pending(true);
    view_queue.push(net);
}

/// A `SnapshotNack` for `net`: its baselines go, its delta flights no longer make one, and it is
/// queued for full state.
fn on_nack(view: &mut ClientState, net: NetEntity) {
    forget_baselines(view, net, false);
}

/// Drops `net`'s baselines and queues it; its delta flights (and with `all`, its full ones) no
/// longer make a baseline when acked.
fn forget_baselines(view: &mut ClientState, net: NetEntity, all: bool) {
    let Some(sp) = view.spawned.get_mut(net) else {
        return;
    };
    sp.set_acked(None);
    sp.set_covered(None);
    requeue(&mut view.queue, sp, net);
    for m in view.members.iter_mut() {
        if m.net == net && (all || !m.full) {
            m.dropped = true;
        }
    }
}

/// After this send's `Despawn`s: the client drops what it holds for each entity at its
/// `Despawn`. If the entity comes back into view it keeps its NetEntity, and a snapshot of this
/// stay acked after that would make a baseline the client no longer has (REPL-32), so its
/// flights' members are dropped, in one walk for every `Despawn` of the send (the REPL-32
/// review's N1). A next stay's `Spawn` gets its own undelivered entry (REPL-33).
fn forget_gone(view: &mut ClientState) {
    if view.gone.is_empty() {
        return;
    }
    view.gone.sort_unstable();
    let gone = &view.gone;
    for m in view.members.iter_mut() {
        if gone.binary_search(&m.net).is_ok() {
            m.dropped = true;
        }
    }
    if !view.undelivered.is_empty() {
        view.undelivered
            .retain(|(net, _)| gone.binary_search(net).is_err());
    }
    view.gone.clear();
}

/// Whether the rule of REPL-33 is on: always, unless a test turned it off to show what it
/// changes.
fn delivery_rule() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::delivery_rule_off() {
        return false;
    }
    true
}

/// Whether `net`'s `Spawn` has not been given to the client yet (REPL-33).
fn is_undelivered(view: &ClientState, net: NetEntity) -> bool {
    !view.undelivered.is_empty() && view.undelivered.binary_search_by_key(&net, |e| e.0).is_ok()
}

fn list_undelivered(view: &mut ClientState, net: NetEntity, id: MessageId) {
    match view.undelivered.binary_search_by_key(&net, |e| e.0) {
        Ok(at) => view.undelivered[at].1 = id,
        Err(at) => view.undelivered.insert(at, (net, id)),
    }
}

/// Unlists every entity whose `Spawn` the client has now been given, and queues it: still
/// unsettled, it gets one send whose ack can make its first baseline (REPL-33). Delivered, not
/// acked: an ordered message acked behind a missing older one is not applied yet. Every `Spawn`
/// goes on `events`, whose messages below `delivered_below` (transport's
/// `Connection::delivered_below`) are delivered; one comparison an entry, in one pass.
fn resolve_spawns(
    delivered_below: Option<MessageId>,
    view: &mut ClientState,
    report: &mut SendReport,
) {
    let Some(below) = delivered_below else {
        return;
    };
    if view.undelivered.is_empty() {
        return;
    }
    let ClientState {
        undelivered,
        spawned,
        queue,
        ..
    } = view;
    undelivered.retain(|&(net, id)| {
        if id.0 >= below.0 {
            return true;
        }
        report.spawns_delivered += 1;
        if let Some(sp) = spawned.get_mut(net) {
            enqueue(queue, sp, net);
        }
        false
    });
}

/// Notes `id`, an `events` message sent at `tick`: the last one sent, and the stall probe when
/// there is none.
fn arm_probe(view: &mut ClientState, id: MessageId, tick: u64) {
    view.last_events = Some((id, tick));
    if view.stall_probe.is_none() {
        view.stall_probe = Some((id, tick));
    }
}

/// Whether `events` has gone undelivered for [`RELIABLE_STALL_TIMEOUT_S`] (REPL-33, A4). When
/// the probe is delivered, so is every older message, and the last message sent becomes the
/// probe if it is not delivered yet: every undelivered message is then at or before it, and
/// was sent no earlier than the old probe, which was delivered within the timeout. So the
/// oldest undelivered message ends the connection within twice the timeout, whether or not
/// anything more is sent.
fn stalled_events(
    delivered_below: Option<MessageId>,
    view: &mut ClientState,
    tick: u64,
    hz: u16,
) -> bool {
    let Some(below) = delivered_below else {
        return false;
    };
    let delivered = |probe: Option<(MessageId, u64)>| probe.is_some_and(|(id, _)| id.0 < below.0);
    if delivered(view.stall_probe) {
        view.stall_probe = view.last_events.filter(|_| !delivered(view.last_events));
    }
    let Some((_, at)) = view.stall_probe else {
        return false;
    };
    tick.saturating_sub(at) > RELIABLE_STALL_TIMEOUT_S * u64::from(hz.max(1))
}

/// Slot-carrying snapshots remembered until settled; past it the oldest is forgotten, which only
/// delays the acked tick netcode reads.
const SLOT_FLIGHTS: usize = 64;

/// A `SnapshotMsg` that carried the owner slot went as `id` at `tick`.
fn note_slot(view: &mut ClientState, id: MessageId, tick: u64) {
    if view.slot_flights.len() == SLOT_FLIGHTS {
        view.slot_flights.pop_front();
    }
    view.slot_flights.push_back((id, tick));
}

/// Transport acked (`true`) or lost `msg`: if it carried the owner slot, it is settled, and an
/// ack moves the acked slot tick.
fn settle_slot(view: &mut ClientState, msg: MessageId, acked: bool) {
    let Some(at) = view.slot_flights.iter().position(|(id, _)| *id == msg) else {
        return;
    };
    if let Some((_, tick)) = view.slot_flights.remove(at)
        && acked
    {
        view.slot_acked = Some(view.slot_acked.map_or(tick, |t| t.max(tick)));
    }
}

/// Transport acked (`true`) or lost `msg`: the baselines of its entities move.
fn settle(view: &mut ClientState, msg: MessageId, acked: bool, now: u64) {
    let Ok(at) = view.flights.binary_search_by_key(&msg.0, |f| f.id.0) else {
        return;
    };
    let flight = view.flights[at];
    if flight.done {
        return;
    }
    resolve(view, flight, acked, now);
    view.flights[at].done = true;
    pop_done(view);
}

/// `now` is at or after every tick the view holds.
fn resolve(view: &mut ClientState, flight: Flight, acked: bool, now: u64) {
    let first = (flight.start - view.member_base) as usize;
    for k in first..first + flight.len as usize {
        let Some(&m) = view.members.get(k) else {
            break;
        };
        let Some(sp) = view.spawned.get_mut(m.net) else {
            continue;
        };
        if acked {
            if !m.dropped {
                let base = Base {
                    tick: flight.tick,
                    facts: m.facts,
                };
                if sp.acked(now).is_none_or(|a| a.tick < base.tick) {
                    sp.set_acked(Some(base));
                    // An owned resend puts `covered` back to `acked` while newer states are
                    // in flight; one of them landing must not leave `covered` behind it, or
                    // a facts change compares against a base the client has moved past.
                    if sp.covered(now).is_none_or(|c| c.tick < base.tick) {
                        sp.set_covered(Some(base));
                        enqueue(&mut view.queue, sp, m.net);
                    }
                }
            }
        } else if sp.covered(now).is_some_and(|c| c.tick == flight.tick) {
            // Lost is transport's guess: the state can still arrive (REPL-32).
            sp.set_unsettled(true);
            sp.cover_acked();
            requeue(&mut view.queue, sp, m.net);
        }
    }
}

fn pop_done(view: &mut ClientState) {
    while view.flights.front().is_some_and(|f| f.done) {
        if let Some(f) = view.flights.pop_front() {
            let end = f.start + u64::from(f.len);
            while view.member_base < end {
                view.members.pop_front();
                view.member_base += 1;
            }
        }
    }
}

/// A client's facts for an entity owned by `owner` with team `team`: `client` owns it, and
/// both have the same team (a missing team matches nothing).
fn facts_of(
    owner: Option<ConnectionId>,
    team: Option<NetTeam>,
    client: ConnectionId,
    client_team: Option<NetTeam>,
) -> Facts {
    let mut facts = 0;
    if owner == Some(client) {
        facts |= OWNS;
    }
    if team.is_some() && team == client_team {
        facts |= SAME_TEAM;
    }
    facts
}

/// Whether a component with `condition` goes to a client with `facts`.
fn passes(condition: ReplicationCondition, facts: Facts) -> bool {
    match condition {
        ReplicationCondition::All => true,
        ReplicationCondition::OwnerOnly => facts & OWNS != 0,
        ReplicationCondition::SkipOwner => facts & OWNS == 0,
        ReplicationCondition::TeamOnly => facts & SAME_TEAM != 0,
        // Custom conditions arrive with REPL-17: until then, withheld.
        ReplicationCondition::Custom(_) => false,
    }
}

/// Where this send's encodings come from.
#[derive(Clone, Copy)]
enum Source<'a> {
    Full(&'a BTreeMap<NetEntity, Gathered>),
    History(&'a StateHistory),
}

impl Source<'_> {
    /// Calls `f` with each of `net`'s current components, in id order; `false` when the entity
    /// has no state this tick.
    fn each(&self, net: NetEntity, mut f: impl FnMut(ComponentNetId, u32, &[u8])) -> bool {
        match self {
            Source::Full(map) => match map.get(&net) {
                Some(g) => {
                    for (id, enc) in &g.components {
                        f(*id, enc.bits, &enc.bytes);
                    }
                    true
                }
                None => false,
            },
            Source::History(h) => {
                if h.born(net).is_none() {
                    return false;
                }
                for (id, bits, bytes) in h.latest_all(net) {
                    f(id, bits, bytes);
                }
                true
            }
        }
    }
}

struct SendCtx<'a> {
    registry: &'a ReplicationRegistry,
    channels: ReplicationChannels,
    meta: &'a [(StreamKind, ReplicationCondition)],
    table: &'a Table<Record>,
    source: Source<'a>,
    history: &'a StateHistory,
    /// The owner's exact history (REPL-25).
    exact: &'a StateHistory,
    /// Per component: whether it is `owner_exact` with an exact codec.
    exact_ids: &'a [bool],
    /// This send's changed NetEntities, sorted.
    changes: &'a [NetEntity],
    /// This send's NetEntities with changed event-stream state, or facts, sorted.
    event_changes: &'a [NetEntity],
    owner_changes: &'a [NetEntity],
    /// This send's ownership notes, by NetEntity.
    owner_notes: &'a [(NetEntity, Concerned)],
    pending_owner: &'a BTreeMap<u64, (Entity, Option<ConnectionId>, u64)>,
    resync: bool,
    /// The NetEntities this send retired, sorted.
    retired_now: &'a [NetEntity],
    ring: u64,
    logged: &'a Mutex<BTreeSet<u64>>,
    scratch: &'a mut Scratch,
    tick: u64,
    id: ConnectionId,
    /// The client's team.
    team: Option<NetTeam>,
    // REPL-07.
    tick_rate: u16,
    boost: u64,
    budget_avg: u32,
    budget_peak: u32,
    class_times: &'a [(u32, u32)],
    ent_prio: &'a [EntInfo],
    /// The highest component priority, quantised, and the shortest due time of any class.
    comp_max: u8,
    min_due: u32,
    /// REPL-47's sampler, when set.
    #[cfg(feature = "tools")]
    digest: Option<crate::digest::DigestSampler>,
}

impl SendCtx<'_> {
    /// This client's facts for `net`.
    fn facts(&self, net: NetEntity) -> Facts {
        self.table
            .get(&net)
            .map_or(0, |r| facts_of(r.owner, r.team, self.id, self.team))
    }

    fn log_once(&self, net: NetEntity, what: &str) {
        if let Some(rec) = self.table.get(&net)
            && (self.logged.lock())
                .unwrap_or_else(PoisonError::into_inner)
                .insert(rec.entity.to_bits())
        {
            tracing::warn!(
                entity = %rec.entity.agent_id(),
                net = net.to_bits(),
                connection = self.id.0,
                "replication: {what}"
            );
        }
    }

    fn owner(&self, net: NetEntity) -> Option<ConnectionId> {
        self.table.get(&net).and_then(|r| r.owner)
    }

    /// What this client is told about `net`: a scheduled change that switches it, with its
    /// effective tick, else whether it owns the entity now (from this tick).
    fn ownership(&self, net: NetEntity) -> Option<(bool, u64)> {
        let rec = self.table.get(&net)?;
        let now = rec.owner == Some(self.id);
        if let Some(&(_, next, at)) = self.pending_owner.get(&rec.entity.to_bits())
            && (next == Some(self.id)) != now
        {
            return Some((!now, at));
        }
        Some((now, self.tick))
    }
}

/// Whether a `Multicast` RPC about `about` goes to the client with `view`: whether the view has
/// it spawned and it is relevant to it ([`sendable`]). The one place multicast relevance is
/// decided.
fn multicast_relevant(view: &ClientState, about: NetEntity) -> bool {
    sendable(view, about)
}

/// Whether anything about `net` may go to the client: spawned there **and** relevant to it
/// (grace included). An entity whose `Despawn` is held back is spawned but not relevant, and
/// gets nothing, so a client that withholds acks to hold its `Despawn`s learns nothing more.
/// Whether an entity whose snapshot body takes `body` bits fits a message of `limit_bits`.
fn fits(body: u64, limit_bits: u64) -> bool {
    SNAPSHOT_FIXED_BITS + wire::group_bits(0) + wire::snapshot_entity_bits(body) <= limit_bits
}

fn sendable(view: &ClientState, net: NetEntity) -> bool {
    view.spawned.contains(net) && view.rel.is_relevant(net)
}

/// An RPC's message, or `RpcTooLarge`.
fn encode_rpc<R: Rpc>(
    tick: u64,
    id: u16,
    about: Option<NetEntity>,
    rpc: &R,
) -> Result<Vec<u8>, ReplicationError> {
    wire::rpc(tick, id, about, |w| rpc.encode(w))?
        .ok_or(ReplicationError::RpcTooLarge { name: R::NAME })
}

/// Checks and delivers one client `Rpc` message: its id when known, and the rejection with
/// whether it is a protocol error.
#[allow(clippy::too_many_arguments)]
pub(crate) fn receive_rpc(
    registry: &ReplicationRegistry,
    buckets: &mut Buckets,
    world: &mut World,
    from: ConnectionId,
    on_events: bool,
    bytes: &[u8],
    tick: u64,
    tick_rate: u16,
) -> (Option<u16>, Result<(), (RpcRejectReason, bool)>) {
    let mut r = BitReader::new(bytes);
    let Ok((_, id)) = wire::read_rpc_header(&mut r) else {
        return (None, Err((RpcRejectReason::Malformed, true)));
    };
    let Some(rpc) = registry.rpc(id) else {
        return (None, Err((RpcRejectReason::UnknownRpc, true)));
    };
    let outcome = if rpc.direction != RpcDirection::ToServer {
        Err((RpcRejectReason::WrongDirection, true))
    } else if bytes.len() > (RPC_HEADER_BITS / 8) as usize + MAX_RPC_BYTES {
        Err((RpcRejectReason::Oversize, true))
    } else if rpc.reliable != on_events {
        Err((RpcRejectReason::Malformed, true))
    } else if !buckets.take(
        id,
        tick,
        rpc.max_per_second,
        tick_rate,
        crate::rpc::SERVER_BURST_SECONDS,
    ) {
        Err((RpcRejectReason::RateLimited, false))
    } else {
        rpc.deliver
            .deliver(world, &mut r, from, tick, None)
            .map_err(|refusal| match refusal {
                None => (RpcRejectReason::Malformed, true),
                Some(reason) => (reason, false),
            })
    };
    (Some(id), outcome)
}

/// Stops a client's reliable writes for the tick, counting the client once.
fn block(report: &mut SendReport, reliable: &mut bool) {
    if *reliable {
        report.blocked += 1;
    }
    *reliable = false;
}

/// Sends `msg` (already written into `buf[..len]`), counting it.
fn put(conn: &mut Connection, channel: ChannelId, bytes: &[u8], report: &mut SendReport) -> Put {
    #[cfg(feature = "test-faults")]
    if let Some(fault) = crate::faults::take(conn.id(), bytes) {
        return match fault {
            crate::faults::SendFault::Blocked => Put::Blocked,
            crate::faults::SendFault::TooBig => {
                report.too_big += 1;
                Put::TooBig
            }
            crate::faults::SendFault::Failed => {
                report.encode_errors += 1;
                Put::Failed
            }
            crate::faults::SendFault::Swallow => Put::Sent(MessageId(u64::MAX)),
        };
    }
    match conn.send(channel, bytes) {
        Ok(id) => {
            report.messages += 1;
            report.bytes += bytes.len() as u64;
            Put::Sent(id)
        }
        Err(SendError::WouldBlock) => Put::Blocked,
        Err(SendError::TooLarge { .. }) => {
            report.too_big += 1;
            Put::TooBig
        }
        Err(SendError::NotConnected) => Put::Closed,
        Err(_) => {
            report.encode_errors += 1;
            Put::Failed
        }
    }
}

/// Writes a message of at most `bits` bits into `buf` with `write`; returns its length.
fn write_msg(
    buf: &mut Vec<u8>,
    bits: u64,
    write: impl FnOnce(&mut BitWriter<'_>) -> Result<(), euc_transport::BitError>,
) -> Option<usize> {
    let len = usize::try_from(bits.div_ceil(8)).ok()? + 8;
    if buf.len() < len {
        buf.resize(len, 0);
    }
    let slice = &mut buf[..len];
    slice.fill(0);
    let mut w = BitWriter::new(slice);
    write(&mut w).ok()?;
    Some(w.finish())
}

/// Makes this tick's `Spawn` for (`net`, `facts`), unless it is made: encoded once for every
/// client with those facts, as a message and as a `SpawnBatch` entry (REPL-20, REPL-10).
fn spawn_msg(cx: &mut SendCtx<'_>, net: NetEntity, facts: Facts, report: &mut SendReport) {
    let tick = cx.tick;
    if facts_get(&cx.scratch.spawn_at, tick, net, facts).is_some() {
        return;
    }
    let Some(rec) = cx.table.get(&net) else {
        return;
    };
    let owned = facts & OWNS != 0;
    let mut comps: Vec<(ComponentNetId, Enc)> = Vec::new();
    let meta = cx.meta;
    let present = cx.source.each(net, |id, bits, bytes| {
        if passes(meta[usize::from(id.index())].1, facts) {
            comps.push((
                id,
                Enc {
                    bits,
                    bytes: bytes[..(bits as usize).div_ceil(8)].to_vec(),
                },
            ));
        }
    });
    let mut body_bits = 0;
    let msg = if present {
        let refs: Vec<(ComponentNetId, &Enc)> = comps.iter().map(|(i, e)| (*i, e)).collect();
        body_bits = u32::try_from(wire::spawn_bits(rec.template, &refs) - wire::SPAWN_HEAD_BITS)
            .unwrap_or(u32::MAX);
        match wire::spawn(tick, net, rec.class, rec.template, owned, &refs) {
            Ok(msg) => Some(msg),
            Err(_) => {
                report.encode_errors += 1;
                cx.log_once(net, "a `Spawn` failed to encode");
                None
            }
        }
    } else {
        None
    };
    let slot = cx.scratch.spawn_msgs.len() as u32;
    cx.scratch.spawn_msgs.push(SpawnMsg {
        msg,
        body_bits,
        comps,
    });
    facts_set(&mut cx.scratch.spawn_at, tick, net, facts, slot);
}

/// Queues the first walk's spawn list as the join's catch-up set and empties it: the client's
/// own entities first, then by REPL-07's weight (relevancy's and the components'), then by
/// NetEntity. Computed once; an entity that becomes the client's later is moved up as it does.
fn join_queue(cx: &mut SendCtx<'_>, view: &mut ClientState, spawns: &mut Vec<NetEntity>) {
    #[cfg(feature = "test-faults")]
    if crate::faults::burst_join() {
        // REPL-10's pin proof: the join as it was, one burst of `Spawn`s on `events`.
        view.join.closed = true;
        return;
    }
    let me = Some(cx.id);
    let mut order: Vec<(bool, std::cmp::Reverse<u8>, NetEntity)> = spawns
        .drain(..)
        .map(|net| {
            let q = cx
                .ent_prio
                .get(net.index() as usize)
                .filter(|e| e.net == Some(net))
                .map_or(priority::UNIT, |e| e.q);
            let weight = priority::combine(view.rel.weight(net).unwrap_or(priority::UNIT), q);
            (cx.owner(net) != me, std::cmp::Reverse(weight), net)
        })
        .collect();
    order.sort_unstable();
    view.join.queue.extend(order.iter().map(|o| o.2));
    for (.., net) in order {
        view.join.state.insert(net, None);
    }
    view.join.queued = view.join.state.len() as u32;
}

/// Holds a send's enters to [`MASS_ENTER_SHARE`] of the client's budget (REPL-31). The client's
/// own and [`crate::EnterPromptly`] entities stay in `spawns`, then the others by weight while
/// their `Spawn`s fit the share; the first of them always stays. The rest are paced: added to
/// the join's queue for `SpawnBatch`es on `blob` this send, a new catch-up round when the last
/// one closed and every batch of it is acked, else held to the next send's enters. `spawns`
/// is left in NetEntity order. Steady play, whose enters fit the share, changes nothing; a
/// full-state source, whose budget is always spent, and the first walk (the join) are not
/// paced.
fn mass_enter(
    cx: &mut SendCtx<'_>,
    view: &mut ClientState,
    spawns: &mut Vec<NetEntity>,
    report: &mut SendReport,
    put_bits: u64,
) {
    if spawns.len() < 2 || !view.join.started || matches!(cx.source, Source::Full(_)) {
        return;
    }
    #[cfg(feature = "test-faults")]
    if crate::faults::burst_join() || crate::faults::mass_enter_off() {
        return;
    }
    // Half of one send's budget (the refill at the average rate), less what this send already
    // put on `events`. Not what the budget holds now: a client whose snapshots keep the budget
    // spent, as a saturated one's do, still takes its steady enters on `events`.
    let share = (view.budget.send_bits(cx.tick_rate) * MASS_ENTER_SHARE.0 / MASS_ENTER_SHARE.1)
        .saturating_sub(put_bits);
    let tick = cx.tick;
    let me = Some(cx.id);
    let mut order = std::mem::take(&mut cx.scratch.enters);
    order.clear();
    let mut total = 0u64;
    for &net in spawns.iter() {
        let Some(prompt) = cx.table.get(&net).map(|r| r.prompt) else {
            continue;
        };
        let prompt = prompt || cx.owner(net) == me;
        let facts = cx.facts(net);
        spawn_msg(cx, net, facts, report);
        let bits = facts_get(&cx.scratch.spawn_at, tick, net, facts)
            .and_then(|slot| cx.scratch.spawn_msgs.get(slot as usize))
            .map_or(0, |m| u64::from(m.body_bits));
        let q = cx
            .ent_prio
            .get(net.index() as usize)
            .filter(|e| e.net == Some(net))
            .map_or(priority::UNIT, |e| e.q);
        let weight = priority::combine(view.rel.weight(net).unwrap_or(priority::UNIT), q);
        total += bits;
        order.push((!prompt, std::cmp::Reverse(weight), net, bits));
    }
    if total <= share {
        cx.scratch.enters = order;
        return;
    }
    order.sort_unstable();
    // A new round may start once the last closed with nothing of it unacked: the client has
    // every batch of it, so the next `seq` cannot arrive before the last round's last.
    let paced_ok = !view.join.closed || view.join.flights.is_empty();
    spawns.clear();
    let mut spent = 0u64;
    let mut kept_other = false;
    for &(other, _, net, bits) in &order {
        if !other || !kept_other || spent + bits <= share {
            spent += bits;
            kept_other |= other;
            spawns.push(net);
        } else if paced_ok {
            if view.join.closed {
                view.join.closed = false;
                view.join.rounds += 1;
            }
            view.join.queue.push_back(net);
            view.join.state.insert(net, None);
            view.join.queued += 1;
            report.mass_enter_paced += 1;
        } else {
            view.pending_spawn.push(net);
            report.mass_enter_held += 1;
        }
    }
    spawns.sort_unstable();
    cx.scratch.enters = order;
}

/// Settles the join's batches with transport. An acked batch's entities enter the view as a
/// sent `Spawn`'s do, with the values the batch carried as the view's stored ones; ownership
/// is told again where it changed in flight; and one that died or left meanwhile gets its
/// `Despawn` in this send. `false` when a batch can no longer be acked: transport forgot it
/// (`Unknown` is never taken as acked), or it has waited [`JOIN_ACK_TIMEOUT_S`].
fn join_acks(cx: &mut SendCtx<'_>, conn: &Connection, view: &mut ClientState) -> bool {
    let tick = cx.tick;
    let timeout = JOIN_ACK_TIMEOUT_S * u64::from(cx.tick_rate.max(1));
    let mut k = 0;
    while k < view.join.flights.len() {
        let (id, sent) = (view.join.flights[k].id, view.join.flights[k].tick);
        #[cfg(feature = "test-faults")]
        let state = if crate::faults::join_acks_forgotten() {
            AckState::Unknown
        } else {
            conn.is_acked(id)
        };
        #[cfg(not(feature = "test-faults"))]
        let state = conn.is_acked(id);
        match state {
            AckState::Acked => {}
            AckState::Pending if tick.saturating_sub(sent) <= timeout => {
                k += 1;
                continue;
            }
            _ => return false,
        }
        let Some(flight) = view.join.flights.remove(k) else {
            break;
        };
        view.join.in_flight_bytes -= flight.bytes;
        view.spawned.reserve(flight.entries.len());
        for entry in flight.entries {
            let net = entry.net;
            view.join.state.remove(&net);
            let slot = view.spawned.insert(net, entry.reliable, true);
            if cx.table.get(&net).is_none() || !view.rel.is_relevant(net) {
                // Its `Despawn` goes in this send; nothing else about it ever does.
                view.pending_despawn.push(net);
                continue;
            }
            set_owned(&mut view.owned, net, cx.owner(net) == Some(cx.id));
            enqueue(&mut view.queue, view.spawned.hot_mut(slot), net);
            view.dirty.push(net);
            if cx.ownership(net).is_some_and(|(o, _)| o != entry.owned) {
                view.ownership.push(net);
            }
        }
    }
    if view.join.closed && view.join.flights.is_empty() && view.join.done.is_none() {
        view.join.done = Some(tick);
    }
    true
}

/// Sends what the join may this send: batches cut to one datagram, up to [`JOIN_SHARE`] of the
/// budget's available bits and [`JOIN_IN_FLIGHT_BYTES`] unacked. The budget is never taken
/// below zero, except that when it is not in debt one entry larger than the share goes alone
/// (counted in `join_overdrafts`), so a small budget cannot stall a join for ever. `put_bits`
/// is what this send has already put and not yet charged (its `Despawn`s and steady `Spawn`s):
/// the share is of what is left after them. The last batch says `remaining` 0; an empty one
/// says it when the queue drained without one. `false` when the connection is closed.
fn join_send(
    cx: &mut SendCtx<'_>,
    conn: &mut Connection,
    view: &mut ClientState,
    report: &mut SendReport,
    put_bits: u64,
) -> bool {
    let tick = cx.tick;
    let blob = cx.channels.blob;
    let datagram = conn.max_unreliable_bytes() as u64 * 8;
    // `send_full_states` sends every entity every tick whatever the budget, so the budget is
    // always spent there; a full-state join is paced by the in-flight cap alone, as its burst
    // on `events` was by transport's unacked cap before REPL-10.
    let (avail, share) = if matches!(cx.source, Source::Full(_)) {
        (u64::MAX, u64::MAX)
    } else {
        // REPL-10 review F1: this send's writes on `events` are charged after the join's.
        let avail = view
            .budget
            .available_bits(cx.tick_rate)
            .saturating_sub(put_bits);
        (avail, avail * JOIN_SHARE.0 / JOIN_SHARE.1)
    };
    let mut spent = 0u64;
    let mut overdrew = false;
    let mut picked = std::mem::take(&mut cx.scratch.picked);
    let mut open = true;
    let mut connected = true;
    while open {
        // One batch: entries while they fit the datagram, the share and the in-flight cap.
        picked.clear();
        let mut bits = wire::BATCH_HEAD_BITS;
        let mut overdraft = false;
        while let Some(&net) = view.join.queue.front() {
            if view.join.state.get(&net) != Some(&None) {
                view.join.queue.pop_front();
                continue;
            }
            if cx.table.get(&net).is_none() || !view.rel.is_relevant(net) {
                // Dropped when reached: it died or left before its turn.
                view.join.queue.pop_front();
                view.join.unqueue(net);
                continue;
            }
            let facts = cx.facts(net);
            spawn_msg(cx, net, facts, report);
            let made = facts_get(&cx.scratch.spawn_at, tick, net, facts)
                .filter(|slot| cx.scratch.spawn_msgs[*slot as usize].msg.is_some());
            let Some(slot) = made else {
                // No state this tick, or no encoding: the steady path tries it again.
                view.join.queue.pop_front();
                view.join.unqueue(net);
                view.pending_spawn.push(net);
                continue;
            };
            let entry =
                wire::batch_entry_bits(u64::from(cx.scratch.spawn_msgs[slot as usize].body_bits));
            let with = (bits + entry).div_ceil(8) * 8;
            let capped = view.join.in_flight_bytes + (with / 8) as usize > JOIN_IN_FLIGHT_BYTES;
            if picked.is_empty() {
                if capped && view.join.in_flight_bytes > 0 {
                    open = false;
                    break;
                }
                if spent + with > share {
                    if spent > 0 || avail == 0 {
                        open = false;
                        break;
                    }
                    overdraft = true;
                }
            } else if with > datagram || spent + with > share || capped {
                break;
            }
            // In flight from here, so a second queue entry for it (an owned entity moved up)
            // is skipped; a refused write puts it back.
            view.join.queue.pop_front();
            view.join.state.insert(net, Some(view.join.seq));
            view.join.queued -= 1;
            picked.push((net, slot, facts & OWNS != 0));
            bits += entry;
            if overdraft || bits.div_ceil(8) * 8 >= datagram {
                break;
            }
        }
        // The entries still to come after this batch: the last batch says 0. The count is of
        // entities, so a second queue entry for one already taken does not hold the join open.
        let remaining = view.join.queued;
        let last = remaining == 0;
        if picked.is_empty() && !(last && open) {
            break;
        }
        let seq = view.join.seq;
        let msgs = &cx.scratch.spawn_msgs;
        let len = write_msg(&mut cx.scratch.msg, bits, |w| {
            wire::write_batch_head(w, tick, seq, remaining, picked.len() as u16)?;
            for &(_, slot, _) in &picked {
                let m = &msgs[slot as usize];
                wire::write_batch_entry(w, m.msg.as_deref().unwrap_or(&[]), m.body_bits)?;
            }
            Ok(())
        });
        let sent = match len {
            Some(len) => put(conn, blob, &cx.scratch.msg[..len], report),
            None => {
                report.encode_errors += 1;
                Put::Failed
            }
        };
        match sent {
            Put::Sent(id) => {
                let bytes = len.unwrap_or(0);
                let entries: Vec<JoinEntry> = picked
                    .iter()
                    .map(|&(net, slot, owned)| JoinEntry {
                        net,
                        owned,
                        reliable: msgs[slot as usize]
                            .comps
                            .iter()
                            .map(|(id, enc)| (*id, Some(enc.clone())))
                            .collect(),
                    })
                    .collect();
                view.join.seq += 1;
                view.join.batches += 1;
                view.join.entries += entries.len() as u32;
                view.join.bytes += bytes as u64;
                view.join.in_flight_bytes += bytes;
                view.join.overdrafts += u32::from(overdraft);
                report.join_batches += 1;
                report.join_entries += entries.len() as u32;
                report.join_bytes += bytes as u64;
                report.join_overdrafts += u32::from(overdraft);
                view.join.flights.push_back(JoinFlight {
                    id,
                    tick,
                    bytes,
                    entries,
                });
                spent += bytes as u64 * 8;
                if last {
                    view.join.closed = true;
                    open = false;
                }
                if overdraft {
                    overdrew = true;
                    open = false;
                }
            }
            Put::TooBig if picked.len() == 1 => {
                // It fits no message: parked, and left out of the join.
                let net = picked[0].0;
                view.join.state.remove(&net);
                if let Err(at) = view.parked.binary_search(&net) {
                    view.parked.insert(at, net);
                }
                cx.log_once(net, "a `Spawn` larger than a message can be; parked");
            }
            other => {
                // Refused or failed: the entries go back to the front for the next send.
                for &(net, ..) in picked.iter().rev() {
                    view.join.queue.push_front(net);
                    view.join.state.insert(net, None);
                    view.join.queued += 1;
                }
                connected = !matches!(other, Put::Closed);
                open = false;
            }
        }
    }
    cx.scratch.picked = picked;
    if spent > 0 && !overdrew && !matches!(cx.source, Source::Full(_)) {
        // What the budget will hold once this send's writes so far are charged.
        let left = view.budget.level_bits(cx.tick_rate) - (put_bits + spent) as i64;
        let least = view.join.least_budget_bits.get_or_insert(left);
        *least = (*least).min(left);
    }
    connected
}

/// One client's send: `Despawn`s, `Spawn`s, `EventState`s, then snapshot state.
fn send_client(
    cx: &mut SendCtx<'_>,
    conn: &mut Connection,
    view: &mut ClientState,
    report: &mut SendReport,
) {
    let tick = cx.tick;
    let events = cx.channels.events;
    let mut reliable = true;
    let full_mode = matches!(cx.source, Source::Full(_));

    // The byte budget (REPL-07): refilled at the lower of `repl.budget_kbps_avg` and what
    // congestion control allows; transport is told the peak once.
    if !view.budget_told {
        conn.set_send_budget(cx.budget_peak);
        view.budget_told = true;
    }
    let rate = cx.budget_avg.min(conn.available_bandwidth());
    view.budget.refill(tick, cx.tick_rate, rate, cx.budget_peak);
    view.sends += 1;
    let bytes_at_start = report.bytes;

    // In-flight snapshots older than the ring count as lost.
    if !full_mode {
        let ring = cx.ring;
        let mut k = 0;
        while k < view.flights.len() {
            let f = view.flights[k];
            if f.tick + ring > tick {
                break;
            }
            if !f.done {
                resolve(view, f, false, tick);
                view.flights[k].done = true;
            }
            k += 1;
        }
        pop_done(view);
    }

    // 0. A join's batches (REPL-10): the acked ones' entities count as spawned from here; a
    // batch transport no longer knows, or one unacked for too long, ends the join.
    if !view.join.flights.is_empty() && !join_acks(cx, conn, view) {
        cx.scratch.timed_out.push(cx.id);
        return;
    }

    // What to despawn and what to spawn, each in NetEntity order. The first send walks the
    // relevant set; after that only this send's retired entities, relevancy's enters and
    // leaves, and what a refused or failed write held back (REPL-20). Every list is checked
    // against relevance, so a held `Spawn` for an entity that left, or a held `Despawn` for one
    // that came back, is dropped (REPL-06).
    let mut nets = std::mem::take(&mut cx.scratch.nets);
    let mut spawns = std::mem::take(&mut cx.scratch.spawns);
    nets.clear();
    spawns.clear();
    if view.walked {
        nets.append(&mut view.pending_despawn);
        nets.extend_from_slice(cx.retired_now);
        nets.extend_from_slice(&view.rel.left);
        spawns.append(&mut view.pending_spawn);
        spawns.extend_from_slice(&view.rel.entered);
        // A parked entity is tried again when something about it changed, or it came back
        // into view; one that died or left is forgotten.
        if !view.parked.is_empty() {
            let every = full_mode || cx.resync;
            let (rel, entered) = (&view.rel, &view.rel.entered);
            view.parked.retain(|n| {
                if cx.table.get(n).is_none() || !rel.is_relevant(*n) {
                    return false;
                }
                let changed = every
                    || cx.changes.binary_search(n).is_ok()
                    || cx.event_changes.binary_search(n).is_ok()
                    || cx.owner_changes.binary_search(n).is_ok()
                    || entered.contains(n);
                if changed {
                    spawns.push(*n);
                }
                !changed
            });
        }
        // A queued entity that left and came back is a steady-state enter now.
        if view.join.queued > 0 {
            for i in 0..view.rel.entered.len() {
                view.join.unqueue(view.rel.entered[i]);
            }
        }
        report.reliable_visits += (nets.len() + spawns.len()) as u32;
        nets.sort_unstable();
        nets.dedup();
        nets.retain(|n| {
            view.spawned.contains(*n) && (cx.table.get(n).is_none() || !view.rel.is_relevant(*n))
        });
        spawns.sort_unstable();
        spawns.dedup();
        // One state per entity: a queued or in-flight one is not spawned a second way, and a
        // parked one waits for its change.
        spawns.retain(|n| {
            cx.table.get(n).is_some()
                && !view.spawned.contains(*n)
                && view.rel.is_relevant(*n)
                && !view.join.state.contains_key(n)
                && view.parked.binary_search(n).is_err()
        });
        // Back in view before its `Despawn` went: nothing about it was sent meanwhile, so its
        // event-stream values are checked again and its snapshot state starts over in full.
        for i in 0..view.rel.entered.len() {
            let net = view.rel.entered[i];
            if view.spawned.contains(net) {
                view.dirty.push(net);
                forget_baselines(view, net, true);
            }
        }
    } else {
        nets.extend(
            view.spawned
                .iter()
                .map(Hot::net)
                .filter(|n| cx.table.get(n).is_none() || !view.rel.is_relevant(*n)),
        );
        nets.sort_unstable();
        spawns.extend(view.rel.relevant.iter().filter(|n| {
            cx.table.get(n).is_some()
                && !view.spawned.contains(**n)
                && !view.join.state.contains_key(n)
                && view.parked.binary_search(n).is_err()
        }));
        report.reliable_visits += (view.spawned.len() + view.rel.relevant.len()) as u32;
        view.walked = true;
        // The first walk's spawn list is the join's catch-up set (REPL-10): queued for
        // `SpawnBatch`es, owned entities first, then by weight, then by NetEntity. A later
        // walk's are steady-state `Spawn`s.
        if !view.join.started {
            view.join.started = true;
            view.join.began = Some(tick);
            join_queue(cx, view, &mut spawns);
        }
    }
    // An entity that became this client's while queued moves to the front, at every send.
    if view.join.queued > 0 {
        for &net in cx.owner_changes.iter().rev() {
            if cx.owner(net) == Some(cx.id) && view.join.state.get(&net) == Some(&None) {
                view.join.queue.push_front(net);
            }
        }
    }
    let restore = |cx: &mut SendCtx<'_>, nets, spawns| {
        cx.scratch.nets = nets;
        cx.scratch.spawns = spawns;
    };

    // 1. Despawns. One a write refused waits with the rest; one that failed is tried again
    // next send.
    for (k, &net) in nets.iter().enumerate() {
        let Ok(msg) = wire::despawn(tick, net) else {
            report.encode_errors += 1;
            view.pending_despawn.push(net);
            continue;
        };
        match put(conn, events, &msg, report) {
            Put::Sent(id) => {
                arm_probe(view, id, tick);
                view.spawned.remove(net);
                set_owned(&mut view.owned, net, false);
                view.gone.push(net);
            }
            Put::Blocked => {
                view.pending_despawn.extend_from_slice(&nets[k..]);
                block(report, &mut reliable);
                break;
            }
            Put::Closed => {
                forget_gone(view);
                restore(cx, nets, spawns);
                return;
            }
            Put::TooBig | Put::Failed => view.pending_despawn.push(net),
        }
    }

    forget_gone(view);

    // 2. Spawns, in NetEntity order, each encoded once per facts value for every client. An
    // index is only reused once every view dropped it, so a reused index's `Despawn` always
    // went first.
    if reliable {
        mass_enter(
            cx,
            view,
            &mut spawns,
            report,
            (report.bytes - bytes_at_start) * 8,
        );
        view.spawned.reserve(spawns.len());
        for (k, &net) in spawns.iter().enumerate() {
            if cx.table.get(&net).is_none() {
                continue;
            }
            let facts = cx.facts(net);
            let owned = facts & OWNS != 0;
            spawn_msg(cx, net, facts, report);
            let Some(spawn) = facts_get(&cx.scratch.spawn_at, tick, net, facts)
                .and_then(|slot| cx.scratch.spawn_msgs.get(slot as usize))
            else {
                continue;
            };
            let Some(msg) = &spawn.msg else {
                view.pending_spawn.push(net);
                continue;
            };
            match put(conn, events, msg, report) {
                Put::Sent(id) => {
                    arm_probe(view, id, tick);
                    let reliable: Reliable = spawn
                        .comps
                        .iter()
                        .map(|(id, enc)| (*id, Some(enc.clone())))
                        .collect();
                    let slot = view.spawned.insert(net, reliable, true);
                    if delivery_rule() {
                        list_undelivered(view, net, id);
                        view.spawned.hot_mut(slot).set_unsettled(true);
                    }
                    set_owned(&mut view.owned, net, owned);
                    enqueue(&mut view.queue, view.spawned.hot_mut(slot), net);
                    view.dirty.push(net);
                    // A scheduled change that concerns this client follows its `Spawn`.
                    if cx.ownership(net).is_some_and(|(o, _)| o != owned) {
                        view.ownership.push(net);
                    }
                }
                Put::Blocked => {
                    view.pending_spawn.extend_from_slice(&spawns[k..]);
                    block(report, &mut reliable);
                    break;
                }
                Put::Closed => {
                    restore(cx, nets, spawns);
                    return;
                }
                Put::TooBig => {
                    // It fits no message: parked until something about it changes.
                    if let Err(at) = view.parked.binary_search(&net) {
                        view.parked.insert(at, net);
                    }
                    cx.log_once(net, "a `Spawn` larger than a message can be; parked");
                }
                Put::Failed => {
                    view.pending_spawn.push(net);
                    cx.log_once(net, "a `Spawn` failed to send");
                }
            }
        }
    } else {
        view.pending_spawn.extend_from_slice(&spawns);
    }

    // 2a. The join's catch-up batches, on `blob`, once the client has the server's `Hello`.
    if view.join.started
        && !view.join.closed
        && view.hello_acked
        && !join_send(cx, conn, view, report, (report.bytes - bytes_at_start) * 8)
    {
        restore(cx, nets, spawns);
        return;
    }
    report.parked += view.parked.len() as u32;

    // Which spawned entities the client owns, as of this send's owner changes (REPL-24).
    for &net in cx.owner_changes {
        if view.spawned.contains(net) {
            set_owned(&mut view.owned, net, cx.owner(net) == Some(cx.id));
        }
    }

    // 2b. Ownership: this send's notes that concern the client, and ones held back. Blocked,
    // they wait in the view.
    if !view.ownership.is_empty() || !cx.owner_notes.is_empty() {
        let me = Some(cx.id);
        let mut list = std::mem::take(&mut cx.scratch.owned);
        list.clear();
        list.append(&mut view.ownership);
        list.extend(
            cx.owner_notes
                .iter()
                .filter(|(_, c)| c.contains(&me))
                .map(|(n, _)| *n),
        );
        list.sort_unstable();
        list.dedup();
        if !reliable {
            view.ownership.extend_from_slice(&list);
            list.clear();
        }
        for (k, &net) in list.iter().enumerate() {
            if !view.spawned.contains(net) {
                continue;
            }
            if !view.rel.is_relevant(net) {
                // Held until it is back in view, or dropped with its `Despawn`.
                view.ownership.push(net);
                continue;
            }
            let Some((owned, at)) = cx.ownership(net) else {
                continue;
            };
            let Ok(msg) = wire::ownership(tick, net, owned, at) else {
                report.encode_errors += 1;
                continue;
            };
            match put(conn, events, &msg, report) {
                Put::Sent(id) => {
                    arm_probe(view, id, tick);
                    report.ownership += 1;
                }
                Put::Blocked => {
                    view.ownership.extend_from_slice(&list[k..]);
                    block(report, &mut reliable);
                    break;
                }
                Put::Closed => {
                    cx.scratch.owned = list;
                    restore(cx, nets, spawns);
                    return;
                }
                Put::TooBig => cx.log_once(net, "an `Ownership` larger than the `events` limit"),
                Put::Failed => {
                    view.ownership.push(net);
                    cx.log_once(net, "an `Ownership` failed to send");
                }
            }
        }
        cx.scratch.owned = list;
    }

    // 3. EventStates, and which entities are oversize. Allocates only for a value that
    // changed.
    let limit_bits = 8 * conn.max_unreliable_bytes().min(
        conn.layout()
            .get(cx.channels.snapshot)
            .map_or(0, |d| d.max_message_bytes),
    ) as u64;
    // The delta mode looks only at entities whose state, facts or limit changed, and ones a
    // refused write left dirty; the full-state mode at every entity.
    let resized = view.sized_for != limit_bits;
    view.sized_for = limit_bits;
    let every = full_mode || cx.resync || resized;
    nets.clear();
    if every {
        view.spawned.sorted_into(&mut nets);
        view.dirty.clear();
        nets.retain(|n| view.rel.is_relevant(*n));
    } else {
        cx.scratch.dirty.clear();
        cx.scratch.dirty.append(&mut view.dirty);
        cx.scratch.dirty.sort_unstable();
        cx.scratch.dirty.dedup();
        // The three lists are sorted: merged, not re-sorted (REPL-07). A snapshot-only change
        // is skipped when its oversize verdict cannot change: the client holds it as fitting,
        // and its bound fits this client's limit.
        let (a, b, d) = (cx.changes, cx.event_changes, &cx.scratch.dirty);
        let (mut i, mut j, mut l) = (0, 0, 0);
        loop {
            let next = [a.get(i), b.get(j), d.get(l)]
                .into_iter()
                .flatten()
                .min()
                .copied();
            let Some(net) = next else {
                break;
            };
            let in_a = a.get(i) == Some(&net);
            let in_b = b.get(j) == Some(&net);
            let in_d = d.get(l) == Some(&net);
            i += usize::from(in_a);
            j += usize::from(in_b);
            l += usize::from(in_d);
            let Some(sp) = view.spawned.get(net) else {
                continue;
            };
            if !in_b
                && !in_d
                && !sp.oversize()
                && cx
                    .ent_prio
                    .get(net.index() as usize)
                    .is_some_and(|e| e.net == Some(net) && fits(u64::from(e.bound), limit_bits))
                && cx.owner_changes.binary_search(&net).is_err()
            {
                report.reliable_skipped += 1;
                continue;
            }
            if view.rel.is_relevant(net) {
                nets.push(net);
            }
        }
    }
    report.reliable_visits += nets.len() as u32;
    let mut bufs = std::mem::take(&mut cx.scratch.facts_bufs);
    'entities: for &net in &nets {
        let meta = cx.meta;
        // The entity's state for this client's facts, filtered and sized once per tick for
        // every client with the same facts (REPL-20).
        let facts = cx.facts(net);
        let idx = match facts_get(&cx.scratch.state_at, tick, net, facts) {
            Some(idx) => idx as usize,
            None => {
                let idx = cx.scratch.facts_used;
                cx.scratch.facts_used += 1;
                if bufs.len() <= idx {
                    bufs.push(FactsState::default());
                }
                let entry = &mut bufs[idx];
                entry.state.clear();
                entry.present = cx.source.each(net, |id, bits, bytes| {
                    if passes(meta[usize::from(id.index())].1, facts) {
                        entry.state.push(id, bits, bytes);
                    }
                });
                let mut body = 0u64;
                let mut count = 0u64;
                let mut prev: Option<u16> = None;
                for (id, bits, _) in entry.state.iter() {
                    if meta[usize::from(id.index())].0 == StreamKind::Snapshot {
                        let gap = prev.map_or(id.index(), |p| id.index() - p - 1);
                        body += varuint_bits(u64::from(gap)) + u64::from(bits);
                        count += 1;
                        prev = Some(id.index());
                    }
                }
                entry.body_bits = body + varuint_bits(count);
                facts_set(&mut cx.scratch.state_at, tick, net, facts, idx as u32);
                idx
            }
        };
        let current = &bufs[idx].state;
        if !bufs[idx].present {
            continue;
        }
        let oversize = !fits(bufs[idx].body_bits, limit_bits);
        if oversize && !full_mode && view.spawned.get(net).is_some_and(|sp| !sp.oversize()) {
            // `EventState`s move the client's state past every baseline, in flight or acked:
            // the entity starts over with full state once it fits again.
            forget_baselines(view, net, true);
        }
        let Some(slot) = view.spawned.slot(net) else {
            continue;
        };
        let sp = view.spawned.hot_mut(slot);
        sp.set_oversize(oversize);
        let snapshot_known = sp.snapshot_known();
        if !reliable {
            view.dirty.push(net);
            continue;
        }
        // Event-stream values can differ only where one changed, the owner changed, or a write
        // was refused.
        let events_too = every
            || cx.event_changes.binary_search(&net).is_ok()
            || cx.owner_changes.binary_search(&net).is_ok()
            || cx.scratch.dirty.binary_search(&net).is_ok();
        if !events_too && !oversize {
            continue;
        }
        for (k, &(stream, _)) in meta.iter().enumerate() {
            let is_event = stream == StreamKind::Event;
            if (is_event && !events_too) || (!is_event && !oversize) {
                continue;
            }
            let id = ComponentNetId::new(k as u16);
            let now = current.get(id);
            let known = match view.spawned.reliable(slot).and_then(|r| r.get(&id)) {
                Some(last) => Some(last.as_ref().map(|e| (e.bits, e.bytes.as_slice()))),
                None if is_event || snapshot_known => Some(None),
                None => None,
            };
            if known == Some(now) {
                continue;
            }
            let enc = now.map(|(bits, bytes)| Enc {
                bits,
                bytes: bytes.to_vec(),
            });
            let Ok(msg) = wire::event_state(tick, net, id, enc.as_ref()) else {
                cx.log_once(net, "an `EventState` failed to encode");
                continue;
            };
            match put(conn, events, &msg, report) {
                Put::Sent(msg_id) => {
                    arm_probe(view, msg_id, tick);
                    view.spawned.reliable_mut(slot).insert(id, enc);
                }
                Put::Blocked => {
                    view.dirty.push(net);
                    block(report, &mut reliable);
                    continue 'entities;
                }
                Put::Closed => {
                    cx.scratch.facts_bufs = bufs;
                    restore(cx, nets, spawns);
                    return;
                }
                Put::TooBig => cx.log_once(net, "a component larger than the `events` limit"),
                Put::Failed => {
                    // Tried again next send, like a refused write (REPL-20 review, N1).
                    view.dirty.push(net);
                    cx.log_once(net, "an `EventState` failed to send");
                }
            }
        }
    }
    cx.scratch.facts_bufs = bufs;
    restore(cx, nets, spawns);

    // 4. Snapshot state, once the client has the server's `Hello`. The owner slot goes in the
    // first `SnapshotMsg`: the full-state mode sends it alone first; the delta mode in its
    // first message, or alone when nothing else goes.
    // Reliable writes are charged to the budget, into debt if need be, and never deferred.
    let reliable_bytes = report.bytes - bytes_at_start;
    view.budget
        .charge(reliable_bytes * 8, cx.tick_rate, cx.budget_peak);
    view.bytes += reliable_bytes;
    if !view.hello_acked {
        return;
    }
    let snapshot_start = report.bytes;
    if full_mode {
        send_slot(cx, conn, view, report);
        send_full_states(cx, conn, view, report, limit_bits);
    } else {
        send_deltas(cx, conn, view, report, limit_bits);
        send_slot(cx, conn, view, report);
    }
    let snapshot_bytes = report.bytes - snapshot_start;
    report.budget_bytes += reliable_bytes + snapshot_bytes;
    view.budget
        .charge(snapshot_bytes * 8, cx.tick_rate, cx.budget_peak);
    view.bytes += snapshot_bytes;
}

/// The view's owner slot in an otherwise empty `SnapshotMsg`, when it is still set.
fn send_slot(
    cx: &mut SendCtx<'_>,
    conn: &mut Connection,
    view: &mut ClientState,
    report: &mut SendReport,
) {
    if !view.slot_set {
        return;
    }
    view.slot_set = false;
    let bits = SNAPSHOT_FIXED_BITS + 8 * view.slot.len() as u64;
    let Some(len) = write_snapshot(
        &mut cx.scratch.msg,
        &cx.scratch.arena,
        cx.tick,
        &view.slot,
        &[],
        bits,
    ) else {
        report.encode_errors += 1;
        return;
    };
    if let Put::Sent(id) = put(conn, cx.channels.snapshot, &cx.scratch.msg[..len], report) {
        note_slot(view, id, cx.tick);
    }
}

/// The bits the view's owner slot adds to a `SnapshotMsg`, when it is set.
fn slot_bits(view: &ClientState) -> u64 {
    if view.slot_set {
        8 * view.slot.len() as u64
    } else {
        0
    }
}

/// The oracle: every spawned, fitting entity's full state, packed greedily in index order
/// into messages sent from message `tick % n`.
fn send_full_states(
    cx: &mut SendCtx<'_>,
    conn: &mut Connection,
    view: &mut ClientState,
    report: &mut SendReport,
    limit_bits: u64,
) {
    let tick = cx.tick;
    let mut plan: Vec<Planned> = Vec::new();
    cx.scratch.arena.clear();
    cx.scratch.parts.clear();
    for sp in view.spawned.iter() {
        if sp.oversize() || !view.rel.is_relevant(sp.net()) {
            continue;
        }
        let net = &sp.net();
        let facts = cx.facts(*net);
        cx.scratch.target.clear();
        let target = &mut cx.scratch.target;
        let meta = cx.meta;
        if !cx.source.each(*net, |c, bits, bytes| {
            let (stream, condition) = meta[usize::from(c.index())];
            if stream == StreamKind::Snapshot && passes(condition, facts) {
                target.push(c, bits, bytes);
            }
        }) {
            continue;
        }
        let Some(body) = write_full_body(
            &mut cx.scratch.arena,
            &mut cx.scratch.parts,
            &cx.scratch.target,
        ) else {
            report.encode_errors += 1;
            continue;
        };
        plan.push(Planned {
            offset: 0,
            net: *net,
            body,
            full: true,
            facts,
            unsettled: false,
        });
    }
    // Pack, in index order: a group lists its entities by increasing index.
    plan.sort_unstable_by_key(|p| p.net.index());
    let mut messages: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    let mut bits = SNAPSHOT_FIXED_BITS + wire::group_bits(0);
    for (k, p) in plan.iter().enumerate() {
        let b = wire::snapshot_entity_bits(u64::from(p.body.bits));
        if k > start && bits + b > limit_bits {
            messages.push((start, k));
            start = k;
            bits = SNAPSHOT_FIXED_BITS + wire::group_bits(0);
        }
        bits += b;
    }
    if start < plan.len() {
        messages.push((start, plan.len()));
    }
    let n = messages.len();
    if n == 0 {
        return;
    }
    let first = (tick % n as u64) as usize;
    for k in 0..n {
        let (a, b) = messages[(first + k) % n];
        let entries = &plan[a..b];
        let Some(len) = write_snapshot(
            &mut cx.scratch.msg,
            &cx.scratch.arena,
            tick,
            &[],
            entries,
            limit_bits,
        ) else {
            report.encode_errors += 1;
            continue;
        };
        match put(conn, cx.channels.snapshot, &cx.scratch.msg[..len], report) {
            Put::Sent(_) => {
                #[cfg(feature = "tools")]
                sample_digest(cx, entries, true);
                for p in entries {
                    report.full_states += 1;
                    if let Some(slot) = view.spawned.slot(p.net) {
                        accepted_in_snapshot(&mut view.spawned, slot, cx.meta);
                    }
                }
            }
            Put::Closed => return,
            Put::Blocked | Put::TooBig | Put::Failed => {}
        }
    }
}

/// A snapshot carrying the entity was accepted: snapshot components leave the reliable path.
fn accepted_in_snapshot(
    spawned: &mut Views,
    slot: usize,
    meta: &[(StreamKind, ReplicationCondition)],
) {
    if spawned.reliable(slot).is_some() {
        spawned
            .reliable_mut(slot)
            .retain(|id, _| meta[usize::from(id.index())].0 == StreamKind::Event);
        spawned.release_empty(slot);
    }
    spawned.hot_mut(slot).set_snapshot_known(false);
}

/// A full body into `arena`: count, then each component's id gap and encoding.
fn write_full_body(
    arena: &mut Vec<u8>,
    parts: &mut Vec<(u16, u32)>,
    state: &StateBuf,
) -> Option<Body> {
    // The exact flag (REPL-25), then the list.
    let mut bits = 1 + varuint_bits(state.len() as u64);
    let mut prev: Option<u16> = None;
    let parts_start = parts.len();
    for (id, b, _) in state.iter() {
        let gap = prev.map_or(id.index(), |p| id.index() - p - 1);
        let own = varuint_bits(u64::from(gap)) + u64::from(b);
        bits += own;
        parts.push((id.index(), u32::try_from(own).unwrap_or(u32::MAX)));
        prev = Some(id.index());
    }
    let parts_span = span(parts_start, parts.len());
    let start = arena.len();
    let len = usize::try_from(bits.div_ceil(8)).ok()?;
    arena.resize(start + len, 0);
    let mut w = BitWriter::new(&mut arena[start..start + len]);
    let mut prev: Option<u16> = None;
    let written = (|| {
        w.write_bool(state.exact)?;
        w.write_varuint(state.len() as u64)?;
        for (id, b, bytes) in state.iter() {
            let gap = prev.map_or(id.index(), |p| id.index() - p - 1);
            w.write_varuint(u64::from(gap))?;
            wire::write_raw(&mut w, bytes, b)?;
            prev = Some(id.index());
        }
        Ok::<(), euc_transport::BitError>(())
    })();
    let used = w.bits_written();
    w.finish();
    if written.is_err() {
        arena.truncate(start);
        parts.truncate(parts_start);
        return None;
    }
    Some(Body {
        start,
        bits: u32::try_from(used).ok()?,
        empty: false,
        parts: parts_span,
    })
}

/// A `(start, len)` span of `parts`.
fn span(start: usize, end: usize) -> (u32, u32) {
    (
        u32::try_from(start).unwrap_or(u32::MAX),
        u32::try_from(end - start).unwrap_or(0),
    )
}

/// One of `base`'s components, its bits and bytes, and `target`'s bits and bytes for it.
type Paired<'a> = (ComponentNetId, u32, &'a [u8], Option<(u32, &'a [u8])>);

/// `target`'s value for each of `base`'s components: both are in id order, so one walk pairs
/// them.
fn paired<'a>(base: &'a StateBuf, target: &'a StateBuf) -> impl Iterator<Item = Paired<'a>> + 'a {
    let mut targets = target.iter().peekable();
    base.iter().map(move |(id, b, bytes)| {
        while targets.peek().is_some_and(|&(t, _, _)| t < id) {
            targets.next();
        }
        let now = targets
            .peek()
            .filter(|&&(t, _, _)| t == id)
            .map(|&(_, bits, now)| (bits, now));
        (id, b, bytes, now)
    })
}

/// A delta body into `arena`: the changed mask over `base`'s components, each change, then the
/// additions. `empty` when nothing differs.
fn write_delta_body(
    arena: &mut Vec<u8>,
    parts: &mut Vec<(u16, u32)>,
    registry: &ReplicationRegistry,
    base: &StateBuf,
    target: &StateBuf,
) -> Option<Body> {
    let parts_start = parts.len();
    // A delta stays in its baseline's codec (REPL-25): the caller sends a full state when the
    // two differ.
    debug_assert_eq!(base.exact, target.exact);
    if base.exact != target.exact {
        return None;
    }
    let exact = target.exact;
    // Both states are in id order, so one walk of the two pairs each of `base`'s components
    // with `target`'s, and counts what `target` adds.
    // An upper bound: the mask, each changed component's delta, the additions.
    let mut bound = base.len() as u64 + 1 + 64;
    let mut additions = 0u64;
    {
        let mut targets = target.iter().peekable();
        for (id, _, _) in base.iter() {
            let c = registry.component(id)?;
            bound += 1 + u64::from(c.max_delta_bits_of(exact));
            while let Some(&(t, b, _)) = targets.peek() {
                if t >= id {
                    break;
                }
                additions += 1;
                bound += 24 + u64::from(b);
                targets.next();
            }
            if targets.peek().is_some_and(|&(t, _, _)| t == id) {
                targets.next();
            }
        }
        for (_, b, _) in targets {
            additions += 1;
            bound += 24 + u64::from(b);
        }
    }
    let start = arena.len();
    let len = usize::try_from(bound.div_ceil(8)).ok()?;
    arena.resize(start + len, 0);
    let mut w = BitWriter::new(&mut arena[start..start + len]);
    let mut empty = additions == 0;
    let written = (|| {
        for (_, b, bytes, now) in paired(base, target) {
            let changed = now != Some((b, bytes));
            empty &= !changed;
            w.write_bool(changed)?;
        }
        for (id, b, bytes, now) in paired(base, target) {
            if now == Some((b, bytes)) {
                continue;
            }
            let before = w.bits_written();
            match now {
                Some((_, now)) => {
                    w.write_bool(true)?;
                    let c = registry
                        .component(id)
                        .ok_or(euc_transport::BitError::OutOfRange)?;
                    (c.delta_encode[c.form(exact)])(bytes, now, &mut w)
                        .map_err(|_| euc_transport::BitError::OutOfRange)?;
                }
                None => w.write_bool(false)?,
            }
            let own = w.bits_written() - before;
            parts.push((id.index(), u32::try_from(own).unwrap_or(u32::MAX)));
        }
        w.write_bool(additions > 0)?;
        if additions > 0 {
            w.write_varuint(additions)?;
            let mut prev: Option<u16> = None;
            for (id, b, bytes) in target.iter() {
                if base.get(id).is_some() {
                    continue;
                }
                let gap = prev.map_or(id.index(), |p| id.index() - p - 1);
                let before = w.bits_written();
                w.write_varuint(u64::from(gap))?;
                wire::write_raw(&mut w, bytes, b)?;
                let own = w.bits_written() - before;
                parts.push((id.index(), u32::try_from(own).unwrap_or(u32::MAX)));
                prev = Some(id.index());
            }
        }
        Ok::<(), euc_transport::BitError>(())
    })();
    let used = w.bits_written();
    let bytes = w.finish();
    if written.is_err() {
        arena.truncate(start);
        parts.truncate(parts_start);
        return None;
    }
    arena.truncate(start + bytes);
    Some(Body {
        start,
        bits: u32::try_from(used).ok()?,
        empty,
        parts: span(parts_start, parts.len()),
    })
}

/// Writes a `SnapshotMsg` of `entries` (sorted by offset descending, then index) into `buf`;
/// returns its length.
fn write_snapshot(
    buf: &mut Vec<u8>,
    arena: &[u8],
    tick: u64,
    slot: &[u8],
    entries: &[Planned],
    limit_bits: u64,
) -> Option<usize> {
    let mut groups = 0u64;
    let mut prev: Option<u64> = None;
    for p in entries {
        if prev != Some(p.offset) {
            groups += 1;
            prev = Some(p.offset);
        }
    }
    write_msg(buf, limit_bits.max(64), |w| {
        w.write_bits(u64::from(KIND_SNAPSHOT), 8)?;
        w.write_bits(tick, 64)?;
        w.write_varuint(slot.len() as u64)?;
        for &b in slot {
            w.write_bits(u64::from(b), 8)?;
        }
        w.write_varuint(groups)?;
        let mut k = 0;
        while k < entries.len() {
            let offset = entries[k].offset;
            let end = entries[k..]
                .iter()
                .position(|p| p.offset != offset)
                .map_or(entries.len(), |n| k + n);
            w.write_varuint(offset)?;
            w.write_varuint((end - k) as u64)?;
            let mut prev: Option<u32> = None;
            for p in &entries[k..end] {
                let index = p.net.index();
                w.write_varuint(u64::from(prev.map_or(index, |q| index - q - 1)))?;
                w.write_bits(u64::from(p.net.generation()), NetEntity::GENERATION_BITS)?;
                w.write_varuint(u64::from(p.body.bits))?;
                let len = (p.body.bits as usize).div_ceil(8);
                wire::write_raw(w, &arena[p.body.start..p.body.start + len], p.body.bits)?;
                prev = Some(index);
            }
            k = end;
        }
        w.write_varuint(0)
    })
}

/// The delta mode (REPL-07): the client's queue, resends and owned entities are judged; this
/// tick's changes join the backlog, held entities sorted by the tick their age counts from, and
/// its head is judged ([`priority::scan_held`]). [`priority::select`] then writes owned
/// entities, due ones oldest first, then the rest by priority until the client's byte budget
/// or `MAX_PACKETS_PER_FLUSH` is reached. What it holds back goes into the backlog with
/// `covered` unchanged, so its priority keeps growing.
fn send_deltas(
    cx: &mut SendCtx<'_>,
    conn: &mut Connection,
    view: &mut ClientState,
    report: &mut SendReport,
    limit_bits: u64,
) {
    let tick = cx.tick;
    view.unsettled_judged.clear();
    // Cached weights carry the epoch's low byte: forget them all before it can repeat.
    let epoch = view.rel.epoch();
    if epoch >> 8 != view.seen_epoch >> 8 {
        view.spawned.clear_weights();
    }
    view.seen_epoch = epoch;
    // The candidates, each once: a mark per slot dedups the sources without a sort.
    let mut nets = std::mem::take(&mut cx.scratch.candidates);
    nets.clear();
    let mut slots = std::mem::take(&mut cx.scratch.slots);
    slots.clear();
    {
        let spawned = &mut view.spawned;
        let mut add = |net: NetEntity| {
            let Some(slot) = spawned.slot(net) else {
                return;
            };
            if spawned.mark(slot) {
                // Judged fresh now: a held copy in the backlog goes stale.
                spawned.hot_mut(slot).set_pending(false);
                nets.push(net);
                slots.push(slot as u32);
            }
        };
        if cx.resync {
            view.backlog.clear();
            for i in 0..spawned.len() {
                let sp = spawned.hot_mut(i);
                sp.set_pending(false);
                let net = sp.net();
                if spawned.mark(i) {
                    nets.push(net);
                    slots.push(i as u32);
                }
            }
        } else {
            for &net in &view.queue {
                add(net);
            }
            for &net in &view.resend {
                add(net);
            }
            for &net in &view.owned {
                add(net);
            }
        }
    }
    // This tick's changes join the backlog by age, unjudged, unless held already or judged
    // fresh above. Each is judged only if the scan reaches it or, boosted, it could make the
    // cut (below).
    let mut arrivals = std::mem::take(&mut cx.scratch.arrivals);
    arrivals.clear();
    cx.scratch.held_changed.clear();
    if !cx.resync {
        for &net in cx.changes {
            let Some(slot) = view.spawned.slot(net) else {
                continue;
            };
            if view.spawned.is_marked(slot) {
                // Judged fresh above.
                continue;
            }
            let sp = view.spawned.hot_mut(slot);
            if !sp.pending() {
                let Some(base) = sp
                    .covered(tick)
                    .map(|c| c.tick)
                    .or_else(|| cx.history.born(net))
                else {
                    continue;
                };
                sp.set_pending(true);
                arrivals.push((base, net));
            }
            cx.scratch.held_changed.push((net, slot as u32));
        }
        if !arrivals.is_empty() {
            priority::sort_by_base(
                &mut arrivals,
                &mut cx.scratch.merged,
                &mut cx.scratch.counts,
            );
            priority::merge_backlog(&mut view.backlog, 0, &arrivals, &mut cx.scratch.merged);
        }
    }
    // The queue is rebuilt from what this send holds back.
    for &net in &view.queue {
        if let Some(sp) = view.spawned.get_mut(net) {
            sp.set_pending(false);
        }
    }
    view.queue.clear();
    // Resent owned entities have state in flight although `covered == acked`.
    let mut resent = std::mem::take(&mut cx.scratch.resent);
    resent.clear();
    resent.append(&mut view.resend);

    // Judge each fresh one: whether it needs a send, and its age, weight and deadline.
    let mut cands = std::mem::take(&mut cx.scratch.ranked);
    cands.clear();
    let mut idle = std::mem::take(&mut cx.scratch.idle);
    idle.clear();
    let mut owned_seen = 0usize;
    for (&net, &slot) in nets.iter().zip(&slots) {
        match judge(cx, view, net, slot as usize) {
            Judged::Candidate(c) => cands.push(c),
            Judged::Idle(c) => idle.push(c),
            Judged::Owned(c) => {
                owned_seen += 1;
                cands.push(c);
            }
            Judged::Wait => enqueue(&mut view.queue, view.spawned.hot_mut(slot as usize), net),
            Judged::Drop => {}
        }
    }
    // An owned entity goes to its owner every tick, unchanged or not (REPL-24), up to the owned
    // cap a tick with the changed ones; unchanged ones take turns in index order from where the
    // last send stopped, and the rest wait for the next tick. When changed ones fill the cap,
    // the next in turn still goes if it missed the last send, so none waits forever.
    idle.sort_unstable_by_key(|c| c.net.index());
    let start = view
        .owned_turn
        .map_or(0, |t| idle.partition_point(|c| c.net.index() <= t));
    let mut room = OWNED_RESEND_CAP.saturating_sub(owned_seen).min(idle.len());
    if room == 0
        && idle
            .get(start % idle.len().max(1))
            .is_some_and(|c| c.age > 1)
    {
        room = 1;
    }
    for k in 0..idle.len() {
        let c = idle[(start + k) % idle.len()];
        if k < room {
            view.owned_turn = Some(c.net.index());
            cands.push(c);
        } else {
            report.owned_resends_deferred += 1;
        }
    }
    idle.clear();

    // The backlog: entities the budget held back, oldest first. Only its head is judged: every
    // due entry, then entries until no later one can outrank the `k`-th best candidate, since
    // a later entry is no older and its weight is at most the client's largest.
    let k = view.last_written + view.last_written / 4 + 16;
    if !view.rel.left.is_empty() {
        // Entities that left relevance leave the backlog now (REPL-07 review, R5).
        let ClientState {
            backlog,
            rel,
            spawned,
            ..
        } = &mut *view;
        backlog.retain(|&(_, net)| {
            let keep = rel.left.binary_search(&net).is_err();
            if !keep && let Some(sp) = spawned.get_mut(net) {
                sp.set_pending(false);
            }
            keep
        });
    }
    // The most an unchanged held entry can rank per tick of age: the largest weight. Changed
    // held entries, boosted, are seen to after the scan.
    let bound =
        priority::WEIGHTS[usize::from(priority::combine(view.rel.max_weight(), cx.comp_max))];
    let min_due = u64::from(cx.min_due);
    let mut best = std::mem::take(&mut cx.scratch.best);
    best.reset(k, cx.boost);
    for c in &cands {
        best.see(c);
    }
    let held = std::mem::take(&mut view.backlog);
    let scanned = priority::scan_held(&held, tick, min_due, bound, &mut best, &mut cands, |net| {
        let slot = view.spawned.slot(net)?;
        let sp = view.spawned.hot_mut(slot);
        if !sp.pending() {
            // A stale copy: judged fresh since it was held, or held again further on.
            return None;
        }
        sp.set_pending(false);
        match judge(cx, view, net, slot) {
            Judged::Candidate(c) | Judged::Owned(c) | Judged::Idle(c) => Some(c),
            Judged::Wait => {
                enqueue(&mut view.queue, view.spawned.hot_mut(slot), net);
                None
            }
            Judged::Drop => None,
        }
    });
    view.backlog = held;
    // Changed held entries the scan did not reach: judged if, boosted, they could beat the
    // `k`-th best. Their held copies go stale.
    let boosted = bound
        .saturating_mul(cx.boost.max(priority::BOOST_DEN))
        .div_ceil(priority::BOOST_DEN);
    let cut = best.cut().unwrap_or(0);
    for &(net, slot) in &cx.scratch.held_changed {
        let slot = slot as usize;
        let sp = view.spawned.hot_mut(slot);
        if !sp.pending() {
            continue;
        }
        let since = sp
            .covered(tick)
            .map(|c| c.tick)
            .or_else(|| cx.history.born(net));
        let age = tick
            .saturating_sub(since.unwrap_or(0))
            .min(priority::MAX_AGE);
        if age < min_due && boosted.saturating_mul(age) <= cut {
            continue;
        }
        sp.set_pending(false);
        match judge(cx, view, net, slot) {
            Judged::Candidate(c) | Judged::Owned(c) | Judged::Idle(c) => cands.push(c),
            Judged::Wait => enqueue(&mut view.queue, view.spawned.hot_mut(slot), net),
            Judged::Drop => {}
        }
    }
    cx.scratch.best = best;
    for &slot in &slots {
        view.spawned.unmark(slot as usize);
    }
    view.unsettled_judged.sort_unstable();
    report.unsettled_candidates += view.unsettled_judged.len() as u32;
    let max_age = cands.iter().map(|c| c.age).max().unwrap_or(0);
    report.candidates += u32::try_from(cands.len()).unwrap_or(u32::MAX);
    report.max_age_ticks = report
        .max_age_ticks
        .max(u32::try_from(max_age).unwrap_or(u32::MAX));

    // Select and plan. The first message carries the owner slot. About as many as the last
    // send wrote are ordered up front; more if the budget allows.
    let budget_bits = view.budget.available_bits(cx.tick_rate);
    let mut plan = std::mem::take(&mut cx.scratch.plan);
    plan.clear();
    let mut sent = 0usize;
    let mut stopped = false;
    let mut plan_total = SNAPSHOT_FIXED_BITS + slot_bits(view);
    cx.scratch.offsets.clear();
    // The body encoded for the candidate being asked about, kept for its `take`.
    let mut asked: Option<Planned> = None;
    let selected = priority::select(&mut cands, cx.boost, k, budget_bits, |c, take| {
        let net = c.net;
        let slot = c.slot as usize;
        if let Some(bits) = take {
            let planned = asked.take().filter(|p| p.net == net)?;
            let extra = |offsets: &[u64]| {
                wire::snapshot_entity_bits(u64::from(planned.body.bits))
                    + if offsets.contains(&planned.offset) {
                        0
                    } else {
                        wire::group_bits(planned.offset)
                    }
            };
            if !plan.is_empty() && plan_total + extra(&cx.scratch.offsets) > limit_bits {
                match flush_plan(cx, conn, view, report, &mut plan, limit_bits) {
                    Some(_) => sent += 1,
                    None => stopped = true,
                }
                plan_total = SNAPSHOT_FIXED_BITS;
                cx.scratch.offsets.clear();
                if stopped || sent >= MAX_PACKETS_PER_FLUSH {
                    stopped = true;
                    enqueue(&mut view.queue, view.spawned.hot_mut(slot), net);
                    return Some(bits);
                }
            }
            plan_total += extra(&cx.scratch.offsets);
            let offsets = &mut cx.scratch.offsets;
            if !offsets.contains(&planned.offset) {
                let at = offsets
                    .iter()
                    .position(|&o| o < planned.offset)
                    .unwrap_or(offsets.len());
                offsets.insert(at, planned.offset);
            }
            plan.push(planned);
            return Some(bits);
        }
        // Asked for its size.
        if stopped || sent >= MAX_PACKETS_PER_FLUSH {
            enqueue(&mut view.queue, view.spawned.hot_mut(slot), net);
            return None;
        }
        let rec = cx.table.get(&net)?;
        let facts = facts_of(rec.owner, rec.team, cx.id, cx.team);
        let sp = *view.spawned.hot_mut(slot);
        let base = sp
            .acked(tick)
            .filter(|a| a.facts == facts && a.tick + cx.ring > tick && a.tick < tick)
            // A delta stays in its baseline's codec (REPL-25): the owner's state at both ticks
            // is exact, or neither is, else it goes full.
            .filter(|a| {
                facts & OWNS == 0 || {
                    let owner = OwnerHistory {
                        exact: cx.exact,
                        ids: cx.exact_ids,
                    };
                    owner.exact_at(cx.history, net, a.tick) == owner.exact_at(cx.history, net, tick)
                }
            });
        let Some(body) = encode_entity(cx, net, base.map(|b| b.tick), facts, report) else {
            report.encode_errors += 1;
            return None;
        };
        let mut unsettled = view.unsettled_judged.binary_search(&net).is_ok();
        if body.empty {
            // Nothing the client lacks. With nothing newer than `acked` in flight it is
            // covered as it is. Otherwise it goes, so the client ends on this tick's state:
            // never covered without a send while a state newer than `acked` may be in flight
            // (REPL-32). `covered == acked` alone does not say so: an owner's sends leave it
            // that way, and so does a loss, which is transport's guess.
            let sp = view.spawned.hot_mut(slot);
            if facts & OWNS == 0 && sp.covered_is_acked() {
                if !sp.unsettled() {
                    sp.set_covered(Some(Base { tick, facts }));
                    return None;
                }
                // The send after an owned send went before REPL-32 too.
                unsettled |= !resent.contains(&net);
            }
        }
        let offset = base.map_or(0, |b| tick - b.tick);
        let group = if cx.scratch.offsets.contains(&offset) {
            0
        } else {
            wire::group_bits(offset)
        };
        asked = Some(Planned {
            offset,
            net,
            body,
            full: base.is_none(),
            facts,
            unsettled,
        });
        Some(wire::snapshot_entity_bits(u64::from(body.bits)) + group)
    });
    // Held back by the budget: into the backlog by age, `covered` unchanged.
    arrivals.clear();
    for c in &cands[selected.held_from..] {
        let sp = view.spawned.hot_mut(c.slot as usize);
        if !sp.pending() {
            sp.set_pending(true);
            arrivals.push((tick - c.age, c.net));
        }
    }
    // The scanned head goes; what the budget held joins the rest.
    priority::sort_by_base(
        &mut arrivals,
        &mut cx.scratch.merged,
        &mut cx.scratch.counts,
    );
    priority::merge_backlog(
        &mut view.backlog,
        scanned,
        &arrivals,
        &mut cx.scratch.merged,
    );
    cx.scratch.arrivals = arrivals;
    report.budget_deferred += u32::try_from(selected.deferred).unwrap_or(u32::MAX);
    report.deadline_misses += u32::try_from(selected.deadline_misses).unwrap_or(u32::MAX);
    report.owned_in_debt += u32::try_from(selected.owned_in_debt).unwrap_or(u32::MAX);
    if selected.deferred > 0 {
        view.saturated += 1;
    }
    view.sent_entities += selected.written as u64;
    view.last_written = selected.written;
    if !plan.is_empty() && !stopped && sent < MAX_PACKETS_PER_FLUSH {
        flush_plan(cx, conn, view, report, &mut plan, limit_bits);
    } else {
        for p in plan.drain(..) {
            if let Some(sp) = view.spawned.get_mut(p.net) {
                enqueue(&mut view.queue, sp, p.net);
            }
        }
    }
    // A resent entity that did not go again this tick still has state in flight past `acked`:
    // `covered` becomes unknown, so the next send goes against `acked` even when it is empty.
    for &net in &resent {
        let Some(sp) = view.spawned.get_mut(net) else {
            continue;
        };
        if view.resend.contains(&net) {
            continue;
        }
        let facts = cx.facts(net);
        let mut latest = cx.history.changed_tick(net).unwrap_or(0);
        if facts & OWNS != 0 {
            latest = latest.max(cx.exact.changed_tick(net).unwrap_or(0));
        }
        let behind = sp
            .acked(tick)
            .is_none_or(|a| latest > a.tick || a.facts != facts);
        if sp.covered_is_acked() && behind {
            sp.set_covered(None);
        }
    }
    cx.scratch.plan = plan;
    cx.scratch.candidates = nets;
    cx.scratch.slots = slots;
    cx.scratch.ranked = cands;
    cx.scratch.idle = idle;
    cx.scratch.resent = resent;
}

/// What [`judge`] made of one entity.
enum Judged {
    /// Not a candidate: not held, not relevant, oversize, or nothing to send.
    Drop,
    /// Sent under its `max_hz` ago: it waits in the queue.
    Wait,
    /// An owned entity with nothing new: subject to the owned cap.
    Idle(Candidate),
    /// An owned entity with something new.
    Owned(Candidate),
    Candidate(Candidate),
}

/// Whether `net` needs a send to the client of `view`, and how it ranks (REPL-07).
fn judge(cx: &SendCtx<'_>, view: &mut ClientState, net: NetEntity, slot: usize) -> Judged {
    let tick = cx.tick;
    // Nothing about an entity the client is not relevant to, even while its `Despawn` waits;
    // dropped, not skipped (REPL-07 review, R5). The weight is cached in the slot until the
    // relevancy pass changes something (REPL-07 review, appendix, option A); 0 is not relevant.
    let stamp = view.rel.epoch() as u8;
    let rel_weight = match view.spawned.cached_weight(slot, stamp) {
        Some(w) => w,
        None => {
            let w = view.rel.weight(net).map_or(0, |w| w.max(1));
            view.spawned.cache_weight(slot, stamp, w);
            w
        }
    };
    if rel_weight == 0 {
        return Judged::Drop;
    }
    let Some(rec) = cx.table.get(&net) else {
        return Judged::Drop;
    };
    let sp = *view.spawned.hot_mut(slot);
    if sp.oversize() {
        return Judged::Drop;
    }
    let info = cx
        .ent_prio
        .get(net.index() as usize)
        .copied()
        .filter(|e| e.net == Some(net));
    let (born, latest) = match info {
        Some(e) => (e.born, e.changed),
        None => {
            let Some(born) = cx.history.born(net) else {
                return Judged::Drop;
            };
            (born, cx.history.changed_tick(net).unwrap_or(0))
        }
    };
    debug_assert_eq!(cx.history.born(net), Some(born), "{net:?}'s birth");
    debug_assert_eq!(
        cx.history.changed_tick(net).unwrap_or(0),
        latest,
        "{net:?}'s change"
    );
    let facts = facts_of(rec.owner, rec.team, cx.id, cx.team);
    // The owner also needs a change only its exact encodings show (REPL-25).
    let latest = if facts & OWNS != 0 {
        latest.max(cx.exact.changed_tick(net).unwrap_or(0))
    } else {
        latest
    };
    let covered = sp.covered(tick);
    let mut needs = match covered {
        None => true,
        Some(c) => latest > c.tick || c.facts != facts,
    };
    let owned = facts & OWNS != 0;
    // The invariant (REPL-32): never covered without a send while a state newer than `acked`
    // may be in flight. An unsettled entity is a candidate until a send to a non-owner goes;
    // not while its `Spawn` is undelivered, when no send can settle it (REPL-33, A2).
    if !owned && !needs && sp.unsettled() && !is_undelivered(view, net) {
        view.unsettled_judged.push(net);
        needs = true;
    }
    if !owned && !needs {
        return Judged::Drop;
    }
    let age = tick.saturating_sub(covered.map_or(born, |c| c.tick));
    let (due, class_gap) = cx
        .class_times
        .get(usize::from(rec.class.index()))
        .copied()
        .unwrap_or((u32::MAX, 0));
    let EntInfo {
        q: comp_q,
        gap: comp_gap,
        ..
    } = info.unwrap_or(EntInfo::NONE);
    // Sent under its `max_hz` ago: not this send.
    if !owned && covered.is_some() && age < u64::from(class_gap.max(comp_gap)) {
        return Judged::Wait;
    }
    let c = Candidate {
        net,
        age,
        weight: priority::combine(rel_weight, comp_q),
        owned,
        changed_now: latest == tick,
        due_after: u64::from(due),
        rank: 0,
        slot: slot as u32,
    };
    match (owned, needs) {
        (true, false) => Judged::Idle(c),
        (true, true) => Judged::Owned(c),
        _ => Judged::Candidate(c),
    }
}

/// REPL-47: on a sampled tick, the digest of a sent `SnapshotMsg`'s `entries` (in wire order),
/// over each entity's whole state at the tick as this connection is sent it: from the history
/// with the connection's filter, or, for the oracle's full states, from the source.
#[cfg(feature = "tools")]
fn sample_digest(cx: &mut SendCtx<'_>, entries: &[Planned], from_source: bool) {
    if !cx.digest.is_some_and(|d| d.due(cx.tick)) {
        return;
    }
    let mut hash = crate::digest::Fnv::default();
    let mut state = std::mem::take(&mut cx.scratch.digest_state);
    let owner = OwnerHistory {
        exact: cx.exact,
        ids: cx.exact_ids,
    };
    for p in entries {
        if from_source {
            state.clear();
            let meta = cx.meta;
            let facts = p.facts;
            let st = &mut state;
            cx.source.each(p.net, |c, bits, bytes| {
                let (stream, condition) = meta[usize::from(c.index())];
                if stream == StreamKind::Snapshot && passes(condition, facts) {
                    st.push(c, bits, bytes);
                }
            });
        } else {
            filtered(
                cx.history, owner, p.net, cx.tick, p.facts, cx.meta, &mut state,
            );
        }
        hash.entity(p.net, state.exact, state.len(), state.iter());
    }
    cx.scratch.digest_state = state;
    cx.scratch.digests.push(crate::digest::SnapshotDigest {
        tick: cx.tick,
        piece: entries
            .first()
            .map_or(u64::MAX, |p| u64::from(p.net.to_bits())),
        connection: cx.id,
        digest: hash.finish(),
        entities: entries.len() as u32,
    });
}

/// Puts `plan` in wire order: groups by offset, largest first, and by index within a group.
fn order_plan(plan: &mut [Planned]) {
    plan.sort_unstable_by_key(|p| (std::cmp::Reverse(p.offset), p.net.index()));
}

/// Sends the planned entities as one `SnapshotMsg`; `None` (and every entity queued) when
/// transport would not take it.
fn flush_plan(
    cx: &mut SendCtx<'_>,
    conn: &mut Connection,
    view: &mut ClientState,
    report: &mut SendReport,
    plan: &mut Vec<Planned>,
    limit_bits: u64,
) -> Option<MessageId> {
    order_plan(plan);
    debug_assert!(plan.windows(2).all(|w| {
        w[0].offset > w[1].offset
            || (w[0].offset == w[1].offset && w[0].net.index() < w[1].net.index())
    }));
    let tick = cx.tick;
    let slot: &[u8] = if view.slot_set { &view.slot } else { &[] };
    let len = write_snapshot(
        &mut cx.scratch.msg,
        &cx.scratch.arena,
        tick,
        slot,
        plan,
        limit_bits,
    );
    let put = match len {
        Some(len) => put(conn, cx.channels.snapshot, &cx.scratch.msg[..len], report),
        None => {
            report.encode_errors += 1;
            Put::Failed
        }
    };
    let result = match put {
        Put::Sent(id) => {
            #[cfg(feature = "tools")]
            sample_digest(cx, plan, false);
            if view.slot_set {
                note_slot(view, id, tick);
            }
            view.slot_set = false;
            let start = view.member_base + view.members.len() as u64;
            for p in plan.iter() {
                report.unsettled_records += u32::from(p.unsettled);
                // Decided at send (REPL-33, A3): sent before the client was given the `Spawn`,
                // it may have been dropped there, whenever its ack comes back.
                let undelivered = is_undelivered(view, p.net);
                if p.full {
                    report.full_states += 1;
                } else {
                    report.deltas += 1;
                }
                let class = cx.table.get(&p.net).map(|r| r.class);
                view.bandwidth.add(p.net, class, p.body, &cx.scratch.parts);
                view.members.push_back(Member {
                    net: p.net,
                    full: p.full,
                    facts: p.facts,
                    dropped: undelivered,
                });
                if let Some(slot) = view.spawned.slot(p.net) {
                    let sp = view.spawned.hot_mut(slot);
                    sp.set_covered(Some(Base {
                        tick,
                        facts: p.facts,
                    }));
                    sp.set_unsettled(p.facts & OWNS != 0 || undelivered);
                    // An owned entity resends every tick until acked, up to the cap.
                    if p.facts & OWNS != 0 {
                        if view.resend.len() < OWNED_RESEND_CAP {
                            sp.cover_acked();
                            view.resend.push(p.net);
                        } else {
                            report.owned_resends_deferred += 1;
                        }
                    }
                    accepted_in_snapshot(&mut view.spawned, slot, cx.meta);
                }
            }
            view.flights.push_back(Flight {
                id,
                tick,
                start,
                len: plan.len() as u32,
                done: false,
            });
            Some(id)
        }
        _ => {
            for p in plan.iter() {
                if let Some(sp) = view.spawned.get_mut(p.net) {
                    enqueue(&mut view.queue, sp, p.net);
                }
            }
            None
        }
    };
    plan.clear();
    result
}

/// The entity's body for `facts` against `base` (or full), from the serialise-once cache when
/// another client already needed it this tick.
fn encode_entity(
    cx: &mut SendCtx<'_>,
    net: NetEntity,
    base: Option<u64>,
    facts: Facts,
    report: &mut SendReport,
) -> Option<Body> {
    let mut slot = cx
        .scratch
        .change_pos
        .get(net.index() as usize)
        .filter(|c| c.tick == cx.tick && c.net == net.to_bits())
        .map(|c| c.pos as usize);
    if slot.is_none()
        && let Some(c) = cx.scratch.change_pos.get_mut(net.index() as usize)
    {
        let pos = cx.scratch.heads.len();
        cx.scratch.heads.push(NO_ENTRY);
        *c = ChangePos {
            tick: cx.tick,
            net: net.to_bits(),
            pos: pos as u32,
        };
        slot = Some(pos);
    }
    if let Some(slot) = slot {
        let mut e = cx.scratch.heads[slot];
        while e != NO_ENTRY {
            let entry = cx.scratch.cache[e as usize];
            if entry.base == base && entry.facts == facts {
                report.cache_hits += 1;
                return Some(entry.body);
            }
            e = entry.next;
        }
    }
    let tick = cx.tick;
    let meta = cx.meta;
    let owner = OwnerHistory {
        exact: cx.exact,
        ids: cx.exact_ids,
    };
    filtered(
        cx.history,
        owner,
        net,
        tick,
        facts,
        meta,
        &mut cx.scratch.target,
    );
    let body = match base {
        None => write_full_body(
            &mut cx.scratch.arena,
            &mut cx.scratch.parts,
            &cx.scratch.target,
        )?,
        Some(b) => {
            filtered(cx.history, owner, net, b, facts, meta, &mut cx.scratch.base);
            write_delta_body(
                &mut cx.scratch.arena,
                &mut cx.scratch.parts,
                cx.registry,
                &cx.scratch.base,
                &cx.scratch.target,
            )?
        }
    };
    if let Some(slot) = slot {
        let next = cx.scratch.heads[slot];
        cx.scratch.heads[slot] = u32::try_from(cx.scratch.cache.len()).unwrap_or(NO_ENTRY);
        cx.scratch.cache.push(Cached {
            base,
            facts,
            body,
            next,
        });
    }
    Some(body)
}

/// The owner's exact history and which components it holds (REPL-25).
#[derive(Clone, Copy)]
struct OwnerHistory<'a> {
    exact: &'a StateHistory,
    ids: &'a [bool],
}

impl OwnerHistory<'_> {
    fn holds(&self, id: ComponentNetId) -> bool {
        self.ids
            .get(usize::from(id.index()))
            .copied()
            .unwrap_or(false)
    }

    /// Whether the owner's state of `net` at `tick` is exact: the exact history holds every
    /// `owner_exact` component the shared history does (it always should; a gap sends the
    /// quantised state, which the client reads by its flag).
    fn exact_at(&self, history: &StateHistory, net: NetEntity, tick: u64) -> bool {
        let mut exact = self.exact.components_at(net, tick).peekable();
        let mut any = false;
        for (id, _, _) in history.components_at(net, tick) {
            if !self.holds(id) {
                continue;
            }
            while exact.peek().is_some_and(|&(x, _, _)| x < id) {
                exact.next();
            }
            if exact.peek().is_none_or(|&(x, _, _)| x != id) {
                return false;
            }
            any = true;
        }
        any
    }
}

/// The entity's snapshot-stream state at `tick`, filtered by `facts`, into `out`. For the
/// entity's owner its `owner_exact` components come from the exact history (REPL-25).
fn filtered(
    history: &StateHistory,
    owner: OwnerHistory<'_>,
    net: NetEntity,
    tick: u64,
    facts: Facts,
    meta: &[(StreamKind, ReplicationCondition)],
    out: &mut StateBuf,
) {
    out.clear();
    out.exact = facts & OWNS != 0 && owner.exact_at(history, net, tick);
    let mut exact = owner.exact.components_at(net, tick).peekable();
    for (id, bits, bytes) in history.components_at(net, tick) {
        if !passes(meta[usize::from(id.index())].1, facts) {
            continue;
        }
        if out.exact && owner.holds(id) {
            while exact.peek().is_some_and(|&(x, _, _)| x < id) {
                exact.next();
            }
            if let Some(&(x, bits, bytes)) = exact.peek()
                && x == id
            {
                out.push(id, bits, bytes);
                continue;
            }
        }
        out.push(id, bits, bytes);
    }
}

/// One encoded server state for every replicated entity at a tick (the snapshot stream,
/// unfiltered): a view into the state history. REPL-09 records in the live wire format and did
/// not need `decode_into`; REPL-10 adds it, and any view of other ticks, if join in progress
/// needs one.
#[derive(Clone, Copy)]
pub struct Snapshot<'a> {
    history: &'a StateHistory,
    table: &'a Table<Record>,
    tick: u64,
}

impl std::fmt::Debug for Snapshot<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("tick", &self.tick)
            .field("entities", &self.table.len())
            .finish()
    }
}

impl<'a> Snapshot<'a> {
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// In index order.
    pub fn entities(&self) -> impl Iterator<Item = NetEntity> + 'a {
        let history = self.history;
        let tick = self.tick;
        self.table
            .keys()
            .copied()
            .filter(move |n| history.born(*n).is_some_and(|b| b <= tick))
    }

    /// The entity's snapshot-stream components, in id order.
    pub fn components(&self, net: NetEntity) -> impl Iterator<Item = EncodedComponent<'a>> + 'a {
        self.history
            .components_at(net, self.tick)
            .map(|(id, bits, bytes)| EncodedComponent { id, bits, bytes })
    }
}

/// One component's encoding: `bits` bits of `bytes`, zero-padded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodedComponent<'a> {
    pub id: ComponentNetId,
    pub bits: u32,
    pub bytes: &'a [u8],
}

/// The [`crate::TOP_ENTITIES`] entities with the most bits, as bytes by `per_send`.
#[cfg(feature = "tools")]
fn top_entities(
    bits: &[(NetEntity, u64)],
    per_send: impl Fn(f64) -> f64,
) -> Vec<crate::EntityBytes> {
    let mut out: Vec<(NetEntity, u64)> = bits.iter().copied().filter(|(_, b)| *b > 0).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(crate::TOP_ENTITIES);
    out.into_iter()
        .map(|(net, b)| crate::EntityBytes {
            net,
            bytes: per_send(b as f64 / 8.0).round() as u32,
        })
        .collect()
}

/// `bits` by index as named byte counts a second, by `per_send` (bits over the sends), largest
/// first, then by name; zero entries and unnamed indices left out (REPL-11).
fn named(
    bits: &[u64],
    name: impl Fn(usize) -> Option<String>,
    per_send: impl Fn(f64) -> f64,
) -> Vec<ByteCount> {
    let mut out: Vec<ByteCount> = bits
        .iter()
        .enumerate()
        .filter(|(_, b)| **b > 0)
        .filter_map(|(i, b)| {
            Some(ByteCount {
                name: name(i)?,
                bytes: per_send(*b as f64 / 8.0).round() as u32,
            })
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    out
}

/// REPL-39: times the parts of a delta gather into `faults::take_gather_ns` under `test-faults`;
/// without it, nothing.
struct GatherClock {
    #[cfg(feature = "test-faults")]
    at: std::time::Instant,
}

impl GatherClock {
    fn start() -> Self {
        GatherClock {
            // A measurement for the bench under `test-faults`, never read by the simulation.
            #[cfg(feature = "test-faults")]
            #[allow(clippy::disallowed_methods)]
            at: std::time::Instant::now(),
        }
    }

    #[cfg_attr(not(feature = "test-faults"), allow(clippy::unused_self))]
    fn lap(&mut self, _part: usize) {
        #[cfg(feature = "test-faults")]
        {
            #[allow(clippy::disallowed_methods)]
            let now = std::time::Instant::now();
            crate::faults::add_gather_ns(_part, (now - self.at).as_nanos() as u64);
            self.at = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_decide_each_condition() {
        let me = ConnectionId(1);
        let (red, blue) = (Some(NetTeam(1)), Some(NetTeam(2)));
        for owner in [None, Some(me), Some(ConnectionId(2))] {
            for team in [None, red, blue] {
                for mine in [None, red] {
                    let facts = facts_of(owner, team, me, mine);
                    let owns = owner == Some(me);
                    let same = team.is_some() && team == mine;
                    assert!(passes(ReplicationCondition::All, facts));
                    assert_eq!(passes(ReplicationCondition::OwnerOnly, facts), owns);
                    assert_eq!(passes(ReplicationCondition::SkipOwner, facts), !owns);
                    assert_eq!(passes(ReplicationCondition::TeamOnly, facts), same);
                }
            }
        }
    }
}
