//! The client core: the handshake, and applying the server's messages (REPL-03).

use std::collections::BTreeSet;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World};
use euc_transport::{BitReader, ConnectionId, DisconnectReason, Endpoint, TransportEvents};

use crate::state::{ApplyReport, NetDespawned, NetEntityMap, NetSpawned, ReplicatedState};
use crate::wire::{
    check_padding, protocol, read_component_count, read_component_id, read_entity_count,
    read_net_entity, Hello, DYNAMIC_INDEX_LIMIT, KIND_CHUNK, KIND_DESPAWN, KIND_EVENT_STATE,
    KIND_HELLO, KIND_SPAWN, WIRE_VERSION,
};
use crate::{
    ComponentNetId, NetClass, NetEntity, NetId, NetReplicate, ReplicationChannels,
    ReplicationError, ReplicationRegistry, StreamKind,
};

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
    hello_sent: bool,
    hello_ok: bool,
    server_tick: Option<u64>,
    server_tick_rate: Option<u16>,
    scratch: Vec<u8>,
    listed: Vec<ComponentNetId>,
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
        Self {
            registry,
            channels,
            streams,
            map: NetEntityMap::default(),
            gone: BTreeSet::new(),
            connection: None,
            hello_sent: false,
            hello_ok: false,
            server_tick: None,
            server_tick_rate: None,
            scratch: Vec::new(),
            listed: Vec::new(),
        }
    }

    /// Sends the `Hello` once connected; applies `events` messages in order, then snapshot
    /// chunks. A refused server `Hello` or a malformed `events` message disconnects and returns
    /// the error; a malformed chunk is dropped and counted. When the connection goes, every
    /// proxy is despawned.
    pub fn receive(
        &mut self,
        world: &mut World,
        endpoint: &mut Endpoint,
        events: &TransportEvents,
    ) -> Result<ApplyReport, ReplicationError> {
        self.registry.check_world(world)?;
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
            let hello = Hello {
                version: WIRE_VERSION,
                schema_hash: self.registry.schema_hash(),
                class_table_hash: self.registry.class_table_hash(),
                tick_rate: 0,
                server_tick: 0,
            };
            if let Some(conn) = endpoint.connection_mut(id)
                && conn.send(self.channels.events, &hello.encode()).is_ok()
            {
                self.hello_sent = true;
            }
        }
        self.unmap_despawned(world, &mut report);
        for m in &events.messages {
            if m.connection != id || m.channel != self.channels.events {
                continue;
            }
            if let Err(e) = self.on_event(world, &m.payload, &mut report) {
                tracing::warn!(error = %e, "replication refused the server; disconnecting");
                endpoint.disconnect(id, DisconnectReason::ProtocolError);
                return Err(e);
            }
        }
        for m in &events.messages {
            if m.connection != id || m.channel != self.channels.snapshot || !self.hello_ok {
                continue;
            }
            if self.validate_chunk(&m.payload).is_err() {
                report.malformed += 1;
                continue;
            }
            self.apply_chunk(world, &m.payload, &mut report)?;
        }
        Ok(report)
    }

    pub fn map(&self) -> &NetEntityMap {
        &self.map
    }

    /// The latest server tick heard: the `Hello`'s, then each message's. `Some` once the
    /// server's `Hello` has passed; `None` before it and after the connection goes.
    pub fn server_tick(&self) -> Option<u64> {
        self.server_tick
    }

    /// The tick rate the server's `Hello` announced.
    pub fn server_tick_rate(&self) -> Option<u16> {
        self.server_tick_rate
    }

    /// What this client holds now, in the form `ReplicationServer::view` gives.
    pub fn state(&self, world: &World) -> ReplicatedState {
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
        for (net, entity) in mapped {
            if world.is_alive(entity) {
                let _ = world.despawn(entity);
            }
            world.send_event(NetDespawned { net });
            report.despawned += 1;
        }
        self.map.clear();
        self.gone.clear();
        self.hello_sent = false;
        self.hello_ok = false;
        self.server_tick = None;
        self.server_tick_rate = None;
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
            self.map.remove(net);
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
            self.hello_ok = true;
            self.server_tick = Some(hello.server_tick);
            self.server_tick_rate = Some(hello.tick_rate);
            return Ok(());
        }
        let malformed = |e: ReplicationError| match e {
            ReplicationError::Protocol { .. } => e,
            _ => protocol("a malformed `events` message"),
        };
        self.validate_event(bytes).map_err(malformed)?;
        self.apply_event(world, bytes, report)
    }

    /// The component list of a `Spawn` or chunk entry, decoded and dropped.
    fn skip_components(
        &self,
        r: &mut BitReader<'_>,
        snapshot_only: bool,
    ) -> Result<(), ReplicationError> {
        let registered = self.streams.len();
        let n = read_component_count(r, registered)?;
        let mut prev = None;
        for _ in 0..n {
            let id = read_component_id(r, registered, prev)?;
            if snapshot_only && self.streams[usize::from(id.index())] != StreamKind::Snapshot {
                return Err(protocol("an event-stream component in a snapshot chunk"));
            }
            let c = self
                .registry
                .component(id)
                .ok_or(protocol("an unknown component id"))?;
            (c.skip)(r)?;
            prev = Some(id);
        }
        Ok(())
    }

    fn validate_event(&self, bytes: &[u8]) -> Result<(), ReplicationError> {
        let mut r = BitReader::new(bytes);
        let kind = r.read_bits(8)? as u8;
        match kind {
            KIND_SPAWN => {
                r.read_bits(64)?;
                let net = read_net_entity(&mut r, None)?;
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
                self.skip_components(&mut r, false)?;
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
            KIND_HELLO => return Err(protocol("a second `Hello`")),
            _ => return Err(protocol("an unknown message kind on `events`")),
        }
        check_padding(&mut r)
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
        self.heard(tick);
        let net = NetEntity::from_bits(r.read_bits(32)? as u32);
        match kind {
            KIND_SPAWN => {
                let class = NetClass::new(r.read_bits(16)? as u16);
                let template = if r.read_bool()? {
                    let lo = u128::from(r.read_bits(64)?);
                    let hi = u128::from(r.read_bits(64)?);
                    Some(AssetId(hi << 64 | lo))
                } else {
                    None
                };
                let entity = world.spawn();
                world.insert(entity, NetId(net))?;
                world.insert(entity, NetReplicate { class, template })?;
                let n = r.read_varuint()?;
                for _ in 0..n {
                    let id = ComponentNetId::new(r.read_varuint()? as u16);
                    let c = self
                        .registry
                        .component(id)
                        .ok_or(protocol("an unknown component id"))?;
                    (c.apply)(world, entity, &mut r, &mut self.scratch)?;
                }
                self.map.insert(net, entity, tick);
                world.send_event(NetSpawned { entity, net });
                report.spawned += 1;
            }
            KIND_DESPAWN => {
                if self.gone.remove(&net) {
                    return Ok(());
                }
                if let Some(entity) = self.map.remove(net) {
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
                if self.streams[usize::from(id.index())] == StreamKind::Snapshot {
                    if self.map.state_tick(net).is_some_and(|t| tick < t) {
                        report.dropped_stale += 1;
                        return Ok(());
                    }
                    self.map.set_state_tick(net, tick);
                }
                if present {
                    if (c.apply)(world, entity, &mut r, &mut self.scratch)? {
                        report.updated += 1;
                    }
                } else if (c.remove)(world, entity)? {
                    report.removed += 1;
                }
            }
            _ => return Err(protocol("an unknown message kind on `events`")),
        }
        Ok(())
    }

    fn validate_chunk(&self, bytes: &[u8]) -> Result<(), ReplicationError> {
        let mut r = BitReader::new(bytes);
        if r.read_bits(8)? as u8 != KIND_CHUNK {
            return Err(protocol("a message on `snapshot` that is not a chunk"));
        }
        r.read_bits(64)?;
        let n = read_entity_count(&mut r)?;
        let mut prev = None;
        for _ in 0..n {
            prev = Some(read_net_entity(&mut r, prev)?);
            self.skip_components(&mut r, true)?;
        }
        check_padding(&mut r)
    }

    /// Applies a validated chunk.
    fn apply_chunk(
        &mut self,
        world: &mut World,
        bytes: &[u8],
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let mut r = BitReader::new(bytes);
        r.read_bits(8)?;
        let tick = r.read_bits(64)?;
        self.heard(tick);
        let n = r.read_varuint()?;
        for _ in 0..n {
            let net = NetEntity::from_bits(r.read_bits(32)? as u32);
            let target = match (self.map.entity(net), self.map.state_tick(net)) {
                (Some(entity), Some(at)) if tick >= at => Some(entity),
                (Some(_), _) => {
                    report.dropped_stale += 1;
                    None
                }
                (None, _) => {
                    report.dropped_unknown += 1;
                    None
                }
            };
            let count = r.read_varuint()?;
            self.listed.clear();
            for _ in 0..count {
                let id = ComponentNetId::new(r.read_varuint()? as u16);
                let c = self
                    .registry
                    .component(id)
                    .ok_or(protocol("an unknown component id"))?;
                match target {
                    Some(entity) => {
                        if (c.apply)(world, entity, &mut r, &mut self.scratch)? {
                            report.updated += 1;
                        }
                    }
                    None => (c.skip)(&mut r)?,
                }
                self.listed.push(id);
            }
            let Some(entity) = target else {
                continue;
            };
            self.map.set_state_tick(net, tick);
            // A listed entity's full snapshot state is authoritative about absence.
            for c in self.registry.components() {
                if self.streams[usize::from(c.net_id.index())] == StreamKind::Snapshot
                    && self.listed.binary_search(&c.net_id).is_err()
                    && (c.remove)(world, entity)?
                {
                    report.removed += 1;
                }
            }
        }
        Ok(())
    }

    fn heard(&mut self, tick: u64) {
        self.server_tick = Some(self.server_tick.map_or(tick, |t| t.max(tick)));
    }
}

#[cfg(test)]
mod tests;
