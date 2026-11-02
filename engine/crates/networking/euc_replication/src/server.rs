//! The server core: NetEntity ids, the per-client views and the full-state send (REPL-03).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World};
use euc_transport::{
    ChannelId, Connection, ConnectionId, DisconnectReason, Endpoint, SendError, TransportEvents,
};

use crate::state::{ReplicatedState, SendReport};
use crate::wire::{self, Enc, Hello, DYNAMIC_INDEX_LIMIT, KIND_HELLO, WIRE_VERSION};
use crate::{
    ComponentNetId, NetClass, NetEntity, NetId, NetReplicate, Owner, ReplicationChannels,
    ReplicationCondition, ReplicationError, ReplicationRegistry, StreamKind,
};

/// The tick rate a server's `Hello` carries until [`ReplicationServer::set_tick_rate`].
const DEFAULT_TICK_RATE: u16 = 60;

/// The server's record of a replicated entity.
#[derive(Debug)]
struct Record {
    entity: Entity,
    class: NetClass,
    template: Option<AssetId>,
}

/// One connection's view: what transport has accepted for it.
#[derive(Debug, Default)]
struct ClientView {
    hello_sent: bool,
    hello_ok: bool,
    spawned: BTreeMap<NetEntity, Spawned>,
}

/// A spawned entity in a client's view.
#[derive(Debug)]
struct Spawned {
    /// The bytes last accepted on `events` per component; `None` when it went as absent.
    /// Event-stream components are always tracked: a missing entry is absent. Snapshot
    /// components are tracked from `Spawn`, and while the entity is oversize.
    reliable: BTreeMap<ComponentNetId, Option<Enc>>,
    /// `reliable` covers every snapshot component (a missing entry is absent). False once a
    /// chunk listing the entity is accepted.
    snapshot_known: bool,
}

/// One entity's encoded state this tick, before per-client filtering.
struct Gathered {
    owner: Option<ConnectionId>,
    components: Vec<(ComponentNetId, Enc)>,
}

/// What a send to one connection did.
enum Put {
    Sent,
    Blocked,
    TooBig,
    Closed,
    Failed,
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
pub struct ReplicationServer {
    registry: Arc<ReplicationRegistry>,
    channels: ReplicationChannels,
    /// Per component, by net id.
    meta: Vec<(StreamKind, ReplicationCondition)>,
    tick_rate: u16,
    table: BTreeMap<NetEntity, Record>,
    by_entity: BTreeMap<u64, NetEntity>,
    /// Per index, the generation of the latest NetEntity there.
    generations: Vec<u16>,
    free: BTreeSet<u32>,
    /// Despawned ids some view still holds.
    retired: BTreeSet<NetEntity>,
    clients: BTreeMap<ConnectionId, ClientView>,
    last_sent: Option<u64>,
    dropped_messages: u64,
    /// Entities a failure was logged for, so each is logged once.
    logged: BTreeSet<u64>,
}

impl std::fmt::Debug for ReplicationServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplicationServer")
            .field("entities", &self.table.len())
            .field("clients", &self.clients.len())
            .field("last_sent", &self.last_sent)
            .finish_non_exhaustive()
    }
}

impl ReplicationServer {
    pub fn new(registry: Arc<ReplicationRegistry>, channels: ReplicationChannels) -> Self {
        let meta = registry
            .components()
            .map(|c| (c.desc.stream, c.desc.condition))
            .collect();
        Self {
            registry,
            channels,
            meta,
            tick_rate: DEFAULT_TICK_RATE,
            table: BTreeMap::new(),
            by_entity: BTreeMap::new(),
            generations: Vec::new(),
            free: BTreeSet::new(),
            retired: BTreeSet::new(),
            clients: BTreeMap::new(),
            last_sent: None,
            dropped_messages: 0,
            logged: BTreeSet::new(),
        }
    }

    /// The tick rate the server's `Hello` announces; the plugin sets it from the kernel clock.
    pub fn set_tick_rate(&mut self, hz: u16) {
        self.tick_rate = hz;
    }

    /// Applies disconnects, reconciles with `Endpoint::connections()`, reads `Hello`s, drops
    /// every other client message. `Err` only for `WrongWorld`.
    pub fn receive(
        &mut self,
        world: &mut World,
        endpoint: &mut Endpoint,
        events: &TransportEvents,
        tick: u64,
    ) -> Result<(), ReplicationError> {
        self.registry.check_world(world)?;
        for (id, _) in &events.disconnected {
            self.clients.remove(id);
        }
        self.reconcile(endpoint, tick);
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
            if view.hello_ok {
                if m.channel == self.channels.events && m.payload.first() == Some(&KIND_HELLO) {
                    refused.push((m.connection, wire::protocol("a second `Hello`")));
                } else {
                    // REPL-05 gives client messages a meaning; until then none is decoded.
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
                    .check_remote(h.schema_hash, h.class_table_hash)
                    .map(|()| h)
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
        Ok(())
    }

    /// Assigns ids, diffs each live client's view and sends; does nothing for a tick already
    /// sent. `Err` only for `WrongWorld`: a failure for one entity or client is counted and
    /// logged once per entity, and the tick goes on.
    pub fn send(
        &mut self,
        world: &mut World,
        endpoint: &mut Endpoint,
        tick: u64,
    ) -> Result<SendReport, ReplicationError> {
        self.registry.check_world(world)?;
        let mut report = SendReport::default();
        if self.last_sent == Some(tick) {
            return Ok(report);
        }
        self.last_sent = Some(tick);
        self.reconcile(endpoint, tick);
        self.assign(world, &mut report);
        let current = self.gather(world, &mut report);
        report.entities = u32::try_from(self.table.len()).unwrap_or(u32::MAX);
        let ids: Vec<ConnectionId> = self.clients.keys().copied().collect();
        for id in ids {
            let Some(conn) = endpoint.connection_mut(id) else {
                continue;
            };
            if !conn.is_connected() {
                continue;
            }
            let Some(view) = self.clients.get_mut(&id) else {
                continue;
            };
            if !view.hello_ok {
                continue;
            }
            report.clients += 1;
            send_client(
                SendCtx {
                    registry: &self.registry,
                    channels: self.channels,
                    meta: &self.meta,
                    table: &self.table,
                    current: &current,
                    logged: &mut self.logged,
                    tick,
                    id,
                },
                conn,
                view,
                &mut report,
            );
        }
        self.free_retired();
        Ok(report)
    }

    pub fn net_entity(&self, entity: Entity) -> Option<NetEntity> {
        self.by_entity.get(&entity.to_bits()).copied()
    }

    /// What `connection` should hold now: its spawned entities and their filtered components.
    /// `None` when the connection is unknown; empty until its `Hello` passes.
    pub fn view(&self, world: &World, connection: ConnectionId) -> Option<ReplicatedState> {
        let view = self.clients.get(&connection)?;
        let mut state = ReplicatedState::default();
        for net in view.spawned.keys() {
            let Some(rec) = self.table.get(net) else {
                continue;
            };
            if !world.is_alive(rec.entity) {
                continue;
            }
            let owner = world.get::<Owner>(rec.entity).map(|o| o.0);
            state.add(&self.registry, world, *net, rec.entity, |id| {
                passes(self.meta[usize::from(id.index())].1, owner, connection)
            });
        }
        Some(state)
    }

    /// Client messages dropped undecoded: everything after a client's `Hello` until REPL-05,
    /// and anything on another channel before it.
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
    fn reconcile(&mut self, endpoint: &mut Endpoint, tick: u64) {
        self.clients.retain(|id, _| {
            endpoint
                .connection(*id)
                .is_some_and(Connection::is_connected)
        });
        let live: Vec<ConnectionId> = endpoint
            .connections()
            .filter(|c| c.is_connected())
            .map(Connection::id)
            .collect();
        for id in live {
            self.clients.entry(id).or_default();
        }
        let hello = Hello {
            version: WIRE_VERSION,
            schema_hash: self.registry.schema_hash(),
            class_table_hash: self.registry.class_table_hash(),
            tick_rate: self.tick_rate,
            server_tick: tick,
        }
        .encode();
        for (id, view) in &mut self.clients {
            if view.hello_sent {
                continue;
            }
            if let Some(conn) = endpoint.connection_mut(*id)
                && conn.send(self.channels.events, &hello).is_ok()
            {
                view.hello_sent = true;
            }
        }
        self.free_retired();
    }

    /// Retires stale ids, frees retired ones no view holds, assigns new ones and restores
    /// `NetId`s.
    fn assign(&mut self, world: &mut World, report: &mut SendReport) {
        let stale: Vec<NetEntity> = self
            .table
            .iter()
            .filter(|(_, r)| {
                !world.is_alive(r.entity)
                    || world
                        .get::<NetReplicate>(r.entity)
                        .is_none_or(|nr| nr.class != r.class || nr.template != r.template)
            })
            .map(|(n, _)| *n)
            .collect();
        let mut left: Vec<Entity> = Vec::new();
        for net in stale {
            let Some(rec) = self.table.remove(&net) else {
                continue;
            };
            self.by_entity.remove(&rec.entity.to_bits());
            self.logged.remove(&rec.entity.to_bits());
            self.retired.insert(net);
            if world.is_alive(rec.entity) {
                left.push(rec.entity);
            }
        }
        self.free_retired();
        let unassigned: Vec<(Entity, NetClass, Option<AssetId>)> = world
            .entities()
            .filter(|e| !self.by_entity.contains_key(&e.to_bits()))
            .filter_map(|e| {
                world
                    .get::<NetReplicate>(e)
                    .map(|nr| (e, nr.class, nr.template))
            })
            .collect();
        for (entity, class, template) in unassigned {
            if self.registry.class_desc(class).is_none() {
                report.encode_errors += 1;
                if self.logged.insert(entity.to_bits()) {
                    tracing::warn!(
                        entity = %entity.agent_id(),
                        class = class.index(),
                        "a `NetReplicate` names a class the registry does not hold; not replicated"
                    );
                }
                continue;
            }
            let Some(net) = self.allocate() else {
                report.waiting += 1;
                if self.logged.insert(entity.to_bits()) {
                    tracing::warn!(
                        entity = %entity.agent_id(),
                        "no dynamic NetEntity index is free; the entity waits"
                    );
                }
                continue;
            };
            self.logged.remove(&entity.to_bits());
            self.table.insert(
                net,
                Record {
                    entity,
                    class,
                    template,
                },
            );
            self.by_entity.insert(entity.to_bits(), net);
        }
        // A stale entity that got no new id (it lost `NetReplicate`, or names a class the
        // registry does not hold) loses its `NetId`; one that was reassigned gets its new one
        // below.
        for entity in left {
            if !self.by_entity.contains_key(&entity.to_bits())
                && world.get::<NetId>(entity).is_some()
                && let Err(e) = world.remove::<NetId>(entity)
            {
                tracing::warn!("replication could not remove a stale `NetId`: {e}");
            }
        }
        for (net, rec) in &self.table {
            if world.get::<NetId>(rec.entity) != Some(&NetId(*net))
                && let Err(e) = world.insert(rec.entity, NetId(*net))
            {
                tracing::warn!("replication could not restore a `NetId`: {e}");
            }
        }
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
            let held = clients.values().any(|v| v.spawned.contains_key(net));
            if !held {
                free.insert(net.index());
            }
            held
        });
    }

    /// Every live replicated entity's encoded components, once per tick.
    fn gather(&mut self, world: &World, report: &mut SendReport) -> BTreeMap<NetEntity, Gathered> {
        let mut out = BTreeMap::new();
        for (net, rec) in &self.table {
            let mut components = Vec::new();
            for c in self.registry.components() {
                match Enc::new(c.max_bits, |w| (c.encode)(world, rec.entity, w)) {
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
            out.insert(
                *net,
                Gathered {
                    owner: world.get::<Owner>(rec.entity).map(|o| o.0),
                    components,
                },
            );
        }
        out
    }
}

/// Whether a component with `condition` goes to `client` on an entity owned by `owner`.
fn passes(
    condition: ReplicationCondition,
    owner: Option<ConnectionId>,
    client: ConnectionId,
) -> bool {
    match condition {
        ReplicationCondition::All => true,
        ReplicationCondition::OwnerOnly => owner == Some(client),
        ReplicationCondition::SkipOwner => owner != Some(client),
        // Teams arrive with REPL-06 and custom conditions with REPL-17: until then, withheld.
        ReplicationCondition::TeamOnly | ReplicationCondition::Custom(_) => false,
    }
}

struct SendCtx<'a> {
    registry: &'a ReplicationRegistry,
    channels: ReplicationChannels,
    meta: &'a [(StreamKind, ReplicationCondition)],
    table: &'a BTreeMap<NetEntity, Record>,
    current: &'a BTreeMap<NetEntity, Gathered>,
    logged: &'a mut BTreeSet<u64>,
    tick: u64,
    id: ConnectionId,
}

impl SendCtx<'_> {
    fn filtered<'g>(
        &self,
        g: &'g Gathered,
        stream: Option<StreamKind>,
    ) -> Vec<(ComponentNetId, &'g Enc)> {
        g.components
            .iter()
            .filter(|(id, _)| {
                let (s, condition) = self.meta[usize::from(id.index())];
                stream.is_none_or(|want| want == s) && passes(condition, g.owner, self.id)
            })
            .map(|(id, enc)| (*id, enc))
            .collect()
    }

    fn log_once(&mut self, net: NetEntity, what: &str) {
        if let Some(rec) = self.table.get(&net)
            && self.logged.insert(rec.entity.to_bits())
        {
            tracing::warn!(
                entity = %rec.entity.agent_id(),
                net = net.to_bits(),
                connection = self.id.0,
                "replication: {what}"
            );
        }
    }
}

/// An entity listed in a chunk, with its filtered snapshot components.
type Listed<'a> = (NetEntity, Vec<(ComponentNetId, &'a Enc)>);

/// Stops a client's reliable writes for the tick, counting the client once.
fn block(report: &mut SendReport, reliable: &mut bool) {
    if *reliable {
        report.blocked += 1;
    }
    *reliable = false;
}

fn put(
    conn: &mut Connection,
    channel: ChannelId,
    bytes: Result<Vec<u8>, euc_transport::BitError>,
    report: &mut SendReport,
) -> Put {
    let Ok(bytes) = bytes else {
        report.encode_errors += 1;
        return Put::Failed;
    };
    match conn.send(channel, &bytes) {
        Ok(_) => {
            report.messages += 1;
            report.bytes += bytes.len() as u64;
            Put::Sent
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

/// One client's send: `Despawn`s, `Spawn`s, `EventState`s, then snapshot chunks.
fn send_client(
    mut cx: SendCtx<'_>,
    conn: &mut Connection,
    view: &mut ClientView,
    report: &mut SendReport,
) {
    let tick = cx.tick;
    let events = cx.channels.events;
    let mut reliable = true;

    // 1. Despawns.
    let gone: Vec<NetEntity> = view
        .spawned
        .keys()
        .filter(|n| !cx.table.contains_key(n))
        .copied()
        .collect();
    for net in gone {
        match put(conn, events, wire::despawn(tick, net), report) {
            Put::Sent => {
                view.spawned.remove(&net);
            }
            Put::Blocked => {
                block(report, &mut reliable);
                break;
            }
            Put::Closed => return,
            Put::TooBig | Put::Failed => {}
        }
    }

    // 2. Spawns, in NetEntity order. An index is only reused once every view dropped it, so a
    // reused index's `Despawn` always went first.
    if reliable {
        for (net, rec) in cx.table {
            if view.spawned.contains_key(net) {
                continue;
            }
            let Some(g) = cx.current.get(net) else {
                continue;
            };
            let components = cx.filtered(g, None);
            let msg = wire::spawn(tick, *net, rec.class, rec.template, &components);
            match put(conn, events, msg, report) {
                Put::Sent => {
                    let reliable = components
                        .iter()
                        .map(|(id, enc)| (*id, Some((*enc).clone())))
                        .collect();
                    view.spawned.insert(
                        *net,
                        Spawned {
                            reliable,
                            snapshot_known: true,
                        },
                    );
                }
                Put::Blocked => {
                    block(report, &mut reliable);
                    break;
                }
                Put::Closed => return,
                Put::TooBig => cx.log_once(*net, "a `Spawn` larger than the `events` limit"),
                Put::Failed => cx.log_once(*net, "a `Spawn` failed to encode"),
            }
        }
    }

    // 3. EventStates, and which entities fit a chunk.
    let limit_bits = 8 * conn.max_unreliable_bytes().min(
        conn.layout()
            .get(cx.channels.snapshot)
            .map_or(0, |d| d.max_message_bytes),
    ) as u64;
    let mut chunkable: Vec<(Listed<'_>, u64)> = Vec::new();
    let nets: Vec<NetEntity> = view.spawned.keys().copied().collect();
    'entities: for net in nets {
        let Some(g) = cx.current.get(&net) else {
            continue;
        };
        let snapshot = cx.filtered(g, Some(StreamKind::Snapshot));
        let bits = wire::entity_bits(snapshot.iter().copied());
        let oversize = wire::chunk_bits(1, bits) > limit_bits;
        if reliable {
            let Some(sp) = view.spawned.get_mut(&net) else {
                continue;
            };
            for c in cx.registry.components() {
                let (stream, condition) = cx.meta[usize::from(c.net_id.index())];
                let is_event = stream == StreamKind::Event;
                if !is_event && !oversize {
                    continue;
                }
                let now = g
                    .components
                    .iter()
                    .find(|(id, _)| *id == c.net_id)
                    .filter(|_| passes(condition, g.owner, cx.id))
                    .map(|(_, enc)| enc);
                let known = match sp.reliable.get(&c.net_id) {
                    Some(last) => Some(last.as_ref()),
                    None if is_event || sp.snapshot_known => Some(None),
                    None => None,
                };
                if known == Some(now) {
                    continue;
                }
                match put(
                    conn,
                    events,
                    wire::event_state(tick, net, c.net_id, now),
                    report,
                ) {
                    Put::Sent => {
                        sp.reliable.insert(c.net_id, now.cloned());
                    }
                    Put::Blocked => {
                        block(report, &mut reliable);
                        if !oversize {
                            chunkable.push(((net, snapshot), bits));
                        }
                        continue 'entities;
                    }
                    Put::Closed => return,
                    Put::TooBig => cx.log_once(net, "a component larger than the `events` limit"),
                    Put::Failed => cx.log_once(net, "an `EventState` failed to encode"),
                }
            }
        }
        if !oversize {
            chunkable.push(((net, snapshot), bits));
        }
    }

    // 4. Snapshot chunks, packed greedily in NetEntity order and queued from chunk `tick % n`.
    let mut chunks: Vec<(Vec<Listed<'_>>, u64)> = Vec::new();
    let mut open: Vec<Listed<'_>> = Vec::new();
    let mut body = 0u64;
    for ((net, components), bits) in chunkable {
        if !open.is_empty() && wire::chunk_bits(open.len() + 1, body + bits) > limit_bits {
            chunks.push((std::mem::take(&mut open), body));
            body = 0;
        }
        open.push((net, components));
        body += bits;
    }
    if !open.is_empty() {
        chunks.push((open, body));
    }
    let n = chunks.len();
    if n == 0 {
        return;
    }
    let start = (tick % n as u64) as usize;
    for k in 0..n {
        let (entities, body) = &chunks[(start + k) % n];
        let bits = wire::chunk_bits(entities.len(), *body);
        match put(
            conn,
            cx.channels.snapshot,
            wire::chunk(tick, entities, bits),
            report,
        ) {
            Put::Sent => {
                for (net, _) in entities {
                    if let Some(sp) = view.spawned.get_mut(net) {
                        sp.reliable.retain(|id, _| {
                            cx.meta[usize::from(id.index())].0 == StreamKind::Event
                        });
                        sp.snapshot_known = false;
                    }
                }
            }
            Put::Closed => return,
            Put::Blocked | Put::TooBig | Put::Failed => {}
        }
    }
}
