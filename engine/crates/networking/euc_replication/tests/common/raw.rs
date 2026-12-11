//! A real client against a server endpoint that sends hand-made messages, and the message
//! builders the hand-made tests share.

use std::sync::Arc;

use euc_replication::{
    ApplyReport, NetEntity, ReplicationChannels, ReplicationClient, ReplicationError, WIRE_VERSION,
};
use euc_transport::{
    BitWriter, ChannelId, ConnectionId, Endpoint, EndpointDesc, Key, LoopbackNet, NetCodec,
    NetInstant, TransportEvents,
};

use super::*;

/// A real client against a server endpoint that sends hand-made messages.
pub struct RawServer {
    pub _net: LoopbackNet,
    pub server: Endpoint,
    pub events: TransportEvents,
    pub client: Client,
    pub channels: ReplicationChannels,
    pub now: NetInstant,
}

impl Default for RawServer {
    fn default() -> Self {
        Self::new()
    }
}

impl RawServer {
    pub fn new() -> Self {
        Self::with(|_| {})
    }

    /// As [`Self::new`], with `setup` run on the client core before its first `receive`.
    pub fn with(setup: impl FnOnce(&mut ReplicationClient)) -> Self {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        let server = Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap();
        let mut endpoint =
            Endpoint::loopback(EndpointDesc::client(PROTOCOL, layout()), &net, addr(41_000))
                .unwrap();
        endpoint.connect(START, token_for(1)).unwrap();
        let (world, registry) = world_with(&builder());
        let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
        let mut core = ReplicationClient::new(Arc::clone(&registry), channels);
        setup(&mut core);
        let mut raw = Self {
            _net: net,
            server,
            events: TransportEvents::default(),
            client: Client {
                id: 1,
                world,
                endpoint,
                events: TransportEvents::default(),
                core,
                registry,
                last: Ok(ApplyReport::default()),
                received: Vec::new(),
            },
            channels,
            now: START,
        };
        for _ in 0..50 {
            raw.step(&[]);
            if raw.conn().is_some() && raw.client_hello().is_some() {
                return raw;
            }
        }
        panic!("no connection");
    }

    pub fn conn(&self) -> Option<ConnectionId> {
        self.server
            .connections()
            .find(|c| c.is_connected())
            .map(|c| c.id())
    }

    /// The client's `Hello`, once the server has it.
    pub fn client_hello(&self) -> Option<Vec<u8>> {
        self.events
            .messages
            .iter()
            .find(|m| m.channel == self.channels.events)
            .map(|m| m.payload.clone())
    }

    /// One tick: the client flushes, the server polls and sends `msgs`, the client receives.
    pub fn step(
        &mut self,
        msgs: &[(ChannelId, Vec<u8>)],
    ) -> &Result<ApplyReport, ReplicationError> {
        self.now = self.now.add_micros(TICK_US);
        self.client.endpoint.flush(self.now).unwrap();
        self.server.poll(self.now, &mut self.events).unwrap();
        if let Some(id) = self.conn() {
            let conn = self.server.connection_mut(id).unwrap();
            for (ch, m) in msgs {
                conn.send(*ch, m).unwrap();
            }
        }
        self.server.flush(self.now).unwrap();
        let c = &mut self.client;
        c.endpoint.poll(self.now, &mut c.events).unwrap();
        c.last = c.core.receive(&mut c.world, &mut c.endpoint, &c.events);
        &c.last
    }

    pub fn good_hello(&self) -> Vec<u8> {
        let r = &self.client.registry;
        hello(WIRE_VERSION, r.schema_hash(), r.class_table_hash(), 60, 10)
    }

    pub fn events(&self, m: Vec<u8>) -> (ChannelId, Vec<u8>) {
        (self.channels.events, m)
    }

    pub fn snapshot(&self, m: Vec<u8>) -> (ChannelId, Vec<u8>) {
        (self.channels.snapshot, m)
    }

    /// A ready client: the server's `Hello` has passed.
    pub fn ready() -> Self {
        Self::ready_with(|_| {})
    }

    /// A ready client, with `setup` run on its core before its first `receive`.
    pub fn ready_with(setup: impl FnOnce(&mut ReplicationClient)) -> Self {
        let mut raw = Self::with(setup);
        let h = raw.events(raw.good_hello());
        raw.step(&[h]).as_ref().unwrap();
        assert!(raw.client.core.server_tick().is_some());
        raw
    }

    pub fn cid<T: euc_replication::Replicated>(&self) -> u64 {
        u64::from(self.client.registry.net_id::<T>().unwrap().index())
    }

    pub fn proxy(&self, net: NetEntity) -> Option<euc_ecs::Entity> {
        self.client.core.map().entity(net)
    }
}

pub fn net(index: u32, generation: u16) -> NetEntity {
    NetEntity::new(index, generation).unwrap()
}

pub fn spawn(tick: u64, n: NetEntity, components: impl FnOnce(&mut BitWriter<'_>)) -> Vec<u8> {
    message(|w| {
        w.write_bits(2, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_bits(u64::from(n.to_bits()), 32).unwrap();
        w.write_bits(0, 16).unwrap();
        w.write_bool(false).unwrap();
        // Not owned by this client.
        w.write_bool(false).unwrap();
        components(w);
    })
}

pub fn despawn(tick: u64, n: NetEntity) -> Vec<u8> {
    message(|w| {
        w.write_bits(3, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_bits(u64::from(n.to_bits()), 32).unwrap();
    })
}

pub fn event_state<T: NetCodec>(tick: u64, n: NetEntity, cid: u64, value: Option<&T>) -> Vec<u8> {
    message(|w| {
        w.write_bits(4, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_bits(u64::from(n.to_bits()), 32).unwrap();
        w.write_varuint(cid).unwrap();
        w.write_bool(value.is_some()).unwrap();
        if let Some(v) = value {
            encode(w, v);
        }
    })
}

/// A `SnapshotMsg` of full states, each entity's body written by its closure (count and
/// components). Entities must be in index order.
pub type Entry<'a> = (NetEntity, Box<dyn Fn(&mut BitWriter<'_>) + 'a>);

pub fn chunk(tick: u64, entries: Vec<Entry<'_>>) -> Vec<u8> {
    message(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_varuint(0).unwrap();
        w.write_varuint(1).unwrap();
        w.write_varuint(0).unwrap();
        w.write_varuint(entries.len() as u64).unwrap();
        let mut prev: Option<u32> = None;
        for (n, write) in &entries {
            let index = n.index();
            w.write_varuint(u64::from(prev.map_or(index, |p| index - p - 1)))
                .unwrap();
            w.write_bits(u64::from(n.generation()), 10).unwrap();
            let mut buf = vec![0u8; 1024];
            let mut body = BitWriter::new(&mut buf);
            // Not the owner's exact encoding (REPL-25).
            body.write_bool(false).unwrap();
            write(&mut body);
            w.write_varuint(body.bits_written()).unwrap();
            w.write_bool(false).unwrap();
            write(w);
            prev = Some(index);
        }
        w.write_varuint(0).unwrap();
    })
}

pub fn position(cid: u64, x: f32) -> impl Fn(&mut BitWriter<'_>) {
    move |w: &mut BitWriter<'_>| {
        w.write_varuint(1).unwrap();
        w.write_varuint(cid).unwrap();
        encode(w, &Position { x, y: 0.0 });
    }
}

pub fn none(w: &mut BitWriter<'_>) {
    w.write_varuint(0).unwrap();
}

/// A `Spawn` with the owned bit.
pub fn spawn_owned(
    tick: u64,
    n: NetEntity,
    owned: bool,
    components: impl FnOnce(&mut BitWriter<'_>),
) -> Vec<u8> {
    message(|w| {
        w.write_bits(2, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_bits(u64::from(n.to_bits()), 32).unwrap();
        w.write_bits(0, 16).unwrap();
        w.write_bool(false).unwrap();
        w.write_bool(owned).unwrap();
        components(w);
    })
}

/// An `Ownership` (kind 7).
pub fn ownership(tick: u64, n: NetEntity, owned: bool, at_tick: u64) -> Vec<u8> {
    message(|w| {
        w.write_bits(7, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_bits(u64::from(n.to_bits()), 32).unwrap();
        w.write_bool(owned).unwrap();
        w.write_bits(at_tick, 64).unwrap();
    })
}
