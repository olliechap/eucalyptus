//! The client core: the handshake, applying the server's messages (REPL-03), the snapshot
//! history deltas decode against (REPL-04), ownership and the owner slot (REPL-08), and the
//! netcode sinks (REPL-22), and RPCs (REPL-05). The history is per-tick arenas (REPL-23,
//! [`history`]).

mod history;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{ComponentId, Entity, World};
use euc_transport::{BitReader, ConnectionId, DisconnectReason, Endpoint, TransportEvents};

use crate::agreed::{self, AgreedSettings, SettingMismatch};
use crate::relevancy::RelevancyRequests;
use crate::rpc::Buckets;
use crate::sink::{Record, ReplicationSink, SinkId, SinkRemoval, SinkValue, Sinks};
use crate::state::{
    ApplyReport, NetDespawned, NetEntityMap, NetOwnership, NetRemoved, NetSpawned, ReplicatedState,
};
use crate::wire::{
    self, check_padding, protocol, read_component_count, read_component_id, read_net_entity, Hello,
    DYNAMIC_INDEX_LIMIT, KIND_DESPAWN, KIND_EVENT_STATE, KIND_HELLO, KIND_OWNERSHIP, KIND_RPC,
    KIND_SPAWN, KIND_SPAWN_BATCH, MAX_NACK, RING_TICKS, RPC_ABOUT_BITS, RPC_HEADER_BITS,
    WIRE_VERSION,
};
use crate::{
    ComponentNetId, NetClass, NetEntity, NetId, NetReplicate, Owner, RegisteredComponent,
    ReplicationChannels, ReplicationError, ReplicationRegistry, Rpc, RpcDirection, StreamKind,
    MAX_QUEUED_RPCS, MAX_RPC_BYTES,
};

/// Entities without a proxy whose snapshot state the client buffers until their `Spawn`.
const MAX_BUFFERED: usize = 1024;

use history::{Comp, Copied, Decoded, History, StateRef};

/// What a client knows about owning one proxy (REPL-08).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OwnershipState {
    /// Whether the proxy carries the client's `Owner` now.
    pub owned: bool,
    /// A change the server announced, `(owned, at_tick)`, applied at the first server tick heard
    /// at or after `at_tick`.
    pub pending: Option<(bool, u64)>,
}

/// One proxy's ownership record: the state, and the tick of the newest `Ownership` applied.
#[derive(Clone, Copy, Debug, Default)]
struct Ownership {
    state: OwnershipState,
    tick: u64,
}

/// The kernel's tick rates; a server `Hello` outside them is refused.
const TICK_RATES: std::ops::RangeInclusive<u16> = 10..=240;

/// The client core. Tests and MCP-10 drive it directly; [`crate::ReplicationPlugin`] drives it
/// from the kernel's `NetReceive` phase.
///
/// Proxies belong to replication: client code must not despawn them. One that it does despawn
/// is unmapped and reported with [`NetDespawned`], and the server's later messages for it are
/// ignored.
pub struct ReplicationClient {
    registry: Arc<ReplicationRegistry>,
    channels: ReplicationChannels,
    /// Per component, by net id.
    streams: Vec<StreamKind>,
    map: NetEntityMap,
    /// Proxies client code despawned, until the server's `Despawn` for them.
    gone: BTreeSet<NetEntity>,
    connection: Option<ConnectionId>,
    /// REPL-47: when to digest a decoded snapshot, and the digests.
    #[cfg(feature = "tools")]
    digest_sampler: Option<crate::digest::DigestSampler>,
    #[cfg(feature = "tools")]
    digests: Option<crate::digest::DigestRing>,
    hello_sent: bool,
    hello_ok: bool,
    mismatch: Option<SettingMismatch>,
    server_tick: Option<u64>,
    /// The newest tick heard on `events`, which is ordered: an entity's `Spawn` comes before
    /// any `events` message newer than it.
    events_tick: Option<u64>,
    server_tick_rate: Option<u16>,
    /// The server `Hello`'s `ring_ticks`.
    ring_ticks: u16,
    /// Per entity, mapped or not, the snapshot states received, by tick.
    history: History,
    /// The `SnapshotMsg` being decoded, and a held state a `Spawn` applies.
    decoded: Decoded,
    copied: Copied,
    /// The entities without a proxy that `history` holds, by the tick of their newest state:
    /// the buffer is evicted from the front, so pruning costs what it removes.
    buffered: BTreeSet<(u64, NetEntity)>,
    /// The newest `SnapshotMsg` tick received.
    newest: Option<u64>,
    /// Per entity, the tick its last `SnapshotNack` went at.
    nacked: BTreeMap<NetEntity, u64>,
    scratch: Vec<u8>,
    // Ownership and the owner slot (REPL-08).
    /// Proxies this client owns or will own, or is told it will stop owning.
    ownership: BTreeMap<NetEntity, Ownership>,
    /// Pending changes by `at_tick`; stale entries are skipped.
    owner_due: BTreeSet<(u64, NetEntity)>,
    owner_component: Option<ComponentId>,
    owner_last: Option<u64>,
    owner_seen: Vec<Entity>,
    /// Entities `request_full_state` named, for the next `SnapshotNack`.
    requests: Vec<NetEntity>,
    /// The newest owner slot received, its tick, and the newest tick handed over.
    slot: Vec<u8>,
    slot_tick: Option<u64>,
    slot_handed: Option<u64>,
    slot_in: Vec<u8>,
    // Netcode sinks (REPL-22).
    sinks: Sinks,
    /// Replay keyframe sinks, `(id, name, sink)` in ascending id order (REPL-41).
    keyframe_sinks: Vec<(u64, String, crate::KeyframeSink)>,
    /// One code pin per keyframe sink, so a plugin host refuses to unmap the library a sink's
    /// code lives in while this client holds it (SCRIPT-31).
    keyframe_pins: Vec<euc_kernel::code_pin::CodePin>,
    /// A value read from an `events` message, re-encoded for a sink's record.
    value_buf: Vec<u8>,
    // RPCs (REPL-05).
    /// The client's tick and tick rate, which the rate limiter refills by: set by
    /// [`Self::set_tick`], or else one tick per `receive` at the server's rate.
    tick: Option<(u64, u16)>,
    receives: u64,
    /// Whether an RPC was sent before any `set_tick`, and warned about.
    warned_tick: bool,
    /// Whether a relevancy policy added on this client was warned about.
    warned_policy: bool,
    /// `ToServer` RPCs for the next `send`, encoded, with their reliability.
    rpc_out: Vec<(bool, Vec<u8>)>,
    buckets: Buckets,
    /// RPC ids whose inbox has arrivals, to empty next.
    rpc_filled: Vec<u16>,
    /// Whether `receive` leaves the inboxes for [`Self::clear_rpc_inboxes`] (the plugin).
    rpc_hold: bool,
    // The join (REPL-10).
    join: JoinProgress,
    // Change events (REPL-23).
    /// Per component, by net id, whether [`Self::notify`] turned its events on.
    notified: Vec<bool>,
    /// The current message's change events, sent once it has applied.
    notices: Vec<Notice>,
    /// Entities whose buffered states [`Self::prune`] dropped, with the newest one's tick: a
    /// `Spawn` older than it asks for full state (REPL-33's N5).
    pruned: BTreeMap<NetEntity, u64>,
}

/// One change event, held until its message has applied.
#[derive(Clone, Copy, Debug)]
struct Notice {
    id: ComponentNetId,
    entity: Entity,
    net: NetEntity,
    tick: u64,
    removed: bool,
}

/// The most a `SpawnBatch`'s `seq` may run ahead of the lowest one not yet received. A server
/// keeps at most 32 KB of batches unacked, under two thousand of them; past this a batch is
/// refused, so the set of batches received out of order stays small.
const MAX_BATCH_LEAD: u32 = 1 << 16;

/// Which of the join's `SpawnBatch`es have arrived. `blob` is unordered, so the batch that
/// says `remaining` 0 can come before an earlier one: the join is over when every `seq` up to
/// that batch's has arrived. After it, a mass enter's catch-up round (REPL-31) goes on from
/// the next `seq` with a `remaining` of its own: the server starts one only once every batch
/// of the last round is acked, so no batch of a new round arrives before the last round is
/// over.
#[derive(Debug, Default)]
struct JoinProgress {
    /// The lowest `seq` not received.
    next: u32,
    /// The ones received above it.
    ahead: BTreeSet<u32>,
    /// The `seq` of the batch that said `remaining` 0.
    last: Option<u32>,
    /// The newest batch received, and its `remaining`.
    newest: Option<(u32, u32)>,
    done: bool,
    /// The join's first round is over: [`ReplicationClient::catching_up`] is `None` from then.
    joined: bool,
    /// Rounds after the join (REPL-31).
    rounds: u32,
}

impl JoinProgress {
    /// Whether a batch of `seq` and `remaining` can follow what has arrived.
    fn check(&self, seq: u32, remaining: u32) -> Result<(), ReplicationError> {
        if self.done {
            // A new round starts where the last ended (REPL-31).
            return self.next_round().check(seq, remaining);
        }
        // `take` counts `next` up past every batch received, so the last `u32` would overflow
        // it: a debug build would panic and a release build would wrap and forget duplicates.
        if seq == u32::MAX {
            return Err(protocol("a `SpawnBatch` sequence number past the last"));
        }
        if seq < self.next || self.ahead.contains(&seq) {
            return Err(protocol("a `SpawnBatch` sequence number twice"));
        }
        if seq - self.next > MAX_BATCH_LEAD {
            return Err(protocol("a `SpawnBatch` far ahead of the ones before it"));
        }
        if self.last.is_some_and(|k| seq > k) {
            return Err(protocol("a `SpawnBatch` after the join's last"));
        }
        if remaining == 0 {
            if self.last.is_some() {
                return Err(protocol("two last `SpawnBatch`es"));
            }
            if self.newest.is_some_and(|(n, _)| n > seq) {
                return Err(protocol("a last `SpawnBatch` before a later one"));
            }
        }
        Ok(())
    }

    /// The state a new round starts from once a round is over: every `seq` below `next`
    /// arrived, and no last yet.
    fn next_round(&self) -> JoinProgress {
        JoinProgress {
            next: self.next,
            ahead: BTreeSet::new(),
            last: None,
            newest: None,
            done: false,
            joined: self.joined,
            rounds: self.rounds + 1,
        }
    }

    /// Records a checked batch.
    fn take(&mut self, seq: u32, remaining: u32) {
        if self.done {
            *self = self.next_round();
        }
        if remaining == 0 {
            self.last = Some(seq);
        }
        if self.newest.is_none_or(|(n, _)| seq > n) {
            self.newest = Some((seq, remaining));
        }
        if seq == self.next {
            self.next += 1;
            while self.ahead.remove(&self.next) {
                self.next += 1;
            }
        } else {
            self.ahead.insert(seq);
        }
        if self.last.is_some_and(|k| self.next > k) {
            self.done = true;
            self.joined = true;
            self.ahead.clear();
        }
    }
}

impl std::fmt::Debug for ReplicationClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplicationClient")
            .field("entities", &self.map.len())
            .field("connection", &self.connection)
            .field("hello_ok", &self.hello_ok)
            .field("server_tick", &self.server_tick)
            .finish_non_exhaustive()
    }
}

impl ReplicationClient {
    pub fn new(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels) -> Self {
        let streams = registry.components().map(|c| c.desc.stream).collect();
        let components = registry.components().len();
        let sinks = Sinks::new(components);
        Self {
            registry,
            channels,
            streams,
            map: NetEntityMap::default(),
            gone: BTreeSet::new(),
            connection: None,
            #[cfg(feature = "tools")]
            digest_sampler: None,
            #[cfg(feature = "tools")]
            digests: None,
            hello_sent: false,
            hello_ok: false,
            mismatch: None,
            server_tick: None,
            events_tick: None,
            server_tick_rate: None,
            ring_ticks: *RING_TICKS.start(),
            history: History::new(*RING_TICKS.start()),
            decoded: Decoded::default(),
            copied: Copied::default(),
            buffered: BTreeSet::new(),
            newest: None,
            nacked: BTreeMap::new(),
            scratch: Vec::new(),
            ownership: BTreeMap::new(),
            owner_due: BTreeSet::new(),
            owner_component: None,
            owner_last: None,
            owner_seen: Vec::new(),
            requests: Vec::new(),
            slot: Vec::new(),
            slot_tick: None,
            slot_handed: None,
            slot_in: Vec::new(),
            sinks,
            keyframe_sinks: Vec::new(),
            keyframe_pins: Vec::new(),
            value_buf: Vec::new(),
            tick: None,
            receives: 0,
            warned_tick: false,
            warned_policy: false,
            rpc_out: Vec::new(),
            buckets: Buckets::default(),
            rpc_filled: Vec::new(),
            rpc_hold: false,
            join: JoinProgress::default(),
            notified: vec![false; components],
            notices: Vec::new(),
            pruned: BTreeMap::new(),
        }
    }

    /// Whether the join is still in progress (REPL-10): `Some(n)` from the connection until
    /// every catch-up batch has arrived, with `n` the number of entities the newest batch said
    /// were still to come (`u32::MAX` before the first batch), then `None`. For a loading
    /// screen only: nothing should gate on the number. Entities too large to send are not
    /// counted, and ones that enter the client's view after its first send are ordinary
    /// spawns, in neither. `None` while playing a replay.
    ///
    /// A mass enter's catch-up round after the join (REPL-31) does not count: the client is
    /// playing, and those entities appear as their batches arrive.
    pub fn catching_up(&self) -> Option<u32> {
        if self.join.done || self.join.joined {
            return None;
        }
        Some(
            self.join
                .newest
                .map_or(u32::MAX, |(_, remaining)| remaining),
        )
    }

    /// Queues a `ToServer` RPC for the next [`Self::send`], with the newest server tick heard.
    ///
    /// The client's own limiter checks it first: a token bucket of `MAX_PER_SECOND` per second
    /// with a burst of the same, refilled by the client's tick ([`Self::set_tick`], which the
    /// plugin calls with the kernel's tick), so it runs at the simulation's pace whatever the
    /// frame rate. The server's bucket for
    /// this connection holds three times the burst (see [`Rpc::MAX_PER_SECOND`]). Over it, nothing is
    /// queued and the call returns `RpcRateLimited`, so an honest client learns of the limit
    /// instead of having the server drop the RPC. Also refused: an unregistered RPC
    /// (`RpcNotRegistered`), one that is not `ToServer` (`RpcWrongDirection`), one over
    /// [`MAX_RPC_BYTES`] (`RpcTooLarge`), no connection (`RpcNotConnected`), and past
    /// [`MAX_QUEUED_RPCS`] queued (`RpcQueueFull`).
    pub fn send_rpc<R: Rpc>(&mut self, rpc: R) -> Result<(), ReplicationError> {
        let id = self
            .registry
            .rpc_id::<R>()
            .ok_or(ReplicationError::RpcNotRegistered { name: R::NAME })?;
        if R::DIRECTION != RpcDirection::ToServer {
            return Err(ReplicationError::RpcWrongDirection { name: R::NAME });
        }
        if self.connection.is_none() {
            return Err(ReplicationError::RpcNotConnected);
        }
        if self.rpc_out.len() >= MAX_QUEUED_RPCS {
            return Err(ReplicationError::RpcQueueFull);
        }
        let bytes = wire::rpc(self.server_tick.unwrap_or(0), id, None, |w| rpc.encode(w))?
            .ok_or(ReplicationError::RpcTooLarge { name: R::NAME })?;
        if self.tick.is_none() && !self.warned_tick {
            self.warned_tick = true;
            tracing::warn!(
                "replication sent an RPC before `set_tick`: its rate limiter counts each \
                 `receive` as a tick, which runs fast when frames outrun ticks"
            );
        }
        let (now, hz) = self
            .tick
            .unwrap_or((self.receives, self.server_tick_rate.unwrap_or(60)));
        if !self.buckets.take(id, now, R::MAX_PER_SECOND, hz, 1) {
            return Err(ReplicationError::RpcRateLimited { name: R::NAME });
        }
        self.rpc_out.push((R::RELIABLE, bytes));
        Ok(())
    }

    /// Writes the queued RPCs once the server's `Hello` has passed; [`crate::ReplicationPlugin`]
    /// calls it in `NetSend`. A reliable RPC transport refuses for backpressure stays queued, in
    /// order; an unreliable one is dropped. Returns how many were written.
    pub fn send(&mut self, endpoint: &mut Endpoint) -> usize {
        let Some(id) = self.connection else {
            return 0;
        };
        if !self.hello_ok {
            return 0;
        }
        let Some(conn) = endpoint.connection_mut(id) else {
            return 0;
        };
        let (mut sent, mut kept, mut blocked) = (0, 0, false);
        for i in 0..self.rpc_out.len() {
            let (reliable, ref bytes) = self.rpc_out[i];
            if blocked && reliable {
                self.rpc_out.swap(kept, i);
                kept += 1;
                continue;
            }
            let channel = if reliable {
                self.channels.events
            } else {
                self.channels.rpc_unreliable
            };
            match conn.send(channel, bytes) {
                Ok(_) => sent += 1,
                Err(euc_transport::SendError::WouldBlock) if reliable => {
                    blocked = true;
                    self.rpc_out.swap(kept, i);
                    kept += 1;
                }
                Err(_) => {}
            }
        }
        self.rpc_out.truncate(kept);
        sent
    }

    /// Delivers one server `Rpc` message into its [`crate::RpcInbox`]. Anything wrong with it is
    /// a protocol error.
    fn on_rpc(
        &mut self,
        world: &mut World,
        from: ConnectionId,
        on_events: bool,
        bytes: &[u8],
    ) -> Result<(), ReplicationError> {
        let id = client_rpc(&self.registry, world, from, on_events, bytes)?;
        if !self.rpc_filled.contains(&id) {
            self.rpc_filled.push(id);
        }
        Ok(())
    }

    /// Sets the client's simulation tick and its rate, which the RPC rate limiter refills by.
    /// [`crate::ReplicationPlugin`] calls it each `NetReceive` with the kernel's tick, which
    /// advances once per simulated tick however many frames run. A core driven directly calls it
    /// once per tick; until it is called, each `receive` counts as one tick at the server's rate.
    pub fn set_tick(&mut self, tick: u64, tick_rate: u16) {
        self.tick = Some((tick, tick_rate));
    }

    /// Leaves the RPC inboxes to [`Self::clear_rpc_inboxes`] instead of each `receive`: the
    /// plugin's mode, where `receive` runs every frame and ticks do not.
    pub(crate) fn hold_rpc_inboxes(&mut self) {
        self.rpc_hold = true;
    }

    /// Empties every [`crate::RpcInbox`] with arrivals.
    pub(crate) fn clear_rpc_inboxes(&mut self, world: &mut World) {
        for id in self.rpc_filled.drain(..) {
            if let Some(rpc) = self.registry.rpc(id) {
                rpc.deliver.clear(world);
            }
        }
    }

    /// Adds a sink: for each registered component, and for owned and unowned entities, the first
    /// sink that [`ReplicationSink::accepts`] it takes its decoded values instead of the world.
    /// Refused with [`ReplicationError::SinksClosed`] after the first `receive` and past 255
    /// sinks. The sink's code is pinned ([`euc_kernel::code_pin`], through
    /// [`ReplicationSink::code_pin`]) while this client holds it, so a plugin host refuses to
    /// unload the plugin it came from until the client is dropped (SCRIPT-32).
    pub fn add_sink(&mut self, sink: Box<dyn ReplicationSink>) -> Result<SinkId, ReplicationError> {
        let registry = Arc::clone(&self.registry);
        self.sinks.add(registry.components(), sink)
    }

    /// Adds a replay keyframe sink (REPL-41): on a seek that starts at a keyframe, `read` is
    /// handed each record the keyframe source of the same `name` wrote there
    /// ([`crate::ReplicationServer::add_keyframe_source`]), after the keyframe's entities are
    /// applied; never on sequential play. An `Err` from it refuses the file
    /// (`ReplayFormat`, naming the source). A record with no sink is skipped and counted in
    /// [`ApplyReport::keyframe_unhandled`].
    ///
    /// Refused with [`ReplicationError::KeyframeHooksClosed`] after the first `receive` or once
    /// playback has started, and with [`ReplicationError::KeyframeHook`] for a name that is
    /// empty or over 255 bytes or whose id another sink already has. The sink's code is pinned
    /// ([`euc_kernel::code_pin`]) while this client lives, so a plugin host refuses to unload
    /// the plugin it came from until the client is dropped (SCRIPT-31).
    pub fn add_keyframe_sink(
        &mut self,
        name: &str,
        read: crate::KeyframeSink,
    ) -> Result<(), ReplicationError> {
        if self.receives > 0 || self.sinks.closed {
            return Err(ReplicationError::KeyframeHooksClosed);
        }
        crate::replay::keyframe::check_name(name)?;
        let id = crate::keyframe_hook_id(name);
        let at = match self.keyframe_sinks.binary_search_by_key(&id, |s| s.0) {
            Ok(k) => {
                return Err(ReplicationError::KeyframeHook(format!(
                    "`{name}` has the id of `{}` ({id:#018x})",
                    self.keyframe_sinks[k].1
                )))
            }
            Err(at) => at,
        };
        self.keyframe_pins.push(euc_kernel::code_pin::CodePin::new(
            format!("`{name}` keyframe sink"),
            read as usize,
        ));
        self.keyframe_sinks.insert(at, (id, name.to_string(), read));
        Ok(())
    }

    /// The keyframe sink with `id`: its name and function.
    pub(crate) fn keyframe_sink(&self, id: u64) -> Option<(&str, crate::KeyframeSink)> {
        let k = self
            .keyframe_sinks
            .binary_search_by_key(&id, |s| s.0)
            .ok()?;
        let (_, name, sink) = &self.keyframe_sinks[k];
        Some((name.as_str(), *sink))
    }

    /// Turns on [`crate::NetReplicated`]`<T>` change events, and [`NetRemoved`] for `T`. With
    /// none turned on, no change event is sent. Refused with
    /// [`ReplicationError::NotifyClosed`] after the first `receive`, and with
    /// [`ReplicationError::ComponentNotRegistered`] for a type not in the registry.
    pub fn notify<T: crate::Replicated>(&mut self) -> Result<(), ReplicationError> {
        if self.receives > 0 || self.sinks.closed {
            return Err(ReplicationError::NotifyClosed);
        }
        let id = self
            .registry
            .net_id::<T>()
            .ok_or(ReplicationError::ComponentNotRegistered { name: T::NAME })?;
        self.notified[usize::from(id.index())] = true;
        Ok(())
    }

    /// Holds a change event for the end of the message, when its type asked for them.
    fn notice(
        &mut self,
        id: ComponentNetId,
        entity: Entity,
        net: NetEntity,
        tick: u64,
        removed: bool,
    ) {
        if self.notified[usize::from(id.index())] {
            self.notices.push(Notice {
                id,
                entity,
                net,
                tick,
                removed,
            });
        }
    }

    /// Sends the message's change events once it has applied, or drops them when it failed.
    fn end_message<T>(&mut self, world: &mut World, applied: &Result<T, ReplicationError>) {
        if self.notices.is_empty() {
            return;
        }
        if applied.is_err() {
            self.notices.clear();
            return;
        }
        let registry = Arc::clone(&self.registry);
        for n in self.notices.drain(..) {
            if n.removed {
                world.send_event(NetRemoved {
                    entity: n.entity,
                    net: n.net,
                    component: n.id,
                    tick: n.tick,
                });
            } else if let Some(c) = registry.component(n.id) {
                (c.notify)(world, n.entity, n.net, n.tick);
            }
        }
    }

    /// Sends the `Hello` once connected; takes the server's `Hello`, then every `SpawnBatch` on
    /// `blob`, then the rest of `events` in order, then `rpc_unreliable` messages, then each
    /// `SnapshotMsg`. A batch goes first because the server sends nothing about a batch's
    /// entity before the batch is acked: whatever `events` holds about one, its batch is here.
    /// A `SpawnBatch` before the `Hello` or on another channel, or anything else on `blob`,
    /// disconnects. RPCs go into their [`crate::RpcInbox`]es, which the call
    /// first empties of the previous call's (under the plugin, only once a tick has run since),
    /// so gameplay reads them during the next tick; any fault
    /// in a server RPC is a protocol error. A refused server `Hello` or a malformed `events` message disconnects and
    /// returns the error; a malformed `SnapshotMsg` is dropped whole and counted. Deltas whose
    /// baseline the client no longer holds are skipped and nacked. When the connection goes, every
    /// proxy is despawned.
    pub fn receive(
        &mut self,
        world: &mut World,
        endpoint: &mut Endpoint,
        events: &TransportEvents,
    ) -> Result<ApplyReport, ReplicationError> {
        self.registry.check_world(world)?;
        self.sinks.closed = true;
        self.receives += 1;
        if !self.rpc_hold {
            self.clear_rpc_inboxes(world);
        }
        // Relevancy requests are the server's; on a client they do nothing.
        if let Some(req) = world.resource_mut::<RelevancyRequests>() {
            if !req.policies.is_empty() && !self.warned_policy {
                self.warned_policy = true;
                tracing::warn!(
                    "replication: a relevancy policy was added on a client; policies run only on \
                     the server"
                );
            }
            req.policies.clear();
            req.force.clear();
            req.wake.clear();
        }
        let mut report = ApplyReport::default();
        let current = endpoint
            .connections()
            .find(|c| c.is_connected())
            .map(|c| c.id());
        let dropped = events
            .disconnected
            .iter()
            .any(|(id, _)| Some(*id) == self.connection);
        if self.connection.is_some() && (dropped || current != self.connection) {
            self.reset(world, &mut report);
        }
        self.connection = current;
        let Some(id) = current else {
            return Ok(report);
        };
        if !self.hello_sent {
            self.mismatch = None;
            self.server_tick_rate = None;
            let hello = Hello {
                version: WIRE_VERSION,
                schema_hash: self.registry.schema_hash(),
                class_table_hash: self.registry.class_table_hash(),
                tick_rate: 0,
                server_tick: 0,
                ring_ticks: 0,
                settings: AgreedSettings::of(world),
            };
            if let Some(conn) = endpoint.connection_mut(id)
                && conn.send(self.channels.events, &hello.encode()).is_ok()
            {
                self.hello_sent = true;
            }
        }
        self.unmap_despawned(world, &mut report);
        self.restore_owners(world, id, &mut report);
        let refuse = |endpoint: &mut Endpoint, e: ReplicationError| {
            tracing::warn!(error = %e, "replication refused the server; disconnecting");
            endpoint.disconnect(id, DisconnectReason::ProtocolError);
            e
        };
        // The server's `Hello`: the first `events` message.
        let mut hello_at = None;
        if !self.hello_ok {
            let first = events
                .messages
                .iter()
                .position(|m| m.connection == id && m.channel == self.channels.events);
            if let Some(at) = first {
                self.on_event(world, &events.messages[at].payload, &mut report)
                    .map_err(|e| refuse(endpoint, e))?;
                hello_at = Some(at);
            }
        }
        // Then every batch, before the rest of `events`.
        for m in &events.messages {
            if m.connection != id || m.channel != self.channels.blob {
                continue;
            }
            let applied = if self.hello_ok {
                self.on_batch(world, &m.payload, &mut report)
            } else {
                Err(protocol("a message on `blob` before the `Hello`"))
            };
            self.end_message(world, &applied);
            applied.map_err(|e| refuse(endpoint, e))?;
        }
        for (at, m) in events.messages.iter().enumerate() {
            if m.connection != id || m.channel != self.channels.events || hello_at == Some(at) {
                continue;
            }
            let applied = if self.hello_ok && m.payload.first() == Some(&KIND_RPC) {
                self.on_rpc(world, id, true, &m.payload).map(|_| ())
            } else {
                self.on_event(world, &m.payload, &mut report)
            };
            self.end_message(world, &applied);
            applied.map_err(|e| refuse(endpoint, e))?;
        }
        for m in &events.messages {
            if m.connection != id || m.channel != self.channels.rpc_unreliable || !self.hello_ok {
                continue;
            }
            self.on_rpc(world, id, false, &m.payload)
                .map_err(|e| refuse(endpoint, e))?;
        }
        let mut nacks = Vec::new();
        if !self.requests.is_empty() {
            // Requested full states go first, under the same cap and throttle.
            let tick = self.newest.unwrap_or(0);
            let mut requests = std::mem::take(&mut self.requests);
            requests.sort_unstable();
            requests.dedup();
            for &net in &requests {
                if nacks.len() < MAX_NACK && self.map.contains(net) && self.nack_due(net, tick) {
                    nacks.push(net);
                }
            }
            requests.clear();
            self.requests = requests;
        }
        let mut slot = std::mem::take(&mut self.slot_in);
        for m in &events.messages {
            if m.connection != id || m.channel != self.channels.snapshot || !self.hello_ok {
                continue;
            }
            if m.payload.first() == Some(&KIND_SPAWN_BATCH) {
                self.slot_in = slot;
                return Err(refuse(
                    endpoint,
                    protocol("a `SpawnBatch` on a channel that is not `blob`"),
                ));
            }
            let mut decoded = std::mem::take(&mut self.decoded);
            let applied = match self.decode_snapshot(&m.payload, &mut slot, &mut decoded) {
                Ok(tick) => {
                    if !slot.is_empty()
                        && self.slot_tick.is_none_or(|t| tick > t)
                        && self.slot_handed.is_none_or(|t| tick > t)
                    {
                        self.slot.clear();
                        self.slot.extend_from_slice(&slot);
                        self.slot_tick = Some(tick);
                        report.owner_slots += 1;
                    }
                    self.apply_snapshot(world, tick, &decoded, &mut nacks, &mut report)
                }
                Err(_) => {
                    report.malformed += 1;
                    Ok(())
                }
            };
            self.decoded = decoded;
            self.end_message(world, &applied);
            if let Err(e) = applied {
                self.slot_in = slot;
                return Err(e);
            }
        }
        self.slot_in = slot;
        self.apply_due_owners(world, id, &mut report)?;
        self.prune(&mut report);
        if !nacks.is_empty() && self.hello_ok {
            nacks.sort_unstable();
            nacks.dedup();
            nacks.truncate(MAX_NACK);
            let tick = self.newest.unwrap_or(0);
            if let Ok(bytes) = wire::nack(tick, &nacks)
                && let Some(conn) = endpoint.connection_mut(id)
                && conn.send(self.channels.snapshot, &bytes).is_ok()
            {
                report.nacks_sent += nacks.len() as u32;
                for net in nacks {
                    self.nacked.insert(net, tick);
                }
            }
        }
        Ok(report)
    }

    /// Starts playing a replay (REPL-09): despawns every proxy, forgets the connection and
    /// takes `hello`, built from the file's header, as a server's.
    pub(crate) fn playback_start(
        &mut self,
        world: &mut World,
        hello: &Hello,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        self.registry.check_world(world)?;
        self.sinks.closed = true;
        self.reset(world, report);
        // RPCs delivered at the position before a seek must not reach the game after it: a
        // seek made before the plugin's next `NetReceive` clears them would hand on batches from
        // the earlier position (REPL-41 ruling R5).
        self.clear_rpc_inboxes(world);
        self.connection = None;
        self.slot.clear();
        self.on_event(world, &hello.encode(), report)?;
        // A replay has no join: a log holds no `SpawnBatch`.
        self.join.done = true;
        self.join.joined = true;
        Ok(())
    }

    /// Applies one recorded message through the functions [`Self::receive`] uses. `channel` is
    /// the replay tag's channel. Unlike a live link, a file loses nothing, so what `receive`
    /// counts and recovers from is an error here: a `SnapshotMsg` that does not decode, a delta
    /// whose baseline the client does not hold, an owner slot. An `Ownership` message is
    /// refused: a log holds none.
    pub(crate) fn playback_message(
        &mut self,
        world: &mut World,
        channel: u8,
        bytes: &[u8],
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let applied = self.playback_one(world, channel, bytes, report);
        self.end_message(world, &applied);
        applied
    }

    fn playback_one(
        &mut self,
        world: &mut World,
        channel: u8,
        bytes: &[u8],
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        use crate::replay::{CH_EVENTS, CH_RPC_UNRELIABLE};
        if !self.hello_ok {
            return Err(protocol("a replay message before the header"));
        }
        // A recorded RPC comes from no connection.
        let from = ConnectionId(0);
        match channel {
            CH_EVENTS => match bytes.first() {
                Some(&KIND_RPC) => self.on_rpc(world, from, true, bytes),
                Some(&wire::KIND_OWNERSHIP) => Err(protocol("an `Ownership` in a replay")),
                _ => self.on_event(world, bytes, report),
            },
            CH_RPC_UNRELIABLE => self.on_rpc(world, from, false, bytes),
            _ => {
                let mut slot = std::mem::take(&mut self.slot_in);
                let mut decoded = std::mem::take(&mut self.decoded);
                let tick = self.decode_snapshot(bytes, &mut slot, &mut decoded);
                let has_slot = !slot.is_empty();
                self.slot_in = slot;
                let mut nacks = Vec::new();
                let applied = match tick {
                    Ok(_) if has_slot => Err(protocol("an owner slot in a replay")),
                    Ok(tick) => self.apply_snapshot(world, tick, &decoded, &mut nacks, report),
                    Err(e) => Err(e),
                };
                self.decoded = decoded;
                applied?;
                if nacks.is_empty() {
                    Ok(())
                } else {
                    Err(protocol("a replay delta without its baseline"))
                }
            }
        }
    }

    /// Despawns every proxy a playback left.
    pub(crate) fn playback_clear(&mut self, world: &mut World) {
        let mut report = ApplyReport::default();
        self.reset(world, &mut report);
    }

    /// Ends a replayed tick: what [`Self::receive`] does after its messages.
    pub(crate) fn playback_end_tick(&mut self, world: &mut World, report: &mut ApplyReport) {
        self.unmap_despawned(world, report);
        self.prune(report);
    }

    /// Whether this client owns the proxy for `net`, and any change the server announced for
    /// it. `None` when the client holds no such proxy.
    pub fn ownership(&self, net: NetEntity) -> Option<OwnershipState> {
        if !self.map.contains(net) {
            return None;
        }
        Some(
            self.ownership
                .get(&net)
                .map(|o| o.state)
                .unwrap_or_default(),
        )
    }

    /// The owner slot of the newest `SnapshotMsg` received since the last take, with its tick,
    /// only when that tick is newer than any slot handed over (`snapshot` is unordered).
    pub fn take_owner_slot(&mut self) -> Option<(u64, &[u8])> {
        let tick = self.slot_tick?;
        if self.slot_handed.is_some_and(|t| tick <= t) {
            return None;
        }
        self.slot_handed = Some(tick);
        Some((tick, &self.slot))
    }

    /// Asks the server for full state of `entities` in the next `receive`'s `SnapshotNack`,
    /// ahead of the missing-baseline nacks, under the same cap (64) and per-entity throttle
    /// (a quarter second). Entities the client does not hold are ignored.
    pub fn request_full_state(&mut self, entities: &[NetEntity]) {
        self.requests.extend_from_slice(entities);
    }

    /// One nack per entity per quarter second of ticks.
    fn nack_gap(&self) -> u64 {
        u64::from(self.server_tick_rate.unwrap_or(60) / 4).max(1)
    }

    /// Whether `net` may be nacked at `tick`: it has not been, or not within [`Self::nack_gap`]
    /// ticks. The ticks are the server's and can be anything: a sum past `u64::MAX` is a tick
    /// no message can reach yet, so the nack is not due.
    fn nack_due(&self, net: NetEntity, tick: u64) -> bool {
        let gap = self.nack_gap();
        self.nacked
            .get(&net)
            .is_none_or(|at| at.checked_add(gap).is_some_and(|due| due <= tick))
    }

    /// Puts back the `Owner` replication gave its proxies where client code changed it.
    fn restore_owners(&mut self, world: &mut World, conn: ConnectionId, report: &mut ApplyReport) {
        let id = *self.owner_component.get_or_insert_with(|| {
            let id = world.component_id_of::<Owner>().unwrap_or_else(|| {
                world.register_component::<Owner>(
                    <Owner as euc_reflect::Reflect>::type_info().path,
                    false,
                )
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
            seen.extend(
                world
                    .query::<(Entity, &Owner)>()
                    .iter(world)
                    .map(|(e, _)| e),
            );
            seen.extend(self.ownership.keys().filter_map(|n| self.map.entity(*n)));
        }
        for &e in &seen {
            let Some(net) = self.map.net(e) else {
                continue;
            };
            if !world.is_alive(e) {
                continue;
            }
            let owned = self.ownership.get(&net).is_some_and(|o| o.state.owned);
            let expected = owned.then_some(Owner(conn));
            if world.get::<Owner>(e).copied() != expected {
                set_owner(world, e, expected);
                report.owner_restored += 1;
            }
        }
        seen.clear();
        self.owner_seen = seen;
    }

    /// Applies announced ownership changes whose `at_tick` the server ticks heard have reached.
    fn apply_due_owners(
        &mut self,
        world: &mut World,
        conn: ConnectionId,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let Some(heard) = self.server_tick else {
            return Ok(());
        };
        while let Some(&(at, net)) = self.owner_due.first() {
            if at > heard {
                break;
            }
            self.owner_due.pop_first();
            let Some(o) = self.ownership.get_mut(&net) else {
                continue;
            };
            let Some((owned, when)) = o.state.pending else {
                continue;
            };
            if when != at {
                continue;
            }
            o.state.owned = owned;
            o.state.pending = None;
            if !owned {
                self.ownership.remove(&net);
            }
            if let Some(e) = self.map.entity(net)
                && world.is_alive(e)
            {
                set_owner(world, e, owned.then_some(Owner(conn)));
                self.reroute(world, net, e, owned, at, report)?;
            }
        }
        Ok(())
    }

    /// Whether the client owns `net` at server tick `tick`: an announced change counts from its
    /// `at_tick`, before it applies.
    fn owned_at(&self, net: NetEntity, tick: u64) -> bool {
        self.ownership
            .get(&net)
            .is_some_and(|o| match o.state.pending {
                Some((owned, at)) if at <= tick => owned,
                _ => o.state.owned,
            })
    }

    /// The tick of the switch a value at `tick` is routed past: a pending change's `at_tick`
    /// when it applies to `tick`, else `tick`.
    fn switch_tick(&self, net: NetEntity, tick: u64) -> u64 {
        match self.ownership.get(&net).and_then(|o| o.state.pending) {
            Some((_, at)) if at <= tick => at,
            _ => tick,
        }
    }

    /// At an ownership switch, moves each of the proxy's components whose two routes differ to
    /// its new route: the old sink gets `Rerouted`, the new route the newest value held, at its
    /// tick. A component the new route already took (a state at or after `at` came first) stays.
    fn reroute(
        &mut self,
        world: &mut World,
        net: NetEntity,
        entity: Entity,
        owned: bool,
        at: u64,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let registry = Arc::clone(&self.registry);
        for c in registry.components() {
            let id = c.net_id;
            if !self.sinks.tracked(id) || !self.sinks.switches(id) {
                continue;
            }
            if !world.is_alive(entity) {
                break;
            }
            let new = self.sinks.route(id, owned);
            let Some(record) = self.sinks.records.get_mut(&(net, id)) else {
                continue;
            };
            if record.route == new {
                continue;
            }
            let old = std::mem::replace(&mut record.route, new);
            let (tick, bits, exact) = (record.tick, record.bits, record.exact);
            let bytes = std::mem::take(&mut record.bytes);
            if let Some(s) = old {
                self.sinks.sinks[usize::from(s)].remove(
                    world,
                    entity,
                    at,
                    id,
                    SinkRemoval::Rerouted,
                );
                report.routed_removed += 1;
            }
            let handed = if !world.is_alive(entity) {
                Ok(())
            } else {
                self.hand(
                    world, entity, tick, c, bits, &bytes, exact, new, true, owned, report,
                )
            };
            if let Some(record) = self.sinks.records.get_mut(&(net, id)) {
                record.bytes = bytes;
            }
            handed?;
        }
        Ok(())
    }

    /// Hands a tracked component's value at `tick` to its route, keeping the record: the newest
    /// value, never an older one (`dropped_stale`). A changed route tells the old sink
    /// `Rerouted`.
    #[allow(clippy::too_many_arguments)]
    fn deliver(
        &mut self,
        world: &mut World,
        net: NetEntity,
        entity: Entity,
        tick: u64,
        c: &RegisteredComponent,
        bits: u32,
        bytes: &[u8],
        exact: bool,
        owned: bool,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        if !world.is_alive(entity) {
            return Ok(());
        }
        let id = c.net_id;
        let route = self.sinks.route(id, owned);
        let (changed, rerouted) = match self.sinks.records.get_mut(&(net, id)) {
            Some(record) => {
                if tick < record.tick {
                    report.dropped_stale += 1;
                    return Ok(());
                }
                let first = record.route != route;
                let changed =
                    first || record.exact != exact || record.bits != bits || record.bytes != bytes;
                if !changed && tick == record.tick {
                    // The same state again (a `Spawn` and the snapshot of its tick): handed once.
                    return Ok(());
                }
                let old = std::mem::replace(&mut record.route, route);
                record.tick = tick;
                if changed {
                    record.bits = bits;
                    record.exact = exact;
                    record.bytes.clear();
                    record.bytes.extend_from_slice(bytes);
                }
                (changed, if first { old } else { None })
            }
            None => {
                self.sinks.records.insert(
                    (net, id),
                    Record {
                        route,
                        tick,
                        bits,
                        bytes: bytes.to_vec(),
                        exact,
                    },
                );
                (true, None)
            }
        };
        if let Some(s) = rerouted {
            // Routed through a pending change from its `at_tick`: the switch is at that tick,
            // even when the state at it was lost and this one is later.
            let at = self.switch_tick(net, tick);
            self.sinks.sinks[usize::from(s)].remove(world, entity, at, id, SinkRemoval::Rerouted);
            report.routed_removed += 1;
            if !world.is_alive(entity) {
                return Ok(());
            }
        }
        self.hand(
            world, entity, tick, c, bits, bytes, exact, route, changed, owned, report,
        )?;
        if changed {
            self.notice(id, entity, net, tick, false);
        }
        Ok(())
    }

    /// Writes a value to the world (`route` `None`), or makes sure the component is present and
    /// hands the value to the sink.
    #[allow(clippy::too_many_arguments)]
    fn hand(
        &mut self,
        world: &mut World,
        entity: Entity,
        tick: u64,
        c: &RegisteredComponent,
        bits: u32,
        bytes: &[u8],
        exact: bool,
        route: Option<u8>,
        changed: bool,
        owned: bool,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let x = c.form(exact);
        match route {
            None => {
                if (c.apply[x])(world, entity, &mut BitReader::new(bytes), &mut self.scratch)? {
                    report.updated += 1;
                }
            }
            Some(s) => {
                // Presence is replication's; the value is the sink's.
                if !(c.has)(world, entity) {
                    (c.decode_insert[x])(world, entity, &mut BitReader::new(bytes))?;
                    report.updated += 1;
                }
                let sink = &mut self.sinks.sinks[usize::from(s)];
                (c.decode_with[x])(&mut BitReader::new(bytes), &mut |value| {
                    sink.receive(
                        world,
                        entity,
                        tick,
                        SinkValue::new(value, c, bits, bytes, changed, owned, exact),
                    );
                })?;
                report.routed += 1;
            }
        }
        Ok(())
    }

    /// The server removed a tracked component: its sink gets `Server`, then the world loses it.
    fn remove_tracked(
        &mut self,
        world: &mut World,
        net: NetEntity,
        entity: Entity,
        tick: u64,
        c: &RegisteredComponent,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        if !world.is_alive(entity) {
            return Ok(());
        }
        if let Some(record) = self.sinks.records.get(&(net, c.net_id)) {
            if tick < record.tick {
                report.dropped_stale += 1;
                return Ok(());
            }
            let route = record.route;
            self.sinks.records.remove(&(net, c.net_id));
            if let Some(s) = route {
                self.sinks.sinks[usize::from(s)].remove(
                    world,
                    entity,
                    tick,
                    c.net_id,
                    SinkRemoval::Server,
                );
                report.routed_removed += 1;
                if !world.is_alive(entity) {
                    return Ok(());
                }
            }
        }
        if (c.remove)(world, entity)? {
            report.removed += 1;
            self.notice(c.net_id, entity, net, tick, true);
        }
        Ok(())
    }

    /// Forgets the snapshot states held for `net`, as if they were lost: the next delta against
    /// them is nacked. A test hook, not part of the API: tests in other crates of this workspace
    /// reach it, so it is `pub` but hidden.
    #[doc(hidden)]
    pub fn forget_history(&mut self, net: NetEntity) {
        self.drop_history(net);
    }

    /// How many snapshot states are held for `net`. A test hook, as [`Self::forget_history`].
    #[doc(hidden)]
    pub fn held_states(&self, net: NetEntity) -> usize {
        self.history.len(net)
    }

    /// Removes `net`'s held states, and its place in the buffer if it has one.
    fn drop_history(&mut self, net: NetEntity) {
        if let Some(at) = self.history.remove(net) {
            self.buffered.remove(&(at, net));
        }
    }

    /// A `Despawn` sent at `tick`: `net`'s held states up to it go. One after `tick` was sent
    /// after the `Despawn`, so it belongs to the `Spawn` that follows on `events` (an entity
    /// that left a client's view and came back keeps its `NetEntity`) and overtook both: it
    /// stays, buffered, for that `Spawn` to apply. Dropped, the client would end on the
    /// `Spawn`'s older state while the server counts the newer one acked (REPL-32).
    ///
    /// The boundary: in one send the server writes `Despawn`s, then `Spawn`s, then the
    /// snapshot, and an entity it despawns for a client is out of that client's records before
    /// the snapshot is planned and is never spawned again in the same send. So a state of the
    /// stay that ended is older than `tick`, one of the next stay is newer, and none is at
    /// `tick`. Nothing here depends on that: a kept state is applied only if it is newer than
    /// the `Spawn`, and a state at `tick` is not kept.
    ///
    /// What stays is bounded as any state held without a proxy is: the entity is in the
    /// buffer, so [`Self::prune`] frees it after a second or past `MAX_BUFFERED` entities,
    /// whether or not a `Spawn` follows, and one entity holds at most the ring.
    fn despawn_history(&mut self, net: NetEntity, tick: u64) {
        let Some(last) = self.history.newest_tick(net) else {
            return;
        };
        if self.history.retain_after(net, tick).is_none() {
            self.buffered.remove(&(last, net));
            return;
        }
        self.buffered.insert((last, net));
    }

    pub fn map(&self) -> &NetEntityMap {
        &self.map
    }

    /// The latest server tick heard: the `Hello`'s, then each message's. `Some` once the
    /// server's `Hello` has passed; `None` before it and after the connection goes.
    pub fn server_tick(&self) -> Option<u64> {
        self.server_tick
    }

    /// The setting for which the last server's `Hello` was refused, with both values: for a message to the player, or to take the
    /// server's and connect again. `None` until a server is refused for one, and from the next connection on.
    ///
    /// The server refuses the client too and disconnects. Where packets are lost, that may come before its `Hello` does, and then
    /// this is `None`: a game needs a message of its own for a connection that ends so.
    pub fn setting_mismatch(&self) -> Option<&SettingMismatch> {
        self.mismatch.as_ref()
    }

    /// The tick rate the last server's `Hello` announced: kept after the connection ends, also where
    /// the server was refused for running at another rate than this client ([`Self::setting_mismatch`]
    /// names `physics.tick_hz`), so the game can build its world at this rate and connect again.
    /// `None` until a `Hello` is read, and from the next connection on.
    pub fn server_tick_rate(&self) -> Option<u16> {
        self.server_tick_rate
    }

    /// What this client holds now, in the form `ReplicationServer::view` gives.
    pub fn state(&self, world: &World) -> ReplicatedState {
        let mut state = ReplicatedState::default();
        for (net, entity) in self.map.iter() {
            if world.is_alive(entity) {
                // A sink-routed component's value is the sink's: report the server's, held in
                // its record.
                let sunk = |id| {
                    self.sinks
                        .records
                        .get(&(net, id))
                        .is_some_and(|r| r.route.is_some())
                };
                state.add(&self.registry, world, net, entity, |id| !sunk(id));
                for (id, record) in self.sinks.of(net) {
                    if record.route.is_some() {
                        state.put(net, id, record.bytes.clone());
                    }
                }
            }
        }
        state
    }

    /// What this client's world holds for its proxies, every replicated component as the world
    /// has it, sink-routed ones included (VER-13): unlike [`Self::state`], a predicted value is
    /// the client's own, not the server's record. For checks that compare a client's world
    /// with the server's view.
    pub fn world_state(&self, world: &World) -> ReplicatedState {
        let mut state = ReplicatedState::default();
        for (net, entity) in self.map.iter() {
            if world.is_alive(entity) {
                state.add(&self.registry, world, net, entity, |_| true);
            }
        }
        state
    }

    /// Despawns every proxy and forgets the handshake.
    fn reset(&mut self, world: &mut World, report: &mut ApplyReport) {
        let mapped: Vec<(NetEntity, Entity)> = self.map.iter().collect();
        let tick = self.server_tick.unwrap_or(0);
        for (net, entity) in mapped {
            report.routed_removed += self.sinks.despawned(world, net, entity, tick);
            if world.is_alive(entity) {
                let _ = world.despawn(entity);
            }
            world.send_event(NetDespawned { net });
            report.despawned += 1;
        }
        self.map.clear();
        self.sinks.records.clear();
        self.gone.clear();
        self.hello_sent = false;
        self.hello_ok = false;
        self.server_tick = None;
        self.events_tick = None;
        self.history.clear();
        self.buffered.clear();
        self.newest = None;
        self.nacked.clear();
        self.ownership.clear();
        self.owner_due.clear();
        self.requests.clear();
        self.slot_tick = None;
        self.slot_handed = None;
        self.rpc_out.clear();
        self.buckets = Buckets::default();
        self.join = JoinProgress::default();
        self.pruned.clear();
        self.notices.clear();
    }

    /// Unmaps proxies client code despawned.
    fn unmap_despawned(&mut self, world: &mut World, report: &mut ApplyReport) {
        let dead: Vec<NetEntity> = self
            .map
            .iter()
            .filter(|(_, e)| !world.is_alive(*e))
            .map(|(n, _)| n)
            .collect();
        for net in dead {
            tracing::warn!(
                net = net.to_bits(),
                "client code despawned a replication proxy; its later server messages are ignored"
            );
            if let Some(entity) = self.map.remove(net) {
                let tick = self.server_tick.unwrap_or(0);
                report.routed_removed += self.sinks.despawned(world, net, entity, tick);
            }
            self.drop_history(net);
            self.ownership.remove(&net);
            self.gone.insert(net);
            world.send_event(NetDespawned { net });
            report.despawned += 1;
        }
    }

    fn on_event(
        &mut self,
        world: &mut World,
        bytes: &[u8],
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        if !self.hello_ok {
            let hello = Hello::decode(bytes)?;
            self.registry
                .check_remote(hello.schema_hash, hello.class_table_hash)?;
            if !TICK_RATES.contains(&hello.tick_rate) {
                return Err(protocol("a server tick rate outside 10 to 240"));
            }
            // Kept when a setting is refused below, for a game to come back at this rate.
            self.server_tick_rate = Some(hello.tick_rate);
            if let Err(mismatch) = agreed::check(&AgreedSettings::of(world), &hello.settings) {
                self.mismatch = Some(mismatch.clone());
                return Err(mismatch.into());
            }
            if !RING_TICKS.contains(&hello.ring_ticks) {
                return Err(protocol("a server ring outside 32 to 512 ticks"));
            }
            self.ring_ticks = hello.ring_ticks;
            self.history.set_ring(hello.ring_ticks);
            self.hello_ok = true;
            self.server_tick = Some(hello.server_tick);
            self.events_tick = Some(hello.server_tick);
            return Ok(());
        }
        let malformed = |e: ReplicationError| match e {
            ReplicationError::Protocol { .. } => e,
            _ => protocol("a malformed `events` message"),
        };
        self.validate_event(bytes).map_err(malformed)?;
        self.apply_event(world, bytes, report)
    }

    /// A `Spawn`'s component list, decoded and dropped.
    fn skip_components(&self, r: &mut BitReader<'_>) -> Result<(), ReplicationError> {
        let registered = self.streams.len();
        let n = read_component_count(r, registered)?;
        let mut prev = None;
        for _ in 0..n {
            let id = read_component_id(r, registered, prev)?;
            let c = self
                .registry
                .component(id)
                .ok_or(protocol("an unknown component id"))?;
            (c.skip)(r)?;
            prev = Some(id);
        }
        Ok(())
    }

    /// Checks a `Spawn` from its NetEntity on, in a message or a batch entry; returns the
    /// entity.
    fn validate_spawn(&self, r: &mut BitReader<'_>) -> Result<NetEntity, ReplicationError> {
        let net = read_net_entity(r, None)?;
        if net.index() >= DYNAMIC_INDEX_LIMIT {
            return Err(protocol("a `Spawn` index at or above 2^21"));
        }
        if self.map.contains(net) || self.gone.contains(&net) {
            return Err(protocol("a `Spawn` of an entity the client holds"));
        }
        let class = NetClass::new(r.read_bits(16)? as u16);
        if self.registry.class_desc(class).is_none() {
            return Err(protocol("a `Spawn` of an unknown class"));
        }
        if r.read_bool()? {
            r.read_bits(64)?;
            r.read_bits(64)?;
        }
        r.read_bool()?;
        self.skip_components(r).map(|()| net)
    }

    /// [`Self::on_batch`] for `fuzz::client_batch`.
    pub(crate) fn fuzz_batch(
        &mut self,
        world: &mut World,
        bytes: &[u8],
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        self.on_batch(world, bytes, report)
    }

    /// A `SpawnBatch` (REPL-10): checked whole, then each entry applied as a `Spawn` at the
    /// batch's tick. Nothing is applied from a batch with any fault: a kind that is not a
    /// batch's, a `seq` that cannot follow, a count or a length the bytes cannot hold, an
    /// entry that fails a `Spawn`'s checks or does not fill its length, an entity the client
    /// holds or that is in the batch twice, set padding. Nothing is sized from `count` or
    /// `remaining`.
    fn on_batch(
        &mut self,
        world: &mut World,
        bytes: &[u8],
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let malformed = |e: ReplicationError| match e {
            ReplicationError::Protocol { .. } => e,
            _ => protocol("a malformed `blob` message"),
        };
        let (seq, remaining) = self.validate_batch(bytes).map_err(malformed)?;
        let mut r = BitReader::new(bytes);
        r.read_bits(8)?;
        let (tick, _, _, count) = wire::read_batch_head(&mut r)?;
        self.heard(tick);
        for _ in 0..count {
            let len = r.read_varuint()?;
            let end = r.bits_remaining().saturating_sub(len);
            let net = NetEntity::from_bits(r.read_bits(32)? as u32);
            self.apply_spawn(world, &mut r, tick, net, report)?;
            // A sink that despawned the proxy stops its entry early: the next starts here.
            let left = r.bits_remaining();
            if left > end {
                wire::skip_bits(&mut r, left - end)?;
            }
        }
        self.join.take(seq, remaining);
        Ok(())
    }

    /// Checks a whole `SpawnBatch`; returns its `seq` and `remaining`.
    fn validate_batch(&self, bytes: &[u8]) -> Result<(u32, u32), ReplicationError> {
        let mut r = BitReader::new(bytes);
        if r.read_bits(8)? as u8 != KIND_SPAWN_BATCH {
            return Err(protocol("a message on `blob` that is not a `SpawnBatch`"));
        }
        let (_, seq, remaining, count) = wire::read_batch_head(&mut r)?;
        self.join.check(seq, remaining)?;
        // Grown an entry at a time, as entries are read: never from the count.
        let mut nets: Vec<NetEntity> = Vec::new();
        for _ in 0..count {
            let len = r.read_varuint()?;
            let before = r.bits_remaining();
            if len > before {
                return Err(protocol("an entry longer than the message"));
            }
            nets.push(self.validate_spawn(&mut r)?);
            if before - r.bits_remaining() != len {
                return Err(protocol("an entry that does not fill its length"));
            }
        }
        nets.sort_unstable();
        if nets.windows(2).any(|w| w[0] == w[1]) {
            return Err(protocol("an entity twice in a `SpawnBatch`"));
        }
        check_padding(&mut r)?;
        Ok((seq, remaining))
    }

    fn validate_event(&self, bytes: &[u8]) -> Result<(), ReplicationError> {
        let mut r = BitReader::new(bytes);
        let kind = r.read_bits(8)? as u8;
        match kind {
            KIND_SPAWN => {
                r.read_bits(64)?;
                self.validate_spawn(&mut r)?;
            }
            KIND_SPAWN_BATCH => {
                return Err(protocol("a `SpawnBatch` on a channel that is not `blob`"))
            }
            KIND_DESPAWN => {
                r.read_bits(64)?;
                let net = read_net_entity(&mut r, None)?;
                if !self.map.contains(net) && !self.gone.contains(&net) {
                    return Err(protocol("a `Despawn` of an unknown entity"));
                }
            }
            KIND_EVENT_STATE => {
                r.read_bits(64)?;
                let net = read_net_entity(&mut r, None)?;
                if !self.map.contains(net) && !self.gone.contains(&net) {
                    return Err(protocol("an `EventState` for an unknown entity"));
                }
                let id = read_component_id(&mut r, self.streams.len(), None)?;
                if r.read_bool()? {
                    let c = self
                        .registry
                        .component(id)
                        .ok_or(protocol("an unknown component id"))?;
                    (c.skip)(&mut r)?;
                }
            }
            KIND_OWNERSHIP => {
                let tick = r.read_bits(64)?;
                read_net_entity(&mut r, None)?;
                r.read_bool()?;
                if r.read_bits(64)? < tick {
                    return Err(protocol("an `Ownership` taking effect before its tick"));
                }
            }
            KIND_HELLO => return Err(protocol("a second `Hello`")),
            _ => return Err(protocol("an unknown message kind on `events`")),
        }
        check_padding(&mut r)
    }

    /// Applies a validated `Spawn` from after its NetEntity, from a message or a batch entry,
    /// at `tick`: the proxy, its components (through the sinks where they track one), its
    /// ownership and any snapshot state that came first.
    fn apply_spawn(
        &mut self,
        world: &mut World,
        r: &mut BitReader<'_>,
        tick: u64,
        net: NetEntity,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let class = NetClass::new(r.read_bits(16)? as u16);
        let template = if r.read_bool()? {
            let lo = u128::from(r.read_bits(64)?);
            let hi = u128::from(r.read_bits(64)?);
            Some(AssetId(hi << 64 | lo))
        } else {
            None
        };
        let owned = r.read_bool()?;
        let conn = self.connection;
        // Mapped before anything is inserted, so a world error leaves no unmapped proxy:
        // the proxy is despawned and unmapped again (N4).
        let entity = world.spawn();
        self.map.insert(net, entity, tick);
        let inserted = (|| -> Result<(), ReplicationError> {
            world.insert(entity, NetId(net))?;
            world.insert(entity, NetReplicate { class, template })?;
            if owned && let Some(c) = conn {
                world.insert(entity, Owner(c))?;
            }
            let n = r.read_varuint()?;
            let registry = Arc::clone(&self.registry);
            for _ in 0..n {
                let id = ComponentNetId::new(r.read_varuint()? as u16);
                let c = registry
                    .component(id)
                    .ok_or(protocol("an unknown component id"))?;
                if !world.is_alive(entity) {
                    // A sink despawned it: unmapped on the next receive.
                    break;
                }
                if self.sinks.tracked(id) {
                    let mut buf = std::mem::take(&mut self.value_buf);
                    buf.clear();
                    let delivered = (c.read_value[0])(r, &mut buf).and_then(|bits| {
                        self.deliver(
                            world, net, entity, tick, c, bits, &buf, false, owned, report,
                        )
                    });
                    self.value_buf = buf;
                    delivered?;
                } else if (c.apply[0])(world, entity, r, &mut self.scratch)? {
                    self.notice(id, entity, net, tick, false);
                }
            }
            Ok(())
        })();
        if let Err(e) = inserted {
            self.sinks.despawned(world, net, entity, tick);
            self.map.remove(net);
            let _ = world.despawn(entity);
            return Err(e);
        }
        world.send_event(NetSpawned { entity, net });
        report.spawned += 1;
        if owned {
            self.ownership.insert(
                net,
                Ownership {
                    state: OwnershipState {
                        owned: true,
                        pending: None,
                    },
                    tick,
                },
            );
            world.send_event(NetOwnership {
                entity,
                net,
                owned: true,
                at_tick: tick,
            });
        }
        // Snapshot state that arrived before the `Spawn` leaves the buffer, and is
        // applied if newer.
        let held = self.history.newest_tick(net);
        if let Some(at) = held {
            self.buffered.remove(&(at, net));
        }
        // A buffered state newer than this `Spawn` was pruned: the server counts it acked, so
        // the client asks for full state rather than hold the `Spawn`'s older one (REPL-33's
        // N5; the existing nack, no format change).
        #[cfg(feature = "test-faults")]
        let heal = !crate::faults::pruned_heal_off();
        #[cfg(not(feature = "test-faults"))]
        let heal = true;
        if self.pruned.remove(&net).is_some_and(|at| at > tick)
            && held.is_none_or(|at| at <= tick)
            && heal
        {
            self.requests.push(net);
            report.pruned_heals += 1;
        }
        if let Some(at) = held.filter(|at| *at > tick)
            && let Some(state) = self.history.get(net, at)
        {
            let mut copied = std::mem::take(&mut self.copied);
            copied.set(state);
            let applied = self.apply_state(world, net, entity, at, copied.state(), report);
            self.copied = copied;
            applied?;
        }
        Ok(())
    }

    /// Applies a validated `events` message.
    fn apply_event(
        &mut self,
        world: &mut World,
        bytes: &[u8],
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let mut r = BitReader::new(bytes);
        let kind = r.read_bits(8)? as u8;
        let tick = r.read_bits(64)?;
        let heard_before = self.server_tick;
        self.heard(tick);
        self.events_tick = Some(self.events_tick.map_or(tick, |t| t.max(tick)));
        let net = NetEntity::from_bits(r.read_bits(32)? as u32);
        match kind {
            KIND_SPAWN => self.apply_spawn(world, &mut r, tick, net, report)?,
            KIND_OWNERSHIP => {
                let owned = r.read_bool()?;
                let at_tick = r.read_bits(64)?;
                let Some(entity) = self.map.entity(net) else {
                    report.dropped_unknown += 1;
                    return Ok(());
                };
                let o = self.ownership.entry(net).or_default();
                if tick < o.tick {
                    return Ok(());
                }
                o.tick = tick;
                // The server announces a scheduled change, then sends it again when it applies;
                // a repeat of the pending or applied state is neither an event nor a count.
                let repeat = o.state.pending == Some((owned, at_tick))
                    || (o.state.pending.is_none() && o.state.owned == owned);
                if repeat {
                    return Ok(());
                }
                // A replaced change leaves the queue (REPL-08 done review, A2 N1).
                if let Some((_, old_at)) = o.state.pending {
                    self.owner_due.remove(&(old_at, net));
                }
                o.state.pending = Some((owned, at_tick));
                self.owner_due.insert((at_tick, net));
                report.ownership += 1;
                if heard_before.is_some_and(|t| at_tick <= t) {
                    report.ownership_late += 1;
                }
                world.send_event(NetOwnership {
                    entity,
                    net,
                    owned,
                    at_tick,
                });
            }
            KIND_DESPAWN => {
                self.despawn_history(net, tick);
                self.nacked.remove(&net);
                self.ownership.remove(&net);
                if self.gone.remove(&net) {
                    return Ok(());
                }
                if let Some(entity) = self.map.remove(net) {
                    report.routed_removed += self.sinks.despawned(world, net, entity, tick);
                    if world.is_alive(entity) {
                        world.despawn(entity)?;
                    }
                    world.send_event(NetDespawned { net });
                    report.despawned += 1;
                }
            }
            KIND_EVENT_STATE => {
                let id = ComponentNetId::new(r.read_varuint()? as u16);
                let present = r.read_bool()?;
                let (Some(entity), Some(c)) = (self.map.entity(net), self.registry.component(id))
                else {
                    // A proxy client code despawned: nothing to apply.
                    return Ok(());
                };
                if !world.is_alive(entity) {
                    // Despawned in this receive (by a sink): unmapped on the next one.
                    return Ok(());
                }
                if self.streams[usize::from(id.index())] == StreamKind::Snapshot {
                    if self.map.state_tick(net).is_some_and(|t| tick < t) {
                        report.dropped_stale += 1;
                        return Ok(());
                    }
                    self.map.set_state_tick(net, tick);
                }
                if self.sinks.tracked(id) {
                    let registry = Arc::clone(&self.registry);
                    let c = registry
                        .component(id)
                        .ok_or(protocol("an unknown component id"))?;
                    let owned = self.owned_at(net, tick);
                    if present {
                        let mut buf = std::mem::take(&mut self.value_buf);
                        buf.clear();
                        let delivered = (c.read_value[0])(&mut r, &mut buf).and_then(|bits| {
                            self.deliver(
                                world, net, entity, tick, c, bits, &buf, false, owned, report,
                            )
                        });
                        self.value_buf = buf;
                        delivered?;
                    } else {
                        self.remove_tracked(world, net, entity, tick, c, report)?;
                    }
                } else if present {
                    if (c.apply[0])(world, entity, &mut r, &mut self.scratch)? {
                        report.updated += 1;
                        self.notice(id, entity, net, tick, false);
                    }
                } else if (c.remove)(world, entity)? {
                    report.removed += 1;
                    self.notice(id, entity, net, tick, true);
                }
            }
            _ => return Err(protocol("an unknown message kind on `events`")),
        }
        Ok(())
    }

    /// Decodes a whole `SnapshotMsg` into `out`, each delta against the history, before any of
    /// it is applied; its tick.
    fn decode_snapshot(
        &self,
        bytes: &[u8],
        slot: &mut Vec<u8>,
        out: &mut Decoded,
    ) -> Result<u64, ReplicationError> {
        out.clear();
        let tick = wire::read_snapshot(bytes, self.ring_ticks, slot, |tick, e, r| {
            if e.net.index() >= DYNAMIC_INDEX_LIMIT {
                return Err(protocol("a snapshot entity index at or above 2^21"));
            }
            let first = out.comps.len() as u32;
            let (held, exact) = if e.offset == 0 {
                let exact = r.read_bool()?;
                self.read_list(r, out, None, exact)?;
                (true, exact)
            } else {
                match self.history.get(e.net, tick - e.offset) {
                    Some(base) => {
                        self.read_delta(base, r, out)?;
                        (true, base.exact)
                    }
                    None => {
                        wire::skip_bits(r, e.len)?;
                        (false, false)
                    }
                }
            };
            out.entities.push(history::Staged {
                net: e.net,
                full: e.offset == 0,
                exact,
                state: held.then(|| (first, out.comps.len() as u32 - first)),
            });
            Ok(())
        })?;
        // Every listed entity once: checked on the sorted list, which allocates nothing once
        // warm, where a set would.
        out.nets.extend(out.entities.iter().map(|s| s.net));
        out.nets.sort_unstable();
        if out.nets.windows(2).any(|w| w[0] == w[1]) {
            return Err(protocol("an entity listed twice in a `SnapshotMsg`"));
        }
        Ok(tick)
    }

    fn snapshot_component(
        &self,
        id: ComponentNetId,
    ) -> Result<&crate::RegisteredComponent, ReplicationError> {
        if self.streams[usize::from(id.index())] != StreamKind::Snapshot {
            return Err(protocol("an event-stream component in a `SnapshotMsg`"));
        }
        self.registry
            .component(id)
            .ok_or(protocol("an unknown component id"))
    }

    /// A component list: count, then id gaps and encodings, ids increasing; appended to `out`.
    fn read_list(
        &self,
        r: &mut BitReader<'_>,
        out: &mut Decoded,
        not_in: Option<StateRef<'_>>,
        exact: bool,
    ) -> Result<(), ReplicationError> {
        let registered = self.streams.len();
        let n = read_component_count(r, registered)?;
        let mut prev: Option<u16> = None;
        for _ in 0..n {
            let gap = r.read_varuint()?;
            let id = match prev {
                None => Some(gap),
                Some(p) => u64::from(p).checked_add(gap).and_then(|i| i.checked_add(1)),
            }
            .filter(|i| *i < registered as u64)
            .ok_or(protocol("an unknown component id"))?;
            let id = ComponentNetId::new(id as u16);
            if not_in.is_some_and(|b| b.contains(id)) {
                return Err(protocol("a delta adding a component its baseline holds"));
            }
            let c = self.snapshot_component(id)?;
            let start = out.bytes.len();
            let bits = (c.read_value[c.form(exact)])(r, &mut out.bytes)?;
            out.comps.push(Comp::appended(id, bits, start, &out.bytes));
            prev = Some(id.index());
        }
        Ok(())
    }

    /// A delta against `base`, appended to `out`: a changed flag per base component, then each
    /// changed one's delta or removal, then any additions.
    fn read_delta(
        &self,
        base: StateRef<'_>,
        r: &mut BitReader<'_>,
        out: &mut Decoded,
    ) -> Result<(), ReplicationError> {
        let first = out.comps.len();
        out.flags.clear();
        for _ in 0..base.len() {
            out.flags.push(r.read_bool()?);
        }
        for (k, (id, bits, bytes)) in base.iter().enumerate() {
            let start = out.bytes.len();
            if !out.flags[k] {
                out.bytes.extend_from_slice(bytes);
                out.comps.push(Comp::appended(id, bits, start, &out.bytes));
                continue;
            }
            if r.read_bool()? {
                let c = self.snapshot_component(id)?;
                let bits = (c.delta_decode[c.form(base.exact)])(bytes, r, &mut out.bytes)?;
                out.comps.push(Comp::appended(id, bits, start, &out.bytes));
            }
        }
        if r.read_bool()? {
            let added = out.comps.len();
            self.read_list(r, out, Some(base), base.exact)?;
            if out.comps.len() == added {
                return Err(protocol("an empty list of additions"));
            }
            out.comps[first..].sort_unstable_by_key(|c| c.id);
        }
        Ok(())
    }

    /// REPL-47: on a sampled tick, the digest of a decoded `SnapshotMsg`, over each listed
    /// entity's whole state at the message's tick (what a delta decoded to), in wire order. An
    /// entity whose baseline was gone is left out and the count says so.
    #[cfg(feature = "tools")]
    fn sample_digest(&mut self, tick: u64, decoded: &Decoded) {
        if !self.digest_sampler.is_some_and(|d| d.due(tick)) {
            return;
        }
        let mut hash = crate::digest::Fnv::default();
        let mut entities = 0u32;
        #[cfg(feature = "test-faults")]
        let mut flip = crate::faults::digest_flip_tick() == Some(tick);
        for s in &decoded.entities {
            if let Some(state) = decoded.state(s) {
                #[cfg(feature = "test-faults")]
                if flip && let Some((id, bits, bytes)) = state.iter().next() {
                    flip = false;
                    let mut wrong = bytes.to_vec();
                    wrong[0] ^= 1;
                    let rest = state.iter().skip(1);
                    hash.entity(
                        s.net,
                        state.exact,
                        state.len(),
                        std::iter::once((id, bits, &wrong[..])).chain(rest),
                    );
                    entities += 1;
                    continue;
                }
                hash.entity(s.net, state.exact, state.len(), state.iter());
                entities += 1;
            }
        }
        let Some(ring) = self.digests.as_mut() else {
            return;
        };
        ring.push(crate::digest::SnapshotDigest {
            tick,
            piece: decoded
                .entities
                .first()
                .map_or(u64::MAX, |s| u64::from(s.net.to_bits())),
            connection: self.connection.unwrap_or(ConnectionId(0)),
            digest: hash.finish(),
            entities,
        });
    }

    /// REPL-47 (`tools`): digest every `SnapshotMsg` received for a tick divisible by the
    /// sampler's `every_ticks`, or none (`None`, the default).
    #[cfg(feature = "tools")]
    pub fn set_digest_sampler(&mut self, sampler: Option<crate::digest::DigestSampler>) {
        self.digest_sampler = sampler;
        if sampler.is_some() && self.digests.is_none() {
            self.digests = Some(crate::digest::DigestRing::new());
        }
    }

    /// The last [`crate::DIGEST_RING`] snapshot digests, oldest first. `connection` is this
    /// client's connection to the server, whose id the server's side does not share.
    #[cfg(feature = "tools")]
    pub fn snapshot_digests(&self) -> impl Iterator<Item = &crate::digest::SnapshotDigest> + '_ {
        self.digests.iter().flat_map(|r| r.iter())
    }

    /// Records a decoded `SnapshotMsg` in the history and applies what is newer than each
    /// proxy's state.
    fn apply_snapshot(
        &mut self,
        world: &mut World,
        tick: u64,
        decoded: &Decoded,
        nacks: &mut Vec<NetEntity>,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        #[cfg(feature = "tools")]
        self.sample_digest(tick, decoded);
        self.heard(tick);
        let newest = self.newest.map_or(tick, |n| n.max(tick));
        self.newest = Some(newest);
        self.history.set_newest(newest);
        for s in &decoded.entities {
            if self.gone.contains(&s.net) {
                report.dropped_unknown += 1;
                continue;
            }
            // Unmapped with `events` past this tick: its `Spawn` (sent at or before the tick)
            // came, and its `Despawn` overtook this message. Neither applied nor buffered. A
            // `SpawnBatch` on `blob` can still come for an unmapped entity, but not for one a
            // `SnapshotMsg` names: the server sends nothing about a batch's entity before the
            // batch is acked, so by then the client holds it (REPL-10).
            if !self.map.contains(s.net) && self.events_tick.is_some_and(|t| t > tick) {
                report.dropped_unknown += 1;
                continue;
            }
            let Some(state) = decoded.state(s) else {
                // A message older than state the client already holds needs no baseline: its
                // baseline may have left the ring behind that newer state.
                let newer_held = self.history.newest_tick(s.net).is_some_and(|at| at >= tick)
                    || self.map.state_tick(s.net).is_some_and(|at| at >= tick);
                if newer_held {
                    report.dropped_stale += 1;
                    continue;
                }
                // A message older than the newest server tick heard (on either channel) for an
                // entity the client neither holds nor buffers: one whose `Despawn` overtook it.
                if self.server_tick.is_some_and(|t| tick < t)
                    && !self.map.contains(s.net)
                    && !self.history.contains(s.net)
                {
                    report.dropped_unknown += 1;
                    continue;
                }
                report.missing_baseline += 1;
                if tick == newest
                    // Throttle: one nack per entity per quarter second of ticks.
                    && self.nack_due(s.net, tick)
                    && nacks.len() < MAX_NACK
                {
                    nacks.push(s.net);
                }
                continue;
            };
            if s.full {
                report.full_states += 1;
            } else {
                report.deltas += 1;
            }
            let entity = self.map.entity(s.net);
            let last = self.history.newest_tick(s.net);
            // The entity's states that left the ring go as it gets a new one; its newest stays.
            self.history.insert(s.net, tick, state);
            if entity.is_none() && last.is_none_or(|at| at < tick) {
                if let Some(at) = last {
                    self.buffered.remove(&(at, s.net));
                }
                self.buffered.insert((tick, s.net));
            }
            match entity {
                Some(entity) => {
                    if self.map.state_tick(s.net).is_some_and(|at| tick < at) {
                        report.dropped_stale += 1;
                        continue;
                    }
                    self.apply_state(world, s.net, entity, tick, state, report)?;
                }
                None => report.buffered += 1,
            }
        }
        Ok(())
    }

    /// Makes the proxy's snapshot-stream components `state`: inserts the ones that differ and
    /// removes the absent ones.
    fn apply_state(
        &mut self,
        world: &mut World,
        net: NetEntity,
        entity: Entity,
        tick: u64,
        state: StateRef<'_>,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        self.map.set_state_tick(net, tick);
        let owned = self.owned_at(net, tick);
        let registry = Arc::clone(&self.registry);
        for c in registry.components() {
            if self.streams[usize::from(c.net_id.index())] != StreamKind::Snapshot {
                continue;
            }
            if !world.is_alive(entity) {
                // A sink despawned it: the rest is skipped, and it is unmapped next receive.
                break;
            }
            let held = state.get(c.net_id);
            let exact = state.exact && c.owner_exact();
            if self.sinks.tracked(c.net_id) {
                match held {
                    Some((bits, bytes)) => self.deliver(
                        world, net, entity, tick, c, bits, bytes, exact, owned, report,
                    )?,
                    None => self.remove_tracked(world, net, entity, tick, c, report)?,
                }
                continue;
            }
            match held {
                Some((_, bytes)) => {
                    if (c.apply[c.form(exact)])(
                        world,
                        entity,
                        &mut BitReader::new(bytes),
                        &mut self.scratch,
                    )? {
                        report.updated += 1;
                        self.notice(c.net_id, entity, net, tick, false);
                    }
                }
                None => {
                    if (c.remove)(world, entity)? {
                        report.removed += 1;
                        self.notice(c.net_id, entity, net, tick, true);
                    }
                }
            }
        }
        Ok(())
    }

    /// Drops buffered states older than a second, and the oldest beyond `MAX_BUFFERED`
    /// entities. States that left the ring go as each entity gets a new one
    /// ([`Self::apply_snapshot`]), so this costs what it removes.
    fn prune(&mut self, report: &mut ApplyReport) {
        let Some(newest) = self.newest else {
            return;
        };
        let buffer_from = newest.saturating_sub(u64::from(self.server_tick_rate.unwrap_or(60)));
        while let Some(&(at, net)) = self.buffered.first()
            && (at < buffer_from || self.buffered.len() > MAX_BUFFERED)
        {
            self.buffered.pop_first();
            self.history.remove(net);
            report.buffer_dropped += 1;
            self.pruned.insert(net, at);
            while self.pruned.len() > MAX_BUFFERED {
                self.pruned.pop_first();
            }
        }
        let ring = u64::from(self.ring_ticks);
        if !self.nacked.is_empty() {
            // A nack whose ring ends past `u64::MAX` is still inside it.
            self.nacked
                .retain(|_, at| at.checked_add(ring).is_none_or(|end| end > newest));
        }
    }

    /// [`Self::decode_snapshot`] into a buffer of its own.
    #[cfg(test)]
    fn decode(&self, bytes: &[u8]) -> Result<(u64, Decoded), ReplicationError> {
        let mut out = Decoded::default();
        let tick = self.decode_snapshot(bytes, &mut Vec::new(), &mut out)?;
        Ok((tick, out))
    }

    fn heard(&mut self, tick: u64) {
        self.server_tick = Some(self.server_tick.map_or(tick, |t| t.max(tick)));
    }
}

/// Writes `owner` as the proxy's `Owner` (`None`: removes it).
/// Checks one server `Rpc` message and delivers it into its [`crate::RpcInbox`]; its id.
/// Anything wrong with it is a protocol error.
pub(crate) fn client_rpc(
    registry: &ReplicationRegistry,
    world: &mut World,
    from: ConnectionId,
    on_events: bool,
    bytes: &[u8],
) -> Result<u16, ReplicationError> {
    let mut r = BitReader::new(bytes);
    let (tick, id) =
        wire::read_rpc_header(&mut r).map_err(|_| protocol("a malformed `Rpc` header"))?;
    let rpc = registry.rpc(id).ok_or(protocol("an unknown RPC id"))?;
    if rpc.direction == RpcDirection::ToServer {
        return Err(protocol("a client-to-server RPC from the server"));
    }
    if rpc.reliable != on_events {
        return Err(protocol("an RPC on the wrong channel"));
    }
    let multicast = rpc.direction == RpcDirection::Multicast;
    let header = RPC_HEADER_BITS + if multicast { RPC_ABOUT_BITS } else { 0 };
    if bytes.len() > (header / 8) as usize + MAX_RPC_BYTES {
        return Err(protocol("an RPC over 1,024 bytes"));
    }
    let about = if multicast {
        Some(NetEntity::from_bits(r.read_bits(32)? as u32))
    } else {
        None
    };
    rpc.deliver
        .deliver(world, &mut r, from, tick, about)
        .map_err(|_| protocol("a malformed RPC payload"))?;
    Ok(id)
}

fn set_owner(world: &mut World, entity: Entity, owner: Option<Owner>) {
    let written = match owner {
        Some(o) => world.insert(entity, o),
        None => world.remove::<Owner>(entity),
    };
    if let Err(error) = written {
        tracing::warn!(%error, "replication could not write a proxy's `Owner`");
    }
}

#[cfg(test)]
mod tests;
